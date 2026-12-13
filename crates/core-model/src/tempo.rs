//! Tempo maps with constant segments and linear ramps.

use crate::error::{ModelError, Result};
use crate::shape::SegmentShape;
use crate::time::{PPQ, Tick};
use im::Vector;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::{Arc, OnceLock};

/// Tempo as fixed-point milli-BPM (120 BPM is `Bpm(120_000)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Bpm(pub u32);

impl Bpm {
    /// Lowest allowed tempo, 5 BPM.
    pub const MIN: Bpm = Bpm(5_000);
    /// Highest allowed tempo, 999 BPM.
    pub const MAX: Bpm = Bpm(999_000);

    /// Whole beats per minute.
    pub fn whole(bpm: u32) -> Bpm {
        Bpm(bpm.saturating_mul(1000))
    }

    /// Tempo as floating-point BPM.
    pub fn as_f64(self) -> f64 {
        f64::from(self.0) / 1000.0
    }

    /// True when within 5–999 BPM.
    pub fn in_range(self) -> bool {
        (Bpm::MIN..=Bpm::MAX).contains(&self)
    }
}

/// One tempo point. A ramping shape changes the tempo (linearly, in BPM per
/// tick, until curves arrive) until the next point; hold keeps it. The last
/// point's shape is ignored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TempoPoint {
    /// Where the point starts.
    pub tick: Tick,
    /// Tempo at that tick.
    pub bpm: Bpm,
    /// How the tempo moves to the next point.
    pub shape: SegmentShape,
}

impl TempoPoint {
    /// A point that keeps its tempo until the next point.
    pub fn hold(tick: Tick, bpm: Bpm) -> TempoPoint {
        TempoPoint {
            tick,
            bpm,
            shape: SegmentShape::Hold,
        }
    }

    /// A point that ramps in a straight line to the next point.
    pub fn straight(tick: Tick, bpm: Bpm) -> TempoPoint {
        TempoPoint {
            tick,
            bpm,
            shape: SegmentShape::Straight,
        }
    }

    /// True when the tempo moves toward the next point.
    pub fn ramps(&self) -> bool {
        self.shape.ramps()
    }
}

/// Ordered tempo points; the first is at tick 0 and governs negative ticks.
///
/// The map keeps its [`TempoClock`] once built, so curved segments are baked
/// once per map, not once per conversion. A map never changes after it is
/// built, so the kept clock never goes stale; clones share it.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TempoMap {
    points: Vector<TempoPoint>,
    #[serde(skip)]
    clock: OnceLock<Arc<TempoClock>>,
}

impl PartialEq for TempoMap {
    fn eq(&self, other: &Self) -> bool {
        self.points == other.points
    }
}

impl Eq for TempoMap {}

impl fmt::Debug for TempoMap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TempoMap")
            .field("points", &self.points)
            .finish()
    }
}

impl Default for TempoMap {
    fn default() -> Self {
        TempoMap {
            points: Vector::unit(TempoPoint::hold(Tick::ZERO, Bpm::whole(120))),
            clock: OnceLock::new(),
        }
    }
}

/// Seconds per tick at `bpm`.
fn spt(bpm: f64) -> f64 {
    60.0 / (bpm * PPQ as f64)
}

impl TempoMap {
    /// A single constant tempo.
    pub fn constant(bpm: Bpm) -> Result<TempoMap> {
        TempoMap::new(vec![TempoPoint::hold(Tick::ZERO, bpm)])
    }

    /// Builds a validated map.
    pub fn new(points: Vec<TempoPoint>) -> Result<TempoMap> {
        let map = TempoMap {
            points: points.into_iter().collect(),
            clock: OnceLock::new(),
        };
        map.check()?;
        Ok(map)
    }

    /// The points, in order.
    pub fn points(&self) -> &Vector<TempoPoint> {
        &self.points
    }

    /// Returns the first rule violation, if any. Used by commands and by
    /// project-file validation (a deserialized map bypasses [`TempoMap::new`]).
    pub fn check(&self) -> Result<()> {
        let first = self
            .points
            .front()
            .ok_or_else(|| ModelError::invalid("tempo map is empty"))?;
        if first.tick != Tick::ZERO {
            return Err(ModelError::range("tempo.first_tick", first.tick.0));
        }
        let mut prev: Option<Tick> = None;
        for p in &self.points {
            if !p.bpm.in_range() {
                return Err(ModelError::range("tempo.bpm", p.bpm.as_f64()));
            }
            p.shape.check()?;
            if prev.is_some_and(|t| p.tick <= t) {
                return Err(ModelError::range("tempo.tick_order", p.tick.0));
            }
            prev = Some(p.tick);
        }
        Ok(())
    }

    /// Segments as `(start, end, bpm_start, bpm_end)`; the last has
    /// `end == None`. A curved point yields many short linear segments
    /// that follow the curve (see [`BAKE_TOL_BPM`]). Straight and hold
    /// points yield one segment each. This bakes, so it runs once per map,
    /// when the clock is built.
    fn segments(&self) -> impl Iterator<Item = (i64, Option<i64>, f64, f64)> + '_ {
        let n = self.points.len();
        (0..n).flat_map(move |i| {
            let mut head = None;
            let mut baked = Vec::new();
            if let Some(p) = self.points.get(i) {
                let next = self.points.get(i + 1);
                let b0 = p.bpm.as_f64().max(1.0);
                let b1 = match next {
                    Some(q) if p.ramps() => q.bpm.as_f64().max(1.0),
                    _ => b0,
                };
                match next {
                    Some(q) if !p.shape.is_straight() && p.ramps() && b1 != b0 => {
                        baked = bake_segments(p.tick.0, q.tick.0, b0, b1, p.shape);
                    }
                    _ => head = Some((p.tick.0, next.map(|q| q.tick.0), b0, b1)),
                }
            }
            head.into_iter().chain(baked)
        })
    }

    fn first_bpm(&self) -> f64 {
        self.points
            .front()
            .map_or(120.0, |p| p.bpm.as_f64().max(1.0))
    }

    /// The kept clock, built on first use.
    fn kept_clock(&self) -> &TempoClock {
        self.clock.get_or_init(|| Arc::new(self.build_clock()))
    }

    /// The tempo at `t` in BPM (a ramp interpolates linearly by tick).
    pub fn bpm_at(&self, t: Tick) -> f64 {
        self.kept_clock().bpm_at(t)
    }

    /// Seconds from tick 0 to `t` (negative for negative ticks).
    pub fn tick_to_seconds(&self, t: Tick) -> f64 {
        self.kept_clock().tick_to_seconds(t)
    }

    /// The tick at `s` seconds, rounded to the nearest tick.
    pub fn seconds_to_tick(&self, s: f64) -> Tick {
        self.kept_clock().seconds_to_tick(s)
    }
}

/// One segment of a [`TempoClock`]: its start and end ticks, its tempos,
/// and the seconds at its start.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ClockSeg {
    start: i64,
    end: Option<i64>,
    b0: f64,
    b1: f64,
    acc: f64,
}

/// A tempo map indexed for lookups, found by binary search, so a long map
/// stays fast. The [`TempoMap`] conversions go through the clock the map
/// keeps, so the two always agree exactly. Crossfade partners are found
/// with it, so code that must agree with them (an import placing
/// crossfades) uses it too.
#[derive(Debug, Clone, PartialEq)]
pub struct TempoClock {
    seg: Vec<ClockSeg>,
    first: f64,
}

impl TempoMap {
    /// The map indexed for lookups (a copy of the clock the map keeps).
    pub fn clock(&self) -> TempoClock {
        self.kept_clock().clone()
    }

    fn build_clock(&self) -> TempoClock {
        let mut seg: Vec<ClockSeg> = Vec::with_capacity(self.points.len());
        let mut acc = 0.0;
        for (start, end, b0, b1) in self.segments() {
            seg.push(ClockSeg {
                start,
                end,
                b0,
                b1,
                acc,
            });
            if let Some(e) = end {
                let len = (e - start) as f64;
                acc += seg_seconds(len, len, b0, b1);
            }
        }
        TempoClock {
            seg,
            first: self.first_bpm(),
        }
    }
}

impl TempoClock {
    /// [`TempoMap::bpm_at`].
    pub fn bpm_at(&self, t: Tick) -> f64 {
        let t = t.0;
        let i = self.seg.partition_point(|s| s.start <= t);
        let Some(s) = i.checked_sub(1).and_then(|i| self.seg.get(i)) else {
            return self.first;
        };
        match s.end {
            Some(e) if t < e && e > s.start => {
                s.b0 + (s.b1 - s.b0) * (t - s.start) as f64 / (e - s.start) as f64
            }
            Some(_) => s.b1,
            None => s.b0,
        }
    }

    /// [`TempoMap::tick_to_seconds`].
    pub fn tick_to_seconds(&self, t: Tick) -> f64 {
        let t = t.0;
        if t < 0 || self.seg.is_empty() {
            return t as f64 * spt(self.first);
        }
        let i = self.seg.partition_point(|s| s.start <= t);
        let Some(s) = i.checked_sub(1).and_then(|i| self.seg.get(i)) else {
            return 0.0;
        };
        let seg_end = s.end.unwrap_or(i64::MAX);
        let len = (seg_end - s.start) as f64;
        let dx = (t.min(seg_end) - s.start) as f64;
        s.acc + seg_seconds(dx, len, s.b0, s.b1)
    }

    /// [`TempoMap::seconds_to_tick`].
    pub fn seconds_to_tick(&self, s: f64) -> Tick {
        if s.is_nan() {
            return Tick::MIN;
        }
        if s.is_infinite() {
            return if s > 0.0 { Tick::MAX } else { Tick::MIN };
        }
        if s < 0.0 || self.seg.is_empty() {
            return Tick((s / spt(self.first)).round() as i64);
        }
        // The segments that end at or before `s`.
        let i = self
            .seg
            .get(1..)
            .map_or(0, |rest| rest.partition_point(|x| s >= x.acc));
        let Some(g) = self.seg.get(i) else {
            return Tick::ZERO;
        };
        let dx = match g.end {
            Some(e) => {
                let len = (e - g.start) as f64;
                seg_ticks(s - g.acc, len, g.b0, g.b1)
            }
            None => (s - g.acc) / spt(g.b0),
        };
        Tick((g.start as f64 + dx).round() as i64)
    }
}

/// How far, in BPM, the baked pieces may stray from the exact curve. The
/// error always leans one way, so it adds up over a long ramp: 0.01 BPM
/// would drift a bar position by several frames. This keeps it under a
/// quarter frame at 48 kHz for ordinary ramps.
pub(crate) const BAKE_TOL_BPM: f64 = 0.00005;

/// The linear pieces that follow `shape` from `(t0, b0)` to `(t1, b1)` to
/// within [`BAKE_TOL_BPM`]. Knot ticks are whole ticks; the first is `t0`
/// and the last is `t1`.
fn bake_segments(
    t0: i64,
    t1: i64,
    b0: f64,
    b1: f64,
    shape: SegmentShape,
) -> Vec<(i64, Option<i64>, f64, f64)> {
    #[cfg(test)]
    tests::BAKES.with(|n| n.set(n.get() + 1));
    let xs = shape.bake_xs(BAKE_TOL_BPM / (b1 - b0).abs());
    let len = (t1 - t0) as f64;
    let mut knots: Vec<(i64, f64)> = Vec::with_capacity(xs.len() + 2);
    knots.push((t0, b0));
    for x in xs {
        let t = t0 + (x * len).round() as i64;
        let b = b0 + (b1 - b0) * shape.apply(x);
        if t <= t0 || t >= t1 {
            continue;
        }
        match knots.last_mut() {
            Some(last) if last.0 == t => last.1 = b,
            _ => knots.push((t, b)),
        }
    }
    knots.push((t1, b1));
    knots
        .windows(2)
        .filter_map(|w| match (w.first(), w.get(1)) {
            (Some(a), Some(b)) => Some((a.0, Some(b.0), a.1, b.1)),
            _ => None,
        })
        .collect()
}

/// Seconds spent covering `dx` ticks of a segment `len` ticks long ramping
/// linearly from `b0` to `b1` BPM.
fn seg_seconds(dx: f64, len: f64, b0: f64, b1: f64) -> f64 {
    if (b1 - b0).abs() < 1e-9 || len <= 0.0 {
        return dx * spt(b0);
    }
    let k = (b1 - b0) / len;
    60.0 / (PPQ as f64 * k) * (k * dx / b0).ln_1p()
}

/// Inverse of [`seg_seconds`]: ticks covered after `s` seconds.
fn seg_ticks(s: f64, len: f64, b0: f64, b1: f64) -> f64 {
    if (b1 - b0).abs() < 1e-9 || len <= 0.0 {
        return s / spt(b0);
    }
    let k = (b1 - b0) / len;
    b0 * (s * PPQ as f64 * k / 60.0).exp_m1() / k
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    thread_local! {
        /// How many curved segments this thread has baked.
        pub(super) static BAKES: Cell<usize> = const { Cell::new(0) };
    }

    fn bakes() -> usize {
        BAKES.with(Cell::get)
    }

    fn curved() -> TempoMap {
        let bar = 4 * PPQ;
        TempoMap::new(vec![
            TempoPoint {
                tick: Tick::ZERO,
                bpm: Bpm::whole(60),
                shape: SegmentShape::EaseIn { bend: 800 },
            },
            TempoPoint {
                tick: Tick(8 * bar),
                bpm: Bpm::whole(120),
                shape: SegmentShape::SCurve { bend: 300 },
            },
            TempoPoint::hold(Tick(16 * bar), Bpm::whole(90)),
        ])
        .unwrap()
    }

    /// The old per-call conversion: walk the baked segments from tick 0.
    fn walk_tick_to_seconds(map: &TempoMap, t: Tick) -> f64 {
        let mut secs = 0.0;
        for (start, end, b0, b1) in map.segments() {
            let seg_end = end.unwrap_or(i64::MAX);
            if t.0 < start {
                break;
            }
            let len = (seg_end - start) as f64;
            let dx = (t.0.min(seg_end) - start) as f64;
            secs += seg_seconds(dx, len, b0, b1);
            if t.0 < seg_end {
                break;
            }
        }
        secs
    }

    #[test]
    fn a_map_bakes_its_curves_once_however_many_conversions() {
        let map = curved();
        let before = bakes();
        let copy = map.clone();
        for t in (0..20 * 4 * PPQ).step_by(97) {
            let s = map.tick_to_seconds(Tick(t));
            let _ = map.seconds_to_tick(s);
            let _ = map.bpm_at(Tick(t));
        }
        // Two curved segments, each baked once for the map.
        assert_eq!(bakes() - before, 2);
        // A clone taken after the bake shares it.
        let later = map.clone();
        let _ = later.tick_to_seconds(Tick(5 * PPQ));
        let _ = map.clock();
        assert_eq!(bakes() - before, 2);
        // A clone taken before the first conversion bakes once on its own.
        let _ = copy.tick_to_seconds(Tick(5 * PPQ));
        let _ = copy.tick_to_seconds(Tick(9 * PPQ));
        assert_eq!(bakes() - before, 4);
    }

    #[test]
    fn the_kept_clock_matches_the_old_walk() {
        let map = curved();
        for t in (0..20 * 4 * PPQ).step_by(4099) {
            assert_eq!(
                map.tick_to_seconds(Tick(t)),
                walk_tick_to_seconds(&map, Tick(t))
            );
        }
    }

    #[test]
    fn equality_and_debug_ignore_the_kept_clock() {
        let a = curved();
        let b = curved();
        let _ = a.tick_to_seconds(Tick(PPQ));
        assert_eq!(a, b);
        assert_eq!(format!("{a:?}"), format!("{b:?}"));
        assert!(!format!("{a:?}").contains("clock"));
    }
}
