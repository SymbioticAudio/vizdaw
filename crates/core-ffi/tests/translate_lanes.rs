//! The track and strip edits of the gap slice (Task 6: H1, H6, M7, M10's
//! play settings), run through the translator table
//! (`Session::run_translated`) on the fixture song: each does what it
//! says, and hostile input is a `Model` error that changes nothing.

use serde_json::Value;
use std::sync::{Arc, Mutex, MutexGuard};
use vizdaw_ffi::co_producer_fixture::{self, Fixture, flag, int, text};
use vizdaw_ffi::control::{ControlArg, ControlValue};
use vizdaw_ffi::mixer::StripKindRow;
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

/// Lane `lane`'s object in the document JSON.
fn lane_json(s: &Session, lane: u64) -> Value {
    fn find(v: &Value, lane: u64) -> Option<Value> {
        match v {
            Value::Object(m) => {
                if m.contains_key("takes") && m.get("id").and_then(Value::as_u64) == Some(lane) {
                    return Some(v.clone());
                }
                m.values().find_map(|c| find(c, lane))
            }
            Value::Array(a) => a.iter().find_map(|c| find(c, lane)),
            _ => None,
        }
    }
    let doc: Value = serde_json::from_str(&s.debug_document_json()).unwrap();
    find(&doc, lane).expect("the lane")
}

/// A signed whole-number argument.
fn signed(name: &str, value: i64) -> ControlArg {
    ControlArg {
        name: name.into(),
        value: ControlValue::Int { value },
    }
}

fn master(s: &Session) -> u64 {
    s.mixer()
        .unwrap()
        .strips
        .into_iter()
        .find(|st| st.kind == StripKindRow::Master)
        .map(|st| st.id)
        .expect("the master")
}

#[test]
fn lane_edits_do_what_they_say() {
    let _g = serial();
    let (s, fx) = fixture();
    let lane = |id: u64| {
        s.lanes(fx.seq)
            .unwrap()
            .into_iter()
            .find(|l| l.id == id)
            .unwrap()
    };

    s.run_translated(
        "track.set_flags".into(),
        track(&fx, fx.composers_midi, vec![flag("mute", true)]),
    )
    .unwrap();
    let l = lane(fx.composers_midi);
    assert!(l.mute && !l.solo && !l.arm);
    s.run_translated(
        "track.set_flags".into(),
        track(
            &fx,
            fx.composers_midi,
            vec![flag("mute", false), flag("solo", true)],
        ),
    )
    .unwrap();
    let l = lane(fx.composers_midi);
    assert!(!l.mute && l.solo && !l.arm);

    s.run_translated(
        "mixer.rename_strip".into(),
        vec![int("strip", fx.own_bus), text("name", "Room")],
    )
    .unwrap();
    let bus = s.mixer().unwrap().strips;
    assert_eq!(
        bus.iter().find(|st| st.id == fx.own_bus).unwrap().name,
        "Room"
    );

    s.run_translated(
        "lane.set_destination".into(),
        track(
            &fx,
            fx.composers_midi,
            vec![int("destination", fx.synth_dest)],
        ),
    )
    .unwrap();
    assert_eq!(lane(fx.composers_midi).midi_dest, Some(fx.synth_dest));
    s.run_translated(
        "lane.set_destination".into(),
        track(&fx, fx.composers_midi, vec![text("destination", "none")]),
    )
    .unwrap();
    assert_eq!(lane(fx.composers_midi).midi_dest, None);

    s.run_translated(
        "lane.set_play_quantize".into(),
        track(&fx, fx.own_midi, vec![text("grid", "1/16t")]),
    )
    .unwrap();
    let q = &lane_json(&s, fx.own_midi)["play_quantize"];
    assert_eq!(q["grid"], 2560, "{q}");
    assert_eq!(q["strength"], 100, "{q}");
    s.run_translated(
        "lane.set_play_quantize".into(),
        track(&fx, fx.own_midi, vec![text("grid", "off")]),
    )
    .unwrap();
    assert!(lane_json(&s, fx.own_midi)["play_quantize"].is_null());

    s.run_translated(
        "lane.set_play_shift".into(),
        track(&fx, fx.own_midi, vec![signed("ticks", -120)]),
    )
    .unwrap();
    assert_eq!(lane_json(&s, fx.own_midi)["play_shift"], -120);
}

#[test]
fn lane_edits_refuse_hostile_input() {
    let _g = serial();
    let (s, fx) = fixture();
    let before = s.debug_document_json();
    let cases: Vec<(&str, Vec<ControlArg>, &str)> = vec![
        (
            "track.set_flags",
            vec![
                int("seq", 999),
                int("lane", fx.own_midi),
                flag("mute", true),
            ],
            "seq",
        ),
        (
            "track.set_flags",
            vec![int("seq", fx.seq), int("lane", 999), flag("solo", true)],
            "lane",
        ),
        (
            "track.set_flags",
            track(&fx, fx.own_midi, vec![]),
            "`mute` and `solo`",
        ),
        (
            "mixer.rename_strip",
            vec![int("strip", 999), text("name", "Room")],
            "strip",
        ),
        (
            "mixer.rename_strip",
            vec![int("strip", master(&s)), text("name", "Room")],
            "The master can't be renamed.",
        ),
        (
            "mixer.rename_strip",
            vec![int("strip", fx.own_bus), text("name", "  ")],
            "name",
        ),
        (
            "lane.set_destination",
            track(
                &fx,
                fx.composers_audio,
                vec![int("destination", fx.synth_dest)],
            ),
            "Only a MIDI or instrument track has a MIDI destination.",
        ),
        (
            "lane.set_destination",
            track(&fx, fx.composers_midi, vec![int("destination", 999)]),
            "destination",
        ),
        (
            "lane.set_destination",
            vec![
                int("seq", fx.seq),
                int("lane", 999),
                text("destination", "none"),
            ],
            "lane",
        ),
        (
            "lane.set_play_quantize",
            track(&fx, fx.own_midi, vec![text("grid", "1/5")]),
            "grid",
        ),
        (
            "lane.set_play_quantize",
            vec![
                int("seq", 999),
                int("lane", fx.own_midi),
                text("grid", "1/8"),
            ],
            "seq",
        ),
        (
            "lane.set_play_shift",
            track(&fx, fx.own_midi, vec![int("ticks", 15_361)]),
            "ticks",
        ),
        (
            "lane.set_play_shift",
            track(&fx, fx.own_midi, vec![signed("ticks", -15_361)]),
            "ticks",
        ),
        (
            "lane.set_play_shift",
            vec![int("seq", fx.seq), int("lane", 999), int("ticks", 10)],
            "lane",
        ),
    ];
    for (id, args, words) in cases {
        match s.run_translated(id.into(), args.clone()) {
            Err(VizError::Model { message }) => {
                assert!(message.contains(words), "{id} {args:?}: {message}")
            }
            other => panic!("{id} {args:?}: {other:?}"),
        }
        assert_eq!(s.debug_document_json(), before, "{id} changed the song");
    }
}
