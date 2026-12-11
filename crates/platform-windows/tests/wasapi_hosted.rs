//! The WASAPI device lists and the backend's answers on any machine: they
//! hold with a sound device and without one (hosted runners have none).
#![cfg(windows)]

use core_engine::error::BackendError;
use platform_windows::hal;

#[test]
fn the_lists_and_unavailable_agree() {
    let outs = hal::output_devices();
    match hal::unavailable() {
        None => assert!(!outs.is_empty()),
        Some(why) => {
            assert!(outs.is_empty());
            assert!(
                why == hal::NO_OUTPUT || why == hal::SERVICE_STOPPED,
                "{why}"
            );
        }
    }
    assert_eq!(hal::input_channels_of(Some("no such device")), None);
}

#[test]
fn opening_with_no_device_says_no_device() {
    if hal::unavailable().is_none() {
        return eprintln!("skip: this machine has audio");
    }
    let mut b = hal::WasapiBackend::<core_engine::render::Renderer>::new();
    assert!(matches!(
        b.open_stream(&Default::default()),
        Err(BackendError::NoDevice | BackendError::Unavailable(_))
    ));
}

#[test]
fn a_device_that_is_not_there_is_no_device() {
    let mut b = hal::WasapiBackend::<core_engine::render::Renderer>::new();
    let cfg = core_engine::backend::AudioConfig {
        device: Some("no such device".into()),
        ..Default::default()
    };
    assert!(matches!(
        b.open_stream(&cfg),
        Err(BackendError::NoDevice | BackendError::Unavailable(_))
    ));
    assert!(b.info().is_none() && b.workgroup().is_none());
    assert!(b.poll_events().is_empty());
    assert!(matches!(b.stop_render(), Err(BackendError::NoDevice)));
    assert!(b.close().is_none());
}
