//! The header menu's destination items, the Track Synth sheet and Measure
//! (slice 10i Task 4), each acting on the document of the window that
//! drew it. Driven through GPUI's test platform with the scripted
//! session's `synth_fake()`.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use core_control::ControlError;
use core_control::server::Call;
use gpui::{
    Entity, InputEvent as _, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point,
    TestAppContext, VisualTestContext, WindowHandle, point, px,
};
use serde_json::Value;
use vizdaw_app::destination_sheets::TRACK_SYNTH_ON_CHANNEL;
use vizdaw_app::session::DocSession;
use vizdaw_app::testing::{FakeSession, synth_fake};
use vizdaw_app::{DocId, DocumentModel, DocumentStore};
use vizdaw_ffi::VizError;
use vizdaw_gpui::control::{self, CallSource};
use vizdaw_gpui::registry::Element;
use vizdaw_gpui::{AppState, DocumentWindow};

/// One demo window: its session and the window.
struct Win {
    fake: Arc<FakeSession>,
    window: WindowHandle<DocumentWindow>,
    cx: VisualTestContext,
}

struct Setup {
    app: Entity<AppState>,
    wins: Vec<Win>,
}

/// The app with one demo window per fake, in order, no calls logged yet.
fn setup(cx: &mut TestAppContext, fakes: Vec<FakeSession>) -> Setup {
    let fakes: Vec<Arc<FakeSession>> = fakes.into_iter().map(Arc::new).collect();
    let queue = Mutex::new(fakes.iter().cloned().collect::<VecDeque<_>>());
    let store = DocumentStore::new(
        Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
        Box::new(move || {
            let f = queue.lock().unwrap().pop_front().expect("a fake left");
            Ok(f as Arc<dyn vizdaw_app::session::DocSession>)
        }),
        Box::new(|_| Ok(Arc::new(synth_fake()))),
    );
    let app = cx.update(|cx| vizdaw_gpui::install(store, cx));
    let mut wins = Vec::new();
    for fake in fakes {
        let window = cx.update(|cx| vizdaw_gpui::new_demo(cx).expect("a demo window"));
        let vcx = VisualTestContext::from_window(window.into(), cx);
        vcx.run_until_parked();
        fake.clear_calls();
        wins.push(Win {
            fake,
            window,
            cx: vcx,
        });
    }
    // Groove (30) plays the Built-in Synth (5), Chords (31) plays Fake
    // Synth (7).
    for w in &mut wins {
        let mut lanes = w.fake.lanes_of(3);
        lanes[0].midi_dest = Some(5);
        lanes[1].midi_dest = Some(7);
        w.fake.set_lanes(3, lanes);
        w.relanes(&app);
        w.fake.clear_calls();
    }
    Setup { app, wins }
}

impl Win {
    fn doc(&self) -> DocId {
        self.window.read_with(&self.cx, |v, _| v.doc()).unwrap()
    }

    fn model<R>(&mut self, app: &Entity<AppState>, f: impl FnOnce(&DocumentModel) -> R) -> R {
        let doc = self.doc();
        app.read_with(&self.cx, |a, _| f(a.store.document(doc).unwrap()))
    }

    fn update_model(&mut self, app: &Entity<AppState>, f: impl FnOnce(&mut DocumentModel)) {
        let doc = self.doc();
        app.update(&mut self.cx, |a, cx| {
            a.store.with_document(doc, |d, _| f(d));
            cx.notify();
        });
        self.cx.run_until_parked();
    }

    /// The model reads the session's tracks again.
    fn relanes(&mut self, app: &Entity<AppState>) {
        let mut n = self.fake.snap();
        n.version += 1;
        self.update_model(app, |d| d.apply(n));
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

    /// The open menus' items: (title, enabled, checked).
    fn items(&mut self) -> Vec<(String, bool, bool)> {
        self.elements()
            .into_iter()
            .filter(|e| e.role == "menuitem")
            .map(|e| (e.label, e.enabled, e.selected))
            .collect()
    }

    fn item(&mut self, title: &str) -> (String, bool, bool) {
        let items = self.items();
        items
            .iter()
            .find(|i| i.0 == title)
            .cloned()
            .unwrap_or_else(|| panic!("no item {title:?} in {items:?}"))
    }

    fn click(&mut self, role: &str, label: &str) {
        let at = self.element(role, label).bounds.center();
        self.cx.simulate_click(at, Modifiers::none());
        self.cx.run_until_parked();
    }

    fn right_press(&mut self, at: Point<Pixels>) {
        self.cx.simulate_event(MouseDownEvent {
            button: MouseButton::Right,
            position: at,
            modifiers: Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        });
        self.cx.simulate_event(MouseUpEvent {
            button: MouseButton::Right,
            position: at,
            modifiers: Modifiers::none(),
            click_count: 1,
        });
        self.cx.run_until_parked();
    }

    /// A right press on the header row of track `name`, in its empty
    /// space under the kind icon.
    fn right_press_row(&mut self, name: &str) {
        let row = self
            .elements()
            .into_iter()
            .find(|e| {
                e.role == "button"
                    && e.label
                        .split(", ")
                        .nth(1)
                        .is_some_and(|n| n.starts_with(name))
            })
            .unwrap_or_else(|| panic!("no header row {name}"));
        let at = point(row.bounds.origin.x + px(12.), row.bounds.origin.y + px(36.));
        self.right_press(at);
    }

    /// The track whose header menu is open.
    fn header_menu(&mut self) -> Option<u64> {
        self.window
            .read_with(&self.cx, |v, _| v.track_headers().menu_lane())
            .unwrap()
    }

    fn sheet(&mut self) -> Option<String> {
        self.window
            .read_with(&self.cx, |v, _| v.sheet_label())
            .unwrap()
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }

    fn activate(&mut self) {
        self.window
            .update(&mut self.cx, |_, window, _| window.activate_window())
            .unwrap();
        self.cx.run_until_parked();
    }
}

struct NoCalls;

impl CallSource for NoCalls {
    fn next_call(&self) -> Option<Call> {
        None
    }
    fn reply(&self, _: u64, _: Result<Value, ControlError>) -> bool {
        true
    }
}

impl Win {
    fn version(&mut self, app: &Entity<AppState>) -> u64 {
        self.model(app, |d| d.snapshot().version)
    }

    /// A left click at `at` that lets nothing run afterwards, then a draw:
    /// the state a user sees right after the click.
    fn click_unparked(&mut self, at: Point<Pixels>) {
        for up in [false, true] {
            self.cx.update(|window, cx| {
                let input = if up {
                    MouseUpEvent {
                        button: MouseButton::Left,
                        position: at,
                        modifiers: Modifiers::none(),
                        click_count: 1,
                    }
                    .to_platform_input()
                } else {
                    MouseDownEvent {
                        button: MouseButton::Left,
                        position: at,
                        modifiers: Modifiers::none(),
                        click_count: 1,
                        first_mouse: false,
                    }
                    .to_platform_input()
                };
                window.dispatch_event(input, cx);
            });
        }
        self.cx.update(|window, cx| {
            let needed = window.draw(cx);
            needed.clear(cx);
        });
    }

    /// The next command's snapshot is newer than the document's.
    fn next_step_is_newer(&mut self, app: &Entity<AppState>) {
        let mut n = self.fake.snap();
        n.version = self.version(app) + 1;
        self.fake.bump(n);
    }

    fn has_text(&mut self, text: &str) -> bool {
        self.find("text", text).is_some()
    }

    fn buttons(&mut self) -> Vec<String> {
        // The sheet's own buttons come after its content.
        self.elements()
            .into_iter()
            .filter(|e| e.role == "button")
            .map(|e| e.label)
            .filter(|l| ["Cancel", "Track Synth", "Done"].contains(&l.as_str()))
            .collect()
    }

    fn open_track_synth(&mut self, name: &str) {
        self.right_press_row(name);
        self.click("menuitem", "Track Synth\u{2026}");
    }

    fn status(&mut self, app: &Entity<AppState>) -> Option<String> {
        self.model(app, |d| d.status().map(String::from))
    }
}

/// README 155: the header menu starts with Track Synth…, Edit
/// Destination… and New MIDI Destination…, then Takes ▸, a separator and
/// Colour ▸ (`E/LaneHeaderView.swift:396-411`).
#[gpui::test]
fn the_header_menu_starts_with_the_destination_items(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![synth_fake()]);
    let w = &mut s.wins[0];
    w.right_press_row("Chords");
    assert_eq!(w.header_menu(), Some(31));
    // Chords plays Fake Synth: the first two are enabled; the third waits
    // for Task 5's sheet.
    assert_eq!(
        w.items()[..5],
        [
            ("Track Synth\u{2026}".into(), true, false),
            ("Edit Destination\u{2026}".into(), false, false),
            ("New MIDI Destination\u{2026}".into(), false, false),
            ("Takes".into(), true, false),
            // An external destination has no strip to colour.
            ("Colour".into(), false, false),
        ]
    );
    w.keys("escape");
    // Groove plays the Built-in Synth: no external destination.
    w.right_press_row("Groove");
    assert_eq!(
        w.item("Track Synth\u{2026}"),
        ("Track Synth\u{2026}".into(), false, false)
    );
    assert!(!w.item("Edit Destination\u{2026}").1);
}

/// README 155: Track Synth sets the return up and the sheet stays open.
#[gpui::test]
fn track_synth_sets_up_the_return_and_stays_open(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![synth_fake()]);
    let w = &mut s.wins[0];
    w.open_track_synth("Chords");
    assert_eq!(w.sheet().as_deref(), Some("Track Fake Synth"));
    assert_eq!(w.buttons(), ["Cancel", "Track Synth"]);
    w.click("button", "Increase Return input");
    w.click("button", "Increase Return input");
    assert!(w.has_text("Return input: In 3"));
    w.click("checkbox", "Stereo (two channels)");
    assert!(w.has_text("Return input: In 3+4"));
    w.keys("enter");
    assert_eq!(w.fake.track_synth_calls(), [(3, 31, 2, true, false, false)]);
    assert_eq!(w.sheet().as_deref(), Some("Track Fake Synth"));
    assert!(w.has_text(
        "Fake Synth audio records the return. Measure its latency with the synth connected."
    ));
    assert_eq!(w.buttons(), ["Done"]);
    assert!(!w.element("checkbox", "Stereo (two channels)").enabled);
    w.keys("escape");
    assert_eq!(w.sheet(), None);
}

/// Measure runs off the UI thread and shows what it found (port of
/// `T/SynthSheetsTests.swift:73-93`).
#[gpui::test]
fn measure_runs_off_the_ui_thread_and_shows_the_result(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![synth_fake()]);
    let app = s.app.clone();
    let w = &mut s.wins[0];
    w.fake.set_measured(12.5, 5);
    w.open_track_synth("Chords");
    let before = w.version(&app);
    w.next_step_is_newer(&app);
    let at = w.element("button", "Measure").bounds.center();
    w.click_unparked(at);
    assert!(w.has_text("Measuring\u{2026}"));
    assert!(!w.element("button", "Measure").enabled);
    assert!(w.fake.measures().is_empty());
    w.cx.run_until_parked();
    assert_eq!(w.fake.measures(), [7]);
    assert!(w.has_text("Return latency 12.5 ms (5 of 5 notes heard)."));
    assert!(w.has_text("Return latency: 12.5 ms"));
    assert!(w.element("button", "Measure").enabled);
    assert!(w.version(&app) > before);
    w.fake.set_call_error(
        "measure_return",
        Some(VizError::Model {
            message: "No signal on the synth's return input".into(),
        }),
    );
    w.click("button", "Measure");
    assert!(w.has_text("No signal on the synth's return input"));
}

#[gpui::test]
fn one_measure_at_a_time_per_sheet(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![synth_fake()]);
    let w = &mut s.wins[0];
    w.open_track_synth("Chords");
    let at = w.element("button", "Measure").bounds.center();
    w.click_unparked(at);
    w.click_unparked(at);
    w.cx.run_until_parked();
    assert_eq!(w.fake.measures(), [7]);
}

/// Review Focus 1: the step is applied though the sheet closed.
#[gpui::test]
fn a_measure_still_applies_when_its_sheet_closes(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![synth_fake()]);
    let app = s.app.clone();
    let w = &mut s.wins[0];
    w.fake.set_measured(12.5, 5);
    w.open_track_synth("Chords");
    let before = w.version(&app);
    w.next_step_is_newer(&app);
    let at = w.element("button", "Measure").bounds.center();
    w.click_unparked(at);
    w.keys("escape");
    assert_eq!(w.sheet(), None);
    w.cx.run_until_parked();
    assert_eq!(w.fake.measures(), [7]);
    assert!(w.version(&app) > before);
    let latency = w
        .fake
        .destinations()
        .unwrap()
        .into_iter()
        .find(|d| d.id == 7)
        .map(|d| d.return_latency_ms);
    assert_eq!(latency, Some(12.5));
}

/// README 157: under the channel the item opens no sheet.
#[gpui::test]
fn under_the_channel_track_synth_opens_no_sheet(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![synth_fake()]);
    let app = s.app.clone();
    let w = &mut s.wins[0];
    w.cx.update(|_, cx| control::pump(&NoCalls, cx));
    w.open_track_synth("Chords");
    assert_eq!(w.sheet(), None);
    assert_eq!(w.status(&app).as_deref(), Some(TRACK_SYNTH_ON_CHANNEL));
}

/// Review Focus 5: the sheet acts on the window that opened it.
#[gpui::test]
fn the_track_synth_sheet_keeps_its_window(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![synth_fake(), synth_fake()]);
    s.wins[0].activate();
    s.wins[0].open_track_synth("Chords");
    assert_eq!(s.wins[0].sheet().as_deref(), Some("Track Fake Synth"));
    s.wins[1].activate();
    assert_eq!(s.wins[1].sheet(), None);
    s.wins[0].keys("enter");
    assert_eq!(s.wins[0].fake.track_synth_calls().len(), 1);
    assert!(s.wins[1].fake.track_synth_calls().is_empty());
}

/// Ruling 6: a sheet reads nothing while it is drawn.
#[gpui::test]
fn a_steady_sheet_reads_nothing(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![synth_fake()]);
    let w = &mut s.wins[0];
    w.open_track_synth("Chords");
    w.cx.run_until_parked();
    let (reads, calls) = (w.fake.destination_reads(), w.fake.calls().len());
    for _ in 0..3 {
        w.cx.refresh().unwrap();
        w.cx.run_until_parked();
    }
    assert_eq!(w.fake.destination_reads(), reads);
    assert_eq!(w.fake.calls().len(), calls);
}
