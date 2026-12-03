//! The stems import's downbeat guess (stems import, Task 3).

use core_io::stems::{Onset, guess};

fn on(beat: f64, pitch: u8, beats: f64) -> Onset {
    Onset { beat, pitch, beats }
}

/// From beat `first`: kick on 1 and 3, snare on 2 and 4, a new one-bar bass
/// note on each 1.
fn groove(first: u32, bars: u32) -> (Vec<Onset>, Vec<Onset>) {
    let (mut drums, mut bass) = (Vec::new(), Vec::new());
    for bar in 0..bars {
        let at = f64::from(first + bar * 4);
        drums.push(on(at, 36, 0.25));
        drums.push(on(at + 1.0, 38, 0.25));
        drums.push(on(at + 2.0, 36, 0.25));
        drums.push(on(at + 3.0, 38, 0.25));
        bass.push(on(at, if bar % 2 == 0 { 40 } else { 43 }, 4.0));
    }
    (drums, bass)
}

#[test]
fn finds_a_downbeat_at_any_phase() {
    for first in [0, 1, 2, 3, 17] {
        let (d, b) = groove(first, 16);
        assert_eq!(guess(&d, &b, 4), first, "first {first}");
    }
}

#[test]
fn bass_alone_and_drums_with_a_crash_are_enough() {
    for first in [0, 1, 2, 3, 17] {
        let (_, bass) = groove(first, 16);
        assert_eq!(guess(&[], &bass, 4), first, "bass only, first {first}");
        // Drums with no kick pattern to speak of: a crash opens each 4th bar.
        let drums: Vec<Onset> = (0..4)
            .map(|k| on(f64::from(first + k * 16), 49, 1.0))
            .collect();
        assert_eq!(guess(&drums, &[], 4), first, "crash only, first {first}");
        let ride_crash = [on(f64::from(first), 57, 1.0)];
        assert_eq!(guess(&ride_crash, &[], 4), first);
    }
}

#[test]
fn a_pickup_kick_does_not_win() {
    let (mut drums, bass) = groove(17, 16);
    drums.push(on(16.0, 36, 0.25));
    assert_eq!(guess(&drums, &bass, 4), 17);
}

#[test]
fn no_notes_is_beat_zero() {
    assert_eq!(guess(&[], &[], 4), 0);
}

#[test]
fn three_four() {
    // A bass note on every third beat from 2.
    let bass: Vec<Onset> = (0..16)
        .map(|k| on(f64::from(2 + k * 3), if k % 2 == 0 { 40 } else { 43 }, 3.0))
        .collect();
    assert_eq!(guess(&[], &bass, 3), 2);
}

#[test]
fn the_first_onset_is_the_first_that_counts() {
    // A stray off-beat note at 0.5 is ignored; the kick at 5 is first.
    let drums = [on(0.5, 36, 0.25), on(5.0, 36, 0.25), on(9.0, 36, 0.25)];
    // Phase 1 wins; first counting onset is beat 5, itself of phase 1.
    assert_eq!(guess(&drums, &[], 4), 5);
    // A note within 1/8 beat counts and rounds: 4.9 is beat 5.
    let near = [on(4.9, 36, 0.25), on(5.2, 36, 0.25)];
    assert_eq!(guess(&near, &[], 4), 5);
    // 0.2 is too far from a beat, so beat 0 is not the first onset.
    let far = [on(0.2, 36, 0.25), on(6.0, 36, 0.25)];
    assert_eq!(guess(&far, &[], 4), 6);
}

#[test]
fn a_snare_scores_against_its_phase() {
    // Kick on 5 and snare on 6, 7, 8 (phases 1, 2, 3, 0): phase 1 wins, and
    // a snare-only phase never does.
    let drums = [
        on(5.0, 36, 0.25),
        on(6.0, 38, 0.25),
        on(7.0, 40, 0.25),
        on(8.0, 38, 0.25),
    ];
    assert_eq!(guess(&drums, &[], 4), 5);
}

#[test]
fn a_tie_takes_the_lowest_phase() {
    // One kick on phase 1 and one on phase 3.
    let drums = [on(1.0, 35, 0.25), on(3.0, 36, 0.25)];
    assert_eq!(guess(&drums, &[], 4), 1);
}

#[test]
fn the_answer_is_at_or_after_the_first_onset() {
    // Phase 0 wins but the first onset is at 5, so the answer is 8.
    let drums = [on(5.0, 36, 0.25), on(8.0, 49, 1.0), on(12.0, 49, 1.0)];
    assert_eq!(guess(&drums, &[], 4), 8);
}

#[test]
fn bass_scores_length_and_change() {
    // Same pitch twice (+1 each, one beat long: +0.5), then a new pitch long
    // and changed on phase 2: 1 + 2 + 1 = 4 beats the others.
    let bass = [
        on(0.0, 40, 1.0),
        on(1.0, 40, 1.0),
        on(2.0, 43, 8.0),
        on(3.0, 43, 1.0),
    ];
    assert_eq!(guess(&[], &bass, 4), 2);
}

#[test]
fn unsorted_bass_is_ordered_by_beat() {
    let (_, mut bass) = groove(1, 8);
    bass.reverse();
    assert_eq!(guess(&[], &bass, 4), 1);
}

#[test]
fn thousands_of_onsets_are_quick() {
    let drums: Vec<Onset> = (0..20_000)
        .map(|k| on(f64::from(k), if k % 4 == 2 { 36 } else { 38 }, 0.25))
        .collect();
    let bass: Vec<Onset> = (0..20_000)
        .map(|k| on(f64::from(k), (k % 7) as u8, 1.0))
        .collect();
    let start = std::time::Instant::now();
    let got = guess(&drums, &bass, 4);
    assert_eq!(got, 2);
    assert!(start.elapsed() < std::time::Duration::from_secs(5));
}

#[test]
fn odd_beats_never_panic() {
    let odd = [
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        -1.0,
        -0.05,
        1e300,
        4.0e9,
        f64::MAX,
        f64::MIN,
    ];
    for &beat in &odd {
        for &beats in &[f64::NAN, f64::INFINITY, -3.0, 1e300] {
            let d = [on(beat, 49, beats), on(beat, 36, beats)];
            let b = [on(beat, 40, beats), on(beat, 41, beats)];
            for bpb in [0, 1, 3, 4, u32::MAX] {
                let _ = guess(&d, &b, bpb);
            }
        }
    }
    // Notes that do not count leave the answer at 0; a good one still wins.
    let junk = [on(f64::NAN, 49, 1.0), on(-4.0, 49, 1.0), on(1e300, 49, 1.0)];
    assert_eq!(guess(&junk, &junk, 4), 0);
    let mixed = [on(f64::NAN, 49, 1.0), on(6.0, 49, 1.0)];
    assert_eq!(guess(&mixed, &[], 4), 6);
}

#[test]
fn a_huge_beat_does_not_overflow() {
    // Counted beats near the top of the range with a huge bar must not
    // overflow; beats past the range count for nothing.
    let d = [on(2_147_483_000.0, 36, 1.0), on(2_147_483_600.0, 49, 1.0)];
    assert_eq!(guess(&d, &[], u32::MAX), 2_147_483_600);
    assert_eq!(guess(&d, &[], 4), 2_147_483_000);
    let past = [on(4_294_967_000.0, 49, 1.0)];
    assert_eq!(guess(&past, &[], u32::MAX), 0);
}

#[test]
fn a_bar_of_zero_beats_does_not_panic() {
    let (d, b) = groove(2, 4);
    // One beat to a bar: every beat is the downbeat, so the first onset is.
    assert_eq!(guess(&d, &b, 0), 2);
    assert_eq!(guess(&[], &[], 0), 0);
}
