//! The arrangement's maths, no GPUI (Swift: `TimeAxis`, `Scrolling`,
//! `Grid`, `MeterMath`, `ArrangementGeometry`, `ArrangementA11y`): tick and
//! point conversions, rows and block rectangles, the grid, scrolling and
//! the blocks' accessibility labels. Every conversion clamps instead of
//! trapping.

use std::ops::RangeInclusive;
use std::sync::Arc;

use crate::editor::Snap;
use crate::pattern_hits::LanePatterns;
use vizdaw_ffi::blocks::{BlockKind, BlockRow};
use vizdaw_ffi::events::{EventKindRow, EventRow, MeterEntryRow};
use vizdaw_ffi::selection::TickRange;

mod block_drag;
mod lanes;
mod loop_press;
mod region_edges;
mod tool_machine;

pub use block_drag::{
    ArrangementFrame, ArrangementHit, BlockDrag, BlockDragState, Carries, hit_test, hit_test_rows,
};
pub(crate) use lanes::ArrangeLanes;
pub use lanes::{
    DisplayRow, LANE_INSET, LaneDrag, LaneDragKind, LanePress, ModeOwner, PickerEntry, PickerGroup,
    TempoDrag, TempoDragKind, display_rows, tempo_range,
};
pub use loop_press::LoopPress;
pub use region_edges::{ArrangeCursor, CORNER_BAND, EDGE_PX, Edge, EdgeDragState, edge_at};
pub use tool_machine::{MachineEvent, Modifiers, Phase, ToolMachine};

/// Ticks per quarter note.
pub const PPQ: i64 = 15_360;

/// Above this many visible blocks, Automatic light drawing draws outlines
/// only.
pub const LIGHT_THRESHOLD: usize = 1_500;

/// Whether the arrangement draws light: On always, Off never, Automatic
/// above [`LIGHT_THRESHOLD`] visible blocks.
pub fn is_light(mode: crate::editor::LightMode, visible_blocks: usize) -> bool {
    use crate::editor::LightMode;
    match mode {
        LightMode::On => true,
        LightMode::Off => false,
        LightMode::Auto => visible_blocks > LIGHT_THRESHOLD,
    }
}

/// The ruler's height above the rows.
pub const RULER_HEIGHT: f32 = 22.;

/// How far a press must move before it drags (Swift `ToolMachine.deadZone`).
pub const DEAD_ZONE: f32 = 3.;

/// What one zoom button press multiplies or divides the zoom by.
pub const ZOOM_STEP: f64 = 1.5;

// MARK: Bars

/// One bar (Swift `MeterMath.Bar`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bar {
    pub number: i64,
    pub start: i64,
    pub length: i64,
    pub meter: MeterEntryRow,
}

const FOUR_FOUR: MeterEntryRow = MeterEntryRow {
    tick: 0,
    num: 4,
    den: 4,
    sharps: 0,
    minor: false,
};

pub fn beat_ticks(m: &MeterEntryRow) -> i64 {
    PPQ * 4 / i64::from(m.den.max(1))
}

pub fn bar_length(m: &MeterEntryRow) -> i64 {
    beat_ticks(m) * i64::from(m.num.max(1))
}

/// A meter map with the number of the bar each entry starts (an empty
/// map is 4/4), built once and asked for any number of bars.
#[derive(Debug, Clone, PartialEq)]
pub struct MeterBars(Vec<(MeterEntryRow, i64)>);

impl MeterBars {
    pub fn new(meter: &[MeterEntryRow]) -> Self {
        let entries: &[MeterEntryRow] = if meter.is_empty() {
            std::slice::from_ref(&FOUR_FOUR)
        } else {
            meter
        };
        let mut out: Vec<(MeterEntryRow, i64)> = Vec::with_capacity(entries.len());
        for e in entries {
            let bar = match out.last() {
                Some((prev, n)) => n + (e.tick - prev.tick) / bar_length(prev),
                None => 1,
            };
            out.push((*e, bar));
        }
        MeterBars(out)
    }

    /// The first entry (4/4 for an empty map).
    pub fn first(&self) -> MeterEntryRow {
        self.0[0].0
    }

    /// The bar containing `tick` (bar 1 starts at tick 0; pickup bars
    /// before it count down from 0).
    pub fn bar_at(&self, tick: i64) -> Bar {
        let (e, first) = self
            .0
            .iter()
            .rev()
            .find(|(e, _)| e.tick <= tick)
            .copied()
            .unwrap_or(self.0[0]);
        let length = bar_length(&e);
        let k = (tick - e.tick).div_euclid(length);
        Bar {
            number: first + k,
            start: e.tick + k * length,
            length,
            meter: e,
        }
    }

    /// The meter's entries, in time order.
    pub fn entries(&self) -> impl Iterator<Item = &MeterEntryRow> {
        self.0.iter().map(|(e, _)| e)
    }

    /// The bar with `number`.
    pub fn bar(&self, number: i64) -> Bar {
        let mut entries = self.0.iter().rev();
        let (e, first) = *entries.find(|(_, n)| *n <= number).unwrap_or(&self.0[0]);
        let length = bar_length(&e);
        Bar {
            number,
            start: e.tick + (number - first) * length,
            length,
            meter: e,
        }
    }
}

/// The bar containing `tick` (builds the table each call: for one-offs).
pub fn bar_at(tick: i64, meter: &[MeterEntryRow]) -> Bar {
    MeterBars::new(meter).bar_at(tick)
}

// MARK: TimeAxis

/// Tick ↔ x (Swift `TimeAxis`): `ticks_per_point` is the zoom, `origin`
/// the tick at x = 0 of the canvas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimeAxis {
    ticks_per_point: f64,
    origin: i64,
}

impl Default for TimeAxis {
    fn default() -> Self {
        TimeAxis::new(Self::DEFAULT_TICKS_PER_POINT, 0)
    }
}

impl TimeAxis {
    pub const DEFAULT_TICKS_PER_POINT: f64 = 384.;
    pub const MIN_TICKS_PER_POINT: f64 = 2.;
    /// One 4/4 bar per point.
    pub const MAX_TICKS_PER_POINT: f64 = 61_440.;
    /// The ticks the axis reaches (2^50, about two years at 120 BPM).
    pub const LIMIT: i64 = 1 << 50;

    pub fn new(ticks_per_point: f64, origin: i64) -> Self {
        TimeAxis {
            ticks_per_point: Self::clamp_zoom(ticks_per_point),
            origin: origin.clamp(-Self::LIMIT, Self::LIMIT),
        }
    }

    pub fn ticks_per_point(&self) -> f64 {
        self.ticks_per_point
    }

    pub fn origin(&self) -> i64 {
        self.origin
    }

    fn clamp_zoom(v: f64) -> f64 {
        if v.is_nan() {
            return Self::MIN_TICKS_PER_POINT;
        }
        v.clamp(Self::MIN_TICKS_PER_POINT, Self::MAX_TICKS_PER_POINT)
    }

    fn clamp_origin(v: f64) -> i64 {
        if v.is_nan() {
            return 0;
        }
        let limit = Self::LIMIT as f64;
        v.clamp(-limit, limit).round() as i64
    }

    /// A tick from a double: NaN is 0; values beyond the limit clamp.
    pub fn clamp_tick(d: f64) -> i64 {
        if d.is_nan() {
            return 0;
        }
        let limit = Self::LIMIT as f64;
        if d >= limit {
            return Self::LIMIT;
        }
        if d <= -limit {
            return -Self::LIMIT;
        }
        d.floor() as i64
    }

    pub fn x(&self, tick: i64) -> f32 {
        let t = tick.clamp(-Self::LIMIT, Self::LIMIT);
        ((t - self.origin) as f64 / self.ticks_per_point) as f32
    }

    /// The tick at `x` (floored).
    pub fn tick_at(&self, x: f32) -> i64 {
        Self::clamp_tick(self.origin as f64 + f64::from(x) * self.ticks_per_point)
    }

    pub fn width_of_ticks(&self, ticks: i64) -> f32 {
        (ticks.clamp(-Self::LIMIT, Self::LIMIT) as f64 / self.ticks_per_point) as f32
    }

    pub fn visible_range(&self, width: f32) -> RangeInclusive<i64> {
        let w = if width.is_nan() { 0. } else { width.max(0.) };
        self.tick_at(0.)..=self.tick_at(w)
    }

    /// Zoomed in by `factor` (> 1 zooms in) keeping the tick under `x`;
    /// never left of tick 0.
    pub fn zoom_about(&self, factor: f64, x: f32) -> TimeAxis {
        if !factor.is_finite() || factor <= 0. {
            return *self;
        }
        let x = f64::from(x);
        let anchor = self.origin as f64 + x * self.ticks_per_point;
        let tpp = Self::clamp_zoom(self.ticks_per_point / factor);
        TimeAxis {
            ticks_per_point: tpp,
            origin: Self::clamp_origin((anchor - x * tpp).max(0.)),
        }
    }

    /// The zoom set to `ticks_per_point` (clamped), the origin kept (the
    /// zoom buttons).
    pub fn with_zoom(&self, ticks_per_point: f64) -> TimeAxis {
        TimeAxis::new(ticks_per_point, self.origin)
    }

    /// Scrolled by the user: never left of tick 0, or of where a count-in
    /// left it. Following the playhead ([`scrolled_to`](Self::scrolled_to))
    /// may go there.
    pub fn scrolled_by(&self, points: f32) -> TimeAxis {
        let to = self.origin as f64 + f64::from(points) * self.ticks_per_point;
        if to.is_nan() {
            return TimeAxis::new(self.ticks_per_point, 0);
        }
        let origin = if points >= 0. {
            to
        } else {
            to.max(self.origin.min(0) as f64)
        };
        TimeAxis {
            ticks_per_point: self.ticks_per_point,
            origin: Self::clamp_origin(origin),
        }
    }

    pub fn scrolled_to(&self, tick: f64) -> TimeAxis {
        TimeAxis {
            ticks_per_point: self.ticks_per_point,
            origin: Self::clamp_origin(tick),
        }
    }
}

// MARK: Geometry

/// A point in canvas points (y = 0 is the top of the first row).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

/// A rectangle in canvas points (y = 0 is the top of the first row).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub fn max_x(&self) -> f32 {
        self.x + self.width
    }

    pub fn max_y(&self) -> f32 {
        self.y + self.height
    }

    /// `p` is inside: the left and top edges count, the right and bottom
    /// do not (as `CGRect.contains`).
    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.x && p.x < self.max_x() && p.y >= self.y && p.y < self.max_y()
    }

    pub fn intersects(&self, o: &Rect) -> bool {
        self.x < o.max_x() && o.x < self.max_x() && self.y < o.max_y() && o.y < self.max_y()
    }

    /// Grown by `by` points a side (`CGRect.insetBy(-by, -by)`).
    pub fn outset(&self, by: f32) -> Rect {
        Rect {
            x: self.x - by,
            y: self.y - by,
            width: self.width + 2. * by,
            height: self.height + 2. * by,
        }
    }

    /// The part inside `o`, if any.
    pub fn intersection(&self, o: &Rect) -> Option<Rect> {
        let x = self.x.max(o.x);
        let y = self.y.max(o.y);
        let w = self.max_x().min(o.max_x()) - x;
        let h = self.max_y().min(o.max_y()) - y;
        (w > 0. && h > 0.).then_some(Rect {
            x,
            y,
            width: w,
            height: h,
        })
    }
}

/// The display rows with a height of their own, and those heights, in row
/// order; every other row is `Geometry::lane_height` high. Cheap to clone.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RowHeights(Option<Arc<[(usize, f32)]>>);

impl RowHeights {
    /// `rows` in ascending order.
    pub fn new(rows: impl IntoIterator<Item = (usize, f32)>) -> Self {
        let rows: Arc<[(usize, f32)]> = rows.into_iter().collect();
        RowHeights((!rows.is_empty()).then_some(rows))
    }

    fn rows(&self) -> &[(usize, f32)] {
        self.0.as_deref().unwrap_or_default()
    }
}

/// Rows and block rectangles (Swift `ArrangementGeometry`), in body
/// coordinates: y = 0 is the ruler's bottom. The rows start under the
/// `top_band` (the tempo lane when it shows, else 0), which does not
/// scroll.
#[derive(Debug, Clone, PartialEq)]
pub struct Geometry {
    /// A row's height, unless `tall` has its own.
    pub lane_height: f32,
    pub tall: RowHeights,
    pub vertical_offset: f32,
    /// The band above the rows: the tempo lane's height when it shows,
    /// else 0.
    pub top_band: f32,
}

impl Default for Geometry {
    fn default() -> Self {
        Geometry {
            lane_height: 48.,
            tall: RowHeights::default(),
            vertical_offset: 0.,
            top_band: 0.,
        }
    }
}

impl Geometry {
    pub const BLOCK_INSET: f32 = 2.;
    pub const MIN_BLOCK_WIDTH: f32 = 4.;

    pub fn row_height(&self, i: usize) -> f32 {
        let tall = self.tall.rows();
        match tall.binary_search_by_key(&i, |(row, _)| *row) {
            Ok(at) => tall[at].1,
            Err(_) => self.lane_height,
        }
    }

    /// The height of the first `n` rows.
    fn height_of(&self, n: usize) -> f32 {
        let more: f32 = self
            .tall
            .rows()
            .iter()
            .take_while(|(row, _)| *row < n)
            .map(|(_, h)| h - self.lane_height)
            .sum();
        n as f32 * self.lane_height + more
    }

    pub fn row_top(&self, i: usize) -> f32 {
        self.top_band + self.height_of(i) - self.vertical_offset
    }

    /// The row at body `y`; none in the top band or outside the rows.
    pub fn row_at(&self, y: f32, count: usize) -> Option<usize> {
        if self.lane_height <= 0. || y < self.top_band {
            return None;
        }
        self.row_at_content(y - self.top_band + self.vertical_offset)
            .filter(|i| *i < count)
    }

    /// The row at `y` from the first row's top, however many there are.
    fn row_at_content(&self, y: f32) -> Option<usize> {
        if y.is_nan() || y < 0. {
            return None;
        }
        // `top` is the top of row `from`; the rows from there to the next
        // tall one are all alike.
        let (mut from, mut top) = (0, 0.);
        for &(row, height) in self.tall.rows() {
            let tall_top = top + (row - from) as f32 * self.lane_height;
            if y < tall_top {
                break;
            }
            if y < tall_top + height {
                return Some(row);
            }
            (from, top) = (row + 1, tall_top + height);
        }
        Some(from + ((y - top) / self.lane_height).floor() as usize)
    }

    /// The rows of `count` in view, partly or wholly, in `visible` points
    /// under the top band.
    pub fn rows_in_view(&self, visible: f32, count: usize) -> std::ops::Range<usize> {
        let first = self
            .row_at_content(self.vertical_offset.max(0.))
            .unwrap_or(0);
        let end = self.vertical_offset + visible;
        let mut last = first;
        while last < count && self.height_of(last) < end {
            last += 1;
        }
        first.min(count)..last.min(count)
    }

    pub fn block_rect(&self, b: &BlockRow, row: usize, axis: &TimeAxis) -> Rect {
        let x0 = axis.x(b.start);
        let x1 = axis.x(b.end);
        Rect {
            x: x0,
            y: self.row_top(row) + Self::BLOCK_INSET,
            width: (x1 - x0).max(Self::MIN_BLOCK_WIDTH),
            height: self.row_height(row) - 2. * Self::BLOCK_INSET,
        }
    }

    /// Audio region `r` of row `row` (Swift `regionRect`): inside its
    /// block.
    pub fn region_rect(&self, r: &EventRow, row: usize, axis: &TimeAxis) -> Rect {
        let x0 = axis.x(r.tick);
        let end = r.tick.saturating_add(r.duration.max(0));
        let inset = Self::BLOCK_INSET + 1.;
        Rect {
            x: x0,
            y: self.row_top(row) + inset,
            width: (axis.x(end) - x0).max(Self::MIN_BLOCK_WIDTH),
            height: (self.row_height(row) - 2. * inset).max(1.),
        }
    }

    /// The top band, the tracks and one spare row (the headers' "Add
    /// Track" row).
    pub fn content_height(&self, rows: usize) -> f32 {
        self.top_band + self.height_of(rows) + self.lane_height
    }

    /// `y` as a vertical offset that keeps the content in view, for a
    /// body `visible` high.
    pub fn clamp_vertical(&self, y: f32, rows: usize, visible: f32) -> f32 {
        if y.is_nan() {
            return 0.;
        }
        let max = (self.content_height(rows) - visible).max(0.);
        y.clamp(0., max)
    }
}

/// The notes a MIDI region's box draws (slice midi-regions Task 9): the
/// notes its region owns whose tick is in its window `[start, end)`, the
/// audible ones; hidden (trimmed) notes are left out. None for a block
/// that is no MIDI region. `events` are the track's rows in time order.
pub fn region_notes_in(b: &BlockRow, events: &[EventRow]) -> Vec<EventRow> {
    owned_notes(b, events).cloned().collect()
}

/// [`region_notes_in`] by reference: what a frame draws, uncopied.
fn owned_notes<'a>(b: &BlockRow, events: &'a [EventRow]) -> impl Iterator<Item = &'a EventRow> {
    let region = b.region.filter(|_| b.kind == BlockKind::MidiRegion);
    let from = events.partition_point(|e| e.tick < b.start);
    let end = b.end;
    events[from..]
        .iter()
        .take_while(move |e| region.is_some() && e.tick < end)
        .filter(move |e| {
            e.kind == EventKindRow::Note && region.is_some_and(|r| e.region == Some(r))
        })
}

/// The mini notes of a block (Swift `ArrangementView.sketch`): one
/// 2-point bar per note, from the lowest pitch 5 points above the bottom
/// to the highest 5 below the top. An events block draws the loose notes
/// between its start and end, a MIDI region's box its
/// [`region_notes_in`]; other blocks none. `events` are the track's rows
/// in time order.
pub fn sketch(b: &BlockRow, r: &Rect, events: &[EventRow], axis: &TimeAxis) -> Vec<Rect> {
    let notes: Vec<&EventRow> = match b.kind {
        BlockKind::Events => {
            let from = events.partition_point(|e| e.tick < b.start);
            events[from..]
                .iter()
                .take_while(|e| e.tick <= b.end)
                .filter(|e| e.kind == EventKindRow::Note && e.region.is_none())
                .collect()
        }
        BlockKind::MidiRegion => owned_notes(b, events).collect(),
        BlockKind::Reference | BlockKind::AudioRegion => return vec![],
    };
    let (Some(lo), Some(hi)) = (
        notes.iter().map(|n| n.pitch).min(),
        notes.iter().map(|n| n.pitch).max(),
    ) else {
        return vec![];
    };
    let span = f32::from(hi.saturating_sub(lo).max(1));
    notes
        .iter()
        .filter_map(|n| {
            let y = r.max_y() - 5. - f32::from(n.pitch - lo) / span * (r.height - 10.);
            Rect {
                x: axis.x(n.tick),
                y: y - 1.,
                width: axis.width_of_ticks(n.duration).max(1.),
                height: 2.,
            }
            .intersection(r)
        })
        .collect()
}

/// Hits a point above which [`pattern_sketch`] draws coarser.
const DENSE: f32 = 2.;

/// The mini notes of a pattern's box, placed as [`sketch`] places notes:
/// what `patterns` says region `b` plays within the ticks `[from, to)` of
/// its first pass. Muted rows are left out, unless the region is muted: its
/// box says so. A note is two points high, so near hits on one such line are
/// one shape. A pattern of more than [`DENSE`] hits a point counts hits
/// further apart as near, so a point across draws about two shapes at most.
pub fn pattern_sketch(
    b: &BlockRow,
    r: &Rect,
    patterns: &LanePatterns,
    axis: &TimeAxis,
    seen: (i64, i64),
) -> Vec<Rect> {
    const LINE: f32 = 2.;
    let Some(p) = b.region.and_then(|id| patterns.region(id)) else {
        return vec![];
    };
    // Heights and nearness are the whole pattern's, never of the hits in
    // view: scrolling changes no shape, and a row's mute moves none.
    let Some((lo, hi)) = patterns.pitches(p) else {
        return vec![];
    };
    let range = f32::from(hi.saturating_sub(lo));
    let tall = (r.height - 10.).max(0.);
    let up = |pitch: u8| f32::from(pitch.saturating_sub(lo)) / range.max(1.) * tall;
    let line = |pitch: u8| (up(pitch) / LINE) as u8;
    // Where pitches share a line, a shape lies at the line's height.
    let shared = range * LINE > tall;
    let height = |pitch: u8| {
        if shared {
            f32::from(line(pitch)) * LINE
        } else {
            up(pitch)
        }
    };
    let width = axis.width_of_ticks(p.end.saturating_sub(p.start)).max(1.);
    let near = if patterns.hits(p).len() as f32 / width > DENSE {
        (range.min(tall / LINE) + 1.) / 2.
    } else {
        0.
    };
    patterns
        .spans_by(p, seen, axis, near.into(), line, |h| p.muted || !h.muted)
        .iter()
        .filter_map(|n| {
            let y = r.max_y() - 5. - height(n.pitch);
            Rect {
                x: axis.x(n.start),
                y: y - 1.,
                width: axis.width_of_ticks(n.end - n.start).max(1.),
                height: LINE,
            }
            .intersection(r)
        })
        .collect()
}

/// The width of [`pattern_mark`] and the gap after it.
pub const PATTERN_MARK_WIDTH: f32 = 17.;

/// The mark before a pattern's name in its box: two rows of steps, every
/// other one on. A shape, so it reads in any colour.
pub fn pattern_mark(r: &Rect) -> Vec<Rect> {
    const STEP: f32 = 2.5;
    const PITCH: f32 = 3.5;
    [(0., 0.), (1., 1.), (2., 0.), (3., 1.)]
        .into_iter()
        .map(|(column, row)| Rect {
            x: r.x + 4. + column * PITCH,
            y: r.y + 7. + row * PITCH,
            width: STEP,
            height: STEP,
        })
        .collect()
}

// MARK: Grid

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridKind {
    /// A bar line with its bar number.
    Bar(i64),
    Beat,
}

/// One line of the grid and the ruler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridLine {
    pub tick: i64,
    pub kind: GridKind,
}

/// The least spacing of drawn lines, in points.
const MIN_SPACING: f64 = 6.;
const MAX_LINES: usize = 4_000;

/// The lines across `width` points of `axis`.
pub fn grid_lines(axis: &TimeAxis, width: f32, meter: &[MeterEntryRow]) -> Vec<GridLine> {
    let r = axis.visible_range(width);
    grid_lines_between(meter, *r.start(), *r.end(), axis.ticks_per_point())
}

/// As [`grid_lines_between`], over a table already built.
pub fn grid_lines_in(bars: &MeterBars, from: i64, to: i64, ticks_per_point: f64) -> Vec<GridLine> {
    let mut out = Vec::new();
    let mut bar = bars.bar_at(from);
    let mut visits = 0;
    while bar.start <= to && out.len() < MAX_LINES && visits < 200_000 {
        visits += 1;
        let bar_points = bar.length as f64 / ticks_per_point;
        let mut every: i64 = 1;
        while (every as f64) * bar_points < MIN_SPACING && every < (1 << 20) {
            every *= 2;
        }
        if (bar.number - 1).div_euclid(every) * every == bar.number - 1 {
            out.push(GridLine {
                tick: bar.start,
                kind: GridKind::Bar(bar.number),
            });
        }
        let beat = beat_ticks(&bar.meter);
        if beat as f64 / ticks_per_point >= MIN_SPACING {
            let mut t = bar.start + beat;
            while t < bar.start + bar.length && out.len() < MAX_LINES {
                if t >= from && t <= to {
                    out.push(GridLine {
                        tick: t,
                        kind: GridKind::Beat,
                    });
                }
                t += beat;
            }
        }
        bar = bars.bar_at(bar.start + bar.length);
    }
    out
}

/// Lines from the bar containing `from` up to `to` (Swift `Grid.lines`).
/// Beat lines only when beats are at least 6 points apart; bar lines
/// thinned to every 2^n-th bar (counted from bar 1) when bars are closer;
/// at most 4000 lines.
pub fn grid_lines_between(
    meter: &[MeterEntryRow],
    from: i64,
    to: i64,
    ticks_per_point: f64,
) -> Vec<GridLine> {
    grid_lines_in(&MeterBars::new(meter), from, to, ticks_per_point)
}

/// Label every n-th bar so labels are at least 28 points apart (n a power
/// of two).
pub fn label_every(bar_ticks: i64, ticks_per_point: f64) -> i64 {
    let mut every: i64 = 1;
    while (every as f64) * (bar_ticks as f64) / ticks_per_point < 28. && every < (1 << 20) {
        every *= 2;
    }
    every
}

// MARK: Scrolling

/// Scrolling while a drag passes an edge.
pub struct AutoScroll;

impl AutoScroll {
    /// Distance from an edge where scrolling starts.
    pub const EDGE: f32 = 24.;
    /// Points per second for each point of overshoot.
    pub const RATE: f32 = 20.;
    pub const MAX_SPEED: f32 = 1_200.;

    /// Horizontal speed in points per second (negative: towards earlier
    /// time) for a pointer at `x` in a view `width` wide.
    pub fn speed(x: f32, width: f32) -> f32 {
        if x < Self::EDGE {
            return -(Self::MAX_SPEED.min((Self::EDGE - x) * Self::RATE));
        }
        if x > width - Self::EDGE {
            return Self::MAX_SPEED.min((x - (width - Self::EDGE)) * Self::RATE);
        }
        0.
    }
}

/// Following playback in page mode.
pub struct PageFollow;

impl PageFollow {
    pub const MARGIN: f32 = 16.;

    /// The new origin tick when the playhead at `tick` is outside the
    /// visible width, else `None`.
    pub fn origin(tick: f64, axis: &TimeAxis, width: f32) -> Option<f64> {
        let x = (tick - axis.origin() as f64) / axis.ticks_per_point();
        (x < 0. || x > f64::from(width))
            .then(|| tick - f64::from(Self::MARGIN) * axis.ticks_per_point())
    }
}

/// A ruler drag's time range.
pub struct RulerSelection;

impl RulerSelection {
    /// The range between the press (`anchor`, a tick, so it survives
    /// auto-scroll) and the pointer at `x`, both ends snapped by `snap`
    /// over `meter`; `None` when empty (Swift `RulerSelection.range`).
    pub fn range(
        anchor: i64,
        x: f32,
        axis: &TimeAxis,
        snap: &Snap,
        meter: &[MeterEntryRow],
    ) -> Option<TickRange> {
        let other = axis.tick_at(x);
        let a = snap.apply(anchor.min(other), meter);
        let b = snap.apply(anchor.max(other), meter);
        (b > a).then_some(TickRange { start: a, end: b })
    }
}

/// What a press on the loop brace grabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopGrab {
    Start,
    End,
    Whole,
    New,
}

/// The loop band at the bottom of the ruler: what it shows, what a press
/// grabs and the range a drag makes.
pub struct LoopBrace;

impl LoopBrace {
    /// The ruler's loop band: y from here to `RULER_HEIGHT`.
    pub const BAND_TOP: f32 = 14.;
    /// How near an end, in points, grabs it.
    pub const EDGE: f32 = 4.;

    /// What the brace shows: the set range (true), else the default while
    /// looping (false), else nothing.
    pub fn shown(
        set: Option<TickRange>,
        default: Option<TickRange>,
        looping: bool,
    ) -> Option<(TickRange, bool)> {
        match set {
            Some(r) => Some((r, true)),
            None => default.filter(|_| looping).map(|r| (r, false)),
        }
    }

    /// What a press at `x` grabs of `shown`.
    pub fn grab(shown: Option<TickRange>, x: f32, axis: &TimeAxis) -> LoopGrab {
        let Some(r) = shown else {
            return LoopGrab::New;
        };
        let (from, to) = (axis.x(r.start), axis.x(r.end));
        let (near_from, near_to) = ((x - from).abs(), (x - to).abs());
        match (near_from <= Self::EDGE, near_to <= Self::EDGE) {
            (true, true) if near_from < near_to => LoopGrab::Start,
            (_, true) => LoopGrab::End,
            (true, false) => LoopGrab::Start,
            _ if x > from && x < to => LoopGrab::Whole,
            _ => LoopGrab::New,
        }
    }

    /// The range a drag of `grab` from tick `anchor` to `x` makes; `None`
    /// while empty.
    pub fn dragged(
        grab: LoopGrab,
        shown: Option<TickRange>,
        anchor: i64,
        x: f32,
        axis: &TimeAxis,
        snap: &Snap,
        meter: &[MeterEntryRow],
    ) -> Option<TickRange> {
        let at = || snap.apply(axis.tick_at(x), meter);
        match (grab, shown) {
            (LoopGrab::Start, Some(r)) => {
                let start = at();
                (start < r.end).then_some(TickRange { start, end: r.end })
            }
            (LoopGrab::End, Some(r)) => {
                let end = at();
                (end > r.start).then_some(TickRange {
                    start: r.start,
                    end,
                })
            }
            (LoopGrab::Whole, Some(r)) => {
                let moved = snap.apply(r.start + (axis.tick_at(x) - anchor), meter) - r.start;
                let start = (r.start + moved).max(0);
                Some(TickRange {
                    start,
                    end: start + (r.end - r.start),
                })
            }
            (LoopGrab::New, _) | (_, None) => RulerSelection::range(anchor, x, axis, snap, meter),
        }
    }
}

/// Scroll-wheel deltas: precise deltas are points; a notched wheel's
/// lines scale to points and to a ~10% zoom step per notch.
pub struct WheelScroll;

impl WheelScroll {
    /// Points per wheel line.
    pub const LINE_HEIGHT: f32 = 12.;
    /// Zoom factor per point of precise vertical delta.
    pub const ZOOM_PER_POINT: f64 = 1.01;
    /// Zoom factor per wheel line (one notch).
    pub const ZOOM_PER_LINE: f64 = 1.1;

    pub fn points(dx: f32, dy: f32, precise: bool) -> (f32, f32) {
        if precise {
            (dx, dy)
        } else {
            (dx * Self::LINE_HEIGHT, dy * Self::LINE_HEIGHT)
        }
    }

    /// The zoom factor for a vertical delta with the secondary modifier.
    pub fn zoom_factor(dy: f32, precise: bool) -> f64 {
        let base = if precise {
            Self::ZOOM_PER_POINT
        } else {
            Self::ZOOM_PER_LINE
        };
        base.powf(f64::from(dy))
    }
}

// MARK: Accessibility

/// A block's label (Swift `ArrangementA11y.label`).
pub fn a11y_label(b: &BlockRow, lane_name: &str, meter: &[MeterEntryRow]) -> String {
    a11y_label_in(b, lane_name, &MeterBars::new(meter))
}

/// As [`a11y_label`], over a table already built (one per frame).
pub fn a11y_label_in(b: &BlockRow, lane_name: &str, bars: &MeterBars) -> String {
    let first = bars.bar_at(b.start).number;
    let last = bars.bar_at((b.end - 1).max(b.start)).number;
    let bars = if first == last {
        format!("bar {first}")
    } else {
        format!("bars {first} to {last}")
    };
    let muted = if b.muted { ", muted" } else { "" };
    match b.kind {
        BlockKind::Reference => format!(
            "Reference to {} on {lane_name}, {bars}{muted}",
            b.label.as_deref().unwrap_or("a sequence")
        ),
        BlockKind::Events => {
            let n = b.events.len();
            let s = if n == 1 { "" } else { "s" };
            format!("Block on {lane_name}, {bars}, {n} event{s}{muted}")
        }
        BlockKind::MidiRegion | BlockKind::AudioRegion => {
            let kind = match b.kind {
                _ if b.pattern => "Pattern",
                BlockKind::MidiRegion => "MIDI region",
                _ => "Audio region",
            };
            let name = match b.name.as_deref().map(str::trim) {
                Some(n) if !n.is_empty() => format!(" {n}"),
                _ => String::new(),
            };
            format!("{kind}{name} on {lane_name}, {bars}{muted}")
        }
    }
}

/// What a region is called (Swift `RegionA11y.name`): its own name, else
/// its file's (`media_name`), else "audio".
pub fn region_name(r: &EventRow, media_name: Option<&str>) -> String {
    match r.region_name.as_deref() {
        Some(n) if !n.is_empty() => n.to_owned(),
        _ => media_name.unwrap_or("audio").to_owned(),
    }
}

/// A region gain's label (Swift `RegionHandles.gainLabel`): "+3.0 dB",
/// "0.0 dB", "-6.5 dB".
pub fn region_gain_label(db: f32) -> String {
    if db.abs() < 0.05 {
        "0.0 dB".into()
    } else {
        format!("{db:+.1} dB")
    }
}

/// An audio region's label (Swift `RegionA11y.label`): "Region <name> on
/// <track>, bar(s) …, gain …[, crossfade][, fades][, offline][, muted]".
pub fn region_a11y_label(
    r: &EventRow,
    name: &str,
    lane_name: &str,
    bars: &MeterBars,
    offline: bool,
) -> String {
    let len = r.duration.max(1);
    let end = r.tick.checked_add(len - 1).unwrap_or(i64::MAX);
    let first = bars.bar_at(r.tick).number;
    let last = bars.bar_at(end.max(r.tick)).number;
    let span = if first == last {
        format!("bar {first}")
    } else {
        format!("bars {first} to {last}")
    };
    let mut s = format!(
        "Region {name} on {lane_name}, {span}, gain {}",
        region_gain_label(r.gain_db)
    );
    // A crossfade says so; its fade in is not one of the fades.
    if r.crossfade {
        s.push_str(", crossfade");
    }
    if (!r.crossfade && r.fade_in.length > 0) || r.fade_out.length > 0 {
        s.push_str(", fades");
    }
    if offline {
        s.push_str(", offline");
    }
    if r.mute {
        s.push_str(", muted");
    }
    s
}
