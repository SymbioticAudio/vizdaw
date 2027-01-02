//! The control channel in the GPUI app: slices 1 and 2's commands answered
//! through the pump, with the scripted session; and one real socket.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use core_control::protocol::{RawRequest, RequestId};
use core_control::server::{Call, Config, Server};
use core_control::{ControlError, ErrorCode};
use gpui::TestAppContext;
use serde_json::{Map, Value, json};
use vizdaw_app::DocumentStore;
use vizdaw_app::testing::{FakeSession, demo_fake, lane_row, mixer_fake, modes_of};
use vizdaw_ffi::VizError;
use vizdaw_ffi::snapshot::DocSnapshot;
use vizdaw_gpui::AppState;
use vizdaw_gpui::control::{self, CallSource, MAX_CALLS_PER_TICK};

/// An absolute path: on Windows a drive letter in front, so the checks
/// that want an absolute path accept it.
#[cfg(windows)]
macro_rules! abs {
    ($p:literal) => {
        concat!("C:", $p)
    };
}
#[cfg(not(windows))]
macro_rules! abs {
    ($p:literal) => {
        $p
    };
}

/// Calls queued by the test; replies kept in order.
#[derive(Default)]
struct FakeCalls {
    queue: RefCell<VecDeque<Call>>,
    replies: RefCell<Vec<(u64, Result<Value, ControlError>)>>,
    next: RefCell<u64>,
    /// Where a screenshot without `path` goes.
    shots: RefCell<Option<std::path::PathBuf>>,
    /// Calls whose client left.
    left: RefCell<Vec<u64>>,
}

impl FakeCalls {
    fn push(&self, cmd: &str, params: Value) -> u64 {
        self.try_push(cmd, params).expect("a valid request")
    }

    /// Queues the call, or answers the server's own refusal (it validates
    /// a request against the registry before the app sees it).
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

    fn screenshot_path(&self) -> Option<std::path::PathBuf> {
        self.shots.borrow().clone()
    }

    fn is_waiting(&self, token: u64) -> bool {
        !self.left.borrow().contains(&token)
    }
}

struct Setup {
    fake: Arc<FakeSession>,
    calls: FakeCalls,
}

/// The app installed over `fake` (the demo's session); no window yet.
fn setup(cx: &mut TestAppContext, fake: FakeSession) -> Setup {
    let fake = Arc::new(fake);
    let shared = fake.clone();
    let store = DocumentStore::new(
        Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
        Box::new(move || Ok(shared.clone())),
        Box::new(|path| {
            if path.contains("Missing") {
                Err(VizError::Io {
                    message: "no such project".into(),
                })
            } else {
                Ok(Arc::new(demo_fake()))
            }
        }),
    );
    cx.update(|cx| {
        vizdaw_gpui::install(store, cx);
    });
    Setup {
        fake,
        calls: FakeCalls::default(),
    }
}

/// Sends one call through the pump and answers its reply.
fn call(
    s: &Setup,
    cx: &mut TestAppContext,
    cmd: &str,
    params: Value,
) -> Result<Value, ControlError> {
    let token = s.calls.try_push(cmd, params)?;
    cx.update(|cx| control::pump(&s.calls, cx));
    cx.run_until_parked();
    s.calls.reply_to(token).expect("the call was answered")
}

fn ok(r: Result<Value, ControlError>) -> Value {
    r.unwrap_or_else(|e| panic!("call failed: {e:?}"))
}

fn documents(cx: &mut TestAppContext) -> usize {
    cx.update(|cx| AppState::global(cx).read(cx).store.count())
}

#[gpui::test]
fn new_demo_then_play_reports_playing(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    let opened = ok(call(&s, cx, "app.new_demo", json!({})));
    let window = opened["window"].as_i64().expect("a window number");
    let doc = opened["doc"].as_str().expect("a doc").to_owned();

    let before = ok(call(&s, cx, "state.get", json!({"target": "transport"})));
    assert_eq!(before["playing"], false);
    assert_eq!(before["doc"], doc.as_str());

    let ran = ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "transport.play_stop"}),
    ));
    assert_eq!(ran["command"], "transport.play_stop");
    assert_eq!(ran["window"], window);
    assert_eq!(s.fake.count("play(3)"), 1);

    let after = ok(call(
        &s,
        cx,
        "state.get",
        json!({"target": "transport", "window": window}),
    ));
    assert_eq!(after["playing"], true);
    assert_eq!(after["seq"], 3);
    for field in [
        "tick",
        "position",
        "seconds",
        "sample_rate",
        "device",
        "faults",
        "report",
    ] {
        assert!(after.get(field).is_some(), "no {field} in {after}");
    }

    // S: stop and return to where playing started.
    ok(call(&s, cx, "command.run", json!({"id": "transport.stop"})));
    assert_eq!(s.fake.count("stop"), 1);
    assert_eq!(s.fake.count("locate(0)"), 1);
    let stopped = ok(call(&s, cx, "state.get", json!({"target": "transport"})));
    assert_eq!(stopped["playing"], false);
}

#[gpui::test]
fn quit_with_unsaved_changes_answers_unsaved_changes(cx: &mut TestAppContext) {
    let fake = demo_fake();
    fake.set_dirty(true);
    let s = setup(cx, fake);
    ok(call(&s, cx, "app.new_demo", json!({})));

    let refused = call(&s, cx, "app.quit", json!({})).expect_err("refused");
    assert_eq!(refused.code, ErrorCode::UnsavedChanges);
    assert!(
        refused.message.contains("\u{201c}Untitled\u{201d}"),
        "the message names the song: {}",
        refused.message
    );
    // Still running: nothing closed, and nobody was asked.
    assert_eq!(s.fake.count("close"), 0);
    assert_eq!(documents(cx), 1);
    assert_eq!(cx.windows().len(), 1);
    assert!(!cx.has_pending_prompt());
    // An explicit `discard: false` is the same refusal.
    let again = call(&s, cx, "app.quit", json!({"discard": false}));
    assert_eq!(again.unwrap_err().code, ErrorCode::UnsavedChanges);
    assert!(!cx.has_pending_prompt());
    assert_eq!(s.fake.count("close"), 0);
}

#[gpui::test]
fn quit_with_discard_quits(cx: &mut TestAppContext) {
    let fake = demo_fake();
    fake.set_dirty(true);
    let s = setup(cx, fake);
    ok(call(&s, cx, "app.new_demo", json!({})));

    let quitting = ok(call(&s, cx, "app.quit", json!({"discard": true})));
    assert_eq!(quitting, json!({"quitting": true}));
    // Quit ran without asking: the session closed, no document is left.
    assert_eq!(s.fake.count("close"), 1);
    assert_eq!(s.fake.count("save"), 0);
    assert_eq!(documents(cx), 0);
}

#[gpui::test]
fn quit_without_unsaved_changes_quits(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    let quitting = ok(call(&s, cx, "app.quit", json!({})));
    assert_eq!(quitting, json!({"quitting": true}));
    assert_eq!(s.fake.count("close"), 1);
    assert_eq!(documents(cx), 0);
}

#[gpui::test]
fn save_as_then_state_windows_names_the_file(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    let opened = ok(call(&s, cx, "app.new_demo", json!({})));

    // Untitled: Save needs a path (the Save dialog), and nothing is written.
    let save = call(&s, cx, "command.run", json!({"id": "file.save"})).unwrap_err();
    assert_eq!(save.code, ErrorCode::DialogRequired);
    assert_eq!(save.dialog.as_deref(), Some("Save"));
    assert_eq!(s.fake.count("save"), 0);

    let ran = ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "file.save_as", "params": {"path": abs!("/tmp/songs/Tune.vizdaw")}}),
    ));
    assert_eq!(ran["command"], "file.save_as");
    // Windows may spell the path with backslashes.
    let saved = format!("save_as({})", abs!("/tmp/songs/Tune.vizdaw"));
    let saves = s
        .fake
        .calls()
        .iter()
        .filter(|c| c.replace('\\', "/") == saved)
        .count();
    assert_eq!(saves, 1);

    let state = ok(call(&s, cx, "state.get", json!({"target": "windows"})));
    let windows = state["windows"].as_array().expect("windows");
    assert_eq!(windows.len(), 1);
    let w = &windows[0];
    assert_eq!(w["title"], "Tune");
    assert_eq!(w["kind"], "document");
    assert_eq!(w["doc"], opened["doc"]);
    assert_eq!(w["number"], opened["window"]);
    for field in ["key", "main", "visible", "frame"] {
        assert!(w.get(field).is_some(), "no {field} in {w}");
    }
    assert!(state["alerts"].is_array());

    // Saved: Save now saves in place.
    ok(call(&s, cx, "command.run", json!({"id": "file.save"})));
    assert_eq!(s.fake.count("save"), 1);
}

#[gpui::test]
fn ui_tree_and_click_press_play(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    let opened = ok(call(&s, cx, "app.new_demo", json!({})));
    let tree = ok(call(&s, cx, "ui.tree", json!({})));
    assert_eq!(tree["window"], opened["window"]);
    let play = tree["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["role"] == "button" && n["label"] == "Play")
        .unwrap_or_else(|| panic!("no Play in {tree}"))["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let clicked = ok(call(&s, cx, "ui.click", json!({"element": play})));
    assert_eq!(clicked["window"], opened["window"]);
    assert_eq!(s.fake.count("play(3)"), 1);
    // The button now reads Stop: the old ID names nothing.
    let gone = call(&s, cx, "ui.click", json!({"element": play})).unwrap_err();
    assert_eq!(gone.code, ErrorCode::NoElement);
    // A point is clicked as the mouse would there.
    let point = ok(call(&s, cx, "ui.click", json!({"point": {"x": 1, "y": 1}})));
    assert_eq!(point["events"], 2);
    assert_eq!(
        (point["x"].as_f64(), point["y"].as_f64()),
        (Some(1.), Some(1.))
    );
}

/// A press at `from`, the moves and a release at `to`: 16 moves unless
/// `steps` says so. Both ends are found before anything is pressed.
#[gpui::test]
fn a_drag_moves_in_steps(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    let opened = ok(call(&s, cx, "app.new_demo", json!({})));
    let r = ok(call(
        &s,
        cx,
        "ui.drag",
        json!({"from": {"x": 1, "y": 1}, "to": {"x": 3, "y": 2}}),
    ));
    assert_eq!(
        r,
        json!({"window": opened["window"], "events": 18, "x": 3.0, "y": 2.0})
    );

    // Pressed on Play, released off it: no click.
    let play = node_id(&s, cx, "button", "Play");
    let r = ok(call(
        &s,
        cx,
        "ui.drag",
        json!({"from": play, "to": {"x": 1, "y": 1}}),
    ));
    assert_eq!(r["events"], 18);
    assert_eq!((r["x"].as_f64(), r["y"].as_f64()), (Some(1.), Some(1.)));
    assert_eq!(s.fake.count("play(3)"), 0);

    // An end that names nothing, either one: nothing is pressed. The other
    // end is Play, which a press and a release there would click.
    let gone = format!("{}:00000000", play.split(':').next().unwrap());
    assert_ne!(gone, play);
    let calls = s.fake.calls().len();
    for (from, to) in [(&gone, &play), (&play, &gone)] {
        let e = call(&s, cx, "ui.drag", json!({"from": from, "to": to})).unwrap_err();
        assert_eq!(e.code, ErrorCode::NoElement);
    }
    assert_eq!(s.fake.calls().len(), calls, "nothing was pressed");
    // A press left behind by the second would make this release a click.
    let tree = ok(call(&s, cx, "ui.tree", json!({})));
    let f = &node(&tree, "button", "Play")["frame"];
    let mid = |at: &str, size: &str| f[at].as_f64().unwrap() + f[size].as_f64().unwrap() / 2.;
    let at = gpui::point(
        gpui::px(mid("x", "width") as f32),
        gpui::px(mid("y", "height") as f32),
    );
    let window = cx.update(|cx| cx.windows()[0]);
    let mut vcx = gpui::VisualTestContext::from_window(window, cx);
    vcx.simulate_mouse_up(at, gpui::MouseButton::Left, gpui::Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(s.fake.count("play(3)"), 0);

    // On Play all the way, it is a click.
    ok(call(&s, cx, "ui.drag", json!({"from": play, "to": play})));
    assert_eq!(s.fake.count("play(3)"), 1);

    for steps in [0, 201] {
        let e = call(
            &s,
            cx,
            "ui.drag",
            json!({"from": {"x": 1, "y": 1}, "to": {"x": 2, "y": 2}, "steps": steps}),
        )
        .unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidParams, "{steps} steps");
    }
}

/// A drag on a control that answers a channel click its own way (Add
/// Track's menu would track modally) answers the same.
#[gpui::test]
fn a_channel_drag_is_a_channel_click(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    let add = node_id(&s, cx, "button", "Add Track");
    ok(call(&s, cx, "ui.drag", json!({"from": add, "to": add})));
    let e = ok(call(&s, cx, "state.get", json!({"target": "editor"})));
    assert_eq!(
        e["status"],
        vizdaw_gpui::track_headers::ADD_TRACK_ON_CHANNEL
    );
    assert!(!control::is_channel_click(), "over with the drag");
}

/// The track names of `state.get document`, in order.
fn lane_names(doc: &Value) -> Vec<String> {
    doc["lanes"]
        .as_array()
        .expect("lanes")
        .iter()
        .map(|l| l["name"].as_str().unwrap().to_owned())
        .collect()
}

/// The fake's snapshot as the next edit leaves it: edited, with `undo`.
fn edited(f: &FakeSession, undo: &str) -> DocSnapshot {
    let mut n = f.snap();
    n.version += 1;
    n.dirty = true;
    n.undo_label = Some(undo.into());
    n
}

#[gpui::test]
fn state_get_document_matches_the_swift_fields(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    let opened = ok(call(&s, cx, "app.new_demo", json!({})));
    let d = ok(call(&s, cx, "state.get", json!({"target": "document"})));
    for key in [
        "doc",
        "title",
        "path",
        "dirty",
        "version",
        "undo",
        "redo",
        "selected_seq",
        "sequences",
        "lanes",
        "markers",
        "destinations",
        "warnings",
        "edit_notes",
        "alert",
    ] {
        assert!(d.get(key).is_some(), "no {key} in {d}");
    }
    assert_eq!(d["doc"], opened["doc"]);
    assert_eq!(d["title"], "Untitled");
    assert_eq!(d["path"], Value::Null);
    assert_eq!(d["dirty"], false);
    assert_eq!(d["selected_seq"], 3);
    assert_eq!(d["sequences"].as_array().unwrap().len(), 3);
    assert_eq!(d["sequences"][2]["name"], "Song");
    assert_eq!(lane_names(&d), ["Groove", "Chords"]);
    assert_eq!(d["lanes"][0]["kind"], "midi");
    assert_eq!(d["markers"], json!([]));
    assert_eq!(d["destinations"], json!([]));
    assert_eq!(d["alert"], Value::Null);
    // By window number too.
    let by_window = ok(call(
        &s,
        cx,
        "state.get",
        json!({"target": "document", "window": opened["window"]}),
    ));
    assert_eq!(by_window, d);

    // `state.get editor`: the Swift fields this slice has.
    let e = ok(call(&s, cx, "state.get", json!({"target": "editor"})));
    assert_eq!(
        e,
        json!({
            "doc": opened["doc"], "detail": null, "windows": [], "tool": "arrow",
            "snap": {"enabled": true, "division": "quarter"}, "exact_mode": false,
            "gesture": false, "status": null, "step": null,
            "transport": {
                "locators": [null, null, null, null, null, null, null, null, null, null], "punch_in": 0, "punch_out": 4 * BAR,
                "punch": false, "overdub": true,
            },
        })
    );
    // Swift's keys, no more and no fewer.
    let keys: Vec<&str> = e.as_object().unwrap().keys().map(String::as_str).collect();
    let mut keys = keys;
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "detail",
            "doc",
            "exact_mode",
            "gesture",
            "snap",
            "status",
            "step",
            "tool",
            "transport",
            "windows"
        ]
    );
}

#[gpui::test]
fn a_track_edit_marks_the_document_dirty(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    s.fake.bump(edited(&s.fake, "New MIDI Track"));
    ok(call(&s, cx, "command.run", json!({"id": "track.new_midi"})));

    let d = ok(call(&s, cx, "state.get", json!({"target": "document"})));
    assert_eq!(d["dirty"], true);
    assert_eq!(lane_names(&d).len(), 3);
    let w = ok(call(&s, cx, "state.get", json!({"target": "windows"})));
    let title = w["windows"][0]["title"].as_str().unwrap();
    assert!(title.ends_with("\u{2014} Edited"), "{title}");
    // The MIDI track has no destination: the status says so.
    let e = ok(call(&s, cx, "state.get", json!({"target": "editor"})));
    assert!(
        e["status"]
            .as_str()
            .unwrap()
            .contains("No external MIDI destination"),
        "{e}"
    );
    // The close and quit guards read it live.
    let quit = call(&s, cx, "app.quit", json!({})).unwrap_err();
    assert_eq!(quit.code, ErrorCode::UnsavedChanges);
}

#[gpui::test]
fn track_commands_answer_with_the_undo_label(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    let opened = ok(call(&s, cx, "app.new_demo", json!({})));

    s.fake.bump(edited(&s.fake, "Rename Track"));
    let ran = ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "track.rename", "params": {"lane": 31, "name": "Keys"}}),
    ));
    assert_eq!(
        ran,
        json!({
            "command": "track.rename",
            "doc": opened["doc"],
            "window": opened["window"],
            "undo": "Rename Track",
            "status": null,
        })
    );
    let d = ok(call(&s, cx, "state.get", json!({"target": "document"})));
    assert_eq!(lane_names(&d), ["Groove", "Keys"]);
    assert_eq!(d["undo"], "Rename Track");

    // Undo through the channel: the label it leaves.
    let mut back = s.fake.snap();
    back.version += 1;
    back.undo_label = None;
    back.redo_label = Some("Rename Track".into());
    s.fake.bump(back);
    let undone = ok(call(&s, cx, "command.run", json!({"id": "edit.undo"})));
    assert_eq!(undone["command"], "edit.undo");
    assert_eq!(undone["undo"], Value::Null);
    assert_eq!(s.fake.count("undo"), 1);
    // Nothing left to undo: refused, not run.
    let e = call(&s, cx, "command.run", json!({"id": "edit.undo"})).unwrap_err();
    assert_eq!(e.code, ErrorCode::Unavailable);
    assert_eq!(s.fake.count("undo"), 1);
    let redone = ok(call(&s, cx, "command.run", json!({"id": "edit.redo"})));
    assert_eq!(redone["command"], "edit.redo");
    assert_eq!(s.fake.count("redo"), 1);

    // A command's status is its own: an earlier one's does not linger.
    ok(call(&s, cx, "command.run", json!({"id": "track.new_midi"})));
    let after = ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "track.duplicate", "params": {"lane": 30}}),
    ));
    assert_eq!(after["status"], Value::Null, "{after}");
}

/// Gap slice Task 10: the sequence adds run on the channel through the
/// Sequences pane's paths.
#[gpui::test]
fn sequence_adds_run_on_the_channel(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    let seq = s.fake.snap().sequences[0].id;
    ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "sequence.duplicate", "params": {"seq": seq}}),
    ));
    assert_eq!(
        s.fake.edits(),
        [vizdaw_ffi::edit::EditCommand::Sequence {
            edit: vizdaw_ffi::edit::SequenceEdit::Duplicate { seq }
        }]
    );
    ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "sequence.new", "params": {"name": "Verse", "template": "same_tracks", "from": seq}}),
    ));
    assert_eq!(
        s.fake.templates(),
        [(
            "Verse".to_string(),
            vizdaw_ffi::SequenceTemplate::SameLanesAs { seq }
        )]
    );
    let e = call(
        &s,
        cx,
        "command.run",
        json!({"id": "sequence.new", "params": {"name": "Verse", "template": "same_tracks"}}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidParams, "{}", e.message);
    assert_eq!(s.fake.templates().len(), 1);
    // A keyboard slot the live keymap holds is refused before any call, in
    // the Key Slot sheet's words.
    let calls = s.fake.calls().len();
    let e = call(
        &s,
        cx,
        "command.run",
        json!({"id": "sequence.set_key_slot", "params": {"seq": seq, "key": "3"}}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::Failed);
    assert_eq!(
        e.message,
        "3 is the key of \u{201C}Go to Locator 3\u{201D}."
    );
    assert_eq!(s.fake.calls().len(), calls, "{:?}", s.fake.calls());
}

#[gpui::test]
fn hostile_track_params_keep_the_list(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    let before = ok(call(&s, cx, "state.get", json!({"target": "document"})));
    let calls = s.fake.calls().len();
    for (id, params, want) in [
        (
            "track.new_audio",
            json!({"seq": -1}),
            ErrorCode::InvalidParams,
        ),
        (
            "track.new_audio",
            json!({"seq": i64::MIN}),
            ErrorCode::InvalidParams,
        ),
        (
            "track.new_audio",
            json!({"seq": u64::MAX}),
            ErrorCode::InvalidParams,
        ),
        (
            "track.new_audio",
            json!({"seq": "3"}),
            ErrorCode::InvalidParams,
        ),
        ("track.new_audio", json!({"seq": 99}), ErrorCode::Failed),
        ("track.new_midi", json!({"after": 99}), ErrorCode::Failed),
        (
            "track.new_midi",
            json!({"bogus": 1}),
            ErrorCode::InvalidParams,
        ),
        ("track.duplicate", json!({"lane": 99}), ErrorCode::Failed),
        (
            "track.duplicate",
            json!({"lane": -1}),
            ErrorCode::InvalidParams,
        ),
        ("track.delete", json!({"lane": 99}), ErrorCode::Failed),
        ("track.delete", json!({"seq": 99}), ErrorCode::Failed),
        (
            "track.rename",
            json!({"lane": 31}),
            ErrorCode::DialogRequired,
        ),
        (
            "track.rename",
            json!({"lane": 99, "name": "x"}),
            ErrorCode::Failed,
        ),
        (
            "track.rename",
            json!({"lane": 31, "name": 5}),
            ErrorCode::InvalidParams,
        ),
    ] {
        let e = call(&s, cx, "command.run", json!({"id": id, "params": params})).unwrap_err();
        assert_eq!(e.code, want, "{id} {params}");
    }
    assert_eq!(s.fake.calls().len(), calls, "no session call was made");
    // A blank name reaches the core, which refuses it.
    s.fake.set_edit_error(Some(VizError::Model {
        message: "A track name cannot be blank.".into(),
    }));
    let e = call(
        &s,
        cx,
        "command.run",
        json!({"id": "track.rename", "params": {"lane": 31, "name": "  "}}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::Failed);
    let after = ok(call(&s, cx, "state.get", json!({"target": "document"})));
    assert_eq!(after["lanes"], before["lanes"]);
    assert_eq!(after["version"], before["version"]);
    assert!(s.fake.edits().is_empty());
}

#[gpui::test]
fn file_close_never_prompts(cx: &mut TestAppContext) {
    let fake = demo_fake();
    fake.set_dirty(true);
    let s = setup(cx, fake);
    let opened = ok(call(&s, cx, "app.new_demo", json!({})));
    let ran = ok(call(&s, cx, "command.run", json!({"id": "file.close"})));
    assert_eq!(ran["command"], "file.close");
    assert_eq!(ran["doc"], opened["doc"]);
    assert_eq!(ran["window"], opened["window"]);
    // Gone at once, unsaved, and nobody was asked.
    assert!(!cx.has_pending_prompt());
    assert_eq!(s.fake.count("close"), 1);
    assert_eq!(s.fake.count("save"), 0);
    assert_eq!(documents(cx), 0);
    assert!(cx.windows().is_empty());
    let w = ok(call(&s, cx, "state.get", json!({"target": "windows"})));
    assert_eq!(w["windows"], json!([]));
}

#[gpui::test]
fn file_new_opens_an_empty_window(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    // No document needed first.
    let made = ok(call(&s, cx, "command.run", json!({"id": "file.new"})));
    assert_eq!(made["command"], "file.new");
    let window = made["window"].as_i64().expect("a window number");
    let doc = made["doc"].as_str().expect("a doc").to_owned();
    assert_eq!(documents(cx), 1);
    let w = ok(call(&s, cx, "state.get", json!({"target": "windows"})));
    assert_eq!(w["windows"][0]["number"], window);
    assert_eq!(w["windows"][0]["doc"], doc.as_str());
    let d = ok(call(
        &s,
        cx,
        "state.get",
        json!({"target": "document", "window": window}),
    ));
    assert_eq!(d["sequences"], json!([]));
    assert_eq!(d["lanes"], json!([]));
    assert_eq!(d["selected_seq"], Value::Null);
    // A second one is another window; the demo's session was never made.
    let again = ok(call(&s, cx, "command.run", json!({"id": "file.new"})));
    assert_ne!(again["window"], made["window"]);
    assert_eq!(documents(cx), 2);
    assert!(s.fake.calls().is_empty());
}

#[gpui::test]
fn no_document_answers_no_document(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    let e = call(&s, cx, "state.get", json!({"target": "transport"})).unwrap_err();
    assert_eq!(e.code, ErrorCode::NoDocument);
    let e = call(
        &s,
        cx,
        "state.get",
        json!({"target": "transport", "window": 999}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::NoWindow);
    // `state.get windows` needs none.
    let w = ok(call(&s, cx, "state.get", json!({"target": "windows"})));
    assert_eq!(w["windows"], json!([]));
}

#[gpui::test]
fn app_open_opens_and_refuses(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    let opened = ok(call(
        &s,
        cx,
        "app.open",
        json!({"path": abs!("/tmp/x/Other.vizdaw")}),
    ));
    assert!(opened["window"].is_i64());
    assert!(opened["doc"].is_string());
    assert_eq!(documents(cx), 1);
    // A project that cannot be read: the alert is the call's failure.
    let e = call(
        &s,
        cx,
        "app.open",
        json!({"path": abs!("/tmp/x/Missing.vizdaw")}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::Failed);
    assert!(e.message.contains("no such project"), "{}", e.message);
    // Taken, not left showing.
    let alert = cx.update(|cx| AppState::global(cx).read(cx).store.alert().cloned());
    assert_eq!(alert, None);
}

#[gpui::test]
fn pump_handles_at_most_16_calls_per_tick(cx: &mut TestAppContext) {
    assert_eq!(MAX_CALLS_PER_TICK, 16);
    let s = setup(cx, demo_fake());
    for _ in 0..20 {
        s.calls.push("state.get", json!({"target": "windows"}));
    }
    let first = cx.update(|cx| control::pump(&s.calls, cx));
    assert_eq!(first.handled, 16);
    assert_eq!(s.calls.replies.borrow().len(), 16);
    assert_eq!(s.calls.queue.borrow().len(), 4);
    let second = cx.update(|cx| control::pump(&s.calls, cx));
    assert_eq!(second.handled, 4);
    assert_eq!(s.calls.replies.borrow().len(), 20);
    let idle = cx.update(|cx| control::pump(&s.calls, cx));
    assert_eq!(idle.handled, 0);
}

#[gpui::test]
fn a_real_socket_is_answered_by_the_pump(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    let dir = tempfile::Builder::new()
        .prefix("vzg")
        .tempdir_in(if cfg!(windows) {
            std::env::temp_dir()
        } else {
            "/tmp".into()
        })
        .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let path = dir.path().join("ctl").join("s.sock");
    let server = Server::start(&path, Config::default()).expect("the server starts");
    let client_path = path.clone();
    let client = std::thread::spawn(move || {
        let mut c = core_control::client::Client::connect(&client_path).unwrap();
        let demo = c
            .call("app.new_demo", json!({}), Duration::from_secs(20))
            .unwrap();
        let windows = c
            .call(
                "state.get",
                json!({"target": "windows"}),
                Duration::from_secs(20),
            )
            .unwrap();
        (demo, windows)
    });
    let deadline = Instant::now() + Duration::from_secs(20);
    while !client.is_finished() {
        assert!(Instant::now() < deadline, "the client was never answered");
        cx.update(|cx| control::pump(&server, cx));
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    let (demo, windows) = client.join().unwrap();
    assert!(demo["window"].is_i64(), "{demo}");
    assert_eq!(windows["windows"][0]["number"], demo["window"]);
    assert_eq!(s.fake.count("close"), 0);
}

#[test]
fn launch_arguments_take_the_socket_and_ignore_the_rest() {
    let cwd = std::path::Path::new("/home/me");
    let args = [
        "-ApplePersistenceIgnoreState",
        "YES",
        "--control",
        "/tmp/x/s.sock",
        "--no-scan",
        "--demo",
    ]
    .map(String::from);
    let o = control::LaunchOptions::parse(args, None, cwd);
    assert!(o.no_scan);
    assert_eq!(
        o.control.as_deref(),
        Some(std::path::Path::new("/tmp/x/s.sock"))
    );
    assert!(o.demo);
    assert!(o.files.is_empty());
    // The environment names the socket when `--control` does not.
    let o =
        control::LaunchOptions::parse(["--no-scan".to_owned()], Some("/tmp/y.sock".into()), cwd);
    assert_eq!(
        o.control.as_deref(),
        Some(std::path::Path::new("/tmp/y.sock"))
    );
    let o = control::LaunchOptions::parse(
        ["--control".to_owned(), "/tmp/a.sock".to_owned()],
        Some("/tmp/b.sock".into()),
        cwd,
    );
    assert_eq!(
        o.control.as_deref(),
        Some(std::path::Path::new("/tmp/a.sock"))
    );
    assert!(!o.demo);
}

#[test]
fn launch_arguments_take_the_files() {
    let parse = |args: &[&str]| {
        control::LaunchOptions::parse(
            args.iter().map(|a| a.to_string()),
            None,
            std::path::Path::new("/home/me"),
        )
    };
    let files = |names: &[&str]| -> Vec<std::path::PathBuf> {
        names.iter().map(std::path::PathBuf::from).collect()
    };
    let o = parse(&["--demo", "/x/a.mid"]);
    assert!(o.demo);
    assert_eq!(o.files, files(&["/x/a.mid"]));
    // An option's own argument is never a file.
    let o = parse(&["--control", "/x/b.mid", "Song.vizdaw"]);
    assert_eq!(o.control.as_deref(), Some(std::path::Path::new("/x/b.mid")));
    assert_eq!(o.files, files(&["/home/me/Song.vizdaw"]));
    let o = parse(&[
        "-ApplePersistenceIgnoreState",
        "/x/c.mid",
        "-d.mid",
        "e.txt",
    ]);
    assert_eq!(o.files, files(&[]));
}

#[gpui::test]
fn a_channel_click_on_more_names_the_bar_command(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    let window = cx.update(|cx| {
        AppState::global(cx).read(cx).windows()[0]
            .document_window()
            .unwrap()
    });
    cx.simulate_window_resize(window.into(), gpui::size(gpui::px(600.), gpui::px(640.)));
    cx.run_until_parked();
    let tree = ok(call(&s, cx, "ui.tree", json!({})));
    let node = |label: &str| {
        tree["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["label"] == label)
            .cloned()
    };
    let more = node("More Transport Items").unwrap_or_else(|| panic!("no » in {tree}"))["id"]
        .as_str()
        .unwrap()
        .to_owned();
    ok(call(&s, cx, "ui.click", json!({"element": more})));
    let status = cx.update(|cx| {
        let s = AppState::global(cx).read(cx);
        let doc = s.windows()[0].doc;
        s.store.document(doc).unwrap().status().map(String::from)
    });
    assert_eq!(
        status.as_deref(),
        Some("The \u{bb} menu does not open for the control channel; use ui.set_transport_bar.")
    );
    // The menu stays shut.
    let tree = ok(call(&s, cx, "ui.tree", json!({})));
    assert!(
        !tree["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["role"] == "menuitem" && n["label"] == "Position Field")
    );
}

/// Click's ⌄ under the channel (slice 8b Task 5): its menu would track
/// modally, so the status names the commands and no menu opens.
#[gpui::test]
fn a_channel_click_on_click_options_names_the_commands(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "ui.set_transport_bar", "params": {"items": "cluster,click"}}),
    ));
    // The session has said: the ⌄ is enabled.
    ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "transport.click", "params": {"on": true}}),
    ));
    let tree = ok(call(&s, cx, "ui.tree", json!({})));
    let node = |label: &str| {
        tree["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["label"] == label)
            .cloned()
    };
    let options = node("Click Options").unwrap_or_else(|| panic!("no Click Options in {tree}"));
    assert_eq!(options["enabled"], true, "{options}");
    ok(call(
        &s,
        cx,
        "ui.click",
        json!({"element": options["id"].as_str().unwrap()}),
    ));
    let status = cx.update(|cx| {
        let s = AppState::global(cx).read(cx);
        let doc = s.windows()[0].doc;
        s.store.document(doc).unwrap().status().map(String::from)
    });
    assert_eq!(
        status.as_deref(),
        Some(
            "Click's menu does not open for the control channel; use \
             transport.set_click_level or transport.set_click_mode."
        )
    );
    let tree = ok(call(&s, cx, "ui.tree", json!({})));
    assert!(
        !tree["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["role"] == "menuitem" && n["label"] == "Level"),
        "{tree}"
    );
}

// ---- Slice 3: wait, keys, modifier clicks, screenshots, transport ----

/// One bar of 4/4, in ticks.
const BAR: i64 = 61_440;

/// One pump tick, then the app settles.
fn tick(s: &Setup, cx: &mut TestAppContext) -> control::Tick {
    let t = cx.update(|cx| control::pump(&s.calls, cx));
    cx.run_until_parked();
    t
}

/// The node of `tree` with `role` and `label`.
fn node(tree: &Value, role: &str, label: &str) -> Value {
    tree["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["role"] == role && n["label"] == label)
        .cloned()
        .unwrap_or_else(|| panic!("no {role} {label:?} in {tree}"))
}

fn node_id(s: &Setup, cx: &mut TestAppContext, role: &str, label: &str) -> String {
    let tree = ok(call(s, cx, "ui.tree", json!({})));
    node(&tree, role, label)["id"].as_str().unwrap().to_owned()
}

fn tick_now(s: &Setup, cx: &mut TestAppContext) -> i64 {
    ok(call(s, cx, "state.get", json!({"target": "transport"})))["tick"]
        .as_i64()
        .unwrap()
}

#[gpui::test]
fn wait_playing_answers_when_play_starts(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    let opened = ok(call(&s, cx, "app.new_demo", json!({})));
    let token = s.calls.push("wait", json!({"condition": "playing"}));
    tick(&s, cx);
    assert!(s.calls.reply_to(token).is_none(), "still waiting");
    tick(&s, cx);
    assert!(s.calls.reply_to(token).is_none(), "still waiting");
    ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "transport.play_stop"}),
    ));
    let waited = ok(s.calls.reply_to(token).expect("answered once playing"));
    assert_eq!(waited["condition"], "playing");
    assert!(waited["elapsed_ms"].is_u64(), "{waited}");

    // A condition that already holds answers in the tick it is taken.
    let now = ok(call(
        &s,
        cx,
        "wait",
        json!({"condition": "tick_at_least", "tick": 0, "window": opened["window"]}),
    ));
    assert_eq!(now["condition"], "tick_at_least");
    let docs = ok(call(
        &s,
        cx,
        "wait",
        json!({"condition": "documents_at_least", "count": 1}),
    ));
    assert_eq!(docs["condition"], "documents_at_least");
    // A window number that names no window: `no_window` at once.
    let e = call(
        &s,
        cx,
        "wait",
        json!({"condition": "playing", "window": 999_999}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::NoWindow);
}

#[gpui::test]
fn a_wait_that_never_comes_true_times_out_with_details(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    let token = s.calls.push(
        "wait",
        json!({"condition": "tick_at_least", "tick": 999_999, "timeout_ms": 500}),
    );
    tick(&s, cx);
    cx.executor().advance_clock(Duration::from_millis(200));
    tick(&s, cx);
    assert!(s.calls.reply_to(token).is_none(), "not yet timed out");
    cx.executor().advance_clock(Duration::from_millis(400));
    tick(&s, cx);
    let e = s.calls.reply_to(token).expect("timed out").unwrap_err();
    assert_eq!(e.code, ErrorCode::Timeout);
    assert_eq!(e.message, "tick >= 999999 did not happen within 500 ms");
    assert_eq!(
        e.details,
        Some(json!({
            "condition": "tick_at_least",
            "timeout_ms": 500,
            "facts": {
                "document": {"playing": false, "tick": 0, "detail_kind": "none"},
                "documents": 1,
                "window_titles": ["Untitled"],
            },
        }))
    );
    // Answered once: later ticks send nothing more.
    tick(&s, cx);
    let answers = s
        .calls
        .replies
        .borrow()
        .iter()
        .filter(|(t, _)| *t == token)
        .count();
    assert_eq!(answers, 1);
}

#[gpui::test]
fn many_waits_do_not_stall_other_calls(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    let waits: Vec<u64> = (0..40)
        .map(|_| s.calls.push("wait", json!({"condition": "playing"})))
        .collect();
    // Taking them is capped as any call is; then they only wait.
    assert_eq!(tick(&s, cx).handled, MAX_CALLS_PER_TICK);
    assert_eq!(tick(&s, cx).handled, MAX_CALLS_PER_TICK);
    assert_eq!(tick(&s, cx).handled, 8);
    // Forty pending waits take no share of the next tick's calls.
    for _ in 0..MAX_CALLS_PER_TICK {
        s.calls.push("state.get", json!({"target": "windows"}));
    }
    let t = tick(&s, cx);
    assert_eq!(t.handled, MAX_CALLS_PER_TICK);
    assert_eq!(t.waiting, 40);
    assert!(waits.iter().all(|w| s.calls.reply_to(*w).is_none()));
    // Once playing, every wait is answered in one tick.
    ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "transport.play_stop"}),
    ));
    for w in &waits {
        let r = ok(s.calls.reply_to(*w).expect("answered"));
        assert_eq!(r["condition"], "playing");
    }
    assert_eq!(tick(&s, cx).waiting, 0);

    // A wait whose client left is dropped, unanswered.
    let gone = s.calls.push(
        "wait",
        json!({"condition": "tick_at_least", "tick": 999_999}),
    );
    assert_eq!(tick(&s, cx).waiting, 1);
    s.calls.left.borrow_mut().push(gone);
    assert_eq!(tick(&s, cx).waiting, 0);
    assert!(s.calls.reply_to(gone).is_none());
}

/// A slot's key reaches the window through `ui.key` (no command has it)
/// and chooses its sequence, as the keyboard does.
#[gpui::test]
fn ui_key_presses_a_sequence_slot(cx: &mut TestAppContext) {
    let mut beat = vizdaw_app::testing::seq(1, "Beat", false, 1);
    beat.keyboard_slot = Some(vizdaw_ffi::snapshot::KeySlotRow {
        key: "g".into(),
        modifiers: 8,
    });
    let s = setup(
        cx,
        FakeSession::new(vec![beat, vizdaw_app::testing::seq(3, "Song", true, 0)]),
    );
    ok(call(&s, cx, "app.new_demo", json!({})));
    ok(call(
        &s,
        cx,
        "ui.key",
        json!({"key": "g", "modifiers": ["command"]}),
    ));
    assert_eq!(s.fake.plays_from().last(), Some(&(1, 0, None)));
}

#[gpui::test]
fn ui_key_space_plays_and_stops(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    let opened = ok(call(&s, cx, "app.new_demo", json!({})));
    let pressed = ok(call(&s, cx, "ui.key", json!({"key": "space"})));
    assert_eq!(
        pressed,
        json!({"window": opened["window"], "events": 1, "x": 0.0, "y": 0.0})
    );
    assert_eq!(s.fake.count("play(3)"), 1);
    let playing = ok(call(&s, cx, "state.get", json!({"target": "transport"})));
    assert_eq!(playing["playing"], true);
    ok(call(&s, cx, "ui.key", json!({"key": "space"})));
    assert_eq!(s.fake.count("stop"), 1);
    // A key no command has goes to the window as a key: down and up.
    let plain = ok(call(&s, cx, "ui.key", json!({"key": "f12"})));
    assert_eq!(plain["events"], 2);
    // Hostile keys are the request's refusal.
    for params in [
        json!({"key": "nosuchkey"}),
        json!({"key": "a", "text": "a"}),
        json!({"text": "a", "modifiers": ["shift"]}),
        json!({"key": "a", "modifiers": ["hyper"]}),
        json!({"text": "\u{7}"}),
    ] {
        let e = call(&s, cx, "ui.key", params.clone()).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidParams, "{params}");
    }
}

#[gpui::test]
fn ui_key_text_types_into_the_focused_field(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    let position = node_id(&s, cx, "textfield", "Position");
    // The element's click starts the edit, all selected; the text replaces it.
    ok(call(
        &s,
        cx,
        "ui.key",
        json!({"element": position, "text": "5"}),
    ));
    let tree = ok(call(&s, cx, "ui.tree", json!({})));
    let field = node(&tree, "textfield", "Position");
    assert_eq!(field["value"], "5");
    assert_eq!(field["focused"], true);
    // Space types while the field has the keyboard; nothing plays.
    ok(call(&s, cx, "ui.key", json!({"key": "space"})));
    assert_eq!(s.fake.count("play(3)"), 0);
    let tree = ok(call(&s, cx, "ui.tree", json!({})));
    assert_eq!(node(&tree, "textfield", "Position")["value"], "5 ");
    ok(call(&s, cx, "ui.key", json!({"key": "delete"})));
    assert!(s.fake.calls().iter().all(|c| !c.starts_with("locate(")));
    // Return commits: bar 5.
    ok(call(&s, cx, "ui.key", json!({"text": "\n"})));
    assert_eq!(s.fake.count(&format!("locate({})", 4 * BAR)), 1);
    assert_eq!(tick_now(&s, cx), 4 * BAR);
    let tree = ok(call(&s, cx, "ui.tree", json!({})));
    assert_eq!(node(&tree, "textfield", "Position").get("focused"), None);
}

#[gpui::test]
fn ui_key_shift_dot_and_keypad_minus_step_bars(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    let ran = ok(call(
        &s,
        cx,
        "ui.key",
        json!({"key": ".", "modifiers": ["shift"]}),
    ));
    assert_eq!(ran["events"], 1);
    assert_eq!(tick_now(&s, cx), BAR);
    // `>` is shift-. too.
    ok(call(&s, cx, "ui.key", json!({"key": ">"})));
    assert_eq!(tick_now(&s, cx), 2 * BAR);
    ok(call(&s, cx, "ui.key", json!({"key": "keypad_minus"})));
    assert_eq!(tick_now(&s, cx), BAR);
    ok(call(&s, cx, "ui.key", json!({"key": "keypad_plus"})));
    assert_eq!(tick_now(&s, cx), 2 * BAR);
    ok(call(&s, cx, "ui.key", json!({"key": "keypad_minus"})));
    ok(call(&s, cx, "ui.key", json!({"key": "keypad_minus"})));
    assert_eq!(tick_now(&s, cx), 0);
    // The main minus key is not the keypad's.
    ok(call(&s, cx, "ui.key", json!({"key": "-"})));
    assert_eq!(s.fake.count("transport_step_bar(false)"), 3);
}

#[gpui::test]
fn ui_click_shift_on_fast_forward_steps_to_the_marker(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    let ff = node_id(&s, cx, "button", "Fast Forward");
    // No marker: the status says so and the transport stays.
    ok(call(
        &s,
        cx,
        "ui.click",
        json!({"element": ff, "modifiers": ["shift"]}),
    ));
    let e = ok(call(&s, cx, "state.get", json!({"target": "editor"})));
    assert_eq!(e["status"], "No marker after the position.");
    assert_eq!(tick_now(&s, cx), 0);
    // A marker at bar 3: shift goes there, not a bar on.
    s.fake.set_marker_ticks(vec![2 * BAR]);
    ok(call(
        &s,
        cx,
        "ui.click",
        json!({"element": ff, "modifiers": ["shift"]}),
    ));
    assert_eq!(tick_now(&s, cx), 2 * BAR);
    assert_eq!(s.fake.count("transport_step_bar(true)"), 0);
    // Without shift it steps one bar.
    ok(call(&s, cx, "ui.click", json!({"element": ff})));
    assert_eq!(tick_now(&s, cx), 3 * BAR);
    // A double click on a field still starts its edit.
    let position = node_id(&s, cx, "textfield", "Position");
    ok(call(
        &s,
        cx,
        "ui.click",
        json!({"element": position, "count": 2}),
    ));
    let tree = ok(call(&s, cx, "ui.tree", json!({})));
    assert_eq!(node(&tree, "textfield", "Position")["focused"], true);
}

#[gpui::test]
fn ui_screenshot_writes_a_png_or_answers_unavailable(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    let opened = ok(call(&s, cx, "app.new_demo", json!({})));
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("nowhere").join("x.png");
    for params in [
        json!({"path": dir.path().join("x.jpg")}),
        json!({"path": missing}),
        json!({"path": dir.path().join("x.png"), "scale": 10}),
        json!({"path": dir.path().join("x.png"), "live": "yes"}),
    ] {
        let e = call(&s, cx, "ui.screenshot", params.clone()).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidParams, "{params}");
    }
    // The test platform draws nothing: without a capture, unavailable.
    let path = dir.path().join("real.png");
    match call(&s, cx, "ui.screenshot", json!({"path": path})) {
        Ok(shot) => assert_eq!(shot["path"], path.to_str().unwrap()),
        Err(e) => assert_eq!(e.code, ErrorCode::Unavailable, "{e:?}"),
    }

    // Through a stub capture: the PNG, written whole, and its size.
    cx.update(|cx| {
        vizdaw_gpui::screenshot::set_capture(cx, |_, scale| {
            let k = scale.unwrap_or(1.0) as u32;
            let (width, height) = (20 * k, 10 * k);
            Ok(vizdaw_gpui::screenshot::Shot {
                width,
                height,
                rgba: vec![0x80; (width * height * 4) as usize],
            })
        })
    });
    let path = dir.path().join("shot.png");
    let shot = ok(call(
        &s,
        cx,
        "ui.screenshot",
        json!({"path": path, "scale": 2}),
    ));
    assert_eq!(
        shot,
        json!({"window": opened["window"], "path": path.to_str().unwrap(), "width": 40, "height": 20})
    );
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    let names: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(
        names,
        [std::ffi::OsString::from("shot.png")],
        "no temp file left"
    );
    // No `path`: the channel's next screenshot path.
    *s.calls.shots.borrow_mut() = Some(dir.path().join("screenshot-1.png"));
    let shot = ok(call(&s, cx, "ui.screenshot", json!({})));
    assert_eq!(
        shot["path"],
        dir.path().join("screenshot-1.png").to_str().unwrap()
    );
    assert!(dir.path().join("screenshot-1.png").is_file());
    // A path that cannot be written: `failed`, naming it.
    std::fs::create_dir(dir.path().join("taken.png")).unwrap();
    let e = call(
        &s,
        cx,
        "ui.screenshot",
        json!({"path": dir.path().join("taken.png")}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::Failed);
    assert!(e.message.starts_with("cannot write "), "{}", e.message);
    // A capture that fails says so.
    cx.update(|cx| {
        vizdaw_gpui::screenshot::set_capture(cx, |_, _| {
            Err(ControlError::new(
                ErrorCode::Unavailable,
                "Screenshots need an X11 window on Linux.",
            ))
        })
    });
    let e = call(&s, cx, "ui.screenshot", json!({"path": path})).unwrap_err();
    assert_eq!(e.code, ErrorCode::Unavailable);
    assert_eq!(e.message, "Screenshots need an X11 window on Linux.");
}

#[gpui::test]
fn state_get_transport_has_click(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    let t = ok(call(&s, cx, "state.get", json!({"target": "transport"})));
    assert_eq!(t.get("click"), Some(&Value::Null), "{t}");
}

#[gpui::test]
fn state_get_windows_reports_the_theme(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    let w = ok(call(&s, cx, "state.get", json!({"target": "windows"})));
    assert_eq!(w["theme"], "classic-light", "{w}");
    // The saved id is the answer; an id that names no theme is Classic Light.
    cx.update(|cx| {
        let state = AppState::global(cx);
        state.update(cx, |s, cx| {
            let mut prefs = vizdaw_app::Prefs::in_memory();
            prefs
                .set_raw("appearance", json!({"theme": "console"}))
                .unwrap();
            s.set_prefs(prefs);
            cx.notify();
        });
    });
    let w = ok(call(&s, cx, "state.get", json!({"target": "windows"})));
    assert_eq!(w["theme"], "console", "{w}");
    assert!(core_control::registry::THEME_IDS.contains(&w["theme"].as_str().unwrap()));
    cx.update(|cx| {
        let state = AppState::global(cx);
        state.update(cx, |s, _| {
            let mut prefs = vizdaw_app::Prefs::in_memory();
            prefs
                .set_raw("appearance", json!({"theme": "neon"}))
                .unwrap();
            s.set_prefs(prefs);
        });
    });
    let w = ok(call(&s, cx, "state.get", json!({"target": "windows"})));
    assert_eq!(w["theme"], "classic-light", "{w}");
}

#[gpui::test]
fn ui_theme_switches_every_window_without_opening_one(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    assert_eq!(documents(cx), 0);
    let before = vizdaw_gpui::strip_palette::tokens().surface_panel;
    for id in core_control::registry::THEME_IDS {
        let r = ok(call(
            &s,
            cx,
            "command.run",
            json!({"id": "ui.theme", "params": {"theme": id}}),
        ));
        assert_eq!(r["command"], "ui.theme");
        assert_eq!(r["status"], format!("theme {id}"));
        assert!(r["doc"].is_null() && r["window"].is_null(), "{r}");
        let w = ok(call(&s, cx, "state.get", json!({"target": "windows"})));
        assert_eq!(w["theme"], *id);
        let (cur, panel) = cx.update(|cx| {
            (
                vizdaw_gpui::current_theme(cx).id.clone(),
                vizdaw_gpui::strip_palette::tokens().surface_panel,
            )
        });
        assert_eq!(cur, *id);
        assert_eq!(
            panel,
            vizdaw_app::theme::theme(id).unwrap().surface.panel.rgb
        );
    }
    assert_ne!(before, vizdaw_gpui::strip_palette::tokens().surface_panel);
    assert_eq!(documents(cx), 0);
    // Hostile calls change nothing.
    for params in [
        json!({}),
        json!({"theme": "svp-light"}),
        json!({"theme": 7}),
        json!({"theme": "flat", "extra": true}),
        json!({"theme": "user.nope"}),
    ] {
        let e = call(
            &s,
            cx,
            "command.run",
            json!({"id": "ui.theme", "params": params}),
        )
        .unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidParams, "{params}");
    }
    let w = ok(call(&s, cx, "state.get", json!({"target": "windows"})));
    assert_eq!(w["theme"], "eg13");
    assert_eq!(documents(cx), 0);
}

#[gpui::test]
fn transport_go_position_focuses_the_field(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    let opened = ok(call(&s, cx, "app.new_demo", json!({})));
    let ran = ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "transport.go_position"}),
    ));
    assert_eq!(ran["command"], "transport.go_position");
    assert_eq!(ran["window"], opened["window"]);
    let tree = ok(call(&s, cx, "ui.tree", json!({})));
    assert_eq!(node(&tree, "textfield", "Position")["focused"], true);
    // While it has the keyboard the bare transport commands wait.
    let e = call(&s, cx, "command.run", json!({"id": "transport.play_stop"})).unwrap_err();
    assert_eq!(e.code, ErrorCode::Unavailable);
    assert_eq!(e.message, "A text field has the keyboard.");
    ok(call(&s, cx, "ui.key", json!({"key": "escape"})));

    // A bar without fields: the command cannot focus one.
    let set = ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "ui.set_transport_bar", "params": {"items": "cluster,loop"}}),
    ));
    assert_eq!(set["status"], "transport bar: 2 items");
    assert_eq!(set["doc"], Value::Null);
    let e = call(&s, cx, "command.run", json!({"id": "transport.go_edit_in"})).unwrap_err();
    assert_eq!(e.code, ErrorCode::Unavailable);
    assert_eq!(e.message, "The window shows no transport fields.");
    let reset = ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "ui.reset_transport_bar"}),
    ));
    assert_eq!(reset["status"], "transport bar: the default");
    ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "transport.go_edit_in"}),
    ));
    let tree = ok(call(&s, cx, "ui.tree", json!({})));
    assert_eq!(node(&tree, "textfield", "Edit In")["focused"], true);
}

/// `transport.go_punch` answers as P and E do: Punch In on the bar takes
/// the keyboard; with no Punch In on the row, the window shows none.
#[gpui::test]
fn transport_go_punch_focuses_punch_in(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    let e = call(&s, cx, "command.run", json!({"id": "transport.go_punch"})).unwrap_err();
    assert_eq!(e.code, ErrorCode::Unavailable);
    assert_eq!(e.message, "The window shows no transport fields.");
    ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "ui.set_transport_bar",
            "params": {"items": "cluster,edit_fields,punch_fields"}}),
    ));
    let ran = ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "transport.go_punch"}),
    ));
    assert_eq!(ran["command"], "transport.go_punch");
    let tree = ok(call(&s, cx, "ui.tree", json!({})));
    assert_eq!(node(&tree, "textfield", "Punch In")["focused"], true);
    ok(call(&s, cx, "ui.key", json!({"text": "3"})));
    ok(call(&s, cx, "ui.key", json!({"key": "return"})));
    let e = ok(call(&s, cx, "state.get", json!({"target": "editor"})));
    assert_eq!(e["transport"]["punch_in"], 2 * BAR, "{e}");
}

#[gpui::test]
fn transport_commands_run_and_refuse_over_the_channel(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    for _ in 0..2 {
        ok(call(
            &s,
            cx,
            "command.run",
            json!({"id": "transport.fast_forward"}),
        ));
    }
    assert_eq!(tick_now(&s, cx), 2 * BAR);
    ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "transport.rewind"}),
    ));
    assert_eq!(tick_now(&s, cx), BAR);
    ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "transport.return_to_start"}),
    ));
    assert_eq!(tick_now(&s, cx), 0);
    for (id, params) in [
        ("transport.rewind", json!({"bars": 2})),
        ("transport.fast_forward", json!("x")),
    ] {
        let e = call(&s, cx, "command.run", json!({"id": id, "params": params})).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidParams, "{id}");
    }
    let e = call(
        &s,
        cx,
        "command.run",
        json!({"id": "transport.next_marker"}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::Unavailable);
    assert_eq!(e.message, "No marker after the position.");
    let e = call(&s, cx, "command.run", json!({"id": "transport.stop"})).unwrap_err();
    assert_eq!(e.message, "Nothing is playing.");
    ok(call(&s, cx, "command.run", json!({"id": "transport.loop"})));
    assert_eq!(s.fake.count("set_loop(true)"), 1);
    assert_eq!(tick_now(&s, cx), 0);
}

#[gpui::test]
fn a_refused_loop_is_the_calls_failure_not_an_alert(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    s.fake.set_loop_error(Some(VizError::Model {
        message: "The loop cannot be set.".into(),
    }));
    let e = call(&s, cx, "command.run", json!({"id": "transport.loop"})).unwrap_err();
    assert_eq!(e.code, ErrorCode::Failed);
    assert_eq!(e.message, "The loop cannot be set.");
    let w = ok(call(&s, cx, "state.get", json!({"target": "windows"})));
    assert_eq!(w["alerts"], json!([]));
    let d = ok(call(&s, cx, "state.get", json!({"target": "document"})));
    assert_eq!(d["alert"], Value::Null);
    // The locate behind Return to Start the same.
    s.fake.set_locate_error(Some(VizError::Model {
        message: "No locate now.".into(),
    }));
    let e = call(
        &s,
        cx,
        "command.run",
        json!({"id": "transport.return_to_start"}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::Failed);
    assert_eq!(e.message, "No locate now.");
    let w = ok(call(&s, cx, "state.get", json!({"target": "windows"})));
    assert_eq!(w["alerts"], json!([]));
}

#[gpui::test]
fn a_scrolled_out_element_is_not_clicked(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    let window = cx.update(|cx| {
        AppState::global(cx).read(cx).windows()[0]
            .document_window()
            .unwrap()
    });
    // Too short for any of the second track's header (a header partly in
    // view is clicked where it shows).
    cx.simulate_window_resize(window.into(), gpui::size(gpui::px(1000.), gpui::px(150.)));
    cx.run_until_parked();
    let tree = ok(call(&s, cx, "ui.tree", json!({})));
    let chords = tree["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["label"].as_str().is_some_and(|l| l.contains("Chords")))
        .cloned()
        .unwrap_or_else(|| panic!("no Chords header in {tree}"));
    let label = chords["label"].as_str().unwrap().to_owned();
    let calls = s.fake.calls().len();
    let e = call(&s, cx, "ui.click", json!({"element": chords["id"]})).unwrap_err();
    assert_eq!(e.code, ErrorCode::Failed);
    assert_eq!(e.message, format!("{label} is scrolled out of view."));
    assert_eq!(s.fake.calls().len(), calls, "nothing was clicked");
    // The track still in view is clicked.
    let groove = tree["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| {
            n["role"] == "button" && n["label"].as_str().is_some_and(|l| l.contains("Groove"))
        })
        .cloned()
        .unwrap();
    ok(call(&s, cx, "ui.click", json!({"element": groove["id"]})));
}

#[gpui::test]
fn a_refused_key_command_is_not_run_again_by_the_window(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    // An empty song: Space has nothing to play.
    ok(call(&s, cx, "command.run", json!({"id": "file.new"})));
    let doc_state = |s: &Setup, cx: &mut TestAppContext| {
        let w = ok(call(s, cx, "state.get", json!({"target": "windows"})));
        let d = ok(call(s, cx, "state.get", json!({"target": "document"})));
        let e = ok(call(s, cx, "state.get", json!({"target": "editor"})));
        (w["alerts"].clone(), d["alert"].clone(), e["status"].clone())
    };
    ok(call(&s, cx, "ui.key", json!({"key": "space"})));
    assert_eq!(doc_state(&s, cx), (json!([]), Value::Null, Value::Null));
    // S while stopped: refused, and the window does not run it again.
    ok(call(&s, cx, "ui.key", json!({"key": "s"})));
    assert_eq!(doc_state(&s, cx), (json!([]), Value::Null, Value::Null));
}

#[gpui::test]
fn the_tree_is_read_from_a_fresh_frame(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    // One tick, no frame drawn between the step and the reads (a locked
    // screen sends no frame callbacks).
    let step = s.calls.push("command.run", json!({"id": "transport.loop"}));
    let tree = s.calls.push("ui.tree", json!({}));
    cx.update(|cx| control::pump(&s.calls, cx));
    ok(s.calls.reply_to(step).unwrap());
    let tree = ok(s.calls.reply_to(tree).unwrap());
    assert_eq!(node(&tree, "button", "Loop")["value"], "on");
    // A new track's header shows in the same tick's tree.
    s.fake.bump(edited(&s.fake, "New Audio Track"));
    s.fake.set_lanes(
        3,
        vec![
            lane_row(30, "Groove", false),
            lane_row(31, "Chords", false),
            lane_row(32, "Vox", false),
        ],
    );
    let made = s
        .calls
        .push("command.run", json!({"id": "track.new_audio"}));
    let tree = s.calls.push("ui.tree", json!({}));
    cx.update(|cx| control::pump(&s.calls, cx));
    ok(s.calls.reply_to(made).unwrap());
    let tree = ok(s.calls.reply_to(tree).unwrap());
    assert!(
        tree["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["label"].as_str().is_some_and(|l| l.contains("Vox"))),
        "{tree}"
    );
}

/// The demo with a two-event block on Chords at bar 1.
fn with_chords_block() -> FakeSession {
    let f = demo_fake();
    f.set_blocks(
        3,
        31,
        vec![vizdaw_ffi::blocks::BlockRow {
            start: 0,
            end: BAR,
            kind: vizdaw_ffi::blocks::BlockKind::Events,
            events: vec![1, 2],
            label: None,
            ref_seq: None,
            muted: false,
            region: None,
            loops: 1,
            name: None,
            pattern: false,
        }],
    );
    f
}

const CHORDS_BLOCK: &str = "Block on Chords, bar 1, 2 events";

#[gpui::test]
fn state_get_selection_follows_a_block_click(cx: &mut TestAppContext) {
    let s = setup(cx, with_chords_block());
    let opened = ok(call(&s, cx, "app.new_demo", json!({})));
    let sel = ok(call(&s, cx, "state.get", json!({"target": "selection"})));
    assert_eq!(
        sel,
        json!({"doc": opened["doc"], "time_range": null, "lanes": [], "events": []})
    );
    let block = node_id(&s, cx, "button", CHORDS_BLOCK);
    ok(call(&s, cx, "ui.click", json!({"element": block})));
    let sel = ok(call(&s, cx, "state.get", json!({"target": "selection"})));
    assert_eq!(
        sel,
        json!({
            "doc": opened["doc"], "time_range": {"start": 0, "end": BAR},
            "lanes": [{"seq": 3, "lane": 31}], "events": [1, 2],
        })
    );
    let tree = ok(call(&s, cx, "ui.tree", json!({})));
    assert_eq!(node(&tree, "button", CHORDS_BLOCK)["selected"], true);
    // A double click (count 2) opens the detail on the block, in the
    // last-used editor (the Piano Roll at first).
    ok(call(
        &s,
        cx,
        "ui.click",
        json!({"element": block, "count": 2}),
    ));
    let e = ok(call(&s, cx, "state.get", json!({"target": "editor"})));
    assert_eq!(
        e["detail"],
        json!({"kind": "piano_roll", "seq": 3, "lane": 31, "start": 0, "end": BAR})
    );
}

#[gpui::test]
fn a_point_click_on_empty_space_clears_the_selection(cx: &mut TestAppContext) {
    let s = setup(cx, with_chords_block());
    ok(call(&s, cx, "app.new_demo", json!({})));
    let tree = ok(call(&s, cx, "ui.tree", json!({})));
    let canvas = node(&tree, "group", "Arrangement")["frame"].clone();
    let (x, y) = (canvas["x"].as_f64().unwrap(), canvas["y"].as_f64().unwrap());
    // A point on the block selects it, as the mouse does.
    let r = ok(call(
        &s,
        cx,
        "ui.click",
        json!({"point": {"x": x + 50., "y": y + 22. + 48. + 24.}}),
    ));
    assert_eq!(r["events"], 2);
    let sel = ok(call(&s, cx, "state.get", json!({"target": "selection"})));
    assert_eq!(sel["events"], json!([1, 2]));
    // A point on empty space clears it.
    ok(call(
        &s,
        cx,
        "ui.click",
        json!({"point": {"x": x + 400., "y": y + 200.}}),
    ));
    let sel = ok(call(&s, cx, "state.get", json!({"target": "selection"})));
    assert_eq!(sel["events"], json!([]));
    assert_eq!(sel["lanes"], json!([]));
    assert_eq!(sel["time_range"], Value::Null);
}

#[gpui::test]
fn close_detail_with_nothing_open_is_unavailable(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    let e = call(&s, cx, "command.run", json!({"id": "editors.close_detail"})).unwrap_err();
    assert_eq!(e.code, ErrorCode::Unavailable);
    assert_eq!(e.message, "No detail editor is open.");
    // Open, it closes.
    ok(call(&s, cx, "command.run", json!({"id": "editors.list"})));
    let r = ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "editors.close_detail"}),
    ));
    assert_eq!(r["status"], Value::Null);
    let e = ok(call(&s, cx, "state.get", json!({"target": "editor"})));
    assert_eq!(e["detail"], Value::Null);
}

/// The Drum Grid's commands run over the channel (slice 10d), and so does
/// its torn-off window (slice 10e).
#[gpui::test]
fn the_drum_grid_commands_run_over_the_channel(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    ok(call(&s, cx, "command.run", json!({"id": "editors.list"})));
    ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "editors.drum_grid"}),
    ));
    let e = ok(call(&s, cx, "state.get", json!({"target": "editor"})));
    assert_eq!(e["detail"]["kind"], "drum_grid");
    ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "drum.timeline", "params": {"on": true}}),
    ));
    // A refusal is the command's own, not `not_yet`.
    let e = call(&s, cx, "command.run", json!({"id": "drum.remove_row"})).unwrap_err();
    assert_eq!(e.code, ErrorCode::Unavailable);
    assert!(!e.message.contains("GPUI app yet"), "{}", e.message);
    ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "editors.drum_grid_window"}),
    ));
    let windows = ok(call(&s, cx, "state.get", json!({"target": "windows"})));
    let kinds: Vec<&str> = windows["windows"]
        .as_array()
        .expect("the windows")
        .iter()
        .filter_map(|w| w["kind"].as_str())
        .collect();
    assert!(kinds.contains(&"editor"), "{kinds:?}");
}

/// The torn-off editor windows over the channel (slice 10e Task 7):
/// `state.get editor` lists them (`M/ControlCommands.swift:945`), a
/// command aimed at one acts on it, and `file.close` aimed at one closes
/// only that window (Ruling 10).
#[gpui::test]
fn editor_windows_over_the_channel(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    let opened = ok(call(&s, cx, "app.new_demo", json!({})));
    let doc_window = opened["window"].clone();
    ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "editors.piano_roll_window"}),
    ));
    let windows = ok(call(&s, cx, "state.get", json!({"target": "windows"})));
    let rows = windows["windows"].as_array().expect("the windows");
    let doc_title = rows
        .iter()
        .find(|w| w["number"] == doc_window)
        .and_then(|w| w["title"].as_str())
        .expect("the document window")
        .to_owned();
    let torn = rows
        .iter()
        .find(|w| w["kind"] == "editor")
        .expect("an editor window")
        .clone();
    // "‹editor› — ‹project›", with U+2014 (`S/EditorWindows.swift:90`).
    assert_eq!(torn["title"], format!("Piano Roll \u{2014} {doc_title}"));
    let number = torn["number"].clone();

    let e = ok(call(&s, cx, "state.get", json!({"target": "editor"})));
    let torn_rows = e["windows"].as_array().expect("the torn windows");
    assert_eq!(torn_rows.len(), 1, "{e}");
    assert_eq!(torn_rows[0]["detail"]["kind"], "piano_roll");
    assert!(torn_rows[0]["id"].is_string(), "{e}");
    let pane = e["detail"].clone();

    ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "editors.list", "window": number}),
    ));
    let e = ok(call(&s, cx, "state.get", json!({"target": "editor"})));
    assert_eq!(e["windows"][0]["detail"]["kind"], "list", "{e}");
    assert_eq!(e["detail"], pane, "the pane is left alone");

    ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "file.close", "window": number}),
    ));
    let e = ok(call(&s, cx, "state.get", json!({"target": "editor"})));
    assert_eq!(e["windows"], json!([]), "{e}");
    let windows = ok(call(&s, cx, "state.get", json!({"target": "windows"})));
    let rows = windows["windows"].as_array().expect("the windows");
    assert!(rows.iter().any(|w| w["number"] == doc_window), "{windows}");
    assert!(!rows.iter().any(|w| w["kind"] == "editor"), "{windows}");
}

/// Close Detail Editor aimed at an editor window closes that window, as
/// `file.close` does; the document stays.
#[gpui::test]
fn close_detail_aimed_at_an_editor_window_closes_it(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    let opened = ok(call(&s, cx, "app.new_demo", json!({})));
    let doc_window = opened["window"].clone();
    ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "editors.piano_roll_window"}),
    ));
    let windows = ok(call(&s, cx, "state.get", json!({"target": "windows"})));
    let number = windows["windows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["kind"] == "editor")
        .expect("an editor window")["number"]
        .clone();
    ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "editors.close_detail", "window": number}),
    ));
    let windows = ok(call(&s, cx, "state.get", json!({"target": "windows"})));
    let rows = windows["windows"].as_array().expect("the windows");
    assert!(!rows.iter().any(|w| w["kind"] == "editor"), "{windows}");
    assert!(rows.iter().any(|w| w["number"] == doc_window), "{windows}");
}

#[gpui::test]
fn the_wait_reads_the_detail_kind(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    let opened = ok(call(&s, cx, "app.new_demo", json!({})));
    let window = opened["window"].clone();
    let none = ok(call(
        &s,
        cx,
        "wait",
        json!({"condition": "detail_kind", "kind": "none", "window": window}),
    ));
    assert_eq!(none["condition"], "detail_kind");
    let token = s.calls.push(
        "wait",
        json!({"condition": "detail_kind", "kind": "list", "window": window}),
    );
    tick(&s, cx);
    assert!(s.calls.reply_to(token).is_none(), "still waiting");
    ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "editors.list", "window": window}),
    ));
    tick(&s, cx);
    ok(s.calls
        .reply_to(token)
        .expect("answered once the list opens"));
    // The pane hidden, the detail is still the list.
    ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "ui.toggle_bottom", "params": {"on": false}}),
    ));
    ok(call(
        &s,
        cx,
        "wait",
        json!({"condition": "detail_kind", "kind": "list", "timeout_ms": 100}),
    ));
    ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "editors.close_detail"}),
    ));
    ok(call(
        &s,
        cx,
        "wait",
        json!({"condition": "detail_kind", "kind": "none", "timeout_ms": 100}),
    ));
}

#[gpui::test]
fn state_get_editor_reports_exact_mode(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    let exact = |s: &Setup, cx: &mut TestAppContext| {
        ok(call(s, cx, "state.get", json!({"target": "editor"})))["exact_mode"].clone()
    };
    assert_eq!(exact(&s, cx), json!(false));
    // `modify.exact_mode`: absent toggles, `on` sets.
    ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "modify.exact_mode"}),
    ));
    assert_eq!(exact(&s, cx), json!(true));
    let on = |v: bool| json!({"id": "modify.exact_mode", "params": {"on": v}});
    ok(call(&s, cx, "command.run", on(true)));
    assert_eq!(exact(&s, cx), json!(true));
    ok(call(&s, cx, "command.run", on(false)));
    assert_eq!(exact(&s, cx), json!(false));
    let doc_exact = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let a = AppState::global(cx).read(cx);
            let doc = a.windows()[0].doc;
            a.store.document(doc).unwrap().editor().exact_mode()
        })
    };
    assert!(!doc_exact(cx));
    ok(call(&s, cx, "command.run", on(true)));
    assert!(doc_exact(cx), "the model and the channel agree");
    // Modify Again with nothing to repeat is refused, not `not_yet`.
    let e = call(&s, cx, "command.run", json!({"id": "modify.again"})).unwrap_err();
    assert_eq!(e.code, ErrorCode::Unavailable);
    assert_eq!(e.message, "There is no modification to repeat.");
}

#[gpui::test]
fn state_get_editor_reports_the_detail(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    let opened = ok(call(&s, cx, "app.new_demo", json!({})));
    let r = ok(call(&s, cx, "command.run", json!({"id": "editors.list"})));
    assert_eq!(r["status"], Value::Null);
    let e = ok(call(&s, cx, "state.get", json!({"target": "editor"})));
    assert_eq!(e["doc"], opened["doc"]);
    assert_eq!(
        e["detail"],
        json!({"kind": "list", "seq": 3, "lane": null, "start": null, "end": null})
    );
    // ui.toggle_bottom: `on` sets, absent flips; a bad `on` is refused.
    ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "ui.toggle_bottom", "params": {"on": false}}),
    ));
    let shown = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let a = AppState::global(cx).read(cx);
            let doc = a.windows()[0].doc;
            a.store
                .document(doc)
                .unwrap()
                .layout()
                .views
                .arrange
                .bottom
                .shown
        })
    };
    assert!(!shown(cx));
    ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "ui.toggle_bottom"}),
    ));
    assert!(shown(cx));
    let e = call(
        &s,
        cx,
        "command.run",
        json!({"id": "ui.toggle_bottom", "params": {"on": "yes"}}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidParams);
    assert!(shown(cx));
    ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "ui.toggle_bottom", "params": {"on": true}}),
    ));
    assert!(shown(cx));
    // A key goes the same way.
    ok(call(
        &s,
        cx,
        "ui.key",
        json!({"key": "down", "modifiers": ["control", "command"]}),
    ));
    assert!(!shown(cx));
}

/// The List over the channel (Swift `ListEditorView.key`): a clicked row
/// gives the table the keyboard; `ui.key` Return then edits its Position
/// (no Return to Start), typed text and Return commit, and Delete deletes
/// the selected row.
#[gpui::test]
fn ui_key_return_and_delete_go_to_the_list_table(cx: &mut TestAppContext) {
    use vizdaw_ffi::edit::{EditCommand, EventEdit};
    let s = setup(cx, vizdaw_app::testing::roll_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    ok(call(&s, cx, "command.run", json!({"id": "editors.list"})));
    let row = node_id(&s, cx, "row", "Note E4, bar 1 beat 2, velocity 64");
    ok(call(&s, cx, "ui.click", json!({"element": row})));
    s.fake.clear_calls();
    ok(call(&s, cx, "ui.key", json!({"key": "return"})));
    assert!(s.fake.calls().iter().all(|c| !c.starts_with("locate(")));
    let tree = ok(call(&s, cx, "ui.tree", json!({})));
    let field = tree["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["role"] == "textfield" && n["focused"] == true)
        .cloned()
        .unwrap_or_else(|| panic!("no field edits in {tree}"));
    assert_eq!(field["label"], "Position");
    assert_eq!(field["value"], "1.2.0");
    ok(call(&s, cx, "ui.key", json!({"text": "5"})));
    ok(call(&s, cx, "ui.key", json!({"key": "return"})));
    assert_eq!(
        s.fake.edits().last(),
        Some(&EditCommand::Event {
            edit: EventEdit::Move {
                events: vec![2],
                // "5" is bar 5's downbeat; the note was on beat 2.
                delta: 4 * BAR - BAR / 4,
                to_lane: None,
            }
        })
    );
    // The table has the keyboard again: Delete deletes the row.
    ok(call(&s, cx, "ui.key", json!({"key": "delete"})));
    assert_eq!(
        s.fake.edits().last(),
        Some(&EditCommand::Event {
            edit: EventEdit::Delete { events: vec![2] }
        })
    );
    // ⌘I (Insert Event) runs from the keyboard too.
    let before = s.fake.edits().len();
    ok(call(
        &s,
        cx,
        "ui.key",
        json!({"key": "i", "modifiers": ["command"]}),
    ));
    assert_eq!(s.fake.edits().len(), before + 1);
}

/// A block wider than the canvas (it runs past the right edge) is clicked
/// in the part that shows; a block wholly out of view is still refused.
#[gpui::test]
fn a_partly_scrolled_out_element_is_clicked_where_it_shows(cx: &mut TestAppContext) {
    use vizdaw_app::testing::block_row;
    const BAR: i64 = 61_440;
    let f = demo_fake();
    // Twelve bars at the default zoom: far wider than the canvas.
    f.set_blocks(3, 31, vec![block_row(0, 12 * BAR, &[1])]);
    f.set_blocks(3, 30, vec![block_row(40 * BAR, 41 * BAR, &[2])]);
    let s = setup(cx, f);
    ok(call(&s, cx, "app.new_demo", json!({})));
    let tree = ok(call(&s, cx, "ui.tree", json!({})));
    let find = |prefix: &str| {
        tree["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["label"].as_str().is_some_and(|l| l.starts_with(prefix)))
            .cloned()
    };
    let canvas = node(&tree, "group", "Arrangement");
    let wide = find("Block on Chords").expect("the wide block");
    let right =
        |n: &Value| n["frame"]["x"].as_f64().unwrap() + n["frame"]["width"].as_f64().unwrap();
    assert!(
        right(&wide) > right(&canvas),
        "it runs past the edge: {wide}"
    );
    let r = ok(call(&s, cx, "ui.click", json!({"element": wide["id"]})));
    assert!(r["x"].as_f64().unwrap() < right(&canvas), "{r}");
    let sel = ok(call(&s, cx, "state.get", json!({"target": "selection"})));
    assert_eq!(sel["events"], json!([1]), "{sel}");
    // Bar 41 is wholly past the right edge: the canvas records only the
    // blocks in view, so it has no node, and a click by an ID made for it
    // is refused (the header test above covers a recorded node wholly
    // clipped).
    assert!(find("Block on Groove").is_none());
    let groove_id =
        core_control::element::element_id(&[3, 0, 1], "button", "Block on Groove, bar 41, 1 event");
    let e = call(&s, cx, "ui.click", json!({"element": groove_id})).unwrap_err();
    assert_eq!(e.code, ErrorCode::NoElement);
    let sel = ok(call(&s, cx, "state.get", json!({"target": "selection"})));
    assert_eq!(sel["events"], json!([1]), "nothing else was clicked: {sel}");
}

/// The Piano Roll over the channel: a click on a note element selects
/// it (with its track) and gives the canvas the keyboard; `ui.key`
/// Delete then deletes the selected note (not the key bindings' step
/// entry), as Forward Delete does.
#[gpui::test]
fn channel_delete_goes_to_the_roll(cx: &mut TestAppContext) {
    use vizdaw_ffi::edit::{EditCommand, EventEdit};
    let s = setup(cx, vizdaw_app::testing::roll_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    // On Chords' block alone, so its two notes are in view.
    let chords = node_id(&s, cx, "button", "Block on Chords, bar 1, 1 event");
    ok(call(&s, cx, "ui.click", json!({"element": chords})));
    ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "editors.piano_roll"}),
    ));
    let tree = ok(call(&s, cx, "ui.tree", json!({})));
    let note = tree["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| {
            n["role"] == "button"
                && n["label"]
                    .as_str()
                    .is_some_and(|l| l.starts_with("Note E4, bar 1 beat 2"))
        })
        .cloned()
        .unwrap_or_else(|| panic!("no E4 note in {tree}"));
    ok(call(&s, cx, "ui.click", json!({"element": note["id"]})));
    let sel = ok(call(&s, cx, "state.get", json!({"target": "selection"})));
    assert_eq!(sel["events"], json!([2]), "{sel}");
    assert_eq!(sel["lanes"], json!([{"seq": 3, "lane": 31}]), "{sel}");
    s.fake.clear_calls();
    ok(call(&s, cx, "ui.key", json!({"key": "delete"})));
    assert_eq!(
        s.fake.edits(),
        [EditCommand::Event {
            edit: EventEdit::Delete { events: vec![2] }
        }]
    );
    ok(call(&s, cx, "ui.key", json!({"key": "forward_delete"})));
    assert_eq!(s.fake.edits().len(), 2, "{:?}", s.fake.edits());
}

/// A demo over the mixer fake (Synth 1, Bus 1 2, Master 0), its window open.
fn mixer_setup(cx: &mut TestAppContext) -> Setup {
    let s = setup(cx, mixer_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    s
}

fn layout(s: &Setup, cx: &mut TestAppContext) -> Value {
    ok(call(s, cx, "state.get", json!({"target": "layout"})))
}

/// The pane `side` of `main` in a `state.get layout` answer.
fn pane_of(l: &Value, main: &str, side: &str) -> Value {
    l["views"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["main"] == main)
        .and_then(|v| {
            v["panes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|p| p["pane"] == side)
        })
        .cloned()
        .unwrap_or_else(|| panic!("no {main} {side} pane in {l}"))
}

/// e2e `window_views_and_panes_over_the_channel`, the parts that need no
/// pane host: the defaults, the hostile `ui.pane` calls, ⌃1 and ⌃2, the
/// toggles and `ui.pane` answers.
#[gpui::test]
fn views_and_panes_over_the_channel(cx: &mut TestAppContext) {
    let s = mixer_setup(cx);
    let l = layout(&s, cx);
    assert_eq!(l["main"], "arrange", "{l}");
    let left = pane_of(&l, "arrange", "left");
    assert_eq!(
        (left["shown"].as_bool(), left["view"].as_str()),
        (Some(true), Some("strip"))
    );
    assert_eq!(pane_of(&l, "arrange", "bottom")["shown"], true);
    assert_eq!(pane_of(&l, "arrange", "right")["shown"], false);
    for side in ["left", "bottom", "right"] {
        assert_eq!(pane_of(&l, "mix", side)["shown"], false, "{side}");
    }
    assert_eq!(l["left_shows"], "nothing", "{l}");
    let windows = ok(call(&s, cx, "state.get", json!({"target": "windows"})));
    assert_eq!(windows["windows"][0]["kind"], "document", "{windows}");

    for params in [
        json!({}),
        json!({"pane": "left", "view": "mixer"}),
        json!({"pane": "bottom", "view": "mixer", "main": "mix"}),
        json!({"pane": "left", "size": "wide"}),
        json!({"pane": "left"}),
        json!({"pane": "right", "view": "piano_roll"}),
    ] {
        let e = call(
            &s,
            cx,
            "command.run",
            json!({"id": "ui.pane", "params": params}),
        )
        .unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidParams, "{params}: {}", e.message);
        if params["view"] == "piano_roll" {
            assert!(e.message.contains("piano_roll"), "{}", e.message);
        }
    }
    let e = call(&s, cx, "state.get", json!({"target": "panes"})).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidParams);
    assert_eq!(layout(&s, cx), l, "the hostile calls changed nothing");
    let after = ok(call(&s, cx, "state.get", json!({"target": "windows"})));
    assert_eq!(after["windows"], windows["windows"]);
    assert_eq!(after["alerts"], json!([]));

    let detail_kind = |s: &Setup, cx: &mut TestAppContext| {
        let e = ok(call(s, cx, "state.get", json!({"target": "editor"})));
        e["detail"]["kind"].clone()
    };
    let key = |s: &Setup, cx: &mut TestAppContext, k: &str, m: &str| {
        ok(call(s, cx, "ui.key", json!({"key": k, "modifiers": [m]})));
    };
    if cfg!(target_os = "macos") {
        key(&s, cx, "2", "control");
        assert_eq!(layout(&s, cx)["main"], "mix");
        key(&s, cx, "1", "control");
        assert_eq!(layout(&s, cx)["main"], "arrange");
    } else {
        // Off macOS Ctrl+2 is ⌘2's (the List), as the keyboard has it.
        key(&s, cx, "2", "control");
        assert_eq!(layout(&s, cx)["main"], "arrange");
        assert_eq!(detail_kind(&s, cx), "list");
    }
    // ⌘1 is the Piano Roll.
    key(&s, cx, "1", "command");
    assert_eq!(layout(&s, cx)["main"], "arrange");
    assert_eq!(detail_kind(&s, cx), "piano_roll");

    let ran = ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "ui.toggle_right"}),
    ));
    assert_eq!(ran["command"], "ui.toggle_right");
    assert_eq!(pane_of(&layout(&s, cx), "arrange", "right")["shown"], true);
    let ran = ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "ui.pane", "params": {
            "pane": "right", "view": "markers", "size": 300, "shown": true, "main": "mix"
        }}),
    ));
    assert_eq!(ran["status"], "right markers 300 shown", "{ran}");
    let l = layout(&s, cx);
    assert_eq!(l["main"], "arrange");
    let right = pane_of(&l, "mix", "right");
    assert_eq!(right["view"], "markers");
    assert_eq!(right["size"], 300.0);
    ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "ui.pane", "params": {"pane": "bottom", "view": "mixer"}}),
    ));
    assert_eq!(
        pane_of(&layout(&s, cx), "arrange", "bottom")["view"],
        "mixer"
    );
    assert_eq!(
        pane_of(&layout(&s, cx), "arrange", "bottom")["views"],
        json!([
            "piano_roll",
            "list",
            "strip_chart",
            "drum_grid",
            "step_editor",
            "audio_editor",
            "mixer"
        ])
    );
}

/// The windows `state.get windows` lists: (number, kind, title, key).
fn window_rows(s: &Setup, cx: &mut TestAppContext) -> Vec<(i64, String, String, bool)> {
    let w = ok(call(s, cx, "state.get", json!({"target": "windows"})));
    w["windows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| {
            (
                x["number"].as_i64().unwrap(),
                x["kind"].as_str().unwrap().to_owned(),
                x["title"].as_str().unwrap().to_owned(),
                x["key"].as_bool().unwrap(),
            )
        })
        .collect()
}

/// `window.mixer` over the channel opens the document's Mixer window once:
/// asked again, by the command or by ⌥⌘M (in either window), it comes to
/// the front and no second one opens. Its number names it for the other
/// window calls.
#[gpui::test]
fn window_mixer_opens_one_mixer_window(cx: &mut TestAppContext) {
    let s = mixer_setup(cx);
    // ⌥⌘M over the channel runs the command once (the key is not also
    // delivered to the window's binding).
    let typed = ok(call(
        &s,
        cx,
        "ui.key",
        json!({"key": "m", "modifiers": ["option", "command"]}),
    ));
    assert_eq!(typed["events"], 1, "{typed}");
    let ran = ok(call(&s, cx, "command.run", json!({"id": "window.mixer"})));
    assert_eq!(ran["command"], "window.mixer", "{ran}");
    let rows = window_rows(&s, cx);
    let kinds: Vec<&str> = rows.iter().map(|r| r.1.as_str()).collect();
    assert_eq!(kinds, ["document", "mixer"], "{rows:?}");
    let (mixer, _, title, key) = rows[1].clone();
    assert!(title.starts_with("Mixer \u{2014} "), "{title}");
    assert!(key, "the new Mixer window has the keyboard: {rows:?}");
    assert!(!rows[0].3, "{rows:?}");
    for again in [
        json!({"key": "m", "modifiers": ["option", "command"]}),
        json!({"key": "m", "modifiers": ["option", "command"], "window": mixer}),
    ] {
        ok(call(&s, cx, "command.run", json!({"id": "window.mixer"})));
        ok(call(&s, cx, "ui.key", again));
        let rows = window_rows(&s, cx);
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert_eq!(rows[1].0, mixer, "{rows:?}");
    }
    assert_eq!(documents(cx), 1);
    // The Mixer window's tree: the strips, and no transport bar (mixer
    // channel menu slice, design point 4).
    let tree = ok(call(&s, cx, "ui.tree", json!({"window": mixer})));
    assert_eq!(tree["window"], mixer);
    let labels: Vec<&str> = tree["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|n| n["label"].as_str())
        .collect();
    assert!(!labels.contains(&"Play"), "{labels:?}");
    assert!(labels.contains(&"Fader of Master"), "{labels:?}");
    // Its document's commands run from it.
    ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "transport.play_stop", "window": mixer}),
    ));
    let t = ok(call(
        &s,
        cx,
        "state.get",
        json!({"target": "transport", "window": mixer}),
    ));
    assert_eq!(t["playing"], true, "{t}");
}

/// `file.close` aimed at the Mixer window (by its number, or `key` while
/// it is key) closes the document's own window, and the Mixer window
/// with it: no window is left over a closed document.
#[gpui::test]
fn file_close_through_the_mixer_window_closes_the_document_window(cx: &mut TestAppContext) {
    for target in ["number", "key"] {
        let s = mixer_setup(cx);
        ok(call(&s, cx, "command.run", json!({"id": "window.mixer"})));
        let rows = window_rows(&s, cx);
        assert_eq!(rows.len(), 2, "{rows:?}");
        let window = if target == "number" {
            json!(rows[1].0)
        } else {
            assert!(rows[1].3, "the Mixer window is key: {rows:?}");
            json!("key")
        };
        ok(call(
            &s,
            cx,
            "command.run",
            json!({"id": "file.close", "window": window}),
        ));
        cx.update(|_| {});
        cx.run_until_parked();
        assert_eq!(documents(cx), 0, "{target}");
        assert!(window_rows(&s, cx).is_empty(), "{target}");
        assert!(cx.windows().is_empty(), "{target}: a window is left open");
    }
}

/// e2e `touch_writes_a_fader_over_the_channel`, the command part.
#[gpui::test]
fn automation_over_the_channel(cx: &mut TestAppContext) {
    let s = mixer_setup(cx);
    s.fake
        .set_automation_state(vizdaw_ffi::automation::AutomationStateRow {
            modes: modes_of(&s.fake.mixer_snapshot()),
            touched: vec![],
            touched_values: vec![],
            suspended: false,
            writing: false,
        });
    let a = ok(call(&s, cx, "state.get", json!({"target": "automation"})));
    assert_eq!(a["suspended"], false, "{a}");
    assert_eq!(a["modes"][0]["strip"], 1, "{a}");
    assert_eq!(a["modes"][0]["mode"], "read", "{a}");

    let ran = ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "automation.set_mode", "params": {"strips": "1", "mode": "touch"}}),
    ));
    assert_eq!(ran["command"], "automation.set_mode");
    s.fake.set_loudness(vizdaw_ffi::mixer::LiveLoudnessRow {
        integrated: Some(-14.16),
        ..Default::default()
    });
    let m = ok(call(&s, cx, "state.get", json!({"target": "mixer"})));
    assert_eq!(m["loudness"]["integrated_lufs"], -14.2, "{m}");
    assert!(m["loudness"]["momentary_lufs"].is_null(), "{m}");
    assert_eq!(m["strips"][0]["automation"], "touch", "{m}");
    assert_eq!(m["strips"][0]["name"], "Synth", "{m}");
    assert_eq!(m["strips"].as_array().unwrap().len(), 3);

    s.fake.fail_next(
        "gesture",
        VizError::Model {
            message: "unknown id strip999999".into(),
        },
    );
    let gesture = |params: Value| json!({"id": "automation.gesture", "params": params});
    let e = call(
        &s,
        cx,
        "command.run",
        gesture(json!({"target": "fader:999999", "phase": "touch"})),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::Failed, "{}", e.message);
    let e = call(
        &s,
        cx,
        "command.run",
        gesture(json!({"target": "fader:1", "phase": "value", "value": "nan"})),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidParams);
    let e = call(
        &s,
        cx,
        "command.run",
        gesture(json!({"target": "fader", "phase": "touch"})),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidParams);

    ok(call(
        &s,
        cx,
        "command.run",
        gesture(json!({"target": "fader:1", "phase": "touch", "value": "0.5"})),
    ));
    for v in ["0.55", "0.6", "0.65", "0.7"] {
        ok(call(
            &s,
            cx,
            "command.run",
            gesture(json!({"target": "fader:1", "phase": "value", "value": v})),
        ));
    }
    assert_eq!(
        s.fake.holders(),
        vec![vizdaw_ffi::automation::GestureHolderRow::Channel; 5]
    );
    s.fake
        .set_automation_state(vizdaw_ffi::automation::AutomationStateRow {
            modes: modes_of(&s.fake.mixer_snapshot()),
            touched: vec![vizdaw_ffi::events::AutomationTargetRow::StripFader { strip: 1 }],
            touched_values: vec![0.7],
            suspended: false,
            writing: true,
        });
    let a = ok(call(&s, cx, "state.get", json!({"target": "automation"})));
    assert_eq!(a["touched"], json!(["fader:1"]), "{a}");
    let before = s.fake.snap().version;
    ok(call(
        &s,
        cx,
        "command.run",
        gesture(json!({"target": "fader:1", "phase": "release"})),
    ));
    assert!(
        s.fake.snap().version > before,
        "the release landed the step"
    );
    let doc = ok(call(&s, cx, "state.get", json!({"target": "document"})));
    assert_eq!(
        doc["version"].as_u64(),
        Some(s.fake.snap().version),
        "{doc}"
    );

    s.fake.set_channel_touches(2);
    let ran = ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "automation.release_all"}),
    ));
    assert_eq!(ran["status"], "Released 2 touches.", "{ran}");
}

/// e2e `default_eq_and_new_bus_over_the_channel`, the New Bus part.
#[gpui::test]
fn new_bus_over_the_channel(cx: &mut TestAppContext) {
    let s = mixer_setup(cx);
    let ran = ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "mixer.new_bus", "params": {"strip": 1}}),
    ));
    assert_eq!(ran["status"], "Bus 2", "{ran}");
    let m = ok(call(&s, cx, "state.get", json!({"target": "mixer"})));
    let synth = &m["strips"][0];
    assert_eq!(synth["sends"].as_array().map(Vec::len), Some(1), "{m}");
    let ran = ok(call(&s, cx, "command.run", json!({"id": "mixer.new_bus"})));
    assert_eq!(ran["status"], "Bus 3", "{ran}");
    let e = call(
        &s,
        cx,
        "command.run",
        json!({"id": "mixer.new_bus", "params": {"strip": 0}}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidParams);
    assert_eq!(e.message, "Master has no sends.");
    // A refused mixer read is the state call's failure, Busy its `busy`.
    s.fake.fail_next(
        "mixer",
        VizError::Busy {
            message: "editor opening".into(),
        },
    );
    let e = call(&s, cx, "state.get", json!({"target": "mixer"})).unwrap_err();
    assert_eq!(e.code, ErrorCode::Busy);
}

// Slice 8a: recording and step entry over the channel.

/// The demo with Song (3)'s two tracks armed: Groove an audio input,
/// Chords a MIDI one.
fn armed_fake() -> FakeSession {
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

fn run_id(
    s: &Setup,
    cx: &mut TestAppContext,
    id: &str,
    params: Value,
) -> Result<Value, ControlError> {
    call(s, cx, "command.run", json!({"id": id, "params": params}))
}

fn refusal(r: Result<Value, ControlError>) -> (ErrorCode, String) {
    let e = r.expect_err("a refusal");
    (e.code, e.message)
}

/// No alert anywhere: the windows', the document's.
fn no_alert(s: &Setup, cx: &mut TestAppContext) {
    let w = ok(call(s, cx, "state.get", json!({"target": "windows"})));
    let d = ok(call(s, cx, "state.get", json!({"target": "document"})));
    assert_eq!(
        (w["alerts"].clone(), d["alert"].clone()),
        (json!([]), Value::Null)
    );
}

/// Record, its loop passes and Record Options: each id's answer and
/// refusal kind; `state.get record` follows the pass.
#[gpui::test]
fn record_commands_answer_over_the_channel(cx: &mut TestAppContext) {
    let s = setup(cx, armed_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    let idle = ok(call(&s, cx, "state.get", json!({"target": "record"})));
    assert_eq!(idle["recording"], false, "{idle}");
    assert!(idle.get("doc").is_some(), "{idle}");

    // Record Options: all or nothing.
    ok(run_id(
        &s,
        cx,
        "record.set",
        json!({"replace": true, "count_in": 2, "pre_roll": 1, "loop": false}),
    ));
    for hostile in [
        json!({"count_in": 9}),
        json!({"pre_roll": -1}),
        json!({"replace": "yes"}),
        json!({"loudness": 3}),
    ] {
        assert_eq!(
            refusal(run_id(&s, cx, "record.set", hostile.clone())).0,
            ErrorCode::InvalidParams,
            "{hostile}"
        );
    }
    // Keep and discard act on loop passes only.
    assert_eq!(
        refusal(run_id(&s, cx, "record.keep_pass", json!({}))),
        (
            ErrorCode::Unavailable,
            "Keep and discard act on loop passes while recording.".into()
        )
    );

    ok(run_id(&s, cx, "transport.record", json!({})));
    assert_eq!(s.fake.count("record(3)"), 1);
    let r = ok(call(&s, cx, "state.get", json!({"target": "record"})));
    assert_eq!(r["recording"], true, "{r}");
    assert_eq!(r["spec"]["replace"], true, "{r}");
    assert_eq!(r["spec"]["count_in"], 2, "{r}");
    assert_eq!(r["spec"]["pre_roll"], 1, "{r}");
    // Record Options wait while a pass records.
    assert_eq!(
        refusal(run_id(&s, cx, "record.set", json!({"replace": false}))),
        (ErrorCode::Unavailable, "Stop recording first.".into())
    );
    ok(run_id(&s, cx, "transport.record", json!({})));
    let r = ok(call(&s, cx, "state.get", json!({"target": "record"})));
    assert_eq!(r["recording"], false, "{r}");
    no_alert(&s, cx);
}

/// `record.recover`: nothing to recover is unavailable; Trash answers and
/// never shows the Recovered Recordings alert; a hostile action is
/// refused before the core is asked.
#[gpui::test]
fn record_recover_answers_without_the_alert(cx: &mut TestAppContext) {
    let s = setup(cx, armed_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    assert_eq!(
        refusal(run_id(
            &s,
            cx,
            "record.recover",
            json!({"action": "import"})
        )),
        (
            ErrorCode::Unavailable,
            "There are no recovered recordings.".into()
        )
    );
    let file = vizdaw_ffi::record::RecoveredFileRow {
        path: "Media/Recorded/a.caf".into(),
        frames: 10,
        size_known: false,
        readable: true,
    };
    s.fake.set_recovered_files(vec![file.clone()]);
    for hostile in [json!({}), json!({"action": "Trash"}), json!({"action": 1})] {
        assert_eq!(
            refusal(run_id(&s, cx, "record.recover", hostile.clone())).0,
            ErrorCode::InvalidParams,
            "{hostile}"
        );
    }
    assert_eq!(s.fake.count("recover_recordings(false)"), 0);
    ok(run_id(&s, cx, "record.recover", json!({"action": "trash"})));
    assert_eq!(s.fake.count("recover_recordings(false)"), 1);
    no_alert(&s, cx);
    // A file left in place: its problem line is the answer.
    s.fake.set_recovered_files(vec![file]);
    let line = "Media/Recorded/a.caf: not moved to the Trash (Permission denied (os error 13))";
    s.fake.set_idle_problems(vec![line.into()]);
    assert_eq!(
        refusal(run_id(&s, cx, "record.recover", json!({"action": "trash"}))),
        (ErrorCode::Failed, line.into())
    );
    no_alert(&s, cx);
}

/// The marker chores and MIDI injection: one undo step each for the
/// markers; hostile params refused; injection with nothing to take it is
/// unavailable, bad hex invalid.
#[gpui::test]
fn markers_and_midi_inject_over_the_channel(cx: &mut TestAppContext) {
    let s = setup(cx, armed_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    let added = ok(run_id(
        &s,
        cx,
        "marker.add",
        json!({"seq": 3, "tick": BAR, "name": "Verse"}),
    ));
    assert_eq!(added["undo"], "Add Marker", "{added}");
    let renamed = ok(run_id(
        &s,
        cx,
        "marker.rename",
        json!({"seq": 3, "index": 1, "name": "Chorus"}),
    ));
    assert_eq!(renamed["undo"], "Rename Marker", "{renamed}");
    let removed = ok(run_id(
        &s,
        cx,
        "marker.remove",
        json!({"seq": 3, "index": 1}),
    ));
    assert_eq!(removed["undo"], "Remove Marker", "{removed}");
    assert_eq!(s.fake.chores_run().len(), 3);
    for (id, hostile) in [
        ("marker.add", json!({"seq": 3, "tick": 0, "name": ""})),
        ("marker.add", json!({"seq": 3, "tick": -1, "name": "A"})),
        (
            "marker.add",
            json!({"seq": 3, "tick": 0, "name": "x".repeat(65)}),
        ),
        ("marker.rename", json!({"seq": 3, "index": 0, "name": "A"})),
        ("marker.remove", json!({"seq": "3", "index": 1})),
    ] {
        assert_eq!(
            refusal(run_id(&s, cx, id, hostile.clone())).0,
            ErrorCode::InvalidParams,
            "{id} {hostile}"
        );
    }
    assert_eq!(s.fake.chores_run().len(), 3);

    assert_eq!(
        refusal(run_id(
            &s,
            cx,
            "midi.inject",
            json!({"port": "Keys", "bytes": "90 3c 64"})
        )),
        (
            ErrorCode::Unavailable,
            "Play or record first: this document does not hold the audio engine.".into()
        )
    );
    s.fake.set_inject_taken(true);
    ok(run_id(
        &s,
        cx,
        "midi.inject",
        json!({"port": "Keys", "bytes": "90 3c 64"}),
    ));
    assert_eq!(
        s.fake.injected().last(),
        Some(&("Keys".to_owned(), vec![0x90, 0x3c, 0x64]))
    );
    for hostile in [
        json!({"port": "Keys", "bytes": "9g"}),
        json!({"port": "Keys", "bytes": "903"}),
        json!({"port": "Keys"}),
    ] {
        assert_eq!(
            refusal(run_id(&s, cx, "midi.inject", hostile.clone())).0,
            ErrorCode::InvalidParams,
            "{hostile}"
        );
    }
    assert_eq!(s.fake.injected().len(), 2);
    no_alert(&s, cx);
}

/// The click over the channel: `state.get transport` shows it; a level
/// out of range ("6") is refused and changes nothing.
#[gpui::test]
fn the_click_reaches_state_get_transport(cx: &mut TestAppContext) {
    use vizdaw_ffi::{ClickModeRow, ClickRow};
    let fake = armed_fake();
    fake.set_click_row(ClickRow {
        on: false,
        level_db: -6.0,
        mode: ClickModeRow::PlayAndRecord,
    });
    let s = setup(cx, fake);
    ok(call(&s, cx, "app.new_demo", json!({})));
    ok(run_id(&s, cx, "transport.click", json!({"on": true})));
    ok(run_id(
        &s,
        cx,
        "transport.set_click_level",
        json!({"level_db": "-12"}),
    ));
    ok(run_id(
        &s,
        cx,
        "transport.set_click_mode",
        json!({"mode": "record_only"}),
    ));
    let t = ok(call(&s, cx, "state.get", json!({"target": "transport"})));
    assert_eq!(
        t["click"],
        json!({"on": true, "level_db": -12.0, "mode": "record_only"}),
        "{t}"
    );
    let runs = s.fake.clicks_run().len();
    assert_eq!(
        refusal(run_id(
            &s,
            cx,
            "transport.set_click_level",
            json!({"level_db": "6"})
        ))
        .0,
        ErrorCode::InvalidParams
    );
    assert_eq!(s.fake.clicks_run().len(), runs);
    let t = ok(call(&s, cx, "state.get", json!({"target": "transport"})));
    assert_eq!(t["click"]["level_db"], -12.0, "{t}");
}

/// `state.get input`: the input's facts and each channel's peak since the
/// last read.
#[gpui::test]
fn state_get_input_reads_the_input(cx: &mut TestAppContext) {
    let s = setup(cx, armed_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    s.fake.set_input_levels(vec![0.5, 0.25, 0.0]);
    let i = ok(call(&s, cx, "state.get", json!({"target": "input"})));
    assert!(
        i.get("channels").is_some() && i.get("device").is_some(),
        "{i}"
    );
    assert_eq!(i["levels"], json!([0.5, 0.25, 0.0]), "{i}");
    let again = ok(call(&s, cx, "state.get", json!({"target": "input"})));
    assert_eq!(again["levels"], json!([0.0, 0.0, 0.0]), "{again}");
}

/// `state.get input` and the header meters both see a scripted peak: one
/// core read (which resets the core's peaks) feeds both holds, whichever
/// reader comes first (slice 8c Task 2; 8a Task 6 carry).
#[gpui::test]
fn state_get_input_and_the_meters_both_see_a_scripted_peak(cx: &mut TestAppContext) {
    let s = setup(cx, armed_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    let doc = cx.update(|cx| AppState::global(cx).read(cx).windows()[0].doc);
    let meter = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let s = AppState::global(cx).read(cx);
            let d = s.store.document(doc).unwrap();
            (d.inputs().level(30), d.inputs().is_clipped(30))
        })
    };
    // The armed audio track meters: the poll runs fast while stopped.
    let every = cx.update(|cx| AppState::global(cx).read(cx).poll_interval(doc));
    assert_eq!(every, Some(std::time::Duration::from_millis(33)));
    // The channel reads first; the meters still see the peak.
    s.fake.set_input_levels(vec![1.25, 0.5]);
    let i = ok(call(&s, cx, "state.get", json!({"target": "input"})));
    assert_eq!(i["levels"], json!([1.25, 0.5]), "{i}");
    cx.update(|cx| AppState::global(cx).update(cx, |s, _| s.poll(doc)));
    assert_eq!(meter(cx), (1.25, true));
    // The meters read first; the channel still sees the peak.
    s.fake.set_input_levels(vec![0.25, 1.5]);
    cx.update(|cx| AppState::global(cx).update(cx, |s, _| s.poll(doc)));
    assert_eq!(meter(cx).0, 1.5);
    let i = ok(call(&s, cx, "state.get", json!({"target": "input"})));
    assert_eq!(i["levels"], json!([0.25, 1.5]), "{i}");
    let again = ok(call(&s, cx, "state.get", json!({"target": "input"})));
    assert_eq!(again["levels"], json!([0.0, 0.0]), "{again}");
}

/// `lane.set_input` and `lane.set_monitor` over the channel: lane edits,
/// one undo step each; hostile or mismatched parameters are
/// `invalid_params`; an input change while a pass records is `busy`.
#[gpui::test]
fn lane_set_input_and_monitor_over_the_channel(cx: &mut TestAppContext) {
    let s = setup(cx, armed_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    // The model edit is the translator table's (gap slice Task 13), which
    // `translate_routing` checks value by value: the channel forwards the
    // command and its arguments.
    ok(run_id(
        &s,
        cx,
        "lane.set_input",
        json!({"seq": 3, "lane": 31, "kind": "midi", "port": "Keys", "midi_channel": 2}),
    ));
    ok(run_id(
        &s,
        cx,
        "lane.set_monitor",
        json!({"seq": 3, "lane": 30, "mode": "input"}),
    ));
    let made = s.fake.translated_run();
    assert_eq!(
        made.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(),
        ["lane.set_input", "lane.set_monitor"]
    );
    assert!(s.fake.edits().is_empty(), "no edit of the app's own");
    let edits = s.fake.translated_run().len();
    for params in [
        json!({"seq": 3, "lane": 30, "kind": "video"}),
        json!({"seq": 3, "lane": 30, "kind": "audio", "channel": 0}),
        json!({"seq": 3, "lane": 30, "kind": "audio", "port": "Keys"}),
        json!({"seq": 3, "lane": 30, "kind": "midi", "stereo": true}),
        json!({"seq": 3, "lane": 30}),
    ] {
        assert_eq!(
            refusal(run_id(&s, cx, "lane.set_input", params.clone())).0,
            ErrorCode::InvalidParams,
            "{params}"
        );
    }
    assert_eq!(
        refusal(run_id(
            &s,
            cx,
            "lane.set_monitor",
            json!({"seq": 3, "lane": 30, "mode": "loud"})
        ))
        .0,
        ErrorCode::InvalidParams
    );
    assert_eq!(s.fake.translated_run().len(), edits);
    // While a scripted pass records, the core refuses an input change.
    ok(run_id(&s, cx, "transport.record", json!({})));
    assert_eq!(
        refusal(run_id(
            &s,
            cx,
            "lane.set_input",
            json!({"seq": 3, "lane": 30, "kind": "audio", "channel": 2})
        )),
        (
            ErrorCode::Busy,
            vizdaw_ffi::session::RECORDING_LANES.to_owned()
        )
    );
    assert_eq!(s.fake.translated_run().len(), edits);
    ok(run_id(&s, cx, "transport.record", json!({})));
    no_alert(&s, cx);
}

/// Step entry over the channel: `state.get editor` shows it and the
/// transport marks; `step.notes` enters a chord; a bad pitch list is
/// refused; each step id answers, and refuses while step entry is off.
#[gpui::test]
fn step_entry_and_the_marks_reach_state_get_editor(cx: &mut TestAppContext) {
    use vizdaw_ffi::step::StepInputRow;
    let s = setup(cx, armed_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    let e = ok(call(&s, cx, "state.get", json!({"target": "editor"})));
    assert_eq!(e["step"], Value::Null, "{e}");
    // A new document overdubs; the punch is 4 bars from 0.
    assert_eq!(e["transport"]["overdub"], true, "{e}");
    assert_eq!(e["transport"]["punch_out"], 4 * BAR, "{e}");
    assert_eq!(
        refusal(run_id(&s, cx, "step.eighth", json!({}))),
        (
            ErrorCode::Unavailable,
            "Step entry is off (MIDI > Step Entry).".into()
        )
    );
    ok(run_id(&s, cx, "transport.fast_forward", json!({})));
    ok(run_id(&s, cx, "locator.set_2", json!({})));
    ok(run_id(&s, cx, "transport.punch", json!({"on": true})));
    let e = ok(call(&s, cx, "state.get", json!({"target": "editor"})));
    assert_eq!(e["transport"]["locators"][2], BAR, "{e}");
    assert_eq!(e["transport"]["locators"][1], Value::Null, "{e}");
    assert_eq!(e["transport"]["punch"], true, "{e}");

    ok(run_id(&s, cx, "step.entry", json!({})));
    let e = ok(call(&s, cx, "state.get", json!({"target": "editor"})));
    assert_eq!(e["step"]["seq"], 3, "{e}");
    assert_eq!(e["step"]["value"], "quarter", "{e}");
    assert_eq!(e["step"]["tick"], BAR, "{e}");
    ok(run_id(&s, cx, "step.eighth", json!({})));
    ok(run_id(&s, cx, "step.dot", json!({})));
    let e = ok(call(&s, cx, "state.get", json!({"target": "editor"})));
    assert_eq!(
        (e["step"]["value"].clone(), e["step"]["dotted"].clone()),
        (json!("eighth"), json!(true)),
        "{e}"
    );
    let entered = ok(run_id(&s, cx, "step.notes", json!({"pitches": "C4 E4 G4"})));
    assert_eq!(entered["undo"], "Step Entry", "{entered}");
    assert!(matches!(
        s.fake.step_inputs().last(),
        Some((3, _, StepInputRow::Notes { .. }))
    ));
    let e = ok(call(&s, cx, "state.get", json!({"target": "editor"})));
    assert_eq!(e["step"]["steps"], 1, "{e}");
    let steps = s.fake.step_inputs().len();
    assert_eq!(
        refusal(run_id(&s, cx, "step.notes", json!({"pitches": "C4 H9"}))).0,
        ErrorCode::Failed
    );
    assert_eq!(
        refusal(run_id(&s, cx, "step.notes", json!({}))).0,
        ErrorCode::InvalidParams
    );
    assert_eq!(s.fake.step_inputs().len(), steps);
    ok(run_id(&s, cx, "step.entry", json!({"on": false})));
    let e = ok(call(&s, cx, "state.get", json!({"target": "editor"})));
    assert_eq!(e["step"], Value::Null, "{e}");
    no_alert(&s, cx);
}

/// `ui.key` finds a key's command as the keyboard does: step entry's
/// chords first while it is on, the number row the locators' while
/// "reserve number row" is on; Delete is Delete Last Step even with the
/// Piano Roll's keyboard.
#[gpui::test]
fn ui_key_looks_up_step_entry_and_the_reserved_row(cx: &mut TestAppContext) {
    use vizdaw_ffi::step::{NoteValueRow, StepInputRow};
    let s = setup(cx, armed_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    ok(run_id(&s, cx, "transport.fast_forward", json!({})));
    ok(run_id(&s, cx, "locator.set_2", json!({})));
    ok(run_id(&s, cx, "transport.return_to_start", json!({})));
    // Off: 2 goes to locator 2.
    ok(call(&s, cx, "ui.key", json!({"key": "2"})));
    assert_eq!(tick_now(&s, cx), BAR);
    ok(run_id(&s, cx, "transport.return_to_start", json!({})));
    // T: step entry on; 2 is a half note, not the locator.
    ok(call(&s, cx, "ui.key", json!({"key": "t"})));
    let e = ok(call(&s, cx, "state.get", json!({"target": "editor"})));
    assert_eq!(e["step"]["value"], "quarter", "{e}");
    ok(call(&s, cx, "ui.key", json!({"key": "2"})));
    assert_eq!(tick_now(&s, cx), 0);
    assert_eq!(
        s.fake.step_inputs().last().map(|i| i.2.clone()),
        Some(StepInputRow::Value {
            value: NoteValueRow::Half
        })
    );
    // 0 a rest, Delete takes it back.
    ok(call(&s, cx, "ui.key", json!({"key": "0"})));
    assert_eq!(
        s.fake.step_inputs().last().map(|i| i.2.clone()),
        Some(StepInputRow::Rest)
    );
    ok(call(&s, cx, "ui.key", json!({"key": "delete"})));
    assert_eq!(
        s.fake.step_inputs().last().map(|i| i.2.clone()),
        Some(StepInputRow::DeleteLast)
    );
    // Reserved: 2 is the locator's again, step entry still on.
    cx.update(|cx| {
        AppState::global(cx).update(cx, |a, _| a.prefs.set_reserve_number_row(true).unwrap());
    });
    let steps = s.fake.step_inputs().len();
    ok(call(&s, cx, "ui.key", json!({"key": "2"})));
    assert_eq!(tick_now(&s, cx), BAR);
    assert_eq!(s.fake.step_inputs().len(), steps);
    // `.` is still Dotted (not on the number row).
    ok(call(&s, cx, "ui.key", json!({"key": "."})));
    assert_eq!(
        s.fake.step_inputs().last().map(|i| i.2.clone()),
        Some(StepInputRow::Dot)
    );
    ok(call(&s, cx, "ui.key", json!({"key": "t"})));
    let e = ok(call(&s, cx, "state.get", json!({"target": "editor"})));
    assert_eq!(e["step"], Value::Null, "{e}");
}

/// During step entry the channel's Delete is Delete Last Step even while
/// the Piano Roll has the keyboard; Forward Delete still deletes notes.
#[gpui::test]
fn channel_delete_is_delete_last_step_over_the_roll(cx: &mut TestAppContext) {
    use vizdaw_ffi::step::StepInputRow;
    let s = setup(cx, vizdaw_app::testing::roll_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    let chords = node_id(&s, cx, "button", "Block on Chords, bar 1, 1 event");
    ok(call(&s, cx, "ui.click", json!({"element": chords})));
    ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "editors.piano_roll"}),
    ));
    let tree = ok(call(&s, cx, "ui.tree", json!({})));
    let note = tree["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| {
            n["role"] == "button"
                && n["label"]
                    .as_str()
                    .is_some_and(|l| l.starts_with("Note E4, bar 1 beat 2"))
        })
        .cloned()
        .unwrap_or_else(|| panic!("no E4 note in {tree}"));
    ok(call(&s, cx, "ui.click", json!({"element": note["id"]})));
    ok(run_id(&s, cx, "step.entry", json!({"on": true})));
    s.fake.clear_calls();
    ok(call(&s, cx, "ui.key", json!({"key": "delete"})));
    assert!(s.fake.edits().is_empty(), "{:?}", s.fake.edits());
    assert_eq!(
        s.fake.step_inputs().last().map(|i| i.2.clone()),
        Some(StepInputRow::DeleteLast)
    );
    ok(call(&s, cx, "ui.key", json!({"key": "forward_delete"})));
    assert_eq!(s.fake.edits().len(), 1, "{:?}", s.fake.edits());
}

#[gpui::test]
fn audio_set_runs_without_a_document(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    assert_eq!(documents(cx), 0);
    let r = ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "audio.set", "params": {"latency_trim": -12}}),
    ));
    assert_eq!(r["command"], "audio.set");
    let e = call(
        &s,
        cx,
        "command.run",
        json!({"id": "audio.set", "params": {"buffer_frames": 100}}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidParams);
    assert!(e.message.starts_with("audio.set: give "), "{}", e.message);
}

#[gpui::test]
fn audio_set_saves_the_buffer_size(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "audio.set", "params": {"buffer_frames": 256}}),
    ));
    let saved = cx.update(|cx| {
        AppState::global(cx)
            .read(cx)
            .prefs
            .raw("audio")
            .and_then(|v| v.get("bufferFrames").cloned())
    });
    assert_eq!(saved, Some(json!(256)));
    let shown = cx.update(|cx| AppState::global(cx).read(cx).audio.settings().buffer_frames);
    assert_eq!(shown, 256);
}

// The plug-in verbs and the Plugin Manager (slice 10a Task 7).

/// `mixer.add_insert` and its kin run through the core's `run_mixer`
/// over the channel; the reply's status is the registry's title, the
/// core's refusal the `failed` reply verbatim; a new plug-in instrument
/// track is named in the status.
#[gpui::test]
fn add_insert_over_the_channel_runs_the_core_mixer_edit(cx: &mut TestAppContext) {
    let s = setup(cx, mixer_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    let ran = ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "mixer.add_insert", "params": {"strip": 1, "plugin": "multi-q"}}),
    ));
    assert_eq!(ran["command"], "mixer.add_insert");
    assert_eq!(ran["status"], "Add Insert");
    assert_eq!(
        s.fake
            .run_mixers()
            .iter()
            .map(|(id, _)| id.as_str())
            .collect::<Vec<_>>(),
        ["mixer.add_insert"]
    );
    for (id, params, title) in [
        ("mixer.remove_insert", json!({"slot": 7}), "Remove Insert"),
        (
            "mixer.move_insert",
            json!({"slot": 7, "index": 1}),
            "Move Insert",
        ),
        (
            "mixer.set_bypass",
            json!({"slot": 7, "bypass": true}),
            "Bypass Insert",
        ),
        (
            "mixer.set_eq",
            json!({"strip": 1, "plugin": "multi-q"}),
            "Set EQ",
        ),
        (
            "mixer.set_param",
            json!({"slot": 7, "param": 0, "value": "0.5"}),
            "Set Plug-in Parameter",
        ),
    ] {
        let ran = ok(call(
            &s,
            cx,
            "command.run",
            json!({"id": id, "params": params}),
        ));
        assert_eq!(ran["status"], title, "{id}");
    }
    // The core's refusal, in its words.
    const NONE: &str = "No installed plug-in is clap:vizdaw.e2e.none.";
    s.fake.set_call_error(
        "run_mixer",
        Some(VizError::Model {
            message: NONE.into(),
        }),
    );
    let e = call(
        &s,
        cx,
        "command.run",
        json!({"id": "mixer.add_insert",
               "params": {"strip": 1, "plugin": "clap:vizdaw.e2e.none"}}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::Failed);
    assert_eq!(e.message, NONE);
    s.fake.set_call_error("run_mixer", None);
    // A new plug-in instrument track: its name is the status.
    let ran = ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "track.new_plugin_instrument", "params": {"plugin": "built-in-synth"}}),
    ));
    let name = ran["status"].as_str().expect("a status").to_owned();
    assert!(name.starts_with("Inst "), "{ran}");
    let doc = ok(call(&s, cx, "state.get", json!({"target": "document"})));
    assert!(lane_names(&doc).contains(&name), "{doc}");
}

/// `ui.key` reaches the Plugin Manager by its number: typed into its
/// search field (focused by `element`), the table filters (slice 10a e2e:
/// a real scan lists more rows than the window shows).
#[gpui::test]
fn ui_key_types_into_the_plugin_managers_search(cx: &mut TestAppContext) {
    let s = setup(cx, mixer_fake());
    ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "window.plugin_manager"}),
    ));
    let handle = cx
        .update(|cx| AppState::global(cx).read(cx).plugin_manager_window)
        .expect("the window");
    let number = control::number(handle);
    let tree = ok(call(&s, cx, "ui.tree", json!({"window": number})));
    // At its least width (760) the toolbar fits: the field is in view.
    let field = node(&tree, "textfield", "Search");
    let right = field["frame"]["x"].as_f64().unwrap() + field["frame"]["width"].as_f64().unwrap();
    assert!(right <= 760., "the search field is cut off: {field}");
    let search = field["id"].as_str().unwrap().to_owned();
    let typed = ok(call(
        &s,
        cx,
        "ui.key",
        json!({"window": number, "element": search, "text": "gain"}),
    ));
    assert_eq!(typed["window"], number);
    cx.run_until_parked();
    let text = cx.update(|cx| handle.read(cx).unwrap().model().search.clone());
    assert_eq!(text, "gain");
    let tree = ok(call(&s, cx, "ui.tree", json!({"window": number})));
    assert_eq!(node(&tree, "textfield", "Search")["value"], "gain");
}

/// `window.plugin_manager` needs no document; a second call fronts the
/// one window; `state.get windows` lists it as `plugin_manager`; `ui.tree`
/// and `ui.click` reach its controls; the transport bar's button opens it.
#[gpui::test]
fn window_plugin_manager_opens_one_window_listed_as_plugin_manager(cx: &mut TestAppContext) {
    let s = setup(cx, mixer_fake());
    let ran = ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "window.plugin_manager"}),
    ));
    assert_eq!(ran["command"], "window.plugin_manager");
    assert_eq!(ran["doc"], Value::Null, "app-wide: no document");
    assert_eq!(ran["window"], Value::Null);
    ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "window.plugin_manager"}),
    ));
    let managers = |s: &Setup, cx: &mut TestAppContext| -> Vec<Value> {
        let w = ok(call(s, cx, "state.get", json!({"target": "windows"})));
        w["windows"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|w| w["kind"] == "plugin_manager")
            .cloned()
            .collect()
    };
    let listed = managers(&s, cx);
    assert_eq!(listed.len(), 1, "one Plugin Manager: {listed:?}");
    assert_eq!(listed[0]["title"], "Plugin Manager");
    assert_eq!(listed[0]["doc"], Value::Null);
    assert!(listed[0]["frame"]["width"].as_f64().unwrap() >= 760.);
    let number = listed[0]["number"].as_i64().unwrap();
    let handle = cx
        .update(|cx| AppState::global(cx).read(cx).plugin_manager_window)
        .expect("the window");
    assert_eq!(control::number(handle), number);

    // Its controls, through the tree and a click.
    let tree = ok(call(&s, cx, "ui.tree", json!({"window": number})));
    assert_eq!(tree["window"], number);
    node(&tree, "button", "Rescan All");
    let clap = node(&tree, "radio", "CLAP")["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let clicked = ok(call(
        &s,
        cx,
        "ui.click",
        json!({"window": number, "element": clap}),
    ));
    assert_eq!(clicked["window"], number);
    let format = cx.update(|cx| handle.read(cx).unwrap().model().format);
    assert_eq!(format, vizdaw_app::plugin_manager::FormatFilter::Clap);

    // The transport bar's Plugin Manager button opens it too.
    cx.update(|cx| handle.update(cx, |_, w, _| w.remove_window()).unwrap());
    cx.run_until_parked();
    assert!(managers(&s, cx).is_empty());
    ok(call(&s, cx, "app.new_demo", json!({})));
    let doc_window = cx.update(|cx| {
        AppState::global(cx)
            .read(cx)
            .document_windows()
            .next()
            .and_then(|w| w.document_window())
            .expect("a document window")
    });
    cx.update(|cx| {
        doc_window
            .update(cx, |v, window, cx| {
                v.press_command("window.plugin_manager", window, cx)
            })
            .unwrap()
    });
    cx.run_until_parked();
    assert_eq!(managers(&s, cx).len(), 1, "the bar's button opened it");
}

/// `state.get audio_editor` (plan 7c Ruling 10, slice 10f): the window's
/// document's editor, its region, boxes and zoom.
#[gpui::test]
fn state_get_audio_editor_answers(cx: &mut TestAppContext) {
    let s = setup(cx, vizdaw_app::testing::audio_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    let window = cx.update(|cx| cx.windows()[0]);
    let select = |cx: &mut TestAppContext, events: Vec<u64>| {
        cx.update(|cx| {
            AppState::global(cx).update(cx, |a, cx| {
                let doc = a.store.front().expect("a document");
                a.store.with_document(doc, |d, _| {
                    d.set_selection(vizdaw_ffi::selection::SelectionRow {
                        time_range: None,
                        lanes: vec![],
                        events,
                    })
                });
                cx.notify();
            })
        });
        cx.run_until_parked();
    };
    // A window 865 points wide leaves the canvas a 600-point wave rect,
    // Ruling 10's example (`fit(24_000, 48_000, 600, 96_000)`).
    cx.simulate_window_resize(window, gpui::size(gpui::px(865.), gpui::px(900.)));
    select(cx, vec![71]);
    cx.simulate_keystrokes(window, "secondary-5");
    cx.run_until_parked();
    let e = ok(call(&s, cx, "state.get", json!({"target": "audio_editor"})));
    assert_eq!(e["shown"], true, "{e}");
    assert_eq!(e["region"]["event"], 71, "{e}");
    assert_eq!(e["boxes"]["gain"], "0.0 dB");
    assert_eq!(e["boxes"]["start"], "0:00.500");
    assert_eq!(e["boxes"]["length"], "0:01.000");
    assert_eq!(e["frames_per_point"], 88.0, "{e}");
    assert_eq!(e["origin_frame"], 21_600.0, "{e}");
    select(cx, vec![]);
    let e = ok(call(&s, cx, "state.get", json!({"target": "audio_editor"})));
    assert_eq!(e["region"], Value::Null);
    assert_eq!(e["message"], vizdaw_app::audio_editor::EMPTY_MESSAGE);
    assert_eq!(e["boxes"], json!({}));
    let e = call(&s, cx, "state.get", json!({"target": "audio-editor"})).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidParams);
}

/// Slice 10g Task 5: the Region commands on the channel. Normalize with
/// no level names its dialog; with one it answers when the measure
/// starts and the undo label follows once it lands (Ruling 2); Crossfade
/// takes `length_ms` and `shape`. No sheet and no alert come up.
#[gpui::test]
fn region_commands_answer_on_the_channel(cx: &mut TestAppContext) {
    let s = setup(cx, vizdaw_app::testing::crossfade_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    let window = cx
        .update(|cx| cx.windows()[0])
        .downcast::<vizdaw_gpui::DocumentWindow>()
        .expect("the demo's window");
    cx.update(|cx| {
        AppState::global(cx).update(cx, |a, cx| {
            let doc = a.store.front().expect("a document");
            a.store.with_document(doc, |d, _| {
                d.set_selection(vizdaw_ffi::selection::SelectionRow {
                    time_range: None,
                    lanes: vec![vizdaw_ffi::edit::LaneRef { seq: 3, lane: 30 }],
                    events: vec![11],
                })
            });
            cx.notify();
        })
    });
    cx.run_until_parked();
    let nothing_up = |cx: &mut TestAppContext| {
        let sheet = window.read_with(cx, |v, _| v.sheet_label()).unwrap();
        assert_eq!(sheet, None, "no sheet under the channel");
        assert!(!cx.has_pending_prompt(), "no alert under the channel");
    };
    let e = call(&s, cx, "command.run", json!({"id": "region.normalize"})).unwrap_err();
    assert_eq!(e.code, ErrorCode::DialogRequired);
    assert_eq!(e.dialog.as_deref(), Some("Normalize"));
    nothing_up(cx);
    // The core's label for the step (the fake labels no edit itself).
    s.fake.set_undo_label(Some("Normalize"));
    ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "region.normalize", "params": {"peak_db": "-1"}}),
    ));
    cx.run_until_parked();
    assert_eq!(s.fake.normalizations(), [(vec![11], -1.0)]);
    let undo = cx.update(|cx| {
        let a = AppState::global(cx).read(cx);
        let doc = a.store.front().unwrap();
        a.store.document(doc).unwrap().snapshot().undo_label.clone()
    });
    assert_eq!(undo.as_deref(), Some("Normalize"));
    nothing_up(cx);
    s.fake.set_undo_label(Some("Crossfade"));
    let r = ok(call(
        &s,
        cx,
        "command.run",
        json!({
            "id": "region.crossfade",
            "params": {"length_ms": "100", "shape": "linear"}
        }),
    ));
    assert_eq!(r["undo"], "Crossfade", "{r}");
    assert_eq!(
        s.fake.edits().last(),
        Some(&vizdaw_ffi::edit::EditCommand::Audio {
            edit: vizdaw_ffi::edit::AudioEdit::Crossfade {
                event: 11,
                length: vizdaw_ffi::edit::CrossfadeLengthRow::Frames { frames: 4_800 },
                shape: vizdaw_ffi::events::FadeShapeRow::Linear,
            }
        })
    );
    nothing_up(cx);
}

/// Slice 10g Task 5: `region.reload_external` answers when the import it
/// started ends, as `media.import` does (`Ran::job`).
#[cfg_attr(
    windows,
    ignore = "the `app` parameter must end in .app (core-control schema), so an .exe is refused"
)]
#[gpui::test]
fn reload_external_answers_when_its_import_ends(cx: &mut TestAppContext) {
    use std::rc::Rc;
    use std::time::UNIX_EPOCH;
    use vizdaw_app::external::ExternalTools;
    use vizdaw_app::external::opener::FakeOpener;
    use vizdaw_app::external::watcher::{FakeClock, FakeProbe, FileStamp};
    use vizdaw_app::testing::EXTERNAL_COPY;

    let s = setup(cx, vizdaw_app::testing::region_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    let probe = Rc::new(FakeProbe::default());
    let stamp = |size: u64| FileStamp {
        size,
        modified: UNIX_EPOCH + Duration::from_secs(1_000),
    };
    probe.set(std::path::Path::new(EXTERNAL_COPY), stamp(1_000));
    let tools = ExternalTools {
        opener: Rc::new(FakeOpener::default()),
        probe: probe.clone(),
        clock: Rc::new(FakeClock::new()),
    };
    cx.update(|cx| {
        AppState::global(cx).update(cx, |a, cx| {
            let doc = a.store.front().expect("a document");
            a.store.with_document(doc, |d, _| {
                d.set_external_tools(tools);
                d.set_selection(vizdaw_ffi::selection::SelectionRow {
                    time_range: None,
                    lanes: vec![],
                    events: vec![71],
                })
            });
            cx.notify();
        })
    });
    cx.run_until_parked();
    // An editor the checks accept: a `.app` folder on macOS, an
    // executable file elsewhere (Ruling 6).
    let dir = tempfile::tempdir().unwrap();
    let editor = dir.path().join("Editor.app");
    if cfg!(target_os = "macos") {
        std::fs::create_dir_all(&editor).unwrap();
    } else {
        std::fs::write(&editor, "#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&editor, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    let app = editor.display().to_string();
    ok(call(
        &s,
        cx,
        "command.run",
        json!({"id": "region.open_external", "params": {"app": app}}),
    ));
    // The editor saved the copy: Reload starts the import, and the call
    // waits for it.
    probe.set(std::path::Path::new(EXTERNAL_COPY), stamp(2_000));
    let token = s
        .calls
        .push("command.run", json!({"id": "region.reload_external"}));
    cx.update(|cx| control::pump(&s.calls, cx));
    cx.run_until_parked();
    assert_eq!(
        s.calls.reply_to(token),
        None,
        "answered when the import ends"
    );
    assert_eq!(s.fake.applied_external(), [(71, EXTERNAL_COPY.to_owned())]);
    s.fake.set_job_state(5001, vizdaw_ffi::JobStateRow::Done);
    cx.update(|cx| control::pump(&s.calls, cx));
    cx.run_until_parked();
    let r = ok(s
        .calls
        .reply_to(token)
        .expect("answered once the job ended"));
    assert_eq!(r["command"], "region.reload_external", "{r}");
}

/// No sheet up in any document window.
fn no_sheet(cx: &mut TestAppContext) {
    let windows = cx.update(|cx| cx.windows());
    for w in windows {
        if let Some(h) = w.downcast::<vizdaw_gpui::DocumentWindow>() {
            let sheet = h.read_with(cx, |v, _| v.sheet_label()).unwrap();
            assert_eq!(sheet, None);
        }
    }
}

/// Slice 10h Task 4: the take commands, Make Mine and the routing
/// commands answer on the channel, with no sheet and no alert.
#[gpui::test]
fn track_commands_answer_on_the_channel(cx: &mut TestAppContext) {
    let s = setup(cx, vizdaw_app::testing::takes_fake());
    ok(call(&s, cx, "app.new_demo", json!({})));
    s.fake.bump(edited(&s.fake, "Set Active Take"));
    let r = ok(run_id(
        &s,
        cx,
        "track.choose_take",
        json!({"lane": 30, "take": 300}),
    ));
    assert_eq!(
        (&r["status"], &r["undo"]),
        (&json!("Take 1"), &json!("Set Active Take")),
        "{r}"
    );
    no_sheet(cx);
    no_alert(&s, cx);
    let edits = s.fake.edits().len();
    let (code, _) = refusal(run_id(
        &s,
        cx,
        "track.rename_take",
        json!({"lane": 30, "take": 301}),
    ));
    assert_eq!(code, ErrorCode::InvalidParams);
    assert_eq!(s.fake.edits().len(), edits);
    no_sheet(cx);
    no_alert(&s, cx);
    let r = ok(run_id(&s, cx, "track.make_mine", json!({"lane": 31})));
    assert_eq!(r["undo"], "Set Active Take", "no new step: {r}");
    no_sheet(cx);
    no_alert(&s, cx);
    assert_eq!(
        refusal(run_id(
            &s,
            cx,
            "lane.set_output",
            json!({"lane": 30, "output": 5}),
        )),
        (
            ErrorCode::Failed,
            "Only an audio track has an output.".to_owned()
        )
    );
    no_sheet(cx);
    no_alert(&s, cx);
}

/// Slice 10j Task 3: `window.media_pool` opens the document's pool window,
/// `media.compact` answers its undo step, and `media.rename` without a
/// name asks for the Rename Media dialog; none raises a sheet or an alert.
#[gpui::test]
fn media_commands_answer_on_the_channel(cx: &mut TestAppContext) {
    let s = setup(cx, vizdaw_app::testing::media_fake());
    let opened = ok(call(&s, cx, "app.new_demo", json!({})));
    let doc = opened["doc"].as_str().expect("a doc").to_owned();
    let kinds = |cx: &mut TestAppContext| -> Vec<(String, Value)> {
        let w = ok(call(&s, cx, "state.get", json!({"target": "windows"})));
        w["windows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| (r["kind"].as_str().unwrap().to_owned(), r["doc"].clone()))
            .collect()
    };
    assert!(kinds(cx).iter().all(|(k, _)| k != "media_pool"));
    ok(run_id(&s, cx, "window.media_pool", json!({})));
    let pools: Vec<_> = kinds(cx)
        .into_iter()
        .filter(|(k, _)| k == "media_pool")
        .collect();
    assert_eq!(pools, [("media_pool".to_owned(), json!(doc))]);
    // A second run adds none.
    ok(run_id(&s, cx, "window.media_pool", json!({})));
    assert_eq!(
        kinds(cx).iter().filter(|(k, _)| k == "media_pool").count(),
        1
    );
    no_alert(&s, cx);

    let r = ok(run_id(&s, cx, "media.compact", json!({})));
    assert_eq!(r["undo"], "Compact Media", "{r}");
    assert_eq!(s.fake.count("compact_media"), 1);
    // The channel's calls open no sheet, and offer no copies.
    no_sheet(cx);
    assert_eq!(s.fake.count("co_producer_copies"), 0);
    no_alert(&s, cx);

    let e = run_id(&s, cx, "media.rename", json!({"media": 3})).expect_err("a dialog");
    assert_eq!(e.code, ErrorCode::DialogRequired);
    assert_eq!(e.dialog.as_deref(), Some("Rename Media"));
    no_sheet(cx);
}

/// No test in this crate reaches the desktop's Trash (slice 10r Task 13
/// review M9): the core is built with its test hooks, as under `cargo test
/// --workspace`, so a real session's platform Trash refuses. The path does
/// not exist, so a build without the hooks fails here before any Trash is
/// touched.
#[test]
fn no_test_reaches_the_desktops_trash() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("never-made.caf");
    assert_eq!(
        vizdaw_ffi::retention::trash(None, &missing),
        Err("no trash folder in tests".to_string())
    );
}

/// A region row of the fake's script.
fn region_row(event: u64, lane: u64, name: &str) -> vizdaw_ffi::regions_read::RegionReadRow {
    vizdaw_ffi::regions_read::RegionReadRow {
        event,
        lane,
        kind: "audio".into(),
        name: name.into(),
        media: Some(4),
        tick: 0,
        length: 48_000,
        source_offset: 0,
        gain_db: "-3".into(),
        fade_in_ms: 10,
        fade_out_ms: 20,
        fade_in_shape: "linear".into(),
        fade_out_shape: "s_curve".into(),
        reference: None,
        mute: false,
        loop_count: 1,
        events: 0,
    }
}

#[gpui::test]
fn state_get_regions_answers(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    s.fake.set_regions(
        3,
        vec![
            region_row(500, 30, "Verse bass"),
            region_row(501, 31, "Pad"),
        ],
    );
    ok(call(&s, cx, "app.new_demo", json!({})));
    let doc_before = ok(call(&s, cx, "state.get", json!({"target": "document"})));
    let edits = s.fake.edits().len();
    let all = ok(call(
        &s,
        cx,
        "state.get",
        json!({"target": "regions", "seq": 3}),
    ));
    assert_eq!(all["seq"], json!(3));
    let rows = all["regions"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["event"], json!(500));
    assert_eq!(rows[0]["name"], json!("Verse bass"));
    assert_eq!(rows[0]["fade_out_shape"], json!("s_curve"));
    assert_eq!(rows[0]["gain_db"], json!("-3"));
    assert_eq!(rows[0]["reference"], Value::Null);
    // One track only.
    let one = ok(call(
        &s,
        cx,
        "state.get",
        json!({"target": "regions", "seq": 3, "lane": 31}),
    ));
    assert_eq!(one["regions"].as_array().unwrap().len(), 1);
    assert_eq!(one["regions"][0]["event"], json!(501));
    // A sequence with none.
    let none = ok(call(
        &s,
        cx,
        "state.get",
        json!({"target": "regions", "seq": 1}),
    ));
    assert_eq!(none["regions"], json!([]));
    // Hostile input is refused with the parameter named, and changes
    // nothing.
    for (params, param) in [
        (json!({"target": "regions", "seq": 99}), "seq"),
        (json!({"target": "regions", "seq": 3, "lane": 99}), "lane"),
        // Track 10 is sequence 1's.
        (json!({"target": "regions", "seq": 3, "lane": 10}), "lane"),
        (json!({"target": "regions", "seq": -1}), "seq"),
        (json!({"target": "regions", "seq": "3"}), "seq"),
        (json!({"target": "regions"}), "seq"),
        (json!({"target": "regions", "seq": 3, "lane": -2}), "lane"),
        (json!({"target": "mixer", "seq": 3}), "seq"),
    ] {
        let e = call(&s, cx, "state.get", params.clone()).unwrap_err();
        assert!(
            e.message.contains(&format!("`{param}`")),
            "{params}: {}",
            e.message
        );
    }
    let doc_after = ok(call(&s, cx, "state.get", json!({"target": "document"})));
    assert_eq!(doc_after, doc_before);
    assert_eq!(s.fake.edits().len(), edits);
}

/// Gap slice Task 19 (M1, M2, M6): `command.run` of `sequence.show` and
/// `selection.set` changes only what the window shows, `media.users`
/// answers the regions that use a media item; none edits the song, and a
/// sequence, track, event or media item the song lacks is refused naming
/// its parameter.
#[gpui::test]
fn the_new_reads_answer_on_the_channel(cx: &mut TestAppContext) {
    use vizdaw_ffi::{MediaOriginRow, MediaRow, MediaUseRow};
    let s = setup(cx, demo_fake());
    s.fake
        .set_events(1, 10, vec![vizdaw_app::testing::note_row(77, 0, 36)]);
    s.fake.set_media(vec![MediaRow {
        id: 4,
        name: "Vox".into(),
        path: "Media/Vox.caf".into(),
        channels: 1,
        frames: 4_800,
        sample_rate: 48_000,
        origin: MediaOriginRow::Imported,
        original_name: None,
        offline: None,
        uses: 1,
        used_percent: 100.0,
        peak: None,
    }]);
    s.fake.set_media_users(
        4,
        vec![MediaUseRow {
            seq: 3,
            lane: 31,
            event: 500,
            tick: 0,
            sequence: "Song".into(),
            lane_name: "Chords".into(),
        }],
    );
    ok(call(&s, cx, "app.new_demo", json!({})));
    let edits = s.fake.edits().len();
    let run = |id: &str, params: Value| json!({"id": id, "params": params});
    let shown = |cx: &mut TestAppContext| {
        ok(call(&s, cx, "state.get", json!({"target": "document"})))["selected_seq"].clone()
    };
    let r = ok(call(
        &s,
        cx,
        "command.run",
        run("sequence.show", json!({"seq": 1})),
    ));
    assert_eq!(r["command"], "sequence.show");
    assert_eq!(shown(cx), json!(1));
    ok(call(
        &s,
        cx,
        "command.run",
        run(
            "selection.set",
            json!({"seq": 1, "lanes": "10", "start": 0, "end": 15360, "events": "77"}),
        ),
    ));
    let sel = ok(call(&s, cx, "state.get", json!({"target": "selection"})));
    assert_eq!(sel["events"], json!([77]), "{sel}");
    let users = ok(call(
        &s,
        cx,
        "command.run",
        run("media.users", json!({"media": 4})),
    ));
    assert_eq!(
        users["regions"],
        json!([{"event": 500, "seq": 3, "lane": 31, "name": "Chords"}])
    );
    assert_eq!(users["undo"], Value::Null);
    for (id, params, name) in [
        ("sequence.show", json!({"seq": 99}), "seq"),
        ("selection.set", json!({"seq": 99}), "seq"),
        ("selection.set", json!({"seq": 1, "lanes": "31"}), "lanes"),
        (
            "selection.set",
            json!({"seq": 1, "events": "500"}),
            "events",
        ),
        ("media.users", json!({"media": 99}), "media"),
    ] {
        let e = call(&s, cx, "command.run", run(id, params.clone())).unwrap_err();
        assert_eq!(
            e.code,
            ErrorCode::InvalidParams,
            "{id} {params}: {}",
            e.message
        );
        assert!(e.message.contains(name), "{id} {params}: {}", e.message);
    }
    assert_eq!(shown(cx), json!(1));
    assert_eq!(s.fake.edits().len(), edits, "no read edits the song");
}

/// Help slice Task 5: `manual.search` reads the app's live keymap, so a
/// rebound key shows, and an empty query finds nothing. No document needed.
#[gpui::test]
fn manual_search_answers_with_current_keys(cx: &mut TestAppContext) {
    let s = setup(cx, demo_fake());
    // The precondition: nothing has the key by default.
    cx.update(|cx| {
        let app = AppState::global(cx).read(cx);
        let want = core_control::bindings::Chord::parse("\u{2303}\u{2325}M").unwrap();
        for c in core_control::registry::COMMANDS {
            assert!(
                !app.keys.keymap().chords(c.id).contains(&want),
                "{} already has it",
                c.id
            );
        }
    });
    let by_default = ok(call(
        &s,
        cx,
        "manual.search",
        json!({"query": "mixer window"}),
    ));
    let row = |v: &Value| {
        v["results"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["command"]["id"] == "window.mixer")
            .cloned()
    };
    let r = row(&by_default).unwrap_or_else(|| panic!("{by_default}"));
    assert_eq!(r["command"]["keys"], "\u{2325}\u{2318}M", "{r}");
    for k in ["page", "title", "section", "anchor", "excerpt", "upcoming"] {
        assert!(r.get(k).is_some(), "{k} in {r}");
    }
    cx.update(|cx| {
        AppState::global(cx).update(cx, |a, _| {
            let mut prefs = std::mem::replace(&mut a.prefs, vizdaw_app::Prefs::in_memory());
            a.keys
                .record("window.mixer", "\u{2303}\u{2325}M", &mut prefs);
            a.prefs = prefs;
        });
    });
    let v = ok(call(
        &s,
        cx,
        "manual.search",
        json!({"query": "mixer window", "limit": 50}),
    ));
    let r = row(&v).unwrap_or_else(|| panic!("{v}"));
    assert_eq!(r["command"]["keys"], "\u{2303}\u{2325}M", "{r}");
    let v = ok(call(&s, cx, "manual.search", json!({"query": ""})));
    assert_eq!(v, json!({"results": []}));
    // Read-only: no song was made.
    assert_eq!(documents(cx), 0);
}

/// Step sequencer plan Task 12: `ui.key` presses the Step Editor's own keys
/// in the window whose editor has the keyboard, as the keyboard does.
#[gpui::test]
fn ui_key_reaches_the_step_editor(cx: &mut TestAppContext) {
    use vizdaw_ffi::co_producer_fixture::int;
    vizdaw_ffi::host::force_offline();
    let song = vizdaw_ffi::Session::new_demo().unwrap();
    let seq = song.snapshot().unwrap().sequences[0].id;
    let kind = vizdaw_ffi::tracks::TrackKindRow::Instrument;
    song.new_track(seq, kind, None).unwrap();
    let track = song.lanes(seq).unwrap().last().unwrap().id;
    let args = vec![int("track", track), int("tick", 0), int("length", 61_440)];
    song.run_translated("pattern.create".into(), args).unwrap();
    let region = song.regions(seq, Some(track)).unwrap()[0].event;
    let shared: Arc<dyn vizdaw_app::DocSession> = song.clone();
    let store = DocumentStore::new(
        Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
        Box::new(move || Ok(shared.clone())),
        Box::new(|_| Ok(Arc::new(demo_fake()))),
    );
    cx.update(|cx| vizdaw_gpui::install(store, cx));
    let s = Setup {
        fake: Arc::new(demo_fake()),
        calls: FakeCalls::default(),
    };
    ok(call(&s, cx, "app.new_demo", json!({})));
    let select = json!({"id": "pattern.select", "params": {"region": region, "step": 1}});
    ok(call(&s, cx, "command.run", select));
    cx.run_until_parked();
    ok(call(&s, cx, "ui.key", json!({"key": "right"})));
    let pressed = ok(call(&s, cx, "ui.key", json!({"key": "return"})));
    assert_eq!(pressed["events"], 2);
    let on = |i: usize| {
        let steps = &song.pattern(region).unwrap().unwrap().rows[0].steps;
        steps[i].velocity > 0
    };
    assert!(!on(0) && on(1), "step 2 is on");
}
