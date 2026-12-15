//! The lane inputs and the destinations of the gap slice (Task 13,
//! cluster A, H10), run through the translator table
//! (`Session::run_translated`) on the fixture song: each does what it
//! says, and hostile input is a `Model` error that changes nothing.

use serde_json::Value;
use std::sync::{Arc, Mutex, MutexGuard};
use vizdaw_ffi::co_producer_fixture::{self, Fixture, flag, int, text};
use vizdaw_ffi::control::ControlArg;
use vizdaw_ffi::{Session, VizError};

static SERIAL: Mutex<()> = Mutex::new(());

/// One test at a time; offline, with the fake synth's MIDI port listed
/// (so a new destination may play it); the test plug-ins in the catalog.
struct Serial(#[allow(dead_code)] MutexGuard<'static, ()>);

impl Drop for Serial {
    fn drop(&mut self) {
        vizdaw_ffi::host::set_fake_synth(None);
    }
}

fn serial() -> Serial {
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    vizdaw_ffi::host::force_offline();
    vizdaw_ffi::host::set_offline_rate(48_000.0);
    vizdaw_ffi::host::set_fake_synth(Some(0.0));
    vizdaw_ffi::catalog::add_test_bundle(&test_plugins::bundle()).unwrap();
    Serial(g)
}

fn fixture() -> (Arc<Session>, Fixture) {
    co_producer_fixture::build().expect("the fixture song")
}

fn track(fx: &Fixture, lane: u64, more: Vec<ControlArg>) -> Vec<ControlArg> {
    let mut a = vec![int("seq", fx.seq), int("lane", lane)];
    a.extend(more);
    a
}

fn doc(s: &Session) -> Value {
    serde_json::from_str(&s.debug_document_json()).unwrap()
}

/// The first object in `v` that has `key` and whose `id` is `id`.
fn find(v: &Value, key: &str, id: u64) -> Option<Value> {
    match v {
        Value::Object(m) => {
            if m.contains_key(key) && m.get("id").and_then(Value::as_u64) == Some(id) {
                return Some(v.clone());
            }
            m.values().find_map(|c| find(c, key, id))
        }
        Value::Array(a) => a.iter().find_map(|c| find(c, key, id)),
        _ => None,
    }
}

fn lane_json(s: &Session, lane: u64) -> Value {
    find(&doc(s), "takes", lane).expect("the lane")
}

fn dest_json(s: &Session, dest: u64) -> Value {
    find(&doc(s), "kind", dest).expect("the destination")
}

/// Runs `id`; the undo step's label.
fn run(s: &Session, id: &str, args: Vec<ControlArg>) -> Option<String> {
    s.run_translated(id.into(), args)
        .unwrap_or_else(|e| panic!("{id}: {e:?}"))
        .undo_label
}

#[test]
fn lane_inputs_do_what_they_say() {
    let _g = serial();
    let (s, fx) = fixture();

    let label = run(
        &s,
        "lane.set_input",
        track(
            &fx,
            fx.own_audio,
            vec![
                text("kind", "audio"),
                int("channel", 2),
                flag("stereo", true),
            ],
        ),
    );
    assert_eq!(label.as_deref(), Some("Set Track Input"));
    let input = &lane_json(&s, fx.own_audio)["input"];
    assert_eq!(input["audio"]["channels"], serde_json::json!({"stereo": 1}));
    run(
        &s,
        "lane.set_input",
        track(
            &fx,
            fx.own_midi,
            vec![
                text("kind", "midi"),
                text("port", "Keys"),
                int("midi_channel", 3),
            ],
        ),
    );
    let input = &lane_json(&s, fx.own_midi)["input"]["midi"];
    assert_eq!(
        (&input["port"], &input["channel"]),
        (&"Keys".into(), &2.into())
    );
    run(
        &s,
        "lane.set_input",
        track(&fx, fx.own_midi, vec![text("kind", "none")]),
    );
    assert!(lane_json(&s, fx.own_midi)["input"].is_null());
    // A synth's return, the way Track Synth records it.
    run(
        &s,
        "lane.set_input",
        track(
            &fx,
            fx.own_audio,
            vec![text("kind", "audio"), int("return_of", fx.ext_dest)],
        ),
    );
    let input = &lane_json(&s, fx.own_audio)["input"]["audio"];
    assert_eq!(input["return_of"], fx.ext_dest);

    let label = run(
        &s,
        "lane.set_monitor",
        track(&fx, fx.own_audio, vec![text("mode", "off")]),
    );
    assert_eq!(label.as_deref(), Some("Set Track Monitor"));
    assert_eq!(lane_json(&s, fx.own_audio)["monitor"], "off");

    let chain = r#"[{"kind": {"transpose": {"semitones": 12}}}]"#;
    run(
        &s,
        "lane.set_input_fx",
        track(&fx, fx.own_midi, vec![text("chain", chain)]),
    );
    assert_eq!(
        lane_json(&s, fx.own_midi)["input_fx"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    run(
        &s,
        "lane.set_input_fx",
        track(&fx, fx.own_midi, vec![text("chain", "[]")]),
    );
    assert!(
        lane_json(&s, fx.own_midi)["input_fx"]
            .as_array()
            .is_none_or(Vec::is_empty)
    );

    run(
        &s,
        "lane.set_mpe",
        track(
            &fx,
            fx.own_midi,
            vec![
                text("zone", "upper"),
                int("members", 8),
                int("bend_range", 24),
            ],
        ),
    );
    let mpe = &lane_json(&s, fx.own_midi)["mpe"];
    assert_eq!(mpe["zone"], "upper");
    assert_eq!(
        (&mpe["members"], &mpe["bend_range"]),
        (&8.into(), &24.into())
    );
    run(
        &s,
        "lane.set_mpe",
        track(&fx, fx.own_midi, vec![text("zone", "off")]),
    );
    assert!(lane_json(&s, fx.own_midi)["mpe"].is_null());
}

#[test]
fn track_synth_sets_up_the_return_track() {
    let _g = serial();
    let (s, fx) = fixture();
    let before = s.lanes(fx.seq).unwrap().len();
    run(
        &s,
        "lane.track_synth",
        track(
            &fx,
            fx.own_synth_midi,
            vec![int("channel", 3), flag("stereo", true)],
        ),
    );
    let lanes = s.lanes(fx.seq).unwrap();
    assert_eq!(lanes.len(), before + 1, "an audio track was added");
    let json = doc(&s);
    let ret = lanes
        .iter()
        .map(|l| lane_json_in(&json, l.id))
        .find(|l| l["input"]["audio"]["return_of"] == fx.ext_dest)
        .expect("a track records the synth's return");
    assert_eq!(
        ret["input"]["audio"]["channels"],
        serde_json::json!({"stereo": 2})
    );
}

fn lane_json_in(doc: &Value, lane: u64) -> Value {
    find(doc, "takes", lane).expect("the lane")
}

#[test]
fn destinations_do_what_they_say() {
    let _g = serial();
    let (s, fx) = fixture();
    let ext = || int("dest", fx.ext_dest);

    run(
        &s,
        "destination.set_return_latency",
        vec![ext(), text("ms", "12.5")],
    );
    assert_eq!(dest_json(&s, fx.ext_dest)["return_latency_ms"], 12.5);

    run(
        &s,
        "destination.set_midi_mix",
        vec![ext(), int("volume", 90), flag("mute", true)],
    );
    let d = dest_json(&s, fx.ext_dest);
    assert_eq!(d["midi_mix"]["volume"], 90);
    assert_eq!(d["midi_mix"]["mute"], true);
    assert!(d["midi_mix"]["pan"].is_null(), "pan stays unset: {d}");
    // Absent keeps, null unsets.
    run(
        &s,
        "destination.set_midi_mix",
        vec![
            ext(),
            text("volume", core_control::registry::NULL_TEXT),
            int("pan", 40),
        ],
    );
    let d = dest_json(&s, fx.ext_dest);
    assert!(d["midi_mix"]["volume"].is_null(), "{d}");
    assert_eq!(d["midi_mix"]["pan"], 40);
    assert_eq!(d["midi_mix"]["mute"], true);

    run(
        &s,
        "destination.set_mpe",
        vec![ext(), text("zone", "lower"), int("members", 4)],
    );
    assert_eq!(dest_json(&s, fx.ext_dest)["mpe"]["members"], 4);
    run(&s, "destination.set_mpe", vec![ext(), text("zone", "off")]);
    assert!(dest_json(&s, fx.ext_dest)["mpe"].is_null());

    let port = core_engine::offline::FAKE_SYNTH_PORT;
    let label = run(
        &s,
        "destination.edit_midi",
        vec![
            ext(),
            text("name", "  Hardware Lead "),
            text("port", port),
            int("channel", 3),
        ],
    );
    // A rename and a channel change are one step, as the editor has it.
    assert_eq!(label.as_deref(), Some("Edit Destination"));
    s.undo().unwrap();
    let d = s
        .destinations()
        .unwrap()
        .into_iter()
        .find(|d| d.id == fx.ext_dest)
        .unwrap();
    assert_eq!((d.name.as_str(), d.channel), ("Hardware Synth", Some(0)));
    s.redo().unwrap();
    let d = s
        .destinations()
        .unwrap()
        .into_iter()
        .find(|d| d.id == fx.ext_dest)
        .unwrap();
    assert_eq!((d.name.as_str(), d.channel), ("Hardware Lead", Some(2)));

    let before = s.destinations().unwrap().len();
    run(
        &s,
        "destination.add_midi",
        vec![text("name", "Second Synth"), text("port", port)],
    );
    let all = s.destinations().unwrap();
    assert_eq!(all.len(), before + 1);
    let new = all.iter().find(|d| d.name == "Second Synth").unwrap();
    assert!(new.external && new.channel == Some(0), "default channel 1");
    assert!(new.id > fx.ext_dest);
}

/// One input effect; nine are one over the model's eight.
const NINE: &str = r#"{"kind": {"transpose": {"semitones": 1}}}"#;

#[test]
fn routing_commands_refuse_hostile_input() {
    let _g = serial();
    let (s, fx) = fixture();
    let before = s.debug_document_json();
    let port = core_engine::offline::FAKE_SYNTH_PORT;
    let ext = || int("dest", fx.ext_dest);
    let on = |lane: u64, more: Vec<ControlArg>| track(&fx, lane, more);
    let cases: Vec<(&str, Vec<ControlArg>, &str)> = vec![
        (
            "lane.set_input",
            vec![
                int("seq", 999),
                int("lane", fx.own_audio),
                text("kind", "none"),
            ],
            "seq",
        ),
        (
            "lane.set_input",
            vec![int("seq", fx.seq), int("lane", 999), text("kind", "none")],
            "lane",
        ),
        (
            "lane.set_input",
            on(fx.own_audio, vec![text("kind", "tape")]),
            "kind",
        ),
        (
            "lane.set_input",
            on(
                fx.own_audio,
                vec![text("kind", "audio"), int("channel", 300)],
            ),
            "channel",
        ),
        (
            "lane.set_input",
            on(
                fx.own_audio,
                vec![text("kind", "audio"), text("port", "Keys")],
            ),
            "port",
        ),
        (
            "lane.set_input",
            on(
                fx.own_midi,
                vec![text("kind", "midi"), flag("stereo", true)],
            ),
            "stereo",
        ),
        (
            "lane.set_input",
            on(fx.own_midi, vec![text("kind", "none"), int("channel", 1)]),
            "channel",
        ),
        (
            "lane.set_input",
            on(
                fx.own_audio,
                vec![text("kind", "audio"), int("return_of", fx.synth_dest)],
            ),
            "return_of",
        ),
        (
            "lane.set_input",
            on(
                fx.own_audio,
                vec![text("kind", "audio"), int("return_of", 999)],
            ),
            "return_of",
        ),
        (
            "lane.set_monitor",
            on(fx.own_audio, vec![text("mode", "loud")]),
            "mode",
        ),
        (
            "lane.set_monitor",
            vec![int("seq", fx.seq), int("lane", 999), text("mode", "off")],
            "lane",
        ),
        (
            "lane.set_input_fx",
            on(fx.own_midi, vec![text("chain", "not json")]),
            "chain",
        ),
        (
            "lane.set_input_fx",
            on(
                fx.own_midi,
                vec![text(
                    "chain",
                    r#"[{"kind": {"transpose": {"semitones": 99}}}]"#,
                )],
            ),
            "chain",
        ),
        (
            "lane.set_input_fx",
            on(
                fx.own_midi,
                vec![text("chain", &format!("[{}]", [NINE; 9].join(",")))],
            ),
            "chain",
        ),
        (
            "lane.set_input_fx",
            vec![
                int("seq", 999),
                int("lane", fx.own_midi),
                text("chain", "[]"),
            ],
            "seq",
        ),
        (
            "lane.set_mpe",
            on(fx.own_midi, vec![text("zone", "middle")]),
            "zone",
        ),
        (
            "lane.set_mpe",
            on(fx.own_midi, vec![text("zone", "off"), int("members", 4)]),
            "members",
        ),
        (
            "lane.set_mpe",
            on(
                fx.own_midi,
                vec![text("zone", "lower"), int("bend_range", 97)],
            ),
            "bend_range",
        ),
        (
            "lane.set_mpe",
            vec![int("seq", fx.seq), int("lane", 999), text("zone", "off")],
            "lane",
        ),
        (
            "lane.track_synth",
            on(fx.composers_audio, vec![]),
            "external MIDI destination",
        ),
        (
            "lane.track_synth",
            on(fx.own_midi, vec![]),
            "external MIDI destination",
        ),
        (
            "lane.track_synth",
            on(fx.own_synth_midi, vec![int("channel", 257)]),
            "channel",
        ),
        (
            "lane.track_synth",
            vec![int("seq", fx.seq), int("lane", 999)],
            "lane",
        ),
        (
            "destination.set_return_latency",
            vec![int("dest", 999), text("ms", "10")],
            "dest",
        ),
        (
            "destination.set_return_latency",
            vec![int("dest", fx.synth_dest), text("ms", "10")],
            "not an external MIDI destination",
        ),
        (
            "destination.set_return_latency",
            vec![ext(), text("ms", "501")],
            "ms",
        ),
        (
            "destination.set_return_latency",
            vec![ext(), text("ms", "-1")],
            "ms",
        ),
        (
            "destination.set_return_latency",
            vec![ext(), text("ms", "fast")],
            "ms",
        ),
        ("destination.set_midi_mix", vec![ext()], "at least one"),
        (
            "destination.set_midi_mix",
            vec![ext(), int("volume", 128)],
            "volume",
        ),
        (
            "destination.set_midi_mix",
            vec![ext(), text("pan", "left")],
            "pan",
        ),
        (
            "destination.set_midi_mix",
            vec![int("dest", fx.synth_dest), flag("mute", true)],
            "not an external MIDI destination",
        ),
        (
            "destination.set_midi_mix",
            vec![int("dest", 999), flag("mute", true)],
            "dest",
        ),
        (
            "destination.set_mpe",
            vec![int("dest", 999), text("zone", "off")],
            "dest",
        ),
        (
            "destination.set_mpe",
            vec![ext(), text("zone", "lower"), int("members", 16)],
            "members",
        ),
        (
            "destination.set_mpe",
            vec![ext(), text("zone", "off"), int("bend_range", 2)],
            "bend_range",
        ),
        (
            "destination.edit_midi",
            vec![
                int("dest", 999),
                text("name", "X"),
                text("port", port),
                int("channel", 1),
            ],
            "dest",
        ),
        (
            "destination.edit_midi",
            vec![
                int("dest", fx.synth_dest),
                text("name", "X"),
                text("port", port),
                int("channel", 1),
            ],
            "not an external MIDI destination",
        ),
        (
            "destination.edit_midi",
            vec![
                ext(),
                text("name", "  "),
                text("port", port),
                int("channel", 1),
            ],
            "name",
        ),
        (
            "destination.edit_midi",
            vec![
                ext(),
                text("name", "X"),
                text("port", "No Such Port"),
                int("channel", 1),
            ],
            "port",
        ),
        (
            "destination.edit_midi",
            vec![
                ext(),
                text("name", "X"),
                text("port", port),
                int("channel", 17),
            ],
            "channel",
        ),
        (
            "destination.add_midi",
            vec![text("name", " "), text("port", port)],
            "name",
        ),
        (
            "destination.add_midi",
            vec![text("name", "X"), text("port", "No Such Port")],
            "port",
        ),
        (
            "destination.add_midi",
            vec![text("name", "X"), text("port", "bad\nport")],
            "port",
        ),
        (
            "destination.add_midi",
            vec![text("name", "X"), text("port", port), int("channel", 0)],
            "channel",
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
