//! The looper in the song (looper plan Task 9): what a looper recorded is
//! saved, undone, recovered after a crash and never lost.
//!
//! The offline engine runs in real time; its input is a tone. The loops are
//! free, so they are as long as the time between two presses.

#![recursion_limit = "256"]

mod common;
#[path = "common/left.rs"]
mod left;

use LoopId::{One, Two};
use core_dsp::looper::{LoopId, LoopState, Press};
use core_engine::fixtures::Builder;
use core_engine::offline::FakeInput;
use core_host::builtin::looper::looper_ref;
use core_media::caf::{CafReader, CafWriter, WriteMode};
use core_media::loops::read_layer;
use core_model::command::looper::{LoopChange, LooperCmd};
use core_model::command::{Command, LaneCmd, RoutingCmd};
use core_model::format::BitDepth;
use core_model::ids::{AnyId, LaneId, PluginInstanceId, SeqId};
use core_model::lane::{InputChannels, LaneInput, MonitorMode};
use core_model::looper::{LoopSet, LoopStopAt, LoopUnit};
use left::{Left, autosave_ten_times, autosaved, leave};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use vizdaw_ffi::control::{ControlArg, ControlValue};
use vizdaw_ffi::edit::MonitorModeRow;
use vizdaw_ffi::host::{force_offline, reset_host, set_fake_input};
use vizdaw_ffi::media::{MediaOriginRow, OfflineReasonRow};
use vizdaw_ffi::recovery::{recovery_check, set_autosave_interval_ms, set_autosave_loop_wait_ms};
use vizdaw_ffi::rescue::rescue_untitled;
use vizdaw_ffi::session::simulate_crash;
use vizdaw_ffi::snapshot::{PluginFormatTag, PluginRefRow, SlotStatus};
use vizdaw_ffi::tracks::TrackKindRow;
use vizdaw_ffi::{EditCommand, LaneEdit, OpenOptions, SequenceEdit, Session, VizError};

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

/// Another looper of the same song.
fn second(x: &Song, slot: u64) -> Song {
    Song {
        s: Arc::clone(&x.s),
        slot,
        dir: tempfile::tempdir().unwrap(),
    }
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

    /// The nearest an offline device comes to it: the output is opened again,
    /// with the song still loaded. Nothing idles.
    fn open_device_again(&self) {
        let event = core_engine::backend::BackendEvent::DefaultDeviceChanged;
        vizdaw_ffi::host::simulate_event(event);
        let _ = self.s.transport().unwrap();
    }

    /// Idles for `ms`.
    fn run(&self, ms: u64) {
        let over = Instant::now() + Duration::from_millis(ms);
        self.until("time to pass", |_| Instant::now() >= over);
    }

    /// Presses. While the song's plug-ins load a press is refused, and does
    /// nothing: then it idles, and presses again.
    fn press(&self, p: Press) {
        let until = Instant::now() + common::wait_limit();
        loop {
            match self.s.looper_press(self.slot, p, 0) {
                Err(VizError::Busy { message })
                    if message == "The song's plug-ins are still loading."
                        && Instant::now() < until => {}
                other => return other.unwrap(),
            }
            self.s.idle().unwrap();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn state(&self, id: LoopId) -> LoopState {
        self.s.looper_now(self.slot).unwrap().view.loops[at(id)].state
    }

    /// Where the loop is in its round, 0 to 1.
    fn position(&self, id: LoopId) -> f64 {
        f64::from(self.s.looper_now(self.slot).unwrap().view.loops[at(id)].position)
    }

    fn loading(&self, id: LoopId) -> bool {
        self.s.looper_now(self.slot).unwrap().view.loading[at(id)]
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
        let v = self.s.debug_looper_engine(self.slot).unwrap().loops[at(id)];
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
        // The song's Play starts it too, with the first block: until then it
        // is stopped.
        for _ in 0..2 {
            let at = self.s.transport().unwrap();
            self.until("the song to move", |x| {
                let now = x.s.transport().unwrap();
                !now.playing || now.tick != at.tick
            });
        }
        self.until("the loop", |x| {
            let view = x.s.looper_now(x.slot).unwrap().view;
            x.heard(id).0 > 0 && !view.loading[at(id)]
        });
        if self.state(id) == LoopState::Stopped {
            self.press(Press::Loop(id));
            self.wait_state(id, LoopState::Playing);
        }
        // A press sooner after another would be a bounce.
        self.run(60);
    }

    /// Waits for the start of a round: an overdub over its end makes two
    /// layers.
    fn round_begins(&self, id: LoopId) {
        self.until("the loop's start", |x| x.position(id) < 0.2);
    }

    /// Plays `ms` on top of a loop that plays, and ends that.
    fn overdub(&self, id: LoopId, ms: u64) {
        self.round_begins(id);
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
    x.play(One);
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
    let other = second(&x, slots[1]);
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

/// The last 100 ms of a loop, in frames, are joined to what comes before its
/// start: a tone may meet itself upside down there, and be all but silent.
const JOIN: usize = 4_800;

/// Fails if a part of a tone is missing from `both`, one channel after the
/// other. Where the tone meets itself it is quiet, but not exactly 0.
fn assert_whole(both: &[f32]) {
    let (mut run, mut longest) = (0, 0);
    for v in &both[..both.len() / 2] {
        run = if *v == 0.0 { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    assert!(longest < 48, "{longest} frames of nothing");
}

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
    // The input is silent now: what sounds is the loop.
    set_fake_input(None);
    y.until("the files", |y| !y.loading(One));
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
fn a_song_that_is_only_opened_holds_no_silence() {
    let _g = serial();
    let x = song();
    x.record(One, 3_000);
    x.wait_layers(One, 1);
    for n in 2..=4 {
        x.overdub(One, 200);
        x.wait_layers(One, n);
    }
    let pkg = x.save_as("P");
    x.s.close().unwrap();
    let y = open(&pkg, x.slot);
    y.until("the files", |y| !y.loading(One));
    let chunks = y.s.debug_looper_chunks(y.slot).unwrap();
    // 3 seconds are 9 chunks and a bit. The last three layers sound in 2 or
    // 3 of theirs.
    assert!((12..=19).contains(&chunks), "{chunks} chunks");
    let seq = y.s.snapshot().unwrap().sequences[0].id;
    y.s.play(seq).unwrap();
    y.play(One);
    assert!(y.s.debug_looper_chunks(y.slot).unwrap() <= chunks);
    y.s.close().unwrap();
}

#[test]
fn two_loopers_load_one_after_the_other() {
    let _g = serial();
    let (x, slots) = loopers(2);
    let other = second(&x, slots[1]);
    for y in [&x, &other] {
        y.record(One, 400);
        y.wait_layers(One, 1);
        y.record(Two, 300);
        y.wait_layers(Two, 1);
    }
    let pkg = x.save_as("P");
    x.s.close().unwrap();
    for rate in [48_000, 44_100] {
        let y = open(&pkg, x.slot);
        let z = second(&y, slots[1]);
        // The rate changes while the files are read.
        let mut format = y.s.project_info().unwrap().format;
        format.sample_rate = rate;
        if rate != 48_000 {
            y.s.idle().unwrap();
            y.s.set_project_format(format).unwrap();
        }
        let seq = y.s.snapshot().unwrap().sequences[0].id;
        y.s.play(seq).unwrap();
        y.until("the format", |y| {
            y.s.project_info().unwrap().format == format
        });
        // Another rate stops the engine.
        y.s.play(seq).unwrap();
        y.until("all four", |y| {
            let there = |x: &Song| {
                let now = x.s.looper_now(x.slot).unwrap();
                now.view.loading == [false; 2]
                    && now.missing == [false; 2]
                    && [One, Two].iter().all(|id| x.heard(*id) == (1, 1))
            };
            there(y) && there(&z)
        });
        for x in [&y, &z] {
            for id in [One, Two] {
                x.play(id);
            }
        }
        set_fake_input(None);
        y.run(100);
        assert_heard(&y, true);
        set_fake_input(Some(FakeInput::Signals));
        y.s.close().unwrap();
        reset_host();
    }
}

#[test]
fn a_close_while_the_files_are_read_waits_for_nothing() {
    let _g = serial();
    let x = song();
    x.record(One, 3_000);
    x.wait_layers(One, 1);
    let pkg = x.save_as("P");
    x.s.close().unwrap();
    let before = (json(&pkg), on_disk(&pkg));
    for idles in 0..3 {
        // On a busy machine the file may be read before this looks.
        let until = Instant::now() + common::wait_limit();
        let y = loop {
            let y = open(&pkg, x.slot);
            for _ in 0..idles {
                y.s.idle().unwrap();
            }
            if y.loading(One) {
                break y;
            }
            y.s.close().unwrap();
            assert!(Instant::now() < until, "always read at once");
        };
        let start = Instant::now();
        y.s.close().unwrap();
        assert!(start.elapsed() < Duration::from_secs(1));
        assert_eq!((json(&pkg), on_disk(&pkg)), before);
        assert!(y.s.idle().unwrap().problems.is_empty());
    }
}

#[test]
fn a_file_that_came_back_is_read_again() {
    let _g = serial();
    let x = song();
    x.record(One, 700);
    x.wait_layers(One, 1);
    let pkg = x.save_as("P");
    x.s.close().unwrap();
    let file = pkg.join("Media/Loops/Loop 1.caf");
    let whole = std::fs::read(&file).unwrap();
    let y = open(&pkg, x.slot);
    // It goes bad between the look at the files and the reading.
    std::fs::write(&file, b"no sound").unwrap();
    let mut told: Vec<String> = Vec::new();
    let until = Instant::now() + common::wait_limit();
    while told.is_empty() {
        assert!(Instant::now() < until, "nothing told");
        told.extend(y.s.idle().unwrap().problems);
    }
    assert!(
        told[0].starts_with("Loop 1 could not be read ("),
        "{told:?}"
    );
    assert_eq!(y.s.looper_now(y.slot).unwrap().missing, [true, false]);
    std::fs::write(&file, &whole).unwrap();
    // The app became active.
    y.until("the file", |y| {
        y.s.recheck_media().unwrap();
        told.extend(y.s.idle().unwrap().problems);
        !y.loading(One) && y.s.looper_now(y.slot).unwrap().missing == [false; 2]
    });
    assert!(told.iter().all(|t| !t.contains("..")), "{told:?}");
    y.s.close().unwrap();
}

#[test]
fn an_edit_of_the_mixer_does_not_search_the_song() {
    let _g = serial();
    let x = song();
    x.record(One, 300);
    x.wait_layers(One, 1);
    x.run(100);
    let scans = || vizdaw_ffi::media::SCANS.load(std::sync::atomic::Ordering::Relaxed);
    let before = scans();
    let master = x.s.mixer().unwrap().strips[0].id;
    for gain in [-1.0, -2.0, -3.0] {
        x.s.set_gain(master, gain).unwrap();
        x.run(20);
    }
    assert_eq!(scans(), before);
    x.s.close().unwrap();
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
    assert_whole(&all[1]);
    let left = &all[1][..all[1].len() / 2 - JOIN];
    // A last piece shorter than a wave of the tone may be where it is near 0.
    let pieces = left.chunks(2_000).filter(|p| p.len() >= 110);
    for (i, part) in pieces.enumerate() {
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

// ---- Files: retention, the pool, recovery ----

/// What is in the test's Trash.
fn trashed(x: &Song) -> Vec<String> {
    let Ok(dir) = std::fs::read_dir(x.dir.path().join("Trash")) else {
        return Vec::new();
    };
    let mut names: Vec<String> = dir
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// The project as it is on the disk.
fn json(package: &Path) -> String {
    std::fs::read_to_string(package.join("project.json")).unwrap()
}

#[test]
fn retention_keeps_loop_files_and_trashes_cleared_ones_after_history_ends() {
    let _g = serial();
    let x = song();
    let pkg = x.save_as("P");
    x.record(One, 300);
    x.wait_layers(One, 1);
    x.record(Two, 300);
    x.wait_layers(Two, 1);
    x.s.save().unwrap();
    x.press(Press::Clear(One));
    x.until("the clear", |x| x.layers(One) == (0, 0));
    x.s.save().unwrap();
    assert!(!json(&pkg).contains("Loop 1.caf"), "out of the pool");
    assert_eq!(on_disk(&pkg), ["Loop 1.caf", "Loop 2.caf"], "for Undo");
    assert_eq!(trashed(&x), [""; 0]);
    x.s.close().unwrap();
    assert_eq!(on_disk(&pkg), ["Loop 2.caf"]);
    assert_eq!(trashed(&x), ["Loop 1.caf"]);
    let y = open(&pkg, x.slot);
    assert_eq!(y.s.recovered_files().unwrap(), []);
    y.s.close().unwrap();
}

#[test]
fn the_pool_shows_a_looper_as_a_use() {
    let _g = serial();
    let x = song();
    x.record(One, 300);
    x.wait_layers(One, 1);
    let row = x.s.media().unwrap().remove(0);
    assert_eq!(row.origin, MediaOriginRow::Looped);
    assert_eq!((row.uses, row.used_percent), (1, 100.0));
    assert_eq!(row.offline, None, "a loop keeps its own format");
    assert_eq!(x.s.project_info().unwrap().mismatched, 0);
    let refused = |r: Result<_, VizError>| match r {
        Err(VizError::Model { message }) => message,
        r => panic!("{:?}", r.is_ok()),
    };
    let gone = x.s.remove_media(row.id).map(|_| ());
    assert_eq!(
        refused(gone),
        "A looper uses this item. Clear its loop first."
    );
    let seq = x.s.snapshot().unwrap().sequences[0].id;
    let gone = x.s.edit(
        EditCommand::Sequence {
            edit: SequenceEdit::Delete {
                seq,
                delete_references: true,
            },
        },
        None,
    );
    assert_eq!(
        refused(gone.map(|_| ())),
        "A song with loops keeps at least one sequence."
    );
    x.s.close().unwrap();
}

#[test]
fn remove_unused_leaves_loops() {
    let _g = serial();
    let x = song();
    x.record(One, 700);
    x.wait_layers(One, 1);
    x.overdub(One, 200);
    x.wait_layers(One, 2);
    // An undone layer is used too: Redo on the card brings it back.
    x.edit(LooperCmd::ShowLayers {
        slot: PluginInstanceId(x.slot),
        loop_: 0,
        shown: 1,
    });
    let _ = x.s.compact_media();
    assert_eq!(x.s.media().unwrap().len(), 2);
    assert_eq!(x.layers(One), (2, 1));
    x.s.close().unwrap();
}

#[test]
fn another_project_format_leaves_the_loops() {
    let _g = serial();
    let x = song();
    x.record(One, 300);
    x.wait_layers(One, 1);
    let before = x.files();
    let mut format = x.s.project_info().unwrap().format;
    format.sample_rate = 44_100;
    let job = x.s.set_project_format(format).unwrap();
    x.until("the new format", |x| {
        x.s.project_info().unwrap().format == format
    });
    let _ = job;
    assert_eq!(x.files(), before);
    assert_eq!(x.s.media().unwrap()[0].offline, None);
    x.until("the loop", |x| {
        x.s.looper_now(x.slot).unwrap().missing == [false; 2]
    });
    x.s.close().unwrap();
}

#[test]
fn a_missing_file_leaves_the_other_layers() {
    let _g = serial();
    let x = song();
    x.record(One, 700);
    x.wait_layers(One, 1);
    x.overdub(One, 200);
    x.wait_layers(One, 2);
    let pkg = x.save_as("P");
    x.s.close().unwrap();
    let away = x.dir.path().join("Elsewhere.caf");
    std::fs::rename(pkg.join("Media/Loops/Loop 1 2.caf"), &away).unwrap();
    let y = open(&pkg, x.slot);
    let lost = |y: &Song| {
        let media = y.s.media().unwrap();
        let mut lost = media.into_iter().filter(|m| m.offline.is_some());
        lost.next().map(|m| (m.id, m.offline))
    };
    let (id, why) = lost(&y).unwrap();
    assert_eq!(why, Some(OfflineReasonRow::Missing));
    assert_eq!(y.layers(One), (2, 2), "the song still has it");
    y.until("missing", |y| {
        y.s.looper_now(y.slot).unwrap().missing == [true, false]
    });
    y.until("the first layer's file", |y| !y.loading(One));
    y.press(Press::Loop(One));
    set_fake_input(None);
    y.until("the first layer", |y| y.state(One) == LoopState::Playing);
    y.run(100);
    assert_heard(&y, true);
    // A file that is too short is refused in words.
    let short = x.dir.path().join("Short.caf");
    let spec = (48_000, 1, BitDepth::Float32);
    let mut w = CafWriter::create(&short, spec.0, spec.1, spec.2, WriteMode::Normal).unwrap();
    w.write(&[0.1; 100]).unwrap();
    w.finish().unwrap();
    let job = y.s.relink_media(id, short.display().to_string()).unwrap();
    let mut told = Vec::new();
    y.until("the refusal", |y| {
        told = y.s.job(job).unwrap().problems;
        !told.is_empty()
    });
    assert!(
        told[0].contains("the file is shorter than the loop using this item"),
        "{told:?}"
    );
    let wide = x.dir.path().join("Wide.wav");
    wide_wav(&wide);
    let job = y.s.relink_media(id, wide.display().to_string()).unwrap();
    y.until("the refusal", |y| {
        told = y.s.job(job).unwrap().problems;
        !told.is_empty()
    });
    assert!(
        told[0].contains("the file has more than two channels"),
        "{told:?}"
    );
    // Found again, with every sample as it was.
    y.s.relink_media(id, away.display().to_string()).unwrap();
    y.until("the file", |y| lost(y).is_none());
    y.until("both", |y| {
        y.s.looper_now(y.slot).unwrap().missing == [false; 2]
    });
    let found = y.files().remove(1).0;
    let old = read_layer(&away).unwrap();
    let new = read_layer(&pkg.join(found)).unwrap();
    assert_eq!((old.left, old.rate), (new.left, new.rate));
    y.s.close().unwrap();
}

/// A 16-bit file of 4 channels, 2 seconds at 48 kHz.
fn wide_wav(path: &Path) {
    let data = 2 * 48_000 * 8u32;
    let mut b = b"RIFF".to_vec();
    b.extend((36 + data).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    for x in [1, 4] {
        b.extend(u16::to_le_bytes(x));
    }
    for x in [48_000, 48_000 * 8] {
        b.extend(u32::to_le_bytes(x));
    }
    for x in [8, 16] {
        b.extend(u16::to_le_bytes(x));
    }
    b.extend(b"data");
    b.extend(data.to_le_bytes());
    b.resize(b.len() + data as usize, 1);
    std::fs::write(path, b).unwrap();
}

/// Where untitled songs go, for one test.
struct Untitled(tempfile::TempDir);

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().map(Result::unwrap) {
        let to = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &to);
        } else {
            std::fs::copy(e.path(), to).unwrap();
        }
    }
}

impl Untitled {
    fn new() -> Untitled {
        let dir = tempfile::tempdir().unwrap();
        vizdaw_ffi::media::set_scratch_dir(Some(dir.path().to_path_buf()));
        Untitled(dir)
    }

    /// The song folder in it, whose VizDAW is gone.
    fn crashed(&self, x: Song) -> PathBuf {
        let root = x.root();
        simulate_crash(x.s);
        reset_host();
        let mut c = common::quick_exit().spawn().unwrap();
        c.wait().unwrap();
        let prefix = vizdaw_ffi::media::OWNER_PREFIX;
        let owner = std::fs::read_dir(&root)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .find(|n| n.starts_with(prefix))
            .unwrap();
        let place = vizdaw_ffi::media::this_machine();
        let dead = format!("{prefix}{}-1@{place}", c.id());
        std::fs::rename(root.join(owner), root.join(dead)).unwrap();
        // The writer lives on in this test with its file open, and Windows
        // moves no folder with an open file in it. So the song is a copy.
        let crashed = self.0.path().join("crashed");
        let copy = crashed.join(root.file_name().unwrap());
        copy_tree(&root, &copy);
        vizdaw_ffi::media::set_scratch_dir(Some(crashed));
        copy
    }
}

impl Drop for Untitled {
    fn drop(&mut self) {
        vizdaw_ffi::media::set_scratch_dir(None);
        set_autosave_interval_ms(120_000);
    }
}

#[test]
fn a_never_saved_song_recovers_its_loops() {
    let _g = serial();
    let place = Untitled::new();
    set_autosave_interval_ms(10);
    let x = song();
    let slot = x.slot;
    x.record(One, 300);
    x.wait_layers(One, 1);
    let auto = x.root().join("Autosave");
    let named = |auto: &Path| {
        let files = std::fs::read_dir(auto).into_iter().flatten().flatten();
        let mut texts = files.map(|e| std::fs::read_to_string(e.path()).unwrap_or_default());
        texts.any(|t| t.contains("Media/Loops/Loop 1.caf"))
    };
    x.until("an autosave with it", |_| named(&auto));
    // One is still being recorded when it crashes.
    x.press(Press::Loop(Two));
    x.wait_state(Two, LoopState::Recording);
    let root = x.root();
    x.until("a file", |_| on_disk(&root).len() == 2);
    x.run(300);
    let root = place.crashed(x);
    // Looked at here: the writer lives on in this test, and closes the file
    // properly once it finds that it was moved.
    let file = CafReader::open(&root.join("Media/Loops/Loop 2.caf")).unwrap();
    assert!(!file.info().size_known);
    drop(file);
    let into = place.0.path().join("Recovered");
    let row = rescue_untitled(root.parent().unwrap(), &into).unwrap();
    assert_eq!(row.songs.len(), 1, "{}", row.line);
    let y = open(Path::new(&row.songs[0]), slot);
    assert_eq!(y.layers(One), (1, 1));
    y.until("the loop", |y| {
        y.heard(One) == (1, 1) || y.s.looper_now(slot).unwrap().missing == [false; 2]
    });
    let left = y.s.recovered_files().unwrap();
    assert_eq!(left.len(), 1, "{left:?}");
    assert_eq!(left[0].path, "Media/Loops/Loop 2.caf");
    assert!(left[0].readable && left[0].frames > 0, "{left:?}");
    // It comes back as a region that plays.
    y.s.recover_recordings(true).unwrap();
    let rows = y.s.media().unwrap();
    let back = rows.iter().find(|m| m.path == left[0].path).unwrap();
    assert_eq!((back.offline, back.uses), (None, 1));
    y.s.close().unwrap();
}

#[test]
fn rescue_moves_media_loops() {
    let _g = serial();
    let place = Untitled::new();
    set_autosave_interval_ms(3_600_000);
    let x = song();
    x.record(One, 300);
    x.wait_layers(One, 1);
    let root = place.crashed(x);
    let into = place.0.path().join("Recovered");
    let row = rescue_untitled(root.parent().unwrap(), &into).unwrap();
    assert_eq!(row.songs, [""; 0], "it had no autosave");
    let to = PathBuf::from(row.folder.unwrap());
    let moved = CafReader::open(&to.join("Loop 1.caf")).unwrap();
    assert!(moved.info().frames > 0);
    assert!(!root.exists());
}

#[test]
fn a_crash_before_the_next_save_leaves_the_loop_to_recovery() {
    let _g = serial();
    let x = song();
    let pkg = x.save_as("P");
    x.record(One, 300);
    x.wait_layers(One, 1);
    simulate_crash(x.s);
    reset_host();
    assert!(!json(&pkg).contains("Media/Loops"));
    let y = open(&pkg, x.slot);
    let left = y.s.recovered_files().unwrap();
    assert_eq!(left.len(), 1);
    assert!(left[0].size_known);
    y.s.save().unwrap();
    assert_eq!(on_disk(&pkg), ["Loop 1.caf"], "a save does not trash it");
    y.s.close().unwrap();
}

/// One song with loops, a preset on an insert, and a pattern on a track that
/// is hidden and locked, all made after the last save: what an autosave had
/// comes back equal, and the loops are heard again.
#[test]
fn a_song_with_everything_in_it_recovers_as_it_was() {
    let _g = serial();
    let x = song();
    let pkg = x.save_as("P");
    let s = &x.s;
    let int = |name: &str, v: u64| ControlArg {
        name: name.into(),
        value: ControlValue::Int { value: v as i64 },
    };
    let text = |name: &str, v: &str| ControlArg {
        name: name.into(),
        value: ControlValue::Text { value: v.into() },
    };
    let (seq, mic) = track(&x);

    x.record(One, 700);
    x.wait_layers(One, 1);
    x.overdub(One, 200);
    x.wait_layers(One, 2);
    x.record(Two, 300);
    x.wait_layers(Two, 1);
    x.level(Two, -4.5);

    // The preset: its settings are the song's, and not the plug-in's first.
    let strips = s.mixer().unwrap().strips;
    let strip = strips.iter().find(|r| r.inserts.is_empty()).unwrap().id;
    let compressor = PluginRefRow {
        format: PluginFormatTag::Builtin,
        id: "compressor".into(),
        name: "Compressor".into(),
        vendor: "VizDAW".into(),
        version: "1".into(),
    };
    s.add_insert(strip, None, compressor).unwrap();
    let strips = s.mixer().unwrap().strips;
    let strip = strips.iter().find(|r| r.id == strip).unwrap();
    let effect = strip.inserts[0].id;
    let live = |s: &Session| {
        let slots = s.plugin_slots().unwrap();
        slots
            .iter()
            .any(|r| r.id == effect && r.status == SlotStatus::Live)
    };
    x.until("the effect", |x| live(&x.s));
    let sound = |s: &Session| -> Vec<(u64, f64)> {
        let rows = s.params(effect).unwrap();
        // Not its meter.
        let set = rows.iter().filter(|r| !r.read_only);
        set.map(|r| (r.id, r.value)).collect()
    };
    let first = sound(s);
    let work = s.preset_load(effect, "Drum Smash".into(), None, None);
    s.preset_finish(work.unwrap().run()).unwrap();
    x.until("the preset", |x| sound(&x.s) != first);
    let preset = sound(s);

    s.new_track(seq, TrackKindRow::Instrument, None).unwrap();
    let lanes = s.lanes(seq).unwrap();
    let beat = lanes.iter().find(|l| l.id != mic).unwrap().id;
    let four = 4 * core_engine::fixtures::Q as u64;
    let args = vec![
        int("track", beat),
        int("tick", 0),
        int("length", four),
        text("name", "Beat"),
    ];
    s.run_translated("pattern.create".into(), args).unwrap();
    let region = s.lane_events(seq, beat).unwrap().events[0].id;
    let row = s.pattern_read(region).unwrap().rows[0].id;
    let args = vec![
        int("region", region),
        int("row", row),
        text("steps", "100 . . 64 . . 90 . 100 . . 64 . . 90 ."),
    ];
    s.run_translated("pattern.set_steps".into(), args).unwrap();
    for edit in [
        LaneEdit::SetHidden {
            seq,
            lanes: vec![beat],
            hidden: true,
        },
        LaneEdit::SetLocked {
            seq,
            lanes: vec![beat],
            locked: true,
        },
    ] {
        s.edit(EditCommand::Lane { edit }, None).unwrap();
    }

    // Autosaved as it is now.
    let was = || core_model::file::from_json(&x.s.debug_document_json()).unwrap();
    set_autosave_interval_ms(10);
    x.until("an autosave of all of it", |_| {
        last_autosave(&pkg).is_some_and(|p| {
            core_model::file::from_json(&std::fs::read_to_string(p).unwrap())
                .is_ok_and(|d| d == was())
        })
    });
    set_autosave_interval_ms(120_000);
    let was = was();
    let slot = x.slot;
    let Song { s, dir, .. } = x;
    simulate_crash(s);
    reset_host();

    let path = pkg.display().to_string();
    let autosave = recovery_check(path.clone()).unwrap().autosave;
    assert!(autosave.is_some());
    let options = OpenOptions {
        plugins_off: false,
        autosave,
    };
    let s = Session::open_with(path, options).unwrap();
    let y = Song { s, slot, dir };
    let now = core_model::file::from_json(&y.s.debug_document_json()).unwrap();
    assert_eq!(now, was);
    let l = now.lane(SeqId(seq), LaneId(beat)).unwrap();
    assert!(l.hidden && l.locked);
    let take = l.active().unwrap();
    assert!(take.events.values().any(|e| e.pattern().is_some()));
    assert_eq!((y.layers(One), y.layers(Two)), ((2, 2), (1, 1)));
    // Playing has the engine take the song.
    y.s.play(seq).unwrap();
    y.until("the loops", |y| {
        y.heard(One) == (2, 2) && y.heard(Two) == (1, 1)
    });
    assert_eq!(y.s.looper_now(slot).unwrap().missing, [false; 2]);
    y.until("the effect", |y| live(&y.s));
    assert_eq!(sound(&y.s), preset);
    assert!(y.s.recovered_files().unwrap().is_empty());
    y.s.close().unwrap();
}

const FILE: &str = "Media/Loops/Loop 1.caf";

/// The files the song offers to bring back.
fn offered(x: &Song) -> Vec<String> {
    x.s.recovered_recordings().unwrap()
}

/// Loop 1, saved, cleared and saved again, while an autosave names it.
fn cleared_and_saved() -> (Song, PathBuf) {
    let x = song();
    let pkg = x.save_as("P");
    x.record(One, 300);
    x.wait_layers(One, 1);
    autosaved(&x.s, &pkg, FILE);
    x.press(Press::Clear(One));
    x.wait_layers(One, 0);
    x.s.save().unwrap();
    (x, pkg)
}

#[test]
fn a_loop_cleared_and_saved_is_not_offered_though_an_autosave_names_it() {
    let _g = serial();
    let _place = Untitled::new();
    let (x, pkg) = cleared_and_saved();
    x.s.close().unwrap();
    assert_eq!(on_disk(&pkg), ["Loop 1.caf"], "the autosave needs it");
    let y = open(&pkg, x.slot);
    assert_eq!(offered(&y), [""; 0]);
    // It is let go of no sooner for that.
    autosave_ten_times(&y.s, &pkg, y.s.snapshot().unwrap().sequences[0].id);
    y.s.save().unwrap();
    assert_eq!(on_disk(&pkg), ["Loop 1.caf"]);
    y.s.close().unwrap();
}

/// Nothing on the disk but the list says that the loop came back.
#[test]
fn a_loop_brought_back_after_the_save_is_offered() {
    let _g = serial();
    let _place = Untitled::new();
    for (closed, saved_with_it) in [(false, false), (true, false), (false, true)] {
        let (x, pkg) = cleared_and_saved();
        if saved_with_it {
            x.s.undo().unwrap();
            x.s.save().unwrap();
            x.s.redo().unwrap();
            assert_eq!(x.layers(One), (0, 0));
            x.s.save().unwrap();
        }
        x.s.undo().unwrap();
        assert_eq!(x.layers(One), (1, 1));
        if closed {
            // Don't Save. The save may still owe one for the loop's end.
            x.s.cancel_save_after_pass().unwrap();
            x.s.close().unwrap();
        } else {
            simulate_crash(x.s);
        }
        reset_host();
        let to = pkg.with_file_name("Elsewhere.vizdaw");
        std::fs::rename(&pkg, &to).unwrap();
        let y = open(&to, x.slot);
        assert_eq!(
            offered(&y),
            [FILE],
            "closed: {closed}, once saved: {saved_with_it}"
        );
        y.s.close().unwrap();
        reset_host();
    }
}

#[test]
fn an_autosaved_loop_is_offered_however_the_song_was_left() {
    let _g = serial();
    let _place = Untitled::new();
    for left in Left::ALL {
        for cleared in [false, true] {
            let x = song();
            let pkg = x.save_as("P");
            x.record(One, 300);
            x.wait_layers(One, 1);
            autosaved(&x.s, &pkg, FILE);
            if cleared {
                // Not saved after that.
                x.press(Press::Clear(One));
                x.wait_layers(One, 0);
            }
            let slot = x.slot;
            let at = leave(x.s, &pkg, left);
            let y = open(&at, slot);
            assert_eq!(offered(&y), [FILE], "{left:?}, cleared: {cleared}");
            autosave_ten_times(&y.s, &at, y.s.snapshot().unwrap().sequences[0].id);
            y.s.save().unwrap();
            assert_eq!(on_disk(&at), ["Loop 1.caf"], "{left:?}");
            y.s.close().unwrap();
            let y = open(&at, slot);
            assert_eq!(offered(&y), [FILE], "until it is answered");
            y.s.close().unwrap();
            reset_host();
        }
    }
}

/// Without the list the files themselves have to show it.
#[test]
fn a_loop_is_offered_when_it_is_not_certain_that_it_was_cleared() {
    let _g = serial();
    let _place = Untitled::new();
    // An autosave that cannot be read may say anything.
    let (x, pkg) = cleared_and_saved();
    x.s.close().unwrap();
    std::fs::write(pkg.join("Autosave/project-1.json"), "{").unwrap();
    let y = open(&pkg, x.slot);
    assert_eq!(offered(&y), [FILE]);
    y.s.close().unwrap();
    reset_host();
    // The list was left behind.
    let x = song();
    let pkg = x.save_as("P");
    x.record(One, 300);
    x.wait_layers(One, 1);
    autosaved(&x.s, &pkg, FILE);
    simulate_crash(x.s);
    reset_host();
    std::fs::remove_file(pkg.join("recordings.json")).unwrap();
    let y = open(&pkg, x.slot);
    assert_eq!(offered(&y), [FILE]);
    y.s.close().unwrap();
}

/// "Move to Trash" leaves an autosave whole.
#[test]
fn a_loop_that_an_autosave_names_stays_when_it_is_declined() {
    let _g = serial();
    let _place = Untitled::new();
    let x = song();
    let pkg = x.save_as("P");
    x.record(One, 300);
    x.wait_layers(One, 1);
    autosaved(&x.s, &pkg, FILE);
    simulate_crash(x.s);
    reset_host();
    let y = open(&pkg, x.slot);
    y.s.recover_recordings(false).unwrap();
    assert_eq!(offered(&y), [""; 0]);
    assert_eq!(on_disk(&pkg), ["Loop 1.caf"]);
    y.s.close().unwrap();
}

/// The autosave is opened: the loop is the song's again, and no recording.
#[test]
fn a_loop_from_a_restored_autosave_is_cleared_for_good() {
    let _g = serial();
    let _place = Untitled::new();
    let x = song();
    let pkg = x.save_as("P");
    x.record(One, 300);
    x.wait_layers(One, 1);
    autosaved(&x.s, &pkg, FILE);
    simulate_crash(x.s);
    reset_host();
    let newest = core_model::file::list_autosaves(&pkg).unwrap().remove(0);
    let options = vizdaw_ffi::session::OpenOptions {
        plugins_off: false,
        autosave: Some(newest.display().to_string()),
    };
    let s = Session::open_with(pkg.display().to_string(), options).unwrap();
    let dir = tempfile::tempdir().unwrap();
    s.debug_set_trash_dir(Some(dir.path().join("Trash").display().to_string()));
    let y = Song {
        s,
        slot: x.slot,
        dir,
    };
    assert_eq!((y.layers(One), offered(&y)), ((1, 1), vec![]));
    y.s.save().unwrap();
    y.press(Press::Clear(One));
    y.wait_layers(One, 0);
    y.s.save().unwrap();
    y.s.close().unwrap();
    let z = open(&pkg, x.slot);
    assert_eq!(offered(&z), [""; 0]);
    z.s.close().unwrap();
}

/// What `pkg` holds, without its autosaves.
fn files_of(pkg: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    let mut dirs = vec![pkg.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for e in std::fs::read_dir(dir).unwrap() {
            let path = e.unwrap().path();
            if !path.is_dir() {
                found.push((path.clone(), std::fs::read(&path).unwrap()));
            } else if !path.ends_with("Autosave") {
                dirs.push(path);
            }
        }
    }
    found.sort();
    found
}

#[test]
fn an_autosave_of_a_song_without_loops_writes_nothing_else() {
    let _g = serial();
    let _place = Untitled::new();
    let x = song();
    let pkg = x.save_as("P");
    x.level(One, -6.0);
    // The first one writes the looper's plug-in state too.
    autosaved(&x.s, &pkg, "");
    assert!(!pkg.join("recordings.json").exists());
    let before = files_of(&pkg);
    another_sequence(&x);
    autosaved(&x.s, &pkg, "\"Other\"");
    assert!(files_of(&pkg) == before, "only the autosave is new");
    x.s.close().unwrap();
}

/// Neither the song nor the autosave names it: only a Redo has it.
#[test]
fn a_loop_that_only_the_history_knows_is_listed_at_an_autosave() {
    let _g = serial();
    let _place = Untitled::new();
    let x = song();
    let pkg = x.save_as("P");
    // The song is unsaved without the loop too.
    x.level(One, -6.0);
    x.record(One, 300);
    x.wait_layers(One, 1);
    x.s.undo().unwrap();
    x.wait_layers(One, 0);
    let list = pkg.join("recordings.json");
    let names = |p: &Path| std::fs::read_to_string(p).is_ok_and(|s| s.contains(FILE));
    assert!(!names(&list));
    autosaved(&x.s, &pkg, "");
    assert!(names(&list));
    simulate_crash(x.s);
    reset_host();
    let y = open(&pkg, x.slot);
    assert_eq!(offered(&y), [FILE]);
    y.s.close().unwrap();
}

#[test]
fn a_clear_that_is_not_saved_leaves_the_loop() {
    let _g = serial();
    let x = song();
    let pkg = x.save_as("P");
    x.record(One, 300);
    x.wait_layers(One, 1);
    x.s.save().unwrap();
    x.press(Press::Clear(One));
    x.wait_layers(One, 0);
    assert!(x.s.has_unsaved_changes().unwrap());
    // Don't Save.
    x.s.cancel_save_after_pass().unwrap();
    x.s.close().unwrap();
    assert_eq!(on_disk(&pkg), ["Loop 1.caf"]);
    let y = open(&pkg, x.slot);
    assert_eq!((y.layers(One), offered(&y)), ((1, 1), vec![]));
    y.s.play(y.s.snapshot().unwrap().sequences[0].id).unwrap();
    y.play(One);
    assert_eq!(y.heard(One), (1, 1));
    assert_eq!(y.s.looper_now(y.slot).unwrap().missing, [false; 2]);
    y.s.close().unwrap();
}

/// The region wants the project's format and the loop its own.
#[test]
fn a_file_of_a_region_and_a_loop_survives_another_format() {
    let _g = serial();
    let x = song();
    let pkg = x.save_as("P");
    x.record(One, 300);
    x.wait_layers(One, 1);
    let snapshot = x.s.snapshot().unwrap();
    let (seq, media) = (snapshot.sequences[0].id, x.s.media().unwrap()[0].id);
    let fade = vizdaw_ffi::events::FadeRow {
        length: 0,
        shape: vizdaw_ffi::events::FadeShapeRow::Linear,
    };
    let edit = vizdaw_ffi::edit::AudioEdit::Insert {
        seq,
        lane: x.s.lanes(seq).unwrap()[0].id,
        tick: 0,
        media,
        source_offset: 0,
        length: 4_800,
        gain_db: 0.0,
        fade_in: fade,
        fade_out: fade,
    };
    x.s.edit(EditCommand::Audio { edit }, None).unwrap();
    assert_eq!(x.s.media().unwrap()[0].uses, 2);
    let mut format = x.s.project_info().unwrap().format;
    format.sample_rate = 44_100;
    x.s.set_project_format(format).unwrap();
    x.until("the new format", |x| {
        x.s.project_info().unwrap().format == format
    });
    x.s.save().unwrap();
    x.s.close().unwrap();
    let y = open(&pkg, x.slot);
    assert_eq!(y.s.project_info().unwrap().format, format);
    let rows = y.s.media().unwrap();
    assert!(rows.iter().all(|r| r.offline.is_none()), "{rows:?}");
    assert_eq!(rows.iter().map(|r| r.uses).sum::<u32>(), 2);
    y.s.play(seq).unwrap();
    y.play(One);
    assert_eq!(y.s.looper_now(y.slot).unwrap().missing, [false; 2]);
    y.s.close().unwrap();
}

// ---- Closing, removing, other songs, bypass ----

#[test]
fn removing_the_looper_while_recording_keeps_a_layer() {
    let _g = serial();
    let x = song();
    x.press(Press::Loop(One));
    x.wait_state(One, LoopState::Recording);
    x.run(400);
    x.s.remove_insert(x.slot).unwrap();
    assert!(x.s.looper_now(x.slot).is_none());
    x.run(100);
    x.s.undo().unwrap();
    assert_eq!(x.layers(One), (1, 1), "the looper is back with it");
    x.until("the loop", |x| x.heard(One) == (1, 1));
    assert_eq!(x.s.looper_now(x.slot).unwrap().missing, [false; 2]);
    // Not once more.
    x.s.undo().unwrap();
    assert_eq!(x.layers(One), (0, 0));
    x.s.close().unwrap();
}

#[test]
fn closing_while_recording_keeps_a_layer() {
    let _g = serial();
    let x = song();
    let pkg = x.save_as("P");
    x.record(One, 300);
    x.wait_layers(One, 1);
    x.s.save().unwrap();
    x.press(Press::Loop(Two));
    x.wait_state(Two, LoopState::Recording);
    x.run(400);
    assert!(x.s.has_unsaved_changes().unwrap());
    // Without a save: the next open offers it.
    x.s.close().unwrap();
    assert_eq!(on_disk(&pkg), ["Loop 1.caf", "Loop 2.caf"]);
    let y = open(&pkg, x.slot);
    assert_eq!((y.layers(One), y.layers(Two)), ((1, 1), (0, 0)));
    let left = y.s.recovered_files().unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].path, "Media/Loops/Loop 2.caf");
    assert!(left[0].size_known && left[0].frames > 10_000);
    // With one: it is in the song.
    y.press(Press::Loop(Two));
    y.wait_state(Two, LoopState::Recording);
    y.run(400);
    y.s.save().unwrap();
    y.s.close().unwrap();
    let z = open(&pkg, x.slot);
    assert_eq!(z.layers(Two), (1, 1));
    z.s.close().unwrap();
}

#[test]
fn closing_a_song_that_was_never_saved_puts_its_loops_in_the_trash() {
    let _g = serial();
    let x = song();
    x.record(One, 300);
    x.wait_layers(One, 1);
    let root = x.root();
    x.press(Press::Loop(Two));
    x.wait_state(Two, LoopState::Recording);
    x.run(300);
    x.s.close().unwrap();
    assert_eq!(trashed(&x), ["Loop 1.caf", "Loop 2.caf"]);
    assert!(!root.exists());
}

#[test]
fn two_songs_open_do_not_share_loops() {
    let _g = serial();
    let (x, y) = (song(), song());
    let (a, b) = (x.save_as("P"), y.save_as("Q"));
    x.record(One, 300);
    x.wait_layers(One, 1);
    x.s.looper_press(x.slot, Press::Stop, 0).unwrap();
    x.wait_state(One, LoopState::Stopped);
    // The same slot number, in the other song.
    assert_eq!(x.slot, y.slot);
    let seq = y.s.snapshot().unwrap().sequences[0].id;
    y.s.play(seq).unwrap();
    y.run(100);
    y.record(Two, 300);
    y.wait_layers(Two, 1);
    x.run(100);
    assert_eq!((x.layers(One), x.layers(Two)), ((1, 1), (0, 0)));
    assert_eq!((y.layers(One), y.layers(Two)), ((0, 0), (1, 1)));
    assert_eq!(on_disk(&a), ["Loop 1.caf"]);
    assert_eq!(on_disk(&b), ["Loop 2.caf"]);
    x.s.close().unwrap();
    y.s.close().unwrap();
}

#[test]
fn another_song_taking_the_engine_and_back_keeps_them() {
    let _g = serial();
    let (x, y) = (song(), song());
    let seq = |x: &Song| x.s.snapshot().unwrap().sequences[0].id;
    x.record(One, 300);
    x.wait_layers(One, 1);
    x.press(Press::Loop(Two));
    x.wait_state(Two, LoopState::Recording);
    x.run(400);
    y.s.play(seq(&y)).unwrap();
    y.run(50);
    x.wait_layers(Two, 1);
    assert_eq!(x.layers(One), (1, 1));
    y.s.stop().unwrap();
    y.run(100);
    x.s.play(seq(&x)).unwrap();
    x.until("both", |x| (x.heard(One), x.heard(Two)) == ((1, 1), (1, 1)));
    assert_eq!(x.s.looper_now(x.slot).unwrap().missing, [false; 2]);
    // The song's step order is the order they were played in.
    x.s.undo().unwrap();
    assert_eq!((x.layers(One), x.layers(Two)), ((1, 1), (0, 0)));
    x.s.close().unwrap();
    y.s.close().unwrap();
}

/// What lets go of a looper's engine before the next press.
#[derive(Debug, Clone, Copy, PartialEq)]
enum LetGo {
    SongPlayed,
    LooperUsed,
    ProjectRate,
    DeviceChanged,
}

#[test]
fn the_first_press_counts_after_the_engine_was_let_go() {
    let _g = serial();
    for how in [
        LetGo::SongPlayed,
        LetGo::LooperUsed,
        LetGo::ProjectRate,
        LetGo::DeviceChanged,
    ] {
        for id in [One, Two] {
            let (x, y) = (song(), song());
            x.record(One, 300);
            x.wait_layers(One, 1);
            let_go(&x, &y, how);
            assert_eq!(x.layers(One), (1, 1));
            // Loop 1 goes on when only the device was opened again.
            let stopped = how != LetGo::DeviceChanged;
            if stopped {
                assert_eq!(x.state(One), LoopState::Stopped, "{how:?}: nothing sounds");
            }
            x.press(Press::Loop(id));
            let start = Instant::now();
            x.until("the press", |x| {
                assert!(start.elapsed().as_secs() < 5, "{how:?} {id:?}: dropped");
                x.state(id)
                    == match id {
                        One if stopped => LoopState::Playing,
                        One => LoopState::Overdubbing,
                        Two => LoopState::Recording,
                    }
            });
            if stopped && id == One {
                x.run(100);
                assert_eq!(x.state(One), LoopState::Playing, "{how:?}: no overdub");
            }
            x.s.close().unwrap();
            y.s.close().unwrap();
            reset_host();
        }
    }
}

/// The effect in the opened engine starts with the next `idle`, or with the
/// press.
#[test]
fn a_press_right_after_the_device_was_opened_again_counts() {
    let _g = serial();
    for (id, ms) in [(One, 0), (Two, 0), (One, 20), (Two, 20)] {
        let x = song();
        x.record(One, 300);
        x.wait_layers(One, 1);
        x.open_device_again();
        std::thread::sleep(Duration::from_millis(ms));
        x.press(Press::Loop(id));
        let start = Instant::now();
        x.until("the press", |x| {
            assert!(start.elapsed().as_secs() < 5, "{id:?}, {ms} ms: dropped");
            x.state(id)
                == match id {
                    One => LoopState::Overdubbing,
                    Two => LoopState::Recording,
                }
        });
        x.s.close().unwrap();
        reset_host();
    }
}

/// Both loops play, `unit` long, when another song takes the engine.
fn both_stopped_by_another_song(unit: LoopUnit, how: LetGo) -> (Song, Song) {
    let (x, y) = (song(), song());
    for id in [One, Two] {
        if unit == LoopUnit::Bars {
            x.edit(LooperCmd::Set {
                slot: PluginInstanceId(x.slot),
                loop_: at(id) as u8,
                change: LoopChange::Length { unit, count: 1 },
            });
            // It ends by itself.
            x.press(Press::Loop(id));
            x.wait_state(id, LoopState::Playing);
        } else {
            x.record(id, 1_000);
        }
        x.wait_layers(id, 1);
    }
    x.until("the middle", |x| (0.4..0.6).contains(&x.position(One)));
    let_go(&x, &y, how);
    for id in [One, Two] {
        assert_eq!(x.state(id), LoopState::Stopped);
    }
    (x, y)
}

#[test]
fn a_loop_that_another_song_stopped_plays_from_the_top() {
    let _g = serial();
    for (unit, id, how) in [
        (LoopUnit::Free, One, LetGo::SongPlayed),
        (LoopUnit::Free, Two, LetGo::LooperUsed),
        (LoopUnit::Bars, One, LetGo::LooperUsed),
        (LoopUnit::Bars, Two, LetGo::SongPlayed),
    ] {
        let what = format!("{unit:?} {id:?}");
        let (x, y) = both_stopped_by_another_song(unit, how);
        let other = if id == One { Two } else { One };
        let view = |x: &Song, id| x.s.looper_now(x.slot).unwrap().view.loops[at(id)];
        x.press(Press::Loop(id));
        x.until("the press", |x| {
            let now = view(x, id);
            assert_ne!(now.state, LoopState::Overdubbing, "{what}");
            assert_eq!(view(x, other).state, LoopState::Stopped, "{what}");
            now.state == LoopState::Playing
        });
        let now = view(&x, id);
        assert!(now.position < 0.3, "{what}: {now:?}");
        if unit == LoopUnit::Bars {
            let beats = now.offset_beats;
            assert!((beats - beats.round()).abs() < 0.01, "{what}: {now:?}");
        }
        x.run(400);
        assert_eq!(view(&x, id).state, LoopState::Playing, "{what}");
        assert_eq!(view(&x, other).state, LoopState::Stopped, "{what}");
        assert!(view(&x, other).on, "{what}: the song's Play starts it");
        // The next press is an overdub.
        x.press(Press::Loop(id));
        x.wait_state(id, LoopState::Overdubbing);
        x.run(200);
        x.press(Press::Loop(id));
        x.wait_state(id, LoopState::Playing);
        x.s.play(x.s.snapshot().unwrap().sequences[0].id).unwrap();
        x.wait_state(other, LoopState::Playing);
        assert_eq!(x.state(id), LoopState::Playing, "{what}");
        x.s.close().unwrap();
        y.s.close().unwrap();
        reset_host();
    }
}

/// With Song decides, whether or not the song played when it was cut off.
#[test]
fn play_starts_the_loops_that_another_song_stopped() {
    let _g = serial();
    for (played, with_song) in [(false, true), (true, true), (true, false)] {
        let (x, y) = (song(), song());
        let seq = x.s.snapshot().unwrap().sequences[0].id;
        x.record(One, 400);
        x.wait_layers(One, 1);
        x.edit(LooperCmd::SetOptions {
            slot: PluginInstanceId(x.slot),
            take_turns: false,
            stop_at: LoopStopAt::Now,
            with_song,
        });
        if played {
            x.s.play(seq).unwrap();
            x.run(200);
            assert_eq!(x.state(One), LoopState::Playing);
        }
        let_go(&x, &y, LetGo::SongPlayed);
        assert_eq!(x.state(One), LoopState::Stopped);
        x.s.play(seq).unwrap();
        let want = if with_song {
            LoopState::Playing
        } else {
            LoopState::Stopped
        };
        x.run(300);
        assert_eq!(x.state(One), want, "played {played}, with song {with_song}");
        assert!(x.s.looper_now(x.slot).unwrap().view.loops[0].on);
        x.s.close().unwrap();
        y.s.close().unwrap();
        reset_host();
    }
}

fn let_go(x: &Song, y: &Song, how: LetGo) {
    let seq = y.s.snapshot().unwrap().sequences[0].id;
    match how {
        LetGo::SongPlayed => {
            y.s.play(seq).unwrap();
            y.run(100);
            y.s.stop().unwrap();
        }
        LetGo::LooperUsed => {
            y.record(One, 300);
            y.wait_layers(One, 1);
            y.press(Press::Stop);
            y.wait_state(One, LoopState::Stopped);
        }
        LetGo::ProjectRate => {
            let mut format = x.s.project_info().unwrap().format;
            format.sample_rate = 44_100;
            x.s.set_project_format(format).unwrap();
            x.until("the new format", |x| {
                x.s.project_info().unwrap().format == format
            });
        }
        LetGo::DeviceChanged => {
            x.open_device_again();
        }
    }
    x.run(50);
}

#[test]
fn a_press_that_no_block_takes_is_refused() {
    let _g = serial();
    let (x, y) = (song(), song());
    x.record(One, 300);
    x.wait_layers(One, 1);
    let_go(&x, &y, LetGo::SongPlayed);
    let stalled = Stalled::new();
    let start = Instant::now();
    let e = x.s.looper_press(x.slot, Press::Loop(Two), 0).unwrap_err();
    assert_eq!(e.to_string(), "The looper is not ready yet.");
    assert!(start.elapsed() < Duration::from_secs(2));
    drop(stalled);
    // It starts nothing later either.
    x.run(300);
    assert_eq!(x.state(Two), LoopState::Empty);
    x.press(Press::Loop(Two));
    x.wait_state(Two, LoopState::Recording);
    x.s.close().unwrap();
    y.s.close().unwrap();
}

#[test]
fn a_loop_cleared_while_another_song_plays_is_empty() {
    let _g = serial();
    let (x, y) = (song(), song());
    x.record(One, 300);
    x.wait_layers(One, 1);
    y.s.play(y.s.snapshot().unwrap().sequences[0].id).unwrap();
    y.run(100);
    let now = || x.s.looper_now(x.slot).unwrap().view.loops[0];
    assert_eq!((now().state, now().layers), (LoopState::Stopped, 1));
    x.press(Press::Clear(One));
    assert_eq!(x.layers(One), (0, 0));
    assert_eq!((now().state, now().layers), (LoopState::Empty, 0));
    x.s.close().unwrap();
    y.s.close().unwrap();
}

/// Without a Save or an Undo in it such a dropout is survived.
#[test]
fn a_save_or_an_undo_in_a_short_dropout_does_not_end_a_take() {
    let _g = serial();
    for undo in [false, true] {
        let x = song();
        x.save_as("P");
        x.level(Two, -6.0);
        x.press(Press::Loop(One));
        x.wait_state(One, LoopState::Recording);
        x.run(300);
        let stalled = Stalled::new();
        x.run(300);
        if undo {
            x.s.undo().unwrap();
        } else {
            x.s.save().unwrap();
        }
        x.run(50);
        drop(stalled);
        x.run(300);
        assert_eq!(x.state(One), LoopState::Recording, "undo: {undo}");
        assert_eq!(x.layers(One), (0, 0));
        x.press(Press::Loop(One));
        x.wait_state(One, LoopState::Playing);
        x.wait_layers(One, 1);
        let row = x.set().loops[0].clone();
        assert!(row.frames_exact / row.rate > 0.5, "it goes on");
        x.s.close().unwrap();
        reset_host();
    }
}

#[test]
fn a_clear_in_a_long_bypass_comes_after_the_take_it_ends() {
    let _g = serial();
    let x = song();
    x.record(One, 500);
    x.wait_layers(One, 1);
    x.round_begins(One);
    x.press(Press::Loop(One));
    x.wait_state(One, LoopState::Overdubbing);
    x.run(300);
    x.s.set_bypass(x.slot, true).unwrap();
    x.run(1_500);
    x.press(Press::Clear(One));
    // Longer than anything waits for a file.
    x.run(2_500);
    x.s.set_bypass(x.slot, false).unwrap();
    x.wait_state(One, LoopState::Empty);
    x.until("the clear", |x| x.layers(One) == (0, 0));
    x.run(2_000);
    assert_eq!(x.layers(One), (0, 0), "the take does not come back alone");
    assert_eq!(x.heard(One), (0, 0));
    // The bypass that ended is the step after it.
    x.s.undo().unwrap();
    x.s.undo().unwrap();
    assert_eq!(x.layers(One), (2, 2), "one Undo brings back everything");
    x.s.set_bypass(x.slot, false).unwrap();
    x.until("the loop", |x| x.heard(One) == (2, 2));
    x.s.close().unwrap();
}

// ---- The panel's row ----

#[test]
fn the_row_says_what_the_panel_shows() {
    let _g = serial();
    let x = song();
    let row = |x: &Song| x.s.looper(x.slot).unwrap();
    let (r, _, peaks) = row(&x);
    assert_eq!((r.loops[0].layers, r.loops[0].beats_per_bar), (0, 4));
    assert_eq!((r.bpm, r.sample_rate), (120.0, 0.0), "no engine yet");
    assert!(peaks.iter().all(Vec::is_empty));
    x.record(One, 700);
    x.wait_layers(One, 1);
    // Later than the edge of the round, which belongs to its end too.
    x.until("a place", |x| (0.05..0.15).contains(&x.position(One)));
    x.overdub(One, 200);
    x.wait_layers(One, 2);
    x.until("the shapes", |x| row(x).2[0].len() == 2);
    let (r, view, peaks) = row(&x);
    assert_eq!((r.loops[0].layers, r.loops[0].shown), (2, 2));
    assert!(r.sample_rate > 0.0 && view.loops[0].frames > 0);
    let frames = view.loops[0].frames as usize;
    let whole = 72 * (frames - JOIN) / frames;
    let all_round = peaks[0][0].iter().take(whole).all(|p| *p > 0.1);
    assert!(all_round, "sound all round");
    assert_whole(&sounds(&x, &x.root())[0]);
    // The overdub ended in the first half of the round: its file is shorter
    // than the loop, and the rest of the ring is silent.
    assert!(peaks[0][1].iter().any(|p| *p > 0.1));
    assert!(peaks[0][1][44..64].iter().all(|p| *p == 0.0), "{peaks:?}");
    // An undone layer has no ring; the shape is worked out once.
    x.edit(LooperCmd::ShowLayers {
        slot: PluginInstanceId(x.slot),
        loop_: 0,
        shown: 1,
    });
    let again = row(&x).2;
    assert_eq!(again[0].len(), 1);
    assert!(Arc::ptr_eq(&again[0][0], &peaks[0][0]));
    x.edit(LooperCmd::ShowLayers {
        slot: PluginInstanceId(x.slot),
        loop_: 0,
        shown: 2,
    });
    // The same from the files.
    let pkg = x.save_as("P");
    x.s.close().unwrap();
    let y = open(&pkg, x.slot);
    y.until("the shapes", |y| row(y).2[0].len() == 2);
    assert_eq!(row(&y).2[0], peaks[0]);
    assert!(y.s.looper(999).is_none());
    y.s.close().unwrap();
}

/// How the rings of a layer that was loud, then silent look: whether the
/// first and the last part of the shape are loud.
#[test]
fn a_shape_is_drawn_as_the_layer_plays_forward() {
    let _g = serial();
    let x = song();
    let shape = |x: &Song, id: LoopId| x.s.looper(x.slot).unwrap().2[at(id)].first().cloned();
    let ends = |p: &[f32; 72]| {
        let loud = |part: &[f32]| part.iter().all(|p| *p > 0.1);
        let silent = |part: &[f32]| part.iter().all(|p| *p < 0.01);
        let (first, last) = (&p[4..20], &p[52..68]);
        assert!(
            loud(first) && silent(last) || silent(first) && loud(last),
            "{p:?}"
        );
        loud(first)
    };
    let seq = x.s.snapshot().unwrap().sequences[0].id;
    let lane = x.s.lanes(seq).unwrap()[0].id;
    let monitor = |monitor| {
        let edit = LaneEdit::SetMonitor { seq, lane, monitor };
        x.s.edit(EditCommand::Lane { edit }, None).unwrap();
    };
    let record = |id| {
        monitor(MonitorModeRow::Input);
        x.press(Press::Loop(id));
        x.wait_state(id, LoopState::Recording);
        x.run(500);
        monitor(MonitorModeRow::Off);
        x.run(500);
        x.press(Press::Loop(id));
        x.wait_layers(id, 1);
        x.until("its shape", |x| shape(x, id).is_some());
    };
    let set = |id, change| {
        x.edit(LooperCmd::Set {
            slot: PluginInstanceId(x.slot),
            loop_: at(id) as u8,
            change,
        });
    };
    set(One, LoopChange::Reverse(true));
    set(Two, LoopChange::Half(true));
    record(One);
    record(Two);
    let rows = x.set().loops;
    assert!(rows[0].layers[0].reversed && rows[1].layers[0].speed == 2.0);
    let shapes = [One, Two].map(|id| shape(&x, id).unwrap());
    assert!(!ends(&shapes[0]), "played forward, the tone comes last");
    assert!(ends(&shapes[1]));
    // Turned once, not at every look.
    assert!(Arc::ptr_eq(&shapes[0], &shape(&x, One).unwrap()));
    // The same from the files.
    let pkg = x.save_as("P");
    x.s.close().unwrap();
    let y = open(&pkg, x.slot);
    for (id, was) in [One, Two].into_iter().zip(&shapes) {
        y.until("the shape", |y| shape(y, id).is_some());
        assert_eq!(shape(&y, id).unwrap(), *was);
    }
    y.s.close().unwrap();
}

#[test]
fn a_strip_with_live_and_played_sound_says_so() {
    let _g = serial();
    let x = song();
    let seq = x.s.snapshot().unwrap().sequences[0].id;
    let own = |x: &Song| x.s.looper(x.slot).unwrap().0.own_strip;
    assert!(!own(&x), "only the input");
    let live = x.s.lanes(seq).unwrap()[0].id;
    let doc = x.s.new_track(seq, TrackKindRow::Audio, None);
    doc.unwrap();
    let lanes = x.s.lanes(seq).unwrap();
    let played = lanes.iter().find(|l| l.id != live).unwrap().id;
    let input = |lane, input| {
        let edit = LaneEdit::SetInput { seq, lane, input };
        x.s.edit(EditCommand::Lane { edit }, None).unwrap();
    };
    input(played, None);
    assert!(own(&x), "the input and a track");
    input(live, None);
    assert!(!own(&x), "only tracks");
    x.s.close().unwrap();
}

/// A looper added to `strip`, its loops free.
fn add_looper(x: &Song, strip: u64) -> Song {
    let looper = looper_ref();
    x.s.add_insert(strip, None, (&looper).into()).unwrap();
    let strips = x.s.mixer().unwrap().strips;
    let on = strips.iter().find(|s| s.id == strip).unwrap();
    let slot = on.inserts.last().unwrap().id;
    for loop_ in 0..2 {
        x.edit(free(slot, loop_));
    }
    second(x, slot)
}

fn named(x: &Song, name: &str) -> u64 {
    let strips = x.s.mixer().unwrap().strips;
    strips.iter().find(|s| s.name == name).unwrap().id
}

#[test]
fn the_row_lists_the_outputs() {
    use vizdaw_ffi::looper::LoopOutputRow::{self, Bus, Channel, Master};
    let _g = serial();
    let x = song();
    let voice = named(&x, "Out");
    let [a, b, c] = ["A", "B", "C"].map(|name| {
        x.s.add_bus(name.into()).unwrap();
        named(&x, name)
    });
    let on_a = add_looper(&x, a);
    x.s.set_output(b, Some(a)).unwrap();
    let list = |x: &Song| -> Vec<(LoopOutputRow, String, bool)> {
        let row = x.s.looper(x.slot).unwrap().0;
        let all = row.outputs.into_iter();
        all.map(|o| (o.to, o.title, o.allowed)).collect()
    };
    let channel = (Channel, "This channel".to_owned(), true);
    let master = (Master, "Master".to_owned(), true);
    let only = std::slice::from_ref(&channel);
    assert_eq!(list(&x), only, "on Master there is no other");
    assert_eq!(
        list(&on_a),
        [
            channel.clone(),
            master.clone(),
            (Bus(b), "B".into(), false),
            (Bus(c), "C".into(), true),
        ]
    );
    // Nothing feeds the voice's channel.
    let on_voice = add_looper(&x, voice);
    let all = [(a, "A"), (b, "B"), (c, "C")].map(|(id, n)| (Bus(id), n.to_owned(), true));
    let want: Vec<_> = [channel, master].into_iter().chain(all).collect();
    assert_eq!(list(&on_voice), want);
    x.s.close().unwrap();
}

/// A loop that is sent into a bus is played-back sound there.
#[test]
fn a_routed_loop_into_a_live_bus_says_own_strip() {
    use core_dsp::looper::LoopSource;
    use core_model::ids::StripId;
    use core_model::mixer::Output;
    let _g = serial();
    let x = song();
    let voice = named(&x, "Out");
    x.s.add_bus("B".into()).unwrap();
    let b = named(&x, "B");
    x.s.set_output(voice, Some(b)).unwrap();
    let (on_voice, on_b) = (add_looper(&x, voice), add_looper(&x, b));
    let seq = x.s.snapshot().unwrap().sequences[0].id;
    let lane = x.s.lanes(seq).unwrap()[0].id;
    let monitor = |monitor| {
        let edit = LaneEdit::SetMonitor { seq, lane, monitor };
        x.s.edit(EditCommand::Lane { edit }, None).unwrap();
    };
    let own = |x: &Song| x.s.looper(x.slot).unwrap().0.own_strip;
    let route = |to| {
        on_voice.edit(LooperCmd::Set {
            slot: PluginInstanceId(on_voice.slot),
            loop_: 0,
            change: LoopChange::Output(to),
        });
    };
    let to_b = Some(Output::Bus(StripId(b)));
    x.run(50);
    route(to_b);
    assert!(!own(&on_b), "an empty loop is no sound");
    route(None);
    on_voice.record(One, 300);
    on_voice.wait_layers(One, 1);
    assert!(!own(&on_b), "not routed");
    route(Some(Output::Master));
    assert!(!own(&on_b), "past B");
    route(to_b);
    assert!(own(&on_b));
    assert!(!own(&on_voice), "it does not come through its own channel");
    // On its own the loop is played-back sound: nothing live is heard.
    assert_eq!(x.s.debug_loop_source(on_b.slot), LoopSource::LiveAudio);
    monitor(MonitorModeRow::Off);
    assert!(!own(&on_b));
    assert_eq!(x.s.debug_loop_source(on_b.slot), LoopSource::Playback);
    let r = x.s.looper(on_b.slot).unwrap().0;
    assert_eq!((r.input, r.not_hearing), (None, false));
    monitor(MonitorModeRow::Input);
    assert!(own(&on_b));
    x.s.set_bypass(on_voice.slot, true).unwrap();
    assert!(!own(&on_b), "a bypassed looper is silent");
    x.s.set_bypass(on_voice.slot, false).unwrap();
    assert!(own(&on_b));
    // Another live track plays into B: the voice's mute silences the loop.
    let before: BTreeSet<u64> = x.s.mixer().unwrap().strips.iter().map(|s| s.id).collect();
    x.s.new_track(seq, TrackKindRow::Audio, None).unwrap();
    let strips = x.s.mixer().unwrap().strips;
    let guitar = strips.iter().find(|s| !before.contains(&s.id)).unwrap().id;
    let lanes = x.s.lanes(seq).unwrap();
    let edit = LaneEdit::SetMonitor {
        seq,
        lane: lanes.iter().find(|l| l.id != lane).unwrap().id,
        monitor: MonitorModeRow::Input,
    };
    x.s.edit(EditCommand::Lane { edit }, None).unwrap();
    x.s.set_output(guitar, Some(b)).unwrap();
    assert!(own(&on_b));
    x.s.set_strip_mute(voice, true).unwrap();
    assert_eq!(x.s.debug_loop_source(on_b.slot), LoopSource::LiveAudio);
    assert!(!own(&on_b), "a muted channel's loops are silent");
    x.s.close().unwrap();
}

#[test]
fn the_row_says_whether_the_input_is_heard() {
    let _g = serial();
    let x = song();
    let doc = x.s.mixer().unwrap();
    let seq = x.s.snapshot().unwrap().sequences[0].id;
    let lane = x.s.lanes(seq).unwrap()[0].id;
    // On the master there is no input of its own.
    let on_master = x.s.looper(x.slot).unwrap().0;
    assert_eq!((on_master.input, on_master.own_strip), (None, false));
    let strip = doc.strips.iter().find(|s| s.name == "Out").unwrap().id;
    let looper = PluginRefRow {
        format: PluginFormatTag::Builtin,
        id: core_model::looper::LOOPER_ID.into(),
        name: "Looper".into(),
        vendor: String::new(),
        version: String::new(),
    };
    x.s.add_insert(strip, None, looper).unwrap();
    let strips = x.s.mixer().unwrap().strips;
    let slot = strips.iter().find(|s| s.id == strip).unwrap().inserts[0].id;
    x.run(50);
    let row = |mode| {
        let edit = LaneEdit::SetMonitor {
            seq,
            lane,
            monitor: mode,
        };
        x.s.edit(EditCommand::Lane { edit }, None).unwrap();
        x.s.looper(slot).unwrap().0
    };
    let r = row(MonitorModeRow::Input);
    let input = r.input.unwrap();
    assert_eq!((input.seq, input.lane, r.not_hearing), (seq, lane, false));
    let r = row(MonitorModeRow::Off);
    assert_eq!(r.input.unwrap().monitoring, MonitorModeRow::Off);
    assert!(r.not_hearing);
    assert!(row(MonitorModeRow::Auto).not_hearing, "it is not armed");
    x.s.close().unwrap();
}

#[test]
fn an_opened_loop_never_looks_empty() {
    let _g = serial();
    let x = song();
    let seq = x.s.snapshot().unwrap().sequences[0].id;
    x.record(One, 700);
    x.wait_layers(One, 1);
    x.overdub(One, 200);
    x.wait_layers(One, 2);
    let pkg = x.save_as("P");
    x.s.close().unwrap();
    // The engine starts at once, or when the files are read.
    for wait in [false, true] {
        let y = open(&pkg, x.slot);
        // Loading, or there; and no rate before an engine runs.
        let look = |y: &Song, engine: bool| {
            let (row, view, _) = y.s.looper(y.slot).unwrap();
            assert_eq!(row.sample_rate > 0.0, engine);
            let v = view.loops[0];
            assert!(
                !engine || view.loading[0] || v.layers == 2,
                "{v:?} looks empty"
            );
            assert!(view.loading[0] || y.s.looper_now(y.slot).unwrap().missing == [false; 2]);
            v.layers == 2 && !view.loading[0]
        };
        assert!(y.loading(One), "its files are not read yet");
        let early = y.s.looper_press(y.slot, Press::Loop(One), 0);
        assert!(
            matches!(&early, Err(VizError::Busy { message }) if message == "The loop is still loading."),
            "{early:?}"
        );
        look(&y, false);
        if wait {
            y.until("the files", |y| {
                look(y, false);
                !y.loading(One)
            });
        }
        y.s.play(seq).unwrap();
        look(&y, true);
        y.until("the loop", |y| look(y, true));
        assert!(!y.loading(Two), "an empty loop does not load");
        y.s.close().unwrap();
        reset_host();
    }
}

#[test]
fn stop_held_while_recording_lands_the_take_and_one_undo_brings_all_back() {
    let _g = serial();
    let x = song();
    x.record(One, 500);
    x.wait_layers(One, 1);
    let old = x.set().loops[0].clone();
    x.press(Press::Loop(Two));
    x.wait_state(Two, LoopState::Recording);
    x.run(400);
    // Stop when it goes down, Clear All when it was held for a second.
    x.press(Press::Stop);
    x.run(1_000);
    x.press(Press::ClearAll);
    x.until("the clear", |x| {
        (x.layers(One), x.layers(Two)) == ((0, 0), (0, 0)) && x.state(One) == LoopState::Empty
    });
    x.run(1_500);
    assert_eq!((x.layers(One), x.layers(Two)), ((0, 0), (0, 0)));
    x.s.undo().unwrap();
    assert_eq!((x.layers(One), x.layers(Two)), ((1, 1), (1, 1)));
    assert_eq!(x.set().loops[0].layers, old.layers);
    x.until("both", |x| (x.heard(One), x.heard(Two)) == ((1, 1), (1, 1)));
    // The take was a step of its own before that.
    x.s.undo().unwrap();
    assert_eq!((x.layers(One), x.layers(Two)), ((1, 1), (0, 0)));
    x.s.close().unwrap();
}

// ---- Blocks that stand still: a bypass, a stalled device ----

/// Presses the button that ends a take and bypasses the looper at once.
fn end_and_bypass(x: &Song, id: LoopId) {
    x.press(Press::Loop(id));
    x.s.set_bypass(x.slot, true).unwrap();
}

/// A loop, and an overdub that ended just before a bypass.
fn overdub_into_a_bypass() -> Song {
    let x = song();
    x.record(One, 500);
    x.wait_layers(One, 1);
    x.round_begins(One);
    x.press(Press::Loop(One));
    x.wait_state(One, LoopState::Overdubbing);
    x.run(200);
    end_and_bypass(&x, One);
    x
}

#[test]
fn a_take_that_ended_just_before_a_bypass_lands_during_it() {
    let _g = serial();
    let x = overdub_into_a_bypass();
    x.run(2_500);
    assert_eq!(x.layers(One), (2, 2), "it does not wait for the bypass");
    // Both steps, and no other.
    x.s.undo().unwrap();
    x.s.undo().unwrap();
    assert_eq!(x.layers(One), (1, 1), "the first layer stays");
    assert_eq!(x.undo_label().as_deref(), Some("Record Loop"));
    // The looper runs again and plays what the song says.
    x.until("the loop", |x| x.heard(One).1 == 1);
    x.s.redo().unwrap();
    x.s.redo().unwrap();
    assert_eq!(x.layers(One), (2, 2));
    x.s.close().unwrap();
}

#[test]
fn a_clear_in_a_bypass_reaches_the_song_during_it() {
    let _g = serial();
    let x = overdub_into_a_bypass();
    x.run(400);
    x.press(Press::Clear(One));
    x.run(300);
    assert_eq!(x.layers(One), (0, 0), "the song has it at once");
    x.run(1_800);
    x.s.set_bypass(x.slot, false).unwrap();
    x.run(1_000);
    assert_eq!(x.layers(One), (0, 0), "the loop does not come back");
    assert_eq!(x.heard(One), (0, 0));
    x.s.undo().unwrap();
    x.s.undo().unwrap();
    assert_eq!(x.layers(One), (2, 2), "one Undo brings back all of it");
    x.s.close().unwrap();
}

/// Any plain edit: the track gets another name.
fn rename(x: &Song, name: &str) {
    let (seq, lane) = track(x);
    let edit = LaneEdit::Rename {
        seq,
        lane,
        name: name.into(),
    };
    x.s.edit(EditCommand::Lane { edit }, None).unwrap();
}

/// The song's sequence and its first track.
fn track(x: &Song) -> (u64, u64) {
    let seq = x.s.snapshot().unwrap().sequences[0].id;
    (seq, x.s.lanes(seq).unwrap()[0].id)
}

fn track_name(x: &Song) -> String {
    x.s.lanes(track(x).0).unwrap()[0].name.clone()
}

/// Undoes, and what the menu named is what was undone.
fn undo_as_named(x: &Song) -> String {
    let named = x.undo_label().expect("something to undo");
    x.s.undo().unwrap();
    let undone = x.s.snapshot().unwrap().redo_label;
    assert_eq!(undone.as_deref(), Some(&*named), "the menu named another");
    named
}

#[test]
fn an_unrelated_undo_does_not_wait_for_a_clear_in_a_bypass() {
    let _g = serial();
    let x = overdub_into_a_bypass();
    x.run(300);
    x.press(Press::Clear(One));
    x.wait_layers(One, 0);
    rename(&x, "New");
    let start = Instant::now();
    assert_eq!(undo_as_named(&x), "Rename Track");
    assert!(start.elapsed() < Duration::from_millis(1_000));
    assert_eq!(track_name(&x), "Mic");
    assert_eq!(x.layers(One), (0, 0));
    x.s.close().unwrap();
}

/// What an edit comes right after.
#[derive(Debug, Clone, Copy, PartialEq)]
enum After {
    Overdub,
    Clear,
    ClearInABypass,
}

/// An overdub that ended just now, and maybe a Clear; `held`: its file is not
/// written until that is called off.
fn just_ended(after: After, held: bool) -> Song {
    let x = song();
    x.record(One, 500);
    x.wait_layers(One, 1);
    x.s.debug_hold_loop_files(held);
    x.round_begins(One);
    x.press(Press::Loop(One));
    x.wait_state(One, LoopState::Overdubbing);
    x.run(200);
    x.press(Press::Loop(One));
    if after == After::ClearInABypass {
        x.s.set_bypass(x.slot, true).unwrap();
    } else {
        x.wait_state(One, LoopState::Playing);
    }
    if after != After::Overdub {
        x.run(100);
        x.press(Press::Clear(One));
    }
    x
}

#[test]
fn an_edit_right_after_a_take_or_a_clear_is_the_next_undo() {
    let _g = serial();
    for after in [After::Overdub, After::Clear, After::ClearInABypass] {
        let x = just_ended(after, false);
        let start = Instant::now();
        rename(&x, "New");
        // Generous: the disk is not the one that is tested.
        assert!(start.elapsed() < Duration::from_millis(2_000), "{after:?}");
        let layers = x.layers(One).0;
        assert_eq!(layers, if after == After::Overdub { 2 } else { 0 });
        assert_eq!(undo_as_named(&x), "Rename Track", "{after:?}");
        assert_eq!(track_name(&x), "Mic", "{after:?}");
        assert_eq!(x.layers(One).0, layers, "{after:?}");
        x.s.close().unwrap();
        reset_host();
    }
}

/// With a disk that is slower than an edit waits, the step of the loop comes
/// after the edit's: the menu says so from the start.
#[test]
fn an_edit_does_not_wait_long_and_the_menu_names_what_undo_does() {
    let _g = serial();
    for after in [After::Overdub, After::Clear, After::ClearInABypass] {
        let x = just_ended(after, true);
        let start = Instant::now();
        rename(&x, "New");
        let took = start.elapsed();
        assert!(took >= Duration::from_millis(550), "{after:?}: {took:?}");
        assert_eq!(track_name(&x), "New", "the edit goes on");
        let want = match after {
            After::Overdub => "Overdub Loop",
            _ => "Clear Loop",
        };
        assert_eq!(x.undo_label().as_deref(), Some(want), "{after:?}");
        assert_eq!(x.s.snapshot().unwrap().redo_label, None);
        x.s.debug_hold_loop_files(false);
        assert_eq!(undo_as_named(&x), want);
        assert_eq!(track_name(&x), "New");
        assert_eq!(x.layers(One).0, if after == After::Overdub { 1 } else { 2 });
        x.s.close().unwrap();
        reset_host();
    }
}

#[test]
fn the_menu_is_told_of_a_take_before_it_is_a_step() {
    let _g = serial();
    let x = song();
    x.s.debug_hold_loop_files(true);
    x.press(Press::Loop(One));
    x.wait_state(One, LoopState::Recording);
    x.run(300);
    assert_eq!(x.undo_label(), None, "it still records");
    x.press(Press::Loop(One));
    // Without asking: the app takes what an idle brings.
    let mut told = None;
    let over = Instant::now() + common::wait_limit();
    while told.is_none() && Instant::now() < over {
        told = x.s.idle().unwrap().snapshot.and_then(|s| s.undo_label);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(told.as_deref(), Some("Record Loop"));
    assert_eq!(x.layers(One), (0, 0), "no step yet");
    x.s.debug_hold_loop_files(false);
    x.wait_layers(One, 1);
    assert_eq!(undo_as_named(&x), "Record Loop");
    x.s.close().unwrap();
}

#[test]
fn drags_levels_and_mixer_moves_do_not_wait_for_a_loop() {
    let _g = serial();
    let x = just_ended(After::Overdub, true);
    let strip = x.s.mixer().unwrap().strips[0].id;
    let (seq, lane) = track(&x);
    // One that waits never takes less than 0.6 s; one that does not may, now
    // and then, on a busy machine.
    let quick = |what: &str, f: &dyn Fn()| {
        let quick = (0..10).any(|_| {
            let start = Instant::now();
            f();
            start.elapsed() < Duration::from_millis(550)
        });
        assert!(quick, "{what} waits");
    };
    quick("a gain", &|| {
        x.s.set_gain(strip, -3.0).unwrap();
    });
    quick("a bypass", &|| {
        x.s.set_bypass(x.slot, true).unwrap();
        x.s.set_bypass(x.slot, false).unwrap();
    });
    quick("a level", &|| x.level(One, -3.0));
    quick("a drag", &|| {
        x.s.begin_edit("Drag".into()).unwrap();
        let edit = LaneEdit::Rename {
            seq,
            lane,
            name: "New".into(),
        };
        x.s.edit_gesture(EditCommand::Lane { edit }, None).unwrap();
        x.s.end_edit().unwrap();
    });
    x.s.debug_hold_loop_files(false);
    assert_eq!(undo_as_named(&x), "Overdub Loop");
    x.s.close().unwrap();
}

// ---- What Undo and Redo leave as it is, and autosaves ----

/// Starting and stopping are no steps: the song keeps them over an Undo and
/// a Redo of something else, as the looper does.
#[test]
fn undo_and_redo_leave_the_loops_on_as_they_are() {
    let _g = serial();
    for stops in [true, false] {
        let x = song();
        x.record(One, 400);
        x.wait_layers(One, 1);
        x.until("on", |x| x.set().loops[0].on);
        if !stops {
            x.press(Press::Stop);
            x.until("off", |x| !x.set().loops[0].on);
        }
        rename(&x, "New");
        if stops {
            x.press(Press::Stop);
        } else {
            x.press(Press::Loop(One));
        }
        x.until("the song to hear", |x| x.set().loops[0].on != stops);
        let now = x.set().loops[0].offset_beats;
        for undo in [true, false, true] {
            if undo {
                assert_eq!(undo_as_named(&x), "Rename Track");
            } else {
                x.s.redo().unwrap();
            }
            for ms in [0, 200] {
                x.run(ms);
                let row = &x.set().loops[0];
                let view = x.s.debug_looper_engine(x.slot).unwrap().loops[0];
                assert_eq!((row.on, row.offset_beats), (!stops, now), "{undo}");
                assert_eq!((view.on, view.offset_beats), (!stops, now), "{undo}");
            }
        }
        // The saved song has it too.
        let pkg = x.save_as("P");
        x.s.close().unwrap();
        reset_host();
        let y = open(&pkg, x.slot);
        assert_eq!(y.set().loops[0].on, !stops);
        y.s.close().unwrap();
        reset_host();
    }
}

#[test]
fn no_autosave_while_a_loop_records() {
    let _g = serial();
    let x = song();
    let pkg = x.save_as("P");
    for overdubs in [false, true] {
        x.press(Press::Loop(One));
        let state = if overdubs {
            LoopState::Overdubbing
        } else {
            LoopState::Recording
        };
        x.wait_state(One, state);
        rename(&x, if overdubs { "B" } else { "A" });
        let last = last_autosave(&pkg);
        set_autosave_interval_ms(1);
        x.run(400);
        let now = last_autosave(&pkg);
        set_autosave_interval_ms(600_000);
        assert_eq!(now, last, "{state:?}");
        set_autosave_interval_ms(1);
        x.press(Press::Loop(One));
        x.until("the autosave that is due", |_| last_autosave(&pkg) != last);
        set_autosave_interval_ms(600_000);
        // It has what was just played: nothing more comes after it.
        let had = x.layers(One).0;
        assert!(had > usize::from(overdubs), "{state:?}: {had}");
        let saved = std::fs::read_to_string(last_autosave(&pkg).unwrap()).unwrap();
        for (path, _) in x.files() {
            assert!(saved.contains(&path), "{state:?}: {path}");
        }
        x.run(1_000);
        assert_eq!(x.layers(One).0, had, "{state:?}");
    }
    x.s.close().unwrap();
}

/// An overdub in which nothing sounds makes no layer and has no end.
#[test]
fn an_overdub_without_a_sound_does_not_hold_up_autosave_for_good() {
    let _g = serial();
    let x = song();
    let pkg = x.save_as("P");
    x.record(One, 150);
    x.wait_layers(One, 1);
    let (seq, lane) = track(&x);
    let monitor = MonitorModeRow::Off;
    let edit = LaneEdit::SetMonitor { seq, lane, monitor };
    x.s.edit(EditCommand::Lane { edit }, None).unwrap();
    x.run(300);
    x.press(Press::Loop(One));
    x.wait_state(One, LoopState::Overdubbing);
    x.run(500);
    rename(&x, "A");
    let last = last_autosave(&pkg);
    set_autosave_interval_ms(1);
    x.run(400);
    let early = last_autosave(&pkg);
    set_autosave_loop_wait_ms(0);
    let until = Instant::now() + Duration::from_secs(10);
    while last_autosave(&pkg) == last && Instant::now() < until {
        x.run(20);
    }
    let late = last_autosave(&pkg);
    set_autosave_interval_ms(600_000);
    set_autosave_loop_wait_ms(600_000);
    assert_eq!(early, last, "it waits first");
    assert_ne!(late, last, "but not for good");
    assert_eq!(x.state(One), LoopState::Overdubbing);
    assert_eq!(x.layers(One), (1, 1), "nothing sounded");
    x.s.close().unwrap();
}

fn last_autosave(pkg: &Path) -> Option<PathBuf> {
    let all = core_model::file::list_autosaves(pkg).unwrap();
    all.into_iter().max()
}

#[test]
fn an_overdub_held_in_a_bypass_does_not_stop_an_undo() {
    let _g = serial();
    let x = song();
    x.record(One, 500);
    x.wait_layers(One, 1);
    x.round_begins(One);
    x.press(Press::Loop(One));
    x.wait_state(One, LoopState::Overdubbing);
    x.run(200);
    x.s.set_bypass(x.slot, true).unwrap();
    x.run(400);
    x.s.undo().unwrap();
    assert_eq!(x.layers(One), (1, 1), "it ended, landed and was undone");
    assert_eq!(
        x.s.snapshot().unwrap().redo_label.as_deref(),
        Some("Overdub Loop")
    );
    x.s.close().unwrap();
}

#[test]
fn a_take_that_ended_just_before_a_bypass_is_saved_whole() {
    let _g = serial();
    for ms in [250, 1_500] {
        let x = song();
        let pkg = x.save_as("P");
        x.press(Press::Loop(One));
        x.wait_state(One, LoopState::Recording);
        x.run(ms);
        end_and_bypass(&x, One);
        assert!(x.s.has_unsaved_changes().unwrap());
        x.s.save().unwrap();
        x.s.close().unwrap();
        let y = open(&pkg, x.slot);
        assert_eq!(y.layers(One), (1, 1), "a take of {ms} ms");
        let row = y.set().loops[0].clone();
        let long = row.frames_exact / row.rate * 1_000.0;
        assert!(long > ms as f64 * 0.9, "{long} of {ms} ms");
        let sound = &sounds(&y, &pkg)[0];
        assert_eq!(sound.len() as f64, 2.0 * row.frames_exact.round());
        assert_whole(sound);
        let left = &sound[..sound.len() / 2 - JOIN];
        for (i, part) in left.chunks(4_000).filter(|p| p.len() == 4_000).enumerate() {
            assert!(part.iter().any(|v| v.abs() > 0.1), "silent at {i}");
        }
        y.s.close().unwrap();
        reset_host();
    }
}

#[test]
fn a_bypassed_loop_is_stopped_and_not_loading() {
    let _g = serial();
    let x = song();
    let seq = x.s.snapshot().unwrap().sequences[0].id;
    x.record(One, 700);
    x.wait_layers(One, 1);
    x.s.set_bypass(x.slot, true).unwrap();
    let pkg = x.save_as("P");
    x.s.close().unwrap();
    let y = open(&pkg, x.slot);
    y.s.play(seq).unwrap();
    y.until("its file", |y| !y.loading(One));
    y.run(300);
    assert_eq!(y.heard(One), (0, 0), "its engine has not had a block");
    let v = y.s.looper_now(y.slot).unwrap().view.loops[0];
    assert_eq!((v.state, v.layers, v.shown), (LoopState::Stopped, 1, 1));
    assert_eq!(v.position, 0.0);
    assert!(!y.loading(One));
    // A press does nothing, and is not refused for a reason that is not so.
    y.level(One, -6.0);
    y.s.undo().unwrap();
    y.press(Press::Loop(One));
    y.s.set_bypass(y.slot, false).unwrap();
    y.play(One);
    assert_eq!(y.layers(One), (1, 1));
    y.s.close().unwrap();
}

#[test]
fn a_bypassed_looper_holds_up_no_other_after_a_change_of_rate() {
    let _g = serial();
    let (x, slots) = loopers(2);
    let other = second(&x, slots[1]);
    for y in [&x, &other] {
        y.record(One, 400);
        y.wait_layers(One, 1);
    }
    x.s.set_bypass(x.slot, true).unwrap();
    let mut format = x.s.project_info().unwrap().format;
    format.sample_rate = 44_100;
    x.s.set_project_format(format).unwrap();
    x.until("the new format", |x| {
        x.s.project_info().unwrap().format == format
    });
    let seq = x.s.snapshot().unwrap().sequences[0].id;
    x.s.play(seq).unwrap();
    other.until("the new rate", |y| {
        y.heard(One) == (1, 1) && !y.loading(One)
    });
    x.until("its audio at the new rate", |x| !x.loading(One));
    let of_engine = x.s.debug_looper_engine(x.slot).unwrap();
    assert!(of_engine.loading[0], "its engine waits for a block");
    other.edit(LooperCmd::Clear {
        slot: PluginInstanceId(other.slot),
        loops: [true, false],
    });
    other.until("the Clear", |y| y.heard(One) == (0, 0));
    other.run(100);
    // Its audio went with the Clear, so this reads the file.
    x.s.undo().unwrap();
    other.until("the other looper", |y| {
        y.heard(One) == (1, 1) && !y.loading(One)
    });
    x.s.close().unwrap();
}

#[test]
fn removing_a_looper_that_was_just_bypassed_keeps_the_take() {
    let _g = serial();
    let x = song();
    x.press(Press::Loop(One));
    x.wait_state(One, LoopState::Recording);
    x.run(300);
    // The press is carried out, and the layer not handed out yet.
    x.press(Press::Loop(One));
    x.wait_state(One, LoopState::Playing);
    x.s.set_bypass(x.slot, true).unwrap();
    x.run(1_800);
    x.s.remove_insert(x.slot).unwrap();
    assert!(x.s.looper_now(x.slot).is_none());
    x.s.undo().unwrap();
    assert_eq!(x.layers(One), (1, 1), "the looper is back with it");
    x.s.close().unwrap();
}

/// Adds an effect before the looper.
fn add_effect(x: &Song, format: PluginFormatTag, id: &str) -> u64 {
    let doc = || core_model::file::from_json(&x.s.debug_document_json()).unwrap();
    let master = doc().mixer().master();
    let effect = PluginRefRow {
        format,
        id: id.into(),
        name: id.into(),
        vendor: String::new(),
        version: String::new(),
    };
    x.s.add_insert(master.0, Some(0), effect).unwrap();
    doc().mixer().strip(master).unwrap().inserts[0].id.0
}

/// A press of loop `id` is refused for the plug-ins that load, without the
/// wait for a block.
#[track_caller]
fn refused_for_plug_ins(x: &Song, id: LoopId) {
    let start = Instant::now();
    let e = x.s.looper_press(x.slot, Press::Loop(id), 0).unwrap_err();
    let took = start.elapsed();
    assert_eq!(e.to_string(), "The song's plug-ins are still loading.");
    assert!(took < Duration::from_millis(400), "{took:?}");
}

#[test]
fn a_press_while_plug_ins_load_is_refused_at_once() {
    let _g = serial();
    let x = song();
    let held = x.s.debug_hold_loads().unwrap();
    add_effect(&x, PluginFormatTag::Builtin, "limiter");
    refused_for_plug_ins(&x, One);
    x.run(100);
    refused_for_plug_ins(&x, One);
    drop(held);
    // What was refused starts nothing later.
    x.run(300);
    assert_eq!(x.state(One), LoopState::Empty);
    x.record(One, 200);
    x.s.close().unwrap();
}

#[test]
fn a_press_counts_again_after_a_plug_in_that_cannot_load() {
    let _g = serial();
    let x = song();
    let held = x.s.debug_hold_loads().unwrap();
    add_effect(&x, PluginFormatTag::Builtin, "no such effect");
    refused_for_plug_ins(&x, One);
    drop(held);
    x.run(300);
    x.record(One, 200);
    x.s.close().unwrap();
}

#[test]
fn a_press_counts_again_without_the_plug_in_that_hangs() {
    let _g = serial();
    let x = song();
    let held = x.s.debug_hold_loads().unwrap();
    let hangs = add_effect(&x, PluginFormatTag::Builtin, "limiter");
    refused_for_plug_ins(&x, One);
    x.s.remove_insert(hangs).unwrap();
    x.record(One, 200);
    drop(held);
    x.s.close().unwrap();
}

#[test]
fn a_looper_that_runs_takes_a_press_while_a_plug_in_loads() {
    let _g = serial();
    let x = song();
    x.record(One, 300);
    let held = x.s.debug_hold_loads().unwrap();
    add_effect(&x, PluginFormatTag::Builtin, "limiter");
    x.record(Two, 200);
    drop(held);
    x.s.close().unwrap();
}

/// Lets the offline device go again, whatever happens.
struct Stalled;

impl Stalled {
    fn new() -> Stalled {
        vizdaw_ffi::host::debug_hold_offline(true);
        Stalled
    }
}

impl Drop for Stalled {
    fn drop(&mut self) {
        vizdaw_ffi::host::debug_hold_offline(false);
    }
}

#[test]
fn a_take_lands_while_the_device_stands_still() {
    let _g = serial();
    let x = song();
    x.record(One, 400);
    let stalled = Stalled::new();
    x.until("the take", |x| x.layers(One) == (1, 1));
    // Removing it needs no block either.
    x.s.remove_insert(x.slot).unwrap();
    x.s.undo().unwrap();
    assert_eq!(x.layers(One), (1, 1));
    drop(stalled);
    x.until("the loop", |x| x.heard(One) == (1, 1));
    x.s.close().unwrap();
}

#[test]
fn a_take_that_another_song_cut_off_lands() {
    let _g = serial();
    let (x, y) = (song(), song());
    let seq = |x: &Song| x.s.snapshot().unwrap().sequences[0].id;
    x.record(One, 300);
    // At once there and back, before anything of the take was handed out.
    y.s.play(seq(&y)).unwrap();
    x.s.play(seq(&x)).unwrap();
    x.wait_layers(One, 1);
    x.until("the loop", |x| x.heard(One) == (1, 1));
    x.s.close().unwrap();
    y.s.close().unwrap();
}

/// What ends a recording is audio that starts again. Moving the looper, or a
/// change to another plug-in, does not (the manual says so).
#[test]
fn a_recording_goes_on_while_plugins_change() {
    let _g = serial();
    let x = song();
    let doc = || core_model::file::from_json(&x.s.debug_document_json()).unwrap();
    let doc_ = doc();
    let master = doc_.mixer().master();
    let mut strips = doc_.mixer().order().iter().copied();
    let other = strips.find(|s| *s != master).unwrap();
    x.press(Press::Loop(One));
    x.wait_state(One, LoopState::Recording);
    x.run(100);
    let effect = PluginRefRow {
        format: PluginFormatTag::Builtin,
        id: "limiter".into(),
        name: "Limiter".into(),
        vendor: String::new(),
        version: String::new(),
    };
    x.s.add_insert(master.0, Some(0), effect).unwrap();
    x.run(300);
    assert_eq!(x.state(One), LoopState::Recording, "one more effect");
    let added = doc().mixer().strip(master).unwrap().inserts[0].id;
    x.s.move_insert(x.slot, master.0, 0).unwrap();
    x.run(300);
    assert_eq!(x.state(One), LoopState::Recording, "moved on its strip");
    x.s.move_insert(x.slot, other.0, 0).unwrap();
    x.run(300);
    assert_eq!(x.state(One), LoopState::Recording, "on another strip");
    x.s.remove_insert(added.0).unwrap();
    x.run(300);
    assert_eq!(x.state(One), LoopState::Recording, "one effect less");
    assert_eq!(x.layers(One).0, 0);
    x.open_device_again();
    x.wait_layers(One, 1);
    assert_ne!(x.state(One), LoopState::Recording, "the device");
    x.s.close().unwrap();
}

// ---- Files that cannot be written ----

/// Nothing can be put into a song's folder of loops, until this is dropped.
struct ReadOnly(PathBuf);

impl ReadOnly {
    fn new(package: &Path) -> ReadOnly {
        let dir = package.join("Media/Loops");
        std::fs::create_dir_all(&dir).unwrap();
        ReadOnly::set(&dir, true);
        ReadOnly(dir)
    }

    #[cfg(unix)]
    fn set(dir: &Path, locked: bool) {
        use std::os::unix::fs::PermissionsExt;
        let mode = if locked { 0o555 } else { 0o755 };
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    /// A folder's read-only mark stops nothing on Windows: everyone (the SID)
    /// is denied new files and folders in it.
    #[cfg(windows)]
    fn set(dir: &Path, locked: bool) {
        let mut icacls = std::process::Command::new("icacls");
        icacls.arg(dir);
        if locked {
            icacls.args(["/deny", "*S-1-1-0:(WD,AD)"]);
        } else {
            icacls.args(["/remove:d", "*S-1-1-0"]);
        }
        let out = icacls.output().unwrap();
        assert!(out.status.success(), "{out:?}");
    }
}

impl Drop for ReadOnly {
    fn drop(&mut self) {
        ReadOnly::set(&self.0, false);
    }
}

impl Song {
    /// Why loop `id` could not be written.
    fn file_error(&self, id: LoopId) -> Option<String> {
        let now = self.s.looper_now(self.slot).unwrap();
        now.file_error[at(id)].clone()
    }

    /// Idles until the user is told something of Loop 1.
    fn wait_told(&self) {
        let until = Instant::now() + common::wait_limit();
        loop {
            let told = self.s.idle().unwrap().problems;
            if told.iter().any(|t| t.contains("Loop 1")) {
                return;
            }
            assert!(Instant::now() < until, "nothing is said");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[test]
fn a_save_says_again_that_a_loop_could_not_be_written() {
    let _g = serial();
    let x = song();
    let pkg = x.save_as("P");
    let locked = ReadOnly::new(&pkg);
    x.record(One, 400);
    x.wait_told();
    // A save that is asked for says so again, each time.
    for _ in 0..2 {
        x.s.save().unwrap();
        x.wait_told();
    }
    // Before a close the user hears which loop is not saved, and may still
    // choose to lose it.
    x.s.save().unwrap();
    let start = Instant::now();
    let e = x.s.save_loops().unwrap_err().to_string();
    assert!(e.contains("Loop 1 is not saved yet"), "{e}");
    assert!(start.elapsed() < Duration::from_millis(2_500));
    assert!(x.s.has_unsaved_changes().unwrap());
    assert!(!x.s.saves_after_pass().unwrap(), "Don't Save is offered");
    drop(locked);
    x.s.save().unwrap();
    x.s.save_loops().unwrap();
    assert!(!x.s.has_unsaved_changes().unwrap());
    x.s.close().unwrap();
    let y = open(&pkg, x.slot);
    assert_eq!(y.layers(One), (1, 1));
    y.s.close().unwrap();
}

#[test]
fn a_save_before_a_close_ends_a_loop_that_records() {
    let _g = serial();
    let x = song();
    let pkg = x.save_as("P");
    x.press(Press::Loop(One));
    x.wait_state(One, LoopState::Recording);
    x.run(400);
    x.s.save().unwrap();
    assert!(x.s.saves_after_pass().unwrap());
    x.s.save_loops().unwrap();
    assert!(!x.s.has_unsaved_changes().unwrap());
    let y = std::fs::read_to_string(pkg.join("project.json")).unwrap();
    assert!(y.contains("Media/Loops/Loop 1.caf"));
    x.s.close().unwrap();
}

#[test]
fn a_clear_lands_though_a_layer_could_not_be_written() {
    let _g = serial();
    let x = song();
    let pkg = x.save_as("P");
    x.record(One, 400);
    x.wait_layers(One, 1);
    let locked = ReadOnly::new(&pkg);
    x.overdub(One, 200);
    x.until("the error", |x| x.file_error(One).is_some());
    x.press(Press::Clear(One));
    x.until("the clear", |x| x.layers(One) == (0, 0));
    assert_eq!(x.file_error(One), None);
    // Undo brings back the loop, and what could not be written.
    x.s.undo().unwrap();
    assert_eq!(x.layers(One), (1, 1));
    x.until("the error", |x| x.file_error(One).is_some());
    drop(locked);
    assert!(x.s.looper_retry());
    x.wait_layers(One, 2);
    let sound = sounds(&x, &pkg);
    assert!(sound.iter().all(|s| s.iter().any(|v| v.abs() > 0.1)));
    x.until("both", |x| x.heard(One) == (2, 2));
    x.s.close().unwrap();
}

#[test]
fn a_loop_cleared_before_it_could_be_saved_is_said_to_be_gone() {
    let _g = serial();
    // At once, before its file failed, and after that.
    for (id, ms) in [(One, 0), (Two, 0), (One, 200), (One, 1_500)] {
        let x = song();
        let pkg = x.save_as("P");
        let locked = ReadOnly::new(&pkg);
        x.record(id, 400);
        let mut told = Vec::new();
        let mut listen = |ms: u64| {
            let over = Instant::now() + Duration::from_millis(ms);
            while Instant::now() < over {
                told.extend(x.s.idle().unwrap().problems);
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        listen(ms);
        x.press(Press::Clear(id));
        listen(1_500);
        let which = at(id) + 1;
        let gone = format!(
            "Loop {which} was cleared before it could be saved. Undo cannot bring it back."
        );
        assert_eq!(told.last(), Some(&gone), "{told:?}");
        let kept = told.iter().filter(|t| t.contains("kept in memory"));
        // Said only where it was so when it was said.
        assert_eq!(kept.count(), usize::from(ms == 1_500), "{told:?}");
        assert_eq!(x.layers(id), (0, 0));
        drop(locked);
        x.s.close().unwrap();
        reset_host();
    }
}

#[test]
fn a_loop_cleared_with_an_unwritten_layer_stays_cleared() {
    let _g = serial();
    let x = song();
    let pkg = x.save_as("P");
    x.record(One, 400);
    x.wait_layers(One, 1);
    x.s.save().unwrap();
    let locked = ReadOnly::new(&pkg);
    x.overdub(One, 200);
    x.until("the error", |x| x.file_error(One).is_some());
    x.press(Press::Clear(One));
    x.run(200);
    x.s.save().unwrap();
    x.s.save_loops().unwrap();
    assert!(!x.s.has_unsaved_changes().unwrap(), "nothing is owed");
    x.s.close().unwrap();
    drop(locked);
    let y = open(&pkg, x.slot);
    assert_eq!(y.layers(One), (0, 0));
    y.s.close().unwrap();
}

#[test]
fn one_loop_that_cannot_be_written_stops_no_other() {
    let _g = serial();
    let x = song();
    let pkg = x.save_as("P");
    let locked = ReadOnly::new(&pkg);
    x.record(One, 400);
    x.until("the error", |x| x.file_error(One).is_some());
    drop(locked);
    x.record(Two, 300);
    let e = x.s.remove_insert(x.slot).unwrap_err().to_string();
    assert!(e.contains("Loop 1 is not saved yet"), "{e}");
    assert_eq!(x.layers(Two), (1, 1), "Loop 2 is in the song");
    x.s.close().unwrap();
}

#[test]
fn a_layer_that_waits_is_written_again_when_its_folder_is_gone() {
    let _g = serial();
    let x = song();
    let pkg = x.save_as("P");
    x.record(One, 400);
    x.s.begin_edit("Drag".into()).unwrap();
    x.until("the file", |_| !on_disk(&pkg).is_empty());
    x.run(1_000);
    std::fs::rename(&pkg, x.dir.path().join("Away.vizdaw")).unwrap();
    let new = x.save_as("Q");
    x.s.end_edit().unwrap();
    x.wait_layers(One, 1);
    assert_eq!(on_disk(&new), ["Loop 1.caf"]);
    assert!(sounds(&x, &new)[0].iter().any(|v| v.abs() > 0.1));
    x.s.close().unwrap();
}

#[test]
fn closing_in_an_open_edit_keeps_the_loop() {
    let _g = serial();
    let x = song();
    let pkg = x.save_as("P");
    x.record(One, 400);
    x.s.begin_edit("Drag".into()).unwrap();
    x.s.save().unwrap();
    x.s.close().unwrap();
    let y = open(&pkg, x.slot);
    assert_eq!(y.layers(One), (1, 1));
    y.s.close().unwrap();
}

// ---- Whose loop it is ----

/// A second sequence.
fn another_sequence(x: &Song) -> (u64, u64) {
    let edit = SequenceEdit::New {
        name: "Other".into(),
    };
    x.s.edit(EditCommand::Sequence { edit }, None).unwrap();
    let all = x.s.snapshot().unwrap().sequences;
    (all[0].id, all[1].id)
}

#[test]
fn a_loop_belongs_to_the_sequence_it_was_started_in() {
    let _g = serial();
    for after_its_end in [true, false] {
        let x = song();
        let (first, other) = another_sequence(&x);
        x.s.play(first).unwrap();
        x.press(Press::Loop(One));
        x.wait_state(One, LoopState::Recording);
        x.run(300);
        if after_its_end {
            x.press(Press::Loop(One));
            x.wait_state(One, LoopState::Playing);
        }
        x.s.play(other).unwrap();
        x.run(100);
        if !after_its_end && x.state(One) == LoopState::Recording {
            x.press(Press::Loop(One));
        }
        x.wait_layers(One, 1);
        assert_eq!(x.set().seq.0, first, "after its end: {after_its_end}");
        x.s.close().unwrap();
        reset_host();
    }
}

#[test]
fn a_press_right_after_two_undos_records_a_new_loop() {
    let _g = serial();
    let x = song();
    x.record(One, 400);
    x.wait_layers(One, 1);
    x.overdub(One, 200);
    x.wait_layers(One, 2);
    x.run(100);
    x.s.undo().unwrap();
    x.s.undo().unwrap();
    assert_eq!(x.layers(One), (0, 0));
    x.press(Press::Loop(One));
    x.until("it records", |x| {
        matches!(x.state(One), LoopState::Recording | LoopState::Overdubbing)
    });
    assert_eq!(x.state(One), LoopState::Recording, "the loop is gone");
    x.run(200);
    x.press(Press::Loop(One));
    x.wait_layers(One, 1);
    x.s.close().unwrap();
}

#[test]
fn a_loop_in_the_place_of_one_that_cannot_be_played_is_one_step() {
    let _g = serial();
    let x = song();
    x.record(One, 400);
    x.wait_layers(One, 1);
    let long = x.set().loops[0].frames_exact;
    let pkg = x.save_as("P");
    x.s.close().unwrap();
    // One frame is no loop for the engine.
    let path = pkg.join("project.json");
    let json = std::fs::read_to_string(&path).unwrap();
    let bad = with_number(&json, "\"frames_exact\":", long, 1.0);
    std::fs::write(&path, bad).unwrap();
    let y = open(&pkg, x.slot);
    let old = y.set().loops[0].layers.clone();
    y.until("the file", |y| !y.loading(One));
    y.record(One, 300);
    y.until("the new loop", |y| y.set().loops[0].layers != old);
    assert_eq!(y.layers(One), (1, 1));
    y.s.undo().unwrap();
    assert_eq!(y.set().loops[0].layers, old, "one Undo brings it back");
    y.s.redo().unwrap();
    assert_ne!(y.set().loops[0].layers, old);
    y.s.close().unwrap();
}

/// A damaged song: twice as many beats are more than the number holds.
#[test]
fn a_loop_of_too_many_beats_does_not_stop_the_panel() {
    let _g = serial();
    let x = song();
    x.edit(LooperCmd::Set {
        slot: PluginInstanceId(x.slot),
        loop_: 0,
        change: LoopChange::Length {
            unit: LoopUnit::Beats,
            count: 0,
        },
    });
    x.record(One, 700);
    x.wait_layers(One, 1);
    x.edit(LooperCmd::Set {
        slot: PluginInstanceId(x.slot),
        loop_: 0,
        change: LoopChange::Half(true),
    });
    let pkg = x.save_as("P");
    let beats = x.set().loops[0].beats.expect("in tempo");
    x.s.close().unwrap();
    let path = pkg.join("project.json");
    let mut json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let mut changed = 0;
    change_beats(&mut json, beats, &mut changed);
    assert_eq!(changed, 1);
    std::fs::write(&path, json.to_string()).unwrap();
    let y = open(&pkg, x.slot);
    let now = y.s.looper_now(y.slot).unwrap();
    assert_eq!(now.view.loops[0].len_beats, Some(u32::MAX));
    y.s.close().unwrap();
}

/// Gives every loop of `beats` beats as many as a number holds.
fn change_beats(v: &mut serde_json::Value, beats: u32, changed: &mut usize) {
    if let Some(o) = v.as_object_mut() {
        if o.contains_key("frames_exact") && o["beats"] == beats {
            o["beats"] = u32::MAX.into();
            *changed += 1;
        }
        o.values_mut().for_each(|v| change_beats(v, beats, changed));
    } else if let Some(a) = v.as_array_mut() {
        a.iter_mut().for_each(|v| change_beats(v, beats, changed));
    }
}

/// `text` with the number after `key` changed; it has to be there once.
fn with_number(text: &str, key: &str, from: f64, to: f64) -> String {
    let parts: Vec<&str> = text.split(key).collect();
    let mut out = parts[0].to_string();
    let mut changed = 0;
    for part in &parts[1..] {
        out.push_str(key);
        let rest = part.trim_start();
        let n = rest.find([',', '}', '\n']).unwrap();
        if rest[..n].trim().parse::<f64>().ok() == Some(from) {
            out.push_str(&format!("{to:?}"));
            changed += 1;
        } else {
            out.push_str(&rest[..n]);
        }
        out.push_str(&rest[n..]);
    }
    assert_eq!(changed, 1);
    out
}

// ---- Many things at once ----

/// Random numbers (xorshift): the same for the same seed.
struct Dice(u64);

impl Dice {
    fn new(seed: u64) -> Dice {
        Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) % n
    }
}

/// What keeps the blocks from a looper, or moves its song, while it plays.
struct Trouble {
    x: Song,
    y: Song,
    dice: Dice,
    log: Vec<String>,
    stalled: Option<Stalled>,
    bypassed: bool,
    away: bool,
    saved_as: usize,
    /// The names of all loop files the song ever had a layer of.
    seen: BTreeSet<String>,
    /// The hashes of the same files: a name or an id may be used again.
    takes: BTreeSet<String>,
}

impl Trouble {
    fn new(seed: u64) -> Trouble {
        Trouble {
            x: song(),
            y: song(),
            dice: Dice::new(seed),
            log: vec![format!("seed {seed}")],
            stalled: None,
            bypassed: false,
            away: false,
            saved_as: 0,
            seen: BTreeSet::new(),
            takes: BTreeSet::new(),
        }
    }

    fn say(&mut self, what: impl Into<String>) {
        self.log.push(what.into());
    }

    fn look(&mut self) {
        let names = self.x.files().into_iter();
        let names = names.map(|(p, _)| p.rsplit('/').next().unwrap().to_string());
        self.seen.extend(names);
        let doc = self.x.s.debug_document_json();
        let hashes = doc.split("\"content_hash\":").skip(1);
        let hashes = hashes.filter_map(|rest| rest.split('"').nth(1));
        self.takes.extend(hashes.map(str::to_string));
    }

    fn run(&mut self, ms: u64) {
        self.x.run(ms);
        self.look();
    }

    fn seq(x: &Song) -> u64 {
        x.s.snapshot().unwrap().sequences[0].id
    }

    /// One thing that comes in the way, or none.
    fn trouble(&mut self) {
        match self.dice.below(8) {
            0 | 1 if !self.bypassed => {
                self.say("bypass");
                self.x.s.set_bypass(self.x.slot, true).unwrap();
                self.bypassed = true;
            }
            2 | 3 if self.stalled.is_none() => {
                self.say("stall");
                self.stalled = Some(Stalled::new());
            }
            4 | 5 if !self.away => {
                self.say("another song plays");
                self.y.s.play(Self::seq(&self.y)).unwrap();
                self.away = true;
            }
            6 => {
                self.say("save as");
                self.saved_as += 1;
                self.x.save_as(&format!("P{}", self.saved_as));
            }
            _ => {}
        }
        if self.dice.below(2) == 0 {
            let ms = [30, 300, 700, 1_400][self.dice.below(4) as usize];
            self.say(format!("{ms} ms"));
            self.run(ms);
        }
    }

    fn restore(&mut self) {
        self.say("all well again");
        self.stalled = None;
        if std::mem::take(&mut self.away) {
            self.x.s.play(Self::seq(&self.x)).unwrap();
        }
        // An Undo may have brought an older bypass back.
        self.bypassed = false;
        let strips = self.x.s.mixer().unwrap().strips;
        let mut slots = strips.iter().flat_map(|s| &s.inserts);
        if slots.any(|s| s.id == self.x.slot && s.bypass) {
            self.x.s.set_bypass(self.x.slot, false).unwrap();
        }
    }

    /// Until the song has all there is, and the engine what the song says.
    fn quiet(&mut self) {
        let agree = |x: &Song| {
            let now = x.s.looper_now(x.slot).unwrap();
            [One, Two].into_iter().all(|id| {
                let row = &now.set.loops[at(id)];
                let (has, shown) = x.heard(id);
                // The engine may keep a layer that the song took back.
                shown == row.shown && (has == 0) == row.layers.is_empty() && has >= row.layers.len()
            }) && now.view.loading == [false; 2]
        };
        let start = Instant::now();
        while !agree(&self.x) || start.elapsed() < Duration::from_millis(700) {
            self.x.s.idle().unwrap();
            assert!(
                start.elapsed() < common::wait_limit(),
                "song and engine differ: {:?} {:?} / {:?}\n{:#?}",
                self.x.s.looper_now(self.x.slot),
                self.x.layers(One),
                self.x.layers(Two),
                self.log
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        self.look();
    }

    /// A take, with trouble while it is recorded, just after its end, or
    /// just after a Clear.
    fn round(&mut self) {
        let id = if self.dice.below(3) == 0 { Two } else { One };
        // No press is a bounce of the last one.
        self.run(60);
        let on = self.x.layers(id).0;
        let before = self.takes.len();
        self.say(format!("press {id:?} on {on} layers"));
        self.x.press(Press::Loop(id));
        let start = Instant::now();
        let records = loop {
            self.x.s.idle().unwrap();
            match self.x.state(id) {
                LoopState::Recording | LoopState::Overdubbing => break true,
                _ if start.elapsed() > Duration::from_millis(400) => break false,
                _ => std::thread::sleep(Duration::from_millis(5)),
            }
        };
        self.say(format!("it is {:?}", self.x.state(id)));
        if !records {
            // It played a stopped loop.
            return;
        }
        let ms = 250 + self.dice.below(400);
        self.run(ms);
        if self.dice.below(3) == 0 {
            self.trouble();
        }
        let mut dropped = false;
        match self.dice.below(8) {
            0 => {
                self.say("stop");
                // It drops the round that an overdub is in.
                dropped = self.x.state(id) == LoopState::Overdubbing;
                self.x.press(Press::Stop);
            }
            1 => {
                self.say("clear while it records");
                self.x.press(Press::Clear(id));
                dropped = true;
            }
            _ => {
                self.say("the closing press");
                // Not taken when another song has the engine.
                let r = self.x.s.looper_press(self.x.slot, Press::Loop(id), 0);
                if let Err(e) = r {
                    self.say(e.to_string());
                }
            }
        }
        self.trouble();
        match self.dice.below(5) {
            0 => {
                self.say("clear");
                // It clears a take that goes on for the looper: the closing
                // press comes to it in the same block.
                dropped |= matches!(
                    self.x.state(id),
                    LoopState::Recording | LoopState::Overdubbing
                );
                self.x.press(Press::Clear(id));
            }
            1 | 2 => {
                self.say("undo, redo, undo");
                for undo in [true, false, true] {
                    let r = if undo {
                        self.x.s.undo()
                    } else {
                        self.x.s.redo()
                    };
                    if let Err(e) = r {
                        // What it would change records still.
                        self.say(e.to_string());
                        break;
                    }
                    self.look();
                }
            }
            _ => {}
        }
        self.trouble();
        self.restore();
        self.quiet();
        // A press that was dropped may have left it recording.
        if matches!(
            self.x.state(id),
            LoopState::Recording | LoopState::Overdubbing
        ) {
            self.say("it still records");
            self.x.press(Press::Loop(id));
            self.quiet();
        }
        if self.takes.len() == before {
            // It landed and was cleared between two looks.
            let mut steps = 0;
            while self.takes.len() == before && steps < 4 && self.x.s.undo().is_ok() {
                steps += 1;
                self.look();
            }
            for _ in 0..steps {
                self.x.s.redo().unwrap();
            }
            self.quiet();
        }
        let came = self.takes.len() > before;
        assert!(came || dropped, "a take is lost: {:#?}", self.log);
    }

    fn end(mut self) {
        // Back to the start and forth again, and the engine follows.
        let last = self.x.set();
        let mut steps = 0;
        while self.x.s.snapshot().unwrap().undo_label.is_some() {
            self.x.s.undo().unwrap();
            self.look();
            steps += 1;
        }
        // No file is there that the song never had.
        let root = self.x.root();
        let mut disk = on_disk(&root);
        disk.retain(|name| !self.seen.contains(name));
        assert!(disk.is_empty(), "{disk:?} {:#?}", self.log);
        assert!(self.x.set().is_empty());
        for _ in 0..steps {
            self.x.s.redo().unwrap();
        }
        let layers = |s: &LoopSet| s.loops.clone().map(|r| (r.layers, r.shown));
        assert_eq!(layers(&self.x.set()), layers(&last), "{:#?}", self.log);
        self.quiet();
        let pkg = self.x.save_as("End");
        let sounds_now = sounds(&self.x, &pkg);
        self.x.s.close().unwrap();
        self.y.s.close().unwrap();
        let z = open(&pkg, self.x.slot);
        assert_eq!(layers(&z.set()), layers(&last), "{:#?}", self.log);
        assert_eq!(sounds(&z, &pkg), sounds_now);
        z.s.close().unwrap();
    }
}

/// More seeds, and more takes for each: `VIZDAW_LOOPER_SEEDS=from..to`,
/// `VIZDAW_LOOPER_ROUNDS=n`.
#[test]
fn whatever_comes_in_the_way_no_take_is_lost() {
    let _g = serial();
    let seeds = std::env::var("VIZDAW_LOOPER_SEEDS").ok();
    let range = seeds.as_deref().and_then(|s| s.split_once(".."));
    let range = range.map_or(3..4, |(a, b)| a.parse().unwrap()..b.parse().unwrap());
    let rounds = std::env::var("VIZDAW_LOOPER_ROUNDS").ok();
    let rounds = rounds.map_or(3, |n| n.parse().unwrap());
    for seed in range {
        let mut t = Trouble::new(seed);
        for _ in 0..rounds {
            t.round();
        }
        t.end();
        reset_host();
    }
}
