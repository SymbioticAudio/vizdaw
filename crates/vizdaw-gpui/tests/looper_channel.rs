//! The looper from end to end over the control channel (looper plan
//! Task 15), as vizctl's `a_loop_is_recorded_saved_and_sent_to_a_track` has
//! it, but without a window server: the app runs on the toolkit's test
//! platform, over real core sessions and the offline audio device.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use core_control::ControlError;
use core_control::protocol::{RawRequest, RequestId};
use core_control::server::Call;
use gpui::TestAppContext;
use serde_json::{Map, Value, json};
use vizdaw_app::{DocId, DocumentStore, LiveCore};
use vizdaw_gpui::control::{self, CallSource};

const BAR: i64 = 4 * 15_360;
/// The longest wait for anything.
const LIMIT: Duration = Duration::from_secs(60);

/// Calls queued by the test; replies kept in order.
#[derive(Default)]
struct FakeCalls {
    queue: RefCell<VecDeque<Call>>,
    replies: RefCell<Vec<Result<Value, ControlError>>>,
}

impl CallSource for FakeCalls {
    fn next_call(&self) -> Option<Call> {
        self.queue.borrow_mut().pop_front()
    }

    fn reply(&self, _token: u64, outcome: Result<Value, ControlError>) -> bool {
        self.replies.borrow_mut().push(outcome);
        true
    }

    fn is_waiting(&self, _token: u64) -> bool {
        true
    }

    fn extend(&self, _token: u64, _by: Duration) -> bool {
        true
    }
}

struct App<'a> {
    calls: FakeCalls,
    cx: &'a mut TestAppContext,
}

impl App<'_> {
    /// A moment of the app's life: its timers run, and so does the audio.
    fn moment(&mut self) {
        self.cx.executor().advance_clock(Duration::from_millis(20));
        self.cx.run_until_parked();
        self.cx.update(|cx| control::pump(&self.calls, cx));
        self.cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }

    /// Sends one call and waits for its answer.
    fn call(&mut self, cmd: &str, params: Value) -> Value {
        let Value::Object(params) = params else {
            panic!("parameters are an object");
        };
        let raw = RawRequest {
            id: RequestId::Num(1),
            cmd: cmd.into(),
            params: params as Map<String, Value>,
        };
        let command = core_control::validate(&raw).expect("a valid request");
        self.calls.queue.borrow_mut().push_back(Call {
            token: 1,
            command,
            conn: 1,
            audit_token: None,
        });
        let until = Instant::now() + LIMIT;
        loop {
            self.moment();
            if let Some(r) = self.calls.replies.borrow_mut().pop() {
                return r.unwrap_or_else(|e| panic!("{cmd}: {e:?}"));
            }
            assert!(Instant::now() < until, "{cmd} was not answered");
        }
    }

    fn run(&mut self, w: &Value, id: &str, params: Value) -> Value {
        self.call(
            "command.run",
            json!({"id": id, "params": params, "window": w}),
        )
    }

    /// Polls `state.get target` until `ok`.
    fn state(&mut self, w: &Value, target: &str, ok: impl Fn(&Value) -> bool) -> Value {
        let until = Instant::now() + LIMIT;
        loop {
            let r = self.call("state.get", json!({"target": target, "window": w}));
            if ok(&r) {
                return r;
            }
            assert!(Instant::now() < until, "{target}: {r}");
        }
    }

    /// Waits until the looper `slot` says its first loop is in `state`.
    fn loop_is(&mut self, doc: DocId, slot: u64, state: &str) {
        let until = Instant::now() + LIMIT;
        loop {
            let told = self.cx.update(|cx| {
                let app = vizdaw_gpui::AppState::global(cx).read(cx);
                app.store.document(doc).unwrap().loopers_json()
            });
            let ours = told.iter().find(|l| l["slot"] == slot);
            if ours.is_some_and(|l| l["loops"][0]["state"] == state) {
                return;
            }
            assert!(Instant::now() < until, "not {state}: {told:?}");
            self.moment();
        }
    }
}

/// Writes a steady stereo tone of so many frames, as a 16-bit WAV file.
fn tone(path: &Path, frames: u32) {
    let mut b = b"RIFF".to_vec();
    b.extend((36 + 4 * frames).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    for v in [1u16, 2] {
        b.extend(v.to_le_bytes());
    }
    for v in [48_000u32, 4 * 48_000] {
        b.extend(v.to_le_bytes());
    }
    for v in [4u16, 16] {
        b.extend(v.to_le_bytes());
    }
    b.extend(b"data");
    b.extend((4 * frames).to_le_bytes());
    b.extend(8_192i16.to_le_bytes().repeat(2 * frames as usize));
    std::fs::write(path, b).unwrap();
}

/// The 16-bit samples of a WAV file.
fn samples(path: &Path) -> Vec<i16> {
    let b = std::fs::read(path).unwrap();
    let at = b.windows(4).position(|w| w == b"data").unwrap() + 8;
    let pairs = b[at..].chunks_exact(2);
    pairs.map(|p| i16::from_le_bytes([p[0], p[1]])).collect()
}

#[gpui::test]
fn a_loop_is_recorded_saved_and_sent_to_a_track(cx: &mut TestAppContext) {
    vizdaw_ffi::host::force_offline();
    vizdaw_ffi::host::set_offline_rate(48_000.0);
    cx.update(|cx| vizdaw_gpui::install(DocumentStore::with_core(Arc::new(LiveCore)), cx));
    let dir = tempfile::tempdir().unwrap();
    let mut app = App {
        calls: FakeCalls::default(),
        cx,
    };
    let src = dir.path().join("tone.wav");
    // Four bars at 120 BPM.
    tone(&src, 4 * 96_000);
    let made = app.call("command.run", json!({"id": "file.new"}));
    let w = made["window"].clone();
    let doc = DocId(made["doc"].as_str().unwrap().parse().unwrap());
    let d = app.state(&w, "document", |_| true);
    let params = json!({"path": src, "seq": d["selected_seq"], "tick": 0});
    app.run(&w, "media.import", params);

    let tone_strip = |m: &Value| {
        let mut all = m["strips"].as_array()?.iter();
        all.find(|s| s["name"] == "Audio 1").cloned()
    };
    let m = app.state(&w, "mixer", |m| tone_strip(m).is_some());
    let strip = tone_strip(&m).unwrap()["id"].clone();
    let params = json!({"strip": strip, "plugin": "builtin:looper"});
    app.run(&w, "mixer.add_insert", params);
    let insert = |m: &Value| tone_strip(m)?["inserts"].as_array()?.first().cloned();
    let m = app.state(&w, "mixer", |m| {
        insert(m).is_some_and(|i| i["status"] == "live")
    });
    let slot = insert(&m).unwrap()["slot"].as_u64().unwrap();

    app.loop_is(doc, slot, "empty");
    let params = json!({"slot": slot, "loop": 1, "unit": "beats"});
    app.run(&w, "looper.set_length", params);
    app.run(&w, "transport.play_stop", json!({}));
    let past = |tick: i64| move |t: &Value| t["tick"].as_i64() >= Some(tick);
    // Past the tone's own fade in.
    app.state(&w, "transport", past(BAR / 2));
    app.run(&w, "looper.loop_1", json!({"slot": slot}));
    app.loop_is(doc, slot, "recording");
    let t = app.state(&w, "transport", |_| true);
    let now = t["tick"].as_i64().unwrap();
    app.state(&w, "transport", past(now + BAR / 4));
    app.run(&w, "looper.loop_1", json!({"slot": slot}));
    app.loop_is(doc, slot, "playing");
    app.state(&w, "document", |d| d["undo"] == "Record Loop");
    // The mixer's state tells what the loops are. The song has it by then.
    let m = app.state(&w, "mixer", |m| {
        m["loopers"][0]["loops"][0]["length"]["recorded_beats"].is_u64()
    });
    let looper = &m["loopers"][0];
    assert_eq!(
        (&looper["slot"], &looper["strip"]),
        (&json!(slot), &json!("Audio 1"))
    );
    assert_eq!(looper["loops"][0]["state"], "playing");
    assert_eq!(looper["loops"][1]["state"], "empty");
    app.run(&w, "transport.stop", json!({}));
    app.state(&w, "transport", |t| t["playing"] == false);
    let saved = dir.path().join("Looped.vizdaw");
    app.run(&w, "file.save_as", json!({"path": saved}));
    app.run(&w, "file.close", json!({}));

    let w = app.call("app.open", json!({"path": saved}))["window"].clone();
    // One bar long after the tone, which To Track fills.
    let range = json!({"start": 8 * BAR, "end": 9 * BAR});
    app.run(&w, "transport.set_loop_range", range.clone());
    app.run(&w, "transport.loop", json!({"on": true}));
    let r = app.run(&w, "looper.to_track", json!({"slot": slot, "loop": 1}));
    let said = r["status"].as_str().unwrap_or_default();
    assert!(said.starts_with("Loop 1 is on a new track"), "{r}");
    let d = app.state(&w, "document", |_| true);
    let mut lanes = d["lanes"].as_array().unwrap().iter();
    assert!(lanes.any(|l| l["name"] == "Loop 1"), "{d}");
    // What is left to hear in that bar is the new track.
    app.run(&w, "mixer.remove_insert", json!({"slot": slot}));

    let mix = dir.path().join("loop.wav");
    let mut params = range;
    params["path"] = json!(mix);
    params["bits"] = json!("16");
    params["rate"] = json!(48_000);
    params["range"] = json!("selection");
    app.run(&w, "file.bounce", params);
    let all = samples(&mix);
    assert!(all.len() >= 2 * 96_000, "{} samples", all.len());
    // Only the bar's own ends may be faded.
    let inside = &all[2 * 480..2 * 95_500];
    let quiet = inside.iter().filter(|s| s.unsigned_abs() < 1_000).count();
    assert_eq!(quiet, 0, "the loop is heard all through the bar");
}
