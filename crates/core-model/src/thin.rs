//! Thinning automation: which points a line can lose and still play the
//! same shape, within a tolerance. Written automation and the Thin
//! Automation command share it.

use crate::automation::{AutomationTarget, fader_db};
use crate::command::Report;
use crate::document::Document;
use crate::error::{ModelError, Result};
use crate::event::EventBody;
use crate::ids::{AnyId, EventId};
use crate::time::Tick;
use std::collections::{BTreeMap, BTreeSet};

/// The refusal when every point is needed.
pub const NOTHING_TO_THIN: &str = "There are no automation points to thin out at this setting.";

/// How closely thinned automation follows the original (plan 5e-1 Ruling
/// 12).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Thinning {
    /// The finest.
    Low,
    /// The spec's tolerances.
    #[default]
    Medium,
    /// The coarsest.
    High,
}

impl Thinning {
    /// Ruling 12: 0.04/0.1/0.2 dB for fader and send targets,
    /// 0.001/0.0025/0.005 otherwise.
    pub fn tolerance(self, target: AutomationTarget) -> f64 {
        match (self, is_db(target)) {
            (Thinning::Low, true) => 0.04,
            (Thinning::Medium, true) => 0.1,
            (Thinning::High, true) => 0.2,
            (Thinning::Low, false) => 0.001,
            (Thinning::Medium, false) => 0.0025,
            (Thinning::High, false) => 0.005,
        }
    }
}

/// A level in dB (a fader, a VCA's included, or a send).
pub fn is_db(target: AutomationTarget) -> bool {
    matches!(
        target,
        AutomationTarget::StripFader(_)
            | AutomationTarget::SendLevel(..)
            | AutomationTarget::VcaFader(_)
    )
}

/// Which of `samples` (position, value) a line needs: Ramer–Douglas–Peucker
/// on vertical distance. The line is straight in the value, as playback's
/// is; the distance to it is in dB when `db` (normalised fader values).
/// When `stepped`, only a sample that repeats the one before goes. The
/// first and last always stay; on equal maximum distance the earliest index
/// splits; iterative, with an explicit stack.
pub fn keep(samples: &[(f64, f64)], tolerance: f64, db: bool, stepped: bool) -> Vec<bool> {
    let n = samples.len();
    if n <= 2 {
        return vec![true; n];
    }
    if stepped {
        let mut prev: Option<f64> = None;
        return samples
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let changed = prev.is_none_or(|p| p != s.1);
                prev = Some(s.1);
                changed || i + 1 == n
            })
            .collect();
    }
    let shown = |v: f64| if db { fader_db(v) } else { v };
    let at = |i: usize| samples.get(i).copied().unwrap_or((0.0, 0.0));
    let mut keep = vec![false; n];
    for i in [0, n - 1] {
        if let Some(k) = keep.get_mut(i) {
            *k = true;
        }
    }
    let mut stack: Vec<(usize, usize)> = vec![(0, n - 1)];
    while let Some((a, b)) = stack.pop() {
        if b <= a.saturating_add(1) {
            continue;
        }
        let ((xa, ya), (xb, yb)) = (at(a), at(b));
        let mut best: Option<(usize, f64)> = None;
        for i in a + 1..b {
            let (x, v) = at(i);
            let line = if xb > xa {
                ya + (yb - ya) * (x - xa) / (xb - xa)
            } else {
                ya
            };
            let d = (shown(v) - shown(line)).abs();
            // Strictly greater: the earliest of equal distances splits.
            if best.is_none_or(|(_, m)| d > m) {
                best = Some((i, d));
            }
        }
        if let Some((i, d)) = best
            && d > tolerance
        {
            if let Some(k) = keep.get_mut(i) {
                *k = true;
            }
            stack.push((i, b));
            stack.push((a, i));
        }
    }
    keep
}

/// One point of a target's line.
struct Point {
    id: EventId,
    tick: Tick,
    value: f64,
    straight: bool,
}

/// Removes those of `events` their targets' lines can lose. Every other
/// point stays and so do both ends of a segment that is not straight.
/// `stepped` names the targets that hold each value besides mute and solo
/// (a plug-in's own stepped parameters).
pub(crate) fn thin_events(
    d: &mut Document,
    events: &[EventId],
    thinning: Thinning,
    stepped: &BTreeSet<AutomationTarget>,
    r: &mut Report,
) -> Result<()> {
    let chosen: BTreeSet<EventId> = events.iter().copied().collect();
    let mut lines = BTreeSet::new();
    for id in &chosen {
        let (e, loc) = d.event(*id)?;
        if let EventBody::Automation { target, .. } = e.body {
            lines.insert((loc.seq, loc.lane, loc.take, target));
        }
    }
    let mut gone: Vec<EventId> = Vec::new();
    for ((seq, lane, take), targets) in by_take(lines) {
        let tempo = d.sequence(seq)?.tempo.clone();
        let mut points: BTreeMap<AutomationTarget, Vec<Point>> = BTreeMap::new();
        for t in d.lane(seq, lane)?.takes.iter().filter(|t| t.id == take) {
            for e in t.events.values() {
                // A muted point does not play, so it is not on the line.
                if let EventBody::Automation {
                    target,
                    value,
                    shape,
                } = e.body
                    && !e.mute
                    && targets.contains(&target)
                {
                    points.entry(target).or_default().push(Point {
                        id: e.id,
                        tick: e.tick,
                        value,
                        straight: shape.is_straight(),
                    });
                }
            }
        }
        for (target, points) in points {
            let steps = target.is_stepped() || stepped.contains(&target);
            if steps {
                // A repeat between two equal values says nothing, whether
                // the target holds its values or ramps.
                gone.extend(points.windows(3).filter_map(|w| match w {
                    [a, p, b] if a.value == p.value && p.value == b.value => {
                        chosen.contains(&p.id).then_some(p.id)
                    }
                    _ => None,
                }));
                continue;
            }
            // A velocity scale ramps in ticks; the rest ramp in time.
            let ticks = matches!(target, AutomationTarget::VelocityScale(_));
            let x = |t: Tick| {
                if ticks {
                    t.0 as f64
                } else {
                    tempo.tick_to_seconds(t)
                }
            };
            // A run ends at each point that must stay.
            let mut run: Vec<&Point> = Vec::new();
            let mut finish = |run: &mut Vec<&Point>| {
                let samples: Vec<(f64, f64)> = run.iter().map(|p| (x(p.tick), p.value)).collect();
                let kept = keep(&samples, thinning.tolerance(target), is_db(target), false);
                gone.extend(run.iter().zip(kept).filter(|(_, k)| !k).map(|(p, _)| p.id));
                run.clear();
            };
            let mut before = true;
            for p in &points {
                run.push(p);
                let curved = !(before && p.straight);
                if curved || !chosen.contains(&p.id) {
                    finish(&mut run);
                    run.push(p);
                }
                before = p.straight;
            }
            finish(&mut run);
        }
    }
    if gone.is_empty() {
        return Err(ModelError::invalid(NOTHING_TO_THIN));
    }
    for id in gone {
        d.remove_event(id)?;
        r.removed.push(AnyId::Event(id));
    }
    Ok(())
}

type TakeKey = (crate::ids::SeqId, crate::ids::LaneId, crate::ids::TakeId);

fn by_take(
    lines: BTreeSet<(
        crate::ids::SeqId,
        crate::ids::LaneId,
        crate::ids::TakeId,
        AutomationTarget,
    )>,
) -> BTreeMap<TakeKey, BTreeSet<AutomationTarget>> {
    let mut out: BTreeMap<TakeKey, BTreeSet<AutomationTarget>> = BTreeMap::new();
    for (seq, lane, take, target) in lines {
        out.entry((seq, lane, take)).or_default().insert(target);
    }
    out
}
