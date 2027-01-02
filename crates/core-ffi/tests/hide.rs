//! Hidden tracks through a session: hiding costs no take and stops no
//! automation, and it disarms as any arm change does. Offline only.

#![recursion_limit = "256"]

mod common;
#[path = "common/tracks.rs"]
mod tracks;

use tracks::{hidden, locked, serial, song, wait_until};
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

/// What a pass wrote on hidden tracks is said once, when it ends: after a
/// Play, in a recording, and when a loop's passes landed on the way.
#[test]
fn a_ride_written_on_a_hidden_track_is_said_at_the_end() {
    let _g = serial();
    const ONE: &str = "Volume of Bass Out was written on the hidden track Bass Out Fader.";
    const TWO: &str = "Volume of Bass Out was written on the hidden track Bass Out Fader, \
                       and 1 more control on a hidden track.";
    let has = |d: &tracks::Song, v: f64| {
        let points = d.written("Bass Out Fader");
        points.iter().any(|x| (x.1 - v).abs() < 1e-6)
    };
    let d = song(16);
    d.mode(&[d.bass_strip, d.keys_strip], Mode::Touch);
    d.play();
    let mut said = d.ride(d.bass_strip, 0.7);
    said.extend(d.ride(d.keys_strip, 0.7));
    said.extend(d.stop());
    assert!(said.is_empty(), "{said:?}");
    let rows = d.s.lanes(d.seq).unwrap();
    let id = |name: &str| rows.iter().find(|l| l.name == name).unwrap().id;
    let (bass, keys) = (id("Bass Out Fader"), id("Keys Out Fader"));

    // One of them hidden, ridden twice.
    d.edit(hidden(&d, &[bass], true)).unwrap();
    d.play();
    let mut said = d.ride(d.bass_strip, 0.8);
    said.extend(d.ride(d.bass_strip, 0.9));
    said.extend(d.ride(d.keys_strip, 0.9));
    assert!(said.is_empty(), "not before the end: {said:?}");
    assert_eq!(d.stop(), [ONE]);
    assert!(has(&d, 0.9), "it writes as before");
    assert!(d.s.idle().unwrap().problems.is_empty());
    // A pass that leaves it alone says nothing.
    d.play();
    let mut said = d.ride(d.keys_strip, 0.7);
    said.extend(d.stop());
    assert!(said.is_empty(), "{said:?}");

    // Both, while another track records.
    d.edit(hidden(&d, &[keys], true)).unwrap();
    d.arm(&[d.vox]);
    d.record_some();
    let mut said = d.ride(d.bass_strip, 0.85);
    said.extend(d.ride(d.keys_strip, 0.85));
    d.recorded(24_000);
    said.extend(d.stop());
    assert_eq!(said, [TWO]);
    assert_eq!(d.regions(d.vox), 1);

    // Shown again.
    d.edit(hidden(&d, &[bass, keys], false)).unwrap();
    d.play();
    let mut said = d.ride(d.bass_strip, 0.8);
    said.extend(d.stop());
    assert!(said.is_empty(), "{said:?}");
    d.s.close().unwrap();

    // The first loop pass lands on the way; the last one writes nothing.
    let d = song(1);
    d.mode(&[d.bass_strip], Mode::Touch);
    d.play();
    d.ride(d.bass_strip, 0.6);
    d.stop();
    let rows = d.s.lanes(d.seq).unwrap();
    let bass = rows.iter().find(|l| l.name == "Bass Out Fader").unwrap().id;
    d.edit(hidden(&d, &[bass], true)).unwrap();
    d.arm(&[d.vox]);
    d.record(true).unwrap();
    d.recorded(4800);
    let mut said = d.ride(d.bass_strip, 0.9);
    wait_until("pass 3", || {
        said.extend(d.s.idle().unwrap().problems);
        d.s.record_state().unwrap().pass >= 3
    });
    assert!(has(&d, 0.9), "the first pass landed");
    assert!(said.is_empty(), "{said:?}");
    said.extend(d.stop());
    assert_eq!(said, [ONE]);
    d.s.close().unwrap();
}
