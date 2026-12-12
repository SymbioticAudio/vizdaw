//! Swift `ListEditorModelTests` (without MIDI input, references and torn
//! windows), `ListEditorViewTests`' Return/Space rule and Insert Event.

mod support;

use std::sync::Arc;

use core_control::ErrorCode;
use support::{FakeSession, four_four, roll_fake};
use vizdaw_app::editor::{DetailEditorKind, EditorTarget};
use vizdaw_app::list::{
    INSERT_METER_TAKEN, ListColumn, ListColumns, ListFilter, ListKind, ListText, ValueResolution,
};
use vizdaw_app::{DocumentModel, Prefs, commands};
use vizdaw_ffi::VizError;
use vizdaw_ffi::edit::{EditCommand, EventEdit, LaneRef, SequenceEdit};
use vizdaw_ffi::events::{EventRow, MarkerRow, MeterEntryRow};

const Q: i64 = 15_360;

fn lane_target() -> EditorTarget {
    EditorTarget::Lane { seq: 3, lane: 31 }
}

fn list_model(target: EditorTarget) -> (Arc<FakeSession>, DocumentModel) {
    let f = Arc::new(roll_fake());
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.open_detail(target, Some(DetailEditorKind::List));
    (f, m)
}

fn ids(m: &DocumentModel) -> Vec<String> {
    m.list_rows().iter().map(|r| r.id().to_owned()).collect()
}

fn s(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|i| (*i).to_owned()).collect()
}

fn refusal(message: &str) -> VizError {
    VizError::Model {
        message: message.into(),
    }
}

/// The rows the last edit inserted.
fn inserted(f: &FakeSession) -> Vec<EventRow> {
    match f.edits().last() {
        Some(EditCommand::Event {
            edit: EventEdit::Insert { events, .. },
        }) => events.clone(),
        other => panic!("no insert: {other:?}"),
    }
}

#[test]
fn rows_follow_the_target() {
    let (_f, mut m) = list_model(lane_target());
    assert_eq!(ids(&m), ["e1", "e2"]);
    use ListColumn::*;
    assert_eq!(
        m.list_columns(),
        [Position, Duration, Kind, Dest, Data1, Data2, Shape, Mute]
    );
    m.open_detail(
        EditorTarget::Sequence { seq: 3 },
        Some(DetailEditorKind::List),
    );
    assert_eq!(
        ids(&m),
        ["t0", "m0", "e1", "e3", "e2"],
        "map rows, then lanes in order"
    );
    assert!(m.list_columns().contains(&Lane));
    m.open_detail(
        EditorTarget::Block {
            seq: 3,
            lane: 31,
            start: 0,
            end: Q,
        },
        Some(DetailEditorKind::List),
    );
    assert_eq!(ids(&m), ["e1"]);
    assert_eq!(
        m.list_context().dest_names.get(&5).map(String::as_str),
        Some("Piano")
    );
}

#[test]
fn rows_are_built_once_per_version_target_filter_and_columns() {
    let (_f, mut m) = list_model(lane_target());
    let a = m.list_rows();
    let b = m.list_rows();
    let _ = m.list_columns();
    let _ = m.list_context();
    assert!(Arc::ptr_eq(&a, &b), "the same rows, not a copy");
    assert_eq!(m.list().builds(), 1);
    m.list_toggle_kind(ListKind::Cc);
    let _ = m.list_rows();
    assert_eq!(m.list().builds(), 2, "the filter changed");
    m.set_list_prefs(vizdaw_app::list::ListPrefs {
        columns: ListColumns {
            end: true,
            ..ListColumns::default()
        },
        ..Default::default()
    });
    let _ = m.list_rows();
    assert_eq!(m.list().builds(), 3, "the columns changed");
    assert!(m.list_commit("3", "e1", ListColumn::Position));
    let _ = m.list_rows();
    let _ = m.list_rows();
    assert_eq!(m.list().builds(), 4, "a new snapshot");
}

#[test]
fn the_cursor_follows_a_moved_event() {
    let (f, mut m) = list_model(lane_target());
    assert!(m.list_commit("3", "e1", ListColumn::Position));
    assert_eq!(
        f.edits().last(),
        Some(&EditCommand::Event {
            edit: EventEdit::Move {
                events: vec![1],
                delta: 2 * 61_440,
                to_lane: None
            }
        })
    );
    assert_eq!(m.list().cursor(), Some("e1"));
    let sel = m.selection().clone();
    assert!(
        sel.events == [1] && sel.lanes == [LaneRef { seq: 3, lane: 31 }],
        "the document selection follows"
    );
    assert_eq!(sel.time_range, None, "a list selection clears the range");
}

#[test]
fn a_refused_commit_leaves_the_document_and_says_why() {
    let (f, mut m) = list_model(lane_target());
    assert!(!m.list_commit("abc", "e1", ListColumn::Position));
    assert!(f.edits().is_empty());
    assert!(m.status().is_some_and(|s| s.contains("not a position")));
    assert!(
        m.list_commit("1.1.0", "e1", ListColumn::Position),
        "the same position changes nothing"
    );
    assert!(f.edits().is_empty());
}

#[test]
fn committing_a_row_that_vanished_does_nothing() {
    let (f, mut m) = list_model(lane_target());
    assert!(!m.list_commit("3", "e99", ListColumn::Position));
    assert!(f.edits().is_empty() && m.status().is_none());
}

#[test]
fn insert_repeats_the_last_kind() {
    let (f, mut m) = list_model(lane_target());
    assert_eq!(m.list().last_insert_kind(), ListKind::Note);
    m.list_insert(Some(ListKind::Cc));
    let Some(EditCommand::Event {
        edit:
            EventEdit::Insert {
                seq: 3,
                lane: 31,
                events,
            },
    }) = f.edits().last().cloned()
    else {
        panic!("no insert");
    };
    assert!(events[0].kind == vizdaw_ffi::events::EventKindRow::Cc && events[0].tick == 0);
    assert_eq!(m.list().last_insert_kind(), ListKind::Cc);
    m.list_insert(None);
    assert_eq!(f.edits().len(), 2);
    assert_eq!(
        inserted(&f)[0].kind,
        vizdaw_ffi::events::EventKindRow::Cc,
        "insert repeats the last inserted kind"
    );
    m.list_insert(Some(ListKind::Reference));
    assert_eq!(f.edits().len(), 2);
    assert_eq!(
        m.status(),
        Some("References and regions are made in the arrangement.")
    );
    m.list_set_cursor(Some("e2".into()));
    m.list_insert(Some(ListKind::Note));
    assert_eq!(inserted(&f)[0].tick, Q, "at the cursor row");
}

/// Owner, 2026-12-03: tempo, meter and marker rows are offered at all
/// times (Swift offered them only on a whole sequence).
#[test]
fn insert_offers_tempo_meter_and_marker_on_a_track() {
    let (_f, m) = list_model(lane_target());
    assert_eq!(m.list_insert_kinds(), ListKind::INSERTABLE);
}

/// The sequence edit the last edit was.
fn seq_edit(f: &FakeSession) -> SequenceEdit {
    match f.edits().last() {
        Some(EditCommand::Sequence { edit }) => edit.clone(),
        other => panic!("no sequence edit: {other:?}"),
    }
}

#[test]
fn a_tempo_inserted_in_a_track_list_goes_into_the_sequence() {
    let (f, mut m) = list_model(lane_target());
    m.list_toggle_kind(ListKind::Cc);
    let filter = m.list_filter();
    m.list_set_cursor(Some("e2".into()));
    m.list_insert(Some(ListKind::Tempo));
    assert_eq!(f.edits().len(), 1);
    let SequenceEdit::SetTempo { seq: 3, tempo } = seq_edit(&f) else {
        panic!("not SetTempo on 3: {:?}", f.edits());
    };
    assert_eq!(
        tempo.iter().map(|p| (p.tick, p.bpm)).collect::<Vec<_>>(),
        [(0, 120.), (Q, 120.)],
        "a point at the cursor row's tick"
    );
    assert_eq!(m.list_target(), Some(EditorTarget::Sequence { seq: 3 }));
    let at = m.list_cursor_row().expect("a cursor row");
    assert_eq!((at.kind(), at.tick()), (ListKind::Tempo, Q), "the new row");
    assert_eq!(m.list_filter(), filter, "the filter stays");
}

#[test]
fn a_meter_inserted_in_a_track_list_goes_to_the_next_barline() {
    const BAR: i64 = 4 * Q;
    let (f, mut m) = list_model(lane_target());
    m.list_set_cursor(Some("e2".into()));
    m.list_insert(Some(ListKind::Meter));
    assert_eq!(f.edits().len(), 1);
    let SequenceEdit::SetMeter { seq: 3, meter } = seq_edit(&f) else {
        panic!("not SetMeter on 3: {:?}", f.edits());
    };
    assert_eq!(
        meter.iter().map(|e| e.tick).collect::<Vec<_>>(),
        [0, BAR],
        "beat 2 of bar 1: at bar 2"
    );
    assert_eq!(m.list_target(), Some(EditorTarget::Sequence { seq: 3 }));
    let at = m.list_cursor_row().expect("a cursor row");
    assert_eq!((at.kind(), at.tick()), (ListKind::Meter, BAR));
    m.list_set_cursor(Some("e2".into()));
    m.list_insert(Some(ListKind::Meter));
    assert_eq!(f.edits().len(), 1, "the barline has one");
    assert_eq!(m.status(), Some(INSERT_METER_TAKEN));
}

#[test]
fn a_marker_inserted_in_a_track_list_goes_into_the_sequence() {
    let (f, mut m) = list_model(lane_target());
    m.list_set_cursor(Some("e2".into()));
    m.list_insert(Some(ListKind::Marker));
    assert_eq!(f.edits().len(), 1);
    assert_eq!(
        seq_edit(&f),
        SequenceEdit::SetMarkers {
            seq: 3,
            markers: vec![MarkerRow {
                tick: Q,
                name: "Marker 1".into()
            }]
        }
    );
    assert_eq!(m.list_target(), Some(EditorTarget::Sequence { seq: 3 }));
    let at = m.list_cursor_row().expect("a cursor row");
    assert_eq!((at.kind(), at.tick()), (ListKind::Marker, Q));
}

#[test]
fn a_refused_map_insert_keeps_the_track_list() {
    let (f, mut m) = list_model(lane_target());
    m.list_set_cursor(Some("e2".into()));
    f.set_edit_error(Some(refusal("lane is locked")));
    m.list_insert(Some(ListKind::Tempo));
    assert!(f.edits().is_empty());
    assert_eq!(m.status(), Some("lane is locked"));
    assert_eq!(m.list_target(), Some(lane_target()));
    assert_eq!(m.list().cursor(), Some("e2"));
    // A meter change already at the next barline: refused before any edit.
    let f = Arc::new(roll_fake());
    let mut info = four_four(3);
    info.meter.push(MeterEntryRow {
        tick: 4 * Q,
        ..info.meter[0]
    });
    f.set_info(3, info);
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.open_detail(lane_target(), Some(DetailEditorKind::List));
    m.list_set_cursor(Some("e2".into()));
    m.list_insert(Some(ListKind::Meter));
    assert!(f.edits().is_empty());
    assert_eq!(m.status(), Some(INSERT_METER_TAKEN));
    assert_eq!(m.list_target(), Some(lane_target()));
}

#[test]
fn filters_apply_to_all_lists_or_become_the_default() {
    let (_f, mut m) = list_model(lane_target());
    let mut prefs = Prefs::in_memory();
    m.list_toggle_kind(ListKind::Note);
    assert!(m.list_rows().is_empty());
    prefs.set_list_default_filter(&m.list_filter()).unwrap();
    assert_eq!(
        prefs.list().default_filter.hidden_kinds,
        [ListKind::Note].into()
    );
    m.set_list_prefs(prefs.list());
    m.close_detail();
    m.open_detail(lane_target(), Some(DetailEditorKind::List));
    assert!(
        m.list_rows().is_empty(),
        "a new list starts from the default"
    );
    m.list_set_filter(ListFilter::default());
    assert_eq!(m.list_rows().len(), 2);
    m.list_toggle_dest(5);
    assert_eq!(m.list_filter().shown_dests, Some([6].into()));
    assert!(!m.list_shows_dest(5));
    assert!(m.list_rows().is_empty(), "Chords plays on destination 5");
    m.open_detail(
        EditorTarget::Lane { seq: 3, lane: 32 },
        Some(DetailEditorKind::List),
    );
    assert_eq!(
        m.list_filter().shown_dests,
        Some([6].into()),
        "the filter stays with the list"
    );
    prefs.set_list_default_filter(&m.list_filter()).unwrap();
    assert_eq!(
        prefs.list().default_filter.shown_dests,
        None,
        "destinations are not saved as a default"
    );
    m.list_toggle_dest(5);
    assert_eq!(
        m.list_filter().shown_dests,
        None,
        "every destination: no filter"
    );
}

#[test]
fn deleting_the_first_tempo_says_it_stays() {
    let (f, mut m) = list_model(EditorTarget::Sequence { seq: 3 });
    m.list_delete(&s(&["t0"]));
    assert!(f.edits().is_empty() && f.edit_alls().is_empty());
    assert_eq!(m.status(), Some("The first tempo change stays."));
    m.list_delete(&s(&["m0"]));
    assert_eq!(m.status(), Some("The first meter change stays."));
}

#[test]
fn deleting_mixed_rows_is_one_undo_step_all_or_nothing() {
    let f = Arc::new(roll_fake());
    let mut info = four_four(3);
    info.markers = vec![
        MarkerRow {
            tick: 0,
            name: "A".into(),
        },
        MarkerRow {
            tick: Q,
            name: "B".into(),
        },
    ];
    f.set_info(3, info);
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.open_detail(
        EditorTarget::Sequence { seq: 3 },
        Some(DetailEditorKind::List),
    );
    m.list_set_cursor(Some("e1".into()));
    f.set_call_error("edit_all", Some(refusal("refused")));
    m.list_delete(&s(&["e1", "k0"]));
    assert!(
        f.edits().is_empty() && f.edit_alls().is_empty(),
        "nothing sent one by one"
    );
    assert_eq!(m.status(), Some("refused"));
    assert_eq!(
        m.list().cursor(),
        Some("e1"),
        "a refused delete keeps the cursor"
    );
    f.set_call_error("edit_all", None);
    m.list_delete(&s(&["e1", "k0"]));
    let alls = f.edit_alls();
    assert_eq!(alls.len(), 1);
    assert_eq!(alls[0].0, "Delete");
    assert_eq!(
        alls[0].1,
        [
            EditCommand::Event {
                edit: EventEdit::Delete { events: vec![1] }
            },
            EditCommand::Sequence {
                edit: SequenceEdit::SetMarkers {
                    seq: 3,
                    markers: vec![MarkerRow {
                        tick: Q,
                        name: "B".into()
                    }]
                }
            },
        ]
    );
    assert_eq!(m.list().cursor(), None);
    // One kind of row is a plain edit, named after itself.
    m.list_delete(&s(&["e2"]));
    assert_eq!(f.edit_alls().len(), 1);
    assert_eq!(
        f.edits().last(),
        Some(&EditCommand::Event {
            edit: EventEdit::Delete { events: vec![2] }
        })
    );
}

#[test]
fn insert_uses_the_transport_only_on_its_own_sequence() {
    let (f, mut m) = list_model(lane_target());
    f.set_transport(|t| {
        t.seq = Some(4);
        t.tick = 30_720;
    });
    m.poll_transport().unwrap();
    m.list_insert(Some(ListKind::Cc));
    assert_eq!(
        inserted(&f)[0].tick,
        0,
        "the transport is on another sequence"
    );
    f.set_transport(|t| t.seq = Some(3));
    m.poll_transport().unwrap();
    m.list_insert(Some(ListKind::Cc));
    assert_eq!(inserted(&f)[0].tick, 30_720);
}

#[test]
fn insert_ignores_a_playing_transport() {
    let (f, mut m) = list_model(lane_target());
    f.set_transport(|t| {
        t.playing = true;
        t.seq = Some(3);
        t.tick = 30_720;
    });
    m.poll_transport().unwrap();
    m.list_insert(Some(ListKind::Cc));
    assert_eq!(inserted(&f)[0].tick, 0);
}

#[test]
fn a_core_error_from_an_edit_reaches_the_status_line() {
    let (f, mut m) = list_model(lane_target());
    f.set_edit_error(Some(refusal("lane is locked")));
    assert!(!m.list_commit("3", "e1", ListColumn::Position));
    assert_eq!(m.status(), Some("lane is locked"));
}

#[test]
fn columns_and_smpte_come_from_the_preferences() {
    let (_f, mut m) = list_model(lane_target());
    let mut prefs = Prefs::in_memory();
    prefs
        .set_list_columns(ListColumns {
            smpte: true,
            fps: 25,
            ..ListColumns::default()
        })
        .unwrap();
    m.set_list_prefs(prefs.list());
    assert!(m.list_columns().contains(&ListColumn::Smpte));
    let row = m.list_row("e2").unwrap();
    assert_eq!(
        ListText::cell(&row, ListColumn::Smpte, &m.list_context()),
        "00:00:00:12",
        "a quarter at 120 BPM is half a second"
    );
    assert_eq!(prefs.list().columns.fps, 25);
}

#[test]
fn list_prefs_are_stored_under_the_list_key() {
    let dir = tempfile::tempdir().unwrap();
    let path = Prefs::file_in(dir.path());
    let mut p = Prefs::at(&path);
    assert_eq!(p.list(), Default::default());
    p.set_list_columns(ListColumns {
        release: true,
        fps: 24,
        ..ListColumns::default()
    })
    .unwrap();
    p.set_list_default_filter(&ListFilter::new([ListKind::Cc], Some([5].into())))
        .unwrap();
    let back = Prefs::at(&path);
    assert_eq!(
        back.raw("list"),
        Some(&serde_json::json!({
            "defaultFilter": {"hiddenKinds": ["cc"]},
            "columns": {"end": false, "duration": true, "release": true, "smpte": false, "fps": 24, "values": "midi1"}
        }))
    );
    assert_eq!(back.list().columns.fps, 24);
    // A damaged value is the defaults.
    std::fs::write(&path, r#"{"list": 7}"#).unwrap();
    assert_eq!(Prefs::at(&path).list(), Default::default());
}

#[test]
fn insert_event_needs_a_list_with_the_keyboard() {
    let f = Arc::new(roll_fake());
    let mut m = DocumentModel::new(f.clone()).unwrap();
    const NEEDS: &str = "Insert Event needs a list editor that has the keyboard.";
    let e = commands::run("editors.insert_event", &[], &mut m).unwrap_err();
    assert_eq!(
        (e.code, e.message.as_str()),
        (ErrorCode::Unavailable, NEEDS)
    );
    assert!(!commands::enabled("editors.insert_event", &m));
    m.open_detail(lane_target(), Some(DetailEditorKind::PianoRoll));
    assert!(!commands::enabled("editors.insert_event", &m), "not a list");
    m.open_detail(lane_target(), Some(DetailEditorKind::List));
    assert!(commands::enabled("editors.insert_event", &m));
    m.begin_text_editing("list.cell");
    assert!(!commands::enabled("editors.insert_event", &m));
    let e = commands::perform_from_menu("editors.insert_event", &mut m).unwrap_err();
    assert_eq!(e.message, NEEDS);
    assert_eq!(m.status(), Some(NEEDS));
    assert!(f.edits().is_empty());
    m.end_text_editing("list.cell");
    commands::run("editors.insert_event", &[], &mut m).unwrap();
    assert_eq!(inserted(&f)[0].kind, vizdaw_ffi::events::EventKindRow::Note);
}

#[test]
fn a_focused_list_keeps_space_but_not_return() {
    let (_f, mut m) = list_model(lane_target());
    assert!(m.return_key_enabled());
    m.set_list_focused(true);
    assert!(m.list_focused());
    assert!(!m.return_key_enabled(), "Return no longer returns to start");
    assert!(m.transport_keys_enabled(), "Space still plays");
    assert!(commands::enabled("transport.play_stop", &m));
    assert!(!commands::enabled("transport.return_to_start", &m));
    m.set_list_focused(false);
    assert!(commands::enabled("transport.return_to_start", &m));
}

#[test]
fn hostile_commits_leave_at_most_one_edit() {
    let (f, mut m) = list_model(lane_target());
    for text in [
        "5..",
        "99999999999",
        "H9",
        "",
        "-",
        "1.1.99999",
        "\u{d7}",
        "::",
    ] {
        for col in ListColumn::ALL {
            let before = f.edits().len();
            m.list_commit(text, "e1", col);
            assert!(f.edits().len() <= before + 1, "{text:?} in {col:?}");
            m.list_set_cursor(None);
        }
    }
    assert!(f.edit_alls().is_empty(), "a commit is never a batch");
    let refused = [
        (
            "H9",
            ListColumn::Data1,
            "\"H9\" is not a pitch: type a name such as C4 or a number 0 to 127.",
        ),
        (
            "99999999999",
            ListColumn::Position,
            "\"99999999999\" is not a position: type a bar, bar.beat or bar.beat.unit.",
        ),
        (
            "1.1.99999",
            ListColumn::Position,
            "\"1.1.99999\" is not a position: type a bar, bar.beat or bar.beat.unit.",
        ),
    ];
    for (text, col, status) in refused {
        m.set_status(None);
        let before = f.edits().len();
        assert!(!m.list_commit(text, "e1", col), "{text}");
        assert_eq!(f.edits().len(), before, "{text}: nothing sent");
        assert_eq!(m.status(), Some(status));
    }
    // "5.." names the bar only: e2 at 1.2.0 goes to 5.2.0.
    let before = f.edits().len();
    assert!(m.list_commit("5..", "e2", ListColumn::Position));
    assert_eq!(f.edits().len(), before + 1);
    assert_eq!(
        f.edits().last(),
        Some(&EditCommand::Event {
            edit: EventEdit::Move {
                events: vec![2],
                delta: 4 * 61_440,
                to_lane: None
            }
        })
    );
}

#[test]
fn selecting_and_deleting_many_rows_of_a_long_list_is_quick() {
    let f = Arc::new(roll_fake());
    let events: Vec<EventRow> = (0..100_000)
        .map(|i| support::note_row(i + 1, i as i64 * 240, 60))
        .collect();
    f.set_events(3, 31, events);
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.open_detail(lane_target(), Some(DetailEditorKind::List));
    assert_eq!(m.list_rows().len(), 100_000);
    let chosen: Vec<String> = (0..10_000).map(|i| format!("e{}", i * 10 + 1)).collect();
    let start = std::time::Instant::now();
    m.list_select(&chosen);
    assert_eq!(m.selection().events.len(), 10_000);
    m.list_delete(&chosen);
    let elapsed = start.elapsed();
    let Some(EditCommand::Event {
        edit: EventEdit::Delete { events },
    }) = f.edits().last().cloned()
    else {
        panic!("no delete");
    };
    assert_eq!(events.len(), 10_000);
    assert!(
        elapsed < std::time::Duration::from_secs(1),
        "debug build bound: {elapsed:?}"
    );
}

/// The table looks rows up by ID every frame: a map, not a scan.
#[test]
fn rows_are_found_by_id_without_a_scan() {
    let f = Arc::new(roll_fake());
    let events: Vec<EventRow> = (0..100_000)
        .map(|i| support::note_row(i + 1, i as i64 * 240, 60))
        .collect();
    f.set_events(3, 31, events);
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.open_detail(lane_target(), Some(DetailEditorKind::List));
    assert_eq!(m.list_index("e1"), Some(0));
    assert_eq!(m.list_index("e100000"), Some(99_999));
    assert_eq!(m.list_index("e0"), None);
    assert_eq!(m.list_row("e50000").map(|r| r.tick()), Some(49_999 * 240));
    let start = std::time::Instant::now();
    for i in 0..20_000u64 {
        assert!(m.list_index(&format!("e{}", 100_000 - i)).is_some());
    }
    let elapsed = start.elapsed();
    assert!(
        elapsed < std::time::Duration::from_millis(500),
        "debug build bound: {elapsed:?}"
    );
}

/// Swift `T/ListEditorModelTests.swift:100-107` ("a new list starts from
/// the default"; Apply to All and Save as Default are not in this app).
#[test]
fn a_window_list_and_the_pane_list_keep_their_own_filter() {
    use vizdaw_app::editor::DetailSlot::{Pane, Window};
    let (_f, mut m) = list_model(lane_target());
    m.list_set_cursor(Some("e1".into()));
    m.list_toggle_kind_in(Pane, ListKind::Note);
    assert!(m.list_rows().is_empty());
    let w = m.tear_off(DetailEditorKind::List).unwrap();
    assert_eq!(
        m.list_rows_in(Window(w)).len(),
        2,
        "a new list starts from the default"
    );
    assert_eq!(m.list_filter_in(Window(w)), m.list_prefs().default_filter);
    m.list_set_cursor_in(Window(w), Some("e2".into()));
    assert_eq!(m.list_in(Window(w)).unwrap().cursor(), Some("e2"));
    assert_eq!(m.list().cursor(), Some("e1"), "the pane's cursor stays");
    // The window's filter is its own detail's.
    m.list_toggle_kind_in(Window(w), ListKind::Note);
    assert!(m.list_rows_in(Window(w)).is_empty());
    m.list_toggle_kind_in(Pane, ListKind::Note);
    assert_eq!(m.list_rows().len(), 2);
    assert!(
        m.list_rows_in(Window(w)).is_empty(),
        "the window keeps its own"
    );
    // A window on another track lists that track, with the pane closed.
    m.list_show_everything_in(Window(w));
    m.close_detail();
    m.set_window_target(w, EditorTarget::Lane { seq: 3, lane: 32 });
    assert_eq!(ids_in(&m, Window(w)), ["e3"]);
    assert_eq!(m.list_in(Window(w)).unwrap().cursor(), None, "a new target");
}

fn ids_in(m: &DocumentModel, slot: vizdaw_app::editor::DetailSlot) -> Vec<String> {
    m.list_rows_in(slot)
        .iter()
        .map(|r| r.id().to_owned())
        .collect()
}

/// Swift `T/ListEditorModelTests.swift:311-330`'s rule: Insert Event acts
/// on the list last focused, else the pane's (10d Ruling 8).
#[test]
fn insert_event_goes_to_the_list_last_focused() {
    use vizdaw_app::editor::DetailSlot::{Pane, Window};
    let (f, mut m) = list_model(lane_target());
    let w = m.tear_off(DetailEditorKind::List).unwrap();
    m.set_window_target(w, EditorTarget::Lane { seq: 3, lane: 32 });
    m.list_set_cursor(Some("e1".into()));
    assert_eq!(
        m.list_command_slot(),
        Some(Pane),
        "the pane's while none was focused"
    );
    m.set_list_focused_in(Window(w), true);
    m.set_list_focused_in(Window(w), false);
    assert_eq!(m.list_command_slot(), Some(Window(w)));
    commands::run("editors.insert_event", &[], &mut m).unwrap();
    let lane_of = |f: &FakeSession| match f.edits().last() {
        Some(EditCommand::Event {
            edit: EventEdit::Insert { seq, lane, .. },
        }) => (*seq, *lane),
        other => panic!("no insert: {other:?}"),
    };
    assert_eq!(lane_of(&f), (3, 32));
    assert_eq!(m.list().cursor(), Some("e1"), "the pane's cursor stays");
    m.set_list_focused_in(Pane, true);
    commands::run("editors.insert_event", &[], &mut m).unwrap();
    assert_eq!(lane_of(&f), (3, 31));
    // The window gone, the pane's again; no list at all, unavailable.
    m.set_list_focused_in(Window(w), true);
    m.close_window(w);
    assert_eq!(m.list_command_slot(), Some(Pane));
    m.open_detail(lane_target(), Some(DetailEditorKind::PianoRoll));
    assert_eq!(m.list_command_slot(), None);
    assert!(commands::run("editors.insert_event", &[], &mut m).is_err());
}

/// Swift `ListEditorModelTests.openingAReferenceOpensItsSequence`.
#[test]
fn opening_a_reference_opens_its_sequence() {
    let f = Arc::new(roll_fake());
    let mut r = EventRow::blank(7, 0, vizdaw_ffi::events::EventKindRow::Reference);
    r.ref_seq = Some(2);
    f.set_events(3, 31, vec![r, support::note_row(1, 0, 60)]);
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.open_detail(lane_target(), Some(DetailEditorKind::List));
    m.select(Some(3));
    m.list_set_cursor(Some("e7".into()));
    assert!(m.list_open_reference_in(vizdaw_app::editor::DetailSlot::Pane, "e7"));
    assert_eq!(
        m.list_target_in(vizdaw_app::editor::DetailSlot::Pane),
        Some(EditorTarget::Sequence { seq: 2 })
    );
    assert_eq!(m.selected_seq(), Some(2));
    assert_eq!(m.navigation(), [3]);
    assert_eq!(m.list().cursor(), None, "no cursor");
    assert!(
        !m.list_open_reference_in(vizdaw_app::editor::DetailSlot::Pane, "e1"),
        "not a reference"
    );
    assert!(
        !m.list_open_reference_in(vizdaw_app::editor::DetailSlot::Pane, "e99"),
        "no such row"
    );
    let f = Arc::new(roll_fake());
    let mut gone = EventRow::blank(8, 0, vizdaw_ffi::events::EventKindRow::Reference);
    gone.ref_seq = Some(99);
    f.set_events(3, 31, vec![gone]);
    let mut m = DocumentModel::new(f).unwrap();
    m.open_detail(lane_target(), Some(DetailEditorKind::List));
    m.select(Some(3));
    assert_eq!(ids(&m), ["e8"]);
    let before = m.navigation().to_vec();
    assert!(
        !m.list_open_reference_in(vizdaw_app::editor::DetailSlot::Pane, "e8"),
        "a sequence that is gone"
    );
    assert_eq!(m.navigation(), before, "the trail is untouched");
}

#[test]
fn value_resolution_is_a_list_preference() {
    let dir = tempfile::tempdir().unwrap();
    let path = Prefs::file_in(dir.path());
    let mut p = Prefs::at(&path);
    p.set_list_columns(ListColumns {
        values: ValueResolution::Full,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(
        Prefs::at(&path).list().columns.values,
        ValueResolution::Full
    );
    std::fs::write(&path, r#"{"list": {"columns": {"fps": 25}}}"#).unwrap();
    let old = Prefs::at(&path).list();
    assert_eq!(old.columns.values, ValueResolution::Midi1);
    assert_eq!(old.columns.fps, 25);

    let (_f, mut m) = list_model(lane_target());
    let _ = m.list_rows();
    assert_eq!(m.list_context().values, ValueResolution::Midi1);
    let before = m.list().builds();
    let mut prefs = Prefs::in_memory();
    prefs
        .set_list_columns(ListColumns {
            values: ValueResolution::Full,
            ..Default::default()
        })
        .unwrap();
    m.set_list_prefs(prefs.list());
    let _ = m.list_rows();
    assert_eq!(m.list().builds(), before + 1);
    assert_eq!(m.list_context().values, ValueResolution::Full);
}

/// Note 1 at 0, two beats, with Registered 74 at half a beat and a bend
/// at a beat; note 2 at a beat with Registered 74 at half a beat.
fn per_note_model() -> (Arc<FakeSession>, DocumentModel) {
    use vizdaw_ffi::events::{PerNoteKindRow, PerNotePoint};
    let f = Arc::new(roll_fake());
    let reg = PerNoteKindRow::Registered { index: 74 };
    let one = EventRow {
        duration: 2 * Q,
        per_note: vec![
            PerNotePoint {
                kind: reg,
                offset: Q / 2,
                value: 11,
            },
            PerNotePoint {
                kind: PerNoteKindRow::PitchBend,
                offset: Q,
                value: 0x8000_0000,
            },
        ],
        ..support::note_row(1, 0, 60)
    };
    let two = EventRow {
        per_note: vec![PerNotePoint {
            kind: reg,
            offset: Q / 2,
            value: 22,
        }],
        ..support::note_row(2, Q, 64)
    };
    f.set_events(3, 31, vec![one, two]);
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.open_detail(lane_target(), Some(DetailEditorKind::List));
    (f, m)
}

#[test]
fn per_note_edits_follow_and_select_the_note() {
    let (f, mut m) = per_note_model();
    assert_eq!(ids(&m), ["e1", "p1.0", "p1.1", "e2", "p2.0"]);
    let kind_at = |m: &DocumentModel| {
        let cursor = m.list().cursor().unwrap().to_owned();
        m.list_row(&cursor).unwrap().per_note().map(|(_, p)| p.kind)
    };
    let reg = Some(vizdaw_ffi::events::PerNoteKindRow::Registered { index: 74 });
    let a3 = Some(vizdaw_ffi::events::PerNoteKindRow::Assignable { index: 3 });
    // Registered 74 moves to beat 2, where note 1's bend is (the bend's
    // row comes first there): the cursor finds it by note, kind and tick.
    assert!(m.list_commit("1.2", "p1.0", ListColumn::Position));
    assert!(matches!(
        f.edits().last(),
        Some(EditCommand::Event {
            edit: EventEdit::Replace { event: 1, .. }
        })
    ));
    assert_eq!(ids(&m), ["e1", "p1.1", "p1.0", "e2", "p2.0"]);
    assert_eq!(m.list_row("p1.0").unwrap().tick(), Q);
    assert_eq!(
        m.list().cursor(),
        Some("p1.0"),
        "the moved point, not the bend"
    );
    assert_eq!(kind_at(&m), reg);
    assert_eq!(m.selection().events, [1], "its note is selected");
    // A controller change at the bend's tick: the cursor follows the
    // edited point, not the bend.
    assert!(m.list_commit("a 3", "p1.0", ListColumn::Data1));
    assert_eq!(m.list().cursor(), Some("p1.0"));
    assert_eq!(kind_at(&m), a3);
    // Moved past the bend, the point re-sorts to index 1: the cursor
    // finds its new ID.
    assert!(m.list_commit("1.3", "p1.0", ListColumn::Position));
    assert_eq!(ids(&m), ["e1", "p1.0", "p1.1", "e2", "p2.0"]);
    assert_eq!(m.list().cursor(), Some("p1.1"), "the re-sorted point");
    assert_eq!(kind_at(&m), a3);
    assert_eq!(m.list_row("p1.1").unwrap().tick(), 2 * Q - 1, "clamped");
    // Note 2's point moves to beat 2, where note 1's bend is: the cursor
    // stays with note 2.
    assert!(m.list_commit("1.2", "p2.0", ListColumn::Position));
    assert_eq!(m.list().cursor(), Some("p2.0"));
    assert_eq!(m.list_row("p2.0").unwrap().tick(), Q);
    assert_eq!(m.selection().events, [2]);

    // Deleting points of two notes is one "Delete" step of two Replaces.
    m.list_delete(&s(&["p1.0", "p2.0"]));
    let alls = f.edit_alls();
    assert_eq!(alls.len(), 1);
    assert_eq!(alls[0].0, "Delete");
    let replaced: Vec<u64> = alls[0]
        .1
        .iter()
        .map(|c| match c {
            EditCommand::Event {
                edit: EventEdit::Replace { event, .. },
            } => *event,
            other => panic!("not a replace: {other:?}"),
        })
        .collect();
    assert_eq!(replaced, [1, 2]);
}

#[test]
fn selecting_per_note_rows_selects_their_notes() {
    let (_f, mut m) = per_note_model();
    m.list_select(&s(&["p1.0"]));
    assert_eq!(m.selection().events, [1]);
    assert_eq!(m.selection().lanes, [LaneRef { seq: 3, lane: 31 }]);
    m.list_select(&s(&["e1", "p1.0", "p1.1", "p2.0"]));
    assert_eq!(m.selection().events, [1, 2], "each note once");
}

#[test]
fn typing_r_74_on_a_bend_makes_it_registered_in_one_step() {
    use vizdaw_ffi::events::PerNoteKindRow;
    let (f, mut m) = per_note_model();
    // p1.1 is note 1's bend at a beat.
    assert!(ListText::editable(
        &m.list_row("p1.1").unwrap(),
        ListColumn::Data1
    ));
    assert!(m.list_commit("r 74", "p1.1", ListColumn::Data1));
    assert_eq!(f.edits().len(), 1, "one undo step");
    assert!(f.edit_alls().is_empty());
    let Some(EditCommand::Event {
        edit: EventEdit::Replace { event: 1, row },
    }) = f.edits().last().cloned()
    else {
        panic!("not a replace of note 1");
    };
    let at_beat: Vec<_> = row.per_note.iter().filter(|p| p.offset == Q).collect();
    assert_eq!(at_beat.len(), 1);
    assert_eq!(at_beat[0].kind, PerNoteKindRow::Registered { index: 74 });
    assert_eq!(at_beat[0].value, 0x8000_0000, "the value is kept");
    let cursor = m.list().cursor().unwrap().to_owned();
    let (_, p) = m
        .list_row(&cursor)
        .unwrap()
        .per_note()
        .map(|(n, p)| (n.id, *p))
        .unwrap();
    assert_eq!(p.kind, PerNoteKindRow::Registered { index: 74 });
}

#[test]
fn deleting_points_of_one_note_is_one_delete_step() {
    let (f, mut m) = per_note_model();
    m.list_delete(&s(&["p1.0"]));
    assert!(f.edits().is_empty(), "not a plain edit");
    let alls = f.edit_alls();
    assert_eq!(alls.len(), 1);
    assert_eq!(alls[0].0, "Delete");
    assert!(matches!(
        alls[0].1.as_slice(),
        [EditCommand::Event {
            edit: EventEdit::Replace { event: 1, .. }
        }]
    ));
    // A single event row stays a plain edit, as before.
    m.list_delete(&s(&["e2"]));
    assert_eq!(f.edit_alls().len(), 1);
    assert_eq!(
        f.edits().last(),
        Some(&EditCommand::Event {
            edit: EventEdit::Delete { events: vec![2] }
        })
    );
}

/// On the real core: deleting one note's per-note point is one undo step
/// named "Delete", and the note keeps its other point.
#[test]
fn a_one_note_point_delete_is_named_delete_on_the_real_core() {
    use vizdaw_app::DocSession;
    use vizdaw_ffi::edit::LaneEdit;
    use vizdaw_ffi::events::{EventKindRow, PerNoteKindRow, PerNotePoint};
    let session = vizdaw_ffi::Session::new_empty().unwrap();
    let mut m = DocumentModel::new(session.clone() as Arc<dyn DocSession>).unwrap();
    let seq = m.snapshot().sequences[0].id;
    assert!(m.edit(EditCommand::Lane {
        edit: LaneEdit::Add {
            seq,
            name: "Keys".into(),
            index: None,
        },
    }));
    let lane = m.lane_rows(seq)[0].id;
    let bend = PerNotePoint {
        kind: PerNoteKindRow::PitchBend,
        offset: 0,
        value: 0x8000_0000,
    };
    let reg = PerNotePoint {
        kind: PerNoteKindRow::Registered { index: 74 },
        offset: Q / 2,
        value: 0x1234_5678,
    };
    let note = EventRow {
        pitch: 60,
        velocity: 0x8000,
        duration: Q,
        per_note: vec![bend, reg],
        ..EventRow::blank(0, 0, EventKindRow::Note)
    };
    assert!(m.edit(EditCommand::Event {
        edit: EventEdit::Insert {
            seq,
            lane,
            events: vec![note],
        },
    }));
    m.open_detail(
        EditorTarget::Lane { seq, lane },
        Some(DetailEditorKind::List),
    );
    let rows = m.list_rows();
    let reg_row = rows
        .iter()
        .find(|r| r.per_note().is_some_and(|(_, p)| *p == reg))
        .expect("the Registered 74 row")
        .id()
        .to_owned();
    assert_eq!(rows.len(), 3, "the note and its two points");
    let step = m.snapshot().step;
    m.list_delete(&[reg_row]);
    assert!(m.alert.is_none(), "{:?}", m.alert);
    assert_eq!(m.snapshot().undo_label.as_deref(), Some("Delete"));
    assert_eq!(m.snapshot().step, step + 1, "one undo step");
    let rows = m.list_rows();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].per_note().map(|(_, p)| *p), Some(bend));
}

#[test]
fn per_note_insert_uses_the_cursor_note() {
    use vizdaw_app::list::INSERT_NO_NOTE;
    use vizdaw_ffi::events::PerNoteKindRow;
    let (f, mut m) = per_note_model();
    let target = m.list_target();
    m.list_set_cursor(Some("e1".into()));
    m.list_insert(Some(ListKind::PerNote));
    assert!(m.status().is_none(), "{:?}", m.status());
    assert_eq!(f.edits().len(), 1);
    let Some(EditCommand::Event {
        edit: EventEdit::Replace { event: 1, row },
    }) = f.edits().last().cloned()
    else {
        panic!("not one replace of note 1");
    };
    assert_eq!(row.per_note.len(), 3);
    assert_eq!(row.per_note[0].kind, PerNoteKindRow::PitchBend);
    assert_eq!(
        (row.per_note[0].offset, row.per_note[0].value),
        (0, 0x8000_0000)
    );
    assert_eq!(ids(&m), ["e1", "p1.0", "p1.1", "p1.2", "e2", "p2.0"]);
    assert_eq!(m.list().cursor(), Some("p1.0"));
    assert_eq!(m.list().last_insert_kind(), ListKind::PerNote);
    assert_eq!(m.list_target(), target, "the target stays");
    assert!(m.list_row("p1.0").unwrap().per_note().is_some());

    // From a per-note row of note 2.
    m.list_set_cursor(Some("p2.0".into()));
    m.list_insert(None);
    assert_eq!(f.edits().len(), 2);
    assert!(matches!(
        f.edits().last(),
        Some(EditCommand::Event {
            edit: EventEdit::Replace { event: 2, .. }
        })
    ));
    assert_eq!(m.list().cursor(), Some("p2.0"));

    // Now taken: refused, nothing sent.
    m.list_insert(None);
    assert_eq!(f.edits().len(), 2);
    assert_eq!(m.status(), Some(vizdaw_app::list::INSERT_BEND_TAKEN));

    // From a CC row, and from nowhere.
    let (f, mut m) = list_model(lane_target());
    m.list_insert(Some(ListKind::Cc));
    assert_eq!(f.edits().len(), 1);
    m.list_insert(Some(ListKind::PerNote));
    assert_eq!(f.edits().len(), 1);
    assert_eq!(m.status(), Some(INSERT_NO_NOTE));
    m.list_set_cursor(None);
    m.list_insert(Some(ListKind::PerNote));
    assert_eq!(f.edits().len(), 1);
    assert_eq!(m.status(), Some(INSERT_NO_NOTE));
}

/// On the real core: Insert Per-Note is one undo step, the core's "Edit
/// Event" (the spec names no other).
#[test]
fn a_per_note_insert_is_one_edit_event_step_on_the_real_core() {
    use vizdaw_app::DocSession;
    use vizdaw_ffi::edit::LaneEdit;
    use vizdaw_ffi::events::EventKindRow;
    let session = vizdaw_ffi::Session::new_empty().unwrap();
    let mut m = DocumentModel::new(session.clone() as Arc<dyn DocSession>).unwrap();
    let seq = m.snapshot().sequences[0].id;
    assert!(m.edit(EditCommand::Lane {
        edit: LaneEdit::Add {
            seq,
            name: "Keys".into(),
            index: None,
        },
    }));
    let lane = m.lane_rows(seq)[0].id;
    let note = EventRow {
        pitch: 60,
        velocity: 0x8000,
        duration: Q,
        ..EventRow::blank(0, 0, EventKindRow::Note)
    };
    assert!(m.edit(EditCommand::Event {
        edit: EventEdit::Insert {
            seq,
            lane,
            events: vec![note],
        },
    }));
    m.open_detail(
        EditorTarget::Lane { seq, lane },
        Some(DetailEditorKind::List),
    );
    let first = m.list_rows()[0].id().to_owned();
    m.list_set_cursor(Some(first));
    let step = m.snapshot().step;
    m.list_insert(Some(ListKind::PerNote));
    assert!(m.alert.is_none(), "{:?}", m.alert);
    assert_eq!(m.snapshot().undo_label.as_deref(), Some("Edit Event"));
    assert_eq!(m.snapshot().step, step + 1, "one undo step");
    assert_eq!(m.list_rows().len(), 2);
}
