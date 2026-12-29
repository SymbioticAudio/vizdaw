//! The looper's beats, length rounding and meeting points (looper plan
//! Task 1).

use core_dsp::looper::{Grid, LengthSpec, Unit, meet_beats, round_start, rounded_beats};

/// 120 BPM at 48 kHz.
const BEAT: u64 = 24_000;

fn grid(quarters_per_beat: f64, beats_per_bar: u16) -> Grid {
    Grid {
        bpm: 120.0,
        sample_rate: 48_000.0,
        quarters_per_beat,
        beats_per_bar,
    }
}

fn auto(unit: Unit) -> LengthSpec {
    LengthSpec { unit, count: 0 }
}

fn fixed(unit: Unit, count: u16) -> LengthSpec {
    LengthSpec { unit, count }
}

#[test]
fn a_beat_is_the_meters_denominator() {
    assert_eq!(grid(1.0, 4).frames_per_beat(), 24_000.0);
    // 6/8: the beat is an eighth note.
    let g68 = grid(0.5, 6);
    assert_eq!(g68.frames_per_beat(), 12_000.0);
    assert_eq!(rounded_beats(auto(Unit::Beats), BEAT * 3, &g68), Some(6));
    assert_eq!(rounded_beats(auto(Unit::Bars), BEAT * 6, &g68), Some(12));
}

#[test]
fn auto_rounds_to_the_nearest_unit() {
    let (g44, g34) = (grid(1.0, 4), grid(1.0, 3));
    let beats = auto(Unit::Beats);
    let bars = auto(Unit::Bars);
    // Late, early, and never nothing.
    assert_eq!(rounded_beats(beats, BEAT * 6 + 900, &g44), Some(6));
    assert_eq!(rounded_beats(beats, BEAT * 6 - 900, &g44), Some(6));
    assert_eq!(rounded_beats(beats, 100, &g44), Some(1));
    assert_eq!(rounded_beats(bars, 100, &g44), Some(4));
    assert_eq!(rounded_beats(bars, BEAT * 9, &g44), Some(8));
    assert_eq!(rounded_beats(bars, BEAT * 9, &g34), Some(9));
    assert_eq!(rounded_beats(auto(Unit::Free), 77_777, &g44), None);
    assert_eq!(rounded_beats(fixed(Unit::Free, 3), 77_777, &g44), None);
}

#[test]
fn a_set_count_caps_the_rounded_length() {
    let g44 = grid(1.0, 4);
    let two_bars = fixed(Unit::Bars, 2);
    // Pressed before the set end: the nearest bar.
    assert_eq!(rounded_beats(two_bars, BEAT * 3, &g44), Some(4));
    assert_eq!(rounded_beats(two_bars, BEAT * 15 / 2, &g44), Some(8));
    assert_eq!(rounded_beats(two_bars, BEAT * 20, &g44), Some(8));
    let six = fixed(Unit::Beats, 6);
    assert_eq!(rounded_beats(six, 100, &g44), Some(1));
    assert_eq!(rounded_beats(six, BEAT * 4 + 900, &g44), Some(4));
    assert_eq!(rounded_beats(six, BEAT * 20, &g44), Some(6));
}

#[test]
fn round_starts_never_drift() {
    let g = Grid {
        bpm: 97.0,
        sample_rate: 44_100.0,
        quarters_per_beat: 1.0,
        beats_per_bar: 7,
    };
    let exact = g.frames_per_beat() * 7.0;
    let (short, long) = (exact.floor() as u64, exact.ceil() as u64);
    let mut previous = round_start(0, exact);
    assert_eq!(previous, 0);
    for k in 1..100_000_u64 {
        let start = round_start(k, exact);
        assert!((start as f64 - k as f64 * exact).abs() <= 0.5, "round {k}");
        let len = start - previous;
        assert!(len == short || len == long, "round {k}: {len}");
        previous = start;
    }
}

#[test]
fn loops_meet_at_the_least_common_multiple() {
    assert_eq!(meet_beats(Some(4), Some(6)), Some(12));
    assert_eq!(meet_beats(Some(6), Some(4)), Some(12));
    assert_eq!(meet_beats(Some(8), Some(8)), Some(8));
    assert_eq!(meet_beats(Some(4), None), None);
    assert_eq!(meet_beats(None, Some(4)), None);
    assert_eq!(meet_beats(Some(0), Some(4)), None);
    assert_eq!(meet_beats(Some(4), Some(0)), None);
    assert_eq!(meet_beats(Some(0), Some(0)), None);
    // Too long to count.
    assert_eq!(meet_beats(Some(u32::MAX), Some(u32::MAX - 1)), None);
    assert_eq!(meet_beats(Some(u32::MAX), Some(u32::MAX)), Some(u32::MAX));
}

#[test]
fn a_hostile_grid_gives_no_length() {
    let good = grid(1.0, 4);
    let bad = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, -1.0];
    for value in bad {
        for g in [
            Grid { bpm: value, ..good },
            Grid {
                sample_rate: value,
                ..good
            },
            Grid {
                quarters_per_beat: value,
                ..good
            },
        ] {
            assert_eq!(g.frames_per_beat(), 0.0, "{g:?}");
            for unit in [Unit::Bars, Unit::Beats, Unit::Free] {
                assert_eq!(rounded_beats(auto(unit), BEAT, &g), None, "{g:?}");
            }
        }
    }
    // Finite inputs whose beat is too long to hold.
    let slow = Grid {
        bpm: f64::MIN_POSITIVE,
        sample_rate: f64::MAX,
        ..good
    };
    assert_eq!(slow.frames_per_beat(), 0.0);
    assert_eq!(rounded_beats(auto(Unit::Beats), BEAT, &slow), None);
    // No bar without beats in it; beats still count.
    let no_bar = grid(1.0, 0);
    assert_eq!(rounded_beats(auto(Unit::Bars), BEAT, &no_bar), None);
    assert_eq!(rounded_beats(auto(Unit::Beats), BEAT, &no_bar), Some(1));
    // A length past `u32` stops at its end.
    assert_eq!(
        rounded_beats(auto(Unit::Bars), u64::MAX, &good),
        Some(u32::MAX)
    );
}
