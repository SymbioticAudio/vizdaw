//! Counts allocations on the render path with the mixer graph and worker
//! threads: the callback thread is armed around `OfflineBackend::block`,
//! and every worker arms itself around each job (`set_arm_workers`).

use core_engine::backend::AudioBackend;
use core_engine::engine::{Engine, EngineConfig, find_sequence};
use core_engine::fixtures::{Builder, demo_document};
use core_engine::graph::{
    EffectNode, Graph, GraphSpec, InputSpec, InsertFactory, InsertInit, InsertSpec, NodeSpec,
    Runner, StripSpec, Tap, TestInserts, TestMode, TestNode, plan,
};
use core_engine::offline::{OfflineBackend, OfflineSinks};
use core_engine::pool::StdPlatform;
use core_engine::render::{Faults, RETIRE_CAPACITY};
use core_engine::rt_check::{self, CountingAlloc};
use core_engine::schedule::BuiltinRoute;
use core_model::automation::{AutomationTarget, fader_norm};
use core_model::command::looper::{LoopChange, LooperCmd};
use core_model::command::{Command, GroupCmd, MixerCmd};
use core_model::document::Document;
use core_model::event::{EventBody, EventSpec};
use core_model::ids::{AnyId, PluginInstanceId, SeqId, StripId, VcaId};
use core_model::looper::LOOPER_ID;
use core_model::mixer::{
    AuxSend, Output, ParamId, PluginFormat, PluginRef, PluginSlot, StripKind, Swatch,
};
use core_model::time::Tick;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

#[global_allocator]
static ALLOC: CountingAlloc = CountingAlloc;

/// The allocation counter is global: one test at a time.
static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}

fn armed_block(b: &mut OfflineBackend, frames: u32) {
    rt_check::arm();
    b.block(frames);
    rt_check::disarm();
}

/// The demo with: an EQ (gain and latency), a gain/latency insert and a NaN insert (it faults after
/// 16 blocks) on the synth, a post send to "Verb" (noise, latency 200) whose
/// second insert adds the synth's sidechain, and a pre-fader send to "Dry".
/// `master_db` and `param` (an insert parameter overlay) change values only;
/// `extra_bus` changes the graph's shape.
fn mixed(master_db: f64, param: f64, extra_bus: bool) -> (Document, SeqId) {
    let doc = demo_document().unwrap();
    let song = find_sequence(&doc, "Song").unwrap();
    let mut b = Builder::from_doc(doc);
    let synth = b.strip_of(StripKind::BuiltinSynth).unwrap();
    let verb = b.bus("Verb").unwrap();
    let dry = b.bus("Dry").unwrap();
    let gain = b
        .insert(synth, TestInserts::plugin("gain=0.7,latency=33"))
        .unwrap();
    b.insert(synth, TestInserts::plugin("nan")).unwrap();
    // The EQ slot renders first in the synth's chain (plan 7b Ruling 9):
    // its path is the inserts', proven allocation-free here too (B1 M2).
    b.mixer(MixerCmd::SetEq {
        strip: synth,
        plugin: Some(TestInserts::plugin("gain=0.9,latency=17")),
    })
    .unwrap();
    b.insert(verb, TestInserts::plugin("noise=3,latency=200"))
        .unwrap();
    let sc = b.insert(verb, TestInserts::plugin("sc")).unwrap();
    b.mixer(MixerCmd::SetSidechain {
        slot: sc,
        source: Some(synth),
    })
    .unwrap();
    b.mixer(MixerCmd::SetPluginParams {
        slot: gain,
        params: vec![(ParamId(1), param)],
    })
    .unwrap();
    b.mixer(MixerCmd::AddSend {
        strip: synth,
        send: AuxSend::new(verb),
    })
    .unwrap();
    let mut pre = AuxSend::new(dry);
    pre.pre_fader = true;
    b.mixer(MixerCmd::AddSend {
        strip: synth,
        send: pre,
    })
    .unwrap();
    b.mixer(MixerCmd::SetGain {
        strip: StripId(0),
        gain_db: master_db,
    })
    .unwrap();
    if extra_bus {
        b.bus("Extra").unwrap();
    }
    let doc = b.finish();
    assert!(
        doc.mixer().strip(synth).is_ok_and(|s| s.eq.is_some()),
        "the synth has its EQ"
    );
    (doc, song)
}

/// Plays `blocks` blocks of the full graph on `workers` workers, swapping
/// in a value-only variant every 300 blocks and a structural one every 700
/// (its delay lines are new; its instances are adopted). Asserts nothing
/// allocated, every swap was applied, and (when the callback does not
/// help) that workers rendered nodes.
fn play_graph(workers: usize, callback_helps: bool, blocks: u32) {
    let (doc, song) = mixed(0.0, 0.0, false);
    let (quieter, _) = mixed(-3.0, 0.5, false);
    let (wider, _) = mixed(-3.0, 0.5, true);
    let mut cfg = EngineConfig::new(48_000.0);
    cfg.workers = workers;
    cfg.route = BuiltinRoute::Both;
    cfg.loudness = true;
    let sinks = OfflineSinks::new(1 << 20).with_tone();
    let log = sinks.log();
    let (mut engine, renderer) = Engine::new(cfg, Box::new(sinks)).unwrap();
    engine.set_insert_factory(Box::new(TestInserts::new()));
    engine.set_callback_helps(callback_helps);
    engine.load(&doc, song).unwrap();
    let mut b = OfflineBackend::new(48_000.0, 512);
    b.start(renderer).unwrap();
    b.reserve(4096);
    engine.set_loop(true).unwrap();
    engine.play().unwrap();
    let before = rt_check::count();
    let steps = engine.worker_steps();
    let mut loads = 0u64;
    for i in 0..blocks {
        if i % 300 == 150 {
            engine
                .load(if i % 600 == 150 { &quieter } else { &doc }, song)
                .unwrap();
            loads += 1;
        }
        if i % 700 == 350 {
            engine.load(&wider, song).unwrap();
            loads += 1;
        }
        armed_block(&mut b, 1 + (i * 37) % 1024);
        if i % 100 == 0 {
            log.drain();
        }
    }
    assert_eq!(
        rt_check::count() - before,
        0,
        "allocations while playing the graph"
    );
    // Every load's graph was swapped in (plus the first one), none rejected.
    assert!(
        engine.graphs_applied() > loads,
        "{} graphs for {loads} loads",
        engine.graphs_applied()
    );
    assert!(engine.faults().contains(Faults::PLUGIN_FAULT));
    assert_eq!(engine.plugin_faults().len(), 1);
    if !callback_helps {
        assert!(
            engine.worker_steps() - steps >= u64::from(blocks),
            "workers rendered {} nodes",
            engine.worker_steps() - steps
        );
    }
    drop(b.stop().unwrap());
    drop(engine);
}

/// 0 noise → 1 a channel whose second insert has two ports; those `routed`
/// → 2 a bus, late by 100; a delay of 40 after them, which `bypass` bypasses
/// with the ports' insert; 3 master.
fn tapped(routed: &[u16], bypass: bool) -> GraphSpec {
    let input = |from, tap| InputSpec {
        from,
        tap,
        gain: 1.0,
    };
    let insert = |n: u64, latency, bypass| InsertSpec {
        instance: Some(PluginInstanceId(n)),
        latency,
        bypass,
        sidechain: None,
    };
    let strip = |inputs, inserts| {
        NodeSpec::Strip(StripSpec {
            inputs,
            inserts,
            ..StripSpec::new(None)
        })
    };
    let ports = routed.iter().map(|&port| {
        let insert = 1;
        input(1, Tap::Insert { insert, port })
    });
    GraphSpec {
        nodes: vec![
            strip(vec![], vec![insert(0, 0, false)]),
            strip(
                vec![input(0, Tap::Post)],
                vec![
                    insert(1, 30, false),
                    insert(2, 7, bypass),
                    insert(3, 40, bypass),
                ],
            ),
            strip(ports.collect(), vec![insert(4, 100, false)]),
            strip(vec![input(1, Tap::Post), input(2, Tap::Post)], vec![]),
        ],
        master: 3,
    }
}

/// Plays taps at an insert over `workers` threads beside this one. Every 50
/// blocks another graph comes: the insert is bypassed and comes back, a tap
/// goes and is added again. Neither the blocks nor the swaps allocate.
fn play_taps(workers: usize) {
    let graph = |routed: &[u16], bypass, first: bool| {
        let spec = tapped(routed, bypass);
        let p = plan(&spec, 96_000).unwrap();
        Graph::build(&spec, &p, 1024, |i, s| {
            if !first {
                return InsertInit::Adopt(i);
            }
            let noise = TestMode::Noise {
                seed: 1,
                level: 0.25,
            };
            let mode = if i == 0 { noise } else { TestMode::Gain(1.0) };
            InsertInit::Fresh(Box::new(TestNode::new(mode, s.latency).with_ports(1024)))
        })
    };
    let first = graph(&[0, 1], false, true);
    let mut r = Runner::parallel(first, workers, Arc::new(StdPlatform)).unwrap();
    let (mut left, mut right) = (vec![0.0f32; 1024], vec![0.0f32; 1024]);
    let before = rt_check::count();
    let mut heard = 0;
    let turns: [(&[u16], bool); 4] = [
        (&[0, 1], true),
        (&[0, 1], false),
        (&[1], false),
        (&[], false),
    ];
    for i in 0..1000usize {
        if i % 50 == 49 {
            let (routed, bypass) = turns[i / 50 % turns.len()];
            let next = graph(routed, bypass, false);
            rt_check::arm();
            let old = r.replace_graph(next);
            rt_check::disarm();
            drop(old);
        }
        let n = 1 + (i * 37) % 1024;
        rt_check::arm();
        let done = r.block(n as u32, &mut left[..n], &mut right[..n]);
        rt_check::disarm();
        assert!(done);
        heard += left[..n].iter().filter(|x| **x != 0.0).count();
    }
    assert_eq!(
        rt_check::count() - before,
        0,
        "allocations with taps at an insert"
    );
    assert!(heard > 400_000, "{heard} frames sound");
}

/// The counter is global: the tests take `serial`.
#[test]
fn graph_render_path_never_allocates() {
    let _g = serial();
    rt_check::set_arm_workers(true);
    // The counter works on this thread.
    let before = rt_check::count();
    rt_check::arm();
    drop(Vec::<u8>::with_capacity(10));
    rt_check::disarm();
    assert_eq!(rt_check::count() - before, 2);

    let (doc, song) = mixed(0.0, 0.0, false);
    let (quieter, _) = mixed(-3.0, 0.5, false);
    let (wider, _) = mixed(-3.0, 0.5, true);

    // Phase 1: both routes, 3000 blocks of varying size, callback helping;
    // then 1500 blocks where only the workers render nodes.
    play_graph(3, true, 3000);
    play_graph(3, false, 1500);

    // Phase 2: graph swaps with the retire ring full (deferred swaps),
    // value-only and structural. Each load queues three commands and each
    // applied swap retires two items, so the retire ring is full after
    // `RETIRE_CAPACITY / 2` blocks; resuming two blocks later keeps the
    // command ring from refusing a load, and stopping ten blocks after that
    // keeps the loop from outrunning the collector (it frees every 10 ms).
    let mut cfg = EngineConfig::new(48_000.0);
    cfg.workers = 3;
    cfg.route = BuiltinRoute::Both;
    let sinks = OfflineSinks::new(1 << 20).with_tone();
    let log = sinks.log();
    let (mut engine, renderer) = Engine::new(cfg, Box::new(sinks)).unwrap();
    engine.set_insert_factory(Box::new(TestInserts::new()));
    engine.load(&doc, song).unwrap();
    let mut b = OfflineBackend::new(48_000.0, 512);
    b.start(renderer).unwrap();
    b.reserve(4096);
    engine.set_loop(true).unwrap();
    engine.play().unwrap();
    for _ in 0..20 {
        armed_block(&mut b, 256);
    }
    let before = rt_check::count();
    let applied = engine.graphs_applied();
    engine.pause_collector(true);
    // Two retire entries per load: the ring fills after
    // `RETIRE_CAPACITY / 2` loads.
    let fill = RETIRE_CAPACITY / 2;
    for i in 0..fill + 10 {
        if i == fill + 2 {
            engine.pause_collector(false);
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        engine.load([&quieter, &wider, &doc][i % 3], song).unwrap();
        armed_block(&mut b, 256);
    }
    assert!(engine.counters().swaps_deferred >= 1);
    assert_eq!(
        rt_check::count() - before,
        0,
        "allocations during graph swaps"
    );
    // Let the deferred swaps land, then check they all did.
    let drain = std::time::Instant::now();
    while engine.graphs_applied() - applied < (fill + 10) as u64 && drain.elapsed().as_secs() < 5 {
        armed_block(&mut b, 256);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert_eq!(
        rt_check::count() - before,
        0,
        "allocations draining deferred swaps"
    );
    assert_eq!(
        engine.graphs_applied() - applied,
        (fill + 10) as u64,
        "swaps applied"
    );
    log.drain();
    drop(b.stop().unwrap());
    drop(engine);

    // Phase 3: a stalled insert on a worker misses the deadline; the next
    // blocks find it busy; then it recovers.
    let flag = Arc::new(AtomicBool::new(false));
    let (stalled, seq) = {
        let mut b = Builder::from_doc(demo_document().unwrap());
        let synth = b.strip_of(StripKind::BuiltinSynth).unwrap();
        b.insert(synth, TestInserts::plugin("stall")).unwrap();
        let song = find_sequence(b.doc(), "Song").unwrap();
        (b.finish(), song)
    };
    let mut cfg = EngineConfig::new(48_000.0);
    cfg.workers = 1;
    // 40 blocks of 512 frames: about 430 ms, a wide margin for normal
    // blocks on a loaded machine; the stalled node waits for the flag.
    cfg.deadline = Some(40.0);
    let (mut engine, renderer) = Engine::new(cfg, Box::new(OfflineSinks::new(1 << 16))).unwrap();
    engine.set_insert_factory(Box::new(TestInserts::with_stall(Arc::clone(&flag))));
    engine.set_callback_helps(false);
    engine.load(&stalled, seq).unwrap();
    let mut b = OfflineBackend::new(48_000.0, 512);
    b.start(renderer).unwrap();
    engine.play().unwrap();
    let before = rt_check::count();
    for _ in 0..3 {
        armed_block(&mut b, 512);
    }
    let c = engine.counters();
    assert!(c.deadline_misses >= 1, "{c:?}");
    flag.store(true, Ordering::Release);
    // Wait (up to 2 s) for a block that neither misses nor finds the
    // stalled node still running: the insert recovered.
    let mut recovered = false;
    for _ in 0..2000 {
        let c = engine.counters();
        armed_block(&mut b, 512);
        let d = engine.counters();
        if d.deadline_misses == c.deadline_misses
            && d.busy_blocks == c.busy_blocks
            && c.busy_blocks >= 1
        {
            recovered = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let c = engine.counters();
    assert!(c.busy_blocks >= 1, "{c:?}");
    assert!(recovered, "the stalled insert never recovered: {c:?}");
    assert_eq!(
        rt_check::count() - before,
        0,
        "allocations on the deadline path"
    );
    drop(b.stop().unwrap());
    drop(engine);

    // Phase 4 (5d-1 Task 11 parked): a MIDI-destination target released
    // while its note sounds sends the note's off from `RemoveSink`, on the
    // render thread, without allocating.
    let port = |name: &str| core_engine::backend::MidiPortInfo {
        name: name.into(),
        short: String::new(),
        unique_id: None,
    };
    let port_doc = |name: &str| {
        let mut b = Builder::new();
        let d = b.dest("Synth", name, 0).unwrap();
        let (seq, lane) = b.sequence("S", "L", Some(d)).unwrap();
        b.notes(seq, lane, &[(0, 60, 0x8000, 8 * core_engine::fixtures::Q)])
            .unwrap();
        (b.finish(), seq)
    };
    let (on0, seq) = port_doc("Port 0");
    let (on1, _) = port_doc("Port 1");
    let sinks = OfflineSinks::new(1 << 16).with_ports(vec![port("Port 0"), port("Port 1")]);
    let log = sinks.log();
    let (mut engine, renderer) = Engine::new(EngineConfig::new(48_000.0), Box::new(sinks)).unwrap();
    engine.load(&on0, seq).unwrap();
    let mut b = OfflineBackend::new(48_000.0, 512);
    b.start(renderer).unwrap();
    engine.play().unwrap();
    for _ in 0..4 {
        armed_block(&mut b, 512);
    }
    let first = log.drain();
    assert!(
        first.iter().any(|r| r.bytes() == [0x90, 60, 64]),
        "{first:?}"
    );
    let old = first.first().unwrap().target;
    let before = rt_check::count();
    // Nothing names port 0 now: its target is released.
    engine.load(&on1, seq).unwrap();
    for _ in 0..4 {
        armed_block(&mut b, 512);
    }
    assert_eq!(
        rt_check::count() - before,
        0,
        "allocations releasing a sounding target"
    );
    let offs = log.drain();
    assert!(
        offs.iter()
            .any(|r| r.target == old && r.bytes() == [0x80, 60, 0]),
        "{offs:?}"
    );
    drop(b.stop().unwrap());
    drop(engine);

    // Phase 5: the taps at an insert.
    play_taps(0);
    play_taps(3);
    rt_check::set_arm_workers(false);
}

/// The demo with 80 buses in a chain from the synth (each feeding the
/// next, the last to master) and 3 VCAs of 40 members each, overlapping
/// (VCA k holds buses 20k … 20k + 39), so buses 20 … 59 have two VCAs.
/// Bus 0's and bus 45's faders are automated, so every block commits the
/// controls, summing the VCAs.
/// Returns the document, the song and the VCAs.
fn vca_song() -> (Document, SeqId, Vec<VcaId>) {
    let doc = demo_document().unwrap();
    let song = find_sequence(&doc, "Song").unwrap();
    let mut b = Builder::from_doc(doc);
    let synth = b.strip_of(StripKind::BuiltinSynth).unwrap();
    let buses: Vec<StripId> = (0..80)
        .map(|i| b.bus(&format!("Bus {i}")).unwrap())
        .collect();
    let mut from = synth;
    for bus in &buses {
        b.mixer(MixerCmd::SetOutput {
            strip: from,
            output: Output::Bus(*bus),
        })
        .unwrap();
        from = *bus;
    }
    let mut vcas = Vec::new();
    for k in 0..3 {
        let members = buses[20 * k..20 * k + 40].to_vec();
        let r = b
            .run(Command::Groups(GroupCmd::NewVca {
                name: format!("V{k}"),
                colour: Swatch::Teal,
                members,
            }))
            .unwrap();
        let Some(AnyId::Vca(v)) = r.created.first().copied() else {
            panic!("no VCA: {:?}", r.created);
        };
        vcas.push(v);
    }
    let auto: Vec<EventSpec> = (0..64i64)
        .flat_map(|k| {
            [buses[0], buses[45]].map(|s| {
                EventSpec::new(
                    Tick(k * core_engine::fixtures::Q / 4),
                    EventBody::automation(
                        AutomationTarget::StripFader(s),
                        fader_norm(-(k % 12) as f64),
                    ),
                )
            })
        })
        .collect();
    let lane = b.lane(song, "Auto", None).unwrap();
    b.events(song, lane, auto).unwrap();
    (b.finish(), song, vcas)
}

/// Tasks 4 and 6: VCA offsets are summed on the audio thread without
/// allocating, across graph rebuilds (the new graph adopts the old one's
/// overrides and commits) and every block's commit.
#[test]
fn vca_graphs_never_allocate() {
    let _g = serial();
    rt_check::set_arm_workers(true);
    // The counter works on this thread.
    let before = rt_check::count();
    rt_check::arm();
    drop(Vec::<u8>::with_capacity(10));
    rt_check::disarm();
    assert_eq!(rt_check::count() - before, 2);
    let (doc, song, vcas) = vca_song();
    assert_eq!(doc.mixer().vcas().len(), 3);
    assert!(doc.mixer().vcas().values().all(|v| v.members.len() == 40));
    // Value-only variants: VCA levels, a VCA mute, a VCA solo.
    let variant = |i: usize| {
        let mut b = Builder::from_doc(doc.clone());
        let v = vcas[i % 3];
        let cmd = match i % 4 {
            0 => GroupCmd::SetVcaLevel {
                vca: v,
                gain_db: -(i as f64 % 20.0),
            },
            1 => GroupCmd::SetVcaMute { vca: v, mute: true },
            2 => GroupCmd::SetVcaSolo { vca: v, solo: true },
            _ => GroupCmd::SetVcaLevel {
                vca: v,
                gain_db: 3.0,
            },
        };
        b.run(Command::Groups(cmd)).unwrap();
        b.finish()
    };
    let docs: Vec<Document> = (0..8).map(variant).collect();
    let mut cfg = EngineConfig::new(48_000.0);
    cfg.workers = 2;
    let (mut engine, renderer) =
        Engine::new(cfg, Box::new(OfflineSinks::new(1 << 20).with_tone())).unwrap();
    engine.load(&doc, song).unwrap();
    let mut b = OfflineBackend::new(48_000.0, 512);
    b.start(renderer).unwrap();
    b.reserve(4096);
    engine.set_loop(true).unwrap();
    engine.play().unwrap();
    for _ in 0..10 {
        armed_block(&mut b, 256);
    }
    let before = rt_check::count();
    let applied = engine.graphs_applied();
    for i in 0..400u32 {
        if i % 50 == 25 {
            engine
                .load(&docs[(i / 50) as usize % docs.len()], song)
                .unwrap();
        }
        armed_block(&mut b, 1 + (i * 53) % 1024);
    }
    assert_eq!(
        rt_check::count() - before,
        0,
        "allocations with VCAs across rebuilds and commits"
    );
    assert!(
        engine.graphs_applied() - applied >= 8,
        "{} graphs applied",
        engine.graphs_applied() - applied
    );
    assert!(engine.faults().is_empty(), "{:?}", engine.faults().names());
    // The automation commits: the last graph holds the automated faders.
    let bus = |name: &str| {
        let m = doc.mixer();
        *m.strips()
            .values()
            .find(|s| s.name == name)
            .map(|s| &s.id)
            .unwrap()
    };
    let held = engine.overrides().unwrap();
    assert!(held.fader_db(bus("Bus 0")).is_some() && held.fader_db(bus("Bus 45")).is_some());
    drop(b.stop().unwrap());
    drop(engine);
    rt_check::set_arm_workers(false);
}

/// Looks like the looper, and is the test plug-in with two ports.
struct Loops(TestInserts);

impl InsertFactory for Loops {
    fn make(
        &mut self,
        slot: &PluginSlot,
        _: f64,
        max_frames: u32,
    ) -> Result<Box<dyn EffectNode>, String> {
        let id = match slot.plugin.id.as_str() {
            LOOPER_ID => "vizdaw.test:ports",
            other => other,
        };
        Ok(Box::new(self.0.parse(id, max_frames)?))
    }
}

/// An output of a loop changes every 20 blocks: the wait for its fade, the
/// swap and the opening allocate nothing, in the callback or a worker.
#[test]
fn a_changed_route_never_allocates() {
    let _g = serial();
    rt_check::set_arm_workers(true);
    let mut b = Builder::new();
    let (song, _) = b.sequence("Song", "Keys", None).unwrap();
    let channel = b.bus("Loops").unwrap();
    b.insert(channel, TestInserts::plugin("noise=1")).unwrap();
    let plugin = PluginRef {
        format: PluginFormat::Builtin,
        id: LOOPER_ID.into(),
        name: "Looper".into(),
        vendor: "VizDAW".into(),
        version: "1".into(),
    };
    let slot = b.insert(channel, plugin).unwrap();
    let bus = b.bus("Echo").unwrap();
    let doc = b.finish();
    let ways = [Some(Output::Bus(bus)), Some(Output::Master), None];
    let docs = ways.map(|output| {
        let mut b = Builder::from_doc(doc.clone());
        let (loop_, change) = (0, LoopChange::Output(output));
        b.run(Command::Looper(LooperCmd::Set {
            slot,
            loop_,
            change,
        }))
        .unwrap();
        b.finish()
    });
    let mut cfg = EngineConfig::new(48_000.0);
    cfg.workers = 2;
    let (mut engine, renderer) = Engine::new(cfg, Box::new(OfflineSinks::new(1 << 12))).unwrap();
    engine.set_insert_factory(Box::new(Loops(TestInserts::new())));
    engine.load(&doc, song).unwrap();
    let mut out = OfflineBackend::new(48_000.0, 512);
    out.start(renderer).unwrap();
    out.reserve(4096);
    for _ in 0..10 {
        armed_block(&mut out, 64);
    }
    let before = rt_check::count();
    let applied = engine.graphs_applied();
    for i in 0..600usize {
        if i % 20 == 0 {
            engine.load(&docs[i / 20 % 3], song).unwrap();
        }
        armed_block(&mut out, 64);
        // It waits for four blocks.
        let taken = i / 20 + usize::from(i % 20 >= 4);
        assert_eq!(engine.graphs_applied() - applied, taken as u64, "{i}");
    }
    assert_eq!(rt_check::count() - before, 0, "allocations at a swap");
    assert!(engine.faults().is_empty(), "{:?}", engine.faults().names());
    drop(out.stop().unwrap());
    drop(engine);
    rt_check::set_arm_workers(false);
}

/// Mutes and solos that routed loops hear at two other times than the
/// channel: reading them, cutting at them, a Stop between two and a new
/// graph allocate nothing.
#[test]
fn a_drawn_mute_of_a_routed_loop_never_allocates() {
    let _g = serial();
    rt_check::set_arm_workers(true);
    let mut b = Builder::new();
    let (song, lane) = b.sequence("Song", "Keys", None).unwrap();
    let channel = b.bus("Loops").unwrap();
    let plugin = PluginRef {
        format: PluginFormat::Builtin,
        id: LOOPER_ID.into(),
        name: "Looper".into(),
        vendor: "VizDAW".into(),
        version: "1".into(),
    };
    b.insert(channel, TestInserts::plugin("noise=1")).unwrap();
    let slot = b.insert(channel, plugin).unwrap();
    b.insert(channel, TestInserts::plugin("latency=300"))
        .unwrap();
    let bus = b.bus("Echo").unwrap();
    b.insert(bus, TestInserts::plugin("latency=500")).unwrap();
    for (loop_, output) in [(0, Output::Bus(bus)), (1, Output::Master)] {
        let change = LoopChange::Output(Some(output));
        b.run(Command::Looper(LooperCmd::Set {
            slot,
            loop_,
            change,
        }))
        .unwrap();
    }
    for i in 0..200i64 {
        let on = (i % 2) as f64;
        for (at, target) in [
            (i * 90, AutomationTarget::StripMute(channel)),
            (i * 130, AutomationTarget::StripSolo(bus)),
        ] {
            let body = EventBody::automation(target, on);
            b.event(song, lane, at, body).unwrap();
        }
    }
    let doc = b.finish();
    let mut cfg = EngineConfig::new(48_000.0);
    cfg.workers = 2;
    let (mut engine, renderer) = Engine::new(cfg, Box::new(OfflineSinks::new(1 << 12))).unwrap();
    engine.set_insert_factory(Box::new(Loops(TestInserts::new())));
    engine.load(&doc, song).unwrap();
    let mut out = OfflineBackend::new(48_000.0, 512);
    out.start(renderer).unwrap();
    out.reserve(4096);
    for _ in 0..10 {
        armed_block(&mut out, 64);
    }
    engine.play().unwrap();
    let before = rt_check::count();
    for i in 0..400usize {
        match i % 100 {
            40 => drop(engine.load(&doc, song).unwrap()),
            70 => engine.stop().unwrap(),
            80 => engine.play().unwrap(),
            _ => {}
        }
        armed_block(&mut out, 256);
    }
    assert_eq!(rt_check::count() - before, 0, "allocations at a mute");
    assert!(engine.faults().is_empty(), "{:?}", engine.faults().names());
    drop(out.stop().unwrap());
    drop(engine);
    rt_check::set_arm_workers(false);
}
