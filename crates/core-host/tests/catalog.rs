//! The catalog: cache keys, blocklist, enabled state, missing plugins and
//! what the host and the plugin browser get from it.

mod common;

use common::plugin;
use core_host::catalog::{Catalog, CatalogEntry, PluginStatus, ScanStatus, Source};
use core_host::{PluginHost, PluginKind};
use core_model::mixer::PluginFormat;
use std::path::PathBuf;

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("vizdaw-catalog-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn source(path: &str, mtime: u64) -> Source {
    Source {
        format: PluginFormat::Clap,
        path: PathBuf::from(path),
        version: "1.0".into(),
        mtime,
    }
}

fn entry(src: &Source, id: &str, kind: PluginKind, status: ScanStatus) -> CatalogEntry {
    let mut p = plugin(id);
    p.name = id.into();
    CatalogEntry {
        source: src.clone(),
        plugin: p,
        kind: Some(kind),
        info: None,
        status,
    }
}

fn sample() -> (Catalog, Source, Source) {
    let a = source("/p/A.clap", 10);
    let b = source("/p/B.clap", 20);
    let mut c = Catalog::new();
    c.record(
        &a,
        vec![
            entry(&a, "a.synth", PluginKind::Instrument, ScanStatus::Ok),
            entry(&a, "a.fx", PluginKind::Effect, ScanStatus::Ok),
        ],
    );
    c.record(
        &b,
        vec![entry(
            &b,
            "b.crash",
            PluginKind::Effect,
            ScanStatus::Blocklisted {
                reason: "crashed (signal 11)".into(),
            },
        )],
    );
    (c, a, b)
}

#[test]
fn saves_and_loads_and_reports_corrupt_files() {
    let dir = temp("io");
    let path = dir.join("sub/plugins.json");
    assert_eq!(
        Catalog::load(&path).unwrap(),
        Catalog::new(),
        "missing is empty"
    );
    let (mut c, _, _) = sample();
    c.set_enabled(PluginFormat::Clap, "a.fx", false);
    c.save(&path).unwrap();
    let back = Catalog::load(&path).unwrap();
    assert_eq!(back.entries(), c.entries());
    assert_eq!(
        back.status(PluginFormat::Clap, "a.fx"),
        Some(PluginStatus::Disabled)
    );
    std::fs::write(&path, "{ not json").unwrap();
    assert!(Catalog::load(&path).is_err());
}

#[test]
fn only_new_or_changed_sources_are_scanned_and_gone_ones_are_missing() {
    let (mut c, a, b) = sample();
    let new = source("/p/C.clap", 5);
    let touched = source("/p/A.clap", 11);
    let todo = c.mark_found(&[touched.clone(), new.clone()]);
    assert_eq!(todo, vec![touched, new], "A changed, C is new");
    assert!(
        c.get(PluginFormat::Clap, "a.synth").is_none(),
        "A's old scan is dropped"
    );
    assert_eq!(
        c.status(PluginFormat::Clap, "b.crash"),
        Some(PluginStatus::Missing),
        "B was not found"
    );
    // Found again unchanged: nothing to scan.
    let (mut c, _, _) = sample();
    assert!(c.mark_found(&[a, b]).is_empty());
    assert_eq!(
        c.status(PluginFormat::Clap, "a.synth"),
        Some(PluginStatus::Ok)
    );
}

#[test]
fn statuses_browser_and_clearing_the_blocklist() {
    let (mut c, _, b) = sample();
    assert_eq!(
        c.status(PluginFormat::Clap, "b.crash"),
        Some(PluginStatus::Blocklisted("crashed (signal 11)".into()))
    );
    c.set_enabled(PluginFormat::Clap, "a.fx", false);
    // The scanned ones (the browser lists the built-ins first).
    let names = |rows: Vec<core_host::catalog::CatalogRow>| -> Vec<String> {
        rows.into_iter()
            .filter(|r| r.plugin.format != PluginFormat::Builtin)
            .map(|r| r.plugin.id)
            .collect()
    };
    assert_eq!(names(c.rows()), ["a.fx", "a.synth", "b.crash"]);
    assert_eq!(names(c.browser(PluginKind::Effect)), Vec::<String>::new());
    assert_eq!(names(c.browser(PluginKind::Instrument)), ["a.synth"]);
    c.set_enabled(PluginFormat::Clap, "a.fx", true);
    assert_eq!(names(c.browser(PluginKind::Effect)), ["a.fx"]);
    assert_eq!(c.clear_blocklist(PluginFormat::Clap, "b.crash"), Some(b));
    assert!(
        c.get(PluginFormat::Clap, "b.crash").is_none(),
        "rescan pending"
    );
    assert_eq!(c.clear_blocklist(PluginFormat::Clap, "a.fx"), None);
}

#[test]
fn the_host_learns_paths_and_unavailable_plugins() {
    let bundle = test_plugins::bundle();
    let src = Source::clap_bundle(&bundle);
    // The version is the bundle's Info.plist (macOS); a Linux .clap is a
    // single library file with none.
    let version = if cfg!(target_os = "macos") {
        "1.0.0"
    } else {
        ""
    };
    assert_eq!(src.version, version);
    assert!(src.mtime > 0);
    let mut c = Catalog::new();
    c.record(
        &src,
        vec![
            entry(&src, "vizdaw.test.gain", PluginKind::Effect, ScanStatus::Ok),
            entry(&src, "vizdaw.test.nan", PluginKind::Effect, ScanStatus::Ok),
        ],
    );
    c.set_enabled(PluginFormat::Clap, "vizdaw.test.nan", false);
    let mut host = PluginHost::new(48_000.0, 512).unwrap();
    c.apply(&mut host);
    let mut b = core_engine::fixtures::Builder::new();
    let (_, gain) = b.plugin_dest("G", plugin("vizdaw.test.gain")).unwrap();
    let (_, nan) = b.plugin_dest("N", plugin("vizdaw.test.nan")).unwrap();
    host.sync(b.doc());
    host.wait_ready(std::time::Duration::from_secs(10));
    assert!(host.instance(gain).is_some(), "{:?}", host.failure(gain));
    assert_eq!(host.failure(nan), Some("Disabled in Plugin Manager"));
}

#[test]
fn newer_files_are_untouched_and_corrupt_ones_are_moved_aside() {
    let dir = temp("guard");
    let path = dir.join("plugins.json");
    let newer = r#"{"version":99,"future":true}"#;
    std::fs::write(&path, newer).unwrap();
    assert!(Catalog::load(&path).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);
    let (c, _, _) = sample();
    assert!(c.save(&path).is_err(), "save refuses to overwrite");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);

    std::fs::write(&path, "{ not json").unwrap();
    assert!(Catalog::load(&path).is_err());
    assert!(!path.exists());
    assert_eq!(
        std::fs::read_to_string(dir.join("plugins.json.corrupt")).unwrap(),
        "{ not json"
    );
    c.save(&path).unwrap();
    let leftovers: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty(), "no tmp left");
}

#[test]
fn apply_clears_only_its_own_reasons() {
    let bundle = test_plugins::bundle();
    let src = Source::clap_bundle(&bundle);
    let mut c = Catalog::new();
    c.record(
        &src,
        vec![entry(
            &src,
            "vizdaw.test.nan",
            PluginKind::Effect,
            ScanStatus::Ok,
        )],
    );
    c.set_enabled(PluginFormat::Clap, "vizdaw.test.nan", false);
    let mut host = PluginHost::new(48_000.0, 512).unwrap();
    c.apply(&mut host);
    let mut b = core_engine::fixtures::Builder::new();
    let (_, nan) = b.plugin_dest("N", plugin("vizdaw.test.nan")).unwrap();
    host.sync(b.doc());
    host.wait_ready(std::time::Duration::from_secs(10));
    assert_eq!(host.failure(nan), Some("Disabled in Plugin Manager"));
    c.set_enabled(PluginFormat::Clap, "vizdaw.test.nan", true);
    c.apply(&mut host);
    host.sync(b.doc());
    host.wait_ready(std::time::Duration::from_secs(10));
    assert!(host.instance(nan).is_some(), "{:?}", host.failure(nan));

    // A plugin the catalog never marked keeps the host's own failure.
    let mut host = PluginHost::new(48_000.0, 512).unwrap();
    let mut c = Catalog::new();
    c.record(
        &src,
        vec![entry(
            &src,
            "vizdaw.test.gain",
            PluginKind::Effect,
            ScanStatus::Ok,
        )],
    );
    let mut b = core_engine::fixtures::Builder::new();
    let (_, ghost) = b.plugin_dest("X", plugin("vizdaw.test.unknown")).unwrap();
    host.sync(b.doc());
    host.wait_ready(std::time::Duration::from_secs(10));
    let before = host.failure(ghost).map(str::to_string);
    assert!(before.is_some());
    c.apply(&mut host);
    assert_eq!(host.failure(ghost).map(str::to_string), before);
}

#[test]
fn save_refuses_to_overwrite_a_file_it_cannot_read() {
    let dir = temp("refuse");
    let path = dir.join("plugins.json");
    let (c, _, _) = sample();
    // Corrupt (as when moving it aside failed), not a catalog, non-UTF-8,
    // or not a file at all: left alone.
    let bad: [&[u8]; 3] = [
        b"{ not json",
        br#"{"version":1,"other":2}"#,
        &[0xFF, 0xFE, 0x00],
    ];
    for old in bad {
        std::fs::write(&path, old).unwrap();
        assert!(c.save(&path).is_err(), "{old:?}");
        assert_eq!(std::fs::read(&path).unwrap(), old);
    }
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    assert!(c.save(&path).is_err(), "a folder is not overwritten");
    std::fs::remove_dir(&path).unwrap();
    // A non-UTF-8 file is moved aside by `load`; then saving works.
    std::fs::write(&path, [0xFF, 0xFE, 0x00]).unwrap();
    assert!(Catalog::load(&path).is_err());
    assert!(!path.exists());
    assert!(dir.join("plugins.json.corrupt").exists());
    c.save(&path).unwrap();
    // A readable catalog is overwritten.
    c.save(&path).unwrap();
    assert_eq!(Catalog::load(&path).unwrap().entries(), c.entries());
}

#[test]
fn a_catalog_applied_to_two_hosts_clears_each_ones_marks() {
    use core_host::catalog::HostMarks;
    let bundle = test_plugins::bundle();
    let src = Source::clap_bundle(&bundle);
    let mut c = Catalog::new();
    c.record(
        &src,
        vec![entry(
            &src,
            "vizdaw.test.gain",
            PluginKind::Effect,
            ScanStatus::Ok,
        )],
    );
    c.set_enabled(PluginFormat::Clap, "vizdaw.test.gain", false);
    let mut b = core_engine::fixtures::Builder::new();
    let (_, gain) = b.plugin_dest("G", plugin("vizdaw.test.gain")).unwrap();
    let mut hosts: Vec<(PluginHost, HostMarks)> = (0..2)
        .map(|_| {
            (
                PluginHost::new(48_000.0, 512).unwrap(),
                HostMarks::default(),
            )
        })
        .collect();
    for (h, m) in &mut hosts {
        c.apply_to(h, m);
        h.sync(b.doc());
        h.wait_ready(std::time::Duration::from_secs(10));
        assert_eq!(h.failure(gain), Some("Disabled in Plugin Manager"));
    }
    c.set_enabled(PluginFormat::Clap, "vizdaw.test.gain", true);
    for (h, m) in &mut hosts {
        c.apply_to(h, m);
        h.sync(b.doc());
        h.wait_ready(std::time::Duration::from_secs(10));
        assert!(h.instance(gain).is_some(), "{:?}", h.failure(gain));
    }
}

/// Owner 2026-12-02: a format switched off is hidden and not scanned; what
/// a song uses of it stays known, so it goes on loading.
#[test]
fn a_format_that_is_off_is_hidden_and_not_scanned_but_still_loads() {
    let (mut c, a, _) = sample();
    let vst3 = Source {
        format: PluginFormat::Vst3,
        ..source("/p/V.vst3", 3)
    };
    c.set_formats_off([PluginFormat::Clap]);
    assert!(!c.scans(&a));
    assert!(c.scans(&vst3));
    // Only the built-ins, which are never off.
    assert!(
        c.browser(PluginKind::Effect)
            .iter()
            .all(|r| r.plugin.format == PluginFormat::Builtin)
    );
    assert!(c.browser(PluginKind::Instrument).is_empty());
    let rows = c.rows();
    assert!(rows.iter().all(|r| r.format_off && r.enabled), "{rows:?}");
    // Changed and new CLAP bundles wait; a gone one is missing all the
    // same; the old scan of the changed one stays, for its songs.
    let touched = source("/p/A.clap", 11);
    let new = source("/p/C.clap", 5);
    let found = [touched.clone(), new.clone(), vst3.clone()];
    assert_eq!(c.mark_found(&found), std::slice::from_ref(&vst3));
    assert_eq!(
        c.status(PluginFormat::Clap, "a.synth"),
        Some(PluginStatus::Ok)
    );
    assert_eq!(
        c.status(PluginFormat::Clap, "b.crash"),
        Some(PluginStatus::Missing)
    );
    // On again: they are scanned, and what is known shows.
    c.record(&vst3, vec![]);
    c.set_formats_off([]);
    let scanned = |r: &&core_host::catalog::CatalogRow| r.plugin.format != PluginFormat::Builtin;
    assert_eq!(
        c.browser(PluginKind::Effect).iter().filter(scanned).count(),
        1
    );
    assert_eq!(c.mark_found(&found), [touched, new, vst3]);

    // The host is told nothing of it: the plug-in loads.
    let src = Source::clap_bundle(&test_plugins::bundle());
    let mut c = Catalog::new();
    c.record(
        &src,
        vec![entry(
            &src,
            "vizdaw.test.gain",
            PluginKind::Effect,
            ScanStatus::Ok,
        )],
    );
    c.set_formats_off([PluginFormat::Clap]);
    let mut host = PluginHost::new(48_000.0, 512).unwrap();
    c.apply(&mut host);
    let mut b = core_engine::fixtures::Builder::new();
    let (_, gain) = b.plugin_dest("G", plugin("vizdaw.test.gain")).unwrap();
    host.sync(b.doc());
    host.wait_ready(std::time::Duration::from_secs(10));
    assert!(host.instance(gain).is_some(), "{:?}", host.failure(gain));
}

/// A format switched off while a scan has some of it still to check: the
/// scan's old entries come back, and the file never lost them, so a quit
/// or a crash in between costs a song nothing.
#[test]
fn a_format_switched_off_before_its_scan_keeps_what_was_known() {
    let dir = temp("owed");
    let path = dir.join("plugins.json");
    let off = [PluginFormat::Clap];
    let status = |c: &Catalog, id: &str| c.status(PluginFormat::Clap, id);
    let crash = Some(PluginStatus::Blocklisted("crashed (signal 11)".into()));
    let (mut c, a, b) = sample();
    let touched = source("/p/A.clap", 11);
    let found = [touched.clone(), b.clone()];
    assert_eq!(c.mark_found(&found), std::slice::from_ref(&touched));
    assert_eq!(c.clear_blocklist(PluginFormat::Clap, "b.crash"), Some(b));
    assert!(c.entries().is_empty(), "both wait for their scan");
    c.save(&path).unwrap();
    // Quit here. The next launch scans both; with the format off it keeps
    // both.
    let mut next = Catalog::load(&path).unwrap();
    assert_eq!(next.mark_found(&found), found);
    let mut next = Catalog::load(&path).unwrap();
    next.set_formats_off(off);
    assert!(next.mark_found(&found).is_empty());
    assert_eq!(status(&next, "a.synth"), Some(PluginStatus::Ok));
    assert_eq!(status(&next, "b.crash"), crash);

    // No quit: another format's switch changes nothing, its own brings
    // them back, and on again both are scanned.
    c.set_formats_off([PluginFormat::Vst3]);
    assert!(c.entries().is_empty());
    c.set_formats_off(off);
    assert_eq!(c.entries().len(), 3);
    assert_eq!(status(&c, "a.synth"), Some(PluginStatus::Ok));
    assert_eq!(c.entries()[0].source, a, "as scanned before");
    assert_eq!(status(&c, "b.crash"), crash);
    c.set_formats_off([]);
    assert_eq!(c.mark_found(&found), found);

    // What was scanned after all replaces them for good.
    c.record(&touched, vec![]);
    c.save(&path).unwrap();
    c.set_formats_off(off);
    assert_eq!(status(&c, "a.synth"), None);
    assert_eq!(
        status(&Catalog::load(&path).unwrap(), "a.synth"),
        None,
        "nor from the file"
    );
}

/// The app's own plug-ins are never hidden: those in its folder, and
/// Multi-Q wherever it is.
#[test]
fn bundled_plugins_stay_when_their_format_is_off() {
    let (mut c, ..) = sample();
    let own = source("/App/PlugIns/Own.clap", 1);
    let multiq = source("/p/Multi-Q.clap", 1);
    let ok = |s: &Source, id: &str| vec![entry(s, id, PluginKind::Effect, ScanStatus::Ok)];
    c.record(&own, ok(&own, "own.fx"));
    c.record(&multiq, ok(&multiq, core_host::bundled::MULTIQ_CLAP_ID));
    c.set_preferred_dir(Some("/App/PlugIns".into()));
    c.set_formats_off([PluginFormat::Clap]);
    assert!(c.scans(&own) && c.scans(&multiq));
    let mut ids: Vec<String> = c
        .browser(PluginKind::Effect)
        .into_iter()
        .filter(|r| r.plugin.format != PluginFormat::Builtin)
        .map(|r| r.plugin.id)
        .collect();
    ids.sort();
    assert_eq!(ids, [core_host::bundled::MULTIQ_CLAP_ID, "own.fx"]);
}

/// Plug-in suite Task 4: a CLAP or VST3 parameter keeps the linear taper,
/// no unit and no choices, and its catalogue JSON has none of those keys,
/// so an older build reads the catalogue as before.
#[test]
fn catalog_json_of_a_clap_entry_is_unchanged() {
    use core_host::ParamInfo;
    use core_model::automation::{ParamTaper, ParamUnit};
    use core_model::mixer::ParamId;
    let p = ParamInfo {
        id: ParamId(3),
        name: "Depth".into(),
        module: "Main".into(),
        min: 0.0,
        max: 1.0,
        default: 0.5,
        stepped: false,
        automatable: true,
        hidden: false,
        read_only: false,
        taper: ParamTaper::default(),
        unit: ParamUnit::default(),
        choices: Vec::new(),
    };
    let json = serde_json::to_string(&p).unwrap();
    assert_eq!(
        json,
        r#"{"id":3,"name":"Depth","module":"Main","min":0.0,"max":1.0,"default":0.5,"stepped":false,"automatable":true,"hidden":false}"#
    );
    // It reads back with the defaults.
    assert_eq!(serde_json::from_str::<ParamInfo>(&json).unwrap(), p);
    // A built-in's row does carry them.
    let row = ParamInfo {
        taper: ParamTaper::Log,
        unit: ParamUnit::Hz,
        choices: vec!["A".into()],
        ..p
    };
    let json = serde_json::to_string(&row).unwrap();
    assert!(
        json.contains(r#""taper":"log","unit":"hz","choices":["A"]"#),
        "{json}"
    );
    assert_eq!(serde_json::from_str::<ParamInfo>(&json).unwrap(), row);
}

/// Plugin-suite Task 5: an empty catalogue's effect browser starts with
/// every registered built-in, path `builtin:<id>`, status OK, never
/// scanned; the instrument browser has none.
#[test]
fn browser_lists_builtins_first_and_never_scans_them() {
    let mut c = Catalog::new();
    assert!(c.rows().is_empty(), "built-ins are not catalogue entries");
    let units = core_host::builtin::units();
    let ids: Vec<&str> = units.iter().map(|d| d.id).collect();
    assert!(
        ids.contains(&"compressor") && ids.contains(&"test-gain") && ids.contains(&"looper"),
        "{ids:?}"
    );
    let fx = c.browser(PluginKind::Effect);
    let got: Vec<&str> = fx.iter().map(|r| r.plugin.id.as_str()).collect();
    assert_eq!(got, ids);
    for r in &fx {
        assert_eq!(r.plugin.format, PluginFormat::Builtin);
        assert_eq!(r.plugin.vendor, "VizDAW");
        assert_eq!(
            r.source.path,
            PathBuf::from(format!("builtin:{}", r.plugin.id))
        );
        assert_eq!(r.status, PluginStatus::Ok);
        assert_eq!(r.kind, Some(PluginKind::Effect));
        assert!(r.enabled && !r.format_off);
    }
    assert!(c.browser(PluginKind::Instrument).is_empty());
    // A scanned effect follows them.
    let a = source("/p/A.clap", 10);
    c.record(
        &a,
        vec![entry(&a, "a.fx", PluginKind::Effect, ScanStatus::Ok)],
    );
    let fx = c.browser(PluginKind::Effect);
    assert_eq!(fx.len(), ids.len() + 1);
    assert_eq!(fx.last().map(|r| r.plugin.id.as_str()), Some("a.fx"));
    assert!(
        fx[..ids.len()]
            .iter()
            .all(|r| r.plugin.format == PluginFormat::Builtin)
    );
    // Never handed to the scanner.
    assert!(c.mark_found(&[a]).is_empty());
}

#[test]
fn formats_off_never_hides_builtins() {
    let mut c = Catalog::new();
    let all = c.browser(PluginKind::Effect);
    c.set_formats_off([
        PluginFormat::Clap,
        PluginFormat::Vst3,
        PluginFormat::Au,
        PluginFormat::Builtin,
    ]);
    assert_eq!(c.browser(PluginKind::Effect), all);
    assert!(!all.is_empty());
}
