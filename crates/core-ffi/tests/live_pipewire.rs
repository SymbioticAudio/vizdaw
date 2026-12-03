//! The engine host plays through PipeWire (host track H3 Task 8): against a
//! private daemon with null devices (`platform_linux::testing`), never the
//! user's session. Skipped without `VIZDAW_LIVE_PIPEWIRE=1`; with it, a
//! missing daemon is a failure. One test at a time: the host is
//! process-wide. Test builds open no audio input (plan 5c), so recording is
//! proved by the offline suites and the end-to-end tests.

#![cfg(target_os = "linux")]

use core_model::command::{Command, SettingsCmd, apply};
use core_model::format::{AudioFormat, BitDepth};
use platform_linux::pipewire::client::NOT_RUNNING;
use platform_linux::testing::Daemon;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use vizdaw_ffi::host::{offline_mode, reset_host};
use vizdaw_ffi::{Session, VizError};

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// The lock, when the live tests run.
fn live() -> Option<MutexGuard<'static, ()>> {
    if std::env::var("VIZDAW_LIVE_PIPEWIRE").as_deref() != Ok("1") {
        println!("skipped: VIZDAW_LIVE_PIPEWIRE=1 runs it against a private PipeWire daemon");
        return None;
    }
    let one = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    assert!(!offline_mode(), "VIZDAW_AUDIO=offline is set");
    reset_host();
    Some(one)
}

/// The demo song in a project at `rate` Hz (it has no media to convert).
fn demo_at(rate: u32) -> Arc<Session> {
    let mut doc = core_engine::fixtures::demo_document().unwrap();
    let format = AudioFormat {
        sample_rate: rate,
        depth: BitDepth::Int24,
    };
    // A format that changes nothing is refused.
    if doc.settings().format.sample_rate != rate {
        let set = SettingsCmd::SetFormat {
            format,
            swaps: Vec::new(),
        };
        doc = apply(&doc, &Command::Settings(set)).unwrap().doc;
    }
    Session::from_document(doc).unwrap()
}

fn song(s: &Session) -> u64 {
    s.snapshot().unwrap().sequences[0].id
}

fn until(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < limit {
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    done()
}

#[test]
fn the_host_plays_through_pipewire() {
    let Some(_one) = live() else { return };
    let _daemon = Daemon::start();
    let s = demo_at(48_000);
    s.play(song(&s)).unwrap();
    let t = s.transport().unwrap();
    assert_eq!(t.device, "VizDAW Test Duplex", "the default output");
    assert_eq!((t.sample_rate, t.rate_mismatch), (48_000.0, false));
    let moved = until(Duration::from_secs(5), || {
        s.transport().unwrap().seconds > 0.5
    });
    assert!(moved, "the position moves: {:?}", s.transport().unwrap());
    s.stop().unwrap();
    s.close().unwrap();
    // The node goes before the daemon does.
    reset_host();
}

/// Task 4 review CARRY: the system forces 48 kHz (some distributions do at
/// login): a 44.1 kHz song's regions are muted and the user is told, as on
/// the Mac when the device refuses the project's rate (plan 5a Ruling 20).
#[test]
fn a_forced_rate_mutes_the_regions_and_says_so() {
    let Some(_one) = live() else { return };
    let daemon = Daemon::start();
    let s = demo_at(44_100);
    // Not forced: the song's own rate (the daemon allows it).
    s.play(song(&s)).unwrap();
    let t = s.transport().unwrap();
    assert_eq!((t.sample_rate, t.rate_mismatch), (44_100.0, false));
    s.stop().unwrap();
    reset_host();
    daemon.run(
        "pw-metadata",
        &["-n", "settings", "0", "clock.force-rate", "48000"],
    );
    s.play(song(&s)).unwrap();
    let t = s.transport().unwrap();
    assert_eq!(t.sample_rate, 48_000.0, "what the graph runs at");
    assert!(t.rate_mismatch, "the regions are muted");
    let i = s.project_info().unwrap();
    assert!(i.rate_mismatch, "and the user is told");
    assert_eq!(i.device_rate, 48_000.0);
    s.stop().unwrap();
    s.close().unwrap();
    reset_host();
}

#[test]
fn without_pipewire_play_says_why() {
    let Some(_one) = live() else { return };
    let mut daemon = Daemon::start();
    daemon.kill();
    let s = demo_at(48_000);
    match s.play(song(&s)) {
        Err(VizError::NoDevice { message }) => assert_eq!(message, NOT_RUNNING),
        r => panic!("{r:?}"),
    }
    assert!(!s.transport().unwrap().playing);
    s.close().unwrap();
}
