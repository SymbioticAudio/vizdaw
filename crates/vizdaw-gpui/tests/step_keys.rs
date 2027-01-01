//! Step entry's keys in the document window (Swift `KeyRouter` with step
//! entry): `.`, the number row and Delete keep their global meaning while
//! step entry is off and are step entry's while it is on; "reserve number
//! row" keeps the row the locators'; a focused text field types them; the
//! locator keys (0–9, ⌥0–9, ⌥⇧0–9) as the platforms deliver them; R does
//! not record from a text field; only rest, tie and Delete Last Step
//! repeat while held. Driven through GPUI's test platform.

use std::sync::Arc;

use gpui::{
    Entity, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent,
    MouseUpEvent, Pixels, Point, TestAppContext, VisualTestContext, WindowHandle,
};
use vizdaw_app::DocumentStore;
use vizdaw_app::editor::{DetailEditorKind, EditorTarget};
use vizdaw_app::testing::{FakeSession, demo_fake, roll_fake};
use vizdaw_ffi::edit::{EditCommand, EventEdit};
use vizdaw_ffi::step::{NoteValueRow, StepInputRow};
use vizdaw_gpui::{AppState, DocumentWindow};

const BAR: i64 = 61_440;

/// `Keystroke::parse` wants a `&'static str`.
fn leak(k: &str) -> &'static str {
    Box::leak(k.to_owned().into_boxed_str())
}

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

    /// Presses `keys` and lets each key up (as a keyboard does).
    fn keys(&mut self, keys: &str) {
        for k in keys.split_whitespace() {
            self.cx.simulate_keystrokes(k);
            self.up(k);
        }
        self.cx.run_until_parked();
    }

    fn up(&mut self, k: &str) {
        let keystroke = Keystroke::parse(leak(k)).unwrap();
        self.cx.simulate_event(KeyUpEvent { keystroke });
    }

    /// A key-down the platform reports as a key repeat.
    fn held(&mut self, k: &str) {
        let keystroke = Keystroke::parse(leak(k)).unwrap();
        self.cx.simulate_event(KeyDownEvent {
            keystroke,
            is_held: true,
            prefer_character_input: false,
        });
        self.cx.run_until_parked();
    }

    /// A key-down as macOS and Linux deliver ⌥⇧`digit` on a US layout:
    /// the shifted character, ⇧ folded into it.
    fn alt_shifted(&mut self, shifted: &str) {
        let keystroke = Keystroke {
            modifiers: Modifiers {
                alt: true,
                ..Modifiers::default()
            },
            key: shifted.into(),
            key_char: None,
        };
        self.cx.simulate_event(KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        self.cx.simulate_event(KeyUpEvent { keystroke });
        self.cx.run_until_parked();
    }

    fn tick(&self) -> i64 {
        use vizdaw_app::DocSession;
        self.fake.transport().unwrap().tick
    }

    fn set_tick(&mut self, tick: i64) {
        self.fake.set_transport(|t| t.tick = tick);
        self.update_model(|d| {
            let _ = d.poll_transport();
        });
    }

    fn locator(&mut self, n: usize) -> Option<i64> {
        self.model(|d| d.layout().transport.locator(n))
    }

    fn step_inputs(&self) -> Vec<StepInputRow> {
        self.fake
            .step_inputs()
            .into_iter()
            .map(|(_, _, i)| i)
            .collect()
    }

    fn step_on(&mut self) -> bool {
        self.model(|d| d.step_entry_on())
    }

    fn element_center(&mut self, label: &str) -> Point<Pixels> {
        self.window
            .read_with(&self.cx, |v, _| {
                let r = v.registry().borrow();
                let e = r.elements().iter().find(|e| e.label == label).cloned();
                e.map(|e| e.bounds.center())
            })
            .unwrap()
            .unwrap_or_else(|| panic!("no {label:?}"))
    }

    fn element_value(&mut self, label: &str) -> Option<String> {
        self.window
            .read_with(&self.cx, |v, _| {
                let r = v.registry().borrow();
                let e = r.elements().iter().find(|e| e.label == label).cloned();
                e.and_then(|e| e.value)
            })
            .unwrap()
    }

    fn click_at(&mut self, position: Point<Pixels>) {
        self.cx.simulate_event(MouseDownEvent {
            position,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count: 1,
            first_mouse: false,
        });
        self.cx.simulate_event(MouseUpEvent {
            position,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count: 1,
        });
        self.cx.run_until_parked();
    }

    /// The keyboard layout the windows see (`None`: the platform's).
    fn set_layout(&mut self, id: Option<&str>) {
        self.app.update(&mut self.cx, |a, cx| {
            a.keyboard_layout_override = id.map(String::from);
            cx.notify();
        });
        self.cx.run_until_parked();
    }

    fn set_reserve(&mut self, on: bool) {
        self.app.update(&mut self.cx, |a, cx| {
            a.prefs.set_reserve_number_row(on).unwrap();
            cx.notify();
        });
        self.cx.run_until_parked();
    }
}

/// The carry from the locators: with step entry off, 2 goes to locator 2,
/// ⌥2 sets it and ⌥⇧2 clears it, both as the test platform names the
/// chord and as macOS and Linux deliver it (`alt-@` on a US layout).
#[gpui::test]
fn the_locator_keys_go_set_and_clear(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    s.set_tick(BAR);
    s.keys("alt-2");
    assert_eq!(s.locator(2), Some(BAR), "⌥2 sets locator 2");
    s.set_tick(0);
    s.keys("2");
    assert_eq!(s.tick(), BAR, "2 goes to locator 2");
    s.keys("alt-shift-2");
    assert_eq!(s.locator(2), None, "⌥⇧2 clears locator 2");
    // As the platforms report ⌥⇧2 on a US layout: the shifted character.
    s.set_layout(Some("com.apple.keylayout.US"));
    s.set_tick(2 * BAR);
    s.keys("alt-2");
    assert_eq!(s.locator(2), Some(2 * BAR));
    s.alt_shifted("@");
    assert_eq!(s.locator(2), None, "⌥@ clears locator 2");
    for (n, shifted) in [
        (0, ")"),
        (1, "!"),
        (3, "#"),
        (4, "$"),
        (5, "%"),
        (6, "^"),
        (7, "&"),
        (8, "*"),
        (9, "("),
    ] {
        s.keys(&format!("alt-{n}"));
        assert_eq!(s.locator(n), Some(2 * BAR), "⌥{n}");
        s.alt_shifted(shifted);
        assert_eq!(s.locator(n), None, "⌥⇧{n}");
    }
    s.keys("alt-0");
    s.set_tick(0);
    s.keys("0");
    assert_eq!(s.tick(), 2 * BAR, "0 goes to locator 0");
}

/// On any other layout the shifted character is another key (German
/// ⌥⇧6 arrives as `alt-&`, US ⌥⇧7; French ⌥ on the 1 key too), so the
/// US aliases are not bound: `alt-&` clears nothing. The named chord
/// still works.
#[gpui::test]
fn shifted_characters_clear_nothing_off_a_us_layout(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    s.set_tick(BAR);
    s.set_layout(Some("com.apple.keylayout.German"));
    s.keys("alt-7");
    s.alt_shifted("&");
    assert_eq!(s.locator(7), Some(BAR), "alt-& is not ⌥⇧7 here");
    s.set_layout(None);
    s.alt_shifted("&");
    assert_eq!(s.locator(7), Some(BAR), "nor on the test platform's layout");
    s.keys("alt-shift-7");
    assert_eq!(s.locator(7), None, "the named chord clears it");
    for (id, us) in [
        ("com.apple.keylayout.US", true),
        ("com.apple.keylayout.ABC", true),
        ("com.apple.keylayout.USExtended", true),
        ("English (US)", true),
        ("com.apple.keylayout.German", false),
        ("com.apple.keylayout.French", false),
        ("com.apple.keylayout.British", false),
        ("English (UK)", false),
        ("English (US, intl., with dead keys)", false),
        ("unknown", false),
        ("", false),
    ] {
        assert_eq!(vizdaw_gpui::menus::us_layout(id), us, "{id}");
    }
}

/// Off, `.` is Next Marker, `2` locator 2 and Delete deletes the selected
/// notes; on (T), they are Dotted, Half Note and Delete Last Step, Delete
/// even while the Piano Roll has the keyboard.
#[gpui::test]
fn step_keys_win_only_during_step_entry(cx: &mut TestAppContext) {
    let mut s = setup(cx, roll_fake());
    s.fake.set_marker_ticks(vec![BAR]);
    s.update_model(|d| d.update_layout(|l| l.views.current_mut().bottom.size = 360.));
    s.update_model(|d| {
        d.open_detail(
            EditorTarget::Lane { seq: 3, lane: 31 },
            Some(DetailEditorKind::PianoRoll),
        )
    });
    s.keys(".");
    assert_eq!(s.tick(), BAR, ". is Next Marker");
    s.set_tick(2 * BAR);
    s.keys("alt-2");
    s.set_tick(0);
    s.keys("2");
    assert_eq!(s.tick(), 2 * BAR, "2 is locator 2");
    // Select the C4 note on the roll, which then has the keyboard.
    let note = s.element_center("Note C4, bar 1 beat 1, velocity 64");
    s.click_at(note);
    assert!(s.model(|d| d.roll_focused()));
    s.keys("backspace");
    assert!(
        s.fake.edits().iter().any(|e| matches!(
            e,
            EditCommand::Event {
                edit: EventEdit::Delete { .. }
            }
        )),
        "Delete deletes the selected notes: {:?}",
        s.fake.edits()
    );
    assert!(s.step_inputs().is_empty());

    s.set_tick(0);
    s.keys("t");
    assert!(s.step_on(), "T turns step entry on");
    let edits = s.fake.edits().len();
    s.keys(". 2 backspace");
    assert_eq!(
        s.step_inputs(),
        [
            StepInputRow::Dot,
            StepInputRow::Value {
                value: NoteValueRow::Half
            },
            StepInputRow::DeleteLast
        ]
    );
    assert_eq!(s.tick(), 0, "neither Next Marker nor the locator");
    assert_eq!(s.fake.edits().len(), edits, "the roll deleted nothing");
    s.keys("t");
    assert!(!s.step_on(), "T turns it off");
    s.keys("2");
    assert_eq!(s.tick(), 2 * BAR, "the number row is the locators' again");
}

/// With "reserve number row" on, `2` stays locator 2 during step entry;
/// `.` is still Dotted.
#[gpui::test]
fn a_reserved_number_row_stays_the_locators(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    s.set_tick(BAR);
    s.keys("alt-2");
    s.set_tick(0);
    s.set_reserve(true);
    s.keys("t");
    assert!(s.step_on());
    s.keys("2 .");
    assert_eq!(s.tick(), BAR, "2 is locator 2");
    assert_eq!(s.step_inputs(), [StepInputRow::Dot]);
    s.set_reserve(false);
    s.keys("2");
    assert_eq!(
        s.step_inputs().last(),
        Some(&StepInputRow::Value {
            value: NoteValueRow::Half
        })
    );
}

/// A focused text field types `.`, `2` and Delete during step entry; T
/// and R type too, and R does not record.
#[gpui::test]
fn a_focused_text_field_types_the_step_keys(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    s.keys("t");
    assert!(s.step_on());
    // The Position field, its text all selected by the click.
    let at = s.element_center("Position");
    s.click_at(at);
    s.keys(". 2 2 backspace t");
    assert_eq!(s.element_value("Position").as_deref(), Some(".2t"));
    assert!(s.step_inputs().is_empty(), "{:?}", s.step_inputs());
    assert!(s.step_on(), "T typed, not run");
    // Record's R: step entry off, the field still typing.
    s.update_model(|d| d.stop_step_entry());
    s.keys("r");
    assert_eq!(s.element_value("Position").as_deref(), Some(".2tr"));
    assert_eq!(s.fake.count("record(3)"), 0, "R typed, not recorded");
    assert_eq!(s.model(|d| d.status().map(String::from)), None);
    // Out of the field, R runs Record (the demo has no armed track).
    s.keys("escape r");
    assert_eq!(
        s.model(|d| d.status().map(String::from)).as_deref(),
        Some("arm a track that has an input to record")
    );
}

fn count(s: &Setup, i: StepInputRow) -> usize {
    s.step_inputs().iter().filter(|x| **x == i).count()
}

/// Only rest, tie and Delete Last Step run again while their key is
/// held; Dotted, a value and T run once per press.
#[gpui::test]
fn only_rest_tie_and_delete_last_repeat(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    s.keys("t");
    s.cx.simulate_keystrokes(".");
    s.held(".");
    s.held(".");
    s.up(".");
    assert_eq!(s.step_inputs(), [StepInputRow::Dot], "Dotted once");
    assert!(s.model(|d| d.step_entry().state().unwrap().dotted));
    s.cx.simulate_keystrokes("4");
    s.held("4");
    s.up("4");
    assert_eq!(s.step_inputs().len(), 2, "a value once");
    s.cx.simulate_keystrokes("0");
    s.held("0");
    s.held("0");
    s.up("0");
    let rests = s
        .step_inputs()
        .iter()
        .filter(|i| **i == StepInputRow::Rest)
        .count();
    assert_eq!(rests, 3, "Rest repeats");
    s.cx.simulate_keystrokes("=");
    s.held("=");
    s.up("=");
    s.cx.simulate_keystrokes("backspace");
    s.held("backspace");
    s.up("backspace");
    assert_eq!(count(&s, StepInputRow::Tie), 2, "Tie repeats");
    assert_eq!(
        count(&s, StepInputRow::DeleteLast),
        2,
        "Delete Last Step repeats"
    );
    // A pressed key again after letting go runs again.
    s.keys(".");
    assert_eq!(count(&s, StepInputRow::Dot), 2);
    // T held does not flip step entry back and forth.
    s.cx.simulate_keystrokes("t");
    s.held("t");
    s.up("t");
    s.cx.run_until_parked();
    assert!(!s.step_on());
}

/// The Step menu's items, as built for the platform menus.
fn step_menu(s: &mut Setup) -> Vec<vizdaw_gpui::menus::ItemSpec> {
    s.cx.update(|_, cx| vizdaw_gpui::menus::shown(cx))
        .expect("the menus are shown")
        .menus
        .into_iter()
        .find(|m| m.title == "MIDI")
        .expect("a MIDI menu")
        .items
        .into_iter()
        .find_map(|i| match i {
            vizdaw_gpui::menus::ItemSpec::Submenu { title, items, .. } if title == "Step Entry" => {
                Some(items)
            }
            _ => None,
        })
        .expect("a Step Entry submenu")
}

/// Runs menu item `id` as its platform menu item does.
fn menu_item(s: &mut Setup, id: &str) {
    s.cx.update(|window, cx| window.dispatch_action(vizdaw_gpui::menus::action_for(id), cx));
    s.cx.run_until_parked();
}

/// With the Step menu built, its keys are still step entry's only: off,
/// `2` is locator 2 and `.` Next Marker; on, Half Note and Dotted. The
/// menu items carry the keys' own action (macOS shows a key equivalent
/// only for an action it finds bound) and bind nothing more.
#[gpui::test]
fn the_step_menu_leaves_the_keys_to_step_entry(cx: &mut TestAppContext) {
    use vizdaw_gpui::menus::ItemSpec;
    let mut s = setup(cx, demo_fake());
    s.fake.set_marker_ticks(vec![BAR]);
    let items = step_menu(&mut s);
    let enabled: Vec<(&str, bool)> = items
        .iter()
        .filter_map(|i| match i {
            ItemSpec::Command { id, enabled, .. } => Some((*id, *enabled)),
            _ => None,
        })
        .collect();
    assert_eq!(enabled[0], ("step.entry", true));
    assert!(enabled[1..].iter().all(|(_, e)| !e), "{enabled:?}");
    // Each item's action is the one its key is bound to, and only there.
    for id in ["step.entry", "step.half", "step.dot", "step.delete_last"] {
        let action = vizdaw_gpui::menus::action_for(id);
        // As macOS looks it up for the menu item: in the whole keymap.
        let bound: Vec<gpui::KeyBinding> = s.cx.update(|_, cx| {
            cx.key_bindings()
                .borrow()
                .bindings_for_action(action.as_ref())
                .cloned()
                .collect()
        });
        assert!(!bound.is_empty(), "{id} shows its key");
        assert!(
            bound.iter().all(|b| b.action().name() == "vizdaw::StepKey"),
            "{id}"
        );
    }

    s.set_tick(2 * BAR);
    s.keys("alt-2");
    s.set_tick(0);
    s.keys(".");
    assert_eq!(s.tick(), BAR, ". is Next Marker");
    s.keys("2");
    assert_eq!(s.tick(), 2 * BAR, "2 is locator 2");
    assert!(s.step_inputs().is_empty());

    s.set_tick(0);
    menu_item(&mut s, "step.entry");
    assert!(s.step_on(), "Step › Step Entry turns it on");
    assert!(step_menu(&mut s).iter().all(|i| match i {
        ItemSpec::Command { enabled, .. } => *enabled,
        _ => true,
    }));
    s.keys("2 .");
    assert_eq!(
        s.step_inputs(),
        [
            StepInputRow::Value {
                value: NoteValueRow::Half
            },
            StepInputRow::Dot
        ]
    );
    assert_eq!(s.tick(), 0, "neither the locator nor Next Marker");
}

/// A menu item is not a held key: Dotted chosen twice runs twice, and
/// the `.` pressed after it still runs.
#[gpui::test]
fn step_menu_items_run_every_time(cx: &mut TestAppContext) {
    let mut s = setup(cx, demo_fake());
    s.keys("t");
    assert!(s.step_on());
    menu_item(&mut s, "step.dot");
    menu_item(&mut s, "step.dot");
    assert_eq!(s.step_inputs(), [StepInputRow::Dot, StepInputRow::Dot]);
    s.cx.simulate_keystrokes(".");
    s.cx.run_until_parked();
    assert_eq!(s.step_inputs().len(), 3, "the key after the menu item");
    // The key is still down: a repeat of it does not run again.
    s.held(".");
    assert_eq!(s.step_inputs().len(), 3, "held, not repeated");
    menu_item(&mut s, "step.dot");
    assert_eq!(
        s.step_inputs().len(),
        4,
        "the menu item while the key is down"
    );
    s.up(".");
    s.keys(".");
    assert_eq!(s.step_inputs().len(), 5);
}

/// A played key down and up, as the fake core hands them to the app.
fn played(pitch: u8) -> [vizdaw_ffi::NoteInRow; 2] {
    let n = |on: bool| vizdaw_ffi::NoteInRow {
        pitch,
        velocity: if on { 0x8000 } else { 0 },
        channel: 0,
        on,
    };
    [n(true), n(false)]
}

/// Notes played on a MIDI source reach the front document's step entry
/// on the app's timer (Swift `NoteInputHub`; slice 10r Task 14), over a
/// fake core: no port is opened. Off, nothing is entered; a document
/// without the focus enters nothing.
#[gpui::test]
fn step_entry_hears_the_played_keyboard(cx: &mut TestAppContext) {
    use vizdaw_app::testing::FakeCore;
    let core = Arc::new(FakeCore::new());
    let store = DocumentStore::with_core(core.clone());
    let (app, first, second) = cx.update(|cx| {
        let app = vizdaw_gpui::install(store, cx);
        let first = vizdaw_gpui::new_demo(cx).expect("a demo window");
        let second = vizdaw_gpui::new_demo(cx).expect("a second demo window");
        (app, first, second)
    });
    cx.run_until_parked();
    let fakes: Vec<Arc<FakeSession>> = core.made().into_iter().map(|(_, f)| f).collect();
    let doc = |w: WindowHandle<DocumentWindow>, cx: &mut TestAppContext| {
        w.read_with(cx, |v, _| v.doc()).unwrap()
    };
    // The front document is the second made, so "the first that listens"
    // is never mistaken for the focused one.
    let (a, b) = (doc(second, cx), doc(first, cx));
    let (fa, fb) = (fakes[1].clone(), fakes[0].clone());
    second
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    assert_eq!(app.read_with(cx, |s, _| s.store.front()), Some(a));
    // Let the timer run: a tick is 16 ms while something listens.
    let ticks = |cx: &mut TestAppContext| {
        for _ in 0..8 {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(20));
            cx.run_until_parked();
        }
    };
    let step = |doc, on: bool, cx: &mut TestAppContext| {
        app.update(cx, |s, cx| {
            s.store.with_document(doc, |d, _| {
                let args = [("on".to_owned(), core_control::registry::ArgValue::Flag(on))];
                vizdaw_app::commands::run("step.entry", &args, d).unwrap();
            });
            cx.notify();
        });
    };
    let history = |doc, cx: &mut TestAppContext| {
        app.read_with(cx, |s, _| {
            s.store
                .document(doc)
                .and_then(|d| d.step_entry().state().map(|st| st.history.clone()))
                .unwrap_or_default()
        })
    };

    // Off: nothing listens, so nothing is read or entered.
    core.play_notes(&played(60));
    ticks(cx);
    assert_eq!(core.call_count("note_input_start"), 0, "nothing opened");
    assert_eq!(core.queued_notes(), 2, "nothing read");
    assert!(fa.step_inputs().is_empty());

    // On, at the insertion point: what was played before is dropped,
    // a note now is one step there, and the cursor moves on.
    fa.set_transport(|t| t.tick = BAR);
    step(a, true, cx);
    ticks(cx);
    // (A store read, on the background executor: the app's tests show
    // the poll never starts it itself.)
    assert_eq!(core.call_count("note_input_start"), 1);
    assert_eq!(core.queued_notes(), 0);
    assert!(fa.step_inputs().is_empty(), "the stale notes dropped");
    core.play_notes(&played(64));
    ticks(cx);
    let h = history(a, cx);
    assert_eq!(h.len(), 1, "one step: {h:?}");
    assert_eq!(h[0].tick, BAR, "at the insertion point");
    let tick = {
        use vizdaw_app::DocSession;
        fa.transport().unwrap().tick
    };
    assert_eq!(tick, BAR + h[0].length, "the cursor moved on");

    // The other document, on too but without the focus, enters nothing.
    step(b, true, cx);
    ticks(cx);
    core.play_notes(&played(67));
    ticks(cx);
    assert_eq!(history(a, cx).len(), 2);
    assert!(fb.step_inputs().is_empty(), "not the front document");

    // Off: nothing is entered, and the input stops once nobody listens.
    step(a, false, cx);
    step(b, false, cx);
    ticks(cx);
    core.play_notes(&played(69));
    ticks(cx);
    assert_eq!(fa.step_inputs().len(), 4);
    assert!(fb.step_inputs().is_empty());
    assert!(!core.note_input_listening(), "stopped");
}

// The Step Editor's own keys (step sequencer plan Task 12), over the real
// core: they act while it has the keyboard, and nowhere else.

mod in_the_step_editor {
    use super::*;
    use gpui::{px, size};
    use vizdaw_app::editor::{DetailSlot, PaneSide, PaneView, TornId};
    use vizdaw_app::step_editor::{StepEditorView, frame};
    use vizdaw_app::{DocSession, DocumentModel};
    use vizdaw_ffi::Session;
    use vizdaw_ffi::co_producer_fixture::{int, text};
    use vizdaw_ffi::tracks::TrackKindRow;
    use vizdaw_gpui::{RunCommand, WindowKind};

    const PANE: DetailSlot = DetailSlot::Pane;

    struct Beat {
        s: Arc<Session>,
        region: u64,
        track: u64,
        app: Entity<AppState>,
        window: WindowHandle<DocumentWindow>,
        cx: VisualTestContext,
    }

    /// A pattern of two bars, open in the bottom pane with the keyboard.
    fn beat(cx: &mut TestAppContext) -> Beat {
        vizdaw_ffi::host::force_offline();
        let s = Session::new_demo().unwrap();
        let seq = s.snapshot().unwrap().sequences[0].id;
        let ids = || -> Vec<u64> { s.lanes(seq).unwrap().iter().map(|l| l.id).collect() };
        let before = ids();
        s.new_track(seq, TrackKindRow::Instrument, None).unwrap();
        let track = ids().into_iter().find(|l| !before.contains(l)).unwrap();
        let args = vec![
            int("track", track),
            int("tick", 0),
            int("length", (2 * BAR) as u64),
            text("name", "Beat"),
        ];
        s.run_translated("pattern.create".into(), args).unwrap();
        let region = s.regions(seq, Some(track)).unwrap()[0].event;
        let song: Arc<dyn DocSession> = s.clone();
        let store = DocumentStore::new(
            Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
            Box::new(move || Ok(song.clone())),
            Box::new(|_| Ok(Arc::new(demo_fake()))),
        );
        let (app, window) = cx.update(|cx| {
            let app = vizdaw_gpui::install(store, cx);
            (app, vizdaw_gpui::new_demo(cx).expect("a demo window"))
        });
        let vcx = VisualTestContext::from_window(window.into(), cx);
        vcx.simulate_resize(size(px(1100.), px(1000.)));
        vcx.run_until_parked();
        let mut b = Beat {
            s,
            region,
            track,
            app,
            window,
            cx: vcx,
        };
        let target = EditorTarget::Region {
            seq,
            lane: track,
            region,
        };
        b.update_model(|d| {
            d.select(Some(seq));
            d.select_track(track, false);
            d.open_detail(target, None);
            d.update_layout(|l| {
                let p = l.views.current_mut().pane_mut(PaneSide::Bottom);
                p.shown = true;
                p.view = PaneView::Editor;
                p.size = 700.;
            });
        });
        assert_eq!(b.model(|d| d.detail_kind_name()), "step_editor");
        b
    }

    impl Beat {
        fn model<R>(&self, f: impl FnOnce(&DocumentModel) -> R) -> R {
            let doc = self.window.read_with(&self.cx, |v, _| v.doc()).unwrap();
            self.app
                .read_with(&self.cx, |a, _| f(a.store.document(doc).unwrap()))
        }
        fn update_model(&mut self, f: impl FnOnce(&mut DocumentModel)) {
            let doc = self.window.read_with(&self.cx, |v, _| v.doc()).unwrap();
            self.app.update(&mut self.cx, |a, cx| {
                a.store.with_document(doc, |d, _| f(d));
                cx.notify();
            });
            self.cx.run_until_parked();
        }
        fn view(&self) -> StepEditorView {
            self.model(|d| frame(d, PANE).unwrap().view)
        }
        /// The selected row's place and step.
        fn at(&self) -> (usize, u32) {
            let v = self.view();
            let rows = self.model(|d| frame(d, PANE).unwrap().rows);
            (rows.iter().position(|r| r.id == v.row).unwrap(), v.step)
        }
        /// Kick's step 1: its velocity (of 127) and repeats.
        fn first(&self) -> (u16, u8) {
            let c = self.s.pattern(self.region).unwrap().unwrap().rows[0].steps[0];
            (c.velocity >> 9, c.repeats)
        }
        fn json(&self) -> String {
            self.s.debug_document_json()
        }
        fn keys(&mut self, keys: &str) {
            for k in keys.split_whitespace() {
                self.cx.simulate_keystrokes(k);
                self.up(k);
            }
            self.cx.run_until_parked();
        }
        fn up(&mut self, k: &str) {
            let keystroke = Keystroke::parse(leak(k)).unwrap();
            self.cx.simulate_event(KeyUpEvent { keystroke });
        }
        fn held(&mut self, k: &str) {
            let keystroke = Keystroke::parse(leak(k)).unwrap();
            self.cx.simulate_event(KeyDownEvent {
                keystroke,
                is_held: true,
                prefer_character_input: false,
            });
            self.cx.run_until_parked();
        }
        fn run(&mut self, id: &'static str) {
            self.cx.dispatch_action(RunCommand::new(id));
            self.cx.run_until_parked();
        }
        /// The arrangement has the keyboard.
        fn arrange(&mut self) {
            self.window
                .update(&mut self.cx, |v, w, cx| {
                    let f = gpui::Focusable::focus_handle(v, cx);
                    w.focus(&f, cx);
                })
                .unwrap();
            self.cx.run_until_parked();
        }
        fn sheet(&self) -> Option<String> {
            self.window
                .read_with(&self.cx, |v, _| v.sheet_label())
                .unwrap()
        }
        fn center(&self, role: &str, label: &str) -> Point<Pixels> {
            self.window
                .read_with(&self.cx, |v, _| {
                    let r = v.registry().borrow();
                    let mut all = r.elements().iter();
                    let e = all.find(|e| e.role == role && e.label == label);
                    e.map(|e| e.bounds.center())
                })
                .unwrap()
                .unwrap_or_else(|| panic!("no {role} {label:?}"))
        }
        fn playing(&self) -> bool {
            self.s.transport().unwrap().playing
        }
        fn lane(&self) -> Option<u64> {
            self.model(|d| d.selected_lane())
        }
    }

    #[gpui::test]
    fn arrows_move_and_return_turns_steps_on(cx: &mut TestAppContext) {
        let mut b = beat(cx);
        assert_eq!(b.at(), (0, 0));
        b.keys("right right down");
        assert_eq!(b.at(), (1, 2));
        assert_eq!(b.lane(), Some(b.track), "no track was selected");
        b.keys("up left left");
        assert_eq!(b.at(), (0, 0));
        b.keys("enter");
        assert_eq!(b.first(), (100, 1));
        b.keys("shift-up shift-up shift-down shift-right shift-right shift-left");
        assert_eq!(b.first(), (105, 2));
        b.keys("enter");
        assert_eq!(b.first().0, 0);
    }

    #[gpui::test]
    fn elsewhere_they_are_the_global_keys(cx: &mut TestAppContext) {
        let mut b = beat(cx);
        let (before, view) = (b.json(), b.view());
        b.arrange();
        b.keys("up");
        assert_ne!(b.lane(), Some(b.track), "the track above");
        b.keys("down");
        assert_eq!(b.lane(), Some(b.track));
        b.update_model(|d| d.move_to(BAR).unwrap());
        b.keys("enter");
        assert_eq!(b.s.transport().unwrap().tick, 0, "Return to Start");
        assert_eq!((b.json(), b.view()), (before, view));
    }

    #[gpui::test]
    fn space_still_plays(cx: &mut TestAppContext) {
        let mut b = beat(cx);
        b.keys("space");
        assert!(b.playing());
        b.keys("space");
        assert!(!b.playing());
    }

    #[gpui::test]
    fn a_held_arrow_goes_on_and_a_held_return_does_not(cx: &mut TestAppContext) {
        let mut b = beat(cx);
        b.held("right");
        b.held("right");
        b.held("right");
        b.up("right");
        assert_eq!(b.at(), (0, 3));
        b.keys("left left left");
        // An even number: one that ran each time would leave it off.
        b.held("enter");
        b.held("enter");
        assert_eq!(b.first().0, 100, "once");
        b.up("enter");
        b.held("shift-up");
        b.held("shift-up");
        b.up("shift-up");
        assert_eq!(b.first().0, 110);
        b.keys("enter");
        assert_eq!(b.first().0, 0, "the next press counts");
    }

    /// A menu, a dialog and a text field have the arrows and Return.
    #[gpui::test]
    fn a_menu_a_dialog_and_a_field_keep_their_keys(cx: &mut TestAppContext) {
        let mut b = beat(cx);
        let (before, view) = (b.json(), b.view());
        let at = b.center("row", "Kick");
        b.cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        b.cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
        b.cx.run_until_parked();
        b.center("menuitem", "Remove Row");
        b.keys("right down enter");
        assert_eq!((b.json(), b.view()), (before.clone(), view), "a menu");
        b.keys("escape right");
        assert_eq!(b.at(), (0, 1), "closed, the editor has them again");
        b.keys("left");
        b.run("pattern.rename_row");
        assert_eq!(b.sheet().as_deref(), Some("Rename Row"));
        b.keys("right down shift-up");
        assert_eq!((b.json(), b.view()), (before.clone(), view), "a dialog");
        b.keys("escape");
        // The transport bar's field.
        let field = b.center("textfield", "Position");
        b.cx.simulate_mouse_down(field, MouseButton::Left, Modifiers::none());
        b.cx.simulate_mouse_up(field, MouseButton::Left, Modifiers::none());
        b.cx.run_until_parked();
        assert!(!b.model(|d| d.transport_keys_enabled()));
        b.keys("right down enter");
        assert_eq!((b.json(), b.view()), (before, view), "a field");
    }

    fn torn(b: &mut Beat) -> (TornId, VisualTestContext) {
        b.run("editors.step_editor_window");
        let (id, window) = b.app.read_with(&b.cx, |a, _| {
            let all = a.windows().iter();
            all.filter_map(|w| match w.kind {
                WindowKind::Editor(id) => Some((id, w.document_window()?)),
                _ => None,
            })
            .next()
            .expect("an editor window")
        });
        let cx = VisualTestContext::from_window(window.into(), &b.cx);
        cx.simulate_resize(size(px(1100.), px(760.)));
        cx.run_until_parked();
        (id, cx)
    }

    #[gpui::test]
    fn an_editor_window_has_its_own_keys(cx: &mut TestAppContext) {
        let mut b = beat(cx);
        let (id, mut other) = torn(&mut b);
        let pane = b.view();
        other.simulate_keystrokes("right right");
        other.run_until_parked();
        let step = b.model(|d| frame(d, DetailSlot::Window(id)).unwrap().view.step);
        assert_eq!(step, 2);
        assert_eq!(b.view(), pane, "the pane's stays");
    }

    /// The Return that closes a dialog, still held, turns no step on.
    #[gpui::test]
    fn a_return_held_from_a_dialog_turns_nothing_on(cx: &mut TestAppContext) {
        let mut b = beat(cx);
        let (_, mut other) = torn(&mut b);
        other.dispatch_action(RunCommand::new("pattern.rename_row"));
        other.run_until_parked();
        let before = b.json();
        let enter = |cx: &mut VisualTestContext, is_held| {
            cx.simulate_event(KeyDownEvent {
                keystroke: Keystroke::parse("enter").unwrap(),
                is_held,
                prefer_character_input: false,
            });
            cx.run_until_parked();
        };
        enter(&mut other, false);
        enter(&mut other, true);
        enter(&mut other, true);
        assert_eq!(b.json(), before);
        other.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse("enter").unwrap(),
        });
        enter(&mut other, false);
        assert_eq!(b.first().0, 100, "a press of its own counts");
    }

    /// Step entry's keys come first.
    #[gpui::test]
    fn step_entry_wins_in_the_step_editor(cx: &mut TestAppContext) {
        let mut b = beat(cx);
        b.update_model(|d| d.move_to(0).unwrap());
        b.run("step.entry");
        assert!(b.model(|d| d.step_entry_on()));
        b.keys("0");
        assert_eq!(b.s.transport().unwrap().tick, BAR / 16, "a rest, one step");
        b.keys("right enter");
        assert_eq!(b.at(), (0, 1), "the arrows are still the editor's");
        b.keys("backspace");
        assert_eq!(b.s.transport().unwrap().tick, 0);
    }

    impl Beat {
        fn press(&mut self, at: Point<Pixels>, button: MouseButton) {
            self.cx.simulate_mouse_move(at, None, Modifiers::none());
            self.cx.simulate_mouse_down(at, button, Modifiers::none());
            self.cx.simulate_mouse_up(at, button, Modifiers::none());
            self.cx.run_until_parked();
        }
        fn focused(&mut self) -> gpui::FocusHandle {
            let f = self.window.update(&mut self.cx, |_, w, cx| w.focused(cx));
            f.unwrap().expect("something has the keyboard")
        }
        fn show_pane(&mut self, side: PaneSide, view: PaneView) {
            self.update_model(|d| {
                d.update_layout(|l| {
                    let p = l.views.current_mut().pane_mut(side);
                    p.shown = true;
                    p.view = view;
                });
            });
        }
        fn items(&self) -> usize {
            self.window
                .read_with(&self.cx, |v, _| {
                    let r = v.registry().borrow();
                    r.elements().iter().filter(|e| e.role == "menuitem").count()
                })
                .unwrap()
        }
        /// The menu `open` opens keeps the keys from the pattern, also when
        /// the Step Editor has the keyboard under it, and gives them back
        /// when Escape closes it.
        fn menu_keeps_the_keys(&mut self, name: &str, open: impl FnOnce(&mut Beat)) {
            let kick = self.center("row", "Kick");
            self.press(kick, MouseButton::Left);
            let editor = self.focused();
            let none = self.items();
            open(self);
            self.window
                .update(&mut self.cx, |_, w, cx| w.focus(&editor, cx))
                .unwrap();
            self.cx.run_until_parked();
            let shown = self.items();
            assert!(shown > none, "{name} is open");
            let (json, view) = (self.json(), self.view());
            self.keys("right shift-up enter");
            assert_eq!((self.json(), self.view()), (json, view), "{name}");
            self.keys("escape escape");
            assert_eq!(self.items(), none, "{name} is closed");
            self.keys("right");
            assert_eq!(self.view().step, 1, "{name}: the keys are back");
        }
    }

    #[gpui::test]
    fn the_track_headers_menu_keeps_the_keys(cx: &mut TestAppContext) {
        let mut b = beat(cx);
        let seq = b.model(|d| d.selected_seq()).unwrap();
        let lanes = b.s.lanes(seq).unwrap();
        let track = &lanes.iter().find(|l| l.id == b.track).unwrap().name;
        let label = format!("Instrument track, {track}");
        b.menu_keeps_the_keys("the track header's menu", |b| {
            let at = b
                .window
                .read_with(&b.cx, |v, _| {
                    let r = v.registry().borrow();
                    let mut all = r.elements().iter();
                    let e = all.find(|e| e.label.starts_with(&label));
                    e.expect("the header").bounds.center()
                })
                .unwrap();
            b.press(at, MouseButton::Right);
        });
    }

    #[gpui::test]
    fn the_sequence_lists_menu_keeps_the_keys(cx: &mut TestAppContext) {
        let mut b = beat(cx);
        b.show_pane(PaneSide::Left, PaneView::Sequences);
        let song = b.s.snapshot().unwrap().sequences[0].name.clone();
        b.menu_keeps_the_keys("the sequence list's menu", |b| {
            let at = b.center("row", &song);
            b.press(at, MouseButton::Right);
        });
    }

    #[gpui::test]
    fn the_media_pools_menu_keeps_the_keys(cx: &mut TestAppContext) {
        let mut b = beat(cx);
        b.show_pane(PaneSide::Right, PaneView::MediaPool);
        b.menu_keeps_the_keys("the media pool's menu", |b| {
            let at = b.center("button", "Actions");
            b.press(at, MouseButton::Left);
        });
    }

    #[gpui::test]
    fn the_panes_menu_keeps_the_keys(cx: &mut TestAppContext) {
        let mut b = beat(cx);
        b.menu_keeps_the_keys("the pane's menu", |b| {
            let at = b.center("button", "Bottom Pane");
            b.press(at, MouseButton::Left);
        });
    }

    #[gpui::test]
    fn the_menu_bar_keeps_the_keys(cx: &mut TestAppContext) {
        let mut b = beat(cx);
        b.window
            .update(&mut b.cx, |v, _, cx| v.set_menu_bar_shown(true, cx))
            .unwrap();
        b.cx.run_until_parked();
        b.menu_keeps_the_keys("the menu bar", |b| {
            let at = b.center("menu", "Track");
            b.press(at, MouseButton::Left);
        });
    }

    /// A menu whose pane is hidden is gone, and nothing keeps the keys
    /// from the pattern for it.
    #[gpui::test]
    fn a_menu_goes_with_its_pane(cx: &mut TestAppContext) {
        let mut b = beat(cx);
        b.show_pane(PaneSide::Right, PaneView::MediaPool);
        let none = b.items();
        let at = b.center("button", "Actions");
        b.press(at, MouseButton::Left);
        assert!(b.items() > none, "the media pool's menu is open");
        b.update_model(|d| {
            d.update_layout(|l| l.views.current_mut().pane_mut(PaneSide::Right).shown = false);
        });
        let kick = b.center("row", "Kick");
        b.press(kick, MouseButton::Left);
        b.update_model(|d| d.move_to(BAR).unwrap());
        b.keys("right enter");
        assert_eq!(b.at(), (0, 1), "the arrow is the editor's");
        assert_eq!(
            b.s.transport().unwrap().tick,
            BAR,
            "Return turned the step on and left the playhead"
        );
        // Shown again, the pane has no menu.
        b.show_pane(PaneSide::Right, PaneView::MediaPool);
        assert_eq!(b.items(), none);
    }
}
