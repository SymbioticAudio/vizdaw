//! Step entry in the app (Swift `StepEntryTests`, minus the keyboard
//! slots, and the step rows of `KeyBindingsTests`): turning it on, its
//! keys, typed and played notes, the summary and editor-state row, its
//! end when the sequence or track goes, the refusals, and the key lookup
//! with the number row reserved.

mod support;

use std::sync::Arc;

use core_control::bindings::{Chord, KeyPlace, Keymap, OPTION};
use core_control::registry::ArgValue;
use core_control::{ControlError, ErrorCode};
use support::{FakeSession, demo_fake};
use vizdaw_app::commands::{self, Ran, enabled, is_on, run};
use vizdaw_app::step_entry::{
    self, NO_TRACK, OFF, PLAYING, SEQUENCE_CHANGED, STEP_COMMANDS, TRACK_GONE, TYPED_VELOCITY,
};
use vizdaw_app::{DocumentModel, Prefs};
use vizdaw_ffi::NoteInRow;
use vizdaw_ffi::VizError;
use vizdaw_ffi::control::StepEntryStateRow;
use vizdaw_ffi::edit::LaneRef;
use vizdaw_ffi::step::{NoteValueRow, StepInputRow, StepNoteRow, StepResultRow};

const TEXT: &str = "A text field has the keyboard.";

fn demo() -> (Arc<FakeSession>, DocumentModel) {
    let f = Arc::new(demo_fake());
    let doc = DocumentModel::new(f.clone()).unwrap();
    (f, doc)
}

fn go(id: &str, doc: &mut DocumentModel) -> Result<Ran, ControlError> {
    run(id, &[], doc)
}

fn flag(name: &str, on: bool) -> Vec<(String, ArgValue)> {
    vec![(name.to_owned(), ArgValue::Flag(on))]
}

fn pitches(text: &str) -> Vec<(String, ArgValue)> {
    vec![("pitches".to_owned(), ArgValue::Text(text.to_owned()))]
}

fn refusal(r: Result<Ran, ControlError>) -> (ErrorCode, String) {
    let e = r.expect_err("expected a refusal");
    (e.code, e.message)
}

fn tick(f: &FakeSession) -> i64 {
    use vizdaw_app::DocSession;
    f.transport().unwrap().tick
}

fn inputs(f: &FakeSession) -> Vec<StepInputRow> {
    f.step_inputs().into_iter().map(|(_, _, i)| i).collect()
}

/// A new snapshot version, so the model reads the tracks again.
fn bump(doc: &mut DocumentModel) {
    let mut s = doc.snapshot().clone();
    s.version += 1;
    doc.apply(s);
}

fn note(pitch: u8, on: bool) -> NoteInRow {
    NoteInRow {
        pitch,
        velocity: if on { 0x8000 } else { 0 },
        channel: 0,
        on,
    }
}

/// The fake's answer that keeps keys held until let go.
fn holding(f: &FakeSession, state: &vizdaw_ffi::step::StepStateRow, input: &StepInputRow) {
    let mut r = state.clone();
    match input {
        StepInputRow::NoteOn { note } => r.held.push(note.pitch),
        StepInputRow::NoteOff { pitch } => r.held.retain(|p| p != pitch),
        _ => {}
    }
    f.script_step(StepResultRow {
        state: r,
        snapshot: None,
        moved: false,
    });
}

#[test]
fn step_entry_starts_on_the_selected_track_at_the_position() {
    let (f, mut m) = demo();
    f.set_transport(|t| t.tick = 61_440);
    go("step.entry", &mut m).unwrap();
    let s = m.step_entry();
    assert!(s.is_on());
    assert_eq!(
        s.target(),
        Some(LaneRef { seq: 3, lane: 30 }),
        "the first track"
    );
    let st = s.state().unwrap();
    assert_eq!((st.tick, st.value), (61_440, NoteValueRow::Quarter));
    assert_eq!(
        m.step_summary().as_deref(),
        Some("Step Entry · Groove · 1/4")
    );
    go("step.entry", &mut m).unwrap();
    assert!(!m.step_entry_on(), "toggled off");
    m.select_track(31, false);
    run("step.entry", &flag("on", true), &mut m).unwrap();
    assert_eq!(
        m.step_entry().target(),
        Some(LaneRef { seq: 3, lane: 31 }),
        "the selected track"
    );
    run("step.entry", &flag("on", true), &mut m).unwrap();
    assert!(m.step_entry_on(), "on stays on");
    run("step.entry", &flag("on", false), &mut m).unwrap();
    assert!(!m.step_entry_on());
    f.set_playing(true);
    assert_eq!(
        refusal(go("step.entry", &mut m)),
        (ErrorCode::Unavailable, PLAYING.into())
    );
    f.set_playing(false);
    m.select(None);
    assert_eq!(
        refusal(go("step.entry", &mut m)),
        (ErrorCode::Unavailable, NO_TRACK.into())
    );
}

#[test]
fn step_keys_send_inputs_and_steps_move_the_transport() {
    let (f, mut m) = demo();
    assert_eq!(
        refusal(go("step.rest", &mut m)),
        (ErrorCode::Unavailable, OFF.into())
    );
    go("step.entry", &mut m).unwrap();
    go("step.eighth", &mut m).unwrap();
    assert_eq!(
        inputs(&f).last(),
        Some(&StepInputRow::Value {
            value: NoteValueRow::Eighth
        })
    );
    assert_eq!(tick(&f), 0, "a value is no step");
    go("step.rest", &mut m).unwrap();
    assert_eq!(inputs(&f).last(), Some(&StepInputRow::Rest));
    assert_eq!(tick(&f), 7_680, "the transport follows");
    let version = m.snapshot().version;
    run("step.notes", &pitches("C4 E4"), &mut m).unwrap();
    let typed = |pitch| StepNoteRow {
        pitch,
        velocity: TYPED_VELOCITY,
    };
    assert_eq!(TYPED_VELOCITY, 100 << 9);
    assert_eq!(
        inputs(&f).last(),
        Some(&StepInputRow::Notes {
            notes: vec![typed(60), typed(64)]
        })
    );
    assert!(
        m.snapshot().version > version,
        "the new document is applied"
    );
    assert_eq!(m.undo_title(), "Undo Step Entry");
    f.set_transport(|t| t.tick = 0);
    go("step.tie", &mut m).unwrap();
    assert_eq!(
        m.step_entry().state().unwrap().tick,
        0,
        "moving the transport moves the next step"
    );
    let (code, message) = refusal(run("step.notes", &pitches("H9"), &mut m));
    assert_eq!(code, ErrorCode::Failed);
    assert!(message.contains("not a pitch"), "{message}");
    for (id, input) in [
        ("step.dot", StepInputRow::Dot),
        ("step.triplet", StepInputRow::Triplet),
        ("step.delete_last", StepInputRow::DeleteLast),
        (
            "step.whole",
            StepInputRow::Value {
                value: NoteValueRow::Whole,
            },
        ),
        (
            "step.half",
            StepInputRow::Value {
                value: NoteValueRow::Half,
            },
        ),
        (
            "step.quarter",
            StepInputRow::Value {
                value: NoteValueRow::Quarter,
            },
        ),
        (
            "step.sixteenth",
            StepInputRow::Value {
                value: NoteValueRow::Sixteenth,
            },
        ),
        (
            "step.thirty_second",
            StepInputRow::Value {
                value: NoteValueRow::ThirtySecond,
            },
        ),
    ] {
        go(id, &mut m).unwrap();
        assert_eq!(inputs(&f).last(), Some(&input), "{id}");
    }
    assert!(f.step_inputs().iter().all(|(s, l, _)| (*s, *l) == (3, 30)));
}

#[test]
fn the_summary_names_the_value_dot_and_triplet() {
    let (_f, mut m) = demo();
    assert_eq!(m.step_summary(), None, "off");
    go("step.entry", &mut m).unwrap();
    go("step.eighth", &mut m).unwrap();
    go("step.dot", &mut m).unwrap();
    assert_eq!(
        m.step_summary().as_deref(),
        Some("Step Entry · Groove · 1/8 dotted")
    );
    go("step.triplet", &mut m).unwrap();
    assert_eq!(
        m.step_summary().as_deref(),
        Some("Step Entry · Groove · 1/8 dotted triplet")
    );
    for (v, title, wire) in [
        (NoteValueRow::Whole, "1/1", "whole"),
        (NoteValueRow::Half, "1/2", "half"),
        (NoteValueRow::Quarter, "1/4", "quarter"),
        (NoteValueRow::Eighth, "1/8", "eighth"),
        (NoteValueRow::Sixteenth, "1/16", "sixteenth"),
        (NoteValueRow::ThirtySecond, "1/32", "thirty_second"),
    ] {
        assert_eq!(step_entry::title(v), title);
        assert_eq!(step_entry::wire_name(v), wire);
    }
}

#[test]
fn the_editor_state_shows_step_entry() {
    let (f, mut m) = demo();
    assert_eq!(m.step_state_row(), None);
    go("step.entry", &mut m).unwrap();
    go("step.thirty_second", &mut m).unwrap();
    go("step.rest", &mut m).unwrap();
    assert_eq!(
        m.step_state_row(),
        Some(StepEntryStateRow {
            seq: 3,
            lane: 30,
            tick: 1_920,
            value: "thirty_second".into(),
            dotted: false,
            triplet: false,
            steps: 1,
        })
    );
    f.set_transport(|t| t.tick = 61_440);
    assert_eq!(
        m.step_state_row().map(|r| r.tick),
        Some(61_440),
        "the transport's position, not the last input's"
    );
    m.select(Some(1));
    assert_eq!(m.step_state_row(), None, "ended step entry is not shown");
}

#[test]
fn a_refused_step_shows_in_the_status_line() {
    let (f, mut m) = demo();
    go("step.entry", &mut m).unwrap();
    f.fail_next(
        "step_entry",
        VizError::Model {
            message: "a reference cannot contain itself".into(),
        },
    );
    assert_eq!(
        refusal(go("step.rest", &mut m)),
        (
            ErrorCode::Failed,
            "a reference cannot contain itself".into()
        )
    );
    assert_eq!(m.status(), Some("a reference cannot contain itself"));
    assert_eq!(m.step_entry().state().unwrap().tick, 0, "the state stays");
    f.fail_next(
        "step_entry",
        VizError::Busy {
            message: "The engine is busy.".into(),
        },
    );
    assert_eq!(refusal(go("step.rest", &mut m)).0, ErrorCode::Busy);
}

#[test]
fn played_notes_go_to_step_entry() {
    let (f, mut m) = demo();
    go("step.entry", &mut m).unwrap();
    m.receive_step_notes(&[note(60, true), note(60, false)]);
    assert_eq!(
        inputs(&f),
        [
            StepInputRow::NoteOn {
                note: StepNoteRow {
                    pitch: 60,
                    velocity: 0x8000
                }
            },
            StepInputRow::NoteOff { pitch: 60 }
        ]
    );
}

#[test]
fn a_refused_note_off_does_not_stick_the_chord() {
    let (f, mut m) = demo();
    go("step.entry", &mut m).unwrap();
    let st = m.step_entry().state().unwrap().clone();
    let on = StepInputRow::NoteOn {
        note: StepNoteRow {
            pitch: 60,
            velocity: 0x8000,
        },
    };
    holding(&f, &st, &on);
    m.receive_step_notes(&[note(60, true)]);
    assert_eq!(m.step_entry().state().unwrap().held, [60]);
    // The key let go while playing: refused, and the held keys forgotten.
    f.set_playing(true);
    m.receive_step_notes(&[note(60, false)]);
    f.set_playing(false);
    let st = m.step_entry().state().unwrap();
    assert!(
        st.held.is_empty() && st.chord.is_empty(),
        "the stale key was let go"
    );
}

#[test]
fn a_note_off_refused_for_any_reason_does_not_stick_the_chord() {
    let (f, mut m) = demo();
    go("step.entry", &mut m).unwrap();
    let st = m.step_entry().state().unwrap().clone();
    let on = StepInputRow::NoteOn {
        note: StepNoteRow {
            pitch: 60,
            velocity: 0x8000,
        },
    };
    holding(&f, &st, &on);
    m.receive_step_notes(&[note(60, true)]);
    f.fail_next(
        "step_entry",
        VizError::Model {
            message: "busy".into(),
        },
    );
    m.receive_step_notes(&[note(60, false)]);
    let st = m.step_entry().state().unwrap();
    assert!(
        st.held.is_empty() && st.chord.is_empty(),
        "the stale key was let go"
    );
    // Other refused inputs keep the held keys.
    let mut held = st.clone();
    held.held = vec![64];
    f.script_step(StepResultRow {
        state: held,
        snapshot: None,
        moved: false,
    });
    m.receive_step_notes(&[note(64, true)]);
    f.fail_next(
        "step_entry",
        VizError::Model {
            message: "no".into(),
        },
    );
    let _ = go("step.rest", &mut m);
    assert_eq!(m.step_entry().state().unwrap().held, [64]);
}

#[test]
fn toggling_step_entry_forgets_a_half_held_chord() {
    let (f, mut m) = demo();
    go("step.entry", &mut m).unwrap();
    let st = m.step_entry().state().unwrap().clone();
    let on = StepInputRow::NoteOn {
        note: StepNoteRow {
            pitch: 60,
            velocity: 0x8000,
        },
    };
    holding(&f, &st, &on);
    m.receive_step_notes(&[note(60, true)]);
    assert!(!m.step_entry().state().unwrap().held.is_empty());
    go("step.entry", &mut m).unwrap();
    go("step.entry", &mut m).unwrap();
    let st = m.step_entry().state().unwrap();
    assert!(st.held.is_empty() && st.chord.is_empty());
}

#[test]
fn check_marks_and_enablement_follow_the_state() {
    let (_f, mut m) = demo();
    assert!(!is_on("step.entry", &m) && !enabled("step.rest", &m));
    assert!(enabled("step.entry", &m));
    go("step.entry", &mut m).unwrap();
    assert!(is_on("step.entry", &m));
    assert!(is_on("step.quarter", &m) && !is_on("step.eighth", &m));
    assert!(enabled("step.rest", &m) && !is_on("step.dot", &m));
    go("step.dot", &mut m).unwrap();
    go("step.triplet", &mut m).unwrap();
    assert!(is_on("step.dot", &m) && is_on("step.triplet", &m));
    for id in STEP_COMMANDS {
        assert!(enabled(id, &m), "{id}");
    }
}

#[test]
fn step_entry_ends_at_once_when_another_sequence_is_shown() {
    let (f, mut m) = demo();
    go("step.entry", &mut m).unwrap();
    m.select(Some(1));
    assert!(!m.step_entry_on());
    assert_eq!(m.status(), Some(SEQUENCE_CHANGED), "said when it ends");
    assert!(!is_on("step.entry", &m), "the menu's check mark is off");
    let before = f.step_inputs().len();
    assert_eq!(
        refusal(go("step.rest", &mut m)),
        (ErrorCode::Unavailable, OFF.into())
    );
    assert_eq!(f.step_inputs().len(), before);
    go("step.entry", &mut m).unwrap();
    assert_eq!(
        m.step_entry().target().map(|t| t.seq),
        Some(1),
        "one T starts it in the shown sequence"
    );
}

#[test]
fn step_entry_ends_at_once_when_its_track_is_gone() {
    let (f, mut m) = demo();
    go("step.entry", &mut m).unwrap();
    f.set_lanes(3, vec![support::lane_row(31, "Chords", false)]);
    bump(&mut m);
    assert!(!m.step_entry_on());
    assert_eq!(m.status(), Some(TRACK_GONE), "said when it ends");
    let before = f.step_inputs().len();
    assert!(go("step.rest", &mut m).is_err());
    assert_eq!(f.step_inputs().len(), before);
}

/// Record is refused while step entry is on (the model, not a flag).
#[test]
fn record_is_refused_during_step_entry() {
    let (f, mut m) = demo();
    go("step.entry", &mut m).unwrap();
    assert_eq!(
        refusal(go("transport.record", &mut m)),
        (ErrorCode::Failed, vizdaw_app::record::STEP_ENTRY_ON.into())
    );
    assert_eq!(f.count("record(3)"), 0);
}

/// Swift M-3: while playing, a step key is refused and used up (Delete
/// must not reach the editor and delete the selection).
#[test]
fn step_keys_while_playing_are_used_up() {
    let (f, mut m) = demo();
    go("step.entry", &mut m).unwrap();
    f.set_playing(true);
    let before = f.step_inputs().len();
    assert_eq!(
        refusal(commands::perform_from_menu("step.delete_last", &mut m)),
        (ErrorCode::Failed, PLAYING.into())
    );
    assert_eq!(m.status(), Some(PLAYING));
    assert_eq!(f.step_inputs().len(), before);
}

/// Swift M-5: with a text field typed in, the step commands wait
/// (step.notes, the channel's alone, still runs).
#[test]
fn step_keys_wait_while_a_text_field_has_the_keyboard() {
    let (f, mut m) = demo();
    m.begin_text_editing("sheet");
    assert_eq!(
        refusal(go("step.entry", &mut m)),
        (ErrorCode::Unavailable, TEXT.into())
    );
    assert!(!m.step_entry_on() && !enabled("step.entry", &m));
    m.end_text_editing("sheet");
    go("step.entry", &mut m).unwrap();
    m.begin_text_editing("sheet");
    let before = f.step_inputs().len();
    assert_eq!(
        refusal(go("step.delete_last", &mut m)),
        (ErrorCode::Unavailable, TEXT.into())
    );
    assert_eq!(
        refusal(go("step.entry", &mut m)),
        (ErrorCode::Unavailable, TEXT.into())
    );
    assert!(m.step_entry_on(), "T does not end it behind the sheet");
    assert!(!enabled("step.rest", &m));
    assert_eq!(f.step_inputs().len(), before);
    run("step.notes", &pitches("C4"), &mut m).unwrap();
    assert_eq!(f.step_inputs().len(), before + 1);
}

/// Swift item 7: the engine's state is read before the playing check,
/// and the menu's enablement matches what running would do.
#[test]
fn step_entry_reads_the_transport_first_and_the_menu_matches() {
    let (f, mut m) = demo();
    f.set_playing(true);
    assert_eq!(
        refusal(go("step.entry", &mut m)),
        (ErrorCode::Unavailable, PLAYING.into()),
        "not the stale cache"
    );
    assert!(!enabled("step.entry", &m));
    f.set_playing(false);
    let _ = m.poll_transport();
    go("step.entry", &mut m).unwrap();
    f.set_playing(true);
    let before = f.step_inputs().len();
    assert_eq!(
        refusal(go("step.rest", &mut m)),
        (ErrorCode::Failed, PLAYING.into())
    );
    assert_eq!(f.step_inputs().len(), before);
    assert!(
        !enabled("step.rest", &m),
        "step inputs are off while playing"
    );
    f.set_playing(false);
    let _ = m.poll_transport();
    go("step.entry", &mut m).unwrap();
    f.set_lanes(3, vec![]);
    bump(&mut m);
    assert!(!enabled("step.entry", &m), "no track to enter into");
    assert!(go("step.entry", &mut m).is_err());
}

/// Only rest, tie and Delete Last Step repeat while held (Swift
/// `KeyDispatch.repeating`, the step rows).
#[test]
fn only_rest_tie_and_delete_last_repeat() {
    for id in STEP_COMMANDS {
        let repeats = matches!(*id, "step.rest" | "step.tie" | "step.delete_last");
        assert_eq!(step_entry::repeats(id), repeats, "{id}");
    }
}

/// Swift `stepKeysWinOnlyDuringStepEntry` and the reserve rows of
/// `KeyBindingsTests`: step entry's keys first while it is on, the number
/// row the locators' when reserved.
#[test]
fn step_keys_win_only_during_step_entry() {
    let keys = Keymap::default();
    let entering = KeyPlace {
        step_entry: true,
        ..KeyPlace::default()
    };
    let one = Chord::of_slot("1", 0).unwrap();
    let dot = Chord::of_slot(".", 0).unwrap();
    let alt2 = Chord::of_slot("2", OPTION).unwrap();
    assert_eq!(
        keys.lookup(one, KeyPlace::default(), false),
        Some("locator.go_1")
    );
    assert_eq!(keys.lookup(one, entering, false), Some("step.whole"));
    assert_eq!(
        keys.lookup(dot, KeyPlace::default(), false),
        Some("transport.next_marker")
    );
    assert_eq!(keys.lookup(dot, entering, false), Some("step.dot"));
    assert_eq!(keys.lookup(one, entering, true), Some("locator.go_1"));
    assert_eq!(
        keys.lookup(dot, entering, true),
        Some("step.dot"),
        "only the number row"
    );
    assert_eq!(keys.lookup(alt2, entering, false), Some("locator.set_2"));
}

/// The reserve-number-row preference: off by default, kept in the file.
#[test]
fn reserve_number_row_is_a_preference() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("preferences.json");
    let mut p = Prefs::at(&path);
    assert!(!p.reserve_number_row());
    p.set_reserve_number_row(true).unwrap();
    assert!(Prefs::at(&path).reserve_number_row());
    assert!(!Prefs::in_memory().reserve_number_row());
}

#[test]
fn keyboard_slots_play_their_sequence_or_enter_a_reference() {
    let (f, mut m) = demo();
    assert_eq!(m.press_slot(1), Ok(()));
    assert_eq!(m.selected_seq(), Some(1));
    assert_eq!(f.plays_from().last(), Some(&(1, 0, None)));
    f.set_playing(false);
    m.choose(Some(3));
    go("step.entry", &mut m).unwrap();
    assert_eq!(m.press_slot(1), Ok(()));
    assert_eq!(inputs(&f).last(), Some(&StepInputRow::Reference { seq: 1 }));
    assert_eq!(m.selected_seq(), Some(3), "entered, not played");
}

// In a pattern (step sequencer plan Task 12), over the real core.

mod in_a_pattern {
    use super::*;
    use vizdaw_app::DocSession;
    use vizdaw_app::editor::{DetailSlot, EditorTarget};
    use vizdaw_app::step_editor::frame;
    use vizdaw_ffi::Session;
    use vizdaw_ffi::co_producer_fixture::{int as ffi_int, text as ffi_text};
    use vizdaw_ffi::events::EventKindRow;
    use vizdaw_ffi::pattern::StepCell;
    use vizdaw_ffi::tracks::TrackKindRow;

    const BAR: i64 = 61_440;
    const SIXTEENTH: i64 = 3_840;
    const KICK: u8 = 36;
    const SNARE: u8 = 38;

    struct Beat {
        s: Arc<Session>,
        seq: u64,
        track: u64,
        region: u64,
        m: DocumentModel,
    }

    fn int(name: &str, v: u64) -> (String, ArgValue) {
        (name.into(), ArgValue::Int(v as i64))
    }

    /// Kick, Snare and Closed Hi-Hat in sixteenths over `bars` bars from
    /// bar 1, all off, and step entry on their track.
    fn beat(bars: i64) -> Beat {
        vizdaw_ffi::host::force_offline();
        let s = Session::new_demo_audio().unwrap();
        let seq = s.snapshot().unwrap().sequences[0].id;
        let ids = || -> Vec<u64> { s.lanes(seq).unwrap().iter().map(|l| l.id).collect() };
        let before = ids();
        s.new_track(seq, TrackKindRow::Instrument, None).unwrap();
        let track = ids().into_iter().find(|l| !before.contains(l)).unwrap();
        let args = vec![
            ffi_int("track", track),
            ffi_int("tick", 0),
            ffi_int("length", (bars * BAR) as u64),
            ffi_text("name", "Beat"),
        ];
        s.run_translated("pattern.create".into(), args).unwrap();
        let region = s.regions(seq, Some(track)).unwrap()[0].event;
        let m = DocumentModel::new(s.clone() as Arc<dyn DocSession>).unwrap();
        let mut b = Beat {
            s,
            seq,
            track,
            region,
            m,
        };
        b.enter();
        b
    }

    /// Gives every pattern in `v` the phase `phase`; how many there were.
    fn set_phase(v: &mut serde_json::Value, phase: i64) -> usize {
        match v {
            serde_json::Value::Object(o) => {
                let here = o.contains_key("swing") && o.contains_key("phase");
                if here {
                    o.insert("phase".into(), phase.into());
                }
                let inside: usize = o.values_mut().map(|v| set_phase(v, phase)).sum();
                inside + usize::from(here)
            }
            serde_json::Value::Array(a) => a.iter_mut().map(|v| set_phase(v, phase)).sum(),
            _ => 0,
        }
    }

    impl Beat {
        /// The pattern open in the pane, and step entry on its track from
        /// bar 1.
        fn enter(&mut self) {
            let (seq, lane, region) = (self.seq, self.track, self.region);
            self.m.select(Some(seq));
            self.m.select_track(lane, false);
            self.m
                .open_detail(EditorTarget::Region { seq, lane, region }, None);
            self.m.move_to(0).unwrap();
            go("step.entry", &mut self.m).unwrap();
            assert_eq!(self.m.step_entry().target(), Some(LaneRef { seq, lane }));
        }
        fn set_steps(&mut self, row: usize, steps: u64) {
            let args = [
                int("region", self.region),
                int("row", self.row(row)),
                int("steps", steps),
            ];
            run("pattern.set_row", &args, &mut self.m).unwrap();
        }
        fn cell(&self, row: usize, step: usize) -> StepCell {
            self.s.pattern(self.region).unwrap().unwrap().rows[row].steps[step]
        }
        /// Every step that is on: row, step, velocity.
        fn on(&self) -> Vec<(usize, usize, u16)> {
            let p = self.s.pattern(self.region).unwrap().unwrap();
            let rows = p.rows.iter().enumerate();
            rows.flat_map(|(r, row)| {
                let steps = row.steps.iter().enumerate();
                steps.map(move |(i, c)| (r, i, c.velocity))
            })
            .filter(|(_, _, v)| *v > 0)
            .collect()
        }
        fn row(&self, i: usize) -> u64 {
            self.s.pattern(self.region).unwrap().unwrap().rows[i].id
        }
        fn set(&mut self, row: usize, steps: &str) {
            let args = [
                int("region", self.region),
                int("row", self.row(row)),
                ("steps".to_owned(), ArgValue::Text(steps.into())),
            ];
            run("pattern.set_steps", &args, &mut self.m).unwrap();
        }
        fn play(&mut self, pitch: u8, velocity: u16, on: bool) {
            self.m.receive_step_notes(&[NoteInRow {
                pitch,
                velocity,
                channel: 9,
                on,
            }]);
        }
        fn hit(&mut self, pitch: u8, velocity: u16) {
            self.play(pitch, velocity, true);
            self.play(pitch, 0, false);
        }
        fn at(&self) -> i64 {
            self.s.transport().unwrap().tick
        }
        fn json(&self) -> String {
            self.s.debug_document_json()
        }
        /// The notes on the track outside its pattern.
        fn notes(&self) -> Vec<(i64, i64)> {
            let events = self.s.lane_events(self.seq, self.track).unwrap().events;
            let notes = events.iter().filter(|e| e.kind == EventKindRow::Note);
            notes.map(|e| (e.tick, e.duration)).collect()
        }
    }

    #[test]
    fn a_pad_puts_a_hit_in_its_row() {
        let mut b = beat(2);
        b.m.move_to(2 * SIXTEENTH + 100).unwrap();
        b.play(SNARE, 90 << 9, true);
        assert_eq!(b.on(), [], "it counts when it is let go");
        b.play(SNARE, 0, false);
        assert_eq!(b.on(), [(1, 2, 90 << 9)]);
        assert_eq!(b.at(), 3 * SIXTEENTH + 100);
        assert_eq!(b.notes(), []);
        // Finer than MIDI 1 velocity.
        b.hit(KICK, 0x1234);
        assert_eq!(b.cell(0, 3).velocity, 0x1234);
        assert_eq!(b.cell(0, 3).repeats, 1);
    }

    #[test]
    fn the_cursor_moves_by_the_selected_rows_step() {
        let mut b = beat(2);
        let args = [
            int("region", b.region),
            int("row", b.row(2)),
            ("size".to_owned(), ArgValue::Text("1/8".into())),
        ];
        run("pattern.set_row", &args, &mut b.m).unwrap();
        b.hit(SNARE, 90 << 9);
        assert_eq!(b.at(), SIXTEENTH, "the first row is selected");
        run("pattern.select", &[int("row", b.row(2))], &mut b.m).unwrap();
        b.hit(SNARE, 90 << 9);
        assert_eq!(b.at(), 3 * SIXTEENTH);
        // The step of its own row that is under the cursor.
        b.hit(42, 90 << 9);
        assert_eq!(b.cell(2, 1).velocity, 90 << 9);
        // The chosen note value has no say.
        go("step.whole", &mut b.m).unwrap();
        b.hit(SNARE, 90 << 9);
        assert_eq!(b.at(), 7 * SIXTEENTH);
    }

    #[test]
    fn a_row_that_starts_over_gets_the_hit_in_the_step_heard() {
        let mut b = beat(2);
        b.m.move_to(BAR + SIXTEENTH).unwrap();
        b.hit(KICK, 90 << 9);
        assert_eq!(b.on(), [(0, 1, 90 << 9)]);
        let bar = frame(&b.m, DetailSlot::Pane).unwrap().view.bar;
        assert_eq!(bar, 1, "the editor shows where the hit went");
    }

    #[test]
    fn pads_together_land_together() {
        let mut b = beat(1);
        let before = b.json();
        b.play(KICK, 100 << 9, true);
        b.play(SNARE, 90 << 9, true);
        b.play(KICK, 0, false);
        assert_eq!(b.at(), 0);
        b.play(SNARE, 0, false);
        assert_eq!(b.on(), [(0, 0, 100 << 9), (1, 0, 90 << 9)]);
        assert_eq!(b.at(), SIXTEENTH, "once");
        let label = b.m.snapshot().undo_label.clone();
        assert_eq!(label.as_deref(), Some("Step Entry"));
        b.m.undo();
        assert_eq!(b.json(), before, "one undo step");
    }

    #[test]
    fn a_typed_chord_lands_too() {
        let mut b = beat(1);
        run("step.notes", &pitches("C2 D2"), &mut b.m).unwrap();
        assert_eq!(b.on(), [(0, 0, TYPED_VELOCITY), (1, 0, TYPED_VELOCITY)]);
        assert_eq!(b.at(), SIXTEENTH);
        let e = run("step.notes", &pitches("C2 D#2"), &mut b.m).unwrap_err();
        assert_eq!(e.message, "No row plays D#2. Add one first.");
        assert_eq!(e.code, ErrorCode::Failed);
    }

    #[test]
    fn a_note_without_a_row_is_refused() {
        let mut b = beat(1);
        let before = b.json();
        b.hit(39, 90 << 9);
        let why = "No row plays D#2. Add one first.";
        assert_eq!(b.m.status(), Some(why));
        assert_eq!((b.json(), b.at()), (before.clone(), 0));
        // None of a chord lands without all of it.
        b.play(KICK, 90 << 9, true);
        b.play(39, 90 << 9, true);
        b.play(39, 0, false);
        b.play(KICK, 0, false);
        assert_eq!(b.m.status(), Some(why));
        assert_eq!((b.json(), b.at()), (before, 0));
        // The next pad is a step of its own, and the refusal is old.
        b.hit(KICK, 90 << 9);
        assert_eq!(b.on(), [(0, 0, 90 << 9)]);
        assert_eq!(b.m.status(), None);
    }

    #[test]
    fn a_step_that_is_on_keeps_its_repeats() {
        let mut b = beat(1);
        b.set(0, "50x3 . . . . . . . . . . . . . . .");
        b.hit(KICK, 90 << 9);
        let want = StepCell {
            velocity: 90 << 9,
            repeats: 3,
        };
        assert_eq!(b.cell(0, 0), want);
    }

    #[test]
    fn rest_moves_on() {
        let mut b = beat(1);
        let before = b.json();
        go("step.rest", &mut b.m).unwrap();
        assert_eq!((b.at(), b.json()), (SIXTEENTH, before));
        go("step.delete_last", &mut b.m).unwrap();
        assert_eq!(b.at(), 0);
    }

    #[test]
    fn a_pattern_has_no_ties() {
        let mut b = beat(1);
        b.hit(KICK, 90 << 9);
        let before = b.json();
        let e = go("step.tie", &mut b.m).unwrap_err();
        assert_eq!(e.message, "A pattern has no ties. Use Hit Length instead.");
        assert_eq!(b.m.status(), Some(e.message.as_str()));
        assert_eq!((b.at(), b.json()), (SIXTEENTH, before));
    }

    #[test]
    fn delete_last_step_takes_back_the_hit() {
        let mut b = beat(1);
        b.set(0, "50x3 . . . . . . . . . . . . . . .");
        let before = b.json();
        b.hit(KICK, 90 << 9);
        let one = b.json();
        b.hit(SNARE, 90 << 9);
        go("step.delete_last", &mut b.m).unwrap();
        assert_eq!((b.on(), b.at()), (vec![(0, 0, 90 << 9)], SIXTEENTH));
        go("step.delete_last", &mut b.m).unwrap();
        let old = StepCell {
            velocity: 50 << 9,
            repeats: 3,
        };
        assert_eq!((b.cell(0, 0), b.at()), (old, 0));
        let label = b.m.snapshot().undo_label.clone();
        assert_eq!(label.as_deref(), Some("Delete Last Step"));
        assert_eq!(b.on().len(), 1);
        go("step.delete_last", &mut b.m).unwrap();
        assert_eq!(b.at(), 0, "nothing more to take back");
        // Four undo steps.
        b.m.undo();
        b.m.undo();
        b.m.undo();
        assert_eq!(b.json(), one);
        b.m.undo();
        assert_eq!(b.json(), before);
    }

    /// What was changed since is not taken back; the cursor still is.
    #[test]
    fn delete_last_step_leaves_a_step_changed_since() {
        let mut b = beat(1);
        b.hit(KICK, 90 << 9);
        b.set(0, "20 . . . . . . . . . . . . . . .");
        let before = b.json();
        go("step.delete_last", &mut b.m).unwrap();
        assert_eq!((b.json(), b.at()), (before, 0));
    }

    /// Entry before, in and after the pattern is one history.
    #[test]
    fn at_the_regions_end_entry_goes_on_as_notes() {
        let mut b = beat(1);
        b.m.move_to(BAR - SIXTEENTH).unwrap();
        go("step.eighth", &mut b.m).unwrap();
        b.hit(KICK, 90 << 9);
        assert_eq!(b.at(), BAR);
        assert_eq!(b.notes(), []);
        b.hit(39, 80 << 9);
        assert_eq!(b.notes(), [(BAR, 2 * SIXTEENTH)], "any note, at its value");
        assert_eq!(b.at(), BAR + 2 * SIXTEENTH);
        go("step.delete_last", &mut b.m).unwrap();
        assert_eq!((b.notes(), b.at()), (vec![], BAR));
        go("step.delete_last", &mut b.m).unwrap();
        assert_eq!((b.on(), b.at()), (vec![], BAR - SIXTEENTH));
    }

    #[test]
    fn outside_a_pattern_nothing_changed() {
        let mut b = beat(1);
        b.m.move_to(2 * BAR).unwrap();
        b.hit(39, 90 << 9);
        go("step.tie", &mut b.m).unwrap();
        assert_eq!(b.notes(), [(2 * BAR, 8 * SIXTEENTH)]);
        assert_eq!(b.at(), 2 * BAR + 8 * SIXTEENTH);
        assert_eq!(b.on(), []);
    }

    /// A step past the 256 the core remembers.
    #[test]
    fn a_long_entry_is_taken_back_in_order() {
        let mut b = beat(1);
        for _ in 0..260 {
            b.m.move_to(0).unwrap();
            go("step.rest", &mut b.m).unwrap();
        }
        b.hit(KICK, 90 << 9);
        assert_eq!(b.m.step_entry().state().unwrap().history.len(), 256);
        go("step.delete_last", &mut b.m).unwrap();
        assert_eq!((b.on(), b.at()), (vec![], SIXTEENTH));
        go("step.delete_last", &mut b.m).unwrap();
        assert_eq!(b.at(), 0);
    }

    #[test]
    fn a_drag_in_the_way_refuses_the_hit() {
        let mut b = beat(1);
        assert!(b.m.begin_gesture("Move", vec![(b.seq, b.track)]));
        b.hit(KICK, 90 << 9);
        // As for a note anywhere else.
        assert_eq!(b.m.status(), Some("Finish the open edit first."));
        assert!(b.m.cancel_gesture());
        assert_eq!((b.on(), b.at()), (vec![], 0));
    }

    // Fix round 1

    use vizdaw_app::editor::DetailEditorKind;
    use vizdaw_ffi::edit::{EditCommand, EventEdit, RegionEdit};
    use vizdaw_ffi::events::EventRow;

    impl Beat {
        fn edit(&mut self, edit: RegionEdit) {
            let done = self.m.edit(EditCommand::Region { edit });
            assert!(done, "{:?}", self.m.status());
        }
        /// An ordinary region without notes over bar `bar` (from 0).
        fn melody(&mut self, bar: i64) -> u64 {
            let before = self.regions();
            self.edit(RegionEdit::Insert {
                seq: self.seq,
                lane: self.track,
                tick: bar * BAR,
                length: BAR,
                name: Some("Melody".into()),
                events: vec![],
            });
            let new = self.regions().into_iter().find(|r| !before.contains(r));
            new.unwrap().0
        }
        /// The track's regions: id, start, length, loop count.
        fn regions(&self) -> Vec<(u64, i64, u64, u32)> {
            let all = self.s.regions(self.seq, Some(self.track)).unwrap();
            all.iter()
                .map(|r| (r.event, r.tick, r.length, r.loop_count))
                .collect()
        }
        fn hide_pane(&mut self) {
            self.m
                .update_layout(|l| l.views.current_mut().bottom.shown = false);
        }
        fn another_track(&self) -> u64 {
            let ids = || -> Vec<u64> {
                let lanes = self.s.lanes(self.seq).unwrap();
                lanes.iter().map(|l| l.id).collect()
            };
            let before = ids();
            self.s
                .new_track(self.seq, TrackKindRow::Instrument, None)
                .unwrap();
            ids().into_iter().find(|l| !before.contains(l)).unwrap()
        }
    }

    /// Over the pattern lies an ordinary region: what the Step Editor shows
    /// gets the hits, else the region gets the notes, as from the Pencil.
    #[test]
    fn an_open_step_editor_decides_between_a_pattern_and_a_region_over_it() {
        let mut b = beat(2);
        b.melody(1);
        b.m.move_to(BAR).unwrap();
        b.hit(KICK, 90 << 9);
        assert_eq!(b.on(), [(0, 0, 90 << 9)], "the pane shows the pattern");
        assert_eq!(b.notes(), []);
        b.hide_pane();
        b.hit(KICK, 90 << 9);
        let at = BAR + SIXTEENTH;
        assert_eq!(b.notes(), [(at, 4 * SIXTEENTH)], "nothing shows it");
        assert_eq!(b.on().len(), 1);
        b.hit(60, 90 << 9);
        assert_eq!(b.m.status(), None, "any note");
        assert_eq!(b.notes().len(), 2);
    }

    #[test]
    fn a_step_editor_window_counts_and_one_on_something_else_does_not() {
        let mut b = beat(2);
        let melody = b.melody(1);
        let w = b.m.tear_off(DetailEditorKind::StepEditor).unwrap();
        // The pane goes to the ordinary region, the window stays.
        let target = EditorTarget::Region {
            seq: b.seq,
            lane: b.track,
            region: melody,
        };
        b.m.open_detail(target, Some(DetailEditorKind::PianoRoll));
        b.m.move_to(BAR).unwrap();
        b.hit(KICK, 90 << 9);
        assert_eq!((b.on().len(), b.notes().len()), (1, 0));
        b.m.close_window(w);
        b.hit(KICK, 90 << 9);
        assert_eq!((b.on().len(), b.notes().len()), (1, 1));
    }

    /// A rest and a tie go the way a note would.
    #[test]
    fn a_rest_over_the_region_is_an_ordinary_one() {
        let mut b = beat(2);
        b.melody(1);
        b.hide_pane();
        b.m.move_to(BAR).unwrap();
        go("step.rest", &mut b.m).unwrap();
        assert_eq!(b.at(), BAR + 4 * SIXTEENTH);
    }

    #[test]
    fn with_only_a_pattern_there_it_gets_the_hit_shown_or_not() {
        let mut b = beat(2);
        b.melody(1);
        b.hide_pane();
        b.hit(KICK, 90 << 9);
        assert_eq!((b.on(), b.notes()), (vec![(0, 0, 90 << 9)], vec![]));
    }

    /// A loop until the next region goes on as it did: the notes' region
    /// starts with it, as a recording's does.
    #[test]
    fn notes_over_a_loops_later_passes_do_not_end_it() {
        let mut b = beat(1);
        let region = b.region;
        b.set(0, "100 . . . . . . . . . . . . . . .");
        // Another track's region at bar 8 gives the loop bars to fill.
        let other = b.another_track();
        b.edit(RegionEdit::Insert {
            seq: b.seq,
            lane: other,
            tick: 7 * BAR,
            length: BAR,
            name: None,
            events: vec![],
        });
        b.edit(RegionEdit::SetLoop {
            regions: vec![region],
            loops: 0,
        });
        let passes = b.s.loop_ghosts(b.seq, b.track, region).unwrap();
        assert!(passes.len() > 4, "{passes:?}");
        b.m.move_to(2 * BAR).unwrap();
        b.hit(SNARE, 90 << 9);
        assert_eq!(b.notes(), [(2 * BAR, 4 * SIXTEENTH)]);
        assert_eq!(b.s.loop_ghosts(b.seq, b.track, region).unwrap(), passes);
        let new = b.regions().into_iter().find(|r| r.0 != region).unwrap();
        assert_eq!((new.1, new.2), (0, 3 * BAR as u64));
        // A bar further: the same region, grown.
        b.m.move_to(4 * BAR).unwrap();
        b.hit(SNARE, 90 << 9);
        assert_eq!(b.s.loop_ghosts(b.seq, b.track, region).unwrap(), passes);
        assert_eq!(b.regions().len(), 2);
        // One undo step each, and Delete Last Step finds its note.
        go("step.delete_last", &mut b.m).unwrap();
        assert_eq!((b.notes().len(), b.at()), (1, 4 * BAR));
        b.m.undo();
        b.m.undo();
        assert_eq!(b.notes().len(), 1);
        b.m.undo();
        assert_eq!((b.notes().len(), b.regions().len()), (0, 1));
    }

    #[test]
    fn delete_last_step_says_when_the_pattern_is_on_another_track() {
        let mut b = beat(2);
        b.hit(KICK, 90 << 9);
        b.hit(KICK, 90 << 9);
        let (seq, lane) = (b.seq, b.another_track());
        b.edit(RegionEdit::Move {
            regions: vec![b.region],
            delta: 0,
            to_lane: Some(LaneRef { seq, lane }),
        });
        let before = b.json();
        b.m.move_to(8 * BAR).unwrap();
        let why = "The pattern is on another track now, so its hit was not deleted.";
        for _ in 0..2 {
            let e = go("step.delete_last", &mut b.m).unwrap_err();
            assert_eq!(e.message, why);
            assert_eq!(b.m.status(), Some(why));
            assert_eq!((b.json(), b.at()), (before.clone(), 8 * BAR));
        }
        go("step.delete_last", &mut b.m).unwrap();
        assert_eq!(b.at(), 8 * BAR, "nothing more to take back");
        assert!(b.m.step_entry_on());
    }

    #[test]
    fn delete_last_step_says_when_the_pattern_is_gone() {
        let mut b = beat(2);
        b.hit(KICK, 90 << 9);
        let edit = EventEdit::Delete {
            events: vec![b.region],
        };
        assert!(b.m.edit(EditCommand::Event { edit }));
        let at = b.at();
        let e = go("step.delete_last", &mut b.m).unwrap_err();
        assert_eq!(e.message, "The pattern is gone, so nothing was deleted.");
        assert_eq!(b.at(), at);
    }

    /// The pattern begins inside Kick's first step, whose hit came before.
    #[test]
    fn a_hit_that_would_not_be_heard_is_refused() {
        let mut b = beat(2);
        let region = b.region;
        b.edit(RegionEdit::Trim {
            region,
            start: 1_000,
            length: 2 * BAR - 1_000,
        });
        b.m.move_to(1_000).unwrap();
        let before = b.json();
        b.hit(KICK, 90 << 9);
        let why = "Kick's step here starts outside the pattern's region, \
                   so it would not be heard. Move the playhead first.";
        assert_eq!(b.m.status(), Some(why));
        assert_eq!((b.json(), b.at()), (before, 1_000));
        // The next step is heard, and so is one whose later repeats are.
        go("step.rest", &mut b.m).unwrap();
        b.hit(KICK, 90 << 9);
        assert_eq!(b.on(), [(0, 1, 90 << 9)]);
        b.set(1, "50x8 . . . . . . . . . . . . . . .");
        b.m.move_to(1_000).unwrap();
        b.hit(SNARE, 90 << 9);
        assert_eq!(b.cell(1, 0).velocity, 90 << 9);
    }

    /// Swing moves an off-beat hit later: over the region's start, or past
    /// its end.
    #[test]
    fn swing_counts_for_what_is_heard() {
        let mut b = beat(2);
        let args = [int("region", b.region), int("swing", 75)];
        run("pattern.set_swing", &args, &mut b.m).unwrap();
        let region = b.region;
        // Step 2 is due at 3,840 and sounds at 5,760.
        b.edit(RegionEdit::Trim {
            region,
            start: 4_800,
            length: BAR + 400,
        });
        b.m.move_to(4_800).unwrap();
        b.hit(KICK, 90 << 9);
        assert_eq!(b.on(), [(0, 1, 90 << 9)]);
        // The next round's step 2 is due before the end and sounds after.
        b.edit(RegionEdit::Trim {
            region,
            start: 0,
            length: BAR + 4_800,
        });
        b.m.move_to(BAR + 4_000).unwrap();
        b.hit(SNARE, 90 << 9);
        let said = b.m.status().unwrap_or_default();
        assert!(said.contains("would not be heard"), "{said:?}");
        assert_eq!(b.on().len(), 1);
    }

    /// A song file made by hand can start a pattern any number of ticks
    /// into its rows. Six sixteenths come round in 23,040 ticks, so each
    /// of these is as good as what is left of it.
    #[test]
    fn a_pattern_from_a_damaged_file_takes_hits() {
        for phase in [i64::MAX, i64::MIN] {
            let mut b = beat(2);
            b.set_steps(0, 6);
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("Odd.vizdaw");
            let path_text = path.to_string_lossy().into_owned();
            b.s.save_as(path_text.clone()).unwrap();
            let Beat {
                seq, track, region, ..
            } = b;
            // Closed, as the file is open only once.
            drop(b);
            let file = path.join("project.json");
            let text = std::fs::read_to_string(&file).unwrap();
            let mut song: serde_json::Value = serde_json::from_str(&text).unwrap();
            assert_eq!(set_phase(&mut song, phase), 1);
            std::fs::write(&file, song.to_string()).unwrap();

            let s = Session::open(path_text).unwrap();
            let m = DocumentModel::new(s.clone() as Arc<dyn DocSession>).unwrap();
            let mut b = Beat {
                s,
                seq,
                track,
                region,
                m,
            };
            b.enter();
            let into = phase.rem_euclid(6 * SIXTEENTH);
            let step = (into / SIXTEENTH) as usize;
            let shown = frame(&b.m, DetailSlot::Pane).unwrap();
            let cells: Vec<_> = shown.cells.iter().filter(|c| c.row == b.row(0)).collect();
            assert_eq!(cells[0].step as usize, step);
            assert_eq!(cells[1].start, SIXTEENTH - into % SIXTEENTH);
            // The step under the region's start began before it.
            b.hit(KICK, 90 << 9);
            let said = b.m.status().unwrap_or_default();
            assert!(said.contains("would not be heard"), "{said:?}");
            b.m.move_to(cells[1].start).unwrap();
            b.hit(KICK, 90 << 9);
            assert_eq!(b.on(), [(0, (step + 1) % 6, 90 << 9)], "{phase}");
        }
    }

    /// Tie is for the note that ends where the playhead is, also when a
    /// pattern starts there. The note's region cannot grow into the
    /// pattern's place, so the note is heard, and shown, up to there.
    #[test]
    fn tie_lengthens_a_note_that_ends_where_the_pattern_starts() {
        let mut b = beat(1);
        let region = b.region;
        b.edit(RegionEdit::Move {
            regions: vec![region],
            delta: BAR,
            to_lane: None,
        });
        let quarter = 4 * SIXTEENTH;
        b.m.move_to(BAR - quarter).unwrap();
        b.hit(60, 90 << 9);
        go("step.tie", &mut b.m).unwrap();
        assert_eq!(b.notes(), [(BAR - quarter, quarter)]);
        assert_eq!(b.at(), BAR + quarter);
        go("step.tie", &mut b.m).unwrap();
        assert_eq!(b.notes(), [(BAR - quarter, quarter)]);
        assert_eq!(b.at(), BAR + 2 * quarter, "and again");
        // A hit has no tie, nor has a note that ends elsewhere.
        b.hit(KICK, 90 << 9);
        let why = "A pattern has no ties. Use Hit Length instead.";
        assert_eq!(go("step.tie", &mut b.m).unwrap_err().message, why);
        go("step.delete_last", &mut b.m).unwrap();
        b.m.move_to(BAR).unwrap();
        assert_eq!(go("step.tie", &mut b.m).unwrap_err().message, why);
    }

    /// Two rows with one note, each on its own instrument.
    #[test]
    fn of_two_rows_with_the_note_the_selected_one_gets_the_hit() {
        let mut b = beat(1);
        let dest = b.s.destinations().unwrap()[0].id;
        let note = |tick, dest| EventRow {
            pitch: KICK,
            velocity: 0x8000,
            duration: SIXTEENTH,
            dest,
            ..EventRow::blank(0, tick, EventKindRow::Note)
        };
        b.edit(RegionEdit::Insert {
            seq: b.seq,
            lane: b.track,
            tick: 4 * BAR,
            length: BAR,
            name: None,
            events: vec![note(4 * BAR, None), note(4 * BAR + SIXTEENTH, Some(dest))],
        });
        b.region = b.regions().iter().find(|r| r.1 == 4 * BAR).unwrap().0;
        let region = b.region;
        run("pattern.from_notes", &[int("region", region)], &mut b.m).unwrap();
        b.region = b.regions().iter().find(|r| r.1 == 4 * BAR).unwrap().0;
        let target = EditorTarget::Region {
            seq: b.seq,
            lane: b.track,
            region: b.region,
        };
        b.m.open_detail(target, None);
        let rows = b.s.pattern(b.region).unwrap().unwrap().rows;
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert_eq!((rows[0].note, rows[1].note), (KICK, KICK));
        for (row, step) in [(1, 8), (0, 9)] {
            run("pattern.select", &[int("row", b.row(row))], &mut b.m).unwrap();
            b.m.move_to(4 * BAR + step * SIXTEENTH).unwrap();
            b.hit(KICK, 90 << 9);
            let steps = b.s.pattern(b.region).unwrap().unwrap().rows[row]
                .steps
                .len();
            assert_eq!(b.cell(row, step as usize % steps).velocity, 90 << 9);
            assert_ne!(b.cell(1 - row, step as usize % steps).velocity, 90 << 9);
        }
    }
}
