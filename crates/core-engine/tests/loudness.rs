//! Master's live loudness through the engine: what plays is measured, each
//! Play starts afresh, and a stop keeps the whole-song readings.

use core_engine::backend::AudioBackend;
use core_engine::engine::{Engine, EngineConfig, find_sequence};
use core_engine::fixtures::demo_document;
use core_engine::loudness::LiveLoudness;
use core_engine::offline::{OfflineBackend, OfflineSinks};
use std::time::{Duration, Instant};

const SR: f64 = 48_000.0;

/// Reads until `ok` holds (the collector measures on its own thread).
fn until(e: &Engine, what: &str, ok: impl Fn(LiveLoudness) -> bool) -> LiveLoudness {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        let l = e.loudness();
        if ok(l) {
            return l;
        }
        assert!(Instant::now() < end, "{what}: {l:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn rig(measured: bool) -> (Engine, OfflineBackend) {
    let doc = demo_document().unwrap();
    let song = find_sequence(&doc, "Song").unwrap();
    let mut cfg = EngineConfig::new(SR);
    cfg.loudness = measured;
    let sinks = OfflineSinks::new(1 << 20).with_tone();
    let (mut engine, renderer) = Engine::new(cfg, Box::new(sinks)).unwrap();
    engine.load(&doc, song).unwrap();
    let mut b = OfflineBackend::new(SR, 512);
    b.start(renderer).unwrap();
    (engine, b)
}

/// Under the ring's 2 s, so nothing is lost however late the collector is.
fn second(b: &mut OfflineBackend) {
    b.run_frames(48_000);
}

#[test]
fn playing_is_measured_and_a_stop_keeps_the_whole() {
    let (mut e, mut b) = rig(true);
    second(&mut b);
    assert_eq!(e.loudness(), LiveLoudness::default(), "nothing played");
    e.play().unwrap();
    second(&mut b);
    let l = until(&e, "playing", |l| l.integrated.is_some());
    assert!(l.momentary.is_some() && l.true_peak.is_some(), "{l:?}");
    e.stop().unwrap();
    b.block(512);
    let l = until(&e, "stopped", |l| l.momentary.is_none());
    assert!(l.short_term.is_none(), "{l:?}");
    assert!(l.integrated.is_some() && l.true_peak.is_some(), "{l:?}");
    e.reset_loudness();
    assert_eq!(e.loudness(), LiveLoudness::default(), "reset at once");
}

#[test]
fn each_play_starts_afresh() {
    let (mut e, mut b) = rig(true);
    e.play().unwrap();
    second(&mut b);
    until(&e, "the first play", |l| l.integrated.is_some());
    e.stop().unwrap();
    b.block(512);
    e.play().unwrap();
    b.block(512);
    until(&e, "the second play", |l| l.integrated.is_none());
}

#[test]
fn an_engine_not_asked_to_measure_reads_nothing() {
    let (mut e, mut b) = rig(false);
    e.play().unwrap();
    second(&mut b);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(e.loudness(), LiveLoudness::default());
    e.reset_loudness();
}
