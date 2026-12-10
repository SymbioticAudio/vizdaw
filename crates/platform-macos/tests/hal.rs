#![cfg(target_os = "macos")]

use core_engine::backend::{AudioBackend, AudioConfig};
use core_engine::engine::{Engine, EngineConfig};
use core_engine::fixtures::Builder;
use core_engine::offline::OfflineSinks;
use platform_macos::hal::{CoreAudioBackend, input_channels_of, input_devices, output_devices};
use std::time::Duration;

#[test]
#[ignore = "needs an audio output device"]
fn hal_default_device_opens() {
    let mut backend = CoreAudioBackend::new();
    let info = backend.open(&AudioConfig::default()).unwrap();
    assert!(info.sample_rate > 0.0 && info.channels > 0 && info.buffer_frames > 0);
    assert!(output_devices().contains(&info.device_name));

    // An empty one-bar sequence: 2 s of silence at 120 BPM.
    let mut b = Builder::new();
    let (seq, _) = b.sequence("Silence", "L", None).unwrap();
    let doc = b.finish();
    let (mut engine, renderer) = Engine::new(
        EngineConfig::new(info.sample_rate),
        Box::new(OfflineSinks::new(16)),
    )
    .unwrap();
    engine.load(&doc, seq).unwrap();
    engine.play().unwrap();
    backend.start(renderer).unwrap();
    // Measure the time that really passed: a loaded CI runner has slept
    // well past 1 s (PR #23 saw 60928 frames at 48 kHz). The check is that
    // the device plays at its own rate, not how long the sleep took.
    let started = std::time::Instant::now();
    std::thread::sleep(Duration::from_secs(1));
    let pos = engine.position_frames() as f64;
    let elapsed = started.elapsed().as_secs_f64();
    let renderer = backend.stop().unwrap();
    drop(renderer);
    let expected = info.sample_rate * elapsed;
    assert!(
        (pos - expected).abs() < info.sample_rate * 0.25,
        "advanced {pos} frames in {elapsed:.3} s at {}",
        info.sample_rate
    );
    assert!(engine.faults().is_empty());
}

/// B-024 on real hardware, read only (no device opened, no setting
/// changed, no microphone asked): with no input device chosen, the input
/// has channels whenever the system has an input device (a laptop's
/// microphone, though its speakers have none).
#[test]
#[ignore = "needs an audio output device"]
fn with_no_input_chosen_any_input_device_gives_channels() {
    let (channels, names) = input_channels_of(None).expect("a default output device");
    assert_eq!(names.len(), channels as usize);
    assert_eq!(
        channels > 0,
        !input_devices().is_empty(),
        "{channels} channel(s); input devices: {:?}",
        input_devices()
    );
}
