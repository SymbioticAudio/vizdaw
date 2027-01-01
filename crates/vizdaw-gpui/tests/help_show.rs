//! Show › (`help.show`, Help slice Task 9, spec ruling 7): it points at a
//! command and never runs it. A menu item: the menu opens with the item
//! highlighted (off macOS, in the front document window's menu bar), or
//! a copy of the menu is drawn in the Manual window (macOS, or no
//! document window). Else an on-screen control doing it flashes for
//! [`FLASH_MS`]. Else the status says where its key is. No song changes.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use core_control::ControlError;
use core_control::bindings::Keymap;
use core_control::protocol::{RawRequest, RequestId};
use core_control::server::Call;
use gpui::{Modifiers, TestAppContext, VisualTestContext, WindowHandle};
use serde_json::{Map, Value, json};
use vizdaw_app::testing::{FakeSession, demo_fake};
use vizdaw_app::{DocumentModel, DocumentStore};
use vizdaw_gpui::control::{self, CallSource};
use vizdaw_gpui::help_show::{FLASH_MS, ShowOutcome};
use vizdaw_gpui::manual_window;
use vizdaw_gpui::menus::{ItemPath, find_item, menu_model};
use vizdaw_gpui::registry::Element;
use vizdaw_gpui::{AppState, DocumentWindow, RunCommand};

/// Calls queued by the test; replies kept in order.
#[derive(Default)]
struct FakeCalls {
    queue: RefCell<VecDeque<Call>>,
    replies: RefCell<Vec<(u64, Result<Value, ControlError>)>>,
    next: RefCell<u64>,
}

impl FakeCalls {
    fn try_push(&self, cmd: &str, params: Value) -> Result<u64, ControlError> {
        let params: Map<String, Value> = match params {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        let raw = RawRequest {
            id: RequestId::Num(1),
            cmd: cmd.into(),
            params,
        };
        let command = core_control::validate(&raw)?;
        let token = {
            let mut n = self.next.borrow_mut();
            *n += 1;
            *n
        };
        self.queue.borrow_mut().push_back(Call {
            token,
            command,
            conn: 1,
            audit_token: None,
        });
        Ok(token)
    }

    fn reply_to(&self, token: u64) -> Option<Result<Value, ControlError>> {
        self.replies
            .borrow()
            .iter()
            .find(|(t, _)| *t == token)
            .map(|(_, r)| r.clone())
    }
}

impl CallSource for FakeCalls {
    fn next_call(&self) -> Option<Call> {
        self.queue.borrow_mut().pop_front()
    }

    fn reply(&self, token: u64, outcome: Result<Value, ControlError>) -> bool {
        self.replies.borrow_mut().push((token, outcome));
        true
    }

    fn is_waiting(&self, _: u64) -> bool {
        true
    }
}

fn setup(cx: &mut TestAppContext) -> FakeCalls {
    let store = DocumentStore::new(
        Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
        Box::new(|| Ok(Arc::new(demo_fake()))),
        Box::new(|_| Ok(Arc::new(demo_fake()))),
    );
    cx.update(|cx| {
        vizdaw_gpui::install(store, cx);
    });
    FakeCalls::default()
}

/// The app with a demo song open in its window.
fn setup_demo(cx: &mut TestAppContext) -> (FakeCalls, WindowHandle<DocumentWindow>) {
    let s = setup(cx);
    let w = cx.update(vizdaw_gpui::new_demo).expect("a demo window");
    cx.run_until_parked();
    (s, w)
}

fn call(
    s: &FakeCalls,
    cx: &mut TestAppContext,
    cmd: &str,
    params: Value,
) -> Result<Value, ControlError> {
    let token = s.try_push(cmd, params)?;
    cx.update(|cx| control::pump(s, cx));
    cx.run_until_parked();
    s.reply_to(token).expect("the call was answered")
}

fn run(s: &FakeCalls, cx: &mut TestAppContext, id: &str, params: Value) -> Value {
    call(s, cx, "command.run", json!({"id": id, "params": params}))
        .unwrap_or_else(|e| panic!("{id} failed: {e:?}"))
}

fn show(s: &FakeCalls, cx: &mut TestAppContext, id: &str) -> Value {
    let r = run(s, cx, "help.show", json!({"command": id}));
    assert_eq!(r["command"], "help.show", "{r}");
    r
}

/// The elements window `w` draws, drawn afresh.
fn doc_elements(cx: &mut TestAppContext, w: WindowHandle<DocumentWindow>) -> Vec<Element> {
    let mut vcx = VisualTestContext::from_window(w.into(), cx);
    vcx.update(|w, _| w.refresh());
    vcx.run_until_parked();
    w.read_with(cx, |v, _| v.registry().borrow().elements().to_vec())
        .unwrap()
}

/// The elements the Manual window draws, drawn afresh.
fn manual_elements(cx: &mut TestAppContext) -> Vec<Element> {
    let h = cx
        .update(|cx| manual_window::open_window(cx))
        .expect("the Manual is open");
    let mut vcx = VisualTestContext::from_window(h.into(), cx);
    vcx.update(|w, _| w.refresh());
    vcx.run_until_parked();
    h.read_with(cx, |v, _| v.registry().borrow().elements().to_vec())
        .unwrap()
}

fn find<'a>(els: &'a [Element], role: &str, label: &str) -> Option<&'a Element> {
    els.iter().find(|e| e.role == role && e.label == label)
}

/// The front song's undo label and edited mark.
fn song_state(cx: &mut TestAppContext) -> (Option<String>, bool, usize) {
    cx.update(|cx| {
        let s = AppState::global(cx).read(cx);
        let d = s
            .store
            .document(s.store.front().expect("a song"))
            .expect("a song");
        let snap = d.snapshot();
        (snap.undo_label.clone(), snap.dirty, d.lanes().len())
    })
}

fn demo_doc() -> DocumentModel {
    DocumentModel::new(Arc::new(demo_fake())).expect("a document")
}

#[test]
fn find_item_walks_submenus() {
    let km = Keymap::default();
    let demo = demo_doc();
    let m = menu_model(Some(&demo), &km);
    let p = find_item(&m, "window.mixer").expect("Window › Mixer");
    assert_eq!(p.titles, ["Window", "Mixer"]);
    assert_eq!(m.menus[p.menu].title, "Window");
    assert_eq!(p.rows.len(), 1);
    // In a submenu: File › Export › ‹item›.
    let p = find_item(&m, "file.export_aaf").expect("File › Export › AAF");
    assert_eq!(p.titles.len(), 3, "{p:?}");
    assert_eq!(&p.titles[..2], ["File", "Export"]);
    assert_eq!(
        p.titles[2],
        core_control::registry::find("file.export_aaf")
            .unwrap()
            .title
    );
    assert_eq!(p.rows.len(), 2);
    // Track › Automation; thinning is Modify's.
    let p = find_item(&m, "automation.suspend").expect("Suspend Automation");
    assert_eq!(p.titles, ["Track", "Automation", "Suspend Automation"]);
    let p = find_item(&m, "automation.thin_low").expect("Thin Automation");
    assert_eq!(p.titles, ["Modify", "Thin Automation", "Low"]);
    // Key-only: in no menu.
    assert_eq!(find_item(&m, "help.show"), None);
    assert_eq!(find_item(&m, "media.compact"), None);
}

#[gpui::test]
fn show_opens_the_menu_with_the_item_highlighted(cx: &mut TestAppContext) {
    let (s, w) = setup_demo(cx);
    let before = song_state(cx);
    let r = show(&s, cx, "window.mixer");
    assert_eq!(r["path"], json!(["Window", "Mixer"]), "{r}");
    assert_eq!(r["status"], Value::Null);
    if cfg!(target_os = "macos") {
        assert_eq!(r["shown"], "menu_copy", "{r}");
        let els = manual_elements(cx);
        let mixer = find(&els, "menuitem", "Mixer").expect("the copy's Mixer");
        assert!(mixer.selected, "{mixer:?}");
        assert!(
            els.iter().any(|e| e.label == "Window \u{25b8} Mixer"),
            "{els:?}"
        );
        // Only the item asked for is highlighted.
        let others: Vec<_> = els
            .iter()
            .filter(|e| e.role == "menuitem" && e.selected && e.label != "Mixer")
            .collect();
        assert!(others.is_empty(), "{others:?}");
    } else {
        assert_eq!(r["shown"], "menu", "{r}");
        let els = doc_elements(cx, w);
        let title = find(&els, "menu", "Window").expect("the Window menu");
        assert!(title.selected, "open: {title:?}");
        let mixer = find(&els, "menuitem", "Mixer").expect("Mixer");
        assert!(mixer.selected, "{mixer:?}");
    }
    // Pointed at, not run: no Mixer window, the song as it was.
    let doc = w.read_with(cx, |v, _| v.doc()).unwrap();
    assert!(cx.update(|cx| AppState::global(cx).read(cx).mixer_window_of(doc).is_none()));
    assert_eq!(song_state(cx), before);
}

/// The in-window menu bar (off macOS; shown here on macOS to drive it):
/// the highlighted row records `selected`; a key, Escape or a click
/// clears it.
#[gpui::test]
fn the_menu_bar_highlight_clears_on_a_key_or_a_click(cx: &mut TestAppContext) {
    let (_s, w) = setup_demo(cx);
    let mut vcx = VisualTestContext::from_window(w.into(), cx);
    w.update(&mut vcx, |v, _, cx| v.set_menu_bar_shown(true, cx))
        .unwrap();
    vcx.run_until_parked();
    let path = || {
        let km = Keymap::default();
        let demo = demo_doc();
        find_item(&menu_model(Some(&demo), &km), "window.mixer").unwrap()
    };
    let highlight = |vcx: &mut VisualTestContext| {
        w.update(vcx, |v, _, cx| {
            v.menu_bar_mut().unwrap().open_highlighted(&path());
            cx.notify();
        })
        .unwrap();
        vcx.run_until_parked();
    };
    let selected = |vcx: &mut VisualTestContext| -> (bool, bool) {
        vcx.update(|w, _| w.refresh());
        vcx.run_until_parked();
        w.read_with(vcx, |v, _| {
            let r = v.registry().borrow();
            let els = r.elements();
            (
                find(els, "menu", "Window").is_some_and(|e| e.selected),
                find(els, "menuitem", "Mixer").is_some_and(|e| e.selected),
            )
        })
        .unwrap()
    };
    let highlighted = |vcx: &mut VisualTestContext| {
        w.read_with(vcx, |v, _| v.menu_bar().unwrap().highlighted().cloned())
            .unwrap()
    };
    highlight(&mut vcx);
    assert_eq!(highlighted(&mut vcx), Some(path()));
    assert_eq!(selected(&mut vcx), (true, true));
    // A key (an arrow, which runs nothing) clears the highlight.
    vcx.simulate_keystrokes("down");
    vcx.run_until_parked();
    assert_eq!(highlighted(&mut vcx), None);
    assert!(!selected(&mut vcx).1);
    // Escape clears it and closes the menu.
    highlight(&mut vcx);
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert_eq!(highlighted(&mut vcx), None);
    assert_eq!(selected(&mut vcx), (false, false));
    // A click (outside the list) clears it and closes the menu.
    highlight(&mut vcx);
    vcx.simulate_click(
        gpui::point(gpui::px(600.), gpui::px(500.)),
        Modifiers::none(),
    );
    vcx.run_until_parked();
    assert_eq!(highlighted(&mut vcx), None);
    assert_eq!(selected(&mut vcx), (false, false));
}

#[gpui::test]
fn show_flashes_an_on_screen_control(cx: &mut TestAppContext) {
    let (s, w) = setup_demo(cx);
    let mut vcx = VisualTestContext::from_window(w.into(), cx);
    vcx.dispatch_action(RunCommand::new("ui.view_mix"));
    vcx.run_until_parked();
    let before = song_state(cx);
    let spec = core_control::registry::find("mixer.new_vca").unwrap();
    assert!(!spec.menu_item);
    let els = doc_elements(cx, w);
    let button = find(&els, "button", "Add VCA").expect("Add VCA").clone();
    let r = show(&s, cx, "mixer.new_vca");
    assert_eq!(r["shown"], "flash", "{r}");
    assert_eq!(r["path"], Value::Null);
    assert_eq!(r["status"], Value::Null);
    let els = doc_elements(cx, w);
    let flash = find(&els, "highlight", spec.title).expect("the flash");
    // Over the button.
    let d = |a: gpui::Pixels, b: gpui::Pixels| f32::from(a - b).abs();
    assert!(
        d(flash.bounds.left(), button.bounds.left()) < 6.
            && d(flash.bounds.top(), button.bounds.top()) < 6.,
        "{flash:?} over {button:?}"
    );
    // Still there just before it ends; gone after.
    cx.executor()
        .advance_clock(Duration::from_millis(FLASH_MS - 200));
    cx.run_until_parked();
    assert!(find(&doc_elements(cx, w), "highlight", spec.title).is_some());
    cx.executor().advance_clock(Duration::from_millis(300));
    cx.run_until_parked();
    assert!(find(&doc_elements(cx, w), "highlight", spec.title).is_none());
    // No VCA was made (it would be an undo step).
    assert_eq!(song_state(cx), before);
}

#[gpui::test]
fn show_of_a_key_only_command_says_where_its_key_is(cx: &mut TestAppContext) {
    let (s, w) = setup_demo(cx);
    // The Manual is open: its status line says it too.
    run(&s, cx, "help.manual", json!({}));
    let id = "media.compact";
    let spec = core_control::registry::find(id).unwrap();
    assert!(!spec.menu_item);
    assert_eq!(spec.title, "Compact Media");
    // No control in the song's window does it.
    let _ = doc_elements(cx, w);
    let missed = w
        .read_with(cx, |v, _| v.registry().borrow().doing(id).is_none())
        .unwrap();
    assert!(missed);
    let set_key = |cx: &mut TestAppContext, chord: Option<&str>| {
        cx.update(|cx| {
            AppState::global(cx).update(cx, |a, cx| {
                let mut prefs = std::mem::replace(&mut a.prefs, vizdaw_app::Prefs::in_memory());
                match chord {
                    Some(c) => a.keys.record(id, c, &mut prefs),
                    None => a.keys.reset(id, &mut prefs),
                }
                a.prefs = prefs;
                cx.notify();
            });
        });
        cx.run_until_parked();
    };
    // A free chord (K alone is Scrub's).
    set_key(cx, Some("\u{2303}\u{2325}\u{21e7}K"));
    let key = cx
        .update(|cx| {
            vizdaw_gpui::menus::key_text(
                id,
                AppState::global(cx).read(cx).keys.keymap(),
                cfg!(target_os = "macos"),
            )
        })
        .expect("the chord is free");
    let r = show(&s, cx, id);
    let said = format!("Compact Media has no menu item or button. Its key is {key}.");
    if cfg!(target_os = "macos") {
        assert_eq!(
            said,
            "Compact Media has no menu item or button. Its key is \u{2303}\u{2325}\u{21e7}K."
        );
    }
    assert_eq!(r["shown"], "none", "{r}");
    assert_eq!(r["path"], Value::Null);
    assert_eq!(r["status"], said.as_str());
    let said = said.as_str();
    let status = |cx: &mut TestAppContext| {
        let h = cx.update(|cx| manual_window::open_window(cx)).unwrap();
        h.read_with(cx, |v, _| v.status().map(str::to_owned))
            .unwrap()
    };
    assert_eq!(status(cx).as_deref(), Some(said));
    assert!(find(&manual_elements(cx), "text", said).is_some());
    set_key(cx, None);
    let r = show(&s, cx, id);
    let said = "Compact Media has no menu item or button. Give it a key in Settings \u{203a} Keys.";
    assert_eq!(r["shown"], "none", "{r}");
    assert_eq!(r["status"], said);
    assert_eq!(status(cx).as_deref(), Some(said));
    // A later Show › that points somewhere clears the line.
    show(&s, cx, "window.mixer");
    assert_eq!(status(cx), None);
}

#[gpui::test]
fn show_without_a_document_uses_the_menu_copy(cx: &mut TestAppContext) {
    let s = setup(cx);
    let r = show(&s, cx, "window.mixer");
    assert_eq!(r["shown"], "menu_copy", "{r}");
    assert_eq!(r["path"], json!(["Window", "Mixer"]));
    // The Manual opened to hold the copy.
    let els = manual_elements(cx);
    let mixer = find(&els, "menuitem", "Mixer").expect("the copy's Mixer");
    assert!(mixer.selected);
    // A document command with no song: shown, disabled, never run.
    let r = show(&s, cx, "track.new_audio");
    assert_eq!(r["shown"], "menu_copy", "{r}");
    let title = core_control::registry::find("track.new_audio")
        .unwrap()
        .title;
    let els = manual_elements(cx);
    let item = find(&els, "menuitem", title).expect("New Audio Track");
    assert!(item.selected && !item.enabled, "{item:?}");
    assert!(cx.update(|cx| AppState::global(cx).read(cx).store.front().is_none()));
}

/// The copy hangs under the Show › that was clicked; a key or a click
/// closes it; choosing its item runs the command as the menu would.
#[gpui::test]
fn the_menu_copy_hangs_under_show_and_closes_on_a_key_or_a_click(cx: &mut TestAppContext) {
    let (s, w) = setup_demo(cx);
    run(&s, cx, "help.manual", json!({"page": "help"}));
    let h = cx.update(|cx| manual_window::open_window(cx)).unwrap();
    let title = core_control::registry::find("help.search").unwrap().title;
    let link = find(&manual_elements(cx), "link", title)
        .expect("the Search link")
        .clone();
    let mut mcx = VisualTestContext::from_window(h.into(), cx);
    mcx.simulate_click(link.bounds.center(), Modifiers::none());
    mcx.run_until_parked();
    let els = manual_elements(cx);
    let menu_copy = cfg!(target_os = "macos");
    if menu_copy {
        let item = find(&els, "menuitem", title).expect("the copy's Search…");
        assert!(item.selected);
        assert!(
            els.iter()
                .any(|e| e.label == format!("Help \u{25b8} {title}")),
            "{els:?}"
        );
        // Under the link, from its left.
        assert!(
            item.bounds.top() >= link.bounds.bottom(),
            "{item:?} {link:?}"
        );
        assert!(
            f32::from(item.bounds.left() - link.bounds.left()).abs() < 40.,
            "{item:?} {link:?}"
        );
        // A key closes it.
        mcx.simulate_keystrokes("escape");
        mcx.run_until_parked();
        assert!(find(&manual_elements(cx), "menuitem", title).is_none());
        // A click closes it.
        show(&s, cx, "help.search");
        assert!(find(&manual_elements(cx), "menuitem", title).is_some());
        mcx.simulate_click(
            gpui::point(gpui::px(900.), gpui::px(600.)),
            Modifiers::none(),
        );
        mcx.run_until_parked();
        assert!(find(&manual_elements(cx), "menuitem", title).is_none());
        // Choosing the item runs it as the menu would: Window › Mixer
        // opens the song's Mixer.
        show(&s, cx, "window.mixer");
        let mixer = find(&manual_elements(cx), "menuitem", "Mixer")
            .unwrap()
            .clone();
        mcx.simulate_click(mixer.bounds.center(), Modifiers::none());
        mcx.run_until_parked();
        let doc = w.read_with(cx, |v, _| v.doc()).unwrap();
        assert!(cx.update(|cx| AppState::global(cx).read(cx).mixer_window_of(doc).is_some()));
        assert!(find(&manual_elements(cx), "menuitem", "Mixer").is_none());
    } else {
        // The document window's own menu opened at the item.
        let bar = w
            .read_with(cx, |v, _| {
                v.menu_bar().and_then(|b| b.highlighted().cloned())
            })
            .unwrap();
        assert_eq!(
            bar.map(|p: ItemPath| p.titles[0].clone()).as_deref(),
            Some("Help")
        );
    }
}

/// With no document window the click runs inside the Manual's own update;
/// the command is dispatched on a later turn, so it still runs.
#[gpui::test]
fn choosing_the_menu_copys_item_with_no_song_runs_the_command(cx: &mut TestAppContext) {
    let s = setup(cx);
    let r = show(&s, cx, "help.shortcuts");
    assert_eq!(r["shown"], "menu_copy", "{r}");
    assert!(cx.update(|cx| AppState::global(cx).read(cx).store.front().is_none()));
    assert!(
        cx.update(|cx| vizdaw_gpui::shortcuts_window::open_window(cx))
            .is_none()
    );
    let title = core_control::registry::find("help.shortcuts")
        .unwrap()
        .title;
    let item = find(&manual_elements(cx), "menuitem", title)
        .expect("the copy's Keyboard Shortcuts")
        .clone();
    let h = cx.update(|cx| manual_window::open_window(cx)).unwrap();
    let mut mcx = VisualTestContext::from_window(h.into(), cx);
    // The Manual is the active window, as it is for a user's click.
    mcx.update(|window, _| window.activate_window());
    mcx.run_until_parked();
    mcx.simulate_click(item.bounds.center(), Modifiers::none());
    mcx.run_until_parked();
    assert!(
        cx.update(|cx| vizdaw_gpui::shortcuts_window::open_window(cx))
            .is_some(),
        "choosing the item ran Keyboard Shortcuts"
    );
}

#[gpui::test]
fn flash_after_the_window_closed_is_a_no_op(cx: &mut TestAppContext) {
    let (s, w) = setup_demo(cx);
    let mut vcx = VisualTestContext::from_window(w.into(), cx);
    vcx.dispatch_action(RunCommand::new("ui.view_mix"));
    vcx.run_until_parked();
    let _ = doc_elements(cx, w);
    let r = show(&s, cx, "mixer.new_vca");
    assert_eq!(r["shown"], "flash", "{r}");
    w.update(cx, |_, window, _| window.remove_window()).unwrap();
    cx.run_until_parked();
    cx.executor()
        .advance_clock(Duration::from_millis(FLASH_MS + 100));
    cx.run_until_parked();
    // The menu copy pending when the Manual closes: gone with it.
    let r = show(&s, cx, "window.mixer");
    assert_eq!(r["shown"], "menu_copy", "{r}");
    let h = cx.update(|cx| manual_window::open_window(cx)).unwrap();
    h.update(cx, |_, window, _| window.remove_window()).unwrap();
    cx.run_until_parked();
    cx.executor()
        .advance_clock(Duration::from_millis(FLASH_MS + 100));
    cx.run_until_parked();
    // And Show › works again after.
    let r = show(&s, cx, "window.mixer");
    assert_eq!(r["shown"], "menu_copy", "{r}");
    assert!(find(&manual_elements(cx), "menuitem", "Mixer").is_some());
}

#[gpui::test]
fn show_changes_no_song(cx: &mut TestAppContext) {
    let (s, w) = setup_demo(cx);
    let mut vcx = VisualTestContext::from_window(w.into(), cx);
    vcx.dispatch_action(RunCommand::new("ui.view_mix"));
    vcx.run_until_parked();
    let _ = doc_elements(cx, w);
    let before = song_state(cx);
    for id in [
        "window.mixer",
        "track.new_audio",
        "track.delete",
        "edit.undo",
        "mixer.new_vca",
        "media.compact",
        "file.close",
    ] {
        let r = show(&s, cx, id);
        assert_ne!(r["shown"], Value::Null, "{id}: {r}");
        assert_eq!(song_state(cx), before, "{id}");
        assert!(cx.update(|cx| AppState::global(cx).read(cx).store.front().is_some()));
    }
    // The outcomes, in ruling 7's order.
    let outcome = |cx: &mut TestAppContext, id: &str| {
        cx.update(|cx| vizdaw_gpui::help_show::show_command(id, cx))
    };
    let menu = |o: &ShowOutcome| matches!(o, ShowOutcome::Menu(_) | ShowOutcome::MenuCopy(_));
    assert!(menu(&outcome(cx, "window.mixer")));
    assert!(matches!(
        outcome(cx, "mixer.new_vca"),
        ShowOutcome::Flash { .. }
    ));
    assert!(matches!(
        outcome(cx, "media.compact"),
        ShowOutcome::NoPlace(_)
    ));
    cx.run_until_parked();
    assert_eq!(song_state(cx), before);
}
