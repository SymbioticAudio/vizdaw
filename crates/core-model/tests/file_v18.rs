//! Format version 18 (looper plan Task 5): a looper's plug-in slot may hold
//! loops. A version-17 song opens unchanged.

use core_model::ModelError;
use core_model::command::{
    Command, LoopChange, LooperCmd, MixerCmd, NewLoop, NewMedia, RoutingCmd, SequenceCmd, apply,
};
use core_model::document::{Document, MediaOrigin};
use core_model::file::{VERSION, from_json, migrate_v17_to_v18, to_json};
use core_model::ids::{PluginInstanceId, SeqId, StripId};
use core_model::looper::LoopUnit;
use core_model::mixer::{Output, PluginFormat, PluginRef};
use serde_json::{Value, json};

fn run(d: &Document, c: Command) -> Document {
    apply(d, &c).unwrap().doc
}

/// A song with one sequence, whose master strip holds the built-in `id`.
fn with_insert(id: &str) -> Document {
    let d = run(
        &Document::new(),
        Command::Sequence(SequenceCmd::New { name: "S".into() }),
    );
    let strip = d.mixer().master();
    insert(&d, strip, id)
}

/// `d` with the built-in `id` on `strip`.
fn insert(d: &Document, strip: StripId, id: &str) -> Document {
    run(
        d,
        Command::Mixer(MixerCmd::AddInsert {
            strip,
            index: None,
            plugin: PluginRef {
                format: PluginFormat::Builtin,
                id: id.into(),
                name: "Looper".into(),
                vendor: "VizDAW".into(),
                version: "1".into(),
            },
        }),
    )
}

const SLOT: PluginInstanceId = PluginInstanceId(0);

/// Two layers in loop 1 (one undone, made at half speed and reversed), and
/// loop 2 set to 6 beats.
fn looper_song() -> Document {
    let mut d = with_insert("looper");
    for n in 1..=2 {
        d = run(
            &d,
            Command::Looper(LooperCmd::AddLayer {
                slot: SLOT,
                seq: SeqId(0),
                loop_: 0,
                media: NewMedia {
                    path: format!("Media/Loops/Loop {n}.caf"),
                    sample_rate: 44_100,
                    channels: 2,
                    length_frames: 88_163,
                    content_hash: format!("hash-{n}"),
                    name: format!("Loop {n}"),
                },
                row: NewLoop {
                    unit: LoopUnit::Bars,
                    count: 0,
                    beats: Some(4),
                    frames_exact: 88_163.265_306_122_45,
                    rate: 44_100.0,
                    bpm: 120.05,
                    beats_per_bar: 4,
                    offset_beats: 1.0 / 3.0,
                    on: true,
                    speed: n as f32,
                    reversed: n == 2,
                },
            }),
        );
    }
    d = run(
        &d,
        Command::Looper(LooperCmd::ShowLayers {
            slot: SLOT,
            loop_: 0,
            shown: 1,
        }),
    );
    run(
        &d,
        Command::Looper(LooperCmd::Set {
            slot: SLOT,
            loop_: 1,
            change: LoopChange::Length {
                unit: LoopUnit::Beats,
                count: 6,
            },
        }),
    )
}

fn json_of(d: &Document) -> Value {
    serde_json::from_str(&to_json(d).unwrap()).unwrap()
}

#[test]
fn this_build_writes_version_20() {
    assert_eq!(VERSION, 20);
}

#[test]
fn a_v17_song_opens_and_saves_with_only_the_version_changed() {
    let d = with_insert("looper");
    let now = to_json(&d).unwrap();
    let old = now.replace("\"version\": 20", "\"version\": 17");
    assert_ne!(old, now);
    let v: Value = serde_json::from_str(&old).unwrap();
    assert_eq!(migrate_v17_to_v18(v.clone()).unwrap(), v);
    let back = from_json(&old).unwrap();
    assert_eq!(back, d);
    // Every other byte is the same.
    assert_eq!(to_json(&back).unwrap(), now);
    let slot = &v["document"]["mixer"]["strips"][0]["inserts"][0];
    assert!(slot.get("looper").is_none());
}

#[test]
fn a_looper_song_round_trips() {
    let d = looper_song();
    let text = to_json(&d).unwrap();
    let back = from_json(&text).unwrap();
    assert_eq!(back, d);
    assert_eq!(to_json(&back).unwrap(), text);
    let v = json_of(&d);
    let l = &v["document"]["mixer"]["strips"][0]["inserts"][0]["looper"];
    assert_eq!(l["stop_at"], "now");
    assert_eq!(l["loops"][1]["unit"], "beats");
    assert_eq!(l["loops"][0]["layers"][1]["reversed"], true);
    assert_eq!(v["document"]["media"][0]["origin"], "looped");
    assert_eq!(
        back.media().values().next().unwrap().origin,
        MediaOrigin::Looped
    );
}

#[test]
fn bad_loops_are_refused_with_the_slot_named() {
    let good = json_of(&looper_song());
    type Change = fn(&mut Value);
    let bad: [(&str, Change); 30] = [
        // What a value that is not a number is written as.
        ("level NaN", |l| l["loops"][0]["level_db"] = Value::Null),
        ("tempo NaN", |l| l["loops"][0]["bpm"] = Value::Null),
        ("length NaN", |l| {
            l["loops"][0]["frames_exact"] = Value::Null
        }),
        ("offset NaN", |l| {
            l["loops"][0]["offset_beats"] = Value::Null
        }),
        ("rate NaN", |l| l["loops"][0]["rate"] = Value::Null),
        // Past what the level's type holds: infinite.
        ("level inf", |l| l["loops"][0]["level_db"] = json!(1e300)),
        ("empty loop's level", |l| {
            l["loops"][1]["level_db"] = Value::Null
        }),
        ("empty loop's offset", |l| {
            l["loops"][1]["offset_beats"] = Value::Null
        }),
        ("tempo 0", |l| l["loops"][0]["bpm"] = json!(0.0)),
        ("length 0", |l| l["loops"][0]["frames_exact"] = json!(0.0)),
        ("rate below 0", |l| l["loops"][0]["rate"] = json!(-1.0)),
        ("rate too low", |l| l["loops"][0]["rate"] = json!(7_999.0)),
        ("rate too high", |l| {
            l["loops"][0]["rate"] = json!(768_001.0)
        }),
        ("under a frame", |l| {
            l["loops"][0]["frames_exact"] = json!(0.9)
        }),
        ("over 40 minutes", |l| {
            l["loops"][0]["frames_exact"] = json!(44_100.0 * 2_400.0 + 1.0)
        }),
        ("too slow", |l| l["loops"][0]["bpm"] = json!(4.9)),
        ("too fast", |l| l["loops"][0]["bpm"] = json!(999.1)),
        ("too far on", |l| {
            l["loops"][0]["offset_beats"] = json!(1_000_001.0)
        }),
        ("too far back", |l| {
            l["loops"][0]["offset_beats"] = json!(-1_000_001.0)
        }),
        ("empty loop's rate", |l| l["loops"][1]["rate"] = json!(1.0)),
        ("no beats", |l| l["loops"][0]["beats"] = json!(0)),
        ("no beats in a bar", |l| {
            l["loops"][0]["beats_per_bar"] = json!(0)
        }),
        ("none shown", |l| l["loops"][0]["shown"] = json!(0)),
        ("too many shown", |l| l["loops"][0]["shown"] = json!(3)),
        ("129 layers", |l| {
            let one = l["loops"][0]["layers"][0].clone();
            l["loops"][0]["layers"] = Value::Array(vec![one; 129]);
        }),
        ("speed 1.5", |l| {
            l["loops"][0]["layers"][0]["speed"] = json!(1.5)
        }),
        ("speed 0", |l| {
            l["loops"][0]["layers"][0]["speed"] = json!(0.0)
        }),
        ("speed NaN", |l| {
            l["loops"][0]["layers"][0]["speed"] = Value::Null
        }),
        ("unknown media", |l| {
            l["loops"][0]["layers"][1]["media"] = json!(7)
        }),
        ("unknown sequence", |l| l["seq"] = json!(7)),
    ];
    let name = SLOT.to_string();
    let refused = |what: &str, v: &Value| match from_json(&v.to_string()) {
        Err(ModelError::Corrupt { problems }) => {
            assert!(
                problems.iter().any(|p| p.contains(&name)),
                "{what}: {problems:?}"
            );
        }
        other => panic!("{what}: {other:?}"),
    };
    for (what, change) in bad {
        let mut v = good.clone();
        change(&mut v["document"]["mixer"]["strips"][0]["inserts"][0]["looper"]);
        refused(what, &v);
    }
    // Loops on a slot that is no looper.
    let mut v = good.clone();
    v["document"]["mixer"]["strips"][0]["inserts"][0]["plugin"]["id"] = json!("reverb");
    refused("another plug-in", &v);
    // 128 layers are fine.
    let mut v = good.clone();
    let l = &mut v["document"]["mixer"]["strips"][0]["inserts"][0]["looper"]["loops"][0];
    l["layers"] = Value::Array(vec![l["layers"][0].clone(); 128]);
    assert!(from_json(&v.to_string()).is_ok());
}

#[test]
fn a_loop_at_the_bounds_opens() {
    let good = json_of(&looper_song());
    for (rate, frames, bpm, offset) in [
        (8_000.0, 1.0, 5.0, -1_000_000.0),
        (768_000.0, 768_000.0 * 600.0, 999.0, 1_000_000.0),
    ] {
        let mut v = good.clone();
        let l = &mut v["document"]["mixer"]["strips"][0]["inserts"][0]["looper"]["loops"][0];
        l["rate"] = json!(rate);
        l["frames_exact"] = json!(frames);
        l["bpm"] = json!(bpm);
        l["offset_beats"] = json!(offset);
        assert!(from_json(&v.to_string()).is_ok(), "{rate}");
    }
}

#[test]
fn an_empty_loop_opens_off_with_nothing_shown() {
    let d = looper_song();
    let mut v = json_of(&d);
    let l = &mut v["document"]["mixer"]["strips"][0]["inserts"][0]["looper"]["loops"][1];
    l["on"] = json!(true);
    l["shown"] = json!(3);
    assert_eq!(from_json(&v.to_string()).unwrap(), d);
}

#[test]
fn a_v21_song_is_refused_as_newer() {
    let mut v = json_of(&looper_song());
    v["version"] = json!(21);
    assert_eq!(
        from_json(&v.to_string()),
        Err(ModelError::NewerFormat { found: 21 })
    );
}

/// A looper on bus 1, "Voice", which bus 2, "Feeds", feeds; bus 3 is "Echo"
/// and strip 4 an output path. Each loop goes where `outputs` says.
fn routed_song(outputs: [Option<Output>; 2]) -> Document {
    let mut d = Document::new();
    for name in ["Voice", "Feeds", "Echo"] {
        let bus = MixerCmd::AddBus {
            name: name.into(),
            index: None,
        };
        d = run(&d, Command::Mixer(bus));
    }
    let feeds = MixerCmd::SetOutput {
        strip: StripId(2),
        output: Output::Bus(StripId(1)),
    };
    d = run(&d, Command::Mixer(feeds));
    let path = RoutingCmd::AddOutput {
        name: "Main".into(),
        reference: "bus:0".into(),
    };
    d = run(&d, Command::Routing(path));
    d = insert(&d, StripId(1), "looper");
    for (loop_, to) in (0..).zip(outputs) {
        for change in [LoopChange::Level(-1.0), LoopChange::Output(to)] {
            let set = LooperCmd::Set {
                slot: SLOT,
                loop_,
                change,
            };
            d = run(&d, Command::Looper(set));
        }
    }
    d
}

#[test]
fn a_loop_on_its_channel_writes_no_output() {
    // As saved before a loop could have an output.
    let old = include_str!("fixtures/v18/looper.json");
    let now = to_json(&looper_song()).unwrap();
    let now = now.replace("\"version\": 20", "\"version\": 18");
    assert_eq!(now, old.trim_end());
    assert_eq!(from_json(old).unwrap(), looper_song());
    // Both loops recorded.
    let mut v = json_of(&looper_song());
    let l = &mut v["document"]["mixer"]["strips"][0]["inserts"][0]["looper"]["loops"];
    l[1] = l[0].clone();
    let both = json_of(&from_json(&v.to_string()).unwrap());
    assert_eq!(both, v);
    let loops = &both["document"]["mixer"]["strips"][0]["inserts"][0]["looper"]["loops"];
    for l in loops.as_array().unwrap() {
        assert!(!l["layers"].as_array().unwrap().is_empty());
        assert!(l.get("output").is_none());
    }
}

#[test]
fn a_loops_output_round_trips() {
    let d = routed_song([Some(Output::Master), Some(Output::Bus(StripId(3)))]);
    let text = to_json(&d).unwrap();
    let back = from_json(&text).unwrap();
    assert_eq!(back, d);
    assert_eq!(to_json(&back).unwrap(), text);
    let v = json_of(&d);
    assert_eq!(v["version"], VERSION);
    let loops = &v["document"]["mixer"]["strips"][1]["inserts"][0]["looper"]["loops"];
    assert_eq!(loops[0]["output"], json!("master"));
    assert_eq!(loops[1]["output"], json!({ "bus": 3 }));
}

/// "Feeds" feeds the first looper's channel, not the second's.
#[test]
fn a_second_looper_may_go_to_what_feeds_the_first() {
    let d = routed_song([Some(Output::Master), None]);
    let d = insert(&d, StripId(3), "looper");
    let set = LooperCmd::Set {
        slot: PluginInstanceId(1),
        loop_: 0,
        change: LoopChange::Output(Some(Output::Bus(StripId(2)))),
    };
    let d = run(&d, Command::Looper(set));
    assert_eq!(from_json(&to_json(&d).unwrap()).unwrap(), d);
}

#[test]
fn a_bad_loop_output_is_refused_with_the_slot_named() {
    let on_voice = json_of(&routed_song([None; 2]));
    let on_master = json_of(&looper_song());
    let bus = |id: u64| json!({ "bus": id });
    for (what, song, strip, to) in [
        ("unknown bus", &on_voice, 1, bus(9)),
        ("no bus", &on_voice, 1, bus(4)),
        ("Master as a bus", &on_voice, 1, bus(0)),
        ("its own channel", &on_voice, 1, bus(1)),
        ("a bus that feeds it", &on_voice, 1, bus(2)),
        ("on Master, to Master", &on_master, 0, json!("master")),
        ("on Master, to a bus", &on_master, 0, bus(1)),
    ] {
        for i in 0..2 {
            let mut v = song.clone();
            let slot = &mut v["document"]["mixer"]["strips"][strip]["inserts"][0];
            slot["looper"]["loops"][i]["output"] = to.clone();
            match from_json(&v.to_string()) {
                Err(ModelError::Corrupt { problems }) => assert!(
                    problems.iter().any(|p| p.contains(&SLOT.to_string())),
                    "{what}: {problems:?}"
                ),
                other => panic!("{what}: {other:?}"),
            }
        }
    }
    let mut v = on_voice.clone();
    let slot = &mut v["document"]["mixer"]["strips"][1]["inserts"][0];
    slot["looper"]["loops"][0]["output"] = bus(2);
    let Err(ModelError::Corrupt { problems }) = from_json(&v.to_string()) else {
        panic!("a circle opened");
    };
    let circle =
        format!("strip1/{SLOT}: strip1 cannot route to strip2: it feeds the looper's channel");
    assert!(problems.contains(&circle), "{problems:?}");
}
