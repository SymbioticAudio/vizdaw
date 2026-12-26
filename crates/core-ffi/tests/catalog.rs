//! The plugin catalog through the FFI (spec §8, §9): scanning in the
//! background with the real scanner against the in-repo test bundle, the
//! Plugin Manager's statuses and actions, the browser's lists, disabling a
//! plugin a project uses, and catalog files the app must not overwrite.
//! Never touches the user's real catalog: every test has its own folder.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use vizdaw_ffi::host::{force_offline, reset_host};
use vizdaw_ffi::{
    CatalogConfig, CatalogRowFfi, PluginCatalog, PluginFormatTag, PluginKey, PluginKindTag,
    PluginRefRow, PluginStatusRow, Session, SlotStatus,
};

static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    force_offline();
    reset_host();
    g
}

/// A folder with a copy of the test bundle in a `CLAP` subfolder.
fn plugins_dir() -> (tempfile::TempDir, PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let clap = d.path().join("CLAP");
    std::fs::create_dir_all(&clap).unwrap();
    test_plugins::copy_bundle(&clap.join(test_plugins::bundle().file_name().unwrap()));
    (d, clap)
}

fn config(dir: &Path, clap: &Path) -> CatalogConfig {
    CatalogConfig {
        path: dir.join("plugins.json").to_string_lossy().into_owned(),
        scanner: test_plugins::scanner().to_string_lossy().into_owned(),
        clap_dirs: vec![clap.to_string_lossy().into_owned()],
        include_au: false,
        // Under a loaded machine 2 s was too short for the listing (a
        // missing plugin, then a panic). The hanger waits the whole
        // timeout in every scan, so this stays well under 20 s.
        timeout_ms: Some(8_000),
        include_vst3: false,
        vst3_dirs: Vec::new(),
    }
}

fn wait_scan(c: &PluginCatalog) {
    let t = Instant::now();
    while c.progress().unwrap().running {
        assert!(t.elapsed() < Duration::from_secs(60), "scan never ended");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn status(c: &PluginCatalog, id: &str) -> PluginStatusRow {
    c.rows()
        .unwrap()
        .into_iter()
        .find(|r| r.plugin.id == id)
        .map(|r| r.status)
        .unwrap_or_else(|| panic!("{id} not in the catalog"))
}

fn key(id: &str) -> PluginKey {
    PluginKey {
        format: PluginFormatTag::Clap,
        id: id.into(),
    }
}

fn scanned() -> (tempfile::TempDir, Arc<PluginCatalog>) {
    let (d, clap) = plugins_dir();
    let c = PluginCatalog::open(config(d.path(), &clap)).unwrap();
    assert!(
        c.take_problem().unwrap().is_none(),
        "a missing file is an empty catalog"
    );
    assert!(c.rows().unwrap().is_empty());
    c.scan(false).unwrap();
    wait_scan(&c);
    (d, c)
}

#[test]
fn a_scan_fills_the_manager_and_blocklists_crashers() {
    let _g = serial();
    let (d, c) = scanned();
    assert_eq!(status(&c, "vizdaw.test.gain"), PluginStatusRow::Ok);
    assert_eq!(
        status(&c, "vizdaw.test.crasher"),
        PluginStatusRow::Blocklisted {
            reason: "crashed (signal 11)".into()
        }
    );
    assert_eq!(
        status(&c, "vizdaw.test.hanger"),
        PluginStatusRow::Blocklisted {
            reason: "timed out".into()
        }
    );
    let p = c.progress().unwrap();
    assert_eq!((p.done, p.total), (1, 1), "one bundle");
    // The browser lists usable plugins of one kind.
    let ids = |rows: Vec<CatalogRowFfi>| -> Vec<String> {
        rows.into_iter().map(|r| r.plugin.id).collect()
    };
    let fx = ids(c.browser(PluginKindTag::Effect).unwrap());
    assert!(fx.contains(&"vizdaw.test.gain".to_string()));
    assert!(!fx.contains(&"vizdaw.test.crasher".to_string()));
    assert_eq!(
        ids(c.browser(PluginKindTag::Instrument).unwrap()),
        ["vizdaw.test.synth4"]
    );
    // Saved: a new catalog reads the same (open replaces the global one,
    // so compare with a snapshot taken before).
    let before = c.rows().unwrap();
    let again = PluginCatalog::open(config(d.path(), Path::new("/nonexistent"))).unwrap();
    assert_eq!(again.rows().unwrap(), before);
    assert!(!before.is_empty());
    // Unchanged bundles are not scanned again.
    again.scan(false).unwrap();
    assert!(!again.progress().unwrap().running);
    assert!(
        c.reveal_path(key("vizdaw.test.gain"))
            .unwrap()
            .unwrap()
            .ends_with(".clap")
    );
}

/// Owner 2026-12-02: CLAP switched off. Nothing of it is scanned ("Rescan
/// All", Rescan Selected and Clear Blocklist too), offered or given to
/// Co-Producer; a song that uses one loads it, and undo, duplicate and
/// paste of its slot work.
#[test]
fn a_format_switched_off_is_neither_scanned_nor_offered_but_songs_keep_it() {
    use vizdaw_ffi::catalog::set_plugin_formats_off;
    struct On;
    impl Drop for On {
        fn drop(&mut self) {
            set_plugin_formats_off(vec![]);
        }
    }
    let _g = serial();
    let _on = On;
    // Off before the catalog opens (the launch's order): it stays off.
    set_plugin_formats_off(vec![PluginFormatTag::Clap]);
    let (d, clap) = plugins_dir();
    let c = PluginCatalog::open(config(d.path(), &clap)).unwrap();
    for all in [false, true] {
        c.scan(all).unwrap();
        wait_scan(&c);
        assert!(c.rows().unwrap().is_empty(), "scanned (all: {all})");
    }
    // On: what is not known is scanned.
    set_plugin_formats_off(vec![]);
    c.scan(false).unwrap();
    wait_scan(&c);
    assert_eq!(status(&c, "vizdaw.test.gain"), PluginStatusRow::Ok);

    set_plugin_formats_off(vec![PluginFormatTag::Clap]);
    // Only the built-ins, which are never off.
    assert!(
        c.browser(PluginKindTag::Effect)
            .unwrap()
            .iter()
            .all(|r| r.plugin.format == PluginFormatTag::Builtin)
    );
    assert!(c.browser(PluginKindTag::Instrument).unwrap().is_empty());
    assert!(c.rows().unwrap().iter().all(|r| r.format_off));
    let known = c.rows().unwrap();
    c.rescan(vec![key("vizdaw.test.gain")]).unwrap();
    wait_scan(&c);
    assert_eq!(c.progress().unwrap().total, 0, "Rescan Selected skips it");
    c.clear_blocklist(vec![key("vizdaw.test.crasher")]).unwrap();
    c.scan(true).unwrap();
    wait_scan(&c);
    assert_eq!(c.rows().unwrap(), known, "nothing is forgotten");
    let listed = vizdaw_ffi::mixer_chores::co_producer_plugins(None).plugins;
    // Listed (gap slice Task 19, M5) but not usable while its format is off.
    assert!(
        listed.iter().all(|p| p.format == "built_in" || !p.usable),
        "{listed:?}"
    );

    // A song with one: it loads and lives through undo and a duplicate.
    let gain = PluginRefRow {
        format: PluginFormatTag::Clap,
        id: "vizdaw.test.gain".into(),
        name: "Test Gain".into(),
        vendor: "VizDAW".into(),
        version: "1.0.0".into(),
    };
    let s = Session::new_demo().unwrap();
    let strip = s.mixer().unwrap().strips[0].id;
    s.add_insert(strip, None, gain.clone()).unwrap();
    let live = |s: &Session, n: usize| {
        let t = Instant::now();
        loop {
            s.idle().unwrap();
            let slots = s.plugin_slots().unwrap();
            if slots.len() >= n && slots.iter().all(|x| x.status == SlotStatus::Live) {
                return;
            }
            assert!(t.elapsed() < Duration::from_secs(60), "{slots:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    live(&s, 1);
    let slot = s.plugin_slots().unwrap()[0].id;
    s.remove_insert(slot).unwrap();
    s.undo().unwrap();
    live(&s, 1);
    // A track that plays one, duplicated.
    let synth = PluginRefRow {
        id: "vizdaw.test.synth4".into(),
        name: "Synth".into(),
        ..gain
    };
    let dest = s.mixer().unwrap().strips.len();
    s.add_plugin_instrument("Synth".into(), synth).unwrap();
    assert!(s.mixer().unwrap().strips.len() > dest);
    live(&s, 2);
    let seq = s.snapshot().unwrap().sequences;
    let seq = seq.iter().find(|q| q.top_level).unwrap().id;
    let lane = s.lanes(seq).unwrap().last().unwrap().id;
    s.duplicate_track(seq, lane).unwrap();
    live(&s, 2);
    let song = d.path().join("Song.vizdaw");
    s.save_as(song.to_string_lossy().into_owned()).unwrap();
    s.close().unwrap();
    let s = Session::open(song.to_string_lossy().into_owned()).unwrap();
    live(&s, 2);
    s.close().unwrap();
}

/// A format switched off while a scan runs: the changed bundles still in
/// its queue, and those whose blocklist entry was just cleared, are not
/// scanned, and keep what was known of them.
#[test]
fn a_format_switched_off_during_a_scan_loses_no_entry() {
    use core_host::catalog::{Catalog, CatalogEntry, ScanStatus, Source};
    use vizdaw_ffi::catalog::set_plugin_formats_off;
    struct On;
    impl Drop for On {
        fn drop(&mut self) {
            set_plugin_formats_off(vec![]);
        }
    }
    let _g = serial();
    let _on = On;
    // Two more bundles than are scanned at once. Each has the hanger, so
    // the last two are still queued at the switch.
    let d = tempfile::tempdir().unwrap();
    let clap = d.path().join("CLAP");
    std::fs::create_dir_all(&clap).unwrap();
    let bundles: Vec<PathBuf> = (0..core_host::scan::PARALLEL + 2)
        .map(|i| clap.join(format!("B{i}.clap")))
        .collect();
    for b in &bundles {
        test_plugins::copy_bundle(b);
    }
    let paths = |c: Vec<PathBuf>| -> Vec<PathBuf> {
        let mut c: Vec<PathBuf> = c.into_iter().filter(|p| bundles.contains(p)).collect();
        c.sort();
        c.dedup();
        c
    };
    for cleared in [false, true] {
        set_plugin_formats_off(vec![]);
        let mut cfg = config(d.path(), &clap);
        cfg.timeout_ms = Some(2_000);
        let file = PathBuf::from(&cfg.path);
        let mut cat = Catalog::new();
        for (i, b) in bundles.iter().enumerate() {
            let mut source = Source::clap_bundle(b);
            let mut status = ScanStatus::Ok;
            if cleared {
                let reason = "timed out".into();
                status = ScanStatus::Blocklisted { reason };
            } else {
                source.mtime = 1;
            }
            let plugin = core_model::mixer::PluginRef {
                format: core_model::mixer::PluginFormat::Clap,
                id: format!("old.{i}"),
                name: "Old".into(),
                vendor: String::new(),
                version: "1".into(),
            };
            let entry = CatalogEntry {
                source: source.clone(),
                plugin,
                kind: None,
                info: None,
                status,
            };
            cat.record(&source, vec![entry]);
        }
        cat.save(&file).unwrap();
        let c = PluginCatalog::open(cfg).unwrap();
        if cleared {
            let keys = (0..bundles.len()).map(|i| key(&format!("old.{i}")));
            c.clear_blocklist(keys.collect()).unwrap();
        } else {
            c.scan(false).unwrap();
        }
        // Time for the first ones to start (the hanger holds each for 2 s).
        std::thread::sleep(Duration::from_millis(200));
        assert!(c.progress().unwrap().running);
        set_plugin_formats_off(vec![PluginFormatTag::Clap]);
        // A quit here: the file still has them all.
        let saved = Catalog::load(&file).unwrap();
        let saved = saved.entries().iter().map(|e| e.source.path.clone());
        assert_eq!(paths(saved.collect()), bundles, "cleared: {cleared}");
        wait_scan(&c);
        let rows = c.rows().unwrap();
        let known = rows.iter().map(|r| PathBuf::from(&r.path));
        assert_eq!(paths(known.collect()), bundles, "cleared: {cleared}");
        let old = rows.iter().filter(|r| r.plugin.id.starts_with("old."));
        assert!(old.count() >= 2, "the queued ones were not scanned");
        assert!(c.take_problem().unwrap().is_none());
    }
}

#[test]
fn disabling_a_plugin_makes_its_slots_placeholders_until_enabled() {
    let _g = serial();
    let (_d, c) = scanned();
    c.set_enabled(key("vizdaw.test.gain"), false).unwrap();
    assert_eq!(status(&c, "vizdaw.test.gain"), PluginStatusRow::Disabled);
    assert!(
        !c.browser(PluginKindTag::Effect)
            .unwrap()
            .iter()
            .any(|r| r.plugin.id == "vizdaw.test.gain")
    );
    let s = Session::new_demo().unwrap();
    let synth = s.mixer().unwrap().strips[0].id;
    s.add_insert(
        synth,
        None,
        PluginRefRow {
            format: PluginFormatTag::Clap,
            id: "vizdaw.test.gain".into(),
            name: "Test Gain".into(),
            vendor: "VizDAW".into(),
            version: "1.0.0".into(),
        },
    )
    .unwrap();
    let slot = |s: &Session| s.plugin_slots().unwrap()[0].status.clone();
    assert_eq!(
        slot(&s),
        SlotStatus::Placeholder {
            reason: "Disabled in Plugin Manager".into()
        }
    );
    c.set_enabled(key("vizdaw.test.gain"), true).unwrap();
    let t = Instant::now();
    while slot(&s) != SlotStatus::Live {
        assert!(t.elapsed() < Duration::from_secs(10), "{:?}", slot(&s));
        s.idle().unwrap();
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn clearing_a_blocklist_entry_scans_the_bundle_again() {
    let _g = serial();
    let (_d, c) = scanned();
    c.clear_blocklist(vec![key("vizdaw.test.crasher")]).unwrap();
    wait_scan(&c);
    // It crashes again, so it is blocklisted again; the others are back.
    assert!(matches!(
        status(&c, "vizdaw.test.crasher"),
        PluginStatusRow::Blocklisted { .. }
    ));
    assert_eq!(status(&c, "vizdaw.test.gain"), PluginStatusRow::Ok);
    c.rescan(vec![key("vizdaw.test.gain")]).unwrap();
    wait_scan(&c);
    assert_eq!(status(&c, "vizdaw.test.gain"), PluginStatusRow::Ok);
}

#[test]
fn a_batch_clear_scans_once_and_a_blocklisted_plugin_can_be_switched_off() {
    let _g = serial();
    let (_d, c) = scanned();
    let enabled = |id: &str| {
        c.rows()
            .unwrap()
            .into_iter()
            .find(|r| r.plugin.id == id)
            .unwrap()
            .enabled
    };
    // Off stays off for a blocklisted plugin, and on again works.
    c.set_enabled(key("vizdaw.test.crasher"), false).unwrap();
    assert!(!enabled("vizdaw.test.crasher"));
    assert!(matches!(
        status(&c, "vizdaw.test.crasher"),
        PluginStatusRow::Blocklisted { .. }
    ));
    assert!(enabled("vizdaw.test.gain"));
    c.set_enabled(key("vizdaw.test.crasher"), true).unwrap();
    assert!(enabled("vizdaw.test.crasher"));
    // Several keys (one twice, one not blocklisted) start one scan.
    c.clear_blocklist(vec![
        key("vizdaw.test.crasher"),
        key("vizdaw.test.crasher"),
        key("vizdaw.test.gain"),
    ])
    .unwrap();
    assert!(c.progress().unwrap().running);
    // A second clear while it runs fails up front.
    assert!(c.clear_blocklist(vec![key("vizdaw.test.crasher")]).is_err());
    wait_scan(&c);
    assert!(matches!(
        status(&c, "vizdaw.test.crasher"),
        PluginStatusRow::Blocklisted { .. }
    ));
}

#[test]
fn a_newer_catalog_is_reported_and_never_overwritten() {
    let _g = serial();
    let (d, clap) = plugins_dir();
    let path = d.path().join("plugins.json");
    let newer = r#"{"version":99,"entries":[],"disabled":[]}"#;
    std::fs::write(&path, newer).unwrap();
    let c = PluginCatalog::open(config(d.path(), &clap)).unwrap();
    let p = c.take_problem().unwrap().unwrap();
    assert!(p.contains("newer"), "{p}");
    assert!(c.take_problem().unwrap().is_none(), "shown once");
    c.set_enabled(key("vizdaw.test.gain"), false).unwrap();
    let p = c.take_problem().unwrap().unwrap();
    assert!(p.contains("not overwriting"), "{p}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);
}

#[test]
fn a_corrupt_catalog_is_moved_aside_and_reported() {
    let _g = serial();
    let (d, clap) = plugins_dir();
    let path = d.path().join("plugins.json");
    std::fs::write(&path, "{ not json").unwrap();
    let c = PluginCatalog::open(config(d.path(), &clap)).unwrap();
    assert!(c.take_problem().unwrap().unwrap().contains(".corrupt"));
    assert!(d.path().join("plugins.json.corrupt").exists());
    assert!(c.rows().unwrap().is_empty());
    // A missing scanner is an error, not a hang.
    let mut cfg = config(d.path(), &clap);
    cfg.scanner = "/nonexistent/vizdaw-scan".into();
    let c = PluginCatalog::open(cfg).unwrap();
    assert!(c.scan(true).is_err());
    assert!(!c.progress().unwrap().running);
}

// ---------------------------------------------------------------------------
// Turning a plugin off unloads it from every open project at once; its
// settings are kept (Task 15).

/// A catalog in its own folder knowing the test bundle (no scan).
fn known() -> (tempfile::TempDir, Arc<PluginCatalog>) {
    let (d, clap) = plugins_dir();
    let c = PluginCatalog::open(config(d.path(), &clap)).unwrap();
    vizdaw_ffi::catalog::add_test_bundle(&test_plugins::bundle()).unwrap();
    (d, c)
}

/// The demo with a Test Gain insert: (session, slot).
fn demo_with_gain() -> (Arc<Session>, u64) {
    let s = Session::new_demo().unwrap();
    let synth = s.mixer().unwrap().strips[0].id;
    s.add_insert(
        synth,
        None,
        PluginRefRow {
            format: PluginFormatTag::Clap,
            id: "vizdaw.test.gain".into(),
            name: "Test Gain".into(),
            vendor: "VizDAW".into(),
            version: "1.0.0".into(),
        },
    )
    .unwrap();
    let id = s.plugin_slots().unwrap()[0].id;
    (s, id)
}

fn slot_status(s: &Session, id: u64) -> SlotStatus {
    s.plugin_slots()
        .unwrap()
        .into_iter()
        .find(|r| r.id == id)
        .unwrap()
        .status
}

fn idle_until(sessions: &[&Session], mut done: impl FnMut() -> bool) {
    let t = Instant::now();
    while !done() {
        assert!(t.elapsed() < Duration::from_secs(10), "timed out");
        for s in sessions {
            s.idle().unwrap();
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Gain as the running plug-in itself holds it (not a value on its way).
fn gain_value(s: &Session, id: u64) -> Option<f64> {
    s.debug_plugin_param(id, 0).ok()
}

const DISABLED: &str = "Disabled in Plugin Manager";

fn disabled() -> SlotStatus {
    SlotStatus::Placeholder {
        reason: DISABLED.into(),
    }
}

#[test]
fn disabling_a_plugin_unloads_it_from_every_open_project_and_keeps_its_settings() {
    let _g = serial();
    let (d, c) = known();
    let path = d.path().join("p.vizdaw");
    let (a, ia) = demo_with_gain();
    a.save_as(path.to_string_lossy().into_owned()).unwrap();
    let (b, ib) = demo_with_gain();
    let song = a
        .snapshot()
        .unwrap()
        .sequences
        .iter()
        .find(|r| r.name == "Song")
        .unwrap()
        .id;
    a.play(song).unwrap();
    idle_until(&[&a, &b], || {
        slot_status(&a, ia) == SlotStatus::Live
            && slot_status(&b, ib) == SlotStatus::Live
            && a.transport().unwrap().report.is_empty()
    });
    // A setting only the plugin holds (a control not committed).
    a.set_param(ia, 0, 0.25).unwrap();
    idle_until(&[&a, &b], || gain_value(&a, ia) == Some(0.25));
    a.save().unwrap();
    let project = path.join(core_model::file::PROJECT_FILE);
    let saved = std::fs::read_to_string(&project).unwrap();
    let undo = |s: &Session| s.snapshot().unwrap().undo_label;
    let (undo_a, undo_b) = (undo(&a), undo(&b));
    let loads = vizdaw_ffi::host::loads();

    c.set_enabled(key("vizdaw.test.gain"), false).unwrap();
    // The next timer step of each project unloads it.
    a.idle().unwrap();
    b.idle().unwrap();
    assert_eq!(slot_status(&a, ia), disabled());
    assert_eq!(slot_status(&b, ib), disabled());
    assert!(a.params(ia).unwrap().is_empty(), "no instance");
    assert!(vizdaw_ffi::host::loads() > loads, "the engine reloaded");
    let t = a.transport().unwrap();
    assert!(
        t.report.iter().any(|l| l.contains(DISABLED)),
        "{:?}",
        t.report
    );
    assert!(t.faults.is_empty(), "{:?}", t.faults);
    // No undo step, and the project is the one saved: its state was
    // captured, nothing else changed.
    assert_eq!((undo(&a), undo(&b)), (undo_a.clone(), undo_b.clone()));
    assert!(a.debug_slot_state(ia).unwrap().is_some());
    assert!(b.debug_slot_state(ib).unwrap().is_some());
    assert!(!a.snapshot().unwrap().dirty, "same state as saved");
    a.save().unwrap();
    assert_eq!(std::fs::read_to_string(&project).unwrap(), saved);

    // Enabled again: both load at once, with their settings.
    c.set_enabled(key("vizdaw.test.gain"), true).unwrap();
    idle_until(&[&a, &b], || {
        slot_status(&a, ia) == SlotStatus::Live && slot_status(&b, ib) == SlotStatus::Live
    });
    assert_eq!(gain_value(&a, ia), Some(0.25));
    idle_until(&[&a, &b], || a.transport().unwrap().report.is_empty());
    assert_eq!((undo(&a), undo(&b)), (undo_a, undo_b));
}

#[test]
fn a_plugin_disabled_while_the_registry_is_busy_is_unloaded_on_the_next_idle() {
    let _g = serial();
    let (_d, c) = known();
    let (s, id) = demo_with_gain();
    idle_until(&[&s], || slot_status(&s, id) == SlotStatus::Live);
    // A nested run loop inside a plugin call: the change waits.
    vizdaw_ffi::plugins::with(0, |_| {
        c.set_enabled(key("vizdaw.test.gain"), false).unwrap();
        assert!(s.idle().unwrap().problems.is_empty(), "skipped");
    })
    .unwrap();
    assert_eq!(slot_status(&s, id), SlotStatus::Live, "not applied yet");
    let u = s.idle().unwrap();
    assert!(u.slots_changed);
    assert_eq!(slot_status(&s, id), disabled());
    assert!(s.snapshot().unwrap().undo_label.is_some(), "only the add");
    s.undo().unwrap();
    assert!(
        s.snapshot().unwrap().undo_label.is_none(),
        "no step of its own"
    );
    c.set_enabled(key("vizdaw.test.gain"), true).unwrap();
}

#[test]
fn a_scan_that_cannot_save_says_so() {
    let _g = serial();
    let (d, clap) = plugins_dir();
    let path = d.path().join("plugins.json");
    let c = PluginCatalog::open(config(d.path(), &clap)).unwrap();
    assert!(c.take_problem().unwrap().is_none());
    c.scan(false).unwrap();
    // While the scan runs (the hanger holds it for its whole timeout), a
    // newer app writes the file: the scan's own save must refuse, and say so.
    let newer = r#"{"version": 99, "entries": [], "disabled": []}"#;
    std::fs::write(&path, newer).unwrap();
    assert!(c.progress().unwrap().running, "the scan ended too early");
    wait_scan(&c);
    let p = c.take_problem().unwrap().unwrap_or_default();
    assert!(p.starts_with("plugin settings not saved:"), "{p:?}");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        newer,
        "left untouched"
    );
}

// ---------------------------------------------------------------------------
// VST3 (host track H1 Task 2): found in the VST3 folders when asked, and
// each class scanned on its own.

/// A folder with a copy of the VST3 test bundle in a `VST3` subfolder.
fn vst3_dir(d: &Path) -> PathBuf {
    let vst3 = d.join("VST3");
    std::fs::create_dir_all(&vst3).unwrap();
    test_plugins::copy_vst3_bundle(&vst3.join("VizDAW Test.vst3"));
    vst3
}

fn vst3_key(id: &str) -> PluginKey {
    PluginKey {
        format: PluginFormatTag::Vst3,
        id: id.into(),
    }
}

#[test]
fn vst3_bundles_are_scanned_when_asked_and_saved() {
    let _g = serial();
    let (d, clap) = plugins_dir();
    let vst3 = vst3_dir(d.path());
    let mut cfg = config(d.path(), &clap);
    cfg.include_vst3 = true;
    cfg.vst3_dirs = vec![vst3.to_string_lossy().into_owned()];
    let c = PluginCatalog::open(cfg).unwrap();
    c.scan(false).unwrap();
    wait_scan(&c);
    assert_eq!(
        c.progress().unwrap().total,
        2,
        "one CLAP and one VST3 bundle"
    );
    let row = |id: &str| {
        c.rows()
            .unwrap()
            .into_iter()
            .find(|r| r.plugin.id == id && r.plugin.format == PluginFormatTag::Vst3)
            .unwrap_or_else(|| panic!("{id} not in the catalog"))
    };
    assert_eq!(row(test_plugins::VST3_GAIN_ID).status, PluginStatusRow::Ok);
    assert_eq!(
        row(test_plugins::VST3_SYNTH_ID).kind,
        Some(PluginKindTag::Instrument)
    );
    assert_eq!(
        row(test_plugins::VST3_CRASHER_ID).status,
        PluginStatusRow::Blocklisted {
            reason: "crashed (signal 11)".into()
        }
    );
    assert_eq!(
        c.reveal_path(vst3_key(test_plugins::VST3_GAIN_ID)).unwrap(),
        Some(vst3.join("VizDAW Test.vst3").to_string_lossy().into_owned())
    );
    // Turning a VST3 plug-in off is saved, and read back.
    c.set_enabled(vst3_key(test_plugins::VST3_GAIN_ID), false)
        .unwrap();
    let again = PluginCatalog::open(config(d.path(), &clap)).unwrap();
    assert!(again.take_problem().unwrap().is_none());
    let gain = again
        .rows()
        .unwrap()
        .into_iter()
        .find(|r| r.plugin.id == test_plugins::VST3_GAIN_ID)
        .unwrap();
    assert!(!gain.enabled);
}

#[test]
fn vst3_folders_are_not_searched_unless_asked() {
    let _g = serial();
    let (d, clap) = plugins_dir();
    let vst3 = vst3_dir(d.path());
    let mut cfg = config(d.path(), &clap);
    cfg.vst3_dirs = vec![vst3.to_string_lossy().into_owned()];
    let c = PluginCatalog::open(cfg).unwrap();
    c.scan(false).unwrap();
    wait_scan(&c);
    assert_eq!(c.progress().unwrap().total, 1);
    assert!(
        c.rows()
            .unwrap()
            .iter()
            .all(|r| r.plugin.format == PluginFormatTag::Clap)
    );
}

/// Plugin-suite Task 5: the effect browser lists the built-ins first,
/// path `builtin:<id>`; switching "Builtin" off changes nothing.
#[test]
fn the_effect_browser_starts_with_the_builtins_which_are_never_off() {
    use vizdaw_ffi::catalog::set_plugin_formats_off;
    struct On;
    impl Drop for On {
        fn drop(&mut self) {
            set_plugin_formats_off(vec![]);
        }
    }
    let _g = serial();
    let _on = On;
    let (_d, c) = scanned();
    let fx = c.browser(PluginKindTag::Effect).unwrap();
    let n = fx
        .iter()
        .take_while(|r| r.plugin.format == PluginFormatTag::Builtin)
        .count();
    assert!(n > 0, "{fx:?}");
    assert!(
        fx[n..]
            .iter()
            .all(|r| r.plugin.format != PluginFormatTag::Builtin)
    );
    let comp = fx.iter().find(|r| r.plugin.id == "compressor").unwrap();
    assert_eq!(comp.path, "builtin:compressor");
    assert_eq!(comp.status, PluginStatusRow::Ok);
    assert!(!comp.format_off);
    set_plugin_formats_off(vec![PluginFormatTag::Builtin]);
    assert_eq!(c.browser(PluginKindTag::Effect).unwrap(), fx);
}
