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
        .take(10)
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
            None,
            Some("Open Piano Roll in Window"),
            Some("Open List in Window"),
            Some("Open Strip Chart in Window"),
            Some("Open Drum Grid in Window"),
            None,
        ]
    );
    for (i, k) in keys.iter().enumerate() {
        assert_eq!(items[5 + i].unwrap().2, k.as_deref());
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
