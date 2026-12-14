//! The shape of the segment between two points of a line.
//!
//! One function, [`SegmentShape::apply`], gives the height (0 to 1) at a
//! position (0 to 1) along a segment. Automation, tempo and the engine all
//! read it, so they always agree.

use crate::error::{ModelError, Result};
use crate::modify::Curve;
use crate::time::Tick;
use serde::{Deserialize, Serialize};

/// The bend of a shape made from an old [`Curve`] name.
pub const DEFAULT_BEND: u16 = 500;
/// The largest bend.
pub const MAX_BEND: u16 = 1000;

/// How a line moves from one point to the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum SegmentShape {
    /// A straight line.
    #[default]
    Straight,
    /// Keep the first value until the next point.
    Hold,
    /// Slow, then fast.
    EaseIn {
        /// Strength, 1 to 1000. 500 is a plain square.
        bend: u16,
    },
    /// Fast, then slow.
    EaseOut {
        /// Strength, 1 to 1000. 500 is a plain square.
        bend: u16,
    },
    /// Slow at both ends.
    SCurve {
        /// Strength, 1 to 1000. 500 is the smooth step.
        bend: u16,
    },
}

fn power(bend: u16) -> f64 {
    1.0 + f64::from(bend) / 500.0
}

fn smooth(x: f64) -> f64 {
    x * x * (3.0 - 2.0 * x)
}

fn smoother(x: f64) -> f64 {
    x * x * x * (x * (6.0 * x - 15.0) + 10.0)
}

fn mix(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

fn ease_in(x: f64, bend: u16) -> f64 {
    if bend == DEFAULT_BEND {
        x * x
    } else {
        x.powf(power(bend))
    }
}

fn ease_out(x: f64, bend: u16) -> f64 {
    if bend == DEFAULT_BEND {
        1.0 - (1.0 - x) * (1.0 - x)
    } else {
        1.0 - (1.0 - x).powf(power(bend))
    }
}

impl SegmentShape {
    /// The height (0 to 1) at `x` (0 to 1). `x` is clamped; 1 gives exactly 1.
    // RT
    pub fn apply(self, x: f64) -> f64 {
        let x = if x.is_nan() { 0.0 } else { x.clamp(0.0, 1.0) };
        if x >= 1.0 {
            return 1.0;
        }
        let y = match self {
            SegmentShape::Straight => x,
            SegmentShape::Hold => 0.0,
            SegmentShape::EaseIn { bend } => ease_in(x, bend),
            SegmentShape::EaseOut { bend } => ease_out(x, bend),
            SegmentShape::SCurve { bend } => match bend.cmp(&DEFAULT_BEND) {
                std::cmp::Ordering::Less => mix(x, smooth(x), f64::from(bend) / 500.0),
                std::cmp::Ordering::Equal => smooth(x),
                std::cmp::Ordering::Greater => mix(
                    smooth(x),
                    smoother(x),
                    f64::from(bend - DEFAULT_BEND) / 500.0,
                ),
            },
        };
        y.clamp(0.0, 1.0)
    }

    /// True for a plain straight line.
    pub fn is_straight(&self) -> bool {
        matches!(self, SegmentShape::Straight)
    }

    /// True if the value moves between the two points (everything but hold).
    pub fn ramps(self) -> bool {
        !matches!(self, SegmentShape::Hold)
    }

    /// The bend, for shapes that have one.
    pub fn bend(self) -> Option<u16> {
        match self {
            SegmentShape::EaseIn { bend }
            | SegmentShape::EaseOut { bend }
            | SegmentShape::SCurve { bend } => Some(bend),
            SegmentShape::Straight | SegmentShape::Hold => None,
        }
    }

    /// The same shape with `bend` (clamped to 1 to 1000). Straight and hold stay.
    pub fn with_bend(self, bend: u16) -> SegmentShape {
        let bend = bend.clamp(1, MAX_BEND);
        match self {
            SegmentShape::EaseIn { .. } => SegmentShape::EaseIn { bend },
            SegmentShape::EaseOut { .. } => SegmentShape::EaseOut { bend },
            SegmentShape::SCurve { .. } => SegmentShape::SCurve { bend },
            other => other,
        }
    }

    /// Fails if the bend is outside 1 to 1000.
    pub fn check(self) -> Result<()> {
        match self.bend() {
            Some(b) if !(1..=MAX_BEND).contains(&b) => Err(ModelError::range("shape.bend", b)),
            _ => Ok(()),
        }
    }

    /// The x values (inside 0 to 1, rising) at which a piecewise-linear copy of
    /// the shape stays within `tol` of it. Straight and hold need none.
    pub fn bake_xs(self, tol: f64) -> Vec<f64> {
        if matches!(self, SegmentShape::Straight | SegmentShape::Hold) {
            return Vec::new();
        }
        let tol = if tol.is_finite() && tol > 0.0 {
            tol
        } else {
            1e-3
        };
        // Start from the bound for |f''| <= 6, then double until a dense
        // check passes. Ease shapes with bend < 500 curve sharply near 0.
        let mut n = ((6.0 / (8.0 * tol)).sqrt().ceil() as usize).clamp(1, 1024);
        while n < 1024 && !self.fits(n, tol) {
            n = (n * 2).min(1024);
        }
        (1..n).map(|i| i as f64 / n as f64).collect()
    }

    fn fits(self, n: usize, tol: f64) -> bool {
        const PER_PIECE: usize = 32;
        let at = |i: usize| i as f64 / n as f64;
        (0..n).all(|i| {
            let (x0, x1) = (at(i), at(i + 1));
            let (y0, y1) = (self.apply(x0), self.apply(x1));
            (0..=PER_PIECE).all(|j| {
                let t = j as f64 / PER_PIECE as f64;
                let x = x0 + (x1 - x0) * t;
                (y0 + (y1 - y0) * t - self.apply(x)).abs() <= tol * 0.9
            })
        })
    }

    /// The shape an old [`Curve`] name stands for.
    pub fn of_curve(c: Curve) -> SegmentShape {
        match c {
            Curve::Straight => SegmentShape::Straight,
            Curve::EaseIn => SegmentShape::EaseIn { bend: DEFAULT_BEND },
            Curve::EaseOut => SegmentShape::EaseOut { bend: DEFAULT_BEND },
            Curve::SCurve => SegmentShape::SCurve { bend: DEFAULT_BEND },
        }
    }
}

/// The tolerance a split automation curve is baked to: the most a
/// straight piece strays from the curve, as a fraction of its value span
/// (the same as an export's bake).
pub const AUTOMATION_BAKE_TOL: f64 = 0.005;

/// Straight points that stand in for part of a curved segment.
///
/// An edit that splits a curve (a live pass, a tempo draw) keeps what
/// lies outside the edit as it played by replacing that part with these
/// points: a copy of the shape on the shorter span would stretch it.
/// The segment runs from `a` to `b` (tick, value) along `shape`. `time`
/// gives a tick's place in the time base the curve plays in (frames for
/// automation, ticks for tempo) and `tick_at` maps a place back to a
/// tick. The points lie strictly between `part.0` and `part.1` (and the
/// segment's ends), one per tick, rising, each on the curve, so straight
/// lines through them stay within `tol` (a fraction of the value span)
/// of the curve. Straight and hold segments need none.
pub fn split_curve_outside(
    shape: SegmentShape,
    tol: f64,
    a: (Tick, f64),
    b: (Tick, f64),
    part: (Tick, Tick),
    time: &dyn Fn(Tick) -> f64,
    tick_at: &dyn Fn(f64) -> Tick,
) -> Vec<(Tick, f64)> {
    if shape.is_straight() || !shape.ramps() {
        return Vec::new();
    }
    let s0 = time(a.0);
    let span = time(b.0) - s0;
    if !(span > 0.0 && span.is_finite()) {
        return Vec::new();
    }
    let (lo, hi) = (part.0.max(a.0), part.1.min(b.0));
    let mut out: Vec<(Tick, f64)> = Vec::new();
    for x in shape.bake_xs(tol) {
        let t = tick_at(s0 + x * span);
        if t <= lo || t >= hi || out.last().is_some_and(|l| l.0 >= t) {
            continue;
        }
        let x = ((time(t) - s0) / span).clamp(0.0, 1.0);
        out.push((t, interpolate(shape, x, a.1, b.1)));
    }
    out
}

/// The value at `x` (0 to 1) between `v0` and `v1` along `shape`.
// RT
pub fn interpolate(shape: SegmentShape, x: f64, v0: f64, v1: f64) -> f64 {
    if x >= 1.0 {
        return v1;
    }
    v0 + (v1 - v0) * shape.apply(x)
}
