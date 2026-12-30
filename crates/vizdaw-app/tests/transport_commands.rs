mod support;

use std::sync::Arc;

use core_control::registry::{self, ArgValue};
use core_control::{ControlError, ErrorCode};
use support::{FakeSession, demo_fake};
use vizdaw_app::DocumentModel;
use vizdaw_app::commands::{FieldFocus, Ran, TRANSPORT_COMMANDS, enabled, perform_from_menu, run};
use vizdaw_app::editor::{DetailEditorKind, EditorTarget, GESTURE_OPEN};
use vizdaw_app::list::ListKind;
use vizdaw_ffi::VizError;
use vizdaw_ffi::control::ControlValue;
use vizdaw_ffi::selection::{SelectionRow, TickRange};

const BAR: i64 = 61_440;
const TEXT: &str = "A text field has the keyboard.";

/// The demo with the Song one bar long, so Play at its end restarts.
fn demo() -> (Arc<FakeSession>, DocumentModel) {
    let f = Arc::new(demo_fake());
    f.set_length(3, BAR);
    let doc = DocumentModel::new(f.clone()).unwrap();
    (f, doc)
}

fn go(id: &str, doc: &mut DocumentModel) -> Result<Ran, ControlError> {
    run(id, &[], doc)
}

fn failure(r: Result<Ran, ControlError>) -> ControlError {
    r.expect_err("expected a refusal")
}

fn is(e: &ControlError, code: ErrorCode, message: &str) {
    assert_eq!((e.code, e.message.as_str()), (code, message));
}

fn tick(f: &FakeSession) -> i64 {
    use vizdaw_app::DocSession;
    f.transport().unwrap().tick
}

fn playing(f: &FakeSession) -> bool {
    use vizdaw_app::DocSession;
    f.transport().unwrap().playing
}

#[test]
fn stop_goes_back_to_where_playing_started() {
    let (f, mut m) = demo();
    f.set_length(3, 4 * BAR);
    let mut m2 = DocumentModel::new(f.clone()).unwrap();
    is(
        &failure(go("transport.stop", &mut m)),
        ErrorCode::Unavailable,
        "Nothing is playing.",
    );
    f.set_transport(|t| t.tick = 30_000);
    go("transport.play_stop", &mut m2).unwrap();
    assert_eq!(m2.play_start(), Some(30_000));
    assert!(playing(&f));
    f.set_transport(|t| t.tick = 90_000);
    go("transport.stop", &mut m2).unwrap();
    assert!(!playing(&f));
    assert_eq!(tick(&f), 30_000);
}

#[test]
fn play_only_starts() {
    let (f, mut m) = demo();
    go("transport.play", &mut m).unwrap();
    assert!(playing(&f));
    f.set_play_error(Some(VizError::Model {
        message: "played twice".into(),
    }));
    go("transport.play", &mut m).expect("Play while playing does nothing");
    assert!(playing(&f));
    go("transport.stop", &mut m).unwrap();
    f.set_play_error(None);
    go("transport.play", &mut m).unwrap();
    assert!(playing(&f), "a stopped transport plays");
}

#[test]
fn play_selection_plays_its_span_once_or_onwards() {
    let (f, mut m) = demo();
    let e = failure(go("transport.play_selection", &mut m));
    assert_eq!(e.code, ErrorCode::Unavailable, "nothing selected");
    is(
        &e,
        ErrorCode::Unavailable,
        "Select something in the shown sequence first.",
    );
    f.set_span(Some(TickRange {
        start: 1_000,
        end: 5_000,
    }));
    go("transport.play_selection", &mut m).unwrap();
    assert_eq!(f.plays_from().last(), Some(&(3, 1_000, Some(5_000))));
    assert_eq!(m.play_start(), Some(1_000));
    go("transport.play_from_selection", &mut m).unwrap();
    assert_eq!(f.plays_from().last(), Some(&(3, 1_000, None)));
    f.set_play_error(Some(VizError::Model {
        message: "the end must be after the start".into(),
    }));
    is(
        &failure(go("transport.play_selection", &mut m)),
        ErrorCode::Failed,
        "the end must be after the start",
    );
}

#[test]
fn play_from_edit_in_needs_a_range() {
    let (f, mut m) = demo();
    let e = failure(go("transport.play_from_edit_in", &mut m));
    is(
        &e,
        ErrorCode::Unavailable,
        "Set an edit-in point (select a time range) first.",
    );
    assert!(!enabled("transport.play_from_edit_in", &m));
    f.force_selection(SelectionRow {
        time_range: Some(TickRange {
            start: 7_680,
            end: 61_440,
        }),
        lanes: vec![],
        events: vec![],
    });
    let mut m = DocumentModel::new(f.clone()).unwrap();
    assert!(enabled("transport.play_from_edit_in", &m));
    go("transport.play_from_edit_in", &mut m).unwrap();
    assert_eq!(f.plays_from().last(), Some(&(3, 7_680, None)));
}

#[test]
fn marker_keys_locate_to_the_nearest_marker() {
    let (f, mut m) = demo();
    f.set_marker_ticks(vec![61_440, 122_880]);
    go("transport.next_marker", &mut m).unwrap();
    assert_eq!(tick(&f), 61_440);
    go("transport.next_marker", &mut m).unwrap();
    assert_eq!(tick(&f), 122_880);
    is(
        &failure(go("transport.next_marker", &mut m)),
        ErrorCode::Unavailable,
        "No marker after the position.",
    );
    go("transport.previous_marker", &mut m).unwrap();
    assert_eq!(tick(&f), 61_440);
    is(
        &failure(go("transport.previous_marker", &mut m)),
        ErrorCode::Unavailable,
        "No marker before the position.",
    );
}

#[test]
fn scrubbing_waits() {
    let (_f, mut m) = demo();
    is(
        &failure(go("transport.scrub", &mut m)),
        ErrorCode::Unavailable,
        "Scrubbing is not available yet.",
    );
    assert!(!enabled("transport.scrub", &m));
}

#[test]
fn stop_returns_to_where_the_engine_actually_started() {
    let (f, mut m) = demo();
    // Stopped at the sequence's end: Play restarts at bar 1.
    f.set_transport(|t| t.tick = BAR);
    go("transport.play_stop", &mut m).unwrap();
    assert_eq!(m.play_start(), Some(0));
    go("transport.stop", &mut m).unwrap();
    assert_eq!(tick(&f), 0);
    // A stale cursor in another sequence is ignored too.
    f.set_transport(|t| {
        t.seq = Some(1);
        t.tick = 30_000;
    });
    go("transport.play_stop", &mut m).unwrap();
    assert_eq!(m.play_start(), Some(0));
}

#[test]
fn bare_key_commands_wait_for_text_fields() {
    let (f, mut m) = demo();
    m.begin_text_editing("track-rename");
    for id in [
        "transport.play_selection",
        "transport.next_marker",
        "transport.play_stop",
        "transport.go_position",
    ] {
        is(&failure(go(id, &mut m)), ErrorCode::Unavailable, TEXT);
        assert!(!enabled(id, &m), "{id}");
    }
    // The channel's Loop does not wait; its key and menu item do.
    assert!(!enabled("transport.loop", &m));
    assert!(f.plays_from().is_empty());
    m.end_text_editing("track-rename");
    assert!(enabled("transport.next_marker", &m));
}

#[test]
fn busy_is_busy() {
    let (f, mut m) = demo();
    f.set_span(Some(TickRange {
        start: 1_000,
        end: 5_000,
    }));
    f.set_play_error(Some(VizError::Busy {
        message: "The core is busy.".into(),
    }));
    is(
        &failure(go("transport.play_selection", &mut m)),
        ErrorCode::Busy,
        "The core is busy.",
    );
}

#[test]
fn rewind_and_fast_forward_step_a_bar() {
    let (f, mut m) = demo();
    go("transport.fast_forward", &mut m).unwrap();
    assert_eq!(tick(&f), BAR);
    go("transport.fast_forward", &mut m).unwrap();
    assert_eq!(tick(&f), 2 * BAR);
    go("transport.rewind", &mut m).unwrap();
    assert_eq!(f.step_bars(), vec![true, true, false]);
    assert_eq!(tick(&f), BAR);
    assert!(f.winds().is_empty() && f.hold_ends() == 0);
    go("transport.rewind", &mut m).unwrap();
    go("transport.rewind", &mut m).unwrap();
    assert_eq!(tick(&f), 0, "stops at the start");
}

#[test]
fn rewind_and_fast_forward_wait_and_refuse_as_the_other_transport_keys() {
    let (f, mut m) = demo();
    let ids = ["transport.rewind", "transport.fast_forward"];
    m.begin_text_editing("track-rename");
    for id in ids {
        is(&failure(go(id, &mut m)), ErrorCode::Unavailable, TEXT);
        assert!(!enabled(id, &m), "{id}");
        assert!(perform_from_menu(id, &mut m).is_err());
        assert_eq!(m.status(), Some(TEXT));
    }
    assert!(f.step_bars().is_empty());
    m.end_text_editing("track-rename");
    for id in ids {
        assert!(enabled(id, &m), "{id}");
    }
    m.select(None);
    for id in ids {
        is(
            &failure(go(id, &mut m)),
            ErrorCode::Unavailable,
            "Select a sequence first.",
        );
        assert!(!enabled(id, &m), "{id}");
    }
    assert!(f.step_bars().is_empty());
    m.select(Some(3));
    f.set_jump_error(Some(VizError::Busy {
        message: "Stop recording first.".into(),
    }));
    for id in ids {
        is(
            &failure(go(id, &mut m)),
            ErrorCode::Busy,
            "Stop recording first.",
        );
    }
    assert!(f.step_bars().is_empty() && m.alert.is_none());
}

#[test]
fn a_core_refusal_is_failed_with_its_text() {
    let (f, mut m) = demo();
    f.set_jump_error(Some(VizError::Model {
        message: "no sequence to step in".into(),
    }));
    is(
        &failure(go("transport.rewind", &mut m)),
        ErrorCode::Failed,
        "no sequence to step in",
    );
}

#[test]
fn play_stop_needs_a_sequence_and_the_keys() {
    let (f, mut m) = demo();
    m.select(None);
    is(
        &failure(go("transport.play_stop", &mut m)),
        ErrorCode::Unavailable,
        "Select a sequence to play.",
    );
    m.select(Some(3));
    m.begin_text_editing("track-rename");
    is(
        &failure(go("transport.play_stop", &mut m)),
        ErrorCode::Unavailable,
        TEXT,
    );
    m.end_text_editing("track-rename");
    go("transport.play_stop", &mut m).unwrap();
    assert!(playing(&f));
    // Stop here does not locate back.
    f.set_transport(|t| t.tick = 5_000);
    go("transport.play_stop", &mut m).unwrap();
    assert!(!playing(&f) && tick(&f) == 5_000);
    assert_eq!(f.count("locate(0)"), 0);
    f.set_play_error(Some(VizError::Busy {
        message: "The core is busy.".into(),
    }));
    is(
        &failure(go("transport.play_stop", &mut m)),
        ErrorCode::Busy,
        "The core is busy.",
    );
    f.set_play_error(Some(VizError::Model {
        message: "no device".into(),
    }));
    is(
        &failure(go("transport.play_stop", &mut m)),
        ErrorCode::Failed,
        "Play Failed: no device",
    );
}

#[test]
fn the_menu_play_stop_raises_an_alert_and_a_refusal_shows_in_the_status() {
    let (f, mut m) = demo();
    f.set_play_error(Some(VizError::Model {
        message: "no device".into(),
    }));
    perform_from_menu("transport.play_stop", &mut m).unwrap();
    let a = m.alert.take().unwrap();
    assert_eq!(
        (a.title.as_str(), a.message.as_str()),
        ("Play Failed", "no device")
    );
    f.set_play_error(None);
    m.select(None);
    assert!(perform_from_menu("transport.play_stop", &mut m).is_err());
    assert_eq!(m.status(), Some("Select a sequence to play."));
    let e = perform_from_menu("transport.stop", &mut m).unwrap_err();
    is(&e, ErrorCode::Unavailable, "Nothing is playing.");
    assert_eq!(m.status(), Some("Nothing is playing."));
}

#[test]
fn return_to_start_needs_the_return_key() {
    let (f, mut m) = demo();
    f.set_transport(|t| t.tick = 5_000);
    m.begin_text_editing("track-rename");
    is(
        &failure(go("transport.return_to_start", &mut m)),
        ErrorCode::Unavailable,
        "A text field or list has the keyboard.",
    );
    assert!(!enabled("transport.return_to_start", &m));
    m.end_text_editing("track-rename");
    go("transport.return_to_start", &mut m).unwrap();
    assert_eq!(tick(&f), 0);
}

#[test]
fn loop_takes_on_or_toggles() {
    let (f, mut m) = demo();
    let on = |v: bool| vec![("on".to_string(), ArgValue::Flag(v))];
    run("transport.loop", &on(true), &mut m).unwrap();
    assert!(m.looping() && f.looped());
    run("transport.loop", &on(true), &mut m).unwrap();
    assert_eq!(f.count("set_loop(true)"), 1, "already on: no call");
    go("transport.loop", &mut m).unwrap();
    assert!(!m.looping() && !f.looped());
    go("transport.loop", &mut m).unwrap();
    assert!(m.looping());
    run("transport.loop", &on(false), &mut m).unwrap();
    assert!(!m.looping());
}

#[test]
fn a_failing_loop_is_an_alert_and_stays_as_it_was() {
    let (f, mut m) = demo();
    f.set_loop_error(Some(VizError::Busy {
        message: "Stop recording first.".into(),
    }));
    m.toggle_loop();
    assert!(!m.looping());
    let a = m.alert.take().unwrap();
    assert_eq!(a.title, "Loop Failed");
    assert_eq!(a.message, "Stop recording first.");
}

#[test]
fn locating_failures_are_alerts() {
    let (f, mut m) = demo();
    m.locate(1_000);
    assert!(m.alert.is_none());
    f.set_locate_error(Some(VizError::Model {
        message: "cannot locate".into(),
    }));
    m.locate(1_000);
    let a = m.alert.take().unwrap();
    assert_eq!(
        (a.title.as_str(), a.message.as_str()),
        ("Locate Failed", "cannot locate")
    );
    m.return_to_start();
    let a = m.alert.take().unwrap();
    assert_eq!(
        (a.title.as_str(), a.message.as_str()),
        ("Locate Failed", "cannot locate")
    );
    assert!(m.move_to(2_000).is_err());
    assert!(m.alert.is_none(), "move_to leaves the error to its caller");
    f.set_locate_error(None);
    assert!(m.move_to(2_000).is_ok());
}

#[test]
fn a_busy_transport_read_keeps_the_last_good_state() {
    let (f, mut m) = demo();
    go("transport.play_stop", &mut m).unwrap();
    assert!(playing(&f));
    f.set_transport_error(Some(VizError::Busy {
        message: "plugin host is busy".into(),
    }));
    // Playing, as last read: Stop tries the stop; it is not "Nothing is playing."
    go("transport.stop", &mut m).unwrap();
    assert_eq!(f.count("stop"), 1);
    f.set_transport_error(None);
    assert!(!playing(&f));
    go("transport.play_stop", &mut m).unwrap();
    f.set_transport_error(Some(VizError::Busy {
        message: "plugin host is busy".into(),
    }));
    go("transport.play_stop", &mut m).unwrap();
    assert_eq!(
        f.count("stop"),
        2,
        "play_stop stops, it does not start again"
    );
    assert_eq!(f.count("play(3)"), 2);
}

#[test]
fn the_field_keys_ask_the_ui_to_focus_their_field() {
    let (_f, mut m) = demo();
    let ran = go("transport.go_position", &mut m).unwrap();
    assert_eq!(ran.focus, Some(FieldFocus::Position));
    let ran = go("transport.go_edit_in", &mut m).unwrap();
    assert_eq!(ran.focus, Some(FieldFocus::EditIn));
    assert_eq!(go("transport.rewind", &mut m).unwrap().focus, None);
}

#[test]
fn the_text_editing_owners_gate_the_keys() {
    let (_f, mut m) = demo();
    assert!(m.transport_keys_enabled() && m.return_key_enabled());
    m.begin_text_editing("a");
    m.begin_text_editing("b");
    m.end_text_editing("a");
    assert!(!m.transport_keys_enabled() && !m.return_key_enabled());
    m.end_text_editing("b");
    assert!(m.transport_keys_enabled());
}

#[test]
fn every_transport_command_is_in_the_registry() {
    assert_eq!(
        TRANSPORT_COMMANDS.len(),
        66,
        "slice s88 adds the three loop range commands, and Task 10b the two inserts; gap slice Task 17 adds transport.set_overdub, transport.set_punch, locator.set and locator.clear; Tap Tempo adds transport.tap_tempo"
    );
    for id in TRANSPORT_COMMANDS {
        assert!(registry::find(id).is_some(), "{id}");
    }
}

#[test]
fn transport_commands_refuse_extra_params() {
    let (f, mut m) = demo();
    let bars = vec![("bars".to_string(), ArgValue::Int(2))];
    let e = failure(run("transport.rewind", &bars, &mut m));
    assert_eq!(e.code, ErrorCode::InvalidParams);
    let x = vec![("x".to_string(), ArgValue::Text("x".into()))];
    let e = failure(run("transport.fast_forward", &x, &mut m));
    assert_eq!(e.code, ErrorCode::InvalidParams);
    for id in TRANSPORT_COMMANDS
        .iter()
        .filter(|i| **i != "transport.loop")
    {
        assert_eq!(
            failure(run(id, &bars, &mut m)).code,
            ErrorCode::InvalidParams,
            "{id}"
        );
    }
    assert!(f.calls().is_empty(), "{:?}", f.calls());
}

fn on(value: bool) -> Vec<(String, ArgValue)> {
    vec![("on".to_string(), ArgValue::Flag(value))]
}

#[test]
fn modes_toggle_or_take_their_flag() {
    use vizdaw_app::commands::is_on;
    let (_f, mut m) = demo();
    assert!(m.layout().transport.overdub, "a new document overdubs");
    assert!(!m.layout().transport.punch);
    run("transport.overdub", &on(false), &mut m).unwrap();
    assert!(!m.layout().transport.overdub);
    for id in ["transport.overdub", "transport.punch"] {
        let value = |m: &DocumentModel| {
            if id == "transport.overdub" {
                m.layout().transport.overdub
            } else {
                m.layout().transport.punch
            }
        };
        run(id, &on(true), &mut m).unwrap();
        assert!(value(&m) && is_on(id, &m), "{id} on");
        run(id, &on(true), &mut m).unwrap();
        assert!(value(&m), "{id} stays on");
        go(id, &mut m).unwrap();
        assert!(!value(&m) && !is_on(id, &m), "{id} toggled off");
        assert!(enabled(id, &m));
    }
    assert!(!m.can_undo(), "the modes are no undo step");
    let bad = vec![("on".to_string(), ArgValue::Int(1))];
    assert_eq!(
        failure(run("transport.punch", &bad, &mut m)).code,
        ErrorCode::InvalidParams
    );
}

#[test]
fn go_to_punch_fields_asks_for_punch_in() {
    let (_f, mut m) = demo();
    let ran = go("transport.go_punch", &mut m).unwrap();
    assert_eq!(ran.focus, Some(FieldFocus::Punch));
    assert!(enabled("transport.go_punch", &m));
    let ran = perform_from_menu("transport.go_punch", &mut m).unwrap();
    assert_eq!(ran.focus, Some(FieldFocus::Punch));
}

#[test]
fn locators_are_set_jumped_to_and_cleared() {
    use vizdaw_app::commands::locator;
    let (f, mut m) = demo();
    is(
        &failure(go("locator.go_3", &mut m)),
        ErrorCode::Unavailable,
        "Locator 3 is not set.",
    );
    f.set_transport(|t| t.tick = 12_345);
    go("locator.set_3", &mut m).unwrap();
    assert_eq!(m.layout().transport.locator(3), Some(12_345));
    f.set_transport(|t| t.tick = 0);
    go("locator.go_3", &mut m).unwrap();
    assert_eq!(tick(&f), 12_345);
    go("locator.clear_3", &mut m).unwrap();
    assert_eq!(m.layout().transport.locator(3), None);
    assert_eq!(locator("locator.clear_9"), Some(("clear", 9)));
    assert_eq!(locator("locator.go_0"), Some(("go", 0)));
    assert_eq!(locator("transport.stop"), None);
    assert!(!m.can_undo(), "locators are no undo step");
    // The menu's refusal shows in the status line.
    perform_from_menu("locator.go_7", &mut m).unwrap_err();
    assert_eq!(m.status(), Some("Locator 7 is not set."));
}

#[test]
fn locator_refusals_menus_and_stop_match_their_run() {
    let (f, mut m) = demo();
    f.set_transport(|t| t.tick = 1 << 41);
    is(
        &failure(go("locator.set_2", &mut m)),
        ErrorCode::Failed,
        "Locator 2 cannot be set at this position.",
    );
    assert_eq!(m.layout().transport.locator(2), None);
    let mut e = DocumentModel::new(Arc::new(FakeSession::new(vec![]))).unwrap();
    assert_eq!(e.selected_seq(), None);
    for id in ["locator.set_1", "locator.clear_1", "locator.go_1"] {
        assert!(enabled(id, &e), "{id} runs without a sequence");
    }
    go("locator.set_1", &mut e).unwrap();
    assert_eq!(e.layout().transport.locator(1), Some(0));
    f.set_transport(|t| t.tick = 0);
    m.poll_transport().unwrap();
    f.set_transport(|t| t.playing = true);
    go("transport.stop", &mut m).expect("not the stale cache");
    assert!(!playing(&f));
}

#[test]
fn the_new_bare_key_commands_wait_for_text_fields() {
    let (_f, mut m) = demo();
    m.begin_text_editing("x");
    for id in [
        "transport.overdub",
        "transport.punch",
        "transport.go_punch",
        "locator.set_3",
        "locator.go_1",
        "locator.clear_1",
    ] {
        is(&failure(go(id, &mut m)), ErrorCode::Unavailable, TEXT);
        assert!(!enabled(id, &m), "{id}");
    }
    assert!(m.layout().transport.overdub && !m.layout().transport.punch);
    assert_eq!(m.layout().transport.locator(3), None);
    m.end_text_editing("x");
    go("locator.set_3", &mut m).unwrap();
}

// ---- Recording, the click and arming (slice 8a Task 4) ----

fn armed_lanes(f: &FakeSession) -> Vec<bool> {
    use vizdaw_app::DocSession;
    f.lanes(3).unwrap().iter().map(|l| l.arm).collect()
}

/// Swift `recordArmMovesAndARefusalShows`: Arm Next moves the arm, one
/// undo step; the core's refusal is `failed` in its words and shows in the
/// status line.
#[test]
fn record_arm_moves_and_a_refusal_shows() {
    let (f, mut m) = demo();
    go("transport.arm_next", &mut m).unwrap();
    assert_eq!(f.count("move_record_arm(3,true)"), 1);
    assert_eq!(armed_lanes(&f), [true, false], "none armed: the first");
    assert_eq!(m.undo_title(), "Undo Move Record Arm");
    go("transport.arm_next", &mut m).unwrap();
    assert_eq!(armed_lanes(&f), [false, true]);
    let e = failure(go("transport.arm_next", &mut m));
    is(
        &e,
        ErrorCode::Failed,
        "there is no track after the armed one",
    );
    assert_eq!(m.status(), Some("there is no track after the armed one"));
    go("transport.arm_previous", &mut m).unwrap();
    assert_eq!(armed_lanes(&f), [true, false]);
}

/// e2e `records_audio_loop_takes_and_midi`: with none armed, ⌥⇧↑ arms the
/// last track.
#[test]
fn arm_previous_with_none_armed_arms_the_last_track() {
    let (f, mut m) = demo();
    perform_from_menu("transport.arm_previous", &mut m).unwrap();
    assert_eq!(armed_lanes(&f), [false, true]);
}

/// Swift `busyIsBusyAndAnOpenDragBlocksArming` (the arm half).
#[test]
fn busy_is_busy_and_an_open_drag_blocks_arming() {
    let (f, mut m) = demo();
    f.fail_next(
        "move_record_arm",
        VizError::Busy {
            message: "The core is busy.".into(),
        },
    );
    is(
        &failure(go("transport.arm_next", &mut m)),
        ErrorCode::Busy,
        "The core is busy.",
    );
    assert!(m.begin_gesture("Move", vec![]));
    is(
        &failure(go("transport.arm_next", &mut m)),
        ErrorCode::Unavailable,
        "Finish the drag first.",
    );
    assert_eq!(f.count("move_record_arm(3,true)"), 0);
}

/// Arming needs a sequence; it does not wait for a text field (it has a
/// chorded key), in the menu or on the channel.
#[test]
fn arming_needs_a_sequence_but_no_free_keyboard() {
    let (f, mut m) = demo();
    m.begin_text_editing("track-rename");
    for id in ["transport.arm_next", "transport.arm_previous"] {
        assert!(enabled(id, &m), "{id}");
    }
    go("transport.arm_next", &mut m).unwrap();
    perform_from_menu("transport.arm_next", &mut m).unwrap();
    assert_eq!(f.count("move_record_arm(3,true)"), 2);
    m.end_text_editing("track-rename");
    m.select(None);
    for id in ["transport.arm_next", "transport.arm_previous"] {
        assert!(!enabled(id, &m), "{id}");
        is(
            &failure(go(id, &mut m)),
            ErrorCode::Unavailable,
            "Select a sequence first.",
        );
    }
}

fn args(pairs: &[(&str, ArgValue)]) -> Vec<(String, ArgValue)> {
    pairs
        .iter()
        .map(|(n, v)| ((*n).to_string(), v.clone()))
        .collect()
}

/// Swift `clickTogglesAndShowsItsCheck`: Click's check follows the
/// transport read; without `on` it flips, with `on` it sets, one session
/// call each. It waits for no text field.
#[test]
fn click_toggles_and_shows_its_check() {
    use vizdaw_app::commands::is_on;
    use vizdaw_ffi::ClickRow;
    use vizdaw_ffi::control::{ControlArg, ControlValue};
    use vizdaw_ffi::session::click::ClickModeRow;
    let (f, mut m) = demo();
    assert!(!is_on("transport.click", &m));
    assert!(enabled("transport.click", &m));
    f.set_transport(|t| {
        t.click = Some(ClickRow {
            on: true,
            level_db: -6.0,
            mode: ClickModeRow::PlayAndRecord,
        })
    });
    m.poll_transport().unwrap();
    assert!(is_on("transport.click", &m), "the check follows the read");
    f.set_click_row(ClickRow {
        on: true,
        level_db: -6.0,
        mode: ClickModeRow::PlayAndRecord,
    });
    perform_from_menu("transport.click", &mut m).unwrap();
    assert!(!is_on("transport.click", &m), "flipped off");
    let last = f.clicks_run().last().cloned().unwrap();
    assert_eq!((last.0.as_str(), last.1.len()), ("transport.click", 0));
    m.begin_text_editing("track-rename");
    assert!(enabled("transport.click", &m), "no text gate");
    go("transport.click", &mut m).unwrap();
    assert!(is_on("transport.click", &m), "flipped on");
    run("transport.click", &on(true), &mut m).unwrap();
    assert_eq!(
        f.clicks_run().last().unwrap().1,
        [ControlArg {
            name: "on".into(),
            value: ControlValue::Flag { value: true },
        }],
        "the channel's on is passed on"
    );
    f.fail_next(
        "run_click",
        VizError::Model {
            message: "no".into(),
        },
    );
    is(
        &failure(go("transport.click", &mut m)),
        ErrorCode::Failed,
        "no",
    );
    assert!(m.alert.is_none(), "a refusal raises no alert");
    assert!(m.begin_gesture("Move", vec![]));
    is(
        &failure(go("transport.click", &mut m)),
        ErrorCode::Unavailable,
        "Finish the drag first.",
    );
}

/// Swift `clickLevelAndModeReachTheSession`: the level and mode go to the
/// session with the channel's arguments; a key or menu item (no
/// arguments) is unavailable and reaches no session.
#[test]
fn click_level_and_mode_reach_the_session() {
    use vizdaw_ffi::session::click::ClickModeRow;
    let (f, mut m) = demo();
    let level = args(&[("level_db", ArgValue::Text("-12".into()))]);
    run("transport.set_click_level", &level, &mut m).unwrap();
    let last = f.clicks_run().last().cloned().unwrap();
    assert_eq!(last.0, "transport.set_click_level");
    assert_eq!(m.last_transport().click.map(|c| c.level_db), Some(-12.0));
    let mode = args(&[("mode", ArgValue::Text("record_only".into()))]);
    run("transport.set_click_mode", &mode, &mut m).unwrap();
    assert_eq!(
        m.last_transport().click.map(|c| c.mode),
        Some(ClickModeRow::RecordOnly)
    );
    let runs = f.clicks_run().len();
    assert_eq!(
        failure(go("transport.set_click_level", &mut m)).code,
        ErrorCode::Failed,
        "the session refuses no level"
    );
    is(
        &failure(perform_from_menu("transport.set_click_level", &mut m)),
        ErrorCode::Unavailable,
        "Click Level needs a level, such as -12 dB.",
    );
    is(
        &failure(perform_from_menu("transport.set_click_mode", &mut m)),
        ErrorCode::Unavailable,
        "Click Mode needs a mode: play_and_record or record_only.",
    );
    assert_eq!(
        m.status(),
        Some("Click Mode needs a mode: play_and_record or record_only.")
    );
    assert_eq!(f.clicks_run().len(), runs, "a key reaches no session");
}

/// Record waits for a free keyboard (its key is bare R), but an open punch
/// draft refuses it first, on every path.
#[test]
fn record_refuses_an_open_draft_before_the_text_gate() {
    use vizdaw_app::transport_fields::TransportField;
    let (f, mut m) = demo();
    m.begin_text_editing("track-rename");
    assert!(!enabled("transport.record", &m));
    is(
        &failure(go("transport.record", &mut m)),
        ErrorCode::Unavailable,
        TEXT,
    );
    m.end_text_editing("track-rename");
    assert!(enabled("transport.record", &m));
    m.set_record_popover(true);
    m.punch_focus_changed(None, Some(TransportField::PunchIn));
    m.set_punch_text(TransportField::PunchIn, "5");
    assert!(
        !m.transport_keys_enabled(),
        "the punch field has the keyboard"
    );
    let draft = "Press Return to set the punch, or Esc to discard it.";
    is(
        &failure(go("transport.record", &mut m)),
        ErrorCode::Failed,
        draft,
    );
    is(
        &failure(perform_from_menu("transport.record", &mut m)),
        ErrorCode::Failed,
        draft,
    );
    assert_eq!(m.status(), Some(draft));
    assert_eq!(
        m.punch_text(TransportField::PunchIn),
        "5",
        "the draft stays"
    );
    assert!(m.record().shows_popover());
    assert_eq!(f.count("record(3)"), 0);
    m.select(None);
    assert!(!enabled("transport.record", &m));
}

/// Record over the channel records and, again, stops; keep and discard
/// run only while loop recording, with no text gate.
#[test]
fn record_keep_and_discard_run_from_the_commands() {
    let (f, _) = demo();
    f.set_lanes(3, vec![armed_audio(30)]);
    let mut m = DocumentModel::new(f.clone()).unwrap();
    assert!(!enabled("record.keep_pass", &m));
    is(
        &failure(go("record.keep_pass", &mut m)),
        ErrorCode::Unavailable,
        "Keep and discard act on loop passes while recording.",
    );
    m.toggle_loop();
    go("transport.record", &mut m).unwrap();
    assert!(m.record().is_recording());
    assert!(enabled("transport.record", &m));
    m.begin_text_editing("track-rename");
    assert!(enabled("record.keep_pass", &m) && enabled("record.discard_pass", &m));
    f.next_pass();
    go("record.keep_pass", &mut m).unwrap();
    assert_eq!(f.count("keep_pass"), 1);
    perform_from_menu("record.discard_pass", &mut m).unwrap();
    assert_eq!(f.count("discard_pass"), 1);
    m.end_text_editing("track-rename");
    go("transport.record", &mut m).unwrap();
    assert!(!m.record().is_recording());
    assert_eq!(m.undo_title(), "Undo Record");
}

fn armed_audio(id: u64) -> vizdaw_ffi::snapshot::LaneRow {
    let mut l = support::lane_row(id, "Vocal", false);
    l.arm = true;
    l.input = Some(vizdaw_ffi::edit::LaneInputRow::Audio {
        first: 0,
        stereo: false,
        return_of: None,
    });
    l
}

// ---- The loop range (slice s88 Task 10) ----

fn int(name: &str, v: i64) -> (String, ArgValue) {
    (name.to_string(), ArgValue::Int(v))
}

fn ticks(start: i64, end: i64) -> TickRange {
    TickRange { start, end }
}

fn set_range(start: i64, end: i64) -> Vec<(String, ArgValue)> {
    vec![int("start", start), int("end", end)]
}

/// The loop range edits the session received: (sequence, range).
fn loop_edits(f: &FakeSession) -> Vec<(u64, Option<TickRange>)> {
    use vizdaw_ffi::edit::{EditCommand, SequenceEdit};
    f.edits()
        .into_iter()
        .filter_map(|e| match e {
            EditCommand::Sequence {
                edit: SequenceEdit::SetLoopRange { seq, range },
            } => Some((seq, range)),
            _ => None,
        })
        .collect()
}

/// The session's Loop switches, in order.
fn loop_switches(f: &FakeSession) -> Vec<String> {
    f.calls()
        .into_iter()
        .filter(|c| c.starts_with("set_loop("))
        .collect()
}

#[test]
fn set_loop_to_selection_sets_the_shown_sequences_range() {
    use vizdaw_app::references::NEEDS_RANGE;
    let (f, mut m) = demo();
    assert_eq!(m.selected_seq(), Some(3));
    assert!(!enabled("transport.loop_to_selection", &m));
    is(
        &failure(go("transport.loop_to_selection", &mut m)),
        ErrorCode::Unavailable,
        NEEDS_RANGE,
    );
    let e = perform_from_menu("transport.loop_to_selection", &mut m).unwrap_err();
    assert_eq!(e.message, NEEDS_RANGE);
    assert_eq!(m.status(), Some(NEEDS_RANGE));
    assert!(!m.loop_to_selection());
    assert!(f.edits().is_empty(), "{:?}", f.edits());

    m.set_time_range(ticks(BAR, 3 * BAR));
    assert!(enabled("transport.loop_to_selection", &m));
    go("transport.loop_to_selection", &mut m).unwrap();
    assert_eq!(f.edits().len(), 1, "{:?}", f.edits());
    assert_eq!(loop_edits(&f), [(3, Some(ticks(BAR, 3 * BAR)))]);
    assert_eq!(m.loop_range(), Some(ticks(BAR, 3 * BAR)));
    assert_eq!(m.snapshot().undo_label.as_deref(), Some("Set Loop Range"));
}

#[test]
fn set_loop_to_selection_turns_loop_on() {
    let (f, mut m) = demo();
    m.set_time_range(ticks(0, BAR));
    assert!(!m.looping());
    f.clear_calls();
    perform_from_menu("transport.loop_to_selection", &mut m).unwrap();
    assert!(m.looping() && f.looped());
    let calls = f.calls();
    let edit = calls.iter().position(|c| c == "edit");
    let on = calls.iter().position(|c| c == "set_loop(true)");
    assert!(
        edit.is_some() && on.is_some() && edit < on,
        "the range first, then Loop: {calls:?}"
    );

    // Loop already on: the range alone.
    f.clear_calls();
    m.set_time_range(ticks(BAR, 2 * BAR));
    go("transport.loop_to_selection", &mut m).unwrap();
    assert_eq!(loop_edits(&f).len(), 2);
    assert!(loop_switches(&f).is_empty(), "{:?}", f.calls());
    assert_eq!(m.loop_range(), Some(ticks(BAR, 2 * BAR)));

    // Undo puts the range back; Loop's switch is not part of the step.
    go("edit.undo", &mut m).unwrap();
    assert_eq!(m.loop_range(), Some(ticks(0, BAR)));
    assert!(m.looping() && f.looped());
    assert!(loop_switches(&f).is_empty(), "{:?}", f.calls());

    // A refused edit leaves Loop off.
    let (f, mut m) = demo();
    m.set_time_range(ticks(0, BAR));
    f.set_edit_error(Some(VizError::Model {
        message: "Not now.".into(),
    }));
    f.clear_calls();
    is(
        &failure(go("transport.loop_to_selection", &mut m)),
        ErrorCode::Failed,
        "Not now.",
    );
    assert!(!m.set_loop_range_and_loop(3, ticks(0, BAR)));
    assert_eq!(m.status(), Some("Not now."));
    assert!(loop_switches(&f).is_empty(), "{:?}", f.calls());
    assert!(!m.looping() && !f.looped());
}

#[test]
fn set_and_clear_from_the_channel_leave_loop_alone() {
    for looping in [false, true] {
        let (f, mut m) = demo();
        if looping {
            go("transport.loop", &mut m).unwrap();
        }
        f.clear_calls();
        run("transport.set_loop_range", &set_range(0, BAR), &mut m).unwrap();
        assert_eq!(m.loop_range(), Some(ticks(0, BAR)));
        run("transport.clear_loop_range", &[], &mut m).unwrap();
        assert_eq!(m.loop_range(), None);
        assert_eq!(loop_edits(&f), [(3, Some(ticks(0, BAR))), (3, None)]);
        assert!(loop_switches(&f).is_empty(), "{:?}", f.calls());
        assert_eq!((m.looping(), f.looped()), (looping, looping));
        // The model's own call leaves it too.
        assert!(m.set_loop_range(3, Some(ticks(BAR, 2 * BAR))));
        assert!(loop_switches(&f).is_empty(), "{:?}", f.calls());
        assert_eq!(m.looping(), looping);
    }
}

#[test]
fn clear_loop_range_is_enabled_only_with_a_range() {
    let (f, mut m) = demo();
    assert!(!enabled("transport.clear_loop_range", &m));
    assert!(enabled("transport.set_loop_range", &m));
    run("transport.set_loop_range", &set_range(BAR, 2 * BAR), &mut m).unwrap();
    assert!(enabled("transport.clear_loop_range", &m));
    perform_from_menu("transport.clear_loop_range", &mut m).unwrap();
    assert_eq!(loop_edits(&f).last(), Some(&(3, None)));
    assert_eq!(m.loop_range(), None);
    assert!(!enabled("transport.clear_loop_range", &m));
    assert_eq!(m.snapshot().undo_label.as_deref(), Some("Set Loop Range"));
    // A text field holds no key of theirs: they stay enabled.
    run("transport.set_loop_range", &set_range(BAR, 2 * BAR), &mut m).unwrap();
    m.set_time_range(ticks(0, BAR));
    m.begin_text_editing("track-rename");
    for id in [
        "transport.set_loop_range",
        "transport.clear_loop_range",
        "transport.loop_to_selection",
    ] {
        assert!(enabled(id, &m), "{id}");
    }
    m.end_text_editing("track-rename");
    // No sequence shown: none of them.
    m.select(None);
    for id in [
        "transport.set_loop_range",
        "transport.clear_loop_range",
        "transport.loop_to_selection",
    ] {
        assert!(!enabled(id, &m), "{id}");
    }
}

/// An editor's window can show another sequence than the arrangement: its
/// ruler has that sequence's loop, and a drag edits that one only.
#[test]
fn a_loop_press_is_of_its_rulers_own_sequence() {
    use vizdaw_app::arrangement::{LoopBrace, LoopPress, TimeAxis};
    let (f, mut m) = demo();
    assert!(m.set_loop_range(3, Some(ticks(BAR, 2 * BAR))));
    m.select(Some(2));
    assert_eq!(m.loop_range(), None, "the arrangement's");
    assert_eq!(m.loop_brace(3), Some((ticks(BAR, 2 * BAR), false)));
    let axis = TimeAxis::default();
    let (x, y) = (axis.x(2 * BAR), LoopBrace::BAND_TOP);
    assert_eq!(LoopPress::at(&m, 3, x, y - 1., &axis), None, "above it");
    let press = LoopPress::at(&m, 3, x, y, &axis).unwrap();
    let to = axis.x(3 * BAR);
    let range = press.range(2 * BAR, to, &axis, &m.layout().snap, &[]);
    assert_eq!(range, Some(ticks(BAR, 3 * BAR)), "its end");
    let sent = loop_edits(&f).len();
    press.set(&mut m, Some(2), range.unwrap());
    press.set(&mut m, None, range.unwrap());
    assert_eq!(loop_edits(&f).len(), sent, "another sequence shows now");
    press.set(&mut m, Some(3), range.unwrap());
    assert_eq!(loop_edits(&f).last(), Some(&(3, Some(ticks(BAR, 3 * BAR)))));
}

#[test]
fn the_default_loop_is_bar_1_to_the_end() {
    let (f, mut m) = demo();
    assert_eq!(m.default_loop(), Some(ticks(0, BAR)));
    f.set_length(3, 0);
    let mut m0 = DocumentModel::new(f.clone()).unwrap();
    assert_eq!(m0.selected_seq(), Some(3));
    assert_eq!(m0.default_loop(), None);
    m0.select(None);
    assert_eq!(m0.default_loop(), None);
    m.select(None);
    assert_eq!(m.loop_range(), None);
}

#[test]
fn set_loop_range_over_the_channel_checks_its_ends() {
    let (f, mut m) = demo();
    for (start, end) in [(BAR, BAR), (2 * BAR, BAR)] {
        is(
            &failure(run(
                "transport.set_loop_range",
                &set_range(start, end),
                &mut m,
            )),
            ErrorCode::InvalidParams,
            "End must be after Start.",
        );
    }
    let only_start = vec![int("start", 0)];
    assert_eq!(
        failure(run("transport.set_loop_range", &only_start, &mut m)).code,
        ErrorCode::InvalidParams
    );
    assert!(f.edits().is_empty(), "{:?}", f.edits());

    // `seq` defaults to the shown sequence; another is named.
    run("transport.set_loop_range", &set_range(0, BAR), &mut m).unwrap();
    let mut other = set_range(BAR, 2 * BAR);
    other.push(int("seq", 1));
    run("transport.set_loop_range", &other, &mut m).unwrap();
    run("transport.clear_loop_range", &[int("seq", 1)], &mut m).unwrap();
    assert_eq!(
        loop_edits(&f),
        [
            (3, Some(ticks(0, BAR))),
            (1, Some(ticks(BAR, 2 * BAR))),
            (1, None),
        ]
    );
    assert_eq!(m.loop_range(), Some(ticks(0, BAR)), "the shown one's");

    let mut unknown = set_range(0, BAR);
    unknown.push(int("seq", 99));
    is(
        &failure(run("transport.set_loop_range", &unknown, &mut m)),
        ErrorCode::Failed,
        "There is no sequence 99.",
    );
    is(
        &failure(run("transport.clear_loop_range", &[int("seq", 99)], &mut m)),
        ErrorCode::Failed,
        "There is no sequence 99.",
    );
    m.select(None);
    is(
        &failure(run("transport.set_loop_range", &set_range(0, BAR), &mut m)),
        ErrorCode::Unavailable,
        "Select a sequence first.",
    );
    assert_eq!(loop_edits(&f).len(), 3);
}

#[test]
fn the_fake_refuses_a_loop_range_while_recording() {
    use vizdaw_app::DocSession;
    use vizdaw_ffi::edit::{EditCommand, LaneEdit, LaneInputRow, SequenceEdit};
    use vizdaw_ffi::session::{RECORDING_LANES, RECORDING_LOOP};
    let (f, _) = demo();
    let mut l = support::lane_row(30, "Vocal", false);
    l.arm = true;
    l.input = Some(LaneInputRow::Audio {
        first: 0,
        stereo: true,
        return_of: None,
    });
    f.set_lanes(3, vec![l]);
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.toggle_record().unwrap();
    let set = EditCommand::Sequence {
        edit: SequenceEdit::SetLoopRange {
            seq: 3,
            range: Some(ticks(0, BAR)),
        },
    };
    let busy = |message: &str| VizError::Busy {
        message: message.into(),
    };
    assert_eq!(
        format!("{:?}", f.edit(set.clone()).unwrap_err()),
        format!("{:?}", busy(RECORDING_LOOP))
    );
    let arm = EditCommand::Lane {
        edit: LaneEdit::SetFlags {
            seq: 3,
            lane: 30,
            mute: None,
            solo: None,
            arm: Some(false),
        },
    };
    assert_eq!(
        format!("{:?}", f.edit(arm).unwrap_err()),
        format!("{:?}", busy(RECORDING_LANES)),
        "a lanes change keeps its own words"
    );
    assert!(!m.set_loop_range(3, None));
    assert_eq!(m.status(), Some(RECORDING_LOOP));
    m.set_time_range(ticks(0, BAR));
    for (id, args) in [
        ("transport.set_loop_range", set_range(0, BAR)),
        ("transport.clear_loop_range", vec![]),
        ("transport.loop_to_selection", vec![]),
    ] {
        is(
            &failure(run(id, &args, &mut m)),
            ErrorCode::Busy,
            RECORDING_LOOP,
        );
    }
    assert!(loop_edits(&f).is_empty(), "{:?}", f.edits());
    assert!(!m.looping());
    // After Stop it goes through.
    m.toggle_record().unwrap();
    run("transport.set_loop_range", &set_range(0, BAR), &mut m).unwrap();
    assert_eq!(loop_edits(&f), [(3, Some(ticks(0, BAR)))]);
}

/// Task 9 fix round 1 (review Important 1), as the core: while recording,
/// an undo or redo of a loop range step is refused (the recording's group
/// holds only its own steps) and changes nothing.
#[test]
fn the_fake_refuses_to_undo_or_redo_a_loop_range_while_recording() {
    use vizdaw_app::DocSession;
    use vizdaw_ffi::edit::{EditCommand, LaneInputRow, SequenceEdit};
    let (f, _) = demo();
    let mut l = support::lane_row(30, "Vocal", false);
    l.arm = true;
    l.input = Some(LaneInputRow::Audio {
        first: 0,
        stereo: true,
        return_of: None,
    });
    f.set_lanes(3, vec![l]);
    let mut m = DocumentModel::new(f.clone()).unwrap();
    let set = |range| EditCommand::Sequence {
        edit: SequenceEdit::SetLoopRange {
            seq: 3,
            range: Some(range),
        },
    };
    f.edit(set(ticks(0, BAR))).unwrap();
    f.edit(set(ticks(BAR, 2 * BAR))).unwrap();
    // Undo the second: the first is still to undo, the second to redo.
    let mut next = f.snapshot().unwrap();
    next.undo_label = Some("Set Loop Range".into());
    next.redo_label = Some("Set Loop Range".into());
    f.bump(next);
    f.undo().unwrap();
    let range = |f: &FakeSession| f.sequence_info(3).unwrap().loop_range;
    assert_eq!(range(&f), Some(ticks(0, BAR)));
    m.toggle_record().unwrap();
    for (what, r) in [("undo", f.undo()), ("redo", f.redo())] {
        assert_eq!(
            format!("{:?}", r.unwrap_err()),
            format!(
                "{:?}",
                VizError::Model {
                    message: format!("invalid: nothing to {what}")
                }
            ),
            "{what}"
        );
    }
    assert_eq!(range(&f), Some(ticks(0, BAR)));
}

// ---- Insert Tempo Change and Insert Meter Change (slice s88 Task 10b) ----

const INSERT_TEMPO: &str = "transport.insert_tempo";
const INSERT_METER: &str = "transport.insert_meter";

/// The demo's Song shown (eight bars at 120 BPM in 4/4), the transport
/// stopped at `tick` on it, and no detail open.
fn song_at(tick: i64) -> (Arc<FakeSession>, DocumentModel) {
    use vizdaw_app::DocSession;
    let f = Arc::new(demo_fake());
    f.set_length(3, 8 * BAR);
    let mut info = f.sequence_info(3).unwrap();
    info.tempo = vec![vizdaw_ffi::events::TempoPointRow {
        tick: 0,
        bpm: 120.,
        shape: vizdaw_ffi::events::SegmentShapeRow::Hold,
    }];
    f.set_info(3, info);
    f.set_transport(|t| {
        t.seq = Some(3);
        t.tick = tick;
    });
    let m = DocumentModel::new(f.clone()).unwrap();
    assert!(m.layout().detail.is_none());
    (f, m)
}

fn text(name: &str, v: &str) -> (String, ArgValue) {
    (name.to_string(), ArgValue::Text(v.into()))
}

/// The last chore the session ran, its arguments as (name, value).
fn last_chore(f: &FakeSession) -> (String, Vec<(String, ControlValue)>) {
    let (id, args) = f.chores_run().last().cloned().expect("a chore ran");
    (id, args.into_iter().map(|a| (a.name, a.value)).collect())
}

fn int_value(name: &str, value: i64) -> (String, ControlValue) {
    (name.to_string(), ControlValue::Int { value })
}

fn text_value(name: &str, value: &str) -> (String, ControlValue) {
    (
        name.to_string(),
        ControlValue::Text {
            value: value.into(),
        },
    )
}

/// The pane's detail: a List on the whole of sequence 3.
fn shows_the_song_list(m: &DocumentModel) {
    let d = m.layout().detail.clone().expect("a detail");
    assert_eq!(
        (d.kind, d.target),
        (DetailEditorKind::List, EditorTarget::Sequence { seq: 3 })
    );
}

fn cursor(m: &DocumentModel) -> (ListKind, i64) {
    let r = m.list_cursor_row().expect("a cursor row");
    (r.kind(), r.tick())
}

#[test]
fn insert_tempo_from_the_menu_inserts_at_the_playhead_and_shows_the_row() {
    let (f, mut m) = song_at(2 * BAR);
    go(INSERT_TEMPO, &mut m).unwrap();
    assert_eq!(
        last_chore(&f),
        (
            INSERT_TEMPO.to_string(),
            vec![int_value("seq", 3), int_value("tick", 2 * BAR)]
        ),
        "no `bpm`: the core takes the tempo there"
    );
    assert_eq!(
        m.snapshot().undo_label.as_deref(),
        Some("Insert Tempo Change")
    );
    shows_the_song_list(&m);
    assert_eq!(cursor(&m), (ListKind::Tempo, 2 * BAR));

    // From the menu, over a List open on one track: the whole sequence.
    let (f, mut m) = song_at(BAR);
    m.open_detail(
        EditorTarget::Lane { seq: 3, lane: 31 },
        Some(DetailEditorKind::List),
    );
    perform_from_menu(INSERT_TEMPO, &mut m).unwrap();
    assert_eq!(f.chores_run().len(), 1);
    shows_the_song_list(&m);
    assert_eq!(cursor(&m), (ListKind::Tempo, BAR));

    // The transport on another sequence: bar 1 of the shown one.
    let (f, mut m) = song_at(BAR);
    f.set_transport(|t| t.seq = Some(2));
    go(INSERT_TEMPO, &mut m).unwrap();
    assert_eq!(
        last_chore(&f).1,
        [int_value("seq", 3), int_value("tick", 0)]
    );
}

#[test]
fn insert_meter_from_the_menu_goes_to_the_next_barline() {
    use vizdaw_app::DocSession;
    let (f, mut m) = song_at(2 * BAR + 100);
    perform_from_menu(INSERT_METER, &mut m).unwrap();
    assert_eq!(
        last_chore(&f),
        (
            INSERT_METER.to_string(),
            vec![int_value("seq", 3), int_value("tick", 2 * BAR + 100)]
        )
    );
    assert_eq!(
        m.snapshot().undo_label.as_deref(),
        Some("Insert Meter Change")
    );
    let ticks: Vec<i64> = f
        .sequence_info(3)
        .unwrap()
        .meter
        .iter()
        .map(|e| e.tick)
        .collect();
    assert_eq!(ticks, [0, 3 * BAR], "the fake puts it on the next barline");
    shows_the_song_list(&m);
    assert_eq!(cursor(&m), (ListKind::Meter, 3 * BAR));
}

/// `shape` is the shape of the segment from the new point to the next; it
/// goes to the core as given, and without one the point holds.
#[test]
fn insert_tempo_takes_a_shape() {
    use vizdaw_app::DocSession;
    use vizdaw_ffi::events::SegmentShapeRow as S;
    let shape_at = |f: &FakeSession, tick: i64| {
        f.sequence_info(3)
            .unwrap()
            .tempo
            .iter()
            .find(|p| p.tick == tick)
            .map(|p| p.shape)
    };
    for (name, want) in [
        (Some("s_curve"), S::SCurve { bend: 500 }),
        (Some("ease_out"), S::EaseOut { bend: 500 }),
        (Some("straight"), S::Straight),
        (None, S::Hold),
    ] {
        let (f, mut m) = song_at(2 * BAR);
        let mut args = vec![text("bpm", "90")];
        if let Some(n) = name {
            args.push(text("shape", n));
        }
        run(INSERT_TEMPO, &args, &mut m).unwrap();
        let (_, sent) = last_chore(&f);
        assert_eq!(
            sent.iter().any(|(n, _)| n == "shape"),
            name.is_some(),
            "{name:?}"
        );
        assert_eq!(shape_at(&f, 2 * BAR), Some(want), "{name:?}");
    }
    // A shape alone still shows the new row to type the tempo in.
    let (f, mut m) = song_at(2 * BAR);
    run(INSERT_TEMPO, &[text("shape", "hold")], &mut m).unwrap();
    assert_eq!(last_chore(&f).1.len(), 3);
    shows_the_song_list(&m);
}

#[test]
fn a_given_value_opens_no_list() {
    let (f, mut m) = song_at(2 * BAR);
    run(INSERT_TEMPO, &[text("bpm", "90")], &mut m).unwrap();
    assert_eq!(
        last_chore(&f).1,
        [
            int_value("seq", 3),
            int_value("tick", 2 * BAR),
            text_value("bpm", "90")
        ]
    );
    assert!(m.layout().detail.is_none(), "{:?}", m.layout().detail);
    // The arguments as given: another tick, another sequence.
    run(
        INSERT_METER,
        &[int("seq", 2), int("tick", BAR), text("meter", "3/4")],
        &mut m,
    )
    .unwrap();
    assert_eq!(
        last_chore(&f),
        (
            INSERT_METER.to_string(),
            vec![
                int_value("seq", 2),
                int_value("tick", BAR),
                text_value("meter", "3/4")
            ]
        )
    );
    assert!(m.layout().detail.is_none());
    // An unknown sequence never reaches the core.
    is(
        &failure(run(INSERT_TEMPO, &[int("seq", 99)], &mut m)),
        ErrorCode::Failed,
        "There is no sequence 99.",
    );
    assert_eq!(f.chores_run().len(), 2);
}

#[test]
fn a_refused_insert_opens_no_list() {
    const TAKEN: &str = "There is already a tempo change there.";
    let (f, mut m) = song_at(2 * BAR);
    f.fail_next(
        "run_chore",
        VizError::Model {
            message: TAKEN.into(),
        },
    );
    is(&failure(go(INSERT_TEMPO, &mut m)), ErrorCode::Failed, TAKEN);
    assert_eq!(m.status(), Some(TAKEN));
    assert!(m.layout().detail.is_none());
    f.fail_next(
        "run_chore",
        VizError::Model {
            message: vizdaw_ffi::chores::METER_TAKEN.into(),
        },
    );
    let e = perform_from_menu(INSERT_METER, &mut m).unwrap_err();
    assert_eq!(e.message, vizdaw_ffi::chores::METER_TAKEN);
    assert_eq!(m.status(), Some(vizdaw_ffi::chores::METER_TAKEN));
    assert!(m.layout().detail.is_none());
    // The List's own refusal is the core's sentence.
    assert_eq!(
        vizdaw_app::list::INSERT_METER_TAKEN,
        vizdaw_ffi::chores::METER_TAKEN
    );
}

#[test]
fn insert_needs_a_sequence_and_no_open_drag() {
    let (f, mut m) = song_at(0);
    for id in [INSERT_TEMPO, INSERT_METER] {
        assert!(enabled(id, &m), "{id}");
    }
    // They have no key: a text field does not hold them.
    m.begin_text_editing("track-rename");
    for id in [INSERT_TEMPO, INSERT_METER] {
        assert!(enabled(id, &m), "{id}");
    }
    m.end_text_editing("track-rename");
    assert!(m.begin_gesture("Move Block", vec![(3, 31)]));
    for id in [INSERT_TEMPO, INSERT_METER] {
        assert!(!enabled(id, &m), "{id}");
        is(
            &failure(go(id, &mut m)),
            ErrorCode::Unavailable,
            GESTURE_OPEN,
        );
    }
    assert!(f.chores_run().is_empty());
    m.end_gesture(None);
    m.select(None);
    for id in [INSERT_TEMPO, INSERT_METER] {
        assert!(!enabled(id, &m), "{id}");
        is(
            &failure(go(id, &mut m)),
            ErrorCode::Unavailable,
            "Select a sequence first.",
        );
    }
    assert!(f.chores_run().is_empty());
}

/// Final review I1: while a pass records or counts in, Insert Tempo Change
/// and Insert Meter Change are disabled and refused on every path (the
/// Transport menu, the channel, and the ruler's menu through the model),
/// `busy` with the Tempo and Sig readouts' sentence in the status line:
/// a recording's frames were fixed when it started. Nothing reaches the
/// core, and the fake refuses the chore as the core does.
#[test]
fn inserts_wait_while_recording() {
    use vizdaw_app::DocSession;
    use vizdaw_app::list::MapChange;
    use vizdaw_app::transport_fields::READOUT_RECORDING;
    use vizdaw_ffi::control::ControlArg;
    use vizdaw_ffi::edit::LaneInputRow;
    assert_eq!(READOUT_RECORDING, vizdaw_ffi::session::RECORDING_TEMPO);
    let (f, _) = song_at(2 * BAR);
    let mut l = support::lane_row(30, "Vocal", false);
    l.arm = true;
    l.input = Some(LaneInputRow::Audio {
        first: 0,
        stereo: true,
        return_of: None,
    });
    f.set_lanes(3, vec![l]);
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.toggle_record().unwrap();
    for id in [INSERT_TEMPO, INSERT_METER] {
        assert!(!enabled(id, &m), "{id}");
        m.set_status(None);
        is(
            &perform_from_menu(id, &mut m).unwrap_err(),
            ErrorCode::Busy,
            READOUT_RECORDING,
        );
        assert_eq!(m.status(), Some(READOUT_RECORDING), "{id}");
        m.set_status(None);
        let value = if id == INSERT_TEMPO {
            text("bpm", "60")
        } else {
            text("meter", "3/4")
        };
        is(
            &failure(run(id, &[int("seq", 3), int("tick", BAR), value], &mut m)),
            ErrorCode::Busy,
            READOUT_RECORDING,
        );
        assert_eq!(m.status(), Some(READOUT_RECORDING), "{id}");
    }
    // The ruler's menu inserts through the model.
    for kind in [MapChange::Tempo, MapChange::Meter] {
        m.set_status(None);
        assert!(!m.insert_map_change(kind, 3, BAR, None));
        assert_eq!(m.status(), Some(READOUT_RECORDING));
    }
    assert!(f.chores_run().is_empty(), "{:?}", f.chores_run());
    assert!(m.layout().detail.is_none(), "no List opens");
    let args = vec![
        ControlArg {
            name: "seq".into(),
            value: ControlValue::Int { value: 3 },
        },
        ControlArg {
            name: "tick".into(),
            value: ControlValue::Int { value: BAR },
        },
    ];
    for id in [INSERT_TEMPO, INSERT_METER] {
        assert_eq!(
            format!("{:?}", f.run_chore(id.into(), args.clone()).unwrap_err()),
            format!(
                "{:?}",
                VizError::Busy {
                    message: READOUT_RECORDING.into()
                }
            ),
            "the fake, as the core"
        );
    }
    assert!(f.chores_run().is_empty());
    // After Stop they go through; a count-in waits as recording does.
    m.toggle_record().unwrap();
    assert!(enabled(INSERT_TEMPO, &m));
    f.set_transport(|t| t.counting_in = true);
    m.poll_transport().unwrap();
    assert!(!enabled(INSERT_TEMPO, &m));
    is(
        &failure(go(INSERT_TEMPO, &mut m)),
        ErrorCode::Busy,
        READOUT_RECORDING,
    );
    f.set_transport(|t| t.counting_in = false);
    m.poll_transport().unwrap();
    go(INSERT_TEMPO, &mut m).unwrap();
    assert_eq!(f.chores_run().len(), 1);
}

// ---- Gap slice Task 11: the tempo, meter and marker edits ----

/// The channel's tempo, meter and marker edits are chores: each is one
/// `run_chore` with its arguments as given and the core's undo step;
/// while recording the tempo and meter ones are `busy`, as the inserts
/// are, and nothing runs.
#[test]
fn map_edits_run_as_chores() {
    use vizdaw_app::transport_fields::READOUT_RECORDING;
    use vizdaw_ffi::edit::LaneInputRow;
    let (f, mut m) = song_at(0);
    type Case = (&'static str, Vec<(String, ArgValue)>, &'static str);
    let cases: [Case; 5] = [
        (
            "transport.set_tempo",
            vec![int("seq", 3), int("index", 0), text("shape", "s_curve")],
            "Change Tempo",
        ),
        (
            "transport.set_meter",
            vec![int("seq", 3), int("index", 0), text("meter", "3/4")],
            "Change Meter",
        ),
        (
            "transport.remove_tempo",
            vec![int("seq", 3), int("index", 1)],
            "Remove Tempo Change",
        ),
        (
            "transport.remove_meter",
            vec![int("seq", 3), int("index", 1)],
            "Remove Meter Change",
        ),
        (
            "marker.move",
            vec![int("seq", 3), int("index", 1), int("tick", BAR)],
            "Move Marker",
        ),
    ];
    for (id, args, step) in &cases {
        assert!(enabled(id, &m), "{id}");
        run(id, args, &mut m).unwrap();
        let (ran, given) = last_chore(&f);
        assert_eq!(ran, *id);
        assert_eq!(given.len(), args.len(), "{id}: {given:?}");
        assert_eq!(given[0], int_value("seq", 3), "{id}");
        assert_eq!(m.snapshot().undo_label.as_deref(), Some(*step), "{id}");
    }
    assert_eq!(f.chores_run().len(), 5);
    // Recording: the tempo and meter edits wait for Stop.
    let mut l = support::lane_row(30, "Vocal", false);
    l.arm = true;
    l.input = Some(LaneInputRow::Audio {
        first: 0,
        stereo: true,
        return_of: None,
    });
    f.set_lanes(3, vec![l]);
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.toggle_record().unwrap();
    for (id, args, _) in cases.iter().take(4) {
        let e = failure(run(id, args, &mut m));
        assert_eq!(
            (e.code, e.message.as_str()),
            (ErrorCode::Busy, READOUT_RECORDING),
            "{id}"
        );
    }
    assert_eq!(f.chores_run().len(), 5, "nothing more ran");
}

fn ints(pairs: &[(&str, i64)]) -> Vec<(String, ArgValue)> {
    pairs
        .iter()
        .map(|(n, v)| (n.to_string(), ArgValue::Int(*v)))
        .collect()
}

/// Gap slice Task 17: the layout's marks and record modes by name, as
/// Co-Producer's preview describes them. Every value is given; none
/// falls back to the playhead, and a partly named form changes nothing.
#[test]
fn named_marks_take_every_value_and_never_the_playhead() {
    let (f, mut m) = demo();
    f.set_transport(|t| t.tick = 12_345);
    run("locator.set", &ints(&[("index", 3), ("tick", BAR)]), &mut m).unwrap();
    assert_eq!(
        m.layout().transport.locator(3),
        Some(BAR),
        "not the playhead"
    );
    run("locator.clear", &ints(&[("index", 3)]), &mut m).unwrap();
    assert_eq!(m.layout().transport.locator(3), None);
    run(
        "transport.set_punch",
        &ints(&[("start", BAR), ("end", 2 * BAR)]),
        &mut m,
    )
    .unwrap();
    let t = &m.layout().transport;
    assert_eq!((t.punch_in, t.punch_out), (BAR, 2 * BAR));
    run("transport.set_overdub", &on(false), &mut m).unwrap();
    assert!(!m.layout().transport.overdub);
    run("transport.set_overdub", &on(true), &mut m).unwrap();
    assert!(m.layout().transport.overdub);
    assert!(!m.can_undo(), "the layout's marks are no undo step");
    // Partly named or bad: refused, nothing changes.
    let marks = m.layout().transport.clone();
    for (id, args) in [
        ("locator.set", ints(&[("index", 4)])),
        ("locator.set", ints(&[("tick", BAR)])),
        ("locator.set", ints(&[("index", 10), ("tick", BAR)])),
        ("locator.clear", vec![]),
        ("transport.set_punch", ints(&[("start", BAR)])),
        (
            "transport.set_punch",
            ints(&[("start", 2 * BAR), ("end", BAR)]),
        ),
        ("transport.set_overdub", vec![]),
    ] {
        let e = failure(run(id, &args, &mut m));
        assert_eq!(
            e.code,
            ErrorCode::InvalidParams,
            "{id} {args:?}: {}",
            e.message
        );
        assert_eq!(
            m.layout().transport,
            marks,
            "{id} {args:?} changed the marks"
        );
    }
    // A text field holding the keyboard does not stand in their way.
    m.begin_text_editing("a");
    run("locator.set", &ints(&[("index", 5), ("tick", 0)]), &mut m).unwrap();
    assert_eq!(m.layout().transport.locator(5), Some(0));
    m.end_text_editing("a");
}
