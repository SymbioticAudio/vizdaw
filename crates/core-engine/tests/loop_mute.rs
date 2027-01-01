//! An automated mute and the loops that have an output of their own (loop
//! outputs, Task 4b): how often a block is cut for it, and what a Stop
//! leaves. That it lands on its frame is heard in core-ffi's
//! `looper_routes.rs`, with the looper itself.

use core_engine::backend::{AudioBackend, StereoBuf};
use core_engine::engine::{Engine, EngineConfig};
use core_engine::fixtures::{Builder, Q};
use core_engine::graph::{EffectNode, InsertFactory, ProcessStatus, TestInserts};
use core_engine::offline::{OfflineBackend, OfflineSinks};
use core_model::automation::AutomationTarget;
use core_model::command::looper::{LoopChange, LooperCmd};
use core_model::command::{Command, MixerCmd};
use core_model::document::Document;
use core_model::event::EventBody;
use core_model::ids::{SeqId, StripId};
use core_model::looper::LOOPER_ID;
use core_model::mixer::{GAIN_FLOOR_DB, Output, PluginFormat, PluginRef, PluginSlot};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

const BEAT: usize = 24_000;
const BLOCK: u32 = 480;

/// The test plug-ins; the looper is the one with two ports, and counts its
/// runs.
struct Loops(Arc<AtomicU64>);

struct Counted(Arc<AtomicU64>, Box<dyn EffectNode>);

impl EffectNode for Counted {
    fn latency(&self) -> u32 {
        self.1.latency()
    }
    fn process(
        &mut self,
        frames: u32,
        io: &mut StereoBuf,
        key: Option<&StereoBuf>,
    ) -> ProcessStatus {
        self.0.fetch_add(1, Ordering::Relaxed);
        self.1.process(frames, io, key)
    }
    fn reset(&mut self) {
        self.1.reset();
    }
    fn set_ports(&mut self, mask: u8) {
        self.1.set_ports(mask);
    }
    fn read_port(&mut self, port: u16, out: &mut StereoBuf, frames: usize) -> bool {
        self.1.read_port(port, out, frames)
    }
    fn close_port(&mut self, port: u16) -> bool {
        self.1.close_port(port)
    }
    fn open_ports(&mut self) {
        self.1.open_ports();
    }
}

impl InsertFactory for Loops {
    fn make(&mut self, slot: &PluginSlot, _: f64, max: u32) -> Result<Box<dyn EffectNode>, String> {
        let test = TestInserts::new();
        if slot.plugin.id != LOOPER_ID {
            return Ok(Box::new(test.parse(&slot.plugin.id, max)?));
        }
        let ports = test.parse("vizdaw.test:ports", max)?;
        Ok(Box::new(Counted(Arc::clone(&self.0), Box::new(ports))))
    }
}

/// What is drawn on the lane.
#[derive(Clone, Copy, PartialEq)]
enum Lane {
    Nothing,
    Mute,
    /// Of a bus that has no part in this.
    Solo,
}

/// A channel of noise with a looper and, after it, a plug-in that delays by
/// 4800 frames. Its fader is down: only a routed Loop 1 is heard. `points`
/// are in frames.
fn song(routed: bool, lane: Lane, points: &[(usize, f64)]) -> (Document, SeqId) {
    let mut b = Builder::new();
    let (seq, auto) = b.sequence("Song", "Auto", None).unwrap();
    let strip: StripId = b.bus("Loops").unwrap();
    b.insert(strip, TestInserts::plugin("noise=1")).unwrap();
    let looper = PluginRef {
        format: PluginFormat::Builtin,
        id: LOOPER_ID.into(),
        name: "Looper".into(),
        vendor: "VizDAW".into(),
        version: "1".into(),
    };
    let slot = b.insert(strip, looper).unwrap();
    b.insert(strip, TestInserts::plugin("latency=4800"))
        .unwrap();
    let gain_db = GAIN_FLOOR_DB;
    b.mixer(MixerCmd::SetGain { strip, gain_db }).unwrap();
    let echo = b.bus("Echo").unwrap();
    let other = b.bus("Other").unwrap();
    if routed {
        let change = LoopChange::Output(Some(Output::Bus(echo)));
        b.run(Command::Looper(LooperCmd::Set {
            slot,
            loop_: 0,
            change,
        }))
        .unwrap();
    }
    let target = match lane {
        Lane::Nothing => return (b.finish(), seq),
        Lane::Mute => AutomationTarget::StripMute(strip),
        Lane::Solo => AutomationTarget::StripSolo(other),
    };
    for (frame, v) in points {
        let tick = *frame as i64 * Q / BEAT as i64;
        b.event(seq, auto, tick, EventBody::automation(target, *v))
            .unwrap();
    }
    (b.finish(), seq)
}

struct Play {
    engine: Engine,
    out: OfflineBackend,
    runs: Arc<AtomicU64>,
}

impl Play {
    fn new((doc, seq): (Document, SeqId)) -> Play {
        let runs = Arc::new(AtomicU64::new(0));
        let sinks = Box::new(OfflineSinks::new(64));
        let (mut engine, renderer) = Engine::new(EngineConfig::new(48_000.0), sinks).unwrap();
        engine.set_insert_factory(Box::new(Loops(Arc::clone(&runs))));
        engine.load(&doc, seq).unwrap();
        engine.set_loop(false).unwrap();
        let mut out = OfflineBackend::new(48_000.0, BLOCK);
        out.start(renderer).unwrap();
        out.reserve(4096);
        engine.play().unwrap();
        Play { engine, out, runs }
    }

    /// The loudest sample of the next `frames`, in whole blocks.
    fn loudest(&mut self, frames: usize) -> f32 {
        let mut most = 0.0f32;
        for _ in 0..frames / BLOCK as usize {
            self.out.block(BLOCK);
            let (l, _) = self.out.output(BLOCK);
            most = l.iter().fold(most, |m, x| m.max(x.abs()));
        }
        most
    }
}

/// A point cuts a block once more for a routed loop that hears it at another
/// time, and only then.
#[test]
fn only_a_routed_loop_cuts_more_often() {
    let points: Vec<_> = (0..8).map(|i| (6_100 * i, (i % 2) as f64)).collect();
    let runs = |routed, lane| {
        let mut play = Play::new(song(routed, lane, &points));
        play.loudest(4 * BEAT);
        play.runs.load(Ordering::Relaxed)
    };
    let blocks = (4 * BEAT / BLOCK as usize) as u64;
    assert_eq!(runs(false, Lane::Nothing), blocks);
    assert_eq!(runs(true, Lane::Nothing), blocks);
    for lane in [Lane::Mute, Lane::Solo] {
        // The first point is at the start, the others inside a block.
        assert_eq!(runs(false, lane), blocks + 7);
        assert_eq!(runs(true, lane), blocks + 14);
    }
}

/// The loop's bus hears the mute 4800 frames before the channel's output
/// does, and is itself heard 4800 frames later. A Stop between the two leaves
/// the loop as it leaves the channel, which is what the mixer shows.
#[test]
fn a_stop_leaves_the_loop_as_its_channel() {
    for (from, to) in [(0.0, 1.0), (1.0, 0.0)] {
        let points = [(0, from), (2 * BEAT, to)];
        let heard = |on: f64| on == 0.0;
        let played = |frames: usize| {
            let mut play = Play::new(song(true, Lane::Mute, &points));
            play.loudest(4_800);
            assert_eq!(play.loudest(frames - 4_800) > 0.0, heard(from));
            play
        };
        let mut on = played(2 * BEAT + 4_800);
        assert_eq!(on.loudest(2_400) > 0.0, heard(to), "played on");
        let mut stopped = played(2 * BEAT + 2_400);
        stopped.engine.stop().unwrap();
        stopped.loudest(2 * 4_800);
        assert_eq!(stopped.loudest(4_800) > 0.0, heard(from), "stopped");
    }
}
