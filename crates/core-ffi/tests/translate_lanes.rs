//! The track and strip edits of the gap slice (Task 6: H1, H6, M7, M10's
//! play settings), run through the translator table
//! (`Session::run_translated`) on the fixture song: each does what it
//! says, and hostile input is a `Model` error that changes nothing.

use core_control::track_flags::OFFERED;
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
            "give at least one of",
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

/// The track's row.
fn row(s: &Session, fx: &Fixture, lane: u64) -> vizdaw_ffi::LaneRow {
    let rows = s.lanes(fx.seq).unwrap();
    rows.into_iter().find(|l| l.id == lane).unwrap()
}

/// Hide and Lock Tracks, Task 7: `track.set_flags` hides and locks, each
/// call one undo step, and the preview leaves the song the run leaves.
#[test]
fn set_flags_hides_and_locks() {
    let _g = serial();
    let (s, fx) = fixture();
    let bass = fx.composers_midi;
    let set = |flags: &[(&str, bool)]| {
        let more = flags.iter().map(|(n, on)| flag(n, *on)).collect();
        let args = track(&fx, bass, more);
        let plan = vec![vizdaw_ffi::co_producer::PlannedRow {
            id: "track.set_flags".into(),
            args: args.clone(),
        }];
        let previewed = s.debug_preview_document_json(plan).unwrap();
        s.run_translated("track.set_flags".into(), args).unwrap();
        assert_eq!(s.debug_document_json(), previewed, "{flags:?}");
        let l = row(&s, &fx, bass);
        (l.mute, l.hidden, l.locked)
    };
    let label = || s.snapshot().unwrap().undo_label;
    assert_eq!(set(&[("hidden", true)]), (false, true, false));
    assert_eq!(label().as_deref(), Some("Hide Track"));
    assert_eq!(set(&[("hidden", false)]), (false, false, false));
    assert_eq!(set(&[("locked", true)]), (false, false, true));
    assert_eq!(label().as_deref(), Some("Lock Track"));
    // Unlocking and muting are one step.
    assert_eq!(
        set(&[("locked", false), ("mute", true)]),
        (true, false, false)
    );
    s.undo().unwrap();
    let l = row(&s, &fx, bass);
    assert!(l.locked && !l.mute, "one step back");
    s.redo().unwrap();
    // All four at once.
    let all = [
        ("mute", false),
        ("solo", true),
        ("hidden", true),
        ("locked", true),
    ];
    assert_eq!(set(&all), (false, true, true));
    assert!(row(&s, &fx, bass).solo);
    s.undo().unwrap();
    let l = row(&s, &fx, bass);
    assert!(l.mute && !l.solo && !l.hidden && !l.locked);

    let none = s.run_translated("track.set_flags".into(), track(&fx, bass, vec![]));
    match none {
        Err(VizError::Model { message }) => {
            let all = "`mute`, `solo`, `hidden` and `locked`";
            let flags = if OFFERED { all } else { "`mute` and `solo`" };
            assert_eq!(
                message,
                format!("track.set_flags: give at least one of {flags}")
            );
        }
        other => panic!("{other:?}"),
    }
}

/// The control channel's track rows say which tracks are hidden and locked.
#[test]
fn the_track_rows_have_hidden_and_locked() {
    use vizdaw_ffi::ControlResult;
    use vizdaw_ffi::control::result_json;
    let _g = serial();
    let (s, fx) = fixture();
    let flags = |lane: u64, name: &str| {
        let args = track(&fx, lane, vec![flag(name, true)]);
        s.run_translated("track.set_flags".into(), args).unwrap();
    };
    flags(fx.composers_midi, "hidden");
    flags(fx.own_midi, "locked");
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
    for l in v["lanes"].as_array().unwrap() {
        for (name, lane) in [("hidden", fx.composers_midi), ("locked", fx.own_midi)] {
            // Until the app offers them, only a track that is says so.
            let on = l["id"] == lane;
            let said = (on || OFFERED).then_some(on);
            assert_eq!(l.get(name).and_then(|v| v.as_bool()), said, "{name}: {l}");
        }
    }
}
