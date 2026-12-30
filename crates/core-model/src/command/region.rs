//! Region commands (MIDI regions spec, "Gestures and commands"): a MIDI
//! region moves and copies with every event it owns, hidden ones
//! included. Audio regions are accepted and own nothing. Automation never
//! moves with a region. Trim changes a MIDI region's window and leaves its
//! events where they are; Split cuts regions in two at a tick; Join makes
//! MIDI regions on one take one.

use super::AudioCmd;
use super::Report;
use super::audio::{split_audio, splits_audio};
use super::event::{edit_events, ensure_drum_row};
use crate::document::Document;
use crate::error::{ModelError, Result};
use crate::event::{Event, EventBody, EventSpec, LoopCount};
use crate::ids::{AnyId, EventId, LaneId, SeqId, TakeId};
use crate::midi_region::{copy_events, expand_regions, ownable, owned, set_window, uncap, window};
use crate::pattern::StepPattern;
use crate::placement::region_refusal;
use crate::rules::{check_event, check_event_fields, check_region_name};
use crate::time::Tick;
use std::collections::BTreeSet;
use std::sync::Arc;

/// The refusal when no region has the split point strictly inside it.
pub const NOTHING_TO_SPLIT: &str = "Nothing to split here";

/// The refusal when a looped region would be split.
pub const UNLOOP_TO_SPLIT: &str = "Unloop the region to split it";

/// The refusal when Loop names an audio region (ruling R16).
pub const LOOP_MIDI_ONLY: &str = "Loop works on MIDI regions";

/// The refusal when Join names fewer than two regions (ruling R16).
pub const JOIN_NEEDS_TWO: &str = "Select two or more regions to join";

/// The refusal when a looped region would be joined.
pub const UNLOOP_TO_JOIN: &str = "Unloop the regions to join them";

/// The refusal when Join names regions on more than one track or take
/// (ruling R16).
pub const JOIN_ONE_TRACK: &str = "Join regions on one track";

/// The refusal when Join names regions whose mutes differ (fix round 1,
/// I-1): the joined region has one mute.
pub const JOIN_SAME_MUTE: &str = "Mute or unmute them all to join";

/// The refusal when an unselected looped region on the take starts
/// inside the joined span (fix round 1, I-2): removing a piece would move
/// where it stops.
pub const UNLOOP_BETWEEN_TO_JOIN: &str = "Unloop the region in between to join";

/// The refusal when Join names an audio region.
pub const JOIN_MIDI_ONLY: &str = "Join works on MIDI regions";

/// The refusal when Join names a region with a pattern: steps and notes do
/// not go in one region, and two patterns have their own rows.
pub const CONVERT_TO_JOIN: &str = "Convert patterns to notes to join them";

/// The most pieces SplitEvery makes of one region.
pub const SPLIT_EVERY_MAX_PIECES: usize = 256;

/// The refusal when SplitEvery would make more than
/// [`SPLIT_EVERY_MAX_PIECES`] pieces.
pub const TOO_MANY_PIECES: &str = "too many pieces: at most 256 per region";

/// Region edits. Each is one undo step.
#[derive(Debug, Clone, PartialEq)]
pub enum RegionCmd {
    /// Move regions in time, and optionally into another track's active
    /// take, with all their owned events.
    Move {
        /// The regions (MIDI or audio).
        regions: Vec<EventId>,
        /// Time offset.
        delta: Tick,
        /// Destination track; `None` (or a region's own track) keeps each
        /// region in its take.
        to_lane: Option<(SeqId, LaneId)>,
    },
    /// Copy regions, moved by `delta`: each copy owns copies of its
    /// source's owned events. Other events named with them (a reference
    /// or loose events dragged with a region) copy as events do, in the
    /// same step: beside their sources in their own track, inserted into
    /// the target track otherwise (Task 9 fix round 1).
    Copy {
        /// The regions (MIDI or audio), and any other events copied with
        /// them; at least one region.
        regions: Vec<EventId>,
        /// Time offset of the copies.
        delta: Tick,
        /// Destination track; `None` (or a region's own track) puts each
        /// copy in its source's take.
        to_lane: Option<(SeqId, LaneId)>,
    },
    /// Set a MIDI region's start and length (>= 1). Its owned events stay
    /// where they are: the ones outside the new window are hidden, not
    /// deleted. A pattern's hits stay in place too, and a longer region
    /// plays more of them.
    Trim {
        /// The MIDI region.
        region: EventId,
        /// The new start.
        start: Tick,
        /// The new length (>= 1).
        length: Tick,
    },
    /// Split each region with `at` strictly inside it in two at `at`.
    /// Refused when no region splits, or when any region is looped.
    Split {
        /// The regions (MIDI or audio).
        regions: Vec<EventId>,
        /// The split point.
        at: Tick,
    },
    /// Split a region into pieces of length `every` (>= 1) from its start
    /// to its end (the last piece may be shorter). Refused as `Split` is.
    SplitEvery {
        /// The region (MIDI or audio).
        region: EventId,
        /// The piece length.
        every: Tick,
    },
    /// Insert a MIDI region `[tick, tick + length)` into a track's active
    /// take, owning `events` (each ownable, its tick inside the window).
    /// No events makes an empty region.
    Insert {
        /// Sequence.
        seq: SeqId,
        /// Track.
        lane: LaneId,
        /// The region's start.
        tick: Tick,
        /// The region's length (>= 1).
        length: Tick,
        /// The region's name.
        name: Option<String>,
        /// The events it owns.
        events: Vec<EventSpec>,
    },
    /// Rename a MIDI or audio region with the audio rename rules: the
    /// name is trimmed; `None` or a blank name clears it.
    SetName {
        /// The region.
        region: EventId,
        /// The new name.
        name: Option<String>,
    },
    /// Set how MIDI regions repeat: `Count(1)` plays once (Loop Off),
    /// `Count(n)` n times, `Fill` until the next region (ruling R15).
    /// Refused with [`LOOP_MIDI_ONLY`] when any region is audio.
    SetLoop {
        /// The MIDI regions.
        regions: Vec<EventId>,
        /// How each repeats.
        loop_count: LoopCount,
    },
    /// Join two or more MIDI regions on one take into the earliest (the
    /// lowest id among those starting together), which keeps its id, name
    /// and mute and spans from the earliest start to the latest end. It
    /// takes every event the others own, hidden ones too, and the others
    /// are removed; regions in between that are not named are untouched.
    /// An audible note the old region's end cut keeps that cut, so the
    /// regions play as before; hidden notes inside the new span become
    /// audible, and the report says how many. Refused with
    /// [`JOIN_NEEDS_TWO`], [`JOIN_MIDI_ONLY`], [`JOIN_ONE_TRACK`],
    /// [`CONVERT_TO_JOIN`], [`UNLOOP_TO_JOIN`], [`JOIN_SAME_MUTE`] or
    /// [`UNLOOP_BETWEEN_TO_JOIN`].
    Join {
        /// The MIDI regions.
        regions: Vec<EventId>,
    },
}

impl RegionCmd {
    /// Stable command name.
    pub fn name(&self) -> &'static str {
        match self {
            RegionCmd::Move { .. } => "Move Region",
            RegionCmd::Copy { .. } => "Copy Region",
            RegionCmd::Trim { .. } => "Trim Region",
            RegionCmd::Split { .. } | RegionCmd::SplitEvery { .. } => "Split Region",
            RegionCmd::Insert { .. } => "Insert Region",
            RegionCmd::SetName { .. } => "Rename Region",
            RegionCmd::SetLoop { .. } => "Loop Region",
            RegionCmd::Join { .. } => "Join Regions",
        }
    }
}

pub(crate) fn apply(d: &mut Document, cmd: &RegionCmd, r: &mut Report) -> Result<()> {
    match cmd {
        RegionCmd::Move {
            regions,
            delta,
            to_lane,
        } => move_regions(d, regions, *delta, *to_lane, r),
        RegionCmd::Copy {
            regions,
            delta,
            to_lane,
        } => copy_carried(d, regions, *delta, *to_lane, r),
        RegionCmd::Trim {
            region,
            start,
            length,
        } => trim_region(d, *region, *start, *length),
        RegionCmd::Split { regions, at } => split_regions(d, regions, *at, r),
        RegionCmd::SplitEvery { region, every } => split_every(d, *region, *every, r),
        RegionCmd::Insert {
            seq,
            lane,
            tick,
            length,
            name,
            events,
        } => insert_region(d, *seq, *lane, *tick, *length, name.as_deref(), events, r),
        RegionCmd::SetName { region, name } => set_name(d, *region, name.as_deref(), r),
        RegionCmd::SetLoop {
            regions,
            loop_count,
        } => set_loop(d, regions, *loop_count),
        RegionCmd::Join { regions } => join_regions(d, regions, r),
    }
}

/// The MIDI regions Join names, each once, earliest first (then by id);
/// refuses the list in the order: fewer than two, a non-region, audio,
/// another track or take, a pattern, a loop, mixed mutes, a looped region
/// in between.
fn joined(d: &Document, regions: &[EventId]) -> Result<Vec<EventId>> {
    let distinct: BTreeSet<EventId> = regions.iter().copied().collect();
    if distinct.len() < 2 {
        return Err(ModelError::invalid(JOIN_NEEDS_TWO));
    }
    let regions = checked(d, regions)?;
    let mut place = None;
    for id in &regions {
        let (e, loc) = d.event(*id)?;
        if matches!(e.body, EventBody::AudioRegion { .. }) {
            return Err(ModelError::invalid(JOIN_MIDI_ONLY));
        }
        let here = (loc.seq, loc.lane, loc.take);
        if *place.get_or_insert(here) != here {
            return Err(ModelError::invalid(JOIN_ONE_TRACK));
        }
    }
    for id in &regions {
        if d.event(*id)?.0.pattern().is_some() {
            return Err(ModelError::invalid(CONVERT_TO_JOIN));
        }
    }
    for id in &regions {
        if let EventBody::MidiRegion { loop_count, .. } = &d.event(*id)?.0.body
            && *loop_count != LoopCount::Count(1)
        {
            return Err(ModelError::invalid(UNLOOP_TO_JOIN));
        }
    }
    let mut mutes = BTreeSet::new();
    let mut span: Option<(Tick, Tick)> = None;
    for id in &regions {
        let e = d.event(*id)?.0;
        mutes.insert(e.mute);
        if let Some((a, b)) = window(e) {
            span = Some(span.map_or((a, b), |(s, t)| (s.min(a), t.max(b))));
        }
    }
    if mutes.len() > 1 {
        return Err(ModelError::invalid(JOIN_SAME_MUTE));
    }
    if let (Some((start, end)), Some((seq, lane, take))) = (span, place) {
        let named: BTreeSet<EventId> = regions.iter().copied().collect();
        let looped_between = d
            .lane(seq, lane)?
            .take(take)
            .into_iter()
            .flat_map(|t| t.events.values())
            .any(|e| {
                !named.contains(&e.id)
                    && start <= e.tick
                    && e.tick < end
                    && matches!(&e.body, EventBody::MidiRegion { loop_count, .. }
                        if *loop_count != LoopCount::Count(1))
            });
        if looped_between {
            return Err(ModelError::invalid(UNLOOP_BETWEEN_TO_JOIN));
        }
    }
    let mut keyed = regions
        .into_iter()
        .map(|id| d.event(id).map(|(e, _)| (e.tick, id)))
        .collect::<Result<Vec<_>>>()?;
    keyed.sort();
    Ok(keyed.into_iter().map(|(_, id)| id).collect())
}

fn join_regions(d: &mut Document, regions: &[EventId], r: &mut Report) -> Result<()> {
    let regions = joined(d, regions)?;
    let Some(&first) = regions.first() else {
        return Err(ModelError::invalid(JOIN_NEEDS_TWO));
    };
    let loc = d.locate(first)?;
    // Each region's window and what it owns, read before anything changes.
    let mut parts = Vec::with_capacity(regions.len());
    {
        let take = d
            .lane(loc.seq, loc.lane)?
            .takes
            .iter()
            .find(|t| t.id == loc.take)
            .ok_or(ModelError::UnknownId(AnyId::Take(loc.take)))?;
        for id in &regions {
            let w = window(d.event(*id)?.0).ok_or_else(|| ModelError::invalid(JOIN_MIDI_ONLY))?;
            parts.push((*id, w, owned(take, *id)));
        }
    }
    let start = parts.iter().map(|p| p.1.0).min().unwrap_or(Tick::ZERO);
    let end = parts.iter().map(|p| p.1.1).max().unwrap_or(Tick::ZERO);
    let mut brought_back = 0usize;
    for (id, (from, to), members) in &parts {
        for m in members {
            let mut e = d.event(*m)?.0.clone();
            let before = e.clone();
            e.region = Some(first);
            if *from <= e.tick && e.tick < *to {
                // Audible: a note its region's end cut keeps the cut.
                if let EventBody::Note { duration, .. } = &mut e.body
                    && *to < end
                    && e.tick + *duration > *to
                {
                    *duration = *to - e.tick;
                }
            } else if start <= e.tick && e.tick < end && matches!(e.body, EventBody::Note { .. }) {
                brought_back += 1;
            }
            if e != before {
                d.replace_event(e)?;
            }
        }
        if *id != first {
            d.remove_event(*id)?;
            r.removed.push(AnyId::Event(*id));
        }
    }
    set_window(d, first, start, end)?;
    if brought_back > 0 {
        r.warnings.push(format!(
            "Join brought back {brought_back} hidden {}",
            if brought_back == 1 { "note" } else { "notes" }
        ));
    }
    Ok(())
}

/// Sets each MIDI region's loop count; refuses the list when any region
/// in it is audio, before anything changes.
fn set_loop(d: &mut Document, regions: &[EventId], loop_count: LoopCount) -> Result<()> {
    let regions = checked(d, regions)?;
    for id in &regions {
        if matches!(d.event(*id)?.0.body, EventBody::AudioRegion { .. }) {
            return Err(ModelError::invalid(LOOP_MIDI_ONLY));
        }
    }
    for id in regions {
        let mut e = d.event(id)?.0.clone();
        // The user's own loop: the region counts in full from now on.
        if let EventBody::MidiRegion {
            loop_count: l,
            fill_cap,
            ..
        } = &mut e.body
        {
            *l = loop_count;
            *fill_cap = None;
        }
        check_event_fields(d, &e.spec())?;
        d.replace_event(e)?;
    }
    Ok(())
}

/// `name` trimmed; `None` when it is blank.
fn trimmed(name: Option<&str>) -> Option<String> {
    name.map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_owned)
}

#[allow(clippy::too_many_arguments)]
fn insert_region(
    d: &mut Document,
    seq: SeqId,
    lane: LaneId,
    tick: Tick,
    length: Tick,
    name: Option<&str>,
    events: &[EventSpec],
    r: &mut Report,
) -> Result<()> {
    d.lane(seq, lane)?;
    // A name the region name rules refuse leaves the region unnamed.
    let name = trimmed(name).filter(|n| check_region_name(n).is_ok());
    let body = EventBody::MidiRegion {
        length,
        name,
        loop_count: LoopCount::Count(1),
        fill_cap: None,
        pattern: None,
    };
    if let Some(why) = region_refusal(d, seq, lane, &body) {
        return Err(ModelError::invalid(why));
    }
    let spec = EventSpec::new(tick, body);
    check_event(d, seq, &spec)?;
    let end = tick + length;
    for e in events {
        if !ownable(&e.body) {
            return Err(ModelError::invalid(
                "only MIDI and text events go in a MIDI region",
            ));
        }
        if !(tick <= e.tick && e.tick < end) {
            return Err(ModelError::invalid(format!(
                "an event at tick {} lies outside the region",
                e.tick.0
            )));
        }
        check_event(d, seq, e)?;
    }
    let region = d.counters_mut().alloc_event();
    d.insert_event(seq, lane, None, spec.with_id(region))?;
    r.created.push(AnyId::Event(region));
    for e in events {
        let id = d.counters_mut().alloc_event();
        let mut ev = e.clone().with_id(id);
        ev.region = Some(region);
        d.insert_event(seq, lane, None, ev)?;
        r.created.push(AnyId::Event(id));
        ensure_drum_row(d, id, r)?;
    }
    Ok(())
}

/// Renames a MIDI or audio region (the audio rename rules).
fn set_name(d: &mut Document, region: EventId, name: Option<&str>, r: &mut Report) -> Result<()> {
    let mut e = d.event(region)?.0.clone();
    match &mut e.body {
        EventBody::MidiRegion { name: n, .. } => *n = trimmed(name),
        EventBody::AudioRegion { .. } => {
            let cmd = AudioCmd::SetName {
                event: region,
                name: name.map(str::to_owned),
            };
            return super::audio::apply(d, &cmd, r);
        }
        _ => {
            return Err(ModelError::invalid(format!(
                "event {region} is not a region"
            )));
        }
    }
    check_event_fields(d, &e.spec())?;
    d.replace_event(e)?;
    Ok(())
}

/// Each region once, in order; refuses an empty list or an id that is no
/// region.
fn checked(d: &Document, regions: &[EventId]) -> Result<Vec<EventId>> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(regions.len());
    for id in regions {
        let body = &d.event(*id)?.0.body;
        if !matches!(
            body,
            EventBody::MidiRegion { .. } | EventBody::AudioRegion { .. }
        ) {
            return Err(ModelError::invalid(format!("event {id} is not a region")));
        }
        if seen.insert(*id) {
            out.push(*id);
        }
    }
    if out.is_empty() {
        return Err(ModelError::invalid("no regions"));
    }
    Ok(out)
}

/// Where region `id` lands: `None` stays on its own take, else the target
/// track's active take. A target that is the region's own track keeps
/// its take. Refuses a region on a track of the other kind.
fn target(
    d: &Document,
    id: EventId,
    to_lane: Option<(SeqId, LaneId)>,
) -> Result<(SeqId, LaneId, Option<TakeId>)> {
    let (e, loc) = d.event(id)?;
    let Some((seq, lane)) = to_lane.filter(|t| *t != (loc.seq, loc.lane)) else {
        return Ok((loc.seq, loc.lane, Some(loc.take)));
    };
    d.lane(seq, lane)?;
    if let Some(why) = region_refusal(d, seq, lane, &e.body) {
        return Err(ModelError::invalid(why));
    }
    Ok((seq, lane, None))
}

fn move_regions(
    d: &mut Document,
    regions: &[EventId],
    delta: Tick,
    to_lane: Option<(SeqId, LaneId)>,
    r: &mut Report,
) -> Result<()> {
    let regions = checked(d, regions)?;
    // Every target is checked against the document before anything moves.
    let targets = regions
        .iter()
        .map(|id| target(d, *id, to_lane))
        .collect::<Result<Vec<_>>>()?;
    for (id, (seq, lane, take)) in regions.iter().zip(targets) {
        // The region and its owned events, hidden ones included (R2: they
        // are carried, never re-homed).
        let ids = expand_regions(d, &[*id], false);
        if take.is_some() {
            edit_events(d, &ids, r, |e| {
                e.tick = e.tick + delta;
                Ok(())
            })?;
            continue;
        }
        for eid in ids {
            let (mut ev, _) = d.remove_event(eid)?;
            ev.tick = ev.tick + delta;
            uncap(&mut ev.body);
            check_event(d, seq, &ev.spec())?;
            d.insert_event(seq, lane, None, ev)?;
            r.moved.push(AnyId::Event(eid));
            ensure_drum_row(d, eid, r)?;
        }
    }
    Ok(())
}

/// Whether `id` is a MIDI or audio region.
fn is_region(d: &Document, id: EventId) -> Result<bool> {
    Ok(matches!(
        d.event(id)?.0.body,
        EventBody::MidiRegion { .. } | EventBody::AudioRegion { .. }
    ))
}

/// Region Copy of `ids`: the regions with their owned events, then the
/// other events (those no named region owns) as an event copy would copy
/// them. Refuses a list with no region.
fn copy_carried(
    d: &mut Document,
    ids: &[EventId],
    delta: Tick,
    to_lane: Option<(SeqId, LaneId)>,
    r: &mut Report,
) -> Result<()> {
    let mut regions = Vec::new();
    let mut others = Vec::new();
    for id in ids {
        if is_region(d, *id)? {
            regions.push(*id);
        } else {
            others.push(*id);
        }
    }
    if regions.is_empty() {
        return checked(d, ids).map(|_| ());
    }
    let named: BTreeSet<EventId> = regions.iter().copied().collect();
    let mut seen = BTreeSet::new();
    let mut others_out = Vec::new();
    for id in others {
        let owner = d.event(id)?.0.region;
        if !owner.is_some_and(|o| named.contains(&o)) && seen.insert(id) {
            others_out.push(id);
        }
    }
    // Read before the regions' copies land, so a copy never copies them.
    let mut same = Vec::new();
    let mut into: Vec<(SeqId, LaneId, EventSpec)> = Vec::new();
    for id in &others_out {
        let (e, loc) = d.event(*id)?;
        match to_lane.filter(|t| *t != (loc.seq, loc.lane)) {
            None => same.push(*id),
            Some((seq, lane)) => {
                let mut spec = e.spec();
                spec.tick = spec.tick + delta;
                uncap(&mut spec.body);
                into.push((seq, lane, spec));
            }
        }
    }
    copy_regions(d, &regions, delta, to_lane, r)?;
    if !same.is_empty() {
        let cmd = super::EventCmd::Duplicate {
            events: same,
            ticks: delta,
            semitones: 0,
        };
        super::event::apply(d, &cmd, r)?;
    }
    if let Some((seq, lane, _)) = into.first() {
        let (seq, lane) = (*seq, *lane);
        let cmd = super::EventCmd::Insert {
            seq,
            lane,
            events: into.into_iter().map(|(_, _, spec)| spec).collect(),
        };
        super::event::apply(d, &cmd, r)?;
    }
    Ok(())
}

fn copy_regions(
    d: &mut Document,
    regions: &[EventId],
    delta: Tick,
    to_lane: Option<(SeqId, LaneId)>,
    r: &mut Report,
) -> Result<()> {
    let regions = checked(d, regions)?;
    let targets = regions
        .iter()
        .map(|id| target(d, *id, to_lane))
        .collect::<Result<Vec<_>>>()?;
    for (id, (seq, lane, take)) in regions.iter().zip(targets) {
        let sources: Vec<Event> = expand_regions(d, &[*id], false)
            .into_iter()
            .map(|e| d.event(e).map(|(e, _)| e.clone()))
            .collect::<Result<_>>()?;
        // The region is among the sources, so the copies are owned by its
        // copy.
        let copies = {
            let counters = d.counters_mut();
            copy_events(&sources, || counters.alloc_event())
        };
        for mut c in copies {
            c.tick = c.tick + delta;
            uncap(&mut c.body);
            check_event(d, seq, &c.spec())?;
            let cid = c.id;
            d.insert_event(seq, lane, take, c)?;
            r.created.push(AnyId::Event(cid));
            ensure_drum_row(d, cid, r)?;
        }
    }
    Ok(())
}

/// Pattern `p` for a region that starts `by` later in it: what it plays
/// stays in place.
pub(crate) fn pattern_from(p: &Arc<StepPattern>, by: Tick) -> Arc<StepPattern> {
    let mut p = StepPattern::clone(p);
    p.phase = p.phase + by;
    Arc::new(p)
}

fn trim_region(d: &mut Document, region: EventId, start: Tick, length: Tick) -> Result<()> {
    let mut e = d.event(region)?.0.clone();
    let by = start - e.tick;
    let EventBody::MidiRegion {
        length: l, pattern, ..
    } = &mut e.body
    else {
        return Err(ModelError::invalid(format!(
            "event {region} is not a MIDI region"
        )));
    };
    *l = length;
    if let Some(p) = pattern {
        *p = pattern_from(p, by);
    }
    e.tick = start;
    uncap(&mut e.body);
    check_event_fields(d, &e.spec())?;
    d.replace_event(e)?;
    Ok(())
}

/// Refuses the list when any region in it is looped.
fn refuse_loops(d: &Document, regions: &[EventId]) -> Result<()> {
    for id in regions {
        if let EventBody::MidiRegion { loop_count, .. } = &d.event(*id)?.0.body
            && *loop_count != LoopCount::Count(1)
        {
            return Err(ModelError::invalid(UNLOOP_TO_SPLIT));
        }
    }
    Ok(())
}

/// Whether `at` lies strictly inside region `id` (MIDI or audio).
fn splits(d: &Document, id: EventId, at: Tick) -> Result<bool> {
    match window(d.event(id)?.0) {
        Some((start, end)) => Ok(start < at && at < end),
        None => splits_audio(d, id, at),
    }
}

fn split_regions(d: &mut Document, regions: &[EventId], at: Tick, r: &mut Report) -> Result<()> {
    let regions = checked(d, regions)?;
    refuse_loops(d, &regions)?;
    let mut any = false;
    for id in regions {
        if !splits(d, id, at)? {
            continue;
        }
        any = true;
        if window(d.event(id)?.0).is_some() {
            split_midi(d, id, at, r)?;
        } else {
            split_audio(d, id, at, r)?;
        }
    }
    if !any {
        return Err(ModelError::invalid(NOTHING_TO_SPLIT));
    }
    Ok(())
}

fn split_every(d: &mut Document, region: EventId, every: Tick, r: &mut Report) -> Result<()> {
    let regions = checked(d, &[region])?;
    refuse_loops(d, &regions)?;
    let nothing = || ModelError::invalid(NOTHING_TO_SPLIT);
    if every < Tick(1) {
        return Err(nothing());
    }
    // The cuts strictly inside the region, counted before anything
    // changes: more than the cap allows refuses.
    let start = d.event(region)?.0.tick;
    let mut cuts: Vec<Tick> = Vec::new();
    loop {
        let k = i64::try_from(cuts.len() + 1).unwrap_or(i64::MAX);
        let at = start + Tick(every.0.saturating_mul(k));
        if !splits(d, region, at)? {
            break;
        }
        if cuts.len() + 2 > SPLIT_EVERY_MAX_PIECES {
            return Err(ModelError::invalid(TOO_MANY_PIECES));
        }
        cuts.push(at);
    }
    if cuts.is_empty() {
        return Err(nothing());
    }
    if window(d.event(region)?.0).is_some() {
        split_midi_at(d, region, &cuts, r)?;
        return Ok(());
    }
    // Audio: cut the last piece again at each cut still inside it.
    let mut piece = region;
    for at in cuts {
        if !splits(d, piece, at)? {
            break;
        }
        piece = split_audio(d, piece, at, r)?;
    }
    Ok(())
}

/// Splits MIDI region `region` in two at `at` (strictly inside its
/// window) and returns the new right region (MIDI regions spec, "Split").
/// There is no loop check here: the command refuses looped regions, other
/// callers decide for themselves (ruling R6).
pub(crate) fn split_midi(
    d: &mut Document,
    region: EventId,
    at: Tick,
    r: &mut Report,
) -> Result<EventId> {
    split_midi_at(d, region, &[at], r)?
        .first()
        .copied()
        .ok_or_else(|| ModelError::invalid(NOTHING_TO_SPLIT))
}

/// Splits MIDI region `region` at each of `cuts` (ascending, strictly
/// inside its window); returns the new pieces left to right. The region
/// keeps the part before the first cut. An owned event goes to the piece
/// its raw tick falls in (events before the region stay with it, events
/// past its end go to the last piece), and an audible note (raw tick in
/// the window) crossing the next cut after its tick is shortened to end
/// there; a hidden note keeps its length. Each new piece keeps the
/// region's name, mute and overrides, with a loop count of 1, and a
/// pattern of its own that goes on where the piece starts.
pub(crate) fn split_midi_at(
    d: &mut Document,
    region: EventId,
    cuts: &[Tick],
    r: &mut Report,
) -> Result<Vec<EventId>> {
    let (src, loc) = d.event(region)?;
    let src = src.clone();
    let Some((start, end)) = window(&src) else {
        return Err(ModelError::invalid(format!(
            "event {region} is not a MIDI region"
        )));
    };
    let EventBody::MidiRegion {
        name,
        fill_cap,
        pattern,
        ..
    } = &src.body
    else {
        return Err(ModelError::invalid(format!(
            "event {region} is not a MIDI region"
        )));
    };
    // A capped region's pieces count as far as it did.
    let cap_at = fill_cap.map(|c| start + c);
    let inside = cuts.first().is_some_and(|c| start < *c)
        && cuts.last().is_some_and(|c| *c < end)
        && cuts.windows(2).all(|w| w.first() < w.last());
    if !inside {
        return Err(ModelError::invalid(NOTHING_TO_SPLIT));
    }
    let members = {
        let take = d
            .lane(loc.seq, loc.lane)?
            .takes
            .iter()
            .find(|t| t.id == loc.take)
            .ok_or(ModelError::UnknownId(AnyId::Take(loc.take)))?;
        owned(take, region)
    };
    // The left part.
    let mut left = src.clone();
    if let (Some(first), EventBody::MidiRegion { length, .. }) = (cuts.first(), &mut left.body) {
        *length = *first - start;
    }
    check_event_fields(d, &left.spec())?;
    d.replace_event(left)?;
    // The new pieces, left to right.
    let mut pieces = Vec::with_capacity(cuts.len());
    for (i, cut) in cuts.iter().enumerate() {
        let stop = cuts.get(i + 1).copied().unwrap_or(end);
        let id = d.counters_mut().alloc_event();
        let piece = Event {
            id,
            tick: *cut,
            dest: src.dest,
            group_channel: src.group_channel,
            mute: src.mute,
            region: None,
            body: EventBody::MidiRegion {
                length: stop - *cut,
                name: name.clone(),
                loop_count: LoopCount::Count(1),
                fill_cap: cap_at.map(|c| c - *cut),
                pattern: pattern.as_ref().map(|p| pattern_from(p, *cut - start)),
            },
        };
        check_event_fields(d, &piece.spec())?;
        d.insert_event(loc.seq, loc.lane, Some(loc.take), piece)?;
        r.created.push(AnyId::Event(id));
        pieces.push(id);
    }
    // The owned events.
    for id in members {
        let mut e = d.event(id)?.0.clone();
        let p = cuts.partition_point(|c| *c <= e.tick);
        let owner = match p.checked_sub(1) {
            Some(i) => pieces.get(i).copied(),
            None => Some(region),
        };
        let mut changed = owner != e.region;
        e.region = owner;
        // Only an audible note is cut: a hidden one keeps its length so
        // trimming open again shows it whole.
        let audible = start <= e.tick && e.tick < end;
        if let (Some(next), EventBody::Note { duration, .. }) = (cuts.get(p), &mut e.body)
            && audible
            && e.tick + *duration > *next
        {
            *duration = *next - e.tick;
            changed = true;
        }
        if changed {
            d.replace_event(e)?;
        }
    }
    Ok(pieces)
}
