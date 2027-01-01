//! Preview equals apply (gap slice spec §10, §12 C2): for every command
//! of the translator table, from the fixture song
//! (`vizdaw_ffi::co_producer_fixture`), the document Co-Producer's
//! preview builds on its clone is the document the real apply leaves,
//! through the app's own handlers on the Co-Producer socket. The session
//! is the real core's, offline; the client facts, the approval store, the
//! sink and the recorder are fakes. Every case lives in
//! `co_producer_fixture::cases`; no plan is written here.
//!
//! Each test starts with one warm-up request before any preview:
//! `app.new_demo` on the developer socket opens the fixture's session as
//! the app's document, then `co_producer.begin` on the Co-Producer socket
//! starts the working session. Without them there is no document for the
//! socket's preview and apply to act on.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use core_control::ControlError;
use core_control::protocol::{RawRequest, RequestId};
use core_control::registry::{self, NULL_TEXT, ParamKind};
use core_control::server::Call;
use gpui::TestAppContext;
use serde_json::{Map, Value, json};
use vizdaw_app::co_producer::metrics::MetricsRecording;
use vizdaw_app::co_producer::{
    CoProducer, CoProducerMetrics, CoProducerSettings, MemoryApprovalStore, StandInFolders,
};
use vizdaw_app::testing::{FakeClientFacts, FakeRecorder, FakeSession, FakeSink};
use vizdaw_app::{DocId, DocSession, DocumentStore, Prefs};
use vizdaw_ffi::co_producer::PlannedRow;
use vizdaw_ffi::co_producer_fixture::{self, Fixture};
use vizdaw_ffi::control::ControlValue;
use vizdaw_ffi::edit::LaneRef;
use vizdaw_ffi::events::{EventKindRow, FadeShapeRow};
use vizdaw_ffi::selection::SelectionRow;
use vizdaw_gpui::AppState;
use vizdaw_gpui::control::{self, CallSource, SourceTag, co_producer};

/// 2026-11-16 12:00 UTC.
const NOW_MS: u64 = 1_794_830_400_000;

/// Calls queued by the test, from one channel; replies kept in order
/// (as `co_producer_channel.rs` has it).
struct FakeCalls {
    tag: SourceTag,
    queue: RefCell<VecDeque<Call>>,
    replies: RefCell<Vec<(u64, Result<Value, ControlError>)>>,
    next: RefCell<u64>,
    /// Whether the pump told that the song has a pattern.
    has_pattern: std::cell::Cell<bool>,
}

impl FakeCalls {
    fn new(tag: SourceTag, first: u64) -> Self {
        Self {
            tag,
            queue: RefCell::default(),
            replies: RefCell::default(),
            next: RefCell::new(first),
            has_pattern: Default::default(),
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
            audit_token: None,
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

    fn extend(&self, _token: u64, _by: Duration) -> bool {
        true
    }

    fn tag(&self) -> SourceTag {
        self.tag
    }

    fn epoch(&self) -> u64 {
        1
    }

    fn set_has_pattern(&self, has: bool) {
        self.has_pattern.set(has);
    }
}

/// The app on the fixture song, Co-Producer on and a request begun.
struct Parity {
    session: Arc<vizdaw_ffi::Session>,
    fx: Fixture,
    co: FakeCalls,
    dev: FakeCalls,
    doc: DocId,
    _dir: tempfile::TempDir,
}

/// Offline, with the test plug-ins in the catalog, so the fixture's
/// inserts run.
fn offline() {
    // No test sees or writes the user's own support folder.
    static SUPPORT: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    SUPPORT.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        vizdaw_ffi::recovery::set_support_dir(dir.path().to_string_lossy().into_owned()).unwrap();
        dir
    });
    vizdaw_ffi::host::force_offline();
    // A new MIDI destination may play the fake synth's port
    // (`destination.add_midi`).
    vizdaw_ffi::host::set_fake_synth(Some(0.0));
    vizdaw_ffi::host::set_offline_rate(48_000.0);
    vizdaw_ffi::catalog::add_test_bundle(&test_plugins::bundle()).unwrap();
}

fn parity(cx: &mut TestAppContext) -> Parity {
    offline();
    let (session, fx) = co_producer_fixture::build().expect("the fixture song");
    let shared: Arc<dyn DocSession> = session.clone();
    let store = DocumentStore::new(
        Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
        Box::new(move || Ok(shared.clone())),
        Box::new(|_| Ok(Arc::new(FakeSession::new(vec![])))),
    );
    let dir = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        vizdaw_gpui::install(store, cx);
        let mut env = HashMap::new();
        env.insert("VIZDAW_TEST_HOOKS".to_owned(), "1".to_owned());
        let support = dir.path().to_path_buf();
        let rec = FakeRecorder::new();
        AppState::global(cx).update(cx, |s, _| {
            let mut prefs = Prefs::in_memory();
            let settings = CoProducerSettings::new(
                &mut prefs,
                support.clone(),
                Box::new(FakeSink::new()),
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
                    let r: Arc<dyn MetricsRecording> = Arc::new(rec.clone());
                    Ok(r)
                }),
            );
            let stand_ins = StandInFolders::new(support.clone(), Box::new(|| Ok(vec![])));
            let mut co = CoProducer::new(settings, metrics, stand_ins, Box::new(move || NOW_MS));
            co.settings.set_on(true, &mut s.prefs);
            s.co_producer = Some(co);
        });
    });
    let mut p = Parity {
        session,
        fx,
        co: FakeCalls::new(SourceTag::CoProducer, 1000),
        dev: FakeCalls::new(SourceTag::Developer, 0),
        doc: DocId(0),
        _dir: dir,
    };
    let v = ok(p.dev_call(cx, "app.new_demo", json!({})));
    p.doc = DocId(v["doc"].as_str().unwrap().parse().unwrap());
    ok(p.call(cx, "co_producer.begin", json!({ "name": "parity" })));
    p
}

fn ok(r: Result<Value, ControlError>) -> Value {
    r.unwrap_or_else(|e| panic!("call failed: {e:?}"))
}

impl Parity {
    fn dev_call(
        &self,
        cx: &mut TestAppContext,
        cmd: &str,
        p: Value,
    ) -> Result<Value, ControlError> {
        let token = self.dev.push(cmd, p);
        cx.update(|cx| control::pump(&self.dev, cx));
        cx.run_until_parked();
        if self.dev.reply_to(token).is_none() {
            // A command with files is answered by a later pump.
            cx.update(|cx| control::pump(&self.dev, cx));
            cx.run_until_parked();
        }
        self.dev.reply_to(token).expect("the call was answered")
    }

    fn send(&self, cx: &mut TestAppContext, cmd: &str, p: Value) -> u64 {
        let token = self.co.push(cmd, p);
        cx.update(|cx| co_producer::pump(&self.co, cx));
        cx.run_until_parked();
        token
    }

    fn call(&self, cx: &mut TestAppContext, cmd: &str, p: Value) -> Result<Value, ControlError> {
        let token = self.send(cx, cmd, p);
        self.co.reply_to(token).expect("the call was answered")
    }

    fn sheet_open(&self, cx: &mut TestAppContext) -> bool {
        cx.update(|cx| {
            AppState::global(cx)
                .read(cx)
                .store
                .document(self.doc)
                .is_some_and(|d| d.co_producer_approval.is_some())
        })
    }

    /// Previews `plan` on the socket, then applies it, allowing the sheet
    /// when it opens: the apply's answer.
    fn preview_and_apply(&self, cx: &mut TestAppContext, id: &str, plan: &Value) -> Value {
        let preview = self
            .call(cx, "co_producer.preview", json!({ "commands": plan }))
            .unwrap_or_else(|e| panic!("{id}: the preview failed: {e:?}"));
        let token = preview["token"].as_str().expect("a token").to_owned();
        let t = self.send(
            cx,
            "co_producer.apply",
            json!({ "token": token, "commands": plan }),
        );
        if self.co.reply_to(t).is_none() && self.sheet_open(cx) {
            ok(self.dev_call(
                cx,
                "command.run",
                json!({ "id": "settings.co_producer_answer", "params": { "allow": true } }),
            ));
            cx.update(|cx| co_producer::pump(&self.co, cx));
            cx.run_until_parked();
        }
        let applied = self
            .co
            .reply_to(t)
            .unwrap_or_else(|| panic!("{id}: the apply was not answered"))
            .unwrap_or_else(|e| panic!("{id}: the apply failed: {e:?}"));
        let results = applied["results"].as_array().expect("results");
        assert!(
            results
                .iter()
                .all(|r| r.as_str().is_some_and(|r| r.ends_with(": done")
                    || r.contains(": done. ")
                    || r.contains(": pressed; "))),
            "{id}: {applied}"
        );
        applied
    }
}

/// `row`'s arguments as the socket's JSON plan: the registry's null text
/// for a parameter that takes null is `null`.
fn json_of(row: &PlannedRow) -> Value {
    let spec = registry::find(&row.id);
    let params: Map<String, Value> = row
        .args
        .iter()
        .map(|a| {
            let nullable = spec.is_some_and(|s| {
                s.params
                    .iter()
                    .any(|p| p.name == a.name && matches!(p.kind, ParamKind::IntOrNull { .. }))
            });
            let v = match &a.value {
                ControlValue::Text { value } if nullable && value == NULL_TEXT => Value::Null,
                ControlValue::Text { value } => json!(value),
                ControlValue::Flag { value } => json!(value),
                ControlValue::Int { value } => json!(value),
            };
            (a.name.clone(), v)
        })
        .collect();
    json!({ "id": row.id, "params": params })
}

/// Every case of `co_producer_fixture::cases`, as the preview's JSON plan.
fn cases(fx: &Fixture) -> Vec<(&'static str, Value)> {
    co_producer_fixture::cases(fx)
        .into_iter()
        .map(|(id, plan)| (id, Value::Array(plan.iter().map(json_of).collect())))
        .collect()
}

/// The JSON plan back as the core's rows.
fn rows_of(plan: &Value) -> Vec<PlannedRow> {
    plan.as_array()
        .expect("a plan")
        .iter()
        .map(|c| PlannedRow {
            id: c["id"].as_str().unwrap().to_owned(),
            args: c["params"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(name, v)| vizdaw_ffi::control::ControlArg {
                    name: name.clone(),
                    value: match v {
                        Value::Null => ControlValue::Text {
                            value: NULL_TEXT.into(),
                        },
                        Value::Bool(b) => ControlValue::Flag { value: *b },
                        Value::Number(n) => ControlValue::Int {
                            value: n.as_i64().unwrap(),
                        },
                        other => ControlValue::Text {
                            value: other.as_str().unwrap().to_owned(),
                        },
                    },
                })
                .collect(),
        })
        .collect()
}

/// Case `id`: the preview's document of `plan`, then the preview and the
/// apply on the Co-Producer socket; the song is then the preview's.
fn same(cx: &mut TestAppContext, p: &Parity, id: &str, plan: Value) {
    let before = p.session.debug_document_json();
    let previewed = p
        .session
        .debug_preview_document_json(rows_of(&plan))
        .unwrap_or_else(|e| panic!("{id}: the preview failed: {e:?}"));
    assert_ne!(previewed, before, "{id}: the case changes nothing");
    p.preview_and_apply(cx, id, &plan);
    let applied = p.session.debug_document_json();
    if applied != previewed {
        let (a, b): (Value, Value) = (
            serde_json::from_str(&previewed).unwrap(),
            serde_json::from_str(&applied).unwrap(),
        );
        panic!(
            "{id}: the apply left another song than the preview\n{}",
            first_difference(&a, &b, "")
        );
    }
}

/// Where `a` and `b` first differ, for a failure message.
fn first_difference(a: &Value, b: &Value, at: &str) -> String {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for k in x.keys().chain(y.keys()) {
                let (u, v) = (
                    x.get(k).unwrap_or(&Value::Null),
                    y.get(k).unwrap_or(&Value::Null),
                );
                if u != v {
                    return first_difference(u, v, &format!("{at}.{k}"));
                }
            }
            String::new()
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            for (i, (u, v)) in x.iter().zip(y).enumerate() {
                if u != v {
                    return first_difference(u, v, &format!("{at}[{i}]"));
                }
            }
            String::new()
        }
        _ => format!("{at}: preview {a} / apply {b}"),
    }
}

#[gpui::test]
fn the_parity_cases_cover_the_table(cx: &mut TestAppContext) {
    let p = parity(cx);
    let ids: std::collections::BTreeSet<&str> = cases(&p.fx).iter().map(|(id, _)| *id).collect();
    let want: std::collections::BTreeSet<&str> = core_control::co_producer::TRANSLATED
        .iter()
        .copied()
        .collect();
    assert_eq!(ids, want);
    assert_eq!(cases(&p.fx).len(), want.len(), "one case per id");
    // Gap slice Task 17: the parity run skips exactly the own branches,
    // which describe their outcome without running it (spec §12 C1).
    let previewable: std::collections::BTreeSet<&str> = core_control::co_producer::PREVIEWABLE
        .iter()
        .copied()
        .collect();
    let skipped: std::collections::BTreeSet<&str> = previewable.difference(&ids).copied().collect();
    let branches: std::collections::BTreeSet<&str> = core_control::co_producer::OWN_BRANCHES
        .iter()
        .copied()
        .collect();
    assert_eq!(skipped, branches);
}

#[gpui::test]
fn every_table_entry_previews_what_it_applies(cx: &mut TestAppContext) {
    for (id, plan) in cases(&parity(cx).fx) {
        let p = parity(cx); // a fresh song per case; fixture ids are the same each time
        same(cx, &p, id, plan);
    }
}

/// MIDI regions Task 17: the region edits on a MIDI region (move, trim,
/// split, mute and create; Task 18 adds loop) preview what they apply too,
/// beside the table's one case per id.
#[gpui::test]
fn midi_region_edits_preview_what_they_apply(cx: &mut TestAppContext) {
    let fx = parity(cx).fx;
    let cases: Vec<(&'static str, Value)> = co_producer_fixture::midi_region_cases(&fx)
        .into_iter()
        .map(|(id, plan)| (id, Value::Array(plan.iter().map(json_of).collect())))
        .collect();
    let ids: std::collections::BTreeSet<&str> = cases.iter().map(|(id, _)| *id).collect();
    assert_eq!(
        ids,
        [
            "region.move",
            "region.copy",
            "region.trim",
            "region.split",
            "region.mute",
            "region.create",
            "region.loop"
        ]
        .into_iter()
        .collect()
    );
    for (id, plan) in cases {
        let p = parity(cx);
        same(cx, &p, id, plan);
    }
}

/// Plugin-suite Task 7: adding a built-in effect and loading a built-in's
/// preset preview what they apply, beside the table's one case per id.
#[gpui::test]
fn builtin_edits_preview_what_they_apply(cx: &mut TestAppContext) {
    let fx = parity(cx).fx;
    let cases: Vec<(&'static str, Value)> = co_producer_fixture::builtin_cases(&fx)
        .into_iter()
        .map(|(id, plan)| (id, Value::Array(plan.iter().map(json_of).collect())))
        .collect();
    let ids: Vec<&str> = cases.iter().map(|(id, _)| *id).collect();
    assert_eq!(ids, ["mixer.add_insert", "mixer.load_preset"]);
    for (id, plan) in cases {
        let p = parity(cx);
        same(cx, &p, id, plan);
    }
}

/// The fade shapes of the region `event` on track `lane`.
fn fade_shapes(p: &Parity, lane: u64, event: u64) -> (FadeShapeRow, FadeShapeRow) {
    let row = p
        .session
        .lane_events(p.fx.seq, lane)
        .unwrap()
        .events
        .into_iter()
        .find(|e| e.id == event && e.kind == EventKindRow::AudioRegion)
        .expect("the region");
    (row.fade_in.shape, row.fade_out.shape)
}

#[gpui::test]
fn selection_between_preview_and_apply_changes_nothing(cx: &mut TestAppContext) {
    for select_own in [true, false] {
        let p = parity(cx);
        let fx = p.fx.clone();
        let plan = json!([{
            "id": "region.set_fade_shape",
            "params": {
                "seq": fx.seq, "lane": fx.composers_audio, "event": fx.composers_region,
                "fade": "in", "shape": "s_curve",
            },
        }]);
        let own_before = fade_shapes(&p, fx.own_audio, fx.own_region);
        let previewed = p
            .session
            .debug_preview_document_json(rows_of(&plan))
            .unwrap();
        let preview = ok(p.call(cx, "co_producer.preview", json!({ "commands": plan })));
        // The composer clicks between the preview and the apply.
        let selection = if select_own {
            SelectionRow {
                time_range: None,
                lanes: vec![LaneRef {
                    seq: fx.seq,
                    lane: fx.own_audio,
                }],
                events: vec![fx.own_region],
            }
        } else {
            SelectionRow {
                time_range: None,
                lanes: vec![],
                events: vec![],
            }
        };
        cx.update(|cx| {
            AppState::global(cx).update(cx, |s, _| {
                s.store
                    .with_document(p.doc, |d, _| d.set_selection(selection.clone()))
                    .expect("the document")
            })
        });
        cx.run_until_parked();
        let t = p.send(
            cx,
            "co_producer.apply",
            json!({ "token": preview["token"], "commands": plan }),
        );
        if p.co.reply_to(t).is_none() && p.sheet_open(cx) {
            ok(p.dev_call(
                cx,
                "command.run",
                json!({ "id": "settings.co_producer_answer", "params": { "allow": true } }),
            ));
            cx.update(|cx| co_producer::pump(&p.co, cx));
            cx.run_until_parked();
        }
        ok(p.co.reply_to(t).expect("the apply was answered"));
        let applied = p.session.debug_document_json();
        if applied != previewed {
            let (a, b): (Value, Value) = (
                serde_json::from_str(&previewed).unwrap(),
                serde_json::from_str(&applied).unwrap(),
            );
            panic!("select_own {select_own}: {}", first_difference(&a, &b, ""));
        }
        assert_eq!(
            fade_shapes(&p, fx.composers_audio, fx.composers_region).0,
            FadeShapeRow::SCurve,
            "the named region got the shape"
        );
        assert_eq!(
            fade_shapes(&p, fx.own_audio, fx.own_region),
            own_before,
            "the selected region did not"
        );
    }
}

/// The ticks of the notes on track `lane`, in order.
fn note_ticks(p: &Parity, lane: u64) -> Vec<i64> {
    p.session
        .lane_events(p.fx.seq, lane)
        .unwrap()
        .events
        .into_iter()
        .filter(|e| e.kind == EventKindRow::Note)
        .map(|e| e.tick)
        .collect()
}

/// Gap slice Task 8: `midi.move_notes` names its track and range, so the
/// composer selecting other notes between the preview and the apply moves
/// nothing else.
#[gpui::test]
fn note_moves_ignore_the_selection_between_preview_and_apply(cx: &mut TestAppContext) {
    let p = parity(cx);
    let fx = p.fx.clone();
    let plan = json!([{
        "id": "midi.move_notes",
        "params": {
            "seq": fx.seq, "lane": fx.own_midi, "start": 0, "end": 61_440, "ticks": 960,
        },
    }]);
    let (own_before, composers_before) = (
        note_ticks(&p, fx.own_midi),
        note_ticks(&p, fx.composers_midi),
    );
    let previewed = p
        .session
        .debug_preview_document_json(rows_of(&plan))
        .unwrap();
    let preview = ok(p.call(cx, "co_producer.preview", json!({ "commands": plan })));
    // The composer selects the notes of their own track.
    let composers_notes: Vec<u64> = p
        .session
        .lane_events(fx.seq, fx.composers_midi)
        .unwrap()
        .events
        .into_iter()
        .filter(|e| e.kind == EventKindRow::Note)
        .map(|e| e.id)
        .collect();
    assert_eq!(composers_notes.len(), 4);
    let selection = SelectionRow {
        time_range: None,
        lanes: vec![LaneRef {
            seq: fx.seq,
            lane: fx.composers_midi,
        }],
        events: composers_notes,
    };
    cx.update(|cx| {
        AppState::global(cx).update(cx, |s, _| {
            s.store
                .with_document(p.doc, |d, _| d.set_selection(selection.clone()))
                .expect("the document")
        })
    });
    cx.run_until_parked();
    let t = p.send(
        cx,
        "co_producer.apply",
        json!({ "token": preview["token"], "commands": plan }),
    );
    if p.co.reply_to(t).is_none() && p.sheet_open(cx) {
        ok(p.dev_call(
            cx,
            "command.run",
            json!({ "id": "settings.co_producer_answer", "params": { "allow": true } }),
        ));
        cx.update(|cx| co_producer::pump(&p.co, cx));
        cx.run_until_parked();
    }
    ok(p.co.reply_to(t).expect("the apply was answered"));
    let applied = p.session.debug_document_json();
    if applied != previewed {
        let (a, b): (Value, Value) = (
            serde_json::from_str(&previewed).unwrap(),
            serde_json::from_str(&applied).unwrap(),
        );
        panic!("{}", first_difference(&a, &b, ""));
    }
    let moved: Vec<i64> = own_before.iter().map(|t| t + 960).collect();
    assert_eq!(note_ticks(&p, fx.own_midi), moved, "the named notes moved");
    assert_eq!(
        note_ticks(&p, fx.composers_midi),
        composers_before,
        "the selected notes did not"
    );
}

/// Step sequencer Task 7: Co-Producer reads a pattern, is told of the
/// commands only while the song has one, and hears what an edit left.
#[gpui::test]
fn co_producer_reads_and_edits_a_pattern(cx: &mut TestAppContext) {
    let p = parity(cx);
    let run = |cx: &mut TestAppContext, id: &str, params: Value| {
        p.call(cx, "command.run", json!({ "id": id, "params": params }))
    };
    let region = p.fx.own_pattern;
    let read = ok(run(cx, "pattern.get", json!({ "region": region })));
    assert_eq!(read["pattern"]["name"], "Fixture Beat");
    assert_eq!(read["pattern"]["rows"][0]["row"], p.fx.own_pattern_rows[0]);
    assert!(p.co.has_pattern.get());

    // A new pattern beside the notes.
    let new = json!({ "track": p.fx.own_midi, "tick": 8 * 61_440, "length": 61_440 });
    let plan = json!([{ "id": "pattern.create", "params": new }]);
    p.preview_and_apply(cx, "pattern.create", &plan);
    let regions = p.session.regions(p.fx.seq, Some(p.fx.own_midi)).unwrap();
    let new = regions.iter().find(|r| r.kind == "pattern").unwrap().event;
    let row = p.session.pattern_read(new).unwrap().rows[0].id;
    let notes = |id: &str, params: Value| json!([{ "id": id, "params": params }]);
    let spread = json!({ "region": new, "row": row, "hits": 4 });
    p.preview_and_apply(cx, "pattern.spread", &notes("pattern.spread", spread));

    // The notes change, the pattern does not, and the answer says so.
    let up = json!({ "seq": p.fx.seq, "lanes": p.fx.own_midi.to_string(), "semitones": 1 });
    let plan = notes("modify.transpose_notes", up);
    let applied = p.preview_and_apply(cx, "modify.transpose_notes", &plan);
    assert_eq!(
        applied["results"][0],
        "modify.transpose_notes: done. Patterns were left as they are. Convert them to notes to change them."
    );

    // A press leaves the document as it is, and repeats nothing of the
    // command before it.
    let up = json!({ "seq": p.fx.seq, "lanes": p.fx.own_midi.to_string(), "semitones": 1 });
    let two = json!([
        { "id": "modify.transpose_notes", "params": up },
        { "id": "looper.stop", "params": { "slot": p.fx.own_looper } },
    ]);
    let applied = p.preview_and_apply(cx, "two", &two);
    assert_eq!(
        applied["results"][1],
        "looper.stop: pressed; it acts when its beat or its Stop At comes"
    );

    // Two warnings are two sentences, and none ends in two full stops.
    let make = notes(
        "pattern.from_notes",
        json!({ "region": p.fx.own_midi_region }),
    );
    let applied = p.preview_and_apply(cx, "pattern.from_notes", &make);
    let said = applied["results"][0].as_str().unwrap();
    assert!(
        said.contains(" onto steps. ") && !said.contains(".."),
        "{said}"
    );

    for gone in [region, new, p.fx.own_midi_region] {
        let plan = notes("pattern.to_notes", json!({ "region": gone }));
        p.preview_and_apply(cx, "pattern.to_notes", &plan);
    }
    cx.update(|cx| co_producer::pump(&p.co, cx));
    assert!(!p.co.has_pattern.get());
}

/// The commands and Help show patterns beside one, and everywhere once
/// they are offered.
#[gpui::test]
fn the_lists_show_patterns_beside_one(cx: &mut TestAppContext) {
    use core_control::pattern::OFFERED;
    let p = parity(cx);
    let found = |cx: &mut TestAppContext| {
        let hits = ok(p.dev_call(cx, "manual.search", json!({ "query": "pattern.turn" })));
        !hits["results"].as_array().unwrap().is_empty()
    };
    let headed = |cx: &mut TestAppContext| {
        cx.run_until_parked();
        cx.update(|cx| {
            let window = vizdaw_gpui::shortcuts_window::open_window(cx).expect("the window");
            let view = window.read(cx).expect("the view");
            let drawn = view.registry().borrow();
            let mut heads = drawn.elements().iter().filter(|e| e.role == "heading");
            heads.any(|e| e.label == "Pattern")
        })
    };
    cx.update(vizdaw_gpui::shortcuts_window::open_shortcuts);
    assert!(found(cx) && headed(cx));
    let gone = json!({ "region": p.fx.own_pattern });
    let run = json!({ "id": "pattern.to_notes", "params": gone });
    ok(p.dev_call(cx, "command.run", run));
    assert_eq!((found(cx), headed(cx)), (OFFERED, OFFERED));
}

/// Own presets Task 6: a preset of the composer's previews what its load
/// applies; a rename and a delete, which are in no song, do what they say;
/// and the same commands run on the developer socket with the files off the
/// UI thread.
#[gpui::test]
fn own_presets_preview_what_they_apply(cx: &mut TestAppContext) {
    let p = parity(cx);
    let trash = tempfile::tempdir().unwrap();
    p.session
        .debug_set_trash_dir(Some(trash.path().to_string_lossy().into_owned()));
    let slot = p.fx.own_builtin;
    let names = |p: &Parity| p.session.co_producer_params(slot).unwrap().your_presets;
    let dev = |cx: &mut TestAppContext, id: &str, params: Value| {
        p.dev_call(cx, "command.run", json!({ "id": id, "params": params }))
    };
    let save = json!({ "slot": slot, "name": "Bass" });
    let r = ok(dev(cx, "mixer.save_preset", save.clone()));
    assert_eq!(r["status"], "Save Preset");
    assert_eq!(names(&p), ["Bass"]);
    let e = dev(cx, "mixer.save_preset", save.clone()).unwrap_err();
    assert_eq!(
        e.message,
        "You already have a Compressor preset named \"Bass\"."
    );
    let over = json!({ "slot": slot, "name": "Bass", "replace": true });
    ok(dev(cx, "mixer.save_preset", over.clone()));
    assert_eq!(std::fs::read_dir(trash.path()).unwrap().count(), 1);
    ok(dev(
        cx,
        "mixer.set_param",
        json!({ "slot": slot, "param": 1, "value": "-40" }),
    ));
    let load = json!({ "slot": slot, "preset": "Bass", "from": "yours" });
    same(
        cx,
        &p,
        "mixer.load_preset",
        json!([{ "id": "mixer.load_preset", "params": load }]),
    );
    // Co-Producer saves without a preview, and replaces nothing.
    let lead = json!({ "slot": slot, "name": "Lead" });
    let save = |params: Value| json!({ "id": "mixer.save_preset", "params": params });
    ok(p.call(cx, "command.run", save(lead)));
    assert_eq!(names(&p), ["Bass", "Lead"]);
    let e = p.call(cx, "command.run", save(over)).unwrap_err();
    assert_eq!(e.message, "Co-Producer never replaces a file.");
    p.preview_and_apply(
        cx,
        "mixer.rename_preset",
        &json!([{ "id": "mixer.rename_preset",
            "params": { "slot": slot, "preset": "Bass", "name": "Low" } }]),
    );
    assert_eq!(names(&p), ["Lead", "Low"]);
    p.preview_and_apply(
        cx,
        "mixer.delete_preset",
        &json!([{ "id": "mixer.delete_preset", "params": { "slot": slot, "preset": "Low" } }]),
    );
    assert_eq!(names(&p), ["Lead"]);
    // The replaced one, the file with the old name, and the deleted one.
    assert_eq!(std::fs::read_dir(trash.path()).unwrap().count(), 3);
}
