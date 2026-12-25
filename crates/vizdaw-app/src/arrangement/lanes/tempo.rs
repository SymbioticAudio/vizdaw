//! The tempo lane (Ruling P2): one band under the arrange window's ruler
//! that shows the shown sequence's tempo map and edits it with the lane
//! tools and shapes. Every edit is one `SetTempo` with the whole new map,
//! so it is one undo step. The first point stays on tick 0 and is never
//! erased. No GPUI.

use std::collections::BTreeMap;

use vizdaw_ffi::edit::{EditCommand, SequenceEdit};
use vizdaw_ffi::events::{MeterEntryRow, SegmentShapeRow, TempoPointRow};

use super::{LANE_INSET, LanePress};
use crate::arrangement::ArrangementFrame;
use crate::automation_lane::{
    LaneHit, LanePoint, LaneView, ShapeMenu, add_point, bend_from_drag, hit, shape_menu,
    tempo_map_of, tempo_points, tempo_shape_command,
};
use crate::document::DocumentModel;
use crate::editor::{Snap, Tool, automation_lane_height};

/// The slowest and fastest tempo the core takes.
const MIN_BPM: f64 = 5.;
const MAX_BPM: f64 = 999.;
/// The narrowest range the lane shows, in BPM.
const MIN_SPAN: f64 = 10.;
/// The tempo of a sequence whose map is empty.
const DEFAULT_BPM: f64 = 120.;

/// The lane's vertical range for the map `rows` (Ruling P2): its lowest
/// and highest BPM with 10% of the span added on each side, at least
/// 10 BPM (centred), kept inside 5 to 999 BPM.
pub fn tempo_range(rows: &[TempoPointRow]) -> (f64, f64) {
    let (lo, hi) = rows
        .iter()
        .map(|r| r.bpm)
        .filter(|b| b.is_finite())
        .fold(None, |acc: Option<(f64, f64)>, b| {
            Some(acc.map_or((b, b), |(lo, hi)| (lo.min(b), hi.max(b))))
        })
        .unwrap_or((DEFAULT_BPM, DEFAULT_BPM));
    let margin = (hi - lo) / 10.;
    let (mut lo, mut hi) = (lo - margin, hi + margin);
    if hi - lo < MIN_SPAN {
        let mid = (lo + hi) / 2.;
        (lo, hi) = (mid - MIN_SPAN / 2., mid + MIN_SPAN / 2.);
    }
    // Inside 5 to 999, moved rather than cut where the span fits.
    if lo < MIN_BPM {
        hi = (hi + MIN_BPM - lo).min(MAX_BPM);
        lo = MIN_BPM;
    }
    if hi > MAX_BPM {
        lo = (lo - (hi - MAX_BPM)).max(MIN_BPM);
        hi = MAX_BPM;
    }
    (lo, hi)
}

/// What a tempo lane drag does; fixed when it begins.
#[derive(Debug, Clone, PartialEq)]
pub enum TempoDragKind {
    /// The Arrow on point `index`: it moves `dt` ticks (on the snap) and
    /// `dv` BPM. It stops one tick short of its neighbours, and the first
    /// point stays on tick 0.
    Move { index: usize, dt: i64, dv: f64 },
    /// A plain Arrow drag on segment `seg`: both its ends move by `dv`.
    Shift { seg: usize, dv: f64 },
    /// An Option drag on segment `seg`: its shape at the press and now.
    Bend {
        seg: usize,
        start: SegmentShapeRow,
        shape: SegmentShapeRow,
    },
    /// The Pencil: a free line through these ticks and BPM.
    Draw { points: Vec<(i64, f64)> },
    /// The Eraser: the points in the swept ticks go (not the first).
    Erase,
    /// A drag that writes nothing (the Arrow on empty space).
    Nothing,
}

/// A tempo lane drag in progress: the press and the pointer in canvas
/// points, and the press as a tick and a BPM.
#[derive(Debug, Clone, PartialEq)]
pub struct TempoDrag {
    pub seq: u64,
    /// The press as given: it names the drag.
    pub from: (f32, f32),
    pub to: (f32, f32),
    /// The tick and BPM pressed, read through the view at the press. An
    /// auto-scroll during the drag does not move them.
    pub press: (i64, f64),
    /// The press in the latest view's canvas points.
    pub shown_from: (f32, f32),
    pub kind: TempoDragKind,
}

/// `bpm` to the core's precision (a thousandth), inside 5 to 999.
fn bpm(v: f64) -> f64 {
    ((v * 1000.).round() / 1000.).clamp(MIN_BPM, MAX_BPM)
}

/// `rows` with point `index` moved by `dt` ticks and `dv` BPM: never onto
/// or past a neighbour (one tick short), the first point kept on tick 0.
fn moved(rows: &[TempoPointRow], index: usize, dt: i64, dv: f64) -> Vec<TempoPointRow> {
    let mut out = rows.to_vec();
    let Some(p) = out.get(index).copied() else {
        return out;
    };
    let tick = if index == 0 {
        p.tick
    } else {
        let lo = out[index - 1].tick.saturating_add(1);
        let hi = out
            .get(index + 1)
            .map_or(i64::MAX, |n| n.tick.saturating_sub(1));
        p.tick.saturating_add(dt).clamp(lo, hi.max(lo))
    };
    out[index] = TempoPointRow {
        tick,
        bpm: bpm(p.bpm + dv),
        ..p
    };
    out
}

/// `rows` with both ends of segment `seg` moved by `dv` BPM.
fn shifted(rows: &[TempoPointRow], seg: usize, dv: f64) -> Vec<TempoPointRow> {
    let mut out = rows.to_vec();
    for p in out.iter_mut().skip(seg).take(2) {
        p.bpm = bpm(p.bpm + dv);
    }
    out
}

/// `rows` with segment `seg` shaped `shape`.
fn bent(rows: &[TempoPointRow], seg: usize, shape: SegmentShapeRow) -> Vec<TempoPointRow> {
    let mut out = rows.to_vec();
    if let Some(p) = out.get_mut(seg) {
        p.shape = shape;
    }
    out
}

/// The point the Pencil adds at `tick`: it copies the shape of the
/// segment it lands in; after the last point it holds.
fn added(rows: &[TempoPointRow], tick: i64, v: f64) -> Option<Vec<TempoPointRow>> {
    if rows.iter().any(|p| p.tick == tick) {
        return None;
    }
    let after_last = rows.last().is_none_or(|l| tick > l.tick);
    let shape = if after_last {
        SegmentShapeRow::Hold
    } else {
        add_point(&tempo_points(rows), tick, v).shape
    };
    let mut out = rows.to_vec();
    let at = out.partition_point(|p| p.tick < tick);
    out.insert(
        at,
        TempoPointRow {
            tick,
            bpm: bpm(v),
            shape,
        },
    );
    Some(out)
}

/// `rows` without the points from tick `a` to `b` (either order); the
/// first point stays.
fn erased(rows: &[TempoPointRow], a: i64, b: i64) -> Vec<TempoPointRow> {
    let range = a.min(b)..=a.max(b);
    rows.iter()
        .enumerate()
        .filter(|(i, p)| *i == 0 || !range.contains(&p.tick))
        .map(|(_, p)| *p)
        .collect()
}

/// `rows` with a free line through `drawn`: the points it spans go and
/// its own come in, straight to each other. Its last point takes the
/// shape of the segment it lands in (it holds after the last point), so
/// the map after the line is as it was. On tick 0 the first point takes
/// the line's BPM.
fn drawn(rows: &[TempoPointRow], drawn: &[(i64, f64)]) -> Option<Vec<TempoPointRow>> {
    let line: BTreeMap<i64, f64> = drawn.iter().map(|&(t, v)| (t.max(0), bpm(v))).collect();
    let (&from, _) = line.first_key_value()?;
    let (&to, _) = line.last_key_value()?;
    let after_last = rows.last().is_none_or(|l| to > l.tick);
    let end_shape = if after_last {
        SegmentShapeRow::Hold
    } else {
        add_point(&tempo_points(rows), to, 0.).shape
    };
    let mut out: Vec<TempoPointRow> = erased(rows, from, to);
    for (&tick, &v) in &line {
        let shape = if tick == to {
            end_shape
        } else {
            SegmentShapeRow::Straight
        };
        let row = TempoPointRow {
            tick,
            bpm: v,
            shape,
        };
        match out.iter_mut().find(|p| p.tick == tick) {
            Some(p) => *p = row,
            None => out.push(row),
        }
    }
    out.sort_by_key(|p| p.tick);
    Some(out)
}

/// `d` with its pointer at `d.to` in `view`; a Move snaps with `snap`
/// over `meter`, anchored on the pressed point at `anchor`.
fn follow(d: &mut TempoDrag, view: &LaneView, snap: &Snap, meter: &[MeterEntryRow], anchor: i64) {
    let (from, to) = (d.from, d.to);
    let dv = view.value_at(to.1) - view.value_at(from.1);
    d.shown_from = (view.axis.x(d.press.0), view.y(d.press.1));
    let press = d.press;
    match &mut d.kind {
        TempoDragKind::Move { dt, dv: v, .. } => {
            let raw = view
                .axis
                .tick_at(to.0)
                .saturating_sub(view.axis.tick_at(from.0));
            *dt = snap
                .apply(anchor.saturating_add(raw), meter)
                .saturating_sub(anchor);
            *v = dv;
        }
        TempoDragKind::Shift { dv: v, .. } => *v = dv,
        TempoDragKind::Bend { start, shape, .. } => {
            *shape = bend_from_drag(*start, to.1 - from.1, view.height);
        }
        TempoDragKind::Draw { points } => {
            if points.is_empty() {
                points.push(press);
            }
            points.push((view.axis.tick_at(to.0), view.value_at(to.1)));
        }
        TempoDragKind::Erase | TempoDragKind::Nothing => {}
    }
}

impl DocumentModel {
    /// Whether the tempo lane shows under the ruler.
    pub fn tempo_lane_shown(&self) -> bool {
        self.layout().tempo_lane
    }

    /// Shows or hides the tempo lane (saved with the layout). Hiding drops
    /// a tempo drag in progress.
    pub fn set_tempo_lane_shown(&mut self, on: bool) {
        if !on {
            self.arrange_lanes.tempo = None;
        }
        if self.tempo_lane_shown() != on {
            self.update_layout(|l| l.tempo_lane = on);
        }
    }

    /// The band above the arrange rows: the tempo lane's height when it
    /// shows, else 0 (`Geometry::top_band`).
    pub fn arrange_top_band(&self) -> f32 {
        if self.tempo_lane_shown() {
            self.tempo_lane_height()
        } else {
            0.
        }
    }

    /// How tall the tempo lane is, shown or not.
    pub fn tempo_lane_height(&self) -> f32 {
        self.layout().tempo_lane_height
    }

    /// The tempo lane is `height` points tall, held to the range of an
    /// automation lane. View state: no edit, no undo step. Nothing changes
    /// for no number.
    pub fn set_tempo_lane_height(&mut self, height: f32) {
        if let Some(height) = automation_lane_height(height)
            && height != self.tempo_lane_height()
        {
            self.update_layout(|l| l.tempo_lane_height = height);
        }
    }

    /// The tempo lane's vertical range for sequence `seq`: bottom and top
    /// BPM (see [`tempo_range`]).
    pub fn tempo_lane_range(&self, seq: u64) -> (f64, f64) {
        tempo_range(&self.tempo_rows(seq))
    }

    /// Where the tempo lane's line sits in `frame`: the band under the
    /// ruler, inset as a lane is. It does not scroll with the rows.
    pub fn tempo_lane_view(&self, frame: &ArrangementFrame, seq: u64) -> LaneView {
        let (min, max) = self.tempo_lane_range(seq);
        LaneView {
            axis: frame.axis,
            top: LANE_INSET,
            height: (self.tempo_lane_height() - 2. * LANE_INSET).max(1.),
            min,
            max,
        }
    }

    /// What body point `at` touches on the tempo lane in `frame`.
    pub fn tempo_hit(&self, frame: &ArrangementFrame, seq: u64, at: (f32, f32)) -> LaneHit {
        let rows = self.tempo_rows(seq);
        let view = self.tempo_lane_view(frame, seq);
        hit(&tempo_points(&rows), &view, &tempo_map_of(&rows), at)
    }

    /// The tempo map of `seq` as drawn: a move, a segment shift or a bend
    /// in progress shows; nothing is sent until release.
    pub fn tempo_lane_rows(&self, seq: u64) -> Vec<TempoPointRow> {
        let rows = self.tempo_rows(seq);
        let Some(d) = self.arrange_lanes.tempo.as_ref().filter(|d| d.seq == seq) else {
            return rows;
        };
        match d.kind {
            TempoDragKind::Move { index, dt, dv } => moved(&rows, index, dt, dv),
            TempoDragKind::Shift { seg, dv } => shifted(&rows, seg, dv),
            TempoDragKind::Bend { seg, shape, .. } => bent(&rows, seg, shape),
            _ => rows,
        }
    }

    /// The tempo map's points as drawn (see [`Self::tempo_lane_rows`]).
    pub fn tempo_lane_points(&self, seq: u64) -> Vec<LanePoint> {
        tempo_points(&self.tempo_lane_rows(seq))
    }

    /// The tempo drag in progress.
    pub fn tempo_drag_state(&self) -> Option<&TempoDrag> {
        self.arrange_lanes.tempo.as_ref()
    }

    /// A click (no drag) on the tempo lane: the Pencil adds a point on
    /// empty space (it copies the shape of the segment it lands in, and
    /// holds after the last point); the Eraser deletes a point, never the
    /// first. Whether the document changed.
    pub fn tempo_click(&mut self, seq: u64, hit: LaneHit, tool: Tool) -> bool {
        let rows = self.tempo_rows(seq);
        let new = match (tool.in_editor(), hit) {
            (Tool::Pencil, LaneHit::Empty { tick, value }) => {
                let tick = self.tempo_snap(seq, tick).max(0);
                added(&rows, tick, value)
            }
            (Tool::Eraser, LaneHit::Point(i)) if i > 0 && i < rows.len() => {
                let mut out = rows.clone();
                out.remove(i);
                Some(out)
            }
            _ => None,
        };
        new.is_some_and(|new| self.send_tempo(seq, &rows, new))
    }

    /// The pointer moved to `to` during a drag on the tempo lane that
    /// began with `press`, shown in `view`. The first call starts the
    /// drag: the Arrow on a point moves it, on a segment moves both its
    /// ends, and with Option on a segment bends it; the Pencil draws
    /// freehand and the Eraser sweeps. Nothing is sent before release.
    pub fn tempo_drag(&mut self, seq: u64, press: LanePress, to: (f32, f32), view: &LaneView) {
        let same = self
            .arrange_lanes
            .tempo
            .as_ref()
            .is_some_and(|d| d.seq == seq && d.from == press.from);
        let drag = if same {
            self.arrange_lanes.tempo.take()
        } else {
            self.start_tempo_drag(seq, press, view)
        };
        let Some(mut d) = drag else {
            self.arrange_lanes.tempo = None;
            return;
        };
        d.to = to;
        self.follow_tempo(&mut d, view);
        self.arrange_lanes.tempo = Some(d);
    }

    /// The pointer went up at `to`: the drag's one edit (one undo step).
    /// Whether the document changed.
    pub fn tempo_release(&mut self, to: (f32, f32), view: &LaneView) -> bool {
        let Some(mut d) = self.arrange_lanes.tempo.take() else {
            return false;
        };
        d.to = to;
        self.follow_tempo(&mut d, view);
        let seq = d.seq;
        let rows = self.tempo_rows(seq);
        let new = match d.kind {
            TempoDragKind::Move { index, dt, dv } => moved(&rows, index, dt, dv),
            TempoDragKind::Shift { seg, dv } => shifted(&rows, seg, dv),
            TempoDragKind::Bend { seg, shape, .. } => bent(&rows, seg, shape),
            TempoDragKind::Draw { points } => match drawn(&rows, &points) {
                Some(new) => new,
                None => return false,
            },
            // From the tick pressed: an auto-scroll since then does not
            // move it.
            TempoDragKind::Erase => erased(&rows, d.press.0, view.axis.tick_at(to.0)),
            TempoDragKind::Nothing => return false,
        };
        self.send_tempo(seq, &rows, new)
    }

    /// Escape: the tempo drag goes, nothing sent.
    pub fn tempo_cancel(&mut self) {
        self.arrange_lanes.tempo = None;
    }

    /// The shape menu of the tempo segment at tick `at` (from one point up
    /// to, not including, the next); `None` after the last point.
    pub fn tempo_shape_menu(&self, seq: u64, at: i64) -> Option<ShapeMenu> {
        let rows = self.tempo_rows(seq);
        let seg = tempo_segment(&rows, at)?;
        Some(shape_menu(rows[seg].shape, true))
    }

    /// Gives the tempo segment at tick `at` the shape `shape`: one undo
    /// step. Whether it changed the document.
    pub fn tempo_set_shape(&mut self, seq: u64, at: i64, shape: SegmentShapeRow) -> bool {
        let rows = self.tempo_rows(seq);
        let Some(seg) = tempo_segment(&rows, at) else {
            return false;
        };
        let Some(cmd) = tempo_shape_command(seq, &rows, seg, shape) else {
            return false;
        };
        if self.refuse_map_change_while_recording() {
            return false;
        }
        self.edit(cmd)
    }

    /// `seq`'s tempo map as stored, by tick; an empty map reads as one
    /// point of 120 BPM on tick 0.
    fn tempo_rows(&self, seq: u64) -> Vec<TempoPointRow> {
        let mut rows = self
            .sequence_info(seq)
            .map(|i| i.tempo.clone())
            .unwrap_or_default();
        if rows.is_empty() {
            rows.push(TempoPointRow {
                tick: 0,
                bpm: DEFAULT_BPM,
                shape: SegmentShapeRow::Hold,
            });
        }
        rows.sort_by_key(|p| p.tick);
        rows
    }

    /// Sends `new` as `seq`'s whole tempo map (one undo step), unless it is
    /// `old` or a recording refuses map changes.
    fn send_tempo(&mut self, seq: u64, old: &[TempoPointRow], new: Vec<TempoPointRow>) -> bool {
        if new == old || self.refuse_map_change_while_recording() {
            return false;
        }
        self.edit(EditCommand::Sequence {
            edit: SequenceEdit::SetTempo { seq, tempo: new },
        })
    }

    /// `tick` on the arrange snap.
    fn tempo_snap(&self, seq: u64, tick: i64) -> i64 {
        let meter = self.tempo_meter(seq);
        self.layout().snap.apply(tick, &meter)
    }

    fn tempo_meter(&self, seq: u64) -> Vec<MeterEntryRow> {
        self.sequence_info(seq)
            .map(|i| i.meter.clone())
            .unwrap_or_default()
    }

    /// `d` followed to its pointer (the pressed point anchors a Move's
    /// snap).
    fn follow_tempo(&self, d: &mut TempoDrag, view: &LaneView) {
        let anchor = match d.kind {
            TempoDragKind::Move { index, .. } => {
                self.tempo_rows(d.seq).get(index).map_or(0, |p| p.tick)
            }
            _ => 0,
        };
        let snap = self.layout().snap;
        follow(d, view, &snap, &self.tempo_meter(d.seq), anchor);
    }

    /// The drag `press` begins on the tempo lane, shown in `view`.
    fn start_tempo_drag(&self, seq: u64, press: LanePress, view: &LaneView) -> Option<TempoDrag> {
        let rows = self.tempo_rows(seq);
        // The Split tool acts as the Arrow on the tempo lane.
        let kind = match (press.tool, press.hit) {
            (Tool::Arrow | Tool::Split, LaneHit::Point(i)) => {
                rows.get(i)?;
                TempoDragKind::Move {
                    index: i,
                    dt: 0,
                    dv: 0.,
                }
            }
            (Tool::Arrow | Tool::Split, LaneHit::Segment(i)) => {
                rows.get(i + 1)?;
                if press.modifiers.option {
                    TempoDragKind::Bend {
                        seg: i,
                        start: rows[i].shape,
                        shape: rows[i].shape,
                    }
                } else {
                    TempoDragKind::Shift { seg: i, dv: 0. }
                }
            }
            (Tool::Arrow | Tool::Split, LaneHit::Empty { .. }) => TempoDragKind::Nothing,
            (Tool::Pencil, _) => TempoDragKind::Draw { points: vec![] },
            (Tool::Eraser, _) => TempoDragKind::Erase,
        };
        Some(TempoDrag {
            seq,
            from: press.from,
            to: press.from,
            press: (view.axis.tick_at(press.from.0), view.value_at(press.from.1)),
            shown_from: press.from,
            kind,
        })
    }
}

/// The index of the point starting the segment at tick `at`.
fn tempo_segment(rows: &[TempoPointRow], at: i64) -> Option<usize> {
    rows.windows(2)
        .position(|w| w[0].tick <= at && at < w[1].tick)
}
