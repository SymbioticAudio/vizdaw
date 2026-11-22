use std::time::Duration;

use gpui_spike::frame_stats::FrameStats;
use gpui_spike::meters::MeterFeed;

#[test]
fn feed_reads_what_the_engine_wrote() {
    let f = MeterFeed::with_cells(2);
    f.cells[1].hold(0.5, 0.25);
    assert_eq!(f.read(1), (0.5, 0.25));
}

#[test]
fn feed_holds_the_peak_until_read_and_cleared() {
    let f = MeterFeed::with_cells(1);
    f.cells[0].hold(0.8, 0.1);
    f.cells[0].hold(0.3, 0.6);
    assert_eq!(f.read(0), (0.8, 0.6));
}

#[test]
fn frame_stats_counts_over_budget() {
    let mut s = FrameStats::default();
    for _ in 0..99 {
        s.record(Duration::from_millis(10));
    }
    s.record(Duration::from_millis(20));
    assert!((s.over_budget() - 0.01).abs() < 1e-9);
    assert_eq!(s.p50(), Duration::from_millis(10));
    assert_eq!(s.p99(), Duration::from_millis(10));
}

#[test]
fn fake_engine_writes_peaks() {
    let f = MeterFeed::start_fake_engine(4);
    std::thread::sleep(Duration::from_millis(50));
    assert!((0..4).any(|i| f.read(i).0 > 0.0));
}

#[test]
fn vsync_jitter_is_not_a_dropped_frame() {
    let mut s = FrameStats::default();
    for _ in 0..98 {
        s.record(Duration::from_micros(16_700));
    }
    s.record(Duration::from_micros(23_000));
    s.record(Duration::from_micros(33_400));
    assert!((s.dropped() - 0.01).abs() < 1e-9);
}
