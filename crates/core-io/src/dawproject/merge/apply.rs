//! Applying a merge plan (plan 6e Task 6, Rulings 5–7 and 9–11): every
//! decision as commands, inside the caller's one transaction.
//!
//! **Order of commands:**
//!
//! 1. the buses theirs added;
//! 2. the tracks theirs added, as 6d's import adds them (`apply_tracks`,
//!    then `arrange_tracks`), each new slot's state through
//!    `MixerCmd::SetPluginState`;
//! 3. per matched track: its name, notes, regions and automation (one
//!    delete and one insert per track, so a crossfaded pair is inserted in
//!    one command), then the conflict takes (Ruling 6);
//! 4. strips: fields, sends, devices, bypass, state;
//! 5. the markers (one `SetMarkers`), the tempo map, the meter map and the
//!    song info (one `SetInfo`), then theirs' crossfades a step settled
//!    away set again (a region placed before the tempo map it was cut for,
//!    or crossfading into a region of ours that stays);
//! 6. deletions last (Ruling 7).
//!
//! `Same`, `Ours`, setting conflicts, parts added on both sides, a
//! conflict whose take already exists and the deletions that keep a part
//! run no command, so a plan with nothing to do makes no step. Converted
//! media no region uses are left for the caller to remove.
//!
//! **Ticks.** Theirs' projection is in the file's frame; a tick goes back
//! into ours' by adding the snapshot's origin (Ruling 1), less the
//! track's play shift (the projection is what plays). A track with its own
//! loop, length or play quantize has no inverse: `decide` never gives it
//! theirs' notes, regions or curves as edits (they are a conflict take or
//! listed), so no edit here is placed through one.
//!
//! **Regions** (Ruling 5): only the changed ones are replaced; one that is
//! the same keeps its event, so a use it plays through stays a use and
//! the next file's tags still name it. A crossfaded pair is replaced
//! together. **Devices:** a device list change keeps the slot of every
//! plug-in both sides have, moved to its place in theirs' list
//! ([`target::pair`]), so its automation, its sidechain and all else the
//! file cannot carry stay; the strip's bypass and state units then change
//! what theirs changed on it. A built-in effect, which no file holds, stays
//! on its strip too ([`devices`]).
//!
//! **MIDI regions ([`homes`]).** Theirs' notes and MIDI events go in owned
//! by a region with the window of the clip theirs plays them in, so they
//! play as theirs does; a MIDI region of ours the merge leaves owning
//! nothing goes, unless theirs has its window.
//!
//! **Looped MIDI regions ([`loops`]).** Theirs' file holds a note per pass;
//! ours stores it once. A change to every pass alike goes into the region;
//! a change to some writes its passes out as notes, listed under
//! [`text::LOOPS_WRITTEN`].
//!
//! **Shared sequences (Ruling 8, Task 6b; [`shared`]).** With a format-2
//! snapshot, theirs' changes to what plays through one of ours' reference
//! uses are gathered per use and go into the used sequence, or a private
//! copy of it, after the lanes' edits. A use that cannot take them as one
//! edit (passes edited differently, or an edit the sequence cannot play
//! the same) is replaced by what theirs plays (`LaneEdit`'s `unroll`,
//! listed under [`text::LOOPS_UNROLLED`]). With a format-1 snapshot every
//! such use is replaced so (Ruling 3: a use counts as its notes).

use super::decide::{MergePlan, Outcome, StripField, Unit, same_note, same_region, ticks_near};
use super::matching::{Matched, notes, regions};
use super::normalised;
use super::target::{self, Landing, PluginAt};
use super::text;
use super::theirs::Theirs;
use crate::dawproject::import::{
    UNPLACED, add_buses_with_mix, apply_tracks, arrange_tracks, bus_of_strip,
};
use crate::dawproject::record::{
    EventAt, Identity, PStrip, Projection, TrackIds, projection_with_identity,
};
use crate::dawproject::units::nearest_swatch;
use crate::report::{ItemKind, Report};
use core_model::automation::{AutomationTarget, SendIndex};
use core_model::command::{
    Command, EventCmd, LaneCmd, LoopChange, LooperCmd, MediaCmd, MixerCmd, Report as CmdReport,
    SequenceCmd, SettingsCmd,
};
use core_model::document::{DestKind, Document};
use core_model::error::ModelError;
use core_model::event::{Event, EventBody, EventSpec};
use core_model::history::History;
use core_model::ids::{AnyId, DestId, EventId, LaneId, MediaId, PluginInstanceId, SeqId, StripId};
use core_model::lane::Take;
use core_model::meter::{Meter, MeterEntry, MeterMap};
use core_model::midi_region::window;
use core_model::mixer::{AuxSend, Output, ParamId, PluginRef, PluginSlot, Strip};
use core_model::mixer_rules::{EdgeKind, routing_edges};
use core_model::query::{event_has_pattern, lane_has_pattern};
use core_model::selection::ViewFilter;
use core_model::sequence::Marker;
use core_model::tempo::{Bpm, TempoMap, TempoPoint};
use core_model::time::Tick;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

mod homes;
mod loops;
mod shared;

pub(super) use loops::any_fill;

/// The merge's one undo step.
pub const LABEL: &str = "Merge DAWproject";

/// The lines only an apply knows (Ruling 8's, looped regions', loops
/// on a deleted bus');
/// `decide::plan` lists them in the preview from a dry run of
/// [`apply_merge`].
pub(super) const APPLIED_LINES: [&str; 12] = [
    text::SEND_CURVES_GONE,
    text::BUILTINS_GONE,
    text::LOOPS_BACK,
    text::LOOPS_KEPT,
    text::LOOPS_WRITTEN,
    text::LOOPS_LONGER,
    text::LOOPS_SHORTER,
    text::PATTERNS_COUNTED,
    text::PRIVATE_COPIES,
    text::LOOPS_UNROLLED,
    text::USES_AS_NOTES,
    text::SHARED_ELSEWHERE,
];

/// Inside the caller's open transaction on the project `plan` was made
/// against: carries out each decision (Rulings 5–11), then merges the
/// plan's report into `report`.
/// `report.summary` keeps its counts; the merge's summary line is
/// `text::summary(&plan.preview)` (Ruling 15). `date` names conflict takes
/// ("Returned <date>").
pub fn apply_merge(
    h: &mut History,
    plan: &MergePlan,
    date: &str,
    report: &mut Report,
) -> Result<(), ModelError> {
    apply_merge_until(h, plan, date, report, &AtomicBool::new(false))
}

/// What a cancelled [`apply_merge_until`] answers.
pub const CANCELLED: &str = "the merge was cancelled";

/// What [`apply_merge_until`] asks, at each of its checks, whether to stop.
/// A job's cancel flag is one; a test can stop at a chosen check.
pub trait Stop {
    /// Whether to stop now.
    fn stopped(&self) -> bool;
}

impl Stop for AtomicBool {
    fn stopped(&self) -> bool {
        self.load(Ordering::Relaxed)
    }
}

/// [`apply_merge`], stopping with [`CANCELLED`] (a `ModelError`) when
/// `cancel` is set, looked at before each step, each added bus or track
/// batch, each plug-in state, each matched track's decision, each track's
/// edit and conflict take, each strip decision and each deletion, so
/// `decide::plan`'s dry run and a merge job can stop midway (Task 7). The
/// caller aborts its transaction.
pub fn apply_merge_until(
    h: &mut History,
    plan: &MergePlan,
    date: &str,
    report: &mut Report,
    cancel: &dyn Stop,
) -> Result<(), ModelError> {
    let seq = SeqId(plan.base.seq);
    let (raw, ids) =
        projection_with_identity(h.doc(), seq).map_err(|e| ModelError::invalid(e.to_string()))?;
    let normal = normalised(&raw, &plan.base);
    let fills = loops::Fills::new(h.doc(), seq);
    let mut cx = Cx::new(plan, (&raw, &normal, &ids), seq, cancel);
    let mut out = Out::default();
    let before = h.doc().clone();

    // 1. The buses theirs added.
    cx.stop()?;
    let mut buses = cx.matched_buses();
    let mut states = Vec::new();
    let added_buses: Vec<(usize, usize)> = cx
        .decided(|u| *u == Unit::Bus, Outcome::Added)
        .into_iter()
        .filter_map(|row| Some((row, cx.theirs_bus(cx.m_strip(row)?.theirs?)?)))
        .collect();
    if !added_buses.is_empty() {
        let which: Vec<usize> = added_buses.iter().map(|(_, b)| *b).collect();
        add_buses_with_mix(h, &cx.th.imp, &which, &mut buses, &mut states)?;
        for (row, b) in &added_buses {
            if let Some(id) = buses.get(b) {
                cx.new_strips.insert(*row, *id);
            }
        }
    }
    // 2. The tracks theirs added (a split track is one).
    cx.stop()?;
    let added_tracks: BTreeSet<usize> = cx
        .decided(|u| *u == Unit::Track, Outcome::Added)
        .into_iter()
        .filter_map(|row| cx.theirs_plan_track(cx.m_track(row)?.theirs?))
        .collect();
    if !added_tracks.is_empty() {
        let which: Vec<usize> = added_tracks.into_iter().collect();
        let mut lines = Report::default();
        // A bus ours deleted stays deleted: a new track plays into the
        // master instead and makes no send to it (`decide` lists both).
        let absent = cx.deleted_buses();
        let added = apply_tracks(h, &cx.th.imp, seq, &which, &mut buses, &absent)?;
        cx.stop()?;
        let flagged = arrange_tracks(h, &cx.th.imp, seq, &which, &added, cx.origin, &mut lines)?;
        out.flagged.extend(flagged);
        states.extend(added.states.iter().cloned());
        out.report.merge(lines);
    }
    for (slot, bytes) in states {
        cx.stop()?;
        run(h, Command::Mixer(MixerCmd::SetPluginState { slot, bytes }))?;
    }

    // 3. Matched tracks.
    tracks(h, &cx, date, &mut out)?;
    // 4. Strips.
    cx.stop()?;
    let slots = strips(h, &cx, &mut out)?;
    late_curves(h, &cx, &slots, &mut out)?;
    // 5. Markers, maps and song info.
    cx.stop()?;
    markers(h, &cx)?;
    maps(h, &cx)?;
    // Theirs' crossfades placed in step 3, against theirs' tempo map now.
    reflag(h, &out.flagged)?;
    // 6. Deletions.
    cx.stop()?;
    deletions(h, &cx, &mut out)?;
    // Loops until the next region whose end all this moved.
    loops::settle(h, &cx, fills, &mut out)?;
    // `decide` leaves locked tracks alone, and each command above met the
    // lock; this looks at the result as a whole.
    core_model::lock::check_locked(&before, h.doc())?;

    let counts = report.summary;
    // The plan's report holds the preview's dry run of these lines
    // (`decide::plan`); this apply lists them as it made them.
    let mut planned = plan.report.clone();
    planned
        .items
        .retain(|i| !APPLIED_LINES.contains(&i.what.as_str()));
    report.merge(planned);
    for (what, d) in out.takes {
        report.add(ItemKind::Conflict, what, Some(d));
    }
    for (what, d) in out.loops {
        let kind = if what == text::LOOPS_KEPT {
            ItemKind::Conflict
        } else {
            ItemKind::Changed
        };
        report.add(kind, what, Some(d));
    }
    for (what, d) in out.unrolled {
        report.add(ItemKind::Changed, what, Some(d));
    }
    for d in out.copies {
        report.add(ItemKind::Changed, text::PRIVATE_COPIES, Some(d));
    }
    for d in out.elsewhere {
        report.add(ItemKind::Note, text::SHARED_ELSEWHERE, Some(d));
    }
    report.merge(out.report);
    report.summary = counts;
    Ok(())
}

// ---------------------------------------------------------------- context

fn run(h: &mut History, cmd: Command) -> Result<CmdReport, ModelError> {
    h.execute(&cmd, &ViewFilter::default())
}

/// What the merge lists as it goes.
#[derive(Default)]
struct Out {
    /// [`text::CONFLICT_TAKE`] or [`text::THEIRS_TAKE`], with the
    /// [`text::conflict_take`] detail.
    takes: Vec<(&'static str, String)>,
    /// [`text::LOOPS_UNROLLED`] and [`text::USES_AS_NOTES`] lines, with
    /// their details.
    unrolled: Vec<(&'static str, String)>,
    /// [`text::LOOPS_WRITTEN`], [`text::LOOPS_KEPT`],
    /// [`text::LOOPS_LONGER`], [`text::LOOPS_SHORTER`] and
    /// [`text::PATTERNS_COUNTED`] lines, with their details.
    loops: Vec<(&'static str, String)>,
    /// [`text::PRIVATE_COPIES`] details.
    copies: Vec<String>,
    /// [`text::SHARED_ELSEWHERE`] details.
    elsewhere: Vec<String>,
    /// Lines from adding theirs' new tracks and placing their automation.
    report: Report,
    /// The regions placed as theirs crossfaded, with their specs: a later
    /// step (the tempo map) may settle their flag away, so it is set again
    /// last (Task 7).
    flagged: Vec<(EventId, EventSpec)>,
    /// Theirs' curves step 3 could not place yet (their send or device is
    /// made by the strip step): lane, key and points in ours' ticks.
    late: Vec<Late>,
    /// Ours' loops that [`make_way`] sent back to their channel.
    back: Vec<LoopBack>,
}

/// A loop that is back on its channel, and where it went.
struct LoopBack {
    /// The looper's strip.
    on: StripId,
    slot: PluginInstanceId,
    /// 0 is Loop 1.
    loop_: u8,
    output: Output,
    /// Its [`text::LOOPS_BACK`] detail.
    detail: String,
}

/// A curve placed after the strip step: its lane, key and points.
type Late = (u64, String, Vec<(Tick, f64)>);

/// The plan and ours, as the merge reads them.
struct Cx<'a> {
    plan: &'a MergePlan,
    th: &'a Theirs,
    /// Ours' projection as the project plays it.
    raw: &'a Projection,
    /// Ours' projection in the file's frame (the plan compared it).
    normal: &'a Projection,
    ids: &'a Identity,
    seq: SeqId,
    origin: i64,
    /// Per side (theirs, ours), each strip's row in `matches.strips`.
    srow: [Vec<Option<usize>>; 2],
    /// Theirs' scratch lanes, each with its plan track (its place).
    theirs_tracks: BTreeMap<u64, usize>,
    /// Theirs' scratch bus strips, each with its plan bus.
    theirs_buses: BTreeMap<StripId, usize>,
    /// The rows of `matches.strips` whose bus step 1 added.
    new_strips: BTreeMap<usize, StripId>,
    /// Whether edits inside uses are refined (Ruling 8): a format-2
    /// snapshot.
    refine: bool,
    /// Set to stop ([`apply_merge_until`]).
    cancel: &'a dyn Stop,
}

impl<'a> Cx<'a> {
    /// [`CANCELLED`] once `cancel` is set.
    fn stop(&self) -> Result<(), ModelError> {
        if self.cancel.stopped() {
            Err(ModelError::invalid(CANCELLED))
        } else {
            Ok(())
        }
    }

    fn new(
        plan: &'a MergePlan,
        (raw, normal, ids): (&'a Projection, &'a Projection, &'a Identity),
        seq: SeqId,
        cancel: &'a dyn Stop,
    ) -> Cx<'a> {
        let th = &plan.theirs;
        let mut srow = [
            vec![None; th.projection.strips.len()],
            vec![None; raw.strips.len()],
        ];
        for (k, r) in plan.matches.strips.iter().enumerate() {
            for (side, i) in [r.theirs, r.ours].into_iter().enumerate() {
                if let Some(slot) = i.and_then(|i| srow.get_mut(side)?.get_mut(i)) {
                    *slot = Some(k);
                }
            }
        }
        let theirs_tracks = th
            .doc
            .sequence(th.seq)
            .map(|s| {
                s.lanes
                    .iter()
                    .enumerate()
                    .map(|(i, l)| (l.id.0, i))
                    .collect()
            })
            .unwrap_or_default();
        Cx {
            plan,
            th,
            raw,
            normal,
            ids,
            seq,
            origin: plan.base.origin,
            srow,
            theirs_tracks,
            theirs_buses: bus_of_strip(&th.doc),
            new_strips: BTreeMap::new(),
            refine: plan.base.identity.is_some(),
            cancel,
        }
    }

    /// The rows of the decisions on units `unit` with outcome `outcome`.
    fn decided(&self, unit: impl Fn(&Unit) -> bool, outcome: Outcome) -> Vec<usize> {
        self.plan
            .decisions
            .iter()
            .filter(|d| d.outcome == outcome && unit(&d.unit))
            .map(|d| d.row)
            .collect()
    }

    fn m_track(&self, row: usize) -> Option<&Matched> {
        self.plan.matches.tracks.get(row)
    }

    fn m_strip(&self, row: usize) -> Option<&Matched> {
        self.plan.matches.strips.get(row)
    }

    /// Theirs projection track `t`'s plan track.
    fn theirs_plan_track(&self, t: usize) -> Option<usize> {
        let lane = self.th.identity.tracks.get(t)?.lane;
        self.theirs_tracks.get(&lane).copied()
    }

    /// Theirs projection strip `t`'s plan bus, when it is a bus.
    fn theirs_bus(&self, t: usize) -> Option<usize> {
        let id = self.th.identity.strips.get(t)?.strip?;
        self.theirs_buses.get(&StripId(id)).copied()
    }

    /// The plan buses theirs and ours both have, with ours' strips.
    fn matched_buses(&self) -> BTreeMap<usize, StripId> {
        self.plan
            .matches
            .strips
            .iter()
            .filter_map(|r| Some((self.theirs_bus(r.theirs?)?, self.ours_strip_at(r.ours?)?)))
            .collect()
    }

    /// The plan buses base and theirs have and ours deleted.
    fn deleted_buses(&self) -> BTreeSet<usize> {
        self.plan
            .matches
            .strips
            .iter()
            .filter(|r| r.base.is_some() && r.ours.is_none())
            .filter_map(|r| self.theirs_bus(r.theirs?))
            .collect()
    }

    /// Ours' projection strip `o`'s strip.
    fn ours_strip_at(&self, o: usize) -> Option<StripId> {
        self.ids.strips.get(o)?.strip.map(StripId)
    }

    /// Ours' strip for row `row` of `matches.strips`: matched, or added by
    /// step 1.
    fn ours_strip_of_row(&self, row: usize) -> Option<StripId> {
        self.m_strip(row)
            .and_then(|r| r.ours)
            .and_then(|o| self.ours_strip_at(o))
            .or_else(|| self.new_strips.get(&row).copied())
    }

    /// The row of `matches.strips` of theirs projection strip `t`.
    fn theirs_row(&self, t: usize) -> Option<usize> {
        self.srow.first()?.get(t).copied().flatten()
    }

    /// Ours' strip standing for theirs projection strip `t`.
    fn ours_strip_for_theirs(&self, t: usize) -> Option<StripId> {
        self.ours_strip_of_row(self.theirs_row(t)?)
    }

    /// A tick of theirs' projection in ours' frame, on a track shifted by
    /// `shift`.
    fn to_ours(&self, tick: i64, shift: i64) -> Tick {
        Tick(tick.saturating_add(self.origin).saturating_sub(shift))
    }
}

// ---------------------------------------------------------------- tracks

/// What one track's edits do: events deleted, uses replaced by what they
/// play, events inserted (one delete, one insert).
#[derive(Default)]
struct LaneEdit {
    /// Top-level events deleted.
    delete: BTreeSet<EventId>,
    /// Played events inside uses that are deleted: (event, use, the tick
    /// it plays at), so one pass of a looped use loses it alone.
    gone_in_uses: BTreeSet<(u64, u64, i64)>,
    /// Uses replaced by what they play.
    unroll: BTreeSet<u64>,
    /// Those of them whose passes were edited differently (listed under
    /// [`text::LOOPS_UNROLLED`]; the others under [`text::USES_AS_NOTES`]).
    looped: BTreeSet<u64>,
    insert: Vec<EventSpec>,
    /// Theirs' events going in owned by a region with their clip's window
    /// ([`homes`]).
    homed: Vec<(EventSpec, homes::Home)>,
    /// The windows (start, length) of theirs' MIDI regions on the track:
    /// a region of ours the merge empties stays when theirs has its
    /// window ([`homes::emptied`]).
    theirs_windows: BTreeSet<(Tick, Tick)>,
    /// Top-level regions edited in place (`EventCmd::Replace`), so they
    /// keep their events (Task 6 fix round 2).
    replace: Vec<(EventId, EventSpec)>,
    /// Changes inside uses, for Ruling 8 ([`shared::resolve`]).
    inside: Vec<shared::Change>,
    /// Changes to what looped regions play ([`loops`]).
    loops: Vec<loops::LoopEdit>,
}

impl LaneEdit {
    /// Deletes ours' played event `at`, playing at `tick`: itself at the
    /// top level, else the use it plays through is unrolled without it.
    fn delete(&mut self, at: &EventAt, tick: i64) {
        if at.event == at.top {
            self.delete.insert(EventId(at.event));
        } else {
            self.gone_in_uses.insert((at.event, at.top, tick));
            self.unroll.insert(at.top);
        }
    }

    /// Theirs' events to insert: in a region with their clip's window
    /// when theirs plays them in one, else by the drawing rule.
    fn place(&mut self, specs: Vec<(EventSpec, Option<homes::Home>)>) {
        for (spec, home) in specs {
            match home {
                Some(home) => self.homed.push((spec, home)),
                None => self.insert.push(spec),
            }
        }
    }
}

/// Ours' projection rows of lane `lane` (two for a split track).
fn lane_rows(cx: &Cx<'_>, lane: u64) -> Vec<usize> {
    cx.ids
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| t.lane == lane)
        .map(|(i, _)| i)
        .collect()
}

fn play_shift(doc: &Document, seq: SeqId, lane: u64) -> i64 {
    doc.lane(seq, LaneId(lane)).map_or(0, |l| l.play_shift.0)
}

/// Step 3: theirs' track names, notes, regions and curves, lane by lane,
/// then the conflict takes.
fn tracks(h: &mut History, cx: &Cx<'_>, date: &str, out: &mut Out) -> Result<(), ModelError> {
    let mut edits: Vec<(u64, LaneEdit)> = Vec::new();
    // Per lane, ours' rows whose notes or regions conflict.
    let mut takes: Vec<(u64, Vec<(usize, Unit)>)> = Vec::new();
    // The lanes whose notes or regions ours changed: a take of theirs
    // lacks those changes, whichever part it replaces.
    let mut changed_here: BTreeSet<u64> = BTreeSet::new();
    for d in &cx.plan.decisions {
        cx.stop()?;
        let take = d.outcome == Outcome::Conflict && matches!(d.unit, Unit::Notes | Unit::Regions);
        let theirs = d.outcome == Outcome::Theirs
            && matches!(
                d.unit,
                Unit::TrackName | Unit::Notes | Unit::Regions | Unit::Automation(_)
            );
        let here = matches!(d.unit, Unit::Notes | Unit::Regions)
            && match d.outcome {
                Outcome::Conflict => !d.there_only,
                Outcome::Ours | Outcome::Same => true,
                _ => false,
            };
        if !take && !theirs && !here {
            continue;
        }
        let Some(r) = cx.m_track(d.row).copied() else {
            continue;
        };
        let (Some(t), Some(o)) = (r.theirs, r.ours) else {
            continue;
        };
        let Some(lane) = cx.ids.tracks.get(o).map(|x| x.lane) else {
            continue;
        };
        if here {
            changed_here.insert(lane);
        }
        if take {
            // A locked track gets no take: `decide` lists the change.
            if h.doc().lane(cx.seq, LaneId(lane))?.locked {
                continue;
            }
            match takes.iter_mut().find(|(l, _)| *l == lane) {
                Some((_, parts)) => parts.push((o, d.unit.clone())),
                None => takes.push((lane, vec![(o, d.unit.clone())])),
            }
            continue;
        }
        if !theirs {
            continue;
        }
        if d.unit == Unit::TrackName {
            rename(h, cx, lane, o, t)?;
            continue;
        }
        let at = match edits.iter().position(|(l, _)| *l == lane) {
            Some(at) => at,
            None => {
                edits.push((lane, LaneEdit::default()));
                edits.len().saturating_sub(1)
            }
        };
        let shift = play_shift(h.doc(), cx.seq, lane);
        let mut edit = match edits.get_mut(at) {
            Some((_, e)) => std::mem::take(e),
            None => continue,
        };
        match &d.unit {
            Unit::Notes => edit_notes(h.doc(), cx, &mut edit, (o, t), lane, shift),
            Unit::Regions => edit_regions(h, cx, &mut edit, o, t, shift)?,
            Unit::Automation(key) => edit_curve(h.doc(), cx, &mut edit, key, (o, t), shift, out),
            _ => {}
        }
        if let Some((_, e)) = edits.get_mut(at) {
            *e = edit;
        }
    }
    // Ruling 8: the uses theirs edited inside, then the lanes (an unrolled
    // use plays its sequence as it was), then the sequences.
    let shared = shared::resolve(h.doc(), cx, &mut edits);
    for (lane, edit) in edits {
        cx.stop()?;
        apply_edit(h, cx, lane, edit, out)?;
    }
    shared::write(h, &shared)?;
    out.copies.extend(shared.copies);
    out.elsewhere.extend(shared.elsewhere);
    for (lane, parts) in takes {
        cx.stop()?;
        let heading = if changed_here.contains(&lane) {
            text::CONFLICT_TAKE
        } else {
            text::THEIRS_TAKE
        };
        let detail = conflict_take(h, cx, lane, &parts, date, out)?;
        out.takes.extend(detail.map(|d| (heading, d)));
    }
    Ok(())
}

fn rename(h: &mut History, cx: &Cx<'_>, lane: u64, o: usize, t: usize) -> Result<(), ModelError> {
    let (Some(tt), Some(ot)) = (cx.th.projection.tracks.get(t), cx.raw.tracks.get(o)) else {
        return Ok(());
    };
    let Ok(l) = h.doc().lane(cx.seq, LaneId(lane)) else {
        return Ok(());
    };
    // A split track's audio part is "<name> audio".
    let audio_part = ot.audio && ot.name == format!("{} audio", l.name);
    let name = match tt.name.strip_suffix(" audio") {
        Some(n) if audio_part => n.to_owned(),
        _ => tt.name.clone(),
    };
    if name == l.name {
        return Ok(());
    }
    run(
        h,
        Command::Lane(LaneCmd::Rename {
            seq: cx.seq,
            lane: LaneId(lane),
            name,
        }),
    )?;
    Ok(())
}

/// The channel ours' track `lane` plays an event without a channel of its
/// own on: its destination's (0 for a plug-in, or with none, as the
/// projection reads it).
fn home_channel(doc: &Document, seq: SeqId, lane: u64) -> u8 {
    dest_home(
        doc,
        doc.lane(seq, LaneId(lane)).ok().and_then(|l| l.midi_dest),
    )
}

/// The channel destination `dest` plays an event without a channel of its
/// own on (0 for a plug-in, or with none).
fn dest_home(doc: &Document, dest: Option<DestId>) -> u8 {
    dest.and_then(|d| doc.instruments().get(&d))
        .map_or(0, |d| match d.kind {
            DestKind::MidiEndpoint { channel, .. } => channel,
            DestKind::PluginInstrument { .. } => 0,
        })
}

/// `ch` (theirs' file channel for played event `at`) when the import gave
/// the event no channel of its own: wherever it is written it must play
/// there ([`shared::Gained::file`]).
fn file_of(cx: &Cx<'_>, at: &EventAt, ch: Option<u8>) -> Option<u8> {
    let (e, _) = cx.th.doc.event(EventId(at.event)).ok()?;
    (e.group_channel.is_none() && e.body.is_midi())
        .then_some(ch)
        .flatten()
}

/// The channel of a [`PTrack::midi`] text ("<kind> <channel> …").
fn midi_channel(text: &str) -> Option<u8> {
    text.split(' ').nth(1)?.parse().ok()
}

/// Theirs' played event `at` at projected tick `tick` (theirs' frame) as
/// a spec for ours, `pitch` a note's played key. `ch`: the file channel
/// it is on (theirs' projection's, `record::on_file_channels`) and the
/// channel ours' track plays an event without one on ([`home_channel`]).
/// An event the import gave no channel of its own (it was on its track's
/// main channel) gets that file channel when ours' track would play it on
/// another (plan 6e Task 11).
fn theirs_spec(
    cx: &Cx<'_>,
    at: &EventAt,
    tick: i64,
    pitch: Option<u8>,
    shift: i64,
    ch: Option<(u8, u8)>,
) -> Option<EventSpec> {
    let (e, _) = cx.th.doc.event(EventId(at.event)).ok()?;
    let mut body = e.body.clone();
    if let (Some(p), EventBody::Note { pitch: q, .. }) = (pitch, &mut body) {
        *q = p;
    }
    let group_channel = match (e.group_channel, ch) {
        (None, Some((file, home))) if body.is_midi() && file != home => Some((0, file)),
        (g, _) => g,
    };
    Some(EventSpec {
        tick: cx.to_ours(tick, shift),
        dest: None,
        group_channel,
        mute: false,
        body,
    })
}

/// Theirs track `t`'s notes `which` picks, as ours' specs, flattened as
/// they play, each with the region of theirs it plays in
/// ([`homes::theirs_home`]); `home` is [`home_channel`]'s.
fn theirs_notes(
    cx: &Cx<'_>,
    t: usize,
    shift: i64,
    home: u8,
    which: impl Fn(usize) -> bool,
) -> Vec<(EventSpec, Option<homes::Home>)> {
    let (Some(tt), Some(ti)) = (cx.th.projection.tracks.get(t), cx.th.identity.tracks.get(t))
    else {
        return Vec::new();
    };
    tt.notes_played
        .iter()
        .zip(&ti.notes)
        .enumerate()
        .filter(|(j, _)| which(*j))
        .filter_map(|(_, (n, at))| {
            let spec = theirs_spec(
                cx,
                at,
                n.tick,
                Some(n.pitch),
                shift,
                Some((n.channel, home)),
            )?;
            Some((spec, homes::theirs_home(cx, at, n.tick, shift)))
        })
        .collect()
}

/// Theirs track `t`'s MIDI events `which` picks, as ours' specs, each
/// with the region of theirs it plays in ([`homes::theirs_home`]); `home`
/// is [`home_channel`]'s.
fn theirs_midi(
    cx: &Cx<'_>,
    t: usize,
    shift: i64,
    home: u8,
    which: impl Fn(usize) -> bool,
) -> Vec<(EventSpec, Option<homes::Home>)> {
    let (Some(tt), Some(ti)) = (cx.th.projection.tracks.get(t), cx.th.identity.tracks.get(t))
    else {
        return Vec::new();
    };
    tt.midi
        .iter()
        .zip(&ti.midi)
        .enumerate()
        .filter(|(j, _)| which(*j))
        .filter_map(|(_, (m, at))| {
            let ch = midi_channel(&m.1).map(|c| (c, home));
            let spec = theirs_spec(cx, at, m.0, None, shift, ch)?;
            Some((spec, homes::theirs_home(cx, at, m.0, shift)))
        })
        .collect()
}

/// MIDI events (not notes) as a set: equal texts at ticks within
/// `NOTE_TICKS`. The unpaired of each side.
fn midi_unpaired(a: &[(i64, String)], b: &[(i64, String)]) -> (Vec<usize>, BTreeSet<usize>) {
    let mut free: BTreeMap<(&str, i64), Vec<usize>> = BTreeMap::new();
    for (j, (tick, text)) in b.iter().enumerate() {
        free.entry((text.as_str(), *tick)).or_default().push(j);
    }
    let mut lone_a = Vec::new();
    for (i, (tick, text)) in a.iter().enumerate() {
        let lo = (text.as_str(), tick.saturating_sub(super::NOTE_TICKS));
        let hi = (text.as_str(), tick.saturating_add(super::NOTE_TICKS));
        let found = free
            .range_mut(lo..=hi)
            .find(|(k, v)| !v.is_empty() && ticks_near(k.1, *tick))
            .and_then(|(_, v)| v.pop());
        if found.is_none() {
            lone_a.push(i);
        }
    }
    (lone_a, free.into_values().flatten().collect())
}

/// Ruling 5: note-level edits. Ours' notes theirs does not have (within
/// the tolerances) are deleted and theirs' are inserted; MIDI events as a
/// set. With [`Cx::refine`], a change to what plays through a use is that
/// use's (Ruling 8, [`shared`]).
fn edit_notes(
    doc: &Document,
    cx: &Cx<'_>,
    edit: &mut LaneEdit,
    (o, t): (usize, usize),
    lane: u64,
    shift: i64,
) {
    let (Some(ot), Some(oi), Some(tt), Some(ti)) = (
        cx.normal.tracks.get(o),
        cx.ids.tracks.get(o),
        cx.th.projection.tracks.get(t),
        cx.th.identity.tracks.get(t),
    ) else {
        return;
    };
    let owners = cx.refine.then(|| shared::Owners::new(doc, cx, lane, t));
    let home = home_channel(doc, cx.seq, lane);
    let raw = |tick: i64| tick.saturating_add(cx.origin);
    let ours_of = |at: &EventAt| owners.as_ref().and_then(|w| w.of_ours(at));
    let theirs_of = |at: &EventAt, tick: i64| {
        owners
            .as_ref()
            .and_then(|w| w.of_theirs(doc, cx, at, raw(tick)))
    };
    let lost = |at: &EventAt, tick: i64| shared::Lost {
        at: *at,
        tick: raw(tick),
    };
    let note = |j: usize| -> Option<shared::Gained> {
        let (n, at) = (tt.notes_played.get(j)?, ti.notes.get(j)?);
        Some(shared::Gained {
            tick: raw(n.tick),
            file: file_of(cx, at, Some(n.channel)),
            key: shared::Key::Note(n.clone()),
            spec: theirs_spec(
                cx,
                at,
                n.tick,
                Some(n.pitch),
                shift,
                Some((n.channel, home)),
            )?,
        })
    };
    // What a looped region of ours plays, by the pass it plays in.
    let mut looped = loops::Loops::new(doc, cx.seq, lane, shift);
    let own = |tick: i64| raw(tick).saturating_sub(shift);
    let mut add = BTreeSet::new();
    for (i, j) in notes(ot, tt) {
        let (a, b) = (
            i.and_then(|i| ot.notes_played.get(i)),
            j.and_then(|j| tt.notes_played.get(j)),
        );
        if let (Some(a), Some(b)) = (a, b)
            && same_note(a, b)
        {
            continue;
        }
        let ours = i.and_then(|i| Some((oi.notes.get(i)?, a?.tick)));
        let theirs = j.and_then(|j| Some((j, theirs_of(ti.notes.get(j)?, b?.tick))));
        let ou = ours.and_then(|(at, _)| ours_of(at));
        if let Some((at, tick)) = ours {
            match ou {
                Some(u) => {
                    let with = theirs
                        .filter(|(_, tu)| *tu == Some(u))
                        .and_then(|(j, _)| note(j));
                    edit.inside.push(shared::Change {
                        use_ev: u,
                        ours: Some(lost(at, tick)),
                        theirs: with,
                    });
                }
                None if looped.lose(at, own(tick)) => {}
                None => edit.delete(at, raw(tick)),
            }
        }
        match theirs {
            Some((j, Some(u))) if ou != Some(u) => edit.inside.push(shared::Change {
                use_ev: u,
                ours: None,
                theirs: note(j),
            }),
            Some((j, None)) => {
                add.insert(j);
            }
            _ => {}
        }
    }
    edit.theirs_windows
        .extend(homes::theirs_windows(cx, t, shift));
    let new = theirs_notes(cx, t, shift, home, |j| add.contains(&j));
    edit.place(looped.gain(new));
    let (lone_o, lone_t) = midi_unpaired(&ot.midi, &tt.midi);
    for i in lone_o {
        let (Some(at), Some(m)) = (oi.midi.get(i), ot.midi.get(i)) else {
            continue;
        };
        match ours_of(at) {
            Some(u) => edit.inside.push(shared::Change {
                use_ev: u,
                ours: Some(lost(at, m.0)),
                theirs: None,
            }),
            None if looped.lose(at, own(m.0)) => {}
            None => edit.delete(at, raw(m.0)),
        }
    }
    let mut top = BTreeSet::new();
    for j in lone_t {
        let (Some(at), Some(m)) = (ti.midi.get(j), tt.midi.get(j)) else {
            continue;
        };
        match theirs_of(at, m.0) {
            Some(u) => edit.inside.push(shared::Change {
                use_ev: u,
                ours: None,
                theirs: theirs_spec(
                    cx,
                    at,
                    m.0,
                    None,
                    shift,
                    midi_channel(&m.1).map(|c| (c, home)),
                )
                .map(|spec| shared::Gained {
                    tick: raw(m.0),
                    file: file_of(cx, at, midi_channel(&m.1)),
                    key: shared::Key::Midi,
                    spec,
                }),
            }),
            None => {
                top.insert(j);
            }
        }
    }
    let new = theirs_midi(cx, t, shift, home, |j| top.contains(&j));
    edit.place(looped.gain(new));
    edit.loops.extend(looped.changed());
}

/// Ours' media for theirs' scratch media item `m`: ours' item of the same
/// content hash (Ruling 9), else, with `add`, a new one; `None` when there
/// is none and `add` is false.
fn media_for(
    h: &mut History,
    cx: &Cx<'_>,
    m: MediaId,
    add: bool,
) -> Result<Option<MediaId>, ModelError> {
    let Some(item) = cx.th.doc.media().get(&m) else {
        return Ok(None);
    };
    // By content hash (Ruling 9); an item without one (offline in the
    // scratch import) by its path, so the same file merged twice finds
    // the copy the first merge added.
    let found = match &item.content_hash {
        Some(hash) => h
            .doc()
            .media()
            .values()
            .find(|x| x.content_hash.as_ref() == Some(hash)),
        None => h
            .doc()
            .media()
            .values()
            .find(|x| x.content_hash.is_none() && x.path == item.path),
    };
    if let Some(found) = found {
        return Ok(Some(found.id));
    }
    if !add {
        return Ok(None);
    }
    let r = run(
        h,
        Command::Media(MediaCmd::Add {
            path: item.path.clone(),
            sample_rate: item.sample_rate,
            channels: item.channels,
            length_frames: item.length_frames,
            content_hash: item.content_hash.clone(),
            name: Some(item.name.clone()),
            origin: Some(item.origin.clone()),
        }),
    )?;
    Ok(r.created.iter().find_map(|id| match id {
        AnyId::Media(m) => Some(*m),
        _ => None,
    }))
}

/// Theirs track `t`'s regions `which` picks as ours' specs: one paired
/// with a region of ours track `o` keeps ours' media and gain (Ruling 11);
/// another uses theirs' converted copy (made ours' with `add`). `None`
/// when, without `add`, some region's media is not ours'.
fn theirs_regions(
    h: &mut History,
    cx: &Cx<'_>,
    (o, t): (usize, usize),
    shift: i64,
    add: bool,
    which: impl Fn(usize) -> bool,
) -> Result<Option<Vec<EventSpec>>, ModelError> {
    Ok(theirs_region_specs(h, cx, (o, t), shift, add, which)?
        .map(|v| v.into_iter().map(|(_, s)| s).collect()))
}

/// [`theirs_regions`], each spec with its theirs region index.
fn theirs_region_specs(
    h: &mut History,
    cx: &Cx<'_>,
    (o, t): (usize, usize),
    shift: i64,
    add: bool,
    which: impl Fn(usize) -> bool,
) -> Result<Option<Vec<(usize, EventSpec)>>, ModelError> {
    let (Some(tt), Some(ti)) = (cx.th.projection.tracks.get(t), cx.th.identity.tracks.get(t))
    else {
        return Ok(Some(Vec::new()));
    };
    let mut ours_of: BTreeMap<usize, (MediaId, f32)> = BTreeMap::new();
    if let (Some(ot), Some(oi)) = (cx.normal.tracks.get(o), cx.ids.tracks.get(o)) {
        for (i, j) in regions((ot, oi), (tt, ti, &cx.th.origins)) {
            let (Some(i), Some(j)) = (i, j) else { continue };
            let Some(at) = oi.regions.get(i) else {
                continue;
            };
            if let Ok((e, _)) = h.doc().event(EventId(at.event))
                && let EventBody::AudioRegion { media, gain_db, .. } = e.body
            {
                ours_of.insert(j, (media, gain_db));
            }
        }
    }
    let mut out = Vec::new();
    for (j, (r, at)) in tt.regions.iter().zip(&ti.regions).enumerate() {
        if !which(j) {
            continue;
        }
        let Some(mut s) = theirs_spec(cx, at, r.tick, None, shift, None) else {
            continue;
        };
        s.mute = r.muted;
        let EventBody::AudioRegion { media, gain_db, .. } = &mut s.body else {
            continue;
        };
        match ours_of.get(&j) {
            Some((m, g)) => {
                *media = *m;
                *gain_db = *g;
            }
            None => match media_for(h, cx, *media, add)? {
                Some(m) => *media = m,
                None => return Ok(None),
            },
        }
        out.push((j, s));
    }
    Ok(Some(out))
}

/// Union-find over the region pairs of [`edit_regions`].
struct Groups(Vec<usize>);

impl Groups {
    fn find(&mut self, mut x: usize) -> usize {
        while let Some(&p) = self.0.get(x) {
            if p == x {
                break;
            }
            // Path halving.
            let up = self.0.get(p).copied().unwrap_or(p);
            if let Some(slot) = self.0.get_mut(x) {
                *slot = up;
            }
            x = p;
        }
        x
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if let Some(slot) = self.0.get_mut(a) {
            *slot = b;
        }
    }
}

/// Each flagged region of lane `lane`'s active take in `doc`, with the
/// region its crossfade crosses.
fn crossfades(doc: &Document, seq: SeqId, lane: u64) -> Vec<(u64, u64)> {
    doc.lane(seq, LaneId(lane))
        .ok()
        .and_then(|l| l.active())
        .map(|take| {
            let flagged: BTreeSet<EventId> = take
                .events
                .values()
                .filter(|e| {
                    matches!(
                        e.body,
                        EventBody::AudioRegion {
                            crossfade: true,
                            ..
                        }
                    )
                })
                .map(|e| e.id)
                .collect();
            if flagged.is_empty() {
                return Vec::new();
            }
            core_model::crossfade::overlaps(doc, seq, take)
                .into_iter()
                .filter(|(id, _)| flagged.contains(id))
                .map(|(id, o)| (id.0, o.with.0))
                .collect()
        })
        .unwrap_or_default()
}

/// Ruling 5: only the changed regions are replaced (Task 6 fix round 1,
/// I5). Ours' regions paired with theirs and the same keep their events,
/// so a reference use they play through stays a use and the next export's
/// tags still name them. A crossfaded pair is replaced together when
/// either changes (on either side), in the lane's one insert.
fn edit_regions(
    h: &mut History,
    cx: &Cx<'_>,
    edit: &mut LaneEdit,
    o: usize,
    t: usize,
    shift: i64,
) -> Result<(), ModelError> {
    let (Some(ot), Some(oi), Some(tt), Some(ti)) = (
        cx.normal.tracks.get(o),
        cx.ids.tracks.get(o),
        cx.th.projection.tracks.get(t),
        cx.th.identity.tracks.get(t),
    ) else {
        return Ok(());
    };
    let pairs = regions((ot, oi), (tt, ti, &cx.th.origins));
    let changed: Vec<bool> = pairs
        .iter()
        .map(|&(i, j)| {
            match (
                i.and_then(|i| ot.regions.get(i)),
                j.and_then(|j| tt.regions.get(j)),
            ) {
                (Some(a), Some(b)) => !same_region(a, b),
                _ => true,
            }
        })
        .collect();
    // Each top-level region's pair, per side.
    let mut ours_pair: BTreeMap<u64, usize> = BTreeMap::new();
    let mut theirs_pair: BTreeMap<u64, usize> = BTreeMap::new();
    for (p, &(i, j)) in pairs.iter().enumerate() {
        if let Some(at) = i.and_then(|i| oi.regions.get(i))
            && at.event == at.top
        {
            ours_pair.insert(at.event, p);
        }
        if let Some(at) = j.and_then(|j| ti.regions.get(j)) {
            theirs_pair.insert(at.event, p);
        }
    }
    let mut groups = Groups((0..pairs.len()).collect());
    let sides = [
        (crossfades(h.doc(), cx.seq, oi.lane), &ours_pair),
        (crossfades(&cx.th.doc, cx.th.seq, ti.lane), &theirs_pair),
    ];
    for (fades, pair) in &sides {
        for (later, earlier) in fades {
            if let (Some(&a), Some(&b)) = (pair.get(later), pair.get(earlier)) {
                groups.join(a, b);
            }
        }
    }
    let dirty: BTreeSet<usize> = (0..pairs.len())
        .filter(|&p| changed.get(p).copied().unwrap_or(true))
        .map(|p| groups.find(p))
        .collect();
    // A paired top-level region is edited in place, keeping its event (so
    // the same file merged again pairs it by its tag). A change to what
    // plays through a use is that use's (Ruling 8, with `refine`; else it
    // unrolls the use). Anything else is deleted and theirs' inserted.
    let owners = cx
        .refine
        .then(|| shared::Owners::new(h.doc(), cx, oi.lane, t));
    let raw = |tick: i64| tick.saturating_add(cx.origin);
    let mut add = BTreeSet::new();
    let mut in_place: BTreeMap<usize, EventId> = BTreeMap::new();
    // Theirs' regions that are a use's change, with ours' region they
    // replace.
    let mut in_use: BTreeMap<usize, (u64, Option<shared::Lost>)> = BTreeMap::new();
    for (p, &(i, j)) in pairs.iter().enumerate() {
        if !dirty.contains(&groups.find(p)) {
            continue;
        }
        let at = i.and_then(|i| Some((oi.regions.get(i)?, ot.regions.get(i)?.tick)));
        match (at, j) {
            (Some((at, _)), Some(j)) if at.event == at.top => {
                in_place.insert(j, EventId(at.event));
            }
            _ => {
                if let Some((at, tick)) = at {
                    let lost = shared::Lost {
                        at: *at,
                        tick: raw(tick),
                    };
                    match owners.as_ref().and_then(|w| w.of_ours(at)) {
                        Some(u) => match j {
                            Some(j) => {
                                in_use.insert(j, (u, Some(lost)));
                            }
                            None => edit.inside.push(shared::Change {
                                use_ev: u,
                                ours: Some(lost),
                                theirs: None,
                            }),
                        },
                        None => edit.delete(at, raw(tick)),
                    }
                }
            }
        }
        if let Some(j) = j {
            add.insert(j);
        }
    }
    // Theirs' regions of no use of ours that lie in one.
    if let Some(w) = &owners {
        for &j in &add {
            if in_place.contains_key(&j) || in_use.contains_key(&j) {
                continue;
            }
            let (Some(at), Some(r)) = (ti.regions.get(j), tt.regions.get(j)) else {
                continue;
            };
            if let Some(u) = w.of_theirs(h.doc(), cx, at, raw(r.tick)) {
                in_use.insert(j, (u, None));
            }
        }
    }
    if let Some(specs) = theirs_region_specs(h, cx, (o, t), shift, true, |j| add.contains(&j))? {
        for (j, spec) in specs {
            if let Some(e) = in_place.get(&j) {
                edit.replace.push((*e, spec));
            } else if let Some((u, lost)) = in_use.remove(&j) {
                let Some(r) = tt.regions.get(j) else { continue };
                edit.inside.push(shared::Change {
                    use_ev: u,
                    ours: lost,
                    theirs: Some(shared::Gained {
                        tick: raw(r.tick),
                        file: None,
                        key: shared::Key::Region(r.clone()),
                        spec,
                    }),
                });
            } else {
                edit.insert.push(spec);
            }
        }
    }
    // A use's change whose region theirs left out (no spec).
    for (_, (u, lost)) in in_use {
        if lost.is_some() {
            edit.inside.push(shared::Change {
                use_ev: u,
                ours: lost,
                theirs: None,
            });
        }
    }
    Ok(())
}

/// Side `side`'s (0 theirs, 1 ours) curve `target` by its
/// [`target::key`], as the plan keys it.
fn curve_key(cx: &Cx<'_>, side: usize, target: &str) -> String {
    let (tag, strips) = if side == 0 {
        (target::THEIRS, &cx.th.projection.strips)
    } else {
        (target::OURS, &cx.raw.strips)
    };
    let row = |c: usize| cx.srow.get(side)?.get(c).copied().flatten();
    let named = |c: usize| {
        let paired = cx.plan.paired.get(&c).filter(|_| side == 0)?;
        Some(paired.at.as_slice())
    };
    target::key(target, tag, row, strips, named)
}

/// Ours as the apply has it so far, for [`target::resolve`]: in step 3
/// (`after` none) ours' devices as the merge found them; after the strip
/// step, with the slots of theirs' devices where their list landed.
struct Now<'d, 'a> {
    doc: &'d Document,
    cx: &'d Cx<'a>,
    after: Option<&'d Slots>,
}

/// Per strip of theirs' projection whose device list landed, the slot each
/// of theirs' devices is now (`None`: theirs' swapped instrument).
type Slots = BTreeMap<usize, Vec<Option<u64>>>;

impl target::Holds for Now<'_, '_> {
    type Strip = StripId;
    type Send = SendIndex;
    type Slot = PluginInstanceId;

    fn strip(&self, row: usize) -> Option<StripId> {
        self.cx.ours_strip_of_row(row)
    }

    fn send(
        &self,
        (_, from): (usize, StripId),
        (_, to): (usize, StripId),
        n: usize,
    ) -> Option<SendIndex> {
        let strip = self.doc.mixer().strip(from).ok()?;
        let (k, _) = strip
            .sends
            .iter()
            .enumerate()
            .filter(|(_, x)| x.target == to)
            .nth(n)?;
        Some(SendIndex(u16::try_from(k).ok()?))
    }

    fn slot(&self, (row, _): (usize, StripId), at: &PluginAt) -> Option<PluginInstanceId> {
        let cx = self.cx;
        let t = cx.m_strip(row)?.theirs?;
        let paired = cx.plan.paired.get(&t)?;
        let k = paired.place(at)?;
        let slot = if paired.lands {
            // Theirs' device list lands in the strip step: its slots then.
            self.after?.get(&t)?.get(k).copied().flatten()?
        } else {
            let (th, origins) = (&cx.th.identity, &cx.th.origins);
            if !target::very_slot(k, paired, t, th, origins) {
                return None;
            }
            paired.ours.get(k).copied().flatten()?
        };
        Some(PluginInstanceId(slot))
    }
}

/// Curve `key`'s target in ours as `doc` has it (`after`: the slots the
/// strip step left).
fn ours_target(
    doc: &Document,
    cx: &Cx<'_>,
    key: &str,
    after: Option<&Slots>,
) -> Option<AutomationTarget> {
    Some(match target::resolve(key, &Now { doc, cx, after }).ok()? {
        Landing::Fader(s) => AutomationTarget::StripFader(s),
        Landing::Pan(s) => AutomationTarget::StripPan(s),
        Landing::Mute(s) => AutomationTarget::StripMute(s),
        Landing::Send(s, i) => AutomationTarget::SendLevel(s, i),
        Landing::Param(slot, q) => AutomationTarget::PluginParam(slot, ParamId(q)),
    })
}

/// Ruling 5: one curve, whole: ours' points deleted and theirs inserted
/// (with the hold points the projection leaves out: they shape it).
fn edit_curve(
    doc: &Document,
    cx: &Cx<'_>,
    edit: &mut LaneEdit,
    key: &str,
    (o, t): (usize, usize),
    shift: i64,
    out: &mut Out,
) {
    if let (Some(ot), Some(oi)) = (cx.raw.tracks.get(o), cx.ids.tracks.get(o)) {
        for ((target, points), ats) in ot.automation.iter().zip(&oi.automation) {
            if curve_key(cx, 1, target) == key {
                for (p, at) in points.iter().zip(ats) {
                    edit.delete(at, p.0);
                }
            }
        }
    }
    let (Some(tt), Some(ti)) = (cx.th.projection.tracks.get(t), cx.th.identity.tracks.get(t))
    else {
        return;
    };
    for ((target, _), ats) in tt.automation.iter().zip(&ti.automation) {
        if curve_key(cx, 0, target) != key {
            continue;
        }
        let Some(first) = ats.first() else { continue };
        let Ok((e, loc)) = cx.th.doc.event(EventId(first.event)) else {
            continue;
        };
        let EventBody::Automation { target: theirs, .. } = e.body else {
            continue;
        };
        let Ok(theirs_lane) = cx.th.doc.lane(loc.seq, loc.lane) else {
            continue;
        };
        let points: Vec<(Tick, f64)> = theirs_lane
            .active()
            .into_iter()
            .flat_map(|tk| tk.events.values())
            .filter_map(|e| match e.body {
                EventBody::Automation { target, value, .. } if target == theirs => {
                    Some((cx.to_ours(e.tick.0, shift), value))
                }
                _ => None,
            })
            .collect();
        match ours_target(doc, cx, key, None) {
            Some(mapped) => edit.insert.extend(curve_specs(mapped, &points)),
            // A send or device the strip step makes (`decide` resolved it
            // there).
            None => {
                if let Some(lane) = cx.ids.tracks.get(o).map(|x| x.lane) {
                    out.late.push((lane, key.to_owned(), points));
                }
            }
        }
    }
}

/// Automation events at `points` on `target`.
fn curve_specs(target: AutomationTarget, points: &[(Tick, f64)]) -> Vec<EventSpec> {
    points
        .iter()
        .map(|&(tick, value)| EventSpec {
            tick,
            dest: None,
            group_channel: None,
            mute: false,
            body: EventBody::automation(target, value),
        })
        .collect()
}

/// Step 4b: the curves of step 3 whose target the strip step made (a
/// send theirs added, or theirs' device list), one insert per curve; one ours still cannot hold
/// is listed under `UNPLACED` (`decide` resolves it the same way, so it
/// lists such a curve as not applied first).
fn late_curves(
    h: &mut History,
    cx: &Cx<'_>,
    slots: &Slots,
    out: &mut Out,
) -> Result<(), ModelError> {
    let late = std::mem::take(&mut out.late);
    if late.is_empty() {
        return Ok(());
    }
    for (lane, key, points) in late {
        cx.stop()?;
        let Some(mapped) = ours_target(h.doc(), cx, &key, Some(slots)) else {
            out.report.add(ItemKind::LeftOut, UNPLACED, None);
            continue;
        };
        if points.is_empty() {
            continue;
        }
        run(
            h,
            Command::Event(EventCmd::Insert {
                seq: cx.seq,
                lane: LaneId(lane),
                events: curve_specs(mapped, &points),
            }),
        )?;
    }
    Ok(())
}

/// Carries out one lane's edit: the uses it unrolls become what they play
/// (less what it deletes), then one delete and one insert.
fn apply_edit(
    h: &mut History,
    cx: &Cx<'_>,
    lane: u64,
    mut edit: LaneEdit,
    out: &mut Out,
) -> Result<(), ModelError> {
    let shift = play_shift(h.doc(), cx.seq, lane);
    if !edit.unroll.is_empty() {
        let specs = unrolled(h.doc(), cx, lane, &edit, shift);
        edit.insert.extend(specs);
        for u in &edit.unroll {
            edit.delete.insert(EventId(*u));
        }
        if let Ok(l) = h.doc().lane(cx.seq, LaneId(lane)) {
            for u in &edit.unroll {
                let used = match h.doc().event(EventId(*u)).map(|(e, _)| &e.body) {
                    Ok(EventBody::Reference { seq, .. }) => h
                        .doc()
                        .sequence(*seq)
                        .map(|s| s.name.clone())
                        .unwrap_or_default(),
                    _ => String::new(),
                };
                let what = if edit.looped.contains(u) {
                    text::LOOPS_UNROLLED
                } else {
                    text::USES_AS_NOTES
                };
                out.unrolled
                    .push((what, format!("Track '{}': use of '{used}'", l.name)));
            }
        }
    }
    // Whether new MIDI events go into regions of their own ([`loops::beside`]):
    // asked before a looped region here is written out.
    let apart = !edit.unroll.is_empty() || h.doc().lane(cx.seq, LaneId(lane)).is_ok_and(loops::any);
    // The looped regions theirs changed, before anything is deleted from
    // them ([`loops`]).
    for x in std::mem::take(&mut edit.loops) {
        cx.stop()?;
        let (gone, new) = loops::apply(h, cx, LaneId(lane), x, out)?;
        edit.delete.extend(gone);
        edit.homed.extend(new);
    }
    if !edit.delete.is_empty() {
        // The MIDI regions that own what goes: one left owning nothing
        // goes too ([`homes::emptied`]).
        let owners = homes::owners_of(h.doc(), &edit.delete);
        run(
            h,
            Command::Event(EventCmd::Delete {
                events: edit.delete.into_iter().collect(),
            }),
        )?;
        let gone = homes::emptied(h.doc(), &owners, &edit.theirs_windows);
        homes::delete_regions(h, gone)?;
    }
    // Theirs' events in theirs' clips, as regions with their windows; any
    // that cannot go in so join the drawing rule's inserts below.
    let homed = std::mem::take(&mut edit.homed);
    if !homed.is_empty() {
        let rest = homes::insert_homed(h, cx.seq, LaneId(lane), homed)?;
        edit.insert.extend(rest);
    }
    // Regions edited in place: partners first, crossfaded ones after, so
    // each crossfade is checked against its partner's new place; then the
    // inserts; then any crossfade an intermediate step settled is set
    // again, now that every region is where theirs has it.
    let crossfaded = |s: &EventSpec| {
        matches!(
            s.body,
            EventBody::AudioRegion {
                crossfade: true,
                ..
            }
        )
    };
    edit.replace
        .sort_by_key(|(e, s)| (crossfaded(s), s.tick, *e));
    for (event, spec) in &edit.replace {
        run(
            h,
            Command::Event(EventCmd::Replace {
                event: *event,
                spec: spec.clone(),
            }),
        )?;
    }
    let replaced = std::mem::take(&mut edit.replace);
    out.flagged.extend(
        replaced
            .iter()
            .filter(|(_, s)| crossfaded(s))
            .map(|(e, s)| (*e, s.clone())),
    );
    if apart {
        let new = std::mem::take(&mut edit.insert);
        edit.insert = loops::beside(h, (cx.seq, LaneId(lane)), new)?;
    }
    if !edit.insert.is_empty() {
        let r = run(
            h,
            Command::Event(EventCmd::Insert {
                seq: cx.seq,
                lane: LaneId(lane),
                events: edit.insert.clone(),
            }),
        )?;
        // A new region crossfading into one of ours that stays loses its
        // flag (the model's rule for a lone copy, plan 6c); theirs has the
        // crossfade, so [`reflag`] sets it again (Task 7).
        flag_made(&r, &edit.insert, &mut out.flagged)?;
    }
    for (event, spec) in replaced {
        let now = h.doc().event(event).ok().map(|(e, _)| {
            (
                e.tick == spec.tick,
                e.mute == spec.mute,
                e.body == spec.body,
            )
        });
        if now.is_some_and(|x| x != (true, true, true)) {
            run(h, Command::Event(EventCmd::Replace { event, spec }))?;
        }
    }
    Ok(())
}

/// Records each crossfaded region of `specs` that the insert `r` made, for
/// [`reflag`]. The insert makes one event per spec, in order; anything
/// else is refused rather than skipped (Task 7 fix round 1).
fn flag_made(
    r: &CmdReport,
    specs: &[EventSpec],
    flagged: &mut Vec<(EventId, EventSpec)>,
) -> Result<(), ModelError> {
    let made: Vec<EventId> = r
        .created
        .iter()
        .filter_map(|i| match i {
            AnyId::Event(e) => Some(*e),
            _ => None,
        })
        .collect();
    // The insert reports one event per spec, in order, then the MIDI
    // regions the drawing rule made for them.
    if made.len() < specs.len() {
        return Err(ModelError::invalid(
            "the merge's insert made a different number of events",
        ));
    }
    for (event, spec) in made.into_iter().zip(specs) {
        if matches!(
            spec.body,
            EventBody::AudioRegion {
                crossfade: true,
                ..
            }
        ) {
            flagged.push((event, spec.clone()));
        }
    }
    Ok(())
}

/// Sets again each of `flagged`'s crossfades a later command settled away
/// (a region placed before the tempo map it was cut for, Task 7).
fn reflag(h: &mut History, flagged: &[(EventId, EventSpec)]) -> Result<(), ModelError> {
    let fade = |b: &EventBody| match b {
        EventBody::AudioRegion {
            crossfade: true,
            fade_in,
            ..
        } => Some(fade_in.length_frames),
        _ => None,
    };
    for (event, spec) in flagged {
        // Its flag cleared, or its fade in shortened, under an earlier
        // step's tempo map (Task 7 fix round 2): set again as theirs has
        // it; the model keeps what the final layout can hold.
        let want = fade(&spec.body);
        let lost = h
            .doc()
            .event(*event)
            .is_ok_and(|(e, _)| match (fade(&e.body), want) {
                (None, _) => true,
                (Some(now), Some(w)) => now < w,
                (Some(_), None) => false,
            });
        if lost {
            run(
                h,
                Command::Event(EventCmd::Replace {
                    event: *event,
                    spec: spec.clone(),
                }),
            )?;
        }
    }
    Ok(())
}

/// What `edit`'s unrolled uses of `lane` play, as top-level events, less
/// the played events `edit` deletes.
fn unrolled(doc: &Document, cx: &Cx<'_>, lane: u64, edit: &LaneEdit, shift: i64) -> Vec<EventSpec> {
    let keep = |at: &EventAt, tick: i64| {
        edit.unroll.contains(&at.top) && !edit.gone_in_uses.contains(&(at.event, at.top, tick))
    };
    let spec = |at: &EventAt, tick: i64, pitch: Option<u8>| -> Option<EventSpec> {
        let (e, _) = doc.event(EventId(at.event)).ok()?;
        let mut body = e.body.clone();
        if let (Some(p), EventBody::Note { pitch: q, .. }) = (pitch, &mut body) {
            *q = p;
        }
        Some(EventSpec {
            tick: Tick(tick.saturating_sub(shift)),
            dest: e.dest,
            group_channel: e.group_channel,
            mute: false,
            body,
        })
    };
    let mut out = Vec::new();
    for o in lane_rows(cx, lane) {
        let (Some(t), Some(ids)) = (cx.raw.tracks.get(o), cx.ids.tracks.get(o)) else {
            continue;
        };
        for (n, at) in t.notes_played.iter().zip(&ids.notes) {
            if keep(at, n.tick) {
                // As long as it plays: its pass, region or use may cut it.
                out.extend(spec(at, n.tick, Some(n.pitch)).map(|mut s| {
                    loops::set_length(&mut s.body, Tick(n.duration));
                    s
                }));
            }
        }
        for (m, at) in t.midi.iter().zip(&ids.midi) {
            if keep(at, m.0) {
                out.extend(spec(at, m.0, None));
            }
        }
        for (r, at) in t.regions.iter().zip(&ids.regions) {
            if keep(at, r.tick) {
                out.extend(spec(at, r.tick, None));
            }
        }
        for ((_, points), ats) in t.automation.iter().zip(&ids.automation) {
            for (p, at) in points.iter().zip(ats) {
                if keep(at, p.0) {
                    out.extend(spec(at, p.0, None));
                }
            }
        }
    }
    out
}

// ---------------------------------------------------------------- takes

/// Whether `events` (a take's) are `specs`, ticks within `NOTE_TICKS`.
fn same_events(events: &[EventSpec], specs: &[EventSpec]) -> bool {
    if events.len() != specs.len() {
        return false;
    }
    let mut free: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for (i, e) in events.iter().enumerate() {
        free.entry(e.tick.0).or_default().push(i);
    }
    let alike = |e: &EventSpec, s: &EventSpec| {
        e.body == s.body && e.group_channel == s.group_channel && e.mute == s.mute
    };
    for s in specs {
        let t = s.tick.0;
        let range = t.saturating_sub(super::NOTE_TICKS)..=t.saturating_add(super::NOTE_TICKS);
        let found = free.range_mut(range).find_map(|(_, v)| {
            let p = v
                .iter()
                .position(|&i| events.get(i).is_some_and(|e| alike(e, s)))?;
            Some(v.remove(p))
        });
        if found.is_none() {
            return false;
        }
    }
    true
}

/// Ruling 6: theirs' version of `lane`'s conflicting parts as an
/// alternate take "Returned <date>" (" (2)", … when that name is taken),
/// ours' take staying active; none when an inactive take already holds
/// it (its name is listed instead). Answers the report's detail.
fn conflict_take(
    h: &mut History,
    cx: &Cx<'_>,
    lane: u64,
    parts: &[(usize, Unit)],
    date: &str,
    out: &mut Out,
) -> Result<Option<String>, ModelError> {
    let shift = play_shift(h.doc(), cx.seq, lane);
    let theirs_of = |o: usize| -> Option<usize> {
        cx.plan
            .matches
            .tracks
            .iter()
            .find(|r| r.ours == Some(o))
            .and_then(|r| r.theirs)
    };
    type Built = Vec<(EventSpec, Option<homes::Home>)>;
    let build = |h: &mut History, add: bool| -> Result<Option<Built>, ModelError> {
        let mut specs = Vec::new();
        for (o, unit) in parts {
            let Some(t) = theirs_of(*o) else { continue };
            match unit {
                Unit::Notes => {
                    let home = home_channel(h.doc(), cx.seq, lane);
                    specs.extend(theirs_notes(cx, t, shift, home, |_| true));
                    specs.extend(theirs_midi(cx, t, shift, home, |_| true));
                }
                Unit::Regions => match theirs_regions(h, cx, (*o, t), shift, add, |_| true)? {
                    Some(r) => specs.extend(r.into_iter().map(|s| (s, None))),
                    None => return Ok(None),
                },
                _ => {}
            }
        }
        Ok(Some(specs))
    };
    let Ok(l) = h.doc().lane(cx.seq, LaneId(lane)) else {
        return Ok(None);
    };
    let track = l.name.clone();
    let active = l.active_take;
    let has_pattern = lane_has_pattern(h.doc(), l);
    let line = |take: &str| {
        let line = text::conflict_take(&track, take);
        if has_pattern {
            text::track_plays(&line, text::WITH_PATTERN)
        } else {
            line
        }
    };
    // An inactive take that already holds theirs' version (without adding
    // media: a version with media ours lacks is new). One with a pattern
    // never does: it plays hits theirs has only as notes.
    if let Some(specs) = build(h, false)?
        && let Ok(l) = h.doc().lane(cx.seq, LaneId(lane))
    {
        let no_pattern = |tk: &Take| tk.events.values().all(|e| e.pattern().is_none());
        let mut others = l
            .takes
            .iter()
            .filter(|tk| tk.id != active && no_pattern(tk));
        let found = others.find(|tk| {
            // What the take plays: its MIDI regions are where its notes
            // lie (theirs' clips, else an insert draws them), and a note
            // a region's window hides plays nothing.
            let windows: BTreeMap<EventId, (Tick, Tick)> = tk
                .events
                .values()
                .filter_map(|e| window(e).map(|w| (e.id, w)))
                .collect();
            let events: Vec<EventSpec> = tk
                .events
                .values()
                .filter(|e| !windows.contains_key(&e.id))
                .filter(|e| {
                    e.region.is_none_or(|r| {
                        windows
                            .get(&r)
                            .is_some_and(|(s, x)| *s <= e.tick && e.tick < *x)
                    })
                })
                .map(|e| EventSpec {
                    tick: e.tick,
                    dest: e.dest,
                    group_channel: e.group_channel,
                    mute: e.mute,
                    body: e.body.clone(),
                })
                .collect();
            let specs: Vec<EventSpec> = specs.iter().map(|(s, _)| s.clone()).collect();
            same_events(&events, &specs)
        });
        if let Some(tk) = found {
            return Ok(Some(line(&tk.name)));
        }
    }
    let Some(built) = build(h, true)? else {
        return Ok(None);
    };
    let mut placed = LaneEdit::default();
    placed.place(built);
    let name = take_name(h.doc(), cx.seq, lane, date);
    let (seq, lane) = (cx.seq, LaneId(lane));
    run(
        h,
        Command::Lane(LaneCmd::AddTake {
            seq,
            lane,
            name: name.clone(),
        }),
    )?;
    // Theirs' clips first, as regions; then the rest by the drawing rule.
    let mut specs = homes::insert_homed(h, seq, lane, placed.homed)?;
    specs.splice(0..0, placed.insert);
    if !specs.is_empty() {
        let r = run(
            h,
            Command::Event(EventCmd::Insert {
                seq,
                lane,
                events: specs.clone(),
            }),
        )?;
        // Theirs' crossfades in the take, set again once the tempo map is
        // theirs ([`reflag`]).
        flag_made(&r, &specs, &mut out.flagged)?;
    }
    run(
        h,
        Command::Lane(LaneCmd::SetActiveTake {
            seq,
            lane,
            take: active,
        }),
    )?;
    Ok(Some(line(&name)))
}

/// "Returned <date>", or with " (2)", " (3)", … when the track has a take
/// of that name.
fn take_name(doc: &Document, seq: SeqId, lane: u64, date: &str) -> String {
    let base = format!("Returned {date}");
    let taken: BTreeSet<String> = doc
        .lane(seq, LaneId(lane))
        .map(|l| l.takes.iter().map(|t| t.name.clone()).collect())
        .unwrap_or_default();
    if !taken.contains(&base) {
        return base;
    }
    (2u64..)
        .map(|n| format!("{base} ({n})"))
        .find(|n| !taken.contains(n))
        .unwrap_or(base)
}

// ---------------------------------------------------------------- strips

/// Step 4: each strip unit theirs changed. The bypass and state units name
/// a device by its place in theirs' list: ours' slot for it, after a device
/// list change the one `devices` left (Task 6 fix round 1, I2). Answers
/// those.
fn strips(h: &mut History, cx: &Cx<'_>, out: &mut Out) -> Result<Slots, ModelError> {
    let mut slots = Slots::new();
    for d in &cx.plan.decisions {
        cx.stop()?;
        // A `DeletedHere` output (theirs aimed at a bus ours deleted) runs
        // nothing: ours' output stays as it is (VizDAW wins).
        if d.outcome != Outcome::Theirs {
            continue;
        }
        let Some(r) = cx.m_strip(d.row).copied() else {
            continue;
        };
        let (Some(t), Some(o)) = (r.theirs, r.ours) else {
            continue;
        };
        let (Some(strip), Some(ts)) = (cx.ours_strip_at(o), cx.th.projection.strips.get(t)) else {
            continue;
        };
        let slot_of = |i: usize| -> Option<u64> {
            let now = slots
                .get(&t)
                .or_else(|| cx.plan.paired.get(&t).map(|p| &p.ours))?;
            now.get(i).copied().flatten()
        };
        let cmd = match &d.unit {
            Unit::Strip(StripField::Level) => MixerCmd::SetGain {
                strip,
                gain_db: ts.gain_db,
            },
            Unit::Strip(StripField::Pan) => MixerCmd::SetPan { strip, pan: ts.pan },
            Unit::Strip(StripField::Mute) => MixerCmd::SetMute {
                strip,
                mute: ts.mute,
            },
            Unit::Strip(StripField::Solo) => MixerCmd::SetSolo {
                strip,
                solo: ts.solo,
            },
            Unit::Strip(StripField::Colour) => MixerCmd::SetColour {
                strip,
                colour: ts
                    .colour
                    .as_deref()
                    .and_then(nearest_swatch)
                    .map(|(s, _)| s),
            },
            Unit::Strip(StripField::Name) => MixerCmd::RenameStrip {
                strip,
                name: theirs_strip_name(cx, t).unwrap_or_else(|| ts.name.clone()),
            },
            Unit::Strip(StripField::Output) => MixerCmd::SetOutput {
                strip,
                output: match ts.output.and_then(|i| cx.ours_strip_for_theirs(i)) {
                    Some(to) if to != h.doc().mixer().master() => Output::Bus(to),
                    _ => Output::Master,
                },
            },
            Unit::Send(k) => {
                send(h, cx, (strip, ts), *k, out)?;
                continue;
            }
            Unit::Devices => {
                let now = devices(h, cx, strip, t)?;
                slots.insert(t, now);
                continue;
            }
            Unit::Bypass(i) => {
                let (Some(slot), Some(dev)) = (slot_of(*i), ts.devices.get(*i)) else {
                    continue;
                };
                MixerCmd::SetBypass {
                    slot: PluginInstanceId(slot),
                    bypass: dev.2,
                }
            }
            Unit::State(i) => {
                let (Some(slot), Some(from)) = (
                    slot_of(*i),
                    cx.th.identity.strips.get(t).and_then(|s| s.devices.get(*i)),
                ) else {
                    continue;
                };
                // `decide` lists a state theirs dropped (`NOT_APPLIED`).
                let Some(bytes) = theirs_state(&cx.th.doc, PluginInstanceId(*from)) else {
                    continue;
                };
                MixerCmd::SetPluginState {
                    slot: PluginInstanceId(slot),
                    bytes,
                }
            }
            _ => continue,
        };
        if let MixerCmd::SetOutput {
            output: Output::Bus(to),
            ..
        } = cmd
        {
            make_way(h, strip, to, out)?;
        }
        run(h, Command::Mixer(cmd))?;
    }
    Ok(slots)
}

/// Before `from` gets a way to `to`: the loops that would close a circle with
/// it go back to their channel. The other DAW never saw where they went.
/// [`deletions`] gives them their outputs again if it can.
fn make_way(h: &mut History, from: StripId, to: StripId, out: &mut Out) -> Result<(), ModelError> {
    let m = h.doc().mixer();
    let edges = routing_edges(m);
    // `start` and all that is reached from it, along the edges or against.
    let reached = |start: StripId, against: bool| {
        let mut found = BTreeSet::new();
        let mut open = vec![start];
        while let Some(s) = open.pop() {
            if found.insert(s) {
                let next = edges
                    .iter()
                    .map(|(a, b, _)| if against { (b, a) } else { (a, b) });
                open.extend(next.filter(|(a, _)| **a == s).map(|(_, b)| *b));
            }
        }
        found
    };
    let (after, before) = (reached(to, false), reached(from, true));
    let mut closing = Vec::new();
    for (on, bus, kind) in &edges {
        if let EdgeKind::Loop(slot, loop_) = *kind
            && after.contains(on)
            && before.contains(bus)
        {
            closing.push(LoopBack {
                on: *on,
                slot,
                loop_,
                output: Output::Bus(*bus),
                detail: loop_line(&m.strip(*on)?.name, loop_, &m.strip(*bus)?.name),
            });
        }
    }
    for l in closing {
        set_output(h, &l, None)?;
        out.back.push(l);
    }
    Ok(())
}

fn set_output(h: &mut History, l: &LoopBack, to: Option<Output>) -> Result<(), ModelError> {
    let set = LooperCmd::Set {
        slot: l.slot,
        loop_: l.loop_,
        change: LoopChange::Output(to),
    };
    run(h, Command::Looper(set)).map(|_| ())
}

/// Theirs' name for theirs strip `t` when the import made it for an audio
/// track: the file's channel name.
fn theirs_strip_name(cx: &Cx<'_>, t: usize) -> Option<String> {
    let id = cx.th.identity.strips.get(t)?.strip?;
    cx.th.origins.channel_names.get(&StripId(id)).cloned()
}

fn theirs_state(doc: &Document, slot: PluginInstanceId) -> Option<Arc<[u8]>> {
    doc.state_arc(doc.plugin_slot(slot)?.state?)
}

/// Theirs' send to target row `k`, on ours' `strip`.
fn send(
    h: &mut History,
    cx: &Cx<'_>,
    (strip, ts): (StripId, &PStrip),
    k: usize,
    out: &mut Out,
) -> Result<(), ModelError> {
    let Some(target) = cx.ours_strip_of_row(k) else {
        return Ok(());
    };
    let theirs = ts.sends.iter().find(|s| cx.theirs_row(s.0) == Some(k));
    let index = h
        .doc()
        .mixer()
        .strip(strip)?
        .sends
        .iter()
        .position(|s| s.target == target);
    let aux = |&(_, level_db, pre_fader, enabled): &(usize, f64, bool, bool)| AuxSend {
        target,
        level_db,
        pre_fader,
        enabled,
        co_producer: false,
    };
    let cmd = match (theirs, index) {
        (Some(s), Some(index)) => MixerCmd::EditSend {
            strip,
            index,
            send: aux(s),
        },
        (Some(s), None) => {
            make_way(h, strip, target, out)?;
            MixerCmd::AddSend {
                strip,
                send: aux(s),
            }
        }
        (None, Some(index)) => {
            if send_curves_follow(h, strip, index)? {
                let m = h.doc().mixer();
                let line = send_line(&m.strip(strip)?.name, &m.strip(target)?.name);
                out.report
                    .add(ItemKind::Changed, text::SEND_CURVES_GONE, Some(line));
            }
            MixerCmd::RemoveSend { strip, index }
        }
        (None, None) => return Ok(()),
    };
    run(h, Command::Mixer(cmd))?;
    Ok(())
}

/// A [`text::SEND_CURVES_GONE`] detail.
fn send_line(strip: &str, to: &str) -> String {
    format!("Strip '{strip}': send to '{to}'")
}

/// Before `strip`'s send `index` is removed (Task 7 case B rulings):
/// every curve on it goes, and each curve on a later send of the strip
/// is moved down one, so no curve ever drives another send. In every
/// sequence and take of the project.
/// Answers whether any curve was on it.
fn send_curves_follow(h: &mut History, strip: StripId, index: usize) -> Result<bool, ModelError> {
    let mut gone = Vec::new();
    let mut moved = Vec::new();
    for s in h.doc().sequences().values() {
        for e in s
            .lanes
            .iter()
            .flat_map(|l| l.takes.iter())
            .flat_map(|t| t.events.values())
        {
            let EventBody::Automation {
                target: AutomationTarget::SendLevel(on, i),
                value,
                shape,
            } = e.body
            else {
                continue;
            };
            let k = usize::from(i.0);
            if on != strip || k < index {
                continue;
            }
            if k == index {
                gone.push(e.id);
            } else {
                let mut spec = e.spec();
                spec.body = EventBody::automation_shaped(
                    AutomationTarget::SendLevel(on, SendIndex(i.0.saturating_sub(1))),
                    value,
                    shape,
                );
                moved.push((e.id, spec));
            }
        }
    }
    let had = !gone.is_empty();
    if had {
        run(h, Command::Event(EventCmd::Delete { events: gone }))?;
    }
    for (event, spec) in moved {
        run(h, Command::Event(EventCmd::Replace { event, spec }))?;
    }
    Ok(had)
}

/// The plug-in slot `r` made.
fn made(r: &CmdReport) -> Option<PluginInstanceId> {
    r.created.iter().find_map(|id| match id {
        AnyId::Plugin(p) => Some(*p),
        _ => None,
    })
}

/// A new slot as theirs' `from` is: its bypass, state and mapped values.
fn settle(
    h: &mut History,
    cx: &Cx<'_>,
    slot: PluginInstanceId,
    from: &PluginSlot,
) -> Result<(), ModelError> {
    if from.bypass {
        run(
            h,
            Command::Mixer(MixerCmd::SetBypass { slot, bypass: true }),
        )?;
    }
    if let Some(bytes) = theirs_state(&cx.th.doc, from.id) {
        run(h, Command::Mixer(MixerCmd::SetPluginState { slot, bytes }))?;
    }
    // An `Equalizer` theirs mapped onto the bundled EQ is all overlay
    // (plan 6g Task 5).
    if !from.params.is_empty() {
        let params = from.params.iter().map(|(k, v)| (*k, *v)).collect();
        run(
            h,
            Command::Mixer(MixerCmd::SetPluginParams { slot, params }),
        )?;
    }
    Ok(())
}

/// Theirs' device list on ours' `strip` (Ruling 5): the EQ slot, then the
/// inserts, in theirs' order. A track's instrument belongs to its
/// destination and is not changed here. Answers the slot of each of theirs'
/// devices, by its place in theirs' list.
///
/// **A plug-in both sides have** ([`target::pair`]) keeps its slot, moved to
/// its place, with all it had; what theirs changed on it is its bypass and
/// state units' ([`strips`]). Every other one of theirs is a new slot with
/// theirs' bypass and state, and every other one of ours goes. One that a
/// file without EQ tags gives back as the first insert is still in the EQ
/// slot.
///
/// **Built-in effects** are in no file, so theirs' list says nothing about
/// them: each keeps its slot, right after the plug-in it followed
/// ([`builtin_places`]). One in the EQ slot stays there; theirs' EQ is then
/// the first plug-in of the inserts.
fn devices(
    h: &mut History,
    cx: &Cx<'_>,
    strip: StripId,
    t: usize,
) -> Result<Vec<Option<u64>>, ModelError> {
    let Some(paired) = cx.plan.paired.get(&t) else {
        return Ok(Vec::new());
    };
    let mut now = paired.ours.clone();
    let from = cx.th.identity.strips.get(t).and_then(|s| s.strip);
    let Some(ts) = from.and_then(|s| cx.th.doc.mixer().strip(StripId(s)).ok()) else {
        return Ok(now);
    };
    let ours = h.doc().mixer().strip(strip)?.clone();
    // Theirs' own devices, each with ours' slot that it is.
    let list: Vec<(&PluginSlot, Option<&PluginSlot>)> = target::own_slots(ts)
        .zip(paired.ours.iter().skip(paired.instruments))
        .map(|(s, id)| {
            let is = |x: &&PluginSlot| Some(x.id.0) == *id;
            (s, target::own_slots(&ours).find(is))
        })
        .collect();
    let in_eq = |s: Option<&PluginSlot>| s.is_some() && s == ours.eq.as_ref();
    let eq_stays = ours.eq.as_ref().is_some_and(target::is_builtin);
    // Whether the first of them goes in the EQ slot.
    let front = !eq_stays && (ts.eq.is_some() || list.first().is_some_and(|(_, o)| in_eq(*o)));
    let mut slots: Vec<PluginInstanceId> = Vec::with_capacity(list.len());
    // A new slot for theirs' `s`.
    let fill = |h: &mut History, cmd: MixerCmd, s: &PluginSlot| {
        let r = run(h, Command::Mixer(cmd))?;
        let slot = made(&r).ok_or_else(|| ModelError::invalid("no plug-in slot was made"))?;
        settle(h, cx, slot, s)?;
        Ok::<_, ModelError>(slot)
    };
    let inserts = list.get(usize::from(front)..).unwrap_or_default();
    let first = list.first().filter(|_| front);
    if let Some(eq) = ours.eq.as_ref().filter(|_| !eq_stays) {
        if inserts.iter().any(|(_, o)| *o == Some(eq)) {
            let index = 0;
            run(h, Command::Mixer(MixerCmd::EqToInsert { strip, index }))?;
        } else if first.is_none_or(|(_, o)| *o != Some(eq)) {
            let plugin = None;
            run(h, Command::Mixer(MixerCmd::SetEq { strip, plugin }))?;
        }
    }
    if let Some((s, o)) = first {
        slots.push(match o {
            Some(o) => {
                if !in_eq(Some(o)) {
                    run(h, Command::Mixer(MixerCmd::InsertToEq { slot: o.id }))?;
                }
                o.id
            }
            None => {
                let plugin = Some(s.plugin.clone());
                fill(h, MixerCmd::SetEq { strip, plugin }, s)?
            }
        });
    }
    for s in ours.inserts.iter().filter(|s| !target::is_builtin(s)) {
        if !list.iter().any(|(_, o)| *o == Some(s)) {
            run(h, Command::Mixer(MixerCmd::RemoveInsert { slot: s.id }))?;
        }
    }
    let mut builtins = builtin_places(&ours, &list, front);
    let mut at = 0usize;
    let stay = |h: &mut History, slot: PluginInstanceId, index: usize| {
        let inserts = &h.doc().mixer().strip(strip)?.inserts;
        if inserts.get(index).map(|s| s.id) != Some(slot) {
            run(
                h,
                Command::Mixer(MixerCmd::MoveInsert { slot, strip, index }),
            )?;
        }
        Ok::<(), ModelError>(())
    };
    for slot in builtins.remove(&None).unwrap_or_default() {
        stay(h, slot, at)?;
        at += 1;
    }
    for (i, (s, o)) in list.iter().enumerate().skip(usize::from(front)) {
        slots.push(match o {
            Some(o) => {
                stay(h, o.id, at)?;
                o.id
            }
            None => {
                let (index, plugin) = (Some(at), s.plugin.clone());
                let add = MixerCmd::AddInsert {
                    strip,
                    index,
                    plugin,
                };
                fill(h, add, s)?
            }
        });
        at += 1;
        for slot in builtins.remove(&Some(i)).unwrap_or_default() {
            stay(h, slot, at)?;
            at += 1;
        }
    }
    for (x, slot) in now.iter_mut().skip(paired.instruments).zip(slots) {
        *x = Some(slot.0);
    }
    Ok(now)
}

/// Where each built-in insert of `ours` goes once theirs' plug-ins land:
/// right after the plug-in it followed, or the nearest earlier one that is
/// still there, by its place in `list` (theirs' own devices, each with ours'
/// slot that it is); `None` for before every insert, and after the first
/// of `list` when it goes in the EQ slot (`front`).
///
/// A plug-in of ours is still there when one of theirs' is its slot, else
/// when a new one of theirs is the same plug-in (an `Equalizer` mapped onto
/// it, which [`target::pair`] leaves alone).
fn builtin_places(
    ours: &Strip,
    list: &[(&PluginSlot, Option<&PluginSlot>)],
    front: bool,
) -> BTreeMap<Option<usize>, Vec<PluginInstanceId>> {
    let mut landed: BTreeMap<PluginInstanceId, usize> = list
        .iter()
        .enumerate()
        .filter_map(|(i, (_, o))| Some((o.as_ref()?.id, i)))
        .collect();
    let mut free: Vec<(usize, &PluginRef)> = list
        .iter()
        .enumerate()
        .filter(|(_, (_, o))| o.is_none())
        .map(|(i, (s, _))| (i, &s.plugin))
        .collect();
    for o in target::own_slots(ours) {
        let same = |t: &PluginRef| t.format == o.plugin.format && t.id == o.plugin.id;
        if !landed.contains_key(&o.id)
            && let Some(k) = free.iter().position(|(_, t)| same(t))
        {
            landed.insert(o.id, free.remove(k).0);
        }
    }
    let place = |id: PluginInstanceId| {
        let i = *landed.get(&id)?;
        Some((!front || i > 0).then_some(i))
    };
    let mut out: BTreeMap<Option<usize>, Vec<PluginInstanceId>> = BTreeMap::new();
    let mut after = ours.eq.as_ref().and_then(|e| place(e.id)).flatten();
    for s in &ours.inserts {
        if target::is_builtin(s) {
            out.entry(after).or_default().push(s.id);
        } else if let Some(at) = place(s.id) {
            after = at;
        }
    }
    out
}

// ---------------------------------------------------------------- markers and maps

/// Step 5: the merged marker list, in one `SetMarkers`.
fn markers(h: &mut History, cx: &Cx<'_>) -> Result<(), ModelError> {
    let mut theirs_for: BTreeMap<usize, usize> = BTreeMap::new();
    let mut removed = BTreeSet::new();
    let mut added = Vec::new();
    for d in &cx.plan.decisions {
        if d.unit != Unit::Marker {
            continue;
        }
        let Some(r) = cx.plan.matches.markers.get(d.row) else {
            continue;
        };
        match (d.outcome, r.theirs, r.ours) {
            (Outcome::Theirs, Some(t), Some(o)) => {
                theirs_for.insert(o, t);
            }
            (Outcome::Removed, _, Some(o)) => {
                removed.insert(o);
            }
            (Outcome::Added, Some(t), None) => added.push(t),
            _ => {}
        }
    }
    if theirs_for.is_empty() && removed.is_empty() && added.is_empty() {
        return Ok(());
    }
    let theirs = |t: usize| {
        cx.th.projection.markers.get(t).map(|(tick, name)| Marker {
            tick: cx.to_ours(*tick, 0),
            name: name.clone(),
        })
    };
    let mut list: Vec<Marker> = Vec::new();
    for (o, m) in h.doc().sequence(cx.seq)?.markers.iter().enumerate() {
        if removed.contains(&o) {
            continue;
        }
        match theirs_for.get(&o) {
            Some(t) => list.extend(theirs(*t)),
            None => list.push(m.clone()),
        }
    }
    list.extend(added.into_iter().filter_map(theirs));
    list.sort_by_key(|m| m.tick);
    run(
        h,
        Command::Sequence(SequenceCmd::SetMarkers {
            seq: cx.seq,
            markers: list.into_iter().collect(),
        }),
    )?;
    Ok(())
}

/// Step 5: theirs' tempo and meter maps, whole (the key signatures stay
/// ours'), and the song-info fields theirs changed, in one `SetInfo`.
fn maps(h: &mut History, cx: &Cx<'_>) -> Result<(), ModelError> {
    let theirs = |u: &Unit| {
        cx.plan
            .decisions
            .iter()
            .any(|d| &d.unit == u && d.outcome == Outcome::Theirs)
    };
    if theirs(&Unit::Tempo) {
        let points = cx
            .th
            .projection
            .tempo
            .iter()
            .map(|&(tick, bpm, ramp)| TempoPoint {
                tick: cx.to_ours(tick, 0),
                bpm: Bpm(bpm),
                shape: if ramp {
                    core_model::shape::SegmentShape::Straight
                } else {
                    core_model::shape::SegmentShape::Hold
                },
            })
            .collect();
        let tempo = TempoMap::new(points)?;
        run(
            h,
            Command::Sequence(SequenceCmd::SetTempo { seq: cx.seq, tempo }),
        )?;
    }
    if theirs(&Unit::Meter) {
        let ours = h.doc().sequence(cx.seq)?.meter.clone();
        let entries = cx
            .th
            .projection
            .meter
            .iter()
            .map(|&(tick, num, den)| {
                let tick = cx.to_ours(tick, 0);
                let key = ours
                    .entries()
                    .iter()
                    .rev()
                    .find(|e| e.tick <= tick)
                    .or_else(|| ours.entries().front())
                    .map(|e| e.key)
                    .unwrap_or_default();
                MeterEntry {
                    tick,
                    meter: Meter { num, den },
                    key,
                }
            })
            .collect();
        let meter = MeterMap::new(entries)?;
        run(
            h,
            Command::Sequence(SequenceCmd::SetMeter { seq: cx.seq, meter }),
        )?;
    }
    let fields: Vec<usize> = cx
        .plan
        .decisions
        .iter()
        .filter(|d| d.outcome == Outcome::Theirs)
        .filter_map(|d| match d.unit {
            Unit::Info(i) => Some(i),
            _ => None,
        })
        .collect();
    if !fields.is_empty() {
        let mut info = h.doc().settings().info.clone();
        for i in fields {
            let v = cx.th.projection.info.get(i).cloned().flatten();
            if let Some(f) = info.fields_mut().into_iter().nth(i) {
                *f = v;
            }
        }
        run(h, Command::Settings(SettingsCmd::SetInfo { info }))?;
    }
    Ok(())
}

// ---------------------------------------------------------------- deletions

/// Step 6 (Ruling 7): a track theirs deleted and ours did not change is
/// removed; one holding what the file cannot carry, or a split track's
/// part whose other part stays, is emptied of what the file carries, but
/// never of a pattern or a use that plays one. A bus is removed.
fn deletions(h: &mut History, cx: &Cx<'_>, out: &mut Out) -> Result<(), ModelError> {
    let mut gone: Vec<(u64, Vec<(usize, Outcome)>)> = Vec::new();
    for d in &cx.plan.decisions {
        if d.unit != Unit::Track || !matches!(d.outcome, Outcome::Removed | Outcome::KeptEmpty) {
            continue;
        }
        let Some(o) = cx.m_track(d.row).and_then(|r| r.ours) else {
            continue;
        };
        let Some(lane) = cx.ids.tracks.get(o).map(|t| t.lane) else {
            continue;
        };
        match gone.iter_mut().find(|(l, _)| *l == lane) {
            Some((_, parts)) => parts.push((o, d.outcome)),
            None => gone.push((lane, vec![(o, d.outcome)])),
        }
    }
    for (lane, parts) in gone {
        cx.stop()?;
        let whole = parts.len() == lane_rows(cx, lane).len()
            && parts.iter().all(|(_, o)| *o == Outcome::Removed);
        if whole {
            let held = builtin_strips(h.doc());
            let track = h.doc().lane(cx.seq, LaneId(lane))?.name.clone();
            run(
                h,
                Command::Lane(LaneCmd::Remove {
                    seq: cx.seq,
                    lane: LaneId(lane),
                }),
            )?;
            builtins_gone(h.doc(), held, Some(&track), out);
            continue;
        }
        let mut events: BTreeSet<EventId> = parts
            .iter()
            .filter_map(|(o, _)| cx.ids.tracks.get(*o))
            .flat_map(carried)
            .map(|at| EventId(at.top))
            .collect();
        // With their MIDI regions, which take every event they own (the
        // hidden ones too): the part is gone, not its notes alone.
        let owners: Vec<EventId> = events
            .iter()
            .filter_map(|e| h.doc().event(*e).ok().and_then(|(e, _)| e.region))
            .collect();
        events.extend(owners);
        // A hit's event is its pattern's region: a pattern stays.
        let doc = h.doc();
        let stays = |(e, _): (&Event, _)| event_has_pattern(doc, e);
        events.retain(|e| !doc.event(*e).is_ok_and(stays));
        if !events.is_empty() {
            run(
                h,
                Command::Event(EventCmd::Delete {
                    events: events.into_iter().collect(),
                }),
            )?;
        }
    }
    let mut loops = Vec::new();
    for d in &cx.plan.decisions {
        cx.stop()?;
        if d.unit == Unit::Bus
            && d.outcome == Outcome::Removed
            && let Some(strip) = cx
                .m_strip(d.row)
                .and_then(|r| r.ours)
                .and_then(|o| cx.ours_strip_at(o))
        {
            // The bus's removal drops every send to it: their curves go
            // first, and the later sends' move down (Task 7 case B
            // re-review, N2). A send ours kept is listed.
            let bus = h.doc().mixer().strip(strip)?.name.clone();
            let mut sends: Vec<(StripId, String, usize)> = Vec::new();
            for st in h.doc().mixer().strips().values() {
                for (k, x) in st.sends.iter().enumerate().rev() {
                    if x.target == strip {
                        sends.push((st.id, st.name.clone(), k));
                    }
                }
            }
            for (from, name, k) in sends {
                if send_curves_follow(h, from, k)? {
                    out.report.add(
                        ItemKind::Changed,
                        text::SEND_CURVES_GONE,
                        Some(send_line(&name, &bus)),
                    );
                }
            }
            let held = builtin_strips(h.doc());
            loops.extend(loops_to(h.doc(), strip));
            run(h, Command::Mixer(MixerCmd::RemoveBus { strip }))?;
            builtins_gone(h.doc(), held, None, out);
        }
    }
    // All routing is as it stays: a loop that had to make way for a change on
    // the way here has its output again. Else its bus is gone or feeds it.
    for l in std::mem::take(&mut out.back) {
        if h.doc().plugin_slot(l.slot).is_some() && set_output(h, &l, Some(l.output)).is_err() {
            loops.push(((l.on, l.loop_), l.detail));
        }
    }
    // One whose own bus went too is not back on it.
    for ((from, _), detail) in loops {
        if h.doc().mixer().strip(from).is_ok() {
            let detail = Some(detail);
            out.report.add(ItemKind::Changed, text::LOOPS_BACK, detail);
        }
    }
    Ok(())
}

/// A [`text::LOOPS_BACK`] detail; 0 is Loop 1.
fn loop_line(on: &str, loop_: u8, to: &str) -> String {
    format!("Strip '{on}': Loop {} to '{to}'", loop_ + 1)
}

/// The loops that go to `bus`, by their strip and loop, and how the report
/// says it of each.
fn loops_to(doc: &Document, bus: StripId) -> BTreeMap<(StripId, u8), String> {
    let m = doc.mixer();
    let edges = routing_edges(m).into_iter();
    edges
        .filter_map(|(from, to, kind)| match kind {
            EdgeKind::Loop(_, i) if to == bus => {
                let (on, to) = (&m.strip(from).ok()?.name, &m.strip(bus).ok()?.name);
                Some(((from, i), loop_line(on, i, to)))
            }
            _ => None,
        })
        .collect()
}

/// The strips holding built-in effects, with their names.
fn builtin_strips(doc: &Document) -> Vec<(StripId, String)> {
    let holds = |s: &Strip| s.eq.iter().chain(s.inserts.iter()).any(target::is_builtin);
    let strips = doc.mixer().strips().values().filter(|s| holds(s));
    strips.map(|s| (s.id, s.name.clone())).collect()
}

/// Lists each strip of `held` a deletion (of `track`, or a bus) took away:
/// the file could not say it held built-in effects.
fn builtins_gone(doc: &Document, held: Vec<(StripId, String)>, track: Option<&str>, out: &mut Out) {
    for (strip, name) in held {
        if doc.mixer().strip(strip).is_err() {
            let of = track
                .filter(|t| *t != name)
                .map(|t| format!(" (track '{t}')"))
                .unwrap_or_default();
            out.report.add(
                ItemKind::Changed,
                text::BUILTINS_GONE,
                Some(format!("Strip '{name}'{of}")),
            );
        }
    }
}

/// Every event a track part plays that the file carries.
fn carried(ids: &TrackIds) -> impl Iterator<Item = &EventAt> {
    ids.notes
        .iter()
        .chain(&ids.midi)
        .chain(&ids.regions)
        .chain(ids.automation.iter().flatten())
}
