//! Drum-lane commands. Rows are a view over the lane's notes grouped by
//! `(pitch, dest override)`; membership is derived, never stored.

use super::Report;
use super::event::{edit_events, insert_specs, note_name};
use crate::document::Document;
use crate::error::{ModelError, Result};
use crate::event::{EventBody, EventSpec, LoopCount};
use crate::ids::{AnyId, DestId, DrumRowId, EventId, LaneId, SeqId};
use crate::lane::{DrumLayout, DrumRow, Lane, Take};
use crate::midi_region::{Hearing, hear, rehome};
use crate::rules::{check_positive, check_ticks};
use crate::time::Tick;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;

/// The most hits one [`DrumCmd::Paint`] may carry (a drum grid stroke
/// stops growing there).
pub const MAX_PAINT_HITS: usize = 4096;

/// One hit a paint stroke adds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrumHit {
    /// Start.
    pub tick: Tick,
    /// 16-bit attack velocity (> 0).
    pub velocity: u16,
}

/// Drum-lane edits.
#[derive(Debug, Clone, PartialEq)]
pub enum DrumCmd {
    /// Make a lane a drum lane (rows are created for its existing notes) or
    /// a normal lane again.
    MarkDrumLane {
        /// Sequence.
        seq: SeqId,
        /// Lane.
        lane: LaneId,
        /// True to make it a drum lane.
        drum: bool,
    },
    /// Add a row; `(note, dest)` must be new in the lane.
    AddRow {
        /// Sequence.
        seq: SeqId,
        /// Lane.
        lane: LaneId,
        /// Row name.
        name: String,
        /// Note 0–127.
        note: u8,
        /// Destination override for the row's notes.
        dest: Option<DestId>,
    },
    /// Rename a row.
    RenameRow {
        /// Sequence.
        seq: SeqId,
        /// Lane.
        lane: LaneId,
        /// Row.
        row: DrumRowId,
        /// New name.
        name: String,
    },
    /// Give a row another note: its notes, in every take, move to it.
    /// `(note, dest)` must be new in the lane.
    SetRowNote {
        /// Sequence.
        seq: SeqId,
        /// Lane.
        lane: LaneId,
        /// Row.
        row: DrumRowId,
        /// New note 0–127.
        note: u8,
        /// The row's new name; `None` keeps it.
        name: Option<String>,
    },
    /// Show or hide the velocity strip of a row.
    SetRowShowVelocity {
        /// Sequence.
        seq: SeqId,
        /// Lane.
        lane: LaneId,
        /// Row.
        row: DrumRowId,
        /// Whether the grid shows the row's velocities.
        show: bool,
    },
    /// Move a row to display position `to` (clamped).
    ReorderRow {
        /// Sequence.
        seq: SeqId,
        /// Lane.
        lane: LaneId,
        /// Row.
        row: DrumRowId,
        /// New index.
        to: usize,
    },
    /// Remove a row and delete its notes from every take.
    RemoveRow {
        /// Sequence.
        seq: SeqId,
        /// Lane.
        lane: LaneId,
        /// Row.
        row: DrumRowId,
    },
    /// Move a row and its active-take notes to another lane of the same
    /// sequence, keeping their sound.
    MoveRowToLane {
        /// Sequence.
        seq: SeqId,
        /// Source lane.
        lane: LaneId,
        /// Row.
        row: DrumRowId,
        /// Target lane.
        to_lane: LaneId,
    },
    /// Move a row to a new lane of its own, placed after the source lane.
    SplitRowToLane {
        /// Sequence.
        seq: SeqId,
        /// Source lane.
        lane: LaneId,
        /// Row.
        row: DrumRowId,
    },
    /// Paint hits into a row (the drum grid's paint tool): a note of the
    /// row's pitch, carrying the row's destination, at each hit's tick in
    /// the active take, unless the row already has a note starting in
    /// `[tick, tick + window)` (a hit painted earlier in the list counts).
    Paint {
        /// Sequence.
        seq: SeqId,
        /// Lane.
        lane: LaneId,
        /// Row.
        row: DrumRowId,
        /// The hits, at most [`MAX_PAINT_HITS`].
        hits: Vec<DrumHit>,
        /// A cell: a hit is skipped when a note starts this close after it (> 0).
        window: Tick,
        /// Length of each new note (> 0).
        duration: Tick,
    },
}

impl DrumCmd {
    /// Stable command name.
    pub fn name(&self) -> &'static str {
        match self {
            DrumCmd::MarkDrumLane { .. } => "Mark as Drum Track",
            DrumCmd::AddRow { .. } => "Add Drum Row",
            DrumCmd::RenameRow { .. } => "Rename Drum Row",
            DrumCmd::SetRowNote { .. } => "Set Drum Row Note",
            DrumCmd::SetRowShowVelocity { .. } => "Show Drum Row Velocity",
            DrumCmd::ReorderRow { .. } => "Reorder Drum Row",
            DrumCmd::RemoveRow { .. } => "Remove Drum Row",
            DrumCmd::MoveRowToLane { .. } => "Move Drum Row to Track",
            DrumCmd::SplitRowToLane { .. } => "Split Drum Row to Track",
            DrumCmd::Paint { .. } => "Paint Drum Hits",
        }
    }
}

fn layout_mut(d: &mut Document, seq: SeqId, lane: LaneId) -> Result<&mut DrumLayout> {
    d.lane_mut(seq, lane)?
        .drum
        .as_mut()
        .ok_or_else(|| ModelError::invalid(format!("track {} is not a drum track", lane.0)))
}

fn find_row(d: &Document, seq: SeqId, lane: LaneId, row: DrumRowId) -> Result<DrumRow> {
    d.lane(seq, lane)?
        .drum
        .as_ref()
        .and_then(|l| l.rows.iter().find(|r| r.id == row))
        .cloned()
        .ok_or(ModelError::UnknownId(AnyId::DrumRow(row)))
}

/// Notes belonging to `row` in one lane; `active_only` limits to the
/// active take.
pub(crate) fn row_events(lane: &Lane, row: &DrumRow, active_only: bool) -> Vec<EventId> {
    lane.takes
        .iter()
        .filter(|t| !active_only || t.id == lane.active_take)
        .flat_map(|t| t.events.values())
        .filter(|e| matches!(e.body, EventBody::Note { pitch, .. } if row.matches(pitch, e.dest)))
        .map(|e| e.id)
        .collect()
}

/// Makes a lane a drum lane (if it is not one already), creating a row for
/// every `(pitch, dest)` among its active take's notes and its patterns'
/// rows. A pattern's row gives its name.
fn mark_drum(d: &mut Document, seq: SeqId, lane: LaneId, r: &mut Report) -> Result<()> {
    let l = d.lane(seq, lane)?;
    if l.drum.is_some() {
        return Ok(());
    }
    let mut rows: BTreeMap<(u8, Option<DestId>), String> = BTreeMap::new();
    let events = || l.active().into_iter().flat_map(|t| t.events.values());
    for row in events().filter_map(|e| e.pattern()).flat_map(|p| &p.rows) {
        let key = (row.note, row.dest);
        rows.entry(key).or_insert_with(|| row.name.clone());
    }
    for e in events() {
        if let EventBody::Note { pitch, .. } = e.body {
            let key = (pitch, e.dest);
            rows.entry(key).or_insert_with(|| note_name(pitch));
        }
    }
    let mut layout = DrumLayout::default();
    for ((note, dest), name) in rows {
        let id = d.counters_mut().alloc_drum_row();
        layout.rows.push_back(DrumRow {
            id,
            name,
            note,
            dest,
            show_velocity: false,
        });
        r.created.push(AnyId::DrumRow(id));
    }
    d.lane_mut(seq, lane)?.drum = Some(layout);
    Ok(())
}

/// Moves `row`'s active-take notes from `lane` to `to_lane`. With `mirror`
/// (Split Row to Own Track) they keep their region boundaries in matching
/// regions there ([`mirror_regions`]); without it (Move Row to Track) they
/// are re-homed on the target by the moving-notes rule as they were heard:
/// one its region hides stays behind, and one its region's end cuts keeps
/// the cut.
fn move_row(
    d: &mut Document,
    seq: SeqId,
    lane: LaneId,
    row: DrumRowId,
    to_lane: LaneId,
    mirror: bool,
    r: &mut Report,
) -> Result<()> {
    let mut moved = find_row(d, seq, lane, row)?;
    let src = d.lane(seq, lane)?.clone();
    let dst = d.lane(seq, to_lane)?.clone();
    if lane == to_lane {
        return Ok(());
    }
    // A normal target lane becomes a drum lane with rows for its own notes
    // first, so none of them drop out of the drum view.
    mark_drum(d, seq, to_lane, r)?;
    let mut ids = row_events(&src, &moved, true);
    if !mirror {
        let mut hearing = Hearing::new(d);
        ids.retain(|id| !hearing.of(*id).hidden);
        hear(d, &ids)?;
    }
    // Keep the sound: pin the source lane's destination when it differs.
    let pin = if moved.dest.is_none() && src.midi_dest != dst.midi_dest {
        src.midi_dest
    } else {
        None
    };
    if pin.is_some() {
        moved.dest = pin;
    }
    // The moved notes' owners: matching regions on the target (a split's
    // new track), else none, for the moving-notes rule to re-home.
    let owners = if mirror {
        mirror_regions(d, seq, &src, to_lane, &ids, r)?
    } else {
        BTreeMap::new()
    };
    for id in &ids {
        let (mut ev, _) = d.remove_event(*id)?;
        if pin.is_some() {
            ev.dest = pin;
        }
        ev.region = ev.region.and_then(|o| owners.get(&o).copied());
        d.insert_event(seq, to_lane, None, ev)?;
        r.moved.push(AnyId::Event(*id));
    }
    if !mirror {
        rehome(d, &ids, r)?;
    }
    let src_layout = layout_mut(d, seq, lane)?;
    src_layout.rows.retain(|x| x.id != row);
    let layout = layout_mut(d, seq, to_lane)?;
    if !layout
        .rows
        .iter()
        .any(|x| x.matches(moved.note, moved.dest))
    {
        layout.rows.push_back(moved);
    } else {
        r.warnings
            .push(format!("{row} merged into an existing row of {to_lane}"));
    }
    Ok(())
}

/// The first MIDI region on `take` starting after region `e` (as
/// `query::length::next_region_start` finds its start).
pub(crate) fn next_region(take: &Take, e: &crate::event::Event) -> Option<EventId> {
    take.events
        .range((
            Bound::Excluded((e.tick, EventId(u64::MAX))),
            Bound::Unbounded,
        ))
        .map(|(_, n)| n)
        .find(|n| matches!(n.body, EventBody::MidiRegion { .. }))
        .map(|n| n.id)
}

/// Drum Split Row to Own Track keeps region boundaries: for each MIDI
/// region of `src`'s active take that owns one of `ids`, a region with the
/// same tick, length, name, loop and mute on the active take of `to_lane`.
/// An "Until next region" loop's next region (the region it stops at) is
/// matched too, empty when it owns none of `ids`, so the loop stops where
/// it did. A pattern stays on its own track: its match is empty. Gives the
/// source region to its match.
fn mirror_regions(
    d: &mut Document,
    seq: SeqId,
    src: &Lane,
    to_lane: LaneId,
    ids: &[EventId],
    r: &mut Report,
) -> Result<BTreeMap<EventId, EventId>> {
    let Some(take) = src.active() else {
        return Ok(BTreeMap::new());
    };
    let by_id: BTreeMap<EventId, &crate::event::Event> =
        take.events.values().map(|e| (e.id, e)).collect();
    let region = |id: EventId| {
        by_id
            .get(&id)
            .copied()
            .filter(|e| matches!(e.body, EventBody::MidiRegion { .. }))
    };
    let mut wanted: BTreeSet<EventId> = BTreeSet::new();
    for id in ids {
        let owner = by_id.get(id).and_then(|e| e.region);
        if let Some(o) = owner.and_then(region) {
            wanted.insert(o.id);
            if matches!(
                o.body,
                EventBody::MidiRegion {
                    loop_count: LoopCount::Fill,
                    ..
                }
            ) && let Some(next) = next_region(take, o)
            {
                wanted.insert(next);
            }
        }
    }
    let mut out = BTreeMap::new();
    for o in wanted.into_iter().filter_map(region) {
        let new = d.counters_mut().alloc_event();
        let mut copy = EventSpec::new(o.tick, o.body.clone());
        if let EventBody::MidiRegion { pattern, .. } = &mut copy.body {
            *pattern = None;
        }
        copy.mute = o.mute;
        d.insert_event(seq, to_lane, None, copy.with_id(new))?;
        r.created.push(AnyId::Event(new));
        out.insert(o.id, new);
    }
    Ok(out)
}

pub(crate) fn apply(d: &mut Document, cmd: &DrumCmd, r: &mut Report) -> Result<()> {
    match cmd {
        DrumCmd::MarkDrumLane { seq, lane, drum } => {
            if *drum {
                mark_drum(d, *seq, *lane, r)?;
            } else {
                d.lane_mut(*seq, *lane)?.drum = None;
            }
        }
        DrumCmd::AddRow {
            seq,
            lane,
            name,
            note,
            dest,
        } => {
            if *note > 127 {
                return Err(ModelError::range("drum_row.note", note));
            }
            if let Some(id) = dest {
                if !d.instruments().contains_key(id) {
                    return Err(ModelError::UnknownId(AnyId::Dest(*id)));
                }
            }
            let layout = layout_mut(d, *seq, *lane)?;
            if layout.rows.iter().any(|x| x.matches(*note, *dest)) {
                return Err(ModelError::invalid(
                    "a row for that note and destination exists",
                ));
            }
            let id = d.counters_mut().alloc_drum_row();
            layout_mut(d, *seq, *lane)?.rows.push_back(DrumRow {
                id,
                name: name.clone(),
                note: *note,
                dest: *dest,
                show_velocity: false,
            });
            r.created.push(AnyId::DrumRow(id));
        }
        DrumCmd::RenameRow {
            seq,
            lane,
            row,
            name,
        } => {
            let layout = layout_mut(d, *seq, *lane)?;
            let x = layout
                .rows
                .iter_mut()
                .find(|x| x.id == *row)
                .ok_or(ModelError::UnknownId(AnyId::DrumRow(*row)))?;
            x.name = name.clone();
        }
        DrumCmd::SetRowNote {
            seq,
            lane,
            row,
            note,
            name,
        } => {
            if *note > 127 {
                return Err(ModelError::range("drum_row.note", note));
            }
            let old = find_row(d, *seq, *lane, *row)?;
            let ids = row_events(d.lane(*seq, *lane)?, &old, false);
            let layout = layout_mut(d, *seq, *lane)?;
            if layout
                .rows
                .iter()
                .any(|x| x.id != *row && x.matches(*note, old.dest))
            {
                return Err(ModelError::invalid(
                    "a row for that note and destination exists",
                ));
            }
            // The row first: the notes then find it, and make no other.
            if let Some(x) = layout.rows.iter_mut().find(|x| x.id == *row) {
                x.note = *note;
                if let Some(n) = name {
                    x.name = n.clone();
                }
            }
            edit_events(d, &ids, r, |e| {
                if let EventBody::Note { pitch, .. } = &mut e.body {
                    *pitch = *note;
                }
                Ok(())
            })?;
        }
        DrumCmd::SetRowShowVelocity {
            seq,
            lane,
            row,
            show,
        } => {
            let layout = layout_mut(d, *seq, *lane)?;
            let x = layout
                .rows
                .iter_mut()
                .find(|x| x.id == *row)
                .ok_or(ModelError::UnknownId(AnyId::DrumRow(*row)))?;
            x.show_velocity = *show;
        }
        DrumCmd::ReorderRow { seq, lane, row, to } => {
            let layout = layout_mut(d, *seq, *lane)?;
            let i = layout
                .rows
                .iter()
                .position(|x| x.id == *row)
                .ok_or(ModelError::UnknownId(AnyId::DrumRow(*row)))?;
            let x = layout.rows.remove(i);
            let at = (*to).min(layout.rows.len());
            layout.rows.insert(at, x);
        }
        DrumCmd::RemoveRow { seq, lane, row } => {
            let x = find_row(d, *seq, *lane, *row)?;
            let ids = row_events(d.lane(*seq, *lane)?, &x, false);
            for id in ids {
                d.remove_event(id)?;
                r.removed.push(AnyId::Event(id));
            }
            layout_mut(d, *seq, *lane)?.rows.retain(|y| y.id != *row);
            r.removed.push(AnyId::DrumRow(*row));
        }
        DrumCmd::MoveRowToLane {
            seq,
            lane,
            row,
            to_lane,
        } => move_row(d, *seq, *lane, *row, *to_lane, false, r)?,
        DrumCmd::SplitRowToLane { seq, lane, row } => {
            let x = find_row(d, *seq, *lane, *row)?;
            let src = d.lane(*seq, *lane)?.clone();
            let c = d.counters_mut();
            let (new_lane, take) = (c.alloc_lane(), c.alloc_take());
            let mut nl = Lane::new(new_lane, take, x.name.clone());
            nl.midi_dest = src.midi_dest;
            nl.drum = Some(DrumLayout::default());
            let s = d.seq_mut(*seq)?;
            let at = s.lane_index(*lane).map_or(s.lanes.len(), |i| i + 1);
            s.lanes.insert(at, nl);
            r.created.extend([AnyId::Lane(new_lane), AnyId::Take(take)]);
            // The new lane holds the source's notes, so it keeps the
            // source's owner flag (final review I1): Co-Producer's split
            // of the composer's row is not Co-Producer's track.
            r.copied.push((AnyId::Lane(*lane), AnyId::Lane(new_lane)));
            move_row(d, *seq, *lane, *row, new_lane, true, r)?;
        }
        DrumCmd::Paint {
            seq,
            lane,
            row,
            hits,
            window,
            duration,
        } => paint(d, *seq, *lane, *row, hits, *window, *duration, r)?,
    }
    Ok(())
}

/// [`DrumCmd::Paint`]: everything is checked before anything changes.
#[allow(clippy::too_many_arguments)]
fn paint(
    d: &mut Document,
    seq: SeqId,
    lane: LaneId,
    row: DrumRowId,
    hits: &[DrumHit],
    window: Tick,
    duration: Tick,
    r: &mut Report,
) -> Result<()> {
    if hits.len() > MAX_PAINT_HITS {
        return Err(ModelError::range("drum_paint.hits", hits.len()));
    }
    check_positive("drum_paint.window", window)?;
    check_ticks("drum_paint.window", window.0)?;
    check_positive("drum_paint.duration", duration)?;
    check_ticks("drum_paint.duration", duration.0)?;
    for h in hits {
        check_ticks("drum_paint.tick", h.tick.0)?;
        if h.velocity == 0 {
            return Err(ModelError::range("drum_paint.velocity", h.velocity));
        }
    }
    let x = find_row(d, seq, lane, row)?;
    let l = d.lane(seq, lane)?;
    let mut starts: BTreeSet<i64> = l
        .active()
        .map(|t| {
            t.events
                .values()
                .filter(
                    |e| matches!(e.body, EventBody::Note { pitch, .. } if x.matches(pitch, e.dest)),
                )
                .map(|e| e.tick.0)
                .collect()
        })
        .unwrap_or_default();
    for h in hits {
        let end = h.tick.0.saturating_add(window.0);
        if starts.range(h.tick.0..end).next().is_some() {
            continue;
        }
        let mut spec = EventSpec::new(h.tick, EventBody::note(x.note, h.velocity, duration));
        spec.dest = x.dest;
        insert_specs(d, seq, lane, &[spec], r)?;
        starts.insert(h.tick.0);
    }
    Ok(())
}
