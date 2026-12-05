//! The graph cycle never allocates or frees: the counting allocator is armed
//! around `cycle::run` only, with a loaded engine and eight inputs.

use core_engine::engine::{Engine, EngineConfig, find_sequence};
use core_engine::fixtures::demo_document;
use core_engine::offline::OfflineSinks;
use core_engine::render::Faults;
use core_engine::rt_check::{self, CountingAlloc};
use platform_linux::cycle::{Clock, Latencies, Port, RtContext, Slot, Watch, run};
use platform_linux::pipewire::pod::{Latency, LatencyPart};
use std::time::Duration;

#[global_allocator]
static ALLOC: CountingAlloc = CountingAlloc;

const INPUTS: usize = 8;

#[test]
fn a_cycle_never_allocates() {
    // The counter works: one allocation and one free.
    let before = rt_check::count();
    rt_check::arm();
    drop(Vec::<u8>::with_capacity(10));
    rt_check::disarm();
    assert_eq!(rt_check::count() - before, 2);

    let doc = demo_document().unwrap();
    let song = find_sequence(&doc, "Song").unwrap();
    let sinks = OfflineSinks::new(1 << 20).with_tone();
    let mut cfg = EngineConfig::new(48_000.0);
    cfg.max_frames = 512;
    let (mut engine, renderer) = Engine::new(cfg, Box::new(sinks)).unwrap();
    engine.load(&doc, song).unwrap();
    engine.play().unwrap();

    let (slot, lat, watch) = (Slot::default(), Latencies::default(), Watch::default());
    assert!(slot.put(Box::new(RtContext::new(renderer, INPUTS))).is_ok());
    watch.links_are_active();
    let part = LatencyPart {
        quantum: 1.0,
        rate: 48,
        ns: 0,
    };
    for (port, input) in [(Port::Output(0), true), (Port::Input(0), false)] {
        let (min, max) = (part, part);
        lat.set(port, &Latency { input, min, max });
    }

    let (mut l, mut r) = (vec![9.0f32; 2048], vec![9.0f32; 2048]);
    let tone: Vec<f32> = (0..2048).map(|k| (k % 100) as f32 / 200.0).collect();
    let mut loudest = 0.0f32;
    let (mut position, mut peaks) = (0, vec![0.0f32; INPUTS]);
    let before = rt_check::count();
    for k in 0..100u32 {
        // Blocks of one piece and of several, a jump, ports with no buffer.
        let duration = if k % 10 == 9 { 1800 } else { 256 };
        if k == 50 {
            position += 4096;
        }
        let n = duration as usize;
        let mut ins = [Some(&tone[..n]); INPUTS];
        ins[k as usize % INPUTS] = None;
        let clock = Clock {
            id: 1,
            nsec: 1_000_000_000 + position * 1_000_000_000 / 48_000,
            rate: 48_000,
            position,
            duration,
        };
        rt_check::arm();
        let right = (k % 7 != 3).then_some(&mut r[..n]);
        let mut outs = [Some(&mut l[..n]), right];
        watch.cycle(&clock);
        run(&slot, &clock, &lat, &mut outs, &ins);
        rt_check::disarm();
        position += u64::from(duration);
        loudest = l[..n].iter().fold(loudest, |m, x| m.max(x.abs()));
        for (p, now) in peaks.iter_mut().zip(engine.input_peaks(INPUTS)) {
            *p = p.max(now);
        }
    }
    assert_eq!(rt_check::count() - before, 0);

    // It was real work.
    assert!(loudest > 0.001, "the engine was heard: {loudest}");
    assert!(
        peaks.iter().all(|p| *p > 0.4),
        "every input came: {peaks:?}"
    );
    assert!(engine.position_frames() > 20_000);
    assert!(engine.faults().contains(Faults::XRUN), "the jump");
    assert_eq!(watch.settled(1), Some((48_000, 1800)));
    let ctx = slot.take(Duration::from_secs(1)).expect("the renderer");
    // With nothing in the slot, too.
    rt_check::arm();
    let clock = Clock {
        id: 1,
        nsec: 0,
        rate: 48_000,
        position,
        duration: 256,
    };
    run(&slot, &clock, &lat, &mut [Some(&mut l), None], &[]);
    rt_check::disarm();
    assert_eq!(rt_check::count() - before, 0);
    assert!(l.iter().all(|x| *x == 0.0));
    drop(ctx.into_renderer());
}
