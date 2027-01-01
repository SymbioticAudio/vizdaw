//! Co-Producer's socket in the GPUI app (slice 10l Task 6; Swift
//! `CoProducerCommandsTests` and `ControlChannel`'s Co-Producer parts):
//! every call that is not a read runs between enter and leave in one
//! stretch, an apply that needs the composer's yes waits for VizDAW's own
//! sheet, and the developer channel's calls keep their own answers. The
//! session, the client facts, the approval store, the sink, the recorder
//! and the clock are all fakes; one test makes a real socket in a temp
//! folder.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use core_control::protocol::{RawRequest, RequestId};
use core_control::server::Call;
use core_control::{ControlError, ErrorCode};
use gpui::TestAppContext;
use serde_json::{Map, Value, json};
use vizdaw_app::co_producer::approval::{
    ASKING_ALREADY, NO_APPROVAL_WAITING, NOT_ALLOWED, active_wait,
};
use vizdaw_app::co_producer::commands::{NO_WINDOW, NOT_RUN, STARTER_BUSY, stamp};
use vizdaw_app::co_producer::metrics::MetricsRecording;
use vizdaw_app::co_producer::settings::IDLE_MS;
use vizdaw_app::co_producer::{
    CoProducer, CoProducerMetrics, CoProducerSettings, MemoryApprovalStore, StandInFolders,
};
use vizdaw_app::interchange_commands::local_offset;
use vizdaw_app::testing::{
    FakeClientFacts, FakeRecorder, FakeSession, FakeSink, JobScript, demo_fake, strip_row,
};
use vizdaw_app::{DocId, DocumentStore, Prefs};
use vizdaw_ffi::VizError;
use vizdaw_ffi::bounce::{BounceResultRow, BouncedFileRow};
use vizdaw_ffi::catalog::PluginKindTag;
use vizdaw_ffi::chores::ExportPlanRow;
use vizdaw_ffi::co_producer::{ChangeItemRow, PreviewRow};
use vizdaw_ffi::control::{ControlArg, ControlValue};
use vizdaw_ffi::{CoProducerPluginRow, CoProducerPluginsRow, ReportRow};
use vizdaw_gpui::AppState;
use vizdaw_gpui::control::{self, CallSource, SourceTag, co_producer};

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

/// 2026-11-16 12:00 UTC.
const NOW_MS: u64 = 1_794_830_400_000;

/// The stamp the fake clock gives, in this computer's zone.
fn the_stamp() -> String {
    let secs = (NOW_MS / 1000) as i64;
    stamp(secs, local_offset(secs))
}

fn the_date() -> String {
    the_stamp()[..10].to_owned()
}

/// Calls queued by the test, from one channel; replies kept in order.
struct FakeCalls {
    tag: SourceTag,
    queue: RefCell<VecDeque<Call>>,
    replies: RefCell<Vec<(u64, Result<Value, ControlError>)>>,
    next: RefCell<u64>,
    left: RefCell<Vec<u64>>,
    /// The loopers the pump told it of last.
    loopers: RefCell<Vec<Value>>,
    /// Whether it told that the song has a pattern.
    has_pattern: Cell<bool>,
    extended: RefCell<Vec<(u64, Duration)>>,
    /// The audit token every call carries (a peer the server read).
    peer: RefCell<Option<[u32; 8]>>,
    /// Which server of the channel this is (a restart is a new one).
    epoch: u64,
}

impl FakeCalls {
    fn new(tag: SourceTag, first: u64) -> Self {
        Self {
            tag,
            queue: RefCell::default(),
            replies: RefCell::default(),
            next: RefCell::new(first),
            left: RefCell::default(),
            loopers: RefCell::default(),
            has_pattern: Cell::default(),
            extended: RefCell::default(),
            peer: RefCell::default(),
            epoch: 1,
        }
    }

    /// A restarted server of the same channel: its calls are numbered
    /// from `first` again.
    fn restarted(tag: SourceTag, first: u64, epoch: u64) -> Self {
        Self {
            epoch,
            ..Self::new(tag, first)
        }
    }

    fn push(&self, cmd: &str, params: Value) -> u64 {
        let params: Map<String, Value> = match params {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        let raw = RawRequest {
            id: RequestId::Num(1),
            cmd: cmd.into(),
            params,
        };
        let command = core_control::validate(&raw).expect("a valid request");
        let token = {
            let mut n = self.next.borrow_mut();
            *n += 1;
            *n
        };
        self.queue.borrow_mut().push_back(Call {
            token,
            command,
            conn: 1,
            audit_token: *self.peer.borrow(),
        });
        token
    }

    fn reply_to(&self, token: u64) -> Option<Result<Value, ControlError>> {
        self.replies
            .borrow()
            .iter()
            .find(|(t, _)| *t == token)
            .map(|(_, r)| r.clone())
    }

    fn replies_to(&self, token: u64) -> usize {
        self.replies
            .borrow()
            .iter()
            .filter(|(t, _)| *t == token)
            .count()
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

    fn is_waiting(&self, token: u64) -> bool {
        !self.left.borrow().contains(&token) && self.reply_to(token).is_none()
    }

    fn extend(&self, token: u64, by: Duration) -> bool {
        self.extended.borrow_mut().push((token, by));
        true
    }

    fn tag(&self) -> SourceTag {
        self.tag
    }

    fn epoch(&self) -> u64 {
        self.epoch
    }

    fn set_loopers(&self, loopers: Vec<Value>) {
        *self.loopers.borrow_mut() = loopers;
    }

    fn set_has_pattern(&self, has: bool) {
        self.has_pattern.set(has);
    }
}

type EmptyHook = Box<dyn Fn(&FakeSession) + Send>;

struct Rig {
    f: Arc<FakeSession>,
    /// Scripts every new empty song (a starter's) as it is made.
    empty_hook: Arc<std::sync::Mutex<EmptyHook>>,
    /// Makes every new empty song fail with this.
    empty_fail: Arc<std::sync::Mutex<Option<String>>>,
    /// The fakes the next demos get, in turn.
    more: Arc<std::sync::Mutex<VecDeque<Arc<FakeSession>>>>,
    dev: FakeCalls,
    co: FakeCalls,
    sink: FakeSink,
    rec: FakeRecorder,
    /// The Co-Producer clock (unix ms).
    clock: Arc<AtomicU64>,
    doc: DocId,
    window: i64,
    _dir: tempfile::TempDir,
}

fn bare(cx: &mut TestAppContext) -> Rig {
    let f = Arc::new(demo_fake());
    let more: Arc<std::sync::Mutex<VecDeque<Arc<FakeSession>>>> = Arc::default();
    let first = f.clone();
    let queue = more.clone();
    let made = std::sync::Mutex::new(false);
    let empty_hook: Arc<std::sync::Mutex<EmptyHook>> =
        Arc::new(std::sync::Mutex::new(Box::new(|_: &FakeSession| {})));
    let empty_fail: Arc<std::sync::Mutex<Option<String>>> = Arc::default();
    let (hook, fail) = (empty_hook.clone(), empty_fail.clone());
    let store = DocumentStore::new(
        Box::new(move || {
            if let Some(m) = fail.lock().unwrap().clone() {
                return Err(VizError::Model { message: m });
            }
            let f = FakeSession::new(vec![]);
            (hook.lock().unwrap())(&f);
            Ok(Arc::new(f))
        }),
        Box::new(move || {
            let mut m = made.lock().unwrap();
            if !*m {
                *m = true;
                return Ok(first.clone());
            }
            Ok(queue
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| Arc::new(demo_fake())))
        }),
        Box::new(|_| Ok(Arc::new(demo_fake()))),
    );
    let dir = tempfile::tempdir().unwrap();
    let sink = FakeSink::new();
    let rec = FakeRecorder::new();
    let clock = Arc::new(AtomicU64::new(NOW_MS));
    cx.update(|cx| {
        vizdaw_gpui::install(store, cx);
        let mut env = HashMap::new();
        env.insert("VIZDAW_TEST_HOOKS".to_owned(), "1".to_owned());
        let support = dir.path().to_path_buf();
        let sink2 = sink.clone();
        let rec2 = rec.clone();
        let clock2 = clock.clone();
        AppState::global(cx).update(cx, |s, _| {
            let mut prefs = Prefs::in_memory();
            let settings = CoProducerSettings::new(
                &mut prefs,
                support.clone(),
                Box::new(sink2),
                Box::new(FakeClientFacts::good_chain()),
                Box::new(MemoryApprovalStore::new()),
                env.clone(),
            );
            let metrics = CoProducerMetrics::new(
                &mut prefs,
                support.clone(),
                env,
                Box::new(|_: &Path| None),
                Box::new(move |_: &Path, _, _| {
                    let r: Arc<dyn MetricsRecording> = Arc::new(rec2.clone());
                    Ok(r)
                }),
            );
            let stand_ins = StandInFolders::new(support.clone(), Box::new(|| Ok(vec![])));
            let mut co = CoProducer::new(
                settings,
                metrics,
                stand_ins,
                Box::new(move || clock2.load(Ordering::SeqCst)),
            );
            co.settings.set_on(true, &mut s.prefs);
            s.co_producer = Some(co);
        });
    });
    Rig {
        f,
        empty_hook,
        empty_fail,
        more,
        dev: FakeCalls::new(SourceTag::Developer, 0),
        co: FakeCalls::new(SourceTag::CoProducer, 1000),
        sink,
        rec,
        clock,
        doc: DocId(0),
        window: 0,
        _dir: dir,
    }
}

/// The app with Co-Producer on (test hooks on) and one demo document in
/// its window; the fake's log cleared.
fn rig(cx: &mut TestAppContext) -> Rig {
    let mut r = bare(cx);
    let (doc, window) = r.new_demo(cx);
    r.doc = doc;
    r.window = window;
    r.f.clear_calls();
    r
}

fn ok(r: Result<Value, ControlError>) -> Value {
    r.unwrap_or_else(|e| panic!("call failed: {e:?}"))
}

fn err(r: Result<Value, ControlError>) -> ControlError {
    match r {
        Ok(v) => panic!("call answered {v}"),
        Err(e) => e,
    }
}

impl Rig {
    fn new_demo(&self, cx: &mut TestAppContext) -> (DocId, i64) {
        let v = ok(self.dev_call(cx, "app.new_demo", json!({})));
        let doc = DocId(v["doc"].as_str().unwrap().parse().unwrap());
        (doc, v["window"].as_i64().unwrap())
    }

    fn dev_call(
        &self,
        cx: &mut TestAppContext,
        cmd: &str,
        p: Value,
    ) -> Result<Value, ControlError> {
        let token = self.dev.push(cmd, p);
        cx.update(|cx| control::pump(&self.dev, cx));
        cx.run_until_parked();
        self.dev.reply_to(token).expect("the call was answered")
    }

    /// Sends one Co-Producer call and pumps once: its answer, if any yet.
    fn send(&self, cx: &mut TestAppContext, cmd: &str, p: Value) -> u64 {
        let token = self.co.push(cmd, p);
        self.pump(cx);
        token
    }

    fn pump(&self, cx: &mut TestAppContext) {
        cx.update(|cx| co_producer::pump(&self.co, cx));
        cx.run_until_parked();
    }

    fn call(&self, cx: &mut TestAppContext, cmd: &str, p: Value) -> Result<Value, ControlError> {
        let token = self.send(cx, cmd, p);
        self.co.reply_to(token).expect("the call was answered")
    }

    fn run(&self, cx: &mut TestAppContext, id: &str, params: Value) -> Result<Value, ControlError> {
        self.call(cx, "command.run", json!({ "id": id, "params": params }))
    }

    /// The fake's Co-Producer and command log, without the reads.
    fn log(&self) -> Vec<String> {
        self.f
            .calls()
            .into_iter()
            .filter(|c| {
                c != "snapshot" && c != "set_selection" && !c.starts_with("co_producer_idle")
            })
            .collect()
    }

    fn co_log(f: &FakeSession) -> Vec<String> {
        f.calls()
            .into_iter()
            .filter(|c| c.starts_with("co_producer_") && !c.starts_with("co_producer_idle"))
            .collect()
    }

    fn needs_yes(&self) {
        self.f.set_pending(Ok(PreviewRow {
            token: token('c'),
            needs_yes: true,
            always_asks: false,
            items: items(),
        }));
    }

    fn sheet_open(&self, cx: &mut TestAppContext, doc: DocId) -> bool {
        cx.update(|cx| {
            AppState::global(cx)
                .read(cx)
                .store
                .document(doc)
                .is_some_and(|d| d.co_producer_approval.is_some())
        })
    }

    fn with_co<R>(&self, cx: &mut TestAppContext, f: impl FnOnce(&mut CoProducer) -> R) -> R {
        cx.update(|cx| AppState::global(cx).update(cx, |s, _| f(s.co_producer.as_mut().unwrap())))
    }

    fn answer(&self, cx: &mut TestAppContext, allow: bool) -> Result<Value, ControlError> {
        self.dev_call(
            cx,
            "command.run",
            json!({ "id": "settings.co_producer_answer", "params": { "allow": allow } }),
        )
    }

    /// An apply that needs the composer's yes, allowed on the sheet: the
    /// Co-Producer call's answer.
    fn apply_allowed(
        &self,
        cx: &mut TestAppContext,
        commands: Value,
    ) -> Result<Value, ControlError> {
        self.needs_yes();
        let t = self.send(cx, "co_producer.apply", apply(&token('c'), commands));
        assert!(
            self.co.reply_to(t).is_none(),
            "the apply waits for the sheet"
        );
        ok(self.answer(cx, true));
        self.pump(cx);
        self.co.reply_to(t).expect("the apply was answered")
    }

    fn undo_label(&self, cx: &mut TestAppContext) -> Option<String> {
        cx.update(|cx| {
            AppState::global(cx)
                .read(cx)
                .store
                .document(self.doc)
                .and_then(|d| d.snapshot().undo_label.clone())
        })
    }

    fn store_alert(&self, cx: &mut TestAppContext) -> Option<String> {
        cx.update(|cx| {
            AppState::global(cx)
                .read(cx)
                .store
                .alert()
                .map(|a| a.title.clone())
        })
    }

    /// `f` on the rig's document model.
    fn on_doc<R>(
        &self,
        cx: &mut TestAppContext,
        f: impl FnOnce(&mut vizdaw_app::DocumentModel) -> R,
    ) -> R {
        cx.update(|cx| {
            AppState::global(cx).update(cx, |s, _| {
                s.store
                    .with_document(self.doc, |d, _| f(d))
                    .expect("the rig's document")
            })
        })
    }

    fn doc_count(&self, cx: &mut TestAppContext) -> usize {
        cx.update(|cx| AppState::global(cx).read(cx).store.count())
    }
}

fn token(c: char) -> String {
    c.to_string().repeat(32)
}

fn items() -> Vec<ChangeItemRow> {
    vec![ChangeItemRow {
        thing: "Track 1, Groove".into(),
        change: "renamed to \"Lead\"".into(),
        composers_work: true,
    }]
}

fn apply(t: &str, commands: Value) -> Value {
    json!({ "token": t, "commands": commands })
}

fn rename_then_delete() -> Value {
    json!([
        { "id": "track.rename", "params": { "seq": 3, "lane": 30, "name": "Lead" } },
        { "id": "track.delete", "params": { "seq": 3, "lane": 31 } },
    ])
}

fn rename() -> Value {
    json!([{ "id": "track.rename", "params": { "seq": 3, "lane": 30, "name": "Lead" } }])
}

fn model(m: &str) -> VizError {
    VizError::Model { message: m.into() }
}

fn busy(m: &str) -> VizError {
    VizError::Busy { message: m.into() }
}

fn enter() -> String {
    format!("co_producer_enter({})", the_stamp())
}

fn take(n: usize, approval: &str) -> String {
    format!("co_producer_take({},{n} commands,{approval})", token('c'))
}

const LEAVE: &str = "co_producer_leave";

// ---------------------------------------------------------------------
// Swift `CoProducerCommandsTests`

#[gpui::test]
fn commands_run_between_enter_and_leave(cx: &mut TestAppContext) {
    let r = rig(cx);
    ok(r.run(cx, "track.new_audio", json!({})));
    let log = r.log();
    assert_eq!(log.first(), Some(&enter()), "{log:?}");
    assert_eq!(log.last().map(String::as_str), Some(LEAVE), "{log:?}");
    assert!(log.iter().any(|c| c.starts_with("new_track(")), "{log:?}");

    // A read enters nothing.
    r.f.clear_calls();
    let _ = r.run(cx, "transport.stop", json!({}));
    assert!(Rig::co_log(&r.f).is_empty(), "{:?}", r.f.calls());

    // A command that fails after enter still leaves.
    r.f.clear_calls();
    r.f.set_call_error("run_mixer", Some(model("no room")));
    let e = err(r.run(
        cx,
        "track.new_plugin_instrument",
        json!({ "seq": 3, "plugin": "built-in-synth" }),
    ));
    assert_eq!(e.message, "no room");
    assert_eq!(r.log(), vec![enter(), LEAVE.to_owned()]);
}

#[gpui::test]
fn no_request_no_change(cx: &mut TestAppContext) {
    let r = rig(cx);
    r.f.set_co_producer_error(
        "co_producer_enter",
        model("Open a request first (begin_request)."),
    );
    let e = err(r.run(cx, "track.new_audio", json!({})));
    assert_eq!(e.code, ErrorCode::Failed);
    assert_eq!(e.message, "Open a request first (begin_request).");
    assert!(!r.f.calls().iter().any(|c| c.starts_with("new_track")));
    assert!(!r.f.calls().contains(&LEAVE.to_owned()));
    // Busy stays busy.
    r.f.set_co_producer_error("co_producer_enter", busy("Finish the drag first."));
    assert_eq!(
        err(r.run(cx, "track.new_audio", json!({}))).code,
        ErrorCode::Busy
    );
}

/// The Task 4 rule: enter, take, the plan, leave, in one stretch.
#[gpui::test]
fn apply_runs_the_plan_and_reports_every_command(cx: &mut TestAppContext) {
    let r = rig(cx);
    let v = ok(r.apply_allowed(cx, rename_then_delete()));
    assert_eq!(v["doc"], json!(r.doc.0.to_string()));
    assert_eq!(
        v["results"],
        json!(["track.rename: done", "track.delete: done"])
    );
    let log = r.log();
    assert_eq!(log.first(), Some(&enter()), "{log:?}");
    assert_eq!(log[1], take(2, "Sheet"), "the sheet's approval: {log:?}");
    assert_eq!(log.last().map(String::as_str), Some(LEAVE));

    // A failed command stops the rest; each has its line.
    r.f.clear_calls();
    r.f.set_edit_error(Some(model("the name is refused")));
    let v = ok(r.apply_allowed(cx, rename_then_delete()));
    assert_eq!(
        v["results"],
        json!([
            "track.rename: the name is refused",
            format!("track.delete: {NOT_RUN}")
        ])
    );
    assert_eq!(r.log(), vec![enter(), take(2, "Sheet"), LEAVE.to_owned()]);

    // A refused take runs nothing, and still leaves.
    r.f.clear_calls();
    r.f.set_edit_error(None);
    r.f.set_co_producer_error(
        "co_producer_take",
        model("This preview was already used or replaced."),
    );
    let e = err(r.apply_allowed(cx, rename_then_delete()));
    assert_eq!(e.message, "This preview was already used or replaced.");
    assert_eq!(r.log(), vec![enter(), LEAVE.to_owned()]);

    // No request: nothing is taken.
    r.f.clear_calls();
    r.f.set_co_producer_error(
        "co_producer_enter",
        model("Open a request first (begin_request)."),
    );
    let e = err(r.apply_allowed(cx, rename_then_delete()));
    assert_eq!(e.message, "Open a request first (begin_request).");
    assert!(r.log().is_empty(), "{:?}", r.log());
}

#[gpui::test]
fn begin_end_and_preview_pass_through(cx: &mut TestAppContext) {
    let r = rig(cx);
    let v = ok(r.call(cx, "co_producer.begin", json!({ "name": "drum bus" })));
    assert_eq!(v["request"]["label"], "Co-Producer: drum bus");
    let v = ok(r.call(cx, "co_producer.status", json!({})));
    assert_eq!(v["request"]["name"], "drum bus");
    let v = ok(r.call(
        cx,
        "co_producer.preview",
        json!({ "commands": rename_then_delete() }),
    ));
    assert_eq!(v["token"], json!(token('0')));
    let v = ok(r.call(cx, "co_producer.end", json!({})));
    assert_eq!(v["request"], Value::Null);
    assert_eq!(
        r.log(),
        vec![
            "co_producer_begin(drum bus)".to_owned(),
            format!("co_producer_set_stamp({})", the_stamp()),
            "co_producer_preview(2 commands, shown Some(3))".to_owned(),
            "co_producer_end".to_owned(),
        ]
    );
    // The session's refusals pass on.
    r.f.set_co_producer_error("co_producer_begin", model("Name the request."));
    let e = err(r.call(cx, "co_producer.begin", json!({ "name": "x" })));
    assert_eq!(e.message, "Name the request.");
    r.f.set_co_producer_error("co_producer_preview", busy("Finish the drag first."));
    let e = err(r.call(
        cx,
        "co_producer.preview",
        json!({ "commands": rename_then_delete() }),
    ));
    assert_eq!(e.code, ErrorCode::Busy);
    r.f.set_co_producer_error("co_producer_end", model("No request is open."));
    assert_eq!(
        err(r.call(cx, "co_producer.end", json!({}))).message,
        "No request is open."
    );
}

/// A Normalize that still runs has not changed its regions: a bounce is not
/// previewed until it has.
#[gpui::test]
fn a_bounce_is_not_previewed_while_a_normalize_runs(cx: &mut TestAppContext) {
    let r = rig(cx);
    let plan = json!([{"id": "track.bounce_in_place", "params": {"seq": 3, "lane": 30}}]);
    let normalize = cx.update(|cx| {
        AppState::global(cx).update(cx, |a, _| {
            let d = a.store.document_mut(r.doc).unwrap();
            d.normalize_events(&[71], -1.).unwrap();
            d.take_normalize_read().unwrap()
        })
    });
    let e = err(r.call(cx, "co_producer.preview", json!({ "commands": plan })));
    assert_eq!(e.code, ErrorCode::Busy);
    assert_eq!(e.message, vizdaw_app::normalize::NORMALIZE_RUNNING);
    ok(r.call(
        cx,
        "co_producer.preview",
        json!({ "commands": rename_then_delete() }),
    ));
    let reply = normalize.run();
    cx.update(|cx| {
        AppState::global(cx).update(cx, |a, _| {
            a.store.document_mut(r.doc).unwrap().land_normalize(reply)
        })
    });
    ok(r.call(cx, "co_producer.preview", json!({ "commands": plan })));
}

/// Plan 8b Task 5: `asked` follows the begin, after the request's stamp.
#[gpui::test]
fn begin_passes_asked(cx: &mut TestAppContext) {
    let r = rig(cx);
    let v = ok(r.call(
        cx,
        "co_producer.begin",
        json!({ "name": "drum bus", "asked": "put my drums on a bus" }),
    ));
    assert_eq!(v["request"]["name"], "drum bus");
    assert_eq!(
        r.log(),
        vec![
            "co_producer_begin(drum bus)".to_owned(),
            format!("co_producer_set_stamp({})", the_stamp()),
            "co_producer_set_asked(put my drums on a bus)".to_owned(),
        ]
    );
    // No `asked`: none is set.
    r.f.clear_calls();
    ok(r.call(cx, "co_producer.begin", json!({ "name": "strings" })));
    assert_eq!(
        r.log(),
        vec![
            "co_producer_begin(strings)".to_owned(),
            format!("co_producer_set_stamp({})", the_stamp()),
        ]
    );
    // A refused `asked` is the call's failure, in the session's words.
    r.f.set_co_producer_error(
        "co_producer_set_asked",
        model("What was asked is over 500 characters."),
    );
    let e = err(r.call(
        cx,
        "co_producer.begin",
        json!({ "name": "pads", "asked": "x" }),
    ));
    assert_eq!(e.message, "What was asked is over 500 characters.");
}

/// Plan 8d Task 5: `co_producer.plugins` answers the list for its kind.
#[gpui::test]
fn plugins_answer_the_list(cx: &mut TestAppContext) {
    let r = rig(cx);
    let asked: Arc<std::sync::Mutex<Vec<Option<PluginKindTag>>>> = Arc::default();
    let seen = asked.clone();
    cx.update(|cx| {
        co_producer::set_plugin_list(
            Box::new(move |kind| {
                seen.lock().unwrap().push(kind);
                CoProducerPluginsRow {
                    plugins: vec![CoProducerPluginRow {
                        plugin: "multi-q".into(),
                        name: "Multi-Q".into(),
                        maker: "VizDAW".into(),
                        format: "clap".into(),
                        kind: PluginKindTag::Effect,
                        version: "1".into(),
                        status: "ok".into(),
                        blocklisted: false,
                        usable: true,
                        category: String::new(),
                    }],
                    truncated: true,
                }
            }),
            cx,
        )
    });
    let v = ok(r.call(cx, "co_producer.plugins", json!({ "kind": "effect" })));
    assert_eq!(v["plugins"][0]["name"], "Multi-Q");
    assert_eq!(v["truncated"], true);
    assert_eq!(*asked.lock().unwrap(), vec![Some(PluginKindTag::Effect)]);
    ok(r.call(cx, "co_producer.plugins", json!({})));
    assert_eq!(
        *asked.lock().unwrap(),
        vec![Some(PluginKindTag::Effect), None]
    );
}

#[gpui::test]
fn params_answer_for_the_document(cx: &mut TestAppContext) {
    let r = rig(cx);
    let v = ok(r.call(cx, "co_producer.params", json!({ "slot": 7 })));
    assert_eq!(v["doc"], json!(r.doc.0.to_string()));
    assert_eq!(v["slot"], 7);
    r.f.fail_next("co_producer_params", model("This song has no slot 8."));
    let e = err(r.call(cx, "co_producer.params", json!({ "slot": 8 })));
    assert_eq!(e.code, ErrorCode::Failed);
    assert_eq!(e.message, "This song has no slot 8.");
    r.f.fail_next("co_producer_params", busy("Finish the drag first."));
    assert_eq!(
        err(r.call(cx, "co_producer.params", json!({ "slot": 7 }))).code,
        ErrorCode::Busy
    );
}

/// The two reads enter nothing.
#[gpui::test]
fn reads_enter_nothing(cx: &mut TestAppContext) {
    let r = rig(cx);
    cx.update(|cx| {
        co_producer::set_plugin_list(
            Box::new(|_| CoProducerPluginsRow {
                plugins: vec![],
                truncated: false,
            }),
            cx,
        )
    });
    for (cmd, p) in [
        ("co_producer.plugins", json!({})),
        ("co_producer.plugins", json!({ "kind": "effect" })),
        ("co_producer.plugins", json!({ "kind": "instrument" })),
        ("co_producer.params", json!({ "slot": 7 })),
        ("co_producer.params", json!({ "slot": 4 })),
    ] {
        let _ = r.call(cx, cmd, p);
    }
    assert!(
        !r.f.calls()
            .iter()
            .any(|c| c.starts_with("co_producer_enter")),
        "{:?}",
        r.f.calls()
    );
    assert!(!r.f.calls().iter().any(|c| c.starts_with("run_mixer")));
}

fn mixer_plan(id: &str) -> Value {
    json!({ "id": id, "params": { "strip": 1, "gain_db": "-3" } })
}

/// Plan 8d Task 5: a failing mixer edit reached through
/// `co_producer.apply` is its line, and no sheet or alert opens.
#[gpui::test]
fn no_sheets_for_mixer_edits(cx: &mut TestAppContext) {
    let r = rig(cx);
    r.f.set_call_error("run_mixer", Some(model("Strip 9 is not in this song.")));
    let v = ok(r.call(
        cx,
        "co_producer.apply",
        apply(
            &token('c'),
            json!([
                mixer_plan("mixer.set_strip"),
                { "id": "mixer.remove_bus", "params": { "strip": 1 } }
            ]),
        ),
    ));
    assert_eq!(
        v["results"],
        json!([
            "mixer.set_strip: Strip 9 is not in this song.",
            format!("mixer.remove_bus: {NOT_RUN}")
        ])
    );
    assert_eq!(r.store_alert(cx), None);
    assert!(!r.sheet_open(cx, r.doc));
}

/// Plan 8d Task 5: a mixer edit runs only after a take.
#[gpui::test]
fn mixer_edits_run_only_after_a_take(cx: &mut TestAppContext) {
    let r = rig(cx);
    let e = err(r.run(
        cx,
        "mixer.set_strip",
        json!({ "strip": 1, "gain_db": "-3" }),
    ));
    assert_eq!(e.code, ErrorCode::NotAllowed);
    // A new bus fed from a strip changes that strip: a change.
    let e = err(r.run(cx, "mixer.new_bus", json!({ "strip": 1 })));
    assert_eq!(e.code, ErrorCode::NotAllowed);
    assert!(r.f.calls().is_empty(), "{:?}", r.f.calls());

    // A new plug-in instrument track adds: between enter and leave.
    ok(r.run(
        cx,
        "track.new_plugin_instrument",
        json!({ "seq": 3, "plugin": "built-in-synth" }),
    ));
    assert_eq!(
        r.log(),
        vec![
            enter(),
            "run_mixer(track.new_plugin_instrument)".to_owned(),
            LEAVE.to_owned()
        ]
    );

    // After the take.
    r.f.clear_calls();
    let v = ok(r.apply_allowed(cx, json!([mixer_plan("mixer.set_strip")])));
    assert_eq!(v["results"], json!(["mixer.set_strip: done"]));
    assert_eq!(
        r.log(),
        vec![
            enter(),
            take(1, "Sheet"),
            "run_mixer(mixer.set_strip)".to_owned(),
            LEAVE.to_owned()
        ]
    );

    // The composer's no runs nothing, and takes nothing.
    r.f.clear_calls();
    r.needs_yes();
    let t = r.send(
        cx,
        "co_producer.apply",
        apply(&token('c'), json!([mixer_plan("mixer.set_strip")])),
    );
    ok(r.answer(cx, false));
    r.pump(cx);
    let e = err(r.co.reply_to(t).unwrap());
    assert_eq!(e.message, NOT_ALLOWED);
    assert!(!r.f.calls().iter().any(|c| c.starts_with("run_mixer")));
    assert!(
        !r.f.calls()
            .iter()
            .any(|c| c.starts_with("co_producer_take"))
    );
}

/// `track.set_instrument` (stems import): refused on `command.run`; a plan
/// of two waits for VizDAW's own sheet, and the composer's no runs nothing.
#[gpui::test]
fn a_plan_waits_for_the_approval_sheet(cx: &mut TestAppContext) {
    const ID: &str = "track.set_instrument";
    let params = |lane: i64| json!({ "seq": 3, "lane": lane, "plugin": "built-in-synth" });
    let plan = json!([
        { "id": ID, "params": params(30) },
        { "id": ID, "params": params(31) },
    ]);
    let r = rig(cx);
    let e = err(r.run(cx, ID, params(30)));
    assert_eq!(e.code, ErrorCode::NotAllowed);
    assert!(r.f.calls().is_empty(), "{:?}", r.f.calls());

    r.needs_yes();
    let t = r.send(cx, "co_producer.apply", apply(&token('c'), plan.clone()));
    assert!(r.co.reply_to(t).is_none(), "the apply waits");
    assert!(r.sheet_open(cx, r.doc));
    assert!(r.f.run_mixers().is_empty());
    ok(r.answer(cx, false));
    r.pump(cx);
    assert_eq!(err(r.co.reply_to(t).unwrap()).message, NOT_ALLOWED);
    assert!(!r.sheet_open(cx, r.doc));
    assert!(r.f.run_mixers().is_empty());

    r.f.clear_calls();
    let v = ok(r.apply_allowed(cx, plan));
    let done = format!("{ID}: done");
    assert_eq!(v["results"], json!([done, done]));
    let ran = format!("run_mixer({ID})");
    assert_eq!(
        r.log(),
        vec![
            enter(),
            take(2, "Sheet"),
            ran.clone(),
            ran,
            LEAVE.to_owned()
        ]
    );
}

#[gpui::test]
fn notes_note_and_folder_pass_through(cx: &mut TestAppContext) {
    let r = rig(cx);
    let v = ok(r.call(cx, "co_producer.notes", json!({})));
    assert_eq!(v["doc"], json!(r.doc.0.to_string()));
    assert_eq!(r.log(), vec!["co_producer_notes".to_owned()]);

    r.f.clear_calls();
    ok(r.call(cx, "co_producer.begin", json!({ "name": "drum bus" })));
    r.f.clear_calls();
    let v = ok(r.call(cx, "co_producer.note", json!({ "text": "dry verse" })));
    assert_eq!(v["request"]["name"], "drum bus");
    assert_eq!(r.log(), vec!["co_producer_note(dry verse)".to_owned()]);

    r.f.clear_calls();
    let v = ok(r.call(cx, "co_producer.export_folder", json!({ "what": "stems" })));
    assert_eq!(v["path"], format!("/tmp/exports/Stems {}", the_date()));
    assert_eq!(
        r.log(),
        vec![format!("co_producer_export_folder(Stems,{})", the_date())]
    );

    // The session's refusals pass on.
    r.f.fail_next(
        "co_producer_note",
        model("Open a request first (begin_request)."),
    );
    assert_eq!(
        err(r.call(cx, "co_producer.note", json!({ "text": "x" }))).message,
        "Open a request first (begin_request)."
    );
    r.f.fail_next(
        "co_producer_notes",
        model("Notes.md is not a plain file, so Co-Producer leaves it alone."),
    );
    assert_eq!(
        err(r.call(cx, "co_producer.notes", json!({}))).message,
        "Notes.md is not a plain file, so Co-Producer leaves it alone."
    );
}

/// Turning the switch off ends the open request through the session's
/// end, which writes its entry.
#[gpui::test]
fn turning_the_switch_off_ends_the_request(cx: &mut TestAppContext) {
    let r = rig(cx);
    ok(r.call(cx, "co_producer.begin", json!({ "name": "one" })));
    r.f.clear_calls();
    ok(r.dev_call(
        cx,
        "command.run",
        json!({ "id": "settings.co_producer", "params": { "on": false } }),
    ));
    assert_eq!(Rig::co_log(&r.f), vec!["co_producer_end".to_owned()]);
    assert!(r.sink.calls().contains(&"stop".to_owned()));
    use vizdaw_app::DocSession;
    assert!(r.f.co_producer_request().is_none());
}

#[gpui::test]
fn no_document_is_no_document(cx: &mut TestAppContext) {
    let r = bare(cx);
    for (cmd, p) in [
        ("co_producer.begin", json!({ "name": "x" })),
        ("co_producer.notes", json!({})),
        ("co_producer.note", json!({ "text": "x" })),
        ("co_producer.export_folder", json!({ "what": "stems" })),
        ("co_producer.export", json!({ "what": "mix" })),
        ("co_producer.midi_notes", json!({ "seq": 3, "lane": 5 })),
        ("co_producer.params", json!({ "slot": 7 })),
    ] {
        let e = err(r.call(cx, cmd, p));
        assert_eq!(e.code, ErrorCode::NoDocument, "{cmd}");
        assert_eq!(e.message, "No document is open.", "{cmd}");
    }
    // A window that names no document is `no_window`.
    let e = err(r.call(cx, "co_producer.status", json!({ "window": 99 })));
    assert_eq!(e.code, ErrorCode::NoWindow);
}

/// A note chore, a marker rename or a marker removal changes the
/// composer's work: `command.run` refuses it with no enter.
#[gpui::test]
fn change_chores_are_refused_on_command_run(cx: &mut TestAppContext) {
    let r = rig(cx);
    for (chore, p) in [
        (
            "modify.transpose_notes",
            json!({ "seq": 1, "lanes": "1,2", "semitones": 2 }),
        ),
        (
            "marker.rename",
            json!({ "seq": 1, "index": 1, "name": "B" }),
        ),
        ("marker.remove", json!({ "seq": 1, "index": 1 })),
    ] {
        r.f.clear_calls();
        let e = err(r.run(cx, chore, p));
        assert_eq!(e.code, ErrorCode::NotAllowed, "{chore}");
        assert_eq!(
            e.message,
            format!(
                "{chore} changes your work: preview it with co_producer.preview and apply it with the composer's yes."
            )
        );
        assert!(r.f.calls().is_empty(), "{chore}");
    }
    // Adding a marker adds freely: it runs in the stretch.
    let _ = r.run(
        cx,
        "marker.add",
        json!({ "seq": 1, "tick": 0, "name": "Verse" }),
    );
    let log = r.log();
    assert_eq!(log.first(), Some(&enter()), "{log:?}");
    assert_eq!(log.last().map(String::as_str), Some(LEAVE), "{log:?}");
}

/// A change chore runs only after a take with a yes: the sheet's Allow
/// or a standing approval for the caller; a no runs nothing.
#[gpui::test]
fn change_chores_run_only_after_a_granted_take(cx: &mut TestAppContext) {
    let r = rig(cx);
    let plan = json!([{ "id": "marker.remove", "params": { "seq": 1, "index": 1 } }]);
    let v = ok(r.apply_allowed(cx, plan.clone()));
    assert_eq!(v["results"].as_array().unwrap().len(), 1);
    assert_eq!(r.log()[..2], [enter(), take(1, "Sheet")]);

    // The composer said no on the sheet: no take.
    r.f.clear_calls();
    r.needs_yes();
    let t = r.send(cx, "co_producer.apply", apply(&token('c'), plan.clone()));
    ok(r.answer(cx, false));
    r.pump(cx);
    assert_eq!(err(r.co.reply_to(t).unwrap()).message, NOT_ALLOWED);
    assert!(
        !r.f.calls()
            .iter()
            .any(|c| c.starts_with("co_producer_take"))
    );

    // A standing approval for the caller is the other yes.
    r.f.clear_calls();
    r.with_co(cx, |co| {
        co.settings
            .grant(vizdaw_app::co_producer::StandingApproval {
                key: format!("signed:{}:com.example.chat", FakeClientFacts::TEAM),
                verified: true,
                name: "Helper Chat".into(),
                team: Some(FakeClientFacts::TEAM.into()),
                identifier: Some("com.example.chat".into()),
                path: None,
                label: None,
                granted: 0.0,
            })
    });
    let mut t8 = [0u32; 8];
    t8.copy_from_slice(&FakeClientFacts::token(FakeClientFacts::MCP_PID));
    *r.co.peer.borrow_mut() = Some(t8);
    r.needs_yes();
    let v = ok(r.call(
        cx,
        "co_producer.apply",
        json!({ "token": token('c'), "commands": plan, "client": "Helper Chat" }),
    ));
    assert!(v["results"].is_array());
    assert_eq!(r.log()[..2], [enter(), take(1, "Standing")]);
    assert!(!r.sheet_open(cx, r.doc));
}

fn bounced(path: &str) -> BouncedFileRow {
    BouncedFileRow {
        path: path.into(),
        frames: 96_000,
        rate: 48_000,
        bits: "24-bit".into(),
        channels: 2,
        clipped: 0,
        loudness: None,
    }
}

fn arg(name: &str, v: &str) -> ControlArg {
    ControlArg {
        name: name.into(),
        value: ControlValue::Text { value: v.into() },
    }
}

fn stems_plan(folder: &str) -> ExportPlanRow {
    ExportPlanRow {
        folder: folder.into(),
        id: "file.bounce".into(),
        args: vec![
            arg("source", "stems"),
            arg("strips", "2,3"),
            arg("path", folder),
        ],
    }
}

/// `co_producer.export` plans with the app's date, runs the plan's
/// command between enter and leave, and answers from the finished job.
#[gpui::test]
fn export_runs_the_planned_command(cx: &mut TestAppContext) {
    let r = rig(cx);
    let folder = abs!("/Users/x/Exports/Song — Stems — 2026-11-14");
    r.f.set_export_plan(Some(stems_plan(folder)));
    r.f.script_job(JobScript::done().steps(&[0.5]).bounce(BounceResultRow {
        files: vec![
            bounced(&format!("{folder}/Bass.wav")),
            bounced(&format!("{folder}/Keys.wav")),
        ],
        media: vec![],
    }));
    let t = r.send(cx, "co_producer.export", json!({ "what": "stems" }));
    let log = r.log();
    assert_eq!(log.first(), Some(&enter()), "{log:?}");
    assert_eq!(
        log[1],
        format!("co_producer_export_plan(Stems,{})", the_date())
    );
    assert!(log.iter().any(|c| c.starts_with("bounce(")), "{log:?}");
    assert_eq!(log.last().map(String::as_str), Some(LEAVE));
    // Not yet: the job runs.
    assert!(r.co.reply_to(t).is_none());
    for _ in 0..3 {
        r.pump(cx);
    }
    let v = ok(r.co.reply_to(t).expect("answered once the job ended"));
    assert_eq!(v["folder"], folder);
    assert_eq!(
        v["written"],
        json!([format!("{folder}/Bass.wav"), format!("{folder}/Keys.wav")])
    );
    assert_eq!(v["summary"], Value::Null);
}

/// A DAWproject export answers the job's `written` and its summary.
#[gpui::test]
fn export_of_a_dawproject_answers_its_report(cx: &mut TestAppContext) {
    let r = rig(cx);
    let folder = abs!("/tmp/Song — DAWproject — 2026-11-14");
    let file = format!("{folder}/Song.dawproject");
    r.f.set_export_plan(Some(ExportPlanRow {
        folder: folder.into(),
        id: "file.export_dawproject".into(),
        args: vec![arg("path", &file)],
    }));
    r.f.script_job(
        JobScript::done()
            .steps(&[0.5])
            .written(&[&file])
            .report(ReportRow {
                summary: "Exported 4 tracks".into(),
                items: vec![],
            }),
    );
    let t = r.send(cx, "co_producer.export", json!({ "what": "dawproject" }));
    for _ in 0..3 {
        r.pump(cx);
    }
    let v = ok(r.co.reply_to(t).expect("answered"));
    assert_eq!(v["folder"], folder);
    assert_eq!(v["written"], json!([file]));
    assert_eq!(v["summary"], "Exported 4 tracks");
}

/// The request's entry lists the files a job really wrote, once each.
#[gpui::test]
fn written_files_are_recorded(cx: &mut TestAppContext) {
    let r = rig(cx);
    // An outward `command.run`: the job's files, not its `path`.
    r.f.script_job(JobScript::done().steps(&[0.5]).bounce(BounceResultRow {
        files: vec![
            bounced(abs!("/tmp/out/A.wav")),
            bounced(abs!("/tmp/out/A.wav")),
        ],
        media: vec![],
    }));
    let t = r.send(
        cx,
        "command.run",
        json!({ "id": "file.bounce", "params": { "source": "stems", "strips": "1", "path": abs!("/tmp/out") } }),
    );
    assert!(
        !r.f.calls()
            .iter()
            .any(|c| c.starts_with("co_producer_file"))
    );
    for _ in 0..3 {
        r.pump(cx);
    }
    assert!(r.co.reply_to(t).is_some());
    let files: Vec<String> =
        r.f.calls()
            .into_iter()
            .filter(|c| c.starts_with("co_producer_file"))
            .collect();
    assert_eq!(
        files,
        vec![format!("co_producer_file({})", abs!("/tmp/out/A.wav"))]
    );
    // Once only.
    let doc = r.doc;
    cx.update(|cx| co_producer::job_ended(doc, 1, cx));
    assert_eq!(
        r.f.calls()
            .iter()
            .filter(|c| c.starts_with("co_producer_file"))
            .count(),
        1
    );

    // A command that fails at once records nothing.
    r.f.clear_calls();
    r.f.fail_next("bounce", model("no room"));
    let _ = r.run(
        cx,
        "file.bounce",
        json!({ "source": "mix", "path": abs!("/tmp/c.wav") }),
    );
    assert!(
        !r.f.calls()
            .iter()
            .any(|c| c.starts_with("co_producer_file"))
    );
}

/// A refused plan answers its sentence and runs no command.
#[gpui::test]
fn a_refused_plan_runs_nothing(cx: &mut TestAppContext) {
    let r = rig(cx);
    r.f.set_co_producer_error(
        "co_producer_export_plan",
        model("There is nothing to bounce: no strip plays audio."),
    );
    let e = err(r.call(cx, "co_producer.export", json!({ "what": "stems" })));
    assert_eq!(e.code, ErrorCode::Failed);
    assert_eq!(
        e.message,
        "There is nothing to bounce: no strip plays audio."
    );
    assert_eq!(r.log(), vec![enter(), LEAVE.to_owned()]);
}

/// An export refused at its start leaves no folder.
#[gpui::test]
fn a_refused_export_leaves_no_folder(cx: &mut TestAppContext) {
    let r = rig(cx);
    let folder = abs!("/tmp/Song — Stems — 2026-11-14");
    r.f.set_export_plan(Some(stems_plan(folder)));
    r.f.fail_next("bounce", busy("A bounce is running."));
    let e = err(r.call(cx, "co_producer.export", json!({ "what": "stems" })));
    assert_eq!(e.code, ErrorCode::Busy);
    assert_eq!(
        r.log(),
        vec![
            enter(),
            format!("co_producer_export_plan(Stems,{})", the_date()),
            format!("co_producer_drop_export({folder})"),
            LEAVE.to_owned(),
        ]
    );
    // The retry plans again and starts.
    r.f.clear_calls();
    let t = r.send(cx, "co_producer.export", json!({ "what": "stems" }));
    assert!(r.log().iter().any(|c| c.starts_with("bounce(")));
    assert!(
        !r.log()
            .iter()
            .any(|c| c.starts_with("co_producer_drop_export"))
    );
    let _ = t;
}

/// Recording (or a held drag): the enter refuses, so no plan is made.
#[gpui::test]
fn an_export_while_recording_plans_nothing(cx: &mut TestAppContext) {
    let r = rig(cx);
    r.f.set_co_producer_error("co_producer_enter", busy("Stop recording first."));
    let e = err(r.call(cx, "co_producer.export", json!({ "what": "mix" })));
    assert_eq!(e.code, ErrorCode::Busy);
    assert_eq!(e.message, "Stop recording first.");
    assert!(r.log().is_empty(), "{:?}", r.log());
}

/// A failing export job is the call's failure, and an alert it left is
/// taken, so no sheet opens; the files it wrote are recorded.
#[gpui::test]
fn no_sheets_for_chores(cx: &mut TestAppContext) {
    let r = rig(cx);
    let folder = abs!("/tmp/Song — Stems — 2026-11-14");
    r.f.set_export_plan(Some(stems_plan(folder)));
    r.f.script_job(JobScript::failed("disk full").steps(&[0.5]));
    let t = r.send(cx, "co_producer.export", json!({ "what": "stems" }));
    cx.update(|cx| {
        AppState::global(cx).update(cx, |s, _| {
            s.store.post_alert(vizdaw_app::alerts::AlertItem::new(
                "Bounce Failed",
                "disk full",
            ))
        })
    });
    for _ in 0..3 {
        r.pump(cx);
    }
    let e = err(r.co.reply_to(t).expect("answered"));
    assert_eq!(e.code, ErrorCode::Failed);
    assert!(e.message.starts_with("disk full"), "{}", e.message);
    assert_eq!(r.store_alert(cx), None, "the alert was taken");
}

#[gpui::test]
fn requests_the_gate_refuses_are_not_allowed_here_too(cx: &mut TestAppContext) {
    let r = rig(cx);
    let e = err(r.call(cx, "app.quit", json!({})));
    assert_eq!(e.code, ErrorCode::NotAllowed);
    assert!(r.f.calls().is_empty());
}

#[gpui::test]
fn turning_off_stops_and_closes_requests(cx: &mut TestAppContext) {
    let r = bare(cx);
    let b = Arc::new(demo_fake());
    r.more.lock().unwrap().push_back(b.clone());
    r.new_demo(cx);
    r.new_demo(cx);
    use vizdaw_app::DocSession;
    r.f.co_producer_begin("one".into()).unwrap();
    r.f.clear_calls();
    b.clear_calls();
    cx.update(|cx| co_producer::tidy(true, cx));
    assert_eq!(Rig::co_log(&r.f), vec!["co_producer_end".to_owned()]);
    assert!(r.f.co_producer_request().is_none());
    assert!(Rig::co_log(&b).is_empty());
}

#[gpui::test]
fn idle_tidy_ends_only_idle_requests(cx: &mut TestAppContext) {
    let r = rig(cx);
    use vizdaw_app::DocSession;
    r.f.co_producer_begin("one".into()).unwrap();
    r.f.clear_calls();
    cx.update(|cx| co_producer::tidy(false, cx));
    assert_eq!(r.f.calls(), vec![format!("co_producer_idle({IDLE_MS})")]);
    assert!(r.f.co_producer_request().is_some());
    // One that ended refreshes the document (its Undo title).
    r.f.set_co_producer_idle(Some("one".into()));
    r.f.set_undo_label(Some("Co-Producer: One"));
    cx.update(|cx| co_producer::tidy(false, cx));
    assert_eq!(r.undo_label(cx).as_deref(), Some("Co-Producer: One"));

    // Not while its sheet is open.
    r.f.set_co_producer_idle(None);
    r.needs_yes();
    let _ = r.send(cx, "co_producer.apply", apply(&token('c'), rename()));
    assert!(r.sheet_open(cx, r.doc));
    r.f.clear_calls();
    cx.update(|cx| co_producer::tidy(false, cx));
    assert!(r.f.calls().is_empty(), "{:?}", r.f.calls());
}

/// Ruling P8: an alert a call's job left is the call's failure, and is
/// taken; an alert that was there before is not this call's.
#[gpui::test]
fn alerts_are_the_calls_failure(cx: &mut TestAppContext) {
    let r = rig(cx);
    let folder = abs!("/tmp/Song — Stems — 2026-11-14");
    r.f.set_export_plan(Some(stems_plan(folder)));
    cx.update(|cx| {
        AppState::global(cx).update(cx, |s, _| {
            s.store.post_alert(vizdaw_app::alerts::AlertItem::new(
                "Earlier",
                "already showing",
            ))
        })
    });
    r.f.script_job(JobScript::done().steps(&[0.5]));
    let t = r.send(cx, "co_producer.export", json!({ "what": "stems" }));
    cx.update(|cx| {
        AppState::global(cx).update(cx, |s, _| {
            s.store.post_alert(vizdaw_app::alerts::AlertItem::new(
                "Export Failed",
                "disk full",
            ))
        })
    });
    for _ in 0..3 {
        r.pump(cx);
    }
    let e = err(r.co.reply_to(t).expect("answered"));
    assert_eq!(e.message, "Export Failed: disk full");
    let left: Vec<String> = cx.update(|cx| {
        AppState::global(cx)
            .read(cx)
            .store
            .alerts()
            .map(|(_, a)| a.title.clone())
            .collect()
    });
    assert_eq!(left, vec!["Earlier".to_owned()]);
}

fn spec() -> Value {
    json!({ "title": "Night Drive", "tracks": [{ "name": "Bass", "plays": "bass" }] })
}

/// `co_producer.starter` makes exactly one new song; in it the request
/// "start <title>" is begun, entered, built, left and ended. The answer
/// names its window; the composer's own song is untouched.
#[gpui::test]
fn starter_opens_one_new_song(cx: &mut TestAppContext) {
    let r = rig(cx);
    ok(r.call(cx, "co_producer.begin", json!({ "name": "mix the drums" })));
    r.f.clear_calls();
    let v = ok(r.call(cx, "co_producer.starter", json!({ "spec": spec() })));
    let new_doc: u64 = v["doc"].as_str().unwrap().parse().unwrap();
    assert_ne!(new_doc, r.doc.0);
    assert!(v["window"].as_i64().is_some());
    assert_eq!(v["title"], "Night Drive");
    assert_eq!(r.doc_count(cx), 2);
    // The composer's song: nothing entered, its request still open.
    assert!(Rig::co_log(&r.f).is_empty(), "{:?}", r.f.calls());
    use vizdaw_app::DocSession;
    assert_eq!(r.f.co_producer_request().unwrap().name, "mix the drums");
    assert_eq!(r.store_alert(cx), None);
    assert!(r.with_co(cx, |co| co.starter.is_none()));
}

/// A refused build closes the new song with no sheet and no question.
#[gpui::test]
fn bad_starter_opens_no_window(cx: &mut TestAppContext) {
    let r = rig(cx);
    let windows =
        |cx: &mut TestAppContext| cx.update(|cx| AppState::global(cx).read(cx).windows().len());
    let before = windows(cx);
    // Every new song the empty maker makes refuses its build.
    *r.empty_hook.lock().unwrap() = Box::new(|f: &FakeSession| {
        f.set_co_producer_error(
            "co_producer_starter",
            model("A starter project needs a new song."),
        )
    });
    let e = err(r.call(cx, "co_producer.starter", json!({ "spec": spec() })));
    assert_eq!(e.code, ErrorCode::Failed);
    assert_eq!(e.message, "A starter project needs a new song.");
    assert_eq!(r.doc_count(cx), 1);
    assert_eq!(windows(cx), before);
    assert_eq!(r.store_alert(cx), None);
    assert!(Rig::co_log(&r.f).is_empty());
    // Hostile text the gate would refuse makes no song here either.
    let e = err(r.call(cx, "co_producer.starter", json!({ "spec": { "title": 7 } })));
    assert_eq!(e.code, ErrorCode::InvalidParams);
    assert_eq!(r.doc_count(cx), 1);
}

/// A File › New that fails for a starter is the call's failure and posts
/// no alert, not even one queued behind an alert already up.
#[gpui::test]
fn a_failed_new_song_posts_no_alert(cx: &mut TestAppContext) {
    let r = rig(cx);
    cx.update(|cx| {
        AppState::global(cx).update(cx, |s, _| {
            s.store
                .post_alert(vizdaw_app::alerts::AlertItem::new("Earlier", "already up"))
        })
    });
    *r.empty_fail.lock().unwrap() = Some("The disk is full.".into());
    let e = err(r.call(cx, "co_producer.starter", json!({ "spec": spec() })));
    assert_eq!(e.code, ErrorCode::Failed);
    assert_eq!(e.message, "The disk is full.");
    let left: Vec<String> = cx.update(|cx| {
        AppState::global(cx)
            .read(cx)
            .store
            .alerts()
            .map(|(_, a)| a.title.clone())
            .collect()
    });
    assert_eq!(left, vec!["Earlier".to_owned()], "nothing queued behind it");
    assert_eq!(r.doc_count(cx), 1);
}

/// A refused end closes the new song quietly; the next starter runs.
#[gpui::test]
fn a_refused_end_closes_the_new_song(cx: &mut TestAppContext) {
    let r = rig(cx);
    *r.empty_hook.lock().unwrap() = Box::new(|f: &FakeSession| {
        f.fail_next("co_producer_end", model("The notes could not be written."))
    });
    let e = err(r.call(cx, "co_producer.starter", json!({ "spec": spec() })));
    assert_eq!(e.message, "The notes could not be written.");
    assert_eq!(r.doc_count(cx), 1);
    assert_eq!(r.store_alert(cx), None);
    // The flag was not left set: the next starter runs.
    *r.empty_hook.lock().unwrap() = Box::new(|_: &FakeSession| {});
    ok(r.call(cx, "co_producer.starter", json!({ "spec": spec() })));
}

/// A second starter while the first is being made is `busy`.
#[gpui::test]
fn one_starter_at_a_time(cx: &mut TestAppContext) {
    let r = rig(cx);
    cx.update(|cx| co_producer::hold_starter_windows(true, cx));
    let first = r.send(cx, "co_producer.starter", json!({ "spec": spec() }));
    assert!(r.co.reply_to(first).is_none());
    let e = err(r.call(cx, "co_producer.starter", json!({ "spec": spec() })));
    assert_eq!(e.code, ErrorCode::Busy);
    assert_eq!(e.message, STARTER_BUSY);
    assert_eq!(r.doc_count(cx), 2);
    cx.update(|cx| co_producer::hold_starter_windows(false, cx));
    r.pump(cx);
    ok(r.co.reply_to(first).expect("the first starter answered"));
    // Once answered, the next one may start.
    ok(r.call(cx, "co_producer.starter", json!({ "spec": spec() })));
}

/// A starter whose window never appears answers the timeout and closes
/// its new song quietly; the next starter may then run.
#[gpui::test]
fn a_starter_that_never_shows_closes_its_song(cx: &mut TestAppContext) {
    let r = rig(cx);
    cx.update(|cx| co_producer::hold_starter_windows(true, cx));
    let t = r.send(cx, "co_producer.starter", json!({ "spec": spec() }));
    assert!(r.co.reply_to(t).is_none());
    assert_eq!(r.doc_count(cx), 2);
    cx.executor().advance_clock(Duration::from_secs(31));
    r.pump(cx);
    let e = err(r.co.reply_to(t).expect("answered"));
    assert_eq!(e.code, ErrorCode::Timeout);
    assert_eq!(r.doc_count(cx), 1);
    assert_eq!(r.store_alert(cx), None);
    assert!(r.with_co(cx, |co| co.starter.is_none()));
}

/// The two reads answer for the resolved document; neither enters.
#[gpui::test]
fn reads_answer_for_the_document(cx: &mut TestAppContext) {
    let r = rig(cx);
    let v = ok(r.call(
        cx,
        "co_producer.midi_notes",
        json!({ "seq": 3, "lane": 5, "start": 0, "end": 15360 }),
    ));
    assert_eq!(v["doc"], json!(r.doc.0.to_string()));
    assert_eq!(v["seq"], 3);
    assert_eq!(v["lane"], 5);
    r.f.fail_next(
        "co_producer_midi_notes",
        model("Track 9 is not in sequence 3."),
    );
    let e = err(r.call(cx, "co_producer.midi_notes", json!({ "seq": 3, "lane": 9 })));
    assert_eq!(e.code, ErrorCode::Failed);
    assert_eq!(e.message, "Track 9 is not in sequence 3.");
    let v = ok(r.call(
        cx,
        "co_producer.automation",
        json!({ "seq": 3, "target": "fader:1", "start": 0, "end": 61440 }),
    ));
    assert_eq!(v["target"], "fader:1");
    assert!(
        !r.f.calls()
            .iter()
            .any(|c| c.starts_with("co_producer_enter")),
        "reads enter nothing"
    );
    assert!(r.f.creatives_run().is_empty());
}

/// A failing `run_creative` through `co_producer.apply` is its line, and
/// no sheet opens; `command.run` of it is refused before enter.
#[gpui::test]
fn no_sheets_for_creative_edits(cx: &mut TestAppContext) {
    let r = rig(cx);
    let given = json!({
        "seq": 1, "target": "fader:1", "start": 0, "end": 61440,
        "points": "0:0 61440:-144"
    });
    let e = err(r.run(cx, "automation.write", given.clone()));
    assert_eq!(e.code, ErrorCode::NotAllowed);
    assert!(r.f.calls().is_empty());
    r.f.set_co_producer_error("run_creative", model("This song has no fader:9."));
    let v = ok(r.call(
        cx,
        "co_producer.apply",
        apply(
            &token('d'),
            json!([{ "id": "automation.write", "params": given }]),
        ),
    ));
    assert_eq!(
        v["results"],
        json!(["automation.write: This song has no fader:9."])
    );
    assert_eq!(r.store_alert(cx), None);
    assert!(!r.sheet_open(cx, r.doc));
}

#[gpui::test]
fn metrics_read_answers_totals(cx: &mut TestAppContext) {
    let r = rig(cx);
    // Off: the records are read, and no recorder is called.
    let v = ok(r.call(
        cx,
        "co_producer.metrics",
        json!({ "days": 7, "window": r.window }),
    ));
    assert_eq!(v["on"], false);
    assert!(r.rec.calls().is_empty());
    // On: flushed first.
    ok(r.dev_call(
        cx,
        "command.run",
        json!({ "id": "settings.co_producer_metrics", "params": { "on": true } }),
    ));
    let v = ok(r.call(cx, "co_producer.metrics", json!({ "days": 7 })));
    assert_eq!(v["on"], true);
    assert_eq!(r.rec.calls(), vec!["flush".to_owned()]);
    assert!(
        !r.f.calls()
            .iter()
            .any(|c| c.starts_with("co_producer_enter")),
        "a read enters nothing"
    );
}

#[gpui::test]
fn metrics_read_needs_a_known_window(cx: &mut TestAppContext) {
    let r = rig(cx);
    let e = err(r.call(
        cx,
        "co_producer.metrics",
        json!({ "days": 7, "window": 99 }),
    ));
    assert_eq!(e.code, ErrorCode::NoWindow);
    assert_eq!(e.message, NO_WINDOW);
    assert!(r.f.calls().is_empty());
}

// ---------------------------------------------------------------------
// New

/// Review Focus 5: a Co-Producer command that fails still leaves.
#[gpui::test]
fn a_failed_command_still_leaves(cx: &mut TestAppContext) {
    let r = rig(cx);
    r.f.set_edit_error(Some(model("the name is refused")));
    let v = ok(r.call(cx, "co_producer.apply", apply(&token('c'), rename())));
    assert_eq!(v["results"], json!(["track.rename: the name is refused"]));
    let log = r.log();
    assert_eq!(log.last().map(String::as_str), Some(LEAVE), "{log:?}");
}

/// Review Focus 2: one sheet per document.
#[gpui::test]
fn one_sheet_per_document(cx: &mut TestAppContext) {
    let r = rig(cx);
    let b = Arc::new(demo_fake());
    r.more.lock().unwrap().push_back(b.clone());
    let (doc_b, window_b) = r.new_demo(cx);
    r.needs_yes();
    b.set_pending(Ok(PreviewRow {
        token: token('c'),
        needs_yes: true,
        always_asks: false,
        items: items(),
    }));
    let first = r.send(
        cx,
        "co_producer.apply",
        json!({ "token": token('c'), "commands": rename(), "window": r.window }),
    );
    assert!(r.co.reply_to(first).is_none(), "A's apply waits");
    let e = err(r.call(
        cx,
        "co_producer.apply",
        json!({ "token": token('c'), "commands": rename(), "window": r.window }),
    ));
    assert_eq!(e.code, ErrorCode::Busy);
    assert_eq!(e.message, ASKING_ALREADY);
    let on_b = r.send(
        cx,
        "co_producer.apply",
        json!({ "token": token('c'), "commands": rename(), "window": window_b }),
    );
    assert!(r.co.reply_to(on_b).is_none(), "B's apply waits too");
    assert!(r.sheet_open(cx, r.doc));
    assert!(r.sheet_open(cx, doc_b));
}

/// The owner's rule: a preview that needs no yes applies with no sheet.
#[gpui::test]
fn a_preview_that_needs_no_yes_applies_with_no_sheet(cx: &mut TestAppContext) {
    let r = rig(cx);
    r.f.set_pending(Ok(PreviewRow {
        token: token('c'),
        needs_yes: false,
        always_asks: false,
        items: vec![],
    }));
    let v = ok(r.call(cx, "co_producer.apply", apply(&token('c'), rename())));
    assert_eq!(v["results"], json!(["track.rename: done"]));
    assert!(r.log().contains(&take(1, "None")), "{:?}", r.log());
    assert!(!r.sheet_open(cx, r.doc));
}

/// The sheet's answer applies once: the caller hears the stretch's
/// answer directly, and a second answer finds nothing waiting.
#[gpui::test]
fn the_sheet_answer_applies_once(cx: &mut TestAppContext) {
    let r = rig(cx);
    r.needs_yes();
    let t = r.send(cx, "co_producer.apply", apply(&token('c'), rename()));
    assert!(r.co.reply_to(t).is_none());
    let hook = ok(r.answer(cx, true));
    // No peer token: a caller VizDAW cannot name.
    assert_eq!(hook["kind"], "unknown");
    assert_eq!(hook["items"][0]["thing"], "Track 1, Groove");
    r.pump(cx);
    let v = ok(r.co.reply_to(t).expect("answered"));
    assert_eq!(v["doc"], json!(r.doc.0.to_string()));
    assert_eq!(v["results"], json!(["track.rename: done"]));
    assert!(v.get("undo_label").is_some());
    // The allowed outcome is never kept in `waiting`.
    assert!(r.with_co(cx, |co| co.waiting.is_empty()));
    let e = err(r.answer(cx, true));
    assert_eq!(e.code, ErrorCode::Failed);
    assert_eq!(e.message, NO_APPROVAL_WAITING);
    r.pump(cx);
    assert_eq!(r.co.replies_to(t), 1, "answered once");
}

/// Task 4's carry: a refused wait stays in `waiting` until the channel
/// takes it by its token; a new apply on the same document replaces it,
/// and the first caller still hears the composer's no.
#[gpui::test]
fn a_refused_wait_is_taken_by_its_own_call(cx: &mut TestAppContext) {
    let r = rig(cx);
    r.needs_yes();
    let first = r.send(cx, "co_producer.apply", apply(&token('c'), rename()));
    // Refused on the sheet; the channel has not looked yet.
    let doc = r.doc;
    cx.update(|cx| {
        AppState::global(cx).update(cx, |s, _| {
            let co = s.co_producer.as_mut().unwrap();
            vizdaw_app::co_producer::approval::refuse(co, doc, s.store.document_mut(doc));
        })
    });
    assert!(r.with_co(cx, |co| co.waiting.contains_key(&doc)));
    // A new apply on the same document replaces it before the channel
    // looks; the first caller's answer is still the no.
    r.f.set_pending(Ok(PreviewRow {
        token: token('e'),
        needs_yes: true,
        always_asks: false,
        items: items(),
    }));
    let second = r.co.push("co_producer.apply", apply(&token('e'), rename()));
    let first_reply_count = r.co.replies_to(first);
    assert_eq!(first_reply_count, 0);
    r.pump(cx);
    assert_eq!(err(r.co.reply_to(first).unwrap()).message, NOT_ALLOWED);
    assert!(r.co.reply_to(second).is_none(), "the second still waits");
    assert!(r.with_co(cx, |co| active_wait(co, doc).is_some()));
    // The second is allowed: its own caller hears it applied.
    ok(r.answer(cx, true));
    r.pump(cx);
    let v = ok(r.co.reply_to(second).unwrap());
    assert_eq!(v["results"], json!(["track.rename: done"]));
}

/// The sheet left its ten minutes is a no; its caller hears it.
#[gpui::test]
fn a_sheet_left_too_long_is_a_no(cx: &mut TestAppContext) {
    let r = rig(cx);
    r.needs_yes();
    let t = r.send(cx, "co_producer.apply", apply(&token('c'), rename()));
    r.clock.fetch_add(599_000, Ordering::SeqCst);
    r.pump(cx);
    assert!(r.co.reply_to(t).is_none());
    assert!(r.sheet_open(cx, r.doc));
    r.clock.fetch_add(1_000, Ordering::SeqCst);
    r.pump(cx);
    assert_eq!(err(r.co.reply_to(t).unwrap()).message, NOT_ALLOWED);
    assert!(!r.sheet_open(cx, r.doc));
    assert!(
        r.with_co(cx, |co| co.waiting.is_empty()),
        "taken by its call"
    );
    assert!(
        !r.f.calls()
            .iter()
            .any(|c| c.starts_with("co_producer_take"))
    );
}

/// A developer `wait` and a Co-Producer `wait` pending at once are each
/// answered on their own channel.
#[gpui::test]
fn the_two_channels_keep_their_answers(cx: &mut TestAppContext) {
    let r = rig(cx);
    let d = r.dev.push(
        "wait",
        json!({ "condition": "documents_at_least", "count": 3, "timeout_ms": 60000 }),
    );
    let c = r.co.push(
        "wait",
        json!({ "condition": "documents_at_least", "count": 3, "timeout_ms": 60000 }),
    );
    cx.update(|cx| control::pump(&r.dev, cx));
    r.pump(cx);
    cx.update(|cx| control::pump(&r.dev, cx));
    r.pump(cx);
    assert!(r.dev.reply_to(d).is_none());
    assert!(r.co.reply_to(c).is_none());
    r.new_demo(cx);
    r.new_demo(cx);
    cx.update(|cx| control::pump(&r.dev, cx));
    assert!(r.dev.reply_to(d).is_some());
    assert!(
        r.co.reply_to(c).is_none(),
        "not answered on the other channel"
    );
    r.pump(cx);
    ok(r.co.reply_to(c).expect("answered on its own channel"));
    assert_eq!(r.dev.replies_to(c), 0);
}

#[gpui::test]
fn automation_write_on_the_developer_channel(cx: &mut TestAppContext) {
    let r = rig(cx);
    let v = ok(r.dev_call(
        cx,
        "command.run",
        json!({ "id": "automation.write", "params": {
            "seq": 1, "target": "fader:1", "start": 0, "end": 61440,
            "points": "0:0 61440:-144"
        } }),
    ));
    assert_eq!(v["status"], "Write Automation");
    assert!(
        r.f.calls()
            .contains(&"run_creative(automation.write)".to_owned())
    );
}

#[gpui::test]
fn only_the_developer_channel_sets_channel_on(cx: &mut TestAppContext) {
    let r = bare(cx);
    let _ = r.call(cx, "co_producer.status", json!({}));
    assert!(!cx.update(|cx| control::channel_on(cx)));
}

/// The switch really listens: a socket at the path while on, gone when
/// off; a path it cannot use is a real failure.
#[cfg_attr(
    windows,
    ignore = "the Windows server refuses a temp folder that is open to other users"
)]
#[gpui::test]
fn the_switch_starts_a_real_server(cx: &mut TestAppContext) {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("co").join("co-producer.sock");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    #[cfg(unix)]
    std::fs::set_permissions(
        path.parent().unwrap(),
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )
    .unwrap();
    let started = cx.update(|cx| co_producer::start(&path, cx));
    assert_eq!(started, None);
    assert!(
        std::fs::symlink_metadata(&path).is_ok(),
        "the socket is there"
    );
    cx.update(co_producer::stop);
    cx.run_until_parked();
    assert!(std::fs::symlink_metadata(&path).is_err(), "the socket went");
    let bad = d.path().join("x".repeat(120)).join("co-producer.sock");
    let refused = cx.update(|cx| co_producer::start(&bad, cx));
    assert!(refused.is_some());
}

/// Review fix 1 (Swift `S/ControlChannel.swift:88-92`): turning the switch
/// off drops every answer kept for the stopped server's calls, so a
/// restarted server's call with the same token never hears one.
#[gpui::test]
fn a_restarted_server_never_hears_the_last_ones_answers(cx: &mut TestAppContext) {
    let r = rig(cx);
    r.needs_yes();
    let old_apply = r.send(cx, "co_producer.apply", apply(&token('c'), rename()));
    let old_wait = r.send(
        cx,
        "wait",
        json!({ "condition": "documents_at_least", "count": 3, "timeout_ms": 60000 }),
    );
    let set = |on: bool, cx: &mut TestAppContext| {
        ok(r.dev_call(
            cx,
            "command.run",
            json!({ "id": "settings.co_producer", "params": { "on": on } }),
        ))
    };
    set(false, cx);
    set(true, cx);
    // The new server numbers its calls as the old one did.
    let fresh = FakeCalls::restarted(SourceTag::CoProducer, 1000, 2);
    // A new preview, with its own token.
    r.f.set_pending(Ok(PreviewRow {
        token: token('e'),
        needs_yes: true,
        always_asks: false,
        items: items(),
    }));
    let new_apply = fresh.push(
        "co_producer.apply",
        json!({ "token": token('e'), "commands": rename(), "window": r.window }),
    );
    let new_status = fresh.push("co_producer.status", json!({ "window": r.window }));
    assert_eq!((new_apply, new_status), (old_apply, old_wait));
    r.new_demo(cx);
    r.new_demo(cx);
    cx.update(|cx| co_producer::pump(&fresh, cx));
    cx.run_until_parked();
    assert!(
        fresh.reply_to(new_apply).is_none(),
        "the new apply waits for its own sheet: {:?}",
        fresh.reply_to(new_apply)
    );
    // The status is answered once, by its own call, not by the old wait.
    assert_eq!(fresh.replies_to(new_status), 1);
    assert!(
        ok(fresh.reply_to(new_status).unwrap())
            .get("request")
            .is_some()
    );
}

/// Slice 10l Task 7, controller ruling 2: the Settings › Co-Producer switch
/// goes through the same off path as the developer channel's. With a wait
/// and an approval sheet pending, turning it off from the tab stops the
/// server, closes the sheet with a no, and drops what was kept for the
/// stopped server's calls.
#[gpui::test]
fn turning_it_off_from_the_tab_closes_the_sheet_and_ends_the_waits(cx: &mut TestAppContext) {
    use gpui::{Modifiers, VisualTestContext};
    use vizdaw_gpui::settings_window::{SettingsTab, open_settings};
    let r = rig(cx);
    r.needs_yes();
    let apply_call = r.send(cx, "co_producer.apply", apply(&token('c'), rename()));
    let wait_call = r.send(
        cx,
        "wait",
        json!({ "condition": "documents_at_least", "count": 9, "timeout_ms": 60000 }),
    );
    assert!(r.sheet_open(cx, r.doc), "the sheet is up");
    assert!(r.co.reply_to(wait_call).is_none(), "the wait waits");
    r.sink.calls();

    // Open Settings › Co-Producer and click its switch.
    let handle = {
        cx.update(|cx| open_settings(Some(SettingsTab::CoProducer), cx));
        cx.run_until_parked();
        cx.update(|cx| AppState::global(cx).read(cx).settings_window)
            .expect("the settings window")
    };
    let mut vcx = VisualTestContext::from_window(handle.into(), cx);
    vcx.run_until_parked();
    vcx.update(|w, _| w.refresh());
    vcx.run_until_parked();
    let on = handle
        .read_with(&vcx, |v, _| v.registry().borrow().elements().to_vec())
        .unwrap();
    let switch = on
        .iter()
        .find(|e| e.role == "checkbox" && e.label == "Co-Producer")
        .expect("the switch");
    assert_eq!(switch.value.as_deref(), Some("on"));
    vcx.simulate_click(switch.bounds.center(), Modifiers::none());
    vcx.run_until_parked();

    assert!(
        r.sink.calls().contains(&"stop".to_owned()),
        "the server stopped"
    );
    assert!(!r.sheet_open(&mut *cx, r.doc), "the sheet closed");
    let refused_or_gone = r.with_co(cx, |co| co.waiting.values().all(|w| w.outcome.is_some()));
    assert!(refused_or_gone, "no sheet is still asking");
    assert!(!r.with_co(cx, |co| co.settings.on()));
    // The calls kept for the stopped server are dropped: nothing answers
    // them afterwards, and the refused preview is forgotten by the core.
    r.pump(cx);
    assert!(r.co.reply_to(wait_call).is_none());
    assert!(r.co.reply_to(apply_call).is_none());
    assert_eq!(
        Rig::co_log(&r.f),
        [format!("co_producer_forget({})", token('c'))]
    );
}

/// The same, when the server stopped where there is no `App` to clear
/// with (the settings' sink): the old server's answers are dropped by
/// their epoch on the next pump.
#[gpui::test]
fn an_old_servers_answers_are_dropped_by_epoch(cx: &mut TestAppContext) {
    let r = rig(cx);
    r.needs_yes();
    let old = r.send(cx, "co_producer.apply", apply(&token('c'), rename()));
    let doc = r.doc;
    // Refused while its server went away; nothing was cleared.
    cx.update(|cx| {
        AppState::global(cx).update(cx, |s, _| {
            let co = s.co_producer.as_mut().unwrap();
            vizdaw_app::co_producer::approval::refuse(co, doc, s.store.document_mut(doc));
        })
    });
    let fresh = FakeCalls::restarted(SourceTag::CoProducer, 1000, 2);
    r.f.set_pending(Ok(PreviewRow {
        token: token('e'),
        needs_yes: true,
        always_asks: false,
        items: items(),
    }));
    let new_apply = fresh.push("co_producer.apply", apply(&token('e'), rename()));
    assert_eq!(new_apply, old);
    cx.update(|cx| co_producer::pump(&fresh, cx));
    cx.run_until_parked();
    assert!(
        fresh.reply_to(new_apply).is_none(),
        "not answered with the old call's no: {:?}",
        fresh.reply_to(new_apply)
    );
    assert!(r.sheet_open(cx, doc), "the new apply asks on its own sheet");
}

/// Slice 10r Task 2 review I-1: the launch's Recovered Recordings, posted
/// while a Co-Producer job runs, is never the job's answer and is never
/// taken by it: it waits for the user. Once for a job that ends well, once
/// for one that fails, each with the job's own alert as well.
#[gpui::test]
fn the_rescue_message_is_no_jobs_answer(cx: &mut TestAppContext) {
    use vizdaw_app::alerts::AlertItem;
    use vizdaw_app::document::RECOVERY_TITLE;
    let r = rig(cx);
    r.f.set_export_plan(Some(stems_plan(abs!("/tmp/Song — Stems — 2026-11-14"))));
    let titles = |cx: &mut TestAppContext| -> Vec<String> {
        cx.update(|cx| {
            AppState::global(cx)
                .read(cx)
                .store
                .alerts()
                .map(|(_, a)| a.title.clone())
                .collect()
        })
    };
    let post = |cx: &mut TestAppContext, notice: bool, title: &str| {
        cx.update(|cx| {
            AppState::global(cx).update(cx, |s, _| {
                let a = AlertItem::new(title, "1 recording … was moved");
                if notice {
                    s.store.post_notice(a);
                } else {
                    s.store.post_alert(a);
                }
            })
        })
    };
    // Ends well: its answer is its own.
    r.f.script_job(JobScript::done().steps(&[0.5]));
    let t = r.send(cx, "co_producer.export", json!({ "what": "stems" }));
    post(cx, true, RECOVERY_TITLE);
    for _ in 0..3 {
        r.pump(cx);
    }
    ok(r.co.reply_to(t).expect("answered"));
    assert_eq!(titles(cx), [RECOVERY_TITLE]);
    // Fails: its own message, and only its own alert is taken.
    r.f.script_job(JobScript::failed("disk full").steps(&[0.5]));
    let t = r.send(cx, "co_producer.export", json!({ "what": "stems" }));
    post(cx, true, RECOVERY_TITLE);
    post(cx, false, "Bounce Failed");
    for _ in 0..3 {
        r.pump(cx);
    }
    let e = err(r.co.reply_to(t).expect("answered"));
    assert!(e.message.starts_with("disk full"), "{}", e.message);
    assert_eq!(titles(cx), [RECOVERY_TITLE, RECOVERY_TITLE]);
    // A job that ends well behind it still answers its own alert.
    r.f.script_job(JobScript::done().steps(&[0.5]));
    let t = r.send(cx, "co_producer.export", json!({ "what": "stems" }));
    post(cx, false, "Export Failed");
    for _ in 0..3 {
        r.pump(cx);
    }
    let e = err(r.co.reply_to(t).expect("answered"));
    assert_eq!(e.message, "Export Failed: 1 recording … was moved");
    assert_eq!(titles(cx), [RECOVERY_TITLE, RECOVERY_TITLE]);
}

/// The arrange view's tempo lane and automation lanes run on Co-Producer's
/// socket with no preview and no request: they change only what the window
/// shows. Anything else under `ui.` is still refused.
#[gpui::test]
fn lane_toggles_run_without_a_preview(cx: &mut TestAppContext) {
    use vizdaw_ffi::events::AutomationTargetRow as T;
    use vizdaw_ffi::mixer::{MixerSnapshot, StripKindRow};
    let r = rig(cx);
    r.f.set_mixer(MixerSnapshot {
        version: 0,
        strips: vec![
            strip_row(1, "Synth", StripKindRow::BuiltinSynth),
            strip_row(0, "Master", StripKindRow::Master),
        ],
        buses: vec![],
        groups: vec![],
        vcas: vec![vizdaw_app::testing::vca_row(7, "Drums", &[1], 0.)],
    });
    // The tempo lane: absent `on` toggles.
    assert!(!r.on_doc(cx, |d| d.tempo_lane_shown()));
    ok(r.run(cx, "ui.tempo_lane", json!({})));
    assert!(r.on_doc(cx, |d| d.tempo_lane_shown()));
    ok(r.run(cx, "ui.tempo_lane", json!({ "on": true })));
    assert!(r.on_doc(cx, |d| d.tempo_lane_shown()));
    ok(r.run(cx, "ui.tempo_lane", json!({ "on": false })));
    assert!(!r.on_doc(cx, |d| d.tempo_lane_shown()));
    ok(r.run(cx, "ui.tempo_lane", json!({})));
    ok(r.run(cx, "ui.tempo_lane", json!({})));
    assert!(!r.on_doc(cx, |d| d.tempo_lane_shown()));

    // A height shows it, that tall; a hidden lane has none.
    ok(r.run(cx, "ui.tempo_lane", json!({ "height": 120 })));
    assert_eq!(r.on_doc(cx, |d| d.arrange_top_band()), 120.);
    assert_eq!(
        err(r.run(cx, "ui.tempo_lane", json!({ "on": false, "height": 90 }))).code,
        ErrorCode::InvalidParams
    );
    ok(r.run(cx, "ui.tempo_lane", json!({ "on": false })));

    // A track's row.
    ok(r.run(cx, "ui.track_height", json!({ "track": 31, "height": 130 })));
    assert_eq!(r.on_doc(cx, |d| d.track_row_height(3, 31)), 130.);
    assert_eq!(
        err(r.run(cx, "ui.track_height", json!({ "track": 99, "height": 130 }),)).code,
        ErrorCode::Unavailable
    );

    // An automation lane: exactly that target, added when needed.
    let seq = r
        .on_doc(cx, |d| d.selected_seq())
        .expect("a shown sequence");
    let shown = |r: &Rig, cx: &mut TestAppContext| r.on_doc(cx, |d| d.arrange_lanes(seq, 31));
    assert_eq!(shown(&r, cx), vec![]);
    let fader = json!({ "track": 31, "target": "fader:1" });
    ok(r.run(cx, "ui.automation_lane", fader.clone()));
    assert_eq!(shown(&r, cx), vec![T::StripFader { strip: 1 }]);
    // On again changes nothing; another target is added after it.
    let mut on = fader.clone();
    on["on"] = json!(true);
    ok(r.run(cx, "ui.automation_lane", on));
    assert_eq!(shown(&r, cx), vec![T::StripFader { strip: 1 }]);
    ok(r.run(
        cx,
        "ui.automation_lane",
        json!({ "track": 31, "target": "pan:1", "on": true }),
    ));
    assert_eq!(
        shown(&r, cx),
        vec![T::StripFader { strip: 1 }, T::StripPan { strip: 1 }]
    );
    // Off closes the one lane that shows it; absent `on` toggles.
    ok(r.run(
        cx,
        "ui.automation_lane",
        json!({ "track": 31, "target": "fader:1", "on": false }),
    ));
    assert_eq!(shown(&r, cx), vec![T::StripPan { strip: 1 }]);
    ok(r.run(
        cx,
        "ui.automation_lane",
        json!({ "track": 31, "target": "pan:1" }),
    ));
    assert_eq!(shown(&r, cx), vec![]);
    // Off for a lane that is not shown is nothing to do.
    ok(r.run(
        cx,
        "ui.automation_lane",
        json!({ "track": 31, "target": "pan:1", "on": false }),
    ));

    // A height shows the lane, that tall; on a shown one it only sets it.
    for height in [120, 90] {
        ok(r.run(
            cx,
            "ui.automation_lane",
            json!({ "track": 31, "target": "pan:1", "height": height }),
        ));
        assert_eq!(shown(&r, cx), vec![T::StripPan { strip: 1 }]);
        let tall = r.on_doc(cx, |d| d.arrange_lane_height(seq, 31, 0));
        assert_eq!(tall, height as f32);
    }
    // Hidden and that tall makes no sense: nothing changes.
    let bad = json!({ "track": 31, "target": "pan:1", "height": 90, "on": false });
    assert_eq!(
        err(r.run(cx, "ui.automation_lane", bad)).code,
        ErrorCode::InvalidParams
    );
    assert_eq!(shown(&r, cx), vec![T::StripPan { strip: 1 }]);
    ok(r.run(
        cx,
        "ui.automation_lane",
        json!({ "track": 31, "target": "pan:1", "on": false }),
    ));

    // A VCA's fader and the master's have lanes on any track.
    for target in ["vca:7", "fader:0"] {
        let lane = json!({ "track": 31, "target": target });
        ok(r.run(cx, "ui.automation_lane", lane.clone()));
        assert_eq!(shown(&r, cx).len(), 1, "{target}");
        ok(r.run(cx, "ui.automation_lane", lane));
        assert_eq!(shown(&r, cx), vec![], "{target}");
    }

    // Refused, and nothing opens: an unknown track, a target the song does
    // not have, the master's pan (it has none).
    for (track, target) in [
        (99, "fader:1"),
        (31, "fader:9"),
        (31, "vca:9"),
        (31, "pan:0"),
    ] {
        let e = err(r.run(
            cx,
            "ui.automation_lane",
            json!({ "track": track, "target": target }),
        ));
        assert!(
            matches!(e.code, ErrorCode::Unavailable | ErrorCode::InvalidParams),
            "{target}: {e:?}"
        );
        assert_eq!(shown(&r, cx), vec![], "{target}");
    }
    assert!(
        Rig::co_log(&r.f).is_empty(),
        "no request entered: {:?}",
        r.f.calls()
    );

    // The two view switches are reads for Co-Producer (Task 4); the rest
    // of ui.* stays refused.
    ok(r.run(cx, "ui.view_mix", json!({})));
    assert_eq!(
        err(r.run(cx, "ui.toggle_left", json!({}))).code,
        ErrorCode::NotAllowed
    );
}

/// `automation.set_shape` is creative: on Co-Producer's socket it runs only
/// through `co_producer.apply`, as `automation.write` does, and reaches the
/// session's `run_creative` with its arguments; `command.run` is refused
/// before anything is entered. The developer channel runs it too.
#[gpui::test]
fn set_shape_is_applied_like_a_write(cx: &mut TestAppContext) {
    let r = rig(cx);
    let given = json!({
        "seq": 1, "target": "fader:1", "start": 0, "end": 61440, "shape": "ease_in"
    });
    let e = err(r.run(cx, "automation.set_shape", given.clone()));
    assert_eq!(e.code, ErrorCode::NotAllowed);
    assert!(r.f.calls().is_empty());
    let v = ok(r.apply_allowed(
        cx,
        json!([{ "id": "automation.set_shape", "params": given }]),
    ));
    assert_eq!(v["results"], json!(["automation.set_shape: done"]), "{v}");
    let ran = r.f.creatives_run();
    assert_eq!(ran.len(), 1, "{ran:?}");
    assert_eq!(ran[0].0, "automation.set_shape");
    assert!(ran[0].1.iter().any(|a| a.name == "shape"
        && matches!(&a.value, ControlValue::Text { value } if value == "ease_in")));
    // A refusal from the core is the call's line, and no sheet opens.
    r.f.set_co_producer_error(
        "run_creative",
        model("no segment of that target starts in the range"),
    );
    let v = ok(r.apply_allowed(
        cx,
        json!([{ "id": "automation.set_shape", "params": given }]),
    ));
    assert_eq!(
        v["results"],
        json!(["automation.set_shape: no segment of that target starts in the range"])
    );
    assert!(!r.sheet_open(cx, r.doc));
}

/// Insert Tempo Change's `shape` reaches the core through Co-Producer's
/// apply, as one of its arguments.
#[gpui::test]
fn insert_tempo_shape_is_applied(cx: &mut TestAppContext) {
    let r = rig(cx);
    let given = json!({ "seq": 3, "tick": 61440, "bpm": "90", "shape": "s_curve" });
    let v = ok(r.apply_allowed(
        cx,
        json!([{ "id": "transport.insert_tempo", "params": given }]),
    ));
    assert_eq!(v["results"], json!(["transport.insert_tempo: done"]), "{v}");
    let ran = r.f.chores_run();
    assert_eq!(ran.len(), 1, "{ran:?}");
    assert_eq!(ran[0].0, "transport.insert_tempo");
    assert!(ran[0].1.iter().any(|a| a.name == "shape"
        && matches!(&a.value, ControlValue::Text { value } if value == "s_curve")));
}

/// Slot 10 on strip 1 is a looper: Loop 1 has two layers of which one
/// sounds, and plays.
fn put_looper(r: &Rig, cx: &mut TestAppContext) {
    use vizdaw_app::looper::{LoopState, LoopView};
    use vizdaw_ffi::looper::{LooperLoopRow, LooperRow, LooperView};
    let mut strip = strip_row(1, "Guitar", vizdaw_ffi::mixer::StripKindRow::Bus);
    let mut slot = vizdaw_app::testing::slot_row(10, "Looper");
    slot.plugin.format = vizdaw_ffi::snapshot::PluginFormatTag::Builtin;
    slot.plugin.id = "looper".into();
    strip.inserts = vec![slot];
    r.f.edit_mixer(|m| m.strips = vec![strip]);
    let one = LooperLoopRow {
        layers: 2,
        shown: 1,
        beats: Some(8),
        level_db: -3.5,
        ..LooperLoopRow::default()
    };
    let row = LooperRow {
        loops: [one, LooperLoopRow::default()],
        take_turns: true,
        stop_at: Default::default(),
        with_song: true,
        bpm: 120.0,
        sample_rate: 48_000.0,
        input: None,
        not_hearing: false,
        own_strip: false,
        outputs: vec![],
    };
    let still = LoopView {
        state: LoopState::Empty,
        on: false,
        position: 0.0,
        layers: 0,
        shown: 0,
        len_beats: None,
        frames: 0,
        bpm: 120.0,
        offset_beats: 0.0,
    };
    let playing = LoopView {
        state: LoopState::Playing,
        ..still
    };
    let view = LooperView {
        loops: [playing, still],
        loading: [false; 2],
        out_of_tempo: [false; 2],
        meet_beats: None,
    };
    r.f.set_looper(10, row, view.into());
    // The song moved: its mixer is read again.
    r.on_doc(cx, |d| d.undo());
    r.f.clear_calls();
}

/// The command list tells of the front song's loopers, so that Co-Producer
/// can name one.
#[gpui::test]
fn the_pump_tells_of_the_songs_loopers(cx: &mut TestAppContext) {
    let r = rig(cx);
    cx.update(|cx| co_producer::pump(&r.co, cx));
    assert!(r.co.loopers.borrow().is_empty());
    put_looper(&r, cx);
    cx.update(|cx| co_producer::pump(&r.co, cx));
    let told = r.co.loopers.borrow().clone();
    assert_eq!(told.len(), 1);
    let l = &told[0];
    assert_eq!((&l["slot"], &l["strip"]), (&json!(10), &json!("Guitar")));
    assert_eq!(l["take_turns"], json!(true));
    assert_eq!(l["stop_at"], json!("now"));
    let one = &l["loops"][0];
    assert_eq!(
        (&one["loop"], &one["state"]),
        (&json!(1), &json!("playing"))
    );
    assert_eq!(
        (&one["layers"], &one["undone_layers"]),
        (&json!(1), &json!(1))
    );
    assert_eq!(one["level_db"], json!("-3.5"));
    assert_eq!(one["output"], json!({"to": "channel"}));
    assert_eq!(l["loops"][1]["state"], json!("empty"));
    for l in [one, &l["loops"][1]] {
        assert_eq!(l.get("files_missing"), None, "{l}");
        assert_eq!(l.get("file_error"), None, "{l}");
    }
}

/// A loop whose audio is not there, or not yet, is not told as an empty one.
#[gpui::test]
fn the_pump_tells_of_a_loop_that_loads_or_lost_its_files(cx: &mut TestAppContext) {
    use vizdaw_app::DocSession;
    use vizdaw_app::looper::LooperLive;
    use vizdaw_ffi::looper::LooperRow;
    let r = rig(cx);
    put_looper(&r, cx);
    let told = |change: &dyn Fn(&mut LooperRow, &mut LooperLive), cx: &mut TestAppContext| {
        let (mut row, mut live) = r.f.looper(10).expect("a looper");
        row.loops[1] = row.loops[0].clone();
        change(&mut row, &mut live);
        r.f.set_looper(10, row, live);
        cx.update(|cx| co_producer::pump(&r.co, cx));
        r.co.loopers.borrow()[0]["loops"][1].clone()
    };
    let l = told(&|_, live| live.loading[1] = true, cx);
    assert_eq!((&l["state"], &l["layers"]), (&json!("loading"), &json!(1)));
    let l = told(
        &|row, live| {
            live.loading[1] = false;
            row.loops[1].missing = true;
        },
        cx,
    );
    assert_eq!(l["state"], json!("stopped"));
    assert_eq!(l["files_missing"], json!(true));
    let why = "The disk is full.";
    let l = told(&|row, _| row.loops[1].file_error = Some(why.into()), cx);
    assert_eq!(l["file_error"], json!(why));
}

/// A press and a clear are answered with what was asked for; a setting is
/// done at once.
#[gpui::test]
fn a_loopers_answer_says_what_was_asked_for(cx: &mut TestAppContext) {
    let r = rig(cx);
    put_looper(&r, cx);
    let plan = json!([
        { "id": "looper.loop_1", "params": { "slot": 10 } },
        { "id": "looper.clear", "params": { "slot": 10, "loop": 1 } },
        { "id": "looper.clear", "params": { "slot": 10, "loop": 2 } },
        { "id": "looper.reverse", "params": { "slot": 10, "loop": 1 } }
    ]);
    let v = ok(r.apply_allowed(cx, plan));
    assert_eq!(
        v["results"],
        json!([
            "looper.loop_1: pressed; it acts when its beat or its Stop At comes",
            "looper.clear: asked for; it is silent now and leaves the song shortly",
            // Nothing is left of it in the song.
            "looper.clear: done",
            "looper.reverse: done"
        ])
    );
    // Without a yes nothing is pressed.
    r.f.clear_calls();
    let e = err(r.run(cx, "looper.loop_1", json!({ "slot": 10 })));
    assert_eq!(e.code, ErrorCode::NotAllowed);
    assert!(r.f.calls().is_empty(), "{:?}", r.f.calls());
}

/// To Track only adds, so it runs without a yes; the answer comes when the
/// tracks are there, and says what they are. In an applied plan it is said to
/// go on.
#[gpui::test]
fn to_track_answers_when_its_tracks_are_there(cx: &mut TestAppContext) {
    let r = rig(cx);
    put_looper(&r, cx);
    r.f.set_to_track_report(vizdaw_ffi::looper::ToTrackReport {
        loop_: 0,
        tracks: vec![core_model::ids::LaneId(7)],
        split: false,
        copies: 4,
        in_range: true,
        effects_not_copied: true,
        warnings: Vec::new(),
    });
    r.f.script_job(JobScript::done().steps(&[0.5, 0.6, 0.7]));
    let p = json!({ "id": "looper.to_track", "params": { "slot": 10, "loop": 1 } });
    let token = r.send(cx, "command.run", p);
    let sent = "looper.to_track slot=10 loop=1 split=false".to_owned();
    assert!(r.f.calls().contains(&sent), "{:?}", r.f.calls());
    assert!(r.co.reply_to(token).is_none(), "its files are being made");
    let mut told = None;
    for _ in 0..10 {
        r.pump(cx);
        told = told.or_else(|| r.co.reply_to(token));
    }
    let v = ok(told.expect("answered once the job ended"));
    assert_eq!(
        v["status"],
        "Loop 1 is on a new track, 4 copies. Effects after the looper were not copied."
    );
    let plan = json!([{ "id": "looper.to_track", "params": { "slot": 10, "loop": 1 } }]);
    let v = ok(r.apply_allowed(cx, plan));
    let said = "looper.to_track: started; the tracks come when their files are made";
    assert_eq!(v["results"], json!([said]));
}

/// Bounce in Place in an applied plan is said to go on.
#[gpui::test]
fn a_bounce_in_place_goes_on_after_its_plan(cx: &mut TestAppContext) {
    let r = rig(cx);
    r.f.script_job(JobScript::done().steps(&[0.5, 0.6, 0.7]));
    let plan = json!([{ "id": "track.bounce_in_place", "params": { "seq": 3, "lane": 30 } }]);
    let v = ok(r.apply_allowed(cx, plan));
    let said = "track.bounce_in_place: started; the new tracks come when their files are made";
    assert_eq!(v["results"], json!([said]));
}
