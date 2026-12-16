//! Region commands (MIDI regions spec, "Gestures and commands"): a MIDI
//! region moves and copies with every event it owns, hidden ones
//! included. Audio regions are accepted and own nothing. Automation never
//! moves with a region.

use super::Report;
use super::event::{edit_events, ensure_drum_row};
use crate::document::Document;
use crate::error::{ModelError, Result};
use crate::event::{Event, EventBody};
use crate::ids::{AnyId, EventId, LaneId, SeqId, TakeId};
use crate::midi_region::{copy_events, expand_regions};
use crate::placement::region_refusal;
use crate::rules::check_event;
use crate::time::Tick;
use std::collections::BTreeSet;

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
    /// source's owned events.
    Copy {
        /// The regions (MIDI or audio).
        regions: Vec<EventId>,
        /// Time offset of the copies.
        delta: Tick,
        /// Destination track; `None` (or a region's own track) puts each
        /// copy in its source's take.
        to_lane: Option<(SeqId, LaneId)>,
    },
}

impl RegionCmd {
    /// Stable command name.
    pub fn name(&self) -> &'static str {
        match self {
            RegionCmd::Move { .. } => "Move Region",
            RegionCmd::Copy { .. } => "Copy Region",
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
        } => copy_regions(d, regions, *delta, *to_lane, r),
    }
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
            check_event(d, seq, &ev.spec())?;
            d.insert_event(seq, lane, None, ev)?;
            r.moved.push(AnyId::Event(eid));
            ensure_drum_row(d, eid, r)?;
        }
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
            check_event(d, seq, &c.spec())?;
            let cid = c.id;
            d.insert_event(seq, lane, take, c)?;
            r.created.push(AnyId::Event(cid));
            ensure_drum_row(d, cid, r)?;
        }
    }
    Ok(())
}
