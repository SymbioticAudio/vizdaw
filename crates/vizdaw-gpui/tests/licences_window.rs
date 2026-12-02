//! VizDAW › Licences… (slice 10k Task 4; Swift `LicencesView`): one
//! window per app, the licence files on the left and the chosen one's
//! text on the right, over a temp folder.

use std::fs;
use std::sync::Arc;

use gpui::{Modifiers, TestAppContext, VisualTestContext, WindowHandle};
use tempfile::TempDir;
use vizdaw_app::DocumentStore;
use vizdaw_app::licences::{AGPL_LINE, MISSING, MISSING_LINUX, PRODUCT_LINE};
use vizdaw_app::testing::FakeSession;
use vizdaw_gpui::licences_window::{LicencesFolder, LicencesWindow, open_window};
use vizdaw_gpui::menus::action_for;
use vizdaw_gpui::registry::Element;

struct Setup {
    cx: VisualTestContext,
}

fn setup(cx: &mut TestAppContext, folder: Option<&TempDir>) -> Setup {
    let store = DocumentStore::new(
        Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
        Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
        Box::new(|_| Ok(Arc::new(FakeSession::new(vec![])))),
    );
    let doc = cx.update(|cx| {
        vizdaw_gpui::install(store, cx);
        // After install: the test's folder, never the real bundle's.
        cx.set_global(LicencesFolder(folder.map(|d| d.path().to_owned())));
        vizdaw_gpui::new_document(cx).expect("a window")
    });
    let vcx = VisualTestContext::from_window(doc.into(), cx);
    vcx.run_until_parked();
    Setup { cx: vcx }
}

fn folder(files: &[(&str, &str)]) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in files {
        let p = dir.path().join(path);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    dir
}

impl Setup {
    fn open_from_menu(&mut self) {
        self.cx
            .update(|window, cx| window.dispatch_action(action_for("app.licences"), cx));
        self.cx.run_until_parked();
    }

    fn handle(&mut self) -> Option<WindowHandle<LicencesWindow>> {
        self.cx.update(|_, cx| open_window(cx))
    }

    fn licences_cx(&mut self) -> VisualTestContext {
        let h = self.handle().expect("the Licences window is open");
        VisualTestContext::from_window(h.into(), &self.cx)
    }

    fn elements(&mut self) -> Vec<Element> {
        let mut vcx = self.licences_cx();
        vcx.run_until_parked();
        vcx.update(|w, _| w.refresh());
        vcx.run_until_parked();
        let h = self.handle().unwrap();
        h.read_with(&self.cx, |v, _| v.registry().borrow().elements().to_vec())
            .unwrap()
    }

    fn rows(&mut self) -> Vec<(String, bool)> {
        self.elements()
            .into_iter()
            .filter(|e| e.role == "row")
            .map(|e| (e.label, e.selected))
            .collect()
    }

    fn click(&mut self, label: &str) {
        let e = self
            .elements()
            .into_iter()
            .find(|e| e.role == "row" && e.label == label)
            .unwrap_or_else(|| panic!("no row {label}"));
        let mut vcx = self.licences_cx();
        vcx.simulate_click(e.bounds.center(), Modifiers::none());
        vcx.run_until_parked();
    }

    /// The text the model shows now, a line each.
    fn shown(&mut self) -> String {
        let h = self.handle().unwrap();
        h.update(&mut self.cx, |v, _, _| {
            let sel = v.model().selection.clone();
            sel.unwrap_or_default()
        })
        .unwrap()
    }
}

fn three() -> TempDir {
    folder(&[
        ("LICENSE", "GNU GENERAL PUBLIC LICENSE"),
        ("THIRD-PARTY.txt", "third-party text"),
        ("Multi-Q/x.txt", "multi-q text"),
    ])
}

#[gpui::test]
fn the_app_menu_opens_one_licences_window(cx: &mut TestAppContext) {
    let dir = three();
    let mut s = setup(cx, Some(&dir));
    assert!(s.handle().is_none());
    s.open_from_menu();
    let first = s.handle().expect("open");
    // Again: the same window, fronted.
    s.open_from_menu();
    assert_eq!(s.handle().unwrap().window_id(), first.window_id());
    assert_eq!(s.cx.update(|_, cx| cx.windows().len()), 2);
    assert_eq!(
        s.rows(),
        [
            ("VizDAW (GPL-3.0-only)".to_owned(), true),
            ("Third-party notices".to_owned(), false),
            ("Multi-Q: x.txt".to_owned(), false),
        ]
    );
    assert_eq!(s.shown(), "LICENSE");
    let text = first.update(&mut s.cx, |v, _, _| v.text_shown()).unwrap();
    assert!(text.starts_with(PRODUCT_LINE), "{text}");
    assert!(text.contains(AGPL_LINE));
    // The groups.
    let groups: Vec<_> = s
        .elements()
        .into_iter()
        .filter(|e| e.role == "group")
        .map(|e| e.label)
        .collect();
    assert_eq!(groups, ["Licence files", "Licence text"]);
    // The least size; ⌘W closes it.
    let size = s.licences_cx().update(|w, _| w.viewport_size());
    assert!(f32::from(size.width) >= 680. && f32::from(size.height) >= 420.);
    let mut vcx = s.licences_cx();
    vcx.simulate_keystrokes("secondary-w");
    vcx.run_until_parked();
    assert!(s.handle().is_none());
}

#[gpui::test]
fn a_click_shows_that_file(cx: &mut TestAppContext) {
    let dir = three();
    let mut s = setup(cx, Some(&dir));
    s.open_from_menu();
    s.click("Third-party notices");
    assert_eq!(s.shown(), "THIRD-PARTY.txt");
    assert_eq!(s.rows().iter().filter(|r| r.1).count(), 1, "{:?}", s.rows());
    let h = s.handle().unwrap();
    assert_eq!(
        h.update(&mut s.cx, |v, _, _| v.text_shown()).unwrap(),
        "third-party text"
    );
}

#[gpui::test]
fn a_missing_folder_shows_the_note(cx: &mut TestAppContext) {
    let mut s = setup(cx, None);
    s.open_from_menu();
    assert!(s.rows().is_empty());
    let h = s.handle().unwrap();
    let note = if cfg!(target_os = "macos") {
        MISSING
    } else {
        MISSING_LINUX
    };
    assert_eq!(h.update(&mut s.cx, |v, _, _| v.text_shown()).unwrap(), note);
}

#[gpui::test]
fn a_long_licence_draws_only_what_shows(cx: &mut TestAppContext) {
    let long: String = (0..200_000).map(|i| format!("line {i}\n")).collect();
    let dir = folder(&[("LICENSE", "GPL"), ("THIRD-PARTY.txt", &long)]);
    let mut s = setup(cx, Some(&dir));
    s.open_from_menu();
    s.click("Third-party notices");
    s.cx.run_until_parked();
    let mut vcx = s.licences_cx();
    vcx.update(|w, _| w.refresh());
    vcx.run_until_parked();
    let h = s.handle().unwrap();
    let drawn = h.read_with(&s.cx, |v, _| v.lines_drawn()).unwrap();
    assert!(drawn > 0 && drawn < 200, "{drawn} lines drawn");
}
