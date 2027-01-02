//! The plug-in windows' registry and lifecycle through GPUI's test
//! platform with the scripted session. The test platform has no native
//! window, so no container is made: the editor opens with no parent view
//! (parent 0), which the scripted session takes. On macOS the host is the
//! `test-support` stand-in, a `NativeView` with no container, so the
//! editor's GPUI focus is tested; AppKit's first responder is not.

mod mixer_support;

use std::time::Duration;

use core_control::protocol::{RawRequest, RequestId};
use gpui::{AnyWindowHandle, Modifiers, TestAppContext, VisualTestContext, point, px, size};
use mixer_support::{Setup, setup};
use serde_json::{Value, json};
use vizdaw_app::DocSession;
use vizdaw_app::plugin_window::{HEADER_HEIGHT, MIN_CONTENT};
use vizdaw_app::testing::{FakeSession, dest_row, mixer_fake, slot_row};
use vizdaw_ffi::mixer::DestRow;
use vizdaw_ffi::snapshot::{PluginFormatTag, SlotStatus};
use vizdaw_ffi::{BuiltinSound, EditorResize, EditorSize, PluginPresetsRow, VizError};
use vizdaw_gpui::plugin_windows::{self, ContainerCall, PluginWindowView, Subject, capped};
use vizdaw_gpui::registry::Element;
use vizdaw_gpui::{AppState, WindowKind, control};

/// Swift `mixerFake`: Synth (1) has insert Gain (10), whose editor is
/// 300 × 200 and fixed; destination 7 is a Built-in Synth.
fn fake() -> FakeSession {
    let f = mixer_fake();
    f.edit_mixer(|m| m.strips[0].inserts = vec![slot_row(10, "Gain")]);
    f.set_editor(10, Some(fixed(300, 200)));
    f.edit_destinations(|d| {
        d.push(DestRow {
            channel: Some(0),
            builtin_sound: Some(BuiltinSound::Piano),
            ..dest_row(7, "Built-in Synth")
        })
    });
    f
}

fn fixed(width: u32, height: u32) -> EditorSize {
    EditorSize {
        width,
        height,
        resizable: false,
    }
}

fn busy() -> VizError {
    VizError::Busy {
        message: "busy".into(),
    }
}

fn show(s: &mut Setup, slot: u64) -> Option<AnyWindowHandle> {
    let doc = s.doc();
    let h =
        s.cx.update(|_, cx| plugin_windows::show_plugin_window(doc, slot, cx));
    s.cx.run_until_parked();
    h
}

/// Lets the document's idle and the windows' tick run.
fn tick(s: &mut Setup) {
    for _ in 0..4 {
        s.cx.executor().advance_clock(Duration::from_millis(300));
        s.cx.run_until_parked();
    }
}

/// [`tick`] once the document idle is due again: it runs at most every
/// 50 ms of real time, which the test clock does not move.
fn idle_tick(s: &mut Setup) {
    std::thread::sleep(Duration::from_millis(60));
    tick(s);
}

fn kinds(s: &mut Setup, kind: WindowKind) -> usize {
    s.app.read_with(&s.cx, |a, _| {
        a.windows().iter().filter(|w| w.kind == kind).count()
    })
}

fn opened_slots(f: &FakeSession) -> Vec<(u64, u64)> {
    f.opened_editors()
        .into_iter()
        .map(|(slot, parent, _)| (slot, parent))
        .collect()
}

/// The window's content size in points.
fn content(s: &mut Setup, h: AnyWindowHandle) -> (f32, f32) {
    let b =
        s.cx.update(|_, cx| h.update(cx, |_, w, _| w.bounds().size))
            .unwrap();
    (f32::from(b.width), f32::from(b.height))
}

fn call(s: &mut Setup, cmd: &str, params: Value) -> Value {
    let raw = RawRequest {
        id: RequestId::Num(1),
        cmd: cmd.into(),
        params: params.as_object().cloned().unwrap(),
    };
    let command = core_control::validate(&raw).expect("a valid request");
    let handled = s.cx.cx.update(|cx| control::handle(&command, cx));
    let control::Handled::Reply(Ok(v)) = handled else {
        panic!("{cmd} failed");
    };
    v
}

fn state_windows(s: &mut Setup) -> Vec<Value> {
    call(s, "state.get", json!({"target": "windows"}))["windows"]
        .as_array()
        .unwrap()
        .clone()
}

#[gpui::test]
fn the_window_is_registered_before_its_editor_opens(cx: &mut TestAppContext) {
    let mut s = setup(cx, fake());
    let doc = s.doc();
    let fake = s.fake.clone();
    s.cx.update(|_, cx| {
        let h = plugin_windows::show_plugin_window(doc, 10, cx);
        assert!(h.is_some());
        let a = AppState::global(cx);
        let a = a.read(cx);
        assert!(a.plugin_windows().is_open(doc, Subject::Plugin(10)));
        assert!(a.windows().iter().any(|w| w.kind == WindowKind::Plugin));
        assert!(fake.opened_editors().is_empty(), "the open is deferred");
        assert_eq!(fake.windows_open(), vec![10], "saved as open at once");
    });
    s.cx.run_until_parked();
    assert_eq!(opened_slots(&s.fake), vec![(10, 0)]);
}

#[gpui::test]
fn a_second_open_brings_the_window_to_the_front(cx: &mut TestAppContext) {
    let mut s = setup(cx, fake());
    let first = show(&mut s, 10).unwrap();
    let again = show(&mut s, 10).unwrap();
    assert_eq!(first, again);
    assert_eq!(kinds(&mut s, WindowKind::Plugin), 1);
    tick(&mut s);
    assert_eq!(opened_slots(&s.fake), vec![(10, 0)], "opened once");
}

#[gpui::test]
fn a_slot_that_is_gone_opens_no_window(cx: &mut TestAppContext) {
    let mut s = setup(cx, fake());
    assert!(show(&mut s, 99).is_none());
    assert_eq!(kinds(&mut s, WindowKind::Plugin), 0);
}

#[gpui::test]
fn a_busy_close_is_retried_and_the_slot_reopens_only_after(cx: &mut TestAppContext) {
    let mut s = setup(cx, fake());
    let doc = s.doc();
    show(&mut s, 10).unwrap();
    s.fake.fail_next("close_editor", busy());
    s.cx.update(|_, cx| plugin_windows::close_window(doc, Subject::Plugin(10), cx));
    s.cx.run_until_parked();
    // The window went; the close is pending, and the slot is refused.
    assert_eq!(kinds(&mut s, WindowKind::Plugin), 0);
    let pending = |s: &mut Setup| {
        s.app
            .read_with(&s.cx, |a, _| a.plugin_windows().is_close_pending(doc, 10))
    };
    assert!(pending(&mut s));
    assert!(show(&mut s, 10).is_none());
    assert!(s.fake.closed_editors().is_empty());
    // The tick retries it.
    tick(&mut s);
    assert!(!pending(&mut s));
    assert_eq!(s.fake.closed_editors(), vec![10]);
    assert!(show(&mut s, 10).is_some());
}

#[gpui::test]
fn the_close_button_closes_the_editor_then_the_window(cx: &mut TestAppContext) {
    let mut s = setup(cx, fake());
    let h = show(&mut s, 10).unwrap();
    let mut pcx = VisualTestContext::from_window(h, &s.cx.cx);
    // Not inside the window's own update: the close runs deferred.
    assert!(!pcx.simulate_close());
    pcx.run_until_parked();
    assert_eq!(s.fake.closed_editors(), vec![10]);
    assert!(
        s.fake.windows_open().is_empty(),
        "not reopened with the project"
    );
    assert_eq!(kinds(&mut s, WindowKind::Plugin), 0);
    assert!(
        s.cx.update(|_, cx| h.update(cx, |_, _, _| ())).is_err(),
        "the GPUI window is gone"
    );
}

#[gpui::test]
fn the_window_closes_when_its_slot_goes(cx: &mut TestAppContext) {
    let mut s = setup(cx, fake());
    let h = show(&mut s, 10).unwrap();
    s.fake.edit_mixer(|m| m.strips[0].inserts = vec![]);
    s.fake.set_idle_slots_changed();
    tick(&mut s);
    assert_eq!(kinds(&mut s, WindowKind::Plugin), 0);
    assert_eq!(s.fake.closed_editors(), vec![10]);
    assert!(s.cx.update(|_, cx| h.update(cx, |_, _, _| ())).is_err());
}

#[gpui::test]
fn closing_the_document_closes_its_editors_before_the_session_goes(cx: &mut TestAppContext) {
    let mut s = setup(cx, fake());
    let doc = s.doc();
    let h = show(&mut s, 10).unwrap();
    s.cx.update(|_, cx| {
        AppState::global(cx).update(cx, |a, cx| {
            a.close_document(doc);
            cx.notify();
        })
    });
    s.cx.run_until_parked();
    // The editor was closed through the document's own session.
    assert_eq!(s.fake.closed_editors(), vec![10]);
    assert_eq!(s.app.read_with(&s.cx, |a, _| a.plugin_windows().len()), 0);
    assert!(s.cx.update(|_, cx| h.update(cx, |_, _, _| ())).is_err());
}

#[gpui::test]
fn quitting_closes_every_editor_first(cx: &mut TestAppContext) {
    let mut s = setup(cx, fake());
    s.fake.set_editor(11, Some(fixed(100, 100)));
    s.fake
        .edit_mixer(|m| m.strips[0].inserts.push(slot_row(11, "Delay")));
    show(&mut s, 10).unwrap();
    show(&mut s, 11).unwrap();
    s.cx.update(|_, cx| {
        AppState::global(cx).update(cx, |a, _| a.close_all());
    });
    s.cx.run_until_parked();
    let mut closed = s.fake.closed_editors();
    closed.sort();
    assert_eq!(closed, vec![10, 11]);
    assert_eq!(s.app.read_with(&s.cx, |a, _| a.windows().len()), 0);
}

#[gpui::test]
fn saved_windows_reopen_with_the_project(cx: &mut TestAppContext) {
    let f = fake();
    f.set_window_open(10, true).unwrap();
    let mut s = setup(cx, f);
    assert_eq!(kinds(&mut s, WindowKind::Plugin), 1);
    assert_eq!(opened_slots(&s.fake), vec![(10, 0)]);
}

#[gpui::test]
fn the_windows_list_names_plugin_and_builtin_synth_windows(cx: &mut TestAppContext) {
    let mut s = setup(cx, fake());
    let doc = s.doc();
    show(&mut s, 10).unwrap();
    let synth =
        s.cx.update(|_, cx| plugin_windows::show_builtin_synth_window(doc, 7, cx));
    s.cx.run_until_parked();
    assert!(synth.is_some());
    // Not a Built-in Synth: refused.
    assert!(
        s.cx.update(|_, cx| plugin_windows::show_builtin_synth_window(doc, 99, cx))
            .is_none()
    );
    let rows = state_windows(&mut s);
    let row = |kind: &str| {
        rows.iter()
            .find(|r| r["kind"] == kind)
            .unwrap_or_else(|| panic!("no {kind} window in {rows:?}"))
            .clone()
    };
    assert_eq!(row("plugin")["title"], "Synth \u{2014} Gain");
    assert_eq!(row("other")["title"], "Built-in Synth");
    assert_eq!(row("other")["frame"]["width"], 300.0);
    assert_eq!(row("plugin")["doc"], row("document")["doc"]);
    // The channel's window calls reach it by its number.
    let number = row("plugin")["number"].clone();
    let tree = call(&mut s, "ui.tree", json!({"window": number}));
    assert_eq!(tree["window"], number);
}

#[gpui::test]
fn the_window_is_the_editor_under_the_header(cx: &mut TestAppContext) {
    let mut s = setup(cx, fake());
    let h = show(&mut s, 10).unwrap();
    // 200 and the header are under the least height.
    assert_eq!(content(&mut s, h), (300.0, 240.0));
    // The editor asks for a new size: the window follows.
    s.fake.set_idle_editor_resize(vec![EditorResize {
        slot: 10,
        width: 500,
        height: 400,
    }]);
    tick(&mut s);
    assert_eq!(content(&mut s, h), (500.0, 400.0 + HEADER_HEIGHT as f32));
}

/// Final review I1: the editor's container (an X child over the window on
/// Linux, which hides what GPUI draws under it and takes the mouse) shows
/// only while an editor is open, at the editor's size: never for the
/// parameter list, nor while the open waits or after the plug-in went.
#[gpui::test]
fn the_container_shows_only_while_an_editor_is_open(cx: &mut TestAppContext) {
    let f = fake();
    f.edit_mixer(|m| m.strips[0].inserts.push(slot_row(11, "Delay")));
    let mut s = setup(cx, f);
    let doc = s.doc();
    let shown = |s: &mut Setup, slot: u64| {
        s.app
            .read_with(&s.cx, |a, _| a.plugin_windows().container_shown(doc, slot))
    };
    // No editor: the parameter list, with no container over it.
    show(&mut s, 11).unwrap();
    tick(&mut s);
    assert_eq!(shown(&mut s, 11), None);
    // An open that meets `Busy` shows nothing until the retry opens it.
    s.fake.fail_next("open_editor", busy());
    show(&mut s, 10).unwrap();
    assert_eq!(shown(&mut s, 10), None);
    tick(&mut s);
    assert_eq!(shown(&mut s, 10), Some((300.0, 200.0)));
    // It follows the editor's own resize. (The document idle is held to
    // every 50 ms of real time, which the test clock does not move.)
    s.fake.set_idle_editor_resize(vec![EditorResize {
        slot: 10,
        width: 500,
        height: 400,
    }]);
    idle_tick(&mut s);
    assert_eq!(shown(&mut s, 10), Some((500.0, 400.0)));
    // The plug-in was turned off: hidden.
    s.fake.edit_mixer(|m| {
        m.strips[0].inserts[0].status = SlotStatus::Placeholder {
            reason: "Off".into(),
        }
    });
    s.fake.set_idle_slots_changed();
    idle_tick(&mut s);
    assert_eq!(shown(&mut s, 10), None);
    // Back on: the editor opens again and the container shows.
    s.fake
        .edit_mixer(|m| m.strips[0].inserts[0].status = SlotStatus::Live);
    s.fake.set_idle_slots_changed();
    idle_tick(&mut s);
    assert_eq!(shown(&mut s, 10), Some((300.0, 200.0)));
}

#[gpui::test]
fn a_huge_editor_is_capped_to_the_screen(cx: &mut TestAppContext) {
    let mut s = setup(cx, fake());
    s.fake.set_editor(10, Some(fixed(9000, 9000)));
    let h = show(&mut s, 10).unwrap();
    let visible =
        s.cx.update(|_, cx| {
            h.update(cx, |_, w, cx| {
                w.display(cx).map(|d| {
                    let v = d.visible_bounds().size;
                    (
                        f64::from(f32::from(v.width)),
                        f64::from(f32::from(v.height)),
                    )
                })
            })
        })
        .unwrap();
    let want = capped((9000.0, 9000.0 + HEADER_HEIGHT), visible);
    assert!(want.0 < 9000.0 && want.1 < 9000.0);
    assert_eq!(content(&mut s, h), (want.0 as f32, want.1 as f32));
    // The plug-in was told nothing: its editor keeps its size.
    assert!(s.fake.resized_editors().is_empty());
}

#[gpui::test]
fn a_user_resize_asks_the_editor_and_snaps_to_its_answer(cx: &mut TestAppContext) {
    let mut s = setup(cx, fake());
    s.fake.set_editor(
        10,
        Some(EditorSize {
            width: 300,
            height: 200,
            resizable: true,
        }),
    );
    s.fake.set_resize_answer(Some((320, 240)));
    let h = show(&mut s, 10).unwrap();
    let pcx = VisualTestContext::from_window(h, &s.cx.cx);
    pcx.simulate_resize(size(gpui::px(400.), gpui::px(337.)));
    s.cx.run_until_parked();
    assert_eq!(s.fake.resized_editors(), vec![(10, 400, 300)], "asked once");
    assert_eq!(content(&mut s, h), (320.0, 240.0 + HEADER_HEIGHT as f32));
}

/// Whether slot `slot`'s editor has GPUI's focus in window `h`; `None`
/// with no editor host.
#[cfg(target_os = "macos")]
fn editor_focused(s: &mut Setup, h: AnyWindowHandle, slot: u64) -> Option<bool> {
    let doc = s.doc();
    s.cx.update(|_, cx| {
        h.update(cx, |_, window, cx| {
            AppState::global(cx)
                .read(cx)
                .plugin_windows()
                .editor_focused(doc, slot, window, cx)
        })
    })
    .unwrap()
}

/// Whether window `h`'s root has GPUI's focus (where ⌘W is handled).
#[cfg(target_os = "macos")]
fn root_focused(s: &mut Setup, h: AnyWindowHandle) -> bool {
    let view = h.downcast::<PluginWindowView>().unwrap();
    s.cx.update(|_, cx| view.update(cx, |v, window, _| v.root_focus().is_focused(window)))
        .unwrap()
}

/// B-018: the plug-in's editor takes the keyboard once it opens, so a
/// plug-in that closes its menus when it loses the keyboard keeps them.
#[cfg(target_os = "macos")]
#[gpui::test]
fn the_editor_has_the_keyboard_once_it_opens(cx: &mut TestAppContext) {
    let mut s = setup(cx, fake());
    // An open that meets Busy gives the keyboard when the retry opens it.
    s.fake.fail_next("open_editor", busy());
    let h = show(&mut s, 10).unwrap();
    assert_eq!(editor_focused(&mut s, h, 10), Some(false));
    tick(&mut s);
    assert_eq!(editor_focused(&mut s, h, 10), Some(true));
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn secondary_w_closes_the_window_while_the_editor_has_the_keyboard(cx: &mut TestAppContext) {
    let mut s = setup(cx, fake());
    let h = show(&mut s, 10).unwrap();
    tick(&mut s);
    assert_eq!(editor_focused(&mut s, h, 10), Some(true));
    let mut pcx = VisualTestContext::from_window(h, &s.cx.cx);
    pcx.simulate_keystrokes("secondary-w");
    pcx.run_until_parked();
    assert_eq!(s.fake.closed_editors(), vec![10]);
    assert_eq!(kinds(&mut s, WindowKind::Plugin), 0);
}

/// As `the_container_shows_only_while_an_editor_is_open`: the editor
/// goes with its plug-in, and the window's root takes the keyboard back
/// (⌘W keeps working); the editor takes it again when it reopens.
#[cfg(target_os = "macos")]
#[gpui::test]
fn the_keyboard_goes_back_to_the_window_when_the_editor_closes(cx: &mut TestAppContext) {
    let mut s = setup(cx, fake());
    let h = show(&mut s, 10).unwrap();
    tick(&mut s);
    assert_eq!(editor_focused(&mut s, h, 10), Some(true));
    assert!(!root_focused(&mut s, h));
    // The plug-in was turned off: the editor goes, the root has the keys.
    s.fake.edit_mixer(|m| {
        m.strips[0].inserts[0].status = SlotStatus::Placeholder {
            reason: "Off".into(),
        }
    });
    s.fake.set_idle_slots_changed();
    idle_tick(&mut s);
    let doc = s.doc();
    assert_eq!(
        s.app
            .read_with(&s.cx, |a, _| a.plugin_windows().container_shown(doc, 10)),
        None
    );
    assert_eq!(editor_focused(&mut s, h, 10), Some(false));
    assert!(root_focused(&mut s, h));
    // Back on: the editor opens again and takes the keyboard.
    s.fake
        .edit_mixer(|m| m.strips[0].inserts[0].status = SlotStatus::Live);
    s.fake.set_idle_slots_changed();
    idle_tick(&mut s);
    assert_eq!(editor_focused(&mut s, h, 10), Some(true));
    assert!(!root_focused(&mut s, h));
}

/// B-019: a window closed with its close button and shown again from the
/// slot is a new window with a new editor, shown at the editor's size,
/// with the keyboard. VizDAW keeps nothing of the old one.
#[cfg(target_os = "macos")]
#[gpui::test]
fn a_reopened_window_opens_a_new_editor_with_the_keyboard(cx: &mut TestAppContext) {
    let mut s = setup(cx, fake());
    let doc = s.doc();
    let h1 = show(&mut s, 10).unwrap();
    tick(&mut s);
    let mut pcx = VisualTestContext::from_window(h1, &s.cx.cx);
    assert!(!pcx.simulate_close());
    pcx.run_until_parked();
    let h2 = show(&mut s, 10).unwrap();
    tick(&mut s);
    assert_ne!(h1.window_id(), h2.window_id());
    assert_eq!(s.fake.closed_editors(), vec![10]);
    assert_eq!(opened_slots(&s.fake).len(), 2);
    assert_eq!(
        s.app
            .read_with(&s.cx, |a, _| a.plugin_windows().container_shown(doc, 10)),
        Some((300.0, 200.0))
    );
    assert_eq!(editor_focused(&mut s, h2, 10), Some(true));
}

#[test]
fn the_cap_leaves_a_margin_and_never_goes_under_the_least_size() {
    assert_eq!(
        capped((300.0, 237.0), Some((1440.0, 900.0))),
        (300.0, 237.0)
    );
    assert_eq!(
        capped((3000.0, 2000.0), Some((1440.0, 900.0))),
        (
            1440.0 - plugin_windows::SCREEN_MARGIN,
            900.0 - plugin_windows::SCREEN_MARGIN
        )
    );
    assert_eq!(capped((300.0, 237.0), None), (300.0, 237.0));
    assert_eq!(capped((900.0, 700.0), Some((50.0, 50.0))), (300.0, 240.0));
}

/// [`fake`] with a 500 × 400 editor on insert 10 and presets for the
/// header's menu: a plain menu of ours over a plug-in's own editor.
fn menu_fake() -> FakeSession {
    let f = fake();
    f.edit_mixer(|m| m.strips[0].inserts[0].plugin.format = PluginFormatTag::Builtin);
    f.set_editor(10, Some(fixed(500, 400)));
    f.set_presets(10, &["Unity", "Minus Six"], Some(0));
    f
}

fn elements(s: &mut Setup, h: AnyWindowHandle) -> Vec<Element> {
    let view = h.downcast::<PluginWindowView>().unwrap();
    s.cx.run_until_parked();
    view.read_with(&s.cx, |v, _| v.registry().borrow().elements().to_vec())
        .unwrap()
}

fn element(s: &mut Setup, h: AnyWindowHandle, label: &str) -> Option<Element> {
    elements(s, h).into_iter().find(|e| e.label == label)
}

fn click(s: &mut Setup, h: AnyWindowHandle, label: &str) {
    let at = element(s, h, label)
        .unwrap_or_else(|| panic!("no {label}"))
        .bounds
        .center();
    let mut pcx = VisualTestContext::from_window(h, &s.cx.cx);
    pcx.simulate_click(at, Modifiers::none());
    pcx.run_until_parked();
}

/// What insert 10's container was told so far.
fn container(s: &mut Setup) -> Vec<ContainerCall> {
    let doc = s.doc();
    s.app
        .read_with(&s.cx, |a, _| a.plugin_windows().container_calls(doc, 10))
}

fn container_shown(s: &mut Setup) -> Option<(f64, f64)> {
    let doc = s.doc();
    s.app
        .read_with(&s.cx, |a, _| a.plugin_windows().container_shown(doc, 10))
}

/// Opens insert 10's window and its Preset menu.
fn open_menu(s: &mut Setup) -> AnyWindowHandle {
    let h = show(s, 10).unwrap();
    tick(s);
    assert_eq!(container_shown(s), Some((500.0, 400.0)));
    click(s, h, "Preset");
    assert!(element(s, h, "Minus Six").is_some(), "the menu is open");
    h
}

/// On Linux and Windows the container is a child window above all that
/// GPUI draws, so it hides while a header menu is open, and shows again
/// however the menu closes. On macOS our menu is drawn over it.
#[gpui::test]
fn the_container_hides_while_a_header_menu_is_open(cx: &mut TestAppContext) {
    let mut s = setup(cx, menu_fake());
    let h = show(&mut s, 10).unwrap();
    tick(&mut s);
    type Close = fn(&mut Setup, AnyWindowHandle);
    let closes: [(&str, Close); 4] = [
        ("a pick", |s, h| click(s, h, "Minus Six")),
        ("a click outside", |s, h| {
            let mut pcx = VisualTestContext::from_window(h, &s.cx.cx);
            pcx.simulate_click(point(px(450.), px(400.)), Modifiers::none());
        }),
        ("Escape", |s, h| {
            VisualTestContext::from_window(h, &s.cx.cx).simulate_keystrokes("escape");
        }),
        ("losing the keyboard", |s, h| {
            VisualTestContext::from_window(h, &s.cx.cx).deactivate_window();
        }),
    ];
    for (how, close) in closes {
        s.cx.update(|_, cx| h.update(cx, |_, w, _| w.activate_window()))
            .unwrap();
        tick(&mut s);
        let before = container(&mut s).len();
        click(&mut s, h, "Preset");
        assert!(element(&mut s, h, "Minus Six").is_some(), "{how}: open");
        let covers = cfg!(any(target_os = "linux", windows));
        let hidden: &[ContainerCall] = if covers { &[ContainerCall::Hide] } else { &[] };
        assert_eq!(&container(&mut s)[before..], hidden, "{how}: at once");
        // It stays hidden while the window ticks.
        tick(&mut s);
        assert_eq!(&container(&mut s)[before..], hidden, "{how}: still");
        assert_eq!(container_shown(&mut s).is_none(), covers, "{how}");
        close(&mut s, h);
        tick(&mut s);
        assert!(element(&mut s, h, "Minus Six").is_none(), "{how}: closed");
        let mut all = hidden.to_vec();
        if covers {
            all.push(ContainerCall::Show(500.0, 400.0));
        }
        assert_eq!(&container(&mut s)[before..], all, "{how}: back");
        assert_eq!(container_shown(&mut s), Some((500.0, 400.0)), "{how}");
    }
}

/// The plug-in asks for a new size while the menu is open: the window
/// follows, and the container shows only once the menu has closed.
#[cfg(any(target_os = "linux", windows))]
#[gpui::test]
fn a_resize_while_the_menu_is_open_does_not_show_it(cx: &mut TestAppContext) {
    let mut s = setup(cx, menu_fake());
    let h = open_menu(&mut s);
    let before = container(&mut s).len();
    s.fake.set_idle_editor_resize(vec![EditorResize {
        slot: 10,
        width: 600,
        height: 450,
    }]);
    idle_tick(&mut s);
    assert_eq!(content(&mut s, h), (600.0, 450.0 + HEADER_HEIGHT as f32));
    assert_eq!(container_shown(&mut s), None);
    let shows = |s: &mut Setup| -> Vec<ContainerCall> {
        container(s)[before..]
            .iter()
            .copied()
            .filter(|c| *c != ContainerCall::Hide)
            .collect()
    };
    assert_eq!(shows(&mut s), []);
    click(&mut s, h, "Minus Six");
    tick(&mut s);
    assert_eq!(shows(&mut s), [ContainerCall::Show(600.0, 450.0)]);
}

#[gpui::test]
fn the_editor_stays_open(cx: &mut TestAppContext) {
    let mut s = setup(cx, menu_fake());
    let doc = s.doc();
    let h = open_menu(&mut s);
    tick(&mut s);
    let size = |s: &mut Setup| {
        s.app.read_with(&s.cx, |a, _| {
            a.plugin_windows()
                .plugin_model(doc, 10)
                .and_then(|m| m.editor_size())
        })
    };
    assert_eq!(size(&mut s), Some(fixed(500, 400)));
    click(&mut s, h, "Minus Six");
    tick(&mut s);
    assert_eq!(size(&mut s), Some(fixed(500, 400)));
    assert!(s.fake.closed_editors().is_empty());
    assert!(s.fake.resized_editors().is_empty());
    assert_eq!(opened_slots(&s.fake), vec![(10, 0)], "opened once");
    assert_eq!(content(&mut s, h), (500.0, 400.0 + HEADER_HEIGHT as f32));
}

#[gpui::test]
fn closing_the_window_with_the_menu_open_detaches_the_editor(cx: &mut TestAppContext) {
    let mut s = setup(cx, menu_fake());
    let h = open_menu(&mut s);
    let mut pcx = VisualTestContext::from_window(h, &s.cx.cx);
    assert!(!pcx.simulate_close());
    pcx.run_until_parked();
    tick(&mut s);
    assert_eq!(s.fake.closed_editors(), vec![10]);
    assert_eq!(kinds(&mut s, WindowKind::Plugin), 0);
    // The next window starts with no menu, its container shown.
    show(&mut s, 10).unwrap();
    tick(&mut s);
    assert_eq!(container_shown(&mut s), Some((500.0, 400.0)));
}

/// The window goes to a display of another scale while the menu is open:
/// the editor closes and opens again, and stays hidden until the menu has
/// closed.
#[cfg(any(target_os = "linux", windows))]
#[gpui::test]
fn an_editor_that_opens_under_the_menu_stays_hidden(cx: &mut TestAppContext) {
    let mut s = setup(cx, menu_fake());
    let h = open_menu(&mut s);
    let before = opened_slots(&s.fake).len();
    s.cx.cx.simulate_window_scale_factor_change(h, 1.5);
    tick(&mut s);
    assert_eq!(opened_slots(&s.fake).len(), before + 1, "opened again");
    for _ in 0..3 {
        tick(&mut s);
        assert_eq!(container_shown(&mut s), None);
    }
    assert!(element(&mut s, h, "Minus Six").is_some(), "still open");
    click(&mut s, h, "Minus Six");
    tick(&mut s);
    assert_eq!(container_shown(&mut s), Some((500.0, 400.0)));
}

/// The menu takes the keyboard from the plug-in's own window only while it
/// is open.
#[cfg(target_os = "macos")]
#[gpui::test]
fn the_editor_has_the_keyboard_again_after_the_menu(cx: &mut TestAppContext) {
    let mut s = setup(cx, menu_fake());
    let h = show(&mut s, 10).unwrap();
    s.cx.update(|_, cx| h.update(cx, |_, w, _| w.activate_window()))
        .unwrap();
    tick(&mut s);
    assert_eq!(editor_focused(&mut s, h, 10), Some(true));
    type Close = fn(&mut Setup, AnyWindowHandle);
    let closes: [(&str, Close); 3] = [
        ("a pick", |s, h| click(s, h, "Minus Six")),
        ("a click outside", |s, h| {
            let mut pcx = VisualTestContext::from_window(h, &s.cx.cx);
            pcx.simulate_click(point(px(450.), px(400.)), Modifiers::none());
        }),
        ("Escape", |s, h| {
            VisualTestContext::from_window(h, &s.cx.cx).simulate_keystrokes("escape");
        }),
    ];
    for (how, close) in closes {
        click(&mut s, h, "Preset");
        assert!(root_focused(&mut s, h), "{how}: Escape is ours");
        close(&mut s, h);
        tick(&mut s);
        assert!(element(&mut s, h, "Minus Six").is_none(), "{how}: closed");
        assert_eq!(editor_focused(&mut s, h, 10), Some(true), "{how}");
    }
    // It was not the plug-in's: it does not get it.
    let view = h.downcast::<PluginWindowView>().unwrap();
    s.cx.update(|_, cx| {
        view.update(cx, |v, window, cx| {
            let root = v.root_focus().clone();
            window.focus(&root, cx);
        })
    })
    .unwrap();
    click(&mut s, h, "Preset");
    click(&mut s, h, "Minus Six");
    tick(&mut s);
    assert!(root_focused(&mut s, h));
}

/// A waiting learn's Esc: an open menu takes it first, the next one
/// cancels the learn (as in the document's window).
#[gpui::test]
fn escape_closes_the_menu_before_it_cancels_a_learn(cx: &mut TestAppContext) {
    let mut s = setup(cx, menu_fake());
    let h = open_menu(&mut s);
    learn(&mut s);
    let mut pcx = VisualTestContext::from_window(h, &s.cx.cx);
    pcx.simulate_keystrokes("escape");
    assert!(element(&mut s, h, "Minus Six").is_none());
    assert!(s.model(|d| d.learn.is_learning()));
    pcx.simulate_keystrokes("escape");
    assert!(!s.model(|d| d.learn.is_learning()));
}

/// The window of an editor smaller than the least size: 300 × 240, the
/// editor at its own size in it.
#[gpui::test]
fn a_small_editor_gets_a_window_of_300_by_240(cx: &mut TestAppContext) {
    assert_eq!(MIN_CONTENT, (300.0, 240.0));
    for resizable in [false, true] {
        let mut s = setup(cx, fake());
        s.fake.set_editor(
            10,
            Some(EditorSize {
                width: 200,
                height: 100,
                resizable,
            }),
        );
        let h = show(&mut s, 10).unwrap();
        tick(&mut s);
        assert_eq!(content(&mut s, h), (300.0, 240.0));
        assert_eq!(container_shown(&mut s), Some((200.0, 100.0)));
        // The platform tells the size the window took: not a user's.
        let pcx = VisualTestContext::from_window(h, &s.cx.cx);
        pcx.simulate_resize(size(px(300.), px(240.)));
        tick(&mut s);
        assert!(s.fake.resized_editors().is_empty(), "never asked");
        assert_eq!(container_shown(&mut s), Some((200.0, 100.0)));
    }
}

#[gpui::test]
fn the_header_fits_in_the_least_width(cx: &mut TestAppContext) {
    let f = menu_fake();
    f.set_editor(10, Some(fixed(200, 100)));
    f.set_presets(10, &["A Long Name ".repeat(9).trim()], Some(0));
    let mut s = setup(cx, f);
    let h = show(&mut s, 10).unwrap();
    tick(&mut s);
    // The test platform draws at the new size once it is told.
    VisualTestContext::from_window(h, &s.cx.cx).simulate_resize(size(px(300.), px(240.)));
    tick(&mut s);
    let bounds: Vec<_> = ["Bypass", "Learn", "Preset"]
        .iter()
        .map(|l| element(&mut s, h, l).unwrap().bounds)
        .collect();
    assert!(bounds[0].left() >= px(8.));
    assert!(bounds[0].right() < bounds[1].left(), "{bounds:?}");
    assert!(bounds[1].right() < bounds[2].left(), "{bounds:?}");
    assert!(bounds[2].right() <= px(292.), "{bounds:?}");
    assert!(bounds[2].size.width > px(60.), "{bounds:?}");
}

/// Slot 10's plug-in is turned off, or on again; the windows follow. Its
/// presets are off with it.
fn turn(s: &mut Setup, on: bool) {
    s.fake.set_preset_row(
        10,
        PluginPresetsRow {
            factory: vec!["Unity".into(), "Minus Six".into()],
            off_reason: (!on).then(|| "Gain is not running: Off.".into()),
            offered: true,
            ..Default::default()
        },
    );
    s.fake.edit_mixer(|m| {
        m.strips[0].inserts[0].status = if on {
            SlotStatus::Live
        } else {
            SlotStatus::Placeholder {
                reason: "Off".into(),
            }
        }
    });
    s.fake.set_idle_slots_changed();
    idle_tick(s);
}

/// Waits for a MIDI control for slot 10's parameter 0.
fn learn(s: &mut Setup) {
    use vizdaw_ffi::events::AutomationTargetRow;
    let doc = s.doc();
    s.app.update(&mut s.cx, |a, cx| {
        a.store.with_document(doc, |d, _| {
            d.learn_target(AutomationTargetRow::PluginParam { slot: 10, param: 0 })
        });
        cx.notify();
    });
}

/// The header stops drawing its menu and no one closed it: the plug-in is
/// not left hidden, and the menu does not come back by itself.
#[gpui::test]
fn a_menu_that_is_no_longer_drawn_gives_the_editor_back(cx: &mut TestAppContext) {
    let mut s = setup(cx, menu_fake());
    let h = open_menu(&mut s);
    s.fake.set_preset_row(10, PluginPresetsRow::default());
    s.fake.set_idle_slots_changed();
    idle_tick(&mut s);
    tick(&mut s);
    assert!(element(&mut s, h, "Preset").is_none());
    assert_eq!(container_shown(&mut s), Some((500.0, 400.0)));
    s.fake.set_presets(10, &["Unity", "Minus Six"], Some(0));
    s.fake.set_idle_slots_changed();
    idle_tick(&mut s);
    tick(&mut s);
    assert!(element(&mut s, h, "Preset").is_some());
    assert!(element(&mut s, h, "Minus Six").is_none(), "still closed");
    assert_eq!(container_shown(&mut s), Some((500.0, 400.0)));
}

/// A choice row's menu goes with its list when an editor opens: the next
/// Escape is the learn's.
#[gpui::test]
fn a_choice_menu_goes_with_the_parameter_list(cx: &mut TestAppContext) {
    let f = menu_fake();
    f.set_editor(10, None);
    let (_, params) = vizdaw_app::testing::builtin_slot(10, "saturator");
    let choice = params
        .iter()
        .find(|p| !p.choices.is_empty())
        .expect("a choice parameter")
        .clone();
    f.set_params(10, vec![choice.clone()]);
    let mut s = setup(cx, f);
    let h = show(&mut s, 10).unwrap();
    tick(&mut s);
    let face = elements(&mut s, h)
        .into_iter()
        .find(|e| e.role == "button" && e.label == choice.name)
        .expect("the choice's pop-up");
    VisualTestContext::from_window(h, &s.cx.cx)
        .simulate_click(face.bounds.center(), Modifiers::none());
    let row = |s: &mut Setup| {
        elements(s, h)
            .into_iter()
            .any(|e| e.role == "menuitem" && e.label == choice.choices[1])
    };
    assert!(row(&mut s), "the menu is open");
    tick(&mut s);
    assert!(row(&mut s), "and stays open while its row is drawn");
    s.fake.set_editor(10, Some(fixed(500, 400)));
    turn(&mut s, false);
    turn(&mut s, true);
    assert_eq!(container_shown(&mut s), Some((500.0, 400.0)));
    learn(&mut s);
    VisualTestContext::from_window(h, &s.cx.cx).simulate_keystrokes("escape");
    assert!(!s.model(|d| d.learn.is_learning()), "one Escape is enough");
}

/// The plug-in goes with the menu open: its face turns grey and the menu
/// closes for good. The next instance's editor shows, once.
#[gpui::test]
fn a_plugin_turned_off_and_on_closes_the_menu(cx: &mut TestAppContext) {
    let mut s = setup(cx, menu_fake());
    let h = open_menu(&mut s);
    turn(&mut s, false);
    tick(&mut s);
    assert_eq!(container_shown(&mut s), None);
    let face = element(&mut s, h, "Preset").expect("the grey face");
    assert!(!face.enabled);
    assert_eq!(face.value.as_deref(), Some("Gain is not running: Off."));
    assert!(element(&mut s, h, "Minus Six").is_none(), "closed");
    click(&mut s, h, "Preset");
    assert!(element(&mut s, h, "Minus Six").is_none(), "and stays so");
    let before = container(&mut s).len();
    turn(&mut s, true);
    tick(&mut s);
    assert_eq!(opened_slots(&s.fake).len(), 2, "a new editor");
    assert!(element(&mut s, h, "Preset").unwrap().enabled);
    assert!(element(&mut s, h, "Minus Six").is_none(), "still closed");
    assert_eq!(container_shown(&mut s), Some((500.0, 400.0)));
    let shows: Vec<ContainerCall> = container(&mut s)[before..]
        .iter()
        .copied()
        .filter(|c| *c != ContainerCall::Hide)
        .collect();
    assert_eq!(shows, [ContainerCall::Show(500.0, 400.0)], "once");
}

#[gpui::test]
fn a_plugin_removed_with_the_menu_open_closes_the_window(cx: &mut TestAppContext) {
    let mut s = setup(cx, menu_fake());
    let h = open_menu(&mut s);
    s.fake.edit_mixer(|m| m.strips[0].inserts = vec![]);
    s.fake.set_idle_slots_changed();
    idle_tick(&mut s);
    assert_eq!(s.fake.closed_editors(), vec![10]);
    assert_eq!(kinds(&mut s, WindowKind::Plugin), 0);
    assert!(s.cx.update(|_, cx| h.update(cx, |_, _, _| ())).is_err());
}

/// At the least width with a long preset name, a waiting learn's banner
/// keeps its Cancel in view, and a missing plug-in's reason is cut.
#[gpui::test]
fn the_header_fits_with_a_banner_or_a_reason(cx: &mut TestAppContext) {
    const REASON: &str = "This plug-in is not installed on this computer";
    for missing in [false, true] {
        let f = menu_fake();
        f.set_editor(10, Some(fixed(200, 100)));
        f.set_presets(10, &["A Long Name ".repeat(9).trim()], Some(0));
        f.set_surface_state(vizdaw_ffi::surfaces::SurfaceStateRow {
            learning: Some("Gain · Gain".into()),
            ..Default::default()
        });
        if missing {
            f.edit_mixer(|m| {
                m.strips[0].inserts[0].status = SlotStatus::Placeholder {
                    reason: REASON.into(),
                }
            });
        }
        let mut s = setup(cx, f);
        let h = show(&mut s, 10).unwrap();
        if !missing {
            learn(&mut s);
        }
        tick(&mut s);
        VisualTestContext::from_window(h, &s.cx.cx).simulate_resize(size(px(300.), px(240.)));
        tick(&mut s);
        let header: Vec<Element> = elements(&mut s, h)
            .into_iter()
            .filter(|e| e.bounds.top() < px(37.))
            .collect();
        let last = if missing { REASON } else { "Cancel" };
        let labels: Vec<&str> = header.iter().map(|e| e.label.as_str()).collect();
        assert_eq!(labels[..3], ["Bypass", "Learn", "Preset"]);
        assert_eq!(labels.last(), Some(&last));
        for pair in header.windows(2) {
            assert!(
                pair[0].bounds.right() <= pair[1].bounds.left(),
                "{header:#?}"
            );
        }
        let last = header.last().unwrap().bounds;
        assert!(last.right() <= px(292.), "{header:#?}");
        assert!(header[2].bounds.size.width >= px(48.), "{header:#?}");
    }
}
