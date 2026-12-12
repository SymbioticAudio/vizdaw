//! A period never allocates or frees: the counting allocator is armed around
//! `render_period`, `push_interleaved` and `prefill` only (with periods whose
//! input runs dry), with a loaded engine and
//! eight inputs.

use core_engine::engine::{Engine, EngineConfig, find_sequence};
use core_engine::fixtures::demo_document;
use core_engine::offline::OfflineSinks;
use core_engine::render::Faults;
use core_engine::rt_check::{self, CountingAlloc};
use platform_windows::wasapi::period::{InputFifo, Period, PeriodContext, render_period};

#[global_allocator]
static ALLOC: CountingAlloc = CountingAlloc;

const INPUTS: usize = 8;

#[test]
fn a_period_never_allocates() {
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

    let mut ctx = PeriodContext::new(renderer, INPUTS);
    let mut fifo = InputFifo::new(INPUTS, 4096);
    let mut out = vec![9.0f32; 2 * 2048];
    let tone: Vec<f32> = (0..INPUTS * 2048)
        .map(|k| ((k / INPUTS) % 100) as f32 / 200.0)
        .collect();
    let mut loudest = 0.0f32;
    let mut peaks = vec![0.0f32; INPUTS];
    let before = rt_check::count();
    // The stream's start: the FIFO primed with silence.
    rt_check::arm();
    fifo.prefill(960);
    rt_check::disarm();
    for k in 0..100u32 {
        // Periods of one piece and of several, and a gap.
        let frames = if k % 10 == 9 { 1800 } else { 480 };
        let n = frames as usize;
        let period = Period {
            qpc_ns: 1_000_000_000 + u64::from(k) * 10_000_000,
            frames,
            rate: 48_000,
            playback_latency: 480,
            capture_latency: 96,
            discontinuity: k == 50,
        };
        rt_check::arm();
        // Now and then no capture packet came: the input runs dry.
        if k % 13 != 12 {
            fifo.push_interleaved(&tone[..INPUTS * n], k % 7 == 3);
        }
        render_period(&mut ctx, &period, &mut out[..2 * n], &mut fifo);
        rt_check::disarm();
        loudest = out[..2 * n].iter().fold(loudest, |m, x| m.max(x.abs()));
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
    assert!(engine.faults().contains(Faults::XRUN), "the gap");
    drop(ctx.into_renderer());
}
