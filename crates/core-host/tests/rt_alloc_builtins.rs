//! Built-in effects render in a real graph without allocating (plug-in
//! suite spec §9): every registered unit as an insert, a keyed unit with a
//! sidechain from another strip, automation of every automatable
//! parameter and preset loads while it plays.

use core_engine::backend::AudioBackend;
use core_engine::engine::{Engine, EngineConfig, find_sequence};
use core_engine::fixtures::{Builder, Q, demo_document};
use core_engine::offline::{OfflineBackend, OfflineSinks};
use core_engine::rt_check::{self, CountingAlloc};
use core_host::PluginHost;
use core_host::builtin::builtin_ref;
use core_model::automation::AutomationTarget;
use core_model::command::MixerCmd;
use core_model::event::{EventBody, EventSpec};
use core_model::ids::PluginInstanceId;
use core_model::mixer::{AuxSend, ParamId, StripKind};
use core_model::time::Tick;
use std::time::Duration;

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
