//! Format version 17 (built-in plug-in suite Task 3): a slot may hold one
//! of VizDAW's own effects, written `"format": "builtin"`. A version-16
//! song opens unchanged.

use core_model::ModelError;
use core_model::command::{Command, MixerCmd, apply};
use core_model::document::Document;
use core_model::file::{VERSION, from_json, migrate_v16_to_v17, to_json};
use core_model::ids::PluginInstanceId;
use core_model::mixer::{ParamId, PluginFormat, PluginRef};
use serde_json::{Value, json};

fn builtin(id: &str, name: &str) -> PluginRef {
    PluginRef {
        format: PluginFormat::Builtin,
        id: id.into(),
        name: name.into(),
        vendor: "VizDAW".into(),
        version: "1".into(),
    }
}

fn run(d: &Document, c: Command) -> Document {
    apply(d, &c).unwrap().doc
}

/// A song whose master strip holds `plugin` as its one insert, and that
/// slot's id.
fn with_insert(plugin: PluginRef) -> (Document, PluginInstanceId) {
    let d = Document::new();
    let master = d.mixer().master();
    let d = run(
        &d,
        Command::Mixer(MixerCmd::AddInsert {
            strip: master,
            index: None,
            plugin,
        }),
    );
    let slot = d.mixer().strip(master).unwrap().inserts[0].id;
    (d, slot)
}

#[test]
fn this_build_writes_version_17() {
    assert_eq!(VERSION, 17);
}

#[test]
fn a_v16_song_opens_and_saves_as_v17_unchanged() {
    let (d, _) = with_insert(PluginRef {
        format: PluginFormat::Clap,
        id: "com.example.gain".into(),
        name: "Gain".into(),
        vendor: "Example".into(),
        version: "1.0".into(),
    });
    let mut v: Value = serde_json::from_str(&to_json(&d).unwrap()).unwrap();
    v["version"] = json!(16);
    // The step changes nothing.
    assert_eq!(migrate_v16_to_v17(v.clone()).unwrap(), v);
    let back = from_json(&v.to_string()).unwrap();
    assert_eq!(back, d);
    let saved: Value = serde_json::from_str(&to_json(&back).unwrap()).unwrap();
    assert_eq!(saved["version"], json!(17));
    assert_eq!(saved["document"], v["document"]);
}

#[test]
fn a_builtin_slot_round_trips() {
    let (d, slot) = with_insert(builtin("reverb", "Reverb"));
    let d = run(
        &d,
        Command::Mixer(MixerCmd::SetPluginParams {
            slot,
            params: vec![(ParamId(2), 100.0)],
        }),
    );
    let text = to_json(&d).unwrap();
    assert!(text.contains("\"format\": \"builtin\""), "{text}");
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["version"], json!(17));
    let back = from_json(&text).unwrap();
    assert_eq!(back, d);
    let master = back.mixer().master();
    let s = &back.mixer().strip(master).unwrap().inserts[0];
    assert_eq!(s.plugin, builtin("reverb", "Reverb"));
    assert_eq!(s.params.get(&ParamId(2)), Some(&100.0));
}

#[test]
fn an_unknown_builtin_id_loads() {
    // The model does not validate unit ids: a unit added by a later build
    // loads (the host makes it a placeholder).
    let (d, _) = with_insert(builtin("tape-echo", "Tape Echo"));
    let text = to_json(&d).unwrap();
    assert_eq!(from_json(&text).unwrap(), d);
}

#[test]
fn a_v18_song_is_refused_as_newer() {
    let (d, _) = with_insert(builtin("reverb", "Reverb"));
    let mut v: Value = serde_json::from_str(&to_json(&d).unwrap()).unwrap();
    v["version"] = json!(18);
    assert_eq!(
        from_json(&v.to_string()),
        Err(ModelError::NewerFormat { found: 18 })
    );
}
