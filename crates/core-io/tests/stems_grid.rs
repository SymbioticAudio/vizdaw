//! The stems import's tempo map: choosing, smoothing and moving it (stems
//! import, Task 2).

use std::time::{Duration, Instant};

use core_io::stems::{
    GRID_LIMIT, Grid, MAX_BEATS, MapOf, Role, beat_times, choose, max_error, shift_for,
    shift_meter, smooth,
};
use core_model::meter::{KeySig, Meter, MeterEntry, MeterMap};
use core_model::tempo::{Bpm, TempoMap, TempoPoint};
use core_model::time::{PPQ, Tick};

const FOUR_FOUR: Meter = Meter { num: 4, den: 4 };
const THREE_FOUR: Meter = Meter { num: 3, den: 4 };

fn point(tick: i64, milli: u32, ramp: bool) -> TempoPoint {
    if ramp {
        TempoPoint::straight(Tick(tick), Bpm(milli))
    } else {
        TempoPoint::hold(Tick(tick), Bpm(milli))
    }
}

/// One point per quarter note, in milli-BPM.
fn per_beat_milli(bpms: &[u32]) -> TempoMap {
    let points = bpms.iter().zip(0..).map(|(b, i)| point(i * PPQ, *b, false));
    TempoMap::new(points.collect()).unwrap()
}

/// One point per quarter note.
fn per_beat(bpms: &[f64]) -> TempoMap {
    let milli: Vec<u32> = bpms.iter().map(|b| (b * 1000.0).round() as u32).collect();
    per_beat_milli(&milli)
}

fn ticks(m: &TempoMap) -> Vec<i64> {
    m.points().iter().map(|p| p.tick.0).collect()
}

fn bpms(m: &TempoMap) -> Vec<u32> {
    m.points().iter().map(|p| p.bpm.0).collect()
}

/// The largest error over beats 0 to `n`, measured from `tick_to_seconds`
/// and not by the code under test.
fn measured(raw: &TempoMap, g: &Grid, n: i64, shift: u32) -> f64 {
    let at = |b: i64| g.tempo.tick_to_seconds(Tick((b + i64::from(shift)) * PPQ));
    (0..=n)
        .map(|i| (at(i) - at(0) - raw.tick_to_seconds(Tick(i * PPQ))).abs())
        .fold(0.0, f64::max)
}

/// Like the measured sample: 399 beats, an outlier first.
fn song() -> Vec<f64> {
    let mut v = vec![151.3];
    v.extend(
        (1..399).map(|i| 132.8 + 2.1 * f64::from(i) / 398.0 + if i % 2 == 0 { 0.4 } else { -0.4 }),
    );
    v
}

#[test]
fn smoothing_stays_within_ten_ms_at_every_beat() {
    for shift in 0..4 {
        let raw = per_beat(&song());
        let g = smooth(&raw, PPQ, Tick(399 * PPQ), shift);
        let err = measured(&raw, &g, 399, shift);
        let count = g.tempo.points().len();
        println!("shift {shift}: {:.3} ms, {count} points", err * 1000.0);
        assert!(err <= 0.010, "shift {shift}: {err}");
        assert!(count <= 12, "{count}");
        assert!(g.low > 132.0 && g.high < 135.6, "{} {}", g.low, g.high);
        assert!(g.low < g.high);
        // The code's own measure agrees, and sees an error when there is one.
        let own = max_error(&raw, &g.tempo, PPQ, Tick(399 * PPQ), shift);
        assert!((own - err).abs() < 1e-9, "{own} {err}");
    }
    let (a, b) = (per_beat(&[120.0]), per_beat(&[60.0]));
    let err = max_error(&a, &b, PPQ, Tick(4 * PPQ), 1);
    assert!((err - 2.0).abs() < 1e-9, "{err}");
}

#[test]
fn an_outlier_first_beat_moves_nothing_after_it() {
    let mut v = vec![133.0; 200];
    v[0] = 151.3;
    let g = smooth(&per_beat(&v), PPQ, Tick(200 * PPQ), 3);
    // The lead-in, the outlier, the rest.
    assert_eq!(ticks(&g.tempo), [0, 3 * PPQ, 4 * PPQ]);
    assert_eq!(bpms(&g.tempo), [133_000, 151_300, 133_000]);
    // The outlier is not in the range that is shown.
    assert_eq!((g.low, g.high), (133.0, 133.0));
}

#[test]
fn a_steady_map_is_one_point() {
    // Equal neighbours merge, and so does the lead-in.
    for raw in [per_beat(&[120.0]), per_beat(&[120.0; 50])] {
        for shift in [0, 2] {
            let g = smooth(&raw, PPQ, Tick(50 * PPQ), shift);
            assert_eq!(ticks(&g.tempo), [0]);
            assert_eq!(bpms(&g.tempo), [120_000]);
            assert_eq!((g.low, g.high), (120.0, 120.0));
        }
    }
}

#[test]
fn a_wild_map_still_holds_the_limit() {
    let v: Vec<f64> = (0..300)
        .map(|i| if i % 2 == 0 { 60.0 } else { 200.0 })
        .collect();
    let raw = per_beat(&v);
    for shift in 0..4 {
        let g = smooth(&raw, PPQ, Tick(300 * PPQ), shift);
        assert!(max_error(&raw, &g.tempo, PPQ, Tick(300 * PPQ), shift) <= GRID_LIMIT);
        assert!(measured(&raw, &g, 300, shift) <= 0.010);
        // No segment has two beats, so the range is over all of them.
        assert_eq!((g.low, g.high), (60.0, 200.0));
    }
}

#[test]
fn a_long_song_does_not_drift() {
    let raw = per_beat(&vec![133.337; 4000]);
    for shift in [0, 3] {
        let g = smooth(&raw, PPQ, Tick(4000 * PPQ), shift);
        assert!(measured(&raw, &g, 4000, shift) <= 0.010);
        assert_eq!(bpms(&g.tempo), [133_337]);
    }
}

#[test]
fn rounding_the_tempo_never_adds_up() {
    // Four times twelve slow beats and twelve faster ones, each at an average
    // that rounds by half of 1/1000 BPM: up to 3.6 ms in the slow ones. If each
    // segment did not make up for the last, the limit would be passed and the
    // raw map's 96 points used.
    let v: Vec<u32> = (0..96)
        .map(|i| if i / 12 % 2 == 0 { 10_000 } else { 20_000 } + i % 2)
        .collect();
    let raw = per_beat_milli(&v);
    let g = smooth(&raw, PPQ, Tick(96 * PPQ), 0);
    assert!(measured(&raw, &g, 96, 0) <= 0.010);
    assert_eq!(g.tempo.points().len(), 8);
}

#[test]
fn a_map_the_fit_cannot_hold_is_kept_as_it_is() {
    // The average, 5.0005 BPM, is not a whole 1/1000 BPM: rounding it is out
    // by 1.2 ms at every beat, so the raw map is used.
    let v: Vec<u32> = (0..60).map(|i| 5_000 + i % 2).collect();
    let raw = per_beat_milli(&v);
    let g = smooth(&raw, PPQ, Tick(60 * PPQ), 0);
    assert_eq!(g.tempo, raw);
    assert_eq!((g.low, g.high), (5.0, 5.001));
    let g = smooth(&raw, PPQ, Tick(60 * PPQ), 2);
    assert!(measured(&raw, &g, 60, 2) < 1e-6);
    assert_eq!(*ticks(&g.tempo).last().unwrap(), 61 * PPQ);
    // Only the points before the end are in the range.
    let mut v = v;
    v.push(200_000);
    let g = smooth(&per_beat_milli(&v), PPQ, Tick(60 * PPQ), 0);
    assert_eq!((g.low, g.high), (5.0, 5.001));
    assert_eq!(g.tempo.points().len(), 61);
}

#[test]
fn beat_times_reach_the_end() {
    let raw = per_beat(&[60.0, 120.0]);
    assert_eq!(beat_times(&raw, PPQ, Tick(0)), [0.0]);
    assert_eq!(beat_times(&raw, PPQ, Tick(-5)), [0.0]);
    assert_eq!(beat_times(&raw, PPQ, Tick(2 * PPQ)), [0.0, 1.0, 1.5]);
    assert_eq!(
        beat_times(&raw, PPQ, Tick(2 * PPQ + 1)),
        [0.0, 1.0, 1.5, 2.0]
    );
    assert_eq!(beat_times(&raw, PPQ / 2, Tick(PPQ)), [0.0, 0.5, 1.0]);
}

/// A map on which no chord from a fifth of the beats gets further than a few
/// beats, yet some line from each passes within the limit of every later
/// beat. A search for a longer chord would go to the song's end each time:
/// 10^9 steps for 20 000 periods of five beats.
fn slow_to_fit(periods: u32) -> TempoMap {
    let fall = 0.0054 / f64::from(periods);
    let beat = 60.0 / 840.0;
    let mut at = 0.0;
    let mut v = Vec::new();
    for i in 0..periods {
        let x = -fall * f64::from(i);
        let high = x + 0.008 - fall / 10.0;
        // How far each beat is from a steady one, in seconds.
        for (j, off) in (1..).zip([high, high, x - 0.0025, x - 0.0025, x - fall]) {
            let want = beat * f64::from(5 * i + j) + off;
            let milli = (60_000.0 / (want - at)).round();
            at += 60_000.0 / milli;
            v.push(milli as u32);
        }
    }
    per_beat_milli(&v)
}

#[test]
fn odd_maps_never_panic() {
    let ramps = |step: i64, n: i64| {
        let points =
            (0..n).map(|i| point(i * step, if i % 2 == 0 { 5_000 } else { 999_000 }, true));
        TempoMap::new(points.collect()).unwrap()
    };
    let per_tick = |n: i64| {
        let points = (0..n).map(|i| point(i, 60_000 + (i as u32 * 7919) % 90_000, false));
        TempoMap::new(points.collect()).unwrap()
    };
    let noisy: Vec<f64> = (0..20_000u32)
        .map(|i| 120.0 + f64::from((i * 7919) % 2600) / 1000.0)
        .collect();
    let far = TempoMap::new(vec![
        point(0, 5_000, true),
        point(i64::MAX - 1, 999_000, true),
        point(i64::MAX, 5_000, false),
    ])
    .unwrap();
    let maps = [
        ("one point", per_beat(&[97.5])),
        ("a point per tick", per_tick(5_000)),
        ("50 000 points", per_tick(50_000)),
        ("20 000 beats", per_beat(&noisy)),
        ("ramps", ramps(PPQ * 3 / 2, 5_000)),
        ("ramps per tick", ramps(1, 5_000)),
        ("a point at the last tick", far),
        ("slow to fit", slow_to_fit(19_999)),
    ];
    let longest = MAX_BEATS as i64 * PPQ;
    let mut slowest = Duration::ZERO;
    for (name, raw) in &maps {
        for end in [i64::MIN, 1, 20_000 * PPQ, longest, i64::MAX] {
            for (beat_ticks, shift) in [
                (PPQ, 3),
                (PPQ / 16, 254),
                (i64::MIN, 1),
                (i64::MAX, u32::MAX),
            ] {
                let started = Instant::now();
                let g = smooth(raw, beat_ticks, Tick(end), shift);
                let err = max_error(raw, &g.tempo, beat_ticks, Tick(end), shift);
                let took = started.elapsed();
                slowest = slowest.max(took);
                let what = format!("{name}, end {end}, beat {beat_ticks}, shift {shift}");
                // Generous, for a loaded machine. `grid.rs`'s own test counts the
                // steps of the search.
                assert!(took < Duration::from_secs(10), "{what}: {took:?}");
                assert!(g.tempo.check().is_ok(), "{what}");
                assert!(g.low <= g.high && g.low >= 5.0 && g.high <= 999.0, "{what}");
                assert!(beat_times(raw, beat_ticks, Tick(end)).len() <= MAX_BEATS + 1);
                if beat_ticks > 0 && beat_ticks < i64::MAX && (0..=longest).contains(&end) {
                    assert!(err <= GRID_LIMIT, "{what}: {err}");
                }
            }
        }
    }
    println!("slowest: {slowest:?}");
    // An empty song keeps the map's first tempo alone.
    let g = smooth(&per_beat(&[97.5, 130.0]), PPQ, Tick(0), 3);
    assert_eq!((ticks(&g.tempo), bpms(&g.tempo)), (vec![0], vec![97_500]));
    assert_eq!((g.low, g.high), (97.5, 97.5));
    // Too many beats: the raw map, moved, with its lead-in.
    let raw = per_beat(&[100.0, 100.1, 140.0]);
    let g = smooth(&raw, PPQ, Tick(longest + 1), 2);
    assert_eq!(ticks(&g.tempo), [0, 2 * PPQ, 3 * PPQ, 4 * PPQ]);
    assert_eq!(bpms(&g.tempo), [100_050, 100_000, 100_100, 140_000]);
    assert_eq!((g.low, g.high), (100.0, 140.0));
}

#[test]
fn choosing_a_map() {
    let (a, b, c) = (per_beat(&[120.0]), per_beat(&[121.0]), per_beat(&[122.0]));
    let of = |files: &[(Role, Option<&TempoMap>)]| {
        let maps: Vec<MapOf> = files
            .iter()
            .map(|(role, tempo)| MapOf {
                role: *role,
                tempo: *tempo,
            })
            .collect();
        choose(&maps)
    };
    use Role::{Bass, Drums, Guitar, Synths, Vocals};
    let (a, b, c) = (Some(&a), Some(&b), Some(&c));
    // All equal: the first, whatever its role.
    assert_eq!(of(&[(Vocals, a), (Drums, a), (Bass, a)]), Some((0, vec![])));
    // The drums differ: theirs, against a majority.
    assert_eq!(
        of(&[(Vocals, a), (Drums, b), (Bass, a), (Synths, b)]),
        Some((1, vec![0, 2]))
    );
    // No drums: the commonest.
    assert_eq!(
        of(&[(Vocals, a), (Bass, b), (Guitar, b), (Synths, c)]),
        Some((1, vec![0, 3]))
    );
    // A tie: the first.
    assert_eq!(
        of(&[(Vocals, c), (Bass, b), (Guitar, b), (Synths, c)]),
        Some((0, vec![1, 2]))
    );
    // Drums with no tempo have no say, and are listed.
    assert_eq!(
        of(&[(Drums, None), (Vocals, a), (Bass, b), (Guitar, b)]),
        Some((2, vec![0, 1]))
    );
    // One file with no tempo: listed, and the rest agree.
    assert_eq!(
        of(&[(Vocals, None), (Bass, a), (Drums, a)]),
        Some((1, vec![0]))
    );
    assert_eq!(of(&[(Drums, None), (Bass, None)]), None);
    assert_eq!(of(&[]), None);
}

#[test]
fn the_shift_puts_the_downbeat_on_a_bar() {
    assert_eq!(shift_for(17, FOUR_FOUR), 3);
    for d in 0..8 {
        assert_eq!((d + shift_for(d, FOUR_FOUR)) % 4, 0);
        assert!(shift_for(d, FOUR_FOUR) < 4);
    }
    assert_eq!(shift_for(1, THREE_FOUR), 2);
    assert_eq!(shift_for(u32::MAX, Meter { num: 255, den: 4 }), 0);
    assert_eq!(shift_for(5, Meter { num: 0, den: 4 }), 0);
}

#[test]
fn a_meter_change_off_the_bar_goes() {
    let entry = |tick: i64, meter: Meter| MeterEntry {
        tick: Tick(tick),
        meter,
        key: KeySig::default(),
    };
    let map = |e: &[MeterEntry]| MeterMap::new(e.to_vec()).unwrap();
    let raw = map(&[entry(0, FOUR_FOUR), entry(8 * PPQ, THREE_FOUR)]);
    assert_eq!(shift_meter(&raw, 0), (raw.clone(), 0));
    assert_eq!(shift_meter(&raw, 1), (map(&[entry(0, FOUR_FOUR)]), 1));
    let moved = map(&[entry(0, FOUR_FOUR), entry(12 * PPQ, THREE_FOUR)]);
    assert_eq!(shift_meter(&raw, 4), (moved, 0));
    // Each change is held against the last one kept.
    let raw = map(&[
        entry(0, FOUR_FOUR),
        entry(8 * PPQ, THREE_FOUR),
        entry(11 * PPQ, FOUR_FOUR),
        entry(15 * PPQ, THREE_FOUR),
    ]);
    let kept = map(&[
        entry(0, FOUR_FOUR),
        entry(12 * PPQ, FOUR_FOUR),
        entry(16 * PPQ, THREE_FOUR),
    ]);
    assert_eq!(shift_meter(&raw, 1), (kept, 1));
    // A beat is the first meter's: an eighth note in 6/8.
    let six = Meter { num: 6, den: 8 };
    let raw = map(&[entry(0, six), entry(3 * PPQ, FOUR_FOUR)]);
    let moved = map(&[entry(0, six), entry(6 * PPQ, FOUR_FOUR)]);
    assert_eq!(shift_meter(&raw, 6), (moved, 0));
    // A change that would pass the last tick goes too.
    let last = i64::MAX - i64::MAX % (4 * PPQ);
    let raw = map(&[entry(0, FOUR_FOUR), entry(last, THREE_FOUR)]);
    assert_eq!(shift_meter(&raw, u32::MAX).1, 1);
}
