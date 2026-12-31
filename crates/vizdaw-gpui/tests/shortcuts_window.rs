//! The Keyboard Shortcuts window (Help slice Task 10): Help › Keyboard
//! Shortcuts opens one window per app listing every command by menu with
//! its current key (or the dash), its own search field, Edit in Settings ›,
//! Print or Save as PDF… and a Manual link per line. It follows the keymap
//! while open.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use core_control::ControlError;
use core_control::protocol::{RawRequest, RequestId};
use core_control::server::Call;
use gpui::TestAppContext;
use serde_json::{Map, Value, json};
use vizdaw_app::DocumentStore;
use vizdaw_app::testing::{FakeSession, demo_fake};
use vizdaw_gpui::AppState;
use vizdaw_gpui::control::{self, CallSource};
use vizdaw_gpui::manual_window;
use vizdaw_gpui::registry::{Does, Element};
use vizdaw_gpui::shortcuts_window::{self, EDIT, MANUAL, Opener, PRINT, PrintDir, SEARCH, TITLE};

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

fn ok(r: Result<Value, ControlError>) -> Value {
    r.unwrap_or_else(|e| panic!("call failed: {e:?}"))
}

fn run(s: &FakeCalls, cx: &mut TestAppContext, id: &str, params: Value) -> Value {
    ok(call(
        s,
        cx,
        "command.run",
        json!({"id": id, "params": params}),
    ))
}

/// The Shortcuts windows `state.get windows` lists.
fn shortcut_rows(s: &FakeCalls, cx: &mut TestAppContext) -> Vec<Value> {
    let w = ok(call(s, cx, "state.get", json!({"target": "windows"})));
    w["windows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["kind"] == "shortcuts")
        .cloned()
        .collect()
}

/// The Shortcuts window's number.
fn number(s: &FakeCalls, cx: &mut TestAppContext) -> Value {
    let rows = shortcut_rows(s, cx);
    assert_eq!(rows.len(), 1, "{rows:?}");
    rows[0]["number"].clone()
}

/// The Shortcuts window's tree, through the channel.
fn tree(s: &FakeCalls, cx: &mut TestAppContext) -> Vec<Value> {
    let n = number(s, cx);
    let t = ok(call(s, cx, "ui.tree", json!({"window": n})));
    t["nodes"].as_array().unwrap().clone()
}

/// The elements the Shortcuts window drew last, with what each does.
fn last_drawn(cx: &mut TestAppContext) -> Vec<(Element, Option<Does>)> {
    let h = cx
        .update(|cx| shortcuts_window::open_window(cx))
        .expect("the Shortcuts window is open");
    h.read_with(cx, |v, _| {
        let r = v.registry().borrow();
        r.elements()
            .iter()
            .map(|e| (e.clone(), r.does(&e.path)))
            .collect()
    })
    .unwrap()
}

/// The key the window shows for command `id`.
fn shown_key(els: &[(Element, Option<Does>)], id: &str) -> Option<String> {
    let title = core_control::registry::find(id).unwrap().title;
    let row = els
        .iter()
        .find(|(e, _)| e.role == "row" && e.label.ends_with(&format!("\u{203a} {title}")))?;
    els.iter()
        .find(|(e, _)| e.role == "key" && e.label == title && e.path.starts_with(&row.0.path))
        .and_then(|(e, _)| e.value.clone())
}

#[gpui::test]
fn help_shortcuts_opens_one_window(cx: &mut TestAppContext) {
    let s = setup(cx);
    let r = run(&s, cx, "help.shortcuts", json!({}));
    assert_eq!(r["command"], "help.shortcuts");
    assert_eq!(r["doc"], Value::Null);
    let first = cx.update(|cx| shortcuts_window::open_window(cx)).unwrap();
    run(&s, cx, "help.shortcuts", json!({}));
    let rows = shortcut_rows(&s, cx);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["title"], TITLE);
    assert_eq!(TITLE, "Keyboard Shortcuts");
    assert_eq!(
        cx.update(|cx| shortcuts_window::open_window(cx)),
        Some(first)
    );
    // The menu item opens the same window.
    cx.update(|cx| cx.dispatch_action(&vizdaw_gpui::menus::OpenShortcuts));
    cx.run_until_parked();
    assert_eq!(shortcut_rows(&s, cx).len(), 1);
    // The top bar: the field (focused), Edit in Settings › and Print.
    let nodes = tree(&s, cx);
    let field = nodes
        .iter()
        .find(|n| n["role"] == "textfield" && n["label"] == SEARCH)
        .unwrap_or_else(|| panic!("no field: {nodes:?}"));
    assert_eq!(field["focused"], true);
    assert_eq!(SEARCH, "Search shortcuts");
    let els = last_drawn(cx);
    let does = |label: &str| {
        els.iter()
            .find(|(e, _)| e.role == "button" && e.label == label)
            .unwrap_or_else(|| panic!("no {label}"))
            .1
    };
    assert_eq!(EDIT, "Edit in Settings \u{203a}");
    assert_eq!(PRINT, "Print or Save as PDF\u{2026}");
    assert_eq!(does(EDIT), Some(Does::Command("keys.edit")));
    assert_eq!(does(PRINT), Some(Does::Command("help.print_shortcuts")));
    // Every command (the looper's only beside a looper) is a row, under its menu's heading; Play shows Space.
    let rows: Vec<&Element> = els
        .iter()
        .map(|(e, _)| e)
        .filter(|e| e.role == "row")
        .collect();
    let hidden =
        |id| core_control::looper::is_hidden(id, false) || core_control::track_flags::is_hidden(id);
    let shown = core_control::registry::COMMANDS.iter();
    assert_eq!(rows.len(), shown.filter(|c| !hidden(c.id)).count());
    assert!(
        els.iter()
            .any(|(e, _)| e.role == "heading" && e.label == "Window")
    );
    assert_eq!(
        shown_key(&els, "transport.play_stop").as_deref(),
        Some("Space")
    );
    assert_eq!(
        shown_key(&els, "help.manual").as_deref(),
        Some(shortcuts_window::NO_KEY)
    );
    // Closed, the handle goes; opened again, a new one.
    first
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert_eq!(cx.update(|cx| shortcuts_window::open_window(cx)), None);
    assert!(shortcut_rows(&s, cx).is_empty());
    run(&s, cx, "help.shortcuts", json!({}));
    assert_eq!(shortcut_rows(&s, cx).len(), 1);
}

#[gpui::test]
fn the_window_follows_the_users_keys(cx: &mut TestAppContext) {
    let s = setup(cx);
    run(&s, cx, "help.shortcuts", json!({}));
    tree(&s, cx);
    assert_eq!(
        shown_key(&last_drawn(cx), "window.mixer").as_deref(),
        Some("\u{2325}\u{2318}M")
    );
    cx.update(|cx| {
        AppState::global(cx).update(cx, |a, cx| {
            let mut prefs = std::mem::replace(&mut a.prefs, vizdaw_app::Prefs::in_memory());
            a.keys
                .record("window.mixer", "\u{2303}\u{2325}M", &mut prefs);
            a.prefs = prefs;
            cx.notify();
        });
        vizdaw_gpui::menus::rebind(cx);
    });
    cx.run_until_parked();
    // Redrawn by the keymap's change, without being asked or reopened.
    assert_eq!(
        shown_key(&last_drawn(cx), "window.mixer").as_deref(),
        Some("\u{2303}\u{2325}M")
    );
}

#[gpui::test]
fn typing_filters_the_list(cx: &mut TestAppContext) {
    let s = setup(cx);
    run(&s, cx, "help.shortcuts", json!({}));
    let n = number(&s, cx);
    ok(call(
        &s,
        cx,
        "ui.key",
        json!({"window": n, "text": "mixer"}),
    ));
    let nodes = tree(&s, cx);
    let rows: Vec<&Value> = nodes.iter().filter(|n| n["role"] == "row").collect();
    assert!(!rows.is_empty(), "{nodes:?}");
    assert!(rows.len() < core_control::registry::COMMANDS.len());
    for r in &rows {
        let label = r["label"].as_str().unwrap();
        assert!(
            label.contains("Mixer") || label.contains("mixer"),
            "{label}"
        );
    }
    let h = cx.update(|cx| shortcuts_window::open_window(cx)).unwrap();
    assert_eq!(
        h.read_with(cx, |v, _| v.filter().to_owned()).unwrap(),
        "mixer"
    );
    // Nothing matches: no rows, a line says so.
    ok(call(&s, cx, "ui.key", json!({"window": n, "text": "zzz"})));
    let nodes = tree(&s, cx);
    assert!(!nodes.iter().any(|n| n["role"] == "row"));
    assert!(
        nodes
            .iter()
            .any(|n| n["label"] == shortcuts_window::NO_MATCHES),
        "{nodes:?}"
    );
}

#[gpui::test]
fn a_manual_link_opens_the_section(cx: &mut TestAppContext) {
    let s = setup(cx);
    run(&s, cx, "help.shortcuts", json!({}));
    let n = number(&s, cx);
    ok(call(
        &s,
        cx,
        "ui.key",
        json!({"window": n, "text": "window.mixer"}),
    ));
    let nodes = tree(&s, cx);
    let title = core_control::registry::find("window.mixer").unwrap().title;
    let row = nodes
        .iter()
        .find(|n| n["role"] == "row" && n["label"] == format!("Window \u{203a} {title}"))
        .unwrap_or_else(|| panic!("no Mixer row: {nodes:?}"));
    let row_id = row["id"].as_str().unwrap().to_owned();
    // A click on the line selects it.
    ok(call(
        &s,
        cx,
        "ui.click",
        json!({"window": n, "element": row_id}),
    ));
    let h = cx.update(|cx| shortcuts_window::open_window(cx)).unwrap();
    assert_eq!(
        h.read_with(cx, |v, _| v.selected()).unwrap(),
        Some("window.mixer")
    );
    let nodes = tree(&s, cx);
    let link = nodes
        .iter()
        .find(|l| {
            l["role"] == "link"
                && l["label"] == MANUAL
                && l["id"]
                    .as_str()
                    .unwrap()
                    .starts_with(&format!("{}.", row_id.split(':').next().unwrap()))
        })
        .unwrap_or_else(|| panic!("no Manual link: {nodes:?}"));
    let els = last_drawn(cx);
    assert!(
        els.iter()
            .any(|(e, d)| e.label == MANUAL && *d == Some(Does::Command("help.manual")))
    );
    let id = link["id"].as_str().unwrap().to_owned();
    ok(call(
        &s,
        cx,
        "ui.click",
        json!({"window": n, "element": id}),
    ));
    let m = cx
        .update(|cx| manual_window::open_window(cx))
        .expect("the Manual opened");
    let (page, anchor) = m
        .read_with(cx, |v, _| (v.model().page, v.model().anchor.clone()))
        .unwrap();
    assert_eq!((page, anchor.as_str()), ("mixer", "where-the-mixer-is"));
}

#[gpui::test]
fn the_buttons_run_their_commands_for_now(cx: &mut TestAppContext) {
    let s = setup(cx);
    run(&s, cx, "help.shortcuts", json!({}));
    let n = number(&s, cx);
    let nodes = tree(&s, cx);
    let id = |label: &str| {
        nodes
            .iter()
            .find(|b| b["role"] == "button" && b["label"] == label)
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    // Print opens the sheet (Task 12; the opener here is a test one).
    let opened = install_opener(cx);
    ok(call(
        &s,
        cx,
        "ui.click",
        json!({"window": n, "element": id(PRINT)}),
    ));
    assert_eq!(opened.borrow().len(), 1);
    let h = cx.update(|cx| shortcuts_window::open_window(cx)).unwrap();
    assert_eq!(
        h.read_with(cx, |v, _| v.status().map(str::to_owned))
            .unwrap(),
        None
    );
    // Edit in Settings › opens Settings on Keys.
    ok(call(
        &s,
        cx,
        "ui.click",
        json!({"window": n, "element": id(EDIT)}),
    ));
    let tab = cx.update(|cx| {
        let h = AppState::global(cx)
            .read(cx)
            .settings_window
            .expect("Settings opened");
        h.read(cx).map(|v| v.tab())
    });
    assert_eq!(
        tab.unwrap(),
        vizdaw_gpui::settings_window::SettingsTab::Keys
    );
    let r = run(&s, cx, "keys.edit", json!({"command": "window.mixer"}));
    assert_eq!(r["command"], "keys.edit");
}

/// The Settings window's selected Keys command (`Some(None)`: Settings is
/// open with nothing selected).
fn selected_key(cx: &mut TestAppContext) -> Option<Option<&'static str>> {
    cx.update(|cx| {
        let h = AppState::global(cx).read(cx).settings_window?;
        h.read(cx).ok().map(|v| v.selected_key())
    })
}

fn id_of(nodes: &[Value], role: &str, label: &str) -> String {
    nodes
        .iter()
        .find(|b| b["role"] == role && b["label"] == label)
        .unwrap_or_else(|| panic!("no {role} {label}"))["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[gpui::test]
fn edit_in_settings_uses_the_selected_shortcut_row(cx: &mut TestAppContext) {
    let s = setup(cx);
    run(&s, cx, "help.shortcuts", json!({}));
    let n = number(&s, cx);
    // Found by typing its id, then clicked.
    ok(call(
        &s,
        cx,
        "ui.key",
        json!({"window": n, "text": "window.mixer"}),
    ));
    let nodes = tree(&s, cx);
    let title = core_control::registry::find("window.mixer").unwrap().title;
    let row = id_of(&nodes, "row", &format!("Window \u{203a} {title}"));
    ok(call(
        &s,
        cx,
        "ui.click",
        json!({"window": n, "element": row}),
    ));
    ok(call(
        &s,
        cx,
        "ui.click",
        json!({"window": n, "element": id_of(&nodes, "button", EDIT)}),
    ));
    assert_eq!(selected_key(cx), Some(Some("window.mixer")));
}

#[gpui::test]
fn edit_in_settings_with_no_row_selected_opens_keys_alone(cx: &mut TestAppContext) {
    let s = setup(cx);
    run(&s, cx, "help.shortcuts", json!({}));
    let n = number(&s, cx);
    let nodes = tree(&s, cx);
    ok(call(
        &s,
        cx,
        "ui.click",
        json!({"window": n, "element": id_of(&nodes, "button", EDIT)}),
    ));
    assert_eq!(selected_key(cx), Some(None));
}

/// A test opener that only records the paths it is given (a test never
/// opens a real browser).
fn install_opener(cx: &mut TestAppContext) -> Rc<RefCell<Vec<PathBuf>>> {
    let opened = Rc::new(RefCell::new(Vec::new()));
    let seen = opened.clone();
    cx.update(|cx| {
        cx.set_global(Opener(Rc::new(move |path, _| {
            seen.borrow_mut().push(path.to_owned())
        })));
    });
    opened
}

#[gpui::test]
fn print_writes_the_sheet_and_opens_it(cx: &mut TestAppContext) {
    let s = setup(cx);
    let dir = tempfile::tempdir().unwrap();
    let opened = install_opener(cx);
    cx.update(|cx| cx.set_global(PrintDir(dir.path().to_owned())));
    cx.update(|cx| {
        AppState::global(cx).update(cx, |a, cx| {
            let mut prefs = std::mem::replace(&mut a.prefs, vizdaw_app::Prefs::in_memory());
            a.keys
                .record("window.mixer", "\u{2303}\u{2325}M", &mut prefs);
            a.prefs = prefs;
            cx.notify();
        });
        vizdaw_gpui::menus::rebind(cx);
    });
    run(&s, cx, "help.shortcuts", json!({}));
    let n = number(&s, cx);
    let nodes = tree(&s, cx);
    let button = nodes
        .iter()
        .find(|b| b["role"] == "button" && b["label"] == PRINT)
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    ok(call(
        &s,
        cx,
        "ui.click",
        json!({"window": n, "element": button}),
    ));
    let paths = opened.borrow().clone();
    assert_eq!(paths.len(), 1, "{paths:?}");
    assert_eq!(paths[0].parent().unwrap(), dir.path());
    assert_eq!(paths[0].extension().unwrap(), "html");
    let html = std::fs::read_to_string(&paths[0]).unwrap();
    assert!(html.contains("<title>VizDAW Keyboard Shortcuts</title>"));
    assert!(
        html.contains("\u{2303}\u{2325}M"),
        "the user's key is printed"
    );
    // The command does the same from the channel; a second sheet, a new file.
    run(&s, cx, "help.print_shortcuts", json!({}));
    let paths = opened.borrow().clone();
    assert_eq!(paths.len(), 2);
    assert_ne!(paths[0], paths[1]);
}

/// A key bound to Print Keyboard Shortcuts\u{2026} does what the button
/// does: it writes the sheet and opens it.
#[gpui::test]
fn a_bound_print_key_writes_the_sheet_and_opens_it(cx: &mut TestAppContext) {
    let _s = setup(cx);
    let dir = tempfile::tempdir().unwrap();
    let opened = install_opener(cx);
    cx.update(|cx| cx.set_global(PrintDir(dir.path().to_owned())));
    cx.update(|cx| {
        AppState::global(cx).update(cx, |a, cx| {
            let mut prefs = std::mem::replace(&mut a.prefs, vizdaw_app::Prefs::in_memory());
            // ⌃⌥K: no ⌘ twin. Off the Mac ⌘ folds to Ctrl, so ⌃⌥P would be
            // shadowed by the Plug-in Manager's ⌥⌘P and left off the sheet.
            a.keys
                .record("help.print_shortcuts", "\u{2303}\u{2325}K", &mut prefs);
            a.prefs = prefs;
            cx.notify();
        });
        vizdaw_gpui::menus::rebind(cx);
    });
    let keymap = cx.update(|cx| AppState::global(cx).read(cx).keys.keymap().clone());
    assert!(
        vizdaw_gpui::menus::bindings(&keymap)
            .iter()
            .any(|b| b.action().partial_eq(&vizdaw_gpui::menus::PrintShortcuts)),
        "the bound key delivers the print action"
    );
    cx.update(|cx| cx.dispatch_action(&vizdaw_gpui::menus::PrintShortcuts));
    cx.run_until_parked();
    let paths = opened.borrow().clone();
    assert_eq!(paths.len(), 1, "{paths:?}");
    assert_eq!(paths[0].parent().unwrap(), dir.path());
    let html = std::fs::read_to_string(&paths[0]).unwrap();
    assert!(
        html.contains("\u{2303}\u{2325}K"),
        "the bound key is printed"
    );
}

/// The URL of a Windows path: three slashes, the drive and forward
/// slashes, odd characters percent-encoded (same on every platform).
#[test]
fn file_url_has_the_windows_form() {
    let url = shortcuts_window::file_url(Path::new(
        "C:\\Users\\me\\AppData\\Local\\Temp\\vizdaw sheet #1.html",
    ));
    assert_eq!(
        url,
        "file:///C:/Users/me/AppData/Local/Temp/vizdaw%20sheet%20%231.html"
    );
}

#[gpui::test]
fn print_says_why_when_the_sheet_cannot_be_written(cx: &mut TestAppContext) {
    let s = setup(cx);
    let opened = install_opener(cx);
    cx.update(|cx| cx.set_global(PrintDir(PathBuf::from("/nonexistent/vizdaw-test-dir"))));
    let e = call(&s, cx, "command.run", json!({"id": "help.print_shortcuts"})).unwrap_err();
    assert_eq!(e.code, core_control::ErrorCode::Unavailable);
    assert!(e.message.contains("Could not write"), "{}", e.message);
    assert!(opened.borrow().is_empty());
}

#[test]
fn print_refused_for_co_producer() {
    use core_control::registry::{COMMANDS, Class};
    let spec = COMMANDS
        .iter()
        .find(|c| c.id == "help.print_shortcuts")
        .unwrap();
    assert_eq!(spec.class, Class::Refused);
}
