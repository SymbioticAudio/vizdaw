//! Loop files (looper design, "Loop files"): each layer of a looper goes
//! into a CAF of its own in [`LOOPS_DIR`] while it is played, and is read
//! back from there.
//!
//! **What is stored** is the layer as it was played: 32-bit float stereo at
//! the rate it was captured at. Its speed and direction are the song's to
//! know.
//!
//! **The writer** ([`LoopWriter`]) has one thread for a song. The chunks are
//! shared with the engine, which never changes one it has sent, and stay in
//! memory until the layer's file is whole. The thread brings a file up to
//! what is in memory, so a chunk may come late, twice or changed. A file is
//! in recording mode (data size −1 until it is finished, so a crash leaves
//! a readable file) and synced every [`SYNC_EVERY`].
//!
//! **When a file fails** (a full disk, a folder that is gone) its layer
//! stays in memory, and the other layers go on. The error comes once, as the
//! layer's result, maybe before the layer has ended. [`LoopWriter::retry`]
//! then writes all of it into a new file. What reached the first file is
//! kept until that is whole.

use crate::MediaError;
use crate::caf::{CafReader, CafWriter, WriteMode, new_file};
use crate::export::scale_frames;
use crate::record::{SYNC_EVERY, guard};
use crate::resample::{Resampler, gcd};
use core_dsp::looper::{CHUNK_FRAMES, LayerPcm, LoopId, SharedChunk};
use core_fsafe::FileId;
use core_model::format::BitDepth;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs::File;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// The folder of the layers' files in a song package.
pub const LOOPS_DIR: &str = "Media/Loops";

/// The longest layer that is written or read. A looper's memory holds 10
/// minutes; what is left out as silent, and Half, can make a layer longer.
const MOST_SECONDS: u64 = 40 * 60;
/// The most frames, whatever the rate: 3.7 GB in memory.
const MOST_FRAMES: u64 = MOST_SECONDS * 192_000;
/// How many numbered names are tried for a file.
const MAX_NAMES: u32 = 100_000;
/// How far the converter's filter reaches at most, in input frames.
const REACH: u32 = 4096;
const CHUNK: u64 = CHUNK_FRAMES as u64;

/// A layer's finished file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoopFile {
    /// Its path.
    pub path: PathBuf,
    /// Its length: that of the layer.
    pub frames: u64,
    /// BLAKE3 hex of its sample bytes.
    pub hash: String,
}

/// What became of a layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoopWritten {
    /// The layer.
    pub layer: u64,
    /// Its file, or why there is none: then its audio is still in memory
    /// ([`LoopWriter::audio`]) and may be tried again
    /// ([`LoopWriter::retry`]).
    pub result: Result<LoopFile, MediaError>,
}

/// A layer that has no finished file yet.
struct Layer {
    id: LoopId,
    rate: f64,
    /// By their place; `None` is silent.
    chunks: Vec<Option<SharedChunk>>,
    /// Its length, once it has ended.
    frames: Option<u64>,
    /// Its file failed: nothing is written until it is tried again.
    failed: bool,
}

/// What the thread is to do.
enum Job {
    /// Bring the layer's file up to what is in memory.
    Write(u64),
    /// Remove the layer's files, and this one.
    Remove(u64, Option<Made>),
}

#[derive(Default)]
struct State {
    layers: BTreeMap<u64, Layer>,
    /// Layers of which nothing more is taken: ended, or dropped.
    ended: BTreeSet<u64>,
    jobs: VecDeque<Job>,
    /// Results nobody has taken, with the finished file.
    results: Vec<(LoopWritten, Option<Made>)>,
    /// The writer is being dropped.
    closing: bool,
}

impl State {
    /// Has the thread look at a layer, unless it is about to.
    fn write(&mut self, layer: u64) {
        let queued = |j: &Job| matches!(j, Job::Write(l) if *l == layer);
        if !self.jobs.iter().any(queued) {
            self.jobs.push_back(Job::Write(layer));
        }
    }

    /// The layer's file failed. The error is told once.
    fn fail(&mut self, layer: u64, e: MediaError) {
        match self.layers.get_mut(&layer) {
            Some(l) if !l.failed => l.failed = true,
            _ => return,
        }
        let result = Err(e);
        self.results.push((LoopWritten { layer, result }, None));
    }
}

/// Never held while the disk is used.
#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    /// There is a job, or the writer closes.
    work: Condvar,
    /// There is a result, or one will not come.
    news: Condvar,
    /// Test hook: the disk is full.
    #[cfg(test)]
    full: std::sync::atomic::AtomicBool,
}

/// Writes the layers of a song's loopers into its package.
///
/// The caller numbers the layers, each differently for as long as the writer
/// lives, whichever looper or engine they come from. No method waits for the
/// disk but [`LoopWriter::wait`]; dropping the writer does. A song that moves
/// to another folder needs a new writer.
pub struct LoopWriter {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl LoopWriter {
    /// Starts the thread for the song in the folder `package`, which must be
    /// there. [`LOOPS_DIR`] is made with the first file.
    pub fn start(package: &Path) -> Result<LoopWriter, MediaError> {
        check_package(package)?;
        let shared = Arc::new(Shared::default());
        let mut files = Files {
            package: package.to_path_buf(),
            shared: Arc::clone(&shared),
            open: BTreeMap::new(),
            synced: Instant::now(),
        };
        let thread = std::thread::Builder::new()
            .name("vizdaw-loops".into())
            .spawn(move || files.run())
            .map_err(|e| MediaError::Io(format!("loop writer thread: {e}")))?;
        Ok(LoopWriter {
            shared,
            thread: Some(thread),
        })
    }

    /// Takes the chunk at `index` of a layer of loop `id`, captured at
    /// `rate`; the file is named after the loop. They may come in any order;
    /// one that comes again takes the place of the one before, and one that
    /// never comes is silent. A layer's first chunk settles its loop and
    /// rate. Chunks of a layer that has ended or was dropped are ignored.
    pub fn chunk(&self, layer: u64, id: LoopId, rate: f64, index: u32, chunk: SharedChunk) {
        let mut state = guard(&self.shared.state);
        if state.ended.contains(&layer) {
            return;
        }
        let to = state.layers.entry(layer).or_insert_with(|| Layer {
            id,
            rate,
            chunks: Vec::new(),
            frames: None,
            failed: false,
        });
        if u64::from(index) >= MOST_FRAMES / CHUNK {
            state.fail(layer, too_long());
            self.shared.news.notify_all();
            return;
        }
        let index = index as usize;
        if to.chunks.len() <= index {
            to.chunks.resize(index + 1, None);
        }
        if let Some(place) = to.chunks.get_mut(index) {
            *place = Some(chunk);
        }
        if !to.failed {
            state.write(layer);
            self.shared.work.notify_one();
        }
    }

    /// The layer has ended and is `frames` long; all its chunks have come.
    /// Its result follows, unless its file has failed.
    pub fn done(&self, layer: u64, frames: u64) {
        let mut state = guard(&self.shared.state);
        if !state.ended.insert(layer) {
            return;
        }
        let Some(ended) = state.layers.get_mut(&layer) else {
            let result = Err(MediaError::Refused("no audio came for the layer".into()));
            state.results.push((LoopWritten { layer, result }, None));
            self.shared.news.notify_all();
            return;
        };
        ended.frames = Some(frames);
        if !ended.failed {
            state.write(layer);
            self.shared.work.notify_one();
        }
    }

    /// The layer is not wanted: its audio, its file and its result go, also
    /// when it is finished but nobody has taken the result. Once the result
    /// is taken, the file is the caller's and stays.
    pub fn drop_layer(&self, layer: u64) {
        let mut state = guard(&self.shared.state);
        state.ended.insert(layer);
        state.layers.remove(&layer);
        let place = state.results.iter().position(|(w, _)| w.layer == layer);
        let made = place.and_then(|i| state.results.remove(i).1);
        state.jobs.push_back(Job::Remove(layer, made));
        self.shared.work.notify_one();
        self.shared.news.notify_all();
    }

    /// The results that nobody has taken, in the order they came.
    pub fn finished(&self) -> Vec<LoopWritten> {
        let results = std::mem::take(&mut guard(&self.shared.state).results);
        results.into_iter().map(|(written, _)| written).collect()
    }

    /// Takes the layer's result, waiting for it up to `up_to`. `None` when
    /// it has not come by then, and at once when none is on its way: the
    /// layer is unknown, dropped, or its result was taken.
    pub fn wait(&self, layer: u64, up_to: Duration) -> Option<LoopWritten> {
        let start = Instant::now();
        let mut state = guard(&self.shared.state);
        loop {
            if let Some(i) = state.results.iter().position(|(w, _)| w.layer == layer) {
                return Some(state.results.remove(i).0);
            }
            if state.layers.get(&layer).is_none_or(|l| l.failed) {
                return None;
            }
            let left = up_to.checked_sub(start.elapsed())?;
            let woken = self.shared.news.wait_timeout(state, left);
            state = woken.unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    /// Writes a layer whose file failed again, all of it into a new file;
    /// another result follows. It may still be being recorded. False if the
    /// layer has not failed. An error nobody has taken is forgotten.
    pub fn retry(&self, layer: u64) -> bool {
        let mut state = guard(&self.shared.state);
        match state.layers.get_mut(&layer) {
            Some(l) if l.failed => l.failed = false,
            _ => return false,
        }
        state.results.retain(|(w, _)| w.layer != layer);
        state.write(layer);
        self.shared.work.notify_one();
        true
    }

    /// The audio of a layer that has no finished file, as far as it has
    /// come. Copies it.
    pub fn audio(&self, layer: u64) -> Option<LayerPcm> {
        let (chunks, frames, rate) = {
            let state = guard(&self.shared.state);
            let l = state.layers.get(&layer)?;
            (l.chunks.clone(), l.frames, l.rate)
        };
        let here = chunks.len() as u64 * CHUNK;
        let frames = frames.filter(|f| *f <= MOST_FRAMES).unwrap_or(here) as usize;
        let (mut left, mut right) = (Vec::new(), Vec::new());
        for (chunk, n) in pieces(&chunks, frames) {
            match chunk {
                Some(c) => {
                    left.extend(c.left.iter().take(n));
                    right.extend(c.right.iter().take(n));
                }
                None => {
                    left.resize(left.len() + n, 0.0);
                    right.resize(right.len() + n, 0.0);
                }
            }
        }
        Some(LayerPcm { left, right, rate })
    }
}

impl Drop for LoopWriter {
    /// Finishes what is queued, and tries the layers whose file failed once
    /// more: their audio goes with the writer. A layer that has not ended
    /// leaves the file a crash would.
    fn drop(&mut self) {
        {
            let mut state = guard(&self.shared.state);
            let failed = state.layers.iter_mut().filter(|(_, l)| l.failed);
            let again: Vec<u64> = failed
                .map(|(layer, l)| {
                    l.failed = false;
                    *layer
                })
                .collect();
            again.into_iter().for_each(|layer| state.write(layer));
            state.closing = true;
        }
        self.shared.work.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// A file this writer made.
struct Made {
    path: PathBuf,
    id: FileId,
}

impl Made {
    /// Whether it is still what its path names.
    fn check(&self) -> Result<(), MediaError> {
        let gone = |why: String| MediaError::Io(format!("{}: {why}", self.path.display()));
        let there = File::open(&self.path).and_then(|f| core_fsafe::file_id(&f));
        match there {
            Ok(id) if id == self.id => Ok(()),
            Ok(_) => Err(gone("another file took its place".into())),
            Err(e) => Err(gone(e.to_string())),
        }
    }

    /// Removes it, unless its path names another file by now.
    fn remove(&self) {
        if self.check().is_ok() {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// A layer's file while it is written.
struct Open {
    writer: CafWriter,
    made: Made,
    /// What each whole chunk of the file was written from.
    from: Vec<Option<SharedChunk>>,
    /// Something was written since the last sync.
    dirty: bool,
}

/// The files of one layer.
#[derive(Default)]
struct Slot {
    open: Option<Open>,
    /// Files that failed but hold a part of the layer.
    parts: Vec<Made>,
}

/// The thread's side.
struct Files {
    package: PathBuf,
    shared: Arc<Shared>,
    /// By layer.
    open: BTreeMap<u64, Slot>,
    synced: Instant,
}

impl Files {
    fn run(&mut self) {
        while let Some(job) = self.next_job() {
            match job {
                Some(Job::Write(layer)) => self.write(layer),
                Some(Job::Remove(layer, made)) => {
                    let slot = self.open.remove(&layer).unwrap_or_default();
                    let open = slot.open.map(|o| o.made);
                    let all = open.into_iter().chain(slot.parts).chain(made);
                    all.for_each(|m| m.remove());
                }
                None => {}
            }
            if self.synced.elapsed() >= SYNC_EVERY {
                self.sync();
            }
        }
        self.sync();
    }

    /// Waits for the next job. `Some(None)`: a sync is due. `None`: the
    /// writer closes, and all jobs are done.
    fn next_job(&self) -> Option<Option<Job>> {
        let syncs = self.open.values().any(|s| s.open.is_some());
        let mut state = guard(&self.shared.state);
        loop {
            if let Some(job) = state.jobs.pop_front() {
                return Some(Some(job));
            }
            if state.closing {
                return None;
            }
            let work = &self.shared.work;
            state = if syncs {
                let Some(left) = SYNC_EVERY.checked_sub(self.synced.elapsed()) else {
                    return Some(None);
                };
                let woken = work.wait_timeout(state, left);
                woken.unwrap_or_else(PoisonError::into_inner).0
            } else {
                work.wait(state).unwrap_or_else(PoisonError::into_inner)
            };
        }
    }

    /// Syncs the files, and finds those that are gone.
    fn sync(&mut self) {
        let mut failed = Vec::new();
        for (layer, slot) in &mut self.open {
            let Some(open) = &mut slot.open else {
                continue;
            };
            let synced = if open.dirty {
                open.writer.sync()
            } else {
                Ok(())
            };
            open.dirty = false;
            if let Err(e) = synced.and_then(|()| open.made.check()) {
                failed.push((*layer, e));
            }
        }
        for (layer, e) in failed {
            self.fail(layer, e);
        }
        self.synced = Instant::now();
    }

    /// Brings a layer's file up to what is in memory, and finishes it if
    /// the layer has ended.
    fn write(&mut self, layer: u64) {
        // One layer's fault must not stop the others.
        let wrote = catch_unwind(AssertUnwindSafe(|| self.bring_up(layer)));
        let (file, made) = match wrote {
            Ok(Ok(None)) => return,
            Ok(Ok(Some(finished))) => finished,
            Ok(Err(e)) => return self.fail(layer, e),
            Err(_) => {
                let e = MediaError::Io("the loop writer stopped unexpectedly".into());
                return self.fail(layer, e);
            }
        };
        let slot = self.open.remove(&layer).unwrap_or_default();
        slot.parts.iter().for_each(Made::remove);
        let mut state = guard(&self.shared.state);
        if state.layers.remove(&layer).is_none() {
            // Dropped meanwhile.
            state.jobs.push_back(Job::Remove(layer, Some(made)));
            return;
        }
        let result = Ok(file);
        state
            .results
            .push((LoopWritten { layer, result }, Some(made)));
        self.shared.news.notify_all();
    }

    /// The finished file, if the layer has ended.
    fn bring_up(&mut self, layer: u64) -> Result<Option<(LoopFile, Made)>, MediaError> {
        let (chunks, ended, id, rate) = {
            let state = guard(&self.shared.state);
            let Some(l) = state.layers.get(&layer).filter(|l| !l.failed) else {
                return Ok(None);
            };
            (l.chunks.clone(), l.frames, l.id, l.rate)
        };
        let rate = whole_rate(rate)?;
        let frames = ended.unwrap_or(chunks.len() as u64 * CHUNK);
        check_length(frames, rate)?;
        let slot = self.open.entry(layer).or_default();
        if slot.open.is_none() {
            slot.open = Some(create(&self.package, id, rate)?);
        }
        let Some(open) = &mut slot.open else {
            return Ok(None);
        };
        #[cfg(test)]
        if self.shared.full.load(std::sync::atomic::Ordering::Relaxed) {
            open.writer.fail_writes_for_test();
        }
        open.bring_up(&chunks, frames)?;
        if ended.is_none() {
            return Ok(None);
        }
        let Some(open) = slot.open.take() else {
            return Ok(None);
        };
        let written = open.writer.finish();
        let checked = written.and_then(|w| open.made.check().map(|()| w));
        let written = match checked {
            Ok(written) => written,
            Err(e) => {
                slot.parts.push(open.made);
                return Err(e);
            }
        };
        let file = LoopFile {
            path: open.made.path.clone(),
            frames: written.frames,
            hash: written.content_hash,
        };
        Ok(Some((file, open.made)))
    }

    /// Gives up a layer's file. What is in it stays until the layer is
    /// written or dropped.
    fn fail(&mut self, layer: u64, e: MediaError) {
        let slot = self.open.entry(layer).or_default();
        if let Some(open) = slot.open.take() {
            let empty = open.writer.frames() == 0;
            // If the size cannot be written, the file reads as a crash
            // leaves it.
            let _ = open.writer.finish_partial();
            if empty {
                open.made.remove();
            } else {
                slot.parts.push(open.made);
            }
        }
        guard(&self.shared.state).fail(layer, e);
        self.shared.news.notify_all();
    }
}

impl Open {
    /// Writes what differs from the first `frames` frames of `chunks`.
    fn bring_up(&mut self, chunks: &[Option<SharedChunk>], frames: u64) -> Result<(), MediaError> {
        let mut samples = Vec::with_capacity(2 * CHUNK_FRAMES);
        for (i, (chunk, n)) in pieces(chunks, frames as usize).enumerate() {
            let new = chunks.get(i).and_then(Option::as_ref);
            let old = self.from.get(i);
            if old.is_some_and(|old| same(old.as_ref(), new)) {
                continue;
            }
            samples.clear();
            match chunk {
                Some(c) => {
                    let both = c.left.iter().zip(&c.right).take(n);
                    samples.extend(both.flat_map(|(l, r)| [*l, *r]));
                }
                None => samples.resize(2 * n, 0.0),
            }
            self.dirty = true;
            if let Some(old) = self.from.get_mut(i) {
                self.writer.rewrite(i as u64 * CHUNK, &samples)?;
                *old = new.cloned();
            } else {
                self.writer.write(&samples)?;
                self.from.push(new.cloned());
            }
        }
        self.writer.truncate(frames)
    }
}

/// Whether both are the same chunk. A chunk that is held is never changed.
fn same(a: Option<&SharedChunk>, b: Option<&SharedChunk>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// The chunks of a layer of `frames` frames, and how many of each count.
fn pieces(
    chunks: &[Option<SharedChunk>],
    frames: usize,
) -> impl Iterator<Item = (Option<&SharedChunk>, usize)> {
    (0..frames.div_ceil(CHUNK_FRAMES)).map(move |i| {
        let n = (frames - i * CHUNK_FRAMES).min(CHUNK_FRAMES);
        (chunks.get(i).and_then(Option::as_ref), n)
    })
}

fn check_package(package: &Path) -> Result<(), MediaError> {
    // Never made here: a song that was moved or is on a disk that is gone
    // must not leave a folder in its old place.
    if std::fs::metadata(package)?.is_dir() {
        Ok(())
    } else {
        let what = format!("{} is not a folder", package.display());
        Err(MediaError::Io(what))
    }
}

/// A new file for a layer of loop `id`: "Loop 1", "Loop 1 2", ….
fn create(package: &Path, id: LoopId, rate: u32) -> Result<Open, MediaError> {
    let dir = package.join(LOOPS_DIR);
    check_package(package)?;
    std::fs::create_dir_all(&dir)?;
    let name = match id {
        LoopId::One => "Loop 1",
        LoopId::Two => "Loop 2",
    };
    for n in 1..=MAX_NAMES {
        let path = dir.join(if n == 1 {
            format!("{name}.caf")
        } else {
            format!("{name} {n}.caf")
        });
        let file = match new_file(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        };
        let begun = core_fsafe::file_id(&file)
            .map_err(MediaError::from)
            .and_then(|id| {
                let (depth, mode) = (BitDepth::Float32, WriteMode::Recording);
                let writer = CafWriter::begin(file, rate, 2, depth, mode)?;
                writer.sync()?;
                Ok((writer, id))
            });
        return match begun {
            Ok((writer, id)) => Ok(Open {
                writer,
                made: Made { path, id },
                from: Vec::new(),
                dirty: false,
            }),
            Err(e) => {
                let _ = std::fs::remove_file(&path);
                Err(e)
            }
        };
    }
    Err(MediaError::Io("no free name for a loop's file".into()))
}

fn too_long() -> MediaError {
    MediaError::Unsupported("a loop's layer of this length".into())
}

fn check_length(frames: u64, rate: u32) -> Result<(), MediaError> {
    if frames > MOST_FRAMES || frames > MOST_SECONDS * u64::from(rate) {
        return Err(too_long());
    }
    Ok(())
}

/// A device's rate as a file holds it: a whole number of Hz.
fn whole_rate(rate: f64) -> Result<u32, MediaError> {
    let whole = rate.round();
    if (1.0..=768_000.0).contains(&whole) {
        Ok(whole as u32)
    } else {
        Err(MediaError::Unsupported(format!("a sample rate of {rate}")))
    }
}

/// Reads a layer's file, also one a crash left, for an engine at `to_rate`.
/// At the file's own rate it is bit for bit what was written; else it is
/// converted, and is as long as the layer is at the new rate, rounded to
/// the nearest frame. A file of one channel gives it on both sides.
pub fn read_layer(path: &Path, to_rate: f64) -> Result<LayerPcm, MediaError> {
    let to = whole_rate(to_rate)?;
    let reader = CafReader::open(path)?;
    let (from, frames) = (reader.info().sample_rate, reader.info().frames);
    let channels = usize::from(reader.info().channels);
    check_length(frames, from)?;
    check_length(scale_frames(frames, from, to), to)?;
    // They grow with what is really read, not with what the file says.
    let (mut left, mut right) = (Vec::new(), Vec::new());
    let mut samples = vec![0.0; CHUNK_FRAMES * channels];
    let mut scratch = Vec::new();
    while (left.len() as u64) < frames {
        let got = reader.read(left.len() as u64, &mut samples, &mut scratch)?;
        if got == 0 {
            let what = format!("{}: it became shorter while it was read", path.display());
            return Err(MediaError::Io(what));
        }
        for frame in samples.chunks_exact(channels).take(got) {
            let sound = |s: Option<&f32>| s.copied().filter(|s| s.is_finite()).unwrap_or(0.0);
            left.push(sound(frame.first()));
            right.push(sound(frame.last()));
        }
    }
    if from != to && !left.is_empty() {
        (left, right) = convert(&left, &right, from, to)?;
    }
    Ok(LayerPcm {
        left,
        right,
        rate: to_rate,
    })
}

/// Converts a layer whose end goes on into its start, as it is played: the
/// filter must not find silence beyond them, which would click.
fn convert(
    left: &[f32],
    right: &[f32],
    from: u32,
    to: u32,
) -> Result<(Vec<f32>, Vec<f32>), MediaError> {
    let frames = left.len();
    let length = scale_frames(frames as u64, from, to);
    // So many frames before the start are a whole number at both rates.
    let step = from / gcd(from, to);
    let lead = REACH.div_ceil(step) * step;
    let skip = u64::from(lead) * u64::from(to) / u64::from(from);
    let (mut out_left, mut out_right) = (Vec::new(), Vec::new());
    let mut seen = 0u64;
    let mut take = |ready: &[f32]| {
        for frame in ready.chunks_exact(2) {
            if let (true, [l, r]) = ((skip..skip + length).contains(&seen), frame) {
                out_left.push(*l);
                out_right.push(*r);
            }
            seen += 1;
        }
        Ok(())
    };
    let mut resampler = Resampler::new(from, to, 2)?;
    let first = (frames - lead as usize % frames) % frames;
    let both = left.iter().zip(right).cycle().skip(first);
    let mut rest = both.take(lead as usize + frames + REACH as usize);
    let mut block = Vec::with_capacity(2 * CHUNK_FRAMES);
    loop {
        block.clear();
        let now = rest.by_ref().take(CHUNK_FRAMES);
        block.extend(now.flat_map(|(l, r)| [*l, *r]));
        if block.is_empty() {
            break;
        }
        resampler.push(&block, &mut take)?;
    }
    resampler.finish(&mut take)?;
    Ok((out_left, out_right))
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_dsp::looper::Chunk;
    use std::sync::atomic::Ordering;

    const LONG: Duration = Duration::from_secs(20);

    fn chunk(value: f32) -> SharedChunk {
        let mut c = Chunk::silent();
        let to = Arc::get_mut(&mut c).unwrap();
        to.left = [value; CHUNK_FRAMES];
        to.right = [-value; CHUNK_FRAMES];
        c
    }

    fn send(w: &LoopWriter, layer: u64, index: u32) {
        let value = layer as f32 + index as f32 / 8.0;
        w.chunk(layer, LoopId::One, 48_000.0, index, chunk(value));
    }

    fn is_layer(pcm: &LayerPcm, layer: u64, frames: usize) {
        assert_eq!((pcm.left.len(), pcm.right.len()), (frames, frames));
        for (i, (l, r)) in pcm.left.iter().zip(&pcm.right).enumerate() {
            let value = layer as f32 + (i / CHUNK_FRAMES) as f32 / 8.0;
            assert_eq!((*l, *r), (value, -value), "frame {i}");
        }
    }

    fn files(package: &Path) -> usize {
        std::fs::read_dir(package.join(LOOPS_DIR)).unwrap().count()
    }

    /// Two layers with one chunk each in their files, and a full disk.
    fn full(package: &Path) -> LoopWriter {
        let w = LoopWriter::start(package).unwrap();
        for layer in 1..3 {
            send(&w, layer, 0);
        }
        let first = |n| package.join(LOOPS_DIR).join(n);
        let start = Instant::now();
        while ["Loop 1.caf", "Loop 1 2.caf"]
            .iter()
            .any(|n| read_layer(&first(n), 48_000.0).map_or(0, |p| p.left.len()) < CHUNK_FRAMES)
        {
            assert!(start.elapsed() < LONG);
            std::thread::sleep(Duration::from_millis(5));
        }
        w.shared.full.store(true, Ordering::Relaxed);
        w
    }

    #[test]
    fn a_full_disk_reports_and_keeps_the_audio_in_memory() {
        let dir = tempfile::tempdir().unwrap();
        let w = full(dir.path());
        send(&w, 1, 1);
        let told = w.wait(1, LONG).expect("the error");
        assert!(matches!(told.result, Err(MediaError::Io(_))));
        send(&w, 1, 2);
        let frames = 2 * CHUNK_FRAMES + 3;
        w.done(1, frames as u64);
        assert!(w.wait(1, LONG).is_none(), "told once");
        assert!(w.finished().is_empty());
        is_layer(&w.audio(1).unwrap(), 1, frames);
        // What reached the disk stays there meanwhile.
        let part = dir.path().join(LOOPS_DIR).join("Loop 1.caf");
        is_layer(&read_layer(&part, 48_000.0).unwrap(), 1, CHUNK_FRAMES);
        // There is room again: the other layer goes on in its file.
        w.shared.full.store(false, Ordering::Relaxed);
        w.done(2, CHUNK_FRAMES as u64);
        let other = w.wait(2, LONG).unwrap().result.unwrap();
        is_layer(&read_layer(&other.path, 48_000.0).unwrap(), 2, CHUNK_FRAMES);
        assert!(!w.retry(2));
        assert!(w.retry(1));
        let file = w.wait(1, LONG).unwrap().result.unwrap();
        is_layer(&read_layer(&file.path, 48_000.0).unwrap(), 1, frames);
        assert!(!part.exists(), "the part went when the whole was written");
        assert_eq!(files(dir.path()), 2);
    }

    #[test]
    fn a_dropped_layer_leaves_no_part_either() {
        let dir = tempfile::tempdir().unwrap();
        let w = full(dir.path());
        send(&w, 1, 1);
        assert!(w.wait(1, LONG).unwrap().result.is_err());
        w.drop_layer(1);
        assert!(w.audio(1).is_none() && !w.retry(1));
        drop(w);
        assert_eq!(files(dir.path()), 1);
    }

    #[test]
    fn a_failed_layer_is_tried_again_when_the_writer_goes() {
        let dir = tempfile::tempdir().unwrap();
        let w = full(dir.path());
        send(&w, 1, 1);
        assert!(w.wait(1, LONG).unwrap().result.is_err());
        w.done(1, 2 * CHUNK_FRAMES as u64);
        w.shared.full.store(false, Ordering::Relaxed);
        drop(w);
        assert_eq!(files(dir.path()), 2);
        let path = dir.path().join(LOOPS_DIR).join("Loop 1 3.caf");
        is_layer(&read_layer(&path, 48_000.0).unwrap(), 1, 2 * CHUNK_FRAMES);
    }
}
