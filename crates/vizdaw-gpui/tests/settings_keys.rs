//! The Keys tab and its key recorder (slice 9c Task 3): every command by
//! menu in registry order, a changed key in the accent, record / Replace /
//! Reset / Reset All, Save… and Load…, and the number-row toggle.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use core_control::bindings::{Chord, KeyPlace, Keymap};
use core_control::registry::{COMMANDS, KeyContext};
use futures::channel::oneshot;
use gpui::{
    AnyWindowHandle, App, Keystroke, Modifiers, ScrollDelta, ScrollEvent, TestAppContext,
    VisualTestContext, WindowHandle, point, px,
};
use vizdaw_app::DocumentStore;
use vizdaw_app::panels::PanelSpec;
use vizdaw_app::testing::{FakeCore, FakeSession, demo_fake};
use vizdaw_ffi::VizError;
use vizdaw_ffi::surfaces::SurfaceStateRow;
use vizdaw_gpui::controls::key_recorder::{Take, take_for};
use vizdaw_gpui::file_panels::{Chosen, PanelBackend, PanelPlace, set_backend};
use vizdaw_gpui::registry::Element;
use vizdaw_gpui::settings_window::{SettingsTab, SettingsWindow, open_settings};
use vizdaw_gpui::{AppState, DocumentWindow};

const RESERVE: &str = "Number keys always go to locators (step entry uses the keypad)";

/// The platform's ⌘ in a keystroke string.
const CMD: &str = if cfg!(target_os = "macos") {
    "cmd"
} else {
    "ctrl"
};

struct Setup {
    core: Arc<FakeCore>,
    fake: Arc<FakeSession>,
    app: gpui::Entity<AppState>,
    doc: WindowHandle<DocumentWindow>,
    cx: VisualTestContext,
}

fn setup(cx: &mut TestAppContext) -> Setup {
    let core = Arc::new(FakeCore::new());
    let fake = Arc::new(demo_fake());
    core.hand_out("new_demo", fake.clone());
    let store = DocumentStore::with_core(core.clone());
    let (app, doc) = cx.update(|cx| {
        let app = vizdaw_gpui::install(store, cx);
        let doc = vizdaw_gpui::new_demo(cx).expect("a demo window");
        (app, doc)
    });
    let vcx = VisualTestContext::from_window(doc.into(), cx);
    vcx.run_until_parked();
    let mut s = Setup {
        core,
        fake,
        app,
        doc,
        cx: vcx,
    };
    s.open();
    s
}

impl Setup {
    fn open(&mut self) {
        self.cx
            .update(|_, cx| open_settings(Some(SettingsTab::Keys), cx));
        self.cx.run_until_parked();
    }

    fn handle(&mut self) -> Option<WindowHandle<SettingsWindow>> {
        self.app.read_with(&self.cx, |a, _| a.settings_window)
    }

    fn vcx(&mut self) -> VisualTestContext {
        VisualTestContext::from_window(self.handle().unwrap().into(), &self.cx)
    }

    fn elements(&mut self) -> Vec<Element> {
        let h = self.handle().unwrap();
        let mut vcx = self.vcx();
        vcx.run_until_parked();
        vcx.update(|w, _| w.refresh());
        vcx.run_until_parked();
        h.read_with(&self.cx, |v, _| v.registry().borrow().elements().to_vec())
            .unwrap()
    }

    fn find(&mut self, role: &str, label: &str) -> Option<Element> {
        self.elements()
            .into_iter()
            .find(|e| e.role == role && e.label == label)
    }

    fn click_el(&mut self, e: &Element) {
        let mut vcx = self.vcx();
        vcx.simulate_click(e.bounds.center(), Modifiers::none());
        vcx.run_until_parked();
    }

    fn click(&mut self, role: &str, label: &str) {
        let e = self
            .find(role, label)
            .unwrap_or_else(|| panic!("no {role} {label}"));
        self.click_el(&e);
    }

    fn keys(&mut self, keys: &str) {
        let mut vcx = self.vcx();
        vcx.simulate_keystrokes(keys);
        vcx.run_until_parked();
    }

    /// Clicks the Record button of the command titled `title`.
    fn record(&mut self, title: &str) {
        self.click("button", &format!("Record Key for {title}"));
    }

    /// The text elements of `title`'s row: its keys' text (value
    /// `changed` when drawn in the accent).
    fn keys_of(&mut self, title: &str) -> (String, Option<String>) {
        let all = self.elements();
        let i = all
            .iter()
            .position(|e| e.role == "text" && e.label == title)
            .unwrap_or_else(|| panic!("no row {title}"));
        // The row is: title, [step entry], keys, Record, Reset.
        let keys = all[i + 1..]
            .iter()
            .find(|e| e.role == "text" && e.value.as_deref() != Some("step"))
            .unwrap();
        (keys.label.clone(), keys.value.clone())
    }

    /// The Reset button after `title`'s row.
    fn reset_of(&mut self, title: &str) -> Element {
        let all = self.elements();
        let rec = format!("Record Key for {title}");
        let i = all
            .iter()
            .position(|e| e.role == "button" && e.label == rec)
            .unwrap_or_else(|| panic!("no recorder {title}"));
        all[i + 1..]
            .iter()
            .find(|e| e.role == "button" && e.label == "Reset")
            .unwrap()
            .clone()
    }

    fn open_windows(&mut self) -> bool {
        self.handle().is_some() && self.doc.read_with(&self.cx, |v, _| v.doc()).is_ok()
    }

    fn chords(&mut self, id: &str) -> Vec<String> {
        self.app.read_with(&self.cx, |a, _| {
            a.keys.keymap().chords(id).iter().map(Chord::text).collect()
        })
    }
}

// ---- the list ----

#[gpui::test]
fn keys_tab_lists_commands_by_menu_in_registry_order(cx: &mut TestAppContext) {
    let mut s = setup(cx);
    let all = s.elements();
    // The sections are the menus in order of first appearance; the
    // looper's shows only beside a looper.
    let shown = || {
        // A command that needs values has none.
        let keyed = |id| core_control::registry::InSong::default().offers_key(id);
        COMMANDS.iter().filter(move |c| keyed(c.id))
    };
    let mut menus: Vec<&str> = vec![];
    for c in shown() {
        if !menus.contains(&c.menu) {
            menus.push(c.menu);
        }
    }
    let sections: Vec<String> = all
        .iter()
        .filter(|e| e.role == "text" && e.value.as_deref() == Some("section"))
        .map(|e| e.label.clone())
        .collect();
    assert_eq!(sections, menus);
    // Every command has a recorder, in registry order.
    let recorders: Vec<String> = all
        .iter()
        .filter(|e| e.role == "button" && e.label.starts_with("Record Key for "))
        .map(|e| e.label.clone())
        .collect();
    let mut by_menu: Vec<String> = vec![];
    for m in &menus {
        for c in shown().filter(|c| c.menu == *m) {
            by_menu.push(format!("Record Key for {}", c.title));
        }
    }
    assert_eq!(recorders, by_menu);
    // Idle recorders say "Record"; the keys are shown as menus show them.
    assert_eq!(
        s.find("button", "Record Key for Save").unwrap().value,
        Some("Record".into())
    );
    assert_eq!(s.keys_of("Save").0, "⌘S");
    // The caption of a step-entry command.
    assert!(COMMANDS.iter().any(|c| c.context == KeyContext::StepEntry));
    assert!(
        all.iter()
            .any(|e| e.role == "text" && e.label == "step entry"),
        "a step entry caption"
    );
    assert_eq!(
        all.iter()
            .any(|e| e.role == "text" && e.label == "Step Editor"),
        shown().any(|c| c.context == KeyContext::StepEditor),
        "and one of the Step Editor's"
    );
    // The toggle, the buttons; no Learn MIDI.
    assert!(s.find("checkbox", RESERVE).is_some());
    for b in ["Save…", "Load…", "Reset All"] {
        assert!(s.find("button", b).is_some(), "{b}");
    }
    assert!(!all.iter().any(|e| e.label == "Learn MIDI"));
}

#[gpui::test]
fn the_window_is_720_wide_on_keys_and_500_elsewhere(cx: &mut TestAppContext) {
    let mut s = setup(cx);
    let w = |s: &mut Setup| {
        let mut vcx = s.vcx();
        vcx.update(|w, _| {
            (
                f32::from(w.bounds().size.width),
                f32::from(w.bounds().size.height),
            )
        })
    };
    let (width, height) = w(&mut s);
    assert_eq!(width, 720.);
    assert!(height >= 520., "{height}");
    s.click("tab", "Audio");
    assert_eq!(w(&mut s).0, 500.);
    s.click("tab", "Keys");
    assert_eq!(w(&mut s).0, 720.);
}

#[gpui::test]
fn a_changed_key_is_drawn_in_accent_and_reset_is_enabled(cx: &mut TestAppContext) {
    let mut s = setup(cx);
    // Unchanged: plain, Reset off.
    assert_eq!(s.keys_of("Save").1, None);
    assert!(!s.reset_of("Save").enabled);
    // Bind ⌥⌘J to a command by the model, as a loaded file would.
    s.app.update(&mut s.cx, |a, cx| {
        let mut prefs = std::mem::replace(&mut a.prefs, vizdaw_app::Prefs::in_memory());
        a.keys.record("file.save", "⌥⌘J", &mut prefs);
        a.prefs = prefs;
        cx.notify();
    });
    s.cx.run_until_parked();
    let (text, value) = s.keys_of("Save");
    assert_eq!(text, "⌥⌘J");
    assert_eq!(value.as_deref(), Some("changed"));
    let reset = s.reset_of("Save");
    assert!(reset.enabled);
    s.click_el(&reset);
    assert_eq!(s.chords("file.save"), ["⌘S"]);
    assert_eq!(s.keys_of("Save").1, None);
    assert!(!s.reset_of("Save").enabled);
}

// ---- the recorder ----

#[gpui::test]
fn a_recorded_key_binds_and_rebinds_the_window_keys(cx: &mut TestAppContext) {
    let mut s = setup(cx);
    s.record("Save");
    assert_eq!(
        s.find("button", "Record Key for Save").unwrap().value,
        Some("Press a key…".into())
    );
    s.keys("alt-j");
    assert_eq!(s.chords("file.save"), ["⌥J"]);
    assert_eq!(
        s.find("button", "Record Key for Save").unwrap().value,
        Some("Record".into())
    );
    assert_eq!(s.keys_of("Save"), ("⌥J".into(), Some("changed".into())));
    // Saved in the prefs, and the new key runs the command.
    let saved = s.app.read_with(&s.cx, |a, _| a.prefs.raw("keys").is_some());
    assert!(saved);
    let keys = s.app.read_with(&s.cx, |a, _| {
        vizdaw_gpui::menus::bindings(a.keys.keymap()).len()
    });
    assert!(keys > 0);
}

#[gpui::test]
fn recording_cmd_w_binds_it_and_closes_nothing(cx: &mut TestAppContext) {
    let mut s = setup(cx);
    s.record("Save");
    s.keys(&format!("{CMD}-w"));
    // Close has ⌘W: the recorder took the key, the window stayed, and
    // the clash is offered as Replace / Cancel.
    assert!(s.open_windows(), "no window closed");
    assert_eq!(s.chords("file.save"), ["⌘S"]);
    assert_eq!(
        s.app
            .read_with(&s.cx, |a, _| a.keys.pending().map(|p| p.id.clone())),
        Some("file.save".into())
    );
    s.click("button", "Replace");
    assert!(s.open_windows());
    assert_eq!(s.chords("file.save"), ["⌘W"]);
    assert_eq!(s.chords("file.close"), Vec::<String>::new());
    // Not recording any more: Close lost ⌘W (Save has it), so ⌘W no
    // longer closes the Settings window.
    s.keys(&format!("{CMD}-w"));
    assert!(s.handle().is_some(), "⌘W is Save now, not Close");
}

#[gpui::test]
fn escape_cancels_recording(cx: &mut TestAppContext) {
    let mut s = setup(cx);
    s.record("Save");
    s.keys("escape");
    assert_eq!(
        s.find("button", "Record Key for Save").unwrap().value,
        Some("Record".into())
    );
    assert_eq!(s.chords("file.save"), ["⌘S"]);
    // Escape does not close anything either.
    assert!(s.open_windows());
}

#[gpui::test]
fn an_unbindable_key_is_ignored_and_recording_goes_on(cx: &mut TestAppContext) {
    let mut s = setup(cx);
    s.record("Save");
    // Shift alone, and a key VizDAW does not bind (F13).
    s.keys("shift");
    s.keys("f13");
    assert_eq!(
        s.find("button", "Record Key for Save").unwrap().value,
        Some("Press a key…".into())
    );
    s.keys("alt-k");
    assert_eq!(s.chords("file.save"), ["⌥K"]);
}

#[gpui::test]
fn clicking_elsewhere_or_switching_tab_stops_recording(cx: &mut TestAppContext) {
    let mut s = setup(cx);
    s.record("Save");
    s.click("checkbox", RESERVE);
    assert_eq!(
        s.find("button", "Record Key for Save").unwrap().value,
        Some("Record".into())
    );
    s.record("Save");
    s.click("tab", "Audio");
    s.click("tab", "Keys");
    assert_eq!(
        s.find("button", "Record Key for Save").unwrap().value,
        Some("Record".into())
    );
}

#[gpui::test]
fn a_taken_key_offers_replace_and_cancel(cx: &mut TestAppContext) {
    let mut s = setup(cx);
    let message = "⌘Z is the key of “Undo”. Replace it?";
    s.record("Save");
    s.keys(&format!("{CMD}-z"));
    // Nothing changed yet; the message and both buttons show.
    assert_eq!(s.chords("file.save"), ["⌘S"]);
    assert!(s.find("text", message).is_some());
    assert!(s.find("button", "Replace").is_some());
    s.click("button", "Cancel");
    assert!(s.find("button", "Replace").is_none());
    assert!(s.find("text", message).is_none());
    assert_eq!(s.chords("edit.undo"), ["⌘Z"]);
    // Again, and Replace: Save has ⌘Z, Undo none.
    s.record("Save");
    s.keys(&format!("{CMD}-z"));
    s.click("button", "Replace");
    assert_eq!(s.chords("file.save"), ["⌘Z"]);
    assert_eq!(s.chords("edit.undo"), Vec::<String>::new());
    assert!(s.find("button", "Replace").is_none());
}

#[gpui::test]
fn reset_all_restores_the_defaults(cx: &mut TestAppContext) {
    let mut s = setup(cx);
    s.record("Save");
    s.keys("alt-j");
    s.app.update(&mut s.cx, |a, _| {
        let mut prefs = std::mem::replace(&mut a.prefs, vizdaw_app::Prefs::in_memory());
        a.keys.record("edit.undo", "⌥K", &mut prefs);
        a.prefs = prefs;
    });
    assert_eq!(s.chords("file.save"), ["⌥J"]);
    s.click("button", "Reset All");
    assert_eq!(s.chords("file.save"), ["⌘S"]);
    assert_eq!(s.chords("edit.undo"), ["⌘Z"]);
    assert_eq!(s.keys_of("Save").1, None);
    let fresh = Keymap::default();
    assert!(
        s.app
            .read_with(&s.cx, |a, _| a.keys.keymap().changed() == fresh.changed())
    );
}

// ---- chords from keystrokes ----

fn ks(text: &'static str) -> Keystroke {
    Keystroke::parse(text).unwrap()
}

#[test]
fn keystrokes_become_chord_text_as_macos_and_linux_name_them() {
    let t = |s: &'static str, mac: bool| take_for(&ks(s), mac);
    assert_eq!(t("cmd-shift-k", true), Take::Key("⇧⌘K".into()));
    assert_eq!(t("ctrl-alt-k", true), Take::Key("⌃⌥K".into()));
    // Elsewhere ctrl is ⌘ (the `secondary` key), as menus bind it.
    assert_eq!(t("ctrl-w", false), Take::Key("⌘W".into()));
    assert_eq!(t("ctrl-shift-s", false), Take::Key("⇧⌘S".into()));
    assert_eq!(t("super-w", false), Take::Ignore);
    assert_eq!(t("space", true), Take::Key("Space".into()));
    assert_eq!(t("enter", true), Take::Key("Return".into()));
    assert_eq!(t("backspace", true), Take::Key("Delete".into()));
    assert_eq!(t("delete", true), Take::Key("ForwardDelete".into()));
    assert_eq!(t("left", true), Take::Key("←".into()));
    assert_eq!(t("pageup", true), Take::Key("PageUp".into()));
    assert_eq!(t("f5", true), Take::Key("F5".into()));
    assert_eq!(t("2", true), Take::Key("2".into()));
    assert_eq!(t(",", true), Take::Key(",".into()));
    // Escape alone cancels; with a modifier it is a key.
    assert_eq!(t("escape", true), Take::Cancel);
    assert_eq!(t("shift-escape", true), Take::Key("⇧Escape".into()));
    // A key VizDAW cannot bind, and a lone modifier.
    assert_eq!(t("f13", true), Take::Ignore);
    assert_eq!(
        take_for(
            &Keystroke {
                key: "shift".into(),
                key_char: None,
                modifiers: Modifiers::none()
            },
            true
        ),
        Take::Ignore
    );
}

// ---- files ----

/// A panel backend that answers each panel with the next queued path.
#[derive(Default)]
struct Answers {
    paths: RefCell<Vec<PathBuf>>,
    shown: RefCell<Vec<(String, Option<&'static str>)>>,
}

impl PanelBackend for Answers {
    fn show(
        &self,
        spec: &PanelSpec,
        _place: &PanelPlace,
        _window: Option<AnyWindowHandle>,
        done: oneshot::Sender<Chosen>,
        _cx: &mut App,
    ) {
        self.shown
            .borrow_mut()
            .push((spec.prompt.to_owned(), spec.default_name));
        let answer = self.paths.borrow_mut().pop().map(|p| vec![p]);
        done.send(Ok(answer)).ok();
    }
}

fn answering(s: &mut Setup, paths: Vec<PathBuf>) -> Rc<Answers> {
    let a = Rc::new(Answers {
        paths: RefCell::new(paths),
        ..Default::default()
    });
    let backend: Rc<dyn PanelBackend> = a.clone();
    s.cx.update(|_, cx| set_backend(backend, cx));
    a
}

#[gpui::test]
fn save_and_load_use_the_panels_and_the_bindings_file(cx: &mut TestAppContext) {
    let mut s = setup(cx);
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("mine.vizkeys");
    let panels = answering(&mut s, vec![file.clone()]);
    s.record("Save");
    s.keys("alt-j");
    s.click("button", "Save…");
    assert_eq!(
        panels.shown.borrow().as_slice(),
        [("Save".to_owned(), Some("Key Bindings.vizkeys"))]
    );
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(
        text.contains("vizdaw_keys") && text.contains("⌥J"),
        "{text}"
    );
    // Load it back after a reset.
    s.click("button", "Reset All");
    assert_eq!(s.chords("file.save"), ["⌘S"]);
    *panels.paths.borrow_mut() = vec![file.clone()];
    s.click("button", "Load…");
    assert_eq!(panels.shown.borrow()[1].0, "Open");
    assert_eq!(s.chords("file.save"), ["⌥J"]);
    assert_eq!(s.keys_of("Save").1.as_deref(), Some("changed"));
    // A cancelled panel changes nothing.
    s.click("button", "Reset All");
    s.click("button", "Load…");
    assert_eq!(s.chords("file.save"), ["⌘S"]);
}

#[gpui::test]
fn a_failed_save_or_load_says_why_on_the_message_line(cx: &mut TestAppContext) {
    let mut s = setup(cx);
    let dir = tempfile::tempdir().unwrap();
    // A folder that does not exist: the save fails.
    let missing = dir.path().join("nope").join("a.vizkeys");
    answering(&mut s, vec![missing.clone()]);
    s.click("button", "Save…");
    let line = s
        .elements()
        .into_iter()
        .find(|e| e.role == "text" && e.label.contains("nope"))
        .expect("the message line");
    assert!(line.label.contains("a.vizkeys"), "{}", line.label);
    // A file that is no bindings file: nothing changes and it says so.
    let junk = dir.path().join("junk.vizkeys");
    std::fs::write(&junk, "hello").unwrap();
    answering(&mut s, vec![junk]);
    s.click("button", "Load…");
    assert_eq!(s.chords("file.save"), ["⌘S"]);
    assert!(
        s.elements().iter().all(|e| !e.label.contains("nope")),
        "the new message replaced the old one"
    );
}

// ---- the number row ----

#[gpui::test]
fn the_reserve_toggle_saves_and_routes(cx: &mut TestAppContext) {
    let mut s = setup(cx);
    assert_eq!(
        s.find("checkbox", RESERVE).unwrap().value.as_deref(),
        Some("off")
    );
    s.click("checkbox", RESERVE);
    assert_eq!(
        s.find("checkbox", RESERVE).unwrap().value.as_deref(),
        Some("on")
    );
    let (on, saved) = s.app.read_with(&s.cx, |a, _| {
        (
            a.keys.reserve_number_row(&a.prefs),
            a.prefs.reserve_number_row(),
        )
    });
    assert!(on && saved);
    // The app's routing reads it: during step entry "2" stays locator 2.
    let two = Chord::parse("2").unwrap();
    let entering = KeyPlace {
        step_entry: true,
        step_editor: false,
    };
    let route = |s: &mut Setup| {
        s.app.read_with(&s.cx, |a, _| {
            a.keys
                .keymap()
                .lookup(two, entering, a.keys.reserve_number_row(&a.prefs))
        })
    };
    assert_eq!(route(&mut s), Some("locator.go_2"));
    s.click("checkbox", RESERVE);
    assert_ne!(route(&mut s), Some("locator.go_2"));
}

// ---- Learn MIDI (slice 9d Task 8; `S/KeysSettingsView.swift:37-39,85-131`) ----

use vizdaw_gpui::settings_window::{
    LEARN_NO_DOCUMENT as NO_DOCUMENT, LEARN_NOT_LEARNABLE as NOT_LEARNABLE,
};

/// The core says a learn waits for `what`.
fn waiting(f: &FakeSession, what: &str) {
    f.set_surface_state(SurfaceStateRow {
        learning: Some(what.to_owned()),
        ..SurfaceStateRow::default()
    });
}

impl Setup {
    /// The Learn MIDI button of the command titled `title`.
    fn learn_of(&mut self, title: &str) -> Element {
        self.find("button", &format!("Learn MIDI for {title}"))
            .unwrap_or_else(|| panic!("no Learn MIDI for {title}"))
    }

    /// Scrolls the list until `title`'s Learn MIDI shows, then returns it.
    fn shown_learn_of(&mut self, title: &str) -> Element {
        let e = self.learn_of(title);
        let list = self.find("button", "Record Key for Save").unwrap();
        let dy = f32::from(e.bounds.center().y) - f32::from(list.bounds.center().y);
        let mut vcx = self.vcx();
        vcx.simulate_event(ScrollEvent {
            position: list.bounds.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(-dy))),
            ..ScrollEvent::default()
        });
        vcx.run_until_parked();
        self.learn_of(title)
    }

    /// Presses `title`'s Learn MIDI.
    fn learn(&mut self, title: &str) {
        let e = self.shown_learn_of(title);
        self.click_el(&e);
    }

    fn banner(&mut self) -> Option<Element> {
        self.elements()
            .into_iter()
            .find(|e| e.role == "text" && e.label.starts_with("Waiting for MIDI"))
    }

    fn learning(&mut self) -> bool {
        self.app
            .read_with(&self.cx, |a, _| a.store.learning_document().is_some())
    }

    fn close_document(&mut self) {
        self.doc
            .update(&mut self.cx, |_, window, _| window.remove_window())
            .unwrap();
        self.cx.run_until_parked();
    }
}

#[gpui::test]
fn learn_midi_is_disabled_without_a_document(cx: &mut TestAppContext) {
    let mut s = setup(cx);
    s.close_document();
    let undo = s.learn_of("Undo");
    assert!(!undo.enabled);
    assert_eq!(undo.value.as_deref(), Some(NO_DOCUMENT));
    // Its place: after the recorder, before Reset.
    let all = s.elements();
    let rec = all
        .iter()
        .position(|e| e.label == "Record Key for Undo")
        .unwrap();
    assert_eq!(all[rec + 1].label, "Learn MIDI for Undo");
    assert_eq!(all[rec + 2].label, "Reset");
    // A press does nothing.
    let undo = s.shown_learn_of("Undo");
    s.click_el(&undo);
    assert!(s.core.learned_commands().is_empty());
}

#[gpui::test]
fn learn_midi_is_disabled_for_a_command_with_a_dialog(cx: &mut TestAppContext) {
    let mut s = setup(cx);
    let open = s.learn_of("Open…");
    assert!(!open.enabled);
    assert_eq!(open.value.as_deref(), Some(NOT_LEARNABLE));
    let undo = s.learn_of("Undo");
    assert!(undo.enabled);
    assert_eq!(
        undo.value.as_deref(),
        Some("Learn a MIDI control (a pad or button) for Undo")
    );
}

#[gpui::test]
fn learn_midi_learns_into_the_front_document(cx: &mut TestAppContext) {
    let mut s = setup(cx);
    waiting(&s.fake, "Undo");
    let front = s.app.read_with(&s.cx, |a, _| a.store.front());
    let doc = s.doc.read_with(&s.cx, |v, _| v.doc()).unwrap();
    assert_eq!(front, Some(doc));
    s.learn("Undo");
    assert_eq!(s.fake.focus_calls(), 1);
    assert_eq!(s.core.learned_commands(), ["edit.undo"]);
    let owner = s.app.read_with(&s.cx, |a, _| a.store.learning_document());
    assert_eq!(owner, Some(doc));
}

#[gpui::test]
fn the_keys_tab_shows_the_banner_and_cancel(cx: &mut TestAppContext) {
    let mut s = setup(cx);
    waiting(&s.fake, "Undo");
    assert!(s.banner().is_none());
    s.learn("Undo");
    let banner = s.banner().expect("the banner");
    assert_eq!(
        banner.label,
        "Waiting for MIDI for Undo\u{2026} move a control (Esc cancels)"
    );
    // Under the reserve toggle, above the list.
    let all = s.elements();
    let toggle = all
        .iter()
        .position(|e| e.role == "checkbox" && e.label == RESERVE)
        .unwrap();
    assert_eq!(all[toggle + 1].label, banner.label);
    assert!(all[toggle].bounds.origin.y < banner.bounds.origin.y);
    let save = s.find("button", "Save…").unwrap();
    assert!(banner.bounds.origin.y < save.bounds.origin.y);
    s.click("button", "Cancel");
    assert_eq!(s.core.learn_cancels(), 1);
    assert!(!s.learning());
    assert!(s.banner().is_none());
}

#[gpui::test]
fn escape_cancels_the_learn_but_not_while_recording(cx: &mut TestAppContext) {
    let mut s = setup(cx);
    waiting(&s.fake, "Undo");
    s.learn("Undo");
    assert!(s.learning());
    // Recording: Esc cancels the recording, not the learn.
    s.record("Undo");
    assert_eq!(
        s.find("button", "Record Key for Undo").unwrap().value,
        Some("Press a key…".into())
    );
    s.keys("escape");
    assert_eq!(
        s.find("button", "Record Key for Undo").unwrap().value,
        Some("Record".into())
    );
    assert_eq!(s.chords("edit.undo"), ["⌘Z"]);
    assert_eq!(s.core.learn_cancels(), 0);
    assert!(s.learning());
    // Not recording: Esc cancels the learn.
    s.keys("escape");
    assert_eq!(s.core.learn_cancels(), 1);
    assert!(!s.learning());
    assert!(s.banner().is_none());
    // And recording after it still records (and Esc still stops it).
    s.record("Undo");
    s.keys("escape");
    assert_eq!(
        s.find("button", "Record Key for Undo").unwrap().value,
        Some("Record".into())
    );
    assert_eq!(s.core.learn_cancels(), 1);
    assert!(s.open_windows());
}

#[gpui::test]
fn a_refused_learn_is_midi_learn_failed(cx: &mut TestAppContext) {
    let mut s = setup(cx);
    s.core.fail_learn_command(VizError::Model {
        message: "Undo cannot be learned now.".into(),
    });
    s.learn("Undo");
    let vcx = s.vcx();
    vcx.run_until_parked();
    assert_eq!(
        vcx.pending_prompt(),
        Some((
            "MIDI Learn Failed".to_owned(),
            "Undo cannot be learned now.".to_owned()
        ))
    );
    // On the Settings window, not the document's.
    let settings: AnyWindowHandle = s.handle().unwrap().into();
    let shown: Vec<AnyWindowHandle> =
        s.cx.update(|_, cx| vizdaw_gpui::alerts::showing(cx))
            .into_iter()
            .map(|(w, _)| w)
            .collect();
    assert_eq!(shown, [settings], "the alert is the Settings window's");
    vcx.simulate_prompt_answer("OK");
    vcx.run_until_parked();
    assert!(!s.learning());
    assert!(s.banner().is_none());
}

// ---- Edit in Settings › (Help slice Task 11) ----

/// Runs `keys.edit` as the control channel does.
fn keys_edit(s: &mut Setup, command: &str) {
    use core_control::protocol::{RawRequest, RequestId};
    let raw = RawRequest {
        id: RequestId::Num(1),
        cmd: "command.run".into(),
        params: serde_json::json!({"id": "keys.edit", "params": {"command": command}})
            .as_object()
            .unwrap()
            .clone(),
    };
    let command = core_control::validate(&raw).expect("keys.edit validates");
    let handled =
        s.cx.update(|_, cx| vizdaw_gpui::control::handle(&command, cx));
    assert!(
        matches!(handled, vizdaw_gpui::control::Handled::Reply(Ok(_))),
        "{handled:?}"
    );
    s.cx.run_until_parked();
}

fn selected_key(s: &mut Setup) -> Option<&'static str> {
    let h = s.handle().unwrap();
    h.read_with(&s.cx, |v, _| v.selected_key()).unwrap()
}

fn title_of(id: &str) -> &'static str {
    COMMANDS.iter().find(|c| c.id == id).unwrap().title
}

#[gpui::test]
fn keys_edit_opens_keys_with_the_row_selected(cx: &mut TestAppContext) {
    let mut s = setup(cx);
    keys_edit(&mut s, "track.delete");
    let h = s.handle().unwrap();
    assert_eq!(
        h.read_with(&s.cx, |v, _| v.tab()).unwrap(),
        SettingsTab::Keys
    );
    assert_eq!(selected_key(&mut s), Some("track.delete"));
    let title = title_of("track.delete");
    let row = s
        .elements()
        .into_iter()
        .find(|e| e.role == "row" && e.label == title)
        .expect("the row is in the tree");
    assert!(row.selected);
    let visible = h
        .read_with(&s.cx, |v, _| v.registry().borrow().visible_part(&row))
        .unwrap();
    assert!(visible.is_some(), "the row is scrolled into view");
    // No other row is selected.
    let n = s
        .elements()
        .iter()
        .filter(|e| e.role == "row" && e.selected)
        .count();
    assert_eq!(n, 1);
}

#[gpui::test]
fn keys_edit_with_settings_open_on_another_tab_switches_to_keys(cx: &mut TestAppContext) {
    let mut s = setup(cx);
    s.cx.update(|_, cx| open_settings(Some(SettingsTab::Appearance), cx));
    s.cx.run_until_parked();
    let h = s.handle().unwrap();
    assert_eq!(
        h.read_with(&s.cx, |v, _| v.tab()).unwrap(),
        SettingsTab::Appearance
    );
    keys_edit(&mut s, "window.mixer");
    assert_eq!(
        h.read_with(&s.cx, |v, _| v.tab()).unwrap(),
        SettingsTab::Keys
    );
    assert_eq!(selected_key(&mut s), Some("window.mixer"));
    let title = title_of("window.mixer");
    assert!(
        s.elements()
            .iter()
            .any(|e| e.role == "row" && e.label == title && e.selected)
    );
}

#[gpui::test]
fn keys_edit_records_nothing(cx: &mut TestAppContext) {
    let mut s = setup(cx);
    let before = s.app.read_with(&s.cx, |a, _| {
        (
            format!("{:?}", a.prefs),
            COMMANDS
                .iter()
                .map(|c| (c.id, s_chords(a, c.id)))
                .collect::<Vec<_>>(),
        )
    });
    keys_edit(&mut s, "track.delete");
    let h = s.handle().unwrap();
    assert!(!h.read_with(&s.cx, |v, _| v.is_recording()).unwrap());
    let after = s.app.read_with(&s.cx, |a, _| {
        (
            format!("{:?}", a.prefs),
            COMMANDS
                .iter()
                .map(|c| (c.id, s_chords(a, c.id)))
                .collect::<Vec<_>>(),
        )
    });
    assert_eq!(before, after);
}

fn s_chords(a: &AppState, id: &str) -> Vec<String> {
    a.keys.keymap().chords(id).iter().map(Chord::text).collect()
}

/// Beside a pattern its commands take a key, and act on what the Step
/// Editor has selected; not the ones that need values.
#[gpui::test]
fn pattern_commands_take_a_key(cx: &mut TestAppContext) {
    use vizdaw_ffi::events::{EventKindRow, EventRow};
    use vizdaw_ffi::pattern::PatternRow;
    let mut s = setup(cx);
    let row = EventRow {
        pattern: Some(PatternRow {
            phase: 0,
            swing: 50,
            rows: vec![],
        }),
        ..EventRow::blank(900, 0, EventKindRow::MidiRegion)
    };
    s.fake.set_events(3, 30, vec![row]);
    let app = s.app.clone();
    app.update(&mut s.cx, |a, cx| {
        let id = a.store.front().expect("a song");
        a.store.with_document(id, |d, _| d.undo());
        assert!(a.store.in_song().pattern);
        cx.notify();
    });
    let all = s.elements();
    let takes = |title: &str| {
        all.iter()
            .any(|e| e.label == format!("Record Key for {title}"))
    };
    assert!(takes("Turn Row") && takes("Toggle Step") && takes("Step Editor"));
    assert!(!takes("Change Steps") && !takes("Change Row") && !takes("Change Swing"));
    assert!(all.iter().any(|e| e.label.starts_with("Record Key for ")));
}
