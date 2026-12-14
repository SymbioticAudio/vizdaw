//! Curve shapes are not in the interchange formats, so an export writes them
//! as straight points that sound the same. These helpers find those points.

use core_model::shape::{SegmentShape, interpolate};
use core_model::tempo::{Bpm, TempoMap};
use core_model::time::Tick;

/// The export tolerance for automation, in the 0 to 1 range.
pub(crate) const AUTOMATION_TOL: f64 = 0.005;
/// The export tolerance for tempo, in BPM.
pub(crate) const TEMPO_TOL_BPM: f64 = 0.1;

/// Like [`bake_automation`], and each point also says which input point it
/// grew from (the start of its segment).
pub(crate) fn bake_indexed(
    points: &[(Tick, f64, SegmentShape)],
    tempo: &TempoMap,
    sample_rate: f64,
    tol: f64,
) -> Vec<(Tick, f64, usize)> {
    let rate = if sample_rate.is_finite() && sample_rate > 0.0 {
        sample_rate
    } else {
        48_000.0
    };
    let frame = |t: Tick| tempo.tick_to_seconds(t) * rate;
    let mut out: Vec<(Tick, f64, usize)> = Vec::with_capacity(points.len());
    for (i, &(ta, va, shape)) in points.iter().enumerate() {
        out.push((ta, va, i));
        let Some(&(tb, vb, _)) = points.get(i + 1) else {
            continue;
        };
        if tb.0.saturating_sub(ta.0) <= 1 {
            continue;
        }
        if shape.is_straight() || vb.is_nan() || va.is_nan() {
            continue;
        }
        if matches!(shape, SegmentShape::Hold) {
            // The held value lasts to one tick before the next point.
            out.push((Tick(tb.0 - 1), va, i));
            continue;
        }
        let (fa, fb) = (frame(ta), frame(tb));
        let span = fb - fa;
        if span <= 0.0 {
            continue;
        }
        let mut last = ta.0;
        for x in shape.bake_xs(tol) {
            let t = tempo.seconds_to_tick((fa + x * span) / rate);
            if t.0 <= last || t.0 >= tb.0 {
                continue;
            }
            // The curve's height at the frame this tick really stands for.
            let at = ((frame(t) - fa) / span).clamp(0.0, 1.0);
            out.push((t, interpolate(shape, at, va, vb), i));
            last = t.0;
        }
    }
    out
}

/// The straight points that play within `tol` (0 to 1 range) of the shaped
/// curve `points`, measured in frames. Straight segments pass through. A
/// curved segment gains interior points; a hold gains one a tick before the
/// next point.
pub(crate) fn bake_automation(
    points: &[(Tick, f64, SegmentShape)],
    tempo: &TempoMap,
    sample_rate: f64,
    tol: f64,
) -> Vec<(Tick, f64)> {
    bake_indexed(points, tempo, sample_rate, tol)
        .into_iter()
        .map(|(t, v, _)| (t, v))
        .collect()
}

/// The tempo points with each curved segment as straight ramps within
/// `tol_bpm`: tick, BPM (to the milli-BPM the map holds) and whether it ramps.
pub(crate) fn bake_tempo(map: &TempoMap, tol_bpm: f64) -> Vec<(Tick, f64, bool)> {
    let pts: Vec<_> = map.points().iter().copied().collect();
    let mut out = Vec::with_capacity(pts.len());
    for (i, p) in pts.iter().enumerate() {
        out.push((p.tick, p.bpm.as_f64(), p.ramps()));
        let Some(q) = pts.get(i + 1) else { continue };
        let (b0, b1) = (p.bpm.as_f64(), q.bpm.as_f64());
        let len = q.tick.0.saturating_sub(p.tick.0);
        if p.shape.is_straight() || !p.ramps() || b0 == b1 || len < 2 {
            continue;
        }
        let mut last = p.tick.0;
        for x in p.shape.bake_xs(tol_bpm / (b1 - b0).abs()) {
            let t = p.tick.0.saturating_add((x * len as f64).round() as i64);
            if t <= last || t >= q.tick.0 {
                continue;
            }
            let at = (t - p.tick.0) as f64 / len as f64;
            let milli = (b0 + (b1 - b0) * p.shape.apply(at)) * 1000.0;
            let bpm = Bpm(milli.round().clamp(0.0, f64::from(u32::MAX)) as u32);
            out.push((Tick(t), bpm.as_f64(), true));
            last = t;
        }
    }
    out
}
