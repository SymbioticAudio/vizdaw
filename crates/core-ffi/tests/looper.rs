//! The looper in the song (looper plan Task 9): what a looper recorded is
//! saved, undone, recovered after a crash and never lost.
//!
//! The offline engine runs in real time; its input is a tone. The loops are
//! free, so they are as long as the time between two presses.

#![recursion_limit = "256"]

mod common;

use LoopId::{One, Two};
use core_dsp::looper::{LoopId, LoopState, Press};
use core_engine::fixtures::Builder;
use core_engine::offline::FakeInput;
use core_host::builtin::looper::looper_ref;
use core_media::loops::read_layer;
use core_model::command::looper::{LoopChange, LooperCmd};
use core_model::command::{Command, LaneCmd, RoutingCmd};
use core_model::ids::{AnyId, PluginInstanceId};
use core_model::lane::{InputChannels, LaneInput, MonitorMode};
use core_model::looper::{LoopSet, LoopUnit};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use vizdaw_ffi::host::{force_offline, reset_host, set_fake_input};
use vizdaw_ffi::{EditCommand, LaneEdit, Session, VizError};

static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    force_offline();
    set_fake_input(Some(FakeInput::Signals));
    reset_host();
    g
}

/// A song with a looper on the master strip, which hears a tone.
struct Song {
    s: Arc<Session>,
    slot: u64,
    dir: tempfile::TempDir,
}

/// The same with `n` loopers in a row on the master strip.
fn loopers(n: usize) -> (Song, Vec<u64>) {
    let mut b = Builder::new();
    let (seq, mic) = b.sequence("S", "Mic", None).unwrap();
    b.run(Command::Lane(LaneCmd::SetInput {
        seq,
        lane: mic,
        input: Some(LaneInput::Audio {
            channels: InputChannels::Mono(0),
            return_of: None,
        }),
    }))
    .unwrap();
    b.run(Command::Lane(LaneCmd::SetMonitor {
        seq,
        lane: mic,
        monitor: MonitorMode::Input,
    }))
    .unwrap();
    let made = b
        .run(Command::Routing(RoutingCmd::AddOutput {
            name: "Out".into(),
            reference: "hw:1-2".into(),
        }))
        .unwrap();
    let output = made.created.iter().find_map(|id| match id {
        AnyId::Output(o) => Some(*o),
        _ => None,
    });
    b.run(Command::Lane(LaneCmd::SetOutput {
        seq,
        lane: mic,
        output,
    }))
    .unwrap();
    let master = b.doc().mixer().master();
    let mut slots = Vec::new();
    for _ in 0..n {
        let slot = b.insert(master, looper_ref()).unwrap();
        for loop_ in 0..2 {
            b.run(Command::Looper(free(slot.0, loop_))).unwrap();
        }
        slots.push(slot.0);
    }
    let s = Session::from_document(b.finish()).unwrap();
    let dir = tempfile::tempdir().unwrap();
    s.debug_set_trash_dir(Some(dir.path().join("Trash").display().to_string()));
    let slot = slots[0];
    (Song { s, slot, dir }, slots)
}

fn free(slot: u64, loop_: u8) -> LooperCmd {
    LooperCmd::Set {
        slot: PluginInstanceId(slot),
        loop_,
        change: LoopChange::Length {
            unit: LoopUnit::Free,
            count: 0,
        },
    }
}

fn song() -> Song {
    loopers(1).0
}

/// Which loop, as an index.
fn at(id: LoopId) -> usize {
    usize::from(id == Two)
}

impl Song {
    /// Idles until `ok`.
    fn until(&self, what: &str, mut ok: impl FnMut(&Song) -> bool) {
        let until = Instant::now() + common::wait_limit();
        loop {
            self.s.idle().unwrap();
            if ok(self) {
                return;
            }
            assert!(Instant::now() < until, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Idles for `ms`.
    fn run(&self, ms: u64) {
        let over = Instant::now() + Duration::from_millis(ms);
        self.until("time to pass", |_| Instant::now() >= over);
    }

    fn press(&self, p: Press) {
        self.s.looper_press(self.slot, p, 0).unwrap();
    }

    fn state(&self, id: LoopId) -> LoopState {
        self.s.looper_now(self.slot).unwrap().view.loops[at(id)].state
    }

    fn wait_state(&self, id: LoopId, want: LoopState) {
        self.until(&format!("{want:?}"), |x| x.state(id) == want);
    }

    fn set(&self) -> LoopSet {
        self.s.looper_now(self.slot).unwrap().set
    }

    /// How many layers the song has of a loop, and how many sound.
    fn layers(&self, id: LoopId) -> (usize, u16) {
        let row = &self.set().loops[at(id)];
        (row.layers.len(), row.shown)
    }

    /// How many layers the engine has of a loop, and how many sound.
    fn heard(&self, id: LoopId) -> (usize, u16) {
        let v = self.s.looper_now(self.slot).unwrap().view.loops[at(id)];
        (usize::from(v.layers), v.shown)
    }

    fn wait_layers(&self, id: LoopId, n: usize) {
        self.until(&format!("{n} layers"), |x| x.layers(id).0 == n);
    }

    /// Records the first layer: the loop is `ms` long and plays on.
    fn record(&self, id: LoopId, ms: u64) {
        self.press(Press::Loop(id));
        self.wait_state(id, LoopState::Recording);
        self.run(ms);
        self.press(Press::Loop(id));
        self.wait_state(id, LoopState::Playing);
    }

    /// Has a loop play, whether or not it does.
    fn play(&self, id: LoopId) {
        self.until("the loop", |x| x.heard(id).0 > 0);
        if self.state(id) == LoopState::Stopped {
            self.press(Press::Loop(id));
            self.wait_state(id, LoopState::Playing);
        }
        // A press sooner after another would be a bounce.
        self.run(60);
    }

    /// Plays `ms` on top of a loop that plays, and ends that.
    fn overdub(&self, id: LoopId, ms: u64) {
        self.press(Press::Loop(id));
        self.wait_state(id, LoopState::Overdubbing);
        self.run(ms);
        self.press(Press::Loop(id));
        self.wait_state(id, LoopState::Playing);
    }

    fn undo_label(&self) -> Option<String> {
        self.s.snapshot().unwrap().undo_label
    }

    fn edit(&self, cmd: LooperCmd) {
        self.s.looper_edit(cmd).unwrap();
    }

    fn level(&self, id: LoopId, db: f32) {
        self.edit(LooperCmd::Set {
            slot: PluginInstanceId(self.slot),
            loop_: at(id) as u8,
            change: LoopChange::Level(db),
        });
    }

    /// The loop files the song names, and what they are called.
    fn files(&self) -> Vec<(String, String)> {
        let media = self.set().media().collect::<Vec<_>>();
        let rows = self.s.media().unwrap();
        media
            .iter()
            .map(|m| {
                let r = rows.iter().find(|r| r.id == m.0).unwrap();
                (r.path.clone(), r.name.clone())
            })
            .collect()
    }

    /// The song's folder, untitled or not.
    fn root(&self) -> PathBuf {
        PathBuf::from(self.s.debug_make_scratch().unwrap())
    }

    fn save_as(&self, name: &str) -> PathBuf {
        let p = self.dir.path().join(format!("{name}.vizdaw"));
        self.s.save_as(p.display().to_string()).unwrap();
        p
    }
}

/// The files in a song folder's `Media/Loops`, sorted.
fn on_disk(package: &Path) -> Vec<String> {
    let Ok(dir) = std::fs::read_dir(package.join("Media/Loops")) else {
        return Vec::new();
    };
    let mut names: Vec<String> = dir
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

// ---- Landing and undo ----

#[test]
fn a_loop_is_one_undo_step_and_redo_plays_it() {
    let _g = serial();
    let x = song();
    assert_eq!(x.undo_label(), None);
    x.record(One, 300);
    x.wait_layers(One, 1);
    assert_eq!(x.undo_label().as_deref(), Some("Record Loop"));
    assert_eq!(x.files()[0].0, "Media/Loops/Loop 1.caf");
    x.s.undo().unwrap();
    assert_eq!(x.layers(One), (0, 0));
    assert_eq!(x.undo_label(), None, "one step");
    x.until("silence", |x| x.heard(One) == (0, 0));
    x.s.redo().unwrap();
    assert_eq!(x.layers(One), (1, 1));
    // It comes back stopped, and its button plays it.
    x.until("the loop", |x| x.heard(One) == (1, 1));
    x.press(Press::Loop(One));
    x.wait_state(One, LoopState::Playing);
    assert_eq!(x.s.looper_now(x.slot).unwrap().missing, [false; 2]);
    x.s.close().unwrap();
}

#[test]
fn an_overdub_is_a_step_of_its_own() {
    let _g = serial();
    let x = song();
    x.record(One, 300);
    x.wait_layers(One, 1);
    x.overdub(One, 150);
    x.until("the overdub", |x| x.layers(One).0 > 1);
    x.run(700);
    assert_eq!(x.undo_label().as_deref(), Some("Overdub Loop"));
    let n = x.layers(One).0;
    x.s.undo().unwrap();
    assert_eq!(x.layers(One).0, n - 1);
    // The engine keeps the layer, silent.
    x.until("one less", |x| x.heard(One) == (n, n as u16 - 1));
    assert_eq!(x.state(One), LoopState::Playing);
    x.s.close().unwrap();
}

#[test]
fn undo_right_after_an_overdub_undoes_that_overdub() {
    let _g = serial();
    let x = song();
    x.record(One, 1_000);
    x.wait_layers(One, 1);
    x.overdub(One, 200);
    // The layer is not announced yet, let alone written.
    assert_eq!(x.layers(One), (1, 1));
    x.s.undo().unwrap();
    assert_eq!(x.layers(One), (1, 1));
    assert_eq!(
        x.s.snapshot().unwrap().redo_label.as_deref(),
        Some("Overdub Loop")
    );
    x.until("the first layer alone", |x| x.heard(One) == (2, 1));
    x.s.redo().unwrap();
    x.until("both", |x| x.heard(One) == (2, 2));
    x.s.close().unwrap();
}

#[test]
fn undo_says_so_when_the_file_takes_too_long() {
    let _g = serial();
    let x = song();
    x.record(One, 300);
    x.wait_layers(One, 1);
    x.s.debug_hold_loop_files(true);
    x.overdub(One, 200);
    let start = Instant::now();
    let e = x.s.undo().unwrap_err();
    let took = start.elapsed();
    assert_eq!(
        e,
        VizError::Busy {
            message: "The loop is still being saved.".into()
        }
    );
    assert!(took >= Duration::from_millis(1_900), "{took:?}");
    assert!(took < Duration::from_secs(10), "{took:?}");
    assert_eq!(x.layers(One), (1, 1), "nothing was undone");
    x.s.debug_hold_loop_files(false);
    x.until("the overdub", |x| x.layers(One).0 > 1);
    x.s.undo().unwrap();
    x.s.close().unwrap();
}

/// `edit_gesture` takes the edit back and does it anew on every move.
#[test]
fn a_layer_that_lands_in_a_drag_waits_for_its_end() {
    let _g = serial();
    let x = song();
    let seq = x.s.snapshot().unwrap().sequences[0].id;
    let lane = x.s.lanes(seq).unwrap()[0].id;
    // Any edit will do.
    let drag = |name: &str| {
        let edit = LaneEdit::Rename {
            seq,
            lane,
            name: name.into(),
        };
        x.s.edit_gesture(EditCommand::Lane { edit }, None).unwrap();
    };
    x.record(One, 300);
    x.s.begin_edit("Drag".into()).unwrap();
    drag("a");
    // The file is written meanwhile.
    x.run(1_500);
    assert_eq!(x.layers(One), (0, 0), "it waits");
    drag("b");
    x.run(50);
    drag("c");
    assert_eq!(x.layers(One), (0, 0));
    x.s.end_edit().unwrap();
    assert_eq!(x.layers(One), (1, 1));
    assert_eq!(x.undo_label().as_deref(), Some("Record Loop"));
    x.s.undo().unwrap();
    assert_eq!(x.undo_label().as_deref(), Some("Drag"), "its own step");
    x.s.redo().unwrap();
    assert_eq!(x.layers(One), (1, 1));

    // One that is given up takes no layer with it.
    x.run(200);
    x.play(One);
    x.overdub(One, 100);
    x.s.begin_edit("Drag".into()).unwrap();
    drag("d");
    x.run(1_500);
    drag("e");
    let n = x.layers(One).0;
    x.s.abort_edit().unwrap();
    assert!(x.layers(One).0 > n);
    assert_eq!(x.undo_label().as_deref(), Some("Overdub Loop"));
    x.until("the overdub", |x| x.heard(One).0 == x.layers(One).0);
    x.s.close().unwrap();
}

#[test]
fn a_level_drag_on_the_card_is_one_step() {
    let _g = serial();
    let x = song();
    x.record(One, 300);
    x.s.begin_edit("Loop Level".into()).unwrap();
    x.level(One, -3.0);
    x.run(1_200);
    x.level(One, -6.0);
    x.s.end_edit().unwrap();
    x.wait_layers(One, 1);
    assert_eq!(x.set().loops[0].level_db, -6.0);
    x.s.undo().unwrap();
    assert_eq!(x.undo_label().as_deref(), Some("Loop Level"));
    x.s.undo().unwrap();
    assert_eq!(x.set().loops[0].level_db, 0.0);
    x.s.close().unwrap();
}

#[test]
fn clear_right_after_an_overdub_comes_back_whole() {
    let _g = serial();
    let x = song();
    x.record(One, 1_000);
    x.wait_layers(One, 1);
    x.overdub(One, 200);
    // All of its input is in; it is announced half a second later.
    x.until("the overdub", |x| x.heard(One).0 == 2);
    assert_eq!(x.layers(One), (1, 1));
    x.press(Press::Clear(One));
    // Silent at once, whatever the song still waits for.
    x.wait_state(One, LoopState::Empty);
    x.until("the clear", |x| x.layers(One) == (0, 0));
    for _ in 0..100 {
        x.run(10);
        assert_eq!(x.heard(One), (0, 0), "it stays gone");
    }
    assert_eq!(x.undo_label().as_deref(), Some("Clear Loop"));
    assert!(x.s.media().unwrap().is_empty(), "the pool is empty");
    x.s.undo().unwrap();
    assert_eq!(x.layers(One), (2, 2), "one Undo brings back both");
    x.until("both layers", |x| x.heard(One) == (2, 2));
    x.s.close().unwrap();
}

#[test]
fn a_loop_recorded_right_after_a_clear_is_a_new_one() {
    let _g = serial();
    let x = song();
    x.record(One, 400);
    x.wait_layers(One, 1);
    x.overdub(One, 100);
    x.until("the overdub", |x| x.heard(One).0 == 2);
    x.press(Press::Clear(One));
    x.wait_state(One, LoopState::Empty);
    // Sooner, and it would be a bounce.
    x.run(60);
    x.record(One, 250);
    x.until("the new loop", |x| {
        x.undo_label().as_deref() == Some("Record Loop") && x.layers(One) == (1, 1)
    });
    x.run(800);
    assert_eq!(x.layers(One), (1, 1));
    assert_eq!(x.heard(One), (1, 1));
    x.s.undo().unwrap();
    assert_eq!(x.undo_label().as_deref(), Some("Clear Loop"));
    x.s.undo().unwrap();
    assert_eq!(x.layers(One), (2, 2));
    x.s.close().unwrap();
}

#[test]
fn clear_all_is_one_step_and_a_loop_recording_is_dropped() {
    let _g = serial();
    let x = song();
    x.record(One, 300);
    x.wait_layers(One, 1);
    x.press(Press::Loop(Two));
    x.wait_state(Two, LoopState::Recording);
    x.run(100);
    x.press(Press::ClearAll);
    x.wait_state(Two, LoopState::Empty);
    x.until("the clear", |x| x.layers(One) == (0, 0));
    x.run(1_200);
    assert_eq!(x.layers(Two), (0, 0));
    x.s.undo().unwrap();
    assert_eq!((x.layers(One), x.layers(Two)), ((1, 1), (0, 0)));
    x.s.close().unwrap();
}

#[test]
fn the_cards_undo_shows_fewer_layers() {
    let _g = serial();
    let x = song();
    x.record(One, 600);
    x.wait_layers(One, 1);
    x.overdub(One, 100);
    // At once: the card's Undo waits for the overdub too.
    x.edit(LooperCmd::ShowLayers {
        slot: PluginInstanceId(x.slot),
        loop_: 0,
        shown: 1,
    });
    assert_eq!(x.layers(One), (2, 1));
    x.until("one layer", |x| x.heard(One) == (2, 1));
    x.s.close().unwrap();
}

#[test]
fn undo_leaves_a_loop_that_records() {
    let _g = serial();
    let x = song();
    x.record(One, 300);
    x.wait_layers(One, 1);
    x.press(Press::Loop(One));
    x.wait_state(One, LoopState::Overdubbing);
    x.run(100);
    let e = x.s.undo().unwrap_err();
    assert!(
        matches!(&e, VizError::Busy { message } if message == "Stop recording the loop first."),
        "{e}"
    );
    assert_eq!(x.layers(One).1 as usize, x.layers(One).0);
    x.press(Press::Loop(One));
    x.s.undo().unwrap();
    x.s.close().unwrap();
}

#[test]
fn stopping_a_loop_is_kept_without_a_step() {
    let _g = serial();
    let x = song();
    x.record(One, 300);
    x.wait_layers(One, 1);
    x.until("on", |x| x.set().loops[0].on);
    let label = x.undo_label();
    x.press(Press::Stop);
    x.until("off", |x| !x.set().loops[0].on);
    assert_eq!(x.undo_label(), label);
    x.s.close().unwrap();
}

#[test]
fn several_loopers_keep_their_own_loops() {
    let _g = serial();
    let (x, slots) = loopers(2);
    let other = Song {
        s: Arc::clone(&x.s),
        slot: slots[1],
        dir: tempfile::tempdir().unwrap(),
    };
    x.press(Press::Loop(One));
    other.press(Press::Loop(Two));
    x.wait_state(One, LoopState::Recording);
    other.wait_state(Two, LoopState::Recording);
    x.run(300);
    x.press(Press::Loop(One));
    x.run(200);
    other.press(Press::Loop(Two));
    x.wait_layers(One, 1);
    other.wait_layers(Two, 1);
    assert_eq!((x.layers(Two).0, other.layers(One).0), (0, 0));
    assert_eq!(x.files()[0].0, "Media/Loops/Loop 1.caf");
    assert_eq!(other.files()[0].0, "Media/Loops/Loop 2.caf");
    x.s.close().unwrap();
}

/// A song without a looper has no loop files, no folder and nothing to do.
#[test]
fn a_song_without_a_looper_is_as_before() {
    let _g = serial();
    let s = Session::new_demo_audio().unwrap();
    s.idle().unwrap();
    assert!(s.looper_now(1).is_none());
    assert!(matches!(
        s.looper_press(1, Press::Loop(One), 0),
        Err(VizError::Model { .. })
    ));
    s.close().unwrap();
}

// ---- Save, open and Save As ----

/// The samples of every loop file the song names.
fn sounds(x: &Song, package: &Path) -> Vec<Vec<f32>> {
    let read = |(path, _): (String, String)| {
        let pcm = read_layer(&package.join(path)).unwrap();
        pcm.left.into_iter().chain(pcm.right).collect()
    };
    x.files().into_iter().map(read).collect()
}

/// Opens a saved song that has one looper.
fn open(package: &Path, slot: u64) -> Song {
    let s = Session::open(package.display().to_string()).unwrap();
    let dir = tempfile::tempdir().unwrap();
    s.debug_set_trash_dir(Some(dir.path().join("Trash").display().to_string()));
    Song { s, slot, dir }
}

/// Fails if the loudest the master strip was is not what it should be.
fn assert_heard(x: &Song, heard: bool) {
    let _ = x.s.levels().unwrap();
    x.run(100);
    let meters = x.s.levels().unwrap().meters;
    let peak = meters
        .iter()
        .map(|m| m.peak_l.max(m.peak_r))
        .fold(0.0, f32::max);
    assert_eq!(peak > 0.01, heard, "{peak}");
}

#[test]
fn save_close_open_plays_the_same_samples() {
    let _g = serial();
    let x = song();
    x.record(One, 700);
    x.wait_layers(One, 1);
    x.overdub(One, 200);
    x.wait_layers(One, 2);
    let pkg = x.save_as("P");
    let before = (x.set(), sounds(&x, &pkg));
    assert!(before.1.iter().all(|s| s.iter().any(|v| v.abs() > 0.1)));
    x.s.close().unwrap();
    let y = open(&pkg, x.slot);
    drop(x.s);
    assert_eq!(y.set(), before.0);
    assert_eq!(sounds(&y, &pkg), before.1);
    y.until("the loop", |y| y.heard(One) == (0, 0));
    // The input is silent now: what sounds is the loop.
    set_fake_input(None);
    y.press(Press::Loop(One));
    y.until("the loop", |y| y.heard(One) == (2, 2));
    y.until("it to be ready", |y| {
        let now = y.s.looper_now(y.slot).unwrap();
        now.view.loading == [false; 2]
    });
    y.run(100);
    y.play(One);
    assert_heard(&y, true);
    assert_eq!(y.s.looper_now(y.slot).unwrap().missing, [false; 2]);
    assert!(!y.s.snapshot().unwrap().dirty || y.set().loops[0].on);
    y.s.close().unwrap();
}

#[test]
fn a_save_while_a_layer_is_written_takes_it_next_time() {
    let _g = serial();
    let x = song();
    let pkg = x.save_as("P");
    x.s.debug_hold_loop_files(true);
    x.record(One, 300);
    x.run(1_000);
    x.s.save().unwrap();
    // Nothing names the file that is not there.
    let json = std::fs::read_to_string(pkg.join("project.json")).unwrap();
    assert!(!json.contains("Media/Loops"), "{json}");
    assert!(x.s.has_unsaved_changes().unwrap());
    assert!(x.s.saves_after_pass().unwrap());
    x.s.debug_hold_loop_files(false);
    x.wait_layers(One, 1);
    x.until("the save that is owed", |x| {
        !x.s.saves_after_pass().unwrap()
    });
    let json = std::fs::read_to_string(pkg.join("project.json")).unwrap();
    assert!(json.contains("Media/Loops/Loop 1.caf"));
    assert!(!x.s.has_unsaved_changes().unwrap());
    x.s.close().unwrap();
}

#[test]
fn save_as_carries_every_layer() {
    let _g = serial();
    let x = song();
    x.record(One, 700);
    x.wait_layers(One, 1);
    x.overdub(One, 200);
    x.wait_layers(One, 2);
    // One undone on the card, one in the song.
    x.edit(LooperCmd::ShowLayers {
        slot: PluginInstanceId(x.slot),
        loop_: 0,
        shown: 1,
    });
    x.record(Two, 300);
    x.wait_layers(Two, 1);
    x.s.undo().unwrap();
    let scratch = x.root();
    let pkg = x.save_as("P");
    assert_eq!(on_disk(&pkg), ["Loop 1 2.caf", "Loop 1.caf", "Loop 2.caf"]);
    assert!(!scratch.exists());
    x.s.redo().unwrap();
    assert_eq!((x.layers(One), x.layers(Two)), ((2, 1), (1, 1)));
    x.s.undo().unwrap();
    x.s.undo().unwrap();
    assert_eq!(x.layers(One), (2, 2));
    x.until("both", |x| x.heard(One) == (2, 2));
    assert_eq!(x.s.looper_now(x.slot).unwrap().missing, [false; 2]);
    x.s.close().unwrap();
}

#[test]
fn save_as_while_a_loop_records_loses_nothing() {
    let _g = serial();
    let x = song();
    x.record(One, 300);
    x.wait_layers(One, 1);
    x.press(Press::Loop(Two));
    x.wait_state(Two, LoopState::Recording);
    // Longer than one piece, so that the old folder has a part of it.
    let scratch = x.root();
    x.until("a file", |_| on_disk(&scratch).len() == 2);
    let pkg = x.save_as("P");
    assert!(!scratch.exists(), "nothing was left behind");
    x.run(400);
    // Once more, to another place.
    let pkg2 = x.save_as("Q");
    x.press(Press::Loop(Two));
    x.wait_layers(Two, 1);
    assert_eq!(on_disk(&pkg2).len(), 2);
    assert_eq!(on_disk(&pkg), ["Loop 1.caf"], "no part stays behind");
    let all = sounds(&x, &pkg2);
    let row = x.set().loops[1].clone();
    assert_eq!(all[1].len() as f64, 2.0 * row.frames_exact.round());
    // It heard the tone from the start: no hole where the folder changed.
    let left = &all[1][..all[1].len() / 2];
    for (i, part) in left.chunks(2_000).enumerate() {
        assert!(part.iter().any(|v| v.abs() > 0.1), "silent at {i}");
    }
    x.s.close().unwrap();
}

#[test]
fn a_folder_that_is_gone_is_told_once_and_the_loop_stays() {
    let _g = serial();
    let x = song();
    let pkg = x.save_as("P");
    let away = x.dir.path().join("Away.vizdaw");
    std::fs::rename(&pkg, &away).unwrap();
    x.press(Press::Loop(One));
    let mut told = Vec::new();
    let mut idle = |ms: u64| {
        let over = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < over {
            told.extend(x.s.idle().unwrap().problems);
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    idle(600);
    x.s.looper_press(x.slot, Press::Loop(One), 0).unwrap();
    idle(2_500);
    let about: Vec<_> = told.iter().filter(|t| t.contains("Loop 1")).collect();
    assert_eq!(about.len(), 1, "{told:?}");
    assert!(x.s.looper_now(x.slot).unwrap().file_error[0].is_some());
    assert_eq!(x.layers(One), (0, 0));
    std::fs::rename(&away, &pkg).unwrap();
    assert!(x.s.looper_retry());
    x.wait_layers(One, 1);
    assert_eq!(x.s.looper_now(x.slot).unwrap().file_error[0], None);
    assert_eq!(on_disk(&pkg), ["Loop 1.caf"]);
    x.s.close().unwrap();
}
