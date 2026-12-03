//! The backend against a real PipeWire daemon: a private one with null
//! devices (`testing::Daemon`), never the user's session. One test at a
//! time; skipped without `VIZDAW_LIVE_PIPEWIRE=1`, and with it a missing
//! daemon is a failure.

use core_engine::backend::{AudioBackend, AudioConfig, BackendEvent, BlockTime, InputBlock};
use core_engine::engine::{Engine, EngineConfig, find_sequence};
use core_engine::error::BackendError;
use core_engine::fixtures::demo_document;
use core_engine::offline::OfflineSinks;
use core_engine::render::{Faults, Renderer};
use platform_linux::cycle::Render;
use platform_linux::hal::{self, PipeWireBackend};
use platform_linux::pipewire::client::NOT_RUNNING;
use platform_linux::testing::{DUPLEX, Daemon, SINK};
use std::sync::atomic::{AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::sleep;
use std::time::{Duration, Instant};

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// The lock, when the live tests run.
fn live() -> Option<MutexGuard<'static, ()>> {
    if std::env::var("VIZDAW_LIVE_PIPEWIRE").as_deref() != Ok("1") {
        println!("skipped: VIZDAW_LIVE_PIPEWIRE=1 runs it against a private PipeWire daemon");
        return None;
    }
    Some(ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner))
}

fn config(device: Option<&str>, rate: Option<f64>, buffer: Option<u32>) -> AudioConfig {
    AudioConfig {
        device: device.map(str::to_owned),
        buffer_frames: buffer,
        sample_rate: rate,
        input_enabled: false,
        input_device: None,
    }
}

/// An engine that plays the demo song.
fn engine(rate: f64) -> (Engine, Renderer) {
    let doc = demo_document().unwrap();
    let song = find_sequence(&doc, "Song").unwrap();
    let sinks = OfflineSinks::new(1 << 20).with_tone();
    let (mut engine, renderer) = Engine::new(EngineConfig::new(rate), Box::new(sinks)).unwrap();
    engine.load(&doc, song).unwrap();
    engine.play().unwrap();
    (engine, renderer)
}

fn until(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < limit {
        if done() {
            return true;
        }
        sleep(Duration::from_millis(10));
    }
    done()
}

/// What a probe saw, shared with the test.
#[derive(Debug)]
struct Seen {
    renders: AtomicU64,
    /// The last block's rate and frames.
    rate: AtomicU32,
    frames: AtomicU32,
    xruns: AtomicU32,
    /// Xruns when the impulse was played, and when it was found: only one
    /// between them makes the way back wrong.
    xruns_played: AtomicU32,
    xruns_found: AtomicU32,
    /// The impulse's way back in frames, and the delay reported then; -1:
    /// not found yet.
    found: AtomicI64,
    delay: AtomicI64,
}

/// A renderer that plays one impulse and looks for it in its input.
struct Probe {
    seen: Arc<Seen>,
    rate: f64,
    /// Frames rendered.
    at: u64,
    /// Where the impulse is played.
    impulse: u64,
}

impl Probe {
    fn new(rate: f64, impulse: u64) -> (Probe, Arc<Seen>) {
        let seen = Arc::new(Seen {
            renders: AtomicU64::new(0),
            rate: AtomicU32::new(0),
            frames: AtomicU32::new(0),
            xruns: AtomicU32::new(0),
            xruns_played: AtomicU32::new(0),
            xruns_found: AtomicU32::new(0),
            found: AtomicI64::new(-1),
            delay: AtomicI64::new(0),
        });
        let probe = Probe {
            seen: Arc::clone(&seen),
            rate,
            at: 0,
            impulse,
        };
        (probe, seen)
    }
}

impl Render for Probe {
    fn sample_rate(&self) -> f64 {
        self.rate
    }
    fn max_frames(&self) -> u32 {
        4096
    }
    fn raise(&self, f: Faults) {
        if f.contains(Faults::XRUN) {
            self.seen.xruns.fetch_add(1, Ordering::Relaxed);
        }
    }
    fn render(&mut self, out: &mut [&mut [f32]], frames: u32, time: BlockTime, input: InputBlock) {
        let seen = &self.seen;
        seen.renders.fetch_add(1, Ordering::Relaxed);
        seen.rate.store(time.sample_rate as u32, Ordering::Relaxed);
        seen.frames.store(frames, Ordering::Relaxed);
        let range = self.at..self.at + u64::from(frames);
        for channel in out.iter_mut() {
            channel.fill(0.0);
            if range.contains(&self.impulse) {
                channel[(self.impulse - self.at) as usize] = 1.0;
            }
        }
        if range.contains(&self.impulse) {
            let xruns = seen.xruns.load(Ordering::Relaxed);
            seen.xruns_played.store(xruns, Ordering::Relaxed);
        }
        if seen.found.load(Ordering::Relaxed) < 0 {
            let heard = input.channels.first().and_then(|c| {
                let c = &c[..frames as usize];
                c.iter().position(|x| x.abs() > 0.5)
            });
            if let Some(k) = heard {
                let back = (self.at + k as u64) as i64 - self.impulse as i64;
                seen.delay.store(input.delay_frames, Ordering::Relaxed);
                let xruns = seen.xruns.load(Ordering::Relaxed);
                seen.xruns_found.store(xruns, Ordering::Relaxed);
                seen.found.store(back, Ordering::Relaxed);
            }
        }
        self.at += u64::from(frames);
    }
}

/// The node names of every node called "VizDAW" on the daemon, by `pw-dump`.
fn our_nodes(daemon: &Daemon) -> usize {
    let dump = daemon.run("pw-dump", &[]);
    let all: serde_json::Value = serde_json::from_str(&dump).unwrap();
    let is_ours = |o: &&serde_json::Value| {
        o["type"] == "PipeWire:Interface:Node" && o["info"]["props"]["node.name"] == "VizDAW"
    };
    all.as_array().unwrap().iter().filter(is_ours).count()
}

#[test]
fn the_devices_are_listed_with_stable_ids() {
    let Some(_one) = live() else { return };
    let _daemon = Daemon::start();
    let mut outputs = hal::output_devices();
    outputs.sort();
    assert_eq!(outputs, ["VizDAW Test Duplex", "VizDAW Test Sink"]);
    let inputs = hal::input_device_list();
    assert_eq!(inputs.len(), 1, "{inputs:?}");
    assert_eq!(inputs[0].uid, DUPLEX, "the uid is the node.name");
    assert_eq!(inputs[0].name, "VizDAW Test Duplex");
    assert_eq!(hal::input_devices(), ["VizDAW Test Duplex"]);
    let both = Some((2, vec!["FL".to_owned(), "FR".to_owned()]));
    assert_eq!(hal::input_channels_of(Some(DUPLEX)), both);
    assert_eq!(hal::input_channels_of(Some(SINK)), Some((0, vec![])));
    assert_eq!(hal::unavailable(), None);
}

#[test]
fn it_opens_at_the_rate_and_buffer_asked_for() {
    let Some(_one) = live() else { return };
    let _daemon = Daemon::start();
    for (rate, buffer) in [(48_000.0, 256), (44_100.0, 128)] {
        let mut backend = PipeWireBackend::new();
        let info = backend
            .open(&config(Some(SINK), Some(rate), Some(buffer)))
            .unwrap();
        assert_eq!((info.sample_rate, info.buffer_frames), (rate, buffer));
        assert_eq!(info.device_name, "VizDAW Test Sink");
        assert_eq!((info.channels, info.input_channels), (2, 0));
        let (engine, renderer) = engine(rate);
        backend.start(renderer).unwrap();
        let moved = until(Duration::from_secs(2), || {
            engine.position_frames() > 4 * 256
        });
        assert!(
            moved,
            "the engine's position moves: {}",
            engine.position_frames()
        );
        drop(backend.stop().unwrap());
        assert!(backend.take_events().is_empty(), "nothing changed");
    }
}

#[test]
fn a_refused_rate_is_reported_not_assumed() {
    let Some(_one) = live() else { return };
    let daemon = Daemon::start();
    // What the cycles run at, against what `open` says.
    let check = |cfg: AudioConfig| -> Result<(u32, u32), BackendError> {
        let mut backend = PipeWireBackend::<Probe>::new();
        let info = backend.open_stream(&cfg)?;
        let (probe, seen) = Probe::new(info.sample_rate, u64::MAX);
        backend.start_render(probe).unwrap();
        assert!(until(Duration::from_secs(2), || {
            seen.renders.load(Ordering::Relaxed) > 10
        }));
        let cycles = seen.rate.load(Ordering::Relaxed);
        assert_eq!(
            f64::from(cycles),
            info.sample_rate,
            "what it says it runs at"
        );
        drop(backend.stop_render().unwrap());
        Ok((cycles, info.buffer_frames))
    };
    // A node may force any rate: then that is what runs.
    let odd = check(config(Some(SINK), Some(12_345.0), Some(256)));
    println!("12 345 Hz asked: {odd:?}");
    // The daemon's own setting wins over ours.
    let settings = |key: &str, value: &str| {
        daemon.run("pw-metadata", &["-n", "settings", "0", key, value]);
    };
    settings("clock.force-rate", "48000");
    let forced = check(config(Some(SINK), Some(44_100.0), Some(256))).unwrap();
    assert_eq!(forced.0, 48_000, "the forced rate, not the one asked for");
    settings("clock.force-rate", "0");
    settings("clock.force-quantum", "512");
    let forced = check(config(Some(SINK), Some(48_000.0), Some(128))).unwrap();
    assert_eq!(
        forced,
        (48_000, 512),
        "the forced block, not the one asked for"
    );
}

/// Task 4 review Minor 2: a rate and a block the system forces (some
/// distributions set both at login) are taken at once, not after the second
/// `open` waits for what was asked.
#[test]
fn a_forced_rate_and_block_are_taken_at_once() {
    let Some(_one) = live() else { return };
    let daemon = Daemon::start();
    for (key, value) in [
        ("clock.force-rate", "48000"),
        ("clock.force-quantum", "1024"),
    ] {
        daemon.run("pw-metadata", &["-n", "settings", "0", key, value]);
    }
    for _ in 0..3 {
        let mut backend = PipeWireBackend::new();
        let started = Instant::now();
        let info = backend
            .open(&config(Some(SINK), Some(44_100.0), Some(128)))
            .unwrap();
        let took = started.elapsed();
        println!("forced 48000/1024, asked 44100/128: open took {took:?}");
        assert_eq!((info.sample_rate, info.buffer_frames), (48_000.0, 1024));
        assert!(took < Duration::from_millis(800), "no wait: {took:?}");
    }
}

#[test]
fn the_loopback_delay_matches_what_is_reported() {
    let Some(_one) = live() else { return };
    let _daemon = Daemon::start();
    for block in [1024, 256] {
        let mut cfg = config(Some(DUPLEX), Some(48_000.0), Some(block));
        cfg.input_enabled = true;
        let mut result = None;
        // A missed cycle loses the impulse: look again after an xrun.
        for _ in 0..5 {
            let mut backend = PipeWireBackend::<Probe>::new();
            let info = backend.open_stream(&cfg).unwrap();
            assert_eq!(info.input_channels, 2);
            assert_eq!(info.input_channel_names, ["FL", "FR"]);
            let (probe, seen) = Probe::new(48_000.0, 48_000 / 4);
            backend.start_render(probe).unwrap();
            until(Duration::from_secs(2), || {
                seen.found.load(Ordering::Relaxed) >= 0
            });
            drop(backend.stop_render().unwrap());
            let found = seen.found.load(Ordering::Relaxed);
            let played = seen.xruns_played.load(Ordering::Relaxed);
            let xruns = seen
                .xruns_found
                .load(Ordering::Relaxed)
                .wrapping_sub(played);
            if xruns == 0 && found >= 0 {
                result = Some((found, seen.delay.load(Ordering::Relaxed), info));
                break;
            }
            println!("block {block}: {xruns} xruns, found {found}: again");
        }
        let (found, reported, info) = result.expect("the impulse came back");
        println!(
            "block {block}: found {found} frames back, {reported} reported \
             (StreamInfo: output {}, input {}), difference {}",
            info.output_latency_frames,
            info.input_latency_frames,
            found - reported
        );
        // A null device reports no latency, and the loop through it is a
        // feedback link: last cycle's data.
        assert_eq!(reported, 0, "the null device's latency");
        assert_eq!(found, i64::from(block), "one block, the feedback link's");
    }
}

#[test]
fn an_unplugged_device_is_lost_once() {
    let Some(_one) = live() else { return };
    let daemon = Daemon::start();
    daemon.add_device("vizdaw.test.extra");
    let mut backend = PipeWireBackend::new();
    let info = backend
        .open(&config(Some("vizdaw.test.extra"), None, None))
        .unwrap();
    assert_eq!(info.device_name, "vizdaw.test.extra");
    let (_engine, renderer) = engine(info.sample_rate);
    backend.start(renderer).unwrap();
    assert!(backend.take_events().is_empty());
    daemon.remove_device("vizdaw.test.extra");
    let mut events = Vec::new();
    until(Duration::from_secs(2), || {
        events.extend(backend.take_events());
        events.contains(&BackendEvent::DeviceLost)
    });
    sleep(Duration::from_millis(300));
    events.extend(backend.take_events());
    let lost = events.iter().filter(|e| **e == BackendEvent::DeviceLost);
    assert_eq!(lost.count(), 1, "{events:?}");
    drop(backend.stop().expect("the renderer comes back"));
}

#[test]
fn a_new_default_is_reported_only_when_following() {
    let Some(_one) = live() else { return };
    let daemon = Daemon::start();
    let set_default = |name: &str| {
        let value = format!("{{\"name\":\"{name}\"}}");
        daemon.run(
            "pw-metadata",
            &["-n", "default", "0", "default.audio.sink", &value],
        );
    };
    // Following: the highest priority, the Duplex, until the metadata says.
    let mut following = PipeWireBackend::new();
    let info = following.open(&config(None, None, None)).unwrap();
    assert_eq!(info.device_name, "VizDAW Test Duplex");
    let mut chosen = PipeWireBackend::new();
    chosen.open(&config(Some(DUPLEX), None, None)).unwrap();
    assert!(following.take_events().is_empty() && chosen.take_events().is_empty());
    set_default(SINK);
    let mut events = Vec::new();
    until(Duration::from_secs(2), || {
        events.extend(following.take_events());
        !events.is_empty()
    });
    assert_eq!(events, [BackendEvent::DefaultDeviceChanged]);
    sleep(Duration::from_millis(300));
    assert!(chosen.take_events().is_empty(), "a chosen device stays");
}

#[test]
fn a_daemon_that_dies_is_a_lost_device() {
    let Some(_one) = live() else { return };
    let mut daemon = Daemon::start();
    let mut backend = PipeWireBackend::new();
    let mut cfg = config(Some(DUPLEX), None, Some(256));
    cfg.input_enabled = true;
    let info = backend.open(&cfg).unwrap();
    let (engine, renderer) = engine(info.sample_rate);
    backend.start(renderer).unwrap();
    assert!(until(Duration::from_secs(2), || {
        engine.position_frames() > 0
    }));
    daemon.kill();
    let mut events = Vec::new();
    until(Duration::from_secs(2), || {
        events.extend(backend.take_events());
        events.contains(&BackendEvent::DeviceLost)
    });
    assert!(events.contains(&BackendEvent::DeviceLost), "{events:?}");
    let start = Instant::now();
    drop(backend.stop().expect("the renderer comes back"));
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "{:?}",
        start.elapsed()
    );
    assert_eq!(
        backend.open(&cfg).err(),
        Some(BackendError::Unavailable(NOT_RUNNING.to_owned()))
    );
    assert_eq!(hal::unavailable().as_deref(), Some(NOT_RUNNING));
    // It comes back.
    daemon.restart();
    backend.open(&cfg).unwrap();
}

#[test]
fn open_stop_close_fifty_times() {
    let Some(_one) = live() else { return };
    let daemon = Daemon::start();
    let mut cfg = config(Some(DUPLEX), None, Some(256));
    cfg.input_enabled = true;
    let (_engine, mut renderer) = engine(48_000.0);
    for k in 0..50 {
        let mut backend = PipeWireBackend::new();
        let info = backend
            .open(&cfg)
            .unwrap_or_else(|e| panic!("open {k}: {e}"));
        assert_eq!(info.input_channels, 2);
        // Stopped and started again without an open, as the host does.
        backend.start(renderer).unwrap();
        renderer = backend.stop().unwrap();
        backend.start(renderer).unwrap();
        renderer = backend.stop().unwrap();
        if k % 2 == 0 {
            backend.start(renderer).unwrap();
            renderer = backend.close().expect("closing gives it back");
        }
    }
    let gone = until(Duration::from_secs(2), || our_nodes(&daemon) == 0);
    assert!(gone, "no node of ours is left: {}", our_nodes(&daemon));
}
