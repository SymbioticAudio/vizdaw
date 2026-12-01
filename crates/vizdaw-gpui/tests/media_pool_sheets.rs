//! The Media Pool's sheets (slice 10j Task 4): Rename Media, the Delete
//! question and Compact's copies offer, each acting on the document of the
//! pool window that asked (Review Focus 1, 2 and 5). Driven through GPUI's
//! test platform with the scripted session's `media_fake()`.

use std::sync::Arc;

use gpui::{
    Entity, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, TestAppContext,
    VisualTestContext, WindowHandle,
};
use vizdaw_app::DocId;
use vizdaw_app::DocumentStore;
use vizdaw_app::media_pool::users_changed;
use vizdaw_app::testing::{FakeCore, FakeSession, media_fake};
use vizdaw_ffi::MediaUseRow;
use vizdaw_ffi::session::CopyRow;
use vizdaw_gpui::media_pool::PoolLabels;
use vizdaw_gpui::media_pool::window::MediaPoolWindow;
use vizdaw_gpui::menus::RunCommand;
use vizdaw_gpui::registry::Element;
use vizdaw_gpui::{AppState, DocumentWindow, WindowKind};

struct Doc {
    fake: Arc<FakeSession>,
    window: WindowHandle<DocumentWindow>,
    id: DocId,
}

struct World {
    app: Entity<AppState>,
    docs: Vec<Doc>,
}

const RENAME: &str = "Rename\u{2026}";

fn world(cx: &mut TestAppContext, n: usize) -> World {
    let fakes: Vec<Arc<FakeSession>> = (0..n).map(|_| Arc::new(media_fake())).collect();
    let core = Arc::new(FakeCore::new());
    for f in &fakes {
        core.hand_out("new_demo", f.clone());
    }
    let store = DocumentStore::with_core(core);
    let (app, windows) = cx.update(|cx| {
        let app = vizdaw_gpui::install(store, cx);
        let windows: Vec<_> = (0..n)
            .map(|_| vizdaw_gpui::new_demo(cx).expect("a window"))
            .collect();
        (app, windows)
    });
    cx.run_until_parked();
    let mut docs = Vec::new();
    for (fake, window) in fakes.into_iter().zip(windows) {
        let id = window.read_with(cx, |v, _| v.doc()).unwrap();
        // The offline item shows the Relink sheet: Esc is Leave Offline.
        let mut vcx = VisualTestContext::from_window(window.into(), cx);
        vcx.run_until_parked();
        vcx.simulate_keystrokes("escape");
        vcx.run_until_parked();
        docs.push(Doc { fake, window, id });
    }
    World { app, docs }
}

fn copy(name: &str, bytes: u64) -> CopyRow {
    CopyRow {
        name: name.into(),
        path: format!("/project.vizdaw/Copies/{name}"),
        bytes,
    }
}

impl World {
    fn open_pool(&self, i: usize, cx: &mut TestAppContext) {
        let mut vcx = VisualTestContext::from_window(self.docs[i].window.into(), cx);
        vcx.dispatch_action(RunCommand::new("window.media_pool"));
        vcx.run_until_parked();
    }

    fn pool(&self, i: usize, cx: &TestAppContext) -> Option<WindowHandle<MediaPoolWindow>> {
        let doc = self.docs[i].id;
        self.app.read_with(cx, |a, _| {
            a.media_pool_of(doc)
                .and_then(|w| w.handle.downcast::<MediaPoolWindow>())
        })
    }

    fn pool_cx(&self, i: usize, cx: &TestAppContext) -> VisualTestContext {
        VisualTestContext::from_window(self.pool(i, cx).expect("an open pool").into(), cx)
    }

    fn elements(&self, i: usize, cx: &TestAppContext) -> Vec<Element> {
        let mut vcx = self.pool_cx(i, cx);
        vcx.run_until_parked();
        vcx.update(|w, _| w.refresh());
        vcx.run_until_parked();
        self.pool(i, cx)
            .unwrap()
            .read_with(cx, |v, _| v.registry().borrow().elements().to_vec())
            .unwrap()
    }

    /// The last element of that role and label (a sheet's button is drawn
    /// after the pool's own of the same title).
    fn find(&self, i: usize, role: &str, label: &str, cx: &TestAppContext) -> Option<Element> {
        self.elements(i, cx)
            .into_iter()
            .rev()
            .find(|e| e.role == role && e.label == label)
    }

    fn get(&self, i: usize, role: &str, label: &str, cx: &TestAppContext) -> Element {
        self.find(i, role, label, cx).unwrap_or_else(|| {
            panic!(
                "no {role} {label:?}: {:?}",
                self.elements(i, cx)
                    .iter()
                    .map(|e| (e.role.clone(), e.label.clone()))
                    .collect::<Vec<_>>()
            )
        })
    }

    fn click(&self, i: usize, role: &str, label: &str, cx: &TestAppContext) {
        let e = self.get(i, role, label, cx);
        let mut vcx = self.pool_cx(i, cx);
        vcx.simulate_click(e.bounds.center(), Modifiers::none());
        vcx.run_until_parked();
    }

    fn right_press(&self, i: usize, label: &str, cx: &TestAppContext) {
        let at = self.get(i, "row", label, cx).bounds.center();
        let mut vcx = self.pool_cx(i, cx);
        vcx.simulate_event(MouseDownEvent {
            button: MouseButton::Right,
            position: at,
            modifiers: Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        });
        vcx.simulate_event(MouseUpEvent {
            button: MouseButton::Right,
            position: at,
            modifiers: Modifiers::none(),
            click_count: 1,
        });
        vcx.run_until_parked();
    }

    fn keys(&self, i: usize, keys: &str, cx: &TestAppContext) {
        let mut vcx = self.pool_cx(i, cx);
        vcx.simulate_keystrokes(keys);
        vcx.run_until_parked();
    }

    fn type_text(&self, i: usize, text: &str, cx: &TestAppContext) {
        let mut vcx = self.pool_cx(i, cx);
        vcx.simulate_input(text);
        vcx.run_until_parked();
    }

    fn sheet(&self, i: usize, cx: &TestAppContext) -> Option<String> {
        self.pool(i, cx)
            .unwrap()
            .read_with(cx, |v, _| v.sheet_label())
            .unwrap()
    }

    fn field(&self, i: usize, label: &str, cx: &TestAppContext) -> Option<String> {
        self.find(i, "textfield", label, cx).and_then(|e| e.value)
    }

    fn has_text(&self, i: usize, part: &str, cx: &TestAppContext) -> bool {
        self.elements(i, cx)
            .iter()
            .any(|e| e.role == "text" && e.label.contains(part))
    }

    fn selection(&self, i: usize, cx: &TestAppContext) -> Vec<u64> {
        self.pool(i, cx)
            .unwrap()
            .read_with(cx, |v, _| {
                v.state().selection.iter().copied().collect::<Vec<_>>()
            })
            .unwrap()
    }

    fn status(&self, i: usize, cx: &TestAppContext) -> Option<String> {
        let id = self.docs[i].id;
        self.app.read_with(cx, |a, _| {
            a.store
                .document(id)
                .and_then(|d| d.status().map(str::to_owned))
        })
    }

    fn activate_doc(&self, i: usize, cx: &mut TestAppContext) {
        let mut vcx = VisualTestContext::from_window(self.docs[i].window.into(), cx);
        vcx.update(|window, _| window.activate_window());
        vcx.run_until_parked();
    }
}

fn calls_with(f: &FakeSession, prefix: &str) -> Vec<String> {
    f.calls()
        .into_iter()
        .filter(|c| c.starts_with(prefix))
        .collect()
}

#[gpui::test]
fn rename_asks_in_a_sheet(cx: &mut TestAppContext) {
    let w = world(cx, 1);
    w.open_pool(0, cx);
    w.click(0, "row", "kick", cx);
    w.click(0, "button", RENAME, cx);
    assert_eq!(w.sheet(0, cx).as_deref(), Some("Rename Media"));
    assert!(w.has_text(0, "A new name for \u{201C}kick\u{201D}:", cx));
    assert_eq!(w.field(0, "Media name", cx).as_deref(), Some("kick"));
    assert!(w.find(0, "button", "Cancel", cx).is_some());
    assert!(w.find(0, "button", "Rename", cx).is_some());
    // Esc sends nothing.
    w.docs[0].fake.clear_calls();
    w.keys(0, "escape", cx);
    assert_eq!(w.sheet(0, cx), None);
    assert!(calls_with(&w.docs[0].fake, "rename_media").is_empty());
    // The same name sends nothing.
    w.click(0, "button", RENAME, cx);
    w.keys(0, "enter", cx);
    assert_eq!(w.sheet(0, cx), None);
    assert!(calls_with(&w.docs[0].fake, "rename_media").is_empty());
    // A new name does, through Return.
    w.click(0, "button", RENAME, cx);
    w.type_text(0, "Kick 2", cx);
    w.keys(0, "enter", cx);
    assert_eq!(w.sheet(0, cx), None);
    assert_eq!(
        calls_with(&w.docs[0].fake, "rename_media"),
        ["rename_media(3,Kick 2)"]
    );
}

#[gpui::test]
fn rename_refuses_a_name_with_a_control_character(cx: &mut TestAppContext) {
    let w = world(cx, 1);
    w.open_pool(0, cx);
    w.click(0, "row", "kick", cx);
    w.click(0, "button", RENAME, cx);
    w.type_text(0, "Ki\u{200B}ck", cx);
    w.keys(0, "enter", cx);
    assert!(calls_with(&w.docs[0].fake, "rename_media").is_empty());
    assert_eq!(
        w.status(0, cx).as_deref(),
        Some(vizdaw_app::media_pool::BAD_NAME)
    );
}

#[gpui::test]
fn delete_asks_first_when_regions_use_the_item(cx: &mut TestAppContext) {
    let w = world(cx, 1);
    w.open_pool(0, cx);
    w.click(0, "row", "kick", cx);
    w.click(0, "button", PoolLabels::DELETE, cx);
    assert_eq!(w.sheet(0, cx).as_deref(), Some("Delete Media"));
    assert!(w.has_text(0, "Song \u{203A} Chords, bar 1", cx));
    assert!(w.has_text(0, "Song \u{203A} Chords, bar 2", cx));
    // Cancel removes nothing.
    w.docs[0].fake.clear_calls();
    w.click(0, "button", "Cancel", cx);
    assert_eq!(w.sheet(0, cx), None);
    assert!(calls_with(&w.docs[0].fake, "remove_media").is_empty());
    // Esc is Cancel, and so is Return.
    w.click(0, "button", PoolLabels::DELETE, cx);
    w.keys(0, "escape", cx);
    w.click(0, "button", PoolLabels::DELETE, cx);
    w.keys(0, "enter", cx);
    assert_eq!(w.sheet(0, cx), None);
    assert!(calls_with(&w.docs[0].fake, "remove_media").is_empty());
    // Delete removes, and drops the item from the selection.
    w.click(0, "button", PoolLabels::DELETE, cx);
    w.click(0, "button", PoolLabels::DELETE, cx);
    assert_eq!(w.sheet(0, cx), None);
    assert_eq!(
        calls_with(&w.docs[0].fake, "remove_media"),
        ["remove_media(3)"]
    );
    assert!(!w.selection(0, cx).contains(&3));
    assert!(w.find(0, "row", "kick", cx).is_none());
}

#[gpui::test]
fn delete_removes_an_unused_item_at_once(cx: &mut TestAppContext) {
    let w = world(cx, 1);
    w.open_pool(0, cx);
    w.click(0, "row", "spare", cx);
    w.docs[0].fake.clear_calls();
    w.click(0, "button", PoolLabels::DELETE, cx);
    assert_eq!(w.sheet(0, cx), None);
    assert_eq!(
        calls_with(&w.docs[0].fake, "remove_media"),
        ["remove_media(4)"]
    );
    assert!(w.selection(0, cx).is_empty());
}

#[gpui::test]
fn the_menu_and_the_key_delete_as_the_button_does(cx: &mut TestAppContext) {
    let w = world(cx, 1);
    w.open_pool(0, cx);
    // The row menu: Rename… and Delete are enabled for a single selection.
    w.right_press(0, "kick", cx);
    w.click(0, "menuitem", PoolLabels::DELETE, cx);
    assert_eq!(w.sheet(0, cx).as_deref(), Some("Delete Media"));
    w.keys(0, "escape", cx);
    w.right_press(0, "kick", cx);
    w.click(0, "menuitem", RENAME, cx);
    assert_eq!(w.sheet(0, cx).as_deref(), Some("Rename Media"));
    w.keys(0, "escape", cx);
    // The key asks the same question; a bare Backspace inside the rename
    // field edits the name and deletes nothing.
    w.keys(0, "backspace", cx);
    assert_eq!(w.sheet(0, cx).as_deref(), Some("Delete Media"));
    w.keys(0, "escape", cx);
    w.click(0, "button", RENAME, cx);
    w.keys(0, "backspace", cx);
    assert_eq!(w.sheet(0, cx).as_deref(), Some("Rename Media"));
    assert_eq!(w.field(0, "Media name", cx).as_deref(), Some(""));
    w.keys(0, "escape", cx);
    // An unused item goes at once, by key too.
    w.click(0, "row", "spare", cx);
    w.docs[0].fake.clear_calls();
    w.keys(0, "delete", cx);
    assert_eq!(
        calls_with(&w.docs[0].fake, "remove_media"),
        ["remove_media(4)"]
    );
    // Nothing selected, or several: the key does nothing.
    w.docs[0].fake.clear_calls();
    w.keys(0, "backspace", cx);
    assert!(calls_with(&w.docs[0].fake, "remove_media").is_empty());
}

#[gpui::test]
fn the_copies_offer_after_compact(cx: &mut TestAppContext) {
    let w = world(cx, 1);
    w.docs[0]
        .fake
        .set_copies(vec![copy("first", 1_200_000), copy("second", 3_400_000)]);
    w.docs[0]
        .fake
        .set_remove_problems(vec!["second was kept: it is in use.".into()]);
    w.open_pool(0, cx);
    w.click(0, "button", PoolLabels::COMPACT, cx);
    assert_eq!(
        w.sheet(0, cx).as_deref(),
        Some("Remove Old Co-Producer Copies?")
    );
    assert!(w.has_text(0, "This song also keeps 2 copies", cx));
    let first = w.get(0, "checkbox", "first, about 1.2 MB", cx);
    let second = w.get(0, "checkbox", "second, about 3.4 MB", cx);
    assert!(!first.selected && !second.selected);
    assert!(w.find(0, "list", "Old Co-Producer copies", cx).is_some());
    assert!(!w.get(0, "button", "Remove Selected", cx).enabled);
    // Keep All removes nothing.
    w.docs[0].fake.clear_calls();
    w.click(0, "button", "Keep All", cx);
    assert_eq!(w.sheet(0, cx), None);
    assert!(calls_with(&w.docs[0].fake, "remove_co_producer_copies").is_empty());
    // Again: Esc is Keep All too; tick the second, and remove it.
    w.click(0, "button", PoolLabels::COMPACT, cx);
    w.keys(0, "escape", cx);
    assert_eq!(w.sheet(0, cx), None);
    w.click(0, "button", PoolLabels::COMPACT, cx);
    w.click(0, "checkbox", "second, about 3.4 MB", cx);
    assert!(w.get(0, "checkbox", "second, about 3.4 MB", cx).selected);
    assert!(!w.get(0, "checkbox", "first, about 1.2 MB", cx).selected);
    assert!(w.get(0, "button", "Remove Selected", cx).enabled);
    w.click(0, "button", "Remove Selected", cx);
    assert_eq!(w.sheet(0, cx), None);
    assert_eq!(
        calls_with(&w.docs[0].fake, "remove_co_producer_copies"),
        ["remove_co_producer_copies([second])"]
    );
    // The problem line shows until Dismiss.
    assert!(w.has_text(0, "second was kept: it is in use.", cx));
    w.click(0, "button", PoolLabels::DISMISS_LABEL, cx);
    assert!(!w.has_text(0, "second was kept", cx));
}

#[gpui::test]
fn the_rename_sheet_keeps_its_window(cx: &mut TestAppContext) {
    let w = world(cx, 2);
    w.open_pool(0, cx);
    w.click(0, "row", "kick", cx);
    w.click(0, "button", RENAME, cx);
    assert_eq!(w.sheet(0, cx).as_deref(), Some("Rename Media"));
    // B's document window comes forward; the sheet is still A's.
    w.activate_doc(1, cx);
    w.docs[0].fake.clear_calls();
    w.docs[1].fake.clear_calls();
    w.type_text(0, "Kick 2", cx);
    w.keys(0, "enter", cx);
    assert_eq!(
        calls_with(&w.docs[0].fake, "rename_media"),
        ["rename_media(3,Kick 2)"]
    );
    assert!(calls_with(&w.docs[1].fake, "rename_media").is_empty());
}

#[gpui::test]
fn the_delete_question_keeps_its_window(cx: &mut TestAppContext) {
    let w = world(cx, 2);
    w.open_pool(0, cx);
    w.click(0, "row", "kick", cx);
    w.click(0, "button", PoolLabels::DELETE, cx);
    w.activate_doc(1, cx);
    w.docs[0].fake.clear_calls();
    w.docs[1].fake.clear_calls();
    w.click(0, "button", PoolLabels::DELETE, cx);
    assert_eq!(
        calls_with(&w.docs[0].fake, "remove_media"),
        ["remove_media(3)"]
    );
    assert!(calls_with(&w.docs[1].fake, "remove_media").is_empty());
}

#[gpui::test]
fn delete_reads_its_users_again_at_the_answer(cx: &mut TestAppContext) {
    let w = world(cx, 1);
    w.open_pool(0, cx);
    w.click(0, "row", "kick", cx);
    w.click(0, "button", PoolLabels::DELETE, cx);
    // Between the question and the answer a region goes (or is added).
    let user = |event: u64| MediaUseRow {
        seq: 3,
        lane: 31,
        event,
        tick: 0,
        sequence: "Song".into(),
        lane_name: "Chords".into(),
    };
    w.docs[0]
        .fake
        .set_media_users(3, vec![user(9), user(10), user(11)]);
    w.docs[0].fake.clear_calls();
    w.click(0, "button", PoolLabels::DELETE, cx);
    assert!(calls_with(&w.docs[0].fake, "remove_media").is_empty());
    assert_eq!(
        w.status(0, cx).as_deref(),
        Some(users_changed("kick").as_str())
    );
    assert!(w.find(0, "row", "kick", cx).is_some());
}

#[gpui::test]
fn the_pool_window_closes_with_its_document(cx: &mut TestAppContext) {
    let w = world(cx, 2);
    w.open_pool(0, cx);
    w.open_pool(1, cx);
    let doc = w.docs[0].id;
    w.app.update(cx, |a, cx| {
        a.close_document(doc);
        cx.notify();
    });
    cx.run_until_parked();
    assert!(w.pool(0, cx).is_none());
    assert!(w.pool(1, cx).is_some());
    let pools = w.app.read_with(cx, |a, _| {
        a.windows()
            .iter()
            .filter(|x| x.kind == WindowKind::MediaPool)
            .count()
    });
    assert_eq!(pools, 1);
}

#[gpui::test]
fn a_question_open_at_close_does_nothing(cx: &mut TestAppContext) {
    let w = world(cx, 2);
    w.open_pool(0, cx);
    w.click(0, "row", "kick", cx);
    w.click(0, "button", PoolLabels::DELETE, cx);
    assert_eq!(w.sheet(0, cx).as_deref(), Some("Delete Media"));
    w.docs[0].fake.clear_calls();
    w.docs[1].fake.clear_calls();
    let doc = w.docs[0].id;
    w.app.update(cx, |a, cx| {
        a.close_document(doc);
        cx.notify();
    });
    cx.run_until_parked();
    assert!(w.pool(0, cx).is_none());
    // Closing the document closes its session, and that is all that
    // reaches either fake.
    assert_eq!(w.docs[0].fake.calls(), ["close"]);
    assert_eq!(w.docs[1].fake.calls(), Vec::<String>::new());
}

/// Delete's guard: a used item whose users cannot be read is not removed
/// without asking, and nothing shows.
#[gpui::test]
fn delete_does_nothing_when_the_users_cannot_be_read(cx: &mut TestAppContext) {
    let w = world(cx, 1);
    w.open_pool(0, cx);
    w.click(0, "row", "kick", cx);
    w.docs[0].fake.set_call_error(
        "media_users",
        Some(vizdaw_ffi::VizError::Model {
            message: "gone".into(),
        }),
    );
    w.docs[0].fake.clear_calls();
    w.click(0, "button", PoolLabels::DELETE, cx);
    assert!(calls_with(&w.docs[0].fake, "remove_media").is_empty());
    assert_eq!(w.sheet(0, cx), None);
    assert!(w.find(0, "row", "kick", cx).is_some());
    // The status says why.
    assert_eq!(
        w.status(0, cx).as_deref(),
        Some("The regions using \u{201C}kick\u{201D} could not be read: gone.")
    );
}

/// The final review's fix 1: the rows still say kick is used (they are
/// read once per media version, and a region edit does not move it), but
/// its regions went. Delete reads the users now and removes it at once,
/// as Swift's `delete` did (`S/MediaPoolWindow.swift:196-201`).
#[gpui::test]
fn delete_removes_an_item_whose_regions_went_without_asking(cx: &mut TestAppContext) {
    let w = world(cx, 1);
    w.open_pool(0, cx);
    assert!(w.find(0, "row", "kick", cx).is_some());
    let uses = w
        .pool(0, cx)
        .unwrap()
        .read_with(cx, |v, _| {
            v.state().rows.iter().find(|r| r.id == 3).map(|r| r.uses)
        })
        .unwrap();
    assert_eq!(uses, Some(2));
    w.click(0, "row", "kick", cx);
    w.docs[0].fake.set_media_users(3, vec![]);
    w.docs[0].fake.clear_calls();
    w.click(0, "button", PoolLabels::DELETE, cx);
    assert_eq!(w.sheet(0, cx), None);
    assert_eq!(
        calls_with(&w.docs[0].fake, "remove_media"),
        ["remove_media(3)"]
    );
    assert!(!w.selection(0, cx).contains(&3));
}
