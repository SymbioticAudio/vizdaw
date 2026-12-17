//! The VizDAW Manual window (Help slice Task 7): Help › VizDAW Manual and
//! Help › Search… open one window per app, the page on the right at the
//! asked section, the search field over the page list (or the results
//! while it has text), keys from the live keymap. Help changes no song.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::Arc;

use core_control::ControlError;
use core_control::protocol::{RawRequest, RequestId};
use core_control::server::Call;
use gpui::{TestAppContext, VisualTestContext};
use serde_json::{Map, Value, json};
use vizdaw_app::DocumentStore;
use vizdaw_app::testing::{FakeSession, demo_fake};
use vizdaw_gpui::AppState;
use vizdaw_gpui::control::{self, CallSource};
use vizdaw_gpui::manual_window::{self, SEARCH, SHOW, TITLE};
use vizdaw_gpui::registry::{Does, Element};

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

/// The Manual windows `state.get windows` lists.
fn manual_rows(s: &FakeCalls, cx: &mut TestAppContext) -> Vec<Value> {
    let w = ok(call(s, cx, "state.get", json!({"target": "windows"})));
    w["windows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["kind"] == "manual")
        .cloned()
        .collect()
}

/// The Manual window's tree, through the channel.
fn tree(s: &FakeCalls, cx: &mut TestAppContext) -> Vec<Value> {
    let rows = manual_rows(s, cx);
    assert_eq!(rows.len(), 1, "{rows:?}");
    let t = ok(call(s, cx, "ui.tree", json!({"window": rows[0]["number"]})));
    t["nodes"].as_array().unwrap().clone()
}

/// The elements the Manual window drew, drawn afresh, with what each
/// control does.
fn drawn(cx: &mut TestAppContext) -> Vec<(Element, Option<Does>)> {
    let h = cx
        .update(|cx| manual_window::open_window(cx))
        .expect("the Manual is open");
    let mut vcx = VisualTestContext::from_window(h.into(), cx);
    vcx.update(|w, _| w.refresh());
    vcx.run_until_parked();
    h.read_with(cx, |v, _| {
        let r = v.registry().borrow();
        r.elements()
            .iter()
            .map(|e| (e.clone(), r.does(&e.path)))
            .collect()
    })
    .unwrap()
}

fn field(nodes: &[Value]) -> Value {
    nodes
        .iter()
        .find(|n| n["role"] == "textfield" && n["label"] == SEARCH)
        .cloned()
        .unwrap_or_else(|| panic!("no search field: {nodes:?}"))
}

#[gpui::test]
fn help_manual_opens_at_a_section(cx: &mut TestAppContext) {
    let s = setup(cx);
    let r = run(&s, cx, "help.manual", json!({"page": "mixer#sends"}));
    assert_eq!(r["command"], "help.manual");
    assert_eq!(r["doc"], Value::Null);
    let rows = manual_rows(&s, cx);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["title"], TITLE);
    assert_eq!(TITLE, "VizDAW Manual");
    let nodes = tree(&s, cx);
    assert!(
        nodes
            .iter()
            .any(|n| n["role"] == "heading" && n["label"] == "Sends"),
        "{nodes:?}"
    );
    // The page's title heads it; the field is empty, so the pages list.
    assert!(
        nodes
            .iter()
            .any(|n| n["role"] == "heading" && n["label"] == "The Mixer")
    );
    assert_eq!(field(&nodes)["value"], "");
    // The page shown is selected in the list.
    assert!(
        nodes
            .iter()
            .any(|n| n["role"] == "row" && n["label"] == "The Mixer" && n["selected"] == true),
        "{nodes:?}"
    );
    // The view is at the section: its heading at the page's top, the
    // page's title scrolled out of sight above.
    let y = |label: &str| {
        let n = nodes
            .iter()
            .find(|n| n["role"] == "heading" && n["label"] == label)
            .unwrap();
        n["frame"]["y"].as_f64().unwrap()
    };
    assert!((0.0..80.0).contains(&y("Sends")), "{}", y("Sends"));
    assert!(y("The Mixer") < 0.0, "{}", y("The Mixer"));
    let h = cx.update(|cx| manual_window::open_window(cx)).unwrap();
    let (page, anchor) = h
        .read_with(cx, |v, _| (v.model().page, v.model().anchor.clone()))
        .unwrap();
    assert_eq!((page, anchor.as_str()), ("mixer", "sends"));
}

#[gpui::test]
fn help_search_focuses_the_field_with_the_query(cx: &mut TestAppContext) {
    let s = setup(cx);
    run(&s, cx, "help.search", json!({"query": "split"}));
    let nodes = tree(&s, cx);
    let f = field(&nodes);
    assert_eq!(f["value"], "split", "{f}");
    assert_eq!(f["focused"], true, "{f}");
    // The results replace the page list; each offers Show ›, recorded as
    // running help.show.
    let els = drawn(cx);
    let rows: Vec<&Element> = els
        .iter()
        .map(|(e, _)| e)
        .filter(|e| e.role == "row" && e.label.contains(" \u{203a} "))
        .collect();
    assert!(!rows.is_empty(), "{els:?}");
    let h = cx.update(|cx| manual_window::open_window(cx)).unwrap();
    let hits = h.read_with(cx, |v, _| v.model().results.clone()).unwrap();
    assert_eq!(rows.len(), hits.len());
    for (row, hit) in rows.iter().zip(&hits) {
        assert_eq!(
            row.label,
            format!("{} \u{203a} {}", hit.page_title, hit.section)
        );
        let show = els
            .iter()
            .find(|(e, _)| e.role == "button" && e.label == SHOW && e.path.starts_with(&row.path));
        if hit.command.is_some() {
            let (_, does) = show.unwrap_or_else(|| panic!("no Show › in {row:?}"));
            assert_eq!(*does, Some(Does::Command("help.show")));
        } else {
            assert!(show.is_none(), "{row:?} has no command");
        }
    }
    assert!(hits.iter().any(|h| h.command.is_some()), "{hits:?}");
    // The first is selected.
    assert!(rows[0].selected);
}

#[gpui::test]
fn search_results_show_the_users_key(cx: &mut TestAppContext) {
    let s = setup(cx);
    let title = core_control::registry::find("window.mixer").unwrap().title;
    // Opened before the rebind: it must redraw when the keymap changes.
    run(&s, cx, "help.search", json!({"query": "mixer window"}));
    let keys = |cx: &mut TestAppContext| -> Vec<String> {
        drawn(cx)
            .into_iter()
            .filter(|(e, _)| e.role == "key" && e.label == title)
            .filter_map(|(e, _)| e.value)
            .collect()
    };
    let before = keys(cx);
    assert!(!before.is_empty());
    assert!(
        before.iter().all(|k| k == "\u{2325}\u{2318}M"),
        "{before:?}"
    );
    cx.update(|cx| {
        AppState::global(cx).update(cx, |a, cx| {
            let mut prefs = std::mem::replace(&mut a.prefs, vizdaw_app::Prefs::in_memory());
            a.keys
                .record("window.mixer", "\u{2303}\u{2325}M", &mut prefs);
            a.prefs = prefs;
            cx.notify();
        });
    });
    cx.run_until_parked();
    let h = cx.update(|cx| manual_window::open_window(cx)).unwrap();
    let shown: Vec<String> = h
        .read_with(cx, |v, _| {
            let r = v.registry().borrow();
            r.elements()
                .iter()
                .filter(|e| e.role == "key" && e.label == title)
                .filter_map(|e| e.value.clone())
                .collect()
        })
        .unwrap();
    // Redrawn by the keymap's change, without being asked.
    assert!(!shown.is_empty());
    assert!(shown.iter().all(|k| k == "\u{2303}\u{2325}M"), "{shown:?}");
    let after = keys(cx);
    assert!(after.iter().all(|k| k == "\u{2303}\u{2325}M"), "{after:?}");
}

#[gpui::test]
fn a_command_in_a_page_is_a_link_with_its_key(cx: &mut TestAppContext) {
    let s = setup(cx);
    run(&s, cx, "help.manual", json!({"page": "help"}));
    let els = drawn(cx);
    let chip = |id: &str| {
        let title = core_control::registry::find(id).unwrap().title;
        els.iter()
            .find(|(e, _)| e.role == "key" && e.label == title)
            .and_then(|(e, _)| e.value.clone())
    };
    assert_eq!(chip("help.search").as_deref(), Some("\u{21e7}\u{2318}/"));
    // A command with no key shows the dash.
    assert_eq!(chip("help.manual").as_deref(), Some("\u{2014}"));
    let title = core_control::registry::find("help.search").unwrap().title;
    let (_, does) = els
        .iter()
        .find(|(e, _)| e.role == "link" && e.label == title)
        .expect("the command's link");
    assert_eq!(*does, Some(Does::Command("help.show")));
}

#[gpui::test]
fn opening_twice_keeps_one_window(cx: &mut TestAppContext) {
    let s = setup(cx);
    run(&s, cx, "help.manual", json!({}));
    let first = cx.update(|cx| manual_window::open_window(cx)).unwrap();
    run(&s, cx, "help.search", json!({}));
    assert_eq!(manual_rows(&s, cx).len(), 1);
    assert_eq!(cx.update(|cx| manual_window::open_window(cx)), Some(first));
    let nodes = tree(&s, cx);
    assert_eq!(field(&nodes)["focused"], true);
    // Closed, the handle goes; opened again, a new one.
    first
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert_eq!(cx.update(|cx| manual_window::open_window(cx)), None);
    assert!(manual_rows(&s, cx).is_empty());
    run(&s, cx, "help.manual", json!({"page": "tracks"}));
    assert_eq!(manual_rows(&s, cx).len(), 1);
}

#[gpui::test]
fn return_opens_and_arrows_move(cx: &mut TestAppContext) {
    let s = setup(cx);
    run(&s, cx, "help.search", json!({"query": "sends"}));
    let rows = manual_rows(&s, cx);
    let number = rows[0]["number"].clone();
    let h = cx.update(|cx| manual_window::open_window(cx)).unwrap();
    for key in ["down", "up", "return"] {
        ok(call(
            &s,
            cx,
            "ui.key",
            json!({"window": number, "key": key}),
        ));
    }
    let (page, anchor, selected) = h
        .read_with(cx, |v, _| {
            let m = v.model();
            (m.page, m.anchor.clone(), m.selected)
        })
        .unwrap();
    assert_eq!((page, anchor.as_str(), selected), ("mixer", "sends", 0));
    ok(call(
        &s,
        cx,
        "ui.key",
        json!({"window": number, "key": "down"}),
    ));
    let selected = h.read_with(cx, |v, _| v.model().selected).unwrap();
    assert_eq!(selected, 1);
}

#[gpui::test]
fn help_changes_no_song(cx: &mut TestAppContext) {
    let s = setup(cx);
    ok(call(&s, cx, "app.new_demo", json!({})));
    let doc = |s: &FakeCalls, cx: &mut TestAppContext| {
        let d = ok(call(s, cx, "state.get", json!({"target": "document"})));
        (d["undo"].clone(), d["dirty"].clone())
    };
    let before = doc(&s, cx);
    run(&s, cx, "help.manual", json!({"page": "mixer#sends"}));
    run(&s, cx, "help.search", json!({"query": "split"}));
    run(&s, cx, "help.search", json!({"query": "mixer window"}));
    run(&s, cx, "help.manual", json!({}));
    run(&s, cx, "help.search", json!({}));
    assert_eq!(doc(&s, cx), before);
    assert_eq!(manual_rows(&s, cx).len(), 1);
}

#[gpui::test]
fn the_help_search_action_opens_the_manual_with_no_document(cx: &mut TestAppContext) {
    let _s = setup(cx);
    assert!(cx.update(|cx| manual_window::open_window(cx)).is_none());
    cx.update(|cx| cx.dispatch_action(&vizdaw_gpui::menus::OpenHelpSearch));
    cx.run_until_parked();
    let h = cx
        .update(|cx| manual_window::open_window(cx))
        .expect("the Manual opened");
    let mut vcx = VisualTestContext::from_window(h.into(), cx);
    // The same action from inside the Manual reuses it.
    vcx.dispatch_action(vizdaw_gpui::menus::OpenHelpSearch);
    vcx.run_until_parked();
    vcx.dispatch_action(vizdaw_gpui::menus::OpenManual);
    vcx.run_until_parked();
    assert_eq!(
        cx.update(|cx| manual_window::open_window(cx))
            .map(|w| w.window_id()),
        Some(h.window_id())
    );
    // Keyboard Shortcuts opens its own window, not the Manual.
    cx.update(|cx| cx.dispatch_action(&vizdaw_gpui::menus::OpenShortcuts));
    cx.run_until_parked();
    assert!(
        cx.update(|cx| vizdaw_gpui::shortcuts_window::open_window(cx))
            .is_some()
    );
    assert_eq!(
        cx.update(|cx| manual_window::open_window(cx))
            .map(|w| w.window_id()),
        Some(h.window_id())
    );
}

#[gpui::test]
fn the_delivered_help_search_key_reaches_the_manual(cx: &mut TestAppContext) {
    let s = setup(cx);
    cx.update(|cx| manual_window::open_manual(None, cx));
    cx.run_until_parked();
    let h = cx.update(|cx| manual_window::open_window(cx)).unwrap();
    let mut vcx = VisualTestContext::from_window(h.into(), cx);
    let key = if cfg!(target_os = "macos") {
        "cmd-?"
    } else {
        "ctrl-?"
    };
    vcx.simulate_keystrokes(key);
    vcx.run_until_parked();
    let f = field(&tree(&s, cx));
    assert_eq!(f["focused"], true, "{f}");
}
