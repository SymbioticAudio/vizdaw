//! Torn-off editor windows (Swift `S/EditorWindows.swift`,
//! `S/DetailPane.swift`): a `DocumentWindow` of kind `Editor(id)` with
//! its Editor picker, the target's title, the editor and the status line;
//! opened by ⌥⌘1–⌥⌘4 and the pane's Open in Window, saved with its frame
//! and opened again with the project. Driven through GPUI's test platform
//! with the scripted session.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{Entity, TestAppContext, VisualTestContext, WindowHandle, px, size};
use vizdaw_app::editor::{DetailEditorKind, EditorTarget, TornId};
use vizdaw_app::testing::{FakeSession, demo_fake, drum_fake, roll_fake};
use vizdaw_app::{DocId, DocumentStore};
use vizdaw_gpui::menus::{self, ItemSpec};
use vizdaw_gpui::registry::Element;
use vizdaw_gpui::{AppState, CloseWindow, DocumentWindow, WindowKind, editor_windows};

struct Setup {
    fake: Arc<FakeSession>,
    /// What File › Open opens (its `ui.json` set by the test).
    reopened: Arc<FakeSession>,
    app: Entity<AppState>,
    window: WindowHandle<DocumentWindow>,
    cx: VisualTestContext,
}

fn setup(cx: &mut TestAppContext, fake: FakeSession) -> Setup {
    let fake = Arc::new(fake);
    let shared = fake.clone();
    let reopened = Arc::new(roll_fake());
    let opens = reopened.clone();
    // The first demo is `fake`; any later one a fresh demo.
    let first = AtomicBool::new(true);
    let store = DocumentStore::new(
        Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
        Box::new(move || {
            Ok(if first.swap(false, Ordering::SeqCst) {
                shared.clone()
            } else {
                Arc::new(demo_fake())
            })
        }),
        Box::new(move |_| Ok(opens.clone())),
    );
    let (app, window) = cx.update(|cx| {
        let app = vizdaw_gpui::install(store, cx);
        let window = vizdaw_gpui::new_demo(cx).expect("a demo window");
        (app, window)
    });
    let vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.run_until_parked();
    let mut s = Setup {
        fake,
        reopened,
        app,
        window,
        cx: vcx,
    };
    s.update_model(|d| d.update_layout(|l| l.views.current_mut().bottom.size = 360.));
    s
}

/// The pane's `kind` on Chords (`Lane{3,31}`).
fn pane_on(cx: &mut TestAppContext, fake: FakeSession, lane: u64, kind: DetailEditorKind) -> Setup {
    let mut s = setup(cx, fake);
    s.update_model(|d| d.open_detail(EditorTarget::Lane { seq: 3, lane }, Some(kind)));
    s
}

fn roll_pane(cx: &mut TestAppContext) -> Setup {
    pane_on(cx, roll_fake(), 31, DetailEditorKind::PianoRoll)
}

impl Setup {
    fn doc(&self) -> DocId {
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

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }

    fn kinds(&mut self) -> Vec<WindowKind> {
        self.app.read_with(&self.cx, |a, _| {
            a.windows().iter().map(|w| w.kind).collect()
        })
    }

    /// The editor windows open, in the order they opened.
    fn editors(&mut self) -> Vec<(TornId, WindowHandle<DocumentWindow>)> {
        self.app.read_with(&self.cx, |a, _| {
            a.windows()
                .iter()
                .filter_map(|w| match w.kind {
                    WindowKind::Editor(id) => Some((id, w.document_window()?)),
                    _ => None,
                })
                .collect()
        })
    }

    fn only_editor(&mut self) -> (TornId, WindowHandle<DocumentWindow>) {
        let e = self.editors();
        assert_eq!(e.len(), 1, "one editor window");
        e[0]
    }

    fn title_and_size(
        &mut self,
        h: WindowHandle<DocumentWindow>,
    ) -> (String, gpui::Size<gpui::Pixels>) {
        h.update(&mut self.cx, |v, window, _| {
            (v.title().to_owned(), window.bounds().size)
        })
        .unwrap()
    }

    fn elements_of(&mut self, h: WindowHandle<DocumentWindow>) -> Vec<Element> {
        h.read_with(&self.cx, |v, _| v.registry().borrow().elements().to_vec())
            .unwrap()
    }

    fn has(&mut self, h: WindowHandle<DocumentWindow>, role: &str, label: &str) -> bool {
        self.elements_of(h)
            .iter()
            .any(|e| e.role == role && e.label == label)
    }

    /// The `role` labelled `label` inside the group `group` of `h`.
    fn inside(
        &mut self,
        h: WindowHandle<DocumentWindow>,
        group: &str,
        role: &str,
        label: &str,
    ) -> Option<Element> {
        let all = self.elements_of(h);
        let g = all.iter().find(|e| e.role == "group" && e.label == group)?;
        all.iter()
            .find(|e| {
                e.path.len() > g.path.len()
                    && e.path.starts_with(&g.path)
                    && e.role == role
                    && e.label == label
            })
            .cloned()
    }

    fn title(&mut self) -> String {
        self.model(|d| d.snapshot().title.clone())
    }

    fn window_cx(&mut self, h: WindowHandle<DocumentWindow>) -> VisualTestContext {
        VisualTestContext::from_window(h.into(), &self.cx)
    }

    fn click_in(&mut self, h: WindowHandle<DocumentWindow>, e: &Element) {
        let mut wcx = self.window_cx(h);
        wcx.simulate_click(e.bounds.center(), gpui::Modifiers::none());
        wcx.run_until_parked();
        self.cx.run_until_parked();
    }

    /// Saves to a temporary file and answers the `ui.json` written.
    fn saved_layout(&mut self, name: &str) -> String {
        let path = std::env::temp_dir().join(name);
        let doc = self.doc();
        self.app
            .update(&mut self.cx, |a, _| a.save_as(doc, &path))
            .expect("saved");
        self.fake.layout().expect("a stored layout")
    }

    /// Opens the project `reopened` stands for, with `layout` as its
    /// `ui.json`; answers its document.
    fn reopen(&mut self, layout: &str) -> DocId {
        self.reopened.set_layout(Some(layout));
        let h = self
            .cx
            .update(|_, cx| vizdaw_gpui::open_path(Path::new("/tmp/x/Reopened.vizdaw"), cx))
            .expect("opened");
        self.cx.run_until_parked();
        h.read_with(&self.cx, |v, _| v.doc()).unwrap()
    }

    fn editors_of(&mut self, doc: DocId) -> Vec<(TornId, WindowHandle<DocumentWindow>)> {
        self.app.read_with(&self.cx, |a, _| {
            a.windows()
                .iter()
                .filter(|w| w.doc == doc)
                .filter_map(|w| match w.kind {
                    WindowKind::Editor(id) => Some((id, w.document_window()?)),
                    _ => None,
                })
                .collect()
        })
    }
}

#[gpui::test]
fn option_command_1_opens_a_piano_roll_window(cx: &mut TestAppContext) {
    let mut s = roll_pane(cx);
    s.keys("secondary-alt-1");
    let (w, h) = s.only_editor();
    assert_eq!(s.kinds(), [WindowKind::Document, WindowKind::Editor(w)]);
    let title = s.title();
    let (shown, size) = s.title_and_size(h);
    assert_eq!(shown, format!("Piano Roll \u{2014} {title}"));
    assert_eq!(size, gpui::size(px(720.), px(420.)));
    assert!(s.has(h, "group", "Piano Roll"), "the roll draws");
    let segment = s
        .inside(h, editor_windows::EDITOR_PICKER, "button", "Piano Roll")
        .expect("the picker's Piano Roll");
    assert!(segment.selected);
    for other in ["List", "Strip Chart", "Drum Grid"] {
        let e = s
            .inside(h, editor_windows::EDITOR_PICKER, "button", other)
            .unwrap_or_else(|| panic!("no segment {other}"));
        assert!(!e.selected, "{other}");
    }
    assert!(s.has(h, "text", "Song \u{203a} Chords"));
}

#[gpui::test]
fn asking_again_brings_it_forward(cx: &mut TestAppContext) {
    let mut s = roll_pane(cx);
    s.keys("secondary-alt-1");
    let (w, h) = s.only_editor();
    let before = s.kinds().len();
    let doc = s.doc();
    let again =
        s.cx.update(|_, cx| editor_windows::open_editor_window(doc, w, cx));
    s.cx.run_until_parked();
    assert_eq!(again, Some(h));
    assert_eq!(s.kinds().len(), before, "never a second");
}

#[gpui::test]
fn the_bottom_pane_opens_its_editor_in_a_window(cx: &mut TestAppContext) {
    let mut s = roll_pane(cx);
    let all = s.elements_of(s.window);
    let pane = all
        .iter()
        .find(|e| e.role == "group" && e.label == "Bottom Pane")
        .expect("the pane")
        .clone();
    let button = all
        .iter()
        .find(|e| {
            e.path.starts_with(&pane.path)
                && e.role == "button"
                && e.label == editor_windows::OPEN_IN_WINDOW
        })
        .expect("Open in Window")
        .clone();
    s.cx.simulate_click(button.bounds.center(), gpui::Modifiers::none());
    s.cx.run_until_parked();
    let (_, h) = s.only_editor();
    assert!(s.has(h, "group", "Piano Roll"));
    assert_eq!(s.model(|d| d.detail_kind_name()), "none");
}

#[gpui::test]
fn each_editor_draws_in_a_window(cx: &mut TestAppContext) {
    let mut s = roll_pane(cx);
    s.keys("secondary-alt-2");
    s.keys("secondary-alt-3");
    let e = s.editors();
    assert_eq!(e.len(), 2);
    assert!(s.has(e[0].1, "table", "Event List"), "the list");
    assert!(s.has(e[1].1, "group", "Strip Chart"), "the chart");

    let mut d = pane_on(cx, drum_fake(), 40, DetailEditorKind::DrumGrid);
    d.keys("secondary-alt-4");
    let (_, h) = d.only_editor();
    assert!(d.has(h, "group", "Drum Grid"), "the grid");
}

#[gpui::test]
fn the_picker_switches_the_window_editor(cx: &mut TestAppContext) {
    let mut s = roll_pane(cx);
    s.keys("secondary-alt-1");
    let (w, h) = s.only_editor();
    let list = s
        .inside(h, editor_windows::EDITOR_PICKER, "button", "List")
        .expect("the List segment");
    s.click_in(h, &list);
    assert_eq!(
        s.model(|d| d.editor_window(w).map(|x| x.detail.kind)),
        Some(DetailEditorKind::List)
    );
    let title = s.title();
    assert_eq!(s.title_and_size(h).0, format!("List \u{2014} {title}"));
    assert!(s.has(h, "table", "Event List"));
    assert_eq!(
        s.model(|d| d.detail_kind_name()),
        "piano_roll",
        "the pane stays"
    );
}

#[gpui::test]
fn a_window_comes_back_at_its_frame(cx: &mut TestAppContext) {
    let mut s = roll_pane(cx);
    s.keys("secondary-alt-1");
    let (w, h) = s.only_editor();
    let wcx = s.window_cx(h);
    wcx.simulate_resize(size(px(800.), px(500.)));
    wcx.run_until_parked();
    s.cx.run_until_parked();
    let frame = s.model(|d| d.editor_window(w).and_then(|x| x.frame));
    let frame = frame.expect("a saved frame");
    assert_eq!((frame[2], frame[3]), (800., 500.));
    let layout = s.saved_layout("editor-window-frame.vizdaw");
    let doc = s.reopen(&layout);
    let opened = s.editors_of(doc);
    assert_eq!(opened.len(), 1, "it opens with the project");
    assert_eq!(s.title_and_size(opened[0].1).1, size(px(800.), px(500.)));
    let origin = opened[0]
        .1
        .update(&mut s.cx, |_, window, _| window.bounds().origin)
        .unwrap();
    assert_eq!(
        (
            f64::from(f32::from(origin.x)),
            f64::from(f32::from(origin.y))
        ),
        (frame[0], frame[1]),
        "and where it was"
    );
}

#[gpui::test]
fn ten_thousand_saved_windows_open_at_most_sixteen(cx: &mut TestAppContext) {
    let mut s = setup(cx, roll_fake());
    let detail =
        serde_json::json!({"kind": "pianoRoll", "target": {"lane": {"seq": 3, "lane": 31}}});
    let windows: Vec<_> = (1..=10_000)
        .map(|id| serde_json::json!({"id": id, "detail": detail}))
        .collect();
    let layout = serde_json::json!({ "windows": windows }).to_string();
    let doc = s.reopen(&layout);
    assert_eq!(s.editors_of(doc).len(), vizdaw_app::editor::MAX_WINDOWS);
    assert_eq!(vizdaw_app::editor::MAX_WINDOWS, 16);
}

#[gpui::test]
fn closing_a_window_by_hand_removes_it(cx: &mut TestAppContext) {
    let mut s = roll_pane(cx);
    s.keys("secondary-alt-1");
    let (_, h) = s.only_editor();
    let mut wcx = s.window_cx(h);
    wcx.dispatch_action(CloseWindow);
    wcx.run_until_parked();
    s.cx.run_until_parked();
    assert!(s.editors().is_empty(), "the window went");
    assert_eq!(s.kinds(), [WindowKind::Document]);
    assert!(
        s.model(|d| d.editor_windows().is_empty()),
        "and its layout entry"
    );
}

#[gpui::test]
fn closing_the_project_keeps_its_windows_in_the_layout(cx: &mut TestAppContext) {
    let mut s = roll_pane(cx);
    s.keys("secondary-alt-1");
    let (w, _) = s.only_editor();
    s.saved_layout("editor-window-close.vizdaw");
    let doc = s.doc();
    s.app.update(&mut s.cx, |a, cx| {
        a.close_document(doc);
        cx.notify();
    });
    s.cx.run_until_parked();
    assert!(s.editors().is_empty(), "its window closed with it");
    let layout: serde_json::Value =
        serde_json::from_str(&s.fake.layout().expect("a layout")).unwrap();
    assert_eq!(
        layout["windows"][0]["id"],
        serde_json::json!(w.0),
        "still listed"
    );
}

#[gpui::test]
fn a_pruned_window_closes_itself(cx: &mut TestAppContext) {
    let mut s = roll_pane(cx);
    s.keys("secondary-alt-1");
    assert_eq!(s.editors().len(), 1);
    s.update_model(|d| {
        d.close_detail();
        d.select_track(31, false);
        vizdaw_app::commands::run("track.delete", &[], d).unwrap();
    });
    s.cx.run_until_parked();
    assert!(s.editors().is_empty(), "its track went, so did it");
}

#[gpui::test]
fn the_editors_menu_offers_the_windows(cx: &mut TestAppContext) {
    let mut s = roll_pane(cx);
    let keymap = s.app.read_with(&s.cx, |a, _| a.keys.keymap().clone());
    let m = s.model(|d| menus::menu_model(Some(d), &keymap));
    let editors = m.menus.iter().find(|x| x.title == "Editors").unwrap();
    let items: Vec<Option<(&str, &str, Option<&str>)>> = editors
        .items
        .iter()
        .take(13)
        .map(|i| match i {
            ItemSpec::Command {
                id, title, keys, ..
            } => Some((*id, title.as_str(), keys.as_deref())),
            _ => None,
        })
        .collect();
    let mac = cfg!(target_os = "macos");
    let key = |id: &str| menus::key_text(id, &keymap, mac);
    let keys: Vec<Option<String>> = [
        "editors.piano_roll_window",
        "editors.list_window",
        "editors.strip_chart_window",
        "editors.drum_grid_window",
    ]
    .iter()
    .map(|id| key(id))
    .collect();
    assert!(keys.iter().all(Option::is_some), "each has a key");
    if mac {
        assert_eq!(
            keys,
            ["⌥⌘1", "⌥⌘2", "⌥⌘3", "⌥⌘4"].map(|k| Some(k.to_owned()))
        );
    }
    let titles: Vec<Option<&str>> = items.iter().map(|i| i.map(|(_, t, _)| t)).collect();
    assert_eq!(
        titles,
        [
            Some("Piano Roll"),
            Some("List"),
            Some("Strip Chart"),
            Some("Drum Grid"),
            Some("Step Editor"),
            Some("Audio Editor"),
            None,
            Some("Open Piano Roll in Window"),
            Some("Open List in Window"),
            Some("Open Strip Chart in Window"),
            Some("Open Drum Grid in Window"),
            Some("Open Step Editor in Window"),
            None,
        ]
    );
    for (i, k) in keys.iter().enumerate() {
        assert_eq!(items[7 + i].unwrap().2, k.as_deref());
    }
}

#[gpui::test]
fn a_key_editor_window_makes_its_project_the_front_one(cx: &mut TestAppContext) {
    let mut s = roll_pane(cx);
    s.keys("secondary-alt-1");
    let (_, h) = s.only_editor();
    let first = s.doc();
    let second =
        s.cx.update(|_, cx| vizdaw_gpui::new_demo(cx))
            .expect("a second project");
    s.cx.run_until_parked();
    let second_doc = second.read_with(&s.cx, |v, _| v.doc()).unwrap();
    assert_eq!(
        s.app.read_with(&s.cx, |a, _| a.store.front()),
        Some(second_doc)
    );
    h.update(&mut s.cx, |_, window, _| window.activate_window())
        .unwrap();
    s.cx.run_until_parked();
    assert_eq!(s.app.read_with(&s.cx, |a, _| a.store.front()), Some(first));
}

/// The first `row` drawn in `h`.
fn first_row(s: &mut Setup, h: WindowHandle<DocumentWindow>) -> Element {
    s.elements_of(h)
        .into_iter()
        .find(|e| e.role == "row")
        .expect("a row")
}

#[gpui::test]
fn a_torn_lists_cell_edit_commits_when_the_pane_shows_no_list(cx: &mut TestAppContext) {
    let mut s = roll_pane(cx);
    s.keys("secondary-alt-2");
    let (_, h) = s.only_editor();
    s.update_model(|d| d.close_detail());
    s.fake.clear_calls();
    h.update(&mut s.cx, |v, window, cx| {
        v.begin_list_cell("e1", vizdaw_app::list::ListColumn::Position, window, cx)
    })
    .unwrap();
    s.cx.run_until_parked();
    let mut wcx = s.window_cx(h);
    wcx.simulate_input("2");
    wcx.simulate_keystrokes("enter");
    wcx.run_until_parked();
    s.cx.run_until_parked();
    assert!(!s.fake.edits().is_empty(), "the window's edit was sent");
}

#[gpui::test]
fn focusing_a_torn_list_makes_insert_event_use_it(cx: &mut TestAppContext) {
    use vizdaw_app::editor::DetailSlot;
    let mut s = pane_on(cx, roll_fake(), 31, DetailEditorKind::List);
    s.keys("secondary-alt-2");
    let (w, h) = s.only_editor();
    // The pane's table takes the keyboard first.
    let doc_window = s.window;
    let pane_row = first_row(&mut s, doc_window);
    s.cx.simulate_click(pane_row.bounds.center(), gpui::Modifiers::none());
    s.cx.run_until_parked();
    assert_eq!(s.model(|d| d.active_list()), Some(DetailSlot::Pane));
    // Then the window's.
    let row = first_row(&mut s, h);
    s.click_in(h, &row);
    assert_eq!(s.model(|d| d.active_list()), Some(DetailSlot::Window(w)));
    assert_eq!(
        s.model(|d| d.list_command_slot()),
        Some(DetailSlot::Window(w))
    );
    // And back: the pane's table again.
    let doc_window = s.window;
    let pane_row = first_row(&mut s, doc_window);
    s.cx.simulate_click(pane_row.bounds.center(), gpui::Modifiers::none());
    s.cx.run_until_parked();
    assert_eq!(s.model(|d| d.active_list()), Some(DetailSlot::Pane));
}

// MARK: Working in an editor window (Task 6): keys, strokes, the Drum
// menu and Insert Event.

const Q: i64 = 15_360;
const S16: i64 = Q / 4;

impl Setup {
    fn element_in(&mut self, h: WindowHandle<DocumentWindow>, role: &str, label: &str) -> Element {
        let all = self.elements_of(h);
        all.iter()
            .find(|e| e.role == role && e.label == label)
            .cloned()
            .unwrap_or_else(|| panic!("no {role} {label:?} in the window"))
    }

    /// Window point of `(x, y)` below the ruler of `h`'s group `group`.
    fn below_ruler(
        &mut self,
        h: WindowHandle<DocumentWindow>,
        group: &str,
        x: f32,
        y: f32,
    ) -> gpui::Point<gpui::Pixels> {
        let o = self.element_in(h, "group", group).bounds.origin;
        gpui::point(
            o.x + px(x),
            o.y + px(vizdaw_app::arrangement::RULER_HEIGHT + y),
        )
    }

    fn down_in(&mut self, h: WindowHandle<DocumentWindow>, at: gpui::Point<gpui::Pixels>) {
        let mut w = self.window_cx(h);
        w.simulate_mouse_down(at, gpui::MouseButton::Left, gpui::Modifiers::none());
        w.run_until_parked();
        self.cx.run_until_parked();
    }

    fn move_in(&mut self, h: WindowHandle<DocumentWindow>, at: gpui::Point<gpui::Pixels>) {
        let mut w = self.window_cx(h);
        w.simulate_mouse_move(at, Some(gpui::MouseButton::Left), gpui::Modifiers::none());
        w.run_until_parked();
        self.cx.run_until_parked();
    }

    fn up_in(&mut self, h: WindowHandle<DocumentWindow>, at: gpui::Point<gpui::Pixels>) {
        let mut w = self.window_cx(h);
        w.simulate_mouse_up(at, gpui::MouseButton::Left, gpui::Modifiers::none());
        w.run_until_parked();
        self.cx.run_until_parked();
    }

    fn keys_in(&mut self, h: WindowHandle<DocumentWindow>, keys: &str) {
        let mut w = self.window_cx(h);
        w.simulate_keystrokes(keys);
        w.run_until_parked();
        self.cx.run_until_parked();
    }

    fn menu_in(&mut self, h: WindowHandle<DocumentWindow>, id: &str) {
        let mut w = self.window_cx(h);
        w.dispatch_action(vizdaw_gpui::RunCommand::new(id.to_owned()));
        w.run_until_parked();
        self.cx.run_until_parked();
    }

    fn close(&mut self, h: WindowHandle<DocumentWindow>) {
        let mut w = self.window_cx(h);
        w.dispatch_action(CloseWindow);
        w.run_until_parked();
        self.cx.run_until_parked();
    }

    fn deactivate(&mut self, h: WindowHandle<DocumentWindow>) {
        let mut w = self.window_cx(h);
        w.deactivate_window();
        w.run_until_parked();
        self.cx.run_until_parked();
    }

    /// The session's edit calls (reads left out).
    fn edit_calls(&self) -> Vec<String> {
        self.fake
            .calls()
            .into_iter()
            .filter(|c| c.contains("edit"))
            .collect()
    }

    fn last_edit_call(&self) -> Option<String> {
        self.edit_calls().last().cloned()
    }

    fn gesture_open(&mut self) -> bool {
        self.model(|d| d.gesture_open())
    }

    fn sounds(&self) -> Vec<String> {
        self.fake
            .auditions()
            .into_iter()
            .map(|(on, pitch, _, _)| format!("{on} {pitch}"))
            .collect()
    }

    fn window_detail(&mut self, w: TornId) -> Option<vizdaw_app::editor::DetailState> {
        self.model(|d| d.editor_window(w).map(|x| x.detail.clone()))
    }

    /// A window drag held (down and two moves) from `from`, `dx` across.
    fn hold_drag_in(
        &mut self,
        h: WindowHandle<DocumentWindow>,
        from: gpui::Point<gpui::Pixels>,
        dx: f32,
        dy: f32,
    ) -> gpui::Point<gpui::Pixels> {
        self.down_in(h, from);
        let mid = gpui::point(from.x + px(dx / 2.), from.y + px(dy / 2.));
        self.move_in(h, mid);
        let to = gpui::point(from.x + px(dx), from.y + px(dy));
        self.move_in(h, to);
        assert!(self.gesture_open(), "the window's stroke opened a gesture");
        to
    }

    /// After a window's stroke was cancelled: the last call aborts it, no
    /// undo step, no gesture.
    fn assert_aborted(&mut self) {
        assert_eq!(self.last_edit_call().as_deref(), Some("abort_edit"));
        assert!(!self.edit_calls().iter().any(|c| c == "end_edit"));
        assert!(!self.gesture_open(), "no gesture is left open");
        assert!(!self.fake.edit_is_open());
    }
}

/// A Strip Chart window on Chords, the pane a Piano Roll.
fn chart_window(cx: &mut TestAppContext) -> (Setup, TornId, WindowHandle<DocumentWindow>) {
    let mut s = roll_pane(cx);
    s.keys("secondary-alt-3");
    let (w, h) = s.only_editor();
    s.fake.clear_calls();
    (s, w, h)
}

/// A Drum Grid window on Drums, the pane a Piano Roll there.
fn drum_window(cx: &mut TestAppContext) -> (Setup, TornId, WindowHandle<DocumentWindow>) {
    let mut s = pane_on(cx, drum_fake(), 40, DetailEditorKind::PianoRoll);
    s.keys("secondary-alt-4");
    let (w, h) = s.only_editor();
    s.fake.clear_calls();
    (s, w, h)
}

/// A Piano Roll window on Chords, the pane a List there.
fn roll_window(cx: &mut TestAppContext) -> (Setup, TornId, WindowHandle<DocumentWindow>) {
    let mut s = pane_on(cx, roll_fake(), 31, DetailEditorKind::List);
    s.keys("secondary-alt-1");
    let (w, h) = s.only_editor();
    s.fake.clear_calls();
    (s, w, h)
}

const SNARE_OFF: &str = "Snare, bar 1 beat 1 tick 7680, off";

fn chart_stroke(s: &mut Setup, h: WindowHandle<DocumentWindow>) -> gpui::Point<gpui::Pixels> {
    let from = s.below_ruler(h, "Strip Chart", 220., 30.);
    s.hold_drag_in(h, from, 100., 18.)
}

fn drum_stroke(s: &mut Setup, h: WindowHandle<DocumentWindow>) -> gpui::Point<gpui::Pixels> {
    let from = s.element_in(h, "button", SNARE_OFF).bounds.center();
    s.hold_drag_in(h, from, 120., 0.)
}

/// A move of E4 (Chords' note 2, at canvas x 162) 160 points later, as
/// `tests/piano_roll.rs`'s `escape_mid_drag_changes_nothing_and_silences`.
fn roll_stroke(s: &mut Setup, h: WindowHandle<DocumentWindow>) -> gpui::Point<gpui::Pixels> {
    let canvas = s.element_in(h, "group", "Piano Roll").bounds;
    let p = h.read_with(&s.cx, |v, _| *v.piano_roll().pitch()).unwrap();
    let from = gpui::point(
        canvas.origin.x + px(162.),
        canvas.origin.y
            + px(vizdaw_app::arrangement::RULER_HEIGHT + p.top(64) + p.row_height() / 2.),
    );
    s.hold_drag_in(h, from, 160., 0.)
}

/// README 43; Review Focus 4.
#[gpui::test]
fn the_command_keys_act_on_the_window_that_is_key(cx: &mut TestAppContext) {
    let mut s = roll_pane(cx);
    s.keys("secondary-alt-1");
    let (w, h) = s.only_editor();
    let bass = EditorTarget::Lane { seq: 3, lane: 32 };
    s.update_model(|d| d.set_window_target(w, bass));
    s.keys_in(h, "secondary-2");
    assert_eq!(
        s.window_detail(w).map(|x| x.kind),
        Some(DetailEditorKind::List)
    );
    assert_eq!(
        s.model(|d| d.detail_kind_name()),
        "piano_roll",
        "the pane stays"
    );
    // ⌥⌘1 copies the window's target, not the pane's.
    s.keys_in(h, "secondary-alt-1");
    let e = s.editors();
    assert_eq!(e.len(), 2, "a third window");
    assert_eq!(s.kinds().len(), 3);
    let third = s.window_detail(e[1].0).expect("its layout entry");
    assert_eq!(
        (third.kind, third.target),
        (DetailEditorKind::PianoRoll, bass)
    );
    // From the document window, ⌘2 switches the pane.
    s.keys("secondary-2");
    assert_eq!(s.model(|d| d.detail_kind_name()), "list");
    assert_eq!(
        s.window_detail(w).map(|x| x.kind),
        Some(DetailEditorKind::List)
    );
    assert_eq!(
        s.window_detail(e[1].0).map(|x| x.kind),
        Some(DetailEditorKind::PianoRoll),
        "the windows stay"
    );
}

/// README 43.
#[gpui::test]
fn space_and_undo_work_in_an_editor_window(cx: &mut TestAppContext) {
    let (mut s, _, h) = roll_window(cx);
    s.keys_in(h, "space");
    assert_eq!(s.fake.count("play(3)"), 1, "Space plays");
    s.keys_in(h, "space");
    assert_eq!(s.fake.count("stop"), 1, "and stops");
    // An edit in the window, then ⌘Z there.
    let to = roll_stroke(&mut s, h);
    s.up_in(h, to);
    assert_eq!(s.last_edit_call().as_deref(), Some("end_edit"));
    assert!(s.model(|d| d.can_undo()));
    s.keys_in(h, "secondary-z");
    assert_eq!(s.fake.count("undo"), 1, "⌘Z undoes");
}

/// Review Focus 1.
#[gpui::test]
fn a_window_stroke_ends_when_the_window_loses_focus(cx: &mut TestAppContext) {
    let (mut s, _, h) = chart_window(cx);
    let to = chart_stroke(&mut s, h);
    s.deactivate(h);
    s.assert_aborted();
    let n = s.fake.calls().len();
    s.up_in(h, to);
    assert_eq!(s.fake.calls().len(), n, "the release sends nothing");

    let (mut s, _, h) = drum_window(cx);
    let to = drum_stroke(&mut s, h);
    s.deactivate(h);
    s.assert_aborted();
    let n = s.fake.calls().len();
    s.up_in(h, to);
    assert_eq!(s.fake.calls().len(), n, "the release sends nothing");
}

/// Review Focus 1; the Task 3 carry (a roll's drag ends with its window).
#[gpui::test]
fn closing_a_window_mid_stroke_leaves_no_undo_step(cx: &mut TestAppContext) {
    let (mut s, _, h) = drum_window(cx);
    drum_stroke(&mut s, h);
    s.close(h);
    assert!(s.editors().is_empty());
    s.assert_aborted();
    assert!(s.model(|d| d.drum_stroke().is_none()));

    let (mut s, _, h) = chart_window(cx);
    chart_stroke(&mut s, h);
    s.close(h);
    assert!(s.editors().is_empty());
    s.assert_aborted();

    let (mut s, _, h) = roll_window(cx);
    roll_stroke(&mut s, h);
    assert_eq!(s.sounds(), ["on 64"]);
    s.close(h);
    assert!(s.editors().is_empty());
    s.assert_aborted();
    assert_eq!(s.sounds(), ["on 64", "off 64"], "no stuck note");
}

/// The Task 3 carry: a roll's drag ends when its window switches editor.
#[gpui::test]
fn a_window_roll_drag_ends_when_the_window_switches_editor(cx: &mut TestAppContext) {
    let (mut s, w, h) = roll_window(cx);
    let to = roll_stroke(&mut s, h);
    s.keys_in(h, "secondary-3");
    assert_eq!(
        s.window_detail(w).map(|x| x.kind),
        Some(DetailEditorKind::StripChart)
    );
    s.assert_aborted();
    assert_eq!(s.sounds(), ["on 64", "off 64"], "no stuck note");
    let n = s.fake.calls().len();
    s.up_in(h, to);
    assert!(!s.fake.calls()[n..].iter().any(|c| c.contains("edit")));
}

/// Review Focus 1: the serial guard across slots.
#[gpui::test]
fn a_pane_stroke_survives_a_window_switching_editor(cx: &mut TestAppContext) {
    let mut s = pane_on(cx, roll_fake(), 31, DetailEditorKind::StripChart);
    s.keys("secondary-alt-4");
    let (w, _) = s.only_editor();
    s.fake.clear_calls();
    let doc_window = s.window;
    let from = s.below_ruler(doc_window, "Strip Chart", 220., 30.);
    s.cx.simulate_mouse_down(from, gpui::MouseButton::Left, gpui::Modifiers::none());
    s.cx.run_until_parked();
    let to = gpui::point(from.x + px(100.), from.y + px(18.));
    s.cx.simulate_mouse_move(to, Some(gpui::MouseButton::Left), gpui::Modifiers::none());
    s.cx.run_until_parked();
    assert!(s.gesture_open(), "the pane's stroke is open");
    s.update_model(|d| d.set_window_kind(w, DetailEditorKind::List));
    assert!(s.gesture_open(), "the window's switch leaves it");
    assert!(!s.fake.calls().iter().any(|c| c == "abort_edit"));
    s.cx.simulate_mouse_up(to, gpui::MouseButton::Left, gpui::Modifiers::none());
    s.cx.run_until_parked();
    assert_eq!(s.last_edit_call().as_deref(), Some("end_edit"));
}

/// Review Focus 2.
#[gpui::test]
fn the_window_drum_grid_paints_its_own_target(cx: &mut TestAppContext) {
    use vizdaw_app::editor::DetailSlot;
    use vizdaw_ffi::drum::{DrumEdit, DrumPaintHitRow};
    use vizdaw_ffi::edit::EditCommand;
    let mut s = pane_on(cx, drum_fake(), 40, DetailEditorKind::DrumGrid);
    s.keys("secondary-alt-4");
    let (w, h) = s.only_editor();
    s.update_model(|d| d.set_window_target(w, EditorTarget::Lane { seq: 3, lane: 41 }));
    s.fake.clear_calls();
    let clap = s
        .element_in(h, "button", "Clap, bar 1 beat 1, off")
        .bounds
        .center();
    s.down_in(h, clap);
    s.up_in(h, clap);
    assert_eq!(
        s.fake.gesture_edits().last(),
        Some(&EditCommand::Drum {
            edit: DrumEdit::Paint {
                seq: 3,
                lane: 41,
                row: 3,
                hits: vec![DrumPaintHitRow {
                    tick: 0,
                    velocity: 100 << 9
                }],
                window: S16,
                duration: Q / 8,
            }
        })
    );
    assert_eq!(
        s.model(|d| d.active_drum_grid()),
        Some(DetailSlot::Window(w))
    );
    // The Drum menu acts on that grid.
    let doc_window = s.window;
    let added = |s: &mut Setup| {
        let n = s.fake.edits().len();
        s.menu_in(doc_window, "drum.add_row");
        s.fake.edits()[n..]
            .iter()
            .filter_map(|e| match e {
                EditCommand::Drum {
                    edit: DrumEdit::AddRow { seq, lane, .. },
                } => Some((*seq, *lane)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(added(&mut s), [(3, 41)]);
    // A press in the pane's ruler, or on its row headers, moves it back.
    let grid = s.element_in(doc_window, "group", "Drum Grid").bounds;
    let ruler = gpui::point(grid.origin.x + px(40.), grid.origin.y + px(4.));
    let rows = s.element_in(doc_window, "group", "Drum Rows").bounds;
    let header = gpui::point(
        rows.origin.x + px(20.),
        rows.origin.y + px(vizdaw_app::arrangement::RULER_HEIGHT + 30.),
    );
    for at in [ruler, header] {
        s.down_in(h, clap);
        s.up_in(h, clap);
        assert_eq!(
            s.model(|d| d.active_drum_grid()),
            Some(DetailSlot::Window(w))
        );
        s.cx.simulate_click(at, gpui::Modifiers::none());
        s.cx.run_until_parked();
        assert_eq!(
            s.model(|d| d.active_drum_grid()),
            Some(DetailSlot::Pane),
            "a press at {at:?}"
        );
    }
    assert_eq!(added(&mut s), [(3, 40)]);
}

/// Review Focus 2.
#[gpui::test]
fn insert_event_goes_to_the_focused_window_list(cx: &mut TestAppContext) {
    let mut s = pane_on(cx, roll_fake(), 32, DetailEditorKind::List);
    s.keys("secondary-alt-2");
    let (w, h) = s.only_editor();
    s.update_model(|d| d.set_window_target(w, EditorTarget::Lane { seq: 3, lane: 31 }));
    let row = first_row(&mut s, h);
    s.click_in(h, &row);
    s.fake.clear_calls();
    s.menu_in(h, "editors.insert_event");
    let edits = format!("{:?}", s.fake.edits());
    assert!(
        edits.contains("lane: 31"),
        "into the window's target: {edits}"
    );
    assert!(!edits.contains("lane: 32"), "{edits}");
}

/// README 43; `T/KeyboardTests.swift:59-71`.
#[gpui::test]
fn a_held_roll_key_stops_when_its_window_closes(cx: &mut TestAppContext) {
    let (mut s, _, h) = roll_window(cx);
    let k = s.element_in(h, "group", "Keyboard").bounds;
    let at = gpui::point(k.origin.x + px(10.), k.center().y);
    s.down_in(h, at);
    let on = s.sounds();
    assert_eq!(on.len(), 1, "the key sounds");
    let pitch = on[0].trim_start_matches("on ").to_owned();
    s.close(h);
    assert_eq!(
        s.sounds().last().cloned(),
        Some(format!("off {pitch}")),
        "its note-off"
    );
}

/// Close Detail Editor run from an editor window closes that window, as
/// the close button and Close Window do (owner ruling 2026-12-01); the
/// pane and the document stay.
#[gpui::test]
fn close_detail_in_an_editor_window_closes_that_window(cx: &mut TestAppContext) {
    let (mut s, w, h) = roll_window(cx);
    s.menu_in(h, "editors.close_detail");
    assert!(s.window_detail(w).is_none(), "the window's detail is gone");
    assert!(s.editors().is_empty(), "and so is the window");
    assert_eq!(s.model(|d| d.detail_kind_name()), "list", "the pane stays");
    assert_eq!(s.app.read_with(&s.cx, |a, _| a.store.count()), 1);
}

/// From the document window it is still the pane's: the detail goes and
/// the editor window stays.
#[gpui::test]
fn close_detail_from_the_document_window_still_closes_the_pane(cx: &mut TestAppContext) {
    let (mut s, w, _) = roll_window(cx);
    let doc_window = s.window;
    s.menu_in(doc_window, "editors.close_detail");
    assert_eq!(s.model(|d| d.detail_kind_name()), "none", "the pane closed");
    assert!(s.window_detail(w).is_some(), "the window stays");
    assert_eq!(s.editors().len(), 1);
}

/// Only the window it is run from closes, in this project or another.
#[gpui::test]
fn close_detail_in_one_window_leaves_the_others(cx: &mut TestAppContext) {
    let (mut s, first, h1) = roll_window(cx);
    s.keys("secondary-alt-2");
    assert_eq!(s.editors().len(), 2);
    let second =
        s.cx.update(|_, cx| vizdaw_gpui::new_demo(cx))
            .expect("a second project");
    s.cx.run_until_parked();
    s.menu_in(second, "editors.list_window");
    assert_eq!(s.editors().len(), 3, "one in the second project");
    let other = s.editors().last().copied().unwrap();
    s.menu_in(h1, "editors.close_detail");
    let left: Vec<_> = s.editors().iter().map(|e| e.1.window_id()).collect();
    assert_eq!(left.len(), 2);
    assert!(!left.contains(&h1.window_id()), "the aimed one closed");
    assert!(
        left.contains(&other.1.window_id()),
        "the other project's stays"
    );
    assert!(s.model(|d| d.editor_window(first).is_none()));
}

/// Swift enabled Close Detail Editor only with a detail open
/// (`S/AppCommands.swift:216`); the one extension is an editor window in
/// front, whose window it closes.
#[gpui::test]
fn close_detail_is_enabled_as_swift_does_and_in_an_editor_window(cx: &mut TestAppContext) {
    let (mut s, _, _) = roll_window(cx);
    let keymap = s.app.read_with(&s.cx, |a, _| a.keys.keymap().clone());
    let enabled = |s: &mut Setup, torn: bool| {
        let m = s.model(|d| menus::menu_model_in(Some(d), &keymap, torn));
        let found = m
            .menus
            .iter()
            .flat_map(|m| m.items.iter())
            .find_map(|i| match i {
                ItemSpec::Command { id, enabled, .. } if *id == "editors.close_detail" => {
                    Some(*enabled)
                }
                _ => None,
            });
        found.expect("the item")
    };
    assert!(enabled(&mut s, false), "a detail is open");
    s.update_model(|d| d.close_detail());
    assert!(!enabled(&mut s, false), "document window, no detail");
    assert!(enabled(&mut s, true), "an editor window in front");
}

/// A List window on Chords with its first Position cell being edited to
/// "2", the pane closed; calls cleared.
fn editing_in_a_list_window(
    cx: &mut TestAppContext,
) -> (Setup, TornId, WindowHandle<DocumentWindow>) {
    let mut s = roll_pane(cx);
    s.keys("secondary-alt-2");
    let (w, h) = s.only_editor();
    s.update_model(|d| d.close_detail());
    s.fake.clear_calls();
    h.update(&mut s.cx, |v, window, cx| {
        v.begin_list_cell("e1", vizdaw_app::list::ListColumn::Position, window, cx)
    })
    .unwrap();
    s.cx.run_until_parked();
    let mut wcx = s.window_cx(h);
    wcx.simulate_input("2");
    wcx.run_until_parked();
    assert!(
        !s.model(|d| d.transport_keys_enabled()),
        "the cell has the keys"
    );
    (s, w, h)
}

#[gpui::test]
fn closing_a_window_mid_cell_edit_commits_and_frees_the_keys(cx: &mut TestAppContext) {
    let (mut s, _, h) = editing_in_a_list_window(cx);
    let mut wcx = s.window_cx(h);
    wcx.dispatch_action(CloseWindow);
    wcx.run_until_parked();
    s.cx.run_until_parked();
    assert!(s.editors().is_empty());
    assert!(!s.fake.edits().is_empty(), "the typed value was committed");
    assert!(
        s.model(|d| d.transport_keys_enabled()),
        "the keys came back"
    );
}

#[gpui::test]
fn pruning_a_window_mid_cell_edit_frees_the_keys(cx: &mut TestAppContext) {
    let (mut s, w, _) = editing_in_a_list_window(cx);
    s.update_model(|d| d.close_window(w));
    s.cx.run_until_parked();
    assert!(s.editors().is_empty(), "the window went with its entry");
    assert!(
        s.model(|d| d.transport_keys_enabled()),
        "the keys came back"
    );
}

/// Beside a pattern a window's picker offers the Step Editor, and one on it
/// shows the pattern under its own title.
#[gpui::test]
fn a_step_editor_window_shows_its_pattern(cx: &mut TestAppContext) {
    let fake = demo_fake();
    fake.set_events(3, 31, vec![vizdaw_app::testing::beat_row(5, 0, 1)]);
    let mut s = setup(cx, fake);
    let target = EditorTarget::Region {
        seq: 3,
        lane: 31,
        region: 5,
    };
    s.update_model(|d| d.open_detail(target, None));
    s.keys("secondary-alt-6");
    let (_, h) = s.only_editor();
    let picked = s.inside(h, editor_windows::EDITOR_PICKER, "button", "Step Editor");
    assert!(picked.expect("the Step Editor").selected);
    assert!(s.has(h, "row", "Kick"));
    assert!(s.has(h, "gridcell", "Snare step 5, velocity 100"));
    // Another editor and back.
    let other = s
        .inside(h, editor_windows::EDITOR_PICKER, "button", "Drum Grid")
        .unwrap();
    s.click_in(h, &other);
    assert!(!s.has(h, "row", "Kick"));
    let back = s
        .inside(h, editor_windows::EDITOR_PICKER, "button", "Step Editor")
        .unwrap();
    s.click_in(h, &back);
    assert!(s.has(h, "row", "Kick"));
}
