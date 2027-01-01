//! Trimming region edges in the arrangement (slice midi-regions Task 10):
//! the edge zones of MIDI and audio region boxes, the pointer they show,
//! and what an edge drag sends. Pure: the document model opens the
//! gesture and sends what these compute.
//!
//! A MIDI region trims through `RegionEdit::Trim` (its events stay where
//! they are; those outside the new window are hidden, not deleted, and an
//! edge moved out again brings none back). An audio region trims through `AudioEdit::Trim` in media frames, with the
//! bounds and zero-crossing snap of the audio editor's trim
//! ([`trim_frames`]).

use core_model::tempo::TempoMap;
use core_model::time::Tick;
use vizdaw_ffi::blocks::{BlockKind, BlockRow};
use vizdaw_ffi::edit::{EditCommand, LaneRef, RegionEdit};
use vizdaw_ffi::events::{EventRow, MeterEntryRow};

use super::{Geometry, Point, TimeAxis};
use crate::audio_editor::AudioHandle;
use crate::audio_editor::geometry::trim_frames;
use crate::audio_editor::handles;
use crate::editor::Snap;

/// How far in from a region box's side its edge zone reaches, in points.
pub const EDGE_PX: f32 = 6.0;

/// The band along a row's top where a region's fade handles sit (its
/// inset, the corner square and the press slack): the edge zones start
/// below it, so the corners stay the fades'.
pub const CORNER_BAND: f32 = Geometry::BLOCK_INSET + 1. + handles::SIZE + handles::SLACK;

/// A region box's side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Edge {
    Left,
    Right,
}

/// The pointer's shape over the arrangement body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ArrangeCursor {
    #[default]
    Default,
    /// Over a region's edge zone, with the Arrow.
    Trim(Edge),
    /// Where the Split tool would cut (the tick, snapped).
    SplitAt(i64),
}

/// The edge zone of `block` (drawn in the row whose top is `row_top`,
/// `row_height` high) under `point`: within [`EDGE_PX`] of either side,
/// below the corner band ([`CORNER_BAND`]). Only MIDI and audio region
/// boxes have edges. In a box narrower than three zones each zone is a
/// third of it, so its middle still drags the box.
pub fn edge_at(
    block: &BlockRow,
    axis: &TimeAxis,
    row_top: f32,
    row_height: f32,
    point: Point,
) -> Option<Edge> {
    if !matches!(block.kind, BlockKind::MidiRegion | BlockKind::AudioRegion) {
        return None;
    }
    let bottom = row_top + row_height - Geometry::BLOCK_INSET;
    if !(point.y >= row_top + CORNER_BAND && point.y < bottom) {
        return None;
    }
    let x0 = axis.x(block.start);
    let width = (axis.x(block.end) - x0).max(Geometry::MIN_BLOCK_WIDTH);
    let x1 = x0 + width;
    if !(point.x >= x0 && point.x < x1) {
        return None;
    }
    let zone = EDGE_PX.min(width / 3.);
    let (left, right) = (point.x - x0, x1 - point.x);
    if left < zone && left <= right {
        Some(Edge::Left)
    } else if right < zone {
        Some(Edge::Right)
    } else {
        None
    }
}

/// An edge drag in progress: the region as it was pressed, which side,
/// and where the press was.
#[derive(Debug, Clone, PartialEq)]
pub struct EdgeDragState {
    /// The region's track.
    pub source: LaneRef,
    /// The region's row when the drag began.
    pub row: EventRow,
    /// MIDI or audio.
    pub kind: BlockKind,
    pub edge: Edge,
    /// The press in body points.
    pub from: Point,
    /// Ticks from the pointer to the edge, fixed when the drag began (see
    /// [`Self::anchored`]): the edge keeps its distance from the pointer.
    pub grab: i64,
    /// An audio region's media length in frames (its end without a media
    /// row); 0 for a MIDI region.
    pub media_frames: u64,
    /// The earliest tick the left edge may reach: the sequence's start
    /// (`−start_offset`, the pickup's), or the region's own start when it
    /// lies before that.
    pub earliest: i64,
    /// The serial of the gesture the drag opened.
    pub serial: Option<u64>,
}

impl EdgeDragState {
    /// The region's window `[start, end)` as pressed.
    pub fn start_window(&self) -> (i64, i64) {
        let start = self.row.tick;
        (start, start.saturating_add(self.row.duration.max(1)))
    }

    /// The drag with the press read on `axis`: the edge then keeps the
    /// distance it had from the press.
    pub fn anchored(self, axis: &TimeAxis) -> Self {
        let (start, end) = self.start_window();
        let edge = match self.edge {
            Edge::Left => start,
            Edge::Right => end,
        };
        EdgeDragState {
            grab: edge.saturating_sub(axis.tick_at(self.from.x)),
            ..self
        }
    }

    /// The window `[start, end)` with the pointer at `to_tick`: the moved
    /// edge, snapped when `snap` is on, never before [`Self::earliest`]
    /// nor closer than one tick to the other edge.
    pub fn window(&self, to_tick: i64, snap: &Snap, meter: &[MeterEntryRow]) -> (i64, i64) {
        let (start, end) = self.start_window();
        let moved = to_tick.saturating_add(self.grab);
        let at = if snap.enabled {
            snap.apply(moved, meter)
        } else {
            moved
        };
        match self.edge {
            Edge::Left => (at.max(self.earliest.min(start)).min(end - 1), end),
            Edge::Right => (start, at.max(start + 1)),
        }
    }

    /// The drag's full target with the pointer at `to_tick` (`None`: no
    /// change). A MIDI region sends `RegionEdit::Trim`; an audio region
    /// `AudioEdit::Trim` in frames at `rate` (its media's), its ticks
    /// turned to seconds through `tempo`, with no zero-crossing snap.
    pub fn command(
        &self,
        to_tick: i64,
        snap: &Snap,
        meter: &[MeterEntryRow],
        tempo: &TempoMap,
        rate: u32,
    ) -> Option<EditCommand> {
        self.command_snapped(to_tick, snap, meter, tempo, rate, &|f| f)
    }

    /// [`Self::command`], an audio region's new start or end moved by
    /// `zero` (media frames: the audio editor's zero-crossing snap).
    pub fn command_snapped(
        &self,
        to_tick: i64,
        snap: &Snap,
        meter: &[MeterEntryRow],
        tempo: &TempoMap,
        rate: u32,
        zero: &dyn Fn(u64) -> u64,
    ) -> Option<EditCommand> {
        let (start, end) = self.window(to_tick, snap, meter);
        if (start, end) == self.start_window() {
            return None;
        }
        if self.kind == BlockKind::MidiRegion {
            return Some(EditCommand::Region {
                edit: RegionEdit::Trim {
                    region: self.row.id,
                    start,
                    length: end - start,
                },
            });
        }
        if rate == 0 {
            return None;
        }
        let rate = f64::from(rate);
        let secs = |t: i64| tempo.tick_to_seconds(Tick(t));
        let was = secs(self.row.tick);
        let frames = |s: f64| {
            let f = (s * rate).round();
            if f.is_finite() {
                f.clamp(-1e15, 1e15) as i64
            } else {
                0
            }
        };
        // The audio editor's room before the region: up to the sequence
        // start.
        let room = (was * rate).floor().clamp(0., 1e15) as u64;
        let (handle, delta) = match self.edge {
            Edge::Left => (AudioHandle::Start, frames(secs(start) - was)),
            Edge::Right => {
                let len = i64::try_from(self.row.frames).unwrap_or(i64::MAX);
                (
                    AudioHandle::End,
                    frames(secs(end) - was).saturating_sub(len),
                )
            }
        };
        trim_frames(&self.row, handle, delta, self.media_frames, room, zero)
    }
}
