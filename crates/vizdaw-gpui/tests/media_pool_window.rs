//! The Media Pool window (slice 10j Task 3; Swift `MediaPoolWindow`,
//! `S/MediaPoolWindow.swift`): Window › Media Pool opens one window per
//! document, its table and buttons act on its own document, it reads the
//! session once per media version, and it closes with its document.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use futures::channel::oneshot;
use gpui::{
    AnyWindowHandle, App, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, TestAppContext,
    VisualTestContext, WindowHandle,
};
use vizdaw_app::DocId;
use vizdaw_app::DocumentStore;
use vizdaw_app::panels::PanelSpec;
use vizdaw_app::plugin_manager::{REVEAL, Revealer};
use vizdaw_app::relink::HELD_HELP;
use vizdaw_app::testing::{FakeCore, FakeSession, JobRequest, JobScript, four_four, media_fake};
use vizdaw_gpui::app_state::media_pool_title;
use vizdaw_gpui::file_panels::{Chosen, PanelBackend, PanelPlace, set_backend};
use vizdaw_gpui::media_pool::PoolLabels;
use vizdaw_gpui::media_pool::window::MediaPoolWindow;
use vizdaw_gpui::menus::RunCommand;
use vizdaw_gpui::registry::Element;
use vizdaw_gpui::{AppState, DocumentWindow, WindowKind};

#[derive(Default)]
struct FakePanels {
    shown: RefCell<Vec<(&'static str, PanelPlace, oneshot::Sender<Chosen>)>>,
}

impl PanelBackend for FakePanels {
    fn show(
        &self,
        spec: &PanelSpec,
        place: &PanelPlace,
        _: Option<AnyWindowHandle>,
        done: oneshot::Sender<Chosen>,
        _: &mut App,
    ) {
        self.shown
            .borrow_mut()
            .push((spec.row, place.clone(), done));
    }
}

impl FakePanels {
    fn rows(&self) -> Vec<&'static str> {
        self.shown.borrow().iter().map(|(r, _, _)| *r).collect()
    }

    fn place(&self, i: usize) -> PanelPlace {
        self.shown.borrow()[i].1.clone()
    }

    fn answer(&self, paths: &[&str]) {
        let (_, _, done) = self.shown.borrow_mut().remove(0);
        done.send(Ok(Some(paths.iter().map(PathBuf::from).collect())))
            .unwrap();
    }
}

#[derive(Default)]
struct Seen(Mutex<Vec<String>>);

impl Revealer for Seen {
    fn reveal(&self, path: &str) {
        self.0.lock().unwrap().push(path.to_owned());
    }
}

struct Doc {
    fake: Arc<FakeSession>,
    window: WindowHandle<DocumentWindow>,
    id: DocId,
}

struct World {
    app: gpui::Entity<AppState>,
    docs: Vec<Doc>,
    panels: Rc<FakePanels>,
    seen: Arc<Seen>,
}

/// `n` documents over `media_fake`s, opened in order (the last is key),
/// each with its Relink sheet left offline.
fn world(cx: &mut TestAppContext, n: usize) -> World {
    let fakes: Vec<Arc<FakeSession>> = (0..n).map(|_| Arc::new(media_fake())).collect();
    let core = Arc::new(FakeCore::new());
    for f in &fakes {
        // A tempo to tap.
        f.set_info(3, four_four(3));
        core.hand_out("new_demo", f.clone());
    }
    let store = DocumentStore::with_core(core);
    let panels = Rc::new(FakePanels::default());
    let backend: Rc<dyn PanelBackend> = panels.clone();
    let seen = Arc::new(Seen::default());
    let revealer: Arc<dyn Revealer> = seen.clone();
    let (app, windows) = cx.update(|cx| {
        let app = vizdaw_gpui::install(store, cx);
        set_backend(backend, cx);
        app.update(cx, |a, _| a.plugin_revealer = revealer);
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
    World {
        app,
        docs,
        panels,
        seen,
    }
}

impl World {
    fn doc_cx(&self, i: usize, cx: &TestAppContext) -> VisualTestContext {
        VisualTestContext::from_window(self.docs[i].window.into(), cx)
    }

    /// Window › Media Pool in document `i`'s window.
    fn open_pool(&self, i: usize, cx: &mut TestAppContext) {
        let mut vcx = self.doc_cx(i, cx);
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

    /// What the pool of document `i` drew, after a frame.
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

    fn find(&self, i: usize, role: &str, label: &str, cx: &TestAppContext) -> Option<Element> {
        self.elements(i, cx)
            .into_iter()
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

    fn click_with(&self, i: usize, role: &str, label: &str, mods: Modifiers, cx: &TestAppContext) {
        let e = self.get(i, role, label, cx);
        let mut vcx = self.pool_cx(i, cx);
        vcx.simulate_click(e.bounds.center(), mods);
        vcx.run_until_parked();
    }

    fn click(&self, i: usize, role: &str, label: &str, cx: &TestAppContext) {
        self.click_with(i, role, label, Modifiers::none(), cx);
    }

    fn press(
        &self,
        i: usize,
        role: &str,
        label: &str,
        button: MouseButton,
        count: usize,
        cx: &TestAppContext,
    ) {
        let at = self.get(i, role, label, cx).bounds.center();
        let mut vcx = self.pool_cx(i, cx);
        vcx.simulate_event(MouseDownEvent {
            button,
            position: at,
            modifiers: Modifiers::none(),
            click_count: count,
            first_mouse: false,
        });
        vcx.simulate_event(MouseUpEvent {
            button,
            position: at,
            modifiers: Modifiers::none(),
            click_count: count,
        });
        vcx.run_until_parked();
    }

    fn selected_rows(&self, i: usize, cx: &TestAppContext) -> Vec<String> {
        self.elements(i, cx)
            .into_iter()
            .filter(|e| e.role == "row" && e.selected)
            .map(|e| e.label)
            .collect()
    }

    fn windows_of_pool(&self, cx: &TestAppContext) -> usize {
        self.app.read_with(cx, |a, _| {
            a.windows()
                .iter()
                .filter(|w| w.kind == WindowKind::MediaPool)
                .count()
        })
    }
}

fn count(f: &FakeSession, call: &str) -> usize {
    f.calls().iter().filter(|c| *c == call).count()
}

#[gpui::test]
fn window_media_pool_opens_one_window(cx: &mut TestAppContext) {
    let w = world(cx, 1);
    assert_eq!(w.windows_of_pool(cx), 0);
    w.open_pool(0, cx);
    assert_eq!(w.windows_of_pool(cx), 1);
    let first = w.pool(0, cx).unwrap().window_id();
    // Its title: "Media Pool — <title>" with U+2014.
    let (entry_title, expected) = w.app.read_with(cx, |a, _| {
        let entry = a.media_pool_of(w.docs[0].id).unwrap();
        (
            a.window_title(entry),
            a.store.document(w.docs[0].id).map(media_pool_title),
        )
    });
    assert_eq!(entry_title, expected);
    let title = entry_title.unwrap();
    assert!(title.starts_with("Media Pool \u{2014} "), "{title}");
    // It is a normal window, not the document's.
    assert_eq!(cx.windows().len(), 2);
    // Again from the document window: no second one, and it comes forward.
    let mut vcx = w.doc_cx(0, cx);
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    w.open_pool(0, cx);
    assert_eq!(w.windows_of_pool(cx), 1);
    assert_eq!(cx.windows().len(), 2);
    assert_eq!(w.pool(0, cx).unwrap().window_id(), first);
    let (key, token) = w.app.read_with(cx, |a, _| {
        (
            a.store.key_window(),
            a.media_pool_of(w.docs[0].id).unwrap().token,
        )
    });
    assert_eq!(key, Some((w.docs[0].id, token)));
    // Its least size.
    let size = w.pool_cx(0, cx).update(|w, _| w.viewport_size());
    assert!(f32::from(size.width) >= 620. && f32::from(size.height) >= 280.);
}

#[gpui::test]
fn the_pool_window_closes_with_its_document(cx: &mut TestAppContext) {
    let w = world(cx, 1);
    w.open_pool(0, cx);
    assert!(w.pool(0, cx).is_some());
    let doc = w.docs[0].id;
    w.app.update(cx, |a, cx| {
        a.close_document(doc);
        cx.notify();
    });
    cx.run_until_parked();
    assert_eq!(w.windows_of_pool(cx), 0);
    // Only the document window's own is left, and it is the closing one.
    let pools = cx
        .update(|cx| cx.windows())
        .into_iter()
        .filter(|h| h.downcast::<MediaPoolWindow>().is_some())
        .count();
    assert_eq!(pools, 0);
}

#[gpui::test]
fn the_table_lists_every_column(cx: &mut TestAppContext) {
    let w = world(cx, 1);
    w.open_pool(0, cx);
    for title in PoolLabels::FULL_COLUMNS {
        assert!(w.find(0, "header", title, cx).is_some(), "{title}");
    }
    w.get(0, "group", "Media items", cx);
    let value = |name: &str| w.get(0, "row", name, cx).value;
    assert_eq!(
        value("kick").as_deref(),
        Some("0:02.0, Stereo, Imported, 2, 75 %")
    );
    assert_eq!(
        value("spare").as_deref(),
        Some("0:00.1, Mono, Recorded, 0, 0 %")
    );
    assert_eq!(
        value("pad").as_deref(),
        Some("0:02.0, Stereo, Bounced, 0, 0 %")
    );
    w.get(0, "text", "Offline: Changed", cx);
    assert!(w.find(0, "text", "Offline: Missing", cx).is_none());
    // The buttons, with the pool's help on Compact.
    for b in [
        PoolLabels::SELECT_REGIONS,
        PoolLabels::SELECT_UNUSED,
        PoolLabels::COMPACT,
        PoolLabels::RENAME,
        PoolLabels::RELINK,
        PoolLabels::REVEAL,
        PoolLabels::IMPORT,
        PoolLabels::DELETE,
    ] {
        assert!(w.find(0, "button", b, cx).is_some(), "{b}");
    }
    assert_eq!(
        w.get(0, "button", PoolLabels::COMPACT, cx).value.as_deref(),
        Some(PoolLabels::COMPACT_HELP)
    );
    // Nothing is selected: the item buttons are off.
    for b in [
        PoolLabels::SELECT_REGIONS,
        PoolLabels::RELINK,
        PoolLabels::REVEAL,
    ] {
        assert!(!w.get(0, "button", b, cx).enabled, "{b}");
    }
    assert!(w.get(0, "button", PoolLabels::SELECT_UNUSED, cx).enabled);
}

#[gpui::test]
fn click_secondary_and_shift_select(cx: &mut TestAppContext) {
    let w = world(cx, 1);
    w.open_pool(0, cx);
    let secondary = cx.update(|cx| Modifiers::secondary_key(cx));
    w.click(0, "row", "kick", cx);
    assert_eq!(w.selected_rows(0, cx), ["kick"]);
    assert!(w.get(0, "button", PoolLabels::SELECT_REGIONS, cx).enabled);
    w.click_with(0, "row", "pad", Modifiers::shift(), cx);
    assert_eq!(w.selected_rows(0, cx), ["kick", "spare", "pad"]);
    assert!(
        !w.get(0, "button", PoolLabels::SELECT_REGIONS, cx).enabled,
        "several are not one selected item"
    );
    w.click_with(0, "row", "spare", secondary, cx);
    assert_eq!(w.selected_rows(0, cx), ["kick", "pad"]);
    w.click(0, "row", "spare", cx);
    assert_eq!(w.selected_rows(0, cx), ["spare"]);
}

#[gpui::test]
fn select_unused_then_compact(cx: &mut TestAppContext) {
    let w = world(cx, 1);
    w.open_pool(0, cx);
    w.click(0, "button", PoolLabels::SELECT_UNUSED, cx);
    assert_eq!(w.selected_rows(0, cx), ["spare", "pad"]);
    let ids = w
        .pool(0, cx)
        .unwrap()
        .read_with(cx, |v, _| {
            v.state().selection.iter().copied().collect::<Vec<_>>()
        })
        .unwrap();
    assert_eq!(ids, [4, 5]);
    w.docs[0].fake.clear_calls();
    w.click(0, "button", PoolLabels::COMPACT, cx);
    assert_eq!(count(&w.docs[0].fake, "compact_media"), 1);
    // No copies: nothing is offered, and no sheet is up.
    let sheet = w
        .pool(0, cx)
        .unwrap()
        .read_with(cx, |v, _| v.sheet_label())
        .unwrap();
    assert_eq!(sheet, None);
    let doc_sheet = w.docs[0]
        .window
        .read_with(cx, |v, _| v.sheet_label())
        .unwrap();
    assert_eq!(doc_sheet, None);
    // The rows are read again; the gone items leave the selection.
    assert!(w.find(0, "row", "kick", cx).is_some());
    assert!(w.find(0, "row", "spare", cx).is_none());
    assert!(w.selected_rows(0, cx).is_empty());
}

#[gpui::test]
fn select_regions_shows_the_sequence(cx: &mut TestAppContext) {
    let w = world(cx, 1);
    // Another sequence is shown first.
    w.app.update(cx, |a, _| {
        a.store
            .with_document(w.docs[0].id, |d, _| d.select(Some(2)));
    });
    w.open_pool(0, cx);
    w.docs[0].fake.clear_calls();
    w.press(0, "row", "kick", MouseButton::Left, 1, cx);
    assert_eq!(
        count(&w.docs[0].fake, "media_users(3)"),
        0,
        "one click only selects"
    );
    w.press(0, "row", "kick", MouseButton::Left, 2, cx);
    assert_eq!(count(&w.docs[0].fake, "media_users(3)"), 1);
    let (seq, events) = w.app.read_with(cx, |a, _| {
        let d = a.store.document(w.docs[0].id).unwrap();
        (d.selected_seq(), d.selection().events.clone())
    });
    assert_eq!(seq, Some(3));
    assert_eq!(events, [9, 10]);
    // The pool's own selection stays the one row.
    assert_eq!(w.selected_rows(0, cx), ["kick"]);
}

#[gpui::test]
fn relink_is_off_while_a_merge_is_held(cx: &mut TestAppContext) {
    let w = world(cx, 1);
    w.open_pool(0, cx);
    w.click(0, "row", "pad", cx);
    let relink = w.get(0, "button", PoolLabels::RELINK, cx);
    assert!(relink.enabled);
    assert_eq!(relink.value, None);
    w.app.update(cx, |a, cx| {
        a.store
            .with_document(w.docs[0].id, |d, _| d.set_merge_held(true));
        cx.notify();
    });
    cx.run_until_parked();
    let relink = w.get(0, "button", PoolLabels::RELINK, cx);
    assert!(!relink.enabled);
    assert_eq!(relink.value.as_deref(), Some(HELD_HELP));
    w.click(0, "button", PoolLabels::RELINK, cx);
    assert!(
        w.panels.rows().is_empty(),
        "a disabled button shows no panel"
    );
}

#[gpui::test]
fn relink_locates_the_selected_item(cx: &mut TestAppContext) {
    let w = world(cx, 1);
    w.docs[0]
        .fake
        .script_job(JobScript::done().steps(&[0.5]).created(&[5]));
    w.open_pool(0, cx);
    w.click(0, "row", "pad", cx);
    w.click(0, "button", PoolLabels::RELINK, cx);
    assert_eq!(w.panels.rows(), ["5"]);
    assert_eq!(w.panels.place(0).name, "pad");
    w.panels.answer(&["/x/pad.caf"]);
    cx.run_until_parked();
    let started: Vec<JobRequest> = w.docs[0]
        .fake
        .jobs_started()
        .into_iter()
        .map(|j| j.request)
        .collect();
    assert_eq!(
        started,
        [JobRequest::Relink {
            media: 5,
            path: "/x/pad.caf".into()
        }]
    );
}

#[gpui::test]
fn import_brings_files_into_the_pool_only(cx: &mut TestAppContext) {
    let w = world(cx, 1);
    w.docs[0]
        .fake
        .script_job(JobScript::done().steps(&[0.5]).created(&[6]));
    w.open_pool(0, cx);
    w.click(0, "button", PoolLabels::IMPORT, cx);
    assert_eq!(w.panels.rows().len(), 1);
    w.panels.answer(&["/x/a.caf", "/x/b.caf"]);
    cx.run_until_parked();
    let started: Vec<JobRequest> = w.docs[0]
        .fake
        .jobs_started()
        .into_iter()
        .map(|j| j.request)
        .collect();
    assert_eq!(
        started,
        [JobRequest::Import {
            paths: vec!["/x/a.caf".into(), "/x/b.caf".into()],
            target: None
        }]
    );
}

#[gpui::test]
fn reveal_shows_the_file(cx: &mut TestAppContext) {
    let w = world(cx, 1);
    w.open_pool(0, cx);
    assert_eq!(PoolLabels::REVEAL, REVEAL);
    w.click(0, "row", "kick", cx);
    w.docs[0].fake.clear_calls();
    w.click(0, "button", REVEAL, cx);
    assert_eq!(count(&w.docs[0].fake, "media_file(3)"), 1);
    assert_eq!(
        *w.seen.0.lock().unwrap(),
        ["/project.vizdaw/Media/kick.caf"]
    );
}

#[gpui::test]
fn the_row_menu_lists_its_items(cx: &mut TestAppContext) {
    let w = world(cx, 1);
    w.open_pool(0, cx);
    w.press(0, "row", "spare", MouseButton::Right, 1, cx);
    assert_eq!(w.selected_rows(0, cx), ["spare"]);
    let items: Vec<(String, bool)> = w
        .elements(0, cx)
        .into_iter()
        .filter(|e| e.role == "menuitem")
        .map(|e| (e.label, e.enabled))
        .collect();
    let titles: Vec<&str> = items.iter().map(|(t, _)| t.as_str()).collect();
    // Rename… and Delete are on for a single selection (Task 4).
    for (title, enabled) in &items {
        if title == "Delete" || title == "Rename\u{2026}" {
            assert!(enabled, "{title} is enabled");
        }
    }
    assert_eq!(
        titles,
        [
            "Select Regions",
            "Rename\u{2026}",
            "Relink\u{2026}",
            REVEAL,
            "Delete"
        ]
    );
    // The separator sits between Reveal and Delete: a wider gap there than
    // between any two neighbours above.
    let menu = w.elements(0, cx);
    let bounds = |label: &str| {
        menu.iter()
            .find(|e| e.role == "menuitem" && e.label == label)
            .unwrap()
            .bounds
    };
    let gap = |a: &str, b: &str| bounds(b).top() - bounds(a).bottom();
    let above = gap("Select Regions", "Rename\u{2026}");
    assert!(gap(REVEAL, "Delete") > above);
    assert!(gap("Rename\u{2026}", "Relink\u{2026}") <= above);
    assert!(gap("Relink\u{2026}", REVEAL) <= above);
    // Reveal on the row runs on the row, with nothing selected by hand.
    w.docs[0].fake.clear_calls();
    w.click(0, "menuitem", REVEAL, cx);
    assert_eq!(count(&w.docs[0].fake, "media_file(4)"), 1);
    assert!(
        w.find(0, "menuitem", REVEAL, cx).is_none(),
        "the menu closed"
    );
}

#[gpui::test]
fn the_pool_window_acts_on_its_own_document(cx: &mut TestAppContext) {
    let w = world(cx, 2);
    w.open_pool(0, cx);
    // B's document window is activated last.
    let mut b = w.doc_cx(1, cx);
    b.update(|window, _| window.activate_window());
    b.run_until_parked();
    w.docs[0].fake.clear_calls();
    w.docs[1].fake.clear_calls();
    w.click(0, "button", PoolLabels::COMPACT, cx);
    assert_eq!(count(&w.docs[0].fake, "compact_media"), 1);
    assert_eq!(count(&w.docs[1].fake, "compact_media"), 0);
    // Reveal on A's row reads A's file.
    w.click(0, "row", "kick", cx);
    w.click(0, "button", REVEAL, cx);
    assert_eq!(count(&w.docs[0].fake, "media_file(3)"), 1);
    assert_eq!(count(&w.docs[1].fake, "media_file(3)"), 0);
}

#[gpui::test]
fn the_menus_follow_the_pool_window(cx: &mut TestAppContext) {
    let w = world(cx, 2);
    w.open_pool(0, cx);
    // An edit through A's pool gives A an undo step.
    w.click(0, "button", PoolLabels::COMPACT, cx);
    w.docs[0].fake.clear_calls();
    w.docs[1].fake.clear_calls();
    // B's window is key, then A's pool: Edit › Undo (⌘Z) is A's.
    let mut b = w.doc_cx(1, cx);
    b.update(|window, _| window.activate_window());
    b.run_until_parked();
    let mut pool = w.pool_cx(0, cx);
    pool.update(|window, _| window.activate_window());
    pool.run_until_parked();
    pool.simulate_keystrokes("secondary-z");
    pool.run_until_parked();
    assert_eq!(count(&w.docs[0].fake, "undo"), 1);
    assert_eq!(count(&w.docs[1].fake, "undo"), 0);
    // And the menu command itself.
    w.docs[0].fake.clear_calls();
    pool.dispatch_action(RunCommand::new("edit.undo"));
    pool.run_until_parked();
    assert_eq!(count(&w.docs[0].fake, "undo"), 1);
    assert_eq!(count(&w.docs[1].fake, "undo"), 0);
}

#[gpui::test]
fn a_steady_pool_reads_nothing(cx: &mut TestAppContext) {
    let w = world(cx, 1);
    w.open_pool(0, cx);
    w.get(0, "row", "kick", cx);
    cx.run_until_parked();
    let reads = w.docs[0].fake.media_reads();
    for _ in 0..3 {
        let mut vcx = w.pool_cx(0, cx);
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        let mut d = w.doc_cx(0, cx);
        d.update(|window, _| window.refresh());
        d.run_until_parked();
    }
    assert_eq!(w.docs[0].fake.media_reads(), reads);
    // A rename bumps the version: the rows show the new name after one read.
    w.app.update(cx, |a, cx| {
        a.store.with_document(w.docs[0].id, |d, _| {
            assert!(vizdaw_app::media_pool::rename(d, 3, "Kick 2"));
        });
        cx.notify();
    });
    cx.run_until_parked();
    assert!(w.find(0, "row", "Kick 2", cx).is_some());
    assert!(w.find(0, "row", "kick", cx).is_none());
    assert_eq!(w.docs[0].fake.media_reads(), reads + 1);
    for _ in 0..3 {
        let mut vcx = w.pool_cx(0, cx);
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
    }
    assert_eq!(w.docs[0].fake.media_reads(), reads + 1);
}

/// Tap Tempo's key works from this window, so its Esc does too.
#[gpui::test]
fn escape_in_the_pool_window_drops_taps(cx: &mut TestAppContext) {
    let w = world(cx, 1);
    w.open_pool(0, cx);
    let doc = w.docs[0].id;
    let mut pool = w.pool_cx(0, cx);
    pool.update(|window, _| window.activate_window());
    pool.run_until_parked();
    pool.dispatch_action(RunCommand::new("transport.tap_tempo"));
    pool.run_until_parked();
    let tapping = |cx: &TestAppContext| {
        w.app
            .read_with(cx, |a, _| a.store.document(doc).unwrap().tapping())
    };
    assert!(tapping(cx));
    pool.simulate_keystrokes("escape");
    assert!(!tapping(cx));
}
