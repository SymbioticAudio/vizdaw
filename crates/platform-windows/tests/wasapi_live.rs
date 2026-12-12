//! The backend against the machine's real default device, in shared mode:
//! nothing in Windows is changed. Run on the lab PC with
//! `VIZDAW_LIVE_WASAPI=1`; skipped otherwise (it is not run in CI).
#![cfg(windows)]

use core_engine::backend::{AudioConfig, BlockTime, InputBlock};
use core_engine::render::Faults;
use core_engine::seam::Render;
use platform_windows::hal::WasapiBackend;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::sleep;
use std::time::Duration;

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// The lock, when the live tests run.
fn live() -> Option<MutexGuard<'static, ()>> {
    if std::env::var("VIZDAW_LIVE_WASAPI").as_deref() != Ok("1") {
        eprintln!("skipped: VIZDAW_LIVE_WASAPI=1 runs it on this machine's default device");
        return None;
    }
    Some(ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner))
}

/// What the fake saw, shared with the test.
#[derive(Debug, Default)]
struct Seen {
    calls: AtomicU64,
    frames: AtomicU64,
    last_time: AtomicU64,
    went_back: AtomicBool,
}

/// A renderer that counts its calls and writes silence.
struct Counting {
    rate: f64,
    seen: Arc<Seen>,
}

impl Render for Counting {
    fn sample_rate(&self) -> f64 {
        self.rate
    }
    fn max_frames(&self) -> u32 {
        512
    }
    fn raise(&self, _: Faults) {}
    fn render(&mut self, out: &mut [&mut [f32]], frames: u32, time: BlockTime, _: InputBlock<'_>) {
        for channel in out.iter_mut() {
            channel.fill(0.0);
        }
        let seen = &self.seen;
        if frames > 0 {
            seen.calls.fetch_add(1, Ordering::Relaxed);
        }
        seen.frames.fetch_add(u64::from(frames), Ordering::Relaxed);
        let last = seen.last_time.swap(time.host_time_ns, Ordering::Relaxed);
        if time.host_time_ns < last {
            seen.went_back.store(true, Ordering::Relaxed);
        }
    }
}

#[test]
fn the_default_device_plays_and_gives_the_renderer_back() {
    let Some(_lock) = live() else { return };
    let mut b = WasapiBackend::<Counting>::new();
    let info = b.open_stream(&AudioConfig::default()).unwrap();
    assert!(info.sample_rate > 0.0, "{info:?}");
    assert!(info.buffer_frames > 0, "{info:?}");
    assert_eq!(info.channels, 2);
    let seen = Arc::new(Seen::default());
    let fake = Counting {
        rate: info.sample_rate,
        seen: Arc::clone(&seen),
    };
    b.start_render(fake).unwrap();
    sleep(Duration::from_secs(1));
    let back = b.stop_render().unwrap();
    assert!(Arc::ptr_eq(&back.seen, &seen));
    let calls = seen.calls.load(Ordering::Relaxed);
    assert!(calls > 10, "{calls} calls");
    assert!(
        !seen.went_back.load(Ordering::Relaxed),
        "host time went back"
    );
    assert!(b.poll_events().is_empty());
    drop(b.close());
}

#[test]
fn a_44100_stream_on_any_device_converts() {
    let Some(_lock) = live() else { return };
    let mut b = WasapiBackend::<Counting>::new();
    let cfg = AudioConfig {
        sample_rate: Some(44_100.0),
        ..AudioConfig::default()
    };
    let info = b.open_stream(&cfg).unwrap();
    assert_eq!(info.sample_rate, 44_100.0);
    let seen = Arc::new(Seen::default());
    let fake = Counting {
        rate: 44_100.0,
        seen: Arc::clone(&seen),
    };
    b.start_render(fake).unwrap();
    // The first fill is a whole buffer; count one second after it.
    sleep(Duration::from_millis(500));
    let start = seen.frames.load(Ordering::Relaxed);
    sleep(Duration::from_secs(1));
    let frames = seen.frames.load(Ordering::Relaxed) - start;
    b.stop_render().unwrap();
    assert!(
        (41_895..=46_305).contains(&frames),
        "{frames} frames in a second"
    );
    drop(b.close());
}
