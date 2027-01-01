//! The List editor in the bottom pane (Swift `ListEditorView` and
//! `ListBar`): its rows and columns, cell editing with one field over the
//! edited cell, the table's keys and selection, its nodes in the tree and
//! a long list drawn a screen at a time, driven through GPUI's test
//! platform with the scripted session.

use std::sync::Arc;

use gpui::{
    Entity, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, ScrollDelta, ScrollEvent,
    TestAppContext, VisualTestContext, WindowHandle, point, px,
};
use vizdaw_app::DocumentStore;
use vizdaw_app::editor::{DetailEditorKind, EditorTarget};
use vizdaw_app::list::{ListColumn, ListKind};
use vizdaw_app::testing::{FakeSession, demo_fake, note_row, roll_fake};
use vizdaw_ffi::edit::{EditCommand, EventEdit, SequenceEdit};
use vizdaw_ffi::events::EventRow;
use vizdaw_gpui::registry::Element;
use vizdaw_gpui::{AppState, DocumentWindow};

const BAR: i64 = 61_440;
const TABLE: &str = "Event List";
const FIRST: &str = "Note C4, bar 1 beat 1, velocity 64";
const SECOND: &str = "Note E4, bar 1 beat 2, velocity 64";

struct Setup {
    fake: Arc<FakeSession>,
    app: Entity<AppState>,
    window: WindowHandle<DocumentWindow>,
    cx: VisualTestContext,
}

fn setup(cx: &mut TestAppContext, fake: FakeSession) -> Setup {
    let fake = Arc::new(fake);
    let shared = fake.clone();
    let store = DocumentStore::new(
        Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
        Box::new(move || Ok(shared.clone())),
        Box::new(|_| Ok(Arc::new(demo_fake()))),
    );
    let (app, window) = cx.update(|cx| {
        let app = vizdaw_gpui::install(store, cx);
        let window = vizdaw_gpui::new_demo(cx).expect("a demo window");
        (app, window)
    });
    let vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.run_until_parked();
    Setup {
        fake,
        app,
        window,
        cx: vcx,
    }
}

/// Swift `listView()`: the roll fake with a List on Chords (notes 1 at
/// 1.1.0, C4, and 2 at 1.2.0, E4).
fn list_view(cx: &mut TestAppContext) -> Setup {
    list_on(cx, roll_fake())
}

fn list_on(cx: &mut TestAppContext, fake: FakeSession) -> Setup {
    let mut s = setup(cx, fake);
    s.update_model(|d| {
        d.open_detail(
            EditorTarget::Lane { seq: 3, lane: 31 },
            Some(DetailEditorKind::List),
        )
    });
    s
}

/// ⌘ on macOS, ⌃ elsewhere, as `menus::secondary!`.
fn secondary(key: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("cmd-{key}")
    } else {
        format!("ctrl-{key}")
    }
}

/// ⌘ on macOS, ⌃ elsewhere.
fn secondary_mods() -> Modifiers {
    if cfg!(target_os = "macos") {
        Modifiers::command()
    } else {
        Modifiers::control()
    }
}

impl Setup {
    fn doc(&self) -> vizdaw_app::DocId {
        self.window.read_with(&self.cx, |v, _| v.doc()).unwrap()
    }

    fn model<R>(&mut self, f: impl FnOnce(&vizdaw_app::DocumentModel) -> R) -> R {
        let doc = self.doc();
        self.app
            .read_with(&self.cx, |a, _| f(a.store.document(doc).unwrap()))
    }

    fn update_model(&mut self, f: impl FnOnce(&mut vizdaw_app::DocumentModel)) {
        let doc = self.doc();
        self.app.update(&mut self.cx, |a, cx| {
            a.store.with_document(doc, |d, _| f(d));
            cx.notify();
        });
        self.cx.run_until_parked();
    }

    fn elements(&mut self) -> Vec<Element> {
        self.window
            .read_with(&self.cx, |v, _| v.registry().borrow().elements().to_vec())
            .unwrap()
    }

    fn find(&mut self, role: &str, label: &str) -> Option<Element> {
        self.elements()
            .into_iter()
            .find(|e| e.role == role && e.label == label)
    }

    fn element(&mut self, role: &str, label: &str) -> Element {
        let all = self.elements();
        self.find(role, label)
            .unwrap_or_else(|| panic!("no {role} {label:?} in {all:#?}"))
    }

    /// The open menu's items, in order.
    fn menu_items(&mut self) -> Vec<String> {
        self.elements()
            .into_iter()
            .filter(|e| e.role == "menuitem")
            .map(|e| e.label)
            .collect()
    }

    fn rows(&mut self) -> Vec<Element> {
        self.elements()
            .into_iter()
            .filter(|e| e.role == "row")
            .collect()
    }

    /// The cells of the row labelled `row`, in column order.
    fn cells(&mut self, row: &str) -> Vec<Element> {
        let all = self.elements();
        let r = all
            .iter()
            .find(|e| e.role == "row" && e.label == row)
            .unwrap_or_else(|| panic!("no row {row:?}"))
            .clone();
        all.into_iter()
            .filter(|e| {
                e.path.len() == r.path.len() + 1
                    && e.path.starts_with(&r.path)
                    && (e.role == "textfield" || e.role == "text")
            })
            .collect()
    }

    fn cell(&mut self, row: &str, column: &str) -> Element {
        self.cells(row)
            .into_iter()
            .find(|e| e.label == column)
            .unwrap_or_else(|| panic!("no {column} cell in {row:?}"))
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }

    fn type_text(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.cx.run_until_parked();
    }

    fn click_with(&mut self, e: &Element, modifiers: Modifiers, count: usize) {
        let position = e.bounds.center();
        for n in 1..=count {
            self.cx.simulate_event(MouseDownEvent {
                position,
                modifiers,
                button: MouseButton::Left,
                click_count: n,
                first_mouse: false,
            });
            self.cx.simulate_event(MouseUpEvent {
                position,
                modifiers,
                button: MouseButton::Left,
                click_count: n,
            });
        }
        self.cx.run_until_parked();
    }

    fn click(&mut self, role: &str, label: &str) {
        let e = self.element(role, label);
        self.click_with(&e, Modifiers::none(), 1);
    }

    fn click_row(&mut self, label: &str) {
        let e = self.element("row", label);
        self.click_with(&e, Modifiers::none(), 1);
    }

    /// Clicks the first row, if any is in the tree (none in a hidden pane).
    fn click_row_if_any(&mut self) {
        if let Some(r) = self.rows().into_iter().next() {
            self.click_with(&r, Modifiers::none(), 1);
        }
    }

    fn selected(&mut self) -> Vec<String> {
        self.window
            .read_with(&self.cx, |v, _| v.list_editor().selected())
            .unwrap()
    }

    fn editing(&mut self) -> Option<(String, ListColumn)> {
        self.window
            .read_with(&self.cx, |v, _| v.list_editor().editing())
            .unwrap()
    }

    fn begin(&mut self, row: &str, column: ListColumn) {
        self.window
            .update(&mut self.cx, |v, window, cx| {
                v.begin_list_cell(row, column, window, cx)
            })
            .unwrap();
        self.cx.run_until_parked();
    }

    fn transport_keys(&mut self) -> bool {
        self.model(|d| d.transport_keys_enabled())
    }
}

fn moved(id: u64, delta: i64) -> EditCommand {
    EditCommand::Event {
        edit: EventEdit::Move {
            events: vec![id],
            delta,
            to_lane: None,
        },
    }
}

#[gpui::test]
fn rows_and_columns_show(cx: &mut TestAppContext) {
    let mut s = list_view(cx);
    let rows: Vec<String> = s.rows().into_iter().map(|r| r.label).collect();
    assert_eq!(rows, [FIRST, SECOND]);
    let headers: Vec<String> = ListColumn::ALL
        .iter()
        .map(|c| c.title())
        .filter(|t| s.find("text", t).is_some_and(|e| e.value.is_none()))
        .map(str::to_owned)
        .collect();
    assert_eq!(
        headers,
        [
            "Position",
            "Length",
            "Kind",
            "Destination",
            "Data 1",
            "Data 2",
            "Shape",
            "Mute"
        ]
    );
    let columns: Vec<String> = s.cells(SECOND).into_iter().map(|c| c.label).collect();
    assert_eq!(columns, headers);
    assert_eq!(s.cell(SECOND, "Position").value.as_deref(), Some("1.2.0"));
    assert_eq!(s.cell(SECOND, "Data 1").value.as_deref(), Some("E4"));
    assert!(
        s.find("text", "2 rows").is_some(),
        "the bar counts the rows"
    );
}

#[gpui::test]
fn editing_a_cell_turns_the_transport_keys_off_until_it_ends(cx: &mut TestAppContext) {
    let mut s = list_view(cx);
    s.begin("e1", ListColumn::Position);
    assert!(!s.transport_keys());
    assert_eq!(s.editing(), Some(("e1".into(), ListColumn::Position)));
    // One field, over the edited cell, with the keyboard.
    let field = s.cell(FIRST, "Position");
    assert_eq!(field.role, "textfield");
    assert!(field.focused);
    assert_eq!(field.value.as_deref(), Some("1.1.0"));
    s.type_text("2");
    s.keys("enter");
    assert!(s.transport_keys());
    assert_eq!(s.fake.edits().last(), Some(&moved(1, BAR)));
    assert_eq!(
        s.model(|d| d.list().cursor().map(str::to_owned)).as_deref(),
        Some("e1"),
        "the list follows the moved event"
    );
    assert_eq!(s.editing(), None);
    assert!(!s.cell(FIRST, "Position").focused);
}

#[gpui::test]
fn escape_leaves_the_event_alone(cx: &mut TestAppContext) {
    let mut s = list_view(cx);
    s.begin("e1", ListColumn::Position);
    s.type_text("9");
    s.keys("escape");
    assert!(s.fake.edits().is_empty());
    assert!(s.transport_keys());
    assert_eq!(s.editing(), None);
    assert_eq!(s.cell(FIRST, "Position").value.as_deref(), Some("1.1.0"));
}

#[gpui::test]
fn keys_delete_rows_and_return_edits_the_position(cx: &mut TestAppContext) {
    let mut s = list_view(cx);
    s.click_row(FIRST);
    assert_eq!(
        s.model(|d| d.list().cursor().map(str::to_owned)).as_deref(),
        Some("e1")
    );
    assert_eq!(s.selected(), ["e1"]);
    assert_eq!(s.model(|d| d.selection().events.clone()), [1]);
    // The table has the keyboard: Return no longer returns to start.
    assert!(s.model(|d| d.list_focused()));
    assert!(s.model(|d| !d.return_key_enabled() && d.transport_keys_enabled()));
    s.keys("backspace");
    assert_eq!(
        s.fake.edits().last(),
        Some(&EditCommand::Event {
            edit: EventEdit::Delete { events: vec![1] }
        })
    );
    // Forward Delete too.
    s.click_row(SECOND);
    s.keys("delete");
    assert_eq!(
        s.fake.edits().last(),
        Some(&EditCommand::Event {
            edit: EventEdit::Delete { events: vec![2] }
        })
    );
    s.click_row(SECOND);
    s.keys("enter");
    assert_eq!(s.editing(), Some(("e2".into(), ListColumn::Position)));
    assert!(s.cell(SECOND, "Position").focused);
    // The keyboard elsewhere gives Return back.
    s.keys("escape");
    let canvas = s.element("group", "Arrangement");
    s.click_with(&canvas, Modifiers::none(), 1);
    assert!(s.model(|d| !d.list_focused() && d.return_key_enabled()));
}

#[gpui::test]
fn the_table_is_in_the_tree(cx: &mut TestAppContext) {
    let mut s = list_view(cx);
    let table = s.element("table", TABLE);
    let rows = s.rows();
    assert_eq!(rows.len(), 2);
    for r in &rows {
        assert!(r.path.starts_with(&table.path) && r.path.len() > table.path.len());
        assert!(!r.selected);
    }
    // Editable cells are fields, read-only ones text; both read their text.
    let kind = s.cell(FIRST, "Kind");
    assert_eq!(
        (kind.role.as_str(), kind.value.as_deref()),
        ("text", Some("Note"))
    );
    let pitch = s.cell(SECOND, "Data 1");
    assert_eq!(
        (pitch.role.as_str(), pitch.value.as_deref()),
        ("textfield", Some("E4"))
    );
    assert_eq!(s.cell(FIRST, "Data 2").value.as_deref(), Some("64"));
    // A click selects; ⇧-click extends; ⌘-click (⌃ off macOS) toggles.
    s.click_row(FIRST);
    assert!(s.element("row", FIRST).selected);
    assert!(!s.element("row", SECOND).selected);
    let second = s.element("row", SECOND);
    s.click_with(&second, Modifiers::shift(), 1);
    assert_eq!(s.selected(), ["e1", "e2"]);
    assert_eq!(s.model(|d| d.selection().events.clone()), [1, 2]);
    assert!(s.element("row", SECOND).selected);
    let first = s.element("row", FIRST);
    s.click_with(&first, secondary_mods(), 1);
    assert_eq!(s.selected(), ["e2"]);
    assert_eq!(s.model(|d| d.selection().events.clone()), [2]);
    // The bar's controls by their titles.
    for label in ["Insert Note", "Columns", "Show"] {
        assert!(s.find("button", label).is_some(), "no {label}");
    }
}

#[gpui::test]
fn a_read_only_cell_never_takes_the_keyboard(cx: &mut TestAppContext) {
    let mut s = list_view(cx);
    let kind = s.cell(FIRST, "Kind");
    s.click_with(&kind, Modifiers::none(), 2);
    assert_eq!(s.editing(), None);
    assert!(s.transport_keys());
    s.begin("e1", ListColumn::Kind);
    assert_eq!(s.editing(), None);
    assert!(s.transport_keys());
    // A double-click on an editable cell edits it.
    let pitch = s.cell(SECOND, "Data 1");
    s.click_with(&pitch, Modifiers::none(), 2);
    assert_eq!(s.editing(), Some(("e2".into(), ListColumn::Data1)));
    // Tab skips the read-only cells: Data 2 next; Shift-Tab back past Kind
    // to Length.
    s.keys("tab");
    assert_eq!(s.editing(), Some(("e2".into(), ListColumn::Data2)));
    s.keys("shift-tab shift-tab shift-tab");
    assert_eq!(s.editing(), Some(("e2".into(), ListColumn::Duration)));
    assert!(s.fake.edits().is_empty(), "unchanged text sends nothing");
}

#[gpui::test]
fn moving_straight_to_another_cell_commits(cx: &mut TestAppContext) {
    let mut s = list_view(cx);
    s.begin("e1", ListColumn::Position);
    s.type_text("3");
    s.begin("e2", ListColumn::Position);
    assert_eq!(s.fake.edits().last(), Some(&moved(1, 2 * BAR)));
    assert!(!s.transport_keys());
    assert_eq!(s.editing(), Some(("e2".into(), ListColumn::Position)));
    s.keys("enter");
    assert_eq!(s.selected(), ["e1"], "on the moved event");
    assert!(s.transport_keys());
    assert_eq!(s.fake.edits().len(), 1);
}

#[gpui::test]
fn space_plays_from_the_table_but_return_does_not_locate(cx: &mut TestAppContext) {
    let mut s = list_view(cx);
    s.click_row(SECOND);
    s.fake.clear_calls();
    s.keys("enter");
    assert!(
        !s.fake.calls().iter().any(|c| c.starts_with("locate")),
        "{:?}",
        s.fake.calls()
    );
    assert_eq!(s.editing(), Some(("e2".into(), ListColumn::Position)));
    s.keys("escape");
    assert!(
        s.model(|d| d.list_focused()),
        "Escape gives the table the keyboard"
    );
    s.keys("space");
    assert!(
        s.fake.calls().iter().any(|c| c.starts_with("play")),
        "{:?}",
        s.fake.calls()
    );
    // ⌘I inserts the last inserted kind (a Note).
    let before = s.fake.edits().len();
    s.keys(&secondary("i"));
    assert_eq!(s.fake.edits().len(), before + 1);
}

#[gpui::test]
fn a_long_list_draws_only_the_rows_in_view(cx: &mut TestAppContext) {
    let f = roll_fake();
    let events: Vec<EventRow> = (0..100_000)
        .map(|i| note_row(i + 1, i as i64 * 240, 60))
        .collect();
    f.set_events(3, 31, events);
    let mut s = list_on(cx, f);
    assert!(s.find("text", "100000 rows").is_some());
    let drawn = s
        .window
        .read_with(&s.cx, |v, _| v.list_editor().rows_drawn())
        .unwrap();
    assert!(drawn > 0 && drawn < 60, "drew {drawn} rows");
    let rows = s.rows();
    assert_eq!(rows.len(), drawn);
    let first = rows[0].label.clone();
    // Scrolling draws other rows, as few.
    let table = s.element("table", TABLE);
    s.cx.simulate_event(ScrollEvent {
        position: table.bounds.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-18_000.))),
        ..Default::default()
    });
    s.cx.run_until_parked();
    let rows = s.rows();
    assert!(rows.len() < 60);
    assert_ne!(rows[0].label, first);
    assert!(!rows[0].label.contains("bar 1 "), "{}", rows[0].label);
}

#[gpui::test]
fn the_bar_inserts_and_chooses_columns_and_kinds(cx: &mut TestAppContext) {
    let mut s = list_view(cx);
    s.click("button", "Insert Note");
    assert_eq!(s.fake.edits().len(), 1, "Insert inserts the last kind");
    // The split button's menu lists every insertable kind, on a track's
    // list too (owner, 2026-12-03).
    s.click("button", "Insert Kind");
    assert_eq!(s.menu_items(), insertable_titles());
    s.click("menuitem", "Controller");
    assert_eq!(s.fake.edits().len(), 2);
    assert!(s.find("button", "Insert Controller").is_some());

    // Columns: End is an app preference every document takes.
    s.click("button", "Columns");
    assert_eq!(s.element("menuitem", "End").value.as_deref(), Some("off"));
    assert!(s.element("menuitem", "30 fps").selected);
    s.click("menuitem", "End");
    assert!(s.model(|d| d.list_prefs().columns.end));
    assert!(s.app.read_with(&s.cx, |a, _| a.prefs.list().columns.end));
    assert!(s.find("text", "End").is_some(), "the End column shows");

    // Show: a kind hidden hides its rows; Show Everything shows them.
    s.click("button", "Show");
    assert_eq!(s.element("menuitem", "Note").value.as_deref(), Some("on"));
    assert!(s.find("menuitem", "Piano").is_some(), "the destinations");
    s.click("menuitem", "Note");
    assert!(s.rows().iter().all(|r| !r.label.starts_with("Note")));
    s.click("button", "Show");
    s.click("menuitem", "Show Everything");
    assert!(s.rows().iter().any(|r| r.label == FIRST));
}

fn insertable_titles() -> Vec<String> {
    ListKind::INSERTABLE
        .iter()
        .map(|k| k.title().to_owned())
        .collect()
}

/// Owner, 2026-12-03: a track's List offers tempo, meter and marker rows
/// (Swift offered them only on a whole sequence). One inserted there
/// goes into the sequence, and the List shows the whole sequence.
#[gpui::test]
fn the_insert_menu_lists_every_kind_on_a_track(cx: &mut TestAppContext) {
    let mut s = list_view(cx);
    s.click("button", "Insert Kind");
    let items = s.menu_items();
    assert_eq!(items, insertable_titles());
    for kind in ["Tempo", "Meter and Key", "Marker"] {
        assert!(items.iter().any(|i| i == kind), "{kind} is offered");
    }
    assert!(s.rows().iter().all(|r| !r.label.starts_with("Tempo")));
    s.click("menuitem", "Tempo");
    let edits = s.fake.edits();
    assert_eq!(edits.len(), 1);
    assert!(
        matches!(
            edits[0],
            EditCommand::Sequence {
                edit: SequenceEdit::SetTempo { seq: 3, .. }
            }
        ),
        "{edits:?}"
    );
    assert_eq!(
        s.model(|d| d.list_target()),
        Some(EditorTarget::Sequence { seq: 3 })
    );
    assert!(
        s.rows().iter().any(|r| r.label.starts_with("Tempo")),
        "the whole sequence shows: {:?}",
        s.rows().iter().map(|r| r.label.clone()).collect::<Vec<_>>()
    );
}

#[gpui::test]
fn closing_the_list_ends_an_edit_unsaved_and_gives_the_keys_back(cx: &mut TestAppContext) {
    let mut s = list_view(cx);
    s.begin("e1", ListColumn::Position);
    s.type_text("3");
    s.update_model(|d| d.close_detail());
    assert!(s.fake.edits().is_empty());
    assert_eq!(s.editing(), None);
    assert!(s.model(|d| d.transport_keys_enabled() && d.return_key_enabled()));
    // The table had the keyboard: closing gives it back too.
    s.update_model(|d| {
        d.open_detail(
            EditorTarget::Lane { seq: 3, lane: 31 },
            Some(DetailEditorKind::List),
        )
    });
    s.click_row(FIRST);
    assert!(s.model(|d| d.list_focused()));
    s.update_model(|d| d.close_detail());
    assert!(s.model(|d| !d.list_focused() && d.return_key_enabled()));
    assert!(s.find("table", TABLE).is_none());
}

/// A row click gives the table the keyboard even in a window that is not
/// the active one (as a channel click on a background app on macOS): the
/// document's list is focused at once, and Return edits the Position.
#[gpui::test]
fn a_row_click_focuses_the_table_in_an_inactive_window(cx: &mut TestAppContext) {
    let mut s = list_view(cx);
    s.cx.deactivate_window();
    s.click_row(FIRST);
    assert!(s.model(|d| d.list_focused()), "the table has the keyboard");
    assert!(s.model(|d| !d.return_key_enabled()));
    s.keys("enter");
    assert_eq!(s.editing(), Some(("e1".into(), ListColumn::Position)));
    assert!(s.model(|d| !d.list_focused()), "the cell has it now");
    s.keys("escape");
    assert!(s.model(|d| d.list_focused()), "back to the table");
    // The keyboard going elsewhere gives Return back.
    let canvas = s.element("group", "Arrangement");
    s.click_with(&canvas, Modifiers::none(), 1);
    assert!(s.model(|d| !d.list_focused() && d.return_key_enabled()));
}

/// A cell edit open when the list changes target ends unsaved: its row ID
/// (a map row's `t0`) names another sequence's row there.
#[gpui::test]
fn a_retarget_cancels_an_open_cell_edit(cx: &mut TestAppContext) {
    let f = roll_fake();
    f.set_info(2, vizdaw_app::testing::four_four(2));
    let mut s = setup(cx, f);
    s.update_model(|d| {
        d.open_detail(
            EditorTarget::Sequence { seq: 3 },
            Some(DetailEditorKind::List),
        )
    });
    s.begin("t0", ListColumn::Data1);
    assert_eq!(s.editing(), Some(("t0".into(), ListColumn::Data1)));
    s.type_text("90");
    s.update_model(|d| {
        d.open_detail(
            EditorTarget::Sequence { seq: 2 },
            Some(DetailEditorKind::List),
        )
    });
    assert_eq!(s.editing(), None, "the edit ends with the target");
    assert!(s.transport_keys());
    s.keys("enter");
    assert!(s.fake.edits().is_empty(), "{:?}", s.fake.edits());
}

/// Song (3) with a second tempo change at bar 2 (`t1`), and an undo step
/// to undo.
fn two_tempos() -> FakeSession {
    use vizdaw_ffi::events::TempoPointRow;
    let f = roll_fake();
    let mut info = vizdaw_app::testing::four_four(3);
    info.tempo.push(TempoPointRow {
        tick: BAR,
        bpm: 100.,
        shape: vizdaw_ffi::events::SegmentShapeRow::Hold,
    });
    f.set_info(3, info);
    f
}

/// Undo moves the tempo map under the edited `t1`: it now names another
/// change (at bar 3).
fn undo_shifts_t1(f: &FakeSession) {
    use vizdaw_ffi::events::TempoPointRow;
    let mut info = vizdaw_app::testing::four_four(3);
    info.tempo.push(TempoPointRow {
        tick: 2 * BAR,
        bpm: 90.,
        shape: vizdaw_ffi::events::SegmentShapeRow::Hold,
    });
    f.set_info(3, info);
}

fn tempo_list(cx: &mut TestAppContext) -> Setup {
    let f = two_tempos();
    let mut s = setup(cx, f);
    let mut undoable = s.fake.snap();
    undoable.version += 1;
    undoable.undo_label = Some("Insert Tempo".into());
    s.fake.set_idle(Some(undoable));
    s.update_model(|d| {
        d.idle();
        d.open_detail(
            EditorTarget::Sequence { seq: 3 },
            Some(DetailEditorKind::List),
        )
    });
    s
}

/// ⌘Z while a map row's cell is edited: the row the edit began on is no
/// longer `t1`'s, so Return writes nothing.
#[gpui::test]
fn undo_under_a_cell_edit_by_key_writes_nothing_elsewhere(cx: &mut TestAppContext) {
    let mut s = tempo_list(cx);
    s.begin("t1", ListColumn::Position);
    assert_eq!(s.editing(), Some(("t1".into(), ListColumn::Position)));
    s.type_text("4");
    undo_shifts_t1(&s.fake);
    s.keys(&secondary("z"));
    assert!(
        s.fake.calls().iter().any(|c| c == "undo"),
        "{:?}",
        s.fake.calls()
    );
    s.keys("enter");
    assert!(s.fake.edits().is_empty(), "{:?}", s.fake.edits());
    assert!(s.transport_keys());
}

/// The same with `edit.undo` run as the channel runs it.
#[gpui::test]
fn undo_under_a_cell_edit_by_channel_writes_nothing_elsewhere(cx: &mut TestAppContext) {
    let mut s = tempo_list(cx);
    s.begin("t1", ListColumn::Position);
    s.type_text("4");
    undo_shifts_t1(&s.fake);
    s.update_model(|d| {
        vizdaw_app::commands::run("edit.undo", &[], d).expect("undo runs");
    });
    s.keys("enter");
    assert!(s.fake.edits().is_empty(), "{:?}", s.fake.edits());
    // An unchanged row still commits.
    s.begin("t1", ListColumn::Position);
    s.type_text("5");
    s.keys("enter");
    assert_eq!(s.fake.edits().len(), 1, "{:?}", s.fake.edits());
}

/// A hidden bottom pane gives up the keyboard: Delete deletes nothing
/// out of sight, and an open cell edit ends (committed).
#[gpui::test]
fn a_hidden_pane_keeps_no_keyboard(cx: &mut TestAppContext) {
    let mut s = list_view(cx);
    s.click_row(FIRST);
    let second = s.element("row", SECOND);
    s.click_with(&second, Modifiers::shift(), 1);
    assert!(s.model(|d| d.list_focused()));
    s.keys(if cfg!(target_os = "macos") {
        "ctrl-cmd-down"
    } else {
        "ctrl-down"
    });
    assert!(s.model(|d| !d.list_focused() && d.return_key_enabled()));
    s.keys("backspace");
    s.keys("delete");
    assert!(s.fake.edits().is_empty(), "{:?}", s.fake.edits());

    // Shown again; a cell edit, then a window too short for the pane.
    s.update_model(|d| d.update_layout(|l| l.views.arrange.bottom.shown = true));
    s.begin("e1", ListColumn::Position);
    s.type_text("2");
    s.cx.simulate_resize(gpui::size(px(1000.), px(300.)));
    s.cx.run_until_parked();
    assert_eq!(s.editing(), None, "the edit ended");
    assert_eq!(s.fake.edits().last(), Some(&moved(1, BAR)), "committed");
    assert!(s.model(|d| !d.list_focused() && d.transport_keys_enabled()));
    s.click_row_if_any();
    s.keys("backspace");
    assert_eq!(s.fake.edits().len(), 1, "{:?}", s.fake.edits());
}

/// A file panel the test keeps up until it answers.
struct HeldPanel {
    done: std::cell::RefCell<
        Vec<futures::channel::oneshot::Sender<vizdaw_gpui::file_panels::Chosen>>,
    >,
}

impl vizdaw_gpui::file_panels::PanelBackend for HeldPanel {
    fn show(
        &self,
        _spec: &vizdaw_app::panels::PanelSpec,
        _place: &vizdaw_gpui::file_panels::PanelPlace,
        _window: Option<gpui::AnyWindowHandle>,
        done: futures::channel::oneshot::Sender<vizdaw_gpui::file_panels::Chosen>,
        _cx: &mut gpui::App,
    ) {
        self.done.borrow_mut().push(done);
    }
}

#[gpui::test]
fn the_windows_keys_do_nothing_while_a_file_panel_is_up(cx: &mut TestAppContext) {
    use vizdaw_gpui::file_panels::{PanelBackend, PanelPlace, choose, set_backend};
    let mut s = list_view(cx);
    s.click_row(FIRST);
    let held = std::rc::Rc::new(HeldPanel {
        done: Default::default(),
    });
    let backend: std::rc::Rc<dyn PanelBackend> = held.clone();
    s.cx.update(|_, cx| {
        set_backend(backend, cx);
        choose(
            &vizdaw_app::panels::IMPORT_MIDI,
            PanelPlace::default(),
            None,
            cx,
        )
        .detach();
    });
    s.cx.run_until_parked();
    assert_eq!(held.done.borrow().len(), 1);
    let edits = s.fake.edits().len();
    // Delete on the selected row, the transport's Space, a typed key.
    s.keys("backspace");
    s.keys("space");
    s.keys("enter");
    assert_eq!(s.fake.edits().len(), edits);
    assert_eq!(s.fake.count("play(3)"), 0);
    assert_eq!(s.editing(), None);
    // The panel answers: the keys work again.
    held.done
        .borrow_mut()
        .pop()
        .unwrap()
        .send(Ok(None))
        .unwrap();
    s.cx.run_until_parked();
    s.keys("backspace");
    assert_eq!(
        s.fake.edits().last(),
        Some(&EditCommand::Event {
            edit: EventEdit::Delete { events: vec![1] }
        })
    );
}

/// The bar's Modify ▾ is the Modify menu; its Change Values opens the
/// panel, Apply hiding the kinds the list hides.
#[gpui::test]
fn the_list_bars_modify_opens_change_values_with_the_lists_filter(cx: &mut TestAppContext) {
    let mut s = list_view(cx);
    s.click("button", "Show");
    s.click("menuitem", "Note");
    let filter = s.model(|d| d.list_filter().view_filter());
    assert!(filter.is_some(), "the list hides notes");
    s.click("button", "Modify Menu");
    s.click("menuitem", "Change Values\u{2026}");
    let doc = s.doc();
    let open = s
        .app
        .read_with(&s.cx, |a, _| a.modify_panel_of(doc).is_some());
    assert!(open, "the panel opens");
    let (task, got) = s.model(|d| (d.select_modify().task, d.select_modify().filter().cloned()));
    assert_eq!(task, vizdaw_app::select_modify::PanelTask::Change);
    assert_eq!(got, filter);
}

/// Select All (⌘A) in the table selects every row, and Delete then
/// deletes the events among them.
#[gpui::test]
fn select_all_selects_every_row(cx: &mut TestAppContext) {
    let mut s = list_view(cx);
    s.click_row(FIRST);
    assert_eq!(s.selected(), ["e1"]);
    s.keys(&secondary("a"));
    let rows: Vec<String> = s.model(|d| d.list_rows().iter().map(|r| r.id().to_owned()).collect());
    assert!(rows.len() > 1, "{rows:?}");
    assert_eq!(s.selected(), rows);
    let mut want: Vec<u64> = s.model(|d| {
        d.list_rows()
            .iter()
            .filter_map(|r| r.event().map(|e| e.id))
            .collect()
    });
    want.sort_unstable();
    let mut got = s.model(|d| d.selection().events.clone());
    got.sort_unstable();
    assert_eq!(got, want);
}

/// The roll fake with a reference to Groove (2) as event 7, on Chords.
fn reference_list(cx: &mut TestAppContext) -> Setup {
    let fake = roll_fake();
    let mut r = vizdaw_ffi::events::EventRow::blank(
        7,
        2 * BAR,
        vizdaw_ffi::events::EventKindRow::Reference,
    );
    r.ref_seq = Some(2);
    fake.set_events(3, 31, vec![note_row(1, 0, 60), r]);
    let mut s = list_on(cx, fake);
    s.update_model(|d| d.select(Some(3)));
    s
}

fn reference_label(s: &mut Setup) -> String {
    s.rows()
        .into_iter()
        .map(|r| r.label)
        .find(|l| l.starts_with("Reference"))
        .unwrap_or_else(|| panic!("no reference row"))
}

#[gpui::test]
fn a_double_click_on_a_reference_row_opens_its_sequence(cx: &mut TestAppContext) {
    let mut s = reference_list(cx);
    let label = reference_label(&mut s);
    // Position: the cell's own edit (a reference's cells are read-only
    // here), so nothing opens.
    let position = s.cell(&label, "Position");
    s.click_with(&position, Modifiers::none(), 2);
    assert_eq!(s.model(|d| d.selected_seq()), Some(3));
    assert!(s.model(|d| d.navigation().is_empty()));
    // Kind opens it.
    let kind = s.cell(&label, "Kind");
    s.click_with(&kind, Modifiers::none(), 2);
    assert_eq!(s.model(|d| d.selected_seq()), Some(2));
    assert_eq!(s.model(|d| d.navigation().to_vec()), [3]);
    assert_eq!(
        s.model(|d| d.list_target()),
        Some(EditorTarget::Sequence { seq: 2 })
    );
    assert_eq!(s.editing(), None);
}

#[gpui::test]
fn a_double_click_on_data_1_of_a_reference_opens_it_too(cx: &mut TestAppContext) {
    let mut s = reference_list(cx);
    let label = reference_label(&mut s);
    let data = s.cell(&label, "Data 1");
    s.click_with(&data, Modifiers::none(), 2);
    assert_eq!(s.model(|d| d.selected_seq()), Some(2));
}

#[gpui::test]
fn a_double_click_on_a_note_cell_still_edits_it(cx: &mut TestAppContext) {
    let mut s = reference_list(cx);
    let cell = s.cell(FIRST, "Data 1");
    s.click_with(&cell, Modifiers::none(), 2);
    assert_eq!(s.editing(), Some(("e1".into(), ListColumn::Data1)));
    assert_eq!(s.model(|d| d.selected_seq()), Some(3));
}

#[gpui::test]
fn command_down_opens_the_reference_row(cx: &mut TestAppContext) {
    let mut s = reference_list(cx);
    let label = reference_label(&mut s);
    // On the selected reference row it opens its sequence.
    s.click_row(&label);
    assert_eq!(s.model(|d| d.selected_seq()), Some(3));
    s.keys(&secondary("down"));
    assert_eq!(s.model(|d| d.selected_seq()), Some(2));
    assert_eq!(s.model(|d| d.navigation().to_vec()), [3]);
    assert_eq!(
        s.model(|d| d.list_target()),
        Some(EditorTarget::Sequence { seq: 2 })
    );
    assert_eq!(
        s.selected(),
        Vec::<String>::new(),
        "no cursor, no selection"
    );
}

#[gpui::test]
fn command_down_on_a_note_opens_nothing(cx: &mut TestAppContext) {
    let mut s = reference_list(cx);
    s.click_row(FIRST);
    // (Off macOS the chord is also Hide Bottom Pane's, which then runs.)
    s.keys(&secondary("down"));
    assert_eq!(s.model(|d| d.selected_seq()), Some(3));
    assert!(s.model(|d| d.navigation().is_empty()));
}

#[gpui::test]
fn command_down_in_an_open_cell_leaves_the_edit_alone(cx: &mut TestAppContext) {
    let mut s = reference_list(cx);
    s.begin("e1", ListColumn::Position);
    s.type_text("2");
    let edits = s.fake.edits().len();
    s.keys(&secondary("down"));
    assert_eq!(s.fake.edits().len(), edits, "nothing was sent");
    assert_eq!(s.editing(), Some(("e1".into(), ListColumn::Position)));
    assert_eq!(s.model(|d| d.selected_seq()), Some(3));
    assert!(s.model(|d| d.navigation().is_empty()));
    s.keys("enter");
    assert_eq!(
        s.fake.edits().last(),
        Some(&moved(1, BAR)),
        "the typed text"
    );
}

/// The roll fake with note 1 given a per-note bend at its start (centre)
/// and Registered 74 half a beat in (MIDI 1.0 value 100).
fn per_note_fake() -> FakeSession {
    let f = roll_fake();
    f.set_events(3, 31, vec![per_note_c4(), note_row(2, 15_360, 64)]);
    f
}

fn per_note_c4() -> EventRow {
    use vizdaw_app::list::Value7;
    use vizdaw_ffi::events::{PerNoteKindRow, PerNotePoint};
    EventRow {
        per_note: vec![
            PerNotePoint {
                kind: PerNoteKindRow::PitchBend,
                offset: 0,
                value: 0x8000_0000,
            },
            PerNotePoint {
                kind: PerNoteKindRow::Registered { index: 74 },
                offset: 7680,
                value: Value7::up(100),
            },
        ],
        ..note_row(1, 0, 60)
    }
}

const BEND_ROW: &str = "Per-Note Pitch Bend, bar 1 beat 1, 0";
const REG_ROW: &str = "Per-Note Registered, bar 1 beat 1, 74, 100";

/// The one `Replace` of note 1 the last edit sent.
fn replaced_c4(s: &Setup) -> EventRow {
    match s.fake.edits().last() {
        Some(EditCommand::Event {
            edit: EventEdit::Replace { event: 1, row },
        }) => row.clone(),
        other => panic!("not a replace of note 1: {other:?}"),
    }
}

#[gpui::test]
fn the_columns_menu_chooses_the_value_resolution(cx: &mut TestAppContext) {
    use vizdaw_app::list::ValueResolution;
    let mut s = list_view(cx);
    s.click("button", "Columns");
    let items = s.menu_items();
    let at = items
        .iter()
        .position(|i| i == "MIDI 1.0 (0\u{2013}127)")
        .unwrap_or_else(|| panic!("no resolution choice in {items:?}"));
    assert_eq!(items[at + 1], "Full Resolution");
    // The group's label comes first, then its two choices.
    let all = s.elements();
    let label = all
        .iter()
        .position(|e| e.role == "text" && e.label == "Value Resolution")
        .expect("the group's label");
    let midi1 = all
        .iter()
        .position(|e| e.role == "menuitem" && e.label == "MIDI 1.0 (0\u{2013}127)")
        .unwrap();
    assert!(label < midi1);
    assert_eq!(items.last().map(String::as_str), Some("Full Resolution"));
    assert!(s.element("menuitem", "MIDI 1.0 (0\u{2013}127)").selected);
    assert!(!s.element("menuitem", "Full Resolution").selected);
    s.click("menuitem", "Full Resolution");
    assert_eq!(
        s.model(|d| d.list_prefs().columns.values),
        ValueResolution::Full
    );
    assert_eq!(
        s.app.read_with(&s.cx, |a, _| a.prefs.list().columns.values),
        ValueResolution::Full
    );
    let first = s.rows()[0].label.clone();
    assert_eq!(s.cell(&first, "Data 2").value.as_deref(), Some("32768"));
    s.click("button", "Columns");
    assert!(s.element("menuitem", "Full Resolution").selected);
    s.click("menuitem", "MIDI 1.0 (0\u{2013}127)");
    assert_eq!(s.cell(FIRST, "Data 2").value.as_deref(), Some("64"));
}

/// A velocity typed for Full Resolution is not committed under MIDI 1.0
/// when the menu switches the resolution: the field is dropped.
#[gpui::test]
fn switching_the_value_resolution_drops_an_open_field(cx: &mut TestAppContext) {
    use vizdaw_app::list::ValueResolution;
    let mut s = list_view(cx);
    s.click("button", "Columns");
    s.click("menuitem", "Full Resolution");
    assert_eq!(
        s.model(|d| d.list_prefs().columns.values),
        ValueResolution::Full
    );
    s.begin("e1", ListColumn::Data2);
    assert_eq!(s.editing(), Some(("e1".into(), ListColumn::Data2)));
    s.type_text("100");
    // A menu choice that takes no keyboard focus, so no blur commits it.
    s.window
        .update(&mut s.cx, |v, _, cx| {
            v.choose_list_value_resolution(ValueResolution::Midi1, cx)
        })
        .unwrap();
    s.cx.run_until_parked();
    assert_eq!(
        s.model(|d| d.list_prefs().columns.values),
        ValueResolution::Midi1
    );
    assert_eq!(s.editing(), None, "the field is closed");
    assert!(s.transport_keys());
    assert!(s.fake.edits().is_empty(), "{:?}", s.fake.edits());
    assert_eq!(s.cell(FIRST, "Data 2").value.as_deref(), Some("64"));
}

#[gpui::test]
fn per_note_rows_show_indented_and_edit(cx: &mut TestAppContext) {
    use vizdaw_app::list::Value7;
    use vizdaw_ffi::events::PerNoteKindRow;
    let mut s = list_on(cx, per_note_fake());
    let rows: Vec<String> = s.rows().into_iter().map(|r| r.label).collect();
    assert_eq!(rows, [FIRST, BEND_ROW, REG_ROW, SECOND]);
    // Indented under their note: the drawn rows say which are children.
    let children: Vec<(String, bool)> = s
        .window
        .read_with(&s.cx, |v, cx| {
            let doc = v.doc();
            let a = v.app().read(cx);
            let d = a.store.document(doc).unwrap();
            vizdaw_gpui::list_editor::ListState::of(d, v.list_editor(), 1000.)
                .rows
                .into_iter()
                .map(|r| (r.id, r.child))
                .collect()
        })
        .unwrap();
    assert_eq!(
        children,
        [
            ("e1".to_owned(), false),
            ("p1.0".to_owned(), true),
            ("p1.1".to_owned(), true),
            ("e2".to_owned(), false),
        ]
    );
    assert_eq!(
        s.cell(REG_ROW, "Kind").value.as_deref(),
        Some("Per-Note Registered")
    );

    // Data 2 edits the value: one Replace of note 1, nothing else changed.
    s.begin("p1.1", ListColumn::Data2);
    assert_eq!(s.editing(), Some(("p1.1".into(), ListColumn::Data2)));
    s.type_text("110");
    s.keys("enter");
    assert_eq!(s.fake.edits().len(), 1, "{:?}", s.fake.edits());
    let mut want = per_note_c4();
    want.per_note[1].value = Value7::up(110);
    assert_eq!(replaced_c4(&s), want);
    assert_eq!(
        want.per_note[1].kind,
        PerNoteKindRow::Registered { index: 74 }
    );

    // Delete on the bend row: one "Delete" step, a Replace of note 1
    // without its bend (the edited value stays).
    let edited = want;
    s.click_row(BEND_ROW);
    assert_eq!(s.selected(), ["p1.0"]);
    s.keys("backspace");
    let mut want = edited;
    want.per_note.remove(0);
    assert_eq!(
        s.fake.edit_alls(),
        [(
            "Delete".to_owned(),
            vec![EditCommand::Event {
                edit: EventEdit::Replace {
                    event: 1,
                    row: want
                },
            }]
        )]
    );
}

#[gpui::test]
fn the_show_and_insert_menus_offer_per_note(cx: &mut TestAppContext) {
    let mut s = list_on(cx, per_note_fake());
    s.click("button", "Show");
    let items = s.menu_items();
    let note = items.iter().position(|i| i == "Note").unwrap();
    assert_eq!(items[note + 1], "Per-Note");
    assert_eq!(
        s.element("menuitem", "Per-Note").value.as_deref(),
        Some("on")
    );
    s.click("menuitem", "Per-Note");
    let rows: Vec<String> = s.rows().into_iter().map(|r| r.label).collect();
    assert_eq!(rows, [FIRST, SECOND], "the per-note rows hide");

    // Note 1 has its bend already: insert into E4, which has none.
    s.click_row(SECOND);
    s.click("button", "Insert Kind");
    s.click("menuitem", "Per-Note");
    assert_eq!(s.fake.edits().len(), 1, "{:?}", s.fake.edits());
    match s.fake.edits().last() {
        Some(EditCommand::Event {
            edit: EventEdit::Replace { event: 2, row },
        }) => assert_eq!(row.per_note.len(), 1),
        other => panic!("not a replace of note 2: {other:?}"),
    }
    assert!(s.find("button", "Insert Per-Note").is_some());
}

/// Refreshes the document from the fake as a background change would (an
/// undo, or another view's edit).
fn refresh(s: &mut Setup) {
    let mut snap = s.fake.snap();
    snap.version += 1;
    s.fake.set_idle(Some(snap));
    s.update_model(|d| {
        d.idle();
    });
}

/// A point of the same kind added before the edited one while its field
/// is open: `p1.1` now names that point, so Return writes nothing (and
/// the other point stays as it was).
#[gpui::test]
fn a_per_note_edit_under_a_shifted_index_writes_nothing_elsewhere(cx: &mut TestAppContext) {
    use vizdaw_ffi::events::{PerNoteKindRow, PerNotePoint};
    let mut s = list_on(cx, per_note_fake());
    s.begin("p1.1", ListColumn::Data2);
    assert_eq!(s.editing(), Some(("p1.1".into(), ListColumn::Data2)));
    s.type_text("110");
    let mut shifted = per_note_c4();
    shifted.per_note.insert(
        1,
        PerNotePoint {
            kind: PerNoteKindRow::Registered { index: 74 },
            offset: 100,
            value: 0x1234_5678,
        },
    );
    s.fake
        .set_events(3, 31, vec![shifted, note_row(2, 15_360, 64)]);
    refresh(&mut s);
    s.keys("enter");
    assert!(s.fake.edits().is_empty(), "{:?}", s.fake.edits());
    assert!(s.fake.edit_alls().is_empty(), "{:?}", s.fake.edit_alls());
    assert_eq!(s.editing(), None);
    assert!(s.transport_keys());
}

/// Tab after a per-note Position edit that re-sorts the point past
/// another: the next field opens on the moved point's row, not on the
/// row its old ID names now.
#[gpui::test]
fn tab_after_a_per_note_move_follows_the_moved_point(cx: &mut TestAppContext) {
    let mut s = list_on(cx, per_note_fake());
    s.begin("p1.0", ListColumn::Position);
    // The bend at 0 goes to 1.1.720, past Registered 74 at 1.1.480.
    s.type_text("1.1.720");
    s.keys("tab");
    assert_eq!(s.fake.edits().len(), 1, "{:?}", s.fake.edits());
    let moved = replaced_c4(&s);
    let bend = moved
        .per_note
        .iter()
        .position(|p| p.kind == vizdaw_ffi::events::PerNoteKindRow::PitchBend)
        .unwrap();
    assert_eq!(bend, 1, "the bend re-sorts after the registered point");
    let id = format!("p1.{bend}");
    assert_eq!(s.editing(), Some((id, ListColumn::Data1)));
    let row = s
        .rows()
        .into_iter()
        .find(|r| r.label.starts_with("Per-Note Pitch Bend"))
        .unwrap();
    assert!(s.cell(&row.label, "Data 1").focused, "{:?}", row.label);
}

/// A per-note row edits Position, Data 1 and Data 2; every other column
/// is read-only.
#[gpui::test]
fn a_per_note_row_edits_only_position_and_data(cx: &mut TestAppContext) {
    let mut s = list_on(cx, per_note_fake());
    for t in ["End", "Release Velocity", "SMPTE"] {
        s.click("button", "Columns");
        s.click("menuitem", t);
    }
    let cells: Vec<(String, String)> = s
        .cells(REG_ROW)
        .into_iter()
        .map(|c| (c.label, c.role))
        .collect();
    let role = |column: &str| {
        cells
            .iter()
            .find(|(l, _)| l == column)
            .map(|(_, r)| r.as_str())
            .unwrap_or_else(|| panic!("no {column} in {cells:?}"))
    };
    for c in ["Position", "Data 1", "Data 2"] {
        assert_eq!(role(c), "textfield", "{c} edits");
    }
    for c in [
        "End",
        "Length",
        "Kind",
        "Destination",
        "Shape",
        "Release",
        "SMPTE",
        "Mute",
    ] {
        assert_eq!(role(c), "text", "{c} is read-only");
    }
    assert_eq!(cells.len(), 11, "{cells:?}");
}

/// The rows follow a selection made elsewhere, so Modify, Copy and Delete
/// act on what the table shows.
#[gpui::test]
fn the_rows_follow_a_selection_made_elsewhere(cx: &mut TestAppContext) {
    let mut s = list_view(cx);
    s.click_row(FIRST);
    assert_eq!(s.selected(), ["e1"]);
    s.update_model(|d| {
        d.set_selection(vizdaw_ffi::selection::SelectionRow {
            time_range: None,
            lanes: vec![vizdaw_ffi::edit::LaneRef { seq: 3, lane: 31 }],
            events: vec![2],
        })
    });
    assert_eq!(s.selected(), ["e2"]);
}

/// An editor that opens has the keys: Select All and Copy act in it at
/// once, and Paste goes to its track.
#[gpui::test]
fn an_editor_that_opens_takes_the_keys(cx: &mut TestAppContext) {
    use vizdaw_app::clipboard::EditPane;
    use vizdaw_app::editor::DetailSlot;
    let mut s = list_view(cx);
    assert_eq!(
        s.model(|d| d.edit_pane()),
        EditPane::Detail(DetailSlot::Pane)
    );
    s.keys(&secondary("a"));
    assert_eq!(s.selected().len(), s.model(|d| d.list_rows().len()));
    s.keys(&secondary("c"));
    assert!(s.model(|d| d.can_paste()));
    s.keys(&secondary("v"));
    let edits = s.fake.edit_alls();
    let (label, cmds) = edits.last().expect("a paste");
    assert_eq!(label, "Paste");
    let [
        EditCommand::Event {
            edit: EventEdit::Paste { seq: 3, tracks },
        },
    ] = cmds.as_slice()
    else {
        panic!("{cmds:?}");
    };
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].lane, 31);
}

/// The same Modify menu is in every editor's bar.
#[gpui::test]
fn every_editor_has_the_same_modify_menu(cx: &mut TestAppContext) {
    let mut s = list_view(cx);
    let mut first: Option<Vec<String>> = None;
    for kind in [
        DetailEditorKind::List,
        DetailEditorKind::PianoRoll,
        DetailEditorKind::StripChart,
        DetailEditorKind::DrumGrid,
    ] {
        s.update_model(|d| d.open_detail(EditorTarget::Lane { seq: 3, lane: 31 }, Some(kind)));
        s.click("button", "Modify Menu");
        let items: Vec<String> = s
            .elements()
            .into_iter()
            .filter(|e| e.role == "menuitem")
            .map(|e| e.label)
            .collect();
        assert!(
            items.iter().any(|i| i.starts_with("Transpose")),
            "{items:?}"
        );
        assert_eq!(*first.get_or_insert(items.clone()), items, "{kind:?}");
        s.keys("escape");
    }
}

/// With no drum track to show, the Drum Grid still has the keys: Select
/// All says there is nothing, and other keys reach the window.
#[gpui::test]
fn an_empty_drum_grid_still_answers_keys(cx: &mut TestAppContext) {
    let mut s = list_view(cx);
    s.update_model(|d| {
        d.open_detail(
            EditorTarget::Sequence { seq: 3 },
            Some(DetailEditorKind::DrumGrid),
        )
    });
    s.keys(&secondary("a"));
    assert_eq!(
        s.model(|d| d.status().map(str::to_owned)).as_deref(),
        Some(vizdaw_app::clipboard::NOTHING_HERE)
    );
}

/// Track `lane` hides, by a change from elsewhere.
fn hide(s: &mut Setup, lane: u64) {
    let mut rows = s.fake.lanes_of(3);
    rows.iter_mut().find(|l| l.id == lane).unwrap().hidden = true;
    s.fake.set_lanes(3, rows);
    s.update_model(|d| {
        let mut next = d.snapshot().clone();
        next.version += 1;
        d.apply(next);
    });
}

/// A cell being typed in when its track hides: the list has no such row
/// any more, so the edit ends and says so.
#[gpui::test]
fn a_cell_whose_track_hides_ends_with_a_word(cx: &mut TestAppContext) {
    let mut s = setup(cx, roll_fake());
    s.update_model(|d| {
        d.open_detail(
            EditorTarget::Sequence { seq: 3 },
            Some(DetailEditorKind::List),
        )
    });
    s.begin("e1", ListColumn::Position);
    s.type_text("2");
    hide(&mut s, 31);
    s.cx.run_until_parked();
    assert_eq!(s.editing(), None);
    assert!(s.fake.edits().is_empty(), "{:?}", s.fake.edits());
    let said = s.model(|d| d.status().map(str::to_owned));
    assert_eq!(said.as_deref(), Some("Not changed: its track is hidden."));
    assert!(s.transport_keys());
}

/// A pattern is not among the events: the list says where it is changed.
#[gpui::test]
fn the_list_says_a_pattern_is_left_out(cx: &mut TestAppContext) {
    use vizdaw_app::pattern_hits::PATTERNS_NOT_LISTED;
    let f = roll_fake();
    let rows = vec![vizdaw_app::testing::beat_row(5, 0, 1)];
    f.set_events(3, 31, rows);
    let mut s = setup(cx, f);
    let on = |lane| EditorTarget::Lane { seq: 3, lane };
    s.update_model(|d| d.open_detail(on(31), Some(DetailEditorKind::List)));
    assert!(s.find("text", PATTERNS_NOT_LISTED).is_some());
    s.update_model(|d| d.open_detail(on(32), Some(DetailEditorKind::List)));
    assert!(s.find("text", PATTERNS_NOT_LISTED).is_none());
}
