//! Sessions host their plugins (spec §5, §11): a project's plugins load on
//! open, play through the engine once in, survive another session taking
//! the engine and a device rebuild, and are released when the session
//! closes. The engine host is process-wide, so these tests run one at a
//! time; plugin hosts live on each test's own thread.

use core_engine::backend::BackendEvent;
use core_engine::engine::find_sequence;
use core_engine::fixtures::{Builder, demo_document};
use core_model::mixer::{PluginFormat, PluginRef, StripKind};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use vizdaw_ffi::host::{
    closing_hosts_waiting, drain_offline_log, engine_active, factory_owner, force_offline,
    hosts_created, reset_host, simulate_event,
};
use vizdaw_ffi::{Session, SlotRow, SlotStatus};

static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    force_offline();
    vizdaw_ffi::host::set_offline_rate(48_000.0);
    reset_host();
    vizdaw_ffi::catalog::add_test_bundle(&test_plugins::bundle()).unwrap();
    g
}

fn gain_ref(id: &str) -> PluginRef {
    PluginRef {
        format: PluginFormat::Clap,
        id: id.into(),
        name: "Test Gain".into(),
        vendor: "VizDAW".into(),
        version: "1.0.0".into(),
    }
}

/// The demo saved with a `plugin` insert on the built-in synth's strip:
/// (folder, package path, Song, slot ID).
fn project(plugin: &str) -> (tempfile::TempDir, String, u64, u64) {
    let doc = demo_document().unwrap();
    let song = find_sequence(&doc, "Song").unwrap();
    let mut b = Builder::from_doc(doc);
    let synth = b.strip_of(StripKind::BuiltinSynth).unwrap();
    let slot = b.insert(synth, gain_ref(plugin)).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.vizdaw");
    core_model::file::save(&b.finish(), &path).unwrap();
    (dir, path.to_string_lossy().into_owned(), song.0, slot.0)
}

fn slot(s: &Session, id: u64) -> SlotRow {
    s.plugin_slots()
        .unwrap()
        .into_iter()
        .find(|r| r.id == id)
        .unwrap()
}

/// Runs the plugin timer until `done` (10 s at most).
fn idle_until(s: &Session, mut done: impl FnMut(&Session) -> bool) {
    let start = Instant::now();
    while !done(s) {
        assert!(start.elapsed() < Duration::from_secs(10), "timed out");
        s.idle().unwrap();
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn placeholder_lines(s: &Session) -> Vec<String> {
    s.transport()
        .unwrap()
        .report
        .into_iter()
        .filter(|l| l.contains("loading") || l.contains("Test Gain"))
        .collect()
}

/// The audio thread applies Play on its next block (2c Plan Ruling 30).
fn playing(s: &Session) -> bool {
    s.transport().unwrap().playing
}

fn open(path: &str) -> Arc<Session> {
    Session::open(path.to_string()).unwrap()
}

#[test]
fn a_projects_plugins_load_on_open_and_reach_the_engine() {
    let _g = serial();
    let (_d, path, song, id) = project("vizdaw.test.gain");
    let s = open(&path);
    assert_eq!(slot(&s, id).status, SlotStatus::Loading);
    // Played before the plugin is in: it is a placeholder for now.
    s.play(song).unwrap();
    assert!(!placeholder_lines(&s).is_empty());
    idle_until(&s, |s| slot(s, id).status == SlotStatus::Live);
    // The next timer step loads the engine with the running plugin.
    idle_until(&s, |s| placeholder_lines(s).is_empty() && playing(s));
    let row = slot(&s, id);
    assert_eq!(row.plugin.name, "Test Gain");
    assert!(!row.instrument && !row.has_sidechain_input);
    assert_eq!(row.outputs, 1);
}

#[test]
fn an_unknown_plugin_is_a_placeholder_with_its_reason() {
    let _g = serial();
    let (_d, path, _song, id) = project("vizdaw.test.nope");
    let s = open(&path);
    let mut problems = Vec::new();
    let start = Instant::now();
    while !matches!(slot(&s, id).status, SlotStatus::Placeholder { .. }) {
        assert!(start.elapsed() < Duration::from_secs(10), "timed out");
        problems.extend(s.idle().unwrap().problems);
        std::thread::sleep(Duration::from_millis(2));
    }
    let SlotStatus::Placeholder { reason } = slot(&s, id).status else {
        unreachable!()
    };
    assert!(reason.contains("failed"), "{reason}");
    assert!(
        problems
            .iter()
            .any(|p| p.starts_with("Built-in Synth — Test Gain: failed")),
        "{problems:?}"
    );
}

#[test]
fn another_session_takes_the_engine_and_the_first_keeps_its_plugins() {
    let _g = serial();
    let (_d, path, song, id) = project("vizdaw.test.gain");
    let a = open(&path);
    a.play(song).unwrap();
    idle_until(&a, |s| {
        placeholder_lines(s).is_empty() && slot(s, id).status == SlotStatus::Live
    });
    let b = Session::new_demo().unwrap();
    let b_song = b
        .snapshot()
        .unwrap()
        .sequences
        .iter()
        .find(|r| r.name == "Song")
        .unwrap()
        .id;
    b.play(b_song).unwrap();
    // A's processor comes back from the engine and is activated again.
    for _ in 0..50 {
        a.idle().unwrap();
        b.idle().unwrap();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(slot(&a, id).status, SlotStatus::Live);
    a.play(song).unwrap();
    idle_until(&a, |s| placeholder_lines(s).is_empty() && playing(s));
}

#[test]
fn another_documents_plugins_never_play_for_same_numbered_slots() {
    let _g = serial();
    // Two projects whose inserts have the same instance ID and plugin.
    let (_d1, p1, song, id) = project("vizdaw.test.gain");
    let (_d2, p2, _, id2) = project("vizdaw.test.gain");
    assert_eq!(id, id2);
    let a = open(&p1);
    let b = open(&p2);
    a.play(song).unwrap();
    idle_until(&a, |s| {
        placeholder_lines(s).is_empty() && slot(s, id).status == SlotStatus::Live
    });
    let created = hosts_created();
    b.play(song).unwrap();
    assert_eq!(hosts_created(), created + 1, "a fresh engine for b");
    idle_until(&b, |s| {
        placeholder_lines(s).is_empty() && slot(s, id).status == SlotStatus::Live && playing(s)
    });
    // A's processor came back to A (the old engine went): closing A
    // leaves nothing waiting.
    a.idle().unwrap();
    drop(a);
    assert_eq!(closing_hosts_waiting(), 0);
    // Sessions without plugins switch without a rebuild.
    let c = Session::new_demo().unwrap();
    let d = Session::new_demo().unwrap();
    let c_song = c.snapshot().unwrap().sequences[2].id;
    c.play(c_song).unwrap();
    let created = hosts_created();
    d.play(c_song).unwrap();
    // b's engine had plugins: c rebuilt it; d inherits c's (none).
    assert_eq!(hosts_created(), created);
}

#[test]
fn a_device_rebuild_hands_the_plugins_to_the_new_engine() {
    let _g = serial();
    let (_d, path, song, id) = project("vizdaw.test.gain");
    let s = open(&path);
    s.play(song).unwrap();
    idle_until(&s, |s| {
        placeholder_lines(s).is_empty() && slot(s, id).status == SlotStatus::Live
    });
    let created = hosts_created();
    simulate_event(BackendEvent::DeviceLost);
    s.transport().unwrap();
    assert_eq!(hosts_created(), created + 1);
    // The old engine gave the processor back; it is activated again and
    // the new engine loads it.
    idle_until(&s, |s| {
        placeholder_lines(s).is_empty() && slot(s, id).status == SlotStatus::Live && playing(s)
    });
}

#[test]
fn a_sample_rate_change_reactivates_the_plugins_at_the_new_rate() {
    let _g = serial();
    let (_d, path, song, id) = project("vizdaw.test.gain");
    let s = open(&path);
    s.play(song).unwrap();
    idle_until(&s, |s| {
        placeholder_lines(s).is_empty() && slot(s, id).status == SlotStatus::Live
    });
    // The device now runs at 44.1 kHz: the engine is rebuilt at that rate
    // and the plugins are activated for it before they play again.
    assert_eq!(s.debug_plugin_rate().unwrap(), 48_000.0);
    vizdaw_ffi::host::set_offline_rate(44_100.0);
    simulate_event(BackendEvent::SampleRateChanged(44_100.0));
    assert_eq!(s.transport().unwrap().sample_rate, 44_100.0);
    assert_eq!(vizdaw_ffi::plugins::config().0, 44_100.0);
    assert_eq!(s.debug_plugin_rate().unwrap(), 44_100.0, "reconfigured");
    idle_until(&s, |s| {
        placeholder_lines(s).is_empty() && slot(s, id).status == SlotStatus::Live && playing(s)
    });
    vizdaw_ffi::host::set_offline_rate(48_000.0);
}

#[test]
fn closing_a_session_releases_its_plugins() {
    let _g = serial();
    let (_d, path, song, id) = project("vizdaw.test.gain");
    let a = open(&path);
    a.play(song).unwrap();
    idle_until(&a, |s| {
        placeholder_lines(s).is_empty() && slot(s, id).status == SlotStatus::Live
    });
    drop(a);
    assert!(!engine_active(), "the engine went first");
    assert_eq!(closing_hosts_waiting(), 0, "every processor came back");
    // A session that never played closes at once too.
    let b = open(&path);
    idle_until(&b, |s| slot(s, id).status == SlotStatus::Live);
    drop(b);
    assert_eq!(closing_hosts_waiting(), 0);
}

#[cfg(any(target_os = "macos", target_os = "linux", windows))]
#[cfg_attr(
    windows,
    ignore = "needs an audio output device; the lab PC runs it with --ignored"
)]
#[test]
fn the_live_engine_uses_the_default_worker_count() {
    let cfg = vizdaw_ffi::host::live_config(48_000.0);
    assert_eq!(cfg.workers, vizdaw_ffi::platform::rt::default_workers());
    assert_eq!(cfg.deadline, Some(vizdaw_ffi::host::DEADLINE));
    // Offline keeps rendering on the callback thread.
    let _g = serial();
    let s = Session::new_demo().unwrap();
    let song = s.snapshot().unwrap().sequences[0].id;
    s.play(song).unwrap();
    assert_eq!(vizdaw_ffi::host::engine_workers(), Some(0));
}

#[test]
fn reentering_the_registry_is_busy_not_a_panic() {
    let _g = serial();
    let (_d, path, _song, id) = project("vizdaw.test.gain");
    // A second package of the same project (Task 9 review I-2: one
    // session per package).
    let (_d2, path2, _song2, id2) = project("vizdaw.test.gain");
    assert_eq!(id, id2);
    let a = open(&path);
    let b = open(&path2);
    idle_until(&b, |s| slot(s, id).status == SlotStatus::Live);
    let hosts = vizdaw_ffi::plugins::host_count();
    let mut b = Some(b);
    // A nested run loop inside a plugin call: the timer ticks, another
    // call asks for a host, a session is dropped.
    let inner = vizdaw_ffi::plugins::with(0, |_| {
        let u = a.idle().unwrap();
        assert!(u.snapshot.is_none() && !u.slots_changed && u.problems.is_empty());
        assert!(matches!(
            vizdaw_ffi::plugins::with(0, |_| ()),
            Err(vizdaw_ffi::VizError::Busy { .. })
        ));
        assert!(matches!(
            a.plugin_slots(),
            Err(vizdaw_ffi::VizError::Busy { .. })
        ));
        drop(b.take());
        assert_eq!(vizdaw_ffi::plugins::pending_closes(), 1);
    });
    assert!(inner.is_ok());
    // The deferred close runs on the next tick.
    assert_eq!(vizdaw_ffi::plugins::host_count(), hosts);
    a.idle().unwrap();
    assert_eq!(vizdaw_ffi::plugins::pending_closes(), 0);
    assert_eq!(vizdaw_ffi::plugins::host_count(), hosts - 1);
    assert_eq!(closing_hosts_waiting(), 0);
    // The remaining session is unharmed.
    idle_until(&a, |s| slot(s, id).status == SlotStatus::Live);
}

#[test]
fn an_edit_made_while_busy_reaches_the_engine_on_the_next_idle() {
    let _g = serial();
    let (_d, path, song, id) = project("vizdaw.test.gain");
    let s = open(&path);
    s.play(song).unwrap();
    idle_until(&s, |s| {
        placeholder_lines(s).is_empty() && slot(s, id).status == SlotStatus::Live
    });
    let lane = s.lanes(song).unwrap()[0].id;
    let seq_row = |s: &Session| s.snapshot().unwrap();
    let before = seq_row(&s).version;
    // The edit lands in the document but its reload hits a busy registry.
    vizdaw_ffi::plugins::with(0, |_| {
        s.set_lane_mute(song, lane, true).unwrap();
    })
    .unwrap();
    assert!(seq_row(&s).version > before);
    let loads = vizdaw_ffi::host::loads();
    let t = s.transport().unwrap();
    assert!(
        t.faults.iter().all(|f| !f.contains("busy")),
        "{:?}",
        t.faults
    );
    // The next tick recompiles the engine; nothing is left owed.
    s.idle().unwrap();
    assert!(vizdaw_ffi::host::loads() > loads, "engine recompiled");
    assert!(s.transport().unwrap().faults.is_empty());
    assert!(
        s.lanes(song)
            .unwrap()
            .iter()
            .any(|l| l.id == lane && l.mute)
    );
}

#[test]
fn a_fresh_engine_for_another_document_first_releases_an_audition_note() {
    let _g = serial();
    let (_d, path, song, id) = project("vizdaw.test.gain");
    let a = open(&path);
    a.play(song).unwrap();
    idle_until(&a, |s| {
        placeholder_lines(s).is_empty() && slot(s, id).status == SlotStatus::Live
    });
    a.stop().unwrap();
    std::thread::sleep(Duration::from_millis(50));
    drain_offline_log();
    let piano = a
        .destinations()
        .unwrap()
        .iter()
        .find(|d| d.name == "Built-in Piano")
        .unwrap()
        .id;
    assert!(a.audition(piano, 75, 0x8000, true).unwrap());
    std::thread::sleep(Duration::from_millis(50));
    // b plays without a releasing the engine first: a's plugins played
    // there, so b gets a fresh engine and a's goes.
    let b = Session::new_demo().unwrap();
    let b_song = b
        .snapshot()
        .unwrap()
        .sequences
        .iter()
        .find(|r| r.name == "Song")
        .unwrap()
        .id;
    let created = hosts_created();
    // While the old engine plays its note-offs, the host lock is free.
    let probe = std::thread::spawn(|| {
        std::thread::sleep(Duration::from_millis(100));
        let _ = factory_owner();
        Instant::now()
    });
    b.play(b_song).unwrap();
    let played = Instant::now();
    assert_eq!(hosts_created(), created + 1, "a fresh engine for b");
    assert!(
        probe.join().unwrap() < played,
        "the host lock is not held while the old engine drains"
    );
    b.stop().unwrap();
    let log = drain_offline_log();
    assert!(log.iter().any(|(_, m)| m == &vec![0x90, 75, 64]), "{log:?}");
    assert!(log.iter().any(|(_, m)| m == &vec![0x80, 75, 0]), "{log:?}");
    assert!(
        !a.audition(piano, 75, 0, false).unwrap(),
        "a no longer holds the engine"
    );
}

/// Plan 7d review I2: a step starts from the schedule's position, not the
/// heard one (the graph latency earlier), so behind a latency, stopped
/// fast forward clicks more than the wind memory apart move a bar each.
#[test]
fn fast_forward_clicks_behind_a_latency_move_a_bar_each() {
    const BAR: i64 = 61_440;
    let _g = serial();
    let (_d, path, song, id) = project("vizdaw.test.gain");
    let s = open(&path);
    s.play(song).unwrap();
    idle_until(&s, |s| {
        placeholder_lines(s).is_empty() && slot(s, id).status == SlotStatus::Live && playing(s)
    });
    s.set_param(id, u64::from(test_plugins::PARAM_LATENCY), 4_800.0)
        .unwrap();
    s.stop().unwrap();
    idle_until(&s, |s| !playing(s));
    s.locate(BAR).unwrap();
    // The latency is in once the slot reports it; a stopped transport is
    // where it was located, latency or not (4 800 frames would be 3 072
    // ticks at 120 BPM).
    idle_until(&s, |s| {
        slot(s, id).latency == 4_800 && s.transport().unwrap().tick == BAR
    });
    for bars in 2..=3 {
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(s.transport_step_bar(true).unwrap(), bars * BAR);
    }
    s.close().unwrap();
}

/// A surface's fast forward and skip start from the schedule's position
/// too (plan 7d final wave, with review I2), so behind a latency a tap
/// moves a bar, not nothing.
#[test]
fn a_surface_fast_forward_behind_a_latency_moves_a_bar() {
    use vizdaw_ffi::surfaces::{
        SurfaceKindRow, debug_advance, debug_freeze_clock, debug_reset, surface_add, surface_remove,
    };
    const BAR: i64 = 61_440;
    let _g = serial();
    debug_reset();
    let (_d, path, song, id) = project("vizdaw.test.gain");
    let s = open(&path);
    s.play(song).unwrap();
    idle_until(&s, |s| {
        placeholder_lines(s).is_empty() && slot(s, id).status == SlotStatus::Live && playing(s)
    });
    s.set_param(id, u64::from(test_plugins::PARAM_LATENCY), 4_800.0)
        .unwrap();
    s.stop().unwrap();
    idle_until(&s, |s| !playing(s));
    s.locate(BAR).unwrap();
    idle_until(&s, |s| {
        slot(s, id).latency == 4_800 && s.transport().unwrap().tick == BAR
    });
    debug_freeze_clock(true);
    let unit = surface_add(SurfaceKindRow::Mcu, "L In".into(), "L Out".into(), None).unwrap();
    s.focus_surfaces().unwrap();
    // Past the wind memory the locate left, which would be the base.
    debug_advance(1_000);
    s.idle().unwrap();
    // Fast forward: from the schedule's BAR to 2 BAR.
    s.inject_surface(unit, vec![0x90, 0x5C, 0x7F, 0x90, 0x5C, 0x00])
        .unwrap();
    idle_until(&s, |s| s.transport().unwrap().tick == 2 * BAR);
    debug_advance(1_000);
    // Rewind: from the schedule's 2 BAR back to BAR, not back to 0.
    s.inject_surface(unit, vec![0x90, 0x5B, 0x7F, 0x90, 0x5B, 0x00])
        .unwrap();
    idle_until(&s, |s| s.transport().unwrap().tick == BAR);
    debug_freeze_clock(false);
    surface_remove(unit).unwrap();
    s.close().unwrap();
}

/// Plan 6e Task 3 re-review: a removed plugin whose capture is refused (here
/// a blob-ID collision: another slot's blob has the captured bytes' ID but
/// other bytes, as a hostile file can make) is reported as "state not
/// saved", not dropped silently. The removal still happens.
#[test]
fn a_refused_capture_on_removal_is_reported() {
    let _g = serial();
    // The default state the gain saves.
    let (_d, path, _song, id) = project("vizdaw.test.gain");
    let s = open(&path);
    idle_until(&s, |s| slot(s, id).status == SlotStatus::Live);
    s.save().unwrap();
    s.close().unwrap();
    let saved = core_model::file::load(std::path::Path::new(&path)).unwrap();
    let blob = saved
        .plugin_slot(core_model::ids::PluginInstanceId(id))
        .unwrap()
        .state
        .unwrap();
    let default = saved.state_blob(blob).unwrap().to_vec();
    // Two gains: the second points at the default's ID, with other bytes.
    let doc = demo_document().unwrap();
    let mut b = Builder::from_doc(doc);
    let synth = b.strip_of(StripKind::BuiltinSynth).unwrap();
    let first = b.insert(synth, gain_ref("vizdaw.test.gain")).unwrap();
    let second = b.insert(synth, gain_ref("vizdaw.test.gain")).unwrap();
    let (doc, sid) = core_model::state::capture(&b.finish(), second, &default).unwrap();
    assert_eq!(sid, blob);
    let dir = tempfile::tempdir().unwrap();
    let pkg = dir.path().join("q.vizdaw");
    core_model::file::save(&doc, &pkg).unwrap();
    std::fs::write(
        pkg.join("PluginState")
            .join(core_model::state::blob_file_name(sid)),
        b"not the default",
    )
    .unwrap();
    let s = open(&pkg.to_string_lossy());
    idle_until(&s, |s| {
        slot(s, first.0).status == SlotStatus::Live && slot(s, second.0).status == SlotStatus::Live
    });
    let _ = s.idle().unwrap();
    s.remove_insert(first.0).unwrap();
    let news = s.idle().unwrap();
    assert!(
        news.problems
            .iter()
            .any(|p| p.contains("state not saved") && p.contains("collide")),
        "{:?}",
        news.problems
    );
    assert!(s.plugin_slots().unwrap().iter().all(|r| r.id != first.0));
    s.close().unwrap();
}

/// Gain (param 0) as the running plug-in reports it.
fn gain(s: &Session, slot: u64) -> f64 {
    s.params(slot)
        .unwrap()
        .iter()
        .find(|p| p.id == 0)
        .unwrap()
        .value
}

/// Runs the plugin timer for `ms`.
fn settle(s: &Session, ms: u64) {
    let until = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < until {
        s.idle().unwrap();
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The gain project open and playing, Gain 0.5 committed to its overlay
/// and saved: (folder, session, slot).
fn playing_saved_gain() -> (tempfile::TempDir, Arc<Session>, u64) {
    use vizdaw_ffi::ParamValue;
    let (dir, path, song, slot_id) = project("vizdaw.test.gain");
    let s = open(&path);
    idle_until(&s, |s| slot(s, slot_id).status == SlotStatus::Live);
    s.play(song).unwrap();
    idle_until(&s, |s| placeholder_lines(s).is_empty() && playing(s));
    // An earlier overlay value the plug-in's preset will replace.
    s.commit_params(slot_id, vec![ParamValue { id: 0, value: 0.5 }])
        .unwrap();
    idle_until(&s, |s| (gain(s, slot_id) - 0.5).abs() < 1e-6);
    s.save().unwrap();
    assert!(!s.has_unsaved_changes().unwrap());
    (dir, s, slot_id)
}

fn undo_label(s: &Session) -> Option<String> {
    s.snapshot().unwrap().undo_label
}

/// B-018: a preset the plug-in loads itself is one undo step, marks the
/// song edited, is never written back over by a restart, and its undo
/// brings the old value back.
#[test]
fn a_preset_the_plugin_loads_itself_is_one_undo_step_and_never_written_back() {
    let _g = serial();
    let (_dir, s, slot_id) = playing_saved_gain();
    // No undo step and no document change: what the plug-in's own preset does.
    s.set_param(slot_id, u64::from(test_plugins::PARAM_SELF_PRESET), 1.5)
        .unwrap();
    idle_until(&s, |s| {
        undo_label(s).as_deref() == Some(core_host::OWN_CHANGE_LABEL)
    });
    assert!(s.has_unsaved_changes().unwrap(), "Close must ask");
    assert!((gain(&s, slot_id) - 1.5).abs() < 1e-6);
    // A restart (latency) never sends 0.5 back.
    s.set_param(slot_id, u64::from(test_plugins::PARAM_LATENCY), 64.0)
        .unwrap();
    for _ in 0..50 {
        s.idle().unwrap();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!((gain(&s, slot_id) - 1.5).abs() < 1e-6);
    // The latency write was not a step: this undoes the preset.
    s.undo().unwrap();
    idle_until(&s, |s| (gain(s, slot_id) - 0.5).abs() < 1e-6);
    s.redo().unwrap();
    idle_until(&s, |s| (gain(s, slot_id) - 1.5).abs() < 1e-6);
}

/// Task 3 review (a): an own change reported while an edit is open (a
/// fader drag held past the quiet time) is not lost: it lands as its own
/// step once the edit ends, after the edit's step.
#[test]
fn an_own_change_reported_during_an_open_edit_lands_when_it_ends() {
    let _g = serial();
    let (_dir, s, slot_id) = playing_saved_gain();
    let synth = s.mixer().unwrap().strips[0].id;
    s.begin_edit("Fader".into()).unwrap();
    s.set_gain(synth, -9.0).unwrap();
    s.set_param(slot_id, u64::from(test_plugins::PARAM_SELF_PRESET), 1.5)
        .unwrap();
    // Well past the quiet time, the edit still open.
    let mut problems = Vec::new();
    let until = Instant::now() + Duration::from_millis(900);
    while Instant::now() < until {
        problems.extend(s.idle().unwrap().problems);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!((gain(&s, slot_id) - 1.5).abs() < 1e-6);
    s.end_edit().unwrap();
    assert_eq!(
        undo_label(&s).as_deref(),
        Some(core_host::OWN_CHANGE_LABEL),
        "held, then adopted when the edit ended"
    );
    problems.extend(s.idle().unwrap().problems);
    assert!(
        !problems.iter().any(|p| p.contains("not recorded")),
        "{problems:?}"
    );
    s.undo().unwrap();
    idle_until(&s, |s| (gain(s, slot_id) - 0.5).abs() < 1e-6);
    assert_eq!(undo_label(&s).as_deref(), Some("Fader"), "the edit's step");
}

/// Task 3 review (b): a save inside the quiet time records the plug-in's
/// own change as its step first, so the saved song and the undo history
/// agree; the report that follows makes no second step.
#[test]
fn a_save_right_after_a_plugins_own_preset_records_it_and_its_undo_step() {
    let _g = serial();
    let (_dir, s, slot_id) = playing_saved_gain();
    let before = undo_label(&s);
    s.set_param(slot_id, u64::from(test_plugins::PARAM_SELF_PRESET), 1.5)
        .unwrap();
    // The plug-in's notice is read; its quiet time is still running.
    idle_until(&s, |s| (gain(s, slot_id) - 1.5).abs() < 1e-6);
    for _ in 0..3 {
        s.idle().unwrap();
    }
    assert_eq!(undo_label(&s), before, "still in its quiet time");
    s.save().unwrap();
    assert_eq!(
        undo_label(&s).as_deref(),
        Some(core_host::OWN_CHANGE_LABEL),
        "the save recorded it as a step"
    );
    assert!(!s.has_unsaved_changes().unwrap(), "and saved it");
    // The quiet time ends: nothing more to record.
    settle(&s, 800);
    assert!(!s.has_unsaved_changes().unwrap());
    s.undo().unwrap();
    idle_until(&s, |s| (gain(s, slot_id) - 0.5).abs() < 1e-6);
    assert_eq!(undo_label(&s), before, "one step, undone");
    assert!(s.has_unsaved_changes().unwrap());
}

/// An undo inside the quiet time undoes the plug-in's own change, not the
/// step before it: the change is recorded first, as a save does.
#[test]
fn an_undo_right_after_a_plugins_own_preset_undoes_that_preset() {
    let _g = serial();
    let (_dir, s, slot_id) = playing_saved_gain();
    s.set_param(slot_id, u64::from(test_plugins::PARAM_SELF_PRESET), 1.5)
        .unwrap();
    idle_until(&s, |s| (gain(s, slot_id) - 1.5).abs() < 1e-6);
    for _ in 0..3 {
        s.idle().unwrap();
    }
    s.undo().unwrap();
    idle_until(&s, |s| (gain(s, slot_id) - 0.5).abs() < 1e-6);
    s.redo().unwrap();
    idle_until(&s, |s| (gain(s, slot_id) - 1.5).abs() < 1e-6);
    assert_eq!(undo_label(&s).as_deref(), Some(core_host::OWN_CHANGE_LABEL));
    // Its quiet time is over: no second step.
    settle(&s, 800);
    assert_eq!(undo_label(&s).as_deref(), Some(core_host::OWN_CHANGE_LABEL));
    s.undo().unwrap();
    idle_until(&s, |s| (gain(s, slot_id) - 0.5).abs() < 1e-6);
}

/// Task 3 review (c): a plug-in that changes its values and back before
/// its quiet time ends changed nothing: no step, no problem line, and the
/// song is not edited.
#[test]
fn an_own_change_that_changes_nothing_makes_no_step_and_no_problem() {
    let _g = serial();
    let (_dir, s, slot_id) = playing_saved_gain();
    let before = undo_label(&s);
    let self_preset = u64::from(test_plugins::PARAM_SELF_PRESET);
    s.set_param(slot_id, self_preset, 1.5).unwrap();
    idle_until(&s, |s| (gain(s, slot_id) - 1.5).abs() < 1e-6);
    s.idle().unwrap();
    s.set_param(slot_id, self_preset, 0.5).unwrap();
    idle_until(&s, |s| (gain(s, slot_id) - 0.5).abs() < 1e-6);
    let mut problems = Vec::new();
    let until = Instant::now() + Duration::from_millis(900);
    while Instant::now() < until {
        problems.extend(s.idle().unwrap().problems);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(undo_label(&s), before, "no step");
    assert!(problems.is_empty(), "{problems:?}");
    assert!(!s.has_unsaved_changes().unwrap());
}

/// Final review Important 2: Close or quit right after a plug-in's own
/// change, inside its quiet time, asks; asking adopts nothing (the app
/// polls it, and adopting there would split the plug-in's burst).
#[test]
fn close_asks_inside_a_plugins_own_change_quiet_time() {
    let _g = serial();
    let (_dir, s, slot_id) = playing_saved_gain();
    let before = undo_label(&s);
    s.set_param(slot_id, u64::from(test_plugins::PARAM_SELF_PRESET), 1.5)
        .unwrap();
    // The plug-in's notice is read; its quiet time is still running.
    idle_until(&s, |s| (gain(s, slot_id) - 1.5).abs() < 1e-6);
    for _ in 0..3 {
        s.idle().unwrap();
    }
    assert_eq!(undo_label(&s), before, "still in its quiet time");
    assert!(s.has_unsaved_changes().unwrap(), "Close must ask");
    assert_eq!(undo_label(&s), before, "asking adopts nothing");
    // The quiet time ends: its step lands, still unsaved.
    idle_until(&s, |s| {
        undo_label(s).as_deref() == Some(core_host::OWN_CHANGE_LABEL)
    });
    assert!(s.has_unsaved_changes().unwrap());
}

/// Final review Important 2: an own change held while an edit is open
/// (reported, waiting for the edit's end) makes Close ask.
#[test]
fn close_asks_while_a_plugins_own_change_waits_for_an_open_edit() {
    let _g = serial();
    let (_dir, s, slot_id) = playing_saved_gain();
    let before = undo_label(&s);
    s.begin_edit("Fader".into()).unwrap();
    s.set_param(slot_id, u64::from(test_plugins::PARAM_SELF_PRESET), 1.5)
        .unwrap();
    // Well past the quiet time, the edit still open: reported and held.
    settle(&s, 900);
    assert!((gain(&s, slot_id) - 1.5).abs() < 1e-6);
    assert_eq!(undo_label(&s), before, "held, no step yet");
    assert!(s.has_unsaved_changes().unwrap(), "Close must ask");
    s.end_edit().unwrap();
    assert_eq!(undo_label(&s).as_deref(), Some(core_host::OWN_CHANGE_LABEL));
    assert!(s.has_unsaved_changes().unwrap());
}

/// Plugin-suite Task 9 (spec §13): a song whose EQ slot is Multi-Q, opened
/// where Multi-Q is not usable (as on Windows): the slot stays Multi-Q as
/// a placeholder, and a fader edit and a save write its reference, state
/// blob and overlay back unchanged. VizDAW never converts it.
#[test]
fn a_missing_multiq_slot_survives_edit_and_save() {
    use core_model::command::MixerCmd;
    use core_model::mixer::ParamId;
    use std::collections::BTreeMap;
    let _g = serial();
    vizdaw_ffi::bundled::debug_set_multiq(None);
    let mq = PluginRef {
        format: PluginFormat::Clap,
        id: core_host::bundled::MULTIQ_CLAP_ID.into(),
        name: "Multi-Q".into(),
        vendor: "Dusk Audio".into(),
        version: "0.10.9".into(),
    };
    let mut b = Builder::from_doc(demo_document().unwrap());
    let synth = b.strip_of(StripKind::BuiltinSynth).unwrap();
    b.mixer(MixerCmd::SetEq {
        strip: synth,
        plugin: Some(mq.clone()),
    })
    .unwrap();
    let doc = b.finish();
    let eq = doc.mixer().strip(synth).unwrap().eq.as_ref().unwrap().id;
    let keep: BTreeMap<ParamId, f64> = [(ParamId(3), 0.25), (ParamId(7), -4.5)].into();
    let (doc, blob) =
        core_model::state::capture_keeping(&doc, eq, b"multi-q settings", &keep).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mq.vizdaw");
    core_model::file::save(&doc, &path).unwrap();
    let before = core_model::file::load(&path).unwrap();
    let slot_of =
        |d: &core_model::document::Document| d.mixer().strip(synth).unwrap().eq.clone().unwrap();
    let was = slot_of(&before);
    assert_eq!(was.plugin, mq);
    assert_eq!(was.state, Some(blob));

    let s = open(&path.to_string_lossy());
    let start = Instant::now();
    while !matches!(slot(&s, eq.0).status, SlotStatus::Placeholder { .. }) {
        assert!(start.elapsed() < Duration::from_secs(10), "timed out");
        s.idle().unwrap();
        std::thread::sleep(Duration::from_millis(2));
    }
    // A fader edit and a save.
    s.set_gain(synth.0, -3.0).unwrap();
    s.idle().unwrap();
    s.save().unwrap();
    s.close().unwrap();

    let after = core_model::file::load(&path).unwrap();
    let now = slot_of(&after);
    assert_eq!(now.plugin, was.plugin);
    assert_eq!(now.state, was.state);
    assert_eq!(now.params, was.params);
    assert_eq!(
        after.state_blob(blob).unwrap(),
        before.state_blob(blob).unwrap()
    );
    assert_eq!(after.mixer().strip(synth).unwrap().gain_db, -3.0);
    vizdaw_ffi::bundled::debug_clear_multiq();
}
