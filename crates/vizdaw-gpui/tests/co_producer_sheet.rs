//! VizDAW's approval sheet (slice 10l Task 8; Swift
//! `S/CoProducerApprovalSheet.swift`, README 356-366): "Allow Co-Producer
//! to Change Your Song?" shows on the asking document's window, says who
//! asks, answers only for its own apply, counts an Allow only for a real
//! press, and goes with its ask. The sessions, the client facts, the press
//! and the clock are fakes; the developer channel is off unless a test
//! turns it on.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use core_control::protocol::{RawRequest, RequestId};
use core_control::server::Call;
use core_control::{ControlError, ErrorCode};
use gpui::{Modifiers, TestAppContext, VisualTestContext, WindowHandle};
use serde_json::{Map, Value, json};
use vizdaw_app::co_producer::approval::{ApprovalSheetModel, NOT_ALLOWED, PressFacts, PressKind};
use vizdaw_app::co_producer::metrics::MetricsRecording;
use vizdaw_app::co_producer::{
    CoProducer, CoProducerMetrics, CoProducerSettings, MemoryApprovalStore, StandInFolders,
};
use vizdaw_app::testing::{
    FakeClientFacts, FakeCore, FakeRecorder, FakeSession, FakeSink, demo_fake,
};
use vizdaw_app::{DocId, DocumentStore, Prefs};
use vizdaw_ffi::co_producer::{ChangeItemRow, PreviewRow};
use vizdaw_gpui::co_producer::press::{FakePress, PressSource, set_press_source};
use vizdaw_gpui::control::{self, CallSource, SourceTag, co_producer};
use vizdaw_gpui::sheets::co_producer_approval::{TITLE, set_attention};
use vizdaw_gpui::{AppState, DocumentWindow};

/// 2026-11-16 12:00 UTC.
const NOW_MS: u64 = 1_794_830_400_000;

fn token(c: char) -> String {
    c.to_string().repeat(32)
}

fn rename() -> Value {
    json!([{ "id": "track.rename", "params": { "seq": 3, "lane": 30, "name": "Lead" } }])
}

fn items() -> Vec<ChangeItemRow> {
    vec![ChangeItemRow {
        thing: "Track Audio 1".into(),
        change: "name Audio 1 \u{2192} Kick".into(),
        composers_work: true,
    }]
}

fn needs_yes(f: &FakeSession, c: char) {
    f.set_pending(Ok(PreviewRow {
        token: token(c),
        needs_yes: true,
        always_asks: false,
        items: items(),
    }));
}

/// Calls queued by the test on the Co-Producer channel.
struct FakeCalls {
    queue: RefCell<VecDeque<Call>>,
    replies: RefCell<Vec<(u64, Result<Value, ControlError>)>>,
    next: Cell<u64>,
}

impl FakeCalls {
    fn new() -> Self {
        Self {
            queue: RefCell::default(),
            replies: RefCell::default(),
            next: Cell::new(1000),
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
        self.next.set(self.next.get() + 1);
        let token = self.next.get();
        let mut t8 = [0u32; 8];
        t8.copy_from_slice(&FakeClientFacts::token(FakeClientFacts::CLI_PID));
        self.queue.borrow_mut().push_back(Call {
            token,
            command,
            conn: 1,
            audit_token: Some(t8),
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
        self.reply_to(token).is_none()
    }

    fn extend(&self, _: u64, _: Duration) -> bool {
        true
    }

    fn tag(&self) -> SourceTag {
        SourceTag::CoProducer
    }

    fn epoch(&self) -> u64 {
        1
    }
}

/// A channel with no calls: pumping it turns the developer channel on.
struct NoCalls;

impl CallSource for NoCalls {
    fn next_call(&self) -> Option<Call> {
        None
    }
    fn reply(&self, _: u64, _: Result<Value, ControlError>) -> bool {
        true
    }
}

struct Rig {
    fa: Arc<FakeSession>,
    fb: Arc<FakeSession>,
    a: WindowHandle<DocumentWindow>,
    b: WindowHandle<DocumentWindow>,
    va: VisualTestContext,
    vb: VisualTestContext,
    doc_a: DocId,
    doc_b: DocId,
    co: FakeCalls,
    clock: Arc<AtomicU64>,
    press: Rc<FakePress>,
    attention: Rc<Cell<usize>>,
    sink: FakeSink,
    _dir: tempfile::TempDir,
}

/// Two documents, A then B (B in front), Co-Producer on with a fake
/// clock; `live`: the platform's own press check, else a fake press that
/// answers a real click.
fn rig(cx: &mut TestAppContext, live: bool) -> Rig {
    let fa = Arc::new(demo_fake());
    let fb = Arc::new(demo_fake());
    let core = Arc::new(FakeCore::new());
    core.hand_out("new_demo", fa.clone());
    core.hand_out("new_demo", fb.clone());
    let store = DocumentStore::with_core(core);
    let dir = tempfile::tempdir().unwrap();
    let sink = FakeSink::new();
    let rec = FakeRecorder::new();
    let clock = Arc::new(AtomicU64::new(NOW_MS));
    let press = Rc::new(FakePress::new(FakePress::real()));
    let attention = Rc::new(Cell::new(0));
    let (a, b) = cx.update(|cx| {
        vizdaw_gpui::install(store, cx);
        if !live {
            let p: Rc<dyn PressSource> = press.clone();
            set_press_source(p, cx);
        }
        let counted = attention.clone();
        set_attention(Rc::new(move |_| counted.set(counted.get() + 1)), cx);
        let mut env = HashMap::new();
        env.insert("VIZDAW_TEST_HOOKS".to_owned(), "1".to_owned());
        let support = dir.path().to_path_buf();
        let (sink2, rec2, clock2) = (sink.clone(), rec.clone(), clock.clone());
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
        let a = vizdaw_gpui::new_demo(cx).expect("window A");
        let b = vizdaw_gpui::new_demo(cx).expect("window B");
        (a, b)
    });
    let va = VisualTestContext::from_window(a.into(), cx);
    let vb = VisualTestContext::from_window(b.into(), cx);
    va.run_until_parked();
    vb.run_until_parked();
    let doc_a = a.read_with(&va, |v, _| v.doc()).unwrap();
    let doc_b = b.read_with(&vb, |v, _| v.doc()).unwrap();
    fa.clear_calls();
    fb.clear_calls();
    Rig {
        fa,
        fb,
        a,
        b,
        va,
        vb,
        doc_a,
        doc_b,
        co: FakeCalls::new(),
        clock,
        press,
        attention,
        sink,
        _dir: dir,
    }
}

impl Rig {
    fn number(&self, which: char) -> i64 {
        match which {
            'a' => control::number(self.a),
            _ => control::number(self.b),
        }
    }

    fn pump(&mut self) {
        let co = &self.co;
        self.va.cx.update(|cx| co_producer::pump(co, cx));
        self.va.run_until_parked();
        self.vb.run_until_parked();
    }

    /// An apply of `rename()` by the caller that calls itself "e2e", on
    /// window `which`, pumped once.
    fn apply(&mut self, which: char) -> u64 {
        let n = self.number(which);
        let t = self.co.push(
            "co_producer.apply",
            json!({ "token": token('c'), "commands": rename(), "window": n, "client": "e2e" }),
        );
        self.pump();
        t
    }

    fn reply(&self, t: u64) -> Option<Result<Value, ControlError>> {
        self.co.reply_to(t)
    }

    fn sheet(&mut self, which: char) -> Option<String> {
        match which {
            'a' => self.a.read_with(&self.va, |v, _| v.sheet_label()).unwrap(),
            _ => self.b.read_with(&self.vb, |v, _| v.sheet_label()).unwrap(),
        }
    }

    fn model(&mut self, doc: DocId) -> Option<ApprovalSheetModel> {
        self.va.cx.update(|cx| {
            AppState::global(cx)
                .read(cx)
                .store
                .document(doc)
                .and_then(|d| d.co_producer_approval.clone())
        })
    }

    fn nodes(&mut self, which: char) -> Vec<Value> {
        let tree = match which {
            'a' => self
                .a
                .read_with(&self.va, |v, _| v.registry().borrow().tree())
                .unwrap(),
            _ => self
                .b
                .read_with(&self.vb, |v, _| v.registry().borrow().tree())
                .unwrap(),
        };
        tree["nodes"].as_array().unwrap().clone()
    }

    fn node(&mut self, which: char, role: &str, label: &str) -> Option<Value> {
        self.nodes(which)
            .into_iter()
            .find(|n| n["role"] == role && n["label"] == label)
    }

    fn expect(&mut self, which: char, role: &str, label: &str) -> Value {
        self.node(which, role, label)
            .unwrap_or_else(|| panic!("no {role} {label:?} in {:?}", self.nodes(which)))
    }

    fn texts(&mut self, which: char) -> Vec<String> {
        self.nodes(which)
            .into_iter()
            .filter(|n| n["role"] == "text")
            .map(|n| n["label"].as_str().unwrap().to_owned())
            .collect()
    }

    fn click(&mut self, which: char, role: &str, label: &str) {
        let n = self.expect(which, role, label);
        let f = &n["frame"];
        let at = gpui::point(
            gpui::px((f["x"].as_f64().unwrap() + f["width"].as_f64().unwrap() / 2.) as f32),
            gpui::px((f["y"].as_f64().unwrap() + f["height"].as_f64().unwrap() / 2.) as f32),
        );
        let v = if which == 'a' {
            &mut self.va
        } else {
            &mut self.vb
        };
        v.simulate_click(at, Modifiers::none());
        v.run_until_parked();
    }

    fn keys(&mut self, which: char, keys: &str) {
        let v = if which == 'a' {
            &mut self.va
        } else {
            &mut self.vb
        };
        v.simulate_keystrokes(keys);
        v.run_until_parked();
    }

    fn with_co<R>(&mut self, f: impl FnOnce(&mut CoProducer) -> R) -> R {
        self.va
            .cx
            .update(|cx| AppState::global(cx).update(cx, |s, _| f(s.co_producer.as_mut().unwrap())))
    }
}

fn co_log(f: &FakeSession) -> Vec<String> {
    f.calls()
        .into_iter()
        .filter(|c| c.starts_with("co_producer_") && !c.starts_with("co_producer_idle"))
        .collect()
}

fn forget() -> String {
    format!("co_producer_forget({})", token('c'))
}

fn selected(n: &Value) -> bool {
    n["selected"] == true
}

fn not_allowed(r: Option<Result<Value, ControlError>>) -> bool {
    matches!(r, Some(Err(e)) if e.code == ErrorCode::Failed && e.message == NOT_ALLOWED)
}

fn facts(kind: Option<PressKind>) -> PressFacts {
    PressFacts {
        kind,
        ..FakePress::real()
    }
}

// ---------------------------------------------------------------------

/// README 356: an unverified caller's apply shows the sheet with who asks.
#[gpui::test]
fn the_sheet_says_who_asks_on_screen(cx: &mut TestAppContext) {
    let mut r = rig(cx, false);
    needs_yes(&r.fa, 'c');
    let t = r.apply('a');
    assert!(r.reply(t).is_none(), "the call waits for the sheet");
    assert_eq!(r.sheet('a').as_deref(), Some(TITLE));
    assert_eq!(TITLE, "Allow Co-Producer to Change Your Song?");
    assert_eq!(r.sheet('b'), None, "only the asking document's window");
    r.expect('a', "text", TITLE);
    let song = r.model(r.doc_a).unwrap().song;
    r.expect(
        'a',
        "text",
        &format!(
            "An app VizDAW cannot identify (it calls itself \"e2e\") asks to make these changes to \"{song}\":"
        ),
    );
    r.expect('a', "text", "Track Audio 1: name Audio 1 \u{2192} Kick");
    r.expect(
        'a',
        "list",
        "The changes: Track Audio 1: name Audio 1 \u{2192} Kick",
    );
    let always = r.expect('a', "checkbox", "Always allow e2e");
    assert!(!selected(&always));
    assert!(
        r.texts('a')
            .iter()
            .any(|t| t.starts_with("Anything e2e runs"))
    );
    r.expect('a', "button", "Don't Allow");
    r.expect('a', "button", "Allow");
    // Asked for attention once, never twice.
    assert_eq!(r.attention.get(), 1);
}

/// README 361: Return and Esc are Don't Allow, never Allow.
#[gpui::test]
fn return_and_esc_never_allow(cx: &mut TestAppContext) {
    let mut r = rig(cx, false);
    for key in ["enter", "escape"] {
        needs_yes(&r.fa, 'c');
        r.fa.clear_calls();
        let t = r.apply('a');
        assert_eq!(r.sheet('a').as_deref(), Some(TITLE), "{key}");
        r.keys('a', key);
        assert_eq!(r.sheet('a'), None, "{key}: the sheet went");
        r.pump();
        assert!(not_allowed(r.reply(t)), "{key}: {:?}", r.reply(t));
        assert_eq!(co_log(&r.fa), [forget()], "{key}");
        assert_eq!(r.press.reads(), 0, "{key}: no press was read");
    }
}

/// README 356: a real click on Allow runs the stretch with the sheet's
/// approval, and the sheet goes.
#[gpui::test]
fn allow_with_a_real_press_applies(cx: &mut TestAppContext) {
    let mut r = rig(cx, false);
    needs_yes(&r.fa, 'c');
    let t = r.apply('a');
    r.click('a', "button", "Allow");
    r.pump();
    let v = r.reply(t).expect("answered").expect("applied");
    assert_eq!(v["results"], json!(["track.rename: done"]));
    let log = co_log(&r.fa);
    assert!(
        log.contains(&format!(
            "co_producer_take({},1 commands,Sheet)",
            token('c')
        )),
        "{log:?}"
    );
    assert_eq!(r.sheet('a'), None);
    assert!(r.model(r.doc_a).is_none());
}

/// README 362: a press the check refuses shows its line and applies
/// nothing; the sheet stays for the composer's own click.
#[gpui::test]
fn a_refused_press_keeps_the_sheet(cx: &mut TestAppContext) {
    let mut r = rig(cx, false);
    needs_yes(&r.fa, 'c');
    let t = r.apply('a');
    r.press.set(facts(None));
    r.click('a', "button", "Allow");
    r.pump();
    assert_eq!(r.sheet('a').as_deref(), Some(TITLE));
    r.expect('a', "text", ApprovalSheetModel::REFUSED_LINE);
    assert!(r.reply(t).is_none());
    assert!(co_log(&r.fa).is_empty(), "{:?}", co_log(&r.fa));
    // Another process's click, another window's, a stale one: all refused.
    for bad in [
        PressFacts {
            source_pid: 4242,
            ..FakePress::real()
        },
        PressFacts {
            in_sheet_window: false,
            ..FakePress::real()
        },
        PressFacts {
            age: 10.0,
            ..FakePress::real()
        },
        facts(Some(PressKind::Other)),
    ] {
        r.press.set(bad);
        r.click('a', "button", "Allow");
        assert_eq!(r.sheet('a').as_deref(), Some(TITLE));
        assert!(co_log(&r.fa).is_empty());
    }
    // The composer's own click then allows.
    r.press.set(FakePress::real());
    r.click('a', "button", "Allow");
    r.pump();
    assert!(r.reply(t).expect("answered").is_ok());
    assert_eq!(r.sheet('a'), None);
}

/// Review Focus 1: with the developer channel on first, no sheet shows, so
/// there is nothing for it to click.
#[gpui::test]
fn the_channel_hides_the_sheet(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    r.va.cx.update(|cx| control::pump(&NoCalls, cx));
    needs_yes(&r.fa, 'c');
    let t = r.apply('a');
    assert!(r.reply(t).is_none());
    assert_eq!(r.sheet('a'), None, "the channel hides it");
    assert!(r.node('a', "button", "Allow").is_none());
    assert!(r.model(r.doc_a).is_some(), "the wait still asks");
    assert_eq!(r.attention.get(), 0, "and nothing asks for attention");
}

/// Review Focus 1: with the channel off, a click the channel delivers is no
/// press (the platform's own check, no fake).
#[gpui::test]
fn a_channel_click_never_allows(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    needs_yes(&r.fa, 'c');
    let t = r.apply('a');
    assert_eq!(r.sheet('a').as_deref(), Some(TITLE));
    let id = r.expect('a', "button", "Allow")["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let click = core_control::validate(&RawRequest {
        id: RequestId::Num(1),
        cmd: "ui.click".into(),
        params: match json!({ "element": id, "window": r.number('a') }) {
            Value::Object(m) => m,
            _ => unreachable!(),
        },
    })
    .unwrap();
    let handled = r.va.cx.update(|cx| control::handle(&click, cx));
    assert!(
        matches!(handled, control::Handled::Reply(Ok(_))),
        "{handled:?}"
    );
    r.va.run_until_parked();
    r.pump();
    assert_eq!(r.sheet('a').as_deref(), Some(TITLE), "still asking");
    r.expect('a', "text", ApprovalSheetModel::REFUSED_LINE);
    assert!(r.reply(t).is_none());
    assert!(co_log(&r.fa).is_empty(), "{:?}", co_log(&r.fa));
}

/// 10q Review Focus 3: nor is a drag it delivers, pressed and released on
/// Allow.
#[gpui::test]
fn a_channel_drag_never_allows(cx: &mut TestAppContext) {
    let mut r = rig(cx, true);
    needs_yes(&r.fa, 'c');
    let t = r.apply('a');
    assert_eq!(r.sheet('a').as_deref(), Some(TITLE));
    let id = r.expect('a', "button", "Allow")["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let drag = core_control::validate(&RawRequest {
        id: RequestId::Num(1),
        cmd: "ui.drag".into(),
        params: match json!({ "from": id, "to": id, "window": r.number('a') }) {
            Value::Object(m) => m,
            _ => unreachable!(),
        },
    })
    .unwrap();
    let handled = r.va.cx.update(|cx| control::handle(&drag, cx));
    assert!(
        matches!(handled, control::Handled::Reply(Ok(_))),
        "{handled:?}"
    );
    r.va.run_until_parked();
    r.pump();
    assert_eq!(r.sheet('a').as_deref(), Some(TITLE), "still asking");
    r.expect('a', "text", ApprovalSheetModel::REFUSED_LINE);
    assert!(r.reply(t).is_none());
    assert!(co_log(&r.fa).is_empty(), "{:?}", co_log(&r.fa));
}

/// README 358: Always allow for a caller VizDAW cannot verify warns first.
#[gpui::test]
fn always_allow_for_an_unverified_caller_warns_first(cx: &mut TestAppContext) {
    let mut r = rig(cx, false);
    needs_yes(&r.fa, 'c');
    let t = r.apply('a');
    r.click('a', "checkbox", "Always allow e2e");
    assert!(selected(&r.expect('a', "checkbox", "Always allow e2e")));
    r.click('a', "button", "Allow");
    let warning = r.model(r.doc_a).unwrap().warning();
    r.expect('a', "text", warning);
    r.expect('a', "button", "Cancel");
    r.expect('a', "button", "Always Allow Anyway");
    assert!(r.node('a', "button", "Allow").is_none());
    assert!(r.reply(t).is_none());

    // Cancel (Return and Esc): back to the question, the box unticked,
    // nothing saved.
    r.click('a', "button", "Cancel");
    assert!(!selected(&r.expect('a', "checkbox", "Always allow e2e")));
    r.expect('a', "button", "Allow");
    assert!(r.with_co(|co| co.settings.approvals.load().is_empty()));

    // Esc is Cancel too.
    r.click('a', "checkbox", "Always allow e2e");
    r.click('a', "button", "Allow");
    r.keys('a', "escape");
    r.expect('a', "button", "Allow");
    assert!(r.with_co(|co| co.settings.approvals.load().is_empty()));

    // Always Allow Anyway saves an unverified approval and applies.
    r.click('a', "checkbox", "Always allow e2e");
    r.click('a', "button", "Allow");
    r.click('a', "button", "Always Allow Anyway");
    r.pump();
    assert!(r.reply(t).expect("answered").is_ok());
    let saved = r.with_co(|co| co.settings.approvals.load());
    assert_eq!(saved.len(), 1, "{saved:?}");
    assert!(
        saved[0].key.starts_with("unverified:"),
        "{:?}",
        saved[0].key
    );
    assert!(!saved[0].verified);
    assert_eq!(r.sheet('a'), None);
    assert!(
        co_log(&r.fa)
            .iter()
            .any(|l| l == &format!("co_producer_take({},1 commands,Sheet)", token('c')))
    );
}

/// The warning's Always Allow Anyway counts only for a real press, too.
#[gpui::test]
fn always_allow_anyway_needs_a_real_press(cx: &mut TestAppContext) {
    let mut r = rig(cx, false);
    needs_yes(&r.fa, 'c');
    let t = r.apply('a');
    r.click('a', "checkbox", "Always allow e2e");
    r.click('a', "button", "Allow");
    r.press.set(facts(None));
    r.click('a', "button", "Always Allow Anyway");
    r.expect('a', "text", ApprovalSheetModel::REFUSED_LINE);
    r.expect('a', "button", "Always Allow Anyway");
    assert!(r.reply(t).is_none());
    assert!(r.with_co(|co| co.settings.approvals.load().is_empty()));
}

/// README 366: an ask that ends without the composer closes its sheet; its
/// caller hears no.
#[gpui::test]
fn a_stale_sheet_is_a_no(cx: &mut TestAppContext) {
    // A hand edit: the song's version moves.
    let mut r = rig(cx, false);
    needs_yes(&r.fa, 'c');
    let t = r.apply('a');
    assert_eq!(r.sheet('a').as_deref(), Some(TITLE));
    let doc = r.doc_a;
    r.va.cx.update(|cx| {
        AppState::global(cx).update(cx, |s, cx| {
            let d = s.store.document_mut(doc).unwrap();
            let mut snap = d.snapshot().clone();
            snap.version += 1;
            d.apply(snap);
            cx.notify();
        })
    });
    r.pump();
    assert!(not_allowed(r.reply(t)), "{:?}", r.reply(t));
    assert_eq!(r.sheet('a'), None);
    assert_eq!(co_log(&r.fa), [forget()]);

    // Ten minutes pass.
    let mut r = rig(cx, false);
    needs_yes(&r.fa, 'c');
    let t = r.apply('a');
    let wait = r.with_co(|co| co.settings.approval_wait());
    r.clock
        .fetch_add(wait.as_millis() as u64 - 1, Ordering::SeqCst);
    r.pump();
    assert!(r.reply(t).is_none());
    assert_eq!(r.sheet('a').as_deref(), Some(TITLE));
    r.clock.fetch_add(1, Ordering::SeqCst);
    r.pump();
    assert!(not_allowed(r.reply(t)));
    assert_eq!(r.sheet('a'), None);
    assert_eq!(co_log(&r.fa), [forget()]);

    // The document closes.
    let mut r = rig(cx, false);
    needs_yes(&r.fa, 'c');
    let t = r.apply('a');
    let doc = r.doc_a;
    r.va.cx.update(|cx| {
        AppState::global(cx).update(cx, |s, cx| {
            s.close_document(doc);
            cx.notify();
        })
    });
    r.pump();
    assert!(not_allowed(r.reply(t)), "{:?}", r.reply(t));
    assert!(r.model(doc).is_none());

    // The switch goes off.
    let mut r = rig(cx, false);
    needs_yes(&r.fa, 'c');
    let t = r.apply('a');
    r.va.cx.update(|cx| {
        AppState::global(cx).update(cx, |s, cx| {
            let s = &mut *s;
            s.co_producer
                .as_mut()
                .unwrap()
                .settings
                .set_on(false, &mut s.prefs);
            cx.notify();
        })
    });
    r.pump();
    assert!(not_allowed(r.reply(t)), "{:?}", r.reply(t));
    assert_eq!(r.sheet('a'), None);
    assert_eq!(co_log(&r.fa), [forget()]);
}

/// A sheet whose wait was refused and replaced answers nothing: a press
/// on it never answers the new wait (the sheet's own token).
#[gpui::test]
fn a_replaced_sheet_never_answers_the_new_wait(cx: &mut TestAppContext) {
    let mut r = rig(cx, false);
    needs_yes(&r.fa, 'c');
    let first = r.apply('a');
    let doc = r.doc_a;
    // Refused with its sheet still up (the presenter has not run), then a
    // new apply on the same document with its own preview token.
    r.va.cx.update(|cx| {
        AppState::global(cx).update(cx, |s, _| {
            let co = s.co_producer.as_mut().unwrap();
            vizdaw_app::co_producer::approval::refuse(co, doc, s.store.document_mut(doc));
        })
    });
    needs_yes(&r.fa, 'e');
    let n = r.number('a');
    let second = r.co.push(
        "co_producer.apply",
        json!({ "token": token('e'), "commands": rename(), "window": n, "client": "e2e" }),
    );
    r.pump();
    assert!(not_allowed(r.reply(first)));
    assert!(r.reply(second).is_none(), "the second waits");
    assert_eq!(r.sheet('a').as_deref(), Some(TITLE));
    // The sheet now up is the second's: Allow answers the second.
    r.click('a', "button", "Allow");
    r.pump();
    assert!(r.reply(second).expect("answered").is_ok());
    assert_eq!(r.reply(first).map(|x| x.is_err()), Some(true));
}

/// Review Focus 2: the sheet shows on its own document's window, whichever
/// is in front, and Allow applies on that document only.
#[gpui::test]
fn the_sheet_shows_on_its_own_document(cx: &mut TestAppContext) {
    let mut r = rig(cx, false);
    // B has the keyboard (opened last); the apply is for A.
    needs_yes(&r.fa, 'c');
    needs_yes(&r.fb, 'c');
    r.fb.clear_calls();
    let t = r.apply('a');
    assert_eq!(r.sheet('a').as_deref(), Some(TITLE));
    assert_eq!(r.sheet('b'), None);
    r.click('a', "button", "Allow");
    r.pump();
    assert!(r.reply(t).expect("answered").is_ok());
    assert!(
        co_log(&r.fa)
            .iter()
            .any(|l| l.starts_with("co_producer_take"))
    );
    assert!(
        co_log(&r.fb)
            .iter()
            .all(|l| !l.starts_with("co_producer_take")),
        "{:?}",
        co_log(&r.fb)
    );
    assert_eq!(r.doc_b, r.doc_b);
}

/// Quit (the plan's Review Focus 5; Swift `applicationWillTerminate`):
/// every waiting request ends and every open sheet is refused before the
/// app exits; nothing is applied.
#[gpui::test]
fn quit_refuses_every_open_sheet(cx: &mut TestAppContext) {
    let mut r = rig(cx, false);
    needs_yes(&r.fa, 'c');
    needs_yes(&r.fb, 'c');
    let wait = r.co.push(
        "wait",
        json!({ "condition": "documents_at_least", "count": 9, "timeout_ms": 60000 }),
    );
    let on_a = r.apply('a');
    let on_b = r.apply('b');
    assert_eq!(r.sheet('a').as_deref(), Some(TITLE));
    assert_eq!(r.sheet('b').as_deref(), Some(TITLE));
    assert!(r.reply(wait).is_none() && r.reply(on_a).is_none() && r.reply(on_b).is_none());
    r.sink.calls();

    // The app quits: before any document closes, the sheets are refused.
    r.va.cx.update(co_producer::quit);
    r.va.run_until_parked();
    r.vb.run_until_parked();
    assert!(
        r.sink.calls().contains(&"stop".to_owned()),
        "the server stopped, so its waiting calls hear shutting_down"
    );
    assert!(r.model(r.doc_a).is_none() && r.model(r.doc_b).is_none());
    assert_eq!(r.sheet('a'), None);
    assert_eq!(r.sheet('b'), None);
    for f in [&r.fa, &r.fb] {
        assert_eq!(co_log(f), [forget()]);
    }
    let refused = r.with_co(|co| {
        co.waiting
            .values()
            .all(|w| matches!(&w.outcome, Some(Err(e)) if e.message == NOT_ALLOWED))
            && co.waiting.len() == 2
    });
    assert!(refused, "both waits are the composer's no");
    assert!(!r.with_co(|co| co.settings.on()));
}

/// The whole quit refuses before it closes any document: the sheets' waits
/// are answered with the composer's no while their documents still exist
/// (the core forgets the previews), and nothing is applied.
#[gpui::test]
fn quit_now_refuses_before_closing_documents(cx: &mut TestAppContext) {
    let mut r = rig(cx, false);
    needs_yes(&r.fa, 'c');
    let t = r.apply('a');
    assert_eq!(r.sheet('a').as_deref(), Some(TITLE));
    assert!(r.reply(t).is_none());
    r.sink.calls();
    r.va.cx.update(vizdaw_gpui::quit_now);
    assert!(r.sink.calls().contains(&"stop".to_owned()));
    assert_eq!(
        co_log(&r.fa),
        [forget()],
        "refused while the document lived"
    );
    assert!(r.model(r.doc_a).is_none());
    assert!(!r.with_co(|co| co.settings.on()));
}

/// Over a real socket: the caller whose apply waits on the sheet is
/// answered `shutting_down` when the app quits, and the sheet is refused
/// before the documents close.
#[cfg(unix)]
#[gpui::test]
fn quit_answers_a_waiting_caller_over_a_real_socket(cx: &mut TestAppContext) {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;
    let mut r = rig(cx, false);
    needs_yes(&r.fa, 'c');
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("co").join("co-producer.sock");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    #[cfg(unix)]
    std::fs::set_permissions(
        path.parent().unwrap(),
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )
    .unwrap();
    assert_eq!(r.va.cx.update(|cx| co_producer::start(&path, cx)), None);
    let mut client = UnixStream::connect(&path).unwrap();
    let line = json!({
        "id": 1,
        "cmd": "co_producer.apply",
        "params": {
            "token": token('c'), "commands": rename(),
            "window": r.number('a'), "client": "e2e",
        },
    });
    client.write_all(format!("{line}\n").as_bytes()).unwrap();
    // The pump takes the call and the sheet opens.
    let mut opened = false;
    for _ in 0..500 {
        r.va.cx
            .executor()
            .advance_clock(vizdaw_gpui::control::PUMP_INTERVAL);
        r.va.run_until_parked();
        if r.model(r.doc_a).is_some() {
            opened = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(opened, "the apply never reached the sheet");
    assert_eq!(r.sheet('a').as_deref(), Some(TITLE));

    r.va.cx.update(vizdaw_gpui::quit_now);
    // The server's stop wrote its last replies before it returned and
    // closed the connection, so this read ends.
    let mut heard = String::new();
    client.read_to_string(&mut heard).unwrap();
    assert!(heard.contains("shutting_down"), "{heard}");
    assert_eq!(co_log(&r.fa), [forget()], "refused, never taken");
}
