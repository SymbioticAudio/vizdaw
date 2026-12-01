//! The right pane's Media Pool view (slice 10j Task 5; Swift
//! `MediaPoolView(compact: true)`, `S/MediaPoolWindow.swift:62-68,121-127,
//! 152-166`): the compact table over an "Actions" menu, its sheets on the
//! document window that holds the pane, each pane acting on its own
//! document, and nothing read while the view is not showing. Driven through
//! GPUI's test platform with the scripted session's `media_fake()`.

use std::sync::Arc;

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, WindowHandle};
use vizdaw_app::DocId;
use vizdaw_app::DocumentStore;
use vizdaw_app::testing::{FakeCore, FakeSession, media_fake};
use vizdaw_gpui::media_pool::PoolLabels;
use vizdaw_gpui::registry::Element;
use vizdaw_gpui::{AppState, DocumentWindow, RunCommand};

const RIGHT: &str = "Right Pane";
const ACTIONS_MENU: [&str; 8] = [
    "Select Regions",
    "Select Unused",
    "Compact (Remove Unused Items)",
    "Rename\u{2026}",
    "Relink\u{2026}",
    PoolLabels::REVEAL,
    "Import\u{2026}",
    "Delete",
];

struct Doc {
    fake: Arc<FakeSession>,
    window: WindowHandle<DocumentWindow>,
    id: DocId,
}

struct World {
    app: Entity<AppState>,
    docs: Vec<Doc>,
}

/// `n` documents over `media_fake`s, the last key, each with its Relink
/// sheet left offline.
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
        let mut vcx = VisualTestContext::from_window(window.into(), cx);
        vcx.run_until_parked();
        vcx.simulate_keystrokes("escape");
        vcx.run_until_parked();
        docs.push(Doc { fake, window, id });
    }
    World { app, docs }
}

impl World {
    fn cx(&self, i: usize, cx: &TestAppContext) -> VisualTestContext {
        VisualTestContext::from_window(self.docs[i].window.into(), cx)
    }

    fn elements(&self, i: usize, cx: &TestAppContext) -> Vec<Element> {
        let mut vcx = self.cx(i, cx);
        vcx.run_until_parked();
        vcx.update(|w, _| w.refresh());
        vcx.run_until_parked();
        self.docs[i]
            .window
            .read_with(cx, |v, _| v.registry().borrow().elements().to_vec())
            .unwrap()
    }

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
        let at = self.get(i, role, label, cx).bounds.center();
        let mut vcx = self.cx(i, cx);
        vcx.simulate_click(at, Modifiers::none());
        vcx.run_until_parked();
    }

    /// Shows the right pane with `view` (its picker's item) in document `i`.
    fn right_pane(&self, i: usize, view: &str, cx: &TestAppContext) {
        let shown = self
            .find(i, "button", RIGHT, cx)
            .is_some_and(|e| !matches!(e.value.as_deref(), Some("on" | "off")));
        if !shown {
            let mut vcx = self.cx(i, cx);
            vcx.dispatch_action(RunCommand::new("ui.toggle_right"));
            vcx.run_until_parked();
        }
        let picker = self
            .elements(i, cx)
            .into_iter()
            .find(|e| {
                e.role == "button"
                    && e.label == RIGHT
                    && !matches!(e.value.as_deref(), Some("on" | "off"))
            })
            .expect("the right pane's picker");
        let mut vcx = self.cx(i, cx);
        vcx.simulate_click(picker.bounds.center(), Modifiers::none());
        vcx.run_until_parked();
        self.click(i, "menuitem", view, cx);
    }

    fn menu_items(&self, i: usize, cx: &TestAppContext) -> Vec<String> {
        self.elements(i, cx)
            .into_iter()
            .filter(|e| e.role == "menuitem")
            .map(|e| e.label)
            .collect()
    }

    fn sheet(&self, i: usize, cx: &TestAppContext) -> Option<String> {
        self.docs[i]
            .window
            .read_with(cx, |v, _| v.sheet_label())
            .unwrap()
    }
}

fn count(f: &FakeSession, call: &str) -> usize {
    f.calls().iter().filter(|c| c.as_str() == call).count()
}

#[gpui::test]
fn the_right_pane_shows_the_compact_pool(cx: &mut TestAppContext) {
    let w = world(cx, 1);
    w.right_pane(0, "Media Pool", cx);
    for name in ["kick", "spare", "pad"] {
        w.get(0, "row", name, cx);
    }
    // Three cells each: Name, Duration, Offline.
    for title in ["Name", "Duration", "Offline"] {
        w.get(0, "header", title, cx);
    }
    for title in ["Channels", "Origin", "Uses", "Used"] {
        assert!(w.find(0, "header", title, cx).is_none(), "{title}");
    }
    assert!(w.find(0, "group", "Media items", cx).is_some());
    assert!(w.find(0, "button", "Actions", cx).is_some());
    // The offline item says so.
    assert!(
        w.elements(0, cx)
            .iter()
            .any(|e| e.role == "text" && e.label.starts_with("Offline: "))
    );
    // No note says the view comes later.
    assert!(
        w.find(0, "text", "Media Pool comes in a later version.", cx)
            .is_none()
    );
}

#[gpui::test]
fn the_actions_menu_lists_the_pools_actions(cx: &mut TestAppContext) {
    let w = world(cx, 1);
    w.right_pane(0, "Media Pool", cx);
    w.click(0, "button", "Actions", cx);
    let items = w.menu_items(0, cx);
    assert_eq!(items, ACTIONS_MENU);
    // Nothing selected: the item actions are off; the pool's are on.
    for (title, on) in [
        ("Select Regions", false),
        ("Select Unused", true),
        ("Compact (Remove Unused Items)", true),
        ("Rename\u{2026}", false),
        ("Relink\u{2026}", false),
        (PoolLabels::REVEAL, false),
        ("Import\u{2026}", true),
        ("Delete", false),
    ] {
        assert_eq!(w.get(0, "menuitem", title, cx).enabled, on, "{title}");
    }
    w.click(0, "menuitem", "Compact (Remove Unused Items)", cx);
    assert_eq!(count(&w.docs[0].fake, "compact_media"), 1);
    assert!(w.menu_items(0, cx).is_empty(), "the menu closes");
    // A selected item turns its actions on.
    w.click(0, "row", "kick", cx);
    w.click(0, "button", "Actions", cx);
    for title in ["Select Regions", "Rename\u{2026}", "Delete"] {
        assert!(w.get(0, "menuitem", title, cx).enabled, "{title}");
    }
}

#[gpui::test]
fn rename_from_the_pane_uses_the_document_windows_sheet(cx: &mut TestAppContext) {
    let w = world(cx, 1);
    w.right_pane(0, "Media Pool", cx);
    w.click(0, "row", "kick", cx);
    w.click(0, "button", "Actions", cx);
    w.click(0, "menuitem", "Rename\u{2026}", cx);
    assert_eq!(w.sheet(0, cx).as_deref(), Some("Rename Media"));
    let mut vcx = w.cx(0, cx);
    vcx.simulate_input("Kick 2");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(w.sheet(0, cx), None);
    assert!(
        w.docs[0]
            .fake
            .calls()
            .contains(&"rename_media(3,Kick 2)".to_owned())
    );
    assert!(w.find(0, "row", "Kick 2", cx).is_some());
}

#[gpui::test]
fn the_pane_acts_on_its_own_document(cx: &mut TestAppContext) {
    let w = world(cx, 2);
    for i in 0..2 {
        w.right_pane(i, "Media Pool", cx);
    }
    // B (the second) is key; A's pane acts on A.
    w.click(0, "button", "Actions", cx);
    w.click(0, "menuitem", "Compact (Remove Unused Items)", cx);
    assert_eq!(count(&w.docs[0].fake, "compact_media"), 1);
    assert_eq!(count(&w.docs[1].fake, "compact_media"), 0);
    // And A's Rename sheet shows on A's window only.
    w.click(0, "row", "kick", cx);
    w.click(0, "button", "Actions", cx);
    w.click(0, "menuitem", "Rename\u{2026}", cx);
    assert_eq!(w.sheet(0, cx).as_deref(), Some("Rename Media"));
    assert_eq!(w.sheet(1, cx), None);
    // Each pane keeps its own selection.
    assert!(
        !w.get(1, "row", "kick", cx).selected,
        "B's selection is its own"
    );
}

/// The media version the pane's rows were read at, and the document's.
fn versions(w: &World, cx: &TestAppContext) -> (Option<u64>, u64) {
    let pane = w.docs[0]
        .window
        .read_with(cx, |v, _| v.media_pool_pane().clone())
        .unwrap();
    let held = pane.read_with(cx, |p, _| p.state().version);
    let now = w.app.read_with(cx, |a, _| {
        a.store.document(w.docs[0].id).unwrap().media_version()
    });
    (held, now)
}

#[gpui::test]
fn a_hidden_pane_reads_nothing(cx: &mut TestAppContext) {
    let w = world(cx, 1);
    // Not shown yet: nothing read. Shown, it reads once.
    assert_eq!(versions(&w, cx).0, None);
    w.right_pane(0, "Media Pool", cx);
    let (held, now) = versions(&w, cx);
    assert_eq!(held, Some(now));
    w.right_pane(0, "Markers", cx);
    cx.run_until_parked();
    // A bump while the view is not showing: the pane's rows stay as they
    // were, however often the window draws.
    w.app.update(cx, |a, cx| {
        a.store.with_document(w.docs[0].id, |d, _| {
            assert!(vizdaw_app::media_pool::compact(d));
        });
        cx.notify();
    });
    cx.run_until_parked();
    for _ in 0..3 {
        let mut vcx = w.cx(0, cx);
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
    }
    let (hidden, moved) = versions(&w, cx);
    assert_eq!(hidden, held, "a hidden pane reads nothing");
    assert_ne!(Some(moved), hidden, "the media version moved");
    // Showing the view reads it once, then holds.
    w.right_pane(0, "Media Pool", cx);
    w.get(0, "row", "kick", cx);
    assert!(
        w.find(0, "row", "spare", cx).is_none(),
        "the compacted pool"
    );
    assert_eq!(versions(&w, cx), (Some(moved), moved));
    let reads = w.docs[0].fake.media_reads();
    for _ in 0..3 {
        let mut vcx = w.cx(0, cx);
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
    }
    assert_eq!(w.docs[0].fake.media_reads(), reads);
}

#[gpui::test]
fn delete_from_the_pane_asks_on_the_document_window(cx: &mut TestAppContext) {
    let w = world(cx, 1);
    w.right_pane(0, "Media Pool", cx);
    // An item regions use: the question shows on the document window.
    w.click(0, "row", "kick", cx);
    w.click(0, "button", "Actions", cx);
    w.click(0, "menuitem", "Delete", cx);
    assert_eq!(w.sheet(0, cx).as_deref(), Some("Delete Media"));
    w.click(0, "button", "Cancel", cx);
    assert_eq!(count(&w.docs[0].fake, "remove_media(3)"), 0);
    // An unused one goes at once.
    w.click(0, "row", "spare", cx);
    w.click(0, "button", "Actions", cx);
    w.click(0, "menuitem", "Delete", cx);
    assert_eq!(w.sheet(0, cx), None);
    assert_eq!(count(&w.docs[0].fake, "remove_media(4)"), 1);
}
