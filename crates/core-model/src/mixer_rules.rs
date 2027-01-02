//! Mixer rules (spec §4): routing is a DAG over outputs, sends, sidechain
//! feeds and loops with an output of their own; targets are valid; every
//! plugin instrument and output path has exactly one strip; values are in
//! range. Also the solo set.

use crate::document::{DestKind, Document};
use crate::error::{ModelError, Result};
use crate::groups::{MAX_MEMBERS, VCA_MODES, check_name, vca_soloed};
use crate::ids::{AnyId, GroupId, PluginInstanceId, StripId};
use crate::mixer::{GAIN_FLOOR_DB, GAIN_MAX_DB, Mixer, Output, Strip, StripKind};
use std::collections::{BTreeMap, BTreeSet};

/// What a routing edge is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum EdgeKind {
    /// A strip's main output.
    Output,
    /// Send number `n` of the source strip.
    Send(usize),
    /// The source feeds this slot's (an insert's or the EQ's) sidechain
    /// input.
    Sidechain(PluginInstanceId),
    /// A loop of the looper in this slot, with an output of its own: 0 is
    /// Loop 1. It leaves the strip at the looper.
    Loop(PluginInstanceId, u8),
}

/// Every routing edge `(from, to, kind)`: each non-master strip's output
/// (to master or a bus) and sends, in strip order, then every sidechain
/// feed (source → strip owning the insert or EQ), then every loop with an
/// output of its own, empty or not.
pub fn routing_edges(m: &Mixer) -> Vec<(StripId, StripId, EdgeKind)> {
    let mut e = Vec::new();
    for s in m.strips().values() {
        if s.id != m.master() {
            e.push((s.id, target(m, s.output), EdgeKind::Output));
        }
        for (i, x) in s.sends.iter().enumerate() {
            e.push((s.id, x.target, EdgeKind::Send(i)));
        }
    }
    for s in m.strips().values() {
        for slot in s.chain() {
            if let Some(src) = slot.sidechain {
                e.push((src, s.id, EdgeKind::Sidechain(slot.id)));
            }
        }
    }
    for (strip, slot) in m.slots() {
        let rows = slot.looper.iter().flat_map(|set| &set.loops);
        for (i, l) in (0u8..).zip(rows) {
            if let Some(o) = l.output {
                e.push((strip, target(m, o), EdgeKind::Loop(slot.id, i)));
            }
        }
    }
    e
}

/// The strip `o` goes to.
fn target(m: &Mixer, o: Output) -> StripId {
    match o {
        Output::Master => m.master(),
        Output::Bus(b) => b,
    }
}

/// What feeds a strip, through any routing edge. The edges are read once, and
/// the strip asked for last is kept.
pub(crate) struct Feeders {
    into: BTreeMap<StripId, Vec<StripId>>,
    last: Option<(StripId, BTreeSet<StripId>)>,
}

impl Feeders {
    pub(crate) fn new(m: &Mixer) -> Feeders {
        let mut into: BTreeMap<StripId, Vec<StripId>> = BTreeMap::new();
        for (a, b, _) in routing_edges(m) {
            into.entry(b).or_default().push(a);
        }
        Feeders { into, last: None }
    }

    /// Whether `from` is `strip` or feeds it.
    fn feeds(&mut self, from: StripId, strip: StripId) -> bool {
        if let Some((_, found)) = self.last.as_ref().filter(|(s, _)| *s == strip) {
            return found.contains(&from);
        }
        let mut found = BTreeSet::new();
        let mut open = vec![strip];
        while let Some(s) = open.pop() {
            if found.insert(s) {
                open.extend(self.into.get(&s).into_iter().flatten());
            }
        }
        let feeds = found.contains(&from);
        self.last = Some((strip, found));
        feeds
    }
}

/// Where a loop of a looper on `strip` may go, in menu order: Master, then
/// every bus but `strip`; false: that bus feeds `strip`. Empty on Master.
pub fn loop_outputs(m: &Mixer, strip: StripId) -> Vec<(Output, bool)> {
    if strip == m.master() {
        return Vec::new();
    }
    let mut feeders = Feeders::new(m);
    let buses = m
        .order()
        .iter()
        .filter(|id| **id != strip && m.strip(**id).is_ok_and(|s| s.kind == StripKind::Bus))
        .map(|id| (Output::Bus(*id), !feeders.feeds(*id, strip)));
    std::iter::once((Output::Master, true))
        .chain(buses)
        .collect()
}

/// The strips `from`, and every strip whose sound or key reaches one of them.
/// A send that is off and a plug-in that is bypassed carry nothing.
pub fn upstream(m: &Mixer, from: impl IntoIterator<Item = StripId>) -> BTreeSet<StripId> {
    let mut into: BTreeMap<StripId, Vec<StripId>> = BTreeMap::new();
    for (a, b, kind) in routing_edges(m) {
        let live = match kind {
            EdgeKind::Output => true,
            EdgeKind::Send(i) => m
                .strip(a)
                .is_ok_and(|s| s.sends.get(i).is_some_and(|x| x.enabled)),
            EdgeKind::Sidechain(id) => m
                .strip(b)
                .is_ok_and(|s| s.chain().any(|p| p.id == id && !p.bypass)),
            // It brings that loop and nothing else of its channel.
            EdgeKind::Loop(..) => false,
        };
        if live {
            into.entry(b).or_default().push(a);
        }
    }
    let mut found = BTreeSet::new();
    let mut open: Vec<StripId> = from.into_iter().collect();
    while let Some(s) = open.pop() {
        if found.insert(s) {
            open.extend(into.get(&s).into_iter().flatten());
        }
    }
    found
}

/// A routing cycle, if any: the path's first strip is repeated at the end.
pub fn find_routing_cycle(m: &Mixer) -> Option<Vec<StripId>> {
    let mut adj: BTreeMap<StripId, Vec<StripId>> = BTreeMap::new();
    for (a, b, _) in routing_edges(m) {
        adj.entry(a).or_default().push(b);
    }
    #[derive(Clone, Copy, PartialEq)]
    enum Color {
        White,
        Grey,
        Black,
    }
    let mut color: BTreeMap<StripId, Color> =
        m.strips().keys().map(|k| (*k, Color::White)).collect();
    for &start in m.strips().keys() {
        if color.get(&start) != Some(&Color::White) {
            continue;
        }
        color.insert(start, Color::Grey);
        let mut stack: Vec<(StripId, usize)> = vec![(start, 0)];
        while let Some((node, i)) = stack.last().copied() {
            match adj.get(&node).and_then(|v| v.get(i)).copied() {
                None => {
                    color.insert(node, Color::Black);
                    stack.pop();
                }
                Some(next) => {
                    if let Some(top) = stack.last_mut() {
                        top.1 += 1;
                    }
                    match color.get(&next).copied() {
                        Some(Color::Grey) => {
                            let pos = stack.iter().position(|(s, _)| *s == next).unwrap_or(0);
                            let mut path: Vec<StripId> = stack
                                .get(pos..)
                                .unwrap_or(&[])
                                .iter()
                                .map(|(s, _)| *s)
                                .collect();
                            path.push(next);
                            return Some(path);
                        }
                        Some(Color::White) => {
                            color.insert(next, Color::Grey);
                            stack.push((next, 0));
                        }
                        // Finished, or a strip that does not exist
                        // (reported by `check_routing`).
                        _ => {}
                    }
                }
            }
        }
    }
    None
}

/// `path` in words, as [`ModelError::RoutingCycle`] shows it.
fn way(m: &Mixer, path: &[StripId]) -> String {
    let edges = routing_edges(m);
    let mut said: Vec<String> = Vec::new();
    for (i, id) in path.iter().enumerate() {
        let name = m.strip(*id).map_or(String::new(), |s| s.name.clone());
        let on = path.get(i + 1);
        let on = edges.iter().filter(|(a, b, _)| a == id && Some(b) == on);
        // None for a way that is no loop's.
        let loops: Option<BTreeSet<u8>> = on
            .map(|(.., kind)| match kind {
                EdgeKind::Loop(_, l) => Some(*l),
                _ => None,
            })
            .collect();
        let loops = loops.unwrap_or_default();
        let loops: Vec<String> = loops.iter().map(|l| format!("Loop {}", l + 1)).collect();
        said.push(if loops.is_empty() {
            name
        } else {
            format!("{name} ({})", loops.join(" and "))
        });
    }
    said.join(" \u{2192} ")
}

fn invalid(strip: StripId, target: StripId, reason: &str) -> ModelError {
    ModelError::InvalidRoutingTarget {
        strip,
        target,
        reason: reason.to_string(),
    }
}

fn check_bus(m: &Mixer, from: StripId, to: StripId, what: &str) -> Result<()> {
    if from == to {
        return Err(invalid(
            from,
            to,
            &format!("a strip cannot {what} to itself"),
        ));
    }
    if m.strip(to)?.kind != StripKind::Bus {
        let article = if what == "send" {
            "a send"
        } else {
            "an output"
        };
        return Err(invalid(from, to, &format!("{article} must target a bus")));
    }
    Ok(())
}

/// Checks that a looper on `strip` may send a loop to `output`, whatever
/// feeds the strip.
fn check_loop_target(m: &Mixer, strip: StripId, output: Output) -> Result<()> {
    if strip == m.master() {
        let reason = "on Master, a loop has no other output";
        return Err(invalid(strip, target(m, output), reason));
    }
    match output {
        Output::Master => Ok(()),
        Output::Bus(b) => check_bus(m, strip, b, "output"),
    }
}

/// Checks that a looper on `strip` may send a loop to `output`: it is Master
/// or a bus, and does not feed the strip. `feeders` are those of `m`.
pub(crate) fn check_loop_output(
    m: &Mixer,
    strip: StripId,
    output: Output,
    feeders: &mut Feeders,
) -> Result<()> {
    check_loop_target(m, strip, output)?;
    let to = target(m, output);
    if feeders.feeds(to, strip) {
        return Err(invalid(strip, to, "it feeds the looper's channel"));
    }
    Ok(())
}

/// The first routing problem: an invalid output, send or loop target, an
/// unknown sidechain source, or a cycle.
pub fn check_routing(m: &Mixer) -> Result<()> {
    for s in m.strips().values() {
        if s.id == m.master() {
            if s.output != Output::Master {
                return Err(invalid(s.id, s.id, "master has no output"));
            }
            if let Some(x) = s.sends.front() {
                return Err(invalid(s.id, x.target, "master has no sends"));
            }
        }
        if let Output::Bus(b) = s.output {
            check_bus(m, s.id, b, "output")?;
        }
        for x in s.sends.iter() {
            check_bus(m, s.id, x.target, "send")?;
        }
        for slot in s.chain() {
            if let Some(src) = slot.sidechain {
                m.strip(src)?;
            }
            for l in slot.looper.iter().flat_map(|set| &set.loops) {
                if let Some(o) = l.output {
                    check_loop_target(m, s.id, o)?;
                }
            }
        }
    }
    if let Some(path) = find_routing_cycle(m) {
        let way = way(m, &path);
        return Err(ModelError::RoutingCycle { path, way });
    }
    Ok(())
}

/// A fader, send or VCA level: finite and in
/// `GAIN_FLOOR_DB..=GAIN_MAX_DB`.
pub(crate) fn level(field: &'static str, db: f64) -> Result<()> {
    if db.is_finite() && (GAIN_FLOOR_DB..=GAIN_MAX_DB).contains(&db) {
        Ok(())
    } else {
        Err(ModelError::range(field, db))
    }
}

/// Fader, pan, send levels and overlay values in range.
pub fn check_strip_values(s: &Strip) -> Result<()> {
    level("gain_db", s.gain_db)?;
    if !(s.pan.is_finite() && (-1.0..=1.0).contains(&s.pan)) {
        return Err(ModelError::range("pan", s.pan));
    }
    for x in s.sends.iter() {
        level("send.level_db", x.level_db)?;
    }
    for slot in s.chain() {
        if slot.params.values().any(|v| !v.is_finite()) {
            return Err(ModelError::range("params", "non-finite value"));
        }
    }
    Ok(())
}

/// Every mixer problem of `doc`, for [`crate::rules::validate`].
pub fn mixer_problems(doc: &Document) -> Vec<String> {
    let m = doc.mixer();
    let c = doc.counters();
    let mut p: Vec<String> = Vec::new();
    let mut push = |ctx: &str, e: ModelError| p.push(format!("{ctx}: {e}"));
    if m.strips().get(&m.master()).map(|s| s.kind) != Some(StripKind::Master) {
        push("mixer", ModelError::invalid("the master strip is missing"));
    }
    let masters = m
        .strips()
        .values()
        .filter(|s| s.kind == StripKind::Master)
        .count();
    if masters != 1 {
        push(
            "mixer",
            ModelError::invalid(format!("{masters} master strips")),
        );
    }
    let mut order: Vec<StripId> = m.order().iter().copied().collect();
    order.sort();
    let others: Vec<StripId> = m
        .strips()
        .keys()
        .copied()
        .filter(|k| *k != m.master())
        .collect();
    if order != others {
        push(
            "mixer",
            ModelError::invalid("display order does not list every strip exactly once"),
        );
    }
    let mut kinds: BTreeMap<StripKind, StripId> = BTreeMap::new();
    let mut instances: BTreeSet<PluginInstanceId> = BTreeSet::new();
    for s in m.strips().values() {
        let ctx = s.id.to_string();
        if s.id.0 >= c.strip {
            push(&ctx, ModelError::range("counters.strip", s.id));
        }
        if let Err(e) = check_strip_values(s) {
            push(&ctx, e);
        }
        match s.kind {
            StripKind::Instrument(dest) | StripKind::InstrumentOutput(dest, _) => {
                let plugin = matches!(
                    doc.instruments().get(&dest).map(|d| &d.kind),
                    Some(DestKind::PluginInstrument { .. })
                );
                if !plugin {
                    push(
                        &ctx,
                        ModelError::invalid(format!("{dest} is not a plugin instrument")),
                    );
                }
                if s.kind == StripKind::InstrumentOutput(dest, 0) {
                    push(&ctx, ModelError::range("instrument_output", 0));
                }
            }
            StripKind::AudioPath(o) => {
                if !doc.outputs().contains_key(&o) {
                    push(&ctx, ModelError::UnknownId(AnyId::Output(o)));
                }
            }
            StripKind::BuiltinSynth | StripKind::Bus | StripKind::Master => {}
        }
        if !matches!(s.kind, StripKind::Bus | StripKind::Master) {
            if let Some(prev) = kinds.insert(s.kind, s.id) {
                push(
                    &ctx,
                    ModelError::invalid(format!("duplicate {:?} strip (also {prev})", s.kind)),
                );
            }
        }
        for slot in s.chain() {
            if !instances.insert(slot.id) || slot.id.0 >= c.plugin {
                push(&ctx, ModelError::range("plugin.id", slot.id));
            }
        }
    }
    for d in doc.instruments().values() {
        let ctx = d.id.to_string();
        if let DestKind::PluginInstrument { slot } = &d.kind {
            if !kinds.contains_key(&StripKind::Instrument(d.id)) {
                push(
                    &ctx,
                    ModelError::invalid("plugin instrument has no instrument strip"),
                );
            }
            if !instances.insert(slot.id) || slot.id.0 >= c.plugin {
                push(&ctx, ModelError::range("plugin.id", slot.id));
            }
            if slot.sidechain.is_some() {
                push(
                    &ctx,
                    ModelError::invalid("an instrument's own slot has a sidechain"),
                );
            }
            if slot.params.values().any(|v| !v.is_finite()) {
                push(&ctx, ModelError::range("params", "non-finite value"));
            }
        }
    }
    if doc
        .instruments()
        .values()
        .any(|d| d.kind.is_builtin_synth())
        && !kinds.contains_key(&StripKind::BuiltinSynth)
    {
        push("mixer", ModelError::invalid("no built-in synth strip"));
    }
    for o in doc.outputs().keys() {
        if !kinds.contains_key(&StripKind::AudioPath(*o)) {
            push(
                &o.to_string(),
                ModelError::invalid("output path has no strip"),
            );
        }
    }
    if let Err(e) = check_routing(m) {
        push("mixer", e);
    }
    group_problems(m, c.group, &mut push);
    vca_problems(m, c.vca, &mut push);
    p
}

/// The VCAs' problems (plan groups-vcas Rulings 1, 4 and 6): every member
/// is a strip, not the master and listed once; IDs, names, sizes, levels
/// and modes are in range. A strip may be in many VCAs.
fn vca_problems(m: &Mixer, next: u64, push: &mut impl FnMut(&str, ModelError)) {
    for v in m.vcas().values() {
        let ctx = v.id.to_string();
        if v.id.0 >= next {
            push(&ctx, ModelError::range("counters.vca", v.id));
        }
        if let Err(e) = check_name("A VCA's name", &v.name) {
            push(&ctx, e);
        } else if v.name.trim() != v.name {
            push(&ctx, ModelError::invalid("A VCA's name is trimmed."));
        }
        if v.members.len() > MAX_MEMBERS {
            push(&ctx, ModelError::range("members", v.members.len()));
        }
        if let Err(e) = level("gain_db", v.gain_db) {
            push(&ctx, e);
        }
        if !VCA_MODES.contains(&v.automation) {
            push(&ctx, ModelError::range("automation", v.automation.name()));
        }
        let mut own: BTreeSet<StripId> = BTreeSet::new();
        for s in &v.members {
            if !m.strips().contains_key(s) {
                push(&ctx, ModelError::UnknownId(AnyId::Strip(*s)));
            } else if *s == m.master() {
                push(&ctx, ModelError::invalid("Master cannot join a VCA."));
            }
            if !own.insert(*s) {
                push(&ctx, ModelError::invalid(format!("{s} is listed twice")));
            }
        }
    }
}

/// The groups' problems (plan groups-vcas Rulings 1–4): every member is a
/// strip and not the master, no strip is in two groups, and IDs, names
/// and sizes are in range.
fn group_problems(m: &Mixer, next: u64, push: &mut impl FnMut(&str, ModelError)) {
    let mut held: BTreeMap<StripId, GroupId> = BTreeMap::new();
    for g in m.groups().values() {
        let ctx = g.id.to_string();
        if g.id.0 >= next {
            push(&ctx, ModelError::range("counters.group", g.id));
        }
        if let Err(e) = check_name("A group's name", &g.name) {
            push(&ctx, e);
        } else if g.name.trim() != g.name {
            push(&ctx, ModelError::invalid("A group's name is trimmed."));
        }
        if g.members.len() > MAX_MEMBERS {
            push(&ctx, ModelError::range("members", g.members.len()));
        }
        let mut own: BTreeSet<StripId> = BTreeSet::new();
        for s in &g.members {
            if !m.strips().contains_key(s) {
                push(&ctx, ModelError::UnknownId(AnyId::Strip(*s)));
            } else if *s == m.master() {
                push(&ctx, ModelError::invalid("Master cannot join a group."));
            }
            if !own.insert(*s) {
                push(&ctx, ModelError::invalid(format!("{s} is listed twice")));
            } else if let Some(other) = held.insert(*s, g.id) {
                push(&ctx, ModelError::invalid(format!("{s} is also in {other}")));
            }
        }
    }
}

/// Per strip, the strips audible while it is soloed (Plan Ruling 5):
/// itself and every strip downstream or upstream of it through outputs,
/// sends and loops (sidechains excluded). Shared by [`audible`] and the render
/// graph's automatable solos (Plan 4d Ruling 11).
pub fn solo_reach(m: &Mixer) -> BTreeMap<StripId, BTreeSet<StripId>> {
    let mut down: BTreeMap<StripId, Vec<StripId>> = BTreeMap::new();
    let mut up: BTreeMap<StripId, Vec<StripId>> = BTreeMap::new();
    for (a, b, k) in routing_edges(m) {
        if !matches!(k, EdgeKind::Sidechain(_)) {
            down.entry(a).or_default().push(b);
            up.entry(b).or_default().push(a);
        }
    }
    m.strips()
        .keys()
        .map(|&s| {
            let mut set = BTreeSet::from([s]);
            for adj in [&down, &up] {
                let mut stack = vec![s];
                let mut seen: BTreeSet<StripId> = BTreeSet::new();
                while let Some(n) = stack.pop() {
                    for x in adj.get(&n).into_iter().flatten() {
                        if seen.insert(*x) {
                            set.insert(*x);
                            stack.push(*x);
                        }
                    }
                }
            }
            (s, set)
        })
        .collect()
}

/// Strips that sound under the current solo state (Plan Ruling 5):
/// every strip when nothing is soloed; otherwise the soloed strips and
/// every strip downstream or upstream of one through outputs, sends and
/// loops.
/// A strip counts as soloed when its own switch or one of its VCAs' is on
/// (spec §2).
pub fn audible(m: &Mixer) -> BTreeSet<StripId> {
    let soloed = |s: &&Strip| s.solo || vca_soloed(m, s.id);
    if !m.strips().values().any(|s| soloed(&s)) {
        return m.strips().keys().copied().collect();
    }
    let reach = solo_reach(m);
    m.strips()
        .values()
        .filter(soloed)
        .filter_map(|s| reach.get(&s.id))
        .flatten()
        .copied()
        .collect()
}
