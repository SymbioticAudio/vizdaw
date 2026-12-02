//! The project's tempo and meter maps, from those of the stems' MIDI files.
//! The audio is never stretched: the tempo map follows it, and the whole song
//! moves later by a few beats so that its first downbeat is on a bar line.
//!
//! The maps come from files that can't be trusted, so every pass here is
//! bounded and tick arithmetic saturates.

use std::collections::HashMap;

use core_model::meter::{Meter, MeterEntry, MeterMap};
use core_model::tempo::{Bpm, TempoMap, TempoPoint};
use core_model::time::{PPQ, Tick};

use super::Role;

/// The furthest a smoothed beat may be from the original, in seconds.
pub const GRID_LIMIT: f64 = 0.010;
/// What the fit aims for, in seconds; the rest is left for BPM rounding.
pub const FIT_LIMIT: f64 = 0.008;
/// The longest song that is smoothed, in beats.
pub const MAX_BEATS: usize = 100_000;
/// How many beats in a row may fail to take a chord further before the search
/// for a longer one stops (and then as many again as the chord has). It keeps
/// the fit linear in the beats; a song shorter than this is searched whole.
const SEARCH_AHEAD: usize = 1024;

/// One MIDI file's tempo map.
#[derive(Debug, Clone, Copy)]
pub struct MapOf<'a> {
    /// What the file's stem is.
    pub role: Role,
    /// Its map; `None` when the file gave no tempo.
    pub tempo: Option<&'a TempoMap>,
}

/// A tempo map for the project.
#[derive(Debug, Clone, PartialEq)]
pub struct Grid {
    /// The map.
    pub tempo: TempoMap,
    /// The lowest tempo to show, in BPM; a lone outlier beat is not counted.
    pub low: f64,
    /// The highest, likewise.
    pub high: f64,
}

/// The index of the file whose map is used, and those that differ from it, a
/// file with no tempo among them. `None`: no file has a tempo. Maps are the
/// same when equal point for point. If they all are, the first is used; else
/// the drums', else the commonest, the first on a tie.
pub fn choose(maps: &[MapOf]) -> Option<(usize, Vec<usize>)> {
    // Every map in a number of its own kind: hashing reads each only once or
    // twice, where comparing pairs would read it for every other file.
    let mut kinds: HashMap<Vec<(Tick, Bpm, bool)>, usize> = HashMap::new();
    // For each kind, its first file and how many files have it.
    let mut found: Vec<(usize, usize)> = Vec::new();
    let mut kind_of: Vec<Option<usize>> = Vec::with_capacity(maps.len());
    for (i, m) in maps.iter().enumerate() {
        let kind = m.tempo.map(|t| {
            let points = t.points().iter().map(|p| (p.tick, p.bpm, p.ramp));
            *kinds.entry(points.collect()).or_insert_with(|| {
                found.push((i, 0));
                found.len() - 1
            })
        });
        if let Some((_, count)) = kind.and_then(|k| found.get_mut(k)) {
            *count += 1;
        }
        kind_of.push(kind);
    }
    let drums = maps
        .iter()
        .position(|m| m.role == Role::Drums && m.tempo.is_some());
    let used = match drums {
        Some(d) if found.len() > 1 => d,
        _ => {
            let most = found.iter().map(|(_, count)| *count).max()?;
            found.iter().find(|(_, count)| *count == most)?.0
        }
    };
    let kind = kind_of.get(used).copied()?;
    let others = kind_of
        .iter()
        .enumerate()
        .filter(|(_, k)| **k != kind)
        .map(|(i, _)| i);
    Some((used, others.collect()))
}

/// The first beat at or after `end`, counted from tick 0.
fn beats_to(beat_ticks: i64, end: Tick) -> u64 {
    end.0
        .max(0)
        .unsigned_abs()
        .div_ceil(beat_ticks.max(1).unsigned_abs())
}

/// The tick of `beat`.
fn beat_tick(beat: usize, beat_ticks: i64) -> i64 {
    i64::try_from(beat)
        .unwrap_or(i64::MAX)
        .saturating_mul(beat_ticks.max(1))
}

/// Seconds of beats 0..=n, from tick 0, where n is the first beat at or after
/// `end`, or [`MAX_BEATS`] if that is sooner.
pub fn beat_times(map: &TempoMap, beat_ticks: i64, end: Tick) -> Vec<f64> {
    let n = usize::try_from(beats_to(beat_ticks, end)).map_or(MAX_BEATS, |n| n.min(MAX_BEATS));
    let clock = map.clock();
    (0..=n)
        .map(|i| clock.tick_to_seconds(Tick(beat_tick(i, beat_ticks))))
        .collect()
}

/// Beats `from` to `to` at one tempo.
struct Segment {
    from: usize,
    to: usize,
    bpm: Bpm,
}

/// How many beats on from `start` the furthest chord goes that passes within
/// [`FIT_LIMIT`] of every beat between; at least one. `later` is the times of
/// the beats after `start`. See [`SEARCH_AHEAD`] for how many it looks at.
fn reach(start: f64, later: impl Iterator<Item = f64>) -> usize {
    let mut best = 1;
    let (mut lo, mut hi) = (f64::NEG_INFINITY, f64::INFINITY);
    for (n, at) in (1..).zip(later) {
        if n - best > SEARCH_AHEAD + best {
            break;
        }
        let (rise, beats) = (at - start, n as f64);
        if (lo..=hi).contains(&(rise / beats)) {
            best = n;
        }
        lo = lo.max((rise - FIT_LIMIT) / beats);
        hi = hi.min((rise + FIT_LIMIT) / beats);
        if lo > hi {
            break;
        }
    }
    best
}

/// The beat times `t` as a few segments of one tempo each. Each segment makes
/// up for the BPM rounding of those before it, so that never adds up.
fn fit(t: &[f64], beat_ticks: i64) -> Vec<Segment> {
    let quarters = beat_ticks.max(1) as f64 / PPQ as f64;
    let mut out = Vec::new();
    let (mut a, mut now) = (0, 0.0);
    while a + 1 < t.len() {
        let start = t.get(a).copied().unwrap_or_default();
        let to = a + reach(start, t.iter().skip(a + 1).copied());
        let len = (to - a) as f64 * quarters;
        let secs = t.get(to).copied().unwrap_or_default() - now;
        // The cast saturates, so any result ends up in range.
        let milli = (60_000.0 * len / secs).round() as u32;
        let bpm = Bpm(milli).clamp(Bpm::MIN, Bpm::MAX);
        out.push(Segment { from: a, to, bpm });
        now += 60.0 * len / bpm.as_f64();
        a = to;
    }
    out
}

/// A map of these points, less those that change nothing and those that
/// saturated onto the tick before. `None` if they don't make a map.
fn map_of(points: impl Iterator<Item = TempoPoint>) -> Option<TempoMap> {
    let mut kept: Vec<TempoPoint> = Vec::new();
    for p in points {
        let idle = kept
            .last()
            .is_some_and(|l| p.tick <= l.tick || (l.bpm == p.bpm && !l.ramp && !p.ramp));
        if !idle {
            kept.push(p);
        }
    }
    TempoMap::new(kept).ok()
}

/// The lowest and the highest of these tempos, or `one` twice if there are none.
fn range(bpms: impl Iterator<Item = Bpm>, one: Bpm) -> (f64, f64) {
    let (low, high) = bpms.fold(
        (None, None),
        |(low, high): (Option<Bpm>, Option<Bpm>), b| {
            (
                Some(low.map_or(b, |l| l.min(b))),
                Some(high.map_or(b, |h| h.max(b))),
            )
        },
    );
    (low.unwrap_or(one).as_f64(), high.unwrap_or(one).as_f64())
}

/// `raw` smoothed and moved later by `shift` beats. Every beat stays within
/// [`GRID_LIMIT`] of where `raw` has it, counted from the audio's start at
/// beat `shift`. A map that can't be smoothed so is only moved.
pub fn smooth(raw: &TempoMap, beat_ticks: i64, end: Tick, shift: u32) -> Grid {
    let first = raw.points().front().map_or(Bpm::whole(120), |p| p.bpm);
    let t = beat_times(raw, beat_ticks, end);
    let segments = fit(&t, beat_ticks);
    // An outlier beat is a segment of its own, and has no say in what is shown
    // or in the lead-in, unless there is nothing else.
    let long = |s: &&Segment| s.to - s.from >= 2;
    let Some(lead) = segments.iter().find(long).or_else(|| segments.first()) else {
        return Grid {
            tempo: TempoMap::constant(first).unwrap_or_default(),
            low: first.as_f64(),
            high: first.as_f64(),
        };
    };
    let still = |tick: i64, bpm: Bpm| TempoPoint {
        tick: Tick(tick),
        bpm,
        ramp: false,
    };
    let start = beat_tick(usize::try_from(shift).unwrap_or(usize::MAX), beat_ticks);
    // What plays before the audio starts.
    let lead_in = (start > 0).then(|| still(0, lead.bpm));

    if beats_to(beat_ticks, end) <= MAX_BEATS as u64 {
        let points = segments
            .iter()
            .map(|s| still(start.saturating_add(beat_tick(s.from, beat_ticks)), s.bpm));
        let tempo = map_of(lead_in.into_iter().chain(points))
            .filter(|m| max_error(raw, m, beat_ticks, end, shift) <= GRID_LIMIT);
        if let Some(tempo) = tempo {
            let any = segments.iter().any(|s| long(&s));
            let shown = segments.iter().filter(|s| !any || long(s)).map(|s| s.bpm);
            let (low, high) = range(shown, lead.bpm);
            return Grid { tempo, low, high };
        }
    }

    let points = raw.points().iter().map(|p| TempoPoint {
        tick: Tick(p.tick.0.saturating_add(start)),
        ..*p
    });
    let shown = raw.points().iter().take_while(|p| p.tick < end);
    let (low, high) = range(shown.map(|p| p.bpm), first);
    Grid {
        tempo: map_of(lead_in.into_iter().chain(points)).unwrap_or_default(),
        low,
        high,
    }
}

/// The largest |`grid` − `raw`| in seconds over every beat to `end` (or the
/// first [`MAX_BEATS`]), with the audio starting at beat `shift` of `grid`.
pub fn max_error(raw: &TempoMap, grid: &TempoMap, beat_ticks: i64, end: Tick, shift: u32) -> f64 {
    let start = beat_tick(usize::try_from(shift).unwrap_or(usize::MAX), beat_ticks);
    let clock = grid.clock();
    let audio = clock.tick_to_seconds(Tick(start));
    beat_times(raw, beat_ticks, end)
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let tick = start.saturating_add(beat_tick(i, beat_ticks));
            (clock.tick_to_seconds(Tick(tick)) - audio - t).abs()
        })
        .fold(0.0, f64::max)
}

/// Beats to move the song by so that `downbeat`, counted from 0, is on a bar
/// line: 0 to one less than the beats in a bar.
pub fn shift_for(downbeat: u32, meter: Meter) -> u32 {
    let bar = u32::from(meter.num.max(1));
    (bar - downbeat % bar) % bar
}

/// `map` moved by `shift` beats of its first meter, which starts at tick 0
/// whatever the shift; and how many later changes had to go because they were
/// no longer on a bar line.
pub fn shift_meter(map: &MeterMap, shift: u32) -> (MeterMap, u32) {
    let mut kept: Vec<MeterEntry> = Vec::with_capacity(map.entries().len());
    let mut gone = 0;
    let mut by = 0;
    for e in map.entries() {
        let Some(last) = kept.last() else {
            by = i64::from(shift).saturating_mul(e.meter.beat_ticks());
            kept.push(*e);
            continue;
        };
        let tick = e.tick.0.checked_add(by).filter(|t| {
            let since = t.saturating_sub(last.tick.0);
            since > 0 && since % last.meter.bar_ticks().max(1) == 0
        });
        match tick {
            Some(tick) => kept.push(MeterEntry {
                tick: Tick(tick),
                ..*e
            }),
            None => gone += 1,
        }
    }
    (MeterMap::new(kept).unwrap_or_default(), gone)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On these beats no chord from any fifth one gets further than a few
    /// beats, yet some line from it passes within the limit of every later
    /// beat. A search for a longer chord would go to the song's end each time.
    #[test]
    fn the_search_is_linear_in_the_beats() {
        let periods = 8_000u32;
        let fall = 0.0054 / f64::from(periods);
        let mut t = vec![0.0];
        for i in 0..periods {
            let x = -fall * f64::from(i);
            let high = x + 0.008 - fall / 10.0;
            for off in [high, high, x - 0.0025, x - 0.0025, x - fall] {
                t.push(t.len() as f64 * 0.07 + off);
            }
        }
        let (mut a, mut looked) = (0, 0);
        while a + 1 < t.len() {
            let later = t[a + 1..].iter().copied().inspect(|_| looked += 1);
            a += reach(t[a], later);
        }
        // Without the bound, 80 million.
        let most = t.len() * (SEARCH_AHEAD + 3);
        println!("{looked} of at most {most}");
        assert!(looked <= most, "{looked} > {most}");
    }
}
