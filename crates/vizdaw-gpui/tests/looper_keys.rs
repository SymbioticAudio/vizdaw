//! The looper's commands from the keyboard and from a learned MIDI control
//! (looper plan Task 10): in the document's window and beside the panel,
//! once for a held key, and from the time of the key or the message.

mod mixer_support;

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{Keystroke, Modifiers, MouseButton, TestAppContext, VisualTestContext};
use mixer_support::{Setup, setup};
use vizdaw_app::looper::{LoopId, Press};
use vizdaw_app::testing::{FakeSession, mixer_fake, slot_row};
use vizdaw_ffi::snapshot::PluginFormatTag;
use vizdaw_ffi::surfaces::SurfaceEventRow;
use vizdaw_gpui::media_pool::window::{MediaPoolWindow, open_media_pool};
use vizdaw_gpui::modify_panel::{ModifyPanel, open_modify_panel};
use vizdaw_gpui::press_time::{KeyFacts, set_key_facts};
use vizdaw_gpui::{menus, plugin_windows, shortcuts_window};

const ONE: Press = Press::Loop(LoopId::One);

fn with_looper() -> FakeSession {
    let f = mixer_fake();
    let mut slot = slot_row(10, "Looper");
    slot.plugin.format = PluginFormatTag::Builtin;
    slot.plugin.id = "looper".into();
    f.edit_mixer(|m| m.strips[0].inserts = vec![slot]);
    f
}

/// The app with ⌥⌘J on Loop 1 and X on Stop, and what the platform says of
/// each key.
fn keyed(cx: &mut TestAppContext) -> (Setup, Rc<Cell<KeyFacts>>) {
    let mut s = setup(cx, with_looper());
    let facts = Rc::new(Cell::new(KeyFacts::default()));
    let answer = facts.clone();
    let app = s.app.clone();
    s.cx.update(|_, cx| {
        set_key_facts(move || answer.get(), cx);
        app.update(cx, |a, _| {
            let a = &mut *a;
            for (id, key) in [("looper.loop_1", "⌥⌘J"), ("looper.stop", "X")] {
                a.keys.record(id, key, &mut a.prefs);
            }
        });
        menus::rebind(cx);
    });
    s.cx.run_until_parked();
    (s, facts)
}

const LOOP_1: &str = if cfg!(target_os = "macos") {
    "cmd-alt-j"
} else {
    "ctrl-alt-j"
};

fn down(cx: &mut VisualTestContext, key: &str) {
    cx.simulate_keystrokes(key);
    cx.run_until_parked();
}

fn up(cx: &mut VisualTestContext, key: &'static str) {
    let keystroke = Keystroke::parse(key).unwrap();
    cx.simulate_event(gpui::KeyUpEvent { keystroke });
    cx.run_until_parked();
}

fn presses(s: &Setup) -> Vec<Press> {
    let all = s.fake.looper_presses();
    all.into_iter().map(|(_, press, _)| press).collect()
}

#[gpui::test]
fn a_held_key_presses_once(cx: &mut TestAppContext) {
    let (mut s, facts) = keyed(cx);
    // A platform that does not say what repeats.
    down(&mut s.cx, LOOP_1);
    down(&mut s.cx, LOOP_1);
    assert_eq!(presses(&s), [ONE], "held");
    // Another key goes down and up meanwhile: a fast change of fingers.
    down(&mut s.cx, "x");
    up(&mut s.cx, "x");
    down(&mut s.cx, LOOP_1);
    assert_eq!(presses(&s), [ONE, Press::Stop], "still held");
    up(&mut s.cx, LOOP_1);
    down(&mut s.cx, LOOP_1);
    assert_eq!(presses(&s), [ONE, Press::Stop, ONE]);
    // One that does say: a lost release does not matter.
    facts.set(KeyFacts {
        repeat: Some(false),
        ..KeyFacts::default()
    });
    down(&mut s.cx, LOOP_1);
    facts.set(KeyFacts {
        repeat: Some(true),
        ..KeyFacts::default()
    });
    down(&mut s.cx, LOOP_1);
    assert_eq!(presses(&s), [ONE, Press::Stop, ONE, ONE]);
}

#[gpui::test]
fn a_key_counts_from_when_it_went_down(cx: &mut TestAppContext) {
    let (mut s, facts) = keyed(cx);
    // The app was busy for 200 ms before it saw the key.
    facts.set(KeyFacts {
        age: Duration::from_millis(200),
        repeat: Some(false),
    });
    let before = vizdaw_ffi::clock::now_ns();
    down(&mut s.cx, LOOP_1);
    let after = vizdaw_ffi::clock::now_ns();
    let (slot, press, at) = s.fake.looper_presses()[0];
    assert_eq!((slot, press), (10, ONE));
    let late = 200_000_000;
    // The two clocks are read a moment apart.
    let near = before - late - 1_000_000..=after - late + 1_000_000;
    assert!(near.contains(&at), "{at} is not in {near:?}");
}

#[gpui::test]
fn the_keys_work_beside_the_panel(cx: &mut TestAppContext) {
    let (mut s, _) = keyed(cx);
    let doc = s.doc();
    let handle =
        s.cx.update(|_, cx| plugin_windows::show_plugin_window(doc, 10, cx).expect("a window"));
    s.cx.run_until_parked();
    let mut panel = VisualTestContext::from_window(handle, &s.cx.cx);
    panel.update(|window, _| window.activate_window());
    panel.run_until_parked();
    down(&mut panel, LOOP_1);
    down(&mut panel, "x");
    assert_eq!(presses(&s), [ONE, Press::Stop]);
    up(&mut panel, LOOP_1);
    down(&mut panel, LOOP_1);
    assert_eq!(presses(&s), [ONE, Press::Stop, ONE]);
}

/// Windows that pass the document's keys on also say when one is up: else, on
/// a platform that does not say what repeats, the next press is lost.
#[gpui::test]
fn a_key_goes_up_in_the_media_pool_and_the_modify_window(cx: &mut TestAppContext) {
    let (mut s, _) = keyed(cx);
    let doc = s.doc();
    s.cx.update(|_, cx| {
        open_media_pool(doc, cx);
        open_modify_panel(doc, cx);
    });
    s.cx.run_until_parked();
    let all = s.cx.update(|_, cx| cx.windows());
    let pool = all
        .iter()
        .find(|w| w.downcast::<MediaPoolWindow>().is_some());
    let modify = all.iter().find(|w| w.downcast::<ModifyPanel>().is_some());
    for (name, handle) in [("the pool", pool), ("modify", modify)] {
        let handle = *handle.unwrap_or_else(|| panic!("{name}"));
        let before = presses(&s).len();
        let mut w = VisualTestContext::from_window(handle, &s.cx.cx);
        w.update(|window, _| window.activate_window());
        w.run_until_parked();
        down(&mut w, LOOP_1);
        down(&mut w, LOOP_1);
        assert_eq!(presses(&s).len(), before + 1, "{name}: held");
        up(&mut w, LOOP_1);
        down(&mut w, LOOP_1);
        assert_eq!(presses(&s).len(), before + 2, "{name}: pressed again");
        // Let go of in another window.
        s.cx.update(|window, _| window.activate_window());
        s.cx.run_until_parked();
        w.update(|window, _| window.activate_window());
        w.run_until_parked();
        down(&mut w, LOOP_1);
        assert_eq!(presses(&s).len(), before + 3, "{name}: after another");
        up(&mut w, LOOP_1);
        s.cx.update(|window, _| window.activate_window());
        s.cx.run_until_parked();
    }
}

/// A looper's button in the transport bar presses once, when the mouse goes
/// down, and counts from then.
#[gpui::test]
fn a_transport_button_presses_when_the_mouse_goes_down(cx: &mut TestAppContext) {
    let (mut s, facts) = keyed(cx);
    let items = "cluster,command:looper.loop_1";
    let bar = vizdaw_app::transport_bar::TransportLayout::parse(items).unwrap();
    s.app.update(&mut s.cx, |a, cx| {
        a.prefs.set_transport_bar(&bar).unwrap();
        cx.notify();
    });
    s.cx.run_until_parked();
    let late = 200_000_000;
    facts.set(KeyFacts {
        age: Duration::from_nanos(late),
        repeat: None,
    });
    let at = s.element("button", "Loop 1").bounds.center();
    let before = vizdaw_ffi::clock::now_ns();
    s.cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    let after = vizdaw_ffi::clock::now_ns();
    assert_eq!(presses(&s), [ONE]);
    let time = s.fake.looper_presses()[0].2;
    // The two clocks are read a moment apart.
    let near = before - late - 1_000_000..=after - late + 1_000_000;
    assert!(near.contains(&time), "{time} is not in {near:?}");
    s.cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    s.cx.run_until_parked();
    assert_eq!(presses(&s), [ONE], "once");
}

#[gpui::test]
fn a_learned_press_counts_from_its_message(cx: &mut TestAppContext) {
    let (s, _) = keyed(cx);
    let came = vizdaw_ffi::clock::now_ns() - 300_000_000;
    let command = |id: &str, programmatic, host_time_ns| SurfaceEventRow::Command {
        id: id.into(),
        programmatic,
        host_time_ns,
    };
    s.fake.push_surface_events(vec![
        command("looper.loop_1", false, Some(came)),
        command("looper.stop", false, Some(came + 5)),
        command("looper.loop_2", true, None),
    ]);
    for _ in 0..3 {
        std::thread::sleep(Duration::from_millis(60));
        s.cx.executor().advance_clock(Duration::from_millis(300));
        s.cx.run_until_parked();
    }
    let two = Press::Loop(LoopId::Two);
    let want = [(10, ONE, came), (10, Press::Stop, came + 5), (10, two, 0)];
    assert_eq!(s.fake.looper_presses(), want, "all, in order");
}

/// The looper's commands are in the lists of a song without one.
#[gpui::test]
fn the_lists_show_the_commands_without_a_looper(cx: &mut TestAppContext) {
    let mut s = setup(cx, mixer_fake());
    s.cx.update(|_, cx| shortcuts_window::open_shortcuts(cx));
    s.cx.run_until_parked();
    let shown = s.cx.update(|_, cx| {
        let window = shortcuts_window::open_window(cx).expect("the window");
        let view = window.read(cx).expect("the view");
        let drawn = view.registry().borrow();
        let mut heads = drawn.elements().iter().filter(|e| e.role == "heading");
        heads.any(|e| e.label == "Looper")
    });
    assert!(shown);
}
