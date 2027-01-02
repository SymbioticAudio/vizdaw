//! The memory a loop records into and plays from (looper design,
//! "Memory"): layers made of fixed chunks handed over before they are
//! needed, and a holding buffer of the input of the last 2 seconds.
//!
//! A function marked `// RT` never allocates, frees, locks or panics.

use std::sync::Arc;

use super::held::Levels;

/// The frames in one [`Chunk`].
pub const CHUNK_FRAMES: usize = 16_384;

/// One fixed block of stereo audio, 128 KB.
pub struct Chunk {
    /// The left channel.
    pub left: [f32; CHUNK_FRAMES],
    /// The right channel.
    pub right: [f32; CHUNK_FRAMES],
}

impl Chunk {
    /// A new chunk of silence on the heap. Allocates: not for the audio
    /// thread.
    // `core-dsp` is optimised in debug builds too, so the value is built in
    // place, not on the stack (a test holds it to that).
    pub fn silent() -> SharedChunk {
        Arc::new(Chunk {
            left: [0.0; CHUNK_FRAMES],
            right: [0.0; CHUNK_FRAMES],
        })
    }
}

/// A chunk that may have more than one holder. It is written only while it
/// has one ([`Arc::get_mut`]).
pub type SharedChunk = Arc<Chunk>;

/// The chunk that holds `frame`, and the place in it. // RT
fn locate(frame: u64) -> (usize, usize) {
    const LEN: u64 = CHUNK_FRAMES as u64;
    let chunk = usize::try_from(frame / LEN).unwrap_or(usize::MAX);
    (chunk, (frame % LEN) as usize)
}

/// One layer of a loop, in chunks.
///
/// Dropping a layer frees its chunk list, and every chunk nothing else
/// holds: drop it only off the audio thread.
pub struct LayerAudio {
    /// The places for chunks, never emptied. Those not filled are silent.
    chunks: Box<[Option<SharedChunk>]>,
    /// The highest written frame + 1.
    frames: u64,
}

impl LayerAudio {
    /// A layer with places for `chunks` chunks and none in them yet.
    /// Allocates: not for the audio thread.
    pub fn with_capacity(chunks: usize) -> LayerAudio {
        LayerAudio {
            chunks: std::iter::repeat_with(|| None).take(chunks).collect(),
            frames: 0,
        }
    }

    /// A layer holding these samples (as many as the shorter side has),
    /// with no free places. Allocates: not for the audio thread.
    pub fn from_samples(left: &[f32], right: &[f32]) -> LayerAudio {
        let chunks = left.len().min(right.len()).div_ceil(CHUNK_FRAMES);
        let mut layer = LayerAudio::with_capacity(chunks);
        for place in &mut layer.chunks {
            *place = Some(Chunk::silent());
        }
        layer.write_run(0, left, right);
        layer
    }

    /// The highest written frame + 1. // RT
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// Writes one frame. False, and nothing is written, if no chunk is
    /// there or the chunk has another holder. // RT
    pub fn write(&mut self, at: u64, l: f32, r: f32) -> bool {
        self.write_run(at, &[l], &[r]) == 1
    }

    /// Writes a run of frames from `at`, as many as the shorter side has.
    /// Stops at the first frame [`LayerAudio::write`] would refuse, and
    /// returns how many it wrote. // RT
    pub fn write_run(&mut self, at: u64, left: &[f32], right: &[f32]) -> usize {
        let n = left.len().min(right.len());
        let mut done = 0;
        while done < n {
            let Some(frame) = at.checked_add(done as u64) else {
                break;
            };
            let (index, offset) = locate(frame);
            let place = self.chunks.get_mut(index).and_then(Option::as_mut);
            let Some(chunk) = place.and_then(Arc::get_mut) else {
                break;
            };
            let len = (n - done).min(CHUNK_FRAMES - offset);
            let from = left.iter().skip(done).take(len);
            for (to, s) in chunk.left.iter_mut().skip(offset).zip(from) {
                *to = *s;
            }
            let from = right.iter().skip(done).take(len);
            for (to, s) in chunk.right.iter_mut().skip(offset).zip(from) {
                *to = *s;
            }
            done += len;
            self.frames = self.frames.max(frame.saturating_add(len as u64));
        }
        done
    }

    /// The frame at `at`; silence from [`LayerAudio::frames`] on. // RT
    pub fn read(&self, at: u64) -> (f32, f32) {
        let (mut l, mut r) = ([0.0], [0.0]);
        self.read_run(at, &mut l, &mut r);
        let ([l], [r]) = (l, r);
        (l, r)
    }

    /// Fills the two sides, as far as the shorter one goes, with the frames
    /// from `at`, as [`LayerAudio::read`] gives them. // RT
    pub fn read_run(&self, at: u64, left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(right.len());
        left.iter_mut().take(n).for_each(|s| *s = 0.0);
        right.iter_mut().take(n).for_each(|s| *s = 0.0);
        let written = self.frames.saturating_sub(at);
        let n = usize::try_from(written).map_or(n, |w| n.min(w));
        let mut done = 0;
        while done < n {
            // Below `frames`, so this does not overflow.
            let (index, offset) = locate(at + done as u64);
            let len = (n - done).min(CHUNK_FRAMES - offset);
            let Some(chunk) = self.chunk(index) else {
                // A gap: already silent.
                done += len;
                continue;
            };
            let to = left.iter_mut().skip(done).take(len);
            for (to, s) in to.zip(chunk.left.iter().skip(offset)) {
                *to = *s;
            }
            let to = right.iter_mut().skip(done).take(len);
            for (to, s) in to.zip(chunk.right.iter().skip(offset)) {
                *to = *s;
            }
            done += len;
        }
    }

    /// Puts `chunk` in the next free place; it should be silent, since
    /// frames skipped by a write keep what it holds. With no free place it
    /// comes back in `Err`, so that it is not freed here. // RT
    pub fn give(&mut self, chunk: SharedChunk) -> Result<(), SharedChunk> {
        match self.chunks.iter_mut().find(|place| place.is_none()) {
            Some(place) => {
                *place = Some(chunk);
                Ok(())
            }
            None => Err(chunk),
        }
    }

    /// Puts `chunk`, which should be silent, in the `i`th place, leaving the
    /// places before it as they are: a missing chunk reads as silence. With
    /// no such place, or one already filled, it comes back in `Err`. // RT
    pub fn give_at(&mut self, i: usize, chunk: SharedChunk) -> Result<(), SharedChunk> {
        match self.chunks.get_mut(i) {
            Some(place) if place.is_none() => {
                *place = Some(chunk);
                Ok(())
            }
            _ => Err(chunk),
        }
    }

    /// How many chunks the layer has places for. // RT
    pub fn places(&self) -> usize {
        self.chunks.len()
    }

    /// Forgets the frames from `frames` on: they read as silence. The
    /// chunks stay. // RT
    pub(super) fn shorten(&mut self, frames: u64) {
        self.frames = self.frames.min(frames);
    }

    /// The `i`th chunk, if it has been given. // RT
    pub fn chunk(&self, i: usize) -> Option<&SharedChunk> {
        self.chunks.get(i).and_then(Option::as_ref)
    }
}

/// A whole layer off the audio thread; files are read into it.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerPcm {
    /// The left channel.
    pub left: Vec<f32>,
    /// The right channel.
    pub right: Vec<f32>,
    /// Frames per second.
    pub rate: f64,
}

/// How long [`Holding`] keeps input.
const HOLDING_SECONDS: f64 = 2.0;
/// The most frames it keeps, whatever the rate: 2 seconds at 768 kHz.
const HOLDING_MOST: f64 = 1_536_000.0;

/// `buf` as a ring, one turn from the place of run frame `frame`. // RT
pub(super) fn ring<T>(buf: &mut [T], frame: u64) -> impl Iterator<Item = &mut T> {
    let pos = frame.checked_rem(buf.len() as u64).unwrap_or(0) as usize;
    let (head, tail) = buf.split_at_mut(pos);
    tail.iter_mut().chain(head)
}

/// The last 2 seconds of input, addressed by run frame.
pub struct Holding {
    left: Box<[f32]>,
    right: Box<[f32]>,
    /// The first run frame since the buffer last started afresh.
    start: u64,
    /// One past the newest run frame; None before the first block.
    end: Option<u64>,
    /// Where it was silent and where it had attacks.
    pub(super) levels: Levels,
}

impl Holding {
    /// An empty buffer for this rate; one that holds nothing if the rate is
    /// not finite and above zero. It keeps less than 2 seconds above
    /// 768 kHz. Allocates: not for the audio thread.
    pub fn new(sample_rate: f64) -> Holding {
        let frames = sample_rate * HOLDING_SECONDS;
        let len = if frames.is_finite() {
            // The cast saturates, and takes a negative to 0.
            frames.min(HOLDING_MOST).round() as usize
        } else {
            0
        };
        Holding {
            left: vec![0.0; len].into_boxed_slice(),
            right: vec![0.0; len].into_boxed_slice(),
            start: 0,
            end: None,
            levels: Levels::new(sample_rate),
        }
    }

    /// Takes a block of input whose first sample is at run frame `run`.
    /// Frames skipped since the last block read as silence; a `run` before
    /// the end of the last block starts afresh. // RT
    pub fn push(&mut self, run: u64, l: &[f32], r: &[f32]) {
        let n = l.len().min(r.len());
        let size = self.left.len();
        match self.end {
            Some(end) if run >= end => {
                let gap = usize::try_from(run - end).map_or(size, |g| g.min(size));
                ring(&mut self.left, end).take(gap).for_each(|s| *s = 0.0);
                ring(&mut self.right, end).take(gap).for_each(|s| *s = 0.0);
            }
            _ => self.start = run,
        }
        // Of a block longer than the buffer, only the last part stays.
        let skip = n.saturating_sub(size);
        let first = run.saturating_add(skip as u64);
        let from = l.iter().take(n).skip(skip);
        for (to, s) in ring(&mut self.left, first).zip(from) {
            *to = *s;
        }
        let from = r.iter().take(n).skip(skip);
        for (to, s) in ring(&mut self.right, first).zip(from) {
            *to = *s;
        }
        self.end = Some(run.saturating_add(n as u64));
        self.levels.add(run, l, r);
    }

    /// Fills the two sides with the input from run frame `run` on, all of
    /// which must be here still. // RT
    pub(super) fn read_run(&self, run: u64, left: &mut [f32], right: &mut [f32]) {
        let pos = run.checked_rem(self.left.len() as u64).unwrap_or(0) as usize;
        for (to, from) in [(left, &self.left), (right, &self.right)] {
            let (head, tail) = from.split_at(pos);
            for (to, s) in to.iter_mut().zip(tail.iter().chain(head)) {
                *to = *s;
            }
        }
    }

    /// The input at run frame `run`: None once it is overwritten, or if it
    /// is not yet in. // RT
    pub fn at(&self, run: u64) -> Option<(f32, f32)> {
        let end = self.end?;
        let size = self.left.len() as u64;
        if run >= end || run < self.start.max(end.saturating_sub(size)) {
            return None;
        }
        let pos = run.checked_rem(size)? as usize;
        Some((*self.left.get(pos)?, *self.right.get(pos)?))
    }
}
