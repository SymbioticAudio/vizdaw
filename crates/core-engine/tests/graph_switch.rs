//! A graph that changes where a port of an insert goes is taken once the
//! port has faded out, and every other one at once (loop outputs, Task 5).

use core_engine::backend::{AudioBackend, StereoBuf};
use core_engine::engine::{Engine, EngineConfig};
use core_engine::fixtures::Builder;
use core_engine::graph::{EffectNode, InsertFactory, ProcessStatus, TestInserts};
use core_engine::offline::{OfflineBackend, OfflineSinks};
use core_engine::render::{Faults, RETIRE_CAPACITY};
use core_engine::transport::PlayState;
use core_model::command::Command;
use core_model::command::MixerCmd;
use core_model::command::looper::{LoopChange, LooperCmd};
use core_model::document::Document;
use core_model::ids::{PluginInstanceId, SeqId, StripId};
use core_model::looper::LOOPER_ID;
use core_model::mixer::{Output, PluginFormat, PluginRef, PluginSlot};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SR: f64 = 48_000.0;
/// The fade, in frames.
const FADE: usize = 240;
/// Eight beats, 192 000 frames.
const TICKS: i64 = 8 * 15_360;

/// What the looper was asked.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Call {
    Close(u16, bool),
    Open,
}

/// What the tests steer and see of the two processors.
#[derive(Clone, Default)]
struct Knobs {
    calls: Arc<Mutex<Vec<Call>>>,
    /// The source is silent.
    silent: Arc<AtomicBool>,
    /// The looper says that it sounds whatever it does.
    stubborn: Arc<AtomicBool>,
    /// It gives no numbers once it was asked to close.
    breaks: Arc<AtomicBool>,
    /// It blocks the thread that renders it (at most 5 s).
    stalls: Arc<AtomicBool>,
}

fn on(flag: &AtomicBool) -> bool {
    flag.load(Ordering::Acquire)
}

fn set(flag: &AtomicBool, to: bool) {
    flag.store(to, Ordering::Release);
}

/// Adds 0.5 to every frame.
struct Source(Knobs);

impl EffectNode for Source {
    fn latency(&self) -> u32 {
        0
    }

    fn process(&mut self, n: u32, io: &mut StereoBuf, _: Option<&StereoBuf>) -> ProcessStatus {
        if !on(&self.0.silent) {
            for x in [&mut io.left, &mut io.right] {
                x[..n as usize].iter_mut().for_each(|x| *x += 0.5);
            }
        }
        ProcessStatus::Ok
    }

    fn reset(&mut self) {}
}

/// The test plug-in with two ports in the place of the looper.
struct Looper {
    node: Box<dyn EffectNode>,
    knobs: Knobs,
    asked: bool,
}

impl EffectNode for Looper {
    fn latency(&self) -> u32 {
        self.node.latency()
    }

    fn process(&mut self, n: u32, io: &mut StereoBuf, sc: Option<&StereoBuf>) -> ProcessStatus {
        let start = Instant::now();
        while on(&self.knobs.stalls) && start.elapsed() < Duration::from_secs(5) {
            std::hint::spin_loop();
        }
        let status = self.node.process(n, io, sc);
        if self.asked && on(&self.knobs.breaks) {
            io.left[0] = f32::NAN;
        }
        status
    }

    fn reset(&mut self) {
        self.node.reset();
    }

    fn set_ports(&mut self, mask: u8) {
        self.node.set_ports(mask);
    }

    fn read_port(&mut self, port: u16, out: &mut StereoBuf, frames: usize) -> bool {
        self.node.read_port(port, out, frames)
    }

    fn close_port(&mut self, port: u16) -> bool {
        self.asked = true;
        let sounds = self.node.close_port(port) || on(&self.knobs.stubborn);
        self.knobs
            .calls
            .lock()
            .unwrap()
            .push(Call::Close(port, sounds));
        sounds
    }

    fn open_ports(&mut self) {
        self.node.open_ports();
        self.knobs.calls.lock().unwrap().push(Call::Open);
    }
}

struct Parts(Knobs, TestInserts);

impl InsertFactory for Parts {
    fn make(&mut self, slot: &PluginSlot, r: f64, max: u32) -> Result<Box<dyn EffectNode>, String> {
        let knobs = self.0.clone();
        Ok(match slot.plugin.id.as_str() {
            LOOPER_ID => Box::new(Looper {
                node: Box::new(self.1.parse("vizdaw.test:ports", max)?),
                knobs,
                asked: false,
            }),
            "source" => Box::new(Source(knobs)),
            _ => self.1.make(slot, r, max)?,
        })
    }
}

/// A channel with a source and a looper, both of its loops on the channel,
/// and two buses. Loop 1 is at a quarter of the source and Loop 2 at half.
struct Song {
    b: Builder,
    seq: SeqId,
    channel: StripId,
    slot: PluginInstanceId,
    buses: [StripId; 2],
    /// A bus of no use that comes before them all in the graph.
    first: StripId,
}

fn plugin(id: &str) -> PluginRef {
    PluginRef {
        format: PluginFormat::Builtin,
        id: id.into(),
        name: id.into(),
        vendor: "VizDAW".into(),
        version: "1".into(),
    }
}

impl Song {
    fn new() -> Song {
        let mut b = Builder::new();
        let (seq, lane) = b.sequence("Song", "Keys", None).unwrap();
        // Something to play for.
        b.notes(seq, lane, &[(0, 60, 30_000, TICKS)]).unwrap();
        let first = b.bus("First").unwrap();
        let channel = b.bus("Loops").unwrap();
        let source = PluginRef {
            format: PluginFormat::Clap,
            ..plugin("source")
        };
        b.insert(channel, source).unwrap();
        let slot = b.insert(channel, plugin(LOOPER_ID)).unwrap();
        let buses = ["A", "B"].map(|n| b.bus(n).unwrap());
        Song {
            b,
            seq,
            channel,
            slot,
            buses,
            first,
        }
    }

    /// The song with its loops going to `to`.
    fn routed(&self, to: [Option<Output>; 2]) -> Document {
        self.edited(to, |_| ())
    }

    fn edited(&self, to: [Option<Output>; 2], edit: impl FnOnce(&mut Builder)) -> Document {
        let mut b = Builder::from_doc(self.b.doc().clone());
        for (loop_, output) in (0u8..).zip(to) {
            b.run(Command::Looper(LooperCmd::Set {
                slot: self.slot,
                loop_,
                change: LoopChange::Output(output),
            }))
            .unwrap();
        }
        edit(&mut b);
        b.finish()
    }

    fn bus(&self, k: usize) -> Option<Output> {
        Some(Output::Bus(self.buses[k]))
    }
}

struct Rig {
    engine: Engine,
    out: OfflineBackend,
    knobs: Knobs,
    seq: SeqId,
    heard: Vec<f32>,
}

impl Rig {
    /// Plays `doc`, for blocks of up to 1024.
    fn new(song: &Song, doc: &Document) -> Rig {
        Rig::with(EngineConfig::new(SR), song, doc)
    }

    fn with(mut cfg: EngineConfig, song: &Song, doc: &Document) -> Rig {
        cfg.max_frames = 1024;
        let sinks = Box::new(OfflineSinks::new(1 << 12));
        let (mut engine, renderer) = Engine::new(cfg, sinks).unwrap();
        let knobs = Knobs::default();
        engine.set_insert_factory(Box::new(Parts(knobs.clone(), TestInserts::new())));
        engine.load(doc, song.seq).unwrap();
        let mut out = OfflineBackend::new(SR, 1024);
        out.start(renderer).unwrap();
        let mut rig = Rig {
            engine,
            out,
            knobs,
            seq: song.seq,
            heard: Vec::new(),
        };
        rig.block(64);
        rig.engine.play().unwrap();
        rig.block(64);
        assert_eq!(rig.engine.state(), PlayState::Playing);
        assert_eq!(rig.engine.graphs_applied(), 1);
        rig.calls();
        rig
    }

    fn load(&mut self, doc: &Document) {
        let report = self.engine.load(doc, self.seq).unwrap();
        assert_eq!(report.graph.error, None);
        assert!(report.graph.placeholders.is_empty());
    }

    fn block(&mut self, frames: u32) {
        self.out.block(frames);
        let (l, r) = self.out.output(frames);
        assert_eq!(l, r);
        self.heard.extend(l);
    }

    fn calls(&self) -> Vec<Call> {
        std::mem::take(&mut self.knobs.calls.lock().unwrap())
    }

    /// Plays blocks of `frames` until another graph is taken; how many came
    /// before the one that took it.
    fn until_taken(&mut self, frames: u32) -> usize {
        let before = self.engine.graphs_applied();
        for n in 0..2000 {
            self.block(frames);
            if self.engine.graphs_applied() > before {
                return n;
            }
        }
        panic!("the graph is never taken");
    }

    fn no_faults(&self) {
        assert!(
            self.engine.faults().is_empty(),
            "{:?}",
            self.engine.faults().names()
        );
        assert_eq!(self.engine.counters().swaps_deferred, 0);
    }

    fn level(&self) -> f32 {
        *self.heard.last().unwrap()
    }
}

/// What `doc` sounds like: the source does not change.
fn level_of(song: &Song, doc: &Document) -> f32 {
    let mut rig = Rig::new(song, doc);
    rig.block(1024);
    assert!(rig.level() > 0.1);
    rig.level()
}

fn largest_step(heard: &[f32]) -> f32 {
    heard
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0, f32::max)
}

/// The most that two loops fading at once can move the mix in a frame.
const STEP: f32 = (0.125 + 0.25) / FADE as f32;

#[test]
fn a_changed_route_waits_for_the_fade() {
    let song = Song::new();
    let ways = [None, Some(Output::Master), song.bus(0), song.bus(1)];
    for (frames, blocks) in [(64, 4), (480, 1), (1024, 1), (1, 240), (239, 2), (240, 1)] {
        for (from, to) in [(0, 1), (0, 2), (2, 3), (2, 1), (3, 0)] {
            let what = format!("{frames}: {from} to {to}");
            let docs = [from, to].map(|k| song.routed([ways[k], None]));
            let mut rig = Rig::new(&song, &docs[0]);
            rig.load(&docs[1]);
            assert_eq!(rig.until_taken(frames), blocks, "{what}");
            rig.no_faults();
            assert_eq!(rig.calls(), [Call::Close(0, true), Call::Open], "{what}");
            for _ in 0..2 {
                rig.block(1024);
            }
            assert!(largest_step(&rig.heard[1..]) < STEP, "{what}");
            let end = level_of(&song, &docs[1]);
            assert!((rig.level() - end).abs() < 1e-6, "{what}");
        }
    }
}

/// The wait is the fade at the device's rate, in whole frames.
#[test]
fn the_wait_goes_by_the_rate() {
    let song = Song::new();
    let to = song.routed([song.bus(0), None]);
    for (rate, frames) in [(44_100.0, 221), (96_000.0, 480), (192_000.0, 960)] {
        let mut rig = Rig::with(EngineConfig::new(rate), &song, &song.routed([None; 2]));
        rig.load(&to);
        assert_eq!(rig.until_taken(1), frames, "{rate}");
    }
}

/// Both loops change: both are closed, though the first sounds.
#[test]
fn every_changed_port_is_closed() {
    let song = Song::new();
    let mut rig = Rig::new(&song, &song.routed([None, song.bus(1)]));
    rig.load(&song.routed([song.bus(0), Some(Output::Master)]));
    assert_eq!(rig.until_taken(64), 4);
    let closed = [Call::Close(0, true), Call::Close(1, true), Call::Open];
    assert_eq!(rig.calls(), closed);
    rig.block(1024);
    assert!(largest_step(&rig.heard[1..]) < STEP);
}

/// Two loopers, each with a loop that goes elsewhere: both fade, in one wait.
#[test]
fn two_loopers_change_in_one_load() {
    let mut song = Song::new();
    let other = song.b.bus("More loops").unwrap();
    let source = PluginRef {
        format: PluginFormat::Clap,
        ..plugin("source")
    };
    song.b.insert(other, source).unwrap();
    let second = song.b.insert(other, plugin(LOOPER_ID)).unwrap();
    let to = song.edited([song.bus(0), None], |b| {
        b.run(Command::Looper(LooperCmd::Set {
            slot: second,
            loop_: 1,
            change: LoopChange::Output(song.bus(1)),
        }))
        .unwrap();
    });
    let mut rig = Rig::new(&song, &song.routed([None; 2]));
    rig.load(&to);
    assert_eq!(rig.until_taken(64), 4);
    let closed = [Call::Close(0, true), Call::Close(1, true)];
    assert_eq!(rig.calls(), [closed, [Call::Open; 2]].concat());
    rig.block(1024);
    assert!(largest_step(&rig.heard[1..]) < STEP);
    assert!((rig.level() - level_of(&song, &to)).abs() < 1e-6);
}

#[test]
fn other_swaps_do_not_wait() {
    let song = Song::new();
    let to = [song.bus(0), Some(Output::Master)];
    let mut rig = Rig::new(&song, &song.routed(to));
    let fader = song.edited(to, |b| {
        let (strip, gain_db) = (song.channel, -6.0);
        b.mixer(MixerCmd::SetGain { strip, gain_db }).unwrap();
    });
    let insert = song.edited(to, |b| {
        b.insert(song.channel, TestInserts::plugin("gain=0.5"))
            .unwrap();
    });
    // Every strip after it has another place in the graph then.
    let places = song.edited(to, |b| {
        let strip = song.first;
        b.mixer(MixerCmd::RemoveBus { strip }).unwrap();
    });
    let bus = song.edited(to, |b| {
        b.bus("C").unwrap();
    });
    let moved = song.edited(to, |b| {
        let (slot, strip) = (song.slot, song.channel);
        let index = 0;
        b.mixer(MixerCmd::MoveInsert { slot, strip, index })
            .unwrap();
    });
    let removed = song.edited(to, |b| {
        b.mixer(MixerCmd::RemoveInsert { slot: song.slot }).unwrap();
    });
    for (what, doc) in [
        ("the same", &song.routed(to)),
        ("a fader", &fader),
        ("an insert", &insert),
        ("another place", &places),
        ("the first place again", &song.routed(to)),
        ("another bus", &bus),
        ("the looper's place", &moved),
        ("no looper", &removed),
        ("a new looper", &song.routed(to)),
    ] {
        rig.load(doc);
        assert_eq!(rig.until_taken(64), 0, "{what}");
        let closed = rig.calls().iter().any(|c| matches!(c, Call::Close(..)));
        assert!(!closed, "{what}");
        rig.no_faults();
    }
}

/// It is not waited for, but it is closed: it must be opened again.
#[test]
fn a_silent_loop_does_not_wait() {
    let song = Song::new();
    let to = song.routed([song.bus(0), song.bus(1)]);
    let mut rig = Rig::new(&song, &song.routed([None; 2]));
    set(&rig.knobs.silent, true);
    rig.block(64);
    rig.load(&to);
    assert_eq!(rig.until_taken(64), 0);
    let closed = [Call::Close(0, false), Call::Close(1, false), Call::Open];
    assert_eq!(rig.calls(), closed);
    rig.block(64);
    assert_eq!(rig.level(), 0.0);
    // At its level from the first frame on, as always.
    set(&rig.knobs.silent, false);
    rig.block(64);
    let end = level_of(&song, &to);
    let last = &rig.heard[rig.heard.len() - 64..];
    assert!(last.iter().all(|x| (x - end).abs() < 1e-6), "{last:?}");
}

#[test]
fn stop_and_locate_behind_a_swap_run_in_order_and_soon() {
    let song = Song::new();
    for frames in [1, 64, 100, 1024] {
        let mut rig = Rig::new(&song, &song.routed([None; 2]));
        rig.load(&song.routed([song.bus(0), None]));
        rig.engine.stop().unwrap();
        rig.engine.locate_frame(30_000).unwrap();
        // The fade rounded up to a block, and not a block more.
        for _ in 0..FADE.div_ceil(frames as usize) {
            rig.block(frames);
            assert_eq!(rig.engine.graphs_applied(), 1, "{frames}");
            assert_eq!(rig.engine.state(), PlayState::Playing, "{frames}");
            assert!(rig.engine.transport_frames() < 30_000, "{frames}");
        }
        rig.block(frames);
        assert_eq!(rig.engine.state(), PlayState::Stopped, "{frames}");
        assert_eq!(rig.engine.graphs_applied(), 2, "{frames}");
        assert_eq!(rig.engine.transport_frames(), 30_000, "{frames}");
        rig.no_faults();
    }
}

/// With the transport stopped blocks still come, and the wait ends.
#[test]
fn a_stopped_song_changes_too() {
    let song = Song::new();
    let mut rig = Rig::new(&song, &song.routed([None; 2]));
    rig.engine.stop().unwrap();
    rig.block(64);
    rig.calls();
    rig.load(&song.routed([song.bus(0), None]));
    assert_eq!(rig.until_taken(64), 4);
    assert_eq!(rig.calls(), [Call::Close(0, true), Call::Open]);
}

#[test]
fn a_late_or_bypassed_looper_cannot_hold_the_queue() {
    let song = Song::new();
    let plain = [None; 2];
    let to = [song.bus(0), None];
    let bypass = |b: &mut Builder| {
        let (slot, bypass) = (song.slot, true);
        b.mixer(MixerCmd::SetBypass { slot, bypass }).unwrap();
    };

    // It never says that it is silent.
    let mut rig = Rig::new(&song, &song.routed(plain));
    set(&rig.knobs.stubborn, true);
    rig.load(&song.routed(to));
    assert_eq!(rig.until_taken(64), 4, "stubborn");

    // It is bypassed already.
    let mut rig = Rig::new(&song, &song.edited(plain, bypass));
    set(&rig.knobs.stubborn, true);
    rig.load(&song.edited(to, bypass));
    assert_eq!(rig.until_taken(64), 0, "bypassed");
    assert_eq!(rig.calls(), [Call::Close(0, true), Call::Open]);

    // It is bypassed, or goes, while the change waits.
    let removed = song.edited(plain, |b| {
        b.mixer(MixerCmd::RemoveInsert { slot: song.slot }).unwrap();
    });
    for next in [song.edited(to, bypass), removed] {
        let mut rig = Rig::new(&song, &song.routed(plain));
        rig.load(&song.routed(to));
        rig.block(64);
        rig.load(&next);
        assert_eq!(rig.until_taken(64), 3);
        assert_eq!(rig.engine.graphs_applied(), 3);
    }

    // It breaks down, and is bypassed for that in the middle of the wait.
    let mut rig = Rig::new(&song, &song.routed(plain));
    set(&rig.knobs.breaks, true);
    rig.load(&song.routed(to));
    assert_eq!(rig.until_taken(8), 30, "broken");
    assert_eq!(rig.engine.plugin_faults(), [song.slot]);
    // Later changes find it broken already.
    set(&rig.knobs.stubborn, true);
    rig.calls();
    rig.load(&song.routed(plain));
    assert_eq!(rig.until_taken(64), 0, "broken already");
    assert_eq!(rig.calls(), [Call::Close(0, true), Call::Open]);
}

/// Blocks that are lost to a looper that hangs count as well.
#[test]
fn missed_deadlines_do_not_hold_the_queue() {
    let song = Song::new();
    let mut cfg = EngineConfig::new(SR);
    cfg.workers = 1;
    // Blocks of 64: about 0.5 s, far more than a block needs.
    cfg.deadline = Some(400.0);
    let mut rig = Rig::with(cfg, &song, &song.routed([None; 2]));
    rig.engine.set_callback_helps(false);
    rig.block(64);
    rig.load(&song.routed([song.bus(0), None]));
    set(&rig.knobs.stalls, true);
    for _ in 0..4 {
        rig.block(64);
    }
    let c = rig.engine.counters();
    assert_eq!((c.deadline_misses, c.busy_blocks), (1, 3));
    assert_eq!(rig.engine.graphs_applied(), 1);
    set(&rig.knobs.stalls, false);
    // The first block that finds it done takes the graph.
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        let busy = rig.engine.counters().busy_blocks;
        rig.block(64);
        if rig.engine.counters().busy_blocks == busy {
            break;
        }
        assert!(Instant::now() < until, "it still hangs");
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(rig.engine.graphs_applied(), 2);
}

/// The device goes in the middle of the wait, and another comes.
#[test]
fn a_device_that_goes_away_leaves_the_rest_of_the_wait() {
    let song = Song::new();
    let to = song.routed([song.bus(0), None]);
    let mut rig = Rig::new(&song, &song.routed([None; 2]));
    rig.load(&to);
    rig.block(64);
    rig.block(64);
    let mut renderer = rig.out.stop().unwrap();
    renderer.prepare(2048);
    rig.out = OfflineBackend::new(SR, 2048);
    rig.out.start(renderer).unwrap();
    assert_eq!(rig.until_taken(64), 2);
    rig.block(1024);
    assert!((rig.level() - level_of(&song, &to)).abs() < 1e-6);
}

#[test]
fn ten_changes_in_a_second_end_open() {
    let song = Song::new();
    let ways = [song.bus(0), Some(Output::Master), song.bus(1), None];
    // 75 blocks of 64 are a tenth of a second.
    let mut rig = Rig::new(&song, &song.routed([None; 2]));
    let mut last = None;
    for k in 0..10 {
        let doc = song.routed([ways[k % 4], ways[(k + 1) % 4]]);
        rig.load(&doc);
        for _ in 0..75 {
            rig.block(64);
        }
        last = Some(doc);
    }
    assert_eq!(rig.engine.graphs_applied(), 11);
    assert!(largest_step(&rig.heard[1..]) < STEP);
    assert!((rig.level() - level_of(&song, &last.unwrap())).abs() < 1e-6);
    rig.no_faults();
}

/// Changes that queue up behind one another take one wait, not one each: the
/// loops are closed until the last of them is taken.
#[test]
fn changes_that_come_at_once_wait_once() {
    let song = Song::new();
    let ways = [song.bus(0), Some(Output::Master), song.bus(1), None];
    let mut rig = Rig::new(&song, &song.routed([None; 2]));
    for k in 0..10 {
        rig.load(&song.routed([ways[k % 4], None]));
        if k == 0 {
            rig.block(64);
        }
    }
    rig.engine.stop().unwrap();
    assert_eq!(rig.until_taken(64), 3);
    assert_eq!(rig.engine.graphs_applied(), 11);
    assert_eq!(rig.engine.state(), PlayState::Stopped);
    assert_eq!(rig.calls().last(), Some(&Call::Open));
    rig.block(1024);
    assert!(largest_step(&rig.heard[1..]) < STEP);
    let end = level_of(&song, &song.routed([ways[1], None]));
    assert!((rig.level() - end).abs() < 1e-6);
}

/// The second change is of the other loop, which still sounds: it is faded
/// out too, and no loop comes back in between.
#[test]
fn a_second_change_of_the_other_loop_is_faded_too() {
    let song = Song::new();
    let both = song.routed([song.bus(0), song.bus(1)]);
    let mut rig = Rig::new(&song, &song.routed([None; 2]));
    rig.load(&song.routed([song.bus(0), None]));
    rig.load(&both);
    assert_eq!(rig.until_taken(64), 4);
    assert_eq!(rig.until_taken(64), 3);
    rig.block(1024);
    assert!(largest_step(&rig.heard[1..]) < STEP);
    assert!((rig.level() - level_of(&song, &both)).abs() < 1e-6);
}

#[test]
fn a_full_retire_ring_still_defers() {
    let song = Song::new();
    let docs = [song.routed([None; 2]), song.routed([song.bus(0), None])];
    let mut rig = Rig::new(&song, &docs[0]);
    rig.engine.pause_collector(true);
    std::thread::sleep(Duration::from_millis(50));
    // Each load retires a schedule and a graph.
    for _ in 0..RETIRE_CAPACITY / 2 {
        rig.load(&docs[0]);
        assert_eq!(rig.until_taken(64), 0);
    }
    rig.no_faults();
    rig.calls();
    rig.load(&docs[1]);
    for _ in 0..10 {
        rig.block(64);
    }
    assert!(rig.engine.faults().contains(Faults::SWAP_DEFERRED));
    assert_eq!(rig.engine.counters().swaps_deferred, 10);
    // It plays on meanwhile.
    assert_eq!(rig.calls(), []);
    rig.engine.pause_collector(false);
    let until = Instant::now() + Duration::from_secs(20);
    while rig.calls().is_empty() {
        std::thread::sleep(Duration::from_millis(5));
        rig.block(64);
        assert!(Instant::now() < until, "the swap stays deferred");
    }
    assert_eq!(rig.until_taken(64), 3);
    assert_eq!(rig.calls(), [Call::Open]);
    rig.block(1024);
    assert!(largest_step(&rig.heard[1..]) < STEP);
    assert!((rig.level() - level_of(&song, &docs[1])).abs() < 1e-6);
}
