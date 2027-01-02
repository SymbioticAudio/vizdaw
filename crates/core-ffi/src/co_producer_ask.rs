//! The one ask rule (gap slice spec §5.3): from a previewed step's diff,
//! and who owns each thing it names, whether each approval-sheet item
//! needs the composer's yes. [`base_rule`] reads each item's own flag;
//! the cross-cutting safety rules then run over the whole step, in
//! [`RULES`] order, each a named function carrying its plan's code and
//! words.
//!
//! `edit.undo`, `edit.redo` (Ruling 7) and `file.save` keep their own
//! branches in [`crate::co_producer::preview_document`].

use crate::co_producer::ChangeItemRow;
use crate::mixer_chores::PluginLookup;
use core_model::command::Command;
use core_model::diff::{self, ChangeItem};
use core_model::document::Document;

/// One previewed step: the clone's song before and after `cmds`.
#[derive(Debug, Clone, Copy)]
pub struct Step<'a> {
    /// The song before the step.
    pub before: &'a Document,
    /// The song after it.
    pub after: &'a Document,
    /// The core-model commands it ran.
    pub cmds: &'a [Command],
}

/// A cross-cutting rule: it may make rows ask, add to their words, or
/// add rows of its own; it never makes a row stop asking.
pub type Rule = fn(&Step<'_>, &mut Vec<ChangeItemRow>);

/// The cross-cutting rules, by name, in the order [`decide`] runs them.
pub const RULES: &[(&str, Rule)] = &[
    ("solo", solo_rule),
    ("bus_cut", bus_cut_rule),
    ("feeds_composers_bus", feeds_composers_bus_rule),
    ("into_composers_strip", into_composers_strip_rule),
    ("synth_sound", synth_sound_rule),
    ("loop_layers", loop_layers_rule),
    ("loop_output", loop_output_rule),
    ("unlock", unlock_rule),
];

/// `items` (the step's diff) as sheet rows: [`base_rule`], then each of
/// [`RULES`] in order. `_host` is the preview's plug-in lookup; no rule
/// reads it yet.
pub fn decide(
    step: &Step<'_>,
    items: Vec<ChangeItem>,
    _host: &dyn PluginLookup,
) -> Vec<ChangeItemRow> {
    let mut rows = base_rule(items);
    for (_, rule) in RULES {
        rule(step, &mut rows);
    }
    rows
}

/// Each item by its own flag (plan 8b Ruling 2, spec §5.3): it asks
/// unless everything it changes was Co-Producer's and it takes nothing
/// away, or it is new ("added": Co-Producer made it in this step, §12
/// C3). Song-wide items carry no owner flag, so they always ask; a
/// sequence-level one ([`diff::sequence_level`]) asks in its own right,
/// even a marker the diff pairs as added (§12 C4, gap slice Task 11).
pub fn base_rule(items: Vec<ChangeItem>) -> Vec<ChangeItemRow> {
    items
        .into_iter()
        .map(|i| ChangeItemRow {
            composers_work: diff::sequence_level(&i) || (i.change != "added" && !i.co_producers),
            thing: i.thing,
            change: i.change,
        })
        .collect()
}

const SOLOED: &str = "soloed: other tracks are silent while it's on";
const UNSOLOED: &str = "unsoloed: other tracks play again";

/// A track's thing as the diff names it: its place in `after`'s
/// sequence, its name in `before`.
fn track_thing(
    before: &Document,
    after: &Document,
    seq: core_model::ids::SeqId,
    lane: core_model::ids::LaneId,
) -> Option<String> {
    let name = &before.lane(seq, lane).ok()?.name;
    let i = after
        .sequence(seq)
        .ok()?
        .lanes
        .iter()
        .position(|l| l.id == lane)?;
    Some(format!("Track {}, {}", i + 1, diff::shown_name(name)))
}

/// The tracks whose solo changed from `before` to `after`, by their
/// thing, with the solo now.
fn lane_solo_changes(before: &Document, after: &Document) -> Vec<(String, bool)> {
    before
        .sequences()
        .values()
        .flat_map(|s| s.lanes.iter().map(move |l| (s.id, l)))
        .filter_map(|(seq, b)| {
            let a = after.lane(seq, b.id).ok()?;
            (b.solo != a.solo)
                .then(|| track_thing(before, after, seq, b.id).map(|t| (t, a.solo)))
                .flatten()
        })
        .collect()
}

/// Any solo change asks, whoever's strip or track it is (plan 8d; gap
/// slice spec §5.3): a solo silences everything outside its reach, the
/// composer's tracks included. A strip's or a track's solo, a VCA's solo
/// (or which strips a soloed VCA holds), and automation written to a
/// strip's solo each make the item that names it ask, and each strip or
/// track gets a line saying so.
pub fn solo_rule(step: &Step<'_>, rows: &mut Vec<ChangeItemRow>) {
    use core_model::automation::AutomationTarget;
    let (before, after) = (step.before, step.after);
    let mut soloed = solo_changes(before, after);
    soloed.extend(lane_solo_changes(before, after));
    let vca_solo = vca_solo_changed(before, after);
    // Plan 8e Ruling 4: a solo target asks on any strip.
    let automated: Vec<String> = step
        .cmds
        .iter()
        .filter_map(|c| match c {
            Command::WriteAutomation(w) => match w.target {
                AutomationTarget::StripSolo(strip) => before
                    .mixer()
                    .strip(strip)
                    .ok()
                    .map(|s| format!("Strip {}", diff::shown_name(&s.name))),
                _ => None,
            },
            _ => None,
        })
        .collect();
    for r in rows.iter_mut() {
        if soloed.iter().any(|(thing, _)| *thing == r.thing)
            || automated.contains(&r.thing)
            || (vca_solo && r.thing.starts_with("VCA "))
        {
            r.composers_work = true;
        }
    }
    let line = |on: bool| if on { SOLOED } else { UNSOLOED };
    rows.extend(soloed.into_iter().map(|(thing, on)| ChangeItemRow {
        thing,
        change: line(on).into(),
        composers_work: true,
    }));
    rows.extend(automated.into_iter().map(|thing| ChangeItemRow {
        thing,
        change: SOLOED.into(),
        composers_work: true,
    }));
}

/// Plan 8e Task 6c: silencing or re-routing a Co-Producer bus the
/// composer's tracks feed asks, and its item says whose tracks go silent
/// or where they now reach ([`cut_lines`]).
pub fn bus_cut_rule(step: &Step<'_>, rows: &mut Vec<ChangeItemRow>) {
    let lines = cut_lines(step.before, step.after, step.cmds);
    *rows = with_cut_lines(std::mem::take(rows), lines);
}

/// A change to what feeds a bus of the composer's (plan 8d Ruling 2)
/// asks for every item but a new one's.
// Every rule has the one signature, [`Rule`].
#[allow(clippy::ptr_arg)]
pub fn feeds_composers_bus_rule(step: &Step<'_>, rows: &mut Vec<ChangeItemRow>) {
    if crate::mixer_chores::feeds_composers_bus(step.before, step.after) {
        for r in rows.iter_mut().filter(|r| r.change != "added") {
            r.composers_work = true;
        }
    }
}

/// Plan 8e final review Minor 2: routing a track into a strip that is
/// not Co-Producer's makes that track's item ask. So does pointing a
/// track at a MIDI destination that is not Co-Producer's instrument (the
/// slice's final review I4): the composer's instrument, an external MIDI
/// destination or the Built-in Synth, which every track shares.
// Every rule has the one signature, [`Rule`].
#[allow(clippy::ptr_arg)]
pub fn into_composers_strip_rule(step: &Step<'_>, rows: &mut Vec<ChangeItemRow>) {
    use core_model::command::LaneCmd;
    for c in step.cmds {
        let (seq, lane) = match c {
            Command::Lane(LaneCmd::SetOutput { seq, lane, .. })
                if into_composers_strip(step.before, c) =>
            {
                (seq, lane)
            }
            Command::Lane(LaneCmd::SetDest {
                seq,
                lane,
                dest: Some(d),
            }) if !own_instrument(step.after, *d) => (seq, lane),
            _ => continue,
        };
        let Some(thing) = track_thing(step.before, step.after, *seq, *lane) else {
            continue;
        };
        for r in rows.iter_mut().filter(|r| r.thing == thing) {
            r.composers_work = true;
        }
    }
}

/// Plan 8e Task 6b: a Built-in Synth's sound is every track's that plays
/// it, so its item always asks.
// Every rule has the one signature, [`Rule`].
#[allow(clippy::ptr_arg)]
pub fn synth_sound_rule(_step: &Step<'_>, rows: &mut Vec<ChangeItemRow>) {
    for r in rows.iter_mut().filter(|r| r.thing == "Built-in Synth") {
        r.composers_work = true;
    }
}

/// What is recorded in a looper is the composer's, whoever made its strip
/// (looper plan Task 10): its strip's item asks when the step changes which
/// of a loop's layers sound, or Reverse or Half on a loop that has layers.
/// The options, a loop's length and its level are as the strip is.
// Every rule has the one signature, [`Rule`].
#[allow(clippy::ptr_arg)]
pub fn loop_layers_rule(step: &Step<'_>, rows: &mut Vec<ChangeItemRow>) {
    for (strip, slot) in step.before.mixer().slots() {
        let now = step.after.plugin_slot(slot.id);
        let now = now.and_then(|p| p.looper.as_deref());
        let (Some(was), Some(now)) = (slot.looper.as_deref(), now) else {
            continue;
        };
        let plays_otherwise = was.loops.iter().zip(&now.loops).any(|(a, b)| {
            !a.layers.is_empty()
                && ((a.shown, a.reverse, a.half) != (b.shown, b.reverse, b.half)
                    || a.layers != b.layers)
        });
        let Ok(strip) = step.before.mixer().strip(strip) else {
            continue;
        };
        if plays_otherwise {
            let thing = format!("Strip {}", diff::shown_name(&strip.name));
            for r in rows.iter_mut().filter(|r| r.thing == thing) {
                r.composers_work = true;
            }
        }
    }
}

/// A loop's output is what feeds a bus, as a strip's is: one that is set to a
/// bus of the composer's, or taken away from it (as when its looper is
/// removed), makes the looper's strip's item ask, whoever's looper it is.
// Every rule has the one signature, [`Rule`].
#[allow(clippy::ptr_arg)]
pub fn loop_output_rule(step: &Step<'_>, rows: &mut Vec<ChangeItemRow>) {
    use core_model::mixer::StripKind;
    use core_model::mixer_rules::{EdgeKind, routing_edges};
    use std::collections::BTreeSet;
    let strip = |id| step.before.mixer().strip(id);
    let into = |doc: &Document| -> BTreeSet<_> {
        let mut edges = routing_edges(doc.mixer());
        edges.retain(|(_, to, kind)| {
            let composers =
                |to| strip(to).is_ok_and(|s| s.kind == StripKind::Bus && !s.co_producer);
            matches!(kind, EdgeKind::Loop(..)) && composers(*to)
        });
        edges.into_iter().collect()
    };
    for (from, _, _) in into(step.before).symmetric_difference(&into(step.after)) {
        let Ok(from) = strip(*from) else {
            continue;
        };
        let thing = format!("Strip {}", diff::shown_name(&from.name));
        for r in rows.iter_mut().filter(|r| r.thing == thing) {
            r.composers_work = true;
        }
    }
}

/// What a line says of a locked track that an Undo or Redo changes.
const CHANGED_LOCKED: &str = "changed, though it is locked";
/// What it says of one that an Undo or Redo deletes.
const DELETED_LOCKED: &str = "deleted, though it is locked";

/// A locked track the step does not leave as it was. The composer is asked
/// about it every time, whoever's track it is: a lock is their word that
/// nothing on it changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockLine {
    /// The track's thing, as the diff names it.
    thing: String,
    /// Its thing with its sequence, when `thing` could be another track.
    in_sequence: Option<String>,
    /// What the sheet says of it.
    words: &'static str,
}

impl LockLine {
    /// The thing its row names.
    fn shown(&self) -> &str {
        self.in_sequence.as_deref().unwrap_or(&self.thing)
    }

    /// Whether `r` is the row that says it.
    fn is(&self, r: &ChangeItemRow) -> bool {
        // The diff joins an unlock to the track's other changes.
        let joined = || r.change.split(", ").any(|part| part == self.words);
        r.thing == self.shown() && (r.change == self.words || joined())
    }
}

/// The line that says `words` of locked track `lane` of `seq`, the track
/// placed as [`track_thing`] does. It names the sequence too when another
/// one has a track of the same name and place.
fn lock_line(
    before: &Document,
    after: &Document,
    (seq, lane): (core_model::ids::SeqId, core_model::ids::LaneId),
    words: &'static str,
) -> Option<LockLine> {
    let thing = track_thing(before, after, seq, lane)?;
    let others = before.sequences().values().filter(|s| s.id != seq);
    let alike = others
        .flat_map(|s| s.lanes.iter().map(move |l| (s.id, l.id)))
        .any(|(s, l)| {
            let place = if after.lane(s, l).is_ok() {
                after
            } else {
                before
            };
            track_thing(before, place, s, l).as_ref() == Some(&thing)
        });
    let in_sequence = alike.then(|| {
        let i = after.sequences().keys().position(|s| *s == seq);
        let name = before.sequence(seq).map(|s| diff::shown_name(&s.name));
        let (i, name) = (i.unwrap_or_default() + 1, name.unwrap_or_default());
        format!("{thing} (Sequence {i}, {name})")
    });
    Some(LockLine {
        thing,
        in_sequence,
        words,
    })
}

/// The locked tracks that the step from `before` to `after` unlocks.
pub fn unlocked(before: &Document, after: &Document) -> Vec<LockLine> {
    let lanes = before.sequences().values();
    lanes
        .flat_map(|s| s.lanes.iter().map(move |l| (s.id, l)))
        .filter(|(seq, l)| l.locked && after.lane(*seq, l.id).is_ok_and(|a| !a.locked))
        .filter_map(|(seq, l)| lock_line(before, after, (seq, l.id), diff::UNLOCKED))
        .collect()
}

/// [`unlocked`] for an Undo or Redo, which restores a whole song and never
/// meets the lock: also the tracks it leaves locked and changes, and those
/// it deletes. An unlock inside a request, which is one step, shows only so.
pub fn unlocked_or_changed(before: &Document, after: &Document) -> Vec<LockLine> {
    let mut lines = unlocked(before, after);
    for (seq, lane) in core_model::lock::changed_locked(before, after) {
        let line = match after.lane(seq, lane) {
            Ok(l) if !l.locked => continue,
            Ok(_) => lock_line(before, after, (seq, lane), CHANGED_LOCKED),
            // Gone: its place is the one it had.
            Err(_) => lock_line(before, before, (seq, lane), DELETED_LOCKED),
        };
        lines.extend(line);
    }
    lines
}

/// Makes `rows` ask about each of `lines`' tracks, with a row for each line
/// that no row says yet (the diff's words may be cut short).
pub fn say_lock_lines(lines: &[LockLine], rows: &mut Vec<ChangeItemRow>) {
    for line in lines {
        for r in rows.iter_mut().filter(|r| r.thing == line.thing) {
            r.composers_work = true;
        }
        // The diff's row for it gets the sequence's name.
        let plain = |r: &&mut ChangeItemRow| r.thing == line.thing && r.change == line.words;
        if let Some(name) = &line.in_sequence
            && let Some(r) = rows.iter_mut().find(plain)
        {
            r.thing = name.clone();
        }
        if !rows.iter().any(|r| line.is(r)) {
            rows.push(ChangeItemRow {
                thing: line.shown().to_owned(),
                change: line.words.into(),
                composers_work: true,
            });
        }
    }
}

/// `rows` as those that say one of `lines`, and the rest, each in order.
pub fn lock_lines_first(
    lines: &[LockLine],
    rows: Vec<ChangeItemRow>,
) -> (Vec<ChangeItemRow>, Vec<ChangeItemRow>) {
    rows.into_iter()
        .partition(|r| lines.iter().any(|l| l.is(r)))
}

/// Unlocking a track asks, whoever's track it is ([`unlocked`]).
pub fn unlock_rule(step: &Step<'_>, rows: &mut Vec<ChangeItemRow>) {
    say_lock_lines(&unlocked(step.before, step.after), rows);
}

/// True when destination `dest` is an instrument of Co-Producer's in
/// `doc` (the song after the step, so an instrument the step made counts):
/// a plug-in instrument whose slot or strip is Co-Producer's. An
/// external MIDI destination and the Built-in Synth never are.
fn own_instrument(doc: &core_model::document::Document, dest: core_model::ids::DestId) -> bool {
    use core_model::document::DestKind;
    use core_model::mixer::StripKind;
    let Some(d) = doc.instruments().get(&dest) else {
        return false;
    };
    let DestKind::PluginInstrument { slot } = &d.kind else {
        return false;
    };
    slot.co_producer
        || doc
            .mixer()
            .strips()
            .values()
            .any(|s| s.kind == StripKind::Instrument(dest) && s.co_producer)
}

/// True when `cmd` sets a track's output to a path whose strip in
/// `before` is not Co-Producer's (plan 8e final review Minor 2).
fn into_composers_strip(
    before: &core_model::document::Document,
    cmd: &core_model::command::Command,
) -> bool {
    use core_model::command::{Command, LaneCmd};
    let Command::Lane(LaneCmd::SetOutput {
        output: Some(o), ..
    }) = cmd
    else {
        return false;
    };
    before
        .mixer()
        .strips()
        .values()
        .any(|s| s.kind == core_model::mixer::StripKind::AudioPath(*o) && !s.co_producer)
}

/// The strips whose solo changed from `before` to `after`, as the list
/// names them ("Strip <name>", by the name before), with the solo now.
/// Controller ruling (plan 8d Task 4 review): every solo change asks, on
/// any strip, on or off, since a solo silences every strip outside its
/// reach, the composer's tracks included.
fn solo_changes(
    before: &core_model::document::Document,
    after: &core_model::document::Document,
) -> Vec<(String, bool)> {
    let now = after.mixer().strips();
    before
        .mixer()
        .order()
        .iter()
        .chain(std::iter::once(&before.mixer().master()))
        .filter_map(|id| {
            let (b, a) = (before.mixer().strip(*id).ok()?, now.get(id)?);
            (b.solo != a.solo).then(|| (format!("Strip {}", diff::shown_name(&b.name)), a.solo))
        })
        .collect()
}

/// Whether the step from `before` to `after` changes a VCA's solo, or
/// which strips a soloed VCA holds (groups-vcas-transport Task 7). A VCA
/// solo asks as every solo change does (plan 8d): it silences every strip
/// outside its reach, the composer's tracks included.
fn vca_solo_changed(
    before: &core_model::document::Document,
    after: &core_model::document::Document,
) -> bool {
    use core_model::groups::vca_soloed;
    let (b, a) = (before.mixer(), after.mixer());
    let soloed = |m: &core_model::mixer::Mixer, v| m.vcas().get(&v).is_some_and(|x| x.solo);
    b.vcas()
        .keys()
        .chain(a.vcas().keys())
        .any(|v| soloed(b, *v) != soloed(a, *v))
        || b.strips()
            .keys()
            .chain(a.strips().keys())
            .any(|s| vca_soloed(b, *s) != vca_soloed(a, *s))
}

/// How a change to a Co-Producer bus cuts off what feeds it (owner,
/// 2026-11-17; plan 8e Task 6c): it goes silent, or its output goes
/// elsewhere.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Cut {
    /// Removed, muted, or its fader set to −∞, by hand or by automation.
    Silent,
    /// Its output changed to this.
    Rerouted(core_model::mixer::Output),
}

/// The strips that feed strip `bus` in `doc`, by output, send or a loop's
/// output, directly or through other buses, in display order; never `bus`
/// itself. A sidechain is not heard through the strip it goes to.
fn feeders(
    doc: &core_model::document::Document,
    bus: core_model::ids::StripId,
) -> Vec<core_model::ids::StripId> {
    use core_model::mixer_rules::{EdgeKind, routing_edges};
    let m = doc.mixer();
    let mut edges = routing_edges(m);
    edges.retain(|(_, _, kind)| !matches!(kind, EdgeKind::Sidechain(_)));
    let mut reached = std::collections::BTreeSet::from([bus]);
    let mut todo = vec![bus];
    while let Some(t) = todo.pop() {
        for (from, to, _) in &edges {
            if *to == t && reached.insert(*from) {
                todo.push(*from);
            }
        }
    }
    reached.remove(&bus);
    let mut ids: Vec<_> = m
        .order()
        .iter()
        .copied()
        .filter(|id| reached.contains(id))
        .collect();
    ids.extend(reached.into_iter().filter(|id| !m.order().contains(id)));
    ids
}

/// "Kick", "Kick and Snare", "Kick, Snare and Bass", "Kick, Snare, Bass
/// and 2 more"; with whether it names more than one.
fn names_text(names: &[String]) -> (String, bool) {
    const SHOWN: usize = 3;
    let plural = names.len() > 1;
    let text = match names {
        [] => String::new(),
        [one] => one.clone(),
        _ if names.len() > SHOWN => format!(
            "{} and {} more",
            names
                .iter()
                .take(SHOWN)
                .cloned()
                .collect::<Vec<_>>()
                .join(", "),
            names.len() - SHOWN
        ),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    };
    (text, plural)
}

/// Whether the step fades strip `bus` (as `after` has it) to −∞ by a VCA's
/// automation: `cmds` write a point that takes it there on a VCA holding
/// it in `after`, or it joins a VCA whose points already do.
fn faded_by_vca(
    before: &core_model::document::Document,
    after: &core_model::document::Document,
    cmds: &[core_model::command::Command],
    bus: &core_model::mixer::Strip,
) -> bool {
    use core_model::automation::{AutomationTarget, fader_db};
    use core_model::command::Command;
    use core_model::event::EventBody;
    use core_model::groups::{heard_db, vca_sum, vcas_of};
    use core_model::mixer::GAIN_FLOOR_DB;
    vcas_of(after.mixer(), bus.id).any(|vca| {
        let target = AutomationTarget::VcaFader(vca.id);
        let silent = |v: f64| {
            let levels = vcas_of(after.mixer(), bus.id).map(|x| {
                if x.id == vca.id {
                    fader_db(v)
                } else {
                    x.gain_db
                }
            });
            heard_db(bus.gain_db, vca_sum(levels)) <= GAIN_FLOOR_DB
        };
        let written = cmds.iter().any(|c| {
            matches!(c, Command::WriteAutomation(w)
                if w.target == target && w.points.iter().any(|(_, v)| silent(*v)))
        });
        let joined = !vcas_of(before.mixer(), bus.id).any(|x| x.id == vca.id);
        written
            || joined
                && after
                    .sequences()
                    .values()
                    .flat_map(|q| q.lanes.iter())
                    .filter_map(|l| l.active())
                    .flat_map(|take| take.events.values())
                    .any(|e| {
                        matches!(e.body, EventBody::Automation { target: t, value, .. }
                            if t == target && silent(value))
                    })
    })
}

/// Plan 8e Task 6c: each Co-Producer bus (in `before`) that the step from
/// `before` to `after` removes, mutes, sets to −∞ or re-routes, as heard
/// (its own mute and fader with its VCAs' mutes and levels), or whose automation
/// in `cmds` mutes it (a point of 1) or sets its fader to −∞ (or that of a
/// VCA that then holds it, as does joining a VCA with such points: see
/// [`faded_by_vca`]), while a strip
/// not Co-Producer's feeds it, directly or through other buses. Each is
/// its item's thing ("Strip <name>") and the line its item adds. Unmuting,
/// other fader moves and everything else stay free.
fn cut_lines(
    before: &core_model::document::Document,
    after: &core_model::document::Document,
    cmds: &[core_model::command::Command],
) -> Vec<(String, String)> {
    use core_model::automation::{AutomationTarget, fader_db, switch_on};
    use core_model::command::Command;
    use core_model::groups::{heard_db, vca_muted, vca_offset_db};
    use core_model::mixer::{GAIN_FLOOR_DB, Output, StripKind};
    let automated = |bus: core_model::ids::StripId| {
        cmds.iter().any(|c| match c {
            Command::WriteAutomation(w) => match w.target {
                AutomationTarget::StripMute(s) if s == bus => {
                    w.points.iter().any(|(_, v)| switch_on(*v))
                }
                AutomationTarget::StripFader(s) if s == bus => {
                    w.points.iter().any(|(_, v)| fader_db(*v) <= GAIN_FLOOR_DB)
                }
                _ => false,
            },
            _ => false,
        })
    };
    let mut out = Vec::new();
    for id in before.mixer().order() {
        let Ok(b) = before.mixer().strip(*id) else {
            continue;
        };
        if b.kind != StripKind::Bus || !b.co_producer {
            continue;
        }
        // Fix round 1: a removed bus silences what reaches it, as a mute
        // does. Groups-vcas-transport Task 7 fix round 1: what is heard
        // decides, so a VCA's mute, or its level taking the bus to −∞
        // (by `mixer.set_vca`, or by assigning the bus to such a VCA),
        // silences it as its own mute or fader would.
        let muted = |d: &core_model::document::Document, s: &core_model::mixer::Strip| {
            s.mute || vca_muted(d.mixer(), s.id)
        };
        let heard = |d: &core_model::document::Document, s: &core_model::mixer::Strip| {
            heard_db(s.gain_db, vca_offset_db(d.mixer(), s.id))
        };
        let cut = match after.mixer().strip(*id) {
            Err(_) => Cut::Silent,
            Ok(a)
                if (!muted(before, b) && muted(after, a))
                    || (heard(before, b) > GAIN_FLOOR_DB && heard(after, a) <= GAIN_FLOOR_DB)
                    || automated(*id)
                    || faded_by_vca(before, after, cmds, a) =>
            {
                Cut::Silent
            }
            Ok(a) if b.output != a.output => Cut::Rerouted(a.output),
            Ok(_) => continue,
        };
        let names: Vec<String> = feeders(before, *id)
            .into_iter()
            .filter_map(|f| before.mixer().strip(f).ok())
            .filter(|f| !f.co_producer)
            .map(|f| diff::shown_name(&f.name))
            .collect();
        if names.is_empty() {
            continue;
        }
        let (who, plural) = names_text(&names);
        let line = match cut {
            Cut::Silent => {
                format!(
                    "{who} {} silent through it",
                    if plural { "go" } else { "goes" }
                )
            }
            Cut::Rerouted(o) => {
                let to = match o {
                    Output::Master => after.mixer().master(),
                    Output::Bus(x) => x,
                };
                let to = after
                    .mixer()
                    .strip(to)
                    .map(|x| diff::shown_name(&x.name))
                    .unwrap_or_else(|_| "another strip".into());
                format!(
                    "{who} now {} {to} through it",
                    if plural { "reach" } else { "reaches" }
                )
            }
        };
        out.push((format!("Strip {}", diff::shown_name(&b.name)), line));
    }
    out
}

/// `rows` with each of `lines` added after its strip item's parts (the
/// last item of that thing, not counting [`solo_rule`]'s lines), which
/// then asks; an item of its own when the step lists none for it.
fn with_cut_lines(
    mut rows: Vec<ChangeItemRow>,
    lines: Vec<(String, String)>,
) -> Vec<ChangeItemRow> {
    for (thing, line) in lines {
        let solo_line = |r: &ChangeItemRow| r.change == SOLOED || r.change == UNSOLOED;
        match rows
            .iter_mut()
            .rev()
            .find(|r| r.thing == thing && !solo_line(r))
        {
            Some(r) => {
                r.change = format!("{}; {line}", r.change);
                r.composers_work = true;
            }
            None => rows.push(ChangeItemRow {
                thing,
                change: line,
                composers_work: true,
            }),
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_engine::fixtures::{Builder, demo_audio_document};
    use core_model::command::{LaneCmd, MixerCmd, apply};
    use core_model::history::History;
    use core_model::ids::StripId;
    use core_model::mixer::{Output, StripKind};
    use core_model::selection::ViewFilter;

    fn run(d: &Document, c: Command) -> Document {
        apply(d, &c).unwrap().doc
    }

    /// `c` applied with Co-Producer acting, so what it makes is marked.
    fn acting(d: &Document, c: Command) -> Document {
        let mut h = History::new(d.clone());
        h.begin_request("help").unwrap();
        h.set_acting(true).unwrap();
        h.execute(&c, &ViewFilter::default()).unwrap();
        h.doc().clone()
    }

    fn row(thing: &str, change: &str, composers_work: bool) -> ChangeItemRow {
        ChangeItemRow {
            thing: thing.into(),
            change: change.into(),
            composers_work,
        }
    }

    fn strip(d: &Document, name: &str) -> StripId {
        d.mixer()
            .strips()
            .values()
            .find(|s| s.name == name)
            .unwrap()
            .id
    }

    fn add_bus(name: &str) -> Command {
        Command::Mixer(MixerCmd::AddBus {
            name: name.into(),
            index: None,
        })
    }

    /// The step's rows by its own flags, then `rule`.
    fn ruled(
        before: &Document,
        after: &Document,
        cmds: &[Command],
        rule: Rule,
    ) -> Vec<ChangeItemRow> {
        let step = Step {
            before,
            after,
            cmds,
        };
        let mut rows = base_rule(diff::describe(before, after));
        rule(&step, &mut rows);
        rows
    }

    #[test]
    fn base_rule_reads_each_items_flag() {
        let items = vec![
            ChangeItem {
                thing: "Track 1, Keys".into(),
                change: "renamed to \"Pad\"".into(),
                co_producers: true,
            },
            ChangeItem {
                thing: "Track 2, Bass".into(),
                change: "renamed to \"Sub\"".into(),
                co_producers: false,
            },
            ChangeItem {
                thing: "Strip Verb".into(),
                change: "added".into(),
                co_producers: false,
            },
        ];
        assert_eq!(
            base_rule(items),
            vec![
                row("Track 1, Keys", "renamed to \"Pad\"", false),
                row("Track 2, Bass", "renamed to \"Sub\"", true),
                row("Strip Verb", "added", false),
            ]
        );
    }

    /// Gap slice Task 11 (Task 3 review carry): every sequence-level item
    /// asks in its own right (§12 C4): a marker the diff calls added, and
    /// one wrongly flagged as Co-Producer's; a new sequence is an add.
    #[test]
    fn base_rule_asks_for_every_sequence_level_item() {
        let it = |thing: &str, change: &str, ours: bool| ChangeItem {
            thing: thing.into(),
            change: change.into(),
            co_producers: ours,
        };
        assert_eq!(
            base_rule(vec![
                it("Marker 2, Verse", "added", false),
                it("Marker 1, Intro", "moved to 9.1.0", true),
                it("Sequence 1, Song", "tempo at 5.1.0 120 BPM → 96 BPM", true),
                it("Sequence 2, Sketch", "added", false),
            ]),
            vec![
                row("Marker 2, Verse", "added", true),
                row("Marker 1, Intro", "moved to 9.1.0", true),
                row("Sequence 1, Song", "tempo at 5.1.0 120 BPM → 96 BPM", true),
                row("Sequence 2, Sketch", "added", false),
            ]
        );
    }

    /// Gap slice Task 15: a media item and the song's own settings are
    /// song-wide, so each of their items asks, a new one included.
    #[test]
    fn base_rule_asks_for_every_media_and_song_item() {
        let it = |thing: &str, change: &str| ChangeItem {
            thing: thing.into(),
            change: change.into(),
            co_producers: false,
        };
        assert_eq!(
            base_rule(vec![
                it("Media \"a.caf\"", "renamed to \"Lead\""),
                it("Media \"b.caf\"", "added"),
                it("The song", "song info changed (title)"),
                it("The song", "added"),
                it("Track 1, Media \"x\"", "added"),
                it("Strip The song", "added"),
            ]),
            vec![
                row("Media \"a.caf\"", "renamed to \"Lead\"", true),
                row("Media \"b.caf\"", "added", true),
                row("The song", "song info changed (title)", true),
                row("The song", "added", true),
                row("Track 1, Media \"x\"", "added", false),
                row("Strip The song", "added", false),
            ]
        );
    }

    /// Gap slice Task 13: a destination is song-wide, so each of its
    /// items asks, a new one included; no other kind of thing starts so.
    #[test]
    fn base_rule_asks_for_every_destination_item() {
        let it = |thing: &str, change: &str| ChangeItem {
            thing: thing.into(),
            change: change.into(),
            co_producers: false,
        };
        assert_eq!(
            base_rule(vec![
                it("Destination \"Hardware Synth\"", "added"),
                it(
                    "Destination \"Hardware Synth\"",
                    "return latency 0 ms → 12 ms"
                ),
                it("Track 1, Destination \"x\"", "added"),
                it("Strip Destination \"x\"", "added"),
                it("Built-in Synth", "sound Piano → Pad"),
            ]),
            vec![
                row("Destination \"Hardware Synth\"", "added", true),
                row(
                    "Destination \"Hardware Synth\"",
                    "return latency 0 ms → 12 ms",
                    true
                ),
                row("Track 1, Destination \"x\"", "added", false),
                row("Strip Destination \"x\"", "added", false),
                row("Built-in Synth", "sound Piano → Pad", true),
            ]
        );
    }

    #[test]
    fn solo_rule_asks_for_a_strip_solo() {
        let b = Builder::new();
        let before = acting(b.doc(), add_bus("Drums"));
        let drums = strip(&before, "Drums (Co-Producer)");
        let cmds = [Command::Mixer(MixerCmd::SetSolo {
            strip: drums,
            solo: true,
        })];
        let after = run(&before, cmds[0].clone());
        let thing = "Strip Drums (Co-Producer)";
        assert_eq!(
            base_rule(diff::describe(&before, &after)),
            vec![row(thing, "soloed", false)]
        );
        assert_eq!(
            ruled(&before, &after, &cmds, solo_rule),
            vec![row(thing, "soloed", true), row(thing, SOLOED, true)]
        );
        // Unsoloing asks too.
        assert_eq!(
            ruled(&after, &before, &[], solo_rule),
            vec![row(thing, "unsoloed", true), row(thing, UNSOLOED, true)]
        );
    }

    #[test]
    fn solo_rule_asks_for_a_lane_solo() {
        let mut b = Builder::new();
        let (seq, _) = b.sequence("Song", "Keys", None).unwrap();
        let before = acting(
            b.doc(),
            Command::Lane(LaneCmd::Add {
                seq,
                name: "Bass".into(),
                index: None,
            }),
        );
        let bass = before.sequence(seq).unwrap().lanes[1].id;
        let solo = |d: &Document, on| {
            run(
                d,
                Command::Lane(LaneCmd::SetFlags {
                    seq,
                    lane: bass,
                    mute: None,
                    solo: Some(on),
                    arm: None,
                }),
            )
        };
        let after = solo(&before, true);
        let thing = "Track 2, Bass (Co-Producer)";
        assert_eq!(
            base_rule(diff::describe(&before, &after)),
            vec![row(thing, "soloed", false)]
        );
        assert_eq!(
            ruled(&before, &after, &[], solo_rule),
            vec![row(thing, "soloed", true), row(thing, SOLOED, true)]
        );
        assert_eq!(
            ruled(&after, &solo(&after, false), &[], solo_rule),
            vec![row(thing, "unsoloed", true), row(thing, UNSOLOED, true)]
        );
    }

    #[test]
    fn bus_cut_rule_adds_the_line() {
        let mut b = Builder::new();
        let drums = b.bus("Drums").unwrap();
        let with = acting(b.doc(), add_bus("Verb"));
        let verb = strip(&with, "Verb (Co-Producer)");
        // The composer's bus feeds Co-Producer's.
        let before = run(
            &with,
            Command::Mixer(MixerCmd::SetOutput {
                strip: drums,
                output: Output::Bus(verb),
            }),
        );
        let cmds = [Command::Mixer(MixerCmd::SetMute {
            strip: verb,
            mute: true,
        })];
        let after = run(&before, cmds[0].clone());
        let thing = "Strip Verb (Co-Producer)";
        assert_eq!(
            base_rule(diff::describe(&before, &after)),
            vec![row(thing, "muted", false)]
        );
        assert_eq!(
            ruled(&before, &after, &cmds, bus_cut_rule),
            vec![row(thing, "muted; Drums goes silent through it", true)]
        );
        // With nothing of the composer's feeding it, muting stays free.
        let alone = run(&with, cmds[0].clone());
        assert_eq!(
            ruled(&with, &alone, &cmds, bus_cut_rule),
            vec![row(thing, "muted", false)]
        );
        // A sidechain is not heard through the strip it is on.
        let add = Command::Mixer(MixerCmd::AddInsert {
            strip: verb,
            index: None,
            plugin: core_host::builtin::looper::looper_ref(),
        });
        let listens = acting(&with, add);
        let slot = listens.mixer().strip(verb).unwrap().inserts[0].id;
        let source = Some(drums);
        let listens = run(
            &listens,
            Command::Mixer(MixerCmd::SetSidechain { slot, source }),
        );
        let muted = run(&listens, cmds[0].clone());
        assert_eq!(
            ruled(&listens, &muted, &cmds, bus_cut_rule),
            vec![row(thing, "muted", false)]
        );
    }

    #[test]
    fn bus_cut_rule_skips_the_solo_line() {
        let mut rows = vec![
            row("Strip Verb", "muted, soloed", false),
            row("Strip Verb", SOLOED, true),
        ];
        rows = with_cut_lines(
            rows,
            vec![("Strip Verb".into(), "Drums goes silent through it".into())],
        );
        assert_eq!(
            rows,
            vec![
                row(
                    "Strip Verb",
                    "muted, soloed; Drums goes silent through it",
                    true
                ),
                row("Strip Verb", SOLOED, true),
            ]
        );
    }

    #[test]
    fn feeds_composers_bus_rule_asks_for_all_but_added() {
        let mut b = Builder::new();
        let drums = b.bus("Drums").unwrap();
        let before = acting(b.doc(), add_bus("Verb"));
        let verb = strip(&before, "Verb (Co-Producer)");
        let cmds = [Command::Mixer(MixerCmd::SetOutput {
            strip: verb,
            output: Output::Bus(drums),
        })];
        let after = run(&before, cmds[0].clone());
        let mut rows = base_rule(diff::describe(&before, &after));
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert!(!rows[0].composers_work, "{rows:?}");
        rows.push(row("Strip Room (Co-Producer)", "added", false));
        let step = Step {
            before: &before,
            after: &after,
            cmds: &cmds,
        };
        feeds_composers_bus_rule(&step, &mut rows);
        assert!(rows[0].composers_work, "{rows:?}");
        assert!(!rows[1].composers_work, "{rows:?}");
        // Routed to a bus of Co-Producer's instead, nothing of the
        // composer's changes.
        let room_song = acting(&before, add_bus("Room"));
        let room = strip(&room_song, "Room (Co-Producer)");
        let to_room = [Command::Mixer(MixerCmd::SetOutput {
            strip: verb,
            output: Output::Bus(room),
        })];
        let routed = run(&room_song, to_room[0].clone());
        let rows = ruled(&room_song, &routed, &to_room, feeds_composers_bus_rule);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert!(!rows[0].composers_work, "{rows:?}");
    }

    #[test]
    fn into_composers_strip_rule_asks_for_its_track() {
        let doc = demo_audio_document().unwrap();
        let (seq, i, lane, output) = doc
            .sequences()
            .values()
            .flat_map(|s| s.lanes.iter().enumerate().map(move |(i, l)| (s.id, i, l)))
            .find_map(|(seq, i, l)| l.audio_out.map(|o| (seq, i, l, o)))
            .unwrap();
        assert!(
            doc.mixer()
                .strips()
                .values()
                .any(|s| s.kind == StripKind::AudioPath(output) && !s.co_producer)
        );
        let thing = format!("Track {}, {}", i + 1, diff::shown_name(&lane.name));
        let cmds = [Command::Lane(LaneCmd::SetOutput {
            seq,
            lane: lane.id,
            output: Some(output),
        })];
        let mut rows = vec![
            row(&thing, "output none → Out", false),
            row("Strip Verb", "colour none → blue", false),
        ];
        let step = Step {
            before: &doc,
            after: &doc,
            cmds: &cmds,
        };
        into_composers_strip_rule(&step, &mut rows);
        assert_eq!(
            rows,
            vec![
                row(&thing, "output none → Out", true),
                row("Strip Verb", "colour none → blue", false),
            ]
        );
        // No output asks nothing.
        let none = [Command::Lane(LaneCmd::SetOutput {
            seq,
            lane: lane.id,
            output: None,
        })];
        let mut rows = vec![row(&thing, "output Out → none", false)];
        into_composers_strip_rule(
            &Step {
                before: &doc,
                after: &doc,
                cmds: &none,
            },
            &mut rows,
        );
        assert!(!rows[0].composers_work);
    }

    #[test]
    fn synth_sound_rule_always_asks() {
        let doc = Document::new();
        let mut rows = vec![
            row("Built-in Synth", "sound Piano → Pad", false),
            row("Track 1, Keys", "renamed to \"Pad\"", false),
        ];
        synth_sound_rule(
            &Step {
                before: &doc,
                after: &doc,
                cmds: &[],
            },
            &mut rows,
        );
        assert_eq!(
            rows,
            vec![
                row("Built-in Synth", "sound Piano → Pad", true),
                row("Track 1, Keys", "renamed to \"Pad\"", false),
            ]
        );
    }
}
