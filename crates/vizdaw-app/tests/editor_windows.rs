//! Torn-off editor windows in the layout (slice 10e Task 1; Swift
//! `T/LayoutTests.swift:25-85`, `T/TornFocusTests.swift:42-52`,
//! `T/DrumGridModelTests.swift:73-80`, `T/EditorModelTests.swift:178-181`):
//! tear-off, close, kind, target, frame, prune and tolerant decoding.

mod support;

use std::sync::Arc;

use core_control::ErrorCode;
use serde_json::json;
use support::{FakeSession, drum_fake, editor_fake};
use vizdaw_app::editor::{
    DetailEditorKind, DetailSlot, DetailState, EditorLayout, EditorTarget, ListFilter, MAX_WINDOWS,
    NOTHING_TO_TEAR_OFF, TornId, TornWindow, window_title,
};
use vizdaw_app::{DocumentModel, commands};
use vizdaw_ffi::drum::DrumEdit;
use vizdaw_ffi::edit::EditCommand;

use DetailEditorKind::{DrumGrid, List, PianoRoll, StepEditor, StripChart};

fn model(f: &Arc<FakeSession>) -> DocumentModel {
    DocumentModel::new(f.clone()).unwrap()
}

fn lane(seq: u64, lane: u64) -> EditorTarget {
    EditorTarget::Lane { seq, lane }
}

fn ids(m: &DocumentModel) -> Vec<TornId> {
    m.editor_windows().iter().map(|w| w.id).collect()
}

fn mark(lane: u64) -> EditCommand {
    EditCommand::Drum {
        edit: DrumEdit::MarkLane {
            seq: 3,
            lane,
            drum: true,
        },
    }
}

#[test]
fn tearing_off_adds_a_window_and_closing_removes_it() {
    let f = Arc::new(editor_fake());
    let mut m = model(&f);
    let w = m.tear_off(PianoRoll).unwrap();
    let w2 = m.tear_off(List).unwrap();
    assert_ne!(w, w2);
    let kinds: Vec<_> = m.editor_windows().iter().map(|w| w.detail.kind).collect();
    assert_eq!(kinds, [PianoRoll, List]);
    m.set_window_frame(w, [10., 20., 700., 400.]);
    m.set_window_kind(w, StripChart);
    let first = m.editor_window(w).unwrap();
    assert_eq!(first.frame, Some([10., 20., 700., 400.]));
    assert_eq!(first.detail.kind, StripChart);
    m.close_window(w);
    assert_eq!(ids(&m), [w2]);
    assert_eq!(m.layout().last_kind, StripChart);
}

#[test]
fn a_torn_off_copy_keeps_the_shown_tracks() {
    let f = Arc::new(editor_fake());
    let mut m = model(&f);
    m.open_detail(EditorTarget::Sequence { seq: 3 }, Some(PianoRoll));
    m.update_layout(|l| l.detail.as_mut().unwrap().set_lanes(Some(vec![30, 32])));
    let w = m.tear_off(PianoRoll).unwrap();
    assert_eq!(
        m.editor_window(w).unwrap().detail.lanes(),
        Some(vec![30, 32]),
        "a torn-off copy too"
    );
    m.update_layout(|l| l.detail.as_mut().unwrap().list_filter = Some(ListFilter::default()));
    let w2 = m.tear_off(List).unwrap();
    assert_eq!(
        m.editor_window(w2).unwrap().detail.list_filter,
        None,
        "the list filter is not copied"
    );
}

#[test]
fn tearing_off_from_a_window_copies_its_target() {
    let f = Arc::new(editor_fake());
    let mut m = model(&f);
    m.open_detail(lane(3, 31), None);
    let w = m.tear_off(PianoRoll).unwrap();
    m.close_detail();
    let w2 = m.tear_off_from(w, List).unwrap();
    assert_eq!(
        m.editor_window(w2).unwrap().detail,
        DetailState::new(List, lane(3, 31))
    );
    assert_eq!(ids(&m), [w, w2]);
    assert_eq!(m.tear_off_from(TornId(99), List), None);
}

#[test]
fn nothing_to_show_tears_off_nothing() {
    let f = Arc::new(FakeSession::new(vec![]));
    let mut m = model(&f);
    assert_eq!(m.tear_off(PianoRoll), None);
    assert!(m.editor_windows().is_empty());
}

#[test]
fn targets_of_deleted_sequences_are_dropped() {
    let f = Arc::new(editor_fake());
    let mut m = model(&f);
    m.open_detail(lane(2, 20), None);
    m.tear_off(List).unwrap();
    let mut next = f.snap();
    next.version += 1;
    next.sequences.retain(|s| s.id != 2);
    f.set_idle(Some(next));
    assert!(m.idle());
    assert!(m.editor_windows().is_empty());
    assert_eq!(m.layout().detail, None);
}

#[test]
fn targets_of_deleted_lanes_are_dropped() {
    let f = Arc::new(editor_fake());
    let mut m = model(&f);
    m.open_detail(
        EditorTarget::Block {
            seq: 3,
            lane: 31,
            start: 0,
            end: 61_440,
        },
        None,
    );
    let gone = m.tear_off(List).unwrap();
    m.close_detail();
    m.open_detail(lane(3, 30), None);
    let kept = m.tear_off(PianoRoll).unwrap();
    assert_eq!(m.editor_window(kept).unwrap().detail.target, lane(3, 30));
    m.select_track(31, false);
    commands::run("track.delete", &[], &mut m).unwrap();
    assert_eq!(ids(&m), [kept]);
    assert!(m.editor_window(gone).is_none());
    assert_eq!(
        m.layout().detail.as_ref().map(|d| d.target),
        Some(lane(3, 30)),
        "other tracks stay"
    );
    m.select_track(30, false);
    commands::run("track.delete", &[], &mut m).unwrap();
    assert!(m.editor_windows().is_empty());
    assert_eq!(m.layout().detail, None);
}

#[test]
fn a_drum_grid_window_prepares_its_track_too() {
    let f = Arc::new(drum_fake());
    let mut m = model(&f);
    m.open_detail(lane(3, 30), Some(List));
    assert!(f.edits().is_empty());
    m.tear_off(DrumGrid).unwrap();
    assert_eq!(f.edits(), [mark(30)]);

    // The kind switch marks a plain track the same way.
    let f = Arc::new(drum_fake());
    let mut m = model(&f);
    m.open_detail(lane(3, 30), Some(List));
    let w = m.tear_off(List).unwrap();
    m.close_detail();
    assert!(f.edits().is_empty());
    m.set_window_kind(w, DrumGrid);
    assert_eq!(f.edits(), [mark(30)]);

    // So does a new target.
    let f = Arc::new(drum_fake());
    let mut m = model(&f);
    m.open_detail(lane(3, 40), Some(DrumGrid));
    let w = m.tear_off(DrumGrid).unwrap();
    assert!(f.edits().is_empty(), "Drums has a layout");
    m.set_window_target(w, lane(3, 30));
    assert_eq!(f.edits(), [mark(30)]);
    assert_eq!(m.editor_window(w).unwrap().detail.target, lane(3, 30));
}

#[test]
fn the_layout_round_trips_its_windows() {
    let l = EditorLayout {
        windows: vec![TornWindow {
            id: TornId(1),
            detail: DetailState::new(PianoRoll, lane(3, 30)),
            frame: Some([1., 2., 3., 4.]),
        }],
        ..EditorLayout::default()
    };
    assert_eq!(EditorLayout::decode(Some(&l.encoded())), l);
    let empty: serde_json::Value =
        serde_json::from_str(&EditorLayout::default().encoded()).unwrap();
    assert_eq!(empty["windows"], json!([]), "always written");
}

#[test]
fn windows_decode_tolerantly() {
    let decode = |v: serde_json::Value| EditorLayout::decode(Some(&v.to_string())).windows;
    assert!(decode(json!({"windows": 5})).is_empty());
    let ok = json!({"kind": "pianoRoll", "target": {"lane": {"seq": 3, "lane": 30}}});
    let windows = decode(json!({"windows": [
        {"id": 1},
        {"id": "0F3C2E1A-8B86-D011-B42D-00C04FC964FF", "detail": ok},
        {"id": 2, "detail": {"kind": "bogus", "target": {"lane": {"seq": 3, "lane": 30}}}},
        {"id": 3, "detail": ok},
        {"id": 3, "detail": {"kind": "list", "target": {"lane": {"seq": 3, "lane": 30}}}},
        {"id": 4, "detail": ok, "frame": [1, 2, 3]},
        {"id": 5, "detail": ok, "frame": [0, 0, -5, 9]},
        {"id": 6, "detail": ok, "frame": [0, 0, 1e308, 9]},
    ]}));
    let kept: Vec<_> = windows.iter().map(|w| w.id.0).collect();
    assert_eq!(kept, [2, 3, 4, 5, 6]);
    assert_eq!(windows[0].detail.kind, PianoRoll, "an unknown editor");
    assert!(windows.iter().all(|w| w.frame.is_none()));
    assert_eq!(
        windows[1].detail.kind, PianoRoll,
        "the first of a duplicate"
    );

    let many: Vec<_> = (1..=10_000)
        .map(|id| json!({"id": id, "detail": ok}))
        .collect();
    let windows = decode(json!({ "windows": many }));
    assert_eq!(windows.len(), MAX_WINDOWS);
    assert_eq!(windows[0].id, TornId(1), "the first ones");
}

#[test]
fn a_frame_that_did_not_change_writes_nothing() {
    let f = Arc::new(editor_fake());
    let mut m = model(&f);
    let w = m.tear_off(PianoRoll).unwrap();
    m.set_window_frame(w, [10., 20., 700., 400.]);
    let layout = m.layout().clone();
    let writes = f.count("set_ui_layout");
    m.set_window_frame(w, [10., 20., 700., 400.]);
    assert_eq!(*m.layout(), layout);
    assert_eq!(f.count("set_ui_layout"), writes);
    m.set_window_frame(w, [f64::NAN, 20., 700., 400.]);
    m.set_window_frame(w, [10., 20., 0., 400.]);
    assert_eq!(*m.layout(), layout, "an unusable frame writes nothing");
    assert_eq!(f.count("set_ui_layout"), writes);
}

#[test]
fn stale_window_ids_do_nothing() {
    let f = Arc::new(drum_fake());
    let mut m = model(&f);
    m.open_detail(lane(3, 30), Some(List));
    let w = m.tear_off(List).unwrap();
    m.close_window(w);
    let layout = m.layout().clone();
    f.clear_calls();
    m.set_window_kind(w, DrumGrid);
    m.set_window_target(w, lane(3, 41));
    m.set_window_frame(w, [1., 2., 3., 4.]);
    m.close_window(w);
    assert_eq!(m.tear_off_from(w, List), None);
    assert_eq!(*m.layout(), layout);
    assert!(f.calls().is_empty(), "{:?}", f.calls());
    assert!(m.detail_in(DetailSlot::Window(w)).is_none());
    assert_eq!(
        m.detail_in(DetailSlot::Pane).map(|d| d.target),
        Some(lane(3, 30))
    );
}

#[test]
fn window_title_reads_kind_and_project() {
    assert_eq!(
        window_title(PianoRoll, "Untitled"),
        "Piano Roll \u{2014} Untitled"
    );
}

#[test]
fn slot_states_list_the_pane_and_every_window() {
    let f = Arc::new(editor_fake());
    let mut m = model(&f);
    assert!(m.slot_states().is_empty());
    m.open_detail(lane(3, 31), Some(List));
    let w = m.tear_off(PianoRoll).unwrap();
    let s = m.slot_states();
    assert_eq!(s.get(&DetailSlot::Pane), Some(&(List, lane(3, 31))));
    assert_eq!(
        s.get(&DetailSlot::Window(w)),
        Some(&(PianoRoll, lane(3, 31)))
    );
    assert_eq!(s.len(), 2);
    assert_eq!(w.to_string(), "1");
}

#[test]
fn a_closed_windows_id_is_never_issued_again() {
    let f = Arc::new(editor_fake());
    let mut m = model(&f);
    m.open_detail(lane(3, 31), Some(List));
    let w1 = m.tear_off(PianoRoll).unwrap();
    let w2 = m.tear_off(List).unwrap();
    m.close_window(w2);
    let w3 = m.tear_off(StripChart).unwrap();
    assert_ne!(w3, w2, "the closed window's id is not reused");
    assert_ne!(w3, w1);
    // A late close or bounds event from the closed window does nothing.
    let layout = m.layout().clone();
    m.set_window_frame(w2, [5., 6., 700., 400.]);
    m.close_window(w2);
    assert_eq!(*m.layout(), layout);
    assert_eq!(ids(&m), [w1, w3]);
    assert_eq!(m.editor_window(w3).unwrap().frame, None);

    // Nor is a pruned one's (sequence 2 goes).
    m.open_detail(lane(2, 20), None);
    let w4 = m.tear_off(List).unwrap();
    let mut next = f.snap();
    next.version += 1;
    next.sequences.retain(|s| s.id != 2);
    f.set_idle(Some(next));
    assert!(m.idle());
    assert!(m.editor_window(w4).is_none());
    m.open_detail(lane(3, 31), None);
    let w5 = m.tear_off(List).unwrap();
    assert_ne!(w5, w4, "the pruned window's id is not reused");
}

/// Swift `T/KeyboardTests.swift:59-71`: a window's held note ends with
/// its window, and the pane's goes on sounding.
#[test]
fn a_closing_window_silences_its_roll() {
    let f = Arc::new(support::roll_fake());
    let mut m = model(&f);
    m.open_detail(lane(3, 31), Some(PianoRoll));
    let w = m.tear_off(PianoRoll).unwrap();
    let ws = DetailSlot::Window(w);
    m.roll_sound_in(DetailSlot::Pane, 62, 0x8000, Some(6));
    m.roll_sound_in(ws, 60, 0x8000, Some(5));
    assert_eq!(
        m.piano_roll_in(ws).unwrap().sounding().map(|s| s.pitch),
        Some(60)
    );
    m.close_window(w);
    let last = f.auditions().last().cloned().unwrap();
    assert_eq!((last.0.as_str(), last.1, last.2), ("off", 60, 5));
    assert!(m.piano_roll_in(ws).is_none());
    assert_eq!(
        m.piano_roll().sounding().map(|s| s.pitch),
        Some(62),
        "the pane's sounds on"
    );
    // A window that changes editor is silenced too, and one that starts
    // showing a roll again starts fresh.
    let w2 = m.tear_off(PianoRoll).unwrap();
    let ws2 = DetailSlot::Window(w2);
    m.roll_sound_in(ws2, 64, 0x8000, Some(5));
    m.set_window_kind(w2, List);
    let last = f.auditions().last().cloned().unwrap();
    assert_eq!((last.0.as_str(), last.1, last.2), ("off", 64, 5));
    assert!(m.piano_roll_in(ws2).is_none());
    m.set_window_kind(w2, PianoRoll);
    assert_eq!(m.piano_roll_in(ws2).unwrap().sounding(), None);
}

/// Swift `T/ListEditorViewTests.swift:197-214`.
#[test]
fn a_torn_list_goes_when_its_window_closes_or_changes_kind() {
    let f = Arc::new(support::roll_fake());
    let mut m = model(&f);
    m.open_detail(lane(3, 31), Some(List));
    m.list_set_cursor(Some("e1".into()));
    let a = m.tear_off(List).unwrap();
    let b = m.tear_off(List).unwrap();
    assert!(m.list_in(DetailSlot::Window(a)).is_some());
    assert!(m.list_in(DetailSlot::Window(b)).is_some());
    m.set_list_focused_in(DetailSlot::Window(a), true);
    m.set_window_kind(a, PianoRoll);
    m.close_window(b);
    assert!(m.list_in(DetailSlot::Window(a)).is_none());
    assert!(m.list_in(DetailSlot::Window(b)).is_none());
    assert_eq!(m.active_list(), None);
    assert!(!m.list_focused());
    assert!(m.list_open(), "the pane's list is untouched");
    assert_eq!(m.list().cursor(), Some("e1"));
    // A stale window's list writes nothing.
    m.list_set_cursor_in(DetailSlot::Window(b), Some("e2".into()));
    assert_eq!(m.list().cursor(), Some("e1"));
}

/// Swift `T/ListEditorViewTests.swift:181-195`.
#[test]
fn switching_the_pane_away_from_the_list_drops_its_focus() {
    let f = Arc::new(support::roll_fake());
    let mut m = model(&f);
    m.open_detail(lane(3, 31), Some(List));
    m.set_list_focused_in(DetailSlot::Pane, true);
    assert_eq!(m.active_list(), Some(DetailSlot::Pane));
    assert!(m.list_focused());
    assert!(!m.return_key_enabled());
    m.open_detail(lane(3, 31), Some(PianoRoll));
    assert_eq!(m.active_list(), None);
    assert!(!m.list_focused());
    assert!(m.transport_keys_enabled());
    assert!(m.return_key_enabled());
}

/// Swift `T/TornFocusTests.swift:24-31`'s rule: a blur elsewhere keeps
/// the focus.
#[test]
fn a_blur_in_another_list_keeps_the_focus() {
    let f = Arc::new(support::roll_fake());
    let mut m = model(&f);
    m.open_detail(lane(3, 31), Some(List));
    let w = m.tear_off(List).unwrap();
    m.set_list_focused_in(DetailSlot::Window(w), true);
    m.set_list_focused_in(DetailSlot::Pane, false);
    assert!(m.list_focused());
    assert_eq!(m.active_list(), Some(DetailSlot::Window(w)));
    m.set_list_focused_in(DetailSlot::Window(w), false);
    assert!(!m.list_focused());
    assert_eq!(
        m.active_list(),
        Some(DetailSlot::Window(w)),
        "still the last focused"
    );
}

/// Open Piano Roll in Window (⌥⌘1) tears off the pane's target and leaves
/// the pane as it was (`M/ControlCommands.swift:634-635`).
#[test]
fn open_in_window_tears_off_the_pane_target() {
    let f = Arc::new(editor_fake());
    let mut m = model(&f);
    m.open_detail(lane(3, 31), Some(List));
    let ran = commands::run("editors.piano_roll_window", &[], &mut m).unwrap();
    let w = ran.open_editor_window.expect("a window opens");
    assert_eq!(ids(&m), [w]);
    assert_eq!(
        m.editor_window(w).map(|w| (w.detail.kind, w.detail.target)),
        Some((PianoRoll, lane(3, 31)))
    );
    assert_eq!(m.detail_kind_name(), "list");
    assert_eq!(m.layout().detail.as_ref().unwrap().target, lane(3, 31));
    let ran = commands::perform_from_menu("editors.list_window", &mut m).unwrap();
    let w2 = ran.open_editor_window.unwrap();
    assert_eq!(ids(&m), [w, w2]);
    assert_eq!(m.editor_window(w2).unwrap().detail.kind, List);
}

/// A command aimed at an editor window acts on that window, and one aimed
/// at a closed or unknown window touches neither it nor the pane (Ruling
/// 2; `S/AppCommands.swift:191-213`).
#[test]
fn commands_aimed_at_an_editor_window_act_on_it() {
    let f = Arc::new(editor_fake());
    let mut m = model(&f);
    m.open_detail(lane(3, 31), Some(PianoRoll));
    let w = m.tear_off(PianoRoll).unwrap();
    m.set_window_target(w, lane(3, 30));

    let ran = commands::run_in("editors.list", &[], &mut m, Some(w)).unwrap();
    assert_eq!(ran.open_editor_window, None);
    assert_eq!(m.editor_window(w).unwrap().detail.kind, List);
    assert_eq!(m.detail_kind_name(), "piano_roll", "the pane is left alone");
    assert_eq!(m.layout().detail.as_ref().unwrap().target, lane(3, 31));

    commands::perform_from_menu_in("editors.drum_grid", &mut m, Some(w)).unwrap();
    assert_eq!(m.editor_window(w).unwrap().detail.kind, DrumGrid);
    assert_eq!(m.detail_kind_name(), "piano_roll");
    commands::perform_from_menu_in("editors.list", &mut m, Some(w)).unwrap();

    let ran = commands::run_in("editors.strip_chart_window", &[], &mut m, Some(w)).unwrap();
    let w3 = ran.open_editor_window.unwrap();
    assert_eq!(ids(&m), [w, w3]);
    assert_eq!(
        m.editor_window(w3)
            .map(|w| (w.detail.kind, w.detail.target)),
        Some((StripChart, lane(3, 30))),
        "the window's target, not the pane's"
    );
    assert_eq!(m.editor_window(w).unwrap().detail.kind, List);

    // An unknown id and a closed one: no change anywhere.
    m.close_window(w3);
    for stale in [TornId(99), w3] {
        let layout = m.layout().clone();
        f.clear_calls();
        assert!(commands::run_in("editors.list", &[], &mut m, Some(stale)).is_ok());
        assert!(commands::perform_from_menu_in("editors.strip_chart", &mut m, Some(stale)).is_ok());
        for id in [
            "editors.piano_roll_window",
            "editors.list_window",
            "editors.strip_chart_window",
            "editors.drum_grid_window",
        ] {
            let e = commands::run_in(id, &[], &mut m, Some(stale)).unwrap_err();
            assert_eq!(
                (e.code, e.message.as_str()),
                (ErrorCode::Unavailable, NOTHING_TO_TEAR_OFF),
                "{id}"
            );
            let e = commands::perform_from_menu_in(id, &mut m, Some(stale)).unwrap_err();
            assert_eq!(e.message, NOTHING_TO_TEAR_OFF, "{id}");
        }
        m.set_status(None);
        assert_eq!(*m.layout(), layout, "{stale:?}");
        assert!(f.calls().is_empty(), "{:?}", f.calls());
    }
    assert_eq!(ids(&m), [w]);
    assert_eq!(m.detail_kind_name(), "piano_roll");
}

#[test]
fn open_in_window_with_nothing_to_show_is_unavailable() {
    let f = Arc::new(FakeSession::new(vec![]));
    let mut m = model(&f);
    let e = commands::run("editors.drum_grid_window", &[], &mut m).unwrap_err();
    assert_eq!(
        (e.code, e.message.as_str()),
        (ErrorCode::Unavailable, NOTHING_TO_TEAR_OFF)
    );
    let e = commands::perform_from_menu("editors.piano_roll_window", &mut m).unwrap_err();
    assert_eq!(e.message, NOTHING_TO_TEAR_OFF);
    assert_eq!(m.status(), Some(NOTHING_TO_TEAR_OFF), "the menu shows why");
    assert!(m.editor_windows().is_empty());
}

#[test]
fn the_window_commands_are_editor_commands() {
    let f = Arc::new(FakeSession::new(vec![]));
    let m = model(&f);
    let ids: Vec<_> = commands::WINDOW_COMMANDS
        .iter()
        .map(|(id, _)| *id)
        .collect();
    assert_eq!(
        ids,
        [
            "editors.piano_roll_window",
            "editors.list_window",
            "editors.strip_chart_window",
            "editors.drum_grid_window",
            "editors.step_editor_window",
        ]
    );
    let kinds: Vec<_> = commands::WINDOW_COMMANDS.iter().map(|(_, k)| *k).collect();
    assert_eq!(kinds, [PianoRoll, List, StripChart, DrumGrid, StepEditor]);
    for id in ids {
        assert!(commands::EDITOR_COMMANDS.contains(&id), "{id}");
        assert!(core_control::registry::find(id).is_some(), "{id}");
        let hidden = core_control::pattern::is_hidden(id, false);
        assert_eq!(commands::enabled(id, &m), !hidden, "{id}");
    }
}
