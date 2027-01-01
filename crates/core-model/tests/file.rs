use core_model::ModelError;
use core_model::command::{
    AudioCmd, Command, CrossfadeLength, EventCmd, MediaCmd, RoutingCmd, SequenceCmd, SettingsCmd,
    apply,
};
use core_model::document::{DestKind, Document, MediaOrigin};
use core_model::event::{EventBody, EventSpec, FadeShape};
use core_model::file::{
    FORMAT, Migration, VERSION, autosave, from_json, list_autosaves, load, migrate_v1_to_v2,
    migrate_v2_to_v3, migrate_v3_to_v4, migrate_v5_to_v6, migrate_v6_to_v7, migrate_v7_to_v8,
    migrate_v8_to_v9, migrate_v9_to_v10, migrate_v12_to_v13, migrate_v13_to_v14,
    migrate_v14_to_v15, migrate_v15_to_v16, migrate_v16_to_v17, migrate_v17_to_v18,
    migrate_v18_to_v19, migrate_v19_to_v20, run_migrations, save, to_json,
};
use core_model::format::{AudioFormat, BitDepth};
use core_model::history::Timestamp;
use core_model::ids::{DestId, LaneId, MediaId, OutputPathId, PluginInstanceId, SeqId, StripId};
use core_model::mixer::{Output, PluginFormat, PluginRef, StripKind};
use core_model::query::{flatten, seq_length};
use core_model::rules::MAX_TICKS;
use core_model::selection::ViewFilter;
use core_model::sequence::LoopRange;
use core_model::time::{PPQ, Tick};
use serde_json::{Value, json};
use std::path::PathBuf;

/// A fresh, empty directory under the system temp dir.
fn temp_package(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let p = std::env::temp_dir().join(format!(
        "vizdaw-test-{tag}-{}-{nanos}.vizdaw",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&p);
    p
}

fn fixture(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/v1")
        .join(format!("{name}.json"));
    std::fs::read_to_string(path).unwrap()
}

fn small_doc() -> Document {
    let d = apply(
        &Document::new(),
        &Command::Sequence(SequenceCmd::New { name: "S".into() }),
    )
    .unwrap()
    .doc;
    apply(
        &d,
        &Command::Event(EventCmd::Insert {
            seq: SeqId(0),
            lane: LaneId(0),
            events: vec![EventSpec::new(Tick(0), EventBody::note(60, 1, Tick(PPQ)))],
        }),
    )
    .unwrap()
    .doc
}

/// `d` as an older build saved it and this build opens it: the version-16
/// step groups its loose MIDI into regions (MIDI regions plan Task 2).
fn grouped(d: &Document) -> Document {
    let mut v: Value = serde_json::from_str(&to_json(d).unwrap()).unwrap();
    v["version"] = json!(15);
    from_json(&v.to_string()).unwrap()
}

#[test]
fn save_then_load_is_identical_and_leaves_no_temp_file() {
    let pkg = temp_package("save");
    let d = small_doc();
    save(&d, &pkg).unwrap();
    assert!(pkg.join("Media").is_dir());
    assert!(pkg.join("Autosave").is_dir());
    assert!(!pkg.join("project.json.tmp").exists());
    assert_eq!(load(&pkg).unwrap(), d);
    // Saving again replaces the file atomically.
    let d2 = apply(
        &d,
        &Command::Sequence(SequenceCmd::Rename {
            seq: SeqId(0),
            name: "T".into(),
        }),
    )
    .unwrap()
    .doc;
    save(&d2, &pkg).unwrap();
    assert_eq!(load(&pkg).unwrap(), d2);
    std::fs::remove_dir_all(&pkg).unwrap();
}

#[test]
fn top_level_fields_and_newer_version() {
    let text = to_json(&small_doc()).unwrap();
    let mut v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["format"], FORMAT);
    assert_eq!(v["version"], VERSION);
    v["version"] = json!(VERSION + 1);
    assert_eq!(
        from_json(&v.to_string()),
        Err(ModelError::NewerFormat { found: VERSION + 1 })
    );
    v["version"] = json!(0);
    assert!(matches!(
        from_json(&v.to_string()),
        Err(ModelError::Corrupt { .. })
    ));
    v["version"] = json!(VERSION);
    v["format"] = json!("something-else");
    assert!(matches!(
        from_json(&v.to_string()),
        Err(ModelError::Corrupt { .. })
    ));
    assert!(matches!(
        from_json("not json"),
        Err(ModelError::Corrupt { .. })
    ));
}

#[test]
fn unknown_fields_are_rejected_at_every_level() {
    let text = to_json(&small_doc()).unwrap();
    for pointer in [
        "",
        "/document",
        "/document/mixer",
        "/document/mixer/strips/0",
        "/document/sequences/0",
        "/document/sequences/0/lanes/0/takes/0/events/0/body",
    ] {
        let mut v: Value = serde_json::from_str(&text).unwrap();
        v.pointer_mut(pointer)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("extra".into(), json!(1));
        assert!(
            matches!(from_json(&v.to_string()), Err(ModelError::Corrupt { .. })),
            "{pointer}"
        );
    }
}

#[test]
fn loading_reports_every_integrity_problem() {
    let text = to_json(&small_doc()).unwrap();
    let mut v: Value = serde_json::from_str(&text).unwrap();
    let ev = v
        .pointer_mut("/document/sequences/0/lanes/0/takes/0/events/0")
        .unwrap();
    ev["body"]["pitch"] = json!(130);
    ev["dest"] = json!(42);
    v["document"]["sequences"][0]["meter"]["entries"]
        .as_array_mut()
        .unwrap()
        .push(json!({"tick": 100, "meter": {"num": 3, "den": 4}, "key": {"sharps": 0, "minor": false}}));
    match from_json(&v.to_string()) {
        Err(ModelError::Corrupt { problems }) => {
            assert_eq!(problems.len(), 2, "{problems:?}");
            assert!(problems.iter().any(|p| p.contains("barline")));
            assert!(problems.iter().any(|p| p.contains("dest42")));
        }
        other => panic!("expected Corrupt, got {other:?}"),
    }
}

#[test]
fn migrations_run_step_by_step() {
    fn add_a(mut v: Value) -> core_model::Result<Value> {
        v["a"] = json!(true);
        Ok(v)
    }
    fn add_b(mut v: Value) -> core_model::Result<Value> {
        assert_eq!(v["version"], 2);
        v["b"] = json!(true);
        Ok(v)
    }
    let steps: &[Migration] = &[add_a, add_b];
    let out = run_migrations(json!({"version": 1}), 1, 3, 1, steps).unwrap();
    assert_eq!(out, json!({"version": 3, "a": true, "b": true}));
    let out = run_migrations(json!({"version": 2}), 2, 3, 1, steps).unwrap();
    assert_eq!(out, json!({"version": 3, "b": true}));
    assert!(run_migrations(json!({}), 1, 4, 1, steps).is_err());
    assert!(run_migrations(json!({}), 0, 3, 1, steps).is_err());
}

#[test]
fn autosave_keeps_the_newest_n() {
    let pkg = temp_package("autosave");
    let d = apply(
        &small_doc(),
        &Command::Settings(SettingsCmd::SetAutosaveKeep { keep: 3 }),
    )
    .unwrap()
    .doc;
    for ms in [5_u64, 1, 4, 2, 3] {
        autosave(&d, &pkg, Timestamp(ms * 1000)).unwrap();
    }
    let names: Vec<String> = list_autosaves(&pkg)
        .unwrap()
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        names,
        vec![
            "project-00000000000000005000.json",
            "project-00000000000000004000.json",
            "project-00000000000000003000.json"
        ]
    );
    // Same timestamp twice does not overwrite.
    let p = autosave(&d, &pkg, Timestamp(5000)).unwrap();
    assert!(p.ends_with("project-00000000000000005001.json"));
    assert_eq!(from_json(&std::fs::read_to_string(&p).unwrap()).unwrap(), d);
    std::fs::remove_dir_all(&pkg).unwrap();
}

/// A readable summary of a fixture: lengths and the flattened first sequence.
fn summary(d: &Document) -> Value {
    let lengths: Vec<Value> = d
        .sequences()
        .values()
        .map(|s| json!([s.name, seq_length(d, s.id).unwrap().0]))
        .collect();
    let first = *d.sequences().keys().next().unwrap();
    let events: Vec<String> = flatten(d, first, None, &ViewFilter::default())
        .unwrap()
        .map(|r| {
            let what = match &r.body {
                EventBody::Note { pitch, .. } => format!("note {pitch}"),
                other => format!("{:?}", other.kind()),
            };
            format!(
                "{} {} dest={:?} gc={:?} out={:?}",
                r.tick.0,
                what,
                r.dest.map(|x| x.0),
                r.group_channel,
                r.audio_out.map(|x| x.0)
            )
        })
        .collect();
    json!({ "lengths": lengths, "flattened": events })
}

fn golden(name: &str) {
    let text = fixture(name);
    // Version-1 input: loading migrates it.
    let d = from_json(&text).unwrap();
    let now = to_json(&d).unwrap();
    assert!(now.contains(&format!("\"version\": {VERSION}")), "{name}");
    // Canonical: a current-version file re-serializes byte for byte.
    assert_eq!(to_json(&from_json(&now).unwrap()).unwrap(), now, "{name}");
    // Workspace builds with GPUI unify serde_json's `preserve_order` on, so sort
    // keys to keep the snapshot independent of that feature.
    insta::with_settings!({ sort_maps => true }, {
        insta::assert_json_snapshot!(name, summary(&d));
    });
}

#[test]
fn golden_minimal() {
    golden("minimal");
}

#[test]
fn golden_nested_references() {
    golden("nested_references");
}

#[test]
fn golden_mixed_lanes() {
    golden("mixed_lanes");
}

#[test]
fn golden_drum_lane() {
    golden("drum_lane");
}

/// Insert a bogus field into every object matching `pick`, return whether any changed.
fn poison(v: &mut Value, pick: &dyn Fn(&serde_json::Map<String, Value>) -> bool) -> bool {
    let mut hit = false;
    match v {
        Value::Object(m) => {
            if pick(m) {
                m.insert("bogus".into(), json!(1));
                hit = true;
            }
            for c in m.values_mut() {
                hit |= poison(c, pick);
            }
        }
        Value::Array(a) => {
            for c in a {
                hit |= poison(c, pick);
            }
        }
        _ => {}
    }
    hit
}

#[test]
fn unknown_fields_inside_persisted_enums_are_rejected() {
    use core_model::modify::{Modify, ModifyTemplate, Quantize, Transpose};
    use core_model::rule::Rule;
    use core_model::rule::SelectMode;
    use core_model::sequence::{GeneratorParams, SeqKind};
    let d = small_doc();
    let d = apply(
        &d,
        &Command::Sequence(SequenceCmd::SetKind {
            seq: SeqId(0),
            kind: SeqKind::Generated {
                generator: GeneratorParams {
                    generator: "g".into(),
                    params: Default::default(),
                },
            },
        }),
    )
    .unwrap()
    .doc;
    let t = ModifyTemplate {
        rule: Some(Rule::Not(Box::new(Rule::TimeRange {
            start: Tick(0),
            end: Tick(10),
        }))),
        mode: SelectMode::Select,
        modify: Some(Modify::Quantize(Quantize::Grid {
            grid: Tick(PPQ),
            strength: 100,
        })),
        to_copy: false,
    };
    let d = apply(
        &d,
        &Command::Settings(SettingsCmd::SetTemplate {
            name: "T".into(),
            template: Some(t),
        }),
    )
    .unwrap()
    .doc;
    let t2 = ModifyTemplate {
        rule: None,
        mode: SelectMode::Add,
        modify: Some(Modify::Transpose(Transpose::Interval { semitones: 1 })),
        to_copy: false,
    };
    let d = apply(
        &d,
        &Command::Settings(SettingsCmd::SetTemplate {
            name: "U".into(),
            template: Some(t2),
        }),
    )
    .unwrap()
    .doc;
    let base: Value = serde_json::from_str(&to_json(&d).unwrap()).unwrap();
    assert!(from_json(&serde_json::to_string(&base).unwrap()).is_ok());
    type Pick = Box<dyn Fn(&serde_json::Map<String, Value>) -> bool>;
    let picks: Vec<(&str, Pick)> = vec![
        (
            "generated",
            Box::new(|m| m.get("generator").is_some_and(Value::is_object)),
        ),
        (
            "rule",
            Box::new(|m| m.contains_key("start") && m.contains_key("end")),
        ),
        (
            "quantize",
            Box::new(|m| m.contains_key("grid") && m.contains_key("strength")),
        ),
        ("transpose", Box::new(|m| m.contains_key("semitones"))),
    ];
    for (name, pick) in picks {
        let mut v = base.clone();
        assert!(poison(&mut v, &*pick), "{name}: nothing matched");
        assert!(
            from_json(&serde_json::to_string(&v).unwrap()).is_err(),
            "{name}: bogus field accepted"
        );
    }
    // An unknown strip colour (plan 7b Ruling 12) is corrupt.
    let mut v = base.clone();
    v["document"]["mixer"]["strips"][0]["colour"] = json!("neon");
    assert!(
        matches!(
            from_json(&serde_json::to_string(&v).unwrap()),
            Err(ModelError::Corrupt { .. })
        ),
        "neon colour accepted"
    );
}

#[test]
fn v1_plugin_instruments_migrate_to_slots_and_strips() {
    let d = from_json(&fixture("mixed_lanes")).unwrap();
    let DestKind::PluginInstrument { slot } = &d.instruments().get(&DestId(0)).unwrap().kind else {
        panic!("dest0 is not a plugin instrument");
    };
    assert_eq!(slot.id, PluginInstanceId(0));
    assert_eq!(slot.plugin, PluginRef::from_legacy("au:piano"));
    assert_eq!(slot.plugin.format, PluginFormat::Au);
    assert!(slot.params.is_empty() && slot.state.is_none() && !slot.bypass);
    let strips: Vec<(StripId, StripKind, String)> = d
        .mixer()
        .strips()
        .values()
        .map(|s| (s.id, s.kind, s.name.clone()))
        .collect();
    assert_eq!(
        strips,
        vec![
            (StripId(0), StripKind::Master, "Master".to_string()),
            (
                StripId(1),
                StripKind::Instrument(DestId(0)),
                "Piano".to_string()
            ),
            (
                StripId(2),
                StripKind::AudioPath(OutputPathId(0)),
                "Main".to_string()
            ),
        ]
    );
    assert!(
        d.mixer()
            .strips()
            .values()
            .all(|s| s.output == Output::Master)
    );
    assert_eq!((d.counters().strip, d.counters().plugin), (3, 1));
    let v: Value = serde_json::from_str(&to_json(&d).unwrap()).unwrap();
    assert_eq!(v["version"], VERSION);
    assert_eq!(
        v["document"]["instruments"][0]["kind"]["plugin_instrument"]["slot"]["plugin"]["format"],
        "au"
    );

    // drum_lane: dest0 is an external endpoint, dest1 the plugin "clap:perc".
    let d = from_json(&fixture("drum_lane")).unwrap();
    assert_eq!(
        d.mixer().find_kind(StripKind::Instrument(DestId(1))),
        Some(StripId(1))
    );
    assert_eq!(d.mixer().find_kind(StripKind::BuiltinSynth), None);
    assert_eq!(
        d.plugin_slot(PluginInstanceId(0)).unwrap().plugin.id,
        "clap:perc"
    );
}

/// `(fade in, fade out)` frames of every region of `d`.
fn region_fades(d: &Document) -> Vec<(u64, u64)> {
    d.all_events()
        .filter_map(|(_, e)| match e.body {
            EventBody::AudioRegion {
                fade_in, fade_out, ..
            } => Some((fade_in.length_frames, fade_out.length_frames)),
            _ => None,
        })
        .collect()
}

#[test]
fn version_2_projects_migrate_to_version_3() {
    let d = from_json(&fixture("mixed_lanes")).unwrap();
    assert_eq!(
        d.settings().format,
        AudioFormat {
            sample_rate: 48_000,
            depth: BitDepth::Int24
        }
    );
    let m = d.media().values().next().unwrap();
    assert_eq!(m.name, "vox");
    assert_eq!(
        m.origin,
        MediaOrigin::Imported {
            original_name: "vox.wav".into()
        }
    );
    // 960 ticks at 120 BPM = 1/16 beat = 31.25 ms = 1500 frames at 48 kHz.
    assert_eq!(region_fades(&d), vec![(1500, 0)]);
    let text = to_json(&d).unwrap();
    assert!(text.contains(&format!("\"version\": {VERSION}")));
    assert!(text.contains("\"length_frames\": 1500"));
    assert!(text.contains("\"depth\": \"int24\""));
}

/// A version-2 `minimal` project whose media pool has items at `rates`.
fn v2_with_media(rates: &[u64]) -> Value {
    let mut v = migrate_v1_to_v2(serde_json::from_str(&fixture("minimal")).unwrap()).unwrap();
    v["document"]["media"] = Value::Array(
        rates
            .iter()
            .enumerate()
            .map(|(i, r)| {
                json!({ "id": i, "path": format!("Media/m{i}.wav"), "sample_rate": r,
                        "channels": 2, "length_frames": 10, "content_hash": null })
            })
            .collect(),
    );
    v
}

#[test]
fn the_migrated_rate_is_the_most_common_allowed_media_rate() {
    let rate = |rates: &[u64]| {
        migrate_v2_to_v3(v2_with_media(rates)).unwrap()["document"]["settings"]["format"]
            ["sample_rate"]
            .as_u64()
            .unwrap()
    };
    assert_eq!(rate(&[]), 48_000);
    assert_eq!(rate(&[44_100, 48_000, 44_100]), 44_100);
    // A tie goes to the first item's rate.
    assert_eq!(rate(&[96_000, 44_100]), 96_000);
    // The most common rate is not an allowed project rate.
    assert_eq!(rate(&[22_050, 22_050, 44_100]), 48_000);
}

#[test]
fn migrated_fades_are_clamped_to_the_region() {
    let mut v: Value = serde_json::from_str(&fixture("mixed_lanes")).unwrap();
    // The region is 48 000 frames (1 s, two beats at 120 BPM).
    let body = &mut v["document"]["sequences"][0]["lanes"][0]["takes"][0]["events"][2]["body"];
    assert_eq!(body["type"], "audio_region");
    body["fade_in"]["length"] = json!(2 * PPQ);
    body["fade_out"]["length"] = json!(3 * PPQ);
    let d = from_json(&v.to_string()).unwrap();
    assert_eq!(region_fades(&d), vec![(48_000, 0)]);
}

#[test]
fn a_project_format_must_use_an_allowed_rate() {
    let mut v: Value = serde_json::from_str(&to_json(&small_doc()).unwrap()).unwrap();
    v["document"]["settings"]["format"]["sample_rate"] = json!(22_050);
    match from_json(&v.to_string()) {
        Err(ModelError::Corrupt { problems }) => {
            assert!(
                problems.iter().any(|p| p.contains("settings.format")),
                "{problems:?}"
            )
        }
        other => panic!("expected Corrupt, got {other:?}"),
    }
}

#[test]
fn new_documents_default_to_48k_24_bit() {
    assert_eq!(Document::new().settings().format, AudioFormat::DEFAULT);
    assert_eq!(
        AudioFormat::DEFAULT,
        AudioFormat {
            sample_rate: 48_000,
            depth: BitDepth::Int24
        }
    );
    assert_eq!(AudioFormat::DEFAULT.label(), "48 kHz, 24-bit");
    assert_eq!(
        AudioFormat {
            sample_rate: 44_100,
            depth: BitDepth::Float32
        }
        .label(),
        "44.1 kHz, 32-bit float"
    );
    assert_eq!(
        AudioFormat::RATES,
        [44_100, 48_000, 88_200, 96_000, 176_400, 192_000]
    );
}

/// Plan 7b Ruling 7: an EQ slot saves and loads; an empty one is not
/// written, so a strip without one looks as before.
#[test]
fn an_eq_slot_round_trips_and_an_empty_one_is_not_written() {
    use core_model::command::MixerCmd;
    let d = small_doc();
    let m = d.mixer().master();
    let text = to_json(&d).unwrap();
    let v: Value = serde_json::from_str(&text).unwrap();
    let strip = &v["document"]["mixer"]["strips"][0];
    assert!(strip.is_object() && strip.get("eq").is_none(), "{strip}");
    let d = apply(
        &d,
        &Command::Mixer(MixerCmd::SetEq {
            strip: m,
            plugin: Some(PluginRef::from_legacy("clap:eq")),
        }),
    )
    .unwrap()
    .doc;
    let text = to_json(&d).unwrap();
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        v["document"]["mixer"]["strips"][0]["eq"]["plugin"]["id"],
        "clap:eq"
    );
    assert_eq!(from_json(&text).unwrap(), d);
    let pkg = temp_package("eq");
    save(&d, &pkg).unwrap();
    assert_eq!(load(&pkg).unwrap(), d);
    std::fs::remove_dir_all(&pkg).unwrap();
}

/// Ruling 8: a version-3 project loads (its strips have no EQ and no
/// colour) and saves as version 4.
#[test]
fn version_3_projects_migrate_to_version_4() {
    const { assert!(VERSION >= 4) };
    let d = small_doc();
    let mut v: Value = serde_json::from_str(&to_json(&d).unwrap()).unwrap();
    v["version"] = json!(3);
    let back = from_json(&serde_json::to_string(&v).unwrap()).unwrap();
    assert!(
        back.mixer()
            .strips()
            .values()
            .all(|s| s.eq.is_none() && s.colour.is_none())
    );
    assert_eq!(back, grouped(&d));
    assert!(
        to_json(&back)
            .unwrap()
            .contains(&format!("\"version\": {VERSION}"))
    );
    // The step itself is the identity.
    assert_eq!(migrate_v3_to_v4(v.clone()).unwrap(), v);
}

/// C-1, Ruling 12: a strip colour round-trips by its snake_case name; no
/// colour is not written.
#[test]
fn a_strip_colour_round_trips_and_none_is_not_written() {
    use core_model::command::MixerCmd;
    use core_model::mixer::Swatch;
    let d = small_doc();
    let m = d.mixer().master();
    let v: Value = serde_json::from_str(&to_json(&d).unwrap()).unwrap();
    assert!(v["document"]["mixer"]["strips"][0].get("colour").is_none());
    let d = apply(
        &d,
        &Command::Mixer(MixerCmd::SetColour {
            strip: m,
            colour: Some(Swatch::Red),
        }),
    )
    .unwrap()
    .doc;
    let text = to_json(&d).unwrap();
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["document"]["mixer"]["strips"][0]["colour"], "red");
    assert_eq!(from_json(&text).unwrap(), d);
}

/// Plan 5g-1b: a version-5 project migrates to version 6 unchanged (a
/// destination without a MIDI mix has the default one).
#[test]
fn version_5_projects_migrate_to_version_6() {
    assert_eq!(VERSION, 20);
    let d = small_doc();
    let mut v: Value = serde_json::from_str(&to_json(&d).unwrap()).unwrap();
    v["version"] = json!(5);
    let back = from_json(&serde_json::to_string(&v).unwrap()).unwrap();
    assert_eq!(back, grouped(&d));
    assert!(
        to_json(&back)
            .unwrap()
            .contains(&format!("\"version\": {VERSION}"))
    );
    assert_eq!(migrate_v5_to_v6(v.clone()).unwrap(), v);
}

/// Plan 5g-2 (P3): a version-6 project migrates to version 7 unchanged (a
/// lane or destination without MPE has none).
#[test]
fn version_6_projects_migrate_to_version_7() {
    assert_eq!(VERSION, 20);
    let d = small_doc();
    let mut v: Value = serde_json::from_str(&to_json(&d).unwrap()).unwrap();
    v["version"] = json!(6);
    let back = from_json(&serde_json::to_string(&v).unwrap()).unwrap();
    assert_eq!(back, grouped(&d));
    assert!(
        to_json(&back)
            .unwrap()
            .contains(&format!("\"version\": {VERSION}"))
    );
    assert_eq!(migrate_v6_to_v7(v.clone()).unwrap(), v);
}

/// Plan 6a (Task 1): a version-7 project migrates to version 8 unchanged
/// (settings without song info or a project ID have neither; regions
/// without a name have none).
#[test]
fn version_7_projects_migrate_to_version_8() {
    assert_eq!(VERSION, 20);
    let d = small_doc();
    let mut v: Value = serde_json::from_str(&to_json(&d).unwrap()).unwrap();
    v["version"] = json!(7);
    let back = from_json(&serde_json::to_string(&v).unwrap()).unwrap();
    assert_eq!(back, grouped(&d));
    assert!(
        to_json(&back)
            .unwrap()
            .contains(&format!("\"version\": {VERSION}"))
    );
    assert_eq!(migrate_v7_to_v8(v.clone()).unwrap(), v);
}

/// Plan 6a (Task 1): a damaged project ID, song-info field or region name
/// fails to load as Corrupt, naming the field.
#[test]
fn damaged_v8_fields_are_corrupt() {
    let d = small_doc();
    let v: Value = serde_json::from_str(&to_json(&d).unwrap()).unwrap();
    let problems = |v: &Value| match from_json(&v.to_string()) {
        Err(ModelError::Corrupt { problems }) => problems,
        other => panic!("expected Corrupt, got {other:?}"),
    };
    let mut bad = v.clone();
    bad["document"]["settings"]["project_id"] = json!("xyz");
    assert!(problems(&bad).iter().any(|p| p.contains("project_id")));
    let mut bad = v.clone();
    bad["document"]["settings"]["info"] = json!({"title": "a\u{7}b"});
    assert!(problems(&bad).iter().any(|p| p.contains("info.title")));
    // A region name that is empty after trimming is corrupt; a real one loads.
    let with_region = apply(
        &d,
        &Command::Media(MediaCmd::Add {
            path: "Media/a.caf".into(),
            sample_rate: 48_000,
            channels: 2,
            length_frames: 48_000,
            content_hash: None,
            name: None,
            origin: None,
        }),
    )
    .and_then(|a| {
        apply(
            &a.doc,
            &Command::Audio(AudioCmd::Insert {
                seq: SeqId(0),
                lane: LaneId(0),
                tick: Tick(0),
                media: MediaId(0),
                source_offset: 0,
                length: 4800,
                gain_db: 0.0,
                fade_in: Default::default(),
                fade_out: Default::default(),
            }),
        )
    })
    .unwrap()
    .doc;
    fn name_regions(v: &mut Value, name: &Value) {
        match v {
            Value::Object(m) => {
                if m.get("type") == Some(&json!("audio_region")) {
                    m.insert("name".into(), name.clone());
                }
                m.values_mut().for_each(|c| name_regions(c, name));
            }
            Value::Array(a) => a.iter_mut().for_each(|c| name_regions(c, name)),
            _ => {}
        }
    }
    let rv: Value = serde_json::from_str(&to_json(&with_region).unwrap()).unwrap();
    let mut bad = rv.clone();
    name_regions(&mut bad, &json!(""));
    assert!(problems(&bad).iter().any(|p| p.contains("region.name")));
    let mut ok = rv.clone();
    name_regions(&mut ok, &json!("Lead vox"));
    assert!(from_json(&ok.to_string()).is_ok());
    // A well-formed ID and info load.
    let mut ok = v.clone();
    ok["document"]["settings"]["project_id"] = json!("0a1b2c3d-0000-4000-8000-00000000000a");
    ok["document"]["settings"]["info"] = json!({"title": "Song"});
    assert!(from_json(&ok.to_string()).is_ok());
}

/// Plan 5g-1b: a MIDI mix out of range, or on a destination that is not
/// external, fails to load as Corrupt, naming the field.
#[test]
fn a_damaged_midi_mix_is_corrupt() {
    let add = |d: &Document, name: &str, kind: DestKind| {
        apply(
            d,
            &Command::Routing(RoutingCmd::AddDestination {
                name: name.into(),
                kind,
                default_patch: None,
            }),
        )
        .unwrap()
        .doc
    };
    let d = add(
        &Document::new(),
        "Juno",
        DestKind::MidiEndpoint {
            endpoint_ref: "Juno".into(),
            group: 0,
            channel: 0,
        },
    );
    let d = add(&d, "Pad", DestKind::plugin("au:pad"));
    let v: Value = serde_json::from_str(&to_json(&d).unwrap()).unwrap();
    let problems = |v: &Value| match from_json(&v.to_string()) {
        Err(ModelError::Corrupt { problems }) => problems,
        other => panic!("expected Corrupt, got {other:?}"),
    };
    let dests = |v: &mut Value| v["document"]["instruments"].as_array().is_some();
    assert!(dests(&mut v.clone()), "instruments is an array");

    let mut juno = v.clone();
    juno["document"]["instruments"][0]["midi_mix"] = json!({"volume": 200});
    assert!(problems(&juno).iter().any(|p| p.contains("midi_volume")));
    let mut juno = v.clone();
    juno["document"]["instruments"][0]["midi_mix"] = json!({"pan": 200});
    assert!(problems(&juno).iter().any(|p| p.contains("midi_pan")));

    let mut pad = v.clone();
    pad["document"]["instruments"][1]["midi_mix"] = json!({"volume": 200});
    assert!(problems(&pad).iter().any(|p| p.contains("midi_mix")));
    // An in-range mix on the external destination loads.
    let mut ok = v.clone();
    ok["document"]["instruments"][0]["midi_mix"] = json!({"volume": 90, "mute": true});
    assert!(from_json(&ok.to_string()).is_ok());
}

/// An overlapping pair of regions: B (event 2) starts inside A (event 1);
/// the note is event 0.
fn overlapping_doc() -> Document {
    let mut d = apply(
        &small_doc(),
        &Command::Media(MediaCmd::Add {
            path: "Media/a.caf".into(),
            sample_rate: 48_000,
            channels: 2,
            length_frames: 192_000,
            content_hash: None,
            name: None,
            origin: None,
        }),
    )
    .unwrap()
    .doc;
    for (tick, offset) in [(0, 0), (1920, 4800)] {
        d = apply(
            &d,
            &Command::Audio(AudioCmd::Insert {
                seq: SeqId(0),
                lane: LaneId(0),
                tick: Tick(tick),
                media: MediaId(0),
                source_offset: offset,
                length: 4800,
                gain_db: 0.0,
                fade_in: Default::default(),
                fade_out: Default::default(),
            }),
        )
        .unwrap()
        .doc;
    }
    d
}

/// Plan 6c (Task 1): a version-8 project with overlapping regions loads
/// unchanged, with no implicit crossfade, and saves as the current version with no
/// `crossfade` key.
#[test]
fn version_8_projects_migrate_to_version_9() {
    assert_eq!(VERSION, 20);
    let d = overlapping_doc();
    let text = to_json(&d).unwrap();
    assert!(text.contains(&format!("\"version\": {VERSION}")));
    assert!(!text.contains("crossfade"));
    let mut v: Value = serde_json::from_str(&text).unwrap();
    v["version"] = json!(8);
    let back = from_json(&serde_json::to_string(&v).unwrap()).unwrap();
    assert_eq!(back, grouped(&d));
    for (_, ev) in back.all_events() {
        if let EventBody::AudioRegion { crossfade, .. } = &ev.body {
            assert!(!crossfade);
        }
    }
    let saved = to_json(&back).unwrap();
    assert!(saved.contains(&format!("\"version\": {VERSION}")));
    assert!(!saved.contains("crossfade"));
    assert_eq!(migrate_v8_to_v9(v.clone()).unwrap(), v);
}

/// Plan 6c (Task 1): the flag is written once, on the later region, and
/// loads back equal.
#[test]
fn crossfade_survives_save_and_load() {
    let d = apply(
        &overlapping_doc(),
        // The later audio region: after the note (0), its MIDI region
        // (1) and the first audio region (2).
        &Command::Audio(AudioCmd::Crossfade {
            event: core_model::ids::EventId(3),
            length: CrossfadeLength::Frames(1200),
            shape: FadeShape::SCurve,
        }),
    )
    .unwrap()
    .doc;
    let text = to_json(&d).unwrap();
    assert_eq!(text.matches("\"crossfade\": true").count(), 1);
    assert_eq!(text.matches("crossfade").count(), 1);
    assert_eq!(from_json(&text).unwrap(), d);
}

/// A song where Co-Producer made a track, a bus with an insert, and a send
/// from the hand track's strip to it (plan 8b Task 2, Ruling 1).
fn marked_doc() -> Document {
    use core_model::command::{LaneCmd, MixerCmd};
    use core_model::history::History;
    use core_model::mixer::AuxSend;
    let d = small_doc();
    let d = apply(
        &d,
        &Command::Routing(RoutingCmd::AddOutput {
            name: "Audio 1".into(),
            reference: "audio:1-2".into(),
        }),
    )
    .unwrap()
    .doc;
    let hand = *d.mixer().order().iter().next().unwrap();
    let mut h = History::new(d);
    h.begin_request("help").unwrap();
    h.set_acting(true).unwrap();
    let f = ViewFilter::default();
    h.execute(
        &Command::Lane(LaneCmd::Add {
            seq: SeqId(0),
            name: "Bass".into(),
            index: None,
        }),
        &f,
    )
    .unwrap();
    let r = h
        .execute(
            &Command::Mixer(MixerCmd::AddBus {
                name: "Drums".into(),
                index: None,
            }),
            &f,
        )
        .unwrap();
    let bus = r
        .created
        .iter()
        .find_map(|i| match i {
            core_model::ids::AnyId::Strip(s) => Some(*s),
            _ => None,
        })
        .unwrap();
    h.execute(
        &Command::Mixer(MixerCmd::AddSend {
            strip: hand,
            send: AuxSend::new(bus),
        }),
        &f,
    )
    .unwrap();
    h.execute(
        &Command::Mixer(MixerCmd::AddInsert {
            strip: bus,
            index: None,
            plugin: PluginRef::from_legacy("au:comp"),
        }),
        &f,
    )
    .unwrap();
    h.doc().clone()
}

#[test]
fn marks_round_trip_and_version_10() {
    assert_eq!(VERSION, 20);
    let d = marked_doc();
    let text = to_json(&d).unwrap();
    assert!(text.contains("\"version\": 20"));
    let v: Value = serde_json::from_str(&text).unwrap();
    let lanes = v["document"]["sequences"][0]["lanes"].as_array().unwrap();
    assert_eq!(lanes[0].get("co_producer"), None);
    assert_eq!(lanes[1]["co_producer"], true);
    assert_eq!(from_json(&text).unwrap(), d);
    let pkg = temp_package("marks");
    save(&d, &pkg).unwrap();
    assert_eq!(load(&pkg).unwrap(), d);
    std::fs::remove_dir_all(&pkg).unwrap();
    // Every kind of mark is written.
    let n = text.matches("\"co_producer\": true").count();
    assert_eq!(n, 4, "lane, bus, send and insert: {text}");

    // A version-9 file loads, with no marks; it is unchanged by the step.
    let plain = small_doc();
    let mut v9: Value = serde_json::from_str(&to_json(&plain).unwrap()).unwrap();
    v9["version"] = json!(9);
    assert_eq!(migrate_v9_to_v10(v9.clone()).unwrap(), v9);
    let back = from_json(&serde_json::to_string(&v9).unwrap()).unwrap();
    assert_eq!(back, grouped(&plain));
    assert!(!to_json(&back).unwrap().contains("co_producer"));

    // An unmarked document's JSON has no `co_producer` key.
    assert!(!to_json(&plain).unwrap().contains("co_producer"));

    // A newer file is refused as before.
    let mut v14: Value = serde_json::from_str(&text).unwrap();
    v14["version"] = json!(21);
    assert!(matches!(
        from_json(&v14.to_string()),
        Err(ModelError::NewerFormat { found: 21 })
    ));
}

// ---- Slice s88 Task 8: the loop range and format version 13 ----

/// The demo song as format 12 wrote it (the repo's `fixtures/demo.vizdaw`
/// before the bump).
fn v12_demo() -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v12/demo.json");
    std::fs::read_to_string(path).unwrap()
}

/// `text` parsed, with its `version` taken out.
fn without_version(text: &str) -> Value {
    let mut v: Value = serde_json::from_str(text).unwrap();
    v.as_object_mut().unwrap().remove("version").unwrap();
    v
}

fn set_loop(d: &Document, seq: SeqId, range: Option<LoopRange>) -> Document {
    apply(
        d,
        &Command::Sequence(SequenceCmd::SetLoopRange { seq, range }),
    )
    .unwrap()
    .doc
}

#[test]
fn a_version_12_song_loads_unchanged_and_saves_without_a_loop_range() {
    assert_eq!(VERSION, 20);
    let text = v12_demo();
    let v12: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v12["version"], json!(12));
    // The step changes nothing.
    assert_eq!(migrate_v12_to_v13(v12.clone()).unwrap(), v12);
    let d = from_json(&text).unwrap();
    assert_eq!(d.sequences().len(), 3);
    assert!(d.sequences().values().all(|s| s.loop_range.is_none()));
    // Saved by this build: version 13, no `loop_range`, and otherwise the
    // very file format 12 wrote.
    let saved = to_json(&d).unwrap();
    assert_eq!(without_version(&saved)["format"], json!(FORMAT));
    let v13: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(v13["version"], json!(20));
    assert!(!saved.contains("loop_range"), "{saved}");
    // Version 14 writes tempo shapes where version 12 wrote ramp flags,
    // version 16 groups the loose MIDI into regions, and versions 17
    // (built-in plug-ins), 18 (looper), 19 (patterns) and 20 (hide
    // and lock) change nothing.
    let steps = migrate_v13_to_v14(without_version(&text))
        .and_then(migrate_v14_to_v15)
        .and_then(migrate_v15_to_v16)
        .and_then(migrate_v16_to_v17)
        .and_then(migrate_v17_to_v18)
        .and_then(migrate_v18_to_v19)
        .and_then(migrate_v19_to_v20)
        .unwrap();
    assert_eq!(without_version(&saved), steps);
    // And it loads back the same in this build, from a package too.
    assert_eq!(from_json(&saved).unwrap(), d);
    let pkg = temp_package("v12");
    std::fs::create_dir_all(&pkg).unwrap();
    std::fs::write(pkg.join("project.json"), &text).unwrap();
    assert_eq!(load(&pkg).unwrap(), d);
    save(&d, &pkg).unwrap();
    assert_eq!(load(&pkg).unwrap(), d);
    std::fs::remove_dir_all(&pkg).unwrap();
}

#[test]
fn a_loop_range_round_trips() {
    let d = from_json(&v12_demo()).unwrap();
    let song = d
        .sequences()
        .values()
        .find(|s| s.name == "Song")
        .unwrap()
        .id;
    let range = LoopRange {
        start: Tick(2 * 4 * PPQ),
        end: Tick(4 * 4 * PPQ),
    };
    let d = set_loop(&d, song, Some(range));
    let text = to_json(&d).unwrap();
    let back = from_json(&text).unwrap();
    assert_eq!(back, d);
    assert_eq!(back.sequence(song).unwrap().loop_range, Some(range));
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["version"], json!(20));
    for s in v["document"]["sequences"].as_array().unwrap() {
        if s["id"] == json!(song.0) {
            assert_eq!(
                s["loop_range"],
                json!({ "start": 2 * 4 * PPQ, "end": 4 * 4 * PPQ })
            );
        } else {
            assert_eq!(s.get("loop_range"), None, "{s}");
        }
    }
    // Through a package as well.
    let pkg = temp_package("loop");
    save(&d, &pkg).unwrap();
    assert_eq!(load(&pkg).unwrap(), d);
    std::fs::remove_dir_all(&pkg).unwrap();
    // Cleared, the key goes again.
    let cleared = set_loop(&d, song, None);
    assert!(!to_json(&cleared).unwrap().contains("loop_range"));
    // A build that knows format 20 refuses 21 with its message.
    let mut v14 = v.clone();
    v14["version"] = json!(21);
    let refused = from_json(&v14.to_string());
    assert_eq!(refused, Err(ModelError::NewerFormat { found: 21 }));
    assert!(refused.unwrap_err().to_string().contains("newer"));
}

#[test]
fn a_file_with_a_bad_loop_range_is_refused() {
    let d = set_loop(
        &small_doc(),
        SeqId(0),
        Some(LoopRange {
            start: Tick(PPQ),
            end: Tick(2 * PPQ),
        }),
    );
    let text = to_json(&d).unwrap();
    for (start, end) in [(PPQ, PPQ), (2 * PPQ, PPQ), (-PPQ, PPQ), (0, MAX_TICKS + 1)] {
        let mut v: Value = serde_json::from_str(&text).unwrap();
        v["document"]["sequences"][0]["loop_range"] = json!({ "start": start, "end": end });
        match from_json(&v.to_string()) {
            Err(ModelError::Corrupt { problems }) => {
                assert_eq!(problems.len(), 1, "{problems:?}");
                assert!(problems[0].contains("loop_range"), "{problems:?}");
            }
            other => panic!("{start}..{end}: expected Corrupt, got {other:?}"),
        }
    }
    // An unknown field inside the range is refused too.
    let mut v: Value = serde_json::from_str(&text).unwrap();
    v["document"]["sequences"][0]["loop_range"]["bars"] = json!(2);
    assert!(matches!(
        from_json(&v.to_string()),
        Err(ModelError::Corrupt { .. })
    ));
}

/// Task 9 fix round 1: a file whose loop is shorter than a 32nd note loads
/// as `Corrupt`, its problem the sentence the edit is refused with.
#[test]
fn a_file_with_a_too_short_loop_range_is_refused() {
    use core_model::sequence::{LOOP_TOO_SHORT, MIN_LOOP_TICKS};
    let d = set_loop(
        &small_doc(),
        SeqId(0),
        Some(LoopRange {
            start: Tick(PPQ),
            end: Tick(2 * PPQ),
        }),
    );
    let text = to_json(&d).unwrap();
    let mut v: Value = serde_json::from_str(&text).unwrap();
    v["document"]["sequences"][0]["loop_range"] =
        json!({ "start": PPQ, "end": PPQ + MIN_LOOP_TICKS - 1 });
    match from_json(&v.to_string()) {
        Err(ModelError::Corrupt { problems }) => {
            assert_eq!(problems.len(), 1, "{problems:?}");
            assert!(problems[0].contains(LOOP_TOO_SHORT), "{problems:?}");
        }
        other => panic!("expected Corrupt, got {other:?}"),
    }
    v["document"]["sequences"][0]["loop_range"] =
        json!({ "start": PPQ, "end": PPQ + MIN_LOOP_TICKS });
    assert_eq!(
        from_json(&v.to_string())
            .unwrap()
            .sequence(SeqId(0))
            .unwrap()
            .loop_range,
        Some(LoopRange {
            start: Tick(PPQ),
            end: Tick(PPQ + MIN_LOOP_TICKS),
        })
    );
}

/// Windows: a save replaces the project file through the write-through
/// move (`core_fsafe::rename_replace`), twice in a row, and leaves no temp
/// file; a save into a folder that is gone is an I/O error and makes
/// nothing. No test can show the move survives a power cut: that is a
/// lab check.
#[cfg(windows)]
#[test]
fn a_windows_save_replaces_the_file_through_the_write_through_move() {
    use core_model::file::write_atomic;
    let dir = temp_package("windows-replace");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("project.json");
    std::fs::write(&path, b"old").unwrap();
    write_atomic(&path, b"first").unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"first");
    write_atomic(&path, b"second").unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"second");
    assert!(!dir.join("project.json.tmp").exists());
    let gone = dir.join("gone").join("project.json");
    let e = write_atomic(&gone, b"x").unwrap_err();
    assert!(matches!(e, ModelError::Io(_)), "{e:?}");
    assert!(!gone.exists());
    let _ = std::fs::remove_dir_all(&dir);
}
