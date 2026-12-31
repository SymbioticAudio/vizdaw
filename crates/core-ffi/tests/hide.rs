//! Hidden tracks through a session: hiding costs no take and stops no
//! automation, and it disarms as any arm change does. Offline only.

#![recursion_limit = "256"]

mod common;
#[path = "common/tracks.rs"]
mod tracks;

use tracks::{hidden, locked, serial, song};
use vizdaw_ffi::automation::AutomationModeRow as Mode;
use vizdaw_ffi::edit::{claims_engine, retries_input, waits_for_recording};

/// Hidden while it is ridden: a hidden track plays and is written, and the
/// takes land.
#[test]
fn hiding_another_track_never_costs_the_take() {
    let _g = serial();
    let d = song(16);
    d.mode(&[d.bass_strip], Mode::Touch);
    d.arm(&[d.vox, d.notes]);
    d.record_some();
    d.play_note(60);
    let mut said = d.ride(d.bass_strip, 0.7);
    d.s.begin_edit("Hide".into()).unwrap();
    said.extend(d.stop());
    d.s.edit_gesture(hidden(&d, &[d.bass, d.keys], true), None)
        .unwrap();
    d.s.end_edit().unwrap();
    said.extend(d.s.idle().unwrap().problems);
    assert_eq!(d.regions(d.vox), 1);
    assert_eq!(d.pitches(d.notes), vec![60]);
    let values = d.written("Bass Out Fader");
    assert!(values.iter().any(|v| (v.1 - 0.7).abs() < 1e-9));
    assert!(d.row(d.bass).hidden && d.row(d.keys).hidden);
    assert!(said.is_empty(), "{said:?}");
    d.s.close().unwrap();
}

/// Hiding and locking disarm, so they count as an arm change; showing and
/// unlocking do not. Neither waits for a recording of other tracks.
#[test]
fn hiding_and_locking_count_as_an_arm_change() {
    let _g = serial();
    let d = song(8);
    for cmd in [hidden(&d, &[d.bass], true), locked(&d, &[d.bass], true)] {
        assert!(retries_input(&cmd), "{cmd:?}");
        assert_eq!(claims_engine(&cmd), Some(d.seq), "{cmd:?}");
        assert!(!waits_for_recording(&cmd), "{cmd:?}");
    }
    for cmd in [hidden(&d, &[d.bass], false), locked(&d, &[d.bass], false)] {
        assert!(!retries_input(&cmd), "{cmd:?}");
        assert_eq!(claims_engine(&cmd), None, "{cmd:?}");
        assert!(!waits_for_recording(&cmd), "{cmd:?}");
    }
    d.s.close().unwrap();
}
