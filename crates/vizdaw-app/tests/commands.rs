mod support;

use std::sync::Arc;

use core_control::registry::{self, ArgValue};
use core_control::{ControlError, ErrorCode};
use support::demo_fake;
use vizdaw_app::DocumentModel;
use vizdaw_app::commands::{DOCUMENT_COMMANDS, enabled, perform_from_menu, run};
use vizdaw_ffi::VizError;
use vizdaw_ffi::edit::{EditCommand, LaneEdit};
use vizdaw_ffi::snapshot::DocSnapshot;
use vizdaw_ffi::tracks::TrackKindRow;

fn model(f: &Arc<support::FakeSession>) -> DocumentModel {
    DocumentModel::new(f.clone()).unwrap()
}

fn int(name: &str, v: i64) -> (String, ArgValue) {
    (name.to_string(), ArgValue::Int(v))
}

fn text(name: &str, v: &str) -> (String, ArgValue) {
    (name.to_string(), ArgValue::Text(v.to_string()))
}

fn code(r: Result<vizdaw_app::commands::Ran, ControlError>) -> ErrorCode {
    r.expect_err("expected an error").code
}

fn labelled(f: &support::FakeSession, undo: Option<&str>, redo: Option<&str>) {
    let mut s: DocSnapshot = f.snap();
    s.undo_label = undo.map(String::from);
    s.redo_label = redo.map(String::from);
    f.bump(s);
}

#[test]
fn each_new_item_makes_its_kind_below_the_selection() {
    for (id, kind) in [
        ("track.new_audio", TrackKindRow::Audio),
        ("track.new_instrument", TrackKindRow::Instrument),
        ("track.new_midi", TrackKindRow::Midi),
    ] {
        let f = Arc::new(demo_fake());
        let mut m = model(&f);
        m.select_track(30, false);
        let ran = run(id, &[], &mut m).unwrap();
        assert_eq!(last_call(&f), format!("new_track(3,{kind:?},Some(30))"));
        let ids: Vec<u64> = m.lanes().iter().map(|l| l.id).collect();
        assert_eq!(ids.len(), 3);
        assert_eq!(m.lanes()[1].kind, kind);
        assert_eq!(m.selected_lanes(), vec![m.lanes()[1].id]);
        assert_eq!(ran.status.as_deref(), m.status());
    }
}

#[test]
fn explicit_seq_and_after_are_used() {
    let f = Arc::new(demo_fake());
    let mut m = model(&f);
    run("track.new_audio", &[int("after", 31)], &mut m).unwrap();
    assert_eq!(last_call(&f), "new_track(3,Audio,Some(31))");
    // Another sequence: sent there, the shown selection untouched.
    run("track.new_audio", &[int("seq", 1)], &mut m).unwrap();
    assert_eq!(last_call(&f), "new_track(1,Audio,None)");
}

#[test]
fn track_items_need_a_sequence() {
    let f = Arc::new(demo_fake());
    let mut m = model(&f);
    m.select(None);
    assert!(!enabled("track.new_audio", &m));
    let e = run("track.new_audio", &[], &mut m).unwrap_err();
    assert_eq!(e.code, ErrorCode::Unavailable);
    assert_eq!(e.message, "Select a sequence first.");
    // A sequence but no track: the lane commands say so.
    m.select(Some(3));
    assert!(enabled("track.new_audio", &m));
    assert!(!enabled("track.delete", &m));
    let e = run("track.delete", &[], &mut m).unwrap_err();
    assert_eq!(e.code, ErrorCode::Unavailable);
    assert_eq!(e.message, "Select a track in the arrangement first.");
    m.select_track(30, false);
    assert!(enabled("track.delete", &m));
    assert!(enabled("track.rename", &m));
    assert!(enabled("track.duplicate", &m));
    assert!(!enabled("nope", &m));
}

#[test]
fn a_midi_track_without_destination_says_so() {
    let f = Arc::new(demo_fake());
    let mut m = model(&f);
    let ran = run("track.new_midi", &[], &mut m).unwrap();
    let want = "No external MIDI destination yet: choose one in the track's destination menu.";
    assert_eq!(m.status(), Some(want));
    assert_eq!(ran.status.as_deref(), Some(want));
}

#[test]
fn duplicate_selects_the_copy() {
    let f = Arc::new(demo_fake());
    let mut m = model(&f);
    m.select_track(31, false);
    run("track.duplicate", &[], &mut m).unwrap();
    assert_eq!(last_call(&f), "duplicate_track(3,31)");
    assert_eq!(m.selected_lanes(), vec![m.lanes()[2].id]);
    assert_ne!(m.lanes()[2].id, 31);
}

#[test]
fn delete_the_only_track_leaves_no_selection() {
    let f = Arc::new(demo_fake());
    let mut m = model(&f);
    m.select(Some(1));
    m.select_track(10, false);
    run("track.delete", &[], &mut m).unwrap();
    assert_eq!(
        f.edits(),
        [EditCommand::Lane {
            edit: LaneEdit::Remove { seq: 1, lane: 10 }
        }]
    );
    assert!(m.lanes().is_empty());
    assert!(m.selected_lanes().is_empty());
    assert!(!enabled("track.delete", &m));
}

#[test]
fn rename_sends_the_name_and_blank_is_the_cores_refusal() {
    let f = Arc::new(demo_fake());
    let mut m = model(&f);
    m.select_track(31, false);
    run("track.rename", &[text("name", "Keys")], &mut m).unwrap();
    assert_eq!(m.lanes()[1].name, "Keys");
    f.set_edit_error(Some(VizError::Model {
        message: "A track needs a name.".into(),
    }));
    let e = run("track.rename", &[text("name", "  ")], &mut m).unwrap_err();
    assert_eq!(e.code, ErrorCode::Failed);
    assert_eq!(e.message, "A track needs a name.");
}

#[test]
fn track_commands_refuse_hostile_input() {
    let f = Arc::new(demo_fake());
    let mut m = model(&f);
    m.select_track(30, false);
    let before = f.calls().len();
    type Args = Vec<(String, ArgValue)>;
    let cases: Vec<(&str, Args, ErrorCode)> = vec![
        (
            "track.new_audio",
            vec![int("seq", -1)],
            ErrorCode::InvalidParams,
        ),
        (
            "track.new_audio",
            vec![int("after", -5)],
            ErrorCode::InvalidParams,
        ),
        (
            "track.new_audio",
            vec![text("seq", "1")],
            ErrorCode::InvalidParams,
        ),
        (
            "track.new_audio",
            vec![("after".into(), ArgValue::Flag(true))],
            ErrorCode::InvalidParams,
        ),
        (
            "track.new_audio",
            vec![int("seq", i64::MIN)],
            ErrorCode::InvalidParams,
        ),
        (
            "track.new_audio",
            vec![int("bogus", 1)],
            ErrorCode::InvalidParams,
        ),
        (
            "track.new_audio",
            vec![int("seq", 1), int("seq", 2)],
            ErrorCode::InvalidParams,
        ),
        ("track.new_audio", vec![int("seq", 99)], ErrorCode::Failed),
        ("track.new_audio", vec![int("after", 99)], ErrorCode::Failed),
        (
            "track.duplicate",
            vec![int("lane", -1)],
            ErrorCode::InvalidParams,
        ),
        ("track.duplicate", vec![int("lane", 99)], ErrorCode::Failed),
        ("track.delete", vec![int("lane", 99)], ErrorCode::Failed),
        (
            "track.rename",
            vec![int("name", 5)],
            ErrorCode::InvalidParams,
        ),
        (
            "track.rename",
            vec![int("lane", 99), text("name", "x")],
            ErrorCode::Failed,
        ),
        ("track.nonsense", vec![], ErrorCode::UnknownId),
    ];
    for (id, args, want) in cases {
        assert_eq!(code(run(id, &args, &mut m)), want, "{id} {args:?}");
    }
    let e = run("track.new_audio", &[int("after", 99)], &mut m).unwrap_err();
    assert_eq!(e.message, "There is no track 99 in this sequence.");
    assert_eq!(f.calls().len(), before, "no session call was made");
    assert!(f.edits().is_empty());
}

#[test]
fn rename_without_a_name_asks_for_one() {
    let f = Arc::new(demo_fake());
    let mut m = model(&f);
    m.select_track(30, false);
    let e = run("track.rename", &[], &mut m).unwrap_err();
    assert_eq!(e.code, ErrorCode::DialogRequired);
    assert_eq!(e.dialog.as_deref(), Some("Rename Track"));
    assert!(f.edits().is_empty());
}

#[test]
fn undo_and_redo_report_the_label_and_run() {
    let f = Arc::new(demo_fake());
    let mut m = model(&f);
    labelled(&f, Some("New Track"), None);
    m.undo(); // takes the labelled snapshot
    assert!(enabled("edit.undo", &m));
    assert!(!enabled("edit.redo", &m));
    labelled(&f, None, Some("New Track"));
    let ran = run("edit.undo", &[], &mut m).unwrap();
    assert_eq!(ran.undo, None);
    assert!(enabled("edit.redo", &m));
    assert_eq!(f.calls().last().unwrap(), "undo");
}

#[test]
fn undo_with_nothing_to_undo_is_unavailable() {
    let f = Arc::new(demo_fake());
    let mut m = model(&f);
    let e = run("edit.undo", &[], &mut m).unwrap_err();
    assert_eq!(
        (e.code, e.message.as_str()),
        (ErrorCode::Unavailable, "Nothing to undo.")
    );
    let e = run("edit.redo", &[], &mut m).unwrap_err();
    assert_eq!(
        (e.code, e.message.as_str()),
        (ErrorCode::Unavailable, "Nothing to redo.")
    );
    assert_eq!(f.count("undo") + f.count("redo"), 0);
}

fn undoable(f: &Arc<support::FakeSession>) -> DocumentModel {
    let mut m = model(f);
    let mut s = f.snap();
    s.undo_label = Some("New Track".into());
    s.redo_label = Some("Rename".into());
    m.apply(s);
    m
}

/// The last call that was not a selection write.
fn last_call(f: &support::FakeSession) -> String {
    f.calls()
        .into_iter()
        .rfind(|c| c != "set_selection")
        .unwrap()
}

#[test]
fn undo_and_redo_on_a_busy_core_are_busy_errors() {
    let f = Arc::new(demo_fake());
    let mut m = undoable(&f);
    f.set_step_error(Some(VizError::Busy {
        message: "A plug-in is busy.".into(),
    }));
    for id in ["edit.undo", "edit.redo"] {
        let e = run(id, &[], &mut m).unwrap_err();
        assert_eq!(e.code, ErrorCode::Busy, "{id}");
        assert_eq!(e.message, "A plug-in is busy.");
    }
}

#[test]
fn the_menu_path_swallows_busy_undo() {
    let f = Arc::new(demo_fake());
    let mut m = undoable(&f);
    f.set_step_error(Some(VizError::Busy {
        message: "busy".into(),
    }));
    assert!(perform_from_menu("edit.undo", &mut m).is_ok());
    assert!(perform_from_menu("edit.redo", &mut m).is_ok());
    assert!(m.alert.is_none());
    f.set_step_error(None);
    perform_from_menu("edit.undo", &mut m).unwrap();
    assert_eq!(f.calls().last().unwrap(), "undo");
}

#[test]
fn the_menu_path_uses_the_selection() {
    let f = Arc::new(demo_fake());
    let mut m = model(&f);
    m.select_track(31, false);
    perform_from_menu("track.delete", &mut m).unwrap();
    assert_eq!(m.lanes().len(), 1);
    // Nothing selected now: the refusal shows in the status line.
    let e = perform_from_menu("track.delete", &mut m).unwrap_err();
    assert_eq!(e.code, ErrorCode::Unavailable);
    assert_eq!(m.status(), Some("Select a track in the arrangement first."));
}

#[test]
fn rename_from_the_menu_asks_for_the_name() {
    let f = Arc::new(demo_fake());
    let mut m = model(&f);
    m.select_track(30, false);
    let e = perform_from_menu("track.rename", &mut m).unwrap_err();
    assert_eq!(e.code, ErrorCode::DialogRequired);
    assert_eq!(e.dialog.as_deref(), Some("Rename Track"));
}

#[test]
fn every_document_command_is_in_the_registry() {
    assert_eq!(
        DOCUMENT_COMMANDS.len(),
        27 + core_control::track_flags::IDS.len(),
        "plus the two of Bounce in Place, edit.split_at_playhead, edit.join, edit.mute_regions, edit.loop_regions, edit.rename_region, the two track steps, the five clipboard commands and the three Thin Automation ones"
    );
    for id in DOCUMENT_COMMANDS {
        let spec = registry::find(id).unwrap_or_else(|| panic!("{id} is not registered"));
        assert!(spec.document, "{id}");
    }
}

#[test]
fn a_refused_menu_command_shows_in_the_status_line() {
    let f = Arc::new(demo_fake());
    let mut m = model(&f);
    m.select_track(30, false);
    f.set_edit_error(Some(VizError::Model {
        message: "The core refused.".into(),
    }));
    let e = perform_from_menu("track.delete", &mut m).unwrap_err();
    assert_eq!(e.code, ErrorCode::Failed);
    assert_eq!(m.status(), Some("The core refused."));
}

#[test]
fn a_failed_menu_undo_raises_the_alert() {
    let f = Arc::new(demo_fake());
    let mut m = undoable(&f);
    f.set_step_error(Some(VizError::Model {
        message: "Cannot undo.".into(),
    }));
    perform_from_menu("edit.undo", &mut m).unwrap();
    let alert = m.alert.as_ref().expect("an alert");
    assert_eq!(alert.title, "Undo Failed");
    assert_eq!(alert.message, "Cannot undo.");
}

#[test]
fn a_failed_channel_undo_is_prefixed() {
    let f = Arc::new(demo_fake());
    let mut m = undoable(&f);
    f.set_step_error(Some(VizError::Model {
        message: "Cannot undo.".into(),
    }));
    let e = run("edit.undo", &[], &mut m).unwrap_err();
    assert_eq!(e.code, ErrorCode::Failed);
    assert_eq!(e.message, "Undo Failed: Cannot undo.");
}

#[test]
fn menu_rename_without_a_track_is_unavailable_first() {
    let f = Arc::new(demo_fake());
    let mut m = model(&f);
    let e = perform_from_menu("track.rename", &mut m).unwrap_err();
    assert_eq!(e.code, ErrorCode::Unavailable);
    assert_eq!(m.status(), Some("Select a track in the arrangement first."));
}

/// A song of a real session with three tracks, the first two selected.
fn three_tracks() -> (Arc<vizdaw_ffi::Session>, DocumentModel, Vec<u64>) {
    let s = vizdaw_ffi::Session::new_empty().unwrap();
    let mut m = DocumentModel::new(s.clone()).unwrap();
    while m.lanes().len() < 3 {
        run("track.new_midi", &[], &mut m).unwrap();
    }
    let ids: Vec<u64> = m.lanes().iter().map(|l| l.id).collect();
    m.select_track(ids[0], false);
    m.select_track(ids[1], true);
    (s, m, ids)
}

/// Whether each track is hidden, and whether it is locked.
fn hidden_locked(m: &DocumentModel) -> (Vec<bool>, Vec<bool>) {
    let of = |f: fn(&vizdaw_ffi::LaneRow) -> bool| m.lanes().iter().map(f).collect();
    (of(|l| l.hidden), of(|l| l.locked))
}

/// Hide and Lock Tracks, Task 7: Lock Track locks a mixed selection whole,
/// then unlocks it; each is one undo step.
#[test]
fn track_lock_locks_a_mixed_selection_then_unlocks_it() {
    let (_s, mut m, ids) = three_tracks();
    let locks = |m: &DocumentModel| hidden_locked(m).1;
    let title = |m: &DocumentModel| vizdaw_app::track_flags::lock_title(m);
    let undo = |m: &DocumentModel| m.snapshot().undo_label.clone();
    m.select_track(ids[0], false);
    perform_from_menu("track.lock", &mut m).unwrap();
    assert_eq!(locks(&m), [true, false, false]);
    assert_eq!(title(&m), "Unlock Track");
    m.select_track(ids[1], true);
    assert_eq!(title(&m), "Lock Track", "one of the two is unlocked");
    run("track.lock", &[], &mut m).unwrap();
    assert_eq!(locks(&m), [true, true, false]);
    assert_eq!(undo(&m).as_deref(), Some("Lock Track"));
    assert_eq!(title(&m), "Unlock Track");
    run("track.lock", &[], &mut m).unwrap();
    assert_eq!(locks(&m), [false; 3]);
    assert_eq!(undo(&m).as_deref(), Some("Unlock Track"));
    run("edit.undo", &[], &mut m).unwrap();
    assert_eq!(locks(&m), [true, true, false], "one step");
    run("edit.undo", &[], &mut m).unwrap();
    assert_eq!(locks(&m), [true, false, false], "one step");
}

/// Hide Track hides the selection and Show All Hidden Tracks shows every
/// hidden track of the shown sequence, one undo step each.
#[test]
fn hide_and_show_all_are_one_step_each() {
    let (_s, mut m, ids) = three_tracks();
    let hides = |m: &DocumentModel| hidden_locked(m).0;
    assert!(!enabled("track.show_all_hidden", &m), "none is hidden");
    let e = run("track.show_all_hidden", &[], &mut m).unwrap_err();
    assert_eq!(e.code, ErrorCode::Unavailable);
    assert_eq!(e.message, "No track is hidden.");
    let ran = run("track.hide", &[], &mut m).unwrap();
    assert_eq!(hides(&m), [true, true, false]);
    assert_eq!(ran.undo.as_deref(), Some("Hide Track"));
    m.select_track(ids[2], false);
    perform_from_menu("track.hide", &mut m).unwrap();
    assert_eq!(hides(&m), [true; 3]);
    // Hiding deselected them.
    let e = run("track.hide", &[], &mut m).unwrap_err();
    assert_eq!(e.message, "Select a track in the arrangement first.");
    // Selected again, nothing of the selection is left to hide.
    m.select_track(ids[2], false);
    assert!(!enabled("track.hide", &m));
    let e = perform_from_menu("track.hide", &mut m).unwrap_err();
    assert_eq!(e.code, ErrorCode::Unavailable);
    assert_eq!(m.status(), Some("The selected tracks are already hidden."));
    assert!(enabled("track.show_all_hidden", &m));
    let ran = perform_from_menu("track.show_all_hidden", &mut m).unwrap();
    assert_eq!(hides(&m), [false; 3]);
    assert_eq!(ran.undo.as_deref(), Some("Show All Hidden Tracks"));
    run("edit.undo", &[], &mut m).unwrap();
    assert_eq!(hides(&m), [true; 3], "one step");
    run("edit.undo", &[], &mut m).unwrap();
    assert_eq!(hides(&m), [true, true, false], "one step");
}

#[test]
fn hide_and_lock_need_something_to_act_on() {
    let f = Arc::new(demo_fake());
    let mut m = model(&f);
    let all = core_control::track_flags::IDS;
    m.select(Some(3));
    for id in all {
        assert!(!enabled(id, &m), "{id}: nothing is selected or hidden");
    }
    for id in ["track.hide", "track.lock"] {
        let e = run(id, &[], &mut m).unwrap_err();
        assert_eq!(e.code, ErrorCode::Unavailable);
        assert_eq!(e.message, "Select a track in the arrangement first.");
    }
    m.select_track(30, false);
    assert!(enabled("track.hide", &m) && enabled("track.lock", &m));
    // They take no parameters.
    let e = run("track.hide", &[int("lane", 30)], &mut m).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidParams);
    m.select(None);
    for id in all {
        assert!(!enabled(id, &m), "{id}: no sequence");
        let e = run(id, &[], &mut m).unwrap_err();
        assert_eq!(e.message, "Select a sequence first.", "{id}");
    }
    assert!(f.edits().is_empty() && f.edit_alls().is_empty());
}

/// The session refuses a track that is being recorded; its sentence shows.
/// Another track can be hidden or locked while one records.
#[test]
fn a_recorded_tracks_refusal_shows() {
    use vizdaw_app::DocSession;
    let said = "Bass is being recorded. Stop first.";
    let f = Arc::new(demo_fake());
    let mut m = model(&f);
    let mut lanes = f.lanes_of(3);
    lanes[0].arm = true;
    lanes[0].input = Some(vizdaw_ffi::LaneInputRow::Midi {
        port: None,
        channel: None,
    });
    f.set_lanes(3, lanes);
    f.record(
        3,
        vizdaw_ffi::RecordSpecRow {
            replace: true,
            punch: None,
            looped: false,
            count_in_bars: 0,
            pre_roll_bars: 0,
            passes_as_takes: true,
        },
    )
    .unwrap();
    m.select_track(30, false);
    let edits = f.edits().len();
    f.set_edit_error(Some(VizError::Busy {
        message: said.into(),
    }));
    for id in ["track.hide", "track.lock"] {
        m.set_status(None);
        let e = perform_from_menu(id, &mut m).unwrap_err();
        assert_eq!((e.code, e.message.as_str()), (ErrorCode::Busy, said));
        assert_eq!(m.status(), Some(said), "{id}");
    }
    f.set_edit_error(None);
    m.select_track(31, false);
    perform_from_menu("track.lock", &mut m).unwrap();
    assert_eq!(
        f.edits()[edits..].last(),
        Some(&EditCommand::Lane {
            edit: LaneEdit::SetLocked {
                seq: 3,
                lanes: vec![31],
                locked: true
            }
        })
    );
}
