//! The plug-ins Co-Producer may use (plan 8d Task 3, Ruling 3): references
//! resolve by the Plugin Manager's rules, and every naming of Multi-Q
//! resolves to the bundled CLAP; the list offers only usable plug-ins,
//! built-ins first; a slot's parameters answer for this song only; and
//! `state.get mixer` names each slot's plug-in and each strip's output.
//! The catalog holds only the test plug-ins (and, where a test says so,
//! made-up AU entries that never load); Multi-Q is the fake set by
//! `bundled::debug_set_multiq`. Offline only.

use core_host::PluginKind;
use core_host::bundled::{MULTIQ_AU_ID, MULTIQ_CLAP_ID};
use core_host::catalog::{Catalog, CatalogEntry, ScanStatus, Source};
use core_model::mixer::{PluginFormat, PluginRef};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use vizdaw_ffi::bundled::{self, debug_clear_multiq, debug_set_multiq};
use vizdaw_ffi::catalog::PluginKindTag;
use vizdaw_ffi::control::{ControlResult, result_json};
use vizdaw_ffi::host::{force_offline, reset_host};
use vizdaw_ffi::mixer_chores::{plugin_ref_text, resolve_plugin};
use vizdaw_ffi::{
    CoProducerParamsRow, CoProducerPluginRow, ParamRow, PluginFormatTag, PluginRefRow, Session,
    StripKindRow, TrackKindRow, VizError, co_producer_plugins, set_default_eq, set_new_channel_eq,
};

static SERIAL: Mutex<()> = Mutex::new(());

const GAIN_ID: &str = "vizdaw.test.gain";

/// One test at a time; offline; a catalog holding only the test plug-ins,
/// all enabled; the fake Multi-Q; new channels get it as their EQ.
fn serial() -> MutexGuard<'static, ()> {
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    force_offline();
    vizdaw_ffi::host::set_offline_rate(48_000.0);
    reset_host();
    vizdaw_ffi::catalog::with(|c| *c = Catalog::new());
    vizdaw_ffi::catalog::add_test_bundle(&test_plugins::bundle()).unwrap();
    set_new_channel_eq(true);
    // Plugin-suite Task 9: Multi-Q is an ordinary choice now (no choice is
    // Channel EQ); these tests choose it, as their default was.
    set_default_eq(Some(vizdaw_ffi::DefaultEqRow {
        format: PluginFormatTag::Clap,
        id: MULTIQ_CLAP_ID.into(),
        name: "Multi-Q".into(),
    }));
    debug_clear_multiq();
    debug_set_multiq(Some(mq()));
    g
}

fn mq() -> PluginRef {
    PluginRef {
        format: PluginFormat::Clap,
        id: MULTIQ_CLAP_ID.into(),
        name: "Multi-Q".into(),
        vendor: String::new(),
        version: "0.10.9".into(),
    }
}

fn enable(id: &str, on: bool) {
    vizdaw_ffi::catalog::with(|c| c.set_enabled(PluginFormat::Clap, id, on));
}

fn catalog_ref(format: PluginFormat, id: &str) -> PluginRef {
    vizdaw_ffi::catalog::with(|c| c.preferred(format, id).unwrap().plugin.clone())
}

/// Records a made-up AU entry (never loaded) with `status`.
fn fake_au(id: &str, name: &str, kind: Option<PluginKind>, status: ScanStatus) {
    let src = Source {
        format: PluginFormat::Au,
        path: PathBuf::from(format!("au:{id}")),
        version: "1.0.0".into(),
        mtime: 0,
    };
    let entry = CatalogEntry {
        source: src.clone(),
        plugin: PluginRef {
            format: PluginFormat::Au,
            id: id.into(),
            name: name.into(),
            vendor: "Maker".into(),
            version: "1.0.0".into(),
        },
        kind,
        info: None,
        status,
    };
    vizdaw_ffi::catalog::with(|c| c.record(&src, vec![entry]));
}

fn refusal(r: Result<PluginRef, VizError>) -> String {
    match r {
        Err(VizError::Model { message }) => message,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn kind_of(tag: PluginKindTag) -> PluginKind {
    match tag {
        PluginKindTag::Instrument => PluginKind::Instrument,
        PluginKindTag::Effect => PluginKind::Effect,
    }
}

/// The built-in effects' references, in the list's order (plugin-suite
/// Task 7: they come first).
fn builtins() -> Vec<String> {
    core_host::builtin::units()
        .iter()
        .map(|d| format!("builtin:{}", d.id))
        .collect()
}

fn refs(rows: &[CoProducerPluginRow]) -> Vec<&str> {
    rows.iter().map(|r| r.plugin.as_str()).collect()
}

#[test]
fn plugins_resolve_by_the_plugin_managers_rules() {
    let _g = serial();
    let gain = catalog_ref(PluginFormat::Clap, GAIN_ID);
    assert_eq!(
        resolve_plugin("clap:vizdaw.test.gain", PluginKind::Effect).unwrap(),
        gain
    );
    assert_eq!(
        refusal(resolve_plugin(
            "clap:vizdaw.test.gain",
            PluginKind::Instrument
        )),
        "Test Gain is an effect, not an instrument."
    );

    let synth = catalog_ref(PluginFormat::Clap, "vizdaw.test.synth4");
    assert_eq!(
        refusal(resolve_plugin(
            "clap:vizdaw.test.synth4",
            PluginKind::Effect
        )),
        format!("{} is an instrument, not an effect.", synth.name)
    );
    assert_eq!(
        resolve_plugin("clap:vizdaw.test.synth4", PluginKind::Instrument).unwrap(),
        synth
    );

    enable(GAIN_ID, false);
    assert_eq!(
        refusal(resolve_plugin("clap:vizdaw.test.gain", PluginKind::Effect)),
        "Test Gain is turned off in the Plugin Manager."
    );
    enable(GAIN_ID, true);
    assert!(resolve_plugin("clap:vizdaw.test.gain", PluginKind::Effect).is_ok());

    assert_eq!(
        refusal(resolve_plugin("clap:vizdaw.test.none", PluginKind::Effect)),
        "No installed plug-in is clap:vizdaw.test.none."
    );
    // The CLAP and AU forms are not interchangeable.
    assert_eq!(
        refusal(resolve_plugin("au:vizdaw.test.gain", PluginKind::Effect)),
        "No installed plug-in is au:vizdaw.test.gain."
    );
    for odd in ["", "clap:", "gain", "CLAP:vizdaw.test.gain", "\0"] {
        assert!(resolve_plugin(odd, PluginKind::Effect).is_err(), "{odd:?}");
    }
    let long = format!("clap:{}", "x".repeat(70_000));
    let m = refusal(resolve_plugin(&long, PluginKind::Effect));
    assert!(m.chars().count() < 200, "{}", m.len());

    // A name with a bidi mark shows through `shown_name`.
    fake_au(
        "aumu/Bidi/Test",
        "Evil\u{202E}Synth",
        Some(PluginKind::Instrument),
        ScanStatus::Ok,
    );
    assert_eq!(
        refusal(resolve_plugin("au:aumu/Bidi/Test", PluginKind::Effect)),
        "Evil Synth is an instrument, not an effect."
    );
    assert_eq!(
        resolve_plugin("au:aumu/Bidi/Test", PluginKind::Instrument)
            .unwrap()
            .id,
        "aumu/Bidi/Test"
    );

    // Blocklisted plug-ins cannot be used, with the reason.
    fake_au(
        "aufx/Bad1/Test",
        "Bad One",
        Some(PluginKind::Effect),
        ScanStatus::Blocklisted {
            reason: "crashed (signal 11)".into(),
        },
    );
    assert_eq!(
        refusal(resolve_plugin("au:aufx/Bad1/Test", PluginKind::Effect)),
        "Bad One cannot be used: it is blocklisted (crashed (signal 11))."
    );
    // Not validated yet (AU v3) is usable.
    fake_au(
        "aufx/New3/Test",
        "New Three",
        Some(PluginKind::Effect),
        ScanStatus::NotValidated,
    );
    assert_eq!(
        resolve_plugin("au:aufx/New3/Test", PluginKind::Effect)
            .unwrap()
            .name,
        "New Three"
    );
    // A missing one cannot be used.
    vizdaw_ffi::catalog::with(|c| {
        let found: Vec<Source> = c
            .entries()
            .iter()
            .map(|e| e.source.clone())
            .filter(|s| s.path.as_path() != std::path::Path::new("au:aufx/New3/Test"))
            .collect();
        c.mark_found(&found);
    });
    assert_eq!(
        refusal(resolve_plugin("au:aufx/New3/Test", PluginKind::Effect)),
        "New Three cannot be used: it is missing."
    );
}

#[test]
fn multiq_is_the_bundled_clap() {
    let _g = serial();
    let bundled = bundled::multiq().unwrap();
    assert_eq!(bundled.format, PluginFormat::Clap);
    // The catalog's own copies are never what Co-Producer loads.
    fake_au(
        MULTIQ_AU_ID,
        "Multi-Q",
        Some(PluginKind::Effect),
        ScanStatus::Ok,
    );
    let forms = [
        "multi-q".to_string(),
        format!("clap:{MULTIQ_CLAP_ID}"),
        format!("au:{MULTIQ_AU_ID}"),
    ];
    for f in &forms {
        let got = resolve_plugin(f, PluginKind::Effect).unwrap();
        assert_eq!(got, bundled, "{f}");
        assert_eq!(got.format, PluginFormat::Clap, "{f}");
        assert_eq!(plugin_ref_text(&got), "multi-q", "{f}");
        assert_eq!(
            refusal(resolve_plugin(f, PluginKind::Instrument)),
            "Multi-Q is an effect, not an instrument.",
            "{f}"
        );
    }
    debug_set_multiq(None);
    for f in &forms {
        assert_eq!(
            refusal(resolve_plugin(f, PluginKind::Effect)),
            "Multi-Q is not available in this build.",
            "{f}"
        );
    }
    assert_eq!(
        refusal(resolve_plugin("multi-q", PluginKind::Instrument)),
        "Multi-Q is an effect, not an instrument."
    );
}

#[test]
fn built_in_synth_is_not_a_plugin_to_resolve() {
    let _g = serial();
    assert_eq!(
        refusal(resolve_plugin("built-in-synth", PluginKind::Effect)),
        "Built-in Synth is an instrument, not an effect."
    );
    assert!(resolve_plugin("built-in-synth", PluginKind::Instrument).is_err());
}

#[test]
fn the_list_offers_only_usable_plugins() {
    let _g = serial();
    let all = co_producer_plugins(None);
    assert!(!all.truncated);
    let rows = &all.plugins;
    let b = builtins().len();
    assert_eq!(refs(&rows[..b]), builtins());
    assert_eq!(
        refs(&rows[b..]),
        [
            "multi-q",
            "built-in-synth",
            "clap:vizdaw.test.synth4",
            "clap:vizdaw.test.bank",
            "clap:vizdaw.test.crasher",
            "clap:vizdaw.test.ducker",
            "clap:vizdaw.test.echo",
            "clap:vizdaw.test.gain",
            "clap:vizdaw.test.gui",
            "clap:vizdaw.test.hanger",
            "clap:vizdaw.test.nan",
            "clap:vizdaw.test.timer",
        ]
    );
    let first = &rows[b];
    assert_eq!(
        (
            first.name.as_str(),
            first.maker.as_str(),
            first.format.as_str(),
            first.kind
        ),
        ("Multi-Q", "", "built_in", PluginKindTag::Effect)
    );
    let second = &rows[b + 1];
    assert_eq!(
        (
            second.name.as_str(),
            second.maker.as_str(),
            second.format.as_str(),
            second.kind
        ),
        ("Built-in Synth", "", "built_in", PluginKindTag::Instrument)
    );
    let gain = rows.iter().find(|r| r.plugin == "clap:vizdaw.test.gain");
    let gain = gain.unwrap();
    assert_eq!(
        (gain.name.as_str(), gain.format.as_str(), gain.kind),
        ("Test Gain", "clap", PluginKindTag::Effect)
    );
    assert_eq!(gain.maker, "VizDAW");
    assert!(!gain.version.is_empty());

    // The catalog's Multi-Q entries are never listed: Multi-Q is once.
    fake_au(
        MULTIQ_AU_ID,
        "Multi-Q",
        Some(PluginKind::Effect),
        ScanStatus::Ok,
    );
    let rows = co_producer_plugins(None).plugins;
    for r in &rows {
        assert!(
            !r.plugin.contains(MULTIQ_CLAP_ID) && !r.plugin.contains(MULTIQ_AU_ID),
            "{r:?}"
        );
    }

    // Gap slice Task 19 (M5): disabled and blocklisted plug-ins are
    // listed after the usable ones, marked not usable, with their status;
    // unknown-kind plug-ins are left out; a not-yet-validated AU is
    // usable, with the AU form.
    enable(GAIN_ID, false);
    fake_au(
        "aufx/Bad1/Test",
        "Bad One",
        Some(PluginKind::Effect),
        ScanStatus::Blocklisted {
            reason: "timed out".into(),
        },
    );
    fake_au("aufx/Huh1/Test", "Huh", None, ScanStatus::Ok);
    fake_au(
        "aufx/New3/Test",
        "A New Three",
        Some(PluginKind::Effect),
        ScanStatus::NotValidated,
    );
    let rows = co_producer_plugins(None).plugins;
    let got = refs(&rows);
    let row = |p: &str| rows.iter().find(|r| r.plugin == p).unwrap();
    let gain = row("clap:vizdaw.test.gain");
    assert_eq!(
        (gain.status.as_str(), gain.blocklisted, gain.usable),
        ("disabled", false, false)
    );
    let bad = row("au:aufx/Bad1/Test");
    assert_eq!(
        (bad.status.as_str(), bad.blocklisted, bad.usable),
        ("failed", true, false)
    );
    assert!(!got.contains(&"au:aufx/Huh1/Test"), "{got:?}");
    // The usable ones come first.
    let first_unusable = rows.iter().position(|r| !r.usable).unwrap();
    assert!(rows[first_unusable..].iter().all(|r| !r.usable), "{got:?}");
    assert_eq!(rows.len() - first_unusable, 2, "{got:?}");
    // Effects by name, ignoring case: "A New Three" comes first.
    assert_eq!(got[b + 3], "au:aufx/New3/Test", "{got:?}");
    assert_eq!(rows[b + 3].format, "au");

    // Effects only: the built-ins, then Multi-Q.
    let fx = co_producer_plugins(Some(PluginKindTag::Effect)).plugins;
    assert_eq!(refs(&fx[..b]), builtins());
    assert_eq!(fx[b].plugin, "multi-q");
    assert!(fx.iter().all(|r| r.kind == PluginKindTag::Effect), "{fx:?}");
    assert!(!refs(&fx).contains(&"built-in-synth"));
    // Instruments only, the Built-in Synth first.
    let inst = co_producer_plugins(Some(PluginKindTag::Instrument)).plugins;
    assert_eq!(refs(&inst), ["built-in-synth", "clap:vizdaw.test.synth4"]);
    assert!(inst.iter().all(|r| r.usable));

    // Without a usable Multi-Q, it is not offered.
    debug_set_multiq(None);
    let rows = co_producer_plugins(None).plugins;
    assert_eq!(rows[b].plugin, "built-in-synth");
}

/// Gap slice Task 19 (M5): each row has its catalog status: `ok`, `not
/// scanned` (an AU checked on first use), `failed`, `disabled` or
/// `missing`, whether the catalog blocklisted it, and whether it is
/// usable. A blocklisted plug-in is listed, not usable.
#[test]
fn plugin_rows_have_status_and_blocklisted() {
    let _g = serial();
    fake_au(
        "aufx/New3/Test",
        "plug-in A",
        Some(PluginKind::Effect),
        ScanStatus::NotValidated,
    );
    fake_au(
        "aufx/Bad1/Test",
        "plug-in B",
        Some(PluginKind::Effect),
        ScanStatus::Blocklisted {
            reason: "crashed (signal 11)".into(),
        },
    );
    let rows = co_producer_plugins(None).plugins;
    let of = |plugin: &str| {
        rows.iter()
            .find(|r| r.plugin == plugin)
            .map(|r| (r.status.as_str(), r.blocklisted))
    };
    assert_eq!(of("multi-q"), Some(("ok", false)));
    assert_eq!(of("built-in-synth"), Some(("ok", false)));
    assert_eq!(of("clap:vizdaw.test.gain"), Some(("ok", false)));
    assert_eq!(of("au:aufx/New3/Test"), Some(("not scanned", false)));
    assert_eq!(of("au:aufx/Bad1/Test"), Some(("failed", true)));
    use core_host::catalog::PluginStatus;
    use vizdaw_ffi::mixer_chores::status_words;
    assert_eq!(
        status_words(&PluginStatus::Blocklisted("timed out".into())),
        ("failed", true)
    );
    assert_eq!(status_words(&PluginStatus::Disabled), ("disabled", false));
    assert_eq!(status_words(&PluginStatus::Missing), ("missing", false));
    let j = result_json(&ControlResult::CoProducerPlugins {
        plugins: rows.clone(),
        truncated: false,
    });
    let new3 = j["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["plugin"] == "au:aufx/New3/Test")
        .unwrap();
    assert_eq!(new3["status"], "not scanned");
    assert_eq!(new3["blocklisted"], false);
    assert_eq!(new3["usable"], true);
    assert!(
        j["plugins"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["status"].is_string()
                && r["blocklisted"].is_boolean()
                && r["usable"].is_boolean())
    );
}

#[test]
fn the_list_is_capped() {
    let _g = serial();
    vizdaw_ffi::catalog::with(|c| {
        let src = Source {
            format: PluginFormat::Au,
            path: PathBuf::from("au:many"),
            version: "1".into(),
            mtime: 0,
        };
        let entries = (0..vizdaw_ffi::mixer_chores::MAX_PLUGINS + 10)
            .map(|n| CatalogEntry {
                source: src.clone(),
                plugin: PluginRef {
                    format: PluginFormat::Au,
                    id: format!("aufx/{n:04}/Many"),
                    name: format!("Many {n:05}"),
                    vendor: String::new(),
                    version: "1".into(),
                },
                kind: Some(PluginKind::Effect),
                info: None,
                status: ScanStatus::Ok,
            })
            .collect();
        c.record(&src, entries);
    });
    let all = co_producer_plugins(None);
    assert!(all.truncated);
    assert_eq!(all.plugins.len(), vizdaw_ffi::mixer_chores::MAX_PLUGINS);
    assert_eq!(all.plugins[builtins().len()].plugin, "multi-q");
}

#[test]
fn reference_text_round_trips() {
    let _g = serial();
    fake_au(
        "aufx/New3/Test",
        "New Three",
        Some(PluginKind::Effect),
        ScanStatus::NotValidated,
    );
    fake_au(
        "aufx/Bad1/Test",
        "plug-in B",
        Some(PluginKind::Effect),
        ScanStatus::Blocklisted {
            reason: "timed out".into(),
        },
    );
    enable(GAIN_ID, false);
    let rows = co_producer_plugins(None).plugins;
    assert!(rows.len() > 3);
    assert_eq!(rows.iter().filter(|r| !r.usable).count(), 2, "{rows:?}");
    for row in &rows {
        if row.plugin == "built-in-synth" {
            // Not a plug-in: `track.new_plugin_instrument` takes it as it
            // is (Ruling 1), and it is not resolved.
            continue;
        }
        // Only the usable ones are offered: the others are refused in
        // plain words.
        match resolve_plugin(&row.plugin, kind_of(row.kind)) {
            Ok(got) if row.usable => assert_eq!(plugin_ref_text(&got), row.plugin),
            Err(VizError::Model { message }) if !row.usable => {
                assert!(
                    message.contains("cannot be used") || message.contains("turned off"),
                    "{message}"
                );
            }
            other => panic!("{}: {other:?}", row.plugin),
        }
    }
    assert_eq!(
        plugin_ref_text(&PluginRef {
            format: PluginFormat::Au,
            id: "aufx/Abcd/Efgh".into(),
            name: String::new(),
            vendor: String::new(),
            version: String::new(),
        }),
        "au:aufx/Abcd/Efgh"
    );
}

fn first_seq(s: &Session) -> u64 {
    s.snapshot().unwrap().sequences[0].id
}

/// A new song with one audio track (whose EQ is the fake Multi-Q) and a
/// test gain insert on it, not yet running: (session, strip, insert slot,
/// EQ slot).
fn song_with_gain() -> (Arc<Session>, u64, u64, u64) {
    let s = Session::new_empty().unwrap();
    s.new_track(first_seq(&s), TrackKindRow::Audio, None)
        .unwrap();
    let strip = s
        .mixer()
        .unwrap()
        .strips
        .into_iter()
        .find(|x| matches!(x.kind, StripKindRow::AudioPath { .. }))
        .unwrap();
    s.add_insert(
        strip.id,
        None,
        PluginRefRow {
            format: PluginFormatTag::Clap,
            id: GAIN_ID.into(),
            name: "Test Gain".into(),
            vendor: "VizDAW".into(),
            version: "1.0.0".into(),
        },
    )
    .unwrap();
    let strip = s
        .mixer()
        .unwrap()
        .strips
        .into_iter()
        .find(|x| x.id == strip.id)
        .unwrap();
    let insert = strip.inserts[0].id;
    let eq = strip.eq.unwrap().id;
    (s, strip.id, insert, eq)
}

fn params_refusal(r: Result<CoProducerParamsRow, VizError>) -> String {
    match r {
        Err(VizError::Model { message }) => message,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn params_answer_for_this_song_only() {
    let _g = serial();
    let (s, _strip, insert, eq) = song_with_gain();
    let row = s.co_producer_params(insert).unwrap();
    assert_eq!(
        row,
        CoProducerParamsRow {
            slot: insert,
            plugin: "clap:vizdaw.test.gain".into(),
            running: false,
            params: Vec::new(),
            presets: Vec::new(),
            your_presets: Vec::new(),
        }
    );
    let row = s.co_producer_params(eq).unwrap();
    assert_eq!((row.plugin.as_str(), row.running), ("multi-q", false));

    assert_eq!(
        params_refusal(s.co_producer_params(999)),
        "This song has no slot 999."
    );
    assert!(s.co_producer_params(u64::MAX).is_err());

    // Another song's slot is not this song's.
    let other = Session::new_empty().unwrap();
    assert!(other.plugin_slots().unwrap().iter().all(|r| r.id != insert));
    assert_eq!(
        params_refusal(other.co_producer_params(insert)),
        format!("This song has no slot {insert}.")
    );
    other.close().unwrap();
    s.close().unwrap();
}

/// `state.get mixer`'s JSON for `s`.
fn mixer_json(s: &Session) -> Value {
    result_json(&ControlResult::Mixer {
        doc: "d1".into(),
        mixer: s.mixer().unwrap(),
    })
}

#[test]
fn mixer_state_names_plugins() {
    let _g = serial();
    let (s, strip, insert, eq) = song_with_gain();
    let j = mixer_json(&s);
    let strips = j["strips"].as_array().unwrap();
    let ours = strips
        .iter()
        .find(|x| x["id"].as_u64() == Some(strip))
        .unwrap();
    assert_eq!(ours["inserts"][0]["slot"].as_u64(), Some(insert));
    assert_eq!(ours["inserts"][0]["plugin"], "clap:vizdaw.test.gain");
    assert_eq!(ours["eq"]["slot"].as_u64(), Some(eq));
    assert_eq!(ours["eq"]["plugin"], "multi-q");
    assert_eq!(ours["output"], Value::Null);
    assert_eq!(ours["output_name"], "Master");
    for x in strips {
        assert!(x.get("output_name").is_some(), "{x}");
    }
    let master = strips.iter().find(|x| x["kind_label"] == "Master").unwrap();
    assert_eq!(master["output_name"], Value::Null);
    s.close().unwrap();
}

#[test]
fn plugin_results_json() {
    let _g = serial();
    let plugins = co_producer_plugins(Some(PluginKindTag::Instrument));
    let j = result_json(&ControlResult::CoProducerPlugins {
        plugins: plugins.plugins.clone(),
        truncated: plugins.truncated,
    });
    let mut keys: Vec<&String> = j.as_object().unwrap().keys().collect();
    keys.sort();
    assert_eq!(keys, ["plugins", "truncated"]);
    assert_eq!(j["truncated"], false);
    assert_eq!(
        j["plugins"][0],
        serde_json::json!({
            "plugin": "built-in-synth", "name": "Built-in Synth", "maker": "",
            "format": "built_in", "kind": "instrument", "version": "",
            "status": "ok", "blocklisted": false, "usable": true,
        })
    );
    assert_eq!(j["plugins"][1]["kind"], "instrument");
    assert_eq!(j["plugins"][1]["format"], "clap");

    let j = result_json(&ControlResult::CoProducerParams {
        doc: "d1".into(),
        row: CoProducerParamsRow {
            slot: 7,
            plugin: "clap:vizdaw.test.gain".into(),
            running: true,
            params: vec![ParamRow {
                id: 0,
                name: "Gain".into(),
                module: String::new(),
                min: 0.0,
                max: 2.0,
                default: 1.0,
                value: 0.5,
                stepped: false,
                automatable: true,
                hidden: false,
                read_only: false,
                taper: Default::default(),
                unit: Default::default(),
                choices: Vec::new(),
                text: String::new(),
            }],
            presets: Vec::new(),
            your_presets: Vec::new(),
        },
    });
    assert_eq!(
        j,
        serde_json::json!({
            "doc": "d1", "slot": 7, "plugin": "clap:vizdaw.test.gain", "running": true,
            "params": [{
                "id": 0, "name": "Gain", "module": "", "min": 0.0, "max": 2.0,
                "default": 1.0, "value": 0.5, "stepped": false, "automatable": true,
            }],
        })
    );
}

/// Runs `test` again alone in a child of this test binary whose `HOME`
/// and `CFFIXED_USER_HOME` are a temp folder; answers whether the caller
/// is that child (and so runs the body).
fn in_temp_home(test: &str) -> bool {
    const MARK: &str = "VIZDAW_TEST_TEMP_HOME";
    if let Some(home) = std::env::var_os(MARK) {
        assert_eq!(std::env::var_os("HOME"), Some(home.clone()), "HOME");
        assert_eq!(
            std::env::var_os("CFFIXED_USER_HOME"),
            Some(home),
            "CFFIXED_USER_HOME"
        );
        return true;
    }
    let home = tempfile::tempdir().unwrap();
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            test,
            "--exact",
            "--include-ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("HOME", home.path())
        .env("CFFIXED_USER_HOME", home.path())
        .env(MARK, home.path())
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    print!("{stdout}");
    eprint!("{}", String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "{test} failed in its temp home");
    assert!(
        stdout.contains("test result: ok. 1 passed"),
        "the child did not run {test} exactly once"
    );
    false
}

#[cfg(target_os = "macos")]
#[test]
fn params_list_a_running_plugin() {
    use std::time::{Duration, Instant};
    use vizdaw_ffi::SlotStatus;
    if !in_temp_home("params_list_a_running_plugin") {
        return;
    }
    let _g = serial();
    let (s, _strip, insert, _eq) = song_with_gain();
    let start = Instant::now();
    while !s
        .plugin_slots()
        .unwrap()
        .iter()
        .any(|r| r.id == insert && r.status == SlotStatus::Live)
    {
        assert!(start.elapsed() < Duration::from_secs(10), "timed out");
        s.idle().unwrap();
        std::thread::sleep(Duration::from_millis(2));
    }
    let row = s.co_producer_params(insert).unwrap();
    assert!(row.running);
    assert_eq!(row.plugin, "clap:vizdaw.test.gain");
    let shown: Vec<ParamRow> = s
        .params(insert)
        .unwrap()
        .into_iter()
        .filter(|p| !p.hidden)
        .collect();
    assert!(!shown.is_empty());
    assert_eq!(row.params, shown);
    // Reading changes nothing.
    let before = s.snapshot().unwrap();
    s.co_producer_params(insert).unwrap();
    let after = s.snapshot().unwrap();
    assert_eq!(
        (before.version, before.dirty, before.undo_label),
        (after.version, after.dirty, after.undo_label)
    );
    s.close().unwrap();
}

// ---- Plan 8d Task 4: mixer commands, their previews and the yes (Rulings
// 1 and 2). Every test that makes a song runs in a child with a temp home:
// its instruments and inserts load real test plug-ins. ----

mod task4 {
    use super::{GAIN_ID, catalog_ref, in_temp_home, serial};
    use core_engine::fixtures::Builder;
    use core_host::PluginKind;
    use core_model::command::{Command, LaneCmd, MixerCmd, RoutingCmd, SequenceCmd};
    use core_model::document::{DestKind, Document};
    use core_model::ids::{AnyId, DestId, LaneId, PluginInstanceId, SeqId, StripId};
    use core_model::mixer::{
        AuxSend, Output, ParamId, PluginFormat, PluginRef, PluginSlot, StripKind,
    };
    use core_model::sequence::SeqLength;
    use std::collections::BTreeMap;
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use vizdaw_ffi::co_producer::{
        CoProducerApproval, NEEDS_APPROVAL, PlannedRow, PreviewRow, USED,
    };
    use vizdaw_ffi::control::{ControlArg, ControlValue};
    use vizdaw_ffi::mixer_chores::{PluginLookup, commands_for, resolve_plugin};
    use vizdaw_ffi::{
        ParamRow, PluginRefRow, Session, SlotStatus, StripKindRow, StripRow, TrackKindRow, VizError,
    };

    const STAMP: &str = "2026-11-17 10-00";
    const CHANGED: &str = "The song changed since the preview; preview again.";
    const SYNTH: &str = "vizdaw.test.synth4";

    fn int(name: &str, value: i64) -> ControlArg {
        ControlArg {
            name: name.into(),
            value: ControlValue::Int { value },
        }
    }

    fn id(name: &str, value: u64) -> ControlArg {
        int(name, value as i64)
    }

    fn text(name: &str, value: &str) -> ControlArg {
        ControlArg {
            name: name.into(),
            value: ControlValue::Text {
                value: value.into(),
            },
        }
    }

    fn flag(name: &str, value: bool) -> ControlArg {
        ControlArg {
            name: name.into(),
            value: ControlValue::Flag { value },
        }
    }

    /// A null `IntOrNull` argument, as the registry hands it on.
    fn null(name: &str) -> ControlArg {
        text(name, core_control::registry::NULL_TEXT)
    }

    fn planned(id: &str, args: Vec<ControlArg>) -> PlannedRow {
        PlannedRow {
            id: id.into(),
            args,
        }
    }

    fn doc(s: &Session) -> Document {
        core_model::file::from_json(&s.debug_document_json()).unwrap()
    }

    /// The document without plug-in state blobs, which a plug-in that has
    /// just started running stores on its own.
    fn shape(s: &Session) -> serde_json::Value {
        fn strip(v: &mut serde_json::Value) {
            match v {
                serde_json::Value::Object(m) => {
                    m.remove("state");
                    m.values_mut().for_each(strip);
                }
                serde_json::Value::Array(a) => a.iter_mut().for_each(strip),
                _ => {}
            }
        }
        let mut v: serde_json::Value = serde_json::from_str(&s.debug_document_json()).unwrap();
        strip(&mut v);
        v
    }

    fn strips(s: &Session) -> Vec<StripRow> {
        s.mixer().unwrap().strips
    }

    fn strip_row(s: &Session, id: u64) -> StripRow {
        strips(s).into_iter().find(|x| x.id == id).unwrap()
    }

    fn strip_id(s: &Session, name: &str) -> u64 {
        strips(s)
            .into_iter()
            .find(|x| x.name == name)
            .unwrap_or_else(|| panic!("no strip {name}"))
            .id
    }

    fn message<T: std::fmt::Debug>(r: Result<T, VizError>) -> String {
        match r {
            Err(e) => e.to_string(),
            Ok(v) => panic!("expected a refusal, got {v:?}"),
        }
    }

    /// The composer's strips Kick, Snare and Bass (plug-in instruments),
    /// a test gain insert on Bass, and Co-Producer's bus Drums, made in a
    /// request of its own; saved.
    struct Song {
        s: Arc<Session>,
        _dir: tempfile::TempDir,
        kick: u64,
        snare: u64,
        bass: u64,
        drums: u64,
        master: u64,
        bass_insert: u64,
        bass_eq: u64,
    }

    fn song() -> Song {
        let dir = tempfile::tempdir().unwrap();
        let s = Session::new_empty().unwrap();
        let synth = PluginRefRow::from(&catalog_ref(PluginFormat::Clap, SYNTH));
        for name in ["Kick", "Snare", "Bass"] {
            s.add_plugin_instrument(name.into(), synth.clone()).unwrap();
        }
        let (kick, snare, bass) = (
            strip_id(&s, "Kick"),
            strip_id(&s, "Snare"),
            strip_id(&s, "Bass"),
        );
        s.add_insert(
            bass,
            None,
            PluginRefRow::from(&catalog_ref(PluginFormat::Clap, GAIN_ID)),
        )
        .unwrap();
        if strip_row(&s, bass).eq.is_none() {
            s.set_eq(bass, Some(PluginRefRow::from(&super::mq())))
                .unwrap();
        }
        let row = strip_row(&s, bass);
        let (bass_insert, bass_eq) = (row.inserts[0].id, row.eq.unwrap().id);
        s.save_as(dir.path().join("P.vizdaw").display().to_string())
            .unwrap();
        s.co_producer_begin("add a drum bus".into()).unwrap();
        s.co_producer_enter(STAMP.into()).unwrap();
        s.add_bus("Drums".into()).unwrap();
        s.co_producer_leave();
        s.co_producer_end().unwrap();
        let drums = strip_id(&s, "Drums (Co-Producer)");
        let master = strips(&s)
            .into_iter()
            .find(|x| x.kind == StripKindRow::Master)
            .unwrap()
            .id;
        Song {
            s,
            _dir: dir,
            kick,
            snare,
            bass,
            drums,
            master,
            bass_insert,
            bass_eq,
        }
    }

    fn wait_live(s: &Session, slot: u64) {
        let start = Instant::now();
        while !s
            .plugin_slots()
            .unwrap()
            .iter()
            .any(|r| r.id == slot && r.status == SlotStatus::Live)
        {
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "slot {slot} never ran"
            );
            s.idle().unwrap();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// One Co-Producer call, as the app's apply makes it: the take with
    /// `approval`, then each command (a bus with a send through
    /// `new_bus_from`, the rest through `run_mixer`).
    fn take_with(
        s: &Session,
        token: String,
        plan: &[PlannedRow],
        approval: CoProducerApproval,
    ) -> Result<(), VizError> {
        s.co_producer_enter(STAMP.into()).unwrap();
        let r = s
            .co_producer_take(token, plan.to_vec(), approval)
            .and_then(|()| {
                for p in plan {
                    if p.id == "mixer.new_bus" {
                        let arg = |n: &str| p.args.iter().find(|a| a.name == n).map(|a| &a.value);
                        let Some(ControlValue::Int { value: strip }) = arg("strip") else {
                            panic!("a bus with a send names its strip");
                        };
                        let name = match arg("name") {
                            Some(ControlValue::Text { value }) => value.clone(),
                            _ => "Bus 1".into(),
                        };
                        s.new_bus_from(*strip as u64, name)?;
                    } else {
                        s.run_mixer(p.id.clone(), p.args.clone())?;
                    }
                }
                Ok(())
            });
        s.co_producer_leave();
        r
    }

    fn take_and_run(s: &Session, token: String, plan: &[PlannedRow]) -> Result<(), VizError> {
        take_with(s, token, plan, CoProducerApproval::Sheet)
    }

    /// Previews `plan`, takes it with the sheet's Allow and runs it.
    fn apply(s: &Session, plan: Vec<PlannedRow>) {
        let p = s.co_producer_preview(plan.clone()).unwrap();
        take_and_run(s, p.token, &plan).unwrap();
    }

    fn items(p: &PreviewRow) -> Vec<(String, String, bool)> {
        p.items
            .iter()
            .map(|i| (i.thing.clone(), i.change.clone(), i.composers_work))
            .collect()
    }

    fn row(id: u64, name: &str, max: f64, value: f64, stepped: bool, hidden: bool) -> ParamRow {
        ParamRow {
            id,
            name: name.into(),
            module: String::new(),
            min: 0.0,
            max,
            default: value,
            value,
            stepped,
            automatable: true,
            hidden,
            read_only: false,
            taper: Default::default(),
            unit: Default::default(),
            choices: Vec::new(),
            text: String::new(),
        }
    }

    /// Resolves through Task 3; answers Gain (0–1, 0.5), a stepped Mode
    /// (0–3) and a hidden Secret for `slot` while `running`.
    struct Fake {
        slot: u64,
        running: bool,
    }

    impl PluginLookup for Fake {
        fn resolve(&self, text: &str, want: PluginKind) -> Result<PluginRef, VizError> {
            resolve_plugin(text, want)
        }
        fn params(&self, slot: PluginInstanceId) -> Option<Vec<ParamRow>> {
            (self.running && slot.0 == self.slot).then(|| {
                vec![
                    row(0, "Gain", 1.0, 0.5, false, false),
                    row(1, "Mode", 3.0, 1.0, true, false),
                    row(2, "Secret", 1.0, 0.0, false, true),
                ]
            })
        }
    }

    fn built(
        d: &Document,
        id: &str,
        args: Vec<ControlArg>,
        host: &dyn PluginLookup,
    ) -> Result<Vec<Command>, VizError> {
        let args = vizdaw_ffi::co_producer::validated(id, &args)?;
        commands_for(d, id, &args, host)
    }

    #[test]
    fn commands_are_the_mixers_own() {
        if !in_temp_home("task4::commands_are_the_mixers_own") {
            return;
        }
        let _g = serial();
        let t = song();
        let fake = Fake {
            slot: t.bass_insert,
            running: true,
        };
        let d = doc(&t.s);
        let (kick, bass, snare, drums) = (
            StripId(t.kick),
            StripId(t.bass),
            StripId(t.snare),
            StripId(t.drums),
        );
        assert_eq!(
            built(
                &d,
                "mixer.set_strip",
                vec![
                    id("strip", t.kick),
                    text("gain_db", "-6"),
                    int("pan", -30),
                    flag("mute", true),
                ],
                &fake
            )
            .unwrap(),
            vec![
                Command::Mixer(MixerCmd::SetGain {
                    strip: kick,
                    gain_db: -6.0
                }),
                Command::Mixer(MixerCmd::SetPan {
                    strip: kick,
                    pan: -0.3
                }),
                Command::Mixer(MixerCmd::SetMute {
                    strip: kick,
                    mute: true
                }),
            ]
        );
        assert_eq!(
            built(
                &d,
                "mixer.set_output",
                vec![id("strip", t.kick), null("bus")],
                &fake
            )
            .unwrap(),
            vec![Command::Mixer(MixerCmd::SetOutput {
                strip: kick,
                output: Output::Master
            })]
        );
        assert_eq!(
            built(
                &d,
                "mixer.add_insert",
                vec![
                    id("strip", t.bass),
                    text("plugin", "clap:vizdaw.test.gain"),
                    int("index", 1)
                ],
                &fake
            )
            .unwrap(),
            vec![Command::Mixer(MixerCmd::AddInsert {
                strip: bass,
                index: Some(0),
                plugin: catalog_ref(PluginFormat::Clap, GAIN_ID),
            })]
        );
        // A send to Drums, pre-fader and off, then only its level set.
        let old = AuxSend {
            target: drums,
            level_db: -10.0,
            pre_fader: true,
            enabled: false,
            co_producer: false,
        };
        let d2 = core_model::command::apply(
            &d,
            &Command::Mixer(MixerCmd::AddSend {
                strip: snare,
                send: old,
            }),
        )
        .unwrap()
        .doc;
        assert_eq!(
            built(
                &d2,
                "mixer.set_send",
                vec![
                    id("strip", t.snare),
                    int("index", 1),
                    text("level_db", "-3")
                ],
                &fake
            )
            .unwrap(),
            vec![Command::Mixer(MixerCmd::EditSend {
                strip: snare,
                index: 0,
                send: AuxSend {
                    level_db: -3.0,
                    ..old
                },
            })]
        );
        assert_eq!(
            built(
                &d,
                "mixer.set_param",
                vec![
                    id("slot", t.bass_insert),
                    int("param", 0),
                    text("value", "0.75")
                ],
                &fake
            )
            .unwrap(),
            vec![Command::Mixer(MixerCmd::SetPluginParams {
                slot: PluginInstanceId(t.bass_insert),
                params: vec![(ParamId(0), 0.75)],
            })]
        );
        t.s.close().unwrap();
    }

    /// Gap slice Task 19 (M5): `mixer.add_insert` naming a listed but
    /// unusable plug-in is refused in plain words before anything loads.
    #[test]
    fn an_unusable_plugin_is_refused_before_it_loads() {
        if !in_temp_home("task4::an_unusable_plugin_is_refused_before_it_loads") {
            return;
        }
        let _g = serial();
        super::fake_au(
            "aufx/Bad1/Test",
            "plug-in B",
            Some(PluginKind::Effect),
            core_host::catalog::ScanStatus::Blocklisted {
                reason: "timed out".into(),
            },
        );
        super::enable(GAIN_ID, false);
        let listed = vizdaw_ffi::co_producer_plugins(None).plugins;
        let t = song();
        let s = &t.s;
        let json = s.debug_document_json();
        let slots = s.plugin_slots().unwrap().len();
        for (plugin, words) in [
            (
                "au:aufx/Bad1/Test",
                "plug-in B cannot be used: it is blocklisted (timed out).",
            ),
            (
                "clap:vizdaw.test.gain",
                "Test Gain is turned off in the Plugin Manager.",
            ),
        ] {
            assert!(
                listed.iter().any(|r| r.plugin == plugin && !r.usable),
                "{plugin}: {listed:?}"
            );
            let e = s
                .run_translated(
                    "mixer.add_insert".into(),
                    vec![id("strip", t.drums), text("plugin", plugin)],
                )
                .unwrap_err();
            assert!(e.to_string().contains(words), "{plugin}: {e}");
            assert_eq!(s.debug_document_json(), json, "{plugin}");
            assert_eq!(s.plugin_slots().unwrap().len(), slots, "{plugin}");
        }
        t.s.close().unwrap();
    }

    #[test]
    fn the_strip_decides_who_says_yes() {
        if !in_temp_home("task4::the_strip_decides_who_says_yes") {
            return;
        }
        let _g = serial();
        let t = song();
        let s = &t.s;
        s.co_producer_begin("mix the drums".into()).unwrap();
        // Free: Co-Producer's own bus.
        let ours = planned(
            "mixer.add_insert",
            vec![id("strip", t.drums), text("plugin", "multi-q")],
        );
        let p = s.co_producer_preview(vec![ours.clone()]).unwrap();
        assert!(!p.needs_yes, "{p:?}");
        assert!(!p.items.is_empty());
        assert!(p.items.iter().all(|i| !i.composers_work), "{p:?}");
        let p = s
            .co_producer_preview(vec![planned(
                "mixer.set_strip",
                vec![id("strip", t.drums), text("gain_db", "-3")],
            )])
            .unwrap();
        assert!(!p.needs_yes, "{p:?}");
        // Asks: Co-Producer's Drums fed into a bus of the composer's, by
        // its output or a send, changes what that bus plays.
        let theirs = {
            s.add_bus("Hall".into()).unwrap();
            strip_id(s, "Hall")
        };
        for feed in [
            planned(
                "mixer.set_output",
                vec![id("strip", t.drums), id("bus", theirs)],
            ),
            planned(
                "mixer.add_send",
                vec![id("strip", t.drums), id("bus", theirs)],
            ),
        ] {
            let p = s.co_producer_preview(vec![feed.clone()]).unwrap();
            assert!(p.needs_yes, "{}: {p:?}", feed.id);
        }
        // Asks: the composer's Kick routed to it.
        let p = s
            .co_producer_preview(vec![
                ours,
                planned(
                    "mixer.set_output",
                    vec![id("strip", t.kick), id("bus", t.drums)],
                ),
            ])
            .unwrap();
        assert!(p.needs_yes);
        let asks: Vec<_> = items(&p).into_iter().filter(|i| i.2).collect();
        assert_eq!(
            asks,
            vec![(
                "Strip Kick".into(),
                "output Master → Drums (Co-Producer)".into(),
                true
            )]
        );
        // Asks, for Co-Producer's own insert on the composer's Bass.
        let before: Vec<u64> = strip_row(s, t.bass).inserts.iter().map(|x| x.id).collect();
        apply(
            s,
            vec![planned(
                "mixer.add_insert",
                vec![id("strip", t.bass), text("plugin", "clap:vizdaw.test.gain")],
            )],
        );
        let added = strip_row(s, t.bass)
            .inserts
            .iter()
            .map(|x| x.id)
            .find(|x| !before.contains(x))
            .unwrap();
        assert!(
            doc(s)
                .plugin_slot(PluginInstanceId(added))
                .unwrap()
                .co_producer
        );
        let p = s
            .co_producer_preview(vec![planned(
                "mixer.set_bypass",
                vec![id("slot", added), flag("bypass", true)],
            )])
            .unwrap();
        assert!(p.needs_yes, "{p:?}");
        wait_live(s, added);
        let param = s.co_producer_params(added).unwrap().params[0].clone();
        let p = s
            .co_producer_preview(vec![planned(
                "mixer.set_param",
                vec![
                    id("slot", added),
                    id("param", param.id),
                    text("value", &param.min.to_string()),
                ],
            )])
            .unwrap();
        assert!(p.needs_yes, "{p:?}");
        // Asks, for a new bus with a send from the composer's Snare.
        let p = s
            .co_producer_preview(vec![planned(
                "mixer.new_bus",
                vec![id("strip", t.snare), text("name", "Verb")],
            )])
            .unwrap();
        assert!(p.needs_yes);
        let shown = items(&p);
        assert!(
            shown.contains(&("Strip Verb (Co-Producer)".into(), "added".into(), false)),
            "{shown:?}"
        );
        assert!(
            shown.contains(&(
                "Strip Snare".into(),
                "send to Verb (Co-Producer) added (0.0 dB, post-fader)".into(),
                true
            )),
            "{shown:?}"
        );
        s.co_producer_end().unwrap();
        t.s.close().unwrap();
    }

    #[test]
    fn every_solo_change_asks() {
        if !in_temp_home("task4::every_solo_change_asks") {
            return;
        }
        let _g = serial();
        let t = song();
        let s = &t.s;
        s.co_producer_begin("solo the drums".into()).unwrap();
        let solo = |on: bool| {
            vec![planned(
                "mixer.set_strip",
                vec![id("strip", t.drums), flag("solo", on)],
            )]
        };
        // Soloing Co-Producer's own Drums silences the composer's tracks.
        let p = s.co_producer_preview(solo(true)).unwrap();
        assert!(p.needs_yes, "{p:?}");
        assert!(
            items(&p).contains(&(
                "Strip Drums (Co-Producer)".into(),
                "soloed: other tracks are silent while it's on".into(),
                true
            )),
            "{p:?}"
        );
        assert!(p.items.iter().all(|i| i.composers_work), "{p:?}");
        take_and_run(s, p.token, &solo(true)).unwrap();
        assert!(strip_row(s, t.drums).solo);
        // Unsoloing it asks too.
        let p = s.co_producer_preview(solo(false)).unwrap();
        assert!(p.needs_yes, "{p:?}");
        assert!(
            items(&p).contains(&(
                "Strip Drums (Co-Producer)".into(),
                "unsoloed: other tracks play again".into(),
                true
            )),
            "{p:?}"
        );
        take_and_run(s, p.token, &solo(false)).unwrap();
        // A mute of Co-Producer's own strip silences only it: free.
        let p = s
            .co_producer_preview(vec![planned(
                "mixer.set_strip",
                vec![id("strip", t.drums), flag("mute", true)],
            )])
            .unwrap();
        assert!(!p.needs_yes, "{p:?}");
        s.co_producer_end().unwrap();
        t.s.close().unwrap();
    }

    #[test]
    fn a_composers_strip_needs_a_granted_take() {
        if !in_temp_home("task4::a_composers_strip_needs_a_granted_take") {
            return;
        }
        let _g = serial();
        let t = song();
        let s = &t.s;
        s.co_producer_begin("route the kick".into()).unwrap();
        let plan = vec![planned(
            "mixer.set_output",
            vec![id("strip", t.kick), id("bus", t.drums)],
        )];
        // No approval: refused, nothing runs, and the token is used up.
        let p = s.co_producer_preview(plan.clone()).unwrap();
        assert!(p.needs_yes);
        let before = s.debug_document_json();
        let e = take_with(s, p.token.clone(), &plan, CoProducerApproval::None).unwrap_err();
        assert_eq!(e.to_string(), NEEDS_APPROVAL);
        assert_eq!(s.debug_document_json(), before);
        let e = take_and_run(s, p.token, &plan).unwrap_err();
        assert_eq!(e.to_string(), USED);
        assert_eq!(s.debug_document_json(), before);
        assert_eq!(strip_row(s, t.kick).output, None);
        // A granted take runs it.
        let p = s.co_producer_preview(plan.clone()).unwrap();
        take_and_run(s, p.token, &plan).unwrap();
        assert_eq!(strip_row(s, t.kick).output, Some(t.drums));
        // A plan on Co-Producer's own strips needs no approval. (Muting
        // Drums would ask now that Kick feeds it: plan 8e Task 6c.)
        let free = vec![planned(
            "mixer.set_strip",
            vec![id("strip", t.drums), text("gain_db", "-3")],
        )];
        let p = s.co_producer_preview(free.clone()).unwrap();
        assert!(!p.needs_yes);
        take_with(s, p.token, &free, CoProducerApproval::None).unwrap();
        assert_eq!(strip_row(s, t.drums).gain_db, -3.0);
        s.co_producer_end().unwrap();
        t.s.close().unwrap();
    }

    #[test]
    fn removing_a_bus_shows_what_it_fed() {
        if !in_temp_home("task4::removing_a_bus_shows_what_it_fed") {
            return;
        }
        let _g = serial();
        let t = song();
        let s = &t.s;
        s.co_producer_begin("tidy the buses".into()).unwrap();
        apply(
            s,
            vec![planned(
                "mixer.set_output",
                vec![id("strip", t.kick), id("bus", t.drums)],
            )],
        );
        let p = s
            .co_producer_preview(vec![planned(
                "mixer.remove_bus",
                vec![id("strip", t.drums)],
            )])
            .unwrap();
        assert!(p.needs_yes);
        assert_eq!(
            items(&p),
            vec![
                // Plan 8e Task 6c, fix round 1: removing a Co-Producer
                // bus the composer's Kick reaches asks, as a mute does.
                (
                    "Strip Drums (Co-Producer)".into(),
                    "deleted; Kick goes silent through it".into(),
                    true
                ),
                (
                    "Strip Kick".into(),
                    "output Drums (Co-Producer) → Master".into(),
                    true
                ),
            ]
        );
        s.co_producer_end().unwrap();
        t.s.close().unwrap();
    }

    #[test]
    fn mixer_previews_match_what_the_apply_does() {
        if !in_temp_home("task4::mixer_previews_match_what_the_apply_does") {
            return;
        }
        let _g = serial();
        let t = song();
        let s = &t.s;
        wait_live(s, t.bass_insert);
        let gain = s.co_producer_params(t.bass_insert).unwrap().params[0].clone();
        let value = (gain.min + gain.max) / 4.0;
        s.co_producer_begin("mix it".into()).unwrap();
        // Each step's new insert is the one the next steps name.
        let mut slot_of_new = None;
        let ids: Vec<&str> = vec![
            "mixer.set_strip",
            "mixer.set_output",
            "mixer.add_send",
            "mixer.set_send",
            "mixer.add_insert",
            "mixer.move_insert",
            "mixer.set_bypass",
            "mixer.set_eq",
            "mixer.set_param",
            "mixer.remove_insert",
            "mixer.remove_send",
            "mixer.remove_bus",
        ];
        for which in ids {
            let args = match which {
                "mixer.set_strip" => vec![
                    id("strip", t.kick),
                    text("gain_db", "-6"),
                    int("pan", -30),
                    flag("mute", true),
                ],
                "mixer.set_output" => vec![id("strip", t.kick), id("bus", t.drums)],
                "mixer.add_send" => vec![
                    id("strip", t.snare),
                    id("bus", t.drums),
                    text("level_db", "-3"),
                    flag("pre_fader", true),
                ],
                "mixer.set_send" => vec![
                    id("strip", t.snare),
                    int("index", 1),
                    text("level_db", "-6.5"),
                    flag("enabled", false),
                ],
                "mixer.add_insert" => vec![
                    id("strip", t.bass),
                    text("plugin", "clap:vizdaw.test.gain"),
                    int("index", 1),
                ],
                "mixer.move_insert" => vec![id("slot", slot_of_new.unwrap()), int("index", 2)],
                "mixer.set_bypass" => vec![id("slot", t.bass_insert), flag("bypass", true)],
                "mixer.set_eq" => vec![
                    id("strip", t.snare),
                    text("plugin", "clap:vizdaw.test.gain"),
                ],
                "mixer.set_param" => vec![
                    id("slot", t.bass_insert),
                    id("param", gain.id),
                    text("value", &value.to_string()),
                ],
                "mixer.remove_insert" => vec![id("slot", slot_of_new.unwrap())],
                "mixer.remove_send" => vec![id("strip", t.snare), int("index", 1)],
                _ => vec![id("strip", t.drums)],
            };
            let plan = vec![planned(which, args)];
            // A hand edit between the preview and the take.
            let p = s.co_producer_preview(plan.clone()).unwrap();
            s.set_gain(t.master, -1.0).unwrap();
            let before = shape(s);
            let e = take_and_run(s, p.token, &plan).unwrap_err();
            assert_eq!(e.to_string(), CHANGED, "{which}");
            assert_eq!(shape(s), before, "{which}");
            // Previewed again, it does exactly what it said.
            let p = s.co_producer_preview(plan.clone()).unwrap();
            assert!(!p.items.is_empty(), "{which}");
            let params: BTreeMap<u64, Vec<ParamRow>> = [t.bass_insert]
                .iter()
                .map(|x| (*x, s.co_producer_params(*x).unwrap().params))
                .collect();
            let start = doc(s);
            let inserts: Vec<u64> = strip_row(s, t.bass).inserts.iter().map(|x| x.id).collect();
            take_and_run(s, p.token, &plan).unwrap();
            let lookup = |slot: PluginInstanceId, param: ParamId| {
                params
                    .get(&slot.0)?
                    .iter()
                    .find(|r| r.id == param.0)
                    .map(|r| (r.name.clone(), r.value))
            };
            // Plan 8e Task 6c: removing Drums, which Kick still reaches,
            // adds its line to Drums's item.
            let said: Vec<(String, String)> =
                core_model::diff::describe_with(&start, &doc(s), &lookup)
                    .into_iter()
                    .map(|i| {
                        let line = if which == "mixer.remove_bus"
                            && i.thing == "Strip Drums (Co-Producer)"
                        {
                            "; Kick goes silent through it"
                        } else {
                            ""
                        };
                        (i.thing, format!("{}{line}", i.change))
                    })
                    .collect();
            let shown: Vec<(String, String)> =
                p.items.into_iter().map(|i| (i.thing, i.change)).collect();
            assert_eq!(said, shown, "{which}");
            if which == "mixer.add_insert" {
                slot_of_new = strip_row(s, t.bass)
                    .inserts
                    .iter()
                    .map(|x| x.id)
                    .find(|x| !inserts.contains(x));
            }
        }
        // What they did.
        let d = doc(s);
        let m = d.mixer();
        assert_eq!(m.strip(StripId(t.kick)).unwrap().gain_db, -6.0);
        assert_eq!(m.strip(StripId(t.kick)).unwrap().output, Output::Master);
        assert!(m.strip(StripId(t.drums)).is_err());
        assert!(m.strip(StripId(t.snare)).unwrap().sends.is_empty());
        let bass = m.strip(StripId(t.bass)).unwrap();
        assert_eq!(bass.inserts.len(), 1);
        assert!(bass.inserts[0].bypass);
        assert_eq!(bass.inserts[0].params.get(&ParamId(gain.id)), Some(&value));
        s.co_producer_end().unwrap();
        t.s.close().unwrap();
    }

    /// Plugin-suite Task 7: a built-in effect added by Co-Producer
    /// previews exactly what the apply does, and lands as a Builtin slot.
    #[test]
    fn add_insert_builtin_preview_equals_apply() {
        if !in_temp_home("task4::add_insert_builtin_preview_equals_apply") {
            return;
        }
        let _g = serial();
        let t = song();
        let s = &t.s;
        s.co_producer_begin("add a built-in".into()).unwrap();
        let plan = vec![planned(
            "mixer.add_insert",
            vec![id("strip", t.bass), text("plugin", "builtin:test-gain")],
        )];
        let p = s.co_producer_preview(plan.clone()).unwrap();
        let start = doc(s);
        let before: Vec<u64> = strip_row(s, t.bass).inserts.iter().map(|x| x.id).collect();
        take_and_run(s, p.token, &plan).unwrap();
        let lookup = |_: PluginInstanceId, _: ParamId| None;
        let said: Vec<(String, String)> = core_model::diff::describe_with(&start, &doc(s), &lookup)
            .into_iter()
            .map(|i| (i.thing, i.change))
            .collect();
        let shown: Vec<(String, String)> =
            p.items.into_iter().map(|i| (i.thing, i.change)).collect();
        assert!(!shown.is_empty());
        assert_eq!(said, shown);
        let d = doc(s);
        let bass = d.mixer().strip(StripId(t.bass)).unwrap();
        let new = bass
            .inserts
            .iter()
            .find(|x| !before.contains(&x.id.0))
            .expect("the new insert");
        assert_eq!(new.plugin.format, PluginFormat::Builtin);
        assert_eq!(new.plugin.id, "test-gain");
        assert_eq!(new.plugin.name, "Test Gain");
        s.co_producer_end().unwrap();
        t.s.close().unwrap();
    }

    #[test]
    fn odd_mixer_targets_are_refused_at_preview() {
        if !in_temp_home("task4::odd_mixer_targets_are_refused_at_preview") {
            return;
        }
        let _g = serial();
        let t = song();
        let s = &t.s;
        s.co_producer_begin("route the buses".into()).unwrap();
        // Room feeds Drums: Drums cannot go to Room.
        s.co_producer_enter(STAMP.into()).unwrap();
        s.add_bus("Room".into()).unwrap();
        s.co_producer_leave();
        let room = strip_id(s, "Room (Co-Producer)");
        apply(
            s,
            vec![planned(
                "mixer.set_output",
                vec![id("strip", room), id("bus", t.drums)],
            )],
        );
        let other = Session::new_empty().unwrap();
        while other
            .plugin_slots()
            .unwrap()
            .iter()
            .all(|r| doc(s).plugin_slot(PluginInstanceId(r.id)).is_some())
        {
            other.add_bus("B".into()).unwrap();
        }
        let foreign = other
            .plugin_slots()
            .unwrap()
            .iter()
            .map(|r| r.id)
            .find(|x| doc(s).plugin_slot(PluginInstanceId(*x)).is_none())
            .unwrap();
        let before = s.debug_document_json();
        let cases: Vec<(PlannedRow, String)> = vec![
            (
                planned(
                    "mixer.set_output",
                    vec![id("strip", t.drums), id("bus", room)],
                ),
                "The routing cannot go in a circle: ".into(),
            ),
            (
                planned(
                    "mixer.add_send",
                    vec![id("strip", t.snare), id("bus", t.kick)],
                ),
                format!("Strip {} is not a bus.", t.kick),
            ),
            (
                planned(
                    "mixer.set_output",
                    vec![id("strip", t.snare), id("bus", t.kick)],
                ),
                format!("Strip {} is not a bus.", t.kick),
            ),
            (
                planned(
                    "mixer.remove_send",
                    vec![id("strip", t.kick), int("index", 9)],
                ),
                "Strip Kick has 0 sends.".into(),
            ),
            (
                planned(
                    "mixer.add_insert",
                    vec![
                        id("strip", t.bass),
                        text("plugin", "clap:vizdaw.test.gain"),
                        int("index", 99),
                    ],
                ),
                "Strip Bass has 1 inserts.".into(),
            ),
            (
                planned(
                    "mixer.move_insert",
                    vec![id("slot", t.bass_insert), int("index", 2)],
                ),
                "Strip Bass has 1 inserts.".into(),
            ),
            (
                planned("mixer.remove_insert", vec![id("slot", t.bass_eq)]),
                format!("Slot {} is not an insert.", t.bass_eq),
            ),
            (
                planned("mixer.remove_bus", vec![id("strip", t.kick)]),
                format!("Strip {} is not a bus.", t.kick),
            ),
            (
                planned(
                    "mixer.set_bypass",
                    vec![id("slot", foreign), flag("bypass", true)],
                ),
                format!("This song has no slot {foreign}."),
            ),
            // The plan runs nothing: a good first command does not stay.
            (
                planned(
                    "mixer.set_strip",
                    vec![id("strip", t.kick), flag("mute", true)],
                ),
                String::new(),
            ),
        ];
        for (p, want) in &cases {
            let mut plan = vec![p.clone()];
            if want.is_empty() {
                plan.push(cases[0].0.clone());
            }
            let e = message(s.co_producer_preview(plan));
            let want = if want.is_empty() {
                "The routing cannot go in a circle: "
            } else {
                want
            };
            assert!(e.contains(want), "{}: {e}", p.id);
            assert_eq!(s.debug_document_json(), before, "{}", p.id);
        }
        // Master has no output, no sends, and is not a bus; strip 0 is
        // master in a new song, which the registry already refuses.
        let d = doc(s);
        let fake = Fake {
            slot: t.bass_insert,
            running: true,
        };
        let master = vec![(
            "strip".to_string(),
            core_control::registry::ArgValue::Int(t.master as i64),
        )];
        let null_bus = (
            "bus".to_string(),
            core_control::registry::ArgValue::Text(core_control::registry::NULL_TEXT.into()),
        );
        let bus = (
            "bus".to_string(),
            core_control::registry::ArgValue::Int(t.drums as i64),
        );
        for (which, extra, want) in [
            (
                "mixer.set_output",
                vec![null_bus],
                "Master has no output to set.",
            ),
            ("mixer.add_send", vec![bus], "Master has no sends."),
            ("mixer.remove_bus", vec![], "Master is not a bus."),
        ] {
            let mut args = master.clone();
            args.extend(extra);
            assert_eq!(message(commands_for(&d, which, &args, &fake)), want);
        }
        assert!(
            s.co_producer_preview(vec![planned(
                "mixer.set_output",
                vec![id("strip", t.master), null("bus")]
            )])
            .is_err()
        );
        assert_eq!(s.debug_document_json(), before);
        s.co_producer_end().unwrap();
        other.close().unwrap();
        t.s.close().unwrap();
    }

    /// A song's first plug-in is slot 0 (Kick's instrument here): the
    /// slot verbs take it (slice 10a e2e).
    #[test]
    fn slot_zero_is_a_slot() {
        if !in_temp_home("task4::slot_zero_is_a_slot") {
            return;
        }
        let _g = serial();
        let t = song();
        let d = doc(&t.s);
        assert!(
            t.s.plugin_slots().unwrap().iter().any(|r| r.id == 0),
            "the first plug-in is slot 0"
        );
        let fake = Fake {
            slot: 0,
            running: true,
        };
        for (verb, args) in [
            (
                "mixer.set_bypass",
                vec![id("slot", 0), flag("bypass", true)],
            ),
            (
                "mixer.set_param",
                vec![id("slot", 0), int("param", 0), text("value", "0.5")],
            ),
        ] {
            if let Err(e) = built(&d, verb, args, &fake) {
                panic!("{verb}: {e:?}");
            }
        }
        // Slot 0 is Kick's instrument, not an insert: the core's own words.
        assert_eq!(
            message(built(&d, "mixer.remove_insert", vec![id("slot", 0)], &fake)),
            "Slot 0 is not an insert."
        );
        t.s.close().unwrap();
    }

    #[test]
    fn parameters_need_a_running_plugin() {
        if !in_temp_home("task4::parameters_need_a_running_plugin") {
            return;
        }
        let _g = serial();
        let t = song();
        let d = doc(&t.s);
        let n = t.bass_insert;
        let set = |param: i64, value: &str, running: bool| {
            message(built(
                &d,
                "mixer.set_param",
                vec![id("slot", n), int("param", param), text("value", value)],
                &Fake { slot: n, running },
            ))
        };
        assert_eq!(
            set(0, "0.5", false),
            format!(
                "The plug-in in slot {n} is not running yet; read plugin_params again in a moment."
            )
        );
        assert_eq!(set(0, "2", true), "Gain is 0 to 1.");
        assert_eq!(set(0, "-0.5", true), "Gain is 0 to 1.");
        assert_eq!(set(1, "0.5", true), "Mode takes whole values.");
        assert_eq!(set(2, "0.5", true), format!("Slot {n} has no parameter 2."));
        assert_eq!(set(9, "0.5", true), format!("Slot {n} has no parameter 9."));
        for bad in ["NaN", "1e3", "inf", "+1", "0x10", "1,5", ""] {
            assert!(
                built(
                    &d,
                    "mixer.set_param",
                    vec![id("slot", n), int("param", 0), text("value", bad)],
                    &Fake {
                        slot: n,
                        running: true
                    },
                )
                .is_err(),
                "{bad}"
            );
        }
        // A whole value on the stepped one is fine.
        assert!(
            built(
                &d,
                "mixer.set_param",
                vec![id("slot", n), int("param", 1), text("value", "2")],
                &Fake {
                    slot: n,
                    running: true
                },
            )
            .is_ok()
        );
        t.s.close().unwrap();
    }

    #[test]
    fn run_mixer_is_one_step() {
        if !in_temp_home("task4::run_mixer_is_one_step") {
            return;
        }
        let _g = serial();
        let t = song();
        let s = &t.s;
        let set = || {
            s.run_mixer(
                "mixer.set_strip".into(),
                vec![
                    id("strip", t.kick),
                    text("gain_db", "-6"),
                    int("pan", 20),
                    flag("mute", true),
                ],
            )
        };
        set().unwrap();
        let k = strip_row(s, t.kick);
        assert_eq!((k.gain_db, k.pan, k.mute), (-6.0, 0.2, true));
        assert_eq!(
            s.snapshot().unwrap().undo_label.as_deref(),
            Some("Set Strip")
        );
        s.undo().unwrap();
        let k = strip_row(s, t.kick);
        assert_eq!((k.gain_db, k.pan, k.mute), (0.0, 0.0, false));
        // Inside a request it joins the request's step.
        let r = s.co_producer_begin("balance the kick".into()).unwrap();
        s.co_producer_enter(STAMP.into()).unwrap();
        set().unwrap();
        s.co_producer_leave();
        assert_eq!(s.co_producer_end().unwrap(), Some(r.label.clone()));
        assert!(r.label.starts_with("Co-Producer: "), "{}", r.label);
        assert_eq!(s.snapshot().unwrap().undo_label, Some(r.label));
        s.undo().unwrap();
        assert!(!strip_row(s, t.kick).mute);
        // Busy while an edit is open.
        s.begin_edit("Drag".into()).unwrap();
        assert!(matches!(set(), Err(VizError::Busy { .. })));
        s.end_edit().unwrap();
        t.s.close().unwrap();
    }

    #[test]
    fn new_plugin_instruments_are_marked() {
        if !in_temp_home("task4::new_plugin_instruments_are_marked") {
            return;
        }
        let _g = serial();
        let t = song();
        let s = &t.s;
        let seq = s.snapshot().unwrap().sequences[0].id;
        s.co_producer_begin("add a synth".into()).unwrap();
        s.co_producer_enter(STAMP.into()).unwrap();
        let before = doc(s);
        s.run_mixer(
            "track.new_plugin_instrument".into(),
            vec![id("seq", seq), text("plugin", "clap:vizdaw.test.synth4")],
        )
        .unwrap();
        let after = doc(s);
        let synth = catalog_ref(PluginFormat::Clap, SYNTH);
        let dests: Vec<_> = after
            .instruments()
            .values()
            .filter(|d| !before.instruments().contains_key(&d.id))
            .collect();
        assert_eq!(dests.len(), 1);
        assert_eq!(dests[0].name, synth.name);
        assert!(
            matches!(&dests[0].kind, DestKind::PluginInstrument { slot } if slot.plugin == synth)
        );
        let seq_id = core_model::ids::SeqId(seq);
        let lanes: Vec<_> = after
            .sequence(seq_id)
            .unwrap()
            .lanes
            .iter()
            .filter(|l| before.sequence(seq_id).unwrap().lane(l.id).is_none())
            .collect();
        assert_eq!(lanes.len(), 1);
        assert_eq!(lanes[0].midi_dest, Some(dests[0].id));
        assert!(lanes[0].co_producer);
        assert!(
            lanes[0].name.ends_with(" (Co-Producer)"),
            "{}",
            lanes[0].name
        );
        let strip = after
            .mixer()
            .strip(
                after
                    .mixer()
                    .find_kind(StripKind::Instrument(dests[0].id))
                    .unwrap(),
            )
            .unwrap();
        assert!(strip.co_producer);
        assert_eq!(strip.name, format!("{} (Co-Producer)", synth.name));
        let kind = s
            .lanes(seq)
            .unwrap()
            .into_iter()
            .find(|l| l.id == lanes[0].id.0)
            .unwrap()
            .kind;
        assert_eq!(kind, TrackKindRow::Instrument);

        // The Built-in Synth: the track track.new_instrument makes.
        s.run_mixer(
            "track.new_plugin_instrument".into(),
            vec![id("seq", seq), text("plugin", "built-in-synth")],
        )
        .unwrap();
        let ours = doc(s);
        let made = ours
            .sequence(seq_id)
            .unwrap()
            .lanes
            .iter()
            .find(|l| after.sequence(seq_id).unwrap().lane(l.id).is_none())
            .unwrap()
            .clone();
        // Multi-Q is not an instrument; nothing is added.
        let json = s.debug_document_json();
        assert_eq!(
            message(s.run_mixer(
                "track.new_plugin_instrument".into(),
                vec![id("seq", seq), text("plugin", "multi-q")],
            )),
            "Multi-Q is an effect, not an instrument."
        );
        assert_eq!(s.debug_document_json(), json);
        s.co_producer_leave();
        s.co_producer_end().unwrap();
        s.new_track(seq, TrackKindRow::Instrument, None).unwrap();
        let hand = doc(s)
            .sequence(seq_id)
            .unwrap()
            .lanes
            .iter()
            .find(|l| ours.sequence(seq_id).unwrap().lane(l.id).is_none())
            .unwrap()
            .clone();
        assert_eq!(made.midi_dest, hand.midi_dest);
        assert!(
            doc(s).instruments()[&made.midi_dest.unwrap()]
                .kind
                .is_builtin_synth()
        );
        assert_eq!(
            (made.input, made.monitor, made.audio_out),
            (hand.input, hand.monitor, hand.audio_out)
        );
        assert!(
            made.name.starts_with("Inst ") && made.co_producer,
            "{}",
            made.name
        );
        t.s.close().unwrap();
    }

    #[test]
    fn run_mixer_refuses_hostile_input() {
        if !in_temp_home("task4::run_mixer_refuses_hostile_input") {
            return;
        }
        let _g = serial();
        let t = song();
        let s = &t.s;
        let long = format!("clap:{}", "x".repeat(70_000));
        let before = s.debug_document_json();
        let cases: Vec<(&str, Vec<ControlArg>)> = vec![
            ("mixer.nope", vec![id("strip", t.kick)]),
            ("mixer.new_bus", vec![id("strip", t.kick)]),
            (
                "mixer.set_colour",
                vec![id("strip", t.kick), text("colour", "red")],
            ),
            ("mixer.set_strip", vec![text("gain_db", "-6")]),
            ("mixer.set_strip", vec![id("strip", t.kick)]),
            (
                "mixer.set_strip",
                vec![int("strip", u64::MAX as i64), text("gain_db", "-6")],
            ),
            (
                "mixer.set_strip",
                vec![int("strip", (1 << 53) - 1), text("gain_db", "-6")],
            ),
            (
                "mixer.set_strip",
                vec![text("strip", "1"), text("gain_db", "-6")],
            ),
            (
                "mixer.set_strip",
                vec![id("strip", t.kick), text("gain_db", "1e3")],
            ),
            (
                "mixer.set_strip",
                vec![id("strip", t.kick), text("gain_db", "13")],
            ),
            (
                "mixer.set_strip",
                vec![id("strip", t.kick), flag("mute", true), int("extra", 1)],
            ),
            (
                "mixer.add_insert",
                vec![id("strip", t.bass), text("plugin", &long)],
            ),
            (
                "mixer.add_insert",
                vec![id("strip", t.bass), text("plugin", "clap:a\0b")],
            ),
            (
                "mixer.add_insert",
                vec![
                    id("strip", t.bass),
                    text("plugin", "clap:vizdaw.test.synth4"),
                ],
            ),
            (
                "mixer.add_insert",
                vec![id("strip", t.bass), text("plugin", "built-in-synth")],
            ),
            (
                "mixer.set_eq",
                vec![id("strip", t.bass), text("plugin", "clap:vizdaw.test.none")],
            ),
            ("mixer.remove_insert", vec![id("slot", t.bass_eq)]),
            (
                "mixer.set_param",
                vec![id("slot", t.bass_eq), int("param", 0), text("value", "NaN")],
            ),
            ("mixer.set_send", vec![id("strip", t.kick), int("index", 1)]),
            (
                "mixer.add_send",
                vec![
                    id("strip", t.kick),
                    id("bus", t.drums),
                    text("level_db", "-1e3"),
                ],
            ),
            (
                "track.set_instrument",
                vec![int("seq", 0), int("lane", 0), text("plugin", &long)],
            ),
            (
                "track.set_instrument",
                vec![int("seq", 0), text("plugin", "built-in-synth")],
            ),
            (
                "track.set_instrument",
                vec![
                    int("seq", -1),
                    int("lane", 0),
                    text("plugin", "built-in-synth"),
                ],
            ),
            ("track.new_plugin_instrument", vec![text("plugin", &long)]),
            (
                "track.new_plugin_instrument",
                vec![int("seq", 999), text("plugin", "built-in-synth")],
            ),
            (
                "track.new_plugin_instrument",
                vec![text("plugin", "clap:vizdaw.test.gain")],
            ),
        ];
        for (which, args) in cases {
            let r = s.run_mixer(which.into(), args.clone());
            assert!(r.is_err(), "{which} {args:?}");
            assert_eq!(s.debug_document_json(), before, "{which}");
        }
        let shown = message(s.run_mixer(format!("mixer.{}", "x".repeat(70_000)), vec![]));
        assert!(shown.chars().count() < 200, "{shown}");
        t.s.close().unwrap();
    }

    // ---- Gap slice Task 16: sidechain, EQ removal, replace insert, mode ----

    const DUCKER_ID: &str = "vizdaw.test.ducker";

    /// Answers a sidechain input (or none) for every slot, so the
    /// translator's refusal can be asked without a running plug-in.
    struct Sidechain(Option<bool>);

    impl PluginLookup for Sidechain {
        fn resolve(&self, text: &str, want: PluginKind) -> Result<PluginRef, VizError> {
            resolve_plugin(text, want)
        }
        fn params(&self, _slot: PluginInstanceId) -> Option<Vec<ParamRow>> {
            None
        }
        fn has_sidechain_input(&self, _slot: PluginInstanceId) -> Option<bool> {
            self.0
        }
    }

    /// The ID of the one insert `strip` has that `known` lacks.
    fn new_insert(s: &Session, strip: u64, known: &[u64]) -> u64 {
        strip_row(s, strip)
            .inserts
            .iter()
            .map(|x| x.id)
            .find(|x| !known.contains(x))
            .expect("a new insert")
    }

    /// The song, a composer's ducker on Bass and Co-Producer's ducker and
    /// gain on Drums, all running; a request begun. Returns the song and
    /// those three slots.
    fn song_with_duckers() -> (Song, u64, u64, u64) {
        let t = song();
        let s = &t.s;
        let ducker = PluginRefRow::from(&catalog_ref(PluginFormat::Clap, DUCKER_ID));
        let known: Vec<u64> = strip_row(s, t.bass).inserts.iter().map(|x| x.id).collect();
        s.add_insert(t.bass, None, ducker).unwrap();
        let theirs = new_insert(s, t.bass, &known);
        s.co_producer_begin("duck the drums".into()).unwrap();
        for plugin in ["clap:vizdaw.test.ducker", "clap:vizdaw.test.gain"] {
            apply(
                s,
                vec![planned(
                    "mixer.add_insert",
                    vec![id("strip", t.drums), text("plugin", plugin)],
                )],
            );
        }
        let drums = strip_row(s, t.drums);
        let (own_ducker, own_gain) = (drums.inserts[0].id, drums.inserts[1].id);
        for slot in [theirs, own_ducker, own_gain] {
            wait_live(s, slot);
        }
        (t, theirs, own_ducker, own_gain)
    }

    #[test]
    fn sidechain_eq_removal_and_replace_build_and_preview() {
        if !in_temp_home("task4::sidechain_eq_removal_and_replace_build_and_preview") {
            return;
        }
        let _g = serial();
        let (t, theirs, own_ducker, own_gain) = song_with_duckers();
        let s = &t.s;
        let d = doc(s);
        let live = Sidechain(Some(true));
        let slot = PluginInstanceId;
        // Commands: a sidechain from a strip, and none.
        assert_eq!(
            built(
                &d,
                "mixer.set_sidechain",
                vec![id("slot", own_ducker), text("source", &t.kick.to_string())],
                &live
            )
            .unwrap(),
            vec![Command::Mixer(MixerCmd::SetSidechain {
                slot: slot(own_ducker),
                source: Some(StripId(t.kick)),
            })]
        );
        // Clearing needs no sidechain input: nothing is asked of the plug-in.
        assert_eq!(
            built(
                &d,
                "mixer.set_sidechain",
                vec![id("slot", own_gain), text("source", "none")],
                &Sidechain(Some(false))
            )
            .unwrap(),
            vec![Command::Mixer(MixerCmd::SetSidechain {
                slot: slot(own_gain),
                source: None,
            })]
        );
        // An EQ's slot takes a sidechain as an insert's does.
        assert_eq!(
            built(
                &d,
                "mixer.set_sidechain",
                vec![id("slot", t.bass_eq), text("source", &t.kick.to_string())],
                &live
            )
            .unwrap(),
            vec![Command::Mixer(MixerCmd::SetSidechain {
                slot: slot(t.bass_eq),
                source: Some(StripId(t.kick)),
            })]
        );
        // `none` removes the EQ.
        assert_eq!(
            built(
                &d,
                "mixer.set_eq",
                vec![id("strip", t.bass), text("plugin", "none")],
                &live
            )
            .unwrap(),
            vec![Command::Mixer(MixerCmd::SetEq {
                strip: StripId(t.bass),
                plugin: None,
            })]
        );
        // Replace: out and in at the slot's own place.
        let gain = catalog_ref(PluginFormat::Clap, GAIN_ID);
        let two = core_model::command::apply(
            &d,
            &Command::Mixer(MixerCmd::AddInsert {
                strip: StripId(t.bass),
                index: None,
                plugin: gain.clone(),
            }),
        )
        .unwrap()
        .doc;
        let ids: Vec<u64> = two
            .mixer()
            .strip(StripId(t.bass))
            .unwrap()
            .inserts
            .iter()
            .map(|x| x.id.0)
            .collect();
        assert_eq!(ids.len(), 3);
        for (index, old) in ids.iter().enumerate() {
            assert_eq!(
                built(
                    &two,
                    "mixer.replace_insert",
                    vec![id("slot", *old), text("plugin", "clap:vizdaw.test.gain")],
                    &live
                )
                .unwrap(),
                vec![
                    Command::Mixer(MixerCmd::RemoveInsert { slot: slot(*old) }),
                    Command::Mixer(MixerCmd::AddInsert {
                        strip: StripId(t.bass),
                        index: Some(index),
                        plugin: gain.clone(),
                    }),
                ],
                "slot {old}"
            );
        }
        // The mode: every strip (master last), or the ones named.
        let every: Vec<StripId> = {
            let m = d.mixer();
            m.order().iter().copied().chain([m.master()]).collect()
        };
        assert_eq!(
            built(
                &d,
                "automation.set_mode",
                vec![text("strips", "all"), text("mode", "touch")],
                &live
            )
            .unwrap(),
            vec![Command::Mixer(MixerCmd::SetAutomationMode {
                strips: every,
                mode: core_model::automation::AutomationMode::Touch,
            })]
        );
        assert_eq!(
            built(
                &d,
                "automation.set_mode",
                vec![
                    text("strips", &format!("{},{}", t.kick, t.drums)),
                    text("mode", "off")
                ],
                &live
            )
            .unwrap(),
            vec![Command::Mixer(MixerCmd::SetAutomationMode {
                strips: vec![StripId(t.kick), StripId(t.drums)],
                mode: core_model::automation::AutomationMode::Off,
            })]
        );

        // Who says yes: the strip decides.
        let ask = |plan: PlannedRow| s.co_producer_preview(vec![plan]).unwrap();
        let sidechain = |slot: u64| {
            planned(
                "mixer.set_sidechain",
                vec![id("slot", slot), text("source", &t.kick.to_string())],
            )
        };
        // Free on Co-Producer's own bus.
        let p = ask(sidechain(own_ducker));
        assert!(!p.needs_yes, "{p:?}");
        assert_eq!(
            items(&p),
            vec![(
                "Strip Drums (Co-Producer)".into(),
                "insert Test Ducker sidechain none → Kick".into(),
                false
            )]
        );
        // Asks on the composer's strip.
        let p = ask(sidechain(theirs));
        assert!(p.needs_yes, "{p:?}");
        assert_eq!(
            items(&p),
            vec![(
                "Strip Bass".into(),
                "insert Test Ducker sidechain none → Kick".into(),
                true
            )]
        );
        // A plug-in with no sidechain input is refused at the preview.
        let refused = message(s.co_producer_preview(vec![sidechain(own_gain)]));
        assert!(
            refused.contains("That plug-in has no sidechain input."),
            "{refused}"
        );
        // EQ removal.
        let none = |strip: u64| {
            planned(
                "mixer.set_eq",
                vec![id("strip", strip), text("plugin", "none")],
            )
        };
        let p = ask(none(t.bass));
        assert!(p.needs_yes, "{p:?}");
        assert_eq!(
            items(&p),
            vec![("Strip Bass".into(), "EQ Multi-Q deleted".into(), true)]
        );
        // Replace.
        let replace = |slot: u64| {
            planned(
                "mixer.replace_insert",
                vec![id("slot", slot), text("plugin", "multi-q")],
            )
        };
        let p = ask(replace(own_gain));
        assert!(!p.needs_yes, "{p:?}");
        assert_eq!(
            items(&p),
            vec![(
                "Strip Drums (Co-Producer)".into(),
                "insert Multi-Q added at 2, insert Test Gain deleted".into(),
                false
            )]
        );
        let p = ask(replace(t.bass_insert));
        assert!(p.needs_yes, "{p:?}");
        s.co_producer_end().unwrap();
        t.s.close().unwrap();
    }

    /// Replacing an insert with saved state takes it away and Undo brings
    /// it back with that state, at its place; a slot with automation on it
    /// is refused, so no lane is left pointing at a removed instance.
    #[test]
    fn replace_insert_undoes_with_its_state_and_leaves_no_dangling_automation() {
        if !in_temp_home(
            "task4::replace_insert_undoes_with_its_state_and_leaves_no_dangling_automation",
        ) {
            return;
        }
        let _g = serial();
        let t = song();
        let s = &t.s;
        wait_live(s, t.bass_insert);
        // A value the insert holds.
        s.run_mixer(
            "mixer.set_param".into(),
            vec![
                id("slot", t.bass_insert),
                int("param", 0),
                text("value", "0.25"),
            ],
        )
        .unwrap();
        let before = doc(s);
        let old = before
            .plugin_slot(PluginInstanceId(t.bass_insert))
            .unwrap()
            .clone();
        s.run_mixer(
            "mixer.replace_insert".into(),
            vec![id("slot", t.bass_insert), text("plugin", "multi-q")],
        )
        .unwrap();
        let after = doc(s);
        assert!(after.plugin_slot(PluginInstanceId(t.bass_insert)).is_none());
        let row = strip_row(s, t.bass);
        assert_eq!(row.inserts.len(), 1);
        assert_ne!(row.inserts[0].id, t.bass_insert);
        assert_eq!(row.inserts[0].plugin.name, "Multi-Q");
        assert_eq!(
            s.snapshot().unwrap().undo_label.as_deref(),
            Some("Replace Insert")
        );
        s.undo().unwrap();
        let back = doc(s);
        let restored = back
            .plugin_slot(PluginInstanceId(t.bass_insert))
            .expect("the old instance is back");
        assert_eq!(restored.plugin, old.plugin);
        assert_eq!(restored.params, old.params);
        assert!(restored.state.is_some(), "its state came back");
        assert_eq!(strip_row(s, t.bass).inserts[0].id, t.bass_insert);
        // Automation riding the insert, or the EQ: refused.
        let seq = *back.sequences().keys().next().unwrap();
        let mut automated = back.clone();
        for slot in [t.bass_insert, t.bass_eq] {
            automated = core_model::command::apply(
                &automated,
                &Command::WriteAutomation(core_model::command::AutomationWrite {
                    seq,
                    target: core_model::automation::AutomationTarget::PluginParam(
                        PluginInstanceId(slot),
                        ParamId(0),
                    ),
                    start: core_model::time::Tick(0),
                    end: core_model::time::Tick(100),
                    points: vec![
                        (core_model::time::Tick(0), 0.5),
                        (core_model::time::Tick(100), 0.25),
                    ],
                    shape: core_model::shape::SegmentShape::Straight,
                    end_shape: core_model::shape::SegmentShape::Straight,
                    lane_name: format!("Param {slot}"),
                }),
            )
            .unwrap()
            .doc;
        }
        let host = Sidechain(Some(true));
        for (which, args) in [
            (
                "mixer.replace_insert",
                vec![id("slot", t.bass_insert), text("plugin", "multi-q")],
            ),
            (
                "mixer.set_eq",
                vec![id("strip", t.bass), text("plugin", "none")],
            ),
        ] {
            let e = message(built(&automated, which, args, &host));
            assert!(
                e.contains("has automation on its parameters"),
                "{which}: {e}"
            );
        }
        t.s.close().unwrap();
    }

    #[test]
    fn automation_mode_on_own_strips_needs_no_yes() {
        if !in_temp_home("task4::automation_mode_on_own_strips_needs_no_yes") {
            return;
        }
        let _g = serial();
        let t = song();
        let s = &t.s;
        s.co_producer_begin("arm the drums".into()).unwrap();
        let mode = |strips: String, mode: &str| {
            planned(
                "automation.set_mode",
                vec![text("strips", &strips), text("mode", mode)],
            )
        };
        // Co-Producer's own strip: free, and said plainly.
        let own = mode(t.drums.to_string(), "touch");
        let p = s.co_producer_preview(vec![own.clone()]).unwrap();
        assert!(!p.needs_yes, "{p:?}");
        assert_eq!(
            items(&p),
            vec![(
                "Strip Drums (Co-Producer)".into(),
                "automation mode Read → Touch".into(),
                false
            )]
        );
        // The composer's strip, alone or among its own, and `all`: asks.
        for strips in [
            t.kick.to_string(),
            format!("{},{}", t.drums, t.kick),
            "all".to_string(),
        ] {
            let p = s
                .co_producer_preview(vec![mode(strips.clone(), "touch")])
                .unwrap();
            assert!(p.needs_yes, "{strips}: {p:?}");
            assert!(
                p.items
                    .iter()
                    .any(|i| i.composers_work && i.thing == "Strip Kick"),
                "{strips}: {p:?}"
            );
        }
        // The run is the preview's: the drums take the mode, nothing else.
        apply(s, vec![own]);
        let d = doc(s);
        use core_model::automation::AutomationMode::{Read, Touch};
        assert_eq!(d.mixer().strip(StripId(t.drums)).unwrap().automation, Touch);
        assert_eq!(d.mixer().strip(StripId(t.kick)).unwrap().automation, Read);
        s.co_producer_end().unwrap();
        t.s.close().unwrap();
    }

    #[test]
    fn mixer_extras_refuse_hostile_input() {
        if !in_temp_home("task4::mixer_extras_refuse_hostile_input") {
            return;
        }
        let _g = serial();
        let (t, theirs, _own_ducker, own_gain) = song_with_duckers();
        let s = &t.s;
        let before = s.debug_document_json();
        let (kick, bass) = (t.kick.to_string(), t.bass.to_string());
        // Kick's own slot: an instrument's, not a chain's.
        let instrument = s
            .plugin_slots()
            .unwrap()
            .into_iter()
            .find(|r| r.instrument)
            .unwrap()
            .id;
        let cases: Vec<(&str, Vec<ControlArg>, &str)> = vec![
            // An unknown slot, a slot that is not an insert or a chain slot.
            (
                "mixer.set_sidechain",
                vec![id("slot", 9999), text("source", &kick)],
                "slot",
            ),
            (
                "mixer.set_sidechain",
                vec![id("slot", instrument), text("source", &kick)],
                "instrument",
            ),
            (
                "mixer.replace_insert",
                vec![id("slot", 9999), text("plugin", "multi-q")],
                "slot",
            ),
            (
                "mixer.replace_insert",
                vec![id("slot", t.bass_eq), text("plugin", "multi-q")],
                "not an insert",
            ),
            // An unknown strip as the source, a non-ID, a negative one.
            (
                "mixer.set_sidechain",
                vec![id("slot", theirs), text("source", "9999")],
                "strip",
            ),
            (
                "mixer.set_sidechain",
                vec![id("slot", theirs), text("source", "abc")],
                "source",
            ),
            (
                "mixer.set_sidechain",
                vec![id("slot", theirs), text("source", "-1")],
                "source",
            ),
            (
                "mixer.set_sidechain",
                vec![id("slot", theirs), text("source", "")],
                "source",
            ),
            (
                "mixer.set_sidechain",
                vec![id("slot", theirs), int("source", 1)],
                "source",
            ),
            // A strip as its own sidechain.
            (
                "mixer.set_sidechain",
                vec![id("slot", theirs), text("source", &bass)],
                "own sidechain",
            ),
            // A plug-in with no sidechain input.
            (
                "mixer.set_sidechain",
                vec![id("slot", own_gain), text("source", &kick)],
                "no sidechain input",
            ),
            (
                "mixer.set_sidechain",
                vec![id("slot", t.bass_insert), text("source", &kick)],
                "no sidechain input",
            ),
            // An unknown plug-in, an instrument, `none` as a replacement.
            (
                "mixer.replace_insert",
                vec![
                    id("slot", own_gain),
                    text("plugin", "clap:vizdaw.test.none"),
                ],
                "plug-in",
            ),
            (
                "mixer.replace_insert",
                vec![
                    id("slot", own_gain),
                    text("plugin", "clap:vizdaw.test.synth4"),
                ],
                "instrument",
            ),
            (
                "mixer.replace_insert",
                vec![id("slot", own_gain), text("plugin", "none")],
                "plugin",
            ),
            // An unknown strip.
            (
                "mixer.set_eq",
                vec![id("strip", 9999), text("plugin", "none")],
                "strip",
            ),
            // The mode.
            (
                "automation.set_mode",
                vec![text("strips", &kick), text("mode", "x")],
                "mode",
            ),
            (
                "automation.set_mode",
                vec![text("strips", "9999"), text("mode", "touch")],
                "strip",
            ),
            (
                "automation.set_mode",
                vec![
                    text("strips", &format!("{kick},9999")),
                    text("mode", "touch"),
                ],
                "strip",
            ),
            (
                "automation.set_mode",
                vec![text("strips", "kick"), text("mode", "touch")],
                "strips",
            ),
            (
                "automation.set_mode",
                vec![text("strips", ""), text("mode", "touch")],
                "strips",
            ),
            ("automation.set_mode", vec![text("mode", "touch")], "strips"),
        ];
        for (which, args, words) in cases {
            match s.run_mixer(which.into(), args.clone()) {
                Err(VizError::Model { message }) => {
                    assert!(message.contains(words), "{which} {args:?}: {message}");
                }
                other => panic!("{which} {args:?}: {other:?}"),
            }
            assert_eq!(s.debug_document_json(), before, "{which} {args:?}");
        }
        // The EQ goes once; a second removal is refused and changes nothing.
        s.run_mixer(
            "mixer.set_eq".into(),
            vec![id("strip", t.bass), text("plugin", "none")],
        )
        .unwrap();
        assert!(strip_row(s, t.bass).eq.is_none());
        let after = s.debug_document_json();
        match s.run_mixer(
            "mixer.set_eq".into(),
            vec![id("strip", t.bass), text("plugin", "none")],
        ) {
            Err(VizError::Model { message }) => {
                assert!(message.contains("has no EQ"), "{message}");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(s.debug_document_json(), after);
        // Undo puts the EQ back.
        s.undo().unwrap();
        assert!(strip_row(s, t.bass).eq.is_some());
        s.co_producer_end().unwrap();
        t.s.close().unwrap();
    }

    // ---- track.set_instrument (stems import Task 8) ----

    const SET_INSTRUMENT: &str = "track.set_instrument";
    const SET_INSTRUMENT_TITLE: &str = "Set Track Instrument";

    /// Sequence "Test Song": the MIDI tracks Keys (with notes) and Bass,
    /// with no destination, and the audio track Vocals, all the composer's.
    struct Stems {
        s: Arc<Session>,
        seq: SeqId,
        keys: LaneId,
        bass: LaneId,
        vocals: LaneId,
    }

    fn stems_builder() -> (Builder, SeqId, [LaneId; 3]) {
        let mut b = Builder::new();
        let (seq, keys) = b.sequence("Test Song", "Keys", None).unwrap();
        b.notes(seq, keys, &[(0, 60, 0x8000, 100), (480, 64, 0x8000, 100)])
            .unwrap();
        let bass = b.lane(seq, "Bass", None).unwrap();
        let vocals = b.lane(seq, "Vocals", None).unwrap();
        let added = b
            .run(Command::Routing(RoutingCmd::AddOutput {
                name: "Vocals".into(),
                reference: "audio:1-2".into(),
            }))
            .unwrap();
        let output = added.created.iter().find_map(|id| match id {
            AnyId::Output(o) => Some(*o),
            _ => None,
        });
        assert!(output.is_some());
        b.run(Command::Lane(LaneCmd::SetOutput {
            seq,
            lane: vocals,
            output,
        }))
        .unwrap();
        (b, seq, [keys, bass, vocals])
    }

    fn stems() -> Stems {
        let (b, seq, [keys, bass, vocals]) = stems_builder();
        Stems {
            s: Session::from_document(b.finish()).unwrap(),
            seq,
            keys,
            bass,
            vocals,
        }
    }

    fn play(seq: SeqId, lane: LaneId, plugin: &str) -> Vec<ControlArg> {
        vec![id("seq", seq.0), id("lane", lane.0), text("plugin", plugin)]
    }

    fn mute(s: &Session, seq: SeqId, lane: LaneId, on: bool) {
        s.edit(
            vizdaw_ffi::EditCommand::Lane {
                edit: vizdaw_ffi::LaneEdit::SetFlags {
                    seq: seq.0,
                    lane: lane.0,
                    mute: Some(on),
                    solo: None,
                    arm: None,
                },
            },
            None,
        )
        .unwrap();
    }

    /// One undo step: the instrument, named after its plug-in, the track's
    /// destination and its mute. No other track and no strip there was
    /// changes, and Undo puts the track back.
    #[test]
    fn set_instrument_is_one_step_and_mutes() {
        if !in_temp_home("task4::set_instrument_is_one_step_and_mutes") {
            return;
        }
        let _g = serial();
        let t = stems();
        let s = &t.s;
        let synth = catalog_ref(PluginFormat::Clap, SYNTH);
        let before = doc(s);
        let fake = Fake {
            slot: 0,
            running: false,
        };
        let lane_cmds = |lane, dest| {
            [
                Command::Lane(LaneCmd::SetDest {
                    seq: t.seq,
                    lane,
                    dest: Some(dest),
                }),
                Command::Lane(LaneCmd::SetFlags {
                    seq: t.seq,
                    lane,
                    mute: Some(true),
                    solo: None,
                    arm: None,
                }),
            ]
        };
        let next = DestId(before.counters().dest);
        let mut want = vec![Command::Routing(RoutingCmd::AddDestination {
            name: synth.name.clone(),
            kind: DestKind::PluginInstrument {
                slot: PluginSlot::new(PluginInstanceId(0), synth.clone()),
            },
            default_patch: None,
        })];
        want.extend(lane_cmds(t.keys, next));
        let args = || play(t.seq, t.keys, "clap:vizdaw.test.synth4");
        assert_eq!(built(&before, SET_INSTRUMENT, args(), &fake).unwrap(), want);

        s.run_mixer(SET_INSTRUMENT.into(), args()).unwrap();
        assert_eq!(
            s.snapshot().unwrap().undo_label.as_deref(),
            Some(SET_INSTRUMENT_TITLE)
        );
        let after = doc(s);
        let mut expected = before.lane(t.seq, t.keys).unwrap().clone();
        expected.midi_dest = Some(next);
        expected.mute = true;
        assert_eq!(after.lane(t.seq, t.keys).unwrap(), &expected);
        assert_eq!(after.instruments()[&next].name, synth.name);
        assert!(matches!(
            &after.instruments()[&next].kind,
            DestKind::PluginInstrument { slot } if slot.plugin == synth
        ));
        for lane in [t.bass, t.vocals] {
            assert_eq!(after.lane(t.seq, lane), before.lane(t.seq, lane));
        }
        for (strip, was) in before.mixer().strips() {
            assert_eq!(after.mixer().strip(*strip).unwrap(), was);
        }
        let made = after
            .mixer()
            .find_kind(StripKind::Instrument(next))
            .unwrap();
        assert!(!after.mixer().strip(made).unwrap().mute);
        s.undo().unwrap();
        let undone = doc(s);
        assert_eq!(undone.lane(t.seq, t.keys), before.lane(t.seq, t.keys));
        assert!(undone.instruments().is_empty());
        assert_eq!(s.snapshot().unwrap().undo_label, None, "one step");

        // The first Built-in Synth there is, else a new one.
        let built_in = |lane| play(t.seq, lane, "built-in-synth");
        s.run_mixer(SET_INSTRUMENT.into(), built_in(t.keys))
            .unwrap();
        let d = doc(s);
        let dest = d.lane(t.seq, t.keys).unwrap().midi_dest.unwrap();
        assert!(d.instruments()[&dest].kind.is_builtin_synth());
        assert_eq!(d.instruments()[&dest].name, "Built-in Synth");
        assert_eq!(
            built(&d, SET_INSTRUMENT, built_in(t.bass), &fake).unwrap(),
            lane_cmds(t.bass, dest)
        );
        s.run_mixer(SET_INSTRUMENT.into(), built_in(t.bass))
            .unwrap();
        let d = doc(s);
        assert_eq!(d.lane(t.seq, t.bass).unwrap().midi_dest, Some(dest));
        assert!(d.lane(t.seq, t.bass).unwrap().mute);
        assert_eq!(d.instruments().len(), 1);

        // Busy while an edit is open.
        s.undo().unwrap();
        s.begin_edit("Drag".into()).unwrap();
        assert!(matches!(
            s.run_mixer(SET_INSTRUMENT.into(), built_in(t.bass)),
            Err(VizError::Busy { .. })
        ));
        s.end_edit().unwrap();
        s.close().unwrap();
    }

    #[test]
    fn an_already_muted_track_stays_muted() {
        if !in_temp_home("task4::an_already_muted_track_stays_muted") {
            return;
        }
        let _g = serial();
        let t = stems();
        let s = &t.s;
        mute(s, t.seq, t.keys, true);
        s.co_producer_begin("choose synths".into()).unwrap();
        let args = play(t.seq, t.keys, "built-in-synth");
        let p = s
            .co_producer_preview(vec![planned(SET_INSTRUMENT, args.clone())])
            .unwrap();
        assert_eq!(
            items(&p)[0],
            (
                "Track 1, Keys".into(),
                "instrument none → Built-in Synth".into(),
                true
            )
        );
        s.co_producer_end().unwrap();
        s.run_mixer(SET_INSTRUMENT.into(), args).unwrap();
        let lane = |s: &Session| doc(s).lane(t.seq, t.keys).unwrap().clone();
        assert!(lane(s).mute && lane(s).midi_dest.is_some());
        s.undo().unwrap();
        assert!(lane(s).mute && lane(s).midi_dest.is_none());
        s.close().unwrap();
    }

    /// Two tracks given `built-in-synth` in one plan, in a song with no
    /// synth: the preview and the apply agree, one Built-in Synth is made
    /// and both tracks play it.
    #[test]
    fn two_built_in_synths_in_one_plan_share_one_synth() {
        if !in_temp_home("task4::two_built_in_synths_in_one_plan_share_one_synth") {
            return;
        }
        let _g = serial();
        let t = stems();
        let s = &t.s;
        assert!(doc(s).instruments().is_empty());
        s.co_producer_begin("choose synths".into()).unwrap();
        let plan = vec![
            planned(SET_INSTRUMENT, play(t.seq, t.keys, "built-in-synth")),
            planned(SET_INSTRUMENT, play(t.seq, t.bass, "built-in-synth")),
        ];
        let p = s.co_producer_preview(plan.clone()).unwrap();
        assert_eq!(
            items(&p),
            [
                (
                    "Track 1, Keys".to_string(),
                    "instrument none \u{2192} Built-in Synth, muted".to_string(),
                    true
                ),
                (
                    "Strip Built-in Synth (Co-Producer)".to_string(),
                    "added".to_string(),
                    false
                ),
                (
                    "Track 2, Bass".to_string(),
                    "instrument none \u{2192} Built-in Synth, muted".to_string(),
                    true
                ),
            ]
        );
        take_with(s, p.token, &plan, CoProducerApproval::Sheet).unwrap();
        let d = doc(s);
        assert_eq!(d.instruments().len(), 1, "one synth is made");
        let (dest, made) = d.instruments().iter().next().unwrap();
        assert!(made.kind.is_builtin_synth());
        for lane in [t.keys, t.bass] {
            let l = d.lane(t.seq, lane).unwrap();
            assert_eq!(l.midi_dest, Some(*dest));
            assert!(l.mute);
        }
        assert_eq!(d.lane(t.seq, t.vocals), doc(s).lane(t.seq, t.vocals));
        s.co_producer_end().unwrap();
        s.close().unwrap();
    }

    /// Refused from the document, before a plug-in is looked for; nothing
    /// changes.
    #[test]
    fn it_refuses_audio_tracks_and_tracks_with_a_destination() {
        struct NoHost;
        impl PluginLookup for NoHost {
            fn resolve(&self, text: &str, _: PluginKind) -> Result<PluginRef, VizError> {
                panic!("{text} was looked for")
            }
            fn params(&self, _: PluginInstanceId) -> Option<Vec<ParamRow>> {
                None
            }
        }
        if !in_temp_home("task4::it_refuses_audio_tracks_and_tracks_with_a_destination") {
            return;
        }
        let _g = serial();
        let (mut b, seq, [keys, _, vocals]) = stems_builder();
        let module = b.dest("Module", "port:Module", 0).unwrap();
        let synth = b.dest("Built-in Synth", "builtin:synth", 0).unwrap();
        let (plugin, _) = b
            .plugin_dest("Lead", catalog_ref(PluginFormat::Clap, SYNTH))
            .unwrap();
        let strings = b.lane(seq, "Strings", Some(module)).unwrap();
        let pads = b.lane(seq, "Pads", Some(synth)).unwrap();
        let lead = b.lane(seq, "Lead", Some(plugin)).unwrap();
        let s = Session::from_document(b.finish()).unwrap();
        s.co_producer_begin("choose synths".into()).unwrap();
        let before = s.debug_document_json();
        let has = |name: &str| format!("{name} already has an instrument or a MIDI destination.");
        for (seq, lane, want) in [
            (seq, vocals, "Audio tracks play no instrument.".into()),
            (seq, strings, has("Strings")),
            (seq, pads, has("Pads")),
            (seq, lead, has("Lead")),
            (
                seq,
                LaneId(999),
                format!("Sequence {} has no track 999.", seq.0),
            ),
            (
                SeqId(999),
                keys,
                format!("Sequence 999 has no track {}.", keys.0),
            ),
        ] {
            for plugin in ["clap:vizdaw.test.synth4", "built-in-synth"] {
                let args = play(seq, lane, plugin);
                assert_eq!(
                    message(built(&doc(&s), SET_INSTRUMENT, args.clone(), &NoHost)),
                    want
                );
                assert_eq!(
                    message(s.co_producer_preview(vec![planned(SET_INSTRUMENT, args.clone())])),
                    want
                );
                assert_eq!(message(s.run_mixer(SET_INSTRUMENT.into(), args)), want);
                assert_eq!(s.debug_document_json(), before, "{want}");
            }
        }
        // An effect is no instrument.
        let args = play(seq, keys, "clap:vizdaw.test.gain");
        assert_eq!(
            message(s.run_mixer(SET_INSTRUMENT.into(), args)),
            "Test Gain is an effect, not an instrument."
        );
        assert_eq!(s.debug_document_json(), before);
        s.co_producer_end().unwrap();
        s.close().unwrap();
    }

    /// The composer's own MIDI track asks; one Co-Producer made does not.
    /// The preview changes nothing.
    #[test]
    fn the_preview_asks_about_the_composers_track() {
        if !in_temp_home("task4::the_preview_asks_about_the_composers_track") {
            return;
        }
        let _g = serial();
        let t = stems();
        let s = &t.s;
        let synth = catalog_ref(PluginFormat::Clap, SYNTH).name;
        s.co_producer_begin("choose synths".into()).unwrap();
        s.co_producer_enter(STAMP.into()).unwrap();
        s.new_track(t.seq.0, TrackKindRow::Midi, None).unwrap();
        s.co_producer_leave();
        let before = s.debug_document_json();
        let preview = |lane| {
            s.co_producer_preview(vec![planned(
                SET_INSTRUMENT,
                play(t.seq, lane, "clap:vizdaw.test.synth4"),
            )])
            .unwrap()
        };
        let change = format!("instrument none → {synth}, muted");
        let strip = (
            format!("Strip {synth} (Co-Producer)"),
            "added".to_string(),
            false,
        );
        let p = preview(t.keys);
        assert!(p.needs_yes);
        assert_eq!(
            items(&p),
            [
                ("Track 1, Keys".to_string(), change.clone(), true),
                strip.clone()
            ]
        );
        assert_eq!(s.debug_document_json(), before);
        let d = doc(s);
        let ours = d.sequence(t.seq).unwrap().lanes.last().unwrap();
        assert!(ours.co_producer);
        let p = preview(ours.id);
        assert!(!p.needs_yes, "{p:?}");
        assert_eq!(
            items(&p),
            [(format!("Track 4, {}", ours.name), change, false), strip]
        );
        assert_eq!(s.debug_document_json(), before);
        s.co_producer_end().unwrap();
        s.close().unwrap();
    }

    /// Two commands in one plan: two tracks, each with an instrument of its
    /// own, as the preview said, in the request's one step.
    #[test]
    fn the_apply_matches_the_preview() {
        if !in_temp_home("task4::the_apply_matches_the_preview") {
            return;
        }
        let _g = serial();
        let t = stems();
        let s = &t.s;
        s.co_producer_begin("choose synths".into()).unwrap();
        let plan: Vec<PlannedRow> = [t.keys, t.bass]
            .map(|lane| planned(SET_INSTRUMENT, play(t.seq, lane, "clap:vizdaw.test.synth4")))
            .to_vec();
        let p = s.co_producer_preview(plan.clone()).unwrap();
        assert!(p.needs_yes);
        let start = doc(s);
        take_and_run(s, p.token, &plan).unwrap();
        let end = doc(s);
        let mut said: Vec<(String, String)> =
            p.items.into_iter().map(|i| (i.thing, i.change)).collect();
        let mut done: Vec<(String, String)> = core_model::diff::describe(&start, &end)
            .into_iter()
            .map(|i| (i.thing, i.change))
            .collect();
        said.sort();
        done.sort();
        assert_eq!(said, done);
        assert_eq!(said.len(), 4, "two tracks, two strips: {said:?}");
        let dest = |lane| end.lane(t.seq, lane).unwrap().midi_dest.unwrap();
        assert_ne!(dest(t.keys), dest(t.bass));
        assert_eq!(end.instruments().len(), 2);
        assert_eq!(end.lane(t.seq, t.vocals), start.lane(t.seq, t.vocals));
        s.co_producer_end().unwrap();
        s.undo().unwrap();
        for lane in [t.keys, t.bass] {
            assert_eq!(doc(s).lane(t.seq, lane), start.lane(t.seq, lane));
        }
        s.close().unwrap();
    }

    /// While recording it is Busy and changes nothing; the mixer's own
    /// edits still run. It runs after Stop.
    #[test]
    fn recording_is_busy() {
        if !in_temp_home("task4::recording_is_busy") {
            return;
        }
        let _g = serial();
        let dir = tempfile::tempdir().unwrap();
        let (mut b, seq, [keys, bass, _]) = stems_builder();
        b.run(Command::Lane(LaneCmd::SetInput {
            seq,
            lane: bass,
            input: Some(core_model::lane::LaneInput::Midi {
                port: None,
                channel: None,
            }),
        }))
        .unwrap();
        b.run(Command::Lane(LaneCmd::SetFlags {
            seq,
            lane: bass,
            mute: None,
            solo: None,
            arm: Some(true),
        }))
        .unwrap();
        b.run(Command::Sequence(SequenceCmd::SetLength {
            seq,
            length: SeqLength::Locked(core_model::time::Tick(64 * 960)),
        }))
        .unwrap();
        let s = Session::from_document(b.finish()).unwrap();
        s.debug_set_trash_dir(Some(dir.path().join("Trash").display().to_string()));
        s.record(
            seq.0,
            vizdaw_ffi::RecordSpecRow {
                replace: false,
                punch: None,
                looped: false,
                count_in_bars: 0,
                pre_roll_bars: 0,
                passes_as_takes: false,
            },
        )
        .unwrap();
        let before = doc(&s);
        let run = || s.run_mixer(SET_INSTRUMENT.into(), play(seq, keys, "built-in-synth"));
        match run() {
            Err(VizError::Busy { message }) => {
                assert_eq!(message, vizdaw_ffi::session::RECORDING_LANES)
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(doc(&s), before);
        let vocals = strip_id(&s, "Vocals");
        s.run_mixer(
            "mixer.set_strip".into(),
            vec![id("strip", vocals), text("gain_db", "-3")],
        )
        .unwrap();
        s.stop().unwrap();
        let start = Instant::now();
        while let Err(e) = run() {
            assert!(matches!(e, VizError::Busy { .. }), "{e}");
            assert!(start.elapsed() < Duration::from_secs(20), "still busy");
            s.idle().unwrap();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(doc(&s).lane(seq, keys).unwrap().mute);
        s.close().unwrap();
    }

    /// The user's presets by command and by Co-Producer (own presets Task
    /// 6). Every song has a support folder and a Trash of its own.
    mod own_presets {
        use super::*;
        use vizdaw_ffi::presets::{PresetFile, PresetName, PresetStore};
        use vizdaw_ffi::recovery::set_support_dir;

        const LOAD: &str = "mixer.load_preset";
        const SAVE: &str = "mixer.save_preset";
        const RENAME: &str = "mixer.rename_preset";
        const DELETE: &str = "mixer.delete_preset";
        const PREVIEW_AGAIN: &str = "The preset \"Bass\" changed since the preview; preview again.";

        struct World {
            t: Song,
            support: tempfile::TempDir,
            trash: tempfile::TempDir,
            /// A Compressor on the composer's strip Bass, and one on
            /// Co-Producer's Drums.
            comp: u64,
            own: u64,
        }

        fn world() -> World {
            let support = tempfile::tempdir().unwrap();
            set_support_dir(support.path().to_string_lossy().into_owned()).unwrap();
            let trash = tempfile::tempdir().unwrap();
            let t = song();
            let dir = trash.path().to_string_lossy().into_owned();
            t.s.debug_set_trash_dir(Some(dir));
            let add = |strip: u64| {
                let had: Vec<u64> = strip_row(&t.s, strip)
                    .inserts
                    .iter()
                    .map(|i| i.id)
                    .collect();
                t.s.run_mixer(
                    "mixer.add_insert".into(),
                    vec![id("strip", strip), text("plugin", "builtin:compressor")],
                )
                .unwrap();
                let now = strip_row(&t.s, strip).inserts;
                now.iter().find(|i| !had.contains(&i.id)).unwrap().id
            };
            let (comp, own) = (add(t.bass), add(t.drums));
            for slot in [comp, own, t.bass_insert] {
                wait_live(&t.s, slot);
            }
            World {
                t,
                support,
                trash,
                comp,
                own,
            }
        }

        impl World {
            fn run(&self, id: &str, args: Vec<ControlArg>) -> Result<(), VizError> {
                self.t.s.run_mixer(id.into(), args).map(|_| ())
            }

            /// Threshold of the Compressor on Bass, in the song.
            fn threshold(&self) -> Option<f64> {
                let d = doc(&self.t.s);
                let slot = d.plugin_slot(PluginInstanceId(self.comp)).unwrap();
                slot.params.get(&ParamId(1)).copied()
            }

            fn turn(&self, v: f64) {
                let p = vizdaw_ffi::ParamValue { id: 1, value: v };
                self.t.s.commit_params(self.comp, vec![p]).unwrap();
            }

            /// "Bass" with −33 dB, then the control at −9.
            fn bass(&self) {
                self.turn(-33.0);
                self.run(SAVE, named(self.comp, "Bass")).unwrap();
                self.turn(-9.0);
            }

            fn store(&self) -> PresetStore {
                PresetStore::new(
                    self.support.path().join("Presets"),
                    Some(self.trash.path().to_path_buf()),
                )
            }

            fn plugin(&self, slot: u64) -> PluginRef {
                let d = doc(&self.t.s);
                d.plugin_slot(PluginInstanceId(slot))
                    .unwrap()
                    .plugin
                    .clone()
            }

            fn names(&self) -> Vec<String> {
                self.t.s.co_producer_params(self.comp).unwrap().your_presets
            }

            /// Another running copy puts another sound in "Bass".
            fn elsewhere(&self) {
                let name = PresetName::new("Bass").unwrap();
                let (mut file, mark) = self
                    .store()
                    .load(&self.plugin(self.comp), &name, None)
                    .unwrap();
                let was = file.params.get(&ParamId(1)).copied();
                file.params.insert(ParamId(1), was.unwrap_or(-33.0) - 1.0);
                self.store().save(&file, Some(mark)).unwrap();
            }

            fn trashed(&self) -> usize {
                std::fs::read_dir(self.trash.path()).unwrap().count()
            }

            fn lines(&self, plan: &[PlannedRow]) -> (Vec<String>, bool) {
                let p = self.t.s.co_producer_preview(plan.to_vec()).unwrap();
                (p.items.iter().map(|i| i.line()).collect(), p.needs_yes)
            }

            /// What Co-Producer does without a preview (class Add).
            fn directly(&self, id: &str, args: Vec<ControlArg>) -> Result<(), VizError> {
                self.t.s.co_producer_enter(STAMP.into()).unwrap();
                let r = self.run(id, args);
                self.t.s.co_producer_leave();
                r
            }

            fn begin(&self) {
                self.t.s.co_producer_begin("use a preset".into()).unwrap();
            }
        }

        fn named(slot: u64, name: &str) -> Vec<ControlArg> {
            vec![id("slot", slot), text("name", name)]
        }

        fn preset(slot: u64, name: &str) -> Vec<ControlArg> {
            vec![id("slot", slot), text("preset", name)]
        }

        fn renamed(slot: u64, name: &str, to: &str) -> Vec<ControlArg> {
            let mut a = preset(slot, name);
            a.push(text("name", to));
            a
        }

        #[track_caller]
        fn refused(r: Result<(), VizError>, end: &str) {
            let m = message(r);
            assert!(m.ends_with(end), "{m}\nis not\n{end}");
        }

        macro_rules! alone {
            ($name:literal) => {
                if !in_temp_home(concat!("task4::own_presets::", $name)) {
                    return;
                }
                let _g = serial();
            };
        }

        #[test]
        fn co_producer_never_replaces_a_preset() {
            alone!("co_producer_never_replaces_a_preset");
            let w = world();
            w.bass();
            w.begin();
            let mut over = named(w.comp, "Bass");
            over.push(flag("replace", true));
            refused(w.directly(SAVE, over), "Co-Producer never replaces a file.");
            refused(
                w.directly(SAVE, named(w.comp, "Bass")),
                "You already have a Compressor preset named \"Bass\".",
            );
            assert_eq!(w.names(), ["Bass"]);
            assert_eq!(w.trashed(), 0);
        }

        #[test]
        fn co_producer_asks_before_renaming_or_deleting() {
            alone!("co_producer_asks_before_renaming_or_deleting");
            let w = world();
            w.bass();
            w.begin();
            for slot in [w.comp, w.own] {
                assert_eq!(
                    w.lines(&[planned(DELETE, preset(slot, "Bass"))]),
                    (
                        vec!["Delete the Compressor preset \"Bass\" (to the Trash)".into()],
                        true
                    )
                );
                let plan = [planned(RENAME, renamed(slot, "Bass", "Bass 2"))];
                assert_eq!(
                    w.lines(&plan),
                    (
                        vec!["Rename the Compressor preset \"Bass\" to \"Bass 2\"".into()],
                        true
                    )
                );
                let p = w.t.s.co_producer_preview(plan.to_vec()).unwrap();
                let r = take_with(&w.t.s, p.token, &plan, CoProducerApproval::None);
                refused(r, NEEDS_APPROVAL);
            }
            assert_eq!(w.names(), ["Bass"], "a preview changes nothing");
            apply(
                &w.t.s,
                vec![planned(RENAME, renamed(w.own, "Bass", "Bass 2"))],
            );
            assert_eq!(w.names(), ["Bass 2"]);
            apply(&w.t.s, vec![planned(DELETE, preset(w.own, "Bass 2"))]);
            assert!(w.names().is_empty());
            assert_eq!(w.trashed(), 2, "the file with the old name too");
            // Without a preview neither runs.
            w.bass();
            let r = w.directly(DELETE, preset(w.comp, "Bass"));
            assert!(r.is_err());
            assert_eq!(w.names(), ["Bass"]);
        }

        #[test]
        fn a_rename_or_delete_that_cannot_be_is_refused_in_the_preview() {
            alone!("a_rename_or_delete_that_cannot_be_is_refused_in_the_preview");
            let w = world();
            w.bass();
            w.run(SAVE, named(w.comp, "Lead")).unwrap();
            w.begin();
            let no = |id: &str, args: Vec<ControlArg>, end: &str| {
                let r = w.t.s.co_producer_preview(vec![planned(id, args)]);
                refused(r.map(|_| ()), end);
            };
            no(
                RENAME,
                renamed(w.comp, "Bass", "Lead"),
                "You already have a Compressor preset named \"Lead\".",
            );
            no(
                DELETE,
                preset(w.comp, "Nope"),
                "Compressor has no preset \"Nope\".",
            );
            no(DELETE, preset(9999, "Bass"), "This song has no slot 9999.");
            // Only its capitals.
            let plan = [planned(RENAME, renamed(w.comp, "Bass", "BASS"))];
            assert_eq!(
                w.lines(&plan).0,
                ["Rename the Compressor preset \"Bass\" to \"BASS\""]
            );
        }

        #[test]
        fn the_sheet_says_what_a_load_changes() {
            alone!("the_sheet_says_what_a_load_changes");
            let w = world();
            w.bass();
            w.begin();
            let mut args = preset(w.comp, "Bass");
            let plan = [planned(LOAD, args.clone())];
            let want = vec!["Compressor on Bass: load your preset \"Bass\"".to_owned()];
            assert_eq!(w.lines(&plan), (want.clone(), true));
            args.push(text("from", "yours"));
            assert_eq!(w.lines(&[planned(LOAD, args)]), (want, true));
            assert_eq!(w.threshold(), Some(-9.0), "a preview changes nothing");
            apply(&w.t.s, plan.to_vec());
            assert_eq!(w.threshold(), Some(-33.0));
        }

        #[test]
        fn a_preset_changed_after_the_preview_is_refused() {
            alone!("a_preset_changed_after_the_preview_is_refused");
            let w = world();
            w.bass();
            w.begin();
            for plan in [
                planned(LOAD, preset(w.comp, "Bass")),
                planned(RENAME, renamed(w.comp, "Bass", "Bass 2")),
                planned(DELETE, preset(w.comp, "Bass")),
            ] {
                let p = w.t.s.co_producer_preview(vec![plan.clone()]).unwrap();
                w.elsewhere();
                let (before, trashed) = (shape(&w.t.s), w.trashed());
                refused(take_and_run(&w.t.s, p.token, &[plan]), PREVIEW_AGAIN);
                assert_eq!(shape(&w.t.s), before);
                assert_eq!(w.names(), ["Bass"]);
                assert_eq!(w.trashed(), trashed);
            }
            assert_eq!(w.t.s.co_producer_end().unwrap(), None);
        }

        #[test]
        fn a_refused_load_fails_the_command() {
            alone!("a_refused_load_fails_the_command");
            let w = world();
            let slot = w.t.bass_insert;
            let file = PresetFile {
                name: PresetName::new("Bad").unwrap(),
                plugin: w.plugin(slot),
                state: b"nonsense".as_slice().into(),
                params: BTreeMap::new(),
            };
            w.store().save(&file, None).unwrap();
            w.begin();
            let plan = [planned(LOAD, preset(slot, "Bad"))];
            let p = w.t.s.co_producer_preview(plan.to_vec()).unwrap();
            let before = shape(&w.t.s);
            refused(
                take_and_run(&w.t.s, p.token, &plan),
                "Test Gain refused the preset \"Bad\". Its sound is as it was.",
            );
            assert_eq!(shape(&w.t.s), before);
            assert_eq!(w.t.s.co_producer_end().unwrap(), None, "no step");
        }

        #[test]
        fn a_request_that_loads_and_edits_undoes_as_one() {
            alone!("a_request_that_loads_and_edits_undoes_as_one");
            let w = world();
            w.bass();
            let before = shape(&w.t.s);
            w.begin();
            let gain = |db: &str| {
                let args = vec![id("strip", w.t.bass), text("gain_db", db)];
                planned("mixer.set_strip", args)
            };
            apply(
                &w.t.s,
                vec![
                    gain("-3"),
                    planned(LOAD, preset(w.comp, "Bass")),
                    gain("-6"),
                ],
            );
            assert_eq!(w.threshold(), Some(-33.0));
            let label = w.t.s.co_producer_end().unwrap();
            assert_eq!(w.t.s.snapshot().unwrap().undo_label, label);
            w.t.s.undo().unwrap();
            assert_eq!(w.threshold(), Some(-9.0));
            let gain = strip_row(&w.t.s, w.t.bass).gain_db;
            assert_eq!(gain, 0.0);
            assert_eq!(shape(&w.t.s)["mixer"], before["mixer"]);
        }

        #[test]
        fn a_saved_preset_stays_after_the_request_is_undone() {
            alone!("a_saved_preset_stays_after_the_request_is_undone");
            let w = world();
            w.begin();
            w.directly(SAVE, named(w.comp, "Bass")).unwrap();
            let gain = vec![id("strip", w.t.bass), text("gain_db", "-6")];
            apply(&w.t.s, vec![planned("mixer.set_strip", gain)]);
            w.t.s.co_producer_end().unwrap();
            w.t.s.undo().unwrap();
            assert_eq!(strip_row(&w.t.s, w.t.bass).gain_db, 0.0);
            assert_eq!(w.names(), ["Bass"]);
            let help = core_control::registry::find(SAVE).unwrap().help;
            assert!(help.contains("stays when"), "{help}");
        }

        #[test]
        fn plugin_params_lists_both_kinds() {
            alone!("plugin_params_lists_both_kinds");
            use vizdaw_ffi::control::{ControlResult, result_json};
            let w = world();
            let json = || {
                result_json(&ControlResult::CoProducerParams {
                    doc: "d1".into(),
                    row: w.t.s.co_producer_params(w.comp).unwrap(),
                })
            };
            let factory = json()["presets"].clone();
            assert!(!factory.as_array().unwrap().is_empty());
            assert!(json().get("your_presets").is_none());
            w.bass();
            assert_eq!(json()["presets"], factory);
            assert_eq!(json()["your_presets"], serde_json::json!(["Bass"]));
        }

        #[test]
        fn a_script_that_replaces_must_say_so() {
            alone!("a_script_that_replaces_must_say_so");
            let w = world();
            w.bass();
            refused(
                w.run(SAVE, named(w.comp, "Bass")),
                "You already have a Compressor preset named \"Bass\".",
            );
            assert_eq!(w.trashed(), 0);
            let mut over = named(w.comp, "Bass");
            over.push(flag("replace", true));
            w.run(SAVE, over).unwrap();
            assert_eq!(w.trashed(), 1, "the old file");
            assert_eq!(w.names(), ["Bass"]);
            w.turn(-20.0);
            w.run(LOAD, preset(w.comp, "Bass")).unwrap();
            assert_eq!(w.threshold(), Some(-9.0));
        }

        #[test]
        fn quitting_can_wait_for_a_save() {
            alone!("quitting_can_wait_for_a_save");
            let w = world();
            let none = Duration::from_millis(1);
            assert!(vizdaw_ffi::wait_for_preset_writes(none));
            let work = w.t.s.preset_save(w.comp, "Bass".into(), None).unwrap();
            assert!(!vizdaw_ffi::wait_for_preset_writes(none));
            let run = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(50));
                work.run()
            });
            assert!(vizdaw_ffi::wait_for_preset_writes(Duration::from_secs(20)));
            assert_eq!(w.names(), ["Bass"], "the file is there");
            w.t.s.preset_finish(run.join().unwrap()).unwrap();
            // A rename and a delete too, and a load not: it loses nothing.
            use core_control::registry::ArgValue;
            let begin = |id: &str, more: Option<&str>| {
                let mut args = vec![
                    ("slot".to_owned(), ArgValue::Int(w.comp as i64)),
                    ("preset".to_owned(), ArgValue::Text("Bass".into())),
                ];
                args.extend(more.map(|n| ("name".to_owned(), ArgValue::Text(n.into()))));
                w.t.s.preset_command(id, &args).unwrap()
            };
            for (id, name, counts) in [
                (LOAD, None, false),
                (RENAME, Some("Low"), true),
                (DELETE, None, true),
            ] {
                let work = begin(id, name);
                assert_eq!(!vizdaw_ffi::wait_for_preset_writes(none), counts, "{id}");
                drop(work);
                assert!(vizdaw_ffi::wait_for_preset_writes(none), "{id}");
            }
        }

        /// The lines of the newest entry in the song's notes, without its
        /// title and the saved copy.
        fn entry(w: &World) -> Vec<String> {
            let text = w.t.s.co_producer_notes().unwrap().text;
            let at = text.rfind("## ").expect("an entry");
            text[at..]
                .lines()
                .skip(1)
                .filter(|l| !l.is_empty() && !l.starts_with("- Saved copy"))
                .map(str::to_owned)
                .collect()
        }

        /// The notes are all that is left in the song of a preset that was
        /// saved, renamed or deleted: Undo does not cover the files.
        #[test]
        fn the_notes_say_what_became_of_a_preset() {
            alone!("the_notes_say_what_became_of_a_preset");
            let w = world();
            w.bass();
            w.begin();
            w.directly(SAVE, named(w.comp, "Lead")).unwrap();
            w.directly(SAVE, named(w.t.bass_insert, "Loud")).unwrap();
            w.t.s.co_producer_end().unwrap();
            assert_eq!(
                entry(&w),
                ["- Added: Compressor preset \"Lead\": added; Test Gain preset \"Loud\": added"]
            );

            w.begin();
            apply(
                &w.t.s,
                vec![planned(RENAME, renamed(w.comp, "Bass", "Low"))],
            );
            w.t.s.co_producer_end().unwrap();
            assert_eq!(
                entry(&w),
                ["- Changed (yes in chat): Compressor preset \"Bass\": renamed to \"Low\""]
            );

            w.begin();
            apply(&w.t.s, vec![planned(DELETE, preset(w.comp, "Low"))]);
            w.t.s.co_producer_end().unwrap();
            assert_eq!(
                entry(&w),
                ["- Deleted (yes in chat): Compressor preset \"Low\": deleted (to the Trash)"]
            );

            // A load, and with it what changed the song in the same request.
            w.turn(-20.0);
            w.begin();
            let gain = vec![id("strip", w.t.bass), text("gain_db", "-6")];
            apply(
                &w.t.s,
                vec![
                    planned("mixer.set_strip", gain),
                    planned(LOAD, preset(w.comp, "Lead")),
                    planned(DELETE, preset(w.comp, "Lead")),
                ],
            );
            let label = w.t.s.co_producer_end().unwrap().unwrap();
            assert_eq!(
                entry(&w),
                [
                    "- Changed (yes in chat): Strip Bass: volume 0.0 dB → −6.0 dB; Compressor on Bass: load your preset \"Lead\"".to_owned(),
                    "- Deleted (yes in chat): Compressor preset \"Lead\": deleted (to the Trash)".to_owned(),
                    format!("- Undo step: \"{label}\""),
                ]
            );
        }

        /// What fails is in no entry.
        #[test]
        fn the_notes_have_nothing_of_a_refused_save() {
            alone!("the_notes_have_nothing_of_a_refused_save");
            let w = world();
            w.bass();
            w.begin();
            assert!(w.directly(SAVE, named(w.comp, "Bass")).is_err());
            w.t.s.co_producer_end().unwrap();
            let text = w.t.s.co_producer_notes().unwrap().text;
            assert!(!text.contains("preset"), "{text}");
        }

        /// The preview goes by what the steps before a step do to the files.
        #[test]
        fn a_plan_follows_the_presets_its_steps_change() {
            alone!("a_plan_follows_the_presets_its_steps_change");
            let w = world();
            w.bass();
            w.run(SAVE, named(w.comp, "Lead")).unwrap();
            w.begin();
            let load = |n: &str| planned(LOAD, preset(w.comp, n));
            let delete = |n: &str| planned(DELETE, preset(w.comp, n));
            let rename = |n: &str, to: &str| planned(RENAME, renamed(w.comp, n, to));
            let gone = "The preset \"Bass\" is renamed or deleted by an earlier step of this plan. Nothing was changed.";
            let low = "The preset \"Low\" gets its name from an earlier step of this plan: use it in the next plan. Nothing was changed.";
            for (plan, why) in [
                (vec![delete("Bass"), load("Bass")], gone),
                (
                    vec![delete("Bass"), load("bass")],
                    "The preset \"bass\" is renamed or deleted by an earlier step of this plan. Nothing was changed.",
                ),
                (vec![delete("Bass"), delete("Bass")], gone),
                (vec![delete("Bass"), rename("Bass", "Low")], gone),
                (vec![rename("Bass", "Low"), load("Bass")], gone),
                (vec![rename("Bass", "Low"), load("Low")], low),
                (vec![rename("Bass", "Low"), delete("Low")], low),
                (
                    vec![rename("Bass", "Low"), rename("Lead", "Low")],
                    "You already have a Compressor preset named \"Low\".",
                ),
            ] {
                let r = w.t.s.co_producer_preview(plan.clone());
                refused(r.map(|_| ()), why);
                assert_eq!(w.names(), ["Bass", "Lead"]);
            }
            // The other plug-in's preset of that name is another one.
            w.t.s.co_producer_end().unwrap();
            w.run(SAVE, named(w.t.bass_insert, "Bass")).unwrap();
            w.begin();
            apply(
                &w.t.s,
                vec![
                    load("Bass"),
                    delete("Bass"),
                    planned(LOAD, preset(w.t.bass_insert, "Bass")),
                    // The name is free again.
                    rename("Lead", "Bass"),
                ],
            );
            assert_eq!(w.threshold(), Some(-33.0));
            assert_eq!(w.names(), ["Bass"]);
        }

        /// Another running copy has the lock. Co-Producer's files are read
        /// and written on the UI thread, so it waits only a moment.
        #[cfg(unix)]
        #[test]
        fn a_co_producer_call_does_not_wait_long_for_another_copy() {
            use std::os::fd::AsRawFd;
            alone!("a_co_producer_call_does_not_wait_long_for_another_copy");
            let w = world();
            w.bass();
            let format = w.support.path().join("Presets/builtin");
            let lock = std::fs::read_dir(&format)
                .unwrap()
                .map(|e| e.unwrap().path())
                .find(|p| p.extension().is_some_and(|e| e == "lock"))
                .unwrap();
            w.begin();
            let plan = [planned(DELETE, preset(w.comp, "Bass"))];
            let p = w.t.s.co_producer_preview(plan.to_vec()).unwrap();
            let held = std::fs::File::open(lock).unwrap();
            // SAFETY: `held` owns a valid open descriptor for the call.
            assert_eq!(unsafe { libc::flock(held.as_raw_fd(), libc::LOCK_EX) }, 0);
            let why = "Another running copy of VizDAW is changing your presets. Wait until it is done, or quit it, and try again.";
            let timed = |f: &dyn Fn() -> Result<(), VizError>| {
                let start = Instant::now();
                refused(f(), why);
                let took = start.elapsed();
                assert!(took >= Duration::from_millis(900), "{took:?}");
                assert!(took < Duration::from_secs(5), "{took:?}");
            };
            timed(&|| take_and_run(&w.t.s, p.token.clone(), &plan));
            timed(&|| w.directly(SAVE, named(w.comp, "Lead")));
            timed(&|| {
                let plan = vec![planned(LOAD, preset(w.comp, "Nope"))];
                w.t.s.co_producer_preview(plan).map(|_| ())
            });
            drop(held);
            assert_eq!(w.names(), ["Bass"]);
        }

        /// Undo cannot bring the file back, so an app that is always
        /// allowed is asked about all the same.
        #[test]
        fn a_standing_approval_is_not_enough_for_a_file() {
            alone!("a_standing_approval_is_not_enough_for_a_file");
            let w = world();
            w.bass();
            w.begin();
            let standing = |plan: Vec<PlannedRow>| {
                let p = w.t.s.co_producer_preview(plan.clone()).unwrap();
                take_with(&w.t.s, p.token, &plan, CoProducerApproval::Standing)
            };
            let load = planned(LOAD, preset(w.comp, "Bass"));
            standing(vec![load.clone()]).unwrap();
            for file in [
                planned(RENAME, renamed(w.comp, "Bass", "Low")),
                planned(DELETE, preset(w.comp, "Bass")),
            ] {
                refused(standing(vec![load.clone(), file]), NEEDS_APPROVAL);
            }
            assert_eq!(w.names(), ["Bass"]);
        }

        #[test]
        fn a_disk_error_in_a_rename_is_called_one() {
            alone!("a_disk_error_in_a_rename_is_called_one");
            let w = world();
            w.bass();
            let format = w.support.path().join("Presets/builtin");
            let folder = std::fs::read_dir(&format)
                .unwrap()
                .map(|e| e.unwrap().path())
                .find(|p| p.is_dir())
                .unwrap();
            // Something with that name that cannot be read.
            std::fs::create_dir(folder.join("Low.vizpreset")).unwrap();
            w.begin();
            let plan = vec![planned(RENAME, renamed(w.comp, "Bass", "Low"))];
            let m = message(w.t.s.co_producer_preview(plan).map(|_| ()));
            let start = "The preset \"Low\" could not be read or written (";
            assert!(m.contains(start), "{m}");
        }

        /// While quitting nobody hears of it any more, so the log has it.
        #[test]
        fn a_save_that_failed_is_in_the_log() {
            alone!("a_save_that_failed_is_in_the_log");
            let w = world();
            let logs = tempfile::tempdir().unwrap();
            core_fsafe::app_log::start(logs.path(), "test").unwrap();
            std::fs::write(w.support.path().join("Presets"), "no folder").unwrap();
            let work = w.t.s.preset_save(w.comp, "Bass".into(), None).unwrap();
            // The app is gone before the result is taken.
            drop(work.run());
            let log = core_fsafe::app_log::collect().unwrap();
            assert!(log.contains("a preset was not saved: "), "{log}");
            assert!(log.contains("The preset \"Bass\" could not be"), "{log}");
        }

        /// The steps before it in the plan are no news of the composer's.
        #[test]
        fn a_factory_preset_loads_in_the_middle_of_a_plan() {
            alone!("a_factory_preset_loads_in_the_middle_of_a_plan");
            let w = world();
            w.bass();
            let factory = w.t.s.co_producer_params(w.comp).unwrap().presets[0].clone();
            w.begin();
            let param = |slot: u64, param: i64, value: &str| {
                let args = vec![id("slot", slot), int("param", param), text("value", value)];
                planned("mixer.set_param", args)
            };
            apply(
                &w.t.s,
                vec![
                    param(w.t.bass_insert, 0, "0.25"),
                    planned(LOAD, preset(w.comp, "Bass")),
                    planned(LOAD, preset(w.comp, &factory)),
                    param(w.comp, 1, "-12"),
                ],
            );
            assert_eq!(w.threshold(), Some(-12.0));
            assert!(w.t.s.co_producer_end().unwrap().is_some());
            w.t.s.undo().unwrap();
            assert_eq!(w.threshold(), Some(-9.0), "one step");
        }
    }
}

// ---- groups-vcas-transport Task 7: groups and VCAs, where the members
// decide who says yes (Ruling 10). No plug-in loads: the composer's
// strips are audio tracks' with no EQ, and Co-Producer's is a bus. ----

mod groups_vcas {
    use super::serial;
    use core_model::automation::AutomationTarget;
    use core_model::command::{AutomationWrite, Command};
    use core_model::document::Document;
    use core_model::ids::{SeqId, VcaId};
    use core_model::time::Tick;
    use std::sync::Arc;
    use vizdaw_ffi::co_producer::{CoProducerApproval, NEEDS_APPROVAL, PlannedRow, PreviewRow};
    use vizdaw_ffi::control::{ControlArg, ControlValue};
    use vizdaw_ffi::{Session, StripKindRow, StripRow, TrackKindRow, VizError};

    const STAMP: &str = "2026-11-18 10-00";
    const CHANGED: &str = "The song changed since the preview; preview again.";
    const DRUMS: &str = "Strip Drums (Co-Producer)";

    /// [`serial`], with no EQ on new channels, so nothing loads.
    fn quiet() -> std::sync::MutexGuard<'static, ()> {
        let g = serial();
        vizdaw_ffi::set_new_channel_eq(false);
        g
    }

    fn id(name: &str, value: u64) -> ControlArg {
        ControlArg {
            name: name.into(),
            value: ControlValue::Int {
                value: value as i64,
            },
        }
    }

    fn text(name: &str, value: &str) -> ControlArg {
        ControlArg {
            name: name.into(),
            value: ControlValue::Text {
                value: value.into(),
            },
        }
    }

    fn flag(name: &str, value: bool) -> ControlArg {
        ControlArg {
            name: name.into(),
            value: ControlValue::Flag { value },
        }
    }

    fn planned(id: &str, args: Vec<ControlArg>) -> PlannedRow {
        PlannedRow {
            id: id.into(),
            args,
        }
    }

    fn doc(s: &Session) -> Document {
        core_model::file::from_json(&s.debug_document_json()).unwrap()
    }

    fn strips(s: &Session) -> Vec<StripRow> {
        s.mixer().unwrap().strips
    }

    fn strip_id(s: &Session, name: &str) -> u64 {
        strips(s)
            .into_iter()
            .find(|x| x.name == name)
            .unwrap_or_else(|| panic!("no strip {name}"))
            .id
    }

    fn group_id(s: &Session, name: &str) -> u64 {
        s.mixer()
            .unwrap()
            .groups
            .into_iter()
            .find(|g| g.name == name)
            .unwrap_or_else(|| panic!("no group {name}"))
            .id
    }

    fn vca_id(s: &Session, name: &str) -> u64 {
        s.mixer()
            .unwrap()
            .vcas
            .into_iter()
            .find(|v| v.name == name)
            .unwrap_or_else(|| panic!("no VCA {name}"))
            .id
    }

    fn items(p: &PreviewRow) -> Vec<(String, String, bool)> {
        p.items
            .iter()
            .map(|i| (i.thing.clone(), i.change.clone(), i.composers_work))
            .collect()
    }

    fn it(thing: &str, change: &str, theirs: bool) -> (String, String, bool) {
        (thing.into(), change.into(), theirs)
    }

    /// The composer's audio tracks Kick and Snare (each on its own strip,
    /// to master), then Co-Producer's buses Drums and Verb, made in a
    /// request of its own; saved.
    struct Song {
        s: Arc<Session>,
        _dir: tempfile::TempDir,
        seq: u64,
        kick: u64,
        snare: u64,
        drums: u64,
        verb: u64,
        master: u64,
    }

    fn song() -> Song {
        let dir = tempfile::tempdir().unwrap();
        let s = Session::new_empty().unwrap();
        let seq = s.snapshot().unwrap().sequences[0].id;
        let mut ids = Vec::new();
        for (i, name) in ["Kick", "Snare"].iter().enumerate() {
            s.new_track(seq, TrackKindRow::Audio, None).unwrap();
            let id = strip_id(&s, &format!("Audio {}", i + 1));
            s.rename_strip(id, (*name).into()).unwrap();
            ids.push(id);
        }
        s.save_as(dir.path().join("G.vizdaw").display().to_string())
            .unwrap();
        s.co_producer_begin("add a drum bus".into()).unwrap();
        s.co_producer_enter(STAMP.into()).unwrap();
        s.add_bus("Drums".into()).unwrap();
        s.add_bus("Verb".into()).unwrap();
        s.co_producer_leave();
        s.co_producer_end().unwrap();
        let master = strips(&s)
            .into_iter()
            .find(|x| x.kind == StripKindRow::Master)
            .unwrap()
            .id;
        Song {
            seq,
            kick: ids[0],
            snare: ids[1],
            drums: strip_id(&s, "Drums (Co-Producer)"),
            verb: strip_id(&s, "Verb (Co-Producer)"),
            master,
            s,
            _dir: dir,
        }
    }

    /// The take with `approval`, then each command through `run_mixer`,
    /// as the app's apply runs them.
    fn take_with(
        s: &Session,
        token: String,
        plan: &[PlannedRow],
        approval: CoProducerApproval,
    ) -> Result<(), VizError> {
        s.co_producer_enter(STAMP.into()).unwrap();
        let r = s
            .co_producer_take(token, plan.to_vec(), approval)
            .and_then(|()| {
                for p in plan {
                    s.run_mixer(p.id.clone(), p.args.clone())?;
                }
                Ok(())
            });
        s.co_producer_leave();
        r
    }

    /// Previews `plan`, takes it with the sheet's Allow and runs it.
    fn apply(s: &Session, plan: Vec<PlannedRow>) {
        let p = s.co_producer_preview(plan.clone()).unwrap();
        take_with(s, p.token, &plan, CoProducerApproval::Sheet).unwrap();
    }

    fn set_vca(vca: u64, more: Vec<ControlArg>) -> PlannedRow {
        let mut args = vec![id("vca", vca)];
        args.extend(more);
        planned("mixer.set_vca", args)
    }

    /// The composer's own group or VCA, made by hand outside any request.
    fn by_hand(s: &Session, which: &str, members: &[u64], name: &str) {
        let list: Vec<String> = members.iter().map(u64::to_string).collect();
        s.run_mixer(
            which.into(),
            vec![text("strips", &list.join(",")), text("name", name)],
        )
        .unwrap();
    }

    /// Co-Producer's own group or VCA, made in a request of its own, as
    /// `command.run` runs an add: given strips, `members`, else empty.
    fn by_co_producer(s: &Session, which: &str, members: &[u64], name: &str) {
        let list: Vec<String> = members.iter().map(u64::to_string).collect();
        let mut args = vec![text("name", name)];
        if !list.is_empty() {
            args.push(text("strips", &list.join(",")));
        }
        s.co_producer_begin("make a group".into()).unwrap();
        s.co_producer_enter(STAMP.into()).unwrap();
        s.run_mixer(which.into(), args).unwrap();
        s.co_producer_leave();
        s.co_producer_end().unwrap();
    }

    #[test]
    fn the_members_decide_who_says_yes() {
        let _g = quiet();
        let t = song();
        let s = &t.s;
        by_co_producer(s, "mixer.new_vca", &[t.drums], "Own");
        by_hand(s, "mixer.new_vca", &[t.kick], "Kit");
        by_hand(s, "mixer.new_group", &[t.drums, t.kick], "Both");
        by_co_producer(s, "mixer.new_group", &[t.verb], "Mine");
        let (own, kit) = (vca_id(s, "Own"), vca_id(s, "Kit"));
        let (both, mine) = (group_id(s, "Both"), group_id(s, "Mine"));
        s.co_producer_begin("mix the drums".into()).unwrap();

        // Free: a VCA of Co-Producer's own bus only.
        let plan = vec![set_vca(own, vec![text("gain_db", "-3")])];
        let p = s.co_producer_preview(plan.clone()).unwrap();
        assert!(!p.needs_yes, "{p:?}");
        assert_eq!(
            items(&p),
            vec![
                it(DRUMS, "heard 0.0 dB → −3.0 dB", false),
                it("VCA Own", "level 0.0 dB → −3.0 dB", false),
            ]
        );
        // It applies with no approval at all (8c Ruling 8).
        take_with(s, p.token, &plan, CoProducerApproval::None).unwrap();
        assert_eq!(s.mixer().unwrap().vcas[0].gain_db, -3.0);

        // Asks: a VCA holding Kick.
        let plan = vec![set_vca(kit, vec![text("gain_db", "-3")])];
        let p = s.co_producer_preview(plan.clone()).unwrap();
        assert!(p.needs_yes, "{p:?}");
        assert_eq!(
            items(&p),
            vec![
                it("Strip Kick", "heard 0.0 dB → −3.0 dB", true),
                it("VCA Kit", "level 0.0 dB → −3.0 dB", true),
            ]
        );
        let e = take_with(s, p.token, &plan, CoProducerApproval::None).unwrap_err();
        assert_eq!(e.to_string(), NEEDS_APPROVAL);

        // Asks: Co-Producer's bus moved in a group with Kick moves Kick.
        let p = s
            .co_producer_preview(vec![planned(
                "mixer.set_strip",
                vec![id("strip", t.drums), text("gain_db", "-6")],
            )])
            .unwrap();
        assert!(p.needs_yes, "{p:?}");
        assert!(
            items(&p).contains(&it("Strip Kick", "volume 0.0 dB → −6.0 dB", true)),
            "{p:?}"
        );
        assert!(
            items(&p).contains(&it(DRUMS, "volume 0.0 dB → −6.0 dB", false)),
            "{p:?}"
        );
        // Alone, it moves only Co-Producer's bus: free.
        let p = s
            .co_producer_preview(vec![planned(
                "mixer.set_strip",
                vec![
                    id("strip", t.drums),
                    text("gain_db", "-6"),
                    flag("alone", true),
                ],
            )])
            .unwrap();
        assert!(!p.needs_yes, "{p:?}");

        // Asks: links and a rename of a group with Kick; assigning Kick.
        for (plan, item) in [
            (
                planned(
                    "mixer.set_group_links",
                    vec![id("group", both), flag("mute", false)],
                ),
                it("Group Both", "mute link off", true),
            ),
            (
                planned(
                    "mixer.rename_group",
                    vec![id("group", both), text("name", "Kit")],
                ),
                it("Group Both", "renamed Both → Kit", true),
            ),
            (
                planned(
                    "mixer.assign_vca",
                    vec![id("vca", own), text("strips", &t.kick.to_string())],
                ),
                it("VCA Own", "Kick assigned", true),
            ),
            (
                planned(
                    "mixer.add_to_group",
                    vec![id("group", mine), text("strips", &t.snare.to_string())],
                ),
                it("Group Mine", "Snare added", true),
            ),
            (
                planned(
                    "mixer.new_group",
                    vec![text("strips", &t.snare.to_string())],
                ),
                it("Group Group 3", "added, Snare added", true),
            ),
        ] {
            let p = s.co_producer_preview(vec![plan.clone()]).unwrap();
            assert!(p.needs_yes, "{}: {p:?}", plan.id);
            assert!(items(&p).contains(&item), "{}: {p:?}", plan.id);
        }
        // Free: the same on Co-Producer's own group and VCA.
        for plan in [
            planned(
                "mixer.set_group_links",
                vec![id("group", mine), flag("solo", false)],
            ),
            planned(
                "mixer.rename_group",
                vec![id("group", mine), text("name", "Ours")],
            ),
            planned("mixer.new_vca", vec![text("strips", &t.drums.to_string())]),
            set_vca(own, vec![flag("mute", true)]),
        ] {
            let p = s.co_producer_preview(vec![plan.clone()]).unwrap();
            assert!(!p.needs_yes, "{}: {p:?}", plan.id);
        }
        // A VCA solo asks, as every solo does (8d), even on its own VCA.
        let p = s
            .co_producer_preview(vec![set_vca(own, vec![flag("solo", true)])])
            .unwrap();
        assert!(p.needs_yes, "{p:?}");
        assert_eq!(items(&p), vec![it("VCA Own", "soloed", true)]);

        // Asks: deleting Kit, once at −3 dB, gives Kick back its level.
        apply(s, vec![set_vca(kit, vec![text("gain_db", "-3")])]);
        let p = s
            .co_producer_preview(vec![planned("mixer.delete_vca", vec![id("vca", kit)])])
            .unwrap();
        assert!(p.needs_yes, "{p:?}");
        assert_eq!(
            items(&p),
            vec![
                it("Strip Kick", "heard −3.0 dB → 0.0 dB", true),
                it("VCA Kit", "deleted", true),
            ]
        );
        s.co_producer_end().unwrap();
        s.close().unwrap();
    }

    /// Owner, 2026-11-19: the composer's group or VCA asks, even empty,
    /// and even to take in Co-Producer's own strip; Co-Producer's own
    /// empty one is free.
    #[test]
    fn the_composers_empty_group_or_vca_asks() {
        let _g = quiet();
        let t = song();
        let s = &t.s;
        s.run_mixer("mixer.new_group".into(), vec![text("name", "Empty")])
            .unwrap();
        s.run_mixer("mixer.new_vca".into(), vec![text("name", "Ride")])
            .unwrap();
        let (g, v) = (group_id(s, "Empty"), vca_id(s, "Ride"));
        let drums = t.drums.to_string();
        s.co_producer_begin("tidy the mix".into()).unwrap();
        for plan in [
            planned(
                "mixer.rename_group",
                vec![id("group", g), text("name", "Kit")],
            ),
            planned(
                "mixer.set_group_colour",
                vec![id("group", g), text("colour", "blue")],
            ),
            planned(
                "mixer.set_group_links",
                vec![id("group", g), flag("mute", false)],
            ),
            planned("mixer.delete_group", vec![id("group", g)]),
            planned(
                "mixer.add_to_group",
                vec![id("group", g), text("strips", &drums)],
            ),
            planned("mixer.rename_vca", vec![id("vca", v), text("name", "Kit")]),
            planned(
                "mixer.set_vca_colour",
                vec![id("vca", v), text("colour", "pink")],
            ),
            set_vca(v, vec![text("gain_db", "-3")]),
            set_vca(v, vec![flag("mute", true)]),
            planned("mixer.delete_vca", vec![id("vca", v)]),
            planned(
                "mixer.assign_vca",
                vec![id("vca", v), text("strips", &drums)],
            ),
        ] {
            let p = s.co_producer_preview(vec![plan.clone()]).unwrap();
            assert!(p.needs_yes, "{}: {p:?}", plan.id);
            let e = take_with(
                s,
                p.token,
                std::slice::from_ref(&plan),
                CoProducerApproval::None,
            )
            .unwrap_err();
            assert_eq!(e.to_string(), NEEDS_APPROVAL, "{}", plan.id);
        }
        s.co_producer_end().unwrap();
        assert_eq!(group_id(s, "Empty"), g);
        assert_eq!(vca_id(s, "Ride"), v);

        // Co-Producer's own empty ones: free, and they apply unasked.
        by_co_producer(s, "mixer.new_group", &[], "Ours");
        by_co_producer(s, "mixer.new_vca", &[], "Bus Ride");
        let (og, ov) = (group_id(s, "Ours"), vca_id(s, "Bus Ride"));
        s.co_producer_begin("tidy the mix".into()).unwrap();
        for plan in [
            planned(
                "mixer.rename_group",
                vec![id("group", og), text("name", "Kit")],
            ),
            planned(
                "mixer.add_to_group",
                vec![id("group", og), text("strips", &drums)],
            ),
            set_vca(ov, vec![text("gain_db", "-3")]),
            planned(
                "mixer.assign_vca",
                vec![id("vca", ov), text("strips", &drums)],
            ),
        ] {
            let p = s.co_producer_preview(vec![plan.clone()]).unwrap();
            assert!(!p.needs_yes, "{}: {p:?}", plan.id);
            take_with(
                s,
                p.token,
                std::slice::from_ref(&plan),
                CoProducerApproval::None,
            )
            .unwrap();
        }
        // Then a composer's strip joining asks.
        let p = s
            .co_producer_preview(vec![planned(
                "mixer.add_to_group",
                vec![id("group", og), text("strips", &t.kick.to_string())],
            )])
            .unwrap();
        assert!(p.needs_yes, "{p:?}");
        s.co_producer_end().unwrap();
        let m = s.mixer().unwrap();
        let ours = m.groups.iter().find(|x| x.id == og).unwrap();
        assert_eq!(ours.name, "Kit");
        assert_eq!(m.vcas.iter().find(|x| x.id == ov).unwrap().gain_db, -3.0);
        s.close().unwrap();
    }

    /// Carry (b): deleting a VCA that holds a composer's strip lists its
    /// automation, which stops playing, and asks.
    #[test]
    fn deleting_a_vca_lists_its_automation() {
        let _g = quiet();
        let t = song();
        by_hand(&t.s, "mixer.new_vca", &[t.kick], "Kit");
        let kit = vca_id(&t.s, "Kit");
        let path = t._dir.path().join("Written.vizdaw");
        let mut d = doc(&t.s);
        let bar = 61_440;
        d = core_model::command::apply(
            &d,
            &Command::WriteAutomation(AutomationWrite {
                seq: SeqId(t.seq),
                target: AutomationTarget::VcaFader(VcaId(kit)),
                start: Tick(0),
                end: Tick(2 * bar),
                points: vec![(Tick(0), 0.5), (Tick(bar), 0.25), (Tick(2 * bar), 0.5)],
                shape: core_model::shape::SegmentShape::Straight,
                end_shape: core_model::shape::SegmentShape::Straight,
                lane_name: "VCA Kit Fader".into(),
            }),
        )
        .unwrap()
        .doc;
        core_model::file::save(&d, &path).unwrap();
        t.s.close().unwrap();
        let s = Session::open(path.display().to_string()).unwrap();
        s.co_producer_begin("tidy up".into()).unwrap();
        let p = s
            .co_producer_preview(vec![planned("mixer.delete_vca", vec![id("vca", kit)])])
            .unwrap();
        assert!(p.needs_yes, "{p:?}");
        assert_eq!(
            items(&p),
            vec![it(
                "VCA Kit",
                "deleted, fader automation no longer plays (3 points, bars 1–3)",
                true
            )]
        );
        s.co_producer_end().unwrap();
        s.close().unwrap();
    }

    /// Co-Producer writes, bends, thins, reads and clears a VCA's fader
    /// automation in dB, by `vca:<id>`; the preview changes nothing.
    #[test]
    fn a_vcas_fader_is_automated_as_a_strips_is() {
        let _g = quiet();
        let t = song();
        let s = &t.s;
        by_co_producer(s, "mixer.new_vca", &[t.drums], "Own");
        let vca = vca_id(s, "Own");
        let target = format!("vca:{vca}");
        let range = |more: Vec<ControlArg>| {
            let mut args = vec![
                id("seq", t.seq),
                text("target", &target),
                id("start", 0),
                id("end", 61_440),
            ];
            args.extend(more);
            args
        };
        let run = |which: &str, args: Vec<ControlArg>| {
            s.co_producer_enter(STAMP.into()).unwrap();
            let r = s.run_creative(which.into(), args);
            s.co_producer_leave();
            r
        };
        let read = || {
            s.co_producer_automation(t.seq, target.clone(), 0, 61_440)
                .unwrap()
        };
        s.co_producer_begin("ride the drums".into()).unwrap();
        let points = range(vec![text("points", "0:0 30720:-6 61440:-144")]);
        let before = s.debug_document_json();
        let p = s
            .co_producer_preview(vec![planned("automation.write", points.clone())])
            .unwrap();
        assert!(!p.needs_yes, "{p:?}");
        assert_eq!(
            items(&p),
            vec![
                it(
                    "Track 3, VCA Own fader Automation (Co-Producer)",
                    "added",
                    false
                ),
                it(
                    "VCA Own",
                    "fader automation 0 points → 3 points, bars 1–2",
                    false
                )
            ]
        );
        assert_eq!(s.debug_document_json(), before);
        run("automation.write", points).unwrap();
        let row = read();
        assert_eq!(
            (row.target.as_str(), row.target_name.as_str()),
            (target.as_str(), "VCA Own fader")
        );
        assert_eq!((row.unit.as_str(), row.min, row.max), ("dB", -144.0, 12.0));
        let got: Vec<(u64, i64)> = row
            .points
            .iter()
            .map(|p| (p.tick, (p.value * 100.0).round() as i64))
            .collect();
        assert_eq!(got, vec![(0, 0), (30_720, -600), (61_440, -14_400)]);
        let lanes = |d: &Document| -> Vec<String> {
            d.sequence(SeqId(t.seq))
                .unwrap()
                .lanes
                .iter()
                .filter(|l| l.co_producer)
                .map(|l| l.name.clone())
                .collect()
        };
        let named = lanes(&doc(s));
        assert!(
            named
                .iter()
                .any(|n| n.starts_with("VCA Own fader Automation")),
            "{named:?}"
        );
        run("automation.set_shape", range(vec![text("shape", "hold")])).unwrap();
        assert_eq!(read().points[0].shape, "hold");
        // Too loud is refused with the fader's range.
        let e = run("automation.write", range(vec![text("points", "0:13")])).unwrap_err();
        assert!(e.to_string().contains("is −144 to 12."), "{e}");
        // Points on one line: thinning drops the middle one.
        run(
            "automation.write",
            range(vec![text("points", "0:0 15360:0 30720:0 61440:0")]),
        )
        .unwrap();
        run("automation.thin", range(vec![])).unwrap();
        assert!(read().points.len() < 4, "{:?}", read().points);
        run("automation.write", range(vec![text("points", "")])).unwrap();
        assert!(read().points.is_empty());
        // No such VCA.
        let e = s
            .co_producer_automation(t.seq, "vca:9999".into(), 0, 61_440)
            .unwrap_err();
        assert!(e.to_string().contains("This song has no vca:9999."), "{e}");
        s.co_producer_end().unwrap();
        s.close().unwrap();
    }

    /// A VCA that is the composer's, or that holds a strip of the
    /// composer's, is the composer's work: automating it asks.
    #[test]
    fn automating_a_vca_that_holds_the_composers_strip_asks() {
        let _g = quiet();
        let t = song();
        let s = &t.s;
        by_hand(s, "mixer.new_vca", &[t.kick], "Kit");
        by_hand(s, "mixer.new_vca", &[t.drums], "Theirs");
        by_co_producer(s, "mixer.new_vca", &[t.drums], "Own");
        s.co_producer_begin("ride the kit".into()).unwrap();
        for (name, asks) in [("Kit", true), ("Theirs", true), ("Own", false)] {
            let p = s
                .co_producer_preview(vec![planned(
                    "automation.write",
                    vec![
                        id("seq", t.seq),
                        text("target", &format!("vca:{}", vca_id(s, name))),
                        id("start", 0),
                        id("end", 61_440),
                        text("points", "0:0 61440:-6"),
                    ],
                )])
                .unwrap();
            assert_eq!(p.needs_yes, asks, "{name}: {p:?}");
        }
        s.co_producer_end().unwrap();
        s.close().unwrap();
    }

    #[test]
    fn group_previews_match_what_the_apply_does() {
        let _g = quiet();
        let t = song();
        let s = &t.s;
        s.co_producer_begin("group the drums".into()).unwrap();
        let ids: Vec<&str> = core_control::registry::GROUP_IDS.to_vec();
        assert_eq!(ids.len(), 14);
        let (kick, snare, drums) = (t.kick.to_string(), t.snare.to_string(), t.drums.to_string());
        for (n, which) in ids.into_iter().enumerate() {
            let group = || s.mixer().unwrap().groups.first().map(|g| g.id);
            let vca = || s.mixer().unwrap().vcas.first().map(|v| v.id);
            let args = match which {
                "mixer.new_group" => vec![
                    text("strips", &format!("{kick},{snare}")),
                    text("name", "Kit"),
                ],
                "mixer.rename_group" => vec![id("group", group().unwrap()), text("name", "Drums")],
                "mixer.set_group_colour" => {
                    vec![id("group", group().unwrap()), text("colour", "blue")]
                }
                "mixer.add_to_group" => vec![id("group", group().unwrap()), text("strips", &drums)],
                "mixer.remove_from_group" => {
                    vec![id("group", group().unwrap()), text("strips", &snare)]
                }
                "mixer.set_group_links" => vec![id("group", group().unwrap()), flag("mute", false)],
                "mixer.delete_group" => vec![id("group", group().unwrap())],
                "mixer.new_vca" => vec![text("strips", &kick), text("name", "Kit")],
                "mixer.rename_vca" => vec![id("vca", vca().unwrap()), text("name", "Drums")],
                "mixer.set_vca_colour" => vec![id("vca", vca().unwrap()), text("colour", "pink")],
                "mixer.assign_vca" => vec![id("vca", vca().unwrap()), text("strips", &snare)],
                "mixer.unassign_vca" => vec![id("vca", vca().unwrap()), text("strips", &snare)],
                "mixer.set_vca" => vec![
                    id("vca", vca().unwrap()),
                    text("gain_db", "-3"),
                    flag("mute", true),
                    text("mode", "touch"),
                ],
                _ => vec![id("vca", vca().unwrap())],
            };
            let plan = vec![planned(which, args)];
            // A hand edit between the preview and the take.
            let p = s.co_producer_preview(plan.clone()).unwrap();
            s.set_gain(t.master, -1.0 - n as f64).unwrap();
            let before = doc(s);
            let e = take_with(s, p.token, &plan, CoProducerApproval::Sheet).unwrap_err();
            assert_eq!(e.to_string(), CHANGED, "{which}");
            assert_eq!(doc(s), before, "{which}");
            // Previewed again, it does exactly what it said.
            let p = s.co_producer_preview(plan.clone()).unwrap();
            assert!(!p.items.is_empty(), "{which}");
            assert!(p.needs_yes, "{which}: Kick is in it");
            let start = doc(s);
            take_with(s, p.token, &plan, CoProducerApproval::Sheet).unwrap();
            let said: Vec<(String, String)> = core_model::diff::describe(&start, &doc(s))
                .into_iter()
                .map(|i| (i.thing, i.change))
                .collect();
            let shown: Vec<(String, String)> =
                p.items.into_iter().map(|i| (i.thing, i.change)).collect();
            assert_eq!(said, shown, "{which}");
        }
        // What they did: the group is gone, and so is the VCA.
        let m = s.mixer().unwrap();
        assert!(m.groups.is_empty() && m.vcas.is_empty(), "{m:?}");
        s.co_producer_end().unwrap();
        s.close().unwrap();
    }
}

/// Records a made-up VST3 entry (never loaded), OK.
fn fake_vst3(id: &str, name: &str, kind: PluginKind) {
    let src = Source {
        format: PluginFormat::Vst3,
        path: PathBuf::from(format!("/fake/{name}.vst3")),
        version: "1.0.0".into(),
        mtime: 0,
    };
    let entry = CatalogEntry {
        source: src.clone(),
        plugin: PluginRef {
            format: PluginFormat::Vst3,
            id: id.into(),
            name: name.into(),
            vendor: "Maker".into(),
            version: "1.0.0".into(),
        },
        kind: Some(kind),
        info: None,
        status: ScanStatus::Ok,
    };
    vizdaw_ffi::catalog::with(|c| c.record(&src, vec![entry]));
}

/// Host track H1 Task 1: `vst3:<32-hex class ID>` names a VST3 plug-in,
/// in either case; the reference text is written in upper case.
#[test]
fn vst3_plugins_resolve_by_class_id() {
    let _g = serial();
    const TUID: &str = "0123456789ABCDEF0123456789ABCDEF";
    fake_vst3(TUID, "Again", PluginKind::Effect);
    let got = resolve_plugin(&format!("vst3:{TUID}"), PluginKind::Effect).unwrap();
    assert_eq!(got.format, PluginFormat::Vst3);
    assert_eq!(got.id, TUID);
    assert_eq!(plugin_ref_text(&got), format!("vst3:{TUID}"));
    let lower = resolve_plugin(&format!("vst3:{}", TUID.to_lowercase()), PluginKind::Effect);
    assert_eq!(lower.unwrap(), got);
    assert_eq!(
        refusal(resolve_plugin(
            &format!("vst3:{TUID}"),
            PluginKind::Instrument
        )),
        "Again is an effect, not an instrument."
    );
    for odd in ["vst3:", "vst3:0123", "vst3:vizdaw.test.gain"] {
        assert!(
            refusal(resolve_plugin(odd, PluginKind::Effect)).starts_with("No installed plug-in is"),
            "{odd:?}"
        );
    }
    let rows = co_producer_plugins(None).plugins;
    let row = rows
        .iter()
        .find(|r| r.plugin == format!("vst3:{TUID}"))
        .expect("the VST3 effect is offered");
    assert_eq!(row.format, "vst3");
    assert_eq!(
        PluginFormatTag::from(PluginFormat::Vst3),
        PluginFormatTag::Vst3
    );
    assert_eq!(
        PluginFormat::from(PluginFormatTag::Vst3),
        PluginFormat::Vst3
    );
}

/// Plugin-suite Task 6: `mixer.load_preset` loads a built-in effect's
/// factory preset as one undo step holding every value.
mod load_preset {
    use super::{in_temp_home, serial};
    use core_model::document::Document;
    use core_model::ids::PluginInstanceId;
    use core_model::mixer::ParamId;
    use std::sync::Arc;
    use vizdaw_ffi::control::{ControlArg, ControlValue};
    use vizdaw_ffi::{
        PluginFormatTag, PluginRefRow, Session, StripKindRow, TrackKindRow, VizError,
    };

    fn int(name: &str, value: u64) -> ControlArg {
        ControlArg {
            name: name.into(),
            value: ControlValue::Int {
                value: value as i64,
            },
        }
    }

    fn text(name: &str, value: &str) -> ControlArg {
        ControlArg {
            name: name.into(),
            value: ControlValue::Text {
                value: value.into(),
            },
        }
    }

    fn doc(s: &Session) -> Document {
        core_model::file::from_json(&s.debug_document_json()).unwrap()
    }

    /// A song with one audio track whose strip has a built-in `test-gain`
    /// then the test CLAP gain: (session, built-in slot, CLAP slot).
    fn song() -> (Arc<Session>, u64, u64) {
        let s = Session::new_empty().unwrap();
        let seq = s.snapshot().unwrap().sequences[0].id;
        s.new_track(seq, TrackKindRow::Audio, None).unwrap();
        let strip = s
            .mixer()
            .unwrap()
            .strips
            .into_iter()
            .find(|x| matches!(x.kind, StripKindRow::AudioPath { .. }))
            .unwrap()
            .id;
        for (format, id, name) in [
            (PluginFormatTag::Builtin, "test-gain", "Test Gain"),
            (PluginFormatTag::Clap, super::GAIN_ID, "Test Gain"),
        ] {
            s.add_insert(
                strip,
                None,
                PluginRefRow {
                    format,
                    id: id.into(),
                    name: name.into(),
                    vendor: "VizDAW".into(),
                    version: "1".into(),
                },
            )
            .unwrap();
        }
        let inserts = s
            .mixer()
            .unwrap()
            .strips
            .into_iter()
            .find(|x| x.id == strip)
            .unwrap()
            .inserts;
        (s, inserts[0].id, inserts[1].id)
    }

    fn overlay(s: &Session, slot: u64) -> Vec<(ParamId, f64)> {
        doc(s)
            .plugin_slot(PluginInstanceId(slot))
            .unwrap()
            .params
            .iter()
            .map(|(k, v)| (*k, *v))
            .collect()
    }

    #[test]
    fn load_preset_is_one_step_with_every_value() {
        if !in_temp_home("load_preset::load_preset_is_one_step_with_every_value") {
            return;
        }
        let _g = serial();
        let (s, slot, _) = song();
        let before = overlay(&s, slot);
        let label = s.snapshot().unwrap().undo_label;
        s.run_mixer(
            "mixer.load_preset".into(),
            vec![int("slot", slot), text("preset", "minus six")],
        )
        .unwrap();
        assert_eq!(
            s.snapshot().unwrap().undo_label.as_deref(),
            Some("Load Preset")
        );
        // Every value that is not read-only: Gain −6, the rest at their
        // defaults (Freq 1000, Mode 0, Latency 0); no Gain Reduction.
        assert_eq!(
            overlay(&s, slot),
            vec![
                (ParamId(1), -6.0),
                (ParamId(2), 1000.0),
                (ParamId(3), 0.0),
                (ParamId(4), 0.0),
            ]
        );
        s.undo().unwrap();
        assert_eq!(overlay(&s, slot), before);
        assert_eq!(s.snapshot().unwrap().undo_label, label);
    }

    #[test]
    fn load_preset_refuses_hostile_input() {
        if !in_temp_home("load_preset::load_preset_refuses_hostile_input") {
            return;
        }
        let _g = serial();
        let (s, slot, clap) = song();
        let start = std::time::Instant::now();
        while !s
            .plugin_slots()
            .unwrap()
            .iter()
            .all(|r| ![slot, clap].contains(&r.id) || r.status == vizdaw_ffi::SlotStatus::Live)
        {
            assert!(start.elapsed().as_secs() < 20, "never ran");
            s.idle().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let json = s.debug_document_json();
        let label = s.snapshot().unwrap().undo_label;
        let long = "x".repeat(600);
        let refusal = |args: Vec<ControlArg>| match s.run_mixer("mixer.load_preset".into(), args) {
            Err(VizError::Model { message }) => message,
            other => panic!("expected a refusal, got {other:?}"),
        };
        assert_eq!(
            refusal(vec![int("slot", 9999), text("preset", "Unity")]),
            "This song has no slot 9999."
        );
        assert_eq!(
            refusal(vec![int("slot", clap), text("preset", "Unity")]),
            "Test Gain has no preset \"Unity\"."
        );
        assert_eq!(
            refusal(vec![int("slot", slot), text("preset", "Nope")]),
            "Test Gain has no preset \"Nope\"."
        );
        let m = refusal(vec![int("slot", slot), text("preset", &long)]);
        assert!(m.starts_with("Test Gain has no preset \"x"), "{m}");
        assert!(m.chars().count() < 200, "the name is cut: {m}");
        assert_eq!(s.debug_document_json(), json, "nothing changed");
        assert_eq!(s.snapshot().unwrap().undo_label, label);
    }
}

/// Plugin-suite Task 7: Co-Producer's `builtin:<id>` references, the
/// built-ins in the plug-in list with their categories, and a built-in's
/// presets in its parameter read-back.
mod builtin_refs {
    use super::{GAIN_ID, builtins, in_temp_home, refs, refusal, serial};
    use core_host::PluginKind;
    use core_model::mixer::PluginFormat;
    use std::time::{Duration, Instant};
    use vizdaw_ffi::catalog::PluginKindTag;
    use vizdaw_ffi::control::{ControlResult, result_json};
    use vizdaw_ffi::mixer_chores::{plugin_ref_text, resolve_plugin};
    use vizdaw_ffi::{
        PluginFormatTag, PluginRefRow, Session, SlotStatus, StripKindRow, TrackKindRow,
        co_producer_plugins,
    };

    #[test]
    fn builtin_references_resolve_and_refuse() {
        let _g = serial();
        let r = resolve_plugin("builtin:test-gain", PluginKind::Effect).unwrap();
        assert_eq!(
            (r.format, r.id.as_str(), r.name.as_str()),
            (PluginFormat::Builtin, "test-gain", "Test Gain")
        );
        assert_eq!(plugin_ref_text(&r), "builtin:test-gain");
        let looper = resolve_plugin("builtin:looper", PluginKind::Effect).unwrap();
        assert_eq!(looper, core_host::builtin::looper::looper_ref());
        assert_eq!(
            refusal(resolve_plugin("builtin:nope", PluginKind::Effect)),
            "No built-in effect is builtin:nope."
        );
        assert_eq!(
            refusal(resolve_plugin("builtin:test-gain", PluginKind::Instrument)),
            "Test Gain is an effect, not an instrument."
        );
        // The Built-in Synth is not a built-in effect.
        assert_eq!(
            refusal(resolve_plugin("builtin:synth", PluginKind::Effect)),
            "No built-in effect is builtin:synth."
        );
        assert!(resolve_plugin("builtin:synth", PluginKind::Instrument).is_err());
        // A hostile id is shown safely.
        let e = refusal(resolve_plugin("builtin:a\u{202E}b", PluginKind::Effect));
        assert!(!e.contains('\u{202E}'), "{e}");
    }

    #[test]
    fn list_plugins_puts_builtins_first_with_categories() {
        let _g = serial();
        let words = [
            "eq",
            "dynamics",
            "reverb",
            "delay",
            "modulation",
            "distortion",
            "utility",
        ];
        for kind in [None, Some(PluginKindTag::Effect)] {
            let rows = co_producer_plugins(kind).plugins;
            let b = builtins().len();
            assert!(b > 0);
            assert_eq!(refs(&rows[..b]), builtins());
            for r in &rows[..b] {
                assert_eq!(
                    (
                        r.format.as_str(),
                        r.status.as_str(),
                        r.usable,
                        r.blocklisted
                    ),
                    ("built_in", "ok", true, false),
                    "{r:?}"
                );
                assert_eq!(r.kind, PluginKindTag::Effect);
                assert!(words.contains(&r.category.as_str()), "{r:?}");
                assert!(r.maker.is_empty());
            }
            for r in &rows[b..] {
                assert_eq!(r.category, "", "{r:?}");
            }
        }
        let gain = co_producer_plugins(None)
            .plugins
            .into_iter()
            .find(|r| r.plugin == "builtin:test-gain")
            .unwrap();
        assert_eq!(
            (gain.name.as_str(), gain.category.as_str()),
            ("Test Gain", "utility")
        );
        // No built-in effect is offered as an instrument.
        let inst = co_producer_plugins(Some(PluginKindTag::Instrument)).plugins;
        assert!(inst.iter().all(|r| !r.plugin.starts_with("builtin:")));
        // The JSON carries the category on built-in rows only.
        let rows = co_producer_plugins(None).plugins;
        let j = result_json(&ControlResult::CoProducerPlugins {
            plugins: rows,
            truncated: false,
        });
        let list = j["plugins"].as_array().unwrap();
        let row = |p: &str| list.iter().find(|r| r["plugin"] == p).unwrap();
        assert_eq!(row("builtin:test-gain")["category"], "utility");
        assert!(row("multi-q").get("category").is_none());
    }

    #[test]
    fn plugin_params_list_presets_for_builtins() {
        if !in_temp_home("builtin_refs::plugin_params_list_presets_for_builtins") {
            return;
        }
        let _g = serial();
        let s = Session::new_empty().unwrap();
        let seq = s.snapshot().unwrap().sequences[0].id;
        s.new_track(seq, TrackKindRow::Audio, None).unwrap();
        let strip = s
            .mixer()
            .unwrap()
            .strips
            .into_iter()
            .find(|x| matches!(x.kind, StripKindRow::AudioPath { .. }))
            .unwrap()
            .id;
        for (format, id) in [
            (PluginFormatTag::Builtin, "test-gain"),
            (PluginFormatTag::Clap, GAIN_ID),
        ] {
            s.add_insert(
                strip,
                None,
                PluginRefRow {
                    format,
                    id: id.into(),
                    name: "Test Gain".into(),
                    vendor: "VizDAW".into(),
                    version: "1".into(),
                },
            )
            .unwrap();
        }
        let inserts: Vec<u64> = s
            .mixer()
            .unwrap()
            .strips
            .into_iter()
            .find(|x| x.id == strip)
            .unwrap()
            .inserts
            .iter()
            .map(|x| x.id)
            .collect();
        let (builtin, clap) = (inserts[0], inserts[1]);
        let start = Instant::now();
        while !inserts.iter().all(|slot| {
            s.plugin_slots()
                .unwrap()
                .iter()
                .any(|r| r.id == *slot && r.status == SlotStatus::Live)
        }) {
            assert!(start.elapsed() < Duration::from_secs(20), "timed out");
            s.idle().unwrap();
            std::thread::sleep(Duration::from_millis(2));
        }
        let row = s.co_producer_params(builtin).unwrap();
        assert!(row.running);
        assert_eq!(row.plugin, "builtin:test-gain");
        assert_eq!(row.presets, ["Unity", "Minus Six"]);
        let param = |id: u64| row.params.iter().find(|p| p.id == id).unwrap();
        assert!(param(1).text.ends_with("dB"), "{:?}", param(1));
        assert_eq!(param(3).choices, ["A", "B", "C"]);
        assert!(param(5).read_only);
        // The JSON carries the presets, the text and the value names.
        let j = result_json(&ControlResult::CoProducerParams {
            doc: "d1".into(),
            row: row.clone(),
        });
        assert_eq!(j["presets"], serde_json::json!(["Unity", "Minus Six"]));
        let jp = |id: u64| {
            j["params"]
                .as_array()
                .unwrap()
                .iter()
                .find(|p| p["id"] == id)
                .unwrap()
                .clone()
        };
        assert_eq!(jp(3)["choices"], serde_json::json!(["A", "B", "C"]));
        assert!(jp(1)["text"].as_str().unwrap().ends_with("dB"));
        assert_eq!(jp(5)["read_only"], true);
        // A CLAP slot has no presets, and its JSON has no key for them.
        let row = s.co_producer_params(clap).unwrap();
        assert!(row.presets.is_empty());
        let j = result_json(&ControlResult::CoProducerParams {
            doc: "d1".into(),
            row,
        });
        assert!(j.get("presets").is_none());
        s.close().unwrap();
    }
}
