//! Crash recovery through the FFI (spec §10): the crash marker names the
//! plugins loading and goes on a clean close; a crash leaves it, and the
//! project then opens with plugins off (each slot loads on request);
//! autosaves capture plugin state, wait for drags, and restore as an
//! edited document; saving captures plugin state too.

mod common;

use core_media::caf::{CafWriter, WriteMode};
use core_model::format::BitDepth;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};
use vizdaw_ffi::host::{force_offline, reset_host};
use vizdaw_ffi::recovery::{recovery_check, set_autosave_interval_ms, set_support_dir};
use vizdaw_ffi::session::simulate_crash;
use vizdaw_ffi::{
    ImportTargetRow, InPlaceRequestRow, JobStateRow, OpenOptions, ParamValue, PluginFormatTag,
    PluginRefRow, Session, SlotStatus,
};

static SERIAL: Mutex<()> = Mutex::new(());

/// One test at a time, each with its own support folder.
fn serial() -> (MutexGuard<'static, ()>, tempfile::TempDir) {
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    force_offline();
    reset_host();
    set_autosave_interval_ms(120_000);
    vizdaw_ffi::catalog::add_test_bundle(&test_plugins::bundle()).unwrap();
    let support = tempfile::tempdir().unwrap();
    set_support_dir(support.path().to_string_lossy().into_owned()).unwrap();
    (g, support)
}

fn gain() -> PluginRefRow {
    PluginRefRow {
        format: PluginFormatTag::Clap,
        id: "vizdaw.test.gain".into(),
        name: "Test Gain".into(),
        vendor: "VizDAW".into(),
        version: "1.0.0".into(),
    }
}

/// The demo with a Test Gain insert, saved: (folder, path, slot).
fn project() -> (tempfile::TempDir, String, u64) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("r.vizdaw").to_string_lossy().into_owned();
    let s = Session::new_demo().unwrap();
    let synth = s.mixer().unwrap().strips[0].id;
    s.add_insert(synth, None, gain()).unwrap();
    s.save_as(path.clone()).unwrap();
    let id = s.plugin_slots().unwrap()[0].id;
    (dir, path, id)
}

fn markers(support: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(support.join("open-projects"))
        .map(|rd| rd.flatten().map(|e| e.path()).collect())
        .unwrap_or_default()
}

fn idle_until(s: &Session, mut done: impl FnMut(&Session) -> bool) {
    let t = Instant::now();
    while !done(s) {
        assert!(t.elapsed() < Duration::from_secs(10), "timed out");
        s.idle().unwrap();
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn status(s: &Session) -> SlotStatus {
    s.plugin_slots().unwrap()[0].status.clone()
}

#[test]
fn the_marker_names_loading_plugins_and_a_clean_close_removes_it() {
    let (_g, support) = serial();
    let (_d, path, _id) = project();
    assert!(
        markers(support.path()).is_empty(),
        "the untitled save left none"
    );
    let s = Session::open(path.clone()).unwrap();
    let m = markers(support.path());
    assert_eq!(m.len(), 1);
    let text = std::fs::read_to_string(&m[0]).unwrap();
    assert!(text.contains("vizdaw.test.gain"), "names the load: {text}");
    let check = recovery_check(path.clone()).unwrap();
    assert!(!check.crashed, "open here is not a crash");
    idle_until(&s, |s| status(s) == SlotStatus::Live);
    let text = std::fs::read_to_string(&m[0]).unwrap();
    assert!(!text.contains("vizdaw.test.gain"), "loaded: {text}");
    s.close().unwrap();
    assert!(markers(support.path()).is_empty());
    s.close().unwrap();
    drop(s);
    assert!(markers(support.path()).is_empty());
}

#[test]
fn after_a_crash_the_project_opens_with_plugins_off() {
    let (_g, _support) = serial();
    let (_d, path, id) = project();
    let s = Session::open(path.clone()).unwrap();
    // It crashes while the plugin is still loading.
    simulate_crash(s);
    let check = recovery_check(path.clone()).unwrap();
    assert!(check.crashed);
    assert_eq!(check.loading.len(), 1);
    assert_eq!(check.loading[0].id, "vizdaw.test.gain");
    assert_eq!(check.autosave, None);
    let s = Session::open_with(
        path.clone(),
        OpenOptions {
            plugins_off: true,
            autosave: None,
        },
    )
    .unwrap();
    for _ in 0..20 {
        s.idle().unwrap();
    }
    assert_eq!(
        status(&s),
        SlotStatus::Placeholder {
            reason: "Plugins off (safe mode)".into()
        }
    );
    assert_eq!(s.held_slots().unwrap(), vec![id]);
    assert!(!s.snapshot().unwrap().dirty, "holding is not an edit");
    s.load_plugins(vec![id]).unwrap();
    assert!(s.held_slots().unwrap().is_empty());
    idle_until(&s, |s| status(s) == SlotStatus::Live);
    // Open here now: no longer reported as a crash.
    assert!(!recovery_check(path).unwrap().crashed);
}

#[test]
fn saving_captures_plugin_state() {
    let (_g, _support) = serial();
    let (_d, path, id) = project();
    let s = Session::open(path.clone()).unwrap();
    idle_until(&s, |s| status(s) == SlotStatus::Live);
    s.set_param(id, 0, 0.5).unwrap();
    s.commit_params(id, vec![ParamValue { id: 0, value: 0.5 }])
        .unwrap();
    s.save().unwrap();
    let doc = core_model::file::load(Path::new(&path)).unwrap();
    let slot = doc
        .plugin_slot(core_model::ids::PluginInstanceId(id))
        .unwrap();
    assert!(slot.state.is_some(), "captured on save");
    // Folded into the state once a block gave the plug-in the value, else
    // kept in the overlay (host track H1 Task 6).
    let kept = slot.params.get(&core_model::mixer::ParamId(0));
    assert!(
        slot.params.is_empty() || kept == Some(&0.5),
        "{:?}",
        slot.params
    );
    assert!(!s.snapshot().unwrap().dirty);
    drop(s);
    // The outcome: the saved song opens with the value.
    let again = Session::open(path.clone()).unwrap();
    idle_until(&again, |s| status(s) == SlotStatus::Live);
    assert_eq!(again.debug_plugin_param(id, 0).unwrap(), 0.5);
}

#[test]
fn autosave_runs_after_edits_and_restores_as_edited() {
    let (_g, _support) = serial();
    let (_d, path, _id) = project();
    let s = Session::open(path.clone()).unwrap();
    idle_until(&s, |s| status(s) == SlotStatus::Live);
    set_autosave_interval_ms(30);
    let synth = s.mixer().unwrap().strips[0].id;
    // Not during a drag.
    s.begin_edit("Fader".into()).unwrap();
    s.set_gain(synth, -9.0).unwrap();
    std::thread::sleep(Duration::from_millis(60));
    s.idle().unwrap();
    let autosaves = |p: &str| core_model::file::list_autosaves(Path::new(p)).unwrap();
    assert!(autosaves(&path).is_empty(), "no autosave inside a drag");
    s.end_edit().unwrap();
    idle_until(&s, |_| !autosaves(&path).is_empty());
    let saved = autosaves(&path)[0].clone();
    let auto = core_model::file::load_autosave(Path::new(&path), &saved).unwrap();
    let slot = auto.mixer().inserts().next().unwrap().2.clone();
    assert!(
        slot.state.is_some(),
        "plugin state captured into the autosave"
    );
    // The project closes without saving; reopening offers the autosave.
    drop(s);
    let check = recovery_check(path.clone()).unwrap();
    assert!(!check.crashed);
    let auto_path = check.autosave.expect("a newer autosave");
    let r = Session::open_with(
        path.clone(),
        OpenOptions {
            plugins_off: false,
            autosave: Some(auto_path),
        },
    )
    .unwrap();
    assert_eq!(r.mixer().unwrap().strips[0].gain_db, -9.0);
    assert!(r.snapshot().unwrap().dirty, "Save keeps the restored copy");
    r.save().unwrap();
    assert!(recovery_check(path).unwrap().autosave.is_none());
}

#[test]
fn a_plugin_loading_into_an_edited_project_autosaves_at_once() {
    let (_g, _support) = serial();
    let (_d, path, _id) = project();
    let s = Session::open(path.clone()).unwrap();
    let synth = s.mixer().unwrap().strips[0].id;
    s.set_gain(synth, -3.0).unwrap();
    // The interval is long; the load itself triggers the autosave.
    idle_until(&s, |s| status(s) == SlotStatus::Live);
    s.idle().unwrap();
    assert_eq!(
        core_model::file::list_autosaves(Path::new(&path))
            .unwrap()
            .len(),
        1
    );
}

/// What the marker on disk said each time a plugin host sync was about to
/// run (the hook below).
static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn look() {
    let support = vizdaw_ffi::recovery::support_dir();
    let text = markers(&support)
        .first()
        .and_then(|m| std::fs::read_to_string(m).ok())
        .unwrap_or_default();
    SEEN.lock().unwrap_or_else(|e| e.into_inner()).push(text);
}

fn seen() -> Vec<String> {
    std::mem::take(&mut *SEEN.lock().unwrap_or_else(|e| e.into_inner()))
}

#[test]
fn the_marker_names_a_plugin_before_the_sync_that_loads_it() {
    let (_g, _support) = serial();
    let (_d, path, _id) = project();
    seen();
    vizdaw_ffi::recovery::set_before_sync_hook(Some(look));
    let s = Session::open(path.clone()).unwrap();
    let opening = seen();
    assert!(
        opening.iter().any(|t| t.contains("vizdaw.test.gain")),
        "named before the open's sync: {opening:?}"
    );
    vizdaw_ffi::recovery::set_before_sync_hook(None);
    idle_until(&s, |s| status(s) == SlotStatus::Live);
    // An edit that adds a plugin: named before the reload's sync.
    let synth = s.mixer().unwrap().strips[0].id;
    seen();
    vizdaw_ffi::recovery::set_before_sync_hook(Some(look));
    s.add_insert(synth, None, gain()).unwrap();
    vizdaw_ffi::recovery::set_before_sync_hook(None);
    let editing = seen();
    assert!(
        editing.iter().any(|t| t.contains("vizdaw.test.gain")),
        "named before the edit's sync: {editing:?}"
    );
}

/// One session per package (Task 9 review I-2, which replaced "two
/// sessions on one project share the marker"): a second open is refused
/// and leaves the first one's marker alone.
#[test]
fn a_second_session_on_one_project_is_refused_and_keeps_the_marker() {
    let (_g, support) = serial();
    let (_d, path, _id) = project();
    let a = Session::open(path.clone()).unwrap();
    assert!(matches!(
        Session::open(path.clone()),
        Err(vizdaw_ffi::VizError::Busy { .. })
    ));
    let m = markers(support.path());
    assert_eq!(m.len(), 1, "the first window still has it open");
    let text = std::fs::read_to_string(&m[0]).unwrap();
    assert!(text.contains("vizdaw.test.gain"), "still named: {text}");
    assert!(!recovery_check(path.clone()).unwrap().crashed);
    a.close().unwrap();
    assert!(markers(support.path()).is_empty());
}

#[test]
fn a_closed_session_never_brings_its_marker_back() {
    let (_g, support) = serial();
    let (d, path, _id) = project();
    let s = Session::open(path.clone()).unwrap();
    s.close().unwrap();
    assert!(markers(support.path()).is_empty());
    for _ in 0..10 {
        s.idle().unwrap();
        std::thread::sleep(Duration::from_millis(2));
    }
    let synth = s.mixer().unwrap().strips[0].id;
    s.add_insert(synth, None, gain()).unwrap();
    // A closed window cannot Save As (Task 9 re-review m-3: it would
    // claim a package for a closed window); no marker comes back.
    let other = d.path().join("other.vizdaw");
    assert!(s.save_as(other.to_string_lossy().into_owned()).is_err());
    assert!(!other.exists());
    s.save().unwrap();
    assert!(markers(support.path()).is_empty());
    assert!(!recovery_check(path).unwrap().crashed);
}

/// The untitled songs' folders, in a scratch folder of the test's own.
struct Scratch(tempfile::TempDir);

impl Scratch {
    fn new() -> Self {
        let d = tempfile::tempdir().unwrap();
        vizdaw_ffi::media::set_scratch_dir(Some(d.path().to_path_buf()));
        Scratch(d)
    }

    fn songs(&self) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(self.0.path())
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .collect();
        v.sort();
        v
    }

    fn autosaves(&self) -> usize {
        self.songs()
            .iter()
            .map(|p| core_model::file::list_autosaves(p).unwrap().len())
            .sum()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        vizdaw_ffi::media::set_scratch_dir(None);
    }
}

fn idle_past_the_interval(s: &Session) {
    for _ in 0..3 {
        std::thread::sleep(Duration::from_millis(15));
        s.idle().unwrap();
    }
}

/// Owner, 2026-12-23: a song never saved is autosaved too, into its folder
/// in the music folder, made at the first autosave. Closing it without
/// saving, or saving it, takes the folder away.
#[test]
fn a_never_saved_song_is_autosaved_until_it_is_saved_or_closed() {
    let (_g, _support) = serial();
    let scratch = Scratch::new();
    set_autosave_interval_ms(10);
    for save in [false, true] {
        let s = Session::new_demo().unwrap();
        idle_past_the_interval(&s);
        assert!(scratch.songs().is_empty(), "nothing changed: no folder");
        let synth = s.mixer().unwrap().strips[0].id;
        s.add_insert(synth, None, gain()).unwrap();
        s.set_gain(synth, -9.0).unwrap();
        idle_until(&s, |_| scratch.autosaves() > 0);
        assert_eq!(scratch.songs().len(), 1);
        assert_eq!(s.path().unwrap(), None, "still never saved");
        assert!(s.snapshot().unwrap().dirty);
        let dir = tempfile::tempdir().unwrap();
        if save {
            let path = dir.path().join("a.vizdaw").to_string_lossy().into_owned();
            s.save_as(path.clone()).unwrap();
            assert!(scratch.songs().is_empty(), "saved: {:?}", scratch.songs());
            assert!(recovery_check(path).unwrap().autosave.is_none());
        }
        s.close().unwrap();
        assert!(scratch.songs().is_empty(), "closed: {:?}", scratch.songs());
        let _ = s.idle();
        assert!(scratch.songs().is_empty(), "no folder after the close");
    }
}

/// A file of the user's keeps the folder, but the song they closed does
/// not come back at the next launch.
#[test]
fn a_closed_song_leaves_no_autosave_beside_the_users_file() {
    let (_g, _support) = serial();
    let scratch = Scratch::new();
    set_autosave_interval_ms(10);
    let s = Session::new_demo().unwrap();
    let synth = s.mixer().unwrap().strips[0].id;
    s.set_gain(synth, -9.0).unwrap();
    idle_until(&s, |_| scratch.autosaves() > 0);
    let song = scratch.songs().remove(0);
    std::fs::write(song.join("lyrics.txt"), b"la").unwrap();
    s.close().unwrap();
    assert_eq!(std::fs::read(song.join("lyrics.txt")).unwrap(), b"la");
    assert_eq!(scratch.autosaves(), 0);
}

/// The whole way: edited, autosaved, crashed, recovered, opened.
#[test]
fn a_crashed_never_saved_song_opens_as_it_was_autosaved() {
    let (_g, _support) = serial();
    let scratch = Scratch::new();
    set_autosave_interval_ms(10);
    let s = Session::new_demo().unwrap();
    let synth = s.mixer().unwrap().strips[0].id;
    s.set_gain(synth, -9.0).unwrap();
    idle_until(&s, |_| scratch.autosaves() > 0);
    simulate_crash(s);
    // Its VizDAW is gone: the owner file names a pid that has exited.
    let song = scratch.songs().remove(0);
    let mut c = common::quick_exit().spawn().unwrap();
    c.wait().unwrap();
    let owner = std::fs::read_dir(&song)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .find(|n| n.starts_with(vizdaw_ffi::media::OWNER_PREFIX))
        .unwrap();
    let dead = format!(
        "{}{}-1@{}",
        vizdaw_ffi::media::OWNER_PREFIX,
        c.id(),
        vizdaw_ffi::media::this_machine()
    );
    std::fs::rename(song.join(owner), song.join(dead)).unwrap();

    let row = vizdaw_ffi::rescue::recover_untitled_recordings()
        .unwrap()
        .unwrap();
    assert_eq!(row.songs.len(), 1, "{}", row.line);
    let check = recovery_check(row.songs[0].clone()).unwrap();
    assert!(!check.crashed && check.autosave.is_none(), "no question");
    let r = Session::open(row.songs[0].clone()).unwrap();
    assert_eq!(r.mixer().unwrap().strips[0].gain_db, -9.0);
    assert!(!r.snapshot().unwrap().dirty);
    r.close().unwrap();
    assert!(Path::new(&row.songs[0]).is_dir(), "the user's song now");
}

/// Bounce in Place: autosaved after it landed, crashed, opened again.
#[test]
fn an_autosave_after_landing_recovers_the_track() {
    let (_g, _support) = serial();
    let (dir, path, _id) = project();
    let s = Session::open(path.clone()).unwrap();
    idle_until(&s, |s| status(s) == SlotStatus::Live);
    let seq = s.snapshot().unwrap().sequences[0].id;
    // Heard on every system, which the demo's own tracks are not.
    let vox = dir.path().join("Vox.caf");
    let mut w = CafWriter::create(&vox, 48_000, 1, BitDepth::Float32, WriteMode::Normal).unwrap();
    w.write(&[0.25; 4_800]).unwrap();
    w.finish().unwrap();
    let old: Vec<u64> = s.lanes(seq).unwrap().iter().map(|l| l.id).collect();
    let wait = |job| {
        let until = Instant::now() + common::wait_limit();
        while s.job(job).unwrap().state == JobStateRow::Running {
            assert!(Instant::now() < until);
            s.idle().unwrap();
            std::thread::sleep(Duration::from_millis(2));
        }
        let row = s.job(job).unwrap();
        assert_eq!(row.state, JobStateRow::Done, "{row:?}");
    };
    let target = ImportTargetRow {
        seq,
        lane: None,
        tick: 0,
    };
    let import = s.import_audio(vec![vox.display().to_string()], Some(target));
    wait(import.unwrap());
    let before = s.lanes(seq).unwrap();
    let source = before.iter().position(|l| !old.contains(&l.id)).unwrap();
    let request = InPlaceRequestRow {
        seq,
        lanes: vec![before[source].id],
        regions: vec![],
    };
    wait(s.bounce_in_place(request, false).unwrap());
    let landed = (s.lanes(seq).unwrap(), s.media().unwrap());
    assert_eq!(landed.0.len(), before.len() + 1);
    set_autosave_interval_ms(10);
    // Not one from before: a plug-in that loads makes one too.
    let package = Path::new(&path);
    idle_until(&s, |_| {
        let newest = core_model::file::list_autosaves(package).unwrap();
        let newest = newest
            .first()
            .map(|p| core_model::file::load_autosave(package, p));
        newest.is_some_and(|d| d.unwrap().media().len() == landed.1.len())
    });
    simulate_crash(s);
    let autosave = recovery_check(path.clone()).unwrap().autosave;
    assert!(autosave.is_some());
    let options = OpenOptions {
        plugins_off: false,
        autosave,
    };
    let r = Session::open_with(path, options).unwrap();
    let (lanes, media) = (r.lanes(seq).unwrap(), r.media().unwrap());
    let names = |l: &[vizdaw_ffi::LaneRow]| -> Vec<_> {
        l.iter().map(|l| (l.id, l.name.clone(), l.mute)).collect()
    };
    assert_eq!(names(&lanes), names(&landed.0));
    assert!(lanes[source].mute && lanes[source + 1].name.ends_with("(bounced)"));
    // A peak is measured in the background, so it may come later.
    let no_peaks = |mut m: Vec<vizdaw_ffi::MediaRow>| {
        m.iter_mut().for_each(|m| m.peak = None);
        m
    };
    assert_eq!(no_peaks(media.clone()), no_peaks(landed.1));
    assert!(media.iter().all(|m| m.offline.is_none()), "{media:?}");
    r.close().unwrap();
}
