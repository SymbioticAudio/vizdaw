//! Locked tracks through a session: a lock never costs a take, whatever
//! ends the recording; automation, controllers and edits made in other
//! programs leave a locked track alone. Offline only.

#![recursion_limit = "256"]

mod common;
#[path = "common/tracks.rs"]
mod tracks;

use core_media::caf::{CafWriter, WriteMode};
use core_model::automation::fader_db;
use core_model::format::BitDepth;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tracks::{Q, Song, armed, busy, fader, hidden, locked, serial, song, wait_until};
use vizdaw_ffi::automation::{AutomationModeRow as Mode, GesturePhaseRow as Phase};
use vizdaw_ffi::external::ExternalEditStateRow;
use vizdaw_ffi::host::reset_host;
use vizdaw_ffi::mpe::{MpeRow, MpeZoneRow};
use vizdaw_ffi::record::{set_free_bytes, set_hold_finish};
use vizdaw_ffi::{
    ControlArg, ControlValue, EditCommand, ImportTargetRow, JobRow, JobStateRow, LaneEdit,
    LaneInputRow, MonitorModeRow, Session, VizError,
};

const RECORDED: &str = "Bass is being recorded. Stop first.";
const NOT_WRITTEN: &str = "Bass is locked. Its automation was not written.";
const NOT_CHANGED: &str = "Bass is locked. Nothing was changed.";

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

fn has(p: &[(i64, f64)], v: f64) -> bool {
    p.iter().any(|x| close(x.1, v))
}

/// Refused with exactly `message`, as a model error.
fn refused<T: std::fmt::Debug>(r: Result<T, VizError>, message: &str) {
    match r {
        Err(VizError::Model { message: m }) => assert_eq!(m, message),
        other => panic!("not refused: {other:?}"),
    }
}

/// Bass can be neither locked nor hidden, alone, with others, in a list or
/// in a drag; nothing changes.
fn bass_is_held(d: &Song) {
    for cmd in [
        locked(d, &[d.bass], true),
        hidden(d, &[d.bass], true),
        locked(d, &[d.keys, d.bass], true),
    ] {
        assert_eq!(busy(d.edit(cmd)), RECORDED);
    }
    let list = vec![locked(d, &[d.keys], true), hidden(d, &[d.bass], true)];
    assert_eq!(busy(d.s.edit_all("Both".into(), list, None)), RECORDED);
    assert!(!d.row(d.bass).locked && !d.row(d.bass).hidden);
    assert!(!d.row(d.keys).locked && !d.row(d.keys).hidden);
}

#[test]
fn a_recording_track_cannot_be_locked_or_hidden() {
    let _g = serial();
    let d = song(8);
    d.arm(&[d.bass]);
    d.record_some();
    bass_is_held(&d);
    // Another track can be, and shown again.
    d.edit(locked(&d, &[d.keys], true)).unwrap();
    d.edit(locked(&d, &[d.keys], false)).unwrap();
    d.edit(hidden(&d, &[d.keys], true)).unwrap();
    d.edit(hidden(&d, &[d.keys], false)).unwrap();
    // While the take is finishing.
    set_hold_finish(true);
    let stopper = {
        let s = Arc::clone(&d.s);
        std::thread::spawn(move || s.stop())
    };
    wait_until("the pass to be finishing", || {
        !d.s.record_state().unwrap().recording
    });
    bass_is_held(&d);
    set_hold_finish(false);
    stopper.join().unwrap().unwrap();
    assert_eq!(d.regions(d.bass), 1);
    // The take is in: the lock works, and keeps it.
    d.edit(locked(&d, &[d.bass], true)).unwrap();
    assert_eq!(d.regions(d.bass), 1);
    d.edit(locked(&d, &[d.bass], false)).unwrap();
    // While the take waits for an open edit. A drag keeps its last step.
    d.arm(&[d.bass]);
    d.record_some();
    d.s.begin_edit("Drag".into()).unwrap();
    d.s.stop().unwrap();
    let mute = EditCommand::Lane {
        edit: LaneEdit::SetFlags {
            seq: d.seq,
            lane: d.keys,
            mute: Some(true),
            solo: None,
            arm: None,
        },
    };
    d.s.edit_gesture(mute, None).unwrap();
    for cmd in [locked(&d, &[d.bass], true), hidden(&d, &[d.bass], true)] {
        assert_eq!(busy(d.s.edit_gesture(cmd, None)), RECORDED);
    }
    assert!(d.row(d.keys).mute, "the drag's last step stays");
    let media = d.s.media().unwrap().len();
    d.s.end_edit().unwrap();
    assert_eq!(d.s.media().unwrap().len(), media + 1, "the second take");
    d.edit(hidden(&d, &[d.bass], true)).unwrap();
    d.s.close().unwrap();
}

/// Nobody undoes past the start of a recording, so no Undo or Redo meets
/// the lock that was there before.
#[test]
fn undo_cannot_lock_the_recording_track() {
    let _g = serial();
    let d = song(8);
    d.edit(locked(&d, &[d.bass], true)).unwrap();
    d.edit(locked(&d, &[d.bass], false)).unwrap();
    d.arm(&[d.bass]);
    d.record_some();
    d.edit(locked(&d, &[d.keys], true)).unwrap();
    // The lock made during the take can be undone and done again.
    d.s.undo().unwrap();
    d.s.redo().unwrap();
    d.s.undo().unwrap();
    assert!(!d.row(d.keys).locked);
    for _ in 0..4 {
        assert!(d.s.undo().is_err());
        assert!(!d.row(d.bass).locked && d.row(d.bass).arm);
    }
    d.s.redo().unwrap();
    assert!(d.s.redo().is_err());
    // Co-Producer's Undo.
    let undo = || -> Result<(), VizError> {
        d.s.co_producer_begin("Undo it".into())?;
        d.s.co_producer_enter("2026-12-30 10-00".into())?;
        let r = d.s.undo().map(|_| ());
        d.s.co_producer_leave();
        r
    };
    assert!(undo().is_err());
    assert!(!d.row(d.bass).locked && d.row(d.bass).arm);
    d.s.stop().unwrap();
    assert_eq!(d.regions(d.bass), 1, "the take landed");
    // Afterwards Undo is never blocked, and Redo brings the take back.
    for _ in 0..3 {
        d.s.undo().unwrap();
    }
    assert!(d.row(d.bass).locked);
    assert_eq!(d.regions(d.bass), 0);
    for _ in 0..3 {
        d.s.redo().unwrap();
    }
    assert_eq!(d.regions(d.bass), 1);
    d.s.close().unwrap();
}

#[test]
fn a_locked_armed_track_from_a_file_is_not_recorded() {
    let _g = serial();
    let d = song(8);
    d.edit(locked(&d, &[d.bass], true)).unwrap();
    d.s.save().unwrap();
    d.s.close().unwrap();
    // Another program armed it.
    let file = d.pkg.join("project.json");
    let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(arm_locked(&mut v), 1);
    std::fs::write(&file, serde_json::to_vec(&v).unwrap()).unwrap();
    let s = Session::open(d.pkg.display().to_string()).unwrap();
    let d = Song { s, ..d };
    refused(d.record(false), "arm a track that has an input to record");
    d.arm(&[d.vox]);
    d.record_some();
    assert_eq!(d.s.record_state().unwrap().lanes.len(), 1);
    d.s.stop().unwrap();
    assert_eq!((d.regions(d.vox), d.regions(d.bass)), (1, 0));
    d.s.close().unwrap();
}

/// Arms every locked track in `v`; how many.
fn arm_locked(v: &mut serde_json::Value) -> usize {
    match v {
        serde_json::Value::Object(m) => {
            let here = m.get("locked") == Some(&true.into());
            if here {
                m.insert("arm".into(), true.into());
            }
            usize::from(here) + m.values_mut().map(arm_locked).sum::<usize>()
        }
        serde_json::Value::Array(a) => a.iter_mut().map(arm_locked).sum(),
        _ => 0,
    }
}

/// Vox (audio) and Notes (MIDI, which no file would save) record while
/// Bass's fader is ridden, up to where the song still records.
fn ride_while_recording(d: &Song) {
    d.mode(&[d.bass_strip], Mode::Touch);
    d.arm(&[d.vox, d.notes]);
    d.record_some();
    d.play_note(60);
    let said = d.ride(d.bass_strip, 0.7);
    assert!(said.is_empty(), "{said:?}");
    d.recorded(24_000);
}

fn takes_are_in(d: &Song) {
    assert_eq!(d.regions(d.vox), 1);
    assert_eq!(d.pitches(d.notes), vec![60]);
    assert!(d.written("Bass Out Fader").is_empty());
}

/// Review Focus 2.
#[test]
fn locking_another_track_never_costs_the_take() {
    let _g = serial();
    // In the drag that is open.
    let d = song(16);
    ride_while_recording(&d);
    d.s.begin_edit("Lock".into()).unwrap();
    let mut said = d.stop();
    assert_eq!(d.regions(d.vox), 0, "the take waits");
    d.s.edit_gesture(locked(&d, &[d.bass], true), None).unwrap();
    d.s.end_edit().unwrap();
    said.extend(d.s.idle().unwrap().problems);
    takes_are_in(&d);
    assert!(d.row(d.bass).locked);
    assert_eq!(said, vec![NOT_WRITTEN.to_string()]);
    assert_eq!(
        d.s.snapshot().unwrap().undo_label.as_deref(),
        Some("Record")
    );
    d.s.close().unwrap();
    // While a fader is held.
    let d = song(16);
    ride_while_recording(&d);
    let keys = fader(d.keys_strip);
    d.s.gesture(keys, Phase::Touch { value: Some(0.5) })
        .unwrap();
    let mut said = d.stop();
    assert_eq!(d.regions(d.vox), 0, "the take waits");
    d.edit(locked(&d, &[d.bass], true)).unwrap();
    d.s.gesture(keys, Phase::Release).unwrap();
    said.extend(d.s.idle().unwrap().problems);
    takes_are_in(&d);
    assert_eq!(said, vec![NOT_WRITTEN.to_string()]);
    d.s.close().unwrap();
    // Before Stop.
    let d = song(16);
    ride_while_recording(&d);
    d.edit(locked(&d, &[d.bass], true)).unwrap();
    assert_eq!(d.stop(), vec![NOT_WRITTEN.to_string()]);
    takes_are_in(&d);
    d.s.close().unwrap();
}

/// The take itself changes who plays a channel: Vox, an audio track on the
/// synth without an output, gets one with its first region. Locked Notes is
/// then the only track on the synth, so its ride is left out, and that alone.
#[test]
fn a_take_that_leaves_a_channel_to_a_locked_track_lands() {
    let _g = serial();
    for lock in [false, true] {
        let d = song(16);
        let dest = d.row(d.notes).midi_dest;
        let (seq, midi) = (d.seq, d.keys);
        for edit in [
            LaneEdit::SetOutput {
                seq,
                lane: d.vox,
                output: None,
            },
            LaneEdit::SetDest {
                seq,
                lane: d.vox,
                dest,
            },
            LaneEdit::SetInput {
                seq,
                lane: midi,
                input: Some(LaneInputRow::Midi {
                    port: Some("Pad".into()),
                    channel: None,
                }),
            },
        ] {
            d.edit(EditCommand::Lane { edit }).unwrap();
        }
        let strips = d.s.mixer().unwrap().strips;
        let synth = strips.iter().find(|x| x.name == "Built-in Synth").unwrap();
        d.mode(&[synth.id, d.bass_strip], Mode::Touch);
        d.edit(locked(&d, &[d.notes], lock)).unwrap();
        d.arm(&[d.vox, midi]);
        let step = d.s.snapshot().unwrap().undo_label;
        d.record_some();
        d.play_note(60);
        let mut said = d.ride(synth.id, 0.7);
        said.extend(d.ride(d.bass_strip, 0.8));
        d.recorded(24_000);
        said.extend(d.stop());
        assert_eq!(d.regions(d.vox), 1, "{lock}: {said:?}");
        assert_eq!(d.pitches(midi), vec![60], "{lock}");
        assert!(has(&d.written("Bass Out Fader"), 0.8), "{lock}");
        assert_eq!(has(&d.written("Built-in Synth Fader"), 0.7), !lock);
        let line = "Notes is locked. Its automation was not written.";
        assert_eq!(said, vec![line.to_string(); usize::from(lock)]);
        // All of it is one step.
        let label = || d.s.snapshot().unwrap().undo_label;
        assert_eq!(label().as_deref(), Some("Record"));
        d.s.undo().unwrap();
        assert_eq!(label(), step);
        assert_eq!((d.regions(d.vox), d.pitches(midi).len()), (0, 0));
        assert!(d.written("Bass Out Fader").is_empty());
        d.s.redo().unwrap();
        assert_eq!(d.regions(d.vox), 1);
        assert!(has(&d.written("Bass Out Fader"), 0.8));
        d.s.close().unwrap();
    }
}

/// The device goes away, or the disk fills: the takes land without the
/// locked track's automation, as at Stop.
#[test]
fn a_recording_that_ends_by_itself_keeps_the_take_beside_a_lock() {
    let _g = serial();
    let device: fn() = reset_host;
    let disk: fn() = || set_free_bytes(Some(50 << 20));
    for (end, why) in [
        (device, "audio device went away"),
        (disk, "disk is almost full"),
    ] {
        for in_drag in [false, true] {
            let d = song(16);
            ride_while_recording(&d);
            let lock = locked(&d, &[d.bass], true);
            if in_drag {
                d.s.begin_edit("Lock".into()).unwrap();
                d.s.edit_gesture(lock, None).unwrap();
            } else {
                d.edit(lock).unwrap();
            }
            end();
            let mut said = Vec::new();
            wait_until("the recording to end", || {
                said.extend(d.s.idle().unwrap().problems);
                !d.s.record_state().unwrap().recording
            });
            set_free_bytes(None);
            if in_drag {
                assert_eq!(d.regions(d.vox), 0, "the take waits");
                d.s.end_edit().unwrap();
            }
            said.extend(d.s.idle().unwrap().problems);
            takes_are_in(&d);
            assert!(said.iter().any(|p| p.contains(why)), "{said:?}");
            let n = said.iter().filter(|p| p.contains("is locked")).count();
            assert_eq!(n, 1, "{said:?}");
            assert!(said.contains(&NOT_WRITTEN.to_string()));
            assert!(!said.iter().any(|p| p.contains("could not be added")));
            d.s.close().unwrap();
        }
    }
}

/// A recording that wrote automation alone, locked in the drag it waits
/// for: nothing is written, and nothing else is said. Without the drag the
/// lock is gone and the automation lands.
#[test]
fn a_recording_of_automation_alone_waits_for_the_locks_drag() {
    let _g = serial();
    for kept in [true, false] {
        let d = song(16);
        d.mode(&[d.bass_strip], Mode::Touch);
        d.arm(&[d.notes]);
        d.record_some();
        let mut said = d.ride(d.bass_strip, 0.7);
        d.s.begin_edit("Lock".into()).unwrap();
        said.extend(d.stop());
        d.s.edit_gesture(locked(&d, &[d.bass], true), None).unwrap();
        if kept {
            d.s.end_edit().unwrap();
        } else {
            d.s.abort_edit().unwrap();
        }
        said.extend(d.s.idle().unwrap().problems);
        assert_eq!(d.row(d.bass).locked, kept);
        if kept {
            assert_eq!(d.s.lanes(d.seq).unwrap().len(), 4);
            assert_eq!(said, vec![NOT_WRITTEN.to_string()]);
        } else {
            assert!(has(&d.written("Bass Out Fader"), 0.7));
            assert!(said.is_empty(), "{said:?}");
        }
        d.s.close().unwrap();
    }
}

/// Saved while recording, then closed, also with a fader still held or the
/// lock in a drag that is still open: the file holds the takes.
#[test]
fn save_and_close_with_a_track_locked_meanwhile_keeps_the_take() {
    let _g = serial();
    for held in ["nothing", "fader", "drag"] {
        let d = song(16);
        ride_while_recording(&d);
        d.s.save().unwrap();
        d.edit(hidden(&d, &[d.keys], true)).unwrap();
        let lock = locked(&d, &[d.bass], true);
        if held == "drag" {
            d.s.begin_edit("Lock".into()).unwrap();
            d.s.edit_gesture(lock, None).unwrap();
        } else {
            d.edit(lock).unwrap();
        }
        if held == "fader" {
            d.s.gesture(fader(d.keys_strip), Phase::Touch { value: Some(0.5) })
                .unwrap();
        }
        d.s.close().unwrap();
        let s = Session::open(d.pkg.display().to_string()).unwrap();
        let d = Song { s, ..d };
        takes_are_in(&d);
        assert!(d.row(d.bass).locked && d.row(d.keys).hidden, "{held}");
        assert!(d.s.recovered_recordings().unwrap().is_empty());
        d.s.close().unwrap();
    }
}

/// Every pass of a looped recording lands, and so does the automation of
/// the passes before the lock.
#[test]
fn loop_passes_of_a_recording_survive_a_lock() {
    let _g = serial();
    let d = song(1);
    d.mode(&[d.bass_strip], Mode::Touch);
    d.arm(&[d.vox]);
    d.record(true).unwrap();
    d.recorded(4800);
    let mut said = d.ride(d.bass_strip, 0.7);
    wait_until("the first pass to land", || {
        said.extend(d.s.idle().unwrap().problems);
        has(&d.written("Bass Out Fader"), 0.7)
    });
    let landed = d.written("Bass Out Fader");
    d.edit(locked(&d, &[d.bass], true)).unwrap();
    said.extend(d.ride(d.bass_strip, 0.9));
    wait_until("pass 3", || {
        said.extend(d.s.idle().unwrap().problems);
        d.s.record_state().unwrap().pass >= 3
    });
    d.recorded(2 * 96_000 + 48_000);
    said.extend(d.stop());
    assert_eq!(d.row(d.vox).take_count, 4, "three passes");
    assert_eq!(d.regions(d.vox), 1);
    assert_eq!(d.written("Bass Out Fader"), landed);
    assert_eq!(said, vec![NOT_WRITTEN.to_string()]);
    d.s.close().unwrap();
}

/// A take a crash left goes onto a track of its own, whatever is locked or
/// hidden.
#[test]
fn a_recovered_take_lands_beside_locked_tracks() {
    let _g = serial();
    let d = song(8);
    d.arm(&[d.vox]);
    d.record_some();
    d.edit(locked(&d, &[d.bass, d.keys, d.notes], true))
        .unwrap();
    d.edit(hidden(&d, &[d.keys], true)).unwrap();
    d.s.save().unwrap();
    vizdaw_ffi::session::simulate_crash(Arc::clone(&d.s));
    reset_host();
    let s = Session::open(d.pkg.display().to_string()).unwrap();
    let d = Song { s, ..d };
    assert_eq!(d.s.recovered_recordings().unwrap().len(), 1);
    d.edit(locked(&d, &[d.vox], true)).unwrap();
    d.s.recover_recordings(true).unwrap();
    let rows = d.s.lanes(d.seq).unwrap();
    assert_eq!((rows.len(), rows[4].region_count), (5, 1));
    assert!(!rows[4].locked && !rows[4].hidden);
    d.s.close().unwrap();
}

#[test]
fn riding_a_locked_fader_writes_nothing() {
    let _g = serial();
    for mode in [Mode::Touch, Mode::Latch, Mode::Write, Mode::Trim] {
        let d = song(16);
        d.mode(&[d.bass_strip], mode);
        d.edit(locked(&d, &[d.bass], true)).unwrap();
        for to in [0.7, 0.8] {
            let before = d.s.lanes(d.seq).unwrap().len();
            d.play();
            let mut said = d.ride(d.bass_strip, to);
            said.extend(d.ride(d.bass_strip, to));
            said.extend(d.stop());
            assert_eq!(said, vec![NOT_WRITTEN.to_string()], "{mode:?}");
            assert_eq!(d.s.lanes(d.seq).unwrap().len(), before, "{mode:?}");
            assert!(d.written("Bass Out Fader").is_empty(), "{mode:?}");
            // As when stopped.
            assert!(close(d.gain(d.bass_strip), fader_db(to)), "{mode:?}");
        }
        d.s.close().unwrap();
    }
}

/// Held since before Play: said when the hand moves it, not when the pass
/// starts, and once.
#[test]
fn a_locked_fader_held_over_play_is_said_when_it_moves() {
    let _g = serial();
    for mode in [Mode::Touch, Mode::Write] {
        let d = song(16);
        d.mode(&[d.bass_strip], mode);
        d.edit(locked(&d, &[d.bass], true)).unwrap();
        let t = fader(d.bass_strip);
        d.s.gesture(t, Phase::Touch { value: Some(0.5) }).unwrap();
        d.play();
        let said = d.pace();
        assert!(said.is_empty(), "{mode:?}: {said:?}");
        let mut said = Vec::new();
        for value in [0.6, 0.7] {
            d.s.gesture(t, Phase::Value { value }).unwrap();
            said.extend(d.pace());
        }
        d.s.gesture(t, Phase::Release).unwrap();
        said.extend(d.stop());
        assert_eq!(said, vec![NOT_WRITTEN.to_string()], "{mode:?}");
        assert!(close(d.gain(d.bass_strip), fader_db(0.7)), "{mode:?}");
        d.s.close().unwrap();
    }
}

/// A hand that takes the fader without moving it is not told anything.
#[test]
fn a_locked_fader_that_does_not_move_is_silent() {
    let _g = serial();
    let d = song(16);
    d.mode(&[d.bass_strip], Mode::Touch);
    d.edit(locked(&d, &[d.bass], true)).unwrap();
    d.play();
    let t = fader(d.bass_strip);
    d.s.gesture(t, Phase::Touch { value: None }).unwrap();
    let mut said = d.pace();
    d.s.gesture(t, Phase::Release).unwrap();
    said.extend(d.stop());
    assert!(said.is_empty(), "{said:?}");
    d.s.close().unwrap();
}

#[test]
fn a_write_pass_skips_only_the_locked_track() {
    let _g = serial();
    let d = song(16);
    d.mode(&[d.bass_strip, d.keys_strip], Mode::Write);
    d.edit(locked(&d, &[d.bass], true)).unwrap();
    d.play();
    wait_until("a beat", || d.tick() > Q);
    let said = d.stop();
    assert!(!d.written("Keys Out Fader").is_empty());
    let names: Vec<String> =
        d.s.lanes(d.seq)
            .unwrap()
            .into_iter()
            .map(|l| l.name)
            .collect();
    assert!(
        !names.iter().any(|n| n.starts_with("Bass Out")),
        "{names:?}"
    );
    assert!(said.is_empty(), "no hand moved it: {said:?}");
    d.s.close().unwrap();
}

#[test]
fn a_grouped_fader_writes_for_its_unlocked_members() {
    let _g = serial();
    // Led by the unlocked member, then by the locked one.
    for keys_leads in [true, false] {
        let d = song(16);
        let list = format!("{},{}", d.bass_strip, d.keys_strip);
        let text = |name: &str, value: &str| ControlArg {
            name: name.into(),
            value: ControlValue::Text {
                value: value.into(),
            },
        };
        d.s.run_mixer(
            "mixer.new_group".into(),
            vec![text("strips", &list), text("name", "Low")],
        )
        .unwrap();
        d.mode(&[d.bass_strip, d.keys_strip], Mode::Touch);
        d.edit(locked(&d, &[d.bass], true)).unwrap();
        d.play();
        let leader = if keys_leads {
            d.keys_strip
        } else {
            d.bass_strip
        };
        let mut said = d.ride(leader, 0.7);
        said.extend(d.stop());
        assert!(has(&d.written("Keys Out Fader"), 0.7), "{keys_leads}");
        assert!(d.written("Bass Out Fader").is_empty(), "{keys_leads}");
        assert!(close(d.gain(d.bass_strip), fader_db(0.7)));
        assert!(close(d.gain(d.keys_strip), 0.0), "it writes");
        assert_eq!(said, vec![NOT_WRITTEN.to_string()], "{keys_leads}");
        d.s.close().unwrap();
    }
}

#[test]
fn locking_during_a_pass_keeps_what_landed() {
    let _g = serial();
    let d = song(1);
    d.mode(&[d.bass_strip, d.keys_strip], Mode::Touch);
    d.s.set_loop(true).unwrap();
    d.play();
    let mut said = d.ride(d.bass_strip, 0.7);
    wait_until("the first pass to land", || {
        said.extend(d.s.idle().unwrap().problems);
        has(&d.written("Bass Out Fader"), 0.7)
    });
    let landed = d.written("Bass Out Fader");
    // Held while the lock comes: what the hand writes after it is left out.
    let t = fader(d.bass_strip);
    d.s.gesture(t, Phase::Touch { value: Some(0.9) }).unwrap();
    said.extend(d.pace());
    d.edit(locked(&d, &[d.bass], true)).unwrap();
    d.s.gesture(t, Phase::Value { value: 0.95 }).unwrap();
    said.extend(d.pace());
    d.s.gesture(t, Phase::Release).unwrap();
    said.extend(d.ride(d.keys_strip, 0.8));
    said.extend(d.stop());
    assert_eq!(d.written("Bass Out Fader"), landed);
    assert!(has(&d.written("Keys Out Fader"), 0.8), "the rest lands");
    assert_eq!(said, vec![NOT_WRITTEN.to_string()]);
    d.s.close().unwrap();
}

#[test]
fn move_record_arm_skips_locked_and_hidden() {
    let _g = serial();
    let d = song(8);
    d.edit(locked(&d, &[d.bass], true)).unwrap();
    d.edit(hidden(&d, &[d.keys], true)).unwrap();
    d.arm(&[d.vox]);
    let on = |d: &Song| -> Vec<String> {
        let rows = d.s.lanes(d.seq).unwrap().into_iter();
        rows.filter(|l| l.arm).map(|l| l.name).collect()
    };
    d.s.move_record_arm(d.seq, true).unwrap();
    assert_eq!(on(&d), ["Notes"]);
    d.s.move_record_arm(d.seq, false).unwrap();
    assert_eq!(on(&d), ["Vox"]);
    // Nothing left to step onto.
    d.edit(locked(&d, &[d.notes], true)).unwrap();
    refused(
        d.s.move_record_arm(d.seq, true),
        "there is no track after the armed one",
    );
    assert_eq!(on(&d), ["Vox"]);
    d.s.close().unwrap();
}

/// A controller's arm button asks for this edit (`surface_arm` in the app).
#[test]
fn arming_a_locked_track_from_a_controller_is_refused() {
    let _g = serial();
    let d = song(8);
    d.edit(locked(&d, &[d.bass], true)).unwrap();
    refused(d.edit(armed(&d, d.bass, true)), NOT_CHANGED);
    assert!(!d.row(d.bass).arm);
    d.s.close().unwrap();
}

#[test]
fn an_mpe_report_for_a_locked_track_is_dropped() {
    let _g = serial();
    let d = song(8);
    let full = MpeRow {
        zone: MpeZoneRow::Lower,
        members: 15,
        bend_range: 48,
    };
    for edit in [
        LaneEdit::SetMpe {
            seq: d.seq,
            lane: d.notes,
            mpe: Some(full),
        },
        LaneEdit::SetMonitor {
            seq: d.seq,
            lane: d.notes,
            monitor: MonitorModeRow::Input,
        },
    ] {
        d.edit(EditCommand::Lane { edit }).unwrap();
    }
    d.play();
    d.stop();
    let report = |members: u8| {
        let m = vec![0xB0, 101, 0, 0xB0, 100, 6, 0xB0, 6, members];
        assert!(d.s.inject_midi("Pad".into(), m).unwrap());
    };
    let members = || d.row(d.notes).mpe.map(|m| m.members);
    // Heard while it is not locked.
    report(7);
    wait_until("the report", || {
        d.s.idle().unwrap();
        members() == Some(7)
    });
    d.edit(locked(&d, &[d.notes], true)).unwrap();
    let before = d.s.snapshot().unwrap().version;
    report(5);
    for _ in 0..40 {
        assert_eq!(d.s.idle().unwrap().problems, Vec::<String>::new());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(members(), Some(7));
    assert_eq!(d.s.snapshot().unwrap().version, before);
    // Dropped, not kept for later.
    d.edit(locked(&d, &[d.notes], false)).unwrap();
    d.s.idle().unwrap();
    assert_eq!(members(), Some(7));
    d.s.close().unwrap();
}

fn job(d: &Song, id: u64) -> JobRow {
    wait_until("the job", || {
        d.s.idle().unwrap();
        d.s.job(id).unwrap().state != JobStateRow::Running
    });
    d.s.job(id).unwrap()
}

fn tone(path: &Path, frames: usize) {
    let mut w = CafWriter::create(path, 48_000, 1, BitDepth::Int24, WriteMode::Normal).unwrap();
    w.write(&vec![0.25; frames]).unwrap();
    w.finish().unwrap();
}

/// `region.reload_external` runs `external_edit` and `apply_external_edit`.
#[test]
fn a_file_edited_elsewhere_waits_for_unlock() {
    let _g = serial();
    let d = song(8);
    let src = d.dir.path().join("tone.caf");
    tone(&src, 48_000);
    let target = ImportTargetRow {
        seq: d.seq,
        lane: Some(d.bass),
        tick: 0,
    };
    let id =
        d.s.import_audio(vec![src.display().to_string()], Some(target))
            .unwrap();
    assert_eq!(job(&d, id).state, JobStateRow::Done);
    let region = d.events(d.bass)[0].clone();
    let copy = d.s.open_external(region.id).unwrap().path;
    // The other program saves a shorter file.
    std::fs::remove_file(&copy).unwrap();
    tone(Path::new(&copy), 12_000);
    let edited = std::fs::read(&copy).unwrap();
    d.edit(locked(&d, &[d.bass], true)).unwrap();
    let media = d.s.media().unwrap().len();
    let id = d.s.apply_external_edit(region.id, copy.clone()).unwrap();
    let j = job(&d, id);
    assert_eq!(j.state, JobStateRow::Failed);
    assert_eq!(j.message.as_deref(), Some(NOT_CHANGED));
    assert_eq!(d.events(d.bass)[0], region);
    assert_eq!(d.s.media().unwrap().len(), media);
    // The file stays, over a save too.
    d.s.save().unwrap();
    assert_eq!(std::fs::read(&copy).unwrap(), edited);
    d.edit(locked(&d, &[d.bass], false)).unwrap();
    let ExternalEditStateRow::Copy { row } = d.s.external_edit(region.id).unwrap() else {
        panic!("the copy is gone");
    };
    assert_eq!(row.path, copy);
    let id = d.s.apply_external_edit(region.id, copy).unwrap();
    assert_eq!(job(&d, id).state, JobStateRow::Done);
    assert_eq!(d.events(d.bass)[0].frames, 12_000);
    d.s.close().unwrap();
}
