//! No unit allocates or frees while processing (plug-in suite spec §9),
//! and the looper's memory does neither on the audio thread.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use core_dsp::looper::{
    BlockFacts, CHUNK_FRAMES, Chunk, Grid, Holding, LayerAudio, LengthSpec, LoadedLayer,
    LoadedLoop, LoopEngine, LoopId, LoopOut, LoopSource, LoopState, MAX_LAYERS, Out, Port, Press,
    SharedChunk, Shifts, TimedPress, Unit,
};
use core_dsp::testing::{noise, prepared};
use core_dsp::{Transport, registry};
use core_engine::rt_check::{self, CountingAlloc};

#[global_allocator]
static A: CountingAlloc = CountingAlloc;

/// The count is one for all threads: one test at a time.
static ONE: Mutex<()> = Mutex::new(());

fn alone() -> MutexGuard<'static, ()> {
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

const SR: f64 = 48_000.0;
const BLOCK: usize = 512;

#[test]
fn no_effect_allocates_while_processing() {
    let _alone = alone();
    let t = Transport {
        playing: true,
        beats: 0.0,
        tempo_bpm: 120.0,
    };
    for d in registry() {
        let mut fx = prepared(d.id, SR);
        let src_l = noise(1, BLOCK);
        let src_r = noise(2, BLOCK);
        let key_l = noise(3, BLOCK);
        let key_r = noise(4, BLOCK);
        let mut l = vec![0.0f32; BLOCK];
        let mut r = vec![0.0f32; BLOCK];
        let auto: Vec<usize> = d
            .params
            .iter()
            .enumerate()
            .filter(|(_, p)| p.automatable && !p.read_only)
            .map(|(i, _)| i)
            .collect();
        let before = rt_check::count();
        rt_check::arm();
        for b in 0..200 {
            l.copy_from_slice(&src_l);
            r.copy_from_slice(&src_r);
            // A keyed unit alternates keyed and unkeyed blocks, so both
            // paths run under the counter.
            let key = (d.key_input && b % 2 == 0).then_some((&key_l[..], &key_r[..]));
            let half = BLOCK / 2;
            let (l1, l2) = l.split_at_mut(half);
            let (r1, r2) = r.split_at_mut(half);
            let (k1, k2) = match key {
                Some((kl, kr)) => (
                    Some((&kl[..half], &kr[..half])),
                    Some((&kl[half..], &kr[half..])),
                ),
                None => (None, None),
            };
            fx.process(l1, r1, k1, &t);
            // An event on every automatable parameter, mid-block.
            for &i in &auto {
                let p = &d.params[i];
                let n = (b % 7) as f64 / 6.0;
                fx.set_param(i, p.min + (p.max - p.min) * n);
            }
            fx.process(l2, r2, k2, &t);
            let _ = fx.gain_reduction_db();
            let _ = fx.latency();
        }
        fx.reset();
        rt_check::disarm();
        assert_eq!(
            rt_check::count() - before,
            0,
            "{}: allocations while processing",
            d.id
        );
    }
}

#[test]
fn the_looper_memory_never_allocates() {
    let _alone = alone();
    let mut layer = LayerAudio::with_capacity(3);
    let chunks = [Chunk::silent(), Chunk::silent()];
    let extra = Chunk::silent();
    let shared = Arc::clone(&extra);
    let mut holding = Holding::new(SR);
    let (src_l, src_r) = (noise(1, BLOCK), noise(2, BLOCK));
    let (mut l, mut r) = (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]);
    let [first, second] = chunks;

    let before = rt_check::count();
    rt_check::arm();
    let gave = (layer.give(first), layer.give(second));
    let taken = layer.give_at(0, extra);
    let refused = taken.err().and_then(|c| layer.give_at(3, c).err());
    let edge = CHUNK_FRAMES as u64 - 1;
    let wrote = layer.write(edge, 1.0, 1.0);
    let _ = layer.read(edge);
    let ran = layer.write_run(edge - 3, &src_l, &src_r);
    // Refused: no chunk there, no place there, and a chunk that is shared.
    let past = 2 * CHUNK_FRAMES as u64;
    let shares = layer.chunk(1).map(Arc::clone);
    let none = [past, 3 * past, edge + 1].map(|at| layer.write_run(at, &src_l, &src_r));
    let alone = layer.write(past - 1, 1.0, 1.0);
    drop(shares);
    layer.read_run(edge - 3, &mut l, &mut r);
    // Enough blocks to go round the buffer, then a gap, a jump past the
    // whole buffer and a step backward.
    let mut run = 0;
    for _ in 0..200 {
        holding.push(run, &src_l, &src_r);
        let _ = holding.at(run);
        run += BLOCK as u64;
    }
    for at in [run + 100, run + 1_000_000, 0] {
        holding.push(at, &src_l, &src_r);
        let _ = holding.at(at);
    }
    rt_check::disarm();
    assert_eq!(rt_check::count() - before, 0, "allocations or frees");

    assert!(gave.0.is_ok() && gave.1.is_ok() && wrote);
    assert_eq!(ran, BLOCK);
    assert!(none == [0; 3] && !alone);
    assert!(Arc::ptr_eq(&refused.expect("no place"), &shared));
}

/// A host whose memory was all made before.
struct Host {
    chunks: Vec<SharedChunk>,
    layers: Vec<LayerAudio>,
    out: Vec<Out>,
    refuse: bool,
}

impl Port for Host {
    fn chunk(&mut self) -> Option<SharedChunk> {
        self.chunks.pop()
    }
    fn layer(&mut self) -> Option<LayerAudio> {
        self.layers.pop()
    }
    fn send(&mut self, o: Out) -> Result<(), Out> {
        if self.refuse || self.out.len() == self.out.capacity() {
            return Err(o);
        }
        self.out.push(o);
        Ok(())
    }
}

#[test]
fn the_loop_engine_never_allocates() {
    let _alone = alone();
    let mut engine = LoopEngine::new(SR);
    let mut host = Host {
        chunks: (0..60).map(|_| Chunk::silent()).collect(),
        layers: (0..40).map(|_| LayerAudio::with_capacity(100)).collect(),
        out: Vec::with_capacity(400),
        refuse: false,
    };
    let samples = noise(7, 48_000);
    let mut layers: Box<[Option<LoadedLayer>]> = (0..MAX_LAYERS).map(|_| None).collect();
    layers[0] = Some(LoadedLayer {
        audio: LayerAudio::from_samples(&samples, &samples),
        speed: 1.0,
        reversed: false,
    });
    let mut loaded = Some(LoadedLoop {
        layers,
        len_beats: Some(2),
        frames_exact: 48_000.0,
        bpm: 120.0,
        offset_beats: 0.0,
        on: true,
    });
    let mut back = None;
    let (src_l, src_r) = (noise(1, BLOCK), noise(2, BLOCK));
    let (mut l, mut r) = (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]);
    let mut ports = [(); 2].map(|()| (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]));
    let mut heard = [0.0f32; 2];
    let mut closed = 0;
    let spec = LengthSpec {
        unit: Unit::Beats,
        count: 0,
    };
    let (one, two) = (Press::Loop(LoopId::One), Press::Loop(LoopId::Two));
    // By block: 47 are half a second, a beat.
    let presses = [
        (10, one),
        (100, one),
        (120, one),
        (150, two),
        (250, two),
        (300, one),
        (330, Press::Stop),
        (350, one),
        (360, one),
        (420, Press::Clear(LoopId::One)),
        (700, two),
        (760, Press::ClearAll),
        // Records until the memory is used up.
        (800, one),
    ];

    let before = rt_check::count();
    rt_check::arm();
    for id in [LoopId::One, LoopId::Two] {
        engine.set_length(id, spec);
    }
    let mut most = 0;
    for b in 0..3_000u64 {
        for (_, press) in presses.iter().filter(|(at, _)| *at == b) {
            // Some come late.
            let run = b * BLOCK as u64 - if b % 20 == 0 { 700 } else { 0 };
            engine.press(TimedPress {
                press: *press,
                run,
                source: LoopSource::LiveAudio,
            });
        }
        most = most.max(engine.view(LoopId::One).layers);
        match b {
            200 => engine.set(LoopId::One, true, false, 1.0, 1),
            220 => engine.set(LoopId::One, true, true, 0.5, 2),
            320 => engine.set(LoopId::One, false, false, 1.0, 9),
            500 => {
                back = loaded
                    .take()
                    .and_then(|new| engine.load(LoopId::One, new).ok())
            }
            _ => {}
        }
        host.refuse = b % 3 == 0;
        l.copy_from_slice(&src_l);
        r.copy_from_slice(&src_r);
        let beats = (b * BLOCK as u64) as f64 / 24_000.0;
        let facts = BlockFacts {
            run: b * BLOCK as u64,
            playing: true,
            beats: beats + if b >= 230 { 0.3 } else { 0.0 },
            bar_start_beats: (beats / 4.0).floor() * 4.0,
            grid: Grid {
                bpm: 120.0,
                sample_rate: SR,
                quarters_per_beat: 1.0,
                beats_per_bar: 4,
            },
            jumped: b == 230,
            song_started: b == 600,
            song_stopped: b == 550,
            shift: Shifts {
                audio: 300,
                instrument: 0,
            },
            // It moves the loops, and what the song does comes later.
            arrival: if b < 300 { 0 } else { 512 },
        };
        // A gate closes, and opens again a block later.
        match b % 10 {
            5 => closed += u32::from(engine.close_gate(LoopId::One)),
            6 => closed += u32::from(engine.close_gate(LoopId::Two)),
            7 => engine.open_gates(),
            _ => {}
        }
        // Both loops in buffers of their own, but for some blocks.
        let routed = b % 50 < 40;
        let outs = ports
            .each_mut()
            .map(|(left, right)| routed.then_some(LoopOut { left, right }));
        engine.process_split(&mut l, &mut r, &facts, &mut host, outs);
        for (most, (left, _)) in heard.iter_mut().zip(&ports) {
            *most = left.iter().fold(*most, |most, s| most.max(s.abs()));
        }
    }
    rt_check::disarm();
    assert_eq!(rt_check::count() - before, 0, "allocations or frees");

    assert!(heard.iter().all(|most| *most > 0.1), "{heard:?}");
    assert!(closed > 100, "{closed}");
    assert!(back.is_some() && most >= 3, "{most}");
    let count = |f: fn(&Out) -> bool| host.out.iter().filter(|o| f(o)).count();
    assert!(count(|o| matches!(o, Out::LayerDone { .. })) >= 5);
    assert!(count(|o| matches!(o, Out::Retired(_))) >= 5);
    assert_eq!(count(|o| matches!(o, Out::Full(_))), 1);
    assert_eq!(engine.view(LoopId::One).state, LoopState::Playing);
    assert!(host.chunks.is_empty());
}

#[test]
fn a_held_join_never_allocates() {
    let _alone = alone();
    let mut engine = LoopEngine::new(SR);
    let mut host = Host {
        chunks: (0..20).map(|_| Chunk::silent()).collect(),
        layers: (0..4).map(|_| LayerAudio::with_capacity(20)).collect(),
        out: Vec::with_capacity(100),
        refuse: false,
    };
    engine.set_length(
        LoopId::One,
        LengthSpec {
            unit: Unit::Free,
            count: 0,
        },
    );
    // Steady noise: a held sound. The loop is 100 blocks long, and an
    // overdub follows whose end is taken back after it was joined.
    // What comes before the loop is another noise: the same would be joined
    // to itself.
    let (src, before_it) = (noise(1, BLOCK), noise(2, BLOCK));
    let (mut l, mut r) = (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]);
    let presses = [(100, 100), (200, 200), (300, 300), (402, 399)];

    let before = rt_check::count();
    rt_check::arm();
    for b in 0..700u64 {
        for (_, at) in presses.iter().filter(|(on, _)| *on == b) {
            engine.press(TimedPress {
                press: Press::Loop(LoopId::One),
                run: at * BLOCK as u64,
                source: LoopSource::LiveAudio,
            });
        }
        let sound = if b < 100 { &before_it } else { &src };
        l.copy_from_slice(sound);
        r.copy_from_slice(sound);
        let facts = BlockFacts {
            run: b * BLOCK as u64,
            playing: false,
            beats: 0.0,
            bar_start_beats: 0.0,
            grid: Grid {
                bpm: 120.0,
                sample_rate: SR,
                quarters_per_beat: 1.0,
                beats_per_bar: 4,
            },
            jumped: false,
            song_started: false,
            song_stopped: false,
            shift: Shifts {
                audio: 0,
                instrument: 0,
            },
            arrival: 0,
        };
        engine.process(&mut l, &mut r, &facts, &mut host);
    }
    rt_check::disarm();
    assert_eq!(rt_check::count() - before, 0, "allocations or frees");

    // The first layer is changed in its last 100 ms, not only in 5.
    let frames = 100 * BLOCK;
    let at = frames - 4_000;
    let heard = host.out.iter().find_map(|o| match o {
        Out::LayerChunk { index, chunk, .. } if *index as usize == at / CHUNK_FRAMES => {
            Some(chunk.left[at % CHUNK_FRAMES])
        }
        _ => None,
    });
    let raw = src[at % BLOCK];
    assert!(heard.is_some_and(|heard| heard != raw), "{heard:?} {raw}");
    let done = |o: &&Out| matches!(o, Out::LayerDone { .. });
    assert_eq!(host.out.iter().filter(done).count(), 2);
}
