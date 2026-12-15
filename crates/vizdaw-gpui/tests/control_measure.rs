//! Destination Measure over the control channel in the GPUI app (slice
//! 10i Task 2): `destination.measure_return` blocks the core for up to
//! 10 s, so the pump runs it off the UI thread and answers when it ends;
//! the other destination commands run as any routed command, through the
//! real pump with a scripted core and session.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use core_control::protocol::{RawRequest, RequestId};
use core_control::server::Call;
use core_control::{ControlError, ErrorCode};
use gpui::TestAppContext;
use serde_json::{Map, Value, json};
use vizdaw_app::editor::GESTURE_OPEN;
use vizdaw_app::testing::{FakeCore, FakeSession, synth_fake};
use vizdaw_app::{CoreCalls, DocumentStore};
use vizdaw_ffi::VizError;
use vizdaw_gpui::AppState;
use vizdaw_gpui::control::{self, CallSource};

/// Calls queued by the test; replies and timeout extensions kept.
struct FakeCalls {
    queue: RefCell<VecDeque<Call>>,
    replies: RefCell<Vec<(u64, Result<Value, ControlError>)>>,
    extended: RefCell<Vec<(u64, Duration)>>,
    next: RefCell<u64>,
    /// Calls whose client left.
    left: RefCell<Vec<u64>>,
    /// What `extend` answers.
    extend_ok: Cell<bool>,
}

impl Default for FakeCalls {
    fn default() -> Self {
        Self {
            queue: RefCell::default(),
            replies: RefCell::default(),
            extended: RefCell::default(),
            next: RefCell::default(),
            left: RefCell::default(),
            extend_ok: Cell::new(true),
        }
    }
}

impl FakeCalls {
    fn push(&self, cmd: &str, params: Value) -> u64 {
        self.try_push(cmd, params).expect("a valid request")
    }

    /// Queues the call, or answers the server's own refusal.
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

    /// Every reply `token` got.
    fn replies_to(&self, token: u64) -> Vec<Result<Value, ControlError>> {
        self.replies
            .borrow()
            .iter()
            .filter(|(t, _)| *t == token)
            .map(|(_, r)| r.clone())
            .collect()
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

    fn extend(&self, token: u64, by: Duration) -> bool {
        self.extended.borrow_mut().push((token, by));
        self.extend_ok.get()
    }

    fn is_waiting(&self, token: u64) -> bool {
        !self.left.borrow().contains(&token)
    }
}

struct Setup {
    fake: Arc<FakeSession>,
    calls: FakeCalls,
}

/// The app over a fake core, with the Fake Synth document open.
fn setup(cx: &mut TestAppContext) -> Setup {
    let core = Arc::new(FakeCore::new());
    let fake = Arc::new(synth_fake());
    core.hand_out("new_demo", fake.clone());
    let calls: Arc<dyn CoreCalls> = core;
    cx.update(|cx| {
        vizdaw_gpui::install(DocumentStore::with_core(calls), cx);
    });
    let s = Setup {
        fake,
        calls: FakeCalls::default(),
    };
    call(&s, cx, "app.new_demo", json!({})).unwrap();
    s
}

/// One pump tick, nothing else runs.
fn tick(s: &Setup, cx: &mut TestAppContext) {
    cx.update(|cx| control::pump(&s.calls, cx));
}

/// One pump tick, then everything ready runs.
fn pump(s: &Setup, cx: &mut TestAppContext) {
    tick(s, cx);
    cx.run_until_parked();
}

/// Sends one call and pumps until it is answered (at most 20 ticks).
fn call(
    s: &Setup,
    cx: &mut TestAppContext,
    cmd: &str,
    params: Value,
) -> Result<Value, ControlError> {
    let token = s.calls.try_push(cmd, params)?;
    for _ in 0..20 {
        pump(s, cx);
        if let Some(r) = s.calls.replies_to(token).pop() {
            return r;
        }
    }
    panic!("{cmd} was never answered");
}

fn run(s: &Setup, cx: &mut TestAppContext, id: &str, params: Value) -> Result<Value, ControlError> {
    call(s, cx, "command.run", json!({"id": id, "params": params}))
}

fn measure_call(s: &Setup, dest: Value) -> u64 {
    s.calls.push(
        "command.run",
        json!({"id": "destination.measure_return", "params": {"dest": dest}}),
    )
}

fn version(cx: &mut TestAppContext) -> u64 {
    cx.update(|cx| {
        let app = AppState::global(cx).read(cx);
        let doc = app.store.front().expect("a document");
        app.store.document(doc).unwrap().snapshot().version
    })
}

fn doc_text(cx: &mut TestAppContext) -> String {
    cx.update(|cx| {
        let doc = AppState::global(cx).read(cx).store.front().unwrap();
        control::doc_id(doc)
    })
}

fn code(r: Result<Value, ControlError>) -> ErrorCode {
    r.expect_err("a refusal").code
}

fn model_err(m: &str) -> VizError {
    VizError::Model { message: m.into() }
}

#[gpui::test]
fn measure_answers_with_the_milliseconds_and_applies_the_step(cx: &mut TestAppContext) {
    let s = setup(cx);
    s.fake.set_measured(24.9, 5);
    let before = version(cx);
    let token = measure_call(&s, json!(7));
    tick(&s, cx);
    assert!(s.fake.measures().is_empty(), "it did not block the tick");
    assert!(s.calls.replies_to(token).is_empty());
    assert_eq!(
        *s.calls.extended.borrow(),
        vec![(token, Duration::from_millis(15_000))]
    );
    cx.run_until_parked();
    tick(&s, cx);
    let doc = doc_text(cx);
    assert_eq!(
        s.calls.replies_to(token),
        vec![Ok(json!({
            "doc": doc, "dest": 7, "return_latency_ms": 24.9, "onsets": 5
        }))]
    );
    assert_eq!(s.fake.measures(), vec![7]);
    assert!(version(cx) > before, "the step was applied");
    // Answered once.
    pump(&s, cx);
    assert_eq!(s.calls.replies_to(token).len(), 1);
    // The core's refusals.
    s.fake
        .fail_next("measure_return", model_err("no sound heard"));
    let e = run(&s, cx, "destination.measure_return", json!({"dest": 7})).unwrap_err();
    assert_eq!(e.code, ErrorCode::Failed);
    s.fake.fail_next(
        "measure_return",
        VizError::Busy {
            message: "busy".into(),
        },
    );
    let e = run(&s, cx, "destination.measure_return", json!({"dest": 7})).unwrap_err();
    assert_eq!((e.code, e.message.as_str()), (ErrorCode::Busy, "busy"));
    // No dest.
    let r = run(&s, cx, "destination.measure_return", json!({}));
    assert_eq!(code(r), ErrorCode::InvalidParams);
}

#[gpui::test]
fn measure_refusals_have_their_codes(cx: &mut TestAppContext) {
    let s = setup(cx);
    for e in [
        model_err("m"),
        VizError::Engine {
            message: "e".into(),
        },
        VizError::Io {
            message: "i".into(),
        },
    ] {
        s.fake.fail_next("measure_return", e);
        let r = run(&s, cx, "destination.measure_return", json!({"dest": 7}));
        assert_eq!(code(r), ErrorCode::Failed);
    }
    s.fake.fail_next(
        "measure_return",
        VizError::Busy {
            message: "b".into(),
        },
    );
    let r = run(&s, cx, "destination.measure_return", json!({"dest": 7}));
    assert_eq!(code(r), ErrorCode::Busy);
    let alert = cx.update(|cx| AppState::global(cx).read(cx).store.alert().is_some());
    assert!(!alert, "no alert on the document");
    let before = s.fake.measures().len();
    // The five bad `dest` values: the Built-in Synth, an unknown id, a
    // negative one, text and none.
    for params in [
        json!({"dest": 5}),
        json!({"dest": 99}),
        json!({"dest": -1}),
        json!({"dest": "x"}),
        json!({}),
    ] {
        let r = run(&s, cx, "destination.measure_return", params.clone());
        assert_eq!(code(r), ErrorCode::InvalidParams, "{params}");
    }
    assert_eq!(s.fake.measures().len(), before, "nothing was measured");
    // A drag open.
    cx.update(|cx| {
        let app = AppState::global(cx);
        app.update(cx, |st, _| {
            let doc = st.store.front().unwrap();
            let d = st.store.document_mut(doc).unwrap();
            d.select(Some(3));
            assert!(d.begin_gesture("Move Block", vec![(3, 31)]));
        });
    });
    let e = run(&s, cx, "destination.measure_return", json!({"dest": 7})).unwrap_err();
    assert_eq!(
        (e.code, e.message.as_str()),
        (ErrorCode::Unavailable, GESTURE_OPEN)
    );
    assert_eq!(s.fake.measures().len(), before);
}

#[gpui::test]
fn an_unreadable_destination_list_leaves_measure_to_the_core(cx: &mut TestAppContext) {
    let s = setup(cx);
    s.fake
        .set_call_error("destinations", Some(model_err("unreadable")));
    // The Built-in Synth passes the check: the core decides.
    let r = run(&s, cx, "destination.measure_return", json!({"dest": 5}));
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(s.fake.measures(), vec![5]);
    s.fake
        .fail_next("measure_return", model_err("not an external destination"));
    let r = run(&s, cx, "destination.measure_return", json!({"dest": 5}));
    assert_eq!(code(r), ErrorCode::Failed);
}

#[gpui::test]
fn a_measure_nobody_waits_for_never_runs(cx: &mut TestAppContext) {
    let s = setup(cx);
    s.calls.extend_ok.set(false);
    let before = version(cx);
    let token = measure_call(&s, json!(7));
    pump(&s, cx);
    pump(&s, cx);
    assert!(s.calls.replies_to(token).is_empty());
    assert!(s.fake.measures().is_empty());
    assert_eq!(version(cx), before);
    assert_eq!(
        *s.calls.extended.borrow(),
        vec![(token, Duration::from_millis(15_000))]
    );
}

#[gpui::test]
fn a_measure_nobody_waits_for_still_applies_its_step(cx: &mut TestAppContext) {
    let s = setup(cx);
    let before = version(cx);
    let token = measure_call(&s, json!(7));
    tick(&s, cx);
    s.calls.left.borrow_mut().push(token);
    cx.run_until_parked();
    tick(&s, cx);
    assert!(s.calls.replies_to(token).is_empty());
    assert_eq!(s.fake.measures(), vec![7]);
    assert!(version(cx) > before, "the step was applied");
}

#[gpui::test]
fn other_calls_answer_while_measure_runs(cx: &mut TestAppContext) {
    let s = setup(cx);
    let m = measure_call(&s, json!(7));
    let g = s.calls.push("state.get", json!({"target": "transport"}));
    tick(&s, cx);
    assert_eq!(s.calls.replies_to(g).len(), 1, "state.get answered");
    assert!(s.calls.replies_to(m).is_empty(), "Measure waits");
    cx.run_until_parked();
    tick(&s, cx);
    assert_eq!(s.calls.replies_to(m).len(), 1);
}

#[gpui::test]
fn a_document_closed_mid_measure_answers_no_document(cx: &mut TestAppContext) {
    let s = setup(cx);
    let token = measure_call(&s, json!(7));
    tick(&s, cx);
    let close = s.calls.push("command.run", json!({"id": "file.close"}));
    tick(&s, cx);
    assert_eq!(s.calls.replies_to(close).len(), 1, "closed");
    assert_eq!(
        cx.update(|cx| AppState::global(cx).read(cx).store.count()),
        0
    );
    cx.run_until_parked();
    tick(&s, cx);
    let replies = s.calls.replies_to(token);
    assert_eq!(replies.len(), 1, "{replies:?}");
    assert_eq!(replies[0].clone().unwrap_err().code, ErrorCode::NoDocument);
    pump(&s, cx);
    assert_eq!(s.calls.replies_to(token).len(), 1);
}

#[gpui::test]
fn destination_commands_are_routed(cx: &mut TestAppContext) {
    let s = setup(cx);
    s.fake.set_undo_label(Some("Set Return Latency"));
    let r = run(
        &s,
        cx,
        "destination.set_return_latency",
        json!({"dest": 7, "ms": "3"}),
    )
    .unwrap();
    assert_eq!(r["undo"], json!("Set Return Latency"));
    // The model edit is the translator table's (gap slice Task 13).
    assert_eq!(
        s.fake
            .translated_run()
            .iter()
            .map(|(id, _)| id.as_str())
            .collect::<Vec<_>>(),
        ["destination.set_return_latency"]
    );
    let r = run(
        &s,
        cx,
        "destination.set_sound",
        json!({"dest": 5, "sound": "drums"}),
    )
    .unwrap();
    assert_eq!(r["status"], json!("Drums"));
    run(
        &s,
        cx,
        "destination.add_midi",
        json!({"name": "Rack", "port": "Fake Synth"}),
    )
    .unwrap();
    assert_eq!(s.fake.translated_run().len(), 2);
    assert_eq!(s.fake.translated_run()[1].0, "destination.add_midi");
    run(
        &s,
        cx,
        "destination.edit_midi",
        json!({"dest": 7, "name": "Rack", "port": "Fake Synth", "channel": 2}),
    )
    .unwrap();
    assert_eq!(s.fake.translated_run().len(), 3);
    assert_eq!(s.fake.translated_run()[2].0, "destination.edit_midi");
}
