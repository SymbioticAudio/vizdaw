//! `lane.set_fx_acts_on` and the Euclidean kind through the translator
//! table (`Session::run_translated`) on the fixture song, read back the
//! way `state.get document` shows them, and the ask rule for the mode.

use serde_json::Value;
use std::sync::{Arc, Mutex, MutexGuard};
use vizdaw_ffi::co_producer::{PlannedRow, PreviewRow};
use vizdaw_ffi::co_producer_fixture::{self, Fixture, int, text};
use vizdaw_ffi::control::{ControlArg, ControlResult, result_json};
use vizdaw_ffi::{Session, VizError};

static SERIAL: Mutex<()> = Mutex::new(());

/// One test at a time; offline; the test plug-ins in the catalog.
fn serial() -> MutexGuard<'static, ()> {
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    vizdaw_ffi::host::force_offline();
    vizdaw_ffi::host::set_offline_rate(48_000.0);
    vizdaw_ffi::catalog::add_test_bundle(&test_plugins::bundle()).unwrap();
    g
}

fn fixture() -> (Arc<Session>, Fixture) {
    co_producer_fixture::build().expect("the fixture song")
}

fn track(fx: &Fixture, lane: u64, more: Vec<ControlArg>) -> Vec<ControlArg> {
    let mut a = vec![int("seq", fx.seq), int("lane", lane)];
    a.extend(more);
    a
}

/// The lane as `state.get document` spells it.
fn state_lane(s: &Session, fx: &Fixture, lane: u64) -> Value {
    let v = result_json(&ControlResult::Document {
        doc: "D".into(),
        path: None,
        snapshot: s.snapshot().unwrap(),
        selected_seq: Some(fx.seq),
        lanes: s.lanes(fx.seq).unwrap(),
        markers: vec![],
        loop_range: None,
        destinations: vec![],
        read: Default::default(),
        alert: None,
    });
    v["lanes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["id"] == lane)
        .cloned()
        .expect("the lane")
}

fn run(s: &Session, id: &str, args: Vec<ControlArg>) -> Option<String> {
    s.run_translated(id.into(), args)
        .unwrap_or_else(|e| panic!("{id}: {e:?}"))
        .undo_label
}

#[test]
fn set_fx_acts_on_reads_back_and_round_trips() {
    let _g = serial();
    let (s, fx) = fixture();
    assert_eq!(state_lane(&s, &fx, fx.own_midi)["fx_acts_on"], "input");
    let label = run(
        &s,
        "lane.set_fx_acts_on",
        track(&fx, fx.own_midi, vec![text("acts_on", "playback")]),
    );
    assert_eq!(label.as_deref(), Some("Set MIDI Effects Mode"));
    assert_eq!(state_lane(&s, &fx, fx.own_midi)["fx_acts_on"], "playback");
    run(
        &s,
        "lane.set_fx_acts_on",
        track(&fx, fx.own_midi, vec![text("acts_on", "input")]),
    );
    assert_eq!(state_lane(&s, &fx, fx.own_midi)["fx_acts_on"], "input");
    // Hostile input is a Model error and changes nothing.
    for args in [
        track(&fx, fx.own_midi, vec![text("acts_on", "both")]),
        track(&fx, fx.own_midi, vec![]),
        vec![int("seq", fx.seq), int("lane", 9_999_999)],
    ] {
        let e = s.run_translated("lane.set_fx_acts_on".into(), args);
        assert!(matches!(e, Err(VizError::Model { .. })), "{e:?}");
    }
    assert_eq!(state_lane(&s, &fx, fx.own_midi)["fx_acts_on"], "input");
}

#[test]
fn a_euclidean_chain_round_trips_through_set_input_fx_and_state_get() {
    let _g = serial();
    let (s, fx) = fixture();
    let chain = r#"[
        {"kind": {"euclidean": {"steps": 8, "hits": 3, "rotation": 1, "rate": {"division": 16},
            "gate": 50, "velocity": 100,
            "source": {"own": {"pitch": 36}}}}, "bypass": false},
        {"kind": {"euclidean": {"steps": 5, "hits": 2, "rotation": 0, "rate": {"division": 8, "feel": "triplet"},
            "gate": 80,
            "source": {"held": {"order": "as_played", "latch": true}}}}, "bypass": true}
    ]"#;
    run(
        &s,
        "lane.set_input_fx",
        track(&fx, fx.own_midi, vec![text("chain", chain)]),
    );
    let read = state_lane(&s, &fx, fx.own_midi)["input_fx"].clone();
    assert_eq!(read.as_array().unwrap().len(), 2, "{read}");
    // What state.get shows is what set_input_fx takes back, unchanged.
    run(
        &s,
        "lane.set_input_fx",
        track(&fx, fx.own_midi, vec![text("chain", "[]")]),
    );
    assert!(
        state_lane(&s, &fx, fx.own_midi)["input_fx"]
            .as_array()
            .is_none_or(Vec::is_empty)
    );
    run(
        &s,
        "lane.set_input_fx",
        track(&fx, fx.own_midi, vec![text("chain", &read.to_string())]),
    );
    assert_eq!(state_lane(&s, &fx, fx.own_midi)["input_fx"], read);
    // An out-of-range Euclidean is refused and changes nothing.
    let bad = chain.replace("\"steps\": 8", "\"steps\": 33");
    let e = s.run_translated(
        "lane.set_input_fx".into(),
        track(&fx, fx.own_midi, vec![text("chain", &bad)]),
    );
    assert!(matches!(e, Err(VizError::Model { .. })), "{e:?}");
    assert_eq!(state_lane(&s, &fx, fx.own_midi)["input_fx"], read);
}

fn planned(lane: u64, fx: &Fixture) -> Vec<PlannedRow> {
    vec![PlannedRow {
        id: "lane.set_fx_acts_on".into(),
        args: track(fx, lane, vec![text("acts_on", "playback")]),
    }]
}

fn preview(s: &Session, plan: Vec<PlannedRow>) -> PreviewRow {
    s.co_producer_preview(plan).expect("the preview")
}

#[test]
fn set_fx_acts_on_asks_on_the_composers_lane_and_is_free_on_its_own() {
    let _g = serial();
    let (s, fx) = fixture();
    let p = preview(&s, planned(fx.own_midi, &fx));
    assert!(!p.needs_yes, "{p:?}");
    assert_eq!(p.items.len(), 1, "{p:?}");
    assert_eq!(p.items[0].change, "MIDI effects act on playback");
    let p = preview(&s, planned(fx.composers_midi, &fx));
    assert!(p.needs_yes, "{p:?}");
    assert!(p.items.iter().all(|i| i.composers_work), "{p:?}");
}
