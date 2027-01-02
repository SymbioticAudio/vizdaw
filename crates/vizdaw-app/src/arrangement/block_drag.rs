//! Hit testing and block drags (Swift `ArrangementHitTest`, `BlockDrag`
//! and the drag part of `ArrangementView`): moving, ⌥-copying and merging
//! blocks. Pure: the document model sends what these compute.

use std::collections::HashSet;

use vizdaw_ffi::blocks::BlockRow;
use vizdaw_ffi::edit::{EditCommand, EventEdit, LaneRef, RegionEdit};
use vizdaw_ffi::events::{AutomationTargetRow, EventKindRow, EventRow, MeterEntryRow};

use super::lanes::DisplayRow;
use super::region_edges::Edge;
use super::{Geometry, Point, TimeAxis};
use crate::automation_lane::LaneHit;
use crate::editor::Snap;
use crate::region_handles::RegionHandleHit;

/// What a point of the arrangement body lands on.
#[derive(Debug, Clone, PartialEq)]
pub enum ArrangementHit {
    /// A region's handle: the canvas looks for one before [`hit_test`],
    /// which never returns it.
    Handle(Box<RegionHandleHit>),
    /// Block `index` of track `lane`'s blocks.
    Block { lane: u64, index: usize },
    /// The edge zone of block `index` (a MIDI or audio region) of track
    /// `lane`: only [`DocumentModel::arrange_hit`](crate::DocumentModel::arrange_hit)
    /// returns it, never [`hit_test`].
    Edge { lane: u64, index: usize, edge: Edge },
    /// No block: the track of the row (none below the last), and the tick.
    Empty { lane: Option<u64>, tick: i64 },
    /// Display row `row`, automation lane `slot` of track `lane`, and what
    /// the pointer touches on it.
    Lane {
        row: usize,
        lane: u64,
        slot: usize,
        hit: LaneHit,
    },
    /// The tempo lane under the ruler, and what the pointer touches on it.
    Tempo { hit: LaneHit },
}

impl ArrangementHit {
    /// The track under the hit.
    pub fn lane(&self) -> Option<u64> {
        match self {
            ArrangementHit::Handle(h) => Some(h.lane.lane),
            ArrangementHit::Block { lane, .. }
            | ArrangementHit::Edge { lane, .. }
            | ArrangementHit::Lane { lane, .. } => Some(*lane),
            ArrangementHit::Empty { lane, .. } => *lane,
            ArrangementHit::Tempo { .. } => None,
        }
    }

    /// The block under the hit, on its body or its edge: a click on an
    /// edge selects, erases and opens as one on the body does.
    pub fn block(&self) -> Option<(u64, usize)> {
        match *self {
            ArrangementHit::Block { lane, index } | ArrangementHit::Edge { lane, index, .. } => {
                Some((lane, index))
            }
            _ => None,
        }
    }
}

/// What `point` (body coordinates) lands on; among overlapping blocks the
/// last drawn wins. `rows` are the shown tracks in order, with their
/// blocks, and no automation lanes open.
pub fn hit_test<B: AsRef<[BlockRow]>>(
    geometry: &Geometry,
    axis: &TimeAxis,
    rows: &[(u64, B)],
    point: Point,
) -> ArrangementHit {
    let tick = axis.tick_at(point.x);
    match geometry.row_at(point.y, rows.len()) {
        Some(row) => {
            let (lane, blocks) = &rows[row];
            hit_track(geometry, axis, row, *lane, blocks.as_ref(), point)
        }
        None => ArrangementHit::Empty { lane: None, tick },
    }
}

/// What `point` lands on with the display rows `rows`: a track row's
/// blocks (from `blocks`), or what `lane_hit` finds on an automation lane
/// (given the row, the track, the slot and the target).
pub fn hit_test_rows<B: AsRef<[BlockRow]>>(
    geometry: &Geometry,
    axis: &TimeAxis,
    rows: &[DisplayRow],
    blocks: impl FnOnce(u64) -> B,
    lane_hit: impl FnOnce(usize, u64, usize, AutomationTargetRow) -> LaneHit,
    point: Point,
) -> ArrangementHit {
    let tick = axis.tick_at(point.x);
    let Some(row) = geometry.row_at(point.y, rows.len()) else {
        return ArrangementHit::Empty { lane: None, tick };
    };
    match rows[row] {
        DisplayRow::Track { lane } => {
            hit_track(geometry, axis, row, lane, blocks(lane).as_ref(), point)
        }
        DisplayRow::Automation { lane, slot, target } => ArrangementHit::Lane {
            row,
            lane,
            slot,
            hit: lane_hit(row, lane, slot, target),
        },
    }
}

/// What `point` lands on in track `lane`'s row `row`.
fn hit_track(
    geometry: &Geometry,
    axis: &TimeAxis,
    row: usize,
    lane: u64,
    blocks: &[BlockRow],
    point: Point,
) -> ArrangementHit {
    let found = blocks
        .iter()
        .enumerate()
        .rev()
        .find(|(_, b)| geometry.block_rect(b, row, axis).contains(point));
    match found {
        Some((index, _)) => ArrangementHit::Block { lane, index },
        None => ArrangementHit::Empty {
            lane: Some(lane),
            tick: axis.tick_at(point.x),
        },
    }
}

/// What a block drag carries, by the kinds of its events (slice
/// midi-regions Task 9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Carries {
    /// No region: loose events or references.
    #[default]
    Events,
    /// Only MIDI and audio regions.
    Regions,
    /// Regions and other events (a reference or loose events on the same
    /// track, as Select All carries them).
    Mixed,
}

impl Carries {
    /// What events of `kinds` carry.
    pub fn of(kinds: &[EventKindRow]) -> Carries {
        let region =
            |k: &EventKindRow| matches!(k, EventKindRow::MidiRegion | EventKindRow::AudioRegion);
        match (kinds.iter().any(region), kinds.iter().all(region)) {
            (false, _) => Carries::Events,
            (true, true) => Carries::Regions,
            (true, false) => Carries::Mixed,
        }
    }

    /// The drag goes through a region command: regions only, or a copy
    /// carrying a region (an insert of its row would leave its notes
    /// behind). A mixed move is one Event Move, which carries a region's
    /// events.
    pub fn region_command(self, copy: bool) -> bool {
        self == Carries::Regions || (copy && self == Carries::Mixed)
    }
}

/// Moving, copying and merging blocks (Swift `BlockDrag`).
pub struct BlockDrag;

impl BlockDrag {
    /// The dragged distance from `start_tick` (the press) to the pointer
    /// at `to_x`, snapped so the pressed block's start lands on the grid.
    pub fn delta(
        axis: &TimeAxis,
        start_tick: i64,
        to_x: f32,
        block_start: i64,
        snap: &Snap,
        meter: &[MeterEntryRow],
    ) -> i64 {
        let raw = axis.tick_at(to_x).saturating_sub(start_tick);
        if !snap.enabled {
            return raw;
        }
        snap.apply(block_start.saturating_add(raw), meter)
            .saturating_sub(block_start)
    }

    /// The events a drag carries: the pressed block's, plus those of every
    /// other fully selected block of the lane when the pressed one is
    /// selected.
    pub fn events(
        pressed: &BlockRow,
        lane_blocks: &[BlockRow],
        selected: &HashSet<u64>,
    ) -> Vec<u64> {
        let is_selected =
            |b: &BlockRow| !b.events.is_empty() && b.events.iter().all(|e| selected.contains(e));
        if !is_selected(pressed) {
            return pressed.events.clone();
        }
        lane_blocks
            .iter()
            .filter(|b| is_selected(b))
            .flat_map(|b| b.events.iter().copied())
            .collect()
    }

    /// The full target of a drag of `events` from lane `from` by `delta`
    /// into lane `to`. Through a region command
    /// ([`Carries::region_command`]): one Region Move or Copy, each region
    /// taking its own events, the others (a reference, loose events) copied
    /// as events in the same step. Else a move (merging into `to`; it
    /// carries a region's events too), or with `copy` shifted copies of
    /// the `rows` — a duplicate in their own lane, an insert into another.
    /// `None` when nothing would change.
    pub fn command(
        events: &[u64],
        rows: &[EventRow],
        from: LaneRef,
        to: LaneRef,
        delta: i64,
        copy: bool,
        carries: Carries,
    ) -> Option<EditCommand> {
        if delta == 0 && from == to {
            return None;
        }
        if carries.region_command(copy) {
            if events.is_empty() {
                return None;
            }
            let (regions, to_lane) = (events.to_vec(), (from != to).then_some(to));
            let edit = if copy {
                RegionEdit::Copy {
                    regions,
                    delta,
                    to_lane,
                }
            } else {
                RegionEdit::Move {
                    regions,
                    delta,
                    to_lane,
                }
            };
            return Some(EditCommand::Region { edit });
        }
        let edit = if copy && from == to {
            let present: HashSet<u64> = rows.iter().map(|r| r.id).collect();
            let copied: Vec<u64> = events
                .iter()
                .copied()
                .filter(|e| present.contains(e))
                .collect();
            if copied.is_empty() {
                return None;
            }
            EventEdit::Duplicate {
                events: copied,
                ticks: delta,
                semitones: 0,
            }
        } else if copy {
            let ids: HashSet<u64> = events.iter().copied().collect();
            let copies: Vec<EventRow> = rows
                .iter()
                .filter(|r| ids.contains(&r.id))
                .map(|r| EventRow {
                    tick: r.tick.saturating_add(delta),
                    ..r.clone()
                })
                .collect();
            if copies.is_empty() {
                return None;
            }
            EventEdit::Insert {
                seq: to.seq,
                lane: to.lane,
                events: copies,
            }
        } else {
            EventEdit::Move {
                events: events.to_vec(),
                delta,
                to_lane: (from != to).then_some(to),
            }
        };
        Some(EditCommand::Event { edit })
    }

    /// The drag's undo step: of regions (`region`) or of a block.
    pub fn label(copy: bool, region: bool) -> &'static str {
        match (copy, region) {
            (true, true) => "Copy Region",
            (false, true) => "Move Region",
            (true, false) => "Copy Block",
            (false, false) => "Move Block",
        }
    }
}

/// How the arrangement body is drawn now: rows and the time axis (which
/// auto-scroll moves during a drag).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ArrangementFrame {
    pub geometry: Geometry,
    pub axis: TimeAxis,
}

/// A block drag in progress (Swift `ArrangementView.Drag`): what was
/// pressed and what the drag carries, fixed when it began.
#[derive(Debug, Clone, PartialEq)]
pub struct BlockDragState {
    /// The pressed block's track.
    pub source: LaneRef,
    /// The pressed block's start (the tick that snaps).
    pub block_start: i64,
    pub events: Vec<u64>,
    /// The source track's rows, for a copy (empty for a move).
    pub rows: Vec<EventRow>,
    /// The kinds of the events the drag carries, read when it began: a
    /// move may take them off the source track on the way (slice s88 Task
    /// 14a).
    pub kinds: Vec<EventKindRow>,
    /// ⌥ was held when the drag began (pressing it later changes nothing).
    pub copy: bool,
    /// What the drag carries ([`Carries::of`] its kinds).
    pub carries: Carries,
    /// The tick under the press.
    pub start_tick: i64,
    /// The serial of the gesture the drag opened: it moves and ends only
    /// while that one is open.
    pub serial: Option<u64>,
}

impl BlockDragState {
    /// The track under `to`; the source track outside every row and on an
    /// automation lane's row (a block never drops onto a lane). `rows` are
    /// the display rows in order.
    pub fn target_lane(&self, frame: &ArrangementFrame, rows: &[DisplayRow], to: Point) -> LaneRef {
        match frame.geometry.row_at(to.y, rows.len()).map(|i| rows[i]) {
            Some(DisplayRow::Track { lane }) => LaneRef {
                seq: self.source.seq,
                lane,
            },
            Some(DisplayRow::Automation { .. }) | None => self.source,
        }
    }

    /// The tracks the drag edits with the pointer at `to` (source and
    /// target), as gesture lanes.
    pub fn touched(
        &self,
        frame: &ArrangementFrame,
        lanes: &[DisplayRow],
        to: Point,
    ) -> Vec<(u64, u64)> {
        let t = self.target_lane(frame, lanes, to);
        vec![(self.source.seq, self.source.lane), (t.seq, t.lane)]
    }

    /// The drag's full target with the pointer at `to`.
    pub fn target(
        &self,
        frame: &ArrangementFrame,
        lanes: &[DisplayRow],
        to: Point,
        snap: &Snap,
        meter: &[MeterEntryRow],
    ) -> Option<EditCommand> {
        let delta = BlockDrag::delta(
            &frame.axis,
            self.start_tick,
            to.x,
            self.block_start,
            snap,
            meter,
        );
        BlockDrag::command(
            &self.events,
            &self.rows,
            self.source,
            self.target_lane(frame, lanes, to),
            delta,
            self.copy,
            self.carries,
        )
    }
}
