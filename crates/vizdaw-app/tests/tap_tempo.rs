//! Tap tempo: counting one run of taps.

use vizdaw_app::tap_tempo::{TAPS_AVERAGED, TAPS_NEEDED, TapRun, Tapped};

const MS: u64 = 1_000_000;

/// A run whose beat is `quarters_per_beat` long, tapped at these milliseconds.
/// Every tap after the first must count.
fn run_in(quarters_per_beat: f64, at_ms: &[u64]) -> TapRun {
    let mut run = TapRun::start(at_ms[0] * MS, quarters_per_beat);
    for &at in &at_ms[1..] {
        assert_eq!(run.tap(at * MS), Tapped::Counted, "tap at {at} ms");
    }
    run
}

/// One quarter per beat.
fn run(at_ms: &[u64]) -> TapRun {
    run_in(1.0, at_ms)
}

#[test]
fn the_speed_shows_from_the_second_tap() {
    assert_eq!(run(&[0]).bpm(), None);
    assert_eq!(run(&[0, 500]).bpm(), Some(120.0));
    // 60_000 / 623.33, to 0.1.
    assert_eq!(run(&[0, 623, 1247, 1870]).bpm(), Some(96.3));
}

#[test]
fn four_taps_are_needed_for_a_result() {
    assert_eq!(TAPS_NEEDED, 4);
    assert_eq!(run(&[0, 500, 1000]).result(), None);
    assert_eq!(run(&[0, 500, 1000, 1500]).result(), Some(120.0));
}

#[test]
fn only_the_last_eight_taps_are_averaged() {
    assert_eq!(TAPS_AVERAGED, 8);
    // Two slow taps, then eight at 500 ms.
    let run = run(&[0, 900, 1800, 2300, 2800, 3300, 3800, 4300, 4800, 5300]);
    assert_eq!(run.bpm(), Some(120.0));
    assert_eq!(run.count(), 10);
    // The oldest interval in the window is 600 ms: 7 beats in 3600 ms.
    let run = self::run(&[0, 900, 1800, 2400, 2900, 3400, 3900, 4400, 4900, 5400]);
    assert_eq!(run.bpm(), Some(116.7));
}

#[test]
fn one_tap_is_one_beat_of_the_meter() {
    // 6/8: eighths.
    assert_eq!(run_in(0.5, &[0, 250, 500, 750]).bpm(), Some(120.0));
    // 2/2: halves.
    assert_eq!(run_in(2.0, &[0, 1000, 2000, 3000]).bpm(), Some(120.0));
}

#[test]
fn exactly_two_seconds_still_counts() {
    assert_eq!(run(&[0, 2000, 4000, 6000]).result(), Some(30.0));
}

#[test]
fn two_seconds_is_the_most_a_run_waits() {
    assert_eq!(TapRun::start(0, 1.0).tap(2000 * MS + 1), Tapped::RunOver);
    // Two beats of 1.5 s are 3 s; the run ends at 2 s all the same.
    assert_eq!(run(&[0, 1500]).tap(3500 * MS + 1), Tapped::RunOver);
}

#[test]
fn a_bounce_is_one_tap() {
    let mut run = TapRun::start(0, 1.0);
    assert_eq!(run.tap(20 * MS), Tapped::Ignored);
    assert_eq!(run.tap(500 * MS), Tapped::Counted);
    assert_eq!(run.count(), 2);
    assert_eq!(run.bpm(), Some(120.0));
    // Under 40 ms is a bounce; 40 ms is a tap.
    assert_eq!(run.tap(540 * MS - 1), Tapped::Ignored);
    assert_eq!(run.tap(540 * MS), Tapped::Counted);
}

#[test]
fn a_tap_past_two_beats_is_a_new_run() {
    let run = run(&[0, 500, 1000, 1500]);
    assert_eq!(run.clone().tap(2500 * MS), Tapped::Counted);
    let mut late = run;
    assert_eq!(late.tap(2501 * MS), Tapped::RunOver);
    // That tap is not in the run.
    assert_eq!(late.count(), 4);
    assert_eq!(late.result(), Some(120.0));
}

#[test]
fn the_end_waits_for_a_late_message() {
    let run = run(&[0, 500, 1000, 1500]);
    assert!(!run.over(2550 * MS));
    assert!(run.over(2551 * MS));
    // A clock read before the last tap is not the end.
    assert!(!run.over(0));
    // A single tap waits the two seconds.
    let one = TapRun::start(0, 1.0);
    assert!(!one.over(2050 * MS));
    assert!(one.over(2050 * MS + 1));
}

#[test]
fn a_tap_timed_before_the_last_is_ignored() {
    let mut run = run(&[1000, 1500]);
    assert_eq!(run.tap(1200 * MS), Tapped::Ignored);
    assert_eq!(run.tap(1500 * MS), Tapped::Ignored, "at the same time");
    assert_eq!(run.count(), 2);
    assert_eq!(run.bpm(), Some(120.0));
}
