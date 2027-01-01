//! The runtime graph and its executor (spec §7). // RT
//!
//! # Protocol
//!
//! A run (one block) resets every node's pending-input counter to its
//! number of input edges, sets `remaining` to the node count and pushes the
//! source nodes onto the ready queue. Every participating thread (the
//! callback thread and the pool's workers) pops a node, renders it,
//! decrements each successor's counter (`AcqRel`), pushes the successors
//! that reach zero, then decrements `remaining`. Hence:
//! - a node is popped exactly once per run, so while a thread renders node
//!   `i` no other thread touches `i`'s state or its inserts;
//! - every input of `i` completed before `i` was pushed and is not written
//!   again in this run, so reading it through a shared reference is sound;
//!   its writes happen-before the read through the counter's release
//!   sequence and the queue's own synchronisation;
//! - an instrument node is the only node of its target, so the only user of
//!   that target's sink during the run;
//! - between runs (`remaining == 0` and no worker inside the job, which
//!   `Exec::try_finish` establishes) the owner has exclusive access.

use crate::backend::{BlockInfo, StereoBuf};
use crate::error::EngineError;
use crate::graph::controls::{Controls, FeedKind, StripControlSpec, VcaControlSpec};
use crate::graph::delay::DelayLine;
use crate::graph::dsp;
use crate::graph::node::{EffectNode, ProcessStatus};
use crate::graph::pdc::Plan;
use crate::graph::regions::{InputCopy, RegionRun};
use crate::graph::spec::{GraphSpec, InputSpec, InsertSpec, NodeSpec, Tap};
use crate::input::MonitorRoute;
use crate::pool::{Pool, PoolShared, RtEnv, RtPlatform};
use crate::render::{Shared, Sink};
use crate::schedule::automation::{AutoDest, StripParam};
use crate::schedule::{AudioSchedule, MAX_TARGETS};
use core_media::stream::StreamReader;
use core_model::ids::{OutputPathId, PluginInstanceId, StripId, VcaId};
use crossbeam_queue::ArrayQueue;
use std::cell::UnsafeCell;
use std::collections::BTreeMap;
use std::ops::Range;
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// Consecutive faulty blocks before an insert is bypassed (spec §7).
pub const FAULT_LIMIT: u32 = 16;

/// The instrument sinks by target, shared with instrument nodes.
#[derive(Debug)]
pub struct SinkTable {
    cells: Box<[UnsafeCell<Option<Sink>>]>,
}

// SAFETY: a sink is used by its owner between runs (through
// `&mut SinkTable`) and during a run only by the one instrument node of its
// target (module protocol).
unsafe impl Sync for SinkTable {}

impl Default for SinkTable {
    fn default() -> SinkTable {
        SinkTable {
            cells: (0..MAX_TARGETS).map(|_| UnsafeCell::new(None)).collect(),
        }
    }
}

impl SinkTable {
    /// A target's sink slot (owner side).
    pub fn get_mut(&mut self, i: usize) -> Option<&mut Option<Sink>> {
        self.cells.get_mut(i).map(UnsafeCell::get_mut)
    }

    /// Every sink slot (owner side).
    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Option<Sink>> {
        self.cells.iter_mut().map(UnsafeCell::get_mut)
    }
}

/// An insert's runtime state; it moves to the next graph with its
/// instance (Plan Rulings 15 and 23).
pub struct InsertState {
    node: Option<Box<dyn EffectNode>>,
    instance: Option<PluginInstanceId>,
    bad_run: u32,
    faulted: bool,
    /// Delays by the spec latency while bypassed or faulted.
    bypass: DelayLine,
    /// The last block went through `bypass` (so entering bypass again
    /// starts it from silence, not from audio of the previous bypass).
    in_bypass: bool,
    /// [`EffectNode::needs_exact_wraps`].
    exact_wraps: bool,
    /// What [`EffectNode::set_ports`] was given last.
    ports: u8,
}

impl InsertState {
    /// `latency` is the spec's (bounded by `plan`); a placeholder has no
    /// latency to keep, so its line is empty. Not RT.
    fn new(
        node: Option<Box<dyn EffectNode>>,
        instance: Option<PluginInstanceId>,
        latency: u32,
    ) -> InsertState {
        let latency = if node.is_some() { latency } else { 0 };
        let exact_wraps = node.as_ref().is_some_and(|n| n.needs_exact_wraps());
        InsertState {
            node,
            instance,
            bad_run: 0,
            faulted: false,
            bypass: DelayLine::new(latency),
            in_bypass: false,
            exact_wraps,
            ports: 0,
        }
    }
}

/// Where a new graph's insert comes from.
pub enum InsertInit {
    /// The running graph's insert at this index (moved on swap).
    Adopt(usize),
    /// A newly created processor.
    Fresh(Box<dyn EffectNode>),
    /// No processor: audio passes through with no latency.
    Placeholder,
}

struct Input {
    from: usize,
    tap: Tap,
    /// Of a tap at an insert, its place in the source's `NodeState::ports`.
    port: usize,
    /// Gain at the end of the run (the static gain without automation).
    gain: f32,
    /// Gain at the start of the run; differs from `gain` only while a
    /// control ramps (Plan 4d Ruling 11).
    start: f32,
}

struct InsertDef {
    bypass: bool,
    /// `BlockInfo::arrival`.
    arrival: u64,
    sidechain: Option<Input>,
    /// Its ports with an edge: their places in `NodeState::ports`, and as
    /// [`EffectNode::set_ports`] takes them.
    ports: Range<usize>,
    port_mask: u8,
}

enum NodeDef {
    Instrument {
        target: usize,
    },
    Regions {
        path: OutputPathId,
        /// Frames it reads ahead of what is heard (`Plan.leads`).
        lead: u64,
    },
    Strip {
        inputs: Range<usize>,
        inserts: Range<usize>,
        gain_l: f32,
        gain_r: f32,
        /// Gains at the start of the run (see `Input::start`).
        start_l: f32,
        start_r: f32,
        audible: bool,
        meter: usize,
    },
}

struct NodeState {
    pre: StereoBuf,
    post: StereoBuf,
    /// An instrument node's outputs (empty for strips).
    outs: Box<[StereoBuf]>,
    scratch: StereoBuf,
    sc: StereoBuf,
    delays: Box<[DelayLine]>,
    sc_delays: Box<[DelayLine]>,
    /// The sound of the inserts' ports that have an edge, by insert and
    /// port; written in every run.
    ports: Box<[PortBuf]>,
    /// The first node in the graph's order with device input that is heard
    /// here, and its lead. Written in every run.
    live: Option<(usize, u64)>,
}

/// One port's sound in this run.
struct PortBuf {
    port: u16,
    buf: StereoBuf,
}

impl NodeState {
    fn instrument(max: u32, outputs: u16) -> NodeState {
        NodeState {
            pre: StereoBuf::new(0),
            post: StereoBuf::new(0),
            outs: (0..outputs.max(1)).map(|_| StereoBuf::new(max)).collect(),
            scratch: StereoBuf::new(0),
            sc: StereoBuf::new(0),
            delays: Box::new([]),
            sc_delays: Box::new([]),
            ports: Box::new([]),
            live: None,
        }
    }

    fn regions(max: u32) -> NodeState {
        NodeState {
            pre: StereoBuf::new(0),
            post: StereoBuf::new(0),
            outs: Box::new([StereoBuf::new(max)]),
            scratch: StereoBuf::new(max),
            sc: StereoBuf::new(0),
            delays: Box::new([]),
            sc_delays: Box::new([]),
            ports: Box::new([]),
            live: None,
        }
    }

    fn strip(
        max: u32,
        has_sc: bool,
        delays: Vec<DelayLine>,
        sc_delays: Vec<DelayLine>,
        ports: &[(u16, u16)],
    ) -> NodeState {
        let delayed = delays.iter().any(|d| d.delay() > 0);
        NodeState {
            pre: StereoBuf::new(max),
            post: StereoBuf::new(max),
            outs: Box::new([]),
            scratch: StereoBuf::new(if delayed { max } else { 0 }),
            sc: StereoBuf::new(if has_sc { max } else { 0 }),
            delays: delays.into_boxed_slice(),
            sc_delays: sc_delays.into_boxed_slice(),
            ports: ports
                .iter()
                .map(|&(_, port)| PortBuf {
                    port,
                    buf: StereoBuf::new(max),
                })
                .collect(),
            live: None,
        }
    }

    fn resize(&mut self, max: u32) {
        for b in [
            &mut self.pre,
            &mut self.post,
            &mut self.scratch,
            &mut self.sc,
        ] {
            if b.capacity() > 0 {
                *b = StereoBuf::new(max);
            }
        }
        let ports = self.ports.iter_mut().map(|p| &mut p.buf);
        for b in self.outs.iter_mut().chain(ports) {
            *b = StereoBuf::new(max);
        }
    }
}

/// Where a port of an insert goes, but for its own strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Route {
    pub slot: PluginInstanceId,
    pub port: u16,
    /// The strip, not its node: another strip in the graph moves that.
    pub to: StripId,
}

/// Every route of `spec`, sorted. An insert or a strip without an ID (in
/// tests) has none, and a sidechain key is none: a song's keys take whole
/// strips only. Not RT.
fn routes_of(spec: &GraphSpec) -> Box<[Route]> {
    let mut routes = Vec::new();
    for (i, node) in spec.nodes.iter().enumerate() {
        let NodeSpec::Strip(s) = node else {
            continue;
        };
        for x in s.inputs.iter().filter(|x| x.from != i) {
            let (Tap::Insert { insert, port }, Some(NodeSpec::Strip(from)), Some(to)) =
                (x.tap, spec.nodes.get(x.from), s.strip)
            else {
                continue;
            };
            let slot = from.inserts.get(usize::from(insert));
            if let Some(slot) = slot.and_then(|k| k.instance) {
                routes.push(Route { slot, port, to });
            }
        }
    }
    routes.sort_unstable();
    routes.dedup();
    routes.into_boxed_slice()
}

/// A strip's fed edge: `(strip, None)` its main output, `(strip,
/// Some(i))` its send `i`.
type FeedKey = (StripId, Option<u16>);

/// An immutable render graph with its runtime state.
pub struct Graph {
    defs: Box<[NodeDef]>,
    inputs: Box<[Input]>,
    /// `(node, spec input position)` of every input, for the controls.
    input_keys: Box<[(usize, usize)]>,
    /// `(instance, insert index)`, sorted by instance.
    insert_ids: Box<[(PluginInstanceId, usize)]>,
    /// Where the inserts' ports go, sorted.
    routes: Box<[Route]>,
    controls: Controls,
    /// A commit ramps the gains of the next run; `settle` ends it.
    ramping: bool,
    insert_defs: Box<[InsertDef]>,
    succ: Box<[Box<[usize]>]>,
    indegree: Box<[u32]>,
    sources: Box<[usize]>,
    master: usize,
    latency: u64,
    /// The largest `Regions` lead (the streamer's read head trails the
    /// renderer by it).
    max_lead: u64,
    /// Per strip, the frame its controls act at behind the renderer: its
    /// node's output time (plan 5e-1 Ruling 5), by strip.
    strip_arrive: Box<[(StripId, u64)]>,
    /// Per strip, its node, by strip (a bounce's stem taps, plan 5f-2).
    strip_nodes: Box<[(StripId, usize)]>,
    /// Per insert instance, its strip's input time plus the inserts
    /// before it, by instance.
    insert_arrive: Box<[(PluginInstanceId, u64)]>,
    /// Every distinct arrival, sorted, 0 included.
    arrivals: Box<[u64]>,
    /// Per node, when its (aligned, delayed) inputs arrive (`Plan::t_in`).
    t_in: Box<[u64]>,
    /// Per fed edge of a strip (`(strip, None)` its main output, `(strip,
    /// Some(i))` its send `i`), the input time of the node it feeds: an
    /// edge's gain (mute, solo, a send's level) acts after that edge's
    /// delay line, by key. Filled by `set_controls`.
    feed_arrive: Box<[(FeedKey, u64)]>,
    /// Per VCA, the latest arrival among its members' strips (Ruling 7),
    /// by VCA. Filled by `set_controls`.
    vca_arrive: Box<[(VcaId, u64)]>,
    shape: u64,
    max_frames: u32,
    instruments: u64,
    /// One of its inserts needs exact wraps.
    exact_wraps: bool,
    /// `(new index, old index, bypass line for the new spec latency)`.
    adopt: Box<[(usize, usize, DelayLine)]>,
    nodes: Box<[UnsafeCell<NodeState>]>,
    inserts: Box<[UnsafeCell<Option<InsertState>>]>,
    pending: Box<[AtomicU32]>,
    remaining: AtomicU32,
    queue: ArrayQueue<usize>,
}

// SAFETY: the only non-`Sync` fields are the `UnsafeCell`s of `nodes` and
// `inserts`. Through `&Graph` they are reached only by `render_node` (node
// `i` and its inserts mutably, by the one thread that popped `i`; finished
// predecessors of `i` immutably) and `write_master` and `copy_strip` (after a
// completed run), per the module protocol; their contents are `Send`
// (`Box<dyn EffectNode>` is `Send`), so handing exclusive use between
// threads is sound. Everything else is immutable after `build` or atomic.
unsafe impl Sync for Graph {}

impl std::fmt::Debug for Graph {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Graph")
            .field("nodes", &self.defs.len())
            .field("inserts", &self.insert_defs.len())
            .field("latency", &self.latency)
            .finish_non_exhaustive()
    }
}

/// Kahn's algorithm over the built edges: true when every node can be
/// reached in topological order, i.e. every run completes. Not RT.
fn acyclic(succ: &[Vec<usize>], indegree: &[u32], sources: &[usize]) -> bool {
    let mut left = indegree.to_vec();
    let mut ready = sources.to_vec();
    let mut seen = 0usize;
    while let Some(v) = ready.pop() {
        seen += 1;
        for &s in succ.get(v).map(Vec::as_slice).unwrap_or(&[]) {
            if let Some(d) = left.get_mut(s) {
                *d = d.saturating_sub(1);
                if *d == 0 {
                    ready.push(s);
                }
            }
        }
    }
    seen == indegree.len()
}

/// The buffer the edge `inp` reads from its node, whose state is `src`: of
/// an instrument, its output `k` (`Pre` and `Post` read output 0; a missing
/// output reads an empty buffer, i.e. silence). A port is read from the
/// state too, never from its insert. // RT
fn tap_buf<'a>(g: &Graph, src: &'a NodeState, inp: &Input) -> &'a StereoBuf {
    match (inp.tap, g.defs.get(inp.from)) {
        (Tap::Insert { .. }, _) => match src.ports.get(inp.port) {
            Some(p) => &p.buf,
            None => &src.post,
        },
        (Tap::Pre, Some(NodeDef::Strip { .. })) => &src.pre,
        (tap, Some(NodeDef::Instrument { .. } | NodeDef::Regions { .. })) => {
            let k = match tap {
                Tap::Out(k) => usize::from(k),
                _ => 0,
            };
            src.outs.get(k).unwrap_or(&src.post)
        }
        _ => &src.post,
    }
}

/// Whether the live sound of its node comes through the edge `inp` in this
/// run: neither it nor the fader before it is all the way down, and it is
/// none of an insert's ports, which carry what the insert plays. // RT
fn carries(g: &Graph, inp: &Input) -> bool {
    let open = match (inp.tap, g.defs.get(inp.from)) {
        (
            Tap::Post,
            Some(NodeDef::Strip {
                gain_l,
                gain_r,
                start_l,
                start_r,
                ..
            }),
        ) => [gain_l, gain_r, start_l, start_r]
            .iter()
            .any(|g| **g != 0.0),
        (Tap::Insert { .. }, _) => false,
        _ => true,
    };
    open && (inp.start != 0.0 || inp.gain != 0.0)
}

/// Per node, its inserts' ports that an edge reads, as `(insert, port)`,
/// sorted: the order of `NodeState::ports`. Without a strip's edge to itself,
/// which `build` drops: its port stays in the strip. Not RT.
fn tapped_ports(spec: &GraphSpec) -> Vec<Vec<(u16, u16)>> {
    let mut ports = vec![Vec::new(); spec.nodes.len()];
    for (i, node) in spec.nodes.iter().enumerate() {
        let NodeSpec::Strip(s) = node else {
            continue;
        };
        let keys = s.inserts.iter().filter_map(|k| k.sidechain.as_ref());
        for x in s.inputs.iter().chain(keys).filter(|x| x.from != i) {
            if let (Tap::Insert { insert, port }, Some(p)) = (x.tap, ports.get_mut(x.from)) {
                p.push((insert, port));
            }
        }
    }
    for p in &mut ports {
        p.sort_unstable();
        p.dedup();
    }
    ports
}

/// The runtime edge of `x`; `ports` as [`tapped_ports`] gives them. Not RT.
fn input_of(x: &InputSpec, ports: &[Vec<(u16, u16)>]) -> Input {
    let port = match x.tap {
        Tap::Insert { insert, port } => ports
            .get(x.from)
            .and_then(|p| p.binary_search(&(insert, port)).ok()),
        Tap::Pre | Tap::Post | Tap::Out(_) => None,
    };
    Input {
        from: x.from,
        tap: x.tap,
        port: port.unwrap_or(usize::MAX),
        gain: x.gain,
        start: x.gain,
    }
}

fn delay_at(v: &[Vec<u32>], i: usize, k: usize) -> u32 {
    v.get(i).and_then(|d| d.get(k)).copied().unwrap_or(0)
}

impl Graph {
    /// Builds the runtime graph for `spec` as planned by `plan`, with
    /// buffers for blocks of up to `max_frames`. `init(index, insert)` says
    /// where each insert's processor comes from (indices count inserts in
    /// node order). Self-edges are dropped (Plan Ruling 29). A cyclic spec
    /// (which `plan` refuses, but a mismatched plan lets through) gives a
    /// graph with no nodes: every run completes at once and master is
    /// silent. Not RT.
    pub fn build(
        spec: &GraphSpec,
        plan: &Plan,
        max_frames: u32,
        mut init: impl FnMut(usize, &InsertSpec) -> InsertInit,
    ) -> Graph {
        let n = spec.nodes.len();
        let mut defs = Vec::with_capacity(n);
        let mut inputs = Vec::new();
        let mut input_keys: Vec<(usize, usize)> = Vec::new();
        let mut insert_ids: Vec<(PluginInstanceId, usize)> = Vec::new();
        let mut insert_defs = Vec::new();
        let mut nodes = Vec::with_capacity(n);
        let mut inserts = Vec::new();
        let mut adopt = Vec::new();
        let mut instruments = 0u64;
        let mut exact_wraps = false;
        let tapped = tapped_ports(spec);
        let mut succ: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut indegree = vec![0u32; n];
        let mut edge = |from: usize, to: usize, succ: &mut Vec<Vec<usize>>| {
            if let Some(v) = succ.get_mut(from) {
                v.push(to);
            }
            if let Some(d) = indegree.get_mut(to) {
                *d += 1;
            }
        };
        for (i, node) in spec.nodes.iter().enumerate() {
            match node {
                NodeSpec::Instrument {
                    target, outputs, ..
                } => {
                    // Only the first node of a target renders its sink (the
                    // module protocol needs one user per sink); a repeat, or
                    // a target beyond the table, renders silence.
                    let bit = 1u64.checked_shl(u32::from(target.0)).unwrap_or(0);
                    let target = if bit != 0 && instruments & bit == 0 {
                        instruments |= bit;
                        usize::from(target.0)
                    } else {
                        usize::MAX
                    };
                    defs.push(NodeDef::Instrument { target });
                    nodes.push(UnsafeCell::new(NodeState::instrument(max_frames, *outputs)));
                }
                NodeSpec::Regions { path } => {
                    defs.push(NodeDef::Regions {
                        path: *path,
                        lead: plan.leads.get(i).copied().unwrap_or(0),
                    });
                    nodes.push(UnsafeCell::new(NodeState::regions(max_frames)));
                }
                NodeSpec::Strip(s) => {
                    let in_start = inputs.len();
                    let mut delays = Vec::new();
                    for (k, x) in s.inputs.iter().enumerate() {
                        if x.from == i || x.from >= n {
                            continue;
                        }
                        inputs.push(input_of(x, &tapped));
                        input_keys.push((i, k));
                        delays.push(DelayLine::new(delay_at(&plan.input_delays, i, k)));
                        edge(x.from, i, &mut succ);
                    }
                    let ports = tapped.get(i).map(Vec::as_slice).unwrap_or(&[]);
                    let ins_start = insert_defs.len();
                    let mut sc_delays = Vec::new();
                    let mut has_sc = false;
                    let mut arrival = plan.t_in.get(i).copied().unwrap_or(0);
                    for (k, ins) in s.inserts.iter().enumerate() {
                        let sidechain = ins
                            .sidechain
                            .filter(|x| x.from != i && x.from < n)
                            .map(|x| input_of(&x, &tapped));
                        if let Some(x) = &sidechain {
                            edge(x.from, i, &mut succ);
                            has_sc = true;
                        }
                        sc_delays.push(DelayLine::new(delay_at(&plan.sidechain_delays, i, k)));
                        let from = ports.partition_point(|p| usize::from(p.0) < k);
                        let to = ports.partition_point(|p| usize::from(p.0) <= k);
                        let own = ports.get(from..to).unwrap_or(&[]);
                        let bit = |p: &(u16, u16)| 1u8.checked_shl(u32::from(p.1)).unwrap_or(0);
                        insert_defs.push(InsertDef {
                            bypass: ins.bypass,
                            arrival,
                            sidechain,
                            ports: from..to,
                            port_mask: own.iter().map(bit).fold(0, |m, b| m | b),
                        });
                        arrival = arrival.saturating_add(u64::from(ins.latency));
                        let idx = inserts.len();
                        if let Some(id) = ins.instance {
                            insert_ids.push((id, idx));
                        }
                        let state = match init(idx, ins) {
                            InsertInit::Adopt(old) => {
                                // A line for the spec latency, swapped in on
                                // adoption if the adopted one differs.
                                adopt.push((idx, old, DelayLine::new(ins.latency)));
                                None
                            }
                            InsertInit::Fresh(node) => {
                                Some(InsertState::new(Some(node), ins.instance, ins.latency))
                            }
                            InsertInit::Placeholder => {
                                Some(InsertState::new(None, ins.instance, ins.latency))
                            }
                        };
                        exact_wraps |= state.as_ref().is_some_and(|s| s.exact_wraps);
                        inserts.push(UnsafeCell::new(state));
                    }
                    defs.push(NodeDef::Strip {
                        inputs: in_start..inputs.len(),
                        inserts: ins_start..insert_defs.len(),
                        gain_l: s.gain_l,
                        gain_r: s.gain_r,
                        start_l: s.gain_l,
                        start_r: s.gain_r,
                        audible: s.audible,
                        meter: s.meter.unwrap_or(i),
                    });
                    nodes.push(UnsafeCell::new(NodeState::strip(
                        max_frames, has_sc, delays, sc_delays, ports,
                    )));
                }
            }
        }
        let mut sources: Vec<usize> = (0..n).filter(|i| indegree.get(*i) == Some(&0)).collect();
        if !acyclic(&succ, &indegree, &sources) {
            // A run could never complete (and `wait_idle` would block
            // forever): keep the inserts so they can be adopted, but render
            // no node, so every run is `Done` at once with master silent.
            // (No `debug_assert!`: this path is tested, so it must not panic.)
            defs.clear();
            inputs.clear();
            input_keys.clear();
            succ.clear();
            indegree.clear();
            nodes.clear();
            sources.clear();
            instruments = 0;
        }
        // Where each strip's controls and each insert's parameters act
        // behind the renderer (plan 5e-1 Ruling 5).
        let mut strip_arrive: Vec<(StripId, u64)> = Vec::new();
        let mut strip_nodes: Vec<(StripId, usize)> = Vec::new();
        let mut insert_arrive: Vec<(PluginInstanceId, u64)> = Vec::new();
        for (i, node) in spec.nodes.iter().enumerate() {
            let NodeSpec::Strip(s) = node else {
                continue;
            };
            if let Some(id) = s.strip {
                strip_arrive.push((id, plan.t_out.get(i).copied().unwrap_or(0)));
                // A cyclic graph renders no node: it has no strip nodes.
                if i < defs.len() {
                    strip_nodes.push((id, i));
                }
            }
            let mut at = plan.t_in.get(i).copied().unwrap_or(0);
            for ins in &s.inserts {
                if let Some(id) = ins.instance {
                    insert_arrive.push((id, at));
                }
                at = at.saturating_add(u64::from(ins.latency));
            }
        }
        strip_arrive.sort_by_key(|x| x.0);
        strip_nodes.sort_by_key(|x| x.0);
        insert_arrive.sort_by_key(|x| x.0);
        let mut arrivals: Vec<u64> = std::iter::once(0)
            .chain(strip_arrive.iter().map(|x| x.1))
            .chain(insert_arrive.iter().map(|x| x.1))
            .collect();
        arrivals.sort_unstable();
        arrivals.dedup();
        insert_ids.sort_by_key(|x| x.0);
        Graph {
            defs: defs.into_boxed_slice(),
            inputs: inputs.into_boxed_slice(),
            input_keys: input_keys.into_boxed_slice(),
            insert_ids: insert_ids.into_boxed_slice(),
            routes: routes_of(spec),
            controls: Controls::default(),
            vca_arrive: Box::default(),
            ramping: false,
            insert_defs: insert_defs.into_boxed_slice(),
            succ: succ.into_iter().map(Vec::into_boxed_slice).collect(),
            pending: indegree.iter().map(|_| AtomicU32::new(0)).collect(),
            indegree: indegree.into_boxed_slice(),
            sources: sources.into_boxed_slice(),
            master: spec.master,
            latency: plan.latency,
            max_lead: plan.leads.iter().copied().max().unwrap_or(0),
            strip_arrive: strip_arrive.into_boxed_slice(),
            strip_nodes: strip_nodes.into_boxed_slice(),
            insert_arrive: insert_arrive.into_boxed_slice(),
            arrivals: arrivals.into_boxed_slice(),
            t_in: plan.t_in.clone().into_boxed_slice(),
            feed_arrive: Box::default(),
            shape: spec.shape(),
            max_frames,
            instruments,
            exact_wraps,
            adopt: adopt.into_boxed_slice(),
            nodes: nodes.into_boxed_slice(),
            inserts: inserts.into_boxed_slice(),
            remaining: AtomicU32::new(0),
            queue: ArrayQueue::new(n.max(1)),
        }
    }

    /// Total latency `L` in frames.
    pub fn latency(&self) -> u64 {
        self.latency
    }

    /// The largest lead of its `Regions` nodes (plan 5d-1 Ruling 3).
    pub fn max_lead(&self) -> u64 {
        self.max_lead
    }

    /// The frame `strip`'s controls act at behind the renderer: its node's
    /// output time (plan 5e-1 Ruling 5); 0 when unknown. // RT
    pub fn strip_arrival(&self, strip: StripId) -> u64 {
        self.strip_arrive
            .binary_search_by_key(&strip, |x| x.0)
            .ok()
            .and_then(|i| self.strip_arrive.get(i))
            .map_or(0, |x| x.1)
    }

    /// The node of `strip` (`strip_nodes`, sorted, built in `build` beside
    /// `strip_arrive`). // RT
    pub(crate) fn strip_node(&self, strip: StripId) -> Option<usize> {
        self.strip_nodes
            .binary_search_by_key(&strip, |x| x.0)
            .ok()
            .and_then(|i| self.strip_nodes.get(i))
            .map(|x| x.1)
    }

    /// The master node's strip, when it has one (not RT: a scan).
    pub(crate) fn master_strip(&self) -> Option<StripId> {
        self.strip_nodes
            .iter()
            .find(|x| x.1 == self.master)
            .map(|x| x.0)
    }

    /// The master node.
    pub(crate) fn master_node(&self) -> usize {
        self.master
    }

    /// The frame insert `id`'s parameters act at behind the renderer: its
    /// strip's input time plus the latency of the inserts before it (plan
    /// 5e-1 Ruling 5); 0 when unknown. // RT
    pub fn insert_arrival(&self, id: PluginInstanceId) -> u64 {
        self.insert_arrive
            .binary_search_by_key(&id, |x| x.0)
            .ok()
            .and_then(|i| self.insert_arrive.get(i))
            .map_or(0, |x| x.1)
    }

    /// The frame the gain of `strip`'s main output (`send` `None`: mute and
    /// solo) or of its send `send` acts at behind the renderer: the input
    /// time of the node that edge feeds, after its delay line; the strip's
    /// own arrival when it has no such edge (master) or no controls are
    /// installed. // RT
    pub fn feed_arrival(&self, strip: StripId, send: Option<u16>) -> u64 {
        match self
            .feed_arrive
            .binary_search_by_key(&(strip, send), |x| x.0)
            .ok()
            .and_then(|i| self.feed_arrive.get(i))
        {
            Some(x) => x.1,
            None => self.strip_arrival(strip),
        }
    }

    /// Every distinct arrival, sorted, 0 included (for diagnostics). // RT
    pub fn arrivals(&self) -> &[u64] {
        &self.arrivals
    }

    /// The structure hash of the spec it was built from.
    pub fn shape(&self) -> u64 {
        self.shape
    }

    /// Largest block the buffers hold.
    pub fn max_frames(&self) -> u32 {
        self.max_frames
    }

    /// Number of nodes.
    pub fn node_count(&self) -> usize {
        self.defs.len()
    }

    /// Bitmask of the targets that have an instrument node.
    pub fn instruments(&self) -> u64 {
        self.instruments
    }

    /// Whether one of its inserts keeps time by the song
    /// ([`EffectNode::needs_exact_wraps`]); an insert to be adopted counts
    /// once it is. // RT
    pub fn needs_exact_wraps(&self) -> bool {
        self.exact_wraps
    }

    /// Installs the mixer's controls and its VCAs (after `build`). Not RT.
    pub fn set_controls(&mut self, specs: &[StripControlSpec], vcas: &[VcaControlSpec]) {
        let keys: BTreeMap<(usize, usize), usize> = self
            .input_keys
            .iter()
            .enumerate()
            .map(|(i, k)| (*k, i))
            .collect();
        let t_in = |node: usize| self.t_in.get(node).copied().unwrap_or(0);
        let input = |node, k| keys.get(&(node, k)).copied();
        self.controls = Controls::build(specs, vcas, input, t_in);
        let mut feed: Vec<(FeedKey, u64)> = specs
            .iter()
            .flat_map(|c| {
                c.feeds.iter().filter_map(|f| {
                    let send = match f.kind {
                        FeedKind::Output => None,
                        FeedKind::Send(x) => Some(x.index),
                        // No control of its own: its strip's mute acts at
                        // [`Graph::clock_arrival`].
                        FeedKind::Loop => return None,
                    };
                    Some(((c.strip, send), t_in(f.to)))
                })
            })
            .collect();
        feed.sort_by_key(|x| x.0);
        feed.dedup_by_key(|x| x.0);
        let mut arrivals: Vec<u64> = self
            .arrivals
            .iter()
            .copied()
            .chain(feed.iter().map(|x| x.1))
            .collect();
        arrivals.sort_unstable();
        arrivals.dedup();
        self.arrivals = arrivals.into_boxed_slice();
        self.feed_arrive = feed.into_boxed_slice();
        let mut vca: BTreeMap<VcaId, u64> = vcas.iter().map(|v| (v.vca, 0)).collect();
        for c in specs {
            let at = self.strip_arrival(c.strip);
            for v in &c.vcas {
                if let Some(x) = vca.get_mut(v) {
                    *x = (*x).max(at);
                }
            }
        }
        self.vca_arrive = vca.into_iter().collect();
    }

    /// The frame VCA `vca`'s level acts at behind the renderer: the latest
    /// arrival among its members' strips (Ruling 7); 0 when it has none
    /// or is unknown. // RT
    pub fn vca_arrival(&self, vca: VcaId) -> u64 {
        self.vca_arrive
            .binary_search_by_key(&vca, |x| x.0)
            .ok()
            .and_then(|i| self.vca_arrive.get(i))
            .map_or(0, |x| x.1)
    }

    /// The automation overrides of this graph's controls as of their last
    /// commit, readable from the control thread. Not RT.
    pub fn override_snapshot(&self) -> std::sync::Arc<crate::graph::controls::OverrideSnapshot> {
        self.controls.snapshot()
    }

    /// Starts from the overrides of another engine's graph (`snap`), for
    /// the controls whose static value did not change, and commits them
    /// (before the graph reaches a render thread). Not RT.
    pub fn seed_overrides(&mut self, snap: &crate::graph::controls::OverrideSnapshot) {
        if self.controls.adopt_snapshot(snap) {
            self.commit_controls(false);
        }
    }

    /// The mixer's value for a strip control or send, normalised as
    /// automation is (`fader_norm(db)`, `pan_norm(pan)`, 1.0/0.0 for mute
    /// and solo); `None` for plugins and unknown controls. // RT
    pub fn static_value(&self, dest: AutoDest) -> Option<f64> {
        self.controls.base_of(dest)
    }

    /// The value a strip control or send plays now (its override, else
    /// its static value), normalised as automation is; `None` for plugins
    /// and unknown controls. // RT
    pub fn heard_value(&self, dest: AutoDest) -> Option<f64> {
        self.controls.heard_of(dest)
    }

    /// How many different arrivals the loops with an output of their own
    /// have (their "clocks", by arrival): none without such a loop. // RT
    pub(crate) fn clocks(&self) -> usize {
        self.controls.clocks()
    }

    /// The frame `strip`'s mute or solo acts at behind the renderer on the
    /// loops of `clock`: the input time of the nodes they feed. `None` when
    /// it acts on none of them. // RT
    pub(crate) fn clock_arrival(&self, clock: usize, strip: StripId, p: StripParam) -> Option<u64> {
        self.controls.clock_arrival(clock, strip, p)
    }

    /// Automation's normalised value for `strip`'s mute or solo as the loops
    /// of `clock` hear it. // RT
    ///
    /// Only while no run is in flight, as there.
    pub(crate) fn automate_switch(&mut self, clock: usize, strip: StripId, p: StripParam, v: f64) {
        self.controls.set_switch(clock, strip, p, v);
    }

    /// The song stands still: the routed loops hear every mute and solo as
    /// it is now. True when that changes one; it takes effect at the next
    /// `commit_controls`. // RT
    ///
    /// Only while no run is in flight, as in [`Graph::automate_strip`].
    pub(crate) fn join_clocks(&mut self) -> bool {
        self.controls.join_clocks()
    }

    /// Automation's normalised value for a strip control, and a mute or solo
    /// for its routed loops too; it takes effect at the next
    /// `commit_controls`. // RT
    ///
    /// Only while no run is in flight: after `Exec::try_finish` returned
    /// true (or `Runner::graph_mut`), never while a straggling worker of a
    /// missed run may still hold `&Graph` (module protocol).
    pub fn automate_strip(&mut self, strip: StripId, p: StripParam, v: f64) {
        self.controls.set_strip(strip, p, v);
        for clock in 0..self.controls.clocks() {
            self.controls.set_switch(clock, strip, p, v);
        }
    }

    /// The same without the loops that have an output of their own, for a
    /// lane, which they read at their own arrival
    /// ([`Graph::automate_switch`]). // RT
    ///
    /// Only while no run is in flight, as there.
    pub(crate) fn automate_own(&mut self, strip: StripId, p: StripParam, v: f64) {
        self.controls.set_strip(strip, p, v);
    }

    /// Automation's normalised level for send `index` of `strip`. // RT
    ///
    /// Only while no run is in flight: after `Exec::try_finish` returned
    /// true (or `Runner::graph_mut`), never while a straggling worker of a
    /// missed run may still hold `&Graph` (module protocol).
    pub fn automate_send(&mut self, strip: StripId, index: u16, v: f64) {
        self.controls.set_send(strip, index, v);
    }

    /// Automation's normalised level for VCA `vca`'s fader. // RT
    ///
    /// Only while no run is in flight: after `Exec::try_finish` returned
    /// true (or `Runner::graph_mut`), never while a straggling worker of a
    /// missed run may still hold `&Graph` (module protocol).
    pub fn automate_vca(&mut self, vca: VcaId, v: f64) {
        self.controls.set_vca(vca, v);
    }

    /// Mirrors the overrides for the control thread without writing the
    /// gains (they take effect at the next `commit_controls`). // RT
    pub fn publish_overrides(&self) {
        self.controls.publish();
    }

    /// Drops the overrides of the controls `driven` says no lane drives;
    /// the next commit writes their static values. // RT
    ///
    /// Only while no run is in flight: after `Exec::try_finish` returned
    /// true (or `Runner::graph_mut`), never while a straggling worker of a
    /// missed run may still hold `&Graph` (module protocol).
    pub fn release_overrides(&mut self, driven: impl Fn(AutoDest) -> bool) {
        self.controls.release(driven);
    }

    /// Writes the effective control values into the strip and edge gains.
    /// With `ramp` the next run moves from the current gains to them (the
    /// renderer commits a run's start values without, then its end values
    /// with, Plan 4d Ruling 11); without, they apply at once.
    ///
    /// Mute and solo never fade: when a strip's audibility changes in a
    /// ramped commit, its output and send edges step to the new gain at
    /// the run's start, where its `audible` (meters, master output)
    /// switches too. Which run boundary a switch point inside a run lands
    /// on (the nearest) is the caller's choice of value. // RT
    ///
    /// Only while no run is in flight: after `Exec::try_finish` returned
    /// true (or `Runner::graph_mut`), never while a straggling worker of a
    /// missed run may still hold `&Graph` (module protocol).
    pub fn commit_controls(&mut self, ramp: bool) {
        let defs = &mut self.defs;
        let inputs = &mut self.inputs;
        let wrote = self.controls.commit(
            |node, gl, gr, on| {
                if let Some(NodeDef::Strip {
                    gain_l,
                    gain_r,
                    start_l,
                    start_r,
                    audible,
                    ..
                }) = defs.get_mut(node)
                {
                    if ramp {
                        *start_l = *gain_l;
                        *start_r = *gain_r;
                    } else {
                        *start_l = gl;
                        *start_r = gr;
                    }
                    *gain_l = gl;
                    *gain_r = gr;
                    std::mem::replace(audible, on) != on
                } else {
                    false
                }
            },
            |i, g, switched| {
                if let Some(x) = inputs.get_mut(i) {
                    x.start = if ramp && !switched { x.gain } else { g };
                    x.gain = g;
                }
            },
        );
        if wrote && ramp {
            self.ramping = true;
        }
    }

    /// After a run: ramps have arrived. // RT
    ///
    /// Only while no run is in flight: after `Exec::try_finish` returned
    /// true (or `Runner::graph_mut`), never while a straggling worker of a
    /// missed run may still hold `&Graph` (module protocol).
    pub fn settle(&mut self) {
        if !std::mem::take(&mut self.ramping) {
            return;
        }
        for d in self.defs.iter_mut() {
            if let NodeDef::Strip {
                gain_l,
                gain_r,
                start_l,
                start_r,
                ..
            } = d
            {
                *start_l = *gain_l;
                *start_r = *gain_r;
            }
        }
        for x in self.inputs.iter_mut() {
            x.start = x.gain;
        }
    }

    /// The processor of insert instance `id`, between runs (plugin
    /// automation). // RT
    ///
    /// Only while no run is in flight: after `Exec::try_finish` returned
    /// true (or `Runner::graph_mut`), never while a straggling worker of a
    /// missed run may still hold `&Graph` (module protocol).
    pub fn insert_mut(&mut self, id: PluginInstanceId) -> Option<&mut (dyn EffectNode + 'static)> {
        self.state_mut(id)?.node.as_deref_mut()
    }

    /// The state of insert instance `id`, between runs, as `insert_mut`. // RT
    fn state_mut(&mut self, id: PluginInstanceId) -> Option<&mut InsertState> {
        let i = self.insert_ids.binary_search_by_key(&id, |x| x.0).ok()?;
        let idx = self.insert_ids.get(i)?.1;
        self.inserts.get_mut(idx)?.get_mut().as_mut()
    }

    /// A strip node's gains and audibility at the end of the run
    /// (diagnostics and tests). Not RT.
    pub fn gains(&self, node: usize) -> Option<(f32, f32, bool)> {
        match self.defs.get(node) {
            Some(NodeDef::Strip {
                gain_l,
                gain_r,
                audible,
                ..
            }) => Some((*gain_l, *gain_r, *audible)),
            _ => None,
        }
    }

    /// The gains of node `node`'s insert sidechain feeds, in insert order
    /// (inserts without one left out; diagnostics and tests). Not RT.
    pub fn sidechain_gains(&self, node: usize) -> Vec<f32> {
        match self.defs.get(node) {
            Some(NodeDef::Strip { inserts, .. }) => self
                .insert_defs
                .get(inserts.clone())
                .unwrap_or(&[])
                .iter()
                .filter_map(|d| d.sidechain.as_ref().map(|x| x.gain))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The gains of node `node`'s input edges, in spec order (dropped edges
    /// left out; diagnostics and tests). Not RT.
    pub fn edge_gains(&self, node: usize) -> Vec<f32> {
        self.input_keys
            .iter()
            .zip(self.inputs.iter())
            .filter(|(k, _)| k.0 == node)
            .map(|(_, x)| x.gain)
            .collect()
    }

    /// Starts the fade of every port of an insert that both graphs hold and
    /// that goes elsewhere in `new`, the graph to replace this one. True: at
    /// least one of them sounds, so the swap should wait until it is silent.
    /// One of an insert that was bypassed in the last block does not.
    /// The ports are closed in either case: [`Graph::open_ports`] must follow
    /// the swap. Runs between runs. // RT
    pub(crate) fn close_changed(&mut self, new: &Graph) -> bool {
        let mut sounds = false;
        let (mut i, mut j) = (0, 0);
        loop {
            let old = self.routes.get(i..).unwrap_or_default();
            let next = new.routes.get(j..).unwrap_or_default();
            let key = |r: &Route| (r.slot, r.port);
            let first = [old.first(), next.first()];
            let Some(at) = first.into_iter().flatten().map(key).min() else {
                return sounds;
            };
            // Both are sorted, and nothing comes before this port.
            let of_port = |r: &[Route]| r.partition_point(|x| key(x) == at);
            let (n, m) = (of_port(old), of_port(next));
            let same = old.get(..n) == next.get(..m);
            i += n;
            j += m;
            let (slot, port) = at;
            let stays = new.insert_ids.binary_search_by_key(&slot, |x| x.0).is_ok();
            if !same && stays {
                // Every one of them, also after one that sounds.
                sounds |= self.state_mut(slot).is_some_and(|s| {
                    let closes = s.node.as_mut().is_some_and(|n| n.close_port(port));
                    closes && !s.in_bypass
                });
            }
        }
    }

    /// Opens every insert's ports, after a swap before which
    /// [`Graph::close_changed`] ran. Runs between runs. // RT
    pub(crate) fn open_ports(&mut self) {
        for cell in self.inserts.iter_mut() {
            let state = cell.get_mut().as_mut();
            if let Some(node) = state.and_then(|s| s.node.as_mut()) {
                node.open_ports();
            }
        }
    }

    /// Moves adopted inserts out of `old` (the graph this one replaces) and,
    /// when both have the same shape and block size, swaps in `old`'s node
    /// state (buffers and delay lines). Runs between runs. // RT
    pub(crate) fn adopt_from(&mut self, old: &mut Graph) {
        for (new, prev, line) in self.adopt.iter_mut() {
            let mut taken = old.inserts.get_mut(*prev).and_then(|c| c.get_mut().take());
            if let Some(st) = taken.as_mut() {
                // The spec latency changed: use the line `build` allocated
                // (a swap, so nothing is freed here; the old line goes with
                // this graph's `adopt`).
                if st.node.is_some() && st.bypass.delay() != line.delay() {
                    std::mem::swap(&mut st.bypass, line);
                    st.in_bypass = false;
                }
            }
            self.exact_wraps |= taken.as_ref().is_some_and(|s| s.exact_wraps);
            if let Some(cell) = self.inserts.get_mut(*new) {
                *cell.get_mut() = taken;
            }
        }
        if self.shape == old.shape
            && self.max_frames == old.max_frames
            && self.nodes.len() == old.nodes.len()
        {
            std::mem::swap(&mut self.nodes, &mut old.nodes);
        }
        // Automation overrides carry over while their static values stay
        // (Plan 4d Ruling 13).
        if self.controls.adopt(&old.controls) {
            self.commit_controls(false);
        }
    }

    /// Reallocates node buffers for blocks of up to `max_frames` (the
    /// renderer calls this from `Renderer::prepare`). Not RT.
    pub fn prepare(&mut self, max_frames: u32) {
        for c in self.nodes.iter_mut() {
            c.get_mut().resize(max_frames);
        }
        self.max_frames = max_frames;
    }

    /// Writes master's output (silence when it is muted) into frames
    /// `offset..offset + frames` of channels 0–1 of `out`, which the caller
    /// zeroed. Call only after a completed run. // RT
    pub(crate) fn write_master(&self, out: &mut [&mut [f32]], offset: usize, frames: u32) {
        let audible = matches!(
            self.defs.get(self.master),
            Some(NodeDef::Strip { audible: true, .. })
        );
        let Some(cell) = self.nodes.get(self.master) else {
            return;
        };
        if !audible {
            return;
        }
        // SAFETY: the caller calls this only after `Exec::run` returned
        // `Done` (`remaining == 0`, read with `Acquire`, so every node's
        // writes are visible) and before it starts another run; threads still
        // leaving the job touch only the queue and the atomic counters, never
        // node state.
        let st = unsafe { &*cell.get() };
        let n = frames as usize;
        for (ch, src) in out.iter_mut().zip([&st.post.left, &st.post.right]) {
            if let (Some(d), Some(s)) = (ch.get_mut(offset..offset + n), src.get(..n)) {
                d.copy_from_slice(s);
            }
        }
    }
}

impl Graph {
    /// Copies frames `0..frames` of `node`'s post-fader output into the
    /// slices, as `copy_strip` does. // RT
    pub(crate) fn copy_strip_post(
        &self,
        node: usize,
        left: &mut [f32],
        right: &mut [f32],
        frames: u32,
    ) {
        self.copy_strip(node, |st| &st.post, left, right, frames);
    }

    /// Copies frames `0..frames` of `node`'s signal after its inserts and
    /// before its fader into the slices, as `copy_strip` does. // RT
    pub(crate) fn copy_strip_pre(
        &self,
        node: usize,
        left: &mut [f32],
        right: &mut [f32],
        frames: u32,
    ) {
        self.copy_strip(node, |st| &st.pre, left, right, frames);
    }

    /// Copies frames `0..frames` of the buffer `of` picks from `node`'s
    /// state into the slices (after a completed run, before the next; the
    /// `write_master` protocol). Zeros for a node that is not a
    /// strip. // RT
    fn copy_strip(
        &self,
        node: usize,
        of: impl Fn(&NodeState) -> &StereoBuf,
        left: &mut [f32],
        right: &mut [f32],
        frames: u32,
    ) {
        let n = frames as usize;
        let is_strip = matches!(self.defs.get(node), Some(NodeDef::Strip { .. }));
        let cell = self.nodes.get(node).filter(|_| is_strip);
        let Some(cell) = cell else {
            for d in [left, right] {
                if let Some(d) = d.get_mut(..n) {
                    d.fill(0.0);
                }
            }
            return;
        };
        // SAFETY: as in `write_master`: the caller calls this only after
        // `Exec::run` returned `Done` (`remaining == 0`, read with
        // `Acquire`, so every node's writes are visible) and before it
        // starts another run; threads still leaving the job touch only the
        // queue and the atomic counters, never node state.
        let buf = of(unsafe { &*cell.get() });
        for (d, src) in [left, right].into_iter().zip([&buf.left, &buf.right]) {
            match (d.get_mut(..n), src.get(..n)) {
                (Some(d), Some(s)) => d.copy_from_slice(s),
                (Some(d), None) => d.fill(0.0),
                _ => {}
            }
        }
    }

    /// `node`'s `audible` as the last commit left it (false for a
    /// non-strip node). // RT
    pub(crate) fn node_audible(&self, node: usize) -> bool {
        matches!(
            self.defs.get(node),
            Some(NodeDef::Strip { audible: true, .. })
        )
    }
}

/// Silences the ports of an insert that did not run, or not well: what they
/// hold is another block's. // RT
fn clear_ports(ports: &mut [PortBuf], frames: u32) {
    for p in ports {
        p.buf.clear(frames);
    }
}

/// Runs one insert with the fault rule of spec §7, and takes its `ports`
/// that have an edge, which are `mask`. A port that is faulty counts as the
/// insert's own sound does. // RT
#[allow(clippy::too_many_arguments)]
fn run_insert(
    ins: &mut InsertState,
    bypass: bool,
    frames: u32,
    io: &mut StereoBuf,
    sc: Option<&StereoBuf>,
    (ports, mask): (&mut [PortBuf], u8),
    shared: &Shared,
    info: &BlockInfo,
) {
    if bypass || ins.faulted {
        if let Some(node) = ins.node.as_mut() {
            node.skipped();
        }
        if !ins.in_bypass {
            ins.bypass.clear();
            ins.in_bypass = true;
        }
        ins.bypass.process_buf(io, frames);
        clear_ports(ports, frames);
        return;
    }
    ins.in_bypass = false;
    let Some(node) = ins.node.as_mut() else {
        clear_ports(ports, frames);
        return;
    };
    // Every time, and before the block: a skipped insert may have let go of
    // its ports, and being given them empties them.
    if mask | ins.ports != 0 {
        node.set_ports(mask);
        ins.ports = mask;
    }
    let status = node.process_block(frames, io, sc, info);
    let mut bad = status == ProcessStatus::Error || dsp::is_faulty(io, frames);
    if !bad {
        for p in ports.iter_mut() {
            if node.read_port(p.port, &mut p.buf, frames as usize) {
                bad |= dsp::is_faulty(&p.buf, frames);
            } else {
                p.buf.clear(frames);
            }
        }
    }
    if bad {
        io.clear(frames);
        clear_ports(ports, frames);
        ins.bad_run = ins.bad_run.saturating_add(1);
        if ins.bad_run >= FAULT_LIMIT {
            ins.faulted = true;
            node.reset();
            shared.report_plugin_fault(ins.instance);
        }
    } else {
        ins.bad_run = 0;
    }
}

/// Renders node `i`. // RT
///
/// # Safety
/// `i` was popped from `g.queue` in the current run by the calling thread,
/// and `sinks` are that run's sinks, which the owner does not touch until
/// the run is finished (module protocol).
unsafe fn render_node(
    g: &Graph,
    sinks: &SinkTable,
    shared: &Shared,
    frames: u32,
    info: &BlockInfo,
    regions: &RegionRun,
    i: usize,
) {
    let (Some(def), Some(cell)) = (g.defs.get(i), g.nodes.get(i)) else {
        return;
    };
    // SAFETY: a node is pushed once per run (as a source, or by the thread
    // that took its pending count to zero) and this thread popped `i`, so
    // no other thread renders it; its predecessors are finished and never
    // read `i`, its successors are not yet pushed, and the owner touches no
    // node state during a run. Hence this is the only reference to node `i`.
    let st = unsafe { &mut *cell.get() };
    match def {
        NodeDef::Instrument { target } => {
            // SAFETY: `Graph::build` gives each target to at most one node,
            // so this thread (which popped `i`) is the only one using this
            // sink during the run; the owner only reaches sinks through
            // `&mut SinkTable` between runs.
            let sink = sinks.cells.get(*target).map(|c| unsafe { &mut *c.get() });
            match sink {
                Some(Some(Sink::Instrument(node))) => {
                    node.render_outputs(frames, &mut st.outs, info);
                    if let Some(id) = node.take_fault() {
                        shared.report_plugin_fault(Some(id));
                    }
                }
                _ => {
                    for o in st.outs.iter_mut() {
                        o.clear(frames);
                    }
                }
            }
        }
        NodeDef::Regions { path, lead } => {
            st.live = regions.is_live(*path, *lead).then_some((i, *lead));
            let NodeState { outs, scratch, .. } = st;
            if let Some(out) = outs.first_mut() {
                regions.render(*path, *lead, frames, out, scratch);
            }
        }
        NodeDef::Strip {
            inputs,
            inserts,
            gain_l,
            gain_r,
            start_l,
            start_r,
            audible,
            meter,
        } => {
            st.pre.clear(frames);
            st.live = None;
            let mut own = false;
            for (k, inp) in g
                .inputs
                .get(inputs.clone())
                .unwrap_or(&[])
                .iter()
                .enumerate()
            {
                // SAFETY: `build` drops self-edges, so `inp.from != i`.
                // Node `inp.from` is a predecessor of `i`: it completed and
                // decremented `pending[i]` (`AcqRel`) before `i` was pushed,
                // and the queue's push/pop synchronise, so its writes are
                // visible; it is not rendered again in this run, so only
                // shared references to it exist.
                let Some(src) = g.nodes.get(inp.from).map(|c| unsafe { &*c.get() }) else {
                    continue;
                };
                if let Some(live) = src.live.filter(|_| carries(g, inp)) {
                    // This strip's own input before one that comes from
                    // another strip.
                    let is_own = matches!(g.defs.get(inp.from), Some(NodeDef::Regions { .. }));
                    let first = st.live.is_none_or(|(node, _)| live.0 < node);
                    if (is_own && !own) || (is_own == own && first) {
                        st.live = Some(live);
                    }
                    own |= is_own;
                }
                let buf = tap_buf(g, src, inp);
                match st.delays.get_mut(k) {
                    Some(d) if d.delay() > 0 => {
                        dsp::copy(&mut st.scratch, buf, frames);
                        d.process_buf(&mut st.scratch, frames);
                        dsp::mix_into_ramp(&mut st.pre, &st.scratch, inp.start, inp.gain, frames);
                    }
                    _ => dsp::mix_into_ramp(&mut st.pre, buf, inp.start, inp.gain, frames),
                }
            }
            let live_lead = st.live.map_or(0, |(_, lead)| lead);
            for (k, idx) in inserts.clone().enumerate() {
                let (Some(idef), Some(icell)) = (g.insert_defs.get(idx), g.inserts.get(idx)) else {
                    continue;
                };
                let ports = st.ports.get_mut(idef.ports.clone()).unwrap_or_default();
                // SAFETY: `build` gives every insert index to exactly one
                // strip's `inserts` range, so insert `idx` is touched only
                // while strip `i` renders, by this thread alone (as above).
                let Some(ins) = (unsafe { &mut *icell.get() }).as_mut() else {
                    clear_ports(ports, frames);
                    continue;
                };
                let sc = match &idef.sidechain {
                    Some(x) => {
                        st.sc.clear(frames);
                        // SAFETY: as for inputs: `build` drops self
                        // sidechains, and `x.from` is a finished predecessor
                        // of `i` (its sidechain edge counts in `pending`).
                        if let Some(src) = g.nodes.get(x.from).map(|c| unsafe { &*c.get() }) {
                            let buf = tap_buf(g, src, x);
                            dsp::mix_into(&mut st.sc, buf, x.gain, frames);
                        }
                        if let Some(d) = st.sc_delays.get_mut(k) {
                            d.process_buf(&mut st.sc, frames);
                        }
                        Some(&st.sc)
                    }
                    None => None,
                };
                let info = &BlockInfo {
                    arrival: idef.arrival,
                    live_lead,
                    ..*info
                };
                let ports = (ports, idef.port_mask);
                run_insert(
                    ins,
                    idef.bypass,
                    frames,
                    &mut st.pre,
                    sc,
                    ports,
                    shared,
                    info,
                );
            }
            dsp::copy(&mut st.post, &st.pre, frames);
            dsp::scale_ramp(
                &mut st.post,
                (*start_l, *start_r),
                (*gain_l, *gain_r),
                frames,
            );
            // `audible` follows the mute read at the main edge's arrival
            // (plan 5e-1 Ruling 5) while the meter measures at this
            // strip's output: on a delayed strip it blanks up to that
            // edge's delay late (visual only; Task 4 review M5).
            if *audible {
                let (l, r) = dsp::peaks(&st.post, frames);
                if let Some(m) = shared.meter(*meter) {
                    m.hold(l, r);
                }
            }
        }
    }
}

/// One block's work, published to workers while it runs.
pub(crate) struct Job {
    graph: *const Graph,
    sinks: *const SinkTable,
    shared: *const Shared,
    pool: Option<*const PoolShared>,
    frames: u32,
    info: BlockInfo,
    regions: RegionRun,
}

// SAFETY: the pointees (`Graph`, `SinkTable`, `Shared`, `PoolShared`) are
// all `Sync`, and the pointers are dereferenced only under the contracts of
// `step` and `remaining`, which keep the pointees alive and unchanged while
// any thread uses the job.
unsafe impl Send for Job {}
// SAFETY: as for `Send`; `Job` has no interior mutability, so shared use
// from several threads only reads its fields.
unsafe impl Sync for Job {}

impl Job {
    fn empty() -> Job {
        Job {
            graph: std::ptr::null(),
            sinks: std::ptr::null(),
            shared: std::ptr::null(),
            pool: None,
            frames: 0,
            info: BlockInfo::default(),
            regions: RegionRun::NONE,
        }
    }

    /// Renders one ready node and completes it; false when the queue was
    /// empty. // RT
    ///
    /// # Safety
    /// The job belongs to the run in flight: `Exec::run` filled it with
    /// pointers to that run's graph, sinks and shared state, and either the
    /// caller is that `Exec`'s owner (before `try_finish` succeeds) or a
    /// worker that saw it published (and counts in `in_job`). Those pointees
    /// stay alive and the owner does not touch them mutably until then.
    pub(crate) unsafe fn step(&self) -> bool {
        // SAFETY: the caller's contract makes all three pointers valid for
        // shared use for the duration of this call.
        let (g, sinks, shared) = unsafe { (&*self.graph, &*self.sinks, &*self.shared) };
        let Some(i) = g.queue.pop() else {
            return false;
        };
        // SAFETY: this thread popped `i` from this run's queue just above,
        // and `sinks` are this run's sinks (caller's contract).
        unsafe { render_node(g, sinks, shared, self.frames, &self.info, &self.regions, i) };
        let mut ready = 0u32;
        for &s in g.succ.get(i).map(|v| &**v).unwrap_or(&[]) {
            if let Some(p) = g.pending.get(s) {
                if p.fetch_sub(1, Ordering::AcqRel) == 1 {
                    let _ = g.queue.push(s);
                    ready += 1;
                }
            }
        }
        if ready > 1 {
            if let Some(pool) = self.pool {
                // SAFETY: `pool` points into the `Arc<PoolShared>` the
                // publishing `Exec` holds; `Exec` drops that `Arc` only after
                // `wait_idle`, i.e. after every thread left this job.
                unsafe { &*pool }.wake(ready - 1);
            }
        }
        g.remaining.fetch_sub(1, Ordering::AcqRel);
        true
    }

    /// Nodes of this run not yet completed. // RT
    ///
    /// # Safety
    /// As for [`Job::step`]; an empty job (null graph) is always fine.
    pub(crate) unsafe fn remaining(&self) -> u32 {
        if self.graph.is_null() {
            return 0;
        }
        // SAFETY: the caller's contract keeps the graph alive for this call.
        unsafe { &*self.graph }.remaining.load(Ordering::Acquire)
    }
}

/// What a run did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RunResult {
    /// Every node completed; master's output is ready.
    Done,
    /// The deadline passed first; nodes still running finish in the
    /// background.
    Missed,
}

/// The executor, owned by a renderer or a [`Runner`].
///
/// The published [`Job`] lives in its own heap allocation that `Exec` only
/// reaches through a raw pointer, so borrowing the `Exec` mutably (to call
/// `try_finish` while stragglers of a missed run still read the job) never
/// asserts unique access to memory the workers read. Dropping an `Exec`
/// waits for a run in flight, so it must be dropped before that run's
/// graph, sinks and shared state.
pub(crate) struct Exec {
    pool: Option<Arc<PoolShared>>,
    /// From `Box::into_raw`; freed in `Drop` once no run is in flight.
    job: NonNull<Job>,
    running: bool,
}

// SAFETY: `job` is owned by this `Exec` (a leaked box) and its pointers are
// only dereferenced under the module protocol; moving an `Exec` between
// threads (a renderer handed to or back from the audio thread) does not
// move what they point at.
unsafe impl Send for Exec {}

impl Exec {
    pub(crate) fn new(pool: Option<Arc<PoolShared>>) -> Box<Exec> {
        Box::new(Exec {
            pool,
            job: NonNull::from(Box::leak(Box::new(Job::empty()))),
            running: false,
        })
    }

    /// The job, read-only. // RT
    fn job(&self) -> &Job {
        // SAFETY: `job` came from `Box::leak` and is freed only in `Drop`;
        // `run` writes it only while no run is in flight, when no reference
        // from `job()` is alive (it borrows `self`) and no worker holds it.
        unsafe { self.job.as_ref() }
    }

    /// True when no run is in flight, finishing a completed one. Nodes
    /// still pending (a missed deadline) give false at once; when every
    /// node is done but a worker is still leaving the job, this spins until
    /// it has left or `until` passes (`None`: no limit). // RT
    pub(crate) fn try_finish(&mut self, until: Option<Instant>) -> bool {
        if !self.running {
            return true;
        }
        // SAFETY: `running` means the job is the run in flight, and the owner
        // keeps that run's graph alive until this returns true (the job
        // contract of `Job::step`).
        if unsafe { self.job().remaining() } != 0 {
            return false;
        }
        if let Some(p) = &self.pool {
            if !p.retire_job(until) {
                return false;
            }
        }
        self.running = false;
        true
    }

    /// Blocks until no run is in flight. Not RT.
    pub(crate) fn wait_idle(&mut self) {
        while !self.try_finish(None) {
            std::thread::sleep(Duration::from_micros(200));
        }
    }

    /// Renders `g` for one block. Call only after `try_finish` returned
    /// true. With a deadline, returns `Missed` once it passes with nodes
    /// still pending; `Done` may leave a worker still leaving the job, which
    /// the next `try_finish` waits for. // RT
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn run(
        &mut self,
        g: &Graph,
        sinks: &SinkTable,
        shared: &Shared,
        frames: u32,
        info: BlockInfo,
        regions: RegionRun,
        deadline: Option<Instant>,
    ) -> RunResult {
        // Never reset counters or the queue under a run still in flight.
        if !self.try_finish(deadline) {
            return RunResult::Missed;
        }
        for (p, d) in g.pending.iter().zip(g.indegree.iter()) {
            p.store(*d, Ordering::Relaxed);
        }
        g.remaining.store(
            u32::try_from(g.defs.len()).unwrap_or(u32::MAX),
            Ordering::Relaxed,
        );
        while g.queue.pop().is_some() {}
        for &s in g.sources.iter() {
            let _ = g.queue.push(s);
        }
        let pool = self.pool.as_deref().filter(|p| p.active());
        // SAFETY: no run is in flight (`try_finish` returned true above), so
        // no worker holds the job and the pool's pointer to it is null; this
        // is the only access to the job's memory until it is published.
        unsafe {
            *self.job.as_ptr() = Job {
                graph: g,
                sinks,
                shared,
                pool: pool.map(|p| p as *const PoolShared),
                frames,
                info,
                regions,
            };
        }
        self.running = true;
        let helps = pool.is_none_or(PoolShared::callback_helps);
        if let Some(p) = pool {
            p.publish(self.job.as_ptr(), g.sources.len());
        }
        let job = self.job();
        loop {
            // SAFETY: this thread filled the job with pointers to `g`,
            // `sinks` and `shared`, borrowed for this call; after it returns
            // the owner keeps them alive and unchanged until `try_finish`
            // succeeds.
            if helps && unsafe { job.step() } {
                continue;
            }
            // SAFETY: as above.
            if unsafe { job.remaining() } == 0 {
                break;
            }
            if deadline.is_some_and(|d| Instant::now() >= d) {
                return RunResult::Missed;
            }
            std::hint::spin_loop();
        }
        let _ = self.try_finish(deadline);
        RunResult::Done
    }
}

impl Drop for Exec {
    fn drop(&mut self) {
        // Workers may still read the job of a missed run; free it only once
        // they have left.
        self.wait_idle();
        // SAFETY: `job` came from `Box::leak` in `new` and no run is in
        // flight, so nothing else points at it.
        drop(unsafe { Box::from_raw(self.job.as_ptr()) });
    }
}

/// Runs a graph without a renderer or schedule: the harness for graph
/// tests and benchmarks. `block` drives exactly the renderer's executor.
pub struct Runner {
    exec: Box<Exec>,
    graph: Box<Graph>,
    sinks: Box<SinkTable>,
    shared: Arc<Shared>,
    pool: Option<Pool>,
    deadline: Option<Duration>,
    /// Audio for `Regions` nodes, the reader and the next block's frame.
    regions: Option<(Arc<AudioSchedule>, Box<StreamReader>, u64)>,
    /// What `Regions` nodes monitor, with a silent input.
    monitor: (Box<InputCopy>, Box<[MonitorRoute]>),
}

impl Runner {
    /// Everything on the calling thread (`W = 0`).
    pub fn serial(graph: Graph) -> Runner {
        Runner {
            exec: Exec::new(None),
            graph: Box::new(graph),
            sinks: Box::default(),
            shared: Arc::new(Shared::default()),
            pool: None,
            deadline: None,
            regions: None,
            monitor: (Box::new(InputCopy::new(0, 0)), Box::default()),
        }
    }

    /// The calling thread plus `workers` pool threads from `platform`.
    pub fn parallel(
        graph: Graph,
        workers: usize,
        platform: Arc<dyn RtPlatform>,
    ) -> Result<Runner, EngineError> {
        let shared = Arc::new(Shared::default());
        let pool = Pool::new(workers, platform, Arc::clone(&shared))?;
        Ok(Runner {
            exec: Exec::new(Some(pool.handle())),
            graph: Box::new(graph),
            sinks: Box::default(),
            shared,
            pool: Some(pool),
            deadline: None,
            regions: None,
            monitor: (Box::new(InputCopy::new(0, 0)), Box::default()),
        })
    }

    /// Faults, meters and counters.
    pub fn shared(&self) -> &Shared {
        &self.shared
    }

    /// The instrument sinks (install test instruments here).
    pub fn sinks_mut(&mut self) -> &mut SinkTable {
        self.exec.wait_idle();
        &mut self.sinks
    }

    /// Each block must finish within `d` of its start.
    pub fn set_deadline(&mut self, d: Option<Duration>) {
        self.deadline = d;
    }

    /// Whether the calling thread renders nodes too (default yes).
    pub fn set_callback_helps(&self, on: bool) {
        if let Some(p) = &self.pool {
            p.set_callback_helps(on);
        }
    }

    /// The graph, between blocks (tests drive automation through it).
    pub fn graph_mut(&mut self) -> &mut Graph {
        self.exec.wait_idle();
        &mut self.graph
    }

    /// Plays `audio` through `reader` from schedule frame `frame`; every
    /// `block` advances the frame (graph tests of the Regions node).
    pub fn set_regions(&mut self, audio: Arc<AudioSchedule>, reader: StreamReader, frame: u64) {
        self.exec.wait_idle();
        self.regions = Some((audio, Box::new(reader), frame));
    }

    /// `Regions` nodes monitor `routes`, whose input is silent.
    pub fn set_monitor(&mut self, routes: Vec<MonitorRoute>) {
        self.exec.wait_idle();
        self.monitor.1 = routes.into_boxed_slice();
    }

    /// Hands the workers a new real-time environment.
    pub fn set_env(&self, env: RtEnv) {
        if let Some(p) = &self.pool {
            p.set_env(env);
        }
    }

    /// Renders one block into `left`/`right` (zeroed first); false when it
    /// is silent because the deadline was missed or stragglers still run.
    pub fn block(&mut self, frames: u32, left: &mut [f32], right: &mut [f32]) -> bool {
        left.fill(0.0);
        right.fill(0.0);
        let deadline = self.deadline.map(|d| Instant::now() + d);
        if !self.exec.try_finish(deadline) {
            return false;
        }
        let regions = match &mut self.regions {
            Some((audio, reader, frame)) => {
                reader.begin_block(*frame);
                // SAFETY: `audio` and `reader` live in `self` (an `Arc` and
                // a `Box`, so their addresses are stable) until the next
                // `set_regions` or drop, both of which wait for the run.
                let r = unsafe { RegionRun::new(audio, reader, *frame, true, false, false) };
                *frame += u64::from(frames);
                r
            }
            None => RegionRun::NONE,
        };
        let (input, routes) = &self.monitor;
        // SAFETY: both are boxed and change only in `set_monitor`, which
        // waits for the run, as dropping `self` does.
        let regions = unsafe { regions.with_monitor(input, routes, 0, false, None) };
        match self.exec.run(
            &self.graph,
            &self.sinks,
            &self.shared,
            frames,
            BlockInfo::default(),
            regions,
            deadline,
        ) {
            RunResult::Done => {
                self.graph.write_master(&mut [left, right], 0, frames);
                true
            }
            RunResult::Missed => false,
        }
    }

    /// Renders `total` frames in blocks cycling through `sizes` (clamped to
    /// the graph's block size); returns both channels.
    pub fn render(&mut self, total: usize, sizes: &[u32]) -> (Vec<f32>, Vec<f32>) {
        let max = self.graph.max_frames().max(1) as usize;
        let (mut l, mut r) = (vec![0.0f32; max], vec![0.0f32; max]);
        let (mut out_l, mut out_r) = (Vec::with_capacity(total), Vec::with_capacity(total));
        let mut k = 0usize;
        while out_l.len() < total {
            let size = sizes.get(k % sizes.len().max(1)).copied().unwrap_or(64) as usize;
            k += 1;
            let n = size.clamp(1, max).min(total - out_l.len());
            let (Some(bl), Some(br)) = (l.get_mut(..n), r.get_mut(..n)) else {
                break;
            };
            self.block(u32::try_from(n).unwrap_or(1), bl, br);
            out_l.extend_from_slice(bl);
            out_r.extend_from_slice(br);
        }
        (out_l, out_r)
    }

    /// Swaps in `graph`, which adopts from the current one (as a renderer
    /// does on `SetGraph`); returns the old graph.
    pub fn replace_graph(&mut self, mut graph: Graph) -> Graph {
        self.exec.wait_idle();
        graph.adopt_from(&mut self.graph);
        std::mem::replace(&mut *self.graph, graph)
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        self.exec.wait_idle();
    }
}
