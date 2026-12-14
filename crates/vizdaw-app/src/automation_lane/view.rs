//! Where a line is drawn and what a pointer touches.

use core_model::tempo::TempoMap;
use core_model::time::Tick;
use vizdaw_ffi::events::shape_of;

use super::points::LanePoint;
use crate::arrangement::TimeAxis;

/// A point within this many points of the pointer is the one touched.
const POINT_REACH: f32 = 5.0;
/// A curve within this many points above or below the pointer is touched.
const CURVE_REACH: f32 = 4.0;
/// The gap between the vertices of a drawn curve.
const STEP: f32 = 2.0;

/// Where a lane sits: its time axis, its top and height, and the values at
/// its bottom (`min`) and top (`max`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LaneView {
    pub axis: TimeAxis,
    pub top: f32,
    pub height: f32,
    pub min: f64,
    pub max: f64,
}

impl LaneView {
    /// The y of `value`; the top is `max`.
    pub fn y(&self, value: f64) -> f32 {
        let span = self.max - self.min;
        let f = if span > 0.0 {
            (value - self.min) / span
        } else {
            0.0
        };
        self.top + self.height * (1.0 - f as f32)
    }

    /// The value at `y`, kept inside `min..=max`.
    pub fn value_at(&self, y: f32) -> f64 {
        let f = if self.height > 0.0 {
            f64::from(1.0 - (y - self.top) / self.height)
        } else {
            0.0
        };
        (self.min + f * (self.max - self.min)).clamp(self.min.min(self.max), self.max.max(self.min))
    }
}

/// What a pointer touches.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LaneHit {
    /// A point, by index.
    Point(usize),
    /// A segment, by the index of its first point.
    Segment(usize),
    /// Nothing: the tick and value under the pointer.
    Empty { tick: i64, value: f64 },
}

/// The value of segment `a` to `b` at `tick`. Automation follows seconds
/// (frames go with time, so a tempo change moves the curve); tempo follows
/// ticks. A segment of no length gives its end.
fn value_at_tick(
    a: &LanePoint,
    b: &LanePoint,
    tick: i64,
    tempo: &TempoMap,
    tempo_lane: bool,
) -> f64 {
    if b.tick <= a.tick {
        return b.value;
    }
    let by_ticks = (tick - a.tick) as f64 / (b.tick - a.tick) as f64;
    let f = if tempo_lane {
        by_ticks
    } else {
        let s0 = tempo.tick_to_seconds(Tick(a.tick));
        let s1 = tempo.tick_to_seconds(Tick(b.tick));
        let span = s1 - s0;
        if span > 0.0 && span.is_finite() {
            (tempo.tick_to_seconds(Tick(tick)) - s0) / span
        } else {
            by_ticks
        }
    };
    let f = if f.is_finite() {
        f.clamp(0.0, 1.0)
    } else {
        0.0
    };
    a.value + (b.value - a.value) * shape_of(a.shape).apply(f)
}

/// The curve as a polyline over `0..width`, a vertex every 2 points (and at
/// every point). Flat before the first point and after the last; a hold or
/// a segment of no length is a vertical step.
pub fn curve_path(
    points: &[LanePoint],
    view: &LaneView,
    tempo: &TempoMap,
    width: f32,
    tempo_lane: bool,
) -> Vec<(f32, f32)> {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return vec![];
    };
    let x0 = view.axis.x(first.tick);
    let xl = view.axis.x(last.tick);
    // Every point is left of the view: the last value holds across it. Every
    // point is right of it: the first value does.
    if xl < 0.0 {
        let y = view.y(last.value);
        return vec![(0.0, y), (width, y)];
    }
    if x0 > width {
        let y = view.y(first.value);
        return vec![(0.0, y), (width, y)];
    }
    let mut out = Vec::new();
    if x0 > 0.0 {
        out.push((0.0, view.y(first.value)));
    }
    for w in points.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        let (xs, xe) = (view.axis.x(a.tick), view.axis.x(b.tick));
        if xe < 0.0 || xs > width {
            continue;
        }
        let (ya, yb) = (view.y(a.value), view.y(b.value));
        out.push((xs, ya));
        let step = matches!(a.shape, vizdaw_ffi::events::SegmentShapeRow::Hold) || b.tick <= a.tick;
        if step {
            out.push((xe, ya));
        } else {
            let mut k = if xs < 0.0 { (-xs / STEP).ceil() } else { 1.0 };
            k = k.max(1.0);
            loop {
                let x = xs + k * STEP;
                if x >= xe || x > width {
                    break;
                }
                let v = value_at_tick(a, b, view.axis.tick_at(x), tempo, tempo_lane);
                out.push((x, view.y(v)));
                k += 1.0;
            }
        }
        out.push((xe, yb));
    }
    if points.len() == 1 {
        out.push((xl, view.y(last.value)));
    }
    if xl < width {
        out.push((width, view.y(last.value)));
    }
    out
}

/// What is under `at`: a point within 5 points (the nearest), else a segment
/// whose curve passes within 4 points above or below, else nothing.
pub fn hit(points: &[LanePoint], view: &LaneView, tempo: &TempoMap, at: (f32, f32)) -> LaneHit {
    let near = points
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let (dx, dy) = (view.axis.x(p.tick) - at.0, view.y(p.value) - at.1);
            (i, dx.hypot(dy))
        })
        .filter(|(_, d)| *d <= POINT_REACH)
        .min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((i, _)) = near {
        return LaneHit::Point(i);
    }
    let tempo_lane = points.first().is_some_and(|p| p.id.is_none());
    let tick = view.axis.tick_at(at.0);
    for (i, w) in points.windows(2).enumerate() {
        let (a, b) = (&w[0], &w[1]);
        if at.0 < view.axis.x(a.tick) || at.0 > view.axis.x(b.tick) || b.tick <= a.tick {
            continue;
        }
        let y = if matches!(a.shape, vizdaw_ffi::events::SegmentShapeRow::Hold) {
            view.y(a.value)
        } else {
            view.y(value_at_tick(a, b, tick, tempo, tempo_lane))
        };
        if (y - at.1).abs() <= CURVE_REACH {
            return LaneHit::Segment(i);
        }
    }
    LaneHit::Empty {
        tick,
        value: view.value_at(at.1),
    }
}
