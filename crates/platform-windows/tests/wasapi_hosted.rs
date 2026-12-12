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

/// What the device calls answer on a thread: the outputs, why there is no
/// audio, and how an open of the default device ends.
type Answers = (Vec<String>, Option<String>, Result<(String, u32), String>);

/// `Answers` on this thread.
fn answers() -> Answers {
    let outs = hal::output_devices();
    let why = hal::unavailable();
    let mut b = hal::WasapiBackend::<core_engine::render::Renderer>::new();
    let opened = b
        .open_stream(&Default::default())
        .map(|info| (info.device_name, info.channels))
        .map_err(|e| e.to_string());
    if opened.is_ok() {
        assert!(b.info().is_some());
    }
    // Closed (its COM objects released) on this same thread.
    assert!(b.close().is_none());
    (outs, why, opened)
}

/// `answers` on a new thread whose COM is in `coinit`'s apartment.
fn answers_in(coinit: windows::Win32::System::Com::COINIT) -> Answers {
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize};
    std::thread::spawn(move || {
        // SAFETY: no reserved pointer; paired with `CoUninitialize` below
        // on this thread.
        unsafe { CoInitializeEx(None, coinit) }.ok().unwrap();
        let got = answers();
        // SAFETY: `CoInitializeEx` succeeded on this thread.
        unsafe { CoUninitialize() };
        got
    })
    .join()
    .unwrap()
}

#[test]
fn a_single_threaded_apartment_caller_gets_the_same_answers() {
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED};
    let sta = answers_in(COINIT_APARTMENTTHREADED);
    let mta = answers_in(COINIT_MULTITHREADED);
    assert_eq!(sta, mta);
    // And as from a thread with no COM of its own.
    assert_eq!(std::thread::spawn(answers).join().unwrap(), mta);
}
