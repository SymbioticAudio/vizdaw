//! The transport bar: its controls as the Swift bar names them, the
//! shuttle buttons, Loop, the Position and Edit fields, and folding into
//! », driven through GPUI's test platform with the scripted session.

use std::sync::Arc;
use std::time::Duration;

use gpui::{
    Entity, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, WindowHandle,
    px, size,
};
use serde_json::Value;
use vizdaw_app::DocumentStore;
use vizdaw_app::testing::{FakeSession, demo_fake};
use vizdaw_gpui::{AppState, DocumentWindow};

/// One bar of 4/4, in ticks.
const BAR: i64 = 61_440;

struct Setup {
    fake: Arc<FakeSession>,
    app: Entity<AppState>,
    window: WindowHandle<DocumentWindow>,
    cx: VisualTestContext,
}

/// A width the whole standard bar fits (Swift `TransportRowTests`: "at
/// 1,600 pt nothing folds"; the default window is 1440).
const WIDE: f32 = 1920.;

/// The app with one demo document window over `fake`.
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

impl Setup {
    fn tree(&mut self) -> Vec<Value> {
        let tree = self
            .window
            .read_with(&self.cx, |v, _| v.registry().borrow().tree())
            .unwrap();
        tree["nodes"].as_array().unwrap().clone()
    }

    fn node(&mut self, role: &str, label: &str) -> Option<Value> {
        self.tree()
            .into_iter()
            .find(|n| n["role"] == role && n["label"] == label)
    }

    fn has(&mut self, role: &str, label: &str) -> bool {
        self.node(role, label).is_some()
    }

    /// A node's `value`.
    fn value(&mut self, role: &str, label: &str) -> Value {
        self.node(role, label)
            .unwrap_or_else(|| panic!("no {role} {label:?}"))["value"]
            .clone()
    }

    fn focused(&mut self, label: &str) -> bool {
        self.node("textfield", label)
            .unwrap_or_else(|| panic!("no field {label:?}"))["focused"]
            == true
    }

    fn center(&mut self, role: &str, label: &str) -> Point<Pixels> {
        let id = self
            .node(role, label)
            .unwrap_or_else(|| panic!("no {role} {label:?} in {:?}", self.tree()))["id"]
            .as_str()
            .unwrap()
            .to_owned();
        self.window
            .read_with(&self.cx, |v, _| {
                v.registry().borrow().resolve(&id).unwrap().bounds.center()
            })
            .unwrap()
    }

    fn click_with(&mut self, role: &str, label: &str, modifiers: Modifiers) {
        let at = self.center(role, label);
        self.cx.simulate_click(at, modifiers);
        self.cx.run_until_parked();
    }

    fn click(&mut self, role: &str, label: &str) {
        self.click_with(role, label, Modifiers::none());
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }

    fn doc(&self) -> vizdaw_app::DocId {
        self.window.read_with(&self.cx, |v, _| v.doc()).unwrap()
    }

    fn with_doc<R>(&mut self, f: impl FnOnce(&vizdaw_app::DocumentModel) -> R) -> R {
        let doc = self.doc();
        self.app
            .read_with(&self.cx, |a, _| f(a.store.document(doc).unwrap()))
    }

    fn status(&mut self) -> Option<String> {
        self.with_doc(|d| d.status().map(String::from))
    }

    fn keys_enabled(&mut self) -> bool {
        self.with_doc(|d| d.transport_keys_enabled())
    }

    fn locates(&self) -> Vec<String> {
        self.fake
            .calls()
            .into_iter()
            .filter(|c| c.starts_with("locate("))
            .collect()
    }

    fn resize(&mut self, width: f32) {
        self.cx.simulate_resize(size(px(width), px(640.)));
        self.cx.run_until_parked();
    }
}

#[gpui::test]
fn the_bar_names_its_controls_as_the_swift_bar(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    for label in ["Return to Start", "Rewind", "Fast Forward", "Play", "Loop"] {
        assert!(s.has("button", label), "no {label} in {:?}", s.tree());
    }
    // The bar has one Play/Stop button, as Swift's.
    assert!(!s.has("button", "Stop and Return"));
    assert!(!s.has("button", "Stop"));
    for (label, value) in [("Bar Readout", "1.1.0"), ("Time Readout", "0:00.000")] {
        assert_eq!(s.value("text", label), value, "{label}");
    }
    // Tempo and Sig are fields (a double-click edits them).
    for (label, value) in [("Tempo Readout", "120.00"), ("Signature Readout", "4/4")] {
        assert_eq!(s.value("textfield", label), value, "{label}");
        assert!(!s.focused(label));
    }
    assert_eq!(s.value("textfield", "Position"), "1.1.0");
    assert_eq!(s.value("textfield", "Edit In"), "");
    assert_eq!(s.value("textfield", "Edit Out"), "");
    assert!(!s.focused("Position"));
    assert_eq!(s.value("button", "Loop"), "off");
    // The standard bar fits a wide window: nothing folds.
    s.resize(WIDE);
    assert!(!s.has("button", "More Transport Items"));
    // Playing flips Play to Stop.
    s.click("button", "Play");
    assert!(s.has("button", "Stop"));
    assert!(!s.has("button", "Play"));
}

#[gpui::test]
fn fast_forward_click_steps_a_bar(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    s.click("button", "Fast Forward");
    assert_eq!(s.fake.step_bars(), vec![true]);
    s.click("button", "Rewind");
    assert_eq!(s.fake.step_bars(), vec![true, false]);
    assert_eq!(s.fake.hold_ends(), 0);
    // A press released outside the button with no wind moves nothing.
    let at = s.center("button", "Fast Forward");
    s.cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    s.cx.simulate_mouse_up(
        gpui::point(px(900.), px(600.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    s.cx.run_until_parked();
    assert_eq!(s.fake.step_bars(), vec![true, false]);
    // Return to Start goes to 0.
    s.click("button", "Fast Forward");
    s.click("button", "Return to Start");
    assert_eq!(s.locates().last().map(String::as_str), Some("locate(0)"));
}

#[gpui::test]
fn shift_click_fast_forward_without_markers_says_so(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    s.click_with("button", "Fast Forward", Modifiers::shift());
    assert_eq!(s.status().as_deref(), Some("No marker after the position."));
    assert!(s.fake.step_bars().is_empty());
    // With a marker ahead, it goes there.
    s.fake.set_marker_ticks(vec![3 * BAR]);
    s.click_with("button", "Fast Forward", Modifiers::shift());
    assert_eq!(s.locates(), vec![format!("locate({})", 3 * BAR)]);
}

#[gpui::test]
fn a_hold_winds_and_lands_once(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    let at = s.center("button", "Fast Forward");
    s.cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    s.cx.run_until_parked();
    for _ in 0..10 {
        s.cx.executor().advance_clock(Duration::from_millis(100));
        s.cx.run_until_parked();
    }
    assert!(!s.fake.winds().is_empty(), "a held button winds");
    assert!(s.fake.winds().iter().all(|q| *q > 0.0));
    assert_eq!(s.fake.hold_ends(), 0);
    s.cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    s.cx.run_until_parked();
    assert_eq!(s.fake.hold_ends(), 1, "the release lands once");
    assert!(s.fake.step_bars().is_empty(), "a hold steps no bar");
    // The hold is over: time passing winds no more.
    let winds = s.fake.winds().len();
    s.cx.executor().advance_clock(Duration::from_millis(500));
    s.cx.run_until_parked();
    assert_eq!(s.fake.winds().len(), winds);
    assert_eq!(s.fake.hold_ends(), 1);
}

#[gpui::test]
fn a_hold_ends_when_the_window_loses_the_keyboard(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    let at = s.center("button", "Rewind");
    s.fake.set_transport(|t| t.tick = 8 * BAR);
    s.cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    for _ in 0..8 {
        s.cx.executor().advance_clock(Duration::from_millis(100));
        s.cx.run_until_parked();
    }
    assert!(!s.fake.winds().is_empty());
    s.cx.deactivate_window();
    s.cx.run_until_parked();
    assert_eq!(s.fake.hold_ends(), 1);
    let winds = s.fake.winds().len();
    s.cx.executor().advance_clock(Duration::from_millis(500));
    s.cx.run_until_parked();
    assert_eq!(s.fake.winds().len(), winds);
}

#[gpui::test]
fn a_hold_lands_when_the_window_closes(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    let at = s.center("button", "Fast Forward");
    s.cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    for _ in 0..8 {
        s.cx.executor().advance_clock(Duration::from_millis(100));
        s.cx.run_until_parked();
    }
    assert!(!s.fake.winds().is_empty());
    s.cx.dispatch_action(vizdaw_gpui::CloseWindow);
    s.cx.run_until_parked();
    s.cx.cx.update(|_| {});
    assert_eq!(s.fake.count("close"), 1);
    assert_eq!(s.fake.hold_ends(), 1);
    let winds = s.fake.winds().len();
    s.cx.executor().advance_clock(Duration::from_millis(500));
    s.cx.run_until_parked();
    assert_eq!(s.fake.winds().len(), winds);
}

#[gpui::test]
fn held_shift_period_steps_and_its_key_up_lands(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    s.keys("shift-. shift-.");
    assert_eq!(s.fake.key_steps(), vec![true, true]);
    s.cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("shift-.").unwrap(),
    });
    s.cx.run_until_parked();
    assert_eq!(s.fake.hold_ends(), 1);
    s.keys("shift-,");
    assert_eq!(s.fake.key_steps(), vec![true, true, false]);
}

#[gpui::test]
fn loop_toggles_and_shows_on(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    s.click("button", "Loop");
    assert!(s.fake.looped());
    assert!(s.with_doc(|d| d.looping()));
    assert_eq!(s.value("button", "Loop"), "on");
    // L, its key, turns it off again.
    s.keys("l");
    assert!(!s.fake.looped());
    assert_eq!(s.value("button", "Loop"), "off");
}

#[gpui::test]
fn the_first_click_into_a_field_selects_all(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    s.click("textfield", "Position");
    assert!(s.focused("Position"));
    assert!(!s.keys_enabled(), "the field is a text-editing owner");
    // Typing replaces the whole text.
    s.keys("5");
    assert_eq!(s.value("textfield", "Position"), "5");
    // P focuses Position with all its text selected, from the keyboard.
    s.keys("escape");
    assert!(!s.focused("Position"));
    s.keys("p");
    assert!(s.focused("Position"));
    s.keys("7");
    assert_eq!(s.value("textfield", "Position"), "7");
    s.keys("escape e");
    assert!(s.focused("Edit In"));
}

#[gpui::test]
fn return_commits_the_typed_position(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    // Unchanged text commits nothing.
    s.click("textfield", "Position");
    s.keys("enter");
    assert!(s.locates().is_empty());
    s.click("textfield", "Position");
    s.keys("5 enter");
    assert_eq!(s.locates(), vec![format!("locate({})", 4 * BAR)]);
    assert!(!s.focused("Position"));
    assert!(s.keys_enabled());
    assert_eq!(s.value("textfield", "Position"), "5.1.0");
    // The keyboard is back with the window: Space plays.
    s.keys("space");
    assert_eq!(s.fake.count("play(3)"), 1);
    // Bad text says why and moves nothing.
    s.keys("space");
    s.click("textfield", "Position");
    s.keys("x enter");
    assert_eq!(
        s.status().as_deref(),
        Some("\u{201c}x\u{201d} is not a position (bar.beat.unit).")
    );
    assert_eq!(s.locates().len(), 1);
    // Edit Out before Edit In is refused; Tab commits Edit In and moves on.
    s.click("textfield", "Edit Out");
    s.keys("3 enter");
    assert_eq!(s.status().as_deref(), Some("Set Edit In first."));
    s.click("textfield", "Edit In");
    s.keys("2 tab");
    assert!(s.focused("Edit Out"));
    assert_eq!(s.value("textfield", "Edit In"), "2.1.0");
    s.keys("1 enter");
    assert_eq!(
        s.status().as_deref(),
        Some("Edit Out must be after Edit In.")
    );
    let range = s.with_doc(|d| d.selection().time_range.map(|r| (r.start, r.end)));
    assert_eq!(range, Some((BAR, 2 * BAR)));
}

#[gpui::test]
fn escape_and_clicking_away_cancel_the_field(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    s.click("textfield", "Position");
    s.keys("7 escape");
    assert!(s.locates().is_empty());
    assert!(!s.focused("Position"));
    assert!(s.keys_enabled());
    assert_eq!(s.value("textfield", "Position"), "1.1.0");

    s.click("textfield", "Position");
    s.keys("7");
    s.click("textfield", "Tempo Readout");
    assert!(s.locates().is_empty());
    assert!(!s.focused("Position"));
    assert!(s.keys_enabled());
    assert_eq!(s.value("textfield", "Position"), "1.1.0");

    // A click on a bar button ends the edit, then the button acts.
    s.click("textfield", "Position");
    s.keys("7");
    s.click("button", "Play");
    assert!(s.locates().is_empty());
    assert_eq!(s.fake.count("play(3)"), 1);
    assert!(s.keys_enabled());

    // The window losing the keyboard cancels too.
    s.click("textfield", "Edit In");
    s.keys("3");
    s.cx.deactivate_window();
    s.cx.run_until_parked();
    assert!(s.keys_enabled());
    assert_eq!(s.value("textfield", "Edit In"), "");
    assert_eq!(s.fake.count("set_selection"), 0);
}

#[gpui::test]
fn a_field_that_folds_away_cancels_its_edit(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    s.click("textfield", "Edit In");
    s.keys("3");
    s.resize(600.);
    assert!(!s.has("textfield", "Edit In"));
    assert!(s.keys_enabled(), "a hidden field gives up the keyboard");
    s.keys("enter");
    assert_eq!(s.fake.count("set_selection"), 0);
    s.resize(WIDE);
    assert_eq!(s.value("textfield", "Edit In"), "");
    assert!(!s.focused("Edit In"));
    // A folded field's key opens » at it (slice 8b controller ruling).
    s.resize(600.);
    s.keys("p");
    assert_eq!(s.status(), None);
    assert!(s.has("group", "Position Field"), "{:?}", s.tree());
    assert!(s.focused("Position"));
    s.keys("escape");
    assert!(s.keys_enabled());
}

#[gpui::test]
fn bare_keys_wait_while_a_field_has_the_keyboard(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    s.click("textfield", "Position");
    s.keys("space l shift-. p");
    assert_eq!(s.fake.count("play(3)"), 0);
    assert!(!s.fake.looped());
    assert!(s.fake.key_steps().is_empty());
    assert!(s.focused("Position"));
    let text = s.value("textfield", "Position");
    assert!(text.as_str().unwrap().starts_with(" l"), "{text}");
    // The menu's Loop waits too, and says why.
    s.cx.dispatch_action(vizdaw_gpui::RunCommand::new("transport.loop"));
    s.cx.run_until_parked();
    assert!(!s.fake.looped());
    assert_eq!(
        s.status().as_deref(),
        Some("A text field has the keyboard.")
    );
}

/// ⇧Space (Play from Selection) and ⌥Space (Play Selection) have no ⌘ or
/// ⌃: a field that has the keyboard types their space (Swift's bare-key
/// rule), in the transport fields and the track rename alike.
#[gpui::test]
fn shifted_and_option_space_type_into_a_field(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    s.click("textfield", "Position");
    s.keys("x shift-space");
    // ⌥Space types a no-break space on a Mac keyboard: the test platform
    // has no character for ⌥ keys unless told.
    let option_space = gpui::Keystroke {
        modifiers: Modifiers::alt(),
        key: "space".into(),
        key_char: Some("\u{a0}".into()),
    };
    s.cx.dispatch_keystroke(s.window.into(), option_space);
    s.cx.run_until_parked();
    s.keys("y");
    assert_eq!(s.value("textfield", "Position"), "x \u{a0}y");
    assert_eq!(s.status(), None);
    assert!(s.fake.plays_from().is_empty());
    assert_eq!(s.fake.count("play(3)"), 0);
    s.keys("escape");

    s.window
        .update(&mut s.cx, |v, window, cx| v.begin_rename(30, window, cx))
        .unwrap();
    s.cx.run_until_parked();
    s.cx.simulate_input("LEAD");
    s.keys("shift-space");
    s.cx.simulate_input("VOX");
    s.keys("enter");
    assert_eq!(s.status(), None);
    assert!(s.fake.plays_from().is_empty());
    let renamed = s.with_doc(|d| d.lanes().iter().any(|l| l.name == "LEAD VOX"));
    assert!(renamed, "the space was typed into the name");
}

#[gpui::test]
fn a_narrow_window_folds_the_last_items_into_more(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    // Wide enough for Bar in its widest text (slice 10t).
    s.resize(640.);
    assert!(s.has("button", "More Transport Items"));
    for label in ["Position", "Edit In", "Edit Out"] {
        assert!(!s.has("textfield", label), "{label} folds");
    }
    for label in ["Return to Start", "Rewind", "Fast Forward", "Play", "Loop"] {
        assert!(s.has("button", label), "{label} stays");
    }
    assert!(s.has("text", "Bar Readout"));
    // A click opens the » menu of the folded items.
    assert!(!s.has("menuitem", "Position Field"));
    s.click("button", "More Transport Items");
    assert!(s.has("menuitem", "Position Field"));
    assert!(s.has("menuitem", "Edit In and Out"));
    s.keys("escape");
    assert!(!s.has("menuitem", "Position Field"));
    // Wide again: nothing folds.
    s.resize(WIDE);
    assert!(!s.has("button", "More Transport Items"));
    assert!(s.has("textfield", "Edit Out"));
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
fn held_keys_do_nothing_while_a_file_panel_is_up(cx: &mut TestAppContext) {
    use vizdaw_gpui::file_panels::{PanelBackend, PanelPlace, choose, set_backend};
    let mut s = setup(cx, demo_fake());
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
    // The window's own key-down handler (held Fast Forward) is off too.
    s.keys("shift-.");
    assert!(s.fake.key_steps().is_empty());
    held.done
        .borrow_mut()
        .pop()
        .unwrap()
        .send(Ok(None))
        .unwrap();
    s.cx.run_until_parked();
    s.keys("shift-.");
    assert_eq!(s.fake.key_steps(), vec![true]);
}

impl Setup {
    /// Lets the poll and the idle tick run (it waits at least 50 ms of
    /// real time) until `done`.
    fn poll_until(&mut self, what: &str, done: impl Fn(&mut Setup) -> bool) {
        for _ in 0..40 {
            if done(self) {
                return;
            }
            std::thread::sleep(Duration::from_millis(60));
            self.cx.executor().advance_clock(Duration::from_millis(250));
            self.cx.run_until_parked();
        }
        panic!("no {what} in {:?}", self.tree());
    }

    fn faults_open(&mut self) -> bool {
        self.with_doc(vizdaw_app::DocumentModel::shows_faults)
    }
}

const PROBLEM: &str = "Media/a.wav: the file could not be read";
const FAULT: &str = "stream-underrun";
const REPORT: &str = "Song: a note past the end was dropped";

/// Slice 8b Task 1 (Swift `FaultsItem`): Faults shows only with faults or
/// a report, in the warning tint for a report and the error tint with
/// faults; a click opens the popover of every line, and Esc, a click
/// elsewhere or the button again close it.
#[gpui::test]
fn faults_shows_its_lines_in_a_popover(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    s.resize(WIDE);
    assert!(!s.has("button", "Faults"), "no lines, no Faults");
    s.fake.set_idle_problems(vec![PROBLEM.into()]);
    s.poll_until("Faults", |s| s.has("button", "Faults"));
    assert_eq!(s.value("button", "Faults"), "warning");
    // Faults and a compile report come with playing (the poll reads the
    // transport then).
    s.fake.set_transport(|t| {
        t.faults = vec![FAULT.into()];
        t.report = vec![REPORT.into()];
    });
    s.click("button", "Play");
    s.poll_until("the error tint", |s| s.value("button", "Faults") == "error");
    s.click("button", "Stop");
    assert!(!s.has("text", PROBLEM), "closed until clicked");
    s.click("button", "Faults");
    assert!(s.faults_open());
    for line in [FAULT, REPORT, PROBLEM] {
        assert!(s.has("text", line), "no {line:?} in {:?}", s.tree());
    }
    // In Swift's order: faults, report, problems.
    let lines: Vec<String> = s
        .tree()
        .into_iter()
        .filter(|n| n["role"] == "text")
        .filter_map(|n| n["label"].as_str().map(String::from))
        .filter(|l| [FAULT, REPORT, PROBLEM].contains(&l.as_str()))
        .collect();
    assert_eq!(lines, [FAULT, REPORT, PROBLEM]);
    s.keys("escape");
    assert!(!s.has("text", PROBLEM) && !s.faults_open());
    // The button again closes it.
    s.click("button", "Faults");
    assert!(s.has("text", PROBLEM));
    s.click("button", "Faults");
    assert!(!s.has("text", PROBLEM));
    // A click elsewhere closes it.
    s.click("button", "Faults");
    s.cx.simulate_click(gpui::point(px(700.), px(500.)), Modifiers::none());
    s.cx.run_until_parked();
    assert!(!s.has("text", PROBLEM) && !s.faults_open());
}

/// Folded, Faults is a » action that opens the same popover.
#[gpui::test]
fn folded_faults_is_an_action_in_more(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    s.resize(WIDE);
    s.fake.set_idle_problems(vec![PROBLEM.into()]);
    s.poll_until("Faults", |s| s.has("button", "Faults"));
    s.resize(600.);
    assert!(!s.has("button", "Faults"), "folds");
    s.click("button", "More Transport Items");
    assert_eq!(
        s.node("menuitem", "Faults").unwrap()["enabled"],
        true,
        "enabled with a report"
    );
    s.click("menuitem", "Faults");
    assert!(!s.has("menuitem", "Faults"), "the menu closed");
    assert!(s.has("text", PROBLEM), "the popover opened");
    s.keys("escape");
    assert!(!s.has("text", PROBLEM));
}

/// Faults is the document window's only (Swift `documentOnly`).
#[gpui::test]
fn the_mixer_window_has_no_faults(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    s.resize(WIDE);
    s.fake.set_idle_problems(vec![PROBLEM.into()]);
    s.poll_until("Faults", |s| s.has("button", "Faults"));
    let doc = s.doc();
    let app = s.app.clone();
    let mixer =
        s.cx.update(|_, cx| DocumentWindow::open_mixer(&app, doc, cx).unwrap());
    s.cx.run_until_parked();
    let mcx = VisualTestContext::from_window(mixer.into(), &s.cx);
    mcx.run_until_parked();
    let tree = mixer
        .read_with(&mcx, |v, _| v.registry().borrow().tree())
        .unwrap();
    let nodes = tree["nodes"].as_array().unwrap();
    assert!(
        !nodes
            .iter()
            .any(|n| n["role"] == "button" && n["label"] == "Loop"),
        "the Mixer window draws no bar: {tree}"
    );
    assert!(
        !nodes.iter().any(|n| n["label"] == "Faults"),
        "no Faults: {tree}"
    );
}

/// Faults going (its report cleared) takes its open popover with it: the
/// next lines do not open it by themselves.
#[gpui::test]
fn faults_going_closes_its_popover(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    s.resize(WIDE);
    s.fake.set_transport(|t| t.report = vec![REPORT.into()]);
    s.click("button", "Play");
    s.poll_until("Faults", |s| s.has("button", "Faults"));
    s.click("button", "Faults");
    assert!(s.has("text", REPORT));
    s.fake.set_transport(|t| t.report = vec![]);
    s.poll_until("no Faults", |s| !s.has("button", "Faults"));
    assert!(!s.faults_open());
}

// Slice 8b Task 2: the Record part of the cluster, Replace/Overdub,
// Count-in and the Step Entry summary.

/// The demo with Song (3)'s two tracks armed: Groove a stereo audio
/// input, Chords a MIDI one.
fn armed_fake() -> FakeSession {
    use vizdaw_app::testing::lane_row;
    use vizdaw_ffi::edit::LaneInputRow;
    let f = demo_fake();
    let mut groove = lane_row(30, "Groove", false);
    groove.arm = true;
    groove.input = Some(LaneInputRow::Audio {
        first: 0,
        stereo: true,
        return_of: None,
    });
    let mut chords = lane_row(31, "Chords", false);
    chords.arm = true;
    chords.input = Some(LaneInputRow::Midi {
        port: None,
        channel: None,
    });
    f.set_lanes(3, vec![groove, chords]);
    f
}

/// Bytes a second the armed stereo track records (48 kHz, 24-bit).
const STEREO_RATE: u64 = 288_000;

impl Setup {
    fn update_model(&mut self, f: impl FnOnce(&mut vizdaw_app::DocumentModel)) {
        let doc = self.doc();
        self.app.update(&mut self.cx, |a, cx| {
            a.store.with_document(doc, |d, _| f(d));
            cx.notify();
        });
        self.cx.run_until_parked();
    }

    /// Every window's bar is `items` (`ui.set_transport_bar`'s text).
    fn set_bar(&mut self, items: &str) {
        let bar = vizdaw_app::transport_bar::TransportLayout::parse(items).unwrap();
        self.app.update(&mut self.cx, |a, cx| {
            a.prefs.set_transport_bar(&bar).unwrap();
            cx.notify();
        });
        self.cx.run_until_parked();
    }

    fn enabled(&mut self, role: &str, label: &str) -> bool {
        self.node(role, label)
            .unwrap_or_else(|| panic!("no {role} {label:?} in {:?}", self.tree()))["enabled"]
            == true
    }

    fn recording(&mut self) -> bool {
        self.with_doc(|d| d.record().is_recording())
    }

    /// A text node whose label starts with `prefix`.
    fn text_starting(&mut self, prefix: &str) -> Option<String> {
        self.tree()
            .into_iter()
            .filter(|n| n["role"] == "text")
            .filter_map(|n| n["label"].as_str().map(String::from))
            .find(|l| l.starts_with(prefix))
    }
}

const RECORD_BAR: &str = "cluster,loop,replace_overdub,count_in,separator,summary,space,faults";

/// The cluster's Record and the record items as the Swift bar names them
/// (`V/RecordControls.swift:12-64`, `V/TransportItemViews.swift:182-205`).
#[gpui::test]
fn the_record_items_name_their_controls_as_the_swift_bar(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    // The standard bar: Record after Play, and Replace/Overdub, which a
    // new document reads as Overdub (on).
    assert!(s.enabled("button", "Record"), "{:?}", s.tree());
    assert!(!s.has("button", "Stop Recording"));
    assert_eq!(s.value("button", "Record mode: Overdub"), "on");
    let labels: Vec<String> = s
        .tree()
        .into_iter()
        .filter(|n| n["role"] == "button")
        .filter_map(|n| n["label"].as_str().map(String::from))
        .collect();
    let at = |l: &str| labels.iter().position(|x| x == l).unwrap();
    assert_eq!(
        at("Record"),
        at("Play") + 1,
        "Record follows Play: {labels:?}"
    );
    s.resize(WIDE);
    assert!(
        !s.has("button", "More Transport Items"),
        "the bar still fits"
    );
    s.set_bar(RECORD_BAR);
    assert_eq!(s.value("button", "Count-in"), "off");
    assert!(!s.has("text", "Count-in"), "no count-in readout while idle");
    assert_eq!(s.text_starting("Step Entry"), None, "no summary while off");
    assert_eq!(s.text_starting("Pass "), None);
    // The texts the Swift views show and help.
    use vizdaw_gpui::transport_bar as bar;
    assert_eq!(bar::RECORD_HELP, "Record the armed tracks (R)");
    assert_eq!(bar::STOP_RECORDING_HELP, "Stop recording (R)");
    assert_eq!(
        bar::REMAINING_HELP,
        "Recording time left on the project's disk for the armed audio tracks"
    );
    assert_eq!(
        bar::COUNT_IN_HELP,
        "Count in before recording (the bars are in Record Options)"
    );
    assert_eq!(
        vizdaw_app::record::MODE_HELP,
        "Replace removes the notes in the recorded range; Overdub keeps them (transport.overdub)"
    );
}

/// Separators are drawn between items (and never at an edge or next to
/// »), and an absent summary takes no room.
#[gpui::test]
fn separators_are_drawn(_cx: &mut TestAppContext) {
    use vizdaw_app::transport_bar::TransportLayout;
    use vizdaw_gpui::transport_bar::{Piece, Plan, Shows};
    let layout = TransportLayout::parse(RECORD_BAR).unwrap();
    let plan = Plan::new(&layout, WIDE, Shows::default());
    assert!(
        plan.shown().contains(&Piece::Separator),
        "{:?}",
        plan.shown()
    );
    assert!(!plan.shown().contains(&Piece::Summary));
    assert!(!plan.folded().contains(&Piece::Summary));
    let shows = Shows {
        summary: true,
        ..Shows::default()
    };
    let plan = Plan::new(&layout, WIDE, shows);
    assert!(plan.shown().contains(&Piece::Summary));
    let lone = TransportLayout::parse("cluster,separator").unwrap();
    assert_eq!(
        Plan::new(&lone, WIDE, Shows::default()).shown(),
        vec![Piece::Cluster],
        "not at an edge"
    );
}

/// Record stays enabled while a field types (a click is no keystroke),
/// refuses into the status line, and with a punch draft open the field
/// keeps the keyboard.
#[gpui::test]
fn record_is_enabled_while_a_field_types_and_refuses_into_the_status_line(cx: &mut TestAppContext) {
    use vizdaw_app::transport_fields::TransportField;
    let mut s = setup(cx, armed_fake());
    s.click("textfield", "Position");
    assert!(s.focused("Position") && !s.keys_enabled());
    assert!(s.enabled("button", "Record"));
    // A typed punch time (the bar's Punch In, slice 8b Task 4) refuses
    // Record, and the press leaves the edit and its keyboard alone.
    s.update_model(|d| d.bar_punch_typed(TransportField::PunchIn, "5"));
    s.click("button", "Record");
    assert_eq!(
        s.status().as_deref(),
        Some("Press Return to set the punch, or Esc to discard it.")
    );
    assert!(s.focused("Position"), "the field keeps the keyboard");
    assert!(!s.keys_enabled());
    assert_eq!(s.fake.count("record(3)"), 0);
    s.update_model(|d| d.bar_punch_ended());
    // Step entry on refuses Record, in Swift's words.
    s.keys("escape");
    s.update_model(|d| d.start_step_entry().unwrap());
    s.click("button", "Record");
    assert_eq!(
        s.status().as_deref(),
        Some("Step entry is on: turn it off to record.")
    );
    assert_eq!(s.fake.count("record(3)"), 0);
    s.update_model(|d| d.stop_step_entry());
    // With no draft, a press ends the edit, then records.
    s.click("textfield", "Position");
    s.keys("7");
    s.click("button", "Record");
    assert!(!s.focused("Position") && s.keys_enabled());
    assert!(s.locates().is_empty(), "the typed position was cancelled");
    assert_eq!(s.fake.count("record(3)"), 1);
    assert!(s.recording());
}

/// Stop Recording shows while a pass records and stops it; the pass text
/// and the time left come from the record state; Count-in shows while
/// counting in (the transport reads `playing: false`).
#[gpui::test]
fn stop_recording_shows_the_pass_and_stops_it(cx: &mut TestAppContext) {
    let mut s = setup(cx, armed_fake());
    s.fake
        .set_free_bytes(Some(STEREO_RATE * 600 + vizdaw_app::record::STOP_BYTES));
    s.update_model(|d| {
        d.refresh_project_info();
        d.refresh_record(true);
    });
    assert_eq!(s.text_starting("10 min"), Some("10 min left".into()));
    s.click("button", "Loop");
    s.click("button", "Record");
    assert!(s.recording());
    assert!(s.has("button", "Stop Recording"), "{:?}", s.tree());
    assert!(!s.has("button", "Record"));
    assert_eq!(s.text_starting("Pass "), Some("Pass 1".into()));
    s.fake.next_pass();
    s.update_model(|d| d.press_pass(true).unwrap());
    s.fake.next_pass();
    s.update_model(|d| d.press_pass(false).unwrap());
    assert_eq!(
        s.text_starting("Pass "),
        Some("Pass 3 \u{b7} 1 kept \u{b7} 1 discarded".into())
    );
    s.click("button", "Stop Recording");
    assert!(!s.recording());
    assert_eq!(s.fake.count("stop"), 1, "{:?}", s.fake.calls());
    assert!(s.has("button", "Record"));
    assert_eq!(s.text_starting("Pass "), None);
    // Counting in: Count-in in the record colour, Stop Recording.
    s.click("button", "Loop");
    s.update_model(|d| d.record_mut().set_count_in(1));
    s.click("button", "Record");
    assert!(s.with_doc(|d| d.counting_in() && !d.is_playing()));
    assert!(s.has("text", "Count-in"), "{:?}", s.tree());
    assert!(s.has("button", "Stop Recording"));
    s.fake.count_in_done();
    s.poll_until("no count-in", |s| !s.has("text", "Count-in"));
    assert!(s.has("button", "Stop Recording"));
}

/// Replace/Overdub runs `transport.overdub` and is disabled while
/// recording; Count-in goes off and back to its last bars.
#[gpui::test]
fn replace_overdub_and_count_in_switch_the_record_modes(cx: &mut TestAppContext) {
    let mut s = setup(cx, armed_fake());
    s.set_bar(RECORD_BAR);
    s.click("button", "Record mode: Overdub");
    assert!(!s.with_doc(|d| d.layout().transport.overdub));
    assert_eq!(s.value("button", "Record mode: Replace"), "off");
    s.click("button", "Record mode: Replace");
    assert!(s.with_doc(|d| d.layout().transport.overdub));
    // Count-in: off, then its last bars.
    s.update_model(|d| {
        d.record_mut().set_count_in(3);
        d.record_mut().set_count_in(0);
    });
    assert_eq!(s.value("button", "Count-in"), "off");
    s.click("button", "Count-in");
    assert_eq!(s.with_doc(|d| d.record().count_in_bars()), 3);
    assert_eq!(s.value("button", "Count-in"), "on");
    s.click("button", "Count-in");
    assert_eq!(s.with_doc(|d| d.record().count_in_bars()), 0);
    // Recording: both are disabled, and a press does nothing.
    s.click("button", "Record");
    assert!(s.recording());
    assert!(!s.enabled("button", "Record mode: Overdub"));
    assert!(!s.enabled("button", "Count-in"));
    s.click("button", "Record mode: Overdub");
    s.click("button", "Count-in");
    assert!(s.with_doc(|d| d.layout().transport.overdub));
    assert_eq!(s.with_doc(|d| d.record().count_in_bars()), 0);
}

/// A chosen button that can't be pressed (Overdub or Count-in while
/// recording) keeps the chosen look, dimmed as the app's other disabled
/// controls are: the accent and its ink at the disabled opacity. In every
/// theme its fill as drawn stands apart from an unchosen face (1.5:1), so
/// on and off still differ, and its ink is dimmed as disabled text.
#[gpui::test]
fn a_disabled_chosen_button_still_shows_it_is_chosen(cx: &mut TestAppContext) {
    use gpui::{Background, Hsla, rgb};
    use vizdaw_gpui::appearance::{composite, contrast};
    use vizdaw_gpui::transport_bar::colors::{DISABLED_OPACITY, chosen_disabled_of, chosen_of};
    let solid = |c: u32| Background::from(Hsla::from(rgb(c)));
    let mut s = setup(cx, armed_fake());
    s.resize(WIDE);
    s.set_bar(RECORD_BAR);
    s.update_model(|d| d.record_mut().set_count_in(2));
    let labels = ["Record mode: Overdub", "Count-in"];
    let ids: Vec<String> = vizdaw_app::theme::themes()
        .iter()
        .map(|t| t.id.clone())
        .collect();
    let mut least = f32::MAX;
    for recording in [false, true] {
        if recording {
            s.click("button", "Record");
            assert!(s.recording());
        }
        for id in &ids {
            let t = s.use_theme(id);
            let (accent, on_accent) = chosen_of(t);
            let (fill, ink) = chosen_disabled_of(t);
            assert_eq!(DISABLED_OPACITY, 0.45, "the app's disabled opacity");
            assert_eq!(fill, Hsla::from(rgb(accent)).opacity(0.45), "{id}");
            // The ink is dimmed as the other disabled controls' text.
            assert_eq!(ink, Hsla::from(rgb(on_accent)).opacity(0.45), "{id}");
            for label in labels {
                assert_eq!(s.value("button", label), "on", "{id} {label}");
                assert_eq!(s.enabled("button", label), !recording, "{id} {label}");
                let quads = s.quads_in("button", label, 0.);
                let has = |f: &Background| quads.iter().any(|q| q.background == *f);
                assert_eq!(has(&solid(accent)), !recording, "{id} {label}: the accent");
                assert_eq!(
                    has(&Background::from(fill)),
                    recording,
                    "{id} {label}: dimmed"
                );
            }
            // Drawn on the bar (or, the plan's measure, on a raised face),
            // the dimmed accent stands apart from an unchosen face.
            let off = t.surface.raised.rgb;
            for under in [t.surface.panel.rgb, off] {
                let drawn = composite(accent, DISABLED_OPACITY, under);
                let c = contrast(drawn, off);
                least = least.min(c);
                assert!(c >= 1.5, "{id}: {drawn:06x} against {off:06x}: {c:.2}");
            }
        }
    }
    eprintln!("the least disabled-chosen contrast: {least:.2}");
}

/// The Step Entry summary follows step entry's value, dot and triplet.
#[gpui::test]
fn the_step_summary_follows_the_value(cx: &mut TestAppContext) {
    use vizdaw_ffi::step::StepInputRow;
    let mut s = setup(cx, demo_fake());
    s.set_bar(RECORD_BAR);
    s.update_model(|d| d.start_step_entry().unwrap());
    let summary = s.text_starting("Step Entry").expect("a summary");
    assert!(
        summary.starts_with("Step Entry \u{b7} Groove \u{b7} "),
        "{summary}"
    );
    let value = summary.rsplit(" \u{b7} ").next().unwrap().to_owned();
    s.update_model(|d| d.step_input(StepInputRow::Dot).unwrap());
    assert_eq!(
        s.text_starting("Step Entry"),
        Some(format!("Step Entry \u{b7} Groove \u{b7} {value} dotted"))
    );
    s.update_model(|d| d.step_input(StepInputRow::Triplet).unwrap());
    assert_eq!(
        s.text_starting("Step Entry"),
        Some(format!(
            "Step Entry \u{b7} Groove \u{b7} {value} dotted triplet"
        ))
    );
    s.update_model(|d| d.stop_step_entry());
    assert_eq!(s.text_starting("Step Entry"), None);
}

/// Folded, the items are Swift's » entries
/// (`M/TransportItemEntries.swift:111-123`): Replace/Overdub and Count-in
/// are check actions, disabled while recording; the summary is a text.
#[gpui::test]
fn folded_record_items_are_swifts_entries_in_more(cx: &mut TestAppContext) {
    let mut s = setup(cx, armed_fake());
    s.set_bar("cluster,loop,bar,time,tempo,signature,replace_overdub,count_in,summary");
    s.update_model(|d| d.start_step_entry().unwrap());
    let summary = s.text_starting("Step Entry").expect("a summary");
    s.resize(600.);
    assert!(!s.has("button", "Record mode: Overdub"), "folds");
    assert!(s.has("button", "Record"), "the cluster never folds");
    s.click("button", "More Transport Items");
    let item = s.node("menuitem", "Replace/Overdub").expect("an entry");
    assert_eq!(
        (item["enabled"].clone(), item["selected"].clone()),
        (true.into(), true.into())
    );
    let item = s.node("menuitem", "Count-in").expect("an entry");
    assert_eq!(item["enabled"], true);
    assert_eq!(item.get("selected"), None, "off");
    let item = s.node("menuitem", "Step Entry").expect("an entry");
    assert_eq!(item["enabled"], false, "a text");
    assert_eq!(item["value"], format!("Step Entry: {summary}"));
    // Choosing an entry acts as the button and closes the menu.
    s.click("menuitem", "Replace/Overdub");
    assert!(!s.has("menuitem", "Count-in"));
    assert!(!s.with_doc(|d| d.layout().transport.overdub));
    s.click("button", "More Transport Items");
    s.click("menuitem", "Count-in");
    assert!(s.with_doc(|d| d.record().count_in_bars() > 0));
    // Recording: both are disabled.
    s.update_model(|d| d.stop_step_entry());
    s.click("button", "Record");
    assert!(s.recording());
    s.click("button", "More Transport Items");
    assert_eq!(
        s.node("menuitem", "Replace/Overdub").unwrap()["enabled"],
        false
    );
    assert_eq!(s.node("menuitem", "Count-in").unwrap()["enabled"], false);
}

// Slice 8b Task 4: Punch In and Out on the bar, the field keys and » at
// the field.

const PUNCH_BAR: &str = "cluster,bar,position_field,edit_fields,punch_fields";
const DRAFT: &str = "Press Return to set the punch, or Esc to discard it.";

impl Setup {
    fn editing_field(&mut self) -> Option<vizdaw_app::transport_fields::TransportField> {
        self.window
            .read_with(&self.cx, |v, _| v.editing_field())
            .unwrap()
    }

    fn draft(&mut self) -> bool {
        self.with_doc(|d| d.has_open_punch_draft())
    }

    fn punch_in(&mut self) -> i64 {
        self.with_doc(|d| d.layout().transport.punch_in)
    }

    /// Record, then Stop Recording: Record is not refused.
    fn records_and_stops(&mut self, how: &str) {
        let before = self.fake.count("record(3)");
        self.update_model(|d| d.set_status(None));
        self.click("button", "Record");
        assert_eq!(self.status(), None, "{how}: Record is not refused");
        assert_eq!(self.fake.count("record(3)"), before + 1, "{how}");
        self.click("button", "Stop Recording");
        assert!(!self.recording(), "{how}");
    }
}

/// Tab goes Position → Edit In → Edit Out → Punch In → Punch Out and
/// round (Swift `tabMovesBetweenTheFields`, `punchFieldsKeepTheirOrder`).
#[gpui::test]
fn tab_goes_through_the_punch_fields(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    s.set_bar(PUNCH_BAR);
    s.click("textfield", "Position");
    for label in ["Edit In", "Edit Out", "Punch In", "Punch Out", "Position"] {
        s.keys("tab");
        assert!(s.focused(label), "Tab reaches {label}");
    }
    s.keys("shift-tab");
    assert!(s.focused("Punch Out"));
    s.keys("shift-tab");
    assert!(s.focused("Punch In"));
    s.keys("escape");
    assert!(s.keys_enabled());
}

/// A typed bar Punch In refuses Record with the draft message; the field
/// keeps the keyboard and the draft, and Return then sets the punch.
#[gpui::test]
fn a_typed_bar_punch_in_refuses_record_until_return(cx: &mut TestAppContext) {
    let mut s = setup(cx, armed_fake());
    s.set_bar(PUNCH_BAR);
    s.click("textfield", "Punch In");
    s.keys("3");
    assert!(s.draft());
    s.click("button", "Record");
    assert_eq!(s.status().as_deref(), Some(DRAFT));
    assert_eq!(s.fake.count("record(3)"), 0);
    assert!(s.focused("Punch In"), "the field keeps the keyboard");
    assert_eq!(s.value("textfield", "Punch In"), "3");
    assert_eq!(s.punch_in(), 0, "not set yet");
    s.keys("enter");
    assert_eq!(s.punch_in(), 2 * BAR);
    assert!(!s.draft() && s.keys_enabled());
    s.records_and_stops("after Return");
}

/// A way a field's edit ends.
type End = fn(&mut Setup);

/// Every end of a bar punch edit clears its draft: Return, Esc, Tab,
/// ⇧Tab, a click elsewhere, the field folding away and the window losing
/// the keyboard. Record is then not refused.
#[gpui::test]
fn every_end_of_a_bar_punch_edit_clears_its_draft(cx: &mut TestAppContext) {
    let mut s = setup(cx, armed_fake());
    s.set_bar(PUNCH_BAR);
    let ends: [(&str, End); 7] = [
        ("Return", |s| s.keys("enter")),
        ("Esc", |s| s.keys("escape")),
        ("Tab", |s| s.keys("tab escape")),
        ("Shift-Tab", |s| s.keys("shift-tab escape")),
        ("a click elsewhere", |s| s.click("text", "Bar Readout")),
        ("folding away", |s| {
            s.resize(600.);
            assert!(!s.has("textfield", "Punch In"), "folded");
            s.resize(WIDE);
        }),
        ("the window losing the keyboard", |s| {
            s.cx.deactivate_window();
            s.cx.run_until_parked();
            s.cx.update(|window, _| window.activate_window());
            s.cx.run_until_parked();
        }),
    ];
    for (how, end) in ends {
        s.click("textfield", "Punch Out");
        // Return commits a refused text: the draft goes all the same.
        s.keys("x");
        assert!(s.draft(), "{how}: typed");
        end(&mut s);
        assert!(!s.draft(), "{how}: the draft is cleared");
        assert!(s.keys_enabled(), "{how}: the keys are back");
        s.records_and_stops(how);
    }
}

/// U focuses Punch In on the row; folded, it opens » at Punch In, where
/// typing and Return set it; with no punch item it says so.
#[gpui::test]
fn u_goes_to_punch_in_on_the_row_or_in_more(cx: &mut TestAppContext) {
    let mut s = setup(cx, armed_fake());
    s.set_bar(PUNCH_BAR);
    s.keys("u");
    assert!(s.focused("Punch In"));
    s.keys("3 enter");
    assert_eq!(s.punch_in(), 2 * BAR);
    // Folded: » opens at the field, live and with the keyboard.
    s.resize(600.);
    assert!(!s.has("textfield", "Punch In"));
    s.keys("u");
    assert!(s.has("group", "Punch In and Out"), "{:?}", s.tree());
    assert!(s.focused("Punch In"));
    assert!(s.has("textfield", "Punch Out"));
    s.keys("5");
    // Record refuses there too, and the field keeps the keyboard.
    s.click("button", "Record");
    assert_eq!(s.status().as_deref(), Some(DRAFT));
    assert!(s.focused("Punch In"));
    s.keys("enter");
    assert_eq!(s.punch_in(), 4 * BAR);
    assert!(!s.draft());
    // Esc closes it.
    s.keys("escape");
    assert!(!s.has("group", "Punch In and Out"));
    // P with Position folded opens » at Position the same way.
    s.resize(300.);
    s.keys("p");
    assert!(s.has("group", "Position Field"), "{:?}", s.tree());
    assert!(s.focused("Position"));
    s.keys("5 enter");
    assert_eq!(s.locates(), vec![format!("locate({})", 4 * BAR)]);
    s.keys("escape");
    // No punch item: the status says so.
    s.resize(WIDE);
    s.set_bar("cluster,position_field");
    s.keys("u");
    assert_eq!(
        s.status().as_deref(),
        Some("The window shows no transport fields.")
    );
    assert!(s.keys_enabled());
}

/// In », the field items are popovers with live fields: a click on the
/// entry opens it; a click on a field edits it as on the bar; a click
/// outside closes it, cancelling the edit.
#[gpui::test]
fn folded_fields_are_popovers_in_more(cx: &mut TestAppContext) {
    let mut s = setup(cx, armed_fake());
    s.set_bar(PUNCH_BAR);
    s.resize(600.);
    s.click("button", "More Transport Items");
    s.click("menuitem", "Punch In and Out");
    assert!(!s.has("menuitem", "Punch In and Out"), "the menu closed");
    assert!(s.has("group", "Punch In and Out"));
    assert!(!s.focused("Punch In"), "opened, not editing");
    s.click("textfield", "Punch Out");
    assert!(s.focused("Punch Out"));
    s.keys("7");
    assert!(s.draft());
    s.click("text", "Bar Readout");
    assert!(
        !s.has("group", "Punch In and Out"),
        "a click outside closes it"
    );
    assert!(!s.draft() && s.keys_enabled());
    // The window losing the keyboard closes it too.
    s.keys("u");
    s.keys("4");
    assert!(s.draft());
    s.cx.deactivate_window();
    s.cx.run_until_parked();
    assert!(!s.has("group", "Punch In and Out"));
    assert!(!s.draft() && s.keys_enabled());
    s.cx.update(|window, _| window.activate_window());
    s.cx.run_until_parked();
    // Main View stays a text entry.
    s.set_bar("cluster,bar,position_field,main_view");
    s.resize(300.);
    s.click("button", "More Transport Items");
    let entry = s.node("menuitem", "Main View").expect("an entry");
    assert_eq!(entry["enabled"], false, "{entry}");
}

/// The bar's Punch In and Out share their labels with the record
/// popover's: the popover's are found through its group, the bar's
/// outside it, and the bar's edit ends when the chevron is pressed.
#[gpui::test]
fn the_bar_and_popover_punch_fields_stay_apart(cx: &mut TestAppContext) {
    let mut s = setup(cx, armed_fake());
    s.set_bar("cluster,edit_fields,punch_fields,record_options");
    s.click("textfield", "Punch In");
    s.keys("3");
    s.click("button", "Record Options");
    assert!(!s.draft(), "the chevron ended the bar's edit");
    s.click("checkbox", "Punch");
    let tree = s.tree();
    let group = tree
        .iter()
        .find(|n| n["role"] == "group" && n["label"] == "Record Options")
        .expect("the popover")["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let inside: Vec<&Value> = tree
        .iter()
        .filter(|n| n["role"] == "textfield" && n["label"] == "Punch In")
        .collect();
    assert_eq!(inside.len(), 2, "the bar's and the popover's");
    let path = |n: &Value| {
        n["id"]
            .as_str()
            .unwrap()
            .split(':')
            .next()
            .unwrap()
            .to_owned()
    };
    let group = group.split(':').next().unwrap().to_owned();
    let in_group = |n: &&&Value| path(n).starts_with(&format!("{group}."));
    assert_eq!(
        inside.iter().filter(in_group).count(),
        1,
        "one under the popover: {inside:?} {group}"
    );
    // The popover's is the one it edits.
    let ours = inside.iter().find(in_group).unwrap()["id"].clone();
    let at = s
        .window
        .read_with(&s.cx, |v, _| {
            v.registry()
                .borrow()
                .resolve(ours.as_str().unwrap())
                .unwrap()
                .bounds
                .center()
        })
        .unwrap();
    s.cx.simulate_click(at, Modifiers::none());
    s.cx.run_until_parked();
    let focused: Vec<bool> = s
        .tree()
        .iter()
        .filter(|n| n["role"] == "textfield" && n["label"] == "Punch In")
        .map(|n| n["focused"] == true)
        .collect();
    assert_eq!(focused.iter().filter(|f| **f).count(), 1, "{focused:?}");
    assert!(
        s.editing_field().is_none(),
        "the bar's field is not editing"
    );
}

/// The labels do not clip: each label's box is at least its text's width
/// at the caption size.
#[gpui::test]
fn the_field_labels_do_not_clip(cx: &mut TestAppContext) {
    use vizdaw_app::transport_fields::TransportField;
    let mut s = setup(cx, demo_fake());
    s.set_bar("cluster,bar,position_field,edit_fields,loop_fields,punch_fields");
    let fields: Vec<(TransportField, f32, f32)> = TransportField::ALL
        .into_iter()
        .map(|f| {
            let n = s.node("textfield", f.title()).unwrap();
            let x = n["frame"]["x"].as_f64().unwrap() as f32;
            let w = n["frame"]["width"].as_f64().unwrap() as f32;
            (f, x, x + w)
        })
        .collect();
    let caption = |text: &'static str, s: &mut Setup| {
        s.cx.update(|window, _| {
            let font = window.text_style().font();
            let size = window.rem_size() * 0.75;
            let run = gpui::TextRun {
                len: text.len(),
                font,
                color: gpui::black(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            f32::from(
                window
                    .text_system()
                    .shape_line(text.into(), size, &[run], None)
                    .width,
            )
        })
    };
    // From the end of the field before (or the Bar readout) to the start
    // of this one: the gap, the label and the gap after it.
    let bar = s.node("text", "Bar Readout").unwrap();
    let mut end =
        (bar["frame"]["x"].as_f64().unwrap() + bar["frame"]["width"].as_f64().unwrap()) as f32;
    for (f, x, right) in fields {
        // The gap between pieces (8) and between label and field (4).
        let label = x - end - 12.;
        let text = caption(f.title(), &mut s);
        assert!(label >= text, "{} has {label} for {text}", f.title());
        end = right;
    }
}

// Slice 8b Task 5: Click with its Level/Mode menu, DSP Load, Audio
// Device and command buttons.

impl Setup {
    /// The click the transport reads, and the session holds.
    fn set_click(&mut self, level_db: f64, mode: vizdaw_ffi::session::click::ClickModeRow) {
        let row = vizdaw_ffi::ClickRow {
            on: false,
            level_db,
            mode,
        };
        self.fake.set_click_row(row);
        self.fake.set_transport(|t| t.click = Some(row));
        self.update_model(|d| {
            let _ = d.poll_transport();
        });
    }

    fn selected(&mut self, role: &str, label: &str) -> bool {
        self.node(role, label)
            .unwrap_or_else(|| panic!("no {role} {label:?} in {:?}", self.tree()))["selected"]
            == true
    }

    fn right_click(&mut self, role: &str, label: &str) {
        let at = self.center(role, label);
        self.cx
            .simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        self.cx
            .simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
        self.cx.run_until_parked();
    }

    fn mixer_windows(&mut self) -> usize {
        self.app.read_with(&self.cx, |a, _| {
            a.windows()
                .iter()
                .filter(|w| w.kind == vizdaw_gpui::WindowKind::Mixer)
                .count()
        })
    }
}

/// Swift `theClickItemSetsLevelAndMode` on the bar: the toggle and ⌄,
/// the ⌄'s Level › and Mode › with the transport's settings checked;
/// choosing runs the command and the check follows the next read.
#[gpui::test]
fn the_click_menus_checks_follow_the_transport(cx: &mut TestAppContext) {
    use vizdaw_ffi::session::click::ClickModeRow;
    let mut s = setup(cx, demo_fake());
    s.set_bar("cluster,click");
    s.set_click(-6.0, ClickModeRow::PlayAndRecord);
    assert!(s.enabled("button", "Click") && s.enabled("button", "Click Options"));
    assert_eq!(s.value("button", "Click"), "off");
    s.click("button", "Click Options");
    assert!(s.has("menuitem", "Level") && s.has("menuitem", "Mode"));
    s.click("menuitem", "Level");
    assert!(s.selected("menuitem", "\u{2212}6 dB"), "a new song's level");
    assert!(!s.selected("menuitem", "\u{2212}12 dB"));
    s.click("menuitem", "\u{2212}12 dB");
    assert!(!s.has("menuitem", "Level"), "choosing closes the menu");
    let last = s.fake.clicks_run().last().cloned().unwrap();
    assert_eq!(last.0, "transport.set_click_level");
    // The checks follow the transport read (`state.get transport`).
    s.fake.set_transport(|t| {
        t.click = Some(vizdaw_ffi::ClickRow {
            on: false,
            level_db: -24.0,
            mode: ClickModeRow::RecordOnly,
        })
    });
    s.update_model(|d| {
        let _ = d.poll_transport();
    });
    // A right-click on the toggle opens the same menu.
    s.right_click("button", "Click");
    s.click("menuitem", "Level");
    assert!(s.selected("menuitem", "\u{2212}24 dB"));
    s.click("menuitem", "Mode");
    assert!(s.selected("menuitem", "Record Only"));
    s.click("menuitem", "Play and Record");
    let last = s.fake.clicks_run().last().cloned().unwrap();
    assert_eq!(last.0, "transport.set_click_mode");
    // Esc closes it.
    s.click("button", "Click Options");
    assert!(s.has("menuitem", "Level"));
    s.keys("escape");
    assert!(!s.has("menuitem", "Level"));
    // The toggle runs transport.click; it shows the session's answer.
    s.click("button", "Click");
    assert_eq!(s.value("button", "Click"), "on");
    assert_eq!(s.fake.clicks_run().last().unwrap().0, "transport.click");
    s.click("button", "Click");
    assert_eq!(s.value("button", "Click"), "off");
}

/// Both parts are off while the session has not given the settings, and
/// the right-click menu's entries too.
#[gpui::test]
fn the_click_item_is_disabled_while_unknown(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    s.set_bar("cluster,click");
    assert!(!s.enabled("button", "Click"));
    assert!(!s.enabled("button", "Click Options"));
    s.right_click("button", "Click Options");
    assert!(!s.enabled("menuitem", "Level"));
    assert!(!s.enabled("menuitem", "Mode"));
    s.click("menuitem", "Level");
    assert!(
        !s.has("menuitem", "0 dB"),
        "a disabled submenu opens nothing"
    );
    assert!(s.fake.clicks_run().is_empty());
}

/// Folded, Click is a submenu `Click` ✓ of the toggle, Level › and
/// Mode ›; DSP Load and Audio Device are `<title>: <text>` texts.
#[gpui::test]
fn folded_click_dsp_and_device_are_swifts_entries_in_more(cx: &mut TestAppContext) {
    use vizdaw_ffi::session::click::ClickModeRow;
    let mut s = setup(cx, demo_fake());
    s.set_bar("cluster,bar,time,tempo,signature,edit_fields,click,dsp_load,device");
    s.set_click(-12.0, ClickModeRow::PlayAndRecord);
    s.fake.set_transport(|t| {
        t.device = "Offline".into();
        t.sample_rate = 48_000.0;
    });
    s.update_model(|d| {
        let _ = d.poll_transport();
    });
    s.resize(600.);
    assert!(!s.has("button", "Click"), "folds");
    s.click("button", "More Transport Items");
    let dsp = s.node("menuitem", "DSP Load").expect("an entry");
    assert_eq!(dsp["enabled"], false, "a text");
    assert_eq!(dsp["value"], "DSP Load: DSP 0%");
    let device = s.node("menuitem", "Audio Device").expect("an entry");
    assert_eq!(device["value"], "Audio Device: Offline \u{b7} 48 kHz");
    assert!(!s.selected("menuitem", "Click"), "off");
    s.click("menuitem", "Click");
    assert!(s.has("menuitem", "Level"), "the submenu opened");
    s.click("menuitem", "Level");
    assert!(s.selected("menuitem", "\u{2212}12 dB"));
    s.click("menuitem", "\u{2212}3 dB");
    assert!(!s.has("menuitem", "Level"), "the menu closed");
    assert_eq!(
        s.fake.clicks_run().last().unwrap().1[0].value,
        vizdaw_ffi::control::ControlValue::Text { value: "-3".into() }
    );
}

/// DSP Load: `DSP n%` read through the mixer's levels every 0.25 s, only
/// while it shows; Audio Device: `No output` before the first Play.
#[gpui::test]
fn dsp_load_polls_only_while_it_shows(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    s.fake.set_levels(vizdaw_ffi::mixer::MixerLevels {
        meters: vec![],
        dsp_load: 0.25,
        dsp_peak: 0.3,
        latency_frames: 0,
        faulted: vec![],
        midi: vec![],
    });
    s.set_bar("cluster,dsp_load,device");
    assert_eq!(s.value("text", "Audio Device"), "No output");
    s.poll_until("the load", |s| s.value("text", "DSP Load") == "DSP 25%");
    // Gone from the bar, it reads no more.
    s.set_bar("cluster,loop");
    s.cx.executor().advance_clock(Duration::from_millis(300));
    s.cx.run_until_parked();
    let reads = s.fake.levels_reads();
    for _ in 0..4 {
        s.cx.executor().advance_clock(Duration::from_millis(250));
        s.cx.run_until_parked();
    }
    assert_eq!(s.fake.levels_reads(), reads, "no reads while hidden");
    // Shown again, it reads again, at most 4 times a second.
    s.set_bar("cluster,dsp_load");
    let reads = s.fake.levels_reads();
    for _ in 0..4 {
        s.cx.executor().advance_clock(Duration::from_millis(250));
        s.cx.run_until_parked();
    }
    let more = s.fake.levels_reads() - reads;
    assert!((1..=5).contains(&more), "{more} reads in a second");
}

/// A `command:window.mixer` button: the registry's title, enabled as its
/// menu item; a click opens the Mixer. A stale id is greyed with its
/// tooltip. Folded, the button is an action with its label.
#[gpui::test]
fn a_command_button_runs_its_menu_item(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    s.set_bar("cluster,command:window.mixer,command:gone.command:Old");
    assert!(s.enabled("button", "Mixer"));
    assert_eq!(s.value("button", "Mixer"), "Mixer", "the tooltip");
    assert!(!s.enabled("button", "Old"));
    assert_eq!(
        s.value("button", "Old"),
        "This command is no longer in VizDAW"
    );
    assert_eq!(s.mixer_windows(), 0);
    s.click("button", "Mixer");
    assert_eq!(s.mixer_windows(), 1, "the Mixer opened");
    // A label of its own; folded, an action with that label.
    s.set_bar("cluster,bar,time,tempo,signature,edit_fields,command:edit.undo:Back");
    s.resize(600.);
    s.click("button", "More Transport Items");
    let entry = s.node("menuitem", "Back").expect("an entry");
    assert_eq!(entry["enabled"], false, "as Undo's menu item");
}

/// A button whose command cannot run says so (Swift `cannotRun`).
#[gpui::test]
fn a_command_button_that_cannot_run_says_so(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    s.set_bar("cluster,command:transport.loop");
    assert!(s.enabled("button", "Loop"));
    // Not runnable by the time it is pressed.
    let window = s.window;
    window
        .update(&mut s.cx, |v, window, cx| {
            v.app().clone().update(cx, |a, _| {
                let doc = a.windows()[0].doc;
                a.store.with_document(doc, |d, _| d.select(None));
            });
            v.press_command("transport.loop", window, cx);
        })
        .unwrap();
    s.cx.run_until_parked();
    assert_eq!(
        s.status().as_deref(),
        Some("Loop can't run from a button right now.")
    );
}

/// The platform's ⌘ in a keystroke string.
const CMD: &str = if cfg!(target_os = "macos") {
    "cmd"
} else {
    "ctrl"
};

impl Setup {
    /// Binds `chord` to `id` as Settings › Keys does, and rebinds the
    /// window and the menus.
    fn rebind(&mut self, id: &str, chord: &str) {
        self.cx.update(|_, cx| {
            AppState::global(cx).update(cx, |s, _| {
                let mut prefs = std::mem::replace(&mut s.prefs, vizdaw_app::Prefs::in_memory());
                s.keys.record(id, chord, &mut prefs);
                s.prefs = prefs;
            });
            vizdaw_gpui::menus::rebind(cx);
        });
        self.cx.run_until_parked();
    }

    fn reset_all_keys(&mut self) {
        self.cx.update(|_, cx| {
            AppState::global(cx).update(cx, |s, _| {
                let mut prefs = std::mem::replace(&mut s.prefs, vizdaw_app::Prefs::in_memory());
                s.keys.reset_all(&mut prefs);
                s.prefs = prefs;
            });
            vizdaw_gpui::menus::rebind(cx);
        });
        self.cx.run_until_parked();
    }

    fn windows(&mut self) -> usize {
        self.cx.cx.update(|cx| cx.windows().len())
    }

    /// The key the menus show for `id`.
    fn menu_key(&mut self, id: &str) -> Option<String> {
        use vizdaw_gpui::menus::ItemSpec;
        fn find(items: &[ItemSpec], id: &str) -> Option<Option<String>> {
            for i in items {
                match i {
                    ItemSpec::Command { id: i, keys, .. } if *i == id => return Some(keys.clone()),
                    ItemSpec::Submenu { items, .. } => {
                        if let Some(k) = find(items, id) {
                            return Some(k);
                        }
                    }
                    _ => {}
                }
            }
            None
        }
        self.cx.update(|_, cx| {
            let shown = vizdaw_gpui::menus::shown(cx).expect("menus shown");
            shown
                .menus
                .iter()
                .find_map(|m| find(&m.items, id))
                .flatten()
        })
    }
}

#[gpui::test]
fn rebinding_close_moves_its_key_everywhere(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    s.rebind("file.close", "⌥⌘J");
    assert_eq!(
        s.menu_key("file.close").as_deref(),
        Some("⌥⌘J"),
        "the menu shows the new key"
    );
    // The old key no longer closes the window.
    s.keys(&format!("{CMD}-w"));
    assert_eq!(s.windows(), 1, "the old key does nothing");
    // The new one does.
    s.keys(&format!("alt-{CMD}-j"));
    assert_eq!(s.windows(), 0, "the new key closes");
}

#[gpui::test]
fn reset_all_restores_close_and_play_stop_keys(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    s.rebind("file.close", "⌥⌘J");
    s.rebind("transport.play_stop", "⌥⌘Y");
    assert_eq!(s.menu_key("transport.play_stop").as_deref(), Some("⌥⌘Y"));
    s.reset_all_keys();
    assert_eq!(s.menu_key("file.close").as_deref(), Some("⌘W"));
    s.keys("space");
    assert!(s.with_doc(|d| d.is_playing()), "Space plays again");
    s.keys("space");
    s.keys(&format!("{CMD}-w"));
    assert_eq!(s.windows(), 0, "⌘W closes again");
}

#[gpui::test]
fn rebinding_play_stop_moves_it_off_space(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    s.rebind("transport.play_stop", "⌥⌘Y");
    s.keys("space");
    assert_eq!(s.fake.count("play(3)"), 0, "Space no longer plays");
    s.keys(&format!("alt-{CMD}-y"));
    assert_eq!(s.fake.count("play(3)"), 1, "the new key plays");
}

#[gpui::test]
fn rebinding_fast_forward_moves_the_held_key(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    s.rebind("transport.fast_forward", "M");
    s.keys("shift-.");
    assert!(s.fake.key_steps().is_empty(), "⇧. no longer steps");
    s.keys("m");
    assert_eq!(s.fake.key_steps(), vec![true], "the new key steps");
}

// The Tempo and Sig readouts are edited in place (owner 2026-12-02).

/// [`demo_fake`], its Song at 120 in 4/4.
fn with_maps() -> FakeSession {
    let f = demo_fake();
    f.set_info(3, vizdaw_app::testing::four_four(3));
    f
}

impl Setup {
    fn double_click(&mut self, role: &str, label: &str) {
        let at = self.center(role, label);
        for count in [1, 2] {
            self.cx.simulate_event(gpui::MouseDownEvent {
                position: at,
                modifiers: Modifiers::none(),
                button: MouseButton::Left,
                click_count: count,
                first_mouse: false,
            });
            self.cx.simulate_event(gpui::MouseUpEvent {
                position: at,
                modifiers: Modifiers::none(),
                button: MouseButton::Left,
                click_count: count,
            });
            self.cx.run_until_parked();
        }
    }

    /// The tempos and meters sent, as text.
    fn maps(&self) -> Vec<String> {
        use vizdaw_ffi::edit::{EditCommand, SequenceEdit as E};
        let text = |e| match e {
            EditCommand::Sequence {
                edit: E::SetTempo { tempo, .. },
            } => Some(format!("{}", tempo[0].bpm)),
            EditCommand::Sequence {
                edit: E::SetMeter { meter, .. },
            } => Some(format!("{}/{}", meter[0].num, meter[0].den)),
            _ => None,
        };
        self.fake.edits().into_iter().filter_map(text).collect()
    }
}

#[gpui::test]
fn a_double_click_on_tempo_and_sig_edits_them_in_place(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_maps());
    s.resize(WIDE);
    let tempo = "Tempo Readout";
    // One click: nothing, as before.
    s.click("textfield", tempo);
    assert!(!s.focused(tempo));
    assert!(s.keys_enabled());
    s.double_click("textfield", tempo);
    assert!(s.focused(tempo));
    assert!(!s.keys_enabled(), "a text-editing owner");
    assert_eq!(s.value("textfield", tempo), "120.00");
    // Its value is selected: typing replaces it. A bad one stays open.
    s.keys("3 enter");
    assert!(s.focused(tempo), "still open");
    assert_eq!(s.value("textfield", tempo), "3");
    assert_eq!(s.status().as_deref(), Some("Tempo must be 5 to 999 BPM."));
    s.keys("backspace 9 8 , 5 enter");
    assert!(!s.focused(tempo));
    assert!(s.keys_enabled());
    assert_eq!(s.maps(), ["98.5"]);
    // Escape and a click elsewhere cancel, as the bar's other fields do.
    s.double_click("textfield", tempo);
    s.keys("7 0 escape");
    assert!(!s.focused(tempo));
    s.double_click("textfield", tempo);
    s.keys("7 0");
    s.click("text", "Bar Readout");
    assert!(!s.focused(tempo));
    let sig = "Signature Readout";
    s.double_click("textfield", sig);
    assert!(s.focused(sig));
    assert_eq!(s.value("textfield", sig), "4/4");
    s.keys("7 / 8 enter");
    assert!(!s.focused(sig));
    assert_eq!(s.maps(), ["98.5", "7/8"]);
    // Tab goes round the position and loop fields only.
    s.click("textfield", "Edit Out");
    s.keys("tab");
    assert!(s.focused("Loop Start"));
    s.keys("tab");
    assert!(s.focused("Loop End"));
    s.keys("tab");
    assert!(s.focused("Position"));
}

#[gpui::test]
fn the_readouts_say_why_they_take_no_edit(cx: &mut TestAppContext) {
    let f = armed_fake();
    f.set_info(3, vizdaw_app::testing::four_four(3));
    let mut s = setup(cx, f);
    s.resize(WIDE);
    s.click("button", "Record");
    assert!(s.recording());
    for label in ["Tempo Readout", "Signature Readout"] {
        s.update_model(|d| d.set_status(None));
        s.double_click("textfield", label);
        assert!(!s.focused(label));
        assert_eq!(
            s.status().as_deref(),
            Some("Stop recording to change the tempo or the time signature.")
        );
    }
    // A field left open as Record starts (a surface's button) is refused
    // at Return, and stays open.
    s.click("button", "Stop Recording");
    s.double_click("textfield", "Tempo Readout");
    s.keys("9 0");
    s.update_model(|d| d.toggle_record().unwrap());
    assert!(s.recording());
    s.keys("enter");
    assert!(s.focused("Tempo Readout"));
    assert!(s.maps().is_empty());
}

/// A field left open changes only what it was opened on. With another
/// sequence shown by then (Back to Parent Sequence, the control channel, an
/// undo), or its entry gone, Return closes it and nothing changes.
#[gpui::test]
fn a_readout_left_open_changes_nothing_else(cx: &mut TestAppContext) {
    use vizdaw_ffi::edit::{EditCommand, SequenceEdit};
    use vizdaw_ffi::events::TempoPointRow;
    const GONE: &str = "Nothing was changed: what the field was opened on is not shown any more.";
    let f = with_maps();
    f.set_info(1, vizdaw_app::testing::four_four(1));
    let mut s = setup(cx, f);
    s.resize(WIDE);
    for (label, typed) in [("Tempo Readout", "9 0"), ("Signature Readout", "3 / 4")] {
        s.update_model(|d| d.select(Some(3)));
        s.double_click("textfield", label);
        s.keys(typed);
        s.update_model(|d| {
            d.set_status(None);
            d.select(Some(1));
        });
        assert!(s.focused(label), "a command doesn't close it");
        s.keys("enter");
        assert!(s.maps().is_empty(), "{label} {:?}", s.maps());
        assert!(!s.focused(label));
        assert!(s.keys_enabled());
        assert_eq!(s.status().as_deref(), Some(GONE));
    }
    // The second point is in effect; it goes while its field is open.
    let one = TempoPointRow {
        tick: 0,
        bpm: 120.,
        shape: vizdaw_ffi::events::SegmentShapeRow::Hold,
    };
    let two = TempoPointRow { tick: BAR, ..one };
    let set = |s: &mut Setup, tempo: Vec<TempoPointRow>| {
        let mut info = vizdaw_app::testing::four_four(3);
        info.tempo = tempo.clone();
        s.fake.set_info(3, info);
        let edit = SequenceEdit::SetTempo { seq: 3, tempo };
        s.update_model(|d| assert!(d.edit(EditCommand::Sequence { edit })));
    };
    s.update_model(|d| d.select(Some(3)));
    set(&mut s, vec![one, two]);
    s.fake.set_transport(|t| t.tick = 2 * BAR);
    s.update_model(|d| assert_eq!(d.poll_transport().unwrap().tick, 2 * BAR));
    s.double_click("textfield", "Tempo Readout");
    s.keys("9 0");
    set(&mut s, vec![one]);
    s.keys("enter");
    assert_eq!(s.maps(), ["120", "120"], "the first point stays");
    assert!(!s.focused("Tempo Readout"));
    assert_eq!(s.status().as_deref(), Some(GONE));
}

/// Every size of the item, in every theme, and folded into ».
#[gpui::test]
fn the_tempo_edit_works_in_every_size_theme_and_folded(cx: &mut TestAppContext) {
    use vizdaw_app::transport_bar::{Size, TransportItem, TransportLayout};
    let mut s = setup(cx, with_maps());
    let themes: Vec<String> = vizdaw_app::theme::themes()
        .iter()
        .map(|t| t.id.clone())
        .collect();
    let mut want = vec![];
    for (i, theme) in themes.iter().enumerate() {
        for (j, size) in [Size::Small, Size::Large].into_iter().enumerate() {
            let items = vec![
                TransportItem::Cluster,
                TransportItem::Tempo(size),
                TransportItem::Signature,
            ];
            s.app.update(&mut s.cx, |a, cx| {
                a.prefs
                    .set_transport_bar(&TransportLayout { items })
                    .unwrap();
                cx.notify();
            });
            // Switched as the app does, so the bar is drawn in it.
            s.use_theme(theme);
            s.double_click("textfield", "Tempo Readout");
            assert!(s.focused("Tempo Readout"), "{theme} {size:?}");
            let bpm = format!("{}", 60 + 2 * i + j);
            for k in bpm.chars() {
                s.keys(&k.to_string());
            }
            s.keys("enter");
            want.push(bpm);
            assert_eq!(s.maps(), want, "{theme} {size:?}");
        }
    }
    // Folded, the » item opens its field, ready to type in.
    let items = vec![
        TransportItem::Cluster,
        TransportItem::PositionField,
        TransportItem::EditFields,
        TransportItem::PunchFields,
        TransportItem::Tempo(Size::Small),
        TransportItem::Signature,
    ];
    s.app.update(&mut s.cx, |a, cx| {
        a.prefs
            .set_transport_bar(&TransportLayout { items })
            .unwrap();
        cx.notify();
    });
    s.resize(700.);
    assert!(!s.has("textfield", "Tempo Readout"), "folded");
    for (item, field, typed, sent) in [
        ("Tempo", "Tempo", "8 8 . 2 5", "88.25"),
        ("Time Signature", "Sig", "6 / 8", "6/8"),
    ] {
        s.click("button", "More Transport Items");
        s.click("menuitem", item);
        assert!(s.focused(field), "{item}");
        s.keys(typed);
        s.keys("enter");
        assert!(!s.has("textfield", field), "its popover closed");
        want.push(sent.into());
        assert_eq!(s.maps(), want);
    }
}

// Slice 10t Task 7: the readouts in the theme's look, type and widths.

impl Setup {
    /// Theme `id`, applied as Settings applies it, with the window drawn.
    fn use_theme(&mut self, id: &str) -> &'static vizdaw_app::theme::Theme {
        self.app.update(&mut self.cx, |a, cx| a.set_theme(id, cx));
        self.cx.run_until_parked();
        let t = vizdaw_app::theme::theme(id).unwrap();
        assert_eq!(vizdaw_gpui::appearance::current().id, t.id);
        t
    }

    /// A node's frame: x, y, width, height.
    fn frame(&mut self, role: &str, label: &str) -> [f32; 4] {
        let n = self
            .node(role, label)
            .unwrap_or_else(|| panic!("no {role} {label:?}"));
        ["x", "y", "width", "height"].map(|k| n["frame"][k].as_f64().unwrap() as f32)
    }

    /// The quads painted inside `role` `label`'s bounds and `around`
    /// points more.
    fn quads_in(&mut self, role: &str, label: &str, around: f32) -> Vec<gpui::Quad> {
        let [x, y, w, h] = self.frame(role, label);
        self.cx.update(|window, _| {
            let b = gpui::Bounds::new(gpui::point(px(x), px(y)), size(px(w), px(h)))
                .dilate(px(around + 0.5))
                .scale(window.scale_factor());
            window
                .painted_quads()
                .into_iter()
                .filter(|q| b.intersect(&q.bounds) == q.bounds)
                .collect()
        })
    }

    /// The labels of the » menu's items; none when nothing folds.
    fn folded_entries(&mut self) -> Vec<String> {
        if !self.has("button", "More Transport Items") {
            return vec![];
        }
        self.click("button", "More Transport Items");
        let entries = self
            .tree()
            .into_iter()
            .filter(|n| n["role"] == "menuitem")
            .filter_map(|n| n["label"].as_str().map(String::from))
            .collect();
        self.keys("escape");
        entries
    }

    /// `text`'s width at `size` and `weight` in the window's font, with
    /// digits of one width when `digits`.
    fn text_width(&mut self, text: &str, size: f32, weight: gpui::FontWeight, digits: bool) -> f32 {
        self.cx.update(|window, _| {
            let mut font = window.text_style().font();
            font.weight = weight;
            if digits {
                font.features = vizdaw_gpui::legend::digits_features();
            }
            let run = gpui::TextRun {
                len: text.len(),
                font,
                color: gpui::black(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            f32::from(
                window
                    .text_system()
                    .shape_line(text.to_owned().into(), px(size), &[run], None)
                    .width,
            )
        })
    }
}

/// The readouts' nodes: each box's role and label.
const READOUTS: [(&str, &str); 4] = [
    ("text", "Bar Readout"),
    ("text", "Time Readout"),
    ("textfield", "Tempo Readout"),
    ("textfield", "Signature Readout"),
];

/// The readouts' labels are drawn and measured in the theme's legend
/// family (Console's technical face, Symbiotic's and EG13's condensed one),
/// and in the window's own font where the theme has none or the face isn't
/// installed.
#[gpui::test]
fn the_readout_labels_take_the_legend_family(cx: &mut TestAppContext) {
    use gpui::Styled as _;
    use vizdaw_app::transport::ReadoutBox;
    use vizdaw_gpui::fonts;
    use vizdaw_gpui::legend::{family, set_installed};
    use vizdaw_gpui::transport_bar::{readout_label, readout_label_font};
    let installed = [fonts::TECHNICAL[0], fonts::CONDENSED[0]];
    let mut s = setup(cx, demo_fake());
    let own = s.cx.update(|window, _| window.text_style().font().family);
    for faces in [&installed[..], &[]] {
        set_installed(faces);
        for t in vizdaw_app::theme::themes() {
            s.use_theme(&t.id);
            let want = family(t, &|f| faces.contains(&f));
            for b in ReadoutBox::ALL {
                let mut label = readout_label(b);
                let drawn = label
                    .style()
                    .text
                    .font_family
                    .as_ref()
                    .map(|f| f.to_string());
                assert_eq!(drawn.as_deref(), want, "{} drawn {b:?}", t.id);
            }
            let measured = s.cx.update(|window, _| readout_label_font(window).family);
            assert_eq!(
                measured.as_ref(),
                want.unwrap_or(own.as_ref()),
                "{} measured",
                t.id
            );
        }
    }
    set_installed(&[]);
}

/// At 1152 points (the e2e window) the standard bar folds what it folded
/// before the readouts took their widths, in every theme.
#[gpui::test]
fn the_standard_bar_at_1152_keeps_its_items(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    for t in vizdaw_app::theme::themes() {
        s.use_theme(&t.id);
        s.resize(1152.);
        assert_eq!(
            s.folded_entries(),
            [
                "Edit In and Out",
                "Loop Start and End",
                "Main View",
                "Left Pane",
                "Bottom Pane",
                "Right Pane"
            ],
            "{}",
            t.id
        );
    }
}

/// Each box is as wide as its widest text or its label, whichever is
/// wider, in the theme's type, with 8 each side and its edge; label and
/// value lines and the edges fit the bar's height.
#[gpui::test]
fn the_widest_readout_fits_in_every_theme(cx: &mut TestAppContext) {
    use vizdaw_app::transport::{ReadoutBox, ReadoutLook, TransportReadouts};
    use vizdaw_app::transport_bar::Size;
    use vizdaw_gpui::transport_bar::{HEIGHT, READOUT_LABEL_LINE, readout_value_line};
    let mut s = setup(cx, with_maps());
    for t in vizdaw_app::theme::themes() {
        s.use_theme(&t.id);
        let edge = if ReadoutLook::of(t).edge.is_some() {
            1.
        } else {
            0.
        };
        for (size, name) in [(Size::Small, "small"), (Size::Large, "large")] {
            s.set_bar(&format!(
                "cluster,bar:{name},time:{name},tempo:{name},signature"
            ));
            s.resize(WIDE);
            for (b, (role, label)) in ReadoutBox::ALL.into_iter().zip(READOUTS) {
                // Sig is always large.
                let size = if b == ReadoutBox::Signature {
                    Size::Large
                } else {
                    size
                };
                let value = match size {
                    Size::Large => t.type_scale.title,
                    Size::Small => t.type_scale.body,
                };
                let widest = TransportReadouts::WIDEST.text(b);
                let digits = s.text_width(widest, value.size, weight(value.weight), true);
                let caption = t.type_scale.caption;
                let title = t.heading(b.title());
                let heading = s.text_width(&title, caption.size, weight(caption.weight), false);
                // The node fills the box inside its edge.
                let [_, _, w, h] = s.frame(role, label);
                let want = (digits.max(heading) + 16.).ceil();
                assert_eq!(w, want, "{} {label} {size:?}", t.id);
                assert_eq!(h + 2. * edge, HEIGHT, "{} {label}", t.id);
                let lines = READOUT_LABEL_LINE + readout_value_line(t, size);
                assert!(lines + 2. * edge <= HEIGHT, "{} {size:?}: {lines}", t.id);
            }
        }
    }
}

/// `bar:small` draws the theme's body digits, `bar:large` its title
/// digits: the small box is narrower.
#[gpui::test]
fn a_small_readout_is_smaller(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    s.use_theme("classic-light");
    s.resize(WIDE);
    s.set_bar("cluster,bar:large");
    let large = s.frame("text", "Bar Readout")[2];
    s.set_bar("cluster,bar:small");
    let small = s.frame("text", "Bar Readout")[2];
    assert!(small < large, "{small} against {large}");
}

/// Swift drew each bar item as a box of its own: its bar made one readouts
/// view per item, `TransportReadoutsView(document: document, boxes: [b],
/// size: item.size)` (`E/TransportRowView.swift:136`), so the view's group
/// edge (`E/TransportReadoutsView.swift:202-213`) never joined two
/// readouts. In a lit theme each box has its own 1-point edge in the
/// separator at its alpha and `radius.m`; in a tile theme none.
/// Neighbours stand the bar's gap apart, as any two items.
#[gpui::test]
fn each_readout_has_its_own_edge(cx: &mut TestAppContext) {
    use vizdaw_app::transport::ReadoutLook;
    use vizdaw_gpui::arrangement::colors::paint;
    let mut s = setup(cx, demo_fake());
    s.resize(WIDE);
    s.set_bar("cluster,bar,time,space,tempo");
    for id in ["console", "studio-dark", "eg13", "flat"] {
        let t = s.use_theme(id);
        let look = ReadoutLook::of(t);
        let edge = if look.edge.is_some() { 1. } else { 0. };
        let fill = gpui::Background::from(gpui::Hsla::from(gpui::rgb(look.fill)));
        let scale = s.cx.update(|w, _| w.scale_factor());
        let mut faces = vec![];
        for (role, label) in [
            ("text", "Bar Readout"),
            ("text", "Time Readout"),
            ("textfield", "Tempo Readout"),
        ] {
            // The node fills the box inside its edge; GPUI paints a
            // rounded quad in parts, each with the whole bounds.
            let [x, _, w, _] = s.frame(role, label);
            let quads = s.quads_in(role, label, edge);
            let face: Vec<_> = quads.iter().filter(|q| q.background == fill).collect();
            assert!(!face.is_empty(), "{id} {label}: no face");
            let bounds = face[0].bounds;
            assert!(
                face.iter().all(|q| q.bounds == bounds),
                "{id} {label}: one face"
            );
            // The face is the box with its edge: no group spans two.
            assert_eq!(bounds.origin.x.0, (x - edge) * scale, "{id} {label}");
            let width = (w + 2. * edge) * scale;
            assert_eq!(bounds.size.width.0, width, "{id} {label}");
            let radius = face
                .iter()
                .map(|q| q.corner_radii.top_left.0)
                .fold(0., f32::max);
            assert_eq!(radius, t.radius.m * scale, "{id} {label}");
            let edged: Vec<_> = quads
                .iter()
                .filter(|q| q.border_widths.top.0 > 0.)
                .collect();
            match look.edge {
                Some(c) => {
                    assert!(!edged.is_empty(), "{id} {label}: no edge");
                    for q in edged {
                        assert_eq!(q.bounds, bounds, "{id} {label}: the box's own");
                        assert_eq!(q.border_color, paint(c), "{id} {label}");
                        assert_eq!(q.border_widths.top.0, scale, "{id} {label}");
                        assert_eq!(q.border_widths.left.0, scale, "{id} {label}");
                    }
                }
                None => assert!(edged.is_empty(), "{id} {label}: a tile has no edge"),
            }
            faces.push(bounds);
        }
        let (bar, time) = (faces[0], faces[1]);
        let gap = time.origin.x.0 - (bar.origin.x.0 + bar.size.width.0);
        assert_eq!(
            gap,
            vizdaw_gpui::transport_bar::GAP * scale,
            "{id}: the bar's gap"
        );
    }
}

/// Slice s88: Loop Start and Loop End on the standard bar, after Edit Out
/// in the Tab order; a typed value is one Set Loop Range.
#[gpui::test]
fn the_loop_fields_edit_from_the_bar(cx: &mut TestAppContext) {
    use vizdaw_ffi::edit::{EditCommand, SequenceEdit};
    let mut s = setup(cx, demo_fake());
    s.resize(WIDE);
    s.click("textfield", "Edit Out");
    s.keys("tab");
    assert!(s.focused("Loop Start"), "Tab from Edit Out");
    s.keys("escape");
    s.click("textfield", "Loop Start");
    s.keys("3 enter");
    let last = s.fake.edits().pop();
    match last {
        Some(EditCommand::Sequence {
            edit: SequenceEdit::SetLoopRange { range: Some(r), .. },
        }) => assert_eq!(r.start, 2 * BAR),
        other => panic!("not a loop range edit: {other:?}"),
    }
    assert_eq!(s.value("textfield", "Loop Start"), "3.1.0");
}

/// Final review I2: a Loop field left open commits only to the sequence it
/// opened on. With another shown by Return (a menu bar's Back does not take
/// the keyboard), it closes and nothing changes, and the status line says
/// so.
#[gpui::test]
fn a_loop_field_left_open_changes_no_other_sequence(cx: &mut TestAppContext) {
    use vizdaw_ffi::edit::{EditCommand, SequenceEdit};
    const GONE: &str = "Nothing was changed: what the field was opened on is not shown any more.";
    let mut s = setup(cx, demo_fake());
    s.resize(WIDE);
    let loop_edits = |s: &Setup| {
        s.fake
            .edits()
            .into_iter()
            .filter(|e| {
                matches!(
                    e,
                    EditCommand::Sequence {
                        edit: SequenceEdit::SetLoopRange { .. }
                    }
                )
            })
            .count()
    };
    for label in ["Loop Start", "Loop End"] {
        s.update_model(|d| d.select(Some(3)));
        s.click("textfield", label);
        assert!(s.focused(label), "{label}");
        s.keys("3");
        s.update_model(|d| {
            d.set_status(None);
            d.select(Some(1));
        });
        assert!(s.focused(label), "{label}: a command doesn't close it");
        s.keys("enter");
        assert_eq!(loop_edits(&s), 0, "{label}: {:?}", s.fake.edits());
        assert!(!s.focused(label), "{label}");
        assert!(s.keys_enabled());
        assert_eq!(s.status().as_deref(), Some(GONE), "{label}");
    }
}

/// A readout's weight in the window's font.
fn weight(w: vizdaw_app::theme::TypeWeight) -> gpui::FontWeight {
    use vizdaw_app::theme::TypeWeight;
    match w {
        TypeWeight::Light => gpui::FontWeight::LIGHT,
        TypeWeight::Regular => gpui::FontWeight::NORMAL,
        TypeWeight::Semibold => gpui::FontWeight::SEMIBOLD,
        other => panic!("no readout is {other:?}"),
    }
}

// Tap Tempo.

const TAP: &str = "transport.tap_tempo";
const READOUT: &str = "Tempo Readout";

/// The demo with its Song at 120 BPM, its default bar shown whole.
fn tap_setup(cx: &mut TestAppContext) -> Setup {
    let mut s = setup(cx, with_maps());
    s.resize(WIDE);
    s
}

/// `ms` milliseconds ago on the clock taps are timed on.
fn ago(ms: u64) -> u64 {
    vizdaw_ffi::clock::now_ns() - ms * 1_000_000
}

impl Setup {
    /// Taps at these milliseconds ago.
    fn tap_ago(&mut self, ms: &[u64]) {
        let times: Vec<u64> = ms.iter().map(|ms| ago(*ms)).collect();
        for at in times {
            self.update_model(|d| d.tap_tempo(Some(at)));
        }
    }

    fn tapping(&mut self) -> bool {
        self.with_doc(vizdaw_app::DocumentModel::tapping)
    }

    /// Lets the window poll once.
    fn wait_poll(&mut self) {
        self.cx.executor().advance_clock(Duration::from_millis(300));
        self.cx.run_until_parked();
    }
}

#[gpui::test]
fn the_tap_button_counts_on_mouse_down(cx: &mut TestAppContext) {
    let mut s = tap_setup(cx);
    assert_eq!(s.value("button", "Tap"), "off");
    let at = s.center("button", "Tap");
    s.cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    s.cx.run_until_parked();
    let first = "Tap 1 of at least 4. Esc cancels.";
    assert_eq!(s.status().as_deref(), Some(first));
    assert_eq!(s.value("button", "Tap"), "on");
    assert_eq!(s.value("textfield", READOUT), "120.00", "one tap: no speed");
    s.cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    s.cx.run_until_parked();
    assert_eq!(s.status().as_deref(), Some(first), "the release is no tap");
}

#[gpui::test]
fn the_readout_shows_the_taps(cx: &mut TestAppContext) {
    let mut s = tap_setup(cx);
    // The last is long enough ago that the next poll ends the run.
    s.tap_ago(&[5867, 5244, 4622, 4000]);
    assert_eq!(s.value("textfield", READOUT), "\u{2248} 96.4");
    assert_eq!(s.value("button", "Tap"), "on");
    assert!(s.maps().is_empty(), "the song waits for the end");
    s.wait_poll();
    assert_eq!(s.maps(), ["96.4"]);
    assert_eq!(s.value("textfield", READOUT), "96.40");
    assert_eq!(s.value("button", "Tap"), "off");
    assert_eq!(
        s.status().as_deref(),
        Some("Tempo set to 96.4 BPM. Undo puts 120 back.")
    );
}

/// The taps' text is not cut off: it fits the readout's box, whose sides
/// are 8 points of padding.
#[gpui::test]
fn the_speed_of_the_taps_fits_the_readout(cx: &mut TestAppContext) {
    use vizdaw_gpui::transport_bar::TAPS_OUTDENT;
    let mut s = tap_setup(cx);
    for t in vizdaw_app::theme::themes() {
        s.use_theme(&t.id);
        for value in [t.type_scale.body, t.type_scale.title] {
            let w = weight(value.weight);
            let taps = s.text_width("\u{2248} 188.8", value.size, w, true);
            let widest = s.text_width("999.99", value.size, w, true);
            // It may use the padding right of the box's widest text too.
            let room = widest + TAPS_OUTDENT + 8.;
            assert!(taps <= room, "{}: {taps} over {room}", t.id);
        }
    }
}

#[gpui::test]
fn esc_cancels_taps(cx: &mut TestAppContext) {
    let mut s = tap_setup(cx);
    s.fake.set_idle_problems(vec![PROBLEM.into()]);
    s.poll_until("Faults", |s| s.has("button", "Faults"));
    s.click("button", "Faults");
    assert!(s.faults_open());
    s.tap_ago(&[600, 0]);
    s.keys("escape");
    assert!(!s.tapping());
    assert_eq!(s.status(), None);
    assert_eq!(s.value("textfield", READOUT), "120.00");
    assert!(s.faults_open(), "that Esc was the taps'");
    s.keys("escape");
    assert!(!s.faults_open());
    s.wait_poll();
    assert!(s.maps().is_empty());
}

/// A held key is one tap, and a key counts from when it went down.
#[gpui::test]
fn a_held_key_is_one_tap(cx: &mut TestAppContext) {
    use std::cell::Cell;
    use std::rc::Rc;
    use vizdaw_gpui::press_time::{KeyFacts, set_key_facts};
    let mut s = tap_setup(cx);
    let facts = Rc::new(Cell::new(KeyFacts::default()));
    let answer = facts.clone();
    let app = s.app.clone();
    s.cx.update(|_, cx| {
        set_key_facts(move || answer.get(), cx);
        app.update(cx, |a, _| {
            let a = &mut *a;
            a.keys.record(TAP, "X", &mut a.prefs);
        });
        vizdaw_gpui::menus::rebind(cx);
    });
    // The app was busy for 600 ms before it saw the first press.
    facts.set(KeyFacts {
        age: Duration::from_millis(600),
        repeat: None,
    });
    s.keys("x");
    facts.set(KeyFacts::default());
    s.keys("x");
    s.keys("x");
    assert_eq!(
        s.status().as_deref(),
        Some("Tap 1 of at least 4. Esc cancels."),
        "held"
    );
    let keystroke = gpui::Keystroke::parse("x").unwrap();
    s.cx.simulate_event(gpui::KeyUpEvent { keystroke });
    s.keys("x");
    assert_eq!(
        s.status().as_deref(),
        Some("Tap 2 of at least 4. Esc cancels.")
    );
}

#[gpui::test]
fn a_learned_midi_message_counts_from_its_own_time(cx: &mut TestAppContext) {
    use vizdaw_ffi::surfaces::SurfaceEventRow;
    let mut s = tap_setup(cx);
    let came = ago(500);
    let tap = |at| SurfaceEventRow::Command {
        id: TAP.into(),
        programmatic: false,
        host_time_ns: Some(at),
    };
    s.fake
        .push_surface_events(vec![tap(came), tap(came + 500_000_000)]);
    // The session is asked at most every 50 ms.
    std::thread::sleep(Duration::from_millis(60));
    s.wait_poll();
    assert_eq!(s.value("textfield", READOUT), "\u{2248} 120.0");
}

/// A run whose last taps come with the poll that would end it: they count.
#[gpui::test]
fn waiting_messages_are_taps_before_the_run_ends(cx: &mut TestAppContext) {
    use vizdaw_ffi::surfaces::SurfaceEventRow;
    let mut s = tap_setup(cx);
    s.tap_ago(&[6000, 5500]);
    let command = |id: &str, ms| SurfaceEventRow::Command {
        id: id.into(),
        programmatic: false,
        host_time_ns: Some(ago(ms)),
    };
    // A command between them makes the rest wait a turn.
    s.fake.push_surface_events(vec![
        command(TAP, 5000),
        command("editors.snap", 4900),
        command(TAP, 4500),
    ]);
    std::thread::sleep(Duration::from_millis(60));
    s.wait_poll();
    s.wait_poll();
    assert!(!s.tapping());
    assert_eq!(s.maps().len(), 1, "{:?}", s.status());
}

/// Tap is part of the Tempo item: a bar saved before there was one shows
/// it, and it folds with the readout.
#[gpui::test]
fn a_custom_bar_still_has_tap(cx: &mut TestAppContext) {
    let mut s = tap_setup(cx);
    s.set_bar("cluster,tempo:small,signature");
    let [x, y, w, h] = s.frame("textfield", READOUT);
    let tap = s.frame("button", "Tap");
    assert!(tap[0] > x + w && tap[0] < x + w + 12., "beside it");
    assert!(tap[1] >= y - 1. && tap[1] + tap[3] <= y + h + 1.);
    assert!(s.frame("textfield", "Signature Readout")[0] >= tap[0] + tap[2]);
    s.set_bar("cluster,signature");
    assert!(!s.has("button", "Tap"));
    // Folded, its popover has it.
    s.set_bar("cluster,position_field,edit_fields,punch_fields,tempo:small,signature");
    s.resize(700.);
    assert!(!s.has("textfield", READOUT), "folded");
    assert!(!s.has("button", "Tap"));
    s.click("button", "More Transport Items");
    s.click("menuitem", "Tempo");
    s.click("button", "Tap");
    assert!(s.tapping());
    s.tap_ago(&[0]);
    assert!(s.has("button", "Tap"), "the popover stays");
}

/// A mouse tap counts from the press too, not from when the app gets to
/// it: seen together, these two are half a second apart.
#[gpui::test]
fn a_mouse_tap_counts_from_its_press(cx: &mut TestAppContext) {
    use std::cell::Cell;
    use std::rc::Rc;
    use vizdaw_gpui::press_time::{KeyFacts, set_key_facts};
    let mut s = tap_setup(cx);
    let age = Rc::new(Cell::new(Duration::from_millis(1000)));
    let answer = age.clone();
    s.cx.update(|_, cx| {
        let facts = move || KeyFacts {
            age: answer.get(),
            repeat: None,
        };
        set_key_facts(facts, cx);
    });
    let at = s.center("button", "Tap");
    s.cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    age.set(Duration::from_millis(500));
    s.cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    s.cx.run_until_parked();
    let text = s.value("textfield", READOUT);
    let shown = text.as_str().unwrap();
    let bpm: f64 = shown.trim_start_matches('\u{2248}').trim().parse().unwrap();
    // The app's own time between the two only makes them slower.
    assert!(bpm > 90. && bpm <= 120., "{text}");
}
