//! The looper's memory: chunked layers and the holding buffer.

use std::sync::Arc;

use core_dsp::looper::{CHUNK_FRAMES, Chunk, Holding, LayerAudio, SharedChunk};

const CHUNK: u64 = CHUNK_FRAMES as u64;

fn layer(places: usize, chunks: usize) -> LayerAudio {
    let mut layer = LayerAudio::with_capacity(places);
    for _ in 0..chunks {
        assert!(layer.give(Chunk::silent()).is_ok());
    }
    layer
}

/// A value of its own for every frame.
fn ramp(from: u64, n: usize) -> Vec<f32> {
    (0..n as u64).map(|i| (from + i) as f32).collect()
}

#[test]
fn a_layer_reads_back_across_chunks() {
    let mut a = layer(2, 2);
    for at in CHUNK - 2..CHUNK + 2 {
        assert!(a.write(at, at as f32, -(at as f32)));
    }
    for at in CHUNK - 2..CHUNK + 2 {
        assert_eq!(a.read(at), (at as f32, -(at as f32)));
    }
    assert_eq!(a.frames(), CHUNK + 2);
    assert_eq!(a.read(0), (0.0, 0.0), "never written");
    assert_eq!(a.read(CHUNK + 2), (0.0, 0.0), "past the end");
    assert_eq!(a.read(u64::MAX), (0.0, 0.0));
}

#[test]
fn writing_past_the_chunks_says_false() {
    let mut a = layer(2, 1);
    assert_eq!(a.frames(), 0);
    assert!(a.write(CHUNK - 1, 1.0, 1.0));
    assert!(!a.write(CHUNK, 1.0, 1.0));
    assert!(!a.write(u64::MAX, 1.0, 1.0));
    assert_eq!(a.frames(), CHUNK);
    assert_eq!(a.read(CHUNK), (0.0, 0.0));
    assert!(a.give(Chunk::silent()).is_ok());
    assert!(a.write(CHUNK, 2.0, 3.0));
    assert_eq!(a.read(CHUNK), (2.0, 3.0));
}

#[test]
fn a_full_layer_hands_the_chunk_back() {
    let mut a = layer(1, 1);
    let spare = Chunk::silent();
    let back = a.give(Arc::clone(&spare)).expect_err("no free place");
    assert!(Arc::ptr_eq(&back, &spare));
    assert!(a.chunk(0).is_some());
    assert!(a.chunk(1).is_none());
    assert!(LayerAudio::with_capacity(1).chunk(0).is_none());
}

#[test]
fn a_shared_chunk_is_not_written() {
    let mut a = layer(1, 1);
    assert!(a.write(3, 0.5, 0.25));
    let held: SharedChunk = Arc::clone(a.chunk(0).expect("given"));
    assert!(!a.write(3, 1.0, 1.0));
    assert!(!a.write(9, 1.0, 1.0));
    assert_eq!(a.read(3), (0.5, 0.25));
    assert_eq!(held.left[3], 0.5);
    assert_eq!(a.frames(), 4);
    drop(held);
    assert!(a.write(9, 1.0, 1.0));
}

#[test]
fn a_run_of_samples_crosses_chunks_and_stops_where_they_end() {
    let mut a = layer(2, 2);
    let at = CHUNK - 100;
    let (l, r) = (ramp(1, 200), ramp(1000, 200));
    assert_eq!(a.write_run(at, &l, &r), 200);
    assert_eq!(a.frames(), at + 200);
    let (mut bl, mut br) = (vec![9.0; 204], vec![9.0; 204]);
    a.read_run(at - 2, &mut bl, &mut br);
    assert_eq!(&bl[..2], &[0.0, 0.0], "not written");
    assert_eq!(&bl[2..202], &l[..]);
    assert_eq!(&br[2..202], &r[..]);
    assert_eq!(&br[202..], &[0.0, 0.0], "past the end");

    let end = 2 * CHUNK;
    assert_eq!(a.write_run(end - 50, &l, &r), 50);
    assert_eq!(a.frames(), end);
    assert_eq!(a.read(end - 1), (l[49], r[49]));
}

#[test]
fn a_layer_made_from_samples_holds_them() {
    let n = CHUNK_FRAMES + 10;
    let (l, r) = (ramp(1, n), ramp(5, n));
    let a = LayerAudio::from_samples(&l, &r);
    assert_eq!(a.frames(), n as u64);
    assert!(a.chunk(1).is_some());
    assert!(a.chunk(2).is_none());
    let (mut bl, mut br) = (vec![0.0; n], vec![0.0; n]);
    a.read_run(0, &mut bl, &mut br);
    assert_eq!((bl, br), (l, r));
    assert_eq!(LayerAudio::from_samples(&[], &[]).frames(), 0);
}

/// Debug builds too: a chunk is 128 KB and must not pass through the stack.
#[test]
fn a_chunk_is_made_without_a_chunk_of_stack() {
    let made = std::thread::Builder::new()
        .stack_size(64 * 1024)
        .spawn(Chunk::silent)
        .expect("a thread")
        .join()
        .expect("it ran");
    assert!(made.left.iter().chain(&made.right).all(|&s| s == 0.0));
}

/// 2 seconds at this rate are 100 frames.
const SR: f64 = 50.0;

fn push(h: &mut Holding, run: u64, n: usize) {
    let l = ramp(run + 1, n);
    let r: Vec<f32> = l.iter().map(|s| -s).collect();
    h.push(run, &l, &r);
}

/// What [`push`] put at `run`.
fn pushed(run: u64) -> Option<(f32, f32)> {
    Some(((run + 1) as f32, -((run + 1) as f32)))
}

#[test]
fn holding_forgets_after_two_seconds() {
    let mut h = Holding::new(SR);
    assert_eq!(h.at(0), None);
    push(&mut h, 1000, 30);
    assert_eq!(h.at(999), None, "before the first block");
    assert_eq!(h.at(1000), pushed(1000));
    assert_eq!(h.at(1030), None, "not yet in");
    for run in (1030..1150).step_by(30) {
        push(&mut h, run, 30);
    }
    assert_eq!(h.at(1049), None, "overwritten");
    for run in 1050..1150 {
        assert_eq!(h.at(run), pushed(run), "frame {run}");
    }
}

#[test]
fn holding_fills_a_gap_in_runs_with_silence() {
    let mut h = Holding::new(SR);
    // A full turn first, so the gap lies over old audio.
    push(&mut h, 0, 100);
    push(&mut h, 130, 10);
    assert_eq!(h.at(39), None);
    assert_eq!(h.at(40), pushed(40));
    assert_eq!(h.at(99), pushed(99));
    for run in 100..130 {
        assert_eq!(h.at(run), Some((0.0, 0.0)), "frame {run}");
    }
    assert_eq!(h.at(130), pushed(130));

    // A jump far past the whole buffer.
    let far = 1 << 60;
    push(&mut h, far, 10);
    assert_eq!(h.at(139), None);
    for run in far - 90..far {
        assert_eq!(h.at(run), Some((0.0, 0.0)), "frame {run}");
    }
    assert_eq!(h.at(far), pushed(far));
}

#[test]
fn holding_starts_afresh_when_runs_go_backward() {
    let mut h = Holding::new(SR);
    push(&mut h, 500, 40);
    push(&mut h, 520, 10);
    assert_eq!(h.at(519), None);
    assert_eq!(h.at(520), pushed(520));
    assert_eq!(h.at(529), pushed(529));
    assert_eq!(h.at(530), None);
}

#[test]
fn holding_keeps_the_last_part_of_a_long_block() {
    let mut h = Holding::new(SR);
    push(&mut h, 7, 250);
    assert_eq!(h.at(156), None);
    for run in 157..257 {
        assert_eq!(h.at(run), pushed(run), "frame {run}");
    }
    assert_eq!(h.at(257), None);
}

#[test]
fn holding_without_a_usable_rate_holds_nothing() {
    for rate in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        let mut h = Holding::new(rate);
        push(&mut h, 0, 10);
        assert_eq!(h.at(0), None, "{rate}");
    }
}
