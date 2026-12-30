//! Loop files (looper design, "Loop files"): a layer's chunks, which come
//! once each and in ascending order, go into a file of their own as they
//! come, and read back as they were played.

use core_dsp::looper::{CHUNK_FRAMES, Chunk, LayerPcm, LoopId, SharedChunk};
use core_media::MediaError;
use core_media::caf::{CafReader, CafWriter, WriteMode, hash_file};
use core_media::loops::{LOOPS_DIR, LoopFile, LoopWriter, read_layer, resample_layer};
use core_model::format::BitDepth;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

const LONG: Duration = Duration::from_secs(20);
const RATE: f64 = 48_000.0;

/// Frame `at` of layer `seed`: every value differs from its neighbours'.
fn value(seed: u64, at: usize) -> (f32, f32) {
    let x = ((at as u64 * 2_654_435_761 + seed * 977) % 1_000_003) as f32 / 1_000_003.0;
    (x - 0.5, 0.7 * x - 0.1)
}

fn chunk(seed: u64, index: usize) -> SharedChunk {
    let mut c = Chunk::silent();
    let to = Arc::get_mut(&mut c).unwrap();
    for i in 0..CHUNK_FRAMES {
        (to.left[i], to.right[i]) = value(seed, index * CHUNK_FRAMES + i);
    }
    c
}

/// Frames 0 to `frames` of layer `seed`.
fn played(seed: u64, frames: usize) -> LayerPcm {
    let (left, right) = (0..frames).map(|i| value(seed, i)).unzip();
    LayerPcm {
        left,
        right,
        rate: RATE,
    }
}

fn bits(pcm: &LayerPcm) -> Vec<(u32, u32)> {
    let pairs = pcm.left.iter().zip(&pcm.right);
    pairs.map(|(l, r)| (l.to_bits(), r.to_bits())).collect()
}

fn same(a: &LayerPcm, b: &LayerPcm) {
    assert_eq!((a.left.len(), a.rate), (b.left.len(), b.rate));
    assert!(bits(a) == bits(b), "the samples differ");
}

fn send(w: &LoopWriter, layer: u64, id: LoopId, chunks: std::ops::Range<usize>) {
    for i in chunks {
        w.chunk(layer, id, RATE, i as u32, chunk(layer, i));
    }
}

fn written(w: &LoopWriter, layer: u64) -> LoopFile {
    let done = w.wait(layer, LONG).expect("a result");
    assert_eq!(done.layer, layer);
    done.result.expect("written")
}

fn names(package: &Path) -> Vec<String> {
    let Ok(dir) = std::fs::read_dir(package.join(LOOPS_DIR)) else {
        return Vec::new();
    };
    let mut names: Vec<String> = dir
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn until(what: &str, mut ok: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ok() {
        assert!(start.elapsed() < LONG, "never: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The frames in the file, 0 while there is none to read.
fn frames_in(path: &Path) -> u64 {
    CafReader::open(path).map_or(0, |r| r.info().frames)
}

#[test]
fn a_layer_reads_back_bit_for_bit() {
    let dir = tempfile::tempdir().unwrap();
    let w = LoopWriter::start(dir.path()).unwrap();
    let frames = 2 * CHUNK_FRAMES + 777;
    send(&w, 4, LoopId::One, 0..3);
    w.done(4, frames as u64);
    let file = written(&w, 4);
    assert_eq!(file.path, dir.path().join(LOOPS_DIR).join("Loop 1.caf"));
    assert_eq!(file.frames, frames as u64);
    assert_eq!(file.hash, hash_file(&file.path).unwrap());
    let info = CafReader::open(&file.path).unwrap().info().clone();
    assert_eq!(
        (
            info.sample_rate,
            info.channels,
            info.depth,
            info.size_known,
            info.recording,
            info.frames
        ),
        (48_000, 2, BitDepth::Float32, true, true, frames as u64)
    );
    same(
        &read_layer(&file.path, RATE, None).unwrap(),
        &played(4, frames),
    );
    // What is written is let go of.
    assert!(w.audio(4).is_none());
}

#[test]
fn chunks_after_the_end_was_written_out_are_cut() {
    let dir = tempfile::tempdir().unwrap();
    let w = LoopWriter::start(dir.path()).unwrap();
    let path = dir.path().join(LOOPS_DIR).join("Loop 1.caf");
    send(&w, 0, LoopId::One, 0..3);
    until("three chunks are written", || {
        frames_in(&path) == 3 * CHUNK_FRAMES as u64
    });
    // Only now is it known that the layer ends inside the second.
    let frames = CHUNK_FRAMES + 5;
    w.done(0, frames as u64);
    let file = written(&w, 0);
    assert_eq!(file.frames, frames as u64);
    assert_eq!(file.hash, hash_file(&path).unwrap());
    same(&read_layer(&path, RATE, None).unwrap(), &played(0, frames));
    let info = CafReader::open(&path).unwrap().info().clone();
    let size = std::fs::metadata(&path).unwrap().len();
    assert_eq!(size, info.data_offset + frames as u64 * 8);
}

#[test]
fn a_chunk_out_of_order_is_refused_and_the_audio_stays() {
    // Once more, or into a place that was left out.
    for bad in [3, 1, 0] {
        let dir = tempfile::tempdir().unwrap();
        let w = LoopWriter::start(dir.path()).unwrap();
        let mut want = played(1, 5 * CHUNK_FRAMES);
        want.left[CHUNK_FRAMES..2 * CHUNK_FRAMES].fill(0.0);
        want.right[CHUNK_FRAMES..2 * CHUNK_FRAMES].fill(0.0);
        send(&w, 1, LoopId::Two, 0..1);
        send(&w, 1, LoopId::Two, 2..4);
        for _ in 0..2 {
            w.chunk(1, LoopId::Two, RATE, bad, chunk(99, 0));
        }
        let told = w.wait(1, LONG).expect("the error");
        assert!(matches!(told.result, Err(MediaError::Refused(_))));
        // The layer still takes what is in order, and another goes on.
        send(&w, 1, LoopId::Two, 4..5);
        w.done(1, 5 * CHUNK_FRAMES as u64);
        send(&w, 2, LoopId::One, 0..1);
        w.done(2, 10);
        written(&w, 2);
        assert!(w.finished().is_empty(), "told once");
        same(&w.audio(1).unwrap(), &want);
        assert!(w.retry(1));
        let file = written(&w, 1);
        assert_eq!(file.hash, hash_file(&file.path).unwrap());
        same(&read_layer(&file.path, RATE, None).unwrap(), &want);
        assert_eq!(names(dir.path()).len(), 2);
    }
}

#[test]
fn a_chunk_that_never_comes_is_silent() {
    let dir = tempfile::tempdir().unwrap();
    let w = LoopWriter::start(dir.path()).unwrap();
    w.chunk(0, LoopId::One, RATE, 1, chunk(0, 1));
    let frames = 3 * CHUNK_FRAMES + 9;
    w.done(0, frames as u64);
    let mut want = played(0, frames);
    for side in [&mut want.left, &mut want.right] {
        side[..CHUNK_FRAMES].fill(0.0);
        side[2 * CHUNK_FRAMES..].fill(0.0);
    }
    same(
        &read_layer(&written(&w, 0).path, RATE, None).unwrap(),
        &want,
    );
}

#[test]
fn a_crash_mid_layer_leaves_a_readable_file() {
    let dir = tempfile::tempdir().unwrap();
    let w = LoopWriter::start(dir.path()).unwrap();
    let path = dir.path().join(LOOPS_DIR).join("Loop 1.caf");
    send(&w, 0, LoopId::One, 0..2);
    let frames = 2 * CHUNK_FRAMES;
    until("two chunks are written", || {
        frames_in(&path) == frames as u64
    });
    // What a crash leaves: the file as it is while the writer still runs.
    let left = dir.path().join("left.caf");
    std::fs::copy(&path, &left).unwrap();
    let info = CafReader::open(&left).unwrap().info().clone();
    assert!(info.recording && !info.size_known);
    same(&read_layer(&left, RATE, None).unwrap(), &played(0, frames));
    // And a writer that goes without `done`.
    drop(w);
    let info = CafReader::open(&path).unwrap().info().clone();
    assert!(info.recording && !info.size_known);
    same(&read_layer(&path, RATE, None).unwrap(), &played(0, frames));
}

#[test]
fn names_never_collide() {
    let dir = tempfile::tempdir().unwrap();
    let loops = dir.path().join(LOOPS_DIR);
    std::fs::create_dir_all(&loops).unwrap();
    std::fs::write(loops.join("Loop 1 2.caf"), b"left over").unwrap();
    let (a, b) = (
        LoopWriter::start(dir.path()).unwrap(),
        LoopWriter::start(dir.path()).unwrap(),
    );
    for layer in 0..4 {
        for (w, seed) in [(&a, 0), (&b, 100)] {
            w.chunk(layer, LoopId::One, RATE, 0, chunk(seed + layer, 0));
            w.done(layer, 100);
        }
    }
    a.chunk(9, LoopId::Two, RATE, 0, chunk(9, 0));
    a.done(9, 100);
    let mut paths: Vec<PathBuf> = Vec::new();
    for layer in 0..4 {
        for (w, seed) in [(&a, 0), (&b, 100)] {
            let path = written(w, layer).path;
            same(
                &read_layer(&path, RATE, None).unwrap(),
                &played(seed + layer, 100),
            );
            paths.push(path);
        }
    }
    assert_eq!(written(&a, 9).path, loops.join("Loop 2.caf"));
    paths.sort();
    paths.dedup();
    assert_eq!(paths.len(), 8);
    let mut want: Vec<String> = (2..=9).map(|n| format!("Loop 1 {n}.caf")).collect();
    want.extend(["Loop 1.caf".into(), "Loop 2.caf".into()]);
    want.sort();
    assert_eq!(names(dir.path()), want);
    assert_eq!(
        std::fs::read(loops.join("Loop 1 2.caf")).unwrap(),
        b"left over"
    );
}

#[test]
fn a_folder_that_cannot_be_made_is_told_once_and_the_audio_stays() {
    let dir = tempfile::tempdir().unwrap();
    let w = LoopWriter::start(dir.path()).unwrap();
    std::fs::write(dir.path().join("Media"), b"in the way").unwrap();
    let frames = CHUNK_FRAMES + 40;
    send(&w, 0, LoopId::One, 0..1);
    let told = w.wait(0, LONG).expect("the error");
    assert_eq!(told.layer, 0);
    assert!(told.result.is_err());
    // The rest of the layer is still taken in, without another word.
    send(&w, 0, LoopId::One, 1..2);
    w.done(0, frames as u64);
    let start = Instant::now();
    assert!(w.wait(0, LONG).is_none());
    assert!(start.elapsed() < LONG / 2, "nothing more is to come");
    assert!(w.finished().is_empty());
    same(&w.audio(0).expect("in memory"), &played(0, frames));
    // Asked again too early: told again, once.
    assert!(w.retry(0));
    assert!(w.wait(0, LONG).expect("the error").result.is_err());
    std::fs::remove_file(dir.path().join("Media")).unwrap();
    assert!(w.retry(0));
    let file = written(&w, 0);
    same(
        &read_layer(&file.path, RATE, None).unwrap(),
        &played(0, frames),
    );
    assert!(w.audio(0).is_none());
    assert!(!w.retry(0), "it is written");
}

#[cfg(unix)]
#[test]
fn a_folder_removed_while_recording_is_noticed() {
    let dir = tempfile::tempdir().unwrap();
    let w = LoopWriter::start(dir.path()).unwrap();
    send(&w, 0, LoopId::One, 0..1);
    until("the file is there", || names(dir.path()) == ["Loop 1.caf"]);
    std::fs::remove_dir_all(dir.path().join("Media")).unwrap();
    // Without another chunk: the next sync finds out.
    assert!(w.wait(0, LONG).expect("the error").result.is_err());
    // Another layer goes on, in a new folder.
    send(&w, 1, LoopId::Two, 0..1);
    w.done(1, 10);
    written(&w, 1);
    // Tried again while it is still recorded, all of it is written.
    assert!(w.retry(0));
    send(&w, 0, LoopId::One, 1..2);
    w.done(0, 2 * CHUNK_FRAMES as u64);
    let file = written(&w, 0);
    let back = read_layer(&file.path, RATE, None).unwrap();
    same(&back, &played(0, 2 * CHUNK_FRAMES));
    // A song that is gone is not made again.
    let gone = dir.path().join("Gone");
    std::fs::create_dir(&gone).unwrap();
    let w = LoopWriter::start(&gone).unwrap();
    std::fs::remove_dir(&gone).unwrap();
    send(&w, 0, LoopId::One, 0..1);
    assert!(w.wait(0, LONG).expect("the error").result.is_err());
    assert!(!gone.exists());
    assert!(LoopWriter::start(&gone).is_err());
}

#[test]
fn a_dropped_layer_leaves_no_file() {
    let dir = tempfile::tempdir().unwrap();
    let w = LoopWriter::start(dir.path()).unwrap();
    // While it is recorded.
    send(&w, 0, LoopId::One, 0..1);
    until("the file is there", || names(dir.path()) == ["Loop 1.caf"]);
    w.drop_layer(0);
    until("it is gone", || names(dir.path()).is_empty());
    // What still comes for it is ignored.
    send(&w, 0, LoopId::One, 1..2);
    w.done(0, 10);
    assert!(w.wait(0, LONG).is_none());
    // Finished, but nobody took the result.
    send(&w, 1, LoopId::One, 0..1);
    w.done(1, 10);
    let path = dir.path().join(LOOPS_DIR).join("Loop 1 2.caf");
    until("it is finished", || w.audio(1).is_none());
    assert!(path.exists());
    w.drop_layer(1);
    assert!(w.finished().is_empty());
    until("it is gone", || !path.exists());
    // Once the result is taken, the file is the song's.
    send(&w, 2, LoopId::One, 0..1);
    w.done(2, 10);
    let kept = written(&w, 2).path;
    w.drop_layer(2);
    // Right after the end.
    send(&w, 3, LoopId::One, 0..3);
    w.done(3, 10);
    w.drop_layer(3);
    drop(w);
    assert_eq!(names(dir.path()), ["Loop 1 3.caf"]);
    assert!(kept.exists());
}

#[test]
fn a_result_is_given_once() {
    let dir = tempfile::tempdir().unwrap();
    let w = LoopWriter::start(dir.path()).unwrap();
    for layer in 0..3 {
        send(&w, layer, LoopId::One, 0..1);
        w.done(layer, 10);
    }
    written(&w, 1);
    assert!(w.wait(1, LONG).is_none());
    let mut rest = Vec::new();
    until("the others are finished", || {
        rest.extend(w.finished().into_iter().map(|l| l.layer));
        rest.len() == 2
    });
    assert_eq!(rest, [0, 2]);
    assert!(w.finished().is_empty());
    assert!(w.wait(0, LONG).is_none());
    // One that is still played is waited for.
    send(&w, 7, LoopId::One, 0..1);
    let start = Instant::now();
    assert!(w.wait(7, Duration::from_millis(60)).is_none());
    assert!(start.elapsed() >= Duration::from_millis(60));
    // The end of a layer that never came is an error, not silence.
    w.done(8, 10);
    assert!(w.wait(8, LONG).unwrap().result.is_err());
}

#[test]
fn dropping_the_writer_finishes_what_is_queued() {
    let dir = tempfile::tempdir().unwrap();
    let w = LoopWriter::start(dir.path()).unwrap();
    for layer in 0..6 {
        send(&w, layer, LoopId::One, 0..4);
        w.done(layer, 4 * CHUNK_FRAMES as u64);
    }
    drop(w);
    let files = names(dir.path());
    assert_eq!(files.len(), 6);
    for name in files {
        let path = dir.path().join(LOOPS_DIR).join(name);
        let info = CafReader::open(&path).unwrap().info().clone();
        assert_eq!(
            (info.frames, info.size_known),
            (4 * CHUNK_FRAMES as u64, true)
        );
    }
}

#[test]
fn a_rate_or_a_length_out_of_reach_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let w = LoopWriter::start(dir.path()).unwrap();
    for (layer, rate) in [f64::NAN, 0.0, -48_000.0, 1e9].into_iter().enumerate() {
        let layer = layer as u64;
        w.chunk(layer, LoopId::One, rate, 0, chunk(0, 0));
        w.done(layer, 10);
        assert!(w.wait(layer, LONG).unwrap().result.is_err(), "{rate}");
        assert_eq!(w.audio(layer).unwrap().left.len(), 10);
    }
    send(&w, 10, LoopId::One, 0..1);
    w.done(10, u64::MAX);
    assert!(w.wait(10, LONG).unwrap().result.is_err());
    assert_eq!(w.audio(10).unwrap().left.len(), CHUNK_FRAMES);
    send(&w, 11, LoopId::One, 0..1);
    w.chunk(11, LoopId::One, RATE, u32::MAX, chunk(0, 0));
    assert!(w.wait(11, LONG).unwrap().result.is_err());
}

fn float_file(path: &Path, rate: u32, channels: u16, samples: &[f32]) {
    let depth = BitDepth::Float32;
    let mut w = CafWriter::create(path, rate, channels, depth, WriteMode::Normal).unwrap();
    w.write(samples).unwrap();
    w.finish().unwrap();
}

/// Frame by frame, a sine of level 0.5 in whole turns over `n` frames.
fn turning(turns: f64, n: usize) -> impl Iterator<Item = [f64; 2]> {
    let step = std::f64::consts::TAU * turns / n as f64;
    (0..n).map(move |k| {
        let (sin, cos) = (step * k as f64).sin_cos();
        [0.5 * sin, 0.5 * cos]
    })
}

/// Reads a loop of `had` frames at another rate. A loop goes on over its
/// ends, so a sine stays one there too.
fn converts(from: u32, to: u32, had: usize, want: Option<usize>, count: usize) {
    let dir = tempfile::tempdir().unwrap();
    let what = format!("{from} {had} to {to} {want:?}");
    let turns = (had as f64 / 480.0).round().max(1.0);
    let samples: Vec<f32> = turning(turns, had).flatten().map(|s| s as f32).collect();
    let path = dir.path().join("a.caf");
    float_file(&path, from, 2, &samples);
    let want = want.map(|w| w as u64);
    let back = read_layer(&path, f64::from(to), want).unwrap();
    assert_eq!(back.rate, f64::from(to));
    assert_eq!(
        (back.left.len(), back.right.len()),
        (count, count),
        "{what}"
    );
    let mut worst = 0.0f64;
    let got = back.left.iter().zip(&back.right);
    for ((l, r), [want_l, want_r]) in got.zip(turning(turns, count)) {
        worst = worst.max((f64::from(*l) - want_l).abs());
        worst = worst.max((f64::from(*r) - want_r).abs());
    }
    // The library reads 1/256 of an input frame off its place; at the widest
    // steps that and its shortened filter count for more.
    let wide = from.max(to) / from.min(to) > 16;
    let most = if wide { 1e-3 } else { 1e-4 };
    assert!(worst < most, "{what}: off by {worst}");
    // The same from memory; once is enough for the long ones.
    if had < 100_000 {
        let file = read_layer(&path, f64::from(from), None).unwrap();
        same(&resample_layer(&file, f64::from(to), want).unwrap(), &back);
    }
}

#[test]
fn another_rate_gives_the_wanted_count_and_keeps_the_join() {
    let cases: [(u32, u32, usize, Option<usize>, usize); 10] = [
        (44_100, 48_000, 44_100, None, 48_000),
        (48_000, 44_100, 480, Some(442), 442),
        (48_000, 44_100, 480, None, 441),
        (48_000, 44_100, 1_440_001, Some(1_323_003), 1_323_003),
        (48_000, 96_000, 288_001, Some(576_005), 576_005),
        (96_000, 44_100, 9_600, None, 4_410),
        // Rates with no small step between them.
        (44_100, 44_101, 3_087, None, 3_087),
        (48_000, 47_999, 48_000, None, 47_999),
        (768_000, 8_000, 9_600, None, 100),
        (8_000, 768_000, 100, None, 9_600),
    ];
    for (from, to, had, want, count) in cases {
        converts(from, to, had, want, count);
    }
}

#[test]
fn a_layer_too_short_for_a_frame_becomes_empty() {
    let dir = tempfile::tempdir().unwrap();
    for (from, to, had) in [(96_000u32, 44_100.0, 1usize), (768_000, 8_000.0, 47)] {
        let path = dir.path().join(format!("{from}.caf"));
        float_file(&path, from, 2, &vec![0.25; 2 * had]);
        let layer = read_layer(&path, f64::from(from), None).unwrap();
        assert_eq!(layer.left.len(), had);
        for want in [None, Some(0)] {
            for back in [
                read_layer(&path, to, want).unwrap(),
                resample_layer(&layer, to, want).unwrap(),
            ] {
                assert!(back.left.is_empty() && back.right.is_empty());
                assert_eq!(back.rate, to);
            }
        }
    }
}

#[test]
fn a_wanted_count_must_fit_and_changes_nothing_at_the_same_rate() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.caf");
    let layer = played(3, 1_000);
    let samples: Vec<f32> = layer
        .left
        .iter()
        .zip(&layer.right)
        .flat_map(|(l, r)| [*l, *r])
        .collect();
    float_file(&path, 48_000, 2, &samples);
    for want in [None, Some(1_000), Some(1_003), Some(5), Some(u64::MAX)] {
        same(&read_layer(&path, RATE, want).unwrap(), &layer);
        same(&resample_layer(&layer, RATE, want).unwrap(), &layer);
    }
    // 918.75 frames.
    for want in [0, 1, 900, 930, 1_000, u64::MAX] {
        assert!(read_layer(&path, 44_100.0, Some(want)).is_err(), "{want}");
        assert!(resample_layer(&layer, 44_100.0, Some(want)).is_err());
    }
    for want in [917, 921] {
        let back = read_layer(&path, 44_100.0, Some(want)).unwrap();
        assert_eq!(back.left.len() as u64, want);
    }
}

/// Silence that was never sent is not written out either.
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn silent_chunks_take_no_room_on_the_disk() {
    use std::os::unix::fs::MetadataExt;
    let dir = tempfile::tempdir().unwrap();
    let w = LoopWriter::start(dir.path()).unwrap();
    let path = dir.path().join(LOOPS_DIR).join("Loop 1.caf");
    // 100 MB of silence, a chunk, and as much again.
    w.chunk(0, LoopId::One, RATE, 800, chunk(0, 800));
    until("the chunk is written", || {
        frames_in(&path) == 801 * CHUNK_FRAMES as u64
    });
    // As a crash leaves it.
    assert!(!CafReader::open(&path).unwrap().info().size_known);
    let whole = |frames: usize| {
        let back = read_layer(&path, RATE, None).unwrap();
        assert_eq!(back.left.len(), frames);
        let (at, end) = (800 * CHUNK_FRAMES, 801 * CHUNK_FRAMES);
        assert!(back.left[..at].iter().all(|s| s.to_bits() == 0));
        assert!((at..end).all(|i| (back.left[i], back.right[i]) == value(0, i)));
        assert!(back.right[end..].iter().all(|s| s.to_bits() == 0));
    };
    whole(801 * CHUNK_FRAMES);
    let frames = 1_600 * CHUNK_FRAMES + 5;
    w.done(0, frames as u64);
    let file = written(&w, 0);
    assert_eq!(file.hash, hash_file(&path).unwrap());
    whole(frames);
    // The Mac's file system fills up to 16 MB of a hole, so not nothing.
    let meta = std::fs::metadata(&path).unwrap();
    let on_disk = meta.blocks() * 512;
    assert!(
        meta.len() > 200 << 20 && on_disk < 40 << 20,
        "{on_disk} bytes"
    );
}

#[test]
fn one_channel_reads_as_two_and_none_as_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mono.caf");
    float_file(&path, 48_000, 1, &[0.1, -0.2, 0.3]);
    let back = read_layer(&path, RATE, None).unwrap();
    assert_eq!(back.left, [0.1, -0.2, 0.3]);
    assert_eq!(back.right, back.left);
    let path = dir.path().join("empty.caf");
    float_file(&path, 48_000, 2, &[]);
    for to in [48_000.0, 44_100.0] {
        assert!(read_layer(&path, to, None).unwrap().left.is_empty());
    }
}

#[test]
fn bad_files_and_rates_are_errors() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.caf");
    assert!(matches!(
        read_layer(&path, RATE, None),
        Err(MediaError::Io(_))
    ));
    assert!(read_layer(dir.path(), RATE, None).is_err());
    std::fs::write(&path, b"").unwrap();
    assert!(matches!(
        read_layer(&path, RATE, None),
        Err(MediaError::NotCaf(_))
    ));
    let good = dir.path().join("good.caf");
    float_file(&good, 48_000, 2, &[0.25; 64]);
    for rate in [f64::NAN, f64::INFINITY, 0.0, -1.0, 1e12] {
        assert!(read_layer(&good, rate, None).is_err(), "{rate}");
    }
    // Every single damaged byte of the header: an answer, never a panic.
    let bytes = std::fs::read(&good).unwrap();
    for at in 0..bytes.len() - 64 * 4 {
        for flip in [0x01, 0x80, 0xFF] {
            let mut bad = bytes.clone();
            bad[at] ^= flip;
            std::fs::write(&path, &bad).unwrap();
            if let Ok(pcm) = read_layer(&path, RATE, None) {
                assert!(pcm.left.len() <= bytes.len(), "byte {at}");
            }
        }
    }
    // A rate no device has would make a small file huge at another.
    for (rate, ok) in [
        (1u32, false),
        (1_000, false),
        (7_999, false),
        (8_000, true),
        (768_000, true),
    ] {
        let path = dir.path().join(format!("{rate}.caf"));
        float_file(&path, rate, 2, &[0.25; 64]);
        for to in [f64::from(rate), 192_000.0] {
            assert_eq!(read_layer(&path, to, None).is_ok(), ok, "{rate} at {to}");
        }
    }
    // A length that takes no room on the disk, but would in memory.
    let long = dir.path().join("long.caf");
    let w = CafWriter::create(&long, 48_000, 2, BitDepth::Float32, WriteMode::Recording);
    drop(w.unwrap());
    let file = std::fs::OpenOptions::new().write(true).open(&long).unwrap();
    if file.set_len(1 << 40).is_ok() {
        assert!(matches!(
            read_layer(&long, RATE, None),
            Err(MediaError::Unsupported(_))
        ));
    }
}
