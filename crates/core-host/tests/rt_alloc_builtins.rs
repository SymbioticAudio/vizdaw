//! Built-in effects render in a real graph without allocating (plug-in
//! suite spec §9): every registered unit as an insert, a keyed unit with a
//! sidechain from another strip, automation of every automatable
//! parameter and preset loads while it plays; and a looper through
//! recordings, edits and the end of its memory.

use core_dsp::looper::{LoopId, LoopState, Press};
use core_engine::backend::{AudioBackend, BlockInfo};
use core_engine::engine::{Engine, EngineConfig, find_sequence};
use core_engine::fixtures::{Builder, Q, demo_document};
use core_engine::offline::{OfflineBackend, OfflineSinks};
use core_engine::rt_check::{self, CountingAlloc};
use core_host::builtin::builtin_ref;
use core_host::builtin::looper::{LoopStore, LooperInstance, StoreEvent};
use core_host::{AudioProcessor, ParamOut, PluginHost, PluginInstance, ProcessCtx};
use core_model::automation::AutomationTarget;
use core_model::command::MixerCmd;
use core_model::event::{EventBody, EventSpec};
use core_model::ids::{MediaId, PluginInstanceId, SeqId};
use core_model::looper::{LoopLayer, LoopSet, LoopUnit};
use core_model::mixer::{AuxSend, ParamId, StripKind};
use core_model::time::Tick;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[global_allocator]
static ALLOC: CountingAlloc = CountingAlloc;

#[test]
fn builtins_render_without_allocating() {
    let doc = demo_document().unwrap();
    let song = find_sequence(&doc, "Song").unwrap();
    let mut b = Builder::from_doc(doc);
    let synth = b.strip_of(StripKind::BuiltinSynth).unwrap();
    let mut slots: Vec<(PluginInstanceId, &'static core_dsp::UnitDescriptor)> = Vec::new();
    // Each unit on its own bus, fed by a send: in parallel, so no chain
    // of boosts trips the engine's fault limit.
    for d in core_dsp::registry() {
        let bus = b.bus(&format!("Bus {}", d.id)).unwrap();
        b.mixer(MixerCmd::AddSend {
            strip: synth,
            send: AuxSend::new(bus),
        })
        .unwrap();
        let slot = b.insert(bus, builtin_ref(d.id).unwrap()).unwrap();
        slots.push((slot, d));
    }
    // A keyed unit on a bus, its key from the synth's strip.
    let target = b.bus("Target").unwrap();
    b.mixer(MixerCmd::AddSend {
        strip: synth,
        send: AuxSend::new(target),
    })
    .unwrap();
    let keyed = b.insert(target, builtin_ref("test-gain").unwrap()).unwrap();
    b.mixer(MixerCmd::SetSidechain {
        slot: keyed,
        source: Some(synth),
    })
    .unwrap();
    slots.push((keyed, core_dsp::descriptor("test-gain").unwrap()));
    // Every automatable parameter of every slot moves.
    for (k, (slot, d)) in slots.iter().enumerate() {
        for p in d.params.iter().filter(|p| p.automatable) {
            let lane = b
                .lane(song, &format!("{} {} {}", d.id, k, p.name), None)
                .unwrap();
            let points = (0..64i64)
                .map(|j| {
                    EventSpec::new(
                        Tick(j * Q / 2 + i64::from(p.id)),
                        EventBody::automation(
                            AutomationTarget::PluginParam(*slot, ParamId(u64::from(p.id))),
                            // 0 to 0.5: every range's lower half,
                            // with its extremes, stays musical.
                            (j % 5) as f64 / 8.0,
                        ),
                    )
                })
                .collect();
            b.events(song, lane, points).unwrap();
        }
    }
    let doc = b.finish();

    let mut host = PluginHost::new(48_000.0, 4096).unwrap();
    host.sync(&doc);
    let r = host.wait_ready(Duration::from_secs(60));
    assert_eq!(r.loaded.len(), slots.len(), "failed: {:?}", r.failed);
    let mut cfg = EngineConfig::new(48_000.0);
    cfg.workers = 3;
    let (mut engine, renderer) =
        Engine::new(cfg, Box::new(OfflineSinks::new(1 << 20).with_tone())).unwrap();
    engine.set_insert_factory(Box::new(host.factory()));
    let report = engine.load(&doc, song).unwrap();
    assert!(report.graph.placeholders.is_empty(), "{:?}", report.graph);
    let mut be = OfflineBackend::new(48_000.0, 512);
    be.start(renderer).unwrap();
    be.reserve(4096);
    engine.set_loop(true).unwrap();
    engine.play().unwrap();
    for _ in 0..8 {
        be.block(256);
    }
    rt_check::set_arm_workers(true);
    let before = rt_check::count();
    for i in 0..1500u32 {
        if i % 300 == 150 {
            // A preset load (the surface's stepping) on every slot.
            for (slot, d) in &slots {
                let n = d.presets.len();
                let inst = host.instance(*slot).unwrap();
                inst.load_preset((i as usize / 300) % n).unwrap();
            }
        }
        if i % 100 == 0 {
            let (slot, d) = slots[0];
            let p = d.params.iter().find(|p| p.automatable).unwrap();
            host.set_param(slot, ParamId(u64::from(p.id)), p.default);
        }
        rt_check::arm();
        be.block(1 + (i * 37) % 1024);
        rt_check::disarm();
        if i % 50 == 0 {
            host.idle();
        }
    }
    let allocs = rt_check::count() - before;
    rt_check::set_arm_workers(false);
    assert_eq!(allocs, 0, "allocations while built-ins rendered");
    assert!(engine.counters().runs > 1_500, "automation split blocks");
    let faults = engine.plugin_faults();
    assert!(faults.is_empty(), "faulted (bypassed): {faults:?}");
    drop(be.stop().unwrap());
    drop(engine);
}

/// A looper's processor, run with the allocator armed.
struct Armed {
    proc: Box<dyn AudioProcessor>,
    input: Vec<Box<[f32]>>,
    out: Vec<Box<[f32]>>,
    run: u64,
}

const BLOCK: usize = 512;

impl Armed {
    fn new(inst: &mut LooperInstance) -> Armed {
        let two = || vec![vec![0.25; BLOCK].into(), vec![0.25; BLOCK].into()];
        Armed {
            proc: inst.activate(48_000.0, BLOCK as u32).unwrap(),
            input: two(),
            out: two(),
            run: 0,
        }
    }

    fn block(&mut self) {
        let beats = self.run as f64 / 24_000.0;
        let info = BlockInfo {
            playing: true,
            run: self.run,
            beats,
            bar_start_beats: (beats / 4.0).floor() * 4.0,
            ..BlockInfo::default()
        };
        let mut none = ParamOut::default();
        let mut ctx = ProcessCtx {
            frames: BLOCK as u32,
            input: &mut self.input,
            sidechain: &mut [],
            outputs: &mut self.out,
            events: &[],
            params_in: &[],
            params_out: &mut none,
            transport: &info,
            sidechain_routed: false,
        };
        rt_check::arm();
        self.proc.process(&mut ctx);
        rt_check::disarm();
        self.run += BLOCK as u64;
    }
}

/// Waits until the store's thread has filled up the spare chunks, or a
/// quarter of a second.
fn catch_up(store: &LoopStore) {
    let until = Instant::now() + Duration::from_millis(250);
    while store.spare_chunks() < 8 && Instant::now() < until {
        std::thread::sleep(Duration::from_micros(200));
    }
}

/// The song's answer to finished layers. Returns whether memory ran out.
fn answer(store: &LoopStore, set: &mut LoopSet) -> bool {
    let mut full = false;
    for e in store.events() {
        match e {
            StoreEvent::LayerDone {
                token,
                loop_,
                rate,
                facts,
                ..
            } => {
                let media = MediaId(u64::from(token));
                let row = &mut set.loops[usize::from(loop_ == LoopId::Two)];
                if facts.first {
                    row.layers.clear();
                    row.beats = facts.beats;
                    row.frames_exact = facts.frames_exact;
                    row.rate = rate;
                    row.bpm = facts.bpm;
                    row.on = true;
                } else {
                    row.layers.truncate(usize::from(row.shown));
                }
                row.layers.push_back(LoopLayer {
                    media,
                    speed: facts.speed,
                    reversed: facts.reversed,
                });
                row.shown = row.layers.len() as u16;
                store.landed(token, Some(media));
                store.show(set, &|_| None);
            }
            StoreEvent::Full(_) => full = true,
            _ => {}
        }
    }
    drop(store.chunks());
    full
}

#[test]
fn nothing_is_freed_on_the_audio_thread() {
    let store = Arc::new(LoopStore::new());
    let mut set = LoopSet::new(SeqId(0));
    for row in &mut set.loops {
        row.unit = LoopUnit::Beats;
    }
    store.show(&set, &|_| None);
    let mut inst = LooperInstance::new(Arc::clone(&store));
    let mut looper = Armed::new(&mut inst);
    let before = rt_check::count();
    let one = LoopId::One;
    let play = |looper: &mut Armed, set: &mut LoopSet, seconds: f64| {
        let mut full = false;
        for i in 0..(seconds * 48_000.0) as usize / BLOCK {
            looper.block();
            full |= answer(&store, set);
            if i % 90 == 0 {
                catch_up(&store);
            }
        }
        full
    };
    // Record, overdub for some rounds, stop overdubbing.
    assert!(store.press(Press::Loop(one), 0));
    catch_up(&store);
    play(&mut looper, &mut set, 2.0);
    assert!(store.press(Press::Loop(one), 0));
    play(&mut looper, &mut set, 2.0);
    assert!(store.press(Press::Loop(one), 0));
    play(&mut looper, &mut set, 6.5);
    assert!(store.press(Press::Loop(one), 0));
    play(&mut looper, &mut set, 2.0);
    let layers = set.loops[0].layers.len();
    assert!(layers >= 3, "{layers}");
    // Undo, and an overdub that drops the undone layers.
    set.loops[0].shown = 1;
    store.show(&set, &|_| None);
    play(&mut looper, &mut set, 1.0);
    assert_eq!(store.view().loops[0].shown, 1);
    assert!(store.press(Press::Loop(one), 0));
    play(&mut looper, &mut set, 2.0);
    assert!(store.press(Press::Loop(one), 0));
    play(&mut looper, &mut set, 2.0);
    assert!(store.view().loops[0].layers < layers as u16);
    // Clear; undo of it, which loads the loop as a whole.
    let kept = set.clone();
    set.loops[0].layers.clear();
    set.loops[0].shown = 0;
    set.loops[0].on = false;
    assert!(store.press(Press::Clear(one), 0));
    store.show(&set, &|_| None);
    play(&mut looper, &mut set, 1.0);
    assert_eq!(store.view().loops[0].state, LoopState::Empty);
    set = kept;
    store.show(&set, &|_| None);
    play(&mut looper, &mut set, 1.0);
    assert!(store.view().loops[0].layers > 0);
    // Five minutes on Loop 1, then Loop 2 until the memory is used up.
    for row in &mut set.loops {
        row.layers.clear();
        row.shown = 0;
        row.on = false;
    }
    store.show(&set, &|_| None);
    play(&mut looper, &mut set, 1.0);
    assert!(store.press(Press::Loop(one), 0));
    let from = looper.run;
    assert!(!play(&mut looper, &mut set, 300.0));
    assert!(store.press(Press::Loop(LoopId::Two), 0));
    while !play(&mut looper, &mut set, 1.0) {
        assert!(looper.run - from < 605 * 48_000, "it never ends");
    }
    assert!(looper.run - from > 595 * 48_000, "{}", looper.run - from);
    play(&mut looper, &mut set, 3.0);
    let states = store.view().loops.map(|l| l.state);
    assert_eq!(states, [LoopState::Playing; 2]);
    // The store goes while the effect runs on.
    drop(inst);
    let alone = Arc::try_unwrap(store).unwrap();
    drop(alone);
    for _ in 0..500 {
        looper.block();
    }
    assert_eq!(rt_check::count() - before, 0, "allocated or freed");
}
