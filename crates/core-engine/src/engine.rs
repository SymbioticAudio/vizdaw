//! The control handle (non-RT): compiles documents and mixer graphs, sends
//! commands to the renderer and reads what it publishes.

use crate::backend::MidiPortInfo;
use crate::error::{BackendError, EngineError};
use crate::graph::mixer::mixer_spec;
use crate::graph::{
    EffectNode, Graph, GraphReport, InsertFactory, InsertInit, InstrumentFeed, NoInserts, NodeSpec,
    PlanError, plan_capped,
};
use crate::midi1::{Midi1Msg, note_on_velocity, release_velocity};
use crate::pool::{Pool, RtEnv, RtPlatform, StdPlatform};
use crate::render::{
    CMD_CAPACITY, Counters, DspLoad, EngineCmd, Faults, RETIRE_CAPACITY, RenderConfig, Renderer,
    Retired, Shared, Sink,
};
use crate::schedule::targets::kinds_for;
use crate::schedule::{
    BuiltinRoute, CompileOptions, CompileReport, MAX_TARGETS, PlayOnly, TargetIdx, TargetKind,
    TargetTable, TempoTable, compile,
};
use crate::transport::{PlayEnd, PlayState};
use core_media::stream::{DiskMode, MediaFile, StreamConfig, StreamWaiter, Streamer};
use core_model::document::{DestKind, Document};
use core_model::ids::{DestId, LaneId, MediaId, PluginInstanceId, SeqId, StripId};
use core_model::mixer::{PluginFormat, PluginSlot};
use core_model::mpe::MpeConfig;
use core_model::time::Tick;
use rtrb::{Producer, RingBuffer};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

/// Creates sinks for new targets (control thread).
pub trait SinkFactory: Send {
    /// MIDI destinations that exist now.
    fn ports(&self) -> Vec<MidiPortInfo>;
    /// Creates the sink of target `target` (the index the engine gives
    /// it) at the stream's rate and block size.
    fn make(
        &mut self,
        target: TargetIdx,
        kind: &TargetKind,
        sample_rate: f64,
        max_frames: u32,
    ) -> Result<Sink, BackendError>;
}

/// Engine settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EngineConfig {
    /// Stream sample rate.
    pub sample_rate: f64,
    /// Largest block the renderer accepts.
    pub max_frames: u32,
    /// Added to MIDI-out timestamps (CLI `--midi-offset-ms`).
    pub midi_offset_ns: i64,
    /// Where `builtin:synth` destinations play.
    pub route: BuiltinRoute,
    /// Render worker threads besides the callback thread (0–15; Plan
    /// Ruling 20).
    pub workers: usize,
    /// Fraction of a block the graph may take (Plan Ruling 18); `None`
    /// waits (offline).
    pub deadline: Option<f64>,
    /// Who runs disk passes (tests: Manual, serviced between blocks).
    pub disk: DiskMode,
    /// Streaming sizes (spec §5.5).
    pub stream: StreamConfig,
    /// `Regions` nodes read ahead instead of being delayed (plan 5d-1
    /// Ruling 2); tests turn it off to compare.
    pub region_leads: bool,
    /// Measure master's loudness while playing ([`Engine::loudness`]).
    pub loudness: bool,
}

/// How long Play waits for the disk at most (spec §5.5).
pub const LOCATE_WAIT: Duration = Duration::from_millis(250);

impl EngineConfig {
    /// Defaults: 4096-frame blocks, no MIDI offset, built-in routing, no
    /// workers, no deadline.
    pub fn new(sample_rate: f64) -> EngineConfig {
        EngineConfig {
            sample_rate,
            max_frames: crate::backend::MAX_FRAMES,
            midi_offset_ns: 0,
            route: BuiltinRoute::Builtin,
            workers: 0,
            deadline: None,
            disk: DiskMode::Thread,
            stream: StreamConfig::default(),
            region_leads: true,
            loudness: false,
        }
    }
}

/// A Play between [`Engine::begin_play`] and [`Engine::finish_play`].
#[derive(Debug)]
#[must_use = "a Play is sent by `Engine::finish_play`"]
pub struct PendingPlay {
    /// Where to wait for the disk (`None`: no wait).
    wait: Option<(StreamWaiter, u64)>,
    end: PlayEnd<Tick>,
    /// The count-in to play before rolling (plan 5d-1 Ruling 7).
    count_in: Option<crate::count_in::CountIn>,
    /// Its clicks played before a device rebuild (plan release-fixes
    /// Task 1).
    count_in_done: u32,
}

impl PendingPlay {
    /// Waits up to [`LOCATE_WAIT`] for the disk at the frame Play starts
    /// from (spec §5.5); after that, playing rolls anyway. Needs no lock.
    pub fn wait(&self) {
        if let Some((w, at)) = &self.wait {
            let _ = w.wait_ready(*at, LOCATE_WAIT);
        }
    }

    /// True when [`PendingPlay::wait`] may wait at all.
    pub fn waits(&self) -> bool {
        self.wait.is_some()
    }

    /// Plays `c` before rolling (Record's count-in, plan 5d-1 Ruling 7).
    pub fn set_count_in(&mut self, c: Option<crate::count_in::CountIn>) {
        self.count_in = c;
        self.count_in_done = 0;
    }

    /// A count-in resumed after `done` clicks (plan release-fixes Task 1).
    pub fn resume_count_in(&mut self, c: crate::count_in::CountIn, done: u32) {
        self.count_in = Some(c);
        self.count_in_done = done;
    }
}

/// One strip's peaks since the last read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StripMeter {
    /// The strip.
    pub strip: StripId,
    /// Left peak (linear).
    pub peak_l: f32,
    /// Right peak (linear).
    pub peak_r: f32,
}

/// An insert instance in the last published graph. An instance is reused
/// only for a slot with the same ID and the same plugin (format + id).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Live {
    index: usize,
    latency: u32,
    format: PluginFormat,
    plugin: String,
    /// The block size it was made for.
    max_frames: u32,
}

impl Live {
    /// True when this instance may keep serving `slot` with blocks of up
    /// to `max_frames`.
    fn serves(&self, slot: &PluginSlot, max_frames: u32) -> bool {
        self.format == slot.plugin.format
            && self.plugin == slot.plugin.id
            && self.max_frames >= max_frames
    }
}

/// What the engine knows about a target's sink.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct SinkInfo {
    /// Instrument latency (`None`: not an instrument sink).
    latency: Option<u32>,
    /// Instrument outputs.
    outputs: u16,
    /// The block size the sink was made for.
    max_frames: u32,
}

/// The control handle.
pub struct Engine {
    cfg: EngineConfig,
    cmds: Producer<EngineCmd>,
    shared: Arc<Shared>,
    targets: TargetTable,
    /// Per destination, the loaded targets it plays on, resolved at each
    /// load so `send_now` and `take_midi_activity` never list ports (plan
    /// 5g-1b).
    dest_targets: BTreeMap<DestId, Vec<TargetIdx>>,
    /// The external MPE destinations of the last load: endpoint, group
    /// and setting (final review m3: one removed or moved to another
    /// endpoint turns its old device's zone off).
    mpe_dests: BTreeMap<DestId, (String, u8, core_model::mpe::MpeConfig)>,
    factory: Box<dyn SinkFactory>,
    inserts: Box<dyn InsertFactory>,
    tempo: Option<TempoTable>,
    length_frames: u64,
    loop_range: Option<(u64, u64)>,
    /// The default loop (the sequence's loop range, else bar 1 to the
    /// end) is on: loads re-send it.
    default_loop: bool,
    /// Each target's sink.
    sinks: [SinkInfo; MAX_TARGETS],
    /// Instances to recreate at the next load (`Engine::restart_instance`).
    restart: BTreeSet<PluginInstanceId>,
    /// Targets were released and no load has published a schedule and a
    /// graph since: the published ones may still name them.
    release_unpublished: bool,
    /// The target the installed measurement plays: never released (plan
    /// 5d-1 Ruling 23).
    measure_target: Option<TargetIdx>,
    /// Insert instances in the last published graph, by ID.
    live: BTreeMap<PluginInstanceId, Live>,
    /// Inserts made for a graph that could not be planned: kept for the
    /// next load instead of being dropped, so a refused graph does not send
    /// every new plugin back to its host (which would activate it again and
    /// ask for the same load).
    spare: BTreeMap<PluginInstanceId, (Box<dyn EffectNode>, Live)>,
    /// Meter cell of every strip of the last published graph, by strip
    /// (cells are keyed by strip, not node, so a structural edit never
    /// moves a strip's peaks to another strip).
    meter_slots: BTreeMap<StripId, usize>,
    /// Master's loudness, when it is measured.
    loudness: Option<Arc<crate::loudness::LoudnessCells>>,
    /// The automation overrides of the last published graph.
    overrides: Option<Arc<crate::graph::OverrideSnapshot>>,
    /// Overrides another engine held, for the next published graph.
    seed: Option<Arc<crate::graph::OverrideSnapshot>>,
    /// Latency of the last published graph.
    latency: u64,
    collector_stop: Arc<AtomicBool>,
    collector_paused: Arc<AtomicBool>,
    collector: Option<JoinHandle<()>>,
    pool: Option<Pool>,
    /// The disk streamer (5a).
    streamer: Streamer,
    /// Media the streamer may read; the rest compile as offline.
    online: BTreeSet<MediaId>,
    /// Where the last Locate put the transport (Play waits for the disk
    /// there; the published position may not have caught up).
    located: Option<u64>,
    /// The loop the renderer plays outside Play Selection, or `None`.
    active_loop: Option<(u64, u64)>,
    /// Play Selection or an open-ended pass is playing (as commanded: set
    /// by every Play, cleared by `stop`): the transport ignores the loop,
    /// so the streamer gets none (see [`Engine::sync_stream_loop`]).
    unlooped: bool,
    /// The last transport command left playing (`play`/`play_until`, and
    /// no `stop` since), as this engine commanded it, not as the renderer
    /// has published yet.
    commanded_playing: bool,
    /// The count-in the last Play sent (plan release-fixes Task 1).
    count_in: Option<crate::count_in::CountIn>,
    /// The metronome's settings last asked for, and whether the renderer
    /// still has to be sent them (the command ring was full).
    click: (crate::metronome::ClickSpec, bool),
    /// A Stop or Locate was sent since the last Play: the next Play waits
    /// for the disk.
    moved_since_play: bool,
    /// The streamer's (underruns, late) counters at the last `faults`.
    stream_seen: (AtomicU64, AtomicU64),
    /// What lanes listen to (spec §6.6); resolved at every load.
    input_spec: crate::input::InputSpec,
    /// Feeds the renderer's MIDI input queue.
    midi_tx: crate::input::MidiSender,
    /// Feeds the renderer's gesture queue (plan 5e-1 Ruling 6).
    gesture_tx: crate::gesture::GestureSender,
    /// Commands sent so far (the gesture queue's order, Task 12 review m3).
    cmds_sent: Arc<AtomicU64>,
    /// Automation is suspended (spec §7.5); read by the next load.
    automation_suspended: bool,
    /// Bounce in Place's filter; read by the next load.
    play_only: Option<PlayOnly>,
    /// The routes last sent to the renderer: a load sends them only when
    /// they change, so a load still retires just a schedule and a graph.
    inputs_sent: crate::input::InputRoutes,
    /// The destinations whose return a lane records (spec §6.7): interned
    /// at every load, so a measurement can play them (plan 5c-2 Ruling 10).
    return_dests: Vec<DestId>,
    /// MCM reports from the renderer (plan 5g-2 Ruling 4).
    mpe_reports: rtrb::Consumer<(LaneId, Option<MpeConfig>)>,
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engine")
            .field("cfg", &self.cfg)
            .field("targets", &self.targets)
            .finish_non_exhaustive()
    }
}

impl Engine {
    /// Creates the control handle and its renderer, starts the collector
    /// thread that frees retired schedules and graphs every 10 ms and, with
    /// `cfg.workers > 0`, the portable worker pool. Fails when a thread
    /// cannot be started (ruling O24).
    pub fn new(
        cfg: EngineConfig,
        factory: Box<dyn SinkFactory>,
    ) -> Result<(Engine, Renderer), EngineError> {
        Engine::with_platform(cfg, factory, Arc::new(StdPlatform))
    }

    /// [`Engine::new`] with platform wakers and real-time promotion for the
    /// workers (`platform-macos` passes `MacRtPlatform`).
    pub fn with_platform(
        cfg: EngineConfig,
        factory: Box<dyn SinkFactory>,
        platform: Arc<dyn RtPlatform>,
    ) -> Result<(Engine, Renderer), EngineError> {
        Engine::with_spawner(cfg, factory, platform, |b, f| b.spawn(f))
    }

    /// [`Engine::with_platform`] with the collector's thread spawn injected
    /// (tests make it fail).
    fn with_spawner(
        cfg: EngineConfig,
        factory: Box<dyn SinkFactory>,
        platform: Arc<dyn RtPlatform>,
        spawn: impl FnOnce(
            std::thread::Builder,
            Box<dyn FnOnce() + Send + 'static>,
        ) -> std::io::Result<JoinHandle<()>>,
    ) -> Result<(Engine, Renderer), EngineError> {
        let (cmd_tx, cmd_rx) = RingBuffer::<EngineCmd>::new(CMD_CAPACITY);
        let (retire_tx, mut retire_rx) = RingBuffer::<Retired>::new(RETIRE_CAPACITY);
        let (mpe_tx, mpe_rx) = RingBuffer::new(crate::render::MPE_REPORT_CAPACITY);
        let shared = Arc::new(Shared::default());
        let collector_stop = Arc::new(AtomicBool::new(false));
        let collector_paused = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&collector_stop);
        let paused = Arc::clone(&collector_paused);
        let (tap, mut meter, loudness) = cfg
            .loudness
            .then(|| crate::loudness::loudness(cfg.sample_rate))
            .flatten()
            .map_or((None, None, None), |(t, m, c)| (Some(t), Some(m), Some(c)));
        const COLLECTOR: &str = "vizdaw-collector";
        let collector = spawn(
            std::thread::Builder::new().name(COLLECTOR.into()),
            Box::new(move || {
                loop {
                    while !paused.load(Ordering::Relaxed) {
                        let Ok(old) = retire_rx.pop() else {
                            break;
                        };
                        drop(old);
                    }
                    if let Some(m) = meter.as_mut() {
                        m.run();
                    }
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            }),
        )
        .map_err(|e| EngineError::Thread {
            name: COLLECTOR,
            reason: e.to_string(),
        })?;
        let workers = cfg.workers.min(MAX_WORKERS);
        let pool = if workers > 0 {
            Some(Pool::new(workers, platform, Arc::clone(&shared))?)
        } else {
            None
        };
        let (midi_tx, midi_rx) = crate::input::midi_queue();
        let cmds_sent = Arc::new(AtomicU64::new(0));
        let (gesture_tx, gesture_rx) = crate::gesture::gesture_queue(Arc::clone(&cmds_sent));
        let (streamer, reader) =
            Streamer::new(cfg.sample_rate, cfg.stream, cfg.disk).map_err(|e| {
                EngineError::Thread {
                    name: "vizdaw-disk",
                    reason: e.to_string(),
                }
            })?;
        let mut renderer = Renderer::new(
            RenderConfig {
                sample_rate: cfg.sample_rate,
                max_frames: cfg.max_frames,
                midi_offset_ns: cfg.midi_offset_ns,
                deadline: cfg.deadline,
            },
            cmd_rx,
            retire_tx,
            Arc::clone(&shared),
            pool.as_ref().map(Pool::handle),
            reader,
            midi_rx,
            gesture_rx,
            mpe_tx,
        );
        if let Some(t) = tap {
            renderer.set_loudness(t);
        }
        let engine = Engine {
            cfg,
            cmds: cmd_tx,
            shared,
            targets: TargetTable::new(),
            dest_targets: BTreeMap::new(),
            mpe_dests: BTreeMap::new(),
            factory,
            inserts: Box::new(NoInserts),
            tempo: None,
            length_frames: 0,
            loop_range: None,
            default_loop: false,
            sinks: [SinkInfo::default(); MAX_TARGETS],
            restart: BTreeSet::new(),
            release_unpublished: false,
            measure_target: None,
            live: BTreeMap::new(),
            spare: BTreeMap::new(),
            meter_slots: BTreeMap::new(),
            loudness,
            overrides: None,
            seed: None,
            latency: 0,
            collector_stop,
            collector_paused,
            collector: Some(collector),
            pool,
            streamer,
            online: BTreeSet::new(),
            located: None,
            active_loop: None,
            unlooped: false,
            commanded_playing: false,
            count_in: None,
            click: (crate::metronome::ClickSpec::OFF, false),
            moved_since_play: false,
            stream_seen: (AtomicU64::new(0), AtomicU64::new(0)),
            input_spec: crate::input::InputSpec::default(),
            midi_tx,
            gesture_tx,
            cmds_sent,
            automation_suspended: false,
            play_only: None,
            inputs_sent: crate::input::InputRoutes::default(),
            return_dests: Vec::new(),
            mpe_reports: mpe_rx,
        };
        Ok((engine, renderer))
    }

    /// Replaces the insert factory (default [`NoInserts`]; tests pass
    /// `TestInserts`, 3b the plugin hosts). Affects inserts created by later
    /// loads.
    pub fn set_insert_factory(&mut self, f: Box<dyn InsertFactory>) {
        self.inserts = f;
        // Spares came from the old factory.
        self.spare.clear();
    }

    /// Hands the render workers the device's period and workgroup (Plan
    /// Ruling 22); no-op without workers.
    pub fn set_rt_env(&self, env: RtEnv) {
        if let Some(p) = &self.pool {
            p.set_env(env);
        }
    }

    /// Whether the callback thread renders graph nodes too (diagnostic
    /// hook, Plan Ruling 19).
    pub fn set_callback_helps(&self, on: bool) {
        if let Some(p) = &self.pool {
            p.set_callback_helps(on);
        }
    }

    /// Graph nodes rendered by worker threads so far (diagnostic hook:
    /// tests use it to prove workers rendered).
    pub fn worker_steps(&self) -> u64 {
        self.pool.as_ref().map_or(0, |p| p.handle().worker_steps())
    }

    /// Graphs the renderer has swapped in so far (diagnostic hook).
    pub fn graphs_applied(&self) -> u64 {
        self.shared.graphs_applied()
    }

    /// Pauses or resumes freeing retired schedules and graphs (a diagnostic
    /// hook: tests use it to fill the retire ring).
    pub fn pause_collector(&self, paused: bool) {
        self.collector_paused.store(paused, Ordering::Relaxed);
    }

    /// Settings.
    pub fn config(&self) -> EngineConfig {
        self.cfg
    }

    /// The MIDI destinations this engine's sinks can play now: what a
    /// load resolves a destination's port against.
    pub fn ports(&self) -> Vec<MidiPortInfo> {
        self.factory.ports()
    }

    /// Targets created so far.
    pub fn targets(&self) -> &TargetTable {
        &self.targets
    }

    /// Whether automation is suspended (spec §7.5): the next
    /// [`Engine::load`] compiles with it.
    pub fn set_automation_suspended(&mut self, on: bool) {
        self.automation_suspended = on;
    }

    /// Whether the next [`Engine::load`] compiles with automation
    /// suspended.
    pub fn automation_suspended(&self) -> bool {
        self.automation_suspended
    }

    /// Plays only the chosen parts on their channels (Bounce in Place); the
    /// next [`Engine::load`] compiles with it. None: everything.
    pub fn set_play_only(&mut self, only: Option<PlayOnly>) {
        self.play_only = only;
    }

    /// Compiles `seq` and the mixer graph and sends them (and sinks for new
    /// targets) to the renderer. Call again after every committed edit.
    pub fn load(&mut self, doc: &Document, seq: SeqId) -> Result<CompileReport, EngineError> {
        // The zones of external MPE destinations that left their device
        // (removed, or moved to another endpoint): turned off after that
        // device's notes end (final review m3). A destination whose MPE
        // setting changed in place is the session's (plan 5g-2 T6-a).
        let mut leaving: Vec<(TargetIdx, core_model::mpe::MpeConfig)> = Vec::new();
        for (id, (endpoint, group, cfg)) in &self.mpe_dests {
            let stays = doc.instruments().get(id).is_some_and(|d| {
                matches!(&d.kind, DestKind::MidiEndpoint { endpoint_ref, group: g, .. }
                    if endpoint_ref == endpoint && g == group)
            });
            if stays {
                continue;
            }
            for t in self.dest_targets.get(id).into_iter().flatten() {
                if !leaving
                    .iter()
                    .any(|(u, c)| u == t && c.manager() == cfg.manager())
                {
                    leaving.push((*t, *cfg));
                }
            }
        }
        // Room for removing and adding every possible sink plus the graph,
        // the schedule, the loop and those zone-offs, so no push below can
        // fail after targets were interned.
        if self.cmds.slots() < 2 * MAX_TARGETS + 4 + 5 * leaving.len() {
            return Err(EngineError::Busy);
        }
        let opts = CompileOptions {
            sample_rate: self.cfg.sample_rate,
            route: self.cfg.route,
            ports: self.factory.ports(),
            offline_media: doc
                .media()
                .keys()
                .filter(|m| !self.online.contains(m))
                .copied()
                .collect(),
            suspend_automation: self.automation_suspended,
            only: self.play_only.clone(),
        };
        let (sr, max) = (self.cfg.sample_rate, self.block_frames());
        // Indices released by an earlier load are free only once a load
        // published both a schedule and a graph after the release.
        if !self.release_unpublished {
            self.targets.recycle();
        }
        self.release_stale_targets(doc, max, &opts.ports, &mut leaving)?;
        let mut new_sinks: Vec<(TargetIdx, Sink)> = Vec::new();
        let targets = &mut self.targets;
        let factory = &mut self.factory;
        let inserts = &mut self.inserts;
        let mut resolve = |kind: &TargetKind| -> Result<Result<TargetIdx, String>, EngineError> {
            if let Some(i) = targets.find(kind) {
                return Ok(Ok(i));
            }
            let next = targets.next_index().ok_or(EngineError::TooManyTargets)?;
            let made = match kind {
                TargetKind::PluginInstrument(id) => match doc.plugin_slot(*id) {
                    Some(slot) => inserts.make_instrument(slot, sr, max).map(Sink::Instrument),
                    None => Err(format!("plugin instance {id} has no slot")),
                },
                other => factory
                    .make(next, other, sr, max)
                    .map_err(|e| e.to_string()),
            };
            match made {
                Ok(sink) => {
                    let i = targets.intern(kind.clone())?;
                    new_sinks.push((i, sink));
                    Ok(Ok(i))
                }
                Err(e) => Ok(Err(e)),
            }
        };
        let compiled = compile(doc, seq, &opts, &mut resolve);
        // The targets live input plays on (spec §6.6): interned like the
        // schedule's, so thru reaches a destination the sequence never
        // plays.
        let spec = self.input_spec.clone();
        let mut midi_routes: Vec<crate::input::MidiRoute> = Vec::with_capacity(spec.midi.len());
        // Thru that cannot play is reported, not dropped (fix round 1, M1).
        let mut thru_unroutable: Vec<(LaneId, String)> = Vec::new();
        if compiled.is_ok() {
            for m in &spec.midi {
                let d = m.dest.and_then(|d| doc.instruments().get(&d));
                let kinds = match (m.dest, d) {
                    (None, _) => Vec::new(),
                    (Some(id), None) => {
                        if m.thru {
                            thru_unroutable
                                .push((m.lane, format!("destination {id} is not in the project")));
                        }
                        Vec::new()
                    }
                    (Some(_), Some(d)) => match kinds_for(&d.kind, opts.route, &opts.ports) {
                        Ok(k) => k,
                        Err(e) => {
                            if m.thru {
                                thru_unroutable.push((m.lane, e));
                            }
                            Vec::new()
                        }
                    },
                };
                let mut targets = [None, None];
                for (slot, k) in targets.iter_mut().zip(&kinds) {
                    *slot = match resolve(k) {
                        Ok(Ok(t)) => Some(t),
                        Ok(Err(e)) => {
                            if m.thru {
                                thru_unroutable.push((m.lane, e));
                            }
                            None
                        }
                        Err(e) => {
                            if m.thru {
                                thru_unroutable.push((m.lane, e.to_string()));
                            }
                            None
                        }
                    };
                }
                let mpe_out = d.and_then(|d| d.mpe);
                let dest_channel = match (mpe_out, d.map(|d| &d.kind)) {
                    (Some(cfg), _) => cfg.manager(),
                    (None, Some(DestKind::MidiEndpoint { channel, .. })) => channel & 0x0F,
                    _ => 0,
                };
                midi_routes.push(crate::input::MidiRoute {
                    spec: m.clone(),
                    targets,
                    dest_channel,
                    mute_notes: d.is_some_and(|d| d.kind.is_external() && d.midi_mix.mute),
                    chain: crate::input_fx::InputChain::new(&route_fx(m)),
                    decoder: m.mpe.map(crate::mpe::MpeDecoder::new),
                    mpe_out,
                    playback: None,
                });
            }
            // The synths lanes record the return of (spec §6.7): interned
            // like thru's, so Measure can play one the sequence never plays
            // (plan 5c-2 Ruling 10). One that cannot play is left out;
            // Measure says why.
            for id in &self.return_dests {
                let Some(d) = doc.instruments().get(id) else {
                    continue;
                };
                if let Ok(kinds) = kinds_for(&d.kind, opts.route, &opts.ports) {
                    for k in &kinds {
                        let _ = resolve(k);
                    }
                }
            }
        }
        let (mut schedule, mut report) = match compiled {
            Ok(c) => c,
            Err(e) => {
                // Targets interned by this load have no sinks yet; forget
                // them (their sinks drop with `new_sinks`).
                for (i, _) in &new_sinks {
                    self.targets.forget(*i);
                }
                return Err(e);
            }
        };
        // Every destination's loaded targets, from this load's port list.
        self.dest_targets = doc
            .instruments()
            .iter()
            .filter_map(|(id, d)| {
                let kinds = kinds_for(&d.kind, opts.route, &opts.ports).ok()?;
                let t: Vec<TargetIdx> = kinds.iter().filter_map(|k| self.targets.find(k)).collect();
                (!t.is_empty()).then_some((*id, t))
            })
            .collect();
        for (i, sink) in new_sinks {
            if let Some(info) = self.sinks.get_mut(usize::from(i.0)) {
                *info = SinkInfo {
                    latency: match &sink {
                        Sink::Instrument(node) => Some(node.latency()),
                        Sink::Midi(_) => None,
                    },
                    outputs: match &sink {
                        Sink::Instrument(node) => node.outputs().clamp(1, 16),
                        Sink::Midi(_) => 0,
                    },
                    max_frames: max,
                };
            }
            self.push(EngineCmd::AddSink(i, sink))?;
        }
        // Plugin-parameter lanes: the target of a plugin instrument (by
        // the slot's owner, not by routing, Plan 4d P10) and the
        // parameters the plugin declares stepped (Rulings 8, 12).
        report.automation_instrument_lanes = schedule.automation.bind_plugins(doc, &self.targets);
        let inserts = &self.inserts;
        schedule.automation.mark_stepped(|d| match d {
            crate::schedule::AutoDest::Plugin(id, p) => inserts.param_stepped(id, p),
            _ => false,
        });
        for (lane, why) in &thru_unroutable {
            report
                .warnings
                .push(format!("MIDI thru of track {lane} not played: {why}"));
        }
        report.thru_unroutable = thru_unroutable;
        report.graph = self.compile_graph(doc)?;
        if report.graph.error.is_none() {
            // Schedule and graph both go out below: nothing published
            // still names a released index.
            self.release_unpublished = false;
            self.restart.clear();
        }
        self.streamer.set_plan(Arc::from(schedule.audio.needs()));
        // The renderer maps an explicit loop through the tempo change
        // (`EngineCmd::SetSchedule`); the streamer gets the same range.
        let old_tempo = self.tempo.replace(schedule.tempo.clone());
        if let (Some(old), Some((a, b))) = (old_tempo.as_ref(), self.active_loop) {
            let map = |f: u64| schedule.tempo.tick_to_frame(old.frame_to_tick(f));
            self.active_loop = Some((map(a), map(b)));
        }
        self.length_frames = schedule.length_frames;
        self.loop_range = schedule.loop_range;
        // A chain per playback-mode lane, from the lane's effects (MIDI
        // effects plan, Task 4).
        let playback: Box<[crate::input::PlaybackRoute]> = schedule
            .fx_lanes
            .iter()
            .map(|f| {
                let fx: Vec<core_model::input_fx::InputFx> = doc
                    .lane(seq, f.lane)
                    .map(|l| l.input_fx.iter().cloned().collect())
                    .unwrap_or_default();
                crate::input::PlaybackRoute::new(
                    f.lane,
                    crate::input_fx::InputChain::new(&fx),
                    f.mpe.map(crate::mpe::MpeEncoder::new),
                )
            })
            .collect();
        // A playback-mode lane's live input shares its playback chain
        // (MIDI effects plan, Task 5).
        for r in &mut midi_routes {
            if r.spec.acts_on == core_model::lane::FxActsOn::Playback {
                r.playback = playback.iter().position(|p| p.lane == r.spec.lane);
            }
        }
        self.push(EngineCmd::SetSchedule(Box::new(schedule)))?;
        let monitor: Box<[crate::input::MonitorRoute]> = spec
            .monitor
            .iter()
            .take(crate::input::MAX_MONITOR_ROUTES)
            .copied()
            .collect();
        // One encoder slot per route, built here (plan 5g-2 P6).
        let encoders = midi_routes
            .iter()
            .map(|r| r.mpe_out.map(crate::mpe::MpeEncoder::new))
            .collect();
        let routes = crate::input::InputRoutes {
            midi: midi_routes.into_boxed_slice(),
            encoders,
            monitor,
            playback,
        };
        if routes != self.inputs_sent {
            self.inputs_sent = routes.clone();
            self.push(EngineCmd::SetInputs(Box::new(routes)))?;
        }
        // A device that stays loaded: its zone goes off after the swap
        // and the new routes ended its notes, unless an MPE destination of
        // `doc` still uses that zone there.
        for (t, cfg) in leaving {
            let reused = doc.instruments().iter().any(|(id, d)| {
                d.kind.is_external()
                    && d.mpe.is_some_and(|n| n.manager() == cfg.manager())
                    && self.dest_targets.get(id).is_some_and(|ts| ts.contains(&t))
            });
            if reused {
                continue;
            }
            let off = core_model::mpe::MpeConfig { members: 0, ..cfg };
            for m in crate::mpe::configuration(&off).into_iter().take(5) {
                self.push(EngineCmd::Audition(t, m))?;
            }
        }
        self.mpe_dests = doc
            .instruments()
            .iter()
            .filter_map(|(id, d)| match (&d.kind, d.mpe) {
                (
                    DestKind::MidiEndpoint {
                        endpoint_ref,
                        group,
                        ..
                    },
                    Some(cfg),
                ) if d.kind.is_external() => Some((*id, (endpoint_ref.clone(), *group, cfg))),
                _ => None,
            })
            .collect();
        if self.default_loop {
            // The length may have changed; the mapped old range would not
            // follow it.
            self.active_loop = self.loop_range;
            self.push(EngineCmd::SetLoop(self.loop_range))?;
        }
        self.sync_stream_loop();
        Ok(report)
    }

    /// Releases targets whose sink must go before this load: plugin
    /// instruments no longer in `doc` or marked for restart, and instrument
    /// sinks made for blocks smaller than `max` (a later
    /// `Renderer::prepare` grew the block size; Plan Ruling 5), and MIDI
    /// destinations whose port no destination of `doc` names (on `ports`,
    /// the load's) unless the installed measurement plays them (plan 5d-1
    /// Ruling 23).
    fn release_stale_targets(
        &mut self,
        doc: &Document,
        max: u32,
        ports: &[MidiPortInfo],
        leaving: &mut Vec<(TargetIdx, core_model::mpe::MpeConfig)>,
    ) -> Result<(), EngineError> {
        // The MIDI destinations the document still names (plan 5d-1
        // Ruling 23; 5c-2 final review finding 6).
        let named: Vec<TargetKind> = doc
            .instruments()
            .values()
            .filter_map(|d| kinds_for(&d.kind, self.cfg.route, ports).ok())
            .flatten()
            .collect();
        let measured = self.measure_target;
        let stale: Vec<TargetIdx> = self
            .targets
            .iter()
            .filter(|(i, kind)| {
                let info = self.sinks.get(usize::from(i.0)).copied().unwrap_or_default();
                let small = info.latency.is_some() && info.max_frames < max;
                match kind {
                    TargetKind::PluginInstrument(id) => {
                        small
                            || self.restart.contains(id)
                            || !doc.instruments().values().any(|d| {
                                matches!(&d.kind, DestKind::PluginInstrument { slot } if slot.id == *id)
                            })
                    }
                    TargetKind::BuiltinSynth => small,
                    TargetKind::MidiVirtualSource => false,
                    TargetKind::MidiDestination(_) => {
                        measured != Some(*i) && !named.contains(kind)
                    }
                }
            })
            .map(|(i, _)| i)
            .collect();
        for i in stale {
            self.release_unpublished = true;
            // The zones leaving this device go off with it, after its
            // notes (final review m3).
            let mut zones_off = [None; 2];
            for (slot, (_, cfg)) in zones_off
                .iter_mut()
                .zip(leaving.iter().filter(|(t, _)| *t == i))
            {
                *slot = Some(*cfg);
            }
            leaving.retain(|(t, _)| *t != i);
            self.push(EngineCmd::RemoveSink(i, zones_off))?;
            self.targets.release(i);
            for t in self.dest_targets.values_mut() {
                t.retain(|t| *t != i);
            }
            if let Some(info) = self.sinks.get_mut(usize::from(i.0)) {
                *info = SinkInfo::default();
            }
        }
        Ok(())
    }

    /// Makes the next load recreate instance `id` (an insert or a plugin
    /// instrument) instead of keeping the running one: its old processor
    /// is retired with the graph or sink it lived in. The plugin host calls
    /// this when a plugin asks to be restarted (a latency change).
    pub fn restart_instance(&mut self, id: PluginInstanceId) {
        self.restart.insert(id);
    }

    /// Meter cells for `strips`: a strip keeps its cell; a new strip gets
    /// the lowest free one, cleared first (Plan Ruling 13).
    fn assign_meters(&self, strips: &[(usize, StripId)]) -> BTreeMap<StripId, usize> {
        let mut out = BTreeMap::new();
        for (_, id) in strips {
            if let Some(c) = self.meter_slots.get(id) {
                out.insert(*id, *c);
            }
        }
        let mut used: std::collections::BTreeSet<usize> = out.values().copied().collect();
        let mut next = 0usize;
        for (_, id) in strips {
            if out.contains_key(id) {
                continue;
            }
            while used.contains(&next) {
                next += 1;
            }
            if let Some(m) = self.shared.meter(next) {
                m.take();
                out.insert(*id, next);
                used.insert(next);
            }
        }
        out
    }

    /// Builds and publishes the mixer graph. A graph that cannot be planned
    /// is reported (and its fault raised) and the previous graph keeps
    /// playing (spec §6).
    fn compile_graph(&mut self, doc: &Document) -> Result<GraphReport, EngineError> {
        let (sr, max) = (self.cfg.sample_rate, self.block_frames());
        let instruments: Vec<InstrumentFeed> = self
            .targets
            .iter()
            .filter_map(|(i, k)| {
                let info = self.sinks.get(usize::from(i.0))?;
                let lat = info.latency?;
                match k {
                    TargetKind::BuiltinSynth => Some(InstrumentFeed::builtin(i, lat)),
                    TargetKind::PluginInstrument(id) => {
                        let dest = doc.instruments().values().find(|d| {
                            matches!(&d.kind, DestKind::PluginInstrument { slot } if slot.id == *id)
                        })?;
                        Some(InstrumentFeed::plugin(i, lat, info.outputs, dest.id))
                    }
                    _ => None,
                }
            })
            .collect();
        let mut fresh: BTreeMap<PluginInstanceId, (Box<dyn EffectNode>, Live)> = BTreeMap::new();
        let mut adopted: BTreeMap<PluginInstanceId, Live> = BTreeMap::new();
        let mut placeholders: Vec<(PluginInstanceId, String)> = Vec::new();
        let live = &self.live;
        let restart = &self.restart;
        let inserts = &mut self.inserts;
        // Spares of a refused graph that still fit are used first; the
        // others (and those whose slot is gone) drop below.
        let mut spare = std::mem::take(&mut self.spare);
        let mut latency = |slot: &PluginSlot| -> u32 {
            if let Some(l) = live
                .get(&slot.id)
                .filter(|l| l.serves(slot, max) && !restart.contains(&slot.id))
            {
                adopted.insert(slot.id, l.clone());
                return l.latency;
            }
            if let Some((node, info)) = spare.remove(&slot.id) {
                if info.serves(slot, max) && !restart.contains(&slot.id) {
                    let lat = node.latency();
                    fresh.insert(
                        slot.id,
                        (
                            node,
                            Live {
                                latency: lat,
                                ..info
                            },
                        ),
                    );
                    return lat;
                }
            }
            match inserts.make(slot, sr, max) {
                Ok(node) => {
                    let lat = node.latency();
                    let info = Live {
                        index: 0,
                        latency: lat,
                        format: slot.plugin.format,
                        plugin: slot.plugin.id.clone(),
                        max_frames: max,
                    };
                    fresh.insert(slot.id, (node, info));
                    lat
                }
                Err(why) => {
                    placeholders.push((slot.id, why));
                    0
                }
            }
        };
        let mut mg = mixer_spec(doc, &instruments, &mut latency);
        drop(spare);
        let slots = self.assign_meters(&mg.strips);
        for (node, strip) in &mg.strips {
            if let (Some(NodeSpec::Strip(s)), Some(slot)) =
                (mg.spec.nodes.get_mut(*node), slots.get(strip))
            {
                s.meter = Some(*slot);
            }
        }
        let mut report = GraphReport {
            nodes: mg.spec.nodes.len(),
            latency_frames: 0,
            placeholders,
            warnings: mg.warnings,
            error: None,
        };
        let max_delay = (2.0 * sr).round().max(0.0) as u64;
        // A lead is also at most half a streaming voice (plan 5d-1 M3).
        let voice_frames = (self.cfg.stream.voice_seconds * sr).ceil().max(1.0) as u64;
        let p = match plan_capped(&mg.spec, max_delay, self.cfg.region_leads, voice_frames / 2) {
            Ok(p) => p,
            Err(e) => {
                self.shared.raise(match e {
                    PlanError::TooLarge { .. } => Faults::GRAPH_TOO_LARGE,
                    PlanError::LatencyTooLarge { .. } => Faults::LATENCY_TOO_LARGE,
                    PlanError::Cycle | PlanError::BadIndex { .. } | PlanError::BadTap { .. } => {
                        Faults::GRAPH_INVALID
                    }
                });
                // The planner knows only `max_delay`; name the engine's
                // limit (spec §6).
                report.error = Some(match e {
                    PlanError::LatencyTooLarge { frames } => format!(
                        "a latency or compensation delay of {frames} frames exceeds the 2 s limit ({max_delay} frames)"
                    ),
                    other => other.to_string(),
                });
                // Nothing was published: keep the new inserts for the next
                // load.
                self.spare = fresh;
                return Ok(report);
            }
        };
        let mut next_live: BTreeMap<PluginInstanceId, Live> = BTreeMap::new();
        let mut graph = Graph::build(&mg.spec, &p, max, |idx, ins| {
            let Some(id) = ins.instance else {
                return InsertInit::Placeholder;
            };
            if let Some(l) = adopted.remove(&id) {
                let old = l.index;
                next_live.insert(id, Live { index: idx, ..l });
                return InsertInit::Adopt(old);
            }
            match fresh.remove(&id) {
                Some((node, info)) => {
                    next_live.insert(id, Live { index: idx, ..info });
                    InsertInit::Fresh(node)
                }
                None => InsertInit::Placeholder,
            }
        });
        graph.set_controls(&mg.controls, &mg.vcas);
        if let Some(seed) = &self.seed {
            graph.seed_overrides(seed);
        }
        let overrides = graph.override_snapshot();
        report.latency_frames = graph.latency();
        self.push(EngineCmd::SetGraph(Box::new(graph)))?;
        self.seed = None;
        self.overrides = Some(overrides);
        self.live = next_live;
        self.latency = report.latency_frames;
        self.meter_slots = slots;
        Ok(report)
    }

    /// The automation overrides the last published graph held at its last
    /// commit (Plan 4d Ruling 13); stable once the engine's output stopped.
    pub fn overrides(&self) -> Option<Arc<crate::graph::OverrideSnapshot>> {
        self.overrides.clone()
    }

    /// Starts the next published graph from `snap`, another engine's
    /// overrides (a device rebuild), for the controls whose static value
    /// is unchanged.
    pub fn seed_overrides(&mut self, snap: Arc<crate::graph::OverrideSnapshot>) {
        self.seed = Some(snap);
    }

    /// The block size graphs, inserts and sinks are built for: the
    /// configured size, or the renderer's prepared size when a host grew it
    /// (`Renderer::prepare`). Plugin hosts activate instances for this
    /// size.
    pub fn block_frames(&self) -> u32 {
        self.cfg.max_frames.max(self.shared.prepared_frames())
    }

    fn push(&mut self, cmd: EngineCmd) -> Result<(), EngineError> {
        if self.click.1 && self.cmds.push(EngineCmd::SetClick(self.click.0)).is_ok() {
            self.click.1 = false;
            self.cmds_sent.fetch_add(1, Ordering::Release);
        }
        self.cmds.push(cmd).map_err(|_| EngineError::Busy)?;
        // Counted once queued: a gesture sent from now on waits for it.
        self.cmds_sent.fetch_add(1, Ordering::Release);
        Ok(())
    }

    /// Sends a note on (`on`) or off for `pitch` straight to the targets
    /// `dest` plays on, without touching the document (editor audition,
    /// spec §3.2). Returns false when this engine has none of them (the
    /// loaded sequence does not use that target) or `dest` is unknown.
    pub fn audition(
        &mut self,
        doc: &Document,
        dest: DestId,
        pitch: u8,
        velocity: u16,
        on: bool,
    ) -> Result<bool, EngineError> {
        let pitch = pitch & 0x7F;
        let msg = if on {
            Midi1Msg::three(0x90, pitch, note_on_velocity(velocity))
        } else {
            Midi1Msg::three(0x80, pitch, release_velocity(velocity))
        };
        self.send_now(doc, dest, msg)
    }

    /// Sends the channel message `msg` straight to the targets `dest`
    /// plays on, without touching the document (a MIDI strip's change,
    /// plan 5g-1b; editor audition). The status byte's channel nibble
    /// becomes the destination's channel (0 for a plugin) and the data
    /// bytes are kept to 7 bits. Returns false when `msg` is not a channel
    /// message, `dest` is unknown or this engine has none of its targets
    /// (the loaded sequence does not use them).
    pub fn send_now(
        &mut self,
        doc: &Document,
        dest: DestId,
        msg: Midi1Msg,
    ) -> Result<bool, EngineError> {
        let [status, d1, d2] = msg.bytes;
        if !(0x80..0xF0).contains(&status) {
            return Ok(false);
        }
        let Some(d) = doc.instruments().get(&dest) else {
            return Ok(false);
        };
        let channel = match (d.mpe, &d.kind) {
            // An MPE destination's channel-wide traffic (plan 5g-2 P1).
            (Some(cfg), _) => cfg.manager(),
            (None, DestKind::MidiEndpoint { channel, .. }) => channel & 0x0F,
            (None, DestKind::PluginInstrument { .. }) => 0,
        };
        self.send_now_on(dest, Midi1Msg::three((status & 0xF0) | channel, d1, d2))
    }

    /// Sends channel message `msg` now to `dest`'s targets on the channel
    /// `msg` names (an MPE destination's configuration, which reaches its
    /// member channels too, plan 5g-2); false when `msg` is not a channel
    /// message or `dest` has no loaded target.
    pub fn send_now_on(&mut self, dest: DestId, msg: Midi1Msg) -> Result<bool, EngineError> {
        let [status, d1, d2] = msg.bytes;
        if !(0x80..0xF0).contains(&status) {
            return Ok(false);
        }
        let Some(targets) = self.dest_targets.get(&dest).filter(|t| !t.is_empty()) else {
            return Ok(false);
        };
        // The length the status has, not the caller's.
        let msg = match status & 0xF0 {
            0xC0 | 0xD0 => Midi1Msg::two(status, d1 & 0x7F),
            _ => Midi1Msg::three(status, d1 & 0x7F, d2 & 0x7F),
        };
        for t in targets.clone() {
            self.push(EngineCmd::Audition(t, msg))?;
        }
        Ok(true)
    }

    /// Sends every channel message of `msgs` now to `dest`'s targets on
    /// the channels they name, all of them or none (final review m4: an
    /// MPE configuration is never cut short by a full command ring).
    /// `Busy` when the ring has no room for all; false when `dest` has no
    /// loaded target. Messages that are not channel messages are skipped.
    pub fn send_all_now_on(
        &mut self,
        dest: DestId,
        msgs: &[Midi1Msg],
    ) -> Result<bool, EngineError> {
        let Some(targets) = self.dest_targets.get(&dest).filter(|t| !t.is_empty()) else {
            return Ok(false);
        };
        let channel = |m: &&Midi1Msg| {
            let [status, ..] = m.bytes;
            (0x80..0xF0).contains(&status)
        };
        let need = msgs
            .iter()
            .filter(channel)
            .count()
            .saturating_mul(targets.len());
        if self.cmds.slots() < need {
            return Err(EngineError::Busy);
        }
        for m in msgs.iter().filter(channel) {
            self.send_now_on(dest, *m)?;
        }
        Ok(true)
    }

    /// Per external destination with a loaded target, the highest note-on
    /// velocity the renderer sent to it on its channel since the last
    /// call, read and cleared (a MIDI strip's activity meter, plan 5g-1b).
    /// Destinations at 0 are left out. An MPE destination's channels are
    /// its zone's manager and members (plan 5g-2 P4).
    pub fn take_midi_activity(&self, doc: &Document) -> Vec<(DestId, u8)> {
        let mut out = Vec::new();
        // Read each (target, channel) once: destinations sharing one
        // see the same peak.
        let mut read: BTreeMap<(TargetIdx, u8), u8> = BTreeMap::new();
        for (id, targets) in &self.dest_targets {
            let Some(d) = doc.instruments().get(id).filter(|d| d.kind.is_external()) else {
                continue;
            };
            let DestKind::MidiEndpoint { channel, .. } = &d.kind else {
                continue;
            };
            let mpe = d.mpe;
            let first = mpe.map_or(channel & 0x0F, |c| c.manager());
            let members = mpe
                .into_iter()
                .flat_map(|c| (0..c.members).filter_map(move |k| c.member(k)));
            let channels: Vec<u8> = std::iter::once(first).chain(members).collect();
            let v = targets
                .iter()
                .flat_map(|t| channels.iter().map(move |c| (*t, *c)))
                .map(|(t, c)| {
                    *read
                        .entry((t, c))
                        .or_insert_with(|| self.shared.take_note_activity(t, c))
                })
                .max()
                .unwrap_or(0);
            if v > 0 {
                out.push((*id, v));
            }
        }
        out
    }

    /// Tells the streamer the loop the transport plays: none while
    /// the transport ignores it (`unlooped`), else the stored
    /// one. Every path that changes the loop or that goes
    /// through here (fix round 1, I1).
    fn sync_stream_loop(&self) {
        self.streamer.set_loop(if self.unlooped {
            None
        } else {
            self.active_loop
        });
    }

    /// Where Play's disk wait (spec §5.5) must look: the frame Play
    /// starts from, or `None` when the wait is skipped: only while
    /// playing on as this engine commanded it (a Play, no Stop or Locate
    /// since) and the renderer agrees; the published state alone lags the
    /// commands just sent (fix round 1, I2).
    fn prime_at(&mut self, end: PlayEnd<Tick>) -> Option<u64> {
        let located = self.located.take();
        if self.commanded_playing && !self.moved_since_play && self.state() == PlayState::Playing {
            return None;
        }
        let at = located.unwrap_or_else(|| self.transport_frames());
        // As `Transport::play`: at the loop's end it starts at the loop's
        // start; a start inside the loop stays, past the end too.
        let at = match self.active_loop {
            Some((s, e)) if at == e && end.is_sequence() => s,
            _ => at,
        };
        let in_loop = self.active_loop.is_some_and(|(s, e)| (s..e).contains(&at));
        Some(
            if at >= self.length_frames && end.is_sequence() && !in_loop {
                0
            } else {
                at
            },
        )
    }

    /// Starts playback (from the start when at or past the end), waiting
    /// up to [`LOCATE_WAIT`] for the disk first.
    pub fn play(&mut self) -> Result<(), EngineError> {
        let p = self.begin_play(PlayEnd::Sequence);
        p.wait();
        self.finish_play(p)
    }

    /// Starts playback that stops at `tick` of the loaded sequence, the
    /// loop ignored (Play Selection, plan 4f Ruling 9).
    pub fn play_until(&mut self, tick: Tick) -> Result<(), EngineError> {
        let p = self.begin_play(PlayEnd::At(tick));
        p.wait();
        self.finish_play(p)
    }

    /// The first half of [`Engine::play`] (or, by `end`, of
    /// [`Engine::play_until`] or an open-ended pass) for a host that must not wait for the disk under its own lock
    /// (plan 5a Task 10): sets the loop the streamer plans for and says
    /// where to wait. The caller runs [`PendingPlay::wait`] without the
    /// lock, then [`Engine::finish_play`], unless a Stop, another Play or
    /// a new engine came meanwhile (then it drops it).
    pub fn begin_play(&mut self, end: PlayEnd<Tick>) -> PendingPlay {
        // The transport ignores the loop until the next plain Play.
        self.unlooped = !end.is_sequence();
        self.sync_stream_loop();
        let at = self.prime_at(end);
        PendingPlay {
            wait: at.map(|a| (self.streamer.waiter(), a)),
            end,
            count_in: None,
            count_in_done: 0,
        }
    }

    /// Sends the Play [`Engine::begin_play`] prepared.
    pub fn finish_play(&mut self, p: PendingPlay) -> Result<(), EngineError> {
        let end = p.end.map(|t| self.tick_frame(t));
        self.push(EngineCmd::Play {
            end,
            count_in: p.count_in,
            count_in_done: p.count_in_done,
        })?;
        self.count_in = p.count_in;
        self.commanded_playing = true;
        self.moved_since_play = false;
        Ok(())
    }

    /// Stops playback; sounding notes get note-offs.
    pub fn stop(&mut self) -> Result<(), EngineError> {
        self.push(EngineCmd::Stop)?;
        // `located` is kept until a Play consumes it: a Locate made while
        // playing was applied there, so priming there is harmless.
        self.commanded_playing = false;
        self.moved_since_play = true;
        self.unlooped = false;
        self.sync_stream_loop();
        Ok(())
    }

    /// Moves to a schedule frame (the streamer starts filling there).
    pub fn locate_frame(&mut self, frame: u64) -> Result<(), EngineError> {
        self.streamer.hint(frame);
        self.located = Some(frame);
        self.push(EngineCmd::Locate(frame))?;
        self.moved_since_play = true;
        Ok(())
    }

    /// Moves to a tick of the loaded sequence.
    pub fn locate_tick(&mut self, tick: Tick) -> Result<(), EngineError> {
        let frame = self.tick_frame(tick);
        self.locate_frame(frame)
    }

    /// The frame of `tick` in the loaded sequence (0 before a load).
    pub fn tick_frame(&self, tick: Tick) -> u64 {
        self.tempo.as_ref().map_or(0, |t| t.tick_to_frame(tick))
    }

    /// Loops the loaded sequence's loop range, else bar 1 to its end, or
    /// stops looping.
    pub fn set_loop(&mut self, on: bool) -> Result<(), EngineError> {
        let range = if on { self.loop_range } else { None };
        self.push(EngineCmd::SetLoop(range))?;
        self.default_loop = on;
        self.active_loop = range;
        self.sync_stream_loop();
        Ok(())
    }

    /// The metronome's settings (groups-vcas-transport Ruling 19). Only
    /// the live engine is sent them: a bounce or an export never is, so
    /// its renderer stays silent. A full command ring sends them with the
    /// next command instead.
    pub fn set_click(&mut self, c: crate::metronome::ClickSpec) {
        self.click = (c, false);
        if self.cmds.push(EngineCmd::SetClick(c)).is_ok() {
            self.cmds_sent.fetch_add(1, Ordering::Release);
        } else {
            self.click.1 = true;
        }
    }

    /// The metronome's settings last asked for.
    pub fn click(&self) -> crate::metronome::ClickSpec {
        self.click.0
    }

    /// Loops an explicit frame range, or stops looping.
    pub fn set_loop_range(&mut self, range: Option<(u64, u64)>) -> Result<(), EngineError> {
        self.push(EngineCmd::SetLoop(range))?;
        self.default_loop = false;
        self.active_loop = range;
        self.sync_stream_loop();
        Ok(())
    }

    /// Frame of the transport as heard (schedule frame minus the graph
    /// latency; a stopped transport is where it stands).
    pub fn position_frames(&self) -> u64 {
        self.shared.position()
    }

    /// Tick of the transport as heard, through the last loaded schedule's
    /// tempo table.
    pub fn position_tick(&self) -> Tick {
        let f = self.shared.position();
        self.tempo
            .as_ref()
            .map_or(Tick::ZERO, |t| t.frame_to_tick(f))
    }

    /// Schedule frame of the transport, not reduced by the graph latency:
    /// where a rebuilt engine locates to continue (a device reopen).
    pub fn transport_frames(&self) -> u64 {
        self.shared.transport_position()
    }

    /// [`Engine::transport_frames`] as a tick of the loaded sequence.
    pub fn transport_tick(&self) -> Tick {
        let f = self.shared.transport_position();
        self.tempo
            .as_ref()
            .map_or(Tick::ZERO, |t| t.frame_to_tick(f))
    }

    /// Frame of the loaded sequence's end.
    pub fn length_frames(&self) -> u64 {
        self.length_frames
    }

    /// Latency `L` of the last published graph, in frames.
    pub fn latency_frames(&self) -> u64 {
        self.latency
    }

    /// Transport state.
    pub fn state(&self) -> PlayState {
        self.shared.state()
    }

    /// Whether a count-in plays before the transport rolls (plan 5d-1
    /// Ruling 7).
    pub fn counting_in(&self) -> bool {
        self.shared.counting_in()
    }

    /// `Some((count_in, clicks_started))` while counting in, else `None`
    /// (plan release-fixes Task 1: a device rebuild resumes it).
    pub fn count_in_progress(&self) -> Option<(crate::count_in::CountIn, u32)> {
        self.count_in
            .filter(|_| self.shared.counting_in())
            .map(|c| (c, self.shared.count_in_clicks()))
    }

    /// Reads and clears the fault bits.
    /// The streamer's counters add `STREAM_UNDERRUN` / `LATE_START` when
    /// they grew since the last call (lock-free: never waits for a disk
    /// pass).
    pub fn faults(&self) -> Faults {
        let mut f = self.shared.take_faults();
        let c = self.streamer.counters();
        let (u, l) = (&self.stream_seen.0, &self.stream_seen.1);
        if c.underruns > u.swap(c.underruns, Ordering::Relaxed) {
            f = Faults(f.0 | Faults::STREAM_UNDERRUN.0);
        }
        if c.late > l.swap(c.late, Ordering::Relaxed) {
            f = Faults(f.0 | Faults::LATE_START.0);
        }
        f
    }

    /// The media the streamer may read (online items with their CAF
    /// paths); the others compile as offline at the next `load`.
    pub fn set_media(&mut self, files: Vec<MediaFile>) {
        self.online = files.iter().map(|f| f.id).collect();
        self.streamer.set_media(files);
    }

    /// The streamer (tests service it in Manual mode).
    pub fn streamer(&self) -> &Streamer {
        &self.streamer
    }

    /// Media whose reads failed since the last call (each once).
    pub fn take_stream_errors(&self) -> Vec<(MediaId, String)> {
        self.streamer.take_errors()
    }

    /// Mutes every region (the device refused the project rate) or
    /// unmutes them.
    pub fn set_regions_muted(&self, on: bool) {
        self.shared.set_regions_muted(on);
    }

    /// The user's trim of the device's input delay, in frames, as
    /// recordings are placed with: `BlockInfo::input_delay` is the delay
    /// less it.
    pub fn set_input_trim(&self, frames: i64) {
        self.shared.set_input_trim(frames);
    }

    /// The device's `BlockInfo::output_delay`, in frames. Not to be changed
    /// while the device stays as it is.
    pub fn set_output_delay(&self, frames: u32) {
        self.shared.set_output_delay(frames);
    }

    /// Current counters.
    pub fn counters(&self) -> Counters {
        self.shared.counters()
    }

    /// The MPE settings MCMs gave lanes since the last call, oldest first
    /// (plan 5g-2 Ruling 4): `None` is a zone an MCM turned off. A report
    /// the full ring dropped comes again with the next MCM.
    pub fn take_mpe_reports(&mut self) -> Vec<(LaneId, Option<MpeConfig>)> {
        let mut out = Vec::new();
        while let Ok(r) = self.mpe_reports.pop() {
            out.push(r);
        }
        out
    }

    /// True once after playback reached the end and the tail finished.
    pub fn take_ended(&self) -> bool {
        self.shared.take_ended()
    }

    /// Peak meters of every strip of the last published graph since the
    /// last call (read and cleared).
    pub fn meters(&self) -> Vec<StripMeter> {
        self.meter_slots
            .iter()
            .filter_map(|(strip, slot)| {
                let (l, r) = self.shared.meter(*slot)?.take();
                Some(StripMeter {
                    strip: *strip,
                    peak_l: l,
                    peak_r: r,
                })
            })
            .collect()
    }

    /// Master's loudness since the transport last rolled or
    /// [`Engine::reset_loudness`]; nothing unless `cfg.loudness`. Only
    /// what plays is measured: once stopped, the momentary and short-term
    /// readings are gone and the other two stay.
    pub fn loudness(&self) -> crate::loudness::LiveLoudness {
        let mut l = self.loudness.as_ref().map(|c| c.read()).unwrap_or_default();
        if self.state() == PlayState::Stopped {
            l.momentary = None;
            l.short_term = None;
        }
        l
    }

    /// Starts the loudness measurement afresh.
    pub fn reset_loudness(&self) {
        if let Some(c) = &self.loudness {
            c.reset();
        }
    }

    /// DSP load of the last block and the peak since the last call.
    pub fn dsp_load(&self) -> DspLoad {
        self.shared.take_load()
    }

    /// Clears every held input peak: call when the input opens, closes or
    /// changes its channel count, so no stale peak outlives the config.
    pub fn clear_input_peaks(&self) {
        self.shared.clear_input_peaks();
    }

    /// The peak of each of the first `channels` device input channels
    /// since the last call, read and cleared (plan 5d-1 Ruling 27).
    pub fn input_peaks(&self, channels: usize) -> Vec<f32> {
        self.shared.take_input_peaks(channels)
    }

    /// Instances bypassed for faults since the last call (read and
    /// cleared).
    pub fn plugin_faults(&self) -> Vec<PluginInstanceId> {
        self.shared.take_plugin_faults()
    }

    /// Installs a record tap (spec §6.2): from the next block that plays,
    /// the renderer captures input and MIDI for it. Replaces a tap already
    /// installed. Returns the control side.
    pub fn start_recording(
        &mut self,
        req: &crate::record::RecordRequest,
    ) -> Result<crate::record::RecordHandles, EngineError> {
        let (tap, handles) = crate::record::tap(req, self.latency);
        self.push(EngineCmd::Record(Some(Box::new(tap))))?;
        Ok(handles)
    }

    /// Removes the record tap: the block that applies this captures no
    /// more, and the tap's status reads closed.
    pub fn stop_recording(&mut self) -> Result<(), EngineError> {
        self.push(EngineCmd::Record(None))
    }

    /// Installs a gesture tap (replacing one installed): from the next block that plays, gestures are stamped and the transport marked. Returns the control side.
    pub fn start_gestures(&mut self) -> Result<crate::gesture::GestureHandles, EngineError> {
        let (tap, handles) = crate::gesture::gesture_tap(self.latency);
        self.push(EngineCmd::Gestures(Some(Box::new(tap))))?;
        Ok(handles)
    }

    /// Removes the gesture tap; its status reads closed.
    pub fn stop_gestures(&mut self) -> Result<(), EngineError> {
        self.push(EngineCmd::Gestures(None))
    }

    /// What lanes listen to (spec §6.6); the next [`Engine::load`]
    /// resolves and publishes it.
    pub fn set_inputs(&mut self, spec: crate::input::InputSpec) {
        self.input_spec = spec;
    }

    /// What lanes listen to, as last set.
    pub fn inputs(&self) -> &crate::input::InputSpec {
        &self.input_spec
    }

    /// Feeds this engine's MIDI input queue (CoreMIDI sources,
    /// `midi.inject`).
    pub fn midi_sender(&self) -> crate::input::MidiSender {
        self.midi_tx.clone()
    }

    /// Feeds this engine's gesture queue (plan 5e-1 Ruling 6; control-side
    /// threads only).
    pub fn gesture_sender(&self) -> crate::gesture::GestureSender {
        self.gesture_tx.clone()
    }

    /// Gestures dropped so far: the queue's (full) and the renderer's (a
    /// touch with no free live entry).
    pub fn gestures_dropped(&self) -> u64 {
        self.gesture_tx
            .dropped()
            .saturating_add(self.shared.gestures_dropped())
    }

    /// The destinations whose return the loaded sequence's lanes record
    /// (spec §6.7); the next [`Engine::load`] interns their targets.
    pub fn set_return_dests(&mut self, dests: Vec<DestId>) {
        self.return_dests = dests;
    }

    /// Starts measuring `dest`'s return latency (spec §6.7) on device
    /// input channels `inputs` (its return lane's): from the next block
    /// the renderer plays the notes to the synth and watches the input,
    /// whether or not the transport plays. Replaces a measurement already
    /// installed. `Ok(Err(why))` when `dest` cannot play here: it is not
    /// in `doc`, no MIDI destination has its name, or no load interned it
    /// (no lane of the loaded sequence records its return). It does not
    /// refuse a destination that is not external (the built-in synth, a
    /// plugin instrument) or input channels the device lacks: the caller
    /// checks those (plan 5c-2 Ruling 2; Task 9). `trim` is the recording
    /// latency trim in frames: each note's window starts its heard run
    /// plus the input delay less `trim` later (Ruling 8; final review I1).
    pub fn start_measure(
        &mut self,
        doc: &Document,
        dest: DestId,
        inputs: Vec<u16>,
        trim: i64,
    ) -> Result<Result<Arc<crate::measure::MeasureStatus>, String>, EngineError> {
        let Some(d) = doc.instruments().get(&dest) else {
            return Ok(Err(format!("destination {dest} is not in the project")));
        };
        let channel = match &d.kind {
            DestKind::MidiEndpoint { channel, .. } => channel & 0x0F,
            DestKind::PluginInstrument { .. } => 0,
        };
        let kinds = match kinds_for(&d.kind, self.cfg.route, &self.factory.ports()) {
            Ok(k) => k,
            Err(e) => return Ok(Err(e)),
        };
        let Some(target) = kinds.iter().find_map(|k| self.targets.find(k)) else {
            return Ok(Err(format!(
                "{} is not loaded: no track of the loaded sequence records its return",
                d.name
            )));
        };
        let req = crate::measure::MeasureRequest {
            target,
            channel,
            inputs,
            trim,
        };
        let (tap, status) = crate::measure::tap(&req, self.cfg.sample_rate);
        self.push(EngineCmd::Measure(Some(Box::new(tap))))?;
        self.measure_target = Some(target);
        Ok(Ok(status))
    }

    /// Removes the measurement: the block that applies this sends its
    /// sounding note's off, and its status reads closed.
    pub fn stop_measure(&mut self) -> Result<(), EngineError> {
        self.measure_target = None;
        self.push(EngineCmd::Measure(None))
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.collector_stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.collector.take() {
            let _ = h.join();
        }
    }
}

/// The effects a live route runs itself: all of them on an input-mode
/// lane; on a playback-mode lane only its Input Quantize, so the route
/// passes what was played to the recorder, quantised, and the lane's
/// playback chain plays it (MIDI effects plan, Task 5).
fn route_fx(m: &crate::input::MidiInputSpec) -> Vec<core_model::input_fx::InputFx> {
    match m.acts_on {
        core_model::lane::FxActsOn::Input => m.fx.clone(),
        core_model::lane::FxActsOn::Playback => {
            m.fx.iter()
                .filter(|f| {
                    matches!(
                        f.kind,
                        core_model::input_fx::InputFxKind::InputQuantize { .. }
                    )
                })
                .cloned()
                .collect()
        }
    }
}

/// Finds a sequence by name.
pub fn find_sequence(doc: &Document, name: &str) -> Result<SeqId, EngineError> {
    doc.sequences()
        .values()
        .find(|s| s.name == name)
        .map(|s| s.id)
        .ok_or_else(|| EngineError::UnknownSequence(name.to_string()))
}

/// Most render workers an engine starts, whatever the config asks for.
const MAX_WORKERS: usize = 15;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::offline::OfflineSinks;

    #[test]
    fn new_fails_when_the_collector_thread_cannot_start() {
        let r = Engine::with_spawner(
            EngineConfig::new(48_000.0),
            Box::new(OfflineSinks::new(4)),
            Arc::new(StdPlatform),
            |_, _| Err(std::io::Error::other("no threads")),
        );
        match r {
            Err(EngineError::Thread { name, .. }) => assert_eq!(name, "vizdaw-collector"),
            other => panic!("expected a thread error, got {other:?}"),
        }
    }

    #[test]
    fn workers_are_clamped() {
        let mut cfg = EngineConfig::new(48_000.0);
        cfg.workers = 1000;
        let (e, _r) = Engine::new(cfg, Box::new(OfflineSinks::new(4))).unwrap();
        assert_eq!(e.pool.as_ref().unwrap().handle().workers(), MAX_WORKERS);
    }

    #[test]
    fn new_succeeds_normally() {
        let (engine, _r) =
            Engine::new(EngineConfig::new(48_000.0), Box::new(OfflineSinks::new(4))).unwrap();
        assert!(engine.targets().is_empty());
    }
}
