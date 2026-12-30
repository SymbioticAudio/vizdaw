//! Loop files (looper design, "Loop files"): each layer of a looper goes
//! into a CAF of its own in [`LOOPS_DIR`] while it is played, and is read
//! back from there.
//!
//! **What is stored** is the layer as it was played: 32-bit float stereo at
//! the rate it was captured at; only a sample that is not a finite number
//! is stored as 0 (the engine takes none in). Its speed and direction are
//! the song's to know.
//!
//! **The writer** ([`LoopWriter`]) has one thread for a song. The chunks are
//! shared with the engine, which never changes one it has sent, and stay in
//! memory until the layer's file is whole. A layer's chunks come once each
//! and in ascending order, as the engine sends them, so a file is only ever
//! added to. It is in recording mode (data size −1 until it is finished, so
//! a crash leaves a readable file) and synced every [`SYNC_EVERY`]. A place
//! that was left out is silent; the file is extended over it, which takes no
//! room where files can have holes (some file systems fill the shorter
//! ones).
//!
//! **When a file fails** (a full disk, a folder that is gone) its layer
//! stays in memory, and the other layers go on. The error comes once, as the
//! layer's result, maybe before the layer has ended. [`LoopWriter::retry`]
//! then writes all of it into a new file. Until that is whole, the best part
//! that reached the disk is kept, for a crash: a synced one before one whose
//! sync failed, then the one that holds more. A retry needs room for the
//! whole layer beside that part.
//!
//! **When the writer is dropped** the thread first does the jobs that are
//! queued, as always. Then every layer without a finished file gets one last
//! try ([`Files::last_tries`]), and the thread ends.

use crate::MediaError;
use crate::caf::{CafWriter, WriteMode, new_file};
use crate::record::{SYNC_EVERY, guard};
use core_dsp::looper::{CHUNK_FRAMES, LayerPcm, LoopId, SharedChunk};
use core_fsafe::FileId;
use core_model::format::BitDepth;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs::File;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

mod read;

pub use read::read_layer;
use read::{MOST_FRAMES, check_length, too_long, whole_rate};

/// The folder of the layers' files in a song package.
pub const LOOPS_DIR: &str = "Media/Loops";

/// How many numbered names are tried for a file.
const MAX_NAMES: usize = 100_000;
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
    /// Its file, or why there is none. Its audio is then still in memory
    /// ([`LoopWriter::audio`]) and may be tried again
    /// ([`LoopWriter::retry`]), unless no chunk of it ever came.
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
    /// Test hook: how many more chunks fit on the disk.
    #[cfg(test)]
    room: std::sync::atomic::AtomicUsize,
    /// Test hook: layers whose file's next sync fails.
    #[cfg(test)]
    bad_syncs: Mutex<Vec<u64>>,
    /// Test hook: the next sync that is to fail panics instead.
    #[cfg(test)]
    panics: std::sync::atomic::AtomicBool,
    /// Test hook: the next write or sync that fails has the writer close at
    /// that moment, and leaves this much room on the disk.
    #[cfg(test)]
    close_in_failure: Mutex<Option<usize>>,
    /// Test hook: the thread holds it while it uses the disk.
    #[cfg(test)]
    turn: Mutex<()>,
}

#[cfg(test)]
impl Shared {
    fn spoil_sync(&self, layer: u64, writer: &CafWriter) {
        let mut bad = guard(&self.bad_syncs);
        if let Some(i) = bad.iter().position(|l| *l == layer) {
            bad.remove(i);
            let panics = &self.panics;
            assert!(!panics.swap(false, std::sync::atomic::Ordering::Relaxed));
            writer.fail_sync_for_test();
            self.failing();
        }
    }

    fn failing(&self) {
        if let Some(room) = guard(&self.close_in_failure).take() {
            self.room.store(room, std::sync::atomic::Ordering::Relaxed);
            guard(&self.state).closing = true;
        }
    }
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
        LoopWriter::start_syncing(package, SYNC_EVERY)
    }

    fn start_syncing(package: &Path, every: Duration) -> Result<LoopWriter, MediaError> {
        let (mut writer, mut files) = LoopWriter::prepare(package, every)?;
        let thread = std::thread::Builder::new()
            .name("vizdaw-loops".into())
            .spawn(move || files.run())
            .map_err(|e| MediaError::Io(format!("loop writer thread: {e}")))?;
        writer.thread = Some(thread);
        Ok(writer)
    }

    /// The writer and its thread's side, before the thread runs.
    fn prepare(package: &Path, every: Duration) -> Result<(LoopWriter, Files), MediaError> {
        check_package(package)?;
        let shared = Arc::new(Shared::default());
        #[cfg(test)]
        shared
            .room
            .store(usize::MAX, std::sync::atomic::Ordering::Relaxed);
        let files = Files {
            package: package.to_path_buf(),
            shared: Arc::clone(&shared),
            open: BTreeMap::new(),
            names: Names { one: 1, two: 1 },
            synced: Instant::now(),
            every,
        };
        let thread = None;
        Ok((LoopWriter { shared, thread }, files))
    }

    /// Takes the chunk at `index` of a layer of loop `id`, captured at
    /// `rate`; the file is named after the loop. Each comes once, in
    /// ascending order; places left out are silent. A layer's first chunk
    /// settles its loop and rate. Chunks of a layer that has ended or was
    /// dropped are ignored.
    ///
    /// A chunk at or before the last place, or too far on, is refused: it is
    /// not taken, and the layer fails, with its audio kept.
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
        let place = index as usize;
        let wrong = if u64::from(index) >= MOST_FRAMES / CHUNK {
            Some(too_long())
        } else if place < to.chunks.len() {
            let what = "a chunk of the layer came twice or out of order";
            Some(MediaError::Refused(what.into()))
        } else {
            None
        };
        if let Some(e) = wrong {
            state.fail(layer, e);
            self.shared.news.notify_all();
            return;
        }
        to.chunks.resize(place, None);
        to.chunks.push(Some(chunk));
        if !to.failed {
            state.write(layer);
            self.shared.work.notify_one();
        }
    }

    /// The layer has ended and is `frames` long; all its chunks have come.
    /// Its result follows, unless its file has failed. A layer of which no
    /// chunk came gets an error, and has no audio to try again with: its
    /// rate is not known.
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
        let audio = state.layers.remove(&layer);
        let place = state.results.iter().position(|(w, _)| w.layer == layer);
        let made = place.and_then(|i| state.results.remove(i).1);
        state.jobs.push_back(Job::Remove(layer, made));
        // The audio is freed without the lock.
        drop(state);
        drop(audio);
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

    /// Writes a layer that failed again, all of it into a new file unless
    /// nothing is wrong with the one it has; another result follows. It needs
    /// room for the whole layer beside the part that is on the disk. The
    /// layer may still be being recorded. False if it has not failed. An
    /// error nobody has taken is forgotten.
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
        let mut left = Vec::with_capacity(frames);
        let mut right = Vec::with_capacity(frames);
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

impl LoopWriter {
    /// Drops the writer, and gives the results that nobody has taken, with
    /// those of the last tries. Waits for the disk.
    pub fn finish(mut self) -> Vec<LoopWritten> {
        self.end();
        self.finished()
    }

    fn end(&mut self) {
        guard(&self.shared.state).closing = true;
        self.shared.work.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for LoopWriter {
    /// Finishes what is queued, and tries the layers whose file failed once
    /// more, as their audio goes with the writer. A layer that has not ended
    /// leaves the file a crash would.
    fn drop(&mut self) {
        self.end();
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

    /// Removes it, if it is still there.
    fn remove(&self) {
        if self.check().is_ok() {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// The number the next file of each loop tries first. No name is used twice,
/// also when its file is gone: so what is known of a file never stands for a
/// newer one.
struct Names {
    one: u32,
    two: u32,
}

/// A file that failed but holds a part of its layer.
struct Part {
    made: Made,
    /// How many chunks were written into it; holes were not.
    chunks: usize,
    /// No sync of it ever failed, and the last one came after all of it was
    /// written.
    synced: bool,
}

/// A layer's file while it is written.
struct Open {
    writer: CafWriter,
    made: Made,
    /// How many chunks long it is, holes included.
    places: usize,
    /// How many chunks were written into it.
    chunks: usize,
    /// Something was written since the last sync.
    dirty: bool,
    /// A sync failed.
    unsynced: bool,
}

/// The files of one layer.
#[derive(Default)]
struct Slot {
    open: Option<Open>,
    /// The files that failed and are kept: the best, and once the writer
    /// closes maybe others.
    parts: Vec<Part>,
}

impl Slot {
    /// Adds a file that failed, and removes the parts that are not needed
    /// beside the best: they would take the room the next try needs. Only
    /// what is surely on the disk counts, so a synced part is better than
    /// one that is not, however much that holds. Among equals more chunks
    /// are better: as a file is only added to, they are all of the other's
    /// too.
    ///
    /// While the writer lives, the whole layer is in memory too, and only
    /// the best stays. When it closes, that goes: then a part only goes when
    /// the best is synced and has as many chunks.
    fn keep(&mut self, new: Part, shared: &Shared) {
        if new.chunks == 0 {
            new.made.remove();
            return;
        }
        self.parts.push(new);
        self.parts.retain(|p| p.made.check().is_ok());
        // Among equals the older stays first.
        self.parts.sort_by_key(|p| Reverse((p.synced, p.chunks)));
        let mut parts = std::mem::take(&mut self.parts).into_iter();
        let Some(best) = parts.next() else {
            return;
        };
        let closing = guard(&shared.state).closing;
        let (synced, chunks) = (best.synced, best.chunks);
        self.parts.push(best);
        for other in parts {
            if closing && !(synced && chunks >= other.chunks) {
                self.parts.push(other);
            } else {
                other.made.remove();
            }
        }
    }

    /// The layer is whole and synced in another file.
    fn remove_parts(&mut self) {
        self.parts.drain(..).for_each(|part| part.made.remove());
    }
}

/// The thread's side.
struct Files {
    package: PathBuf,
    shared: Arc<Shared>,
    /// By layer.
    open: BTreeMap<u64, Slot>,
    names: Names,
    synced: Instant,
    /// How often it syncs.
    every: Duration,
}

impl Files {
    fn run(&mut self) {
        #[cfg(test)]
        let shared = Arc::clone(&self.shared);
        while let Some(job) = self.next_job() {
            #[cfg(test)]
            let _turn = guard(&shared.turn);
            match job {
                Some(Job::Write(layer)) => self.write(layer),
                Some(Job::Remove(layer, made)) => {
                    let slot = self.open.remove(&layer).unwrap_or_default();
                    let open = slot.open.map(|o| o.made);
                    let parts = slot.parts.into_iter().map(|part| part.made);
                    for made in open.into_iter().chain(parts).chain(made) {
                        let _ = guarded(|| {
                            made.remove();
                            Ok(())
                        });
                    }
                }
                None => {}
            }
            if self.synced.elapsed() >= self.every {
                self.sync();
            }
        }
        #[cfg(test)]
        let _turn = guard(&shared.turn);
        self.last_tries();
    }

    /// The writer closes, and nothing is queued any more: each layer that
    /// has no finished file is tried once, all of it. If nothing is wrong
    /// with the file it has, that is brought up to date and synced.
    fn last_tries(&mut self) {
        let mut state = guard(&self.shared.state);
        let tried = state.layers.iter_mut().map(|(layer, l)| {
            l.failed = false;
            *layer
        });
        let layers: Vec<u64> = tried.collect();
        drop(state);
        for layer in layers {
            self.write(layer);
            self.sync_layer(layer);
            // A file still open holds all that came of a layer that has not
            // ended, and is synced.
            let slot = self.open.get_mut(&layer);
            if let Some(slot) = slot.filter(|s| s.open.is_some()) {
                slot.remove_parts();
            }
        }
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
                let Some(left) = self.every.checked_sub(self.synced.elapsed()) else {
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
        let layers: Vec<u64> = self.open.keys().copied().collect();
        layers.into_iter().for_each(|layer| self.sync_layer(layer));
        self.synced = Instant::now();
    }

    /// Syncs the layer's file, if one is open.
    fn sync_layer(&mut self, layer: u64) {
        let slot = self.open.get_mut(&layer);
        let Some(open) = slot.and_then(|s| s.open.as_mut()) else {
            return;
        };
        let dirty = std::mem::take(&mut open.dirty);
        let synced = guarded(|| {
            if dirty {
                #[cfg(test)]
                self.shared.spoil_sync(layer, &open.writer);
                open.writer.sync()?;
            }
            open.made.check()
        });
        if let Err(e) = synced {
            open.unsynced = true;
            self.fail(layer, e);
        }
    }

    /// Brings a layer's file up to what is in memory, and finishes it if
    /// the layer has ended.
    fn write(&mut self, layer: u64) {
        let (file, made) = match guarded(|| self.bring_up(layer)) {
            Ok(None) => return,
            Ok(Some(finished)) => finished,
            Err(e) => return self.fail(layer, e),
        };
        if let Some(mut slot) = self.open.remove(&layer) {
            slot.remove_parts();
        }
        let mut state = guard(&self.shared.state);
        let audio = state.layers.remove(&layer);
        if audio.is_some() {
            let result = Ok(file);
            let written = LoopWritten { layer, result };
            state.results.push((written, Some(made)));
        } else {
            // Dropped meanwhile.
            state.jobs.push_back(Job::Remove(layer, Some(made)));
        }
        // The audio is freed without the lock.
        drop(state);
        drop(audio);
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
            slot.open = Some(create(&self.package, id, rate, &mut self.names)?);
        }
        let Some(open) = &mut slot.open else {
            return Ok(None);
        };
        open.bring_up(&chunks, frames, &self.shared)?;
        if ended.is_none() {
            return Ok(None);
        }
        let Some(open) = slot.open.take() else {
            return Ok(None);
        };
        let finished = guarded(|| {
            #[cfg(test)]
            self.shared.spoil_sync(layer, &open.writer);
            let written = open.writer.finish()?;
            open.made.check().map(|()| written)
        });
        let written = match finished {
            Ok(written) => written,
            Err(e) => {
                let part = Part {
                    made: open.made,
                    chunks: open.chunks,
                    synced: false,
                };
                slot.keep(part, &self.shared);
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

    /// Gives up a layer's file. The best part on the disk stays until the
    /// layer is written or dropped.
    fn fail(&mut self, layer: u64, e: MediaError) {
        let slot = self.open.entry(layer).or_default();
        if let Some(open) = slot.open.take() {
            // If the size cannot be written, the file reads as a crash
            // leaves it. A sync that works now proves nothing if one failed
            // before: a system may tell of lost data only once.
            let finished = guarded(|| open.writer.finish_partial());
            let part = Part {
                made: open.made,
                chunks: open.chunks,
                synced: finished.is_ok() && !open.unsynced,
            };
            slot.keep(part, &self.shared);
        }
        guard(&self.shared.state).fail(layer, e);
        self.shared.news.notify_all();
    }
}

impl Open {
    /// Adds what is not in the file yet of the first `frames` frames of
    /// `chunks`, and cuts what is too much.
    fn bring_up(
        &mut self,
        chunks: &[Option<SharedChunk>],
        frames: u64,
        _shared: &Shared,
    ) -> Result<(), MediaError> {
        let mut samples = Vec::with_capacity(2 * CHUNK_FRAMES);
        for (chunk, n) in pieces(chunks, frames as usize).skip(self.places) {
            self.dirty = true;
            if let Some(c) = chunk {
                #[cfg(test)]
                self.take_room(_shared);
                samples.clear();
                let both = c.left.iter().zip(&c.right).take(n);
                samples.extend(both.flat_map(|(l, r)| [*l, *r]));
                self.writer.write(&samples)?;
                self.chunks += 1;
            } else {
                self.writer.skip(n as u64)?;
            }
            self.places += 1;
        }
        // The last chunk may have come before the layer's end was known.
        self.writer.truncate(frames)
    }

    #[cfg(test)]
    fn take_room(&mut self, shared: &Shared) {
        use std::sync::atomic::Ordering::Relaxed;
        let room = |room: usize| room.checked_sub(1);
        // Its new name, `try_update`, is not in the oldest Rust supported.
        #[allow(deprecated)]
        let taken = shared.room.fetch_update(Relaxed, Relaxed, room);
        if taken.is_err() {
            self.writer.fail_writes_for_test();
            shared.failing();
        }
    }
}

/// Runs `f`. A panic is an error of this one layer: it must not stop the
/// others.
fn guarded<T>(f: impl FnOnce() -> Result<T, MediaError>) -> Result<T, MediaError> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| {
        let what = "the loop writer stopped unexpectedly";
        Err(MediaError::Io(what.into()))
    })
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
fn create(package: &Path, id: LoopId, rate: u32, names: &mut Names) -> Result<Open, MediaError> {
    let dir = package.join(LOOPS_DIR);
    check_package(package)?;
    std::fs::create_dir_all(&dir)?;
    let (name, next) = match id {
        LoopId::One => ("Loop 1", &mut names.one),
        LoopId::Two => ("Loop 2", &mut names.two),
    };
    for n in (*next..).take(MAX_NAMES) {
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
        *next = n.saturating_add(1);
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
                places: 0,
                chunks: 0,
                dirty: false,
                unsynced: false,
            }),
            Err(e) => {
                let _ = std::fs::remove_file(&path);
                Err(e)
            }
        };
    }
    Err(MediaError::Io("no free name for a loop's file".into()))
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
            .any(|n| read_layer(&first(n)).map_or(0, |p| p.left.len()) < CHUNK_FRAMES)
        {
            assert!(start.elapsed() < LONG);
            std::thread::sleep(Duration::from_millis(5));
        }
        w.shared.room.store(0, Ordering::Relaxed);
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
        is_layer(&read_layer(&part).unwrap(), 1, CHUNK_FRAMES);
        // There is room again: the other layer goes on in its file.
        w.shared.room.store(usize::MAX, Ordering::Relaxed);
        w.done(2, CHUNK_FRAMES as u64);
        let other = w.wait(2, LONG).unwrap().result.unwrap();
        is_layer(&read_layer(&other.path).unwrap(), 2, CHUNK_FRAMES);
        assert!(!w.retry(2));
        assert!(w.retry(1));
        let file = w.wait(1, LONG).unwrap().result.unwrap();
        is_layer(&read_layer(&file.path).unwrap(), 1, frames);
        assert!(!part.exists(), "the part went when the whole was written");
        assert_eq!(files(dir.path()), 2);
    }

    #[test]
    fn failed_retries_leave_only_the_fullest_part() {
        let dir = tempfile::tempdir().unwrap();
        let w = full(dir.path());
        w.drop_layer(2);
        send(&w, 1, 1);
        send(&w, 1, 2);
        w.done(1, 3 * CHUNK_FRAMES as u64);
        assert!(w.wait(1, LONG).unwrap().result.is_err());
        let there = |name: &str| dir.path().join(LOOPS_DIR).join(name).exists();
        // Room for two chunks, then for one, then for none.
        for room in [2, 1, 0] {
            w.shared.room.store(room, Ordering::Relaxed);
            assert!(w.retry(1));
            assert!(w.wait(1, LONG).unwrap().result.is_err());
            assert_eq!(files(dir.path()), 1, "room for {room}");
        }
        assert!(!there("Loop 1.caf"), "a longer one took its place");
        let part = dir.path().join(LOOPS_DIR).join("Loop 1 3.caf");
        is_layer(&read_layer(&part).unwrap(), 1, 2 * CHUNK_FRAMES);
        // The last try, as the writer goes, fails too.
        w.shared.room.store(1, Ordering::Relaxed);
        drop(w);
        assert_eq!(files(dir.path()), 1);
        assert!(part.exists());
    }

    #[test]
    fn a_layer_not_ended_leaves_one_file_when_the_last_try_works() {
        let dir = tempfile::tempdir().unwrap();
        let w = full(dir.path());
        send(&w, 1, 1);
        assert!(w.wait(1, LONG).unwrap().result.is_err());
        w.shared.room.store(usize::MAX, Ordering::Relaxed);
        drop(w);
        let part = |name: &str| dir.path().join(LOOPS_DIR).join(name);
        assert!(!part("Loop 1.caf").exists(), "all of it is in the new file");
        let back = read_layer(&part("Loop 1 3.caf")).unwrap();
        is_layer(&back, 1, 2 * CHUNK_FRAMES);
        assert_eq!(files(dir.path()), 2);
    }

    /// Layer 1 of two chunks, the first of which is in a synced part, its
    /// second try about to fail on a sync.
    fn unsynced(package: &Path, ended: bool) -> LoopWriter {
        let w = full(package);
        send(&w, 1, 1);
        assert!(w.wait(1, LONG).unwrap().result.is_err());
        if ended {
            w.done(1, 2 * CHUNK_FRAMES as u64);
        }
        w.shared.room.store(usize::MAX, Ordering::Relaxed);
        guard(&w.shared.bad_syncs).push(1);
        w
    }

    fn holds(package: &Path, name: &str, layer: u64, chunks: usize) {
        let path = package.join(LOOPS_DIR).join(name);
        let back = read_layer(&path).expect(name);
        is_layer(&back, layer, chunks * CHUNK_FRAMES);
    }

    #[test]
    fn a_file_that_failed_to_sync_never_replaces_a_synced_part() {
        for ended in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let w = unsynced(dir.path(), ended);
            for _ in 0..2 {
                assert!(w.retry(1));
                assert!(w.wait(1, LONG).unwrap().result.is_err());
                holds(dir.path(), "Loop 1.caf", 1, 1);
                // Layer 2 has the other.
                assert_eq!(files(dir.path()), 2, "ended: {ended}");
                guard(&w.shared.bad_syncs).push(1);
            }
            is_layer(&w.audio(1).unwrap(), 1, 2 * CHUNK_FRAMES);
            // A sync that works lets the whole take its place.
            guard(&w.shared.bad_syncs).clear();
            assert!(w.retry(1));
            w.done(1, 2 * CHUNK_FRAMES as u64);
            let file = w.wait(1, LONG).unwrap().result.unwrap();
            assert_eq!(file.path.file_name().unwrap(), "Loop 1 5.caf");
            holds(dir.path(), "Loop 1 5.caf", 1, 2);
            assert_eq!(files(dir.path()), 2);
        }
    }

    #[test]
    fn a_last_try_that_fails_to_sync_leaves_both_files() {
        for ended in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            drop(unsynced(dir.path(), ended));
            holds(dir.path(), "Loop 1.caf", 1, 1);
            holds(dir.path(), "Loop 1 2.caf", 2, 1);
            holds(dir.path(), "Loop 1 3.caf", 1, 2);
            assert_eq!(files(dir.path()), 3, "ended: {ended}");
        }
    }

    #[test]
    fn a_file_that_failed_to_sync_is_kept_when_there_is_no_other() {
        for ended in [false, true] {
            for alive in [false, true] {
                let dir = tempfile::tempdir().unwrap();
                let w = LoopWriter::start(dir.path()).unwrap();
                guard(&w.shared.bad_syncs).push(1);
                send(&w, 1, 0);
                if ended {
                    w.done(1, CHUNK_FRAMES as u64);
                }
                if alive {
                    assert!(w.wait(1, LONG).unwrap().result.is_err());
                    holds(dir.path(), "Loop 1.caf", 1, 1);
                    assert_eq!(files(dir.path()), 1);
                    is_layer(&w.audio(1).unwrap(), 1, CHUNK_FRAMES);
                }
                drop(w);
                // The last try, if there was one, wrote all of it again.
                let one = dir.path().join(LOOPS_DIR).join("Loop 1.caf");
                let name = if one.exists() {
                    "Loop 1.caf"
                } else {
                    "Loop 1 2.caf"
                };
                holds(dir.path(), name, 1, 1);
                assert_eq!(files(dir.path()), 1, "ended {ended}, alive {alive}");
            }
        }
    }

    #[test]
    fn a_name_is_never_used_twice() {
        let dir = tempfile::tempdir().unwrap();
        let mut names = Names { one: 1, two: 1 };
        let mut new_one = || create(dir.path(), LoopId::One, 48_000, &mut names).unwrap();
        let old = new_one().made;
        std::fs::remove_file(&old.path).unwrap();
        let new = new_one().made;
        assert_ne!(new.path, old.path);
        old.remove();
        assert!(old.check().is_err() && new.check().is_ok());
        // Another file in its place is not the writer's to remove.
        std::fs::write(&new.path, b"").unwrap();
        std::fs::rename(&new.path, dir.path().join("elsewhere")).unwrap();
        std::fs::write(&new.path, b"not the writer's").unwrap();
        new.remove();
        assert!(new.path.exists());
    }

    /// Of two parts, which stay while the audio is in memory, and which when
    /// it goes too.
    #[test]
    fn the_better_part_stays_and_both_when_in_doubt() {
        let (old_one, new_one, both) = ([true, false], [false, true], [true, true]);
        // Chunks of the old and the new part, and whether each is synced.
        for (old, new, alive, closing) in [
            ((1, true), (2, true), new_one, new_one),
            ((2, true), (1, true), old_one, old_one),
            ((1, true), (1, true), old_one, old_one),
            ((1, true), (2, false), old_one, both),
            ((2, true), (1, false), old_one, old_one),
            ((1, true), (1, false), old_one, old_one),
            ((1, false), (2, true), new_one, new_one),
            ((1, false), (1, true), new_one, new_one),
            ((2, false), (1, true), new_one, both),
            ((1, false), (2, false), new_one, both),
            ((2, false), (1, false), old_one, both),
        ] {
            for (closes, stay) in [(false, alive), (true, closing)] {
                let dir = tempfile::tempdir().unwrap();
                let mut names = Names { one: 1, two: 1 };
                let mut part = |(chunks, synced)| Part {
                    made: create(dir.path(), LoopId::One, 48_000, &mut names)
                        .unwrap()
                        .made,
                    chunks,
                    synced,
                };
                let what = format!("{old:?} {new:?}, closing: {closes}");
                let (old, new) = (part(old), part(new));
                let paths = [old.made.path.clone(), new.made.path.clone()];
                let mut slot = Slot {
                    parts: vec![old],
                    ..Slot::default()
                };
                let shared = Shared::default();
                guard(&shared.state).closing = closes;
                slot.keep(new, &shared);
                assert_eq!(paths.map(|p| p.exists()), stay, "{what}");
            }
        }
    }

    /// The writer starts to close while a write, the sync at a layer's end or
    /// one in between is failing: the layer still gets its last try.
    #[test]
    fn closing_during_a_failure_still_gives_the_last_try() {
        for (what, ended) in [("write", false), ("sync", true), ("sync", false)] {
            let dir = tempfile::tempdir().unwrap();
            let every = Duration::from_millis(5);
            let mut w = LoopWriter::start_syncing(dir.path(), every).unwrap();
            *guard(&w.shared.close_in_failure) = Some(usize::MAX);
            if what == "write" {
                w.shared.room.store(0, Ordering::Relaxed);
            } else {
                guard(&w.shared.bad_syncs).push(1);
            }
            {
                // Both at once, so that the end is known in the first try.
                let mut state = guard(&w.shared.state);
                state.layers.insert(
                    1,
                    Layer {
                        id: LoopId::One,
                        rate: 48_000.0,
                        chunks: vec![Some(chunk(1.0))],
                        frames: ended.then_some(CHUNK),
                        failed: false,
                    },
                );
                state.write(1);
            }
            w.shared.work.notify_one();
            // The thread ends by itself; only then is the writer dropped.
            let thread = w.thread.take().unwrap();
            thread.join().unwrap();
            drop(w);
            let what = format!("{what}, ended: {ended}");
            assert_eq!(files(dir.path()), 1, "{what}");
            let path = dir.path().join(LOOPS_DIR).join("Loop 1 2.caf");
            assert!(path.exists(), "{what}: no last try");
            holds(dir.path(), "Loop 1 2.caf", 1, 1);
        }
    }

    /// A sync fails after the writer began to close, with a chunk and the
    /// layer's end still queued. The thread's side is run by hand.
    #[test]
    fn a_sync_that_fails_while_closing_leaves_nothing_queued_behind() {
        let dir = tempfile::tempdir().unwrap();
        let (w, mut files) = LoopWriter::prepare(dir.path(), LONG).unwrap();
        send(&w, 1, 0);
        files.write(1);
        holds(dir.path(), "Loop 1.caf", 1, 1);
        send(&w, 1, 1);
        w.done(1, 2 * CHUNK_FRAMES as u64);
        guard(&w.shared.bad_syncs).push(1);
        drop(w);
        files.sync();
        files.run();
        holds(dir.path(), "Loop 1 2.caf", 1, 2);
        assert_eq!(self::files(dir.path()), 1);
    }

    /// The writer begins to close while a retry meets a full disk, and the
    /// last try fails too.
    #[test]
    fn closing_in_a_failed_retry_keeps_the_part_with_more_sound() {
        let dir = tempfile::tempdir().unwrap();
        let (w, mut files) = LoopWriter::prepare(dir.path(), LONG).unwrap();
        send(&w, 1, 0);
        send(&w, 1, 1);
        files.write(1);
        guard(&w.shared.bad_syncs).push(1);
        files.sync();
        assert!(w.wait(1, LONG).unwrap().result.is_err());
        w.shared.room.store(1, Ordering::Relaxed);
        *guard(&w.shared.close_in_failure) = Some(0);
        assert!(w.retry(1));
        files.run();
        holds(dir.path(), "Loop 1.caf", 1, 2);
        // It may never have reached the disk; this one has.
        holds(dir.path(), "Loop 1 2.caf", 1, 1);
        assert_eq!(self::files(dir.path()), 2);
    }

    /// What the last tries wrote is known to the one who ends the writer.
    #[test]
    fn finishing_gives_the_results_of_the_last_tries() {
        let dir = tempfile::tempdir().unwrap();
        let w = LoopWriter::start(dir.path()).unwrap();
        w.shared.room.store(0, Ordering::Relaxed);
        for layer in [1, 2] {
            send(&w, layer, 0);
            w.done(layer, CHUNK_FRAMES as u64);
        }
        assert!(w.wait(1, LONG).unwrap().result.is_err());
        assert!(w.wait(2, LONG).unwrap().result.is_err());
        w.shared.room.store(1, Ordering::Relaxed);
        let results = w.finish();
        assert_eq!(results.len(), 2);
        let written: Vec<u64> = (results.iter().filter(|w| w.result.is_ok()))
            .map(|w| w.layer)
            .collect();
        assert_eq!(written, [1], "there was room for one");
        assert_eq!(files(dir.path()), 1);
    }

    /// A part that was kept beside the best goes with it once all of the
    /// layer is written, also when it is not ended.
    #[test]
    fn a_last_try_that_works_leaves_no_part() {
        for ended in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let (w, mut files) = LoopWriter::prepare(dir.path(), LONG).unwrap();
            send(&w, 1, 0);
            send(&w, 1, 1);
            files.write(1);
            guard(&w.shared.bad_syncs).push(1);
            files.sync();
            w.shared.room.store(1, Ordering::Relaxed);
            *guard(&w.shared.close_in_failure) = Some(usize::MAX);
            assert!(w.retry(1));
            if ended {
                w.done(1, 2 * CHUNK_FRAMES as u64);
            }
            files.run();
            holds(dir.path(), "Loop 1 3.caf", 1, 2);
            assert_eq!(self::files(dir.path()), 1, "ended: {ended}");
        }
    }

    #[test]
    fn a_panic_in_a_last_try_does_not_stop_the_others() {
        for ended in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let (w, mut files) = LoopWriter::prepare(dir.path(), LONG).unwrap();
            for layer in 1..3 {
                send(&w, layer, 0);
                if ended {
                    w.done(layer, CHUNK);
                }
            }
            guard(&w.shared.state).jobs.clear();
            guard(&w.shared.bad_syncs).push(1);
            w.shared.panics.store(true, Ordering::Relaxed);
            drop(w);
            files.run();
            holds(dir.path(), "Loop 1.caf", 1, 1);
            holds(dir.path(), "Loop 1 2.caf", 2, 1);
            assert_eq!(self::files(dir.path()), 2, "ended: {ended}");
        }
    }

    /// The next number of a small random generator.
    fn random(seed: &mut u64, below: u64) -> u64 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        (*seed >> 20) % below
    }

    /// What a layer of the random run was given, and what came of it.
    #[derive(Default)]
    struct Played {
        /// The value of each chunk; 0 is a gap.
        values: Vec<f32>,
        frames: Option<usize>,
        dropped: bool,
        tries: usize,
        errors: usize,
        file: Option<LoopFile>,
    }

    impl Played {
        fn frames(&self) -> usize {
            self.frames.unwrap_or(self.values.len() * CHUNK_FRAMES)
        }

        /// Whether `pcm` is the layer's beginning.
        fn begins(&self, pcm: &LayerPcm) -> bool {
            let sides = pcm
                .left
                .chunks(CHUNK_FRAMES)
                .zip(pcm.right.chunks(CHUNK_FRAMES));
            sides.enumerate().all(|(i, (left, right))| {
                let value = self.values.get(i).copied().unwrap_or(0.0);
                let same = |side: &[f32], v: f32| side.iter().all(|s| s.to_bits() == v.to_bits());
                same(left, value) && same(right, if value == 0.0 { 0.0 } else { -value })
            })
        }

        /// The most chunks with sound that one of these files holds.
        fn most_sound(&self, files: &[PathBuf]) -> usize {
            let sound = |path: &PathBuf| {
                let pcm = read_layer(path).unwrap();
                assert!(self.begins(&pcm), "{}", path.display());
                let firsts = pcm.left.iter().step_by(CHUNK_FRAMES);
                firsts.filter(|s| **s != 0.0).count()
            };
            files.iter().map(sound).max().unwrap_or(0)
        }

        fn took(&mut self, written: LoopWritten, what: &str) {
            match written.result {
                Err(_) => self.errors += 1,
                Ok(file) => {
                    assert!(self.file.is_none(), "{what}: finished twice");
                    self.file = Some(file);
                }
            }
            assert!(self.errors <= self.tries, "{what}: an error told twice");
        }

        /// The finished file is the layer, bit for bit.
        fn check(&self, file: &LoopFile, what: &str) {
            assert_eq!(
                file.hash,
                crate::caf::hash_file(&file.path).unwrap(),
                "{what}"
            );
            let pcm = read_layer(&file.path).unwrap();
            assert_eq!(Some(pcm.left.len()), self.frames, "{what}");
            assert_eq!(file.frames as usize, pcm.left.len(), "{what}");
            assert!(self.begins(&pcm), "{what}");
        }
    }

    /// The files of layer 0 or 1, which are of loop 1 and 2.
    fn files_of(package: &Path, layer: usize) -> Vec<PathBuf> {
        let name = ["Loop 1", "Loop 2"][layer];
        let Ok(dir) = std::fs::read_dir(package.join(LOOPS_DIR)) else {
            return Vec::new();
        };
        let paths = dir.map(|e| e.unwrap().path());
        paths
            .filter(|p| p.file_name().unwrap().to_str().unwrap().starts_with(name))
            .collect()
    }

    fn random_round(round: u64) {
        let seed = &mut (0x9E37_79B9_7F4A_7C15 ^ (round + 1).wrapping_mul(0xD1B5_4A32_D192_ED03));
        let dir = tempfile::tempdir().unwrap();
        let every = [Duration::from_millis(4), SYNC_EVERY][random(seed, 2) as usize];
        let w = LoopWriter::start_syncing(dir.path(), every).unwrap();
        let ids = [LoopId::One, LoopId::Two];
        let mut played = [Played::default(), Played::default()];
        played.iter_mut().for_each(|p| p.tries = 1);
        for step in 0..18 {
            let what = format!("round {round}, step {step}");
            let l = random(seed, 2) as usize;
            let (layer, p) = (l as u64, &mut played[l]);
            let open = p.frames.is_none() && !p.dropped;
            match random(seed, 16) {
                0..=6 if open => {
                    let gap = random(seed, 6).saturating_sub(3) as usize;
                    p.values.resize(p.values.len() + gap, 0.0);
                    let value = (1 + l * 100 + p.values.len()) as f32 / 256.0;
                    let index = p.values.len() as u32;
                    w.chunk(layer, ids[l], 48_000.0, index, chunk(value));
                    p.values.push(value);
                }
                7 if open && !p.values.is_empty() => {
                    let index = random(seed, p.values.len() as u64) as u32;
                    w.chunk(layer, ids[l], 48_000.0, index, chunk(0.9));
                }
                8 => w
                    .shared
                    .room
                    .store(random(seed, 3) as usize, Ordering::Relaxed),
                9 => w.shared.room.store(usize::MAX, Ordering::Relaxed),
                10 | 11 => guard(&w.shared.bad_syncs).push(layer),
                12 | 13 => p.tries += usize::from(w.retry(layer)),
                14 if open && !p.values.is_empty() => {
                    // Inside the last chunk, or in silence after it.
                    let last = (p.values.len() - 1) * CHUNK_FRAMES;
                    let frames = last + 1 + random(seed, 2 * CHUNK) as usize;
                    w.done(layer, frames as u64);
                    p.frames = Some(frames);
                }
                15 if random(seed, 4) == 0 => {
                    w.drop_layer(layer);
                    p.dropped = true;
                }
                _ => {}
            }
            for written in w.finished() {
                played[written.layer as usize].took(written, &what);
            }
            for l in 0..2 {
                let there = files_of(dir.path(), l).len();
                assert!(there <= 2, "{what}: {there} files of layer {l}");
            }
            std::thread::sleep(Duration::from_micros(random(seed, 400)));
        }
        // In half the rounds the writer begins to close between two jobs, so
        // that what is on the disk at that moment can be looked at.
        let turn = (random(seed, 2) == 0).then(|| guard(&w.shared.turn));
        let works = random(seed, 2) == 0;
        let (room, bad) = if works {
            (usize::MAX, Vec::new())
        } else {
            let bad = (0..random(seed, 6)).map(|_| random(seed, 2)).collect();
            (random(seed, 5) as usize, bad)
        };
        w.shared.room.store(room, Ordering::Relaxed);
        *guard(&w.shared.bad_syncs) = bad;
        let sound = turn.map(|_turn| {
            guard(&w.shared.state).closing = true;
            [0, 1].map(|l| played[l].most_sound(&files_of(dir.path(), l)))
        });
        drop(w);
        for (l, p) in played.iter().enumerate() {
            let what = format!("round {round}, layer {l}, the disk works: {works}");
            let there = files_of(dir.path(), l);
            if let Some(file) = &p.file {
                p.check(file, &what);
                assert_eq!(there, std::slice::from_ref(&file.path), "{what}");
                continue;
            }
            if p.dropped {
                assert!(there.is_empty(), "{what}: dropped");
                continue;
            }
            let read: Vec<LayerPcm> = there.iter().map(|path| read_layer(path).unwrap()).collect();
            assert!(read.iter().all(|pcm| p.begins(pcm)), "{what}");
            if let Some(sound) = sound {
                assert!(p.most_sound(&there) >= sound[l], "{what}: sound is gone");
            }
            if works && !p.values.is_empty() {
                let whole = read.iter().any(|pcm| pcm.left.len() == p.frames());
                assert!(whole, "{what}: not all of it is on the disk");
            }
        }
    }

    #[test]
    fn a_random_run_loses_nothing() {
        std::thread::scope(|scope| {
            for part in 0..10 {
                scope.spawn(move || (part * 18..(part + 1) * 18).for_each(random_round));
            }
        });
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
        w.shared.room.store(usize::MAX, Ordering::Relaxed);
        drop(w);
        assert_eq!(files(dir.path()), 2);
        let path = dir.path().join(LOOPS_DIR).join("Loop 1 3.caf");
        is_layer(&read_layer(&path).unwrap(), 1, 2 * CHUNK_FRAMES);
    }
}
