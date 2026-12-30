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
//! memory until the layer's file is whole. The thread brings a file up to
//! what is in memory, so a chunk may come late, twice or changed. A file is
//! in recording mode (data size −1 until it is finished, so a crash leaves
//! a readable file) and synced every [`SYNC_EVERY`]. Chunks that never came
//! are silent; the file is extended over them, so they take no room where
//! files can have holes (some file systems fill the shorter ones).
//!
//! **When a file fails** (a full disk, a folder that is gone) its layer
//! stays in memory, and the other layers go on. The error comes once, as the
//! layer's result, maybe before the layer has ended. [`LoopWriter::retry`]
//! then writes all of it into a new file. Until that is whole, the fullest
//! part that reached the disk is kept, for a crash: a retry needs room for
//! the whole layer beside that part. A file that failed to sync never takes
//! the place of a synced one.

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
}

#[cfg(test)]
impl Shared {
    fn spoil_sync(&self, layer: u64, writer: &CafWriter) {
        let mut bad = guard(&self.bad_syncs);
        if let Some(i) = bad.iter().position(|l| *l == layer) {
            bad.remove(i);
            writer.fail_sync_for_test();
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
        check_package(package)?;
        let shared = Arc::new(Shared::default());
        #[cfg(test)]
        shared
            .room
            .store(usize::MAX, std::sync::atomic::Ordering::Relaxed);
        let mut files = Files {
            package: package.to_path_buf(),
            shared: Arc::clone(&shared),
            open: BTreeMap::new(),
            names: Names::default(),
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
        // Freed after the lock is.
        let mut _old = None;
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
            _old = place.replace(chunk);
        }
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

    /// Writes a layer whose file failed again, all of it into a new file;
    /// another result follows. It needs room for the whole layer beside the
    /// part that is on the disk. It may still be being recorded. False if the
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
    /// Its number among the files this writer made.
    number: u64,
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
}

/// The files this writer made: the newest number by path.
///
/// When a file is removed from outside, its name, and even its id, may come
/// back with a new one. The old [`Made`] must then not stand for that.
#[derive(Default)]
struct Names {
    newest: BTreeMap<PathBuf, u64>,
    count: u64,
}

impl Names {
    /// Notes a new file at `path`.
    fn add(&mut self, path: PathBuf, id: FileId) -> Made {
        self.count += 1;
        let number = self.count;
        self.newest.insert(path.clone(), number);
        Made { path, id, number }
    }

    /// Whether the file is still there, and is that one.
    fn has(&self, made: &Made) -> bool {
        self.newest.get(&made.path) == Some(&made.number) && made.check().is_ok()
    }

    /// Removes the file, if it is still there.
    fn remove(&self, made: &Made) {
        if self.has(made) {
            let _ = std::fs::remove_file(&made.path);
        }
    }
}

/// A file that failed but holds a part of its layer.
struct Part {
    made: Made,
    /// Which chunks were written into it; holes were not.
    chunks: Vec<bool>,
    /// No sync of it ever failed, and the last one came after all of it was
    /// written.
    synced: bool,
}

impl Part {
    fn count(&self) -> usize {
        self.chunks.iter().filter(|c| **c).count()
    }

    /// Whether nothing is lost when only this one stays.
    fn replaces(&self, other: &Part) -> bool {
        let here = |i: usize| self.chunks.get(i).copied().unwrap_or(false);
        let mut chunks = other.chunks.iter().enumerate();
        self.synced && chunks.all(|(i, there)| !there || here(i))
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
    /// A sync failed.
    unsynced: bool,
}

/// The files of one layer.
#[derive(Default)]
struct Slot {
    open: Option<Open>,
    /// The file whose sync failed as it was finished.
    shut: Option<Part>,
    /// The best part of the layer that is on the disk.
    part: Option<Part>,
}

impl Slot {
    /// Keeps a file that failed, or the part kept so far. The other goes: it
    /// would take the room the next try needs. While the writer lives, the
    /// whole layer is in memory too. When it closes, that goes: then only a
    /// file goes whose every chunk is in the other, synced one.
    fn keep(&mut self, new: Part, closing: bool, names: &Names) {
        if new.count() == 0 {
            names.remove(&new.made);
            return;
        }
        if !names.has(&new.made) {
            return;
        }
        let old = self.part.take().filter(|old| names.has(&old.made));
        let Some(old) = old else {
            self.part = Some(new);
            return;
        };
        let (new_stays, old_stays) = if closing {
            let new_stays = !old.replaces(&new);
            (new_stays, !(new_stays && new.replaces(&old)))
        } else {
            let new_stays = new.count() > old.count() && (new.synced || !old.synced);
            (new_stays, !new_stays)
        };
        if !new_stays {
            names.remove(&new.made);
        }
        if !old_stays {
            names.remove(&old.made);
        }
        self.part = Some(if old_stays { old } else { new });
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
}

impl Files {
    fn run(&mut self) {
        while let Some(job) = self.next_job() {
            match job {
                Some(Job::Write(layer)) => self.write(layer),
                Some(Job::Remove(layer, made)) => {
                    let slot = self.open.remove(&layer).unwrap_or_default();
                    let open = slot.open.map(|o| o.made);
                    let parts = slot.shut.into_iter().chain(slot.part);
                    let parts = parts.map(|part| part.made);
                    for made in open.into_iter().chain(parts).chain(made) {
                        let _ = guarded(|| {
                            self.names.remove(&made);
                            Ok(())
                        });
                    }
                }
                None => {}
            }
            if self.synced.elapsed() >= SYNC_EVERY {
                self.sync();
            }
        }
        self.sync();
        // What is open now is synced and holds all that came of its layer.
        for slot in self.open.values_mut().filter(|s| s.open.is_some()) {
            if let Some(part) = slot.part.take() {
                self.names.remove(&part.made);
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
            let dirty = std::mem::take(&mut open.dirty);
            let synced = guarded(|| {
                if dirty {
                    #[cfg(test)]
                    self.shared.spoil_sync(*layer, &open.writer);
                    open.writer.sync()?;
                }
                open.made.check()
            });
            if let Err(e) = synced {
                open.unsynced = true;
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
        let (file, made) = match guarded(|| self.bring_up(layer)) {
            Ok(None) => return,
            Ok(Some(finished)) => finished,
            Err(e) => return self.fail(layer, e),
        };
        let slot = self.open.remove(&layer).unwrap_or_default();
        if let Some(part) = slot.part {
            // The finished file is whole and synced.
            self.names.remove(&part.made);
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
        let chunks = open.chunks();
        #[cfg(test)]
        self.shared.spoil_sync(layer, &open.writer);
        let written = open.writer.finish();
        let checked = written.and_then(|w| open.made.check().map(|()| w));
        let written = match checked {
            Ok(written) => written,
            Err(e) => {
                slot.shut = Some(Part {
                    made: open.made,
                    chunks,
                    synced: false,
                });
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

    /// Gives up a layer's file. The fullest part on the disk stays until the
    /// layer is written or dropped.
    fn fail(&mut self, layer: u64, e: MediaError) {
        let closing = guard(&self.shared.state).closing;
        let slot = self.open.entry(layer).or_default();
        let shut = slot.shut.take();
        let part = slot.open.take().map(|open| {
            let chunks = open.chunks();
            // If the size cannot be written, the file reads as a crash
            // leaves it. A sync that works now proves nothing if one failed
            // before: a system may tell of lost data only once.
            let finished = guarded(|| open.writer.finish_partial());
            Part {
                made: open.made,
                chunks,
                synced: finished.is_ok() && !open.unsynced,
            }
        });
        if let Some(part) = part.or(shut) {
            slot.keep(part, closing, &self.names);
        }
        let mut state = guard(&self.shared.state);
        if state.closing && !closing && state.layers.contains_key(&layer) {
            // The writer closed meanwhile, and did not see the failure: this
            // layer still has its last try.
            state.write(layer);
            return;
        }
        state.fail(layer, e);
        self.shared.news.notify_all();
    }
}

impl Open {
    /// Which chunks were written into it.
    fn chunks(&self) -> Vec<bool> {
        self.from.iter().map(Option::is_some).collect()
    }

    /// Writes what differs from the first `frames` frames of `chunks`.
    fn bring_up(
        &mut self,
        chunks: &[Option<SharedChunk>],
        frames: u64,
        _shared: &Shared,
    ) -> Result<(), MediaError> {
        let mut samples = Vec::with_capacity(2 * CHUNK_FRAMES);
        for (i, (chunk, n)) in pieces(chunks, frames as usize).enumerate() {
            let new = chunks.get(i).and_then(Option::as_ref);
            let old = self.from.get(i);
            if old.is_some_and(|old| same(old.as_ref(), new)) {
                continue;
            }
            self.dirty = true;
            let Some(c) = chunk else {
                // A chunk that has come is never taken back, so this place
                // is not written yet.
                self.writer.skip(n as u64)?;
                self.from.push(None);
                continue;
            };
            #[cfg(test)]
            self.take_room(_shared);
            samples.clear();
            let both = c.left.iter().zip(&c.right).take(n);
            samples.extend(both.flat_map(|(l, r)| [*l, *r]));
            if let Some(old) = self.from.get_mut(i) {
                // Neither the old one nor the new if that fails halfway.
                *old = None;
                self.writer.rewrite(i as u64 * CHUNK, &samples)?;
                *old = new.cloned();
            } else {
                self.writer.write(&samples)?;
                self.from.push(new.cloned());
            }
        }
        self.writer.truncate(frames)
    }

    #[cfg(test)]
    fn take_room(&mut self, shared: &Shared) {
        use std::sync::atomic::Ordering::Relaxed;
        match shared.room.load(Relaxed) {
            0 => self.writer.fail_writes_for_test(),
            room => shared.room.store(room - 1, Relaxed),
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
fn create(package: &Path, id: LoopId, rate: u32, names: &mut Names) -> Result<Open, MediaError> {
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
                made: names.add(path, id),
                from: Vec::new(),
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

fn too_long() -> MediaError {
    MediaError::Unsupported("a loop's layer of this length".into())
}

fn check_length(frames: u64, rate: u32) -> Result<(), MediaError> {
    if frames > MOST_FRAMES || frames > MOST_SECONDS * u64::from(rate) {
        return Err(too_long());
    }
    Ok(())
}

/// A device's rate as a file holds it: a whole number of Hz. Below 8,000
/// there is no device, but a damaged file that would grow without bounds.
fn whole_rate(rate: f64) -> Result<u32, MediaError> {
    let whole = rate.round();
    if (8_000.0..=768_000.0).contains(&whole) {
        Ok(whole as u32)
    } else {
        Err(MediaError::Unsupported(format!("a sample rate of {rate}")))
    }
}

/// How many frames `had` frames at `from` Hz are to be at `to` Hz: `want`,
/// if it can be meant.
fn wanted(had: u64, from: u32, to: u32, want: Option<u64>) -> Result<u32, MediaError> {
    check_length(had, from)?;
    let plain = scale_frames(had, from, to);
    let want = want.unwrap_or(plain);
    // The layer's exact length was rounded at each rate; that rounding grows
    // with the step up.
    let slack = 4 + u64::from(to / from);
    if want.abs_diff(plain) > slack || (want == 0 && plain > 0) {
        return Err(MediaError::Unsupported(format!(
            "{had} frames at {from} Hz can't become {want} at {to} Hz"
        )));
    }
    check_length(want, to)?;
    u32::try_from(want).map_err(|_| too_long())
}

/// Empty, with room for `frames` samples.
fn room(frames: u64) -> Result<Vec<f32>, MediaError> {
    let mut v = Vec::new();
    let frames = usize::try_from(frames).map_err(|_| too_long())?;
    v.try_reserve_exact(frames)
        .map_err(|e| MediaError::Io(format!("no memory for a loop's layer: {e}")))?;
    Ok(v)
}

/// Reads a layer's file, also one a crash left, for an engine at `to_rate`.
/// A file of one channel gives it on both sides.
///
/// At the file's own rate it is bit for bit what was written, and as long,
/// whatever `want` says. At another it is converted as [`resample_layer`]
/// does, with the same `want`. That takes long: 5 to 20 seconds for a layer
/// of 10 minutes, so call this off the main thread.
pub fn read_layer(path: &Path, to_rate: f64, want: Option<u64>) -> Result<LayerPcm, MediaError> {
    let to = whole_rate(to_rate)?;
    let reader = CafReader::open(path)?;
    let (from, frames) = (reader.info().sample_rate, reader.info().frames);
    let channels = usize::from(reader.info().channels);
    let from = whole_rate(f64::from(from))?;
    if from == to {
        check_length(frames, from)?;
    } else {
        // Before the memory is taken.
        wanted(frames, from, to, want)?;
    }
    let (mut left, mut right) = (room(frames)?, room(frames)?);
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
    let rate = f64::from(from);
    let pcm = LayerPcm { left, right, rate };
    if from == to {
        let rate = to_rate;
        return Ok(LayerPcm { rate, ..pcm });
    }
    resample_layer(&pcm, to_rate, want)
}

/// A layer for an engine at `to_rate`, exactly `want` frames long; without
/// `want`, as long as it is at that rate, rounded to the nearest frame. At
/// its own rate it is a copy, whatever `want` says. The layer's end is taken
/// to go on into its start, as it is played.
///
/// The engine wants a layer of a loop to be its exact length × speed,
/// rounded, which can be a few frames from what the layer's own rounded
/// length gives: that is what `want` is for. Work it out from this layer's
/// **own** recorded length, not from the loop's: a layer that ended early,
/// or whose file a crash cut short, must not be stretched to the loop. A
/// `want` more than a few frames off is refused.
pub fn resample_layer(
    pcm: &LayerPcm,
    to_rate: f64,
    want: Option<u64>,
) -> Result<LayerPcm, MediaError> {
    let (from, to) = (whole_rate(pcm.rate)?, whole_rate(to_rate)?);
    let had = pcm.left.len().min(pcm.right.len());
    let of = |side: &[f32]| side.iter().take(had).copied().collect::<Vec<f32>>();
    let (left, right) = if from == to {
        (of(&pcm.left), of(&pcm.right))
    } else {
        let want = wanted(had as u64, from, to, want)?;
        if want == 0 {
            // Shorter than half a frame at the new rate.
            (Vec::new(), Vec::new())
        } else if want as usize == had {
            (of(&pcm.left), of(&pcm.right))
        } else if had == 0 {
            (vec![0.0; want as usize], vec![0.0; want as usize])
        } else {
            convert(&pcm.left, &pcm.right, had, want)?
        }
    };
    Ok(LayerPcm {
        left,
        right,
        rate: to_rate,
    })
}

/// Converts the first `had` frames, 1 or more, to `want`. The filter finds
/// the layer's other end beyond each end: silence there would click.
fn convert(
    left: &[f32],
    right: &[f32],
    had: usize,
    want: u32,
) -> Result<(Vec<f32>, Vec<f32>), MediaError> {
    let from = u32::try_from(had).map_err(|_| too_long())?;
    let (mut resampler, half) = Resampler::between(from, want, 2)?;
    // With `lead` frames of the layer's end in front, output frame `k` is
    // read at the layer's frame (k + 1) · had / want − half − lead. The lead
    // that brings a whole `k` nearest to the layer's frame 0:
    let (h, w) = (u64::from(from), u64::from(want));
    let off = |lead: &u32| {
        let past = u64::from(half + lead) * w % h;
        past.min(h - past)
    };
    let mut lead = (REACH..2 * REACH).min_by_key(off).unwrap_or(REACH);
    if off(&lead) > h / 1000 {
        // Counts that are nearly the same: only some multiple of this step
        // will do, up to the whole layer once more.
        let step = from / gcd(from, want);
        lead = (REACH + half).div_ceil(step) * step - half;
    }
    let first = (u64::from(half + lead) * w + h / 2) / h;
    let mut skip = usize::try_from(first)
        .unwrap_or(usize::MAX)
        .saturating_sub(1);
    let (mut out_left, mut out_right) = (room(w)?, room(w)?);
    let mut take = |ready: &[f32]| {
        let now = skip.min(ready.len() / 2);
        skip -= now;
        let most = want as usize - out_left.len();
        for frame in ready.chunks_exact(2).skip(now).take(most) {
            if let [l, r] = frame {
                out_left.push(*l);
                out_right.push(*r);
            }
        }
        Ok(())
    };
    let start = (had - lead as usize % had) % had;
    let both = left.iter().zip(right).take(had).cycle().skip(start);
    let mut rest = both.take(lead as usize + had + REACH as usize);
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
        while ["Loop 1.caf", "Loop 1 2.caf"].iter().any(|n| {
            read_layer(&first(n), 48_000.0, None).map_or(0, |p| p.left.len()) < CHUNK_FRAMES
        }) {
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
        is_layer(&read_layer(&part, 48_000.0, None).unwrap(), 1, CHUNK_FRAMES);
        // There is room again: the other layer goes on in its file.
        w.shared.room.store(usize::MAX, Ordering::Relaxed);
        w.done(2, CHUNK_FRAMES as u64);
        let other = w.wait(2, LONG).unwrap().result.unwrap();
        is_layer(
            &read_layer(&other.path, 48_000.0, None).unwrap(),
            2,
            CHUNK_FRAMES,
        );
        assert!(!w.retry(2));
        assert!(w.retry(1));
        let file = w.wait(1, LONG).unwrap().result.unwrap();
        is_layer(&read_layer(&file.path, 48_000.0, None).unwrap(), 1, frames);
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
        let part = dir.path().join(LOOPS_DIR).join("Loop 1 2.caf");
        is_layer(
            &read_layer(&part, 48_000.0, None).unwrap(),
            1,
            2 * CHUNK_FRAMES,
        );
        // The last try, as the writer goes, fails too.
        w.shared.room.store(1, Ordering::Relaxed);
        drop(w);
        assert_eq!(files(dir.path()), 1);
        assert!(part.exists());
    }

    #[test]
    fn the_part_with_the_most_audio_is_kept_not_the_longest() {
        let dir = tempfile::tempdir().unwrap();
        let w = LoopWriter::start(dir.path()).unwrap();
        // A file ten chunks long, with one in it.
        w.shared.room.store(1, Ordering::Relaxed);
        send(&w, 1, 9);
        let part = |name: &str| dir.path().join(LOOPS_DIR).join(name);
        let start = Instant::now();
        while read_layer(&part("Loop 1.caf"), 48_000.0, None).map_or(0, |p| p.left.len())
            < 10 * CHUNK_FRAMES
        {
            assert!(start.elapsed() < LONG);
            std::thread::sleep(Duration::from_millis(5));
        }
        send(&w, 1, 0);
        assert!(w.wait(1, LONG).unwrap().result.is_err());
        assert!(part("Loop 1.caf").exists());
        // Then one of three chunks, all of them audio.
        (1..9).for_each(|i| send(&w, 1, i));
        w.shared.room.store(3, Ordering::Relaxed);
        assert!(w.retry(1));
        assert!(w.wait(1, LONG).unwrap().result.is_err());
        assert_eq!(files(dir.path()), 1);
        let back = read_layer(&part("Loop 1 2.caf"), 48_000.0, None).unwrap();
        is_layer(&back, 1, 3 * CHUNK_FRAMES);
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
        let back = read_layer(&part("Loop 1 3.caf"), 48_000.0, None).unwrap();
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
        let back = read_layer(&path, 48_000.0, None).expect(name);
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
            assert_eq!(file.path.file_name().unwrap(), "Loop 1 3.caf");
            holds(dir.path(), "Loop 1 3.caf", 1, 2);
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

    /// A part was removed from outside; its name came back with a new file,
    /// and so did its id.
    #[test]
    fn a_new_file_in_an_old_place_is_never_taken_for_the_old_one() {
        let dir = tempfile::tempdir().unwrap();
        let mut names = Names::default();
        let new_one = |names: &mut Names| {
            let mut open = create(dir.path(), LoopId::One, 48_000, names).unwrap();
            open.writer.write(&[0.5; 2]).unwrap();
            open.made
        };
        let old = new_one(&mut names);
        std::fs::remove_file(&old.path).unwrap();
        let new = new_one(&mut names);
        assert_eq!(new.path, old.path);
        let old = |chunks: usize| Part {
            made: Made {
                path: new.path.clone(),
                id: new.id,
                number: old.number,
            },
            chunks: vec![true; chunks],
            synced: true,
        };
        names.remove(&old(1).made);
        assert!(names.has(&new));
        // Neither does it keep the new one from being the part.
        for closing in [false, true] {
            let mut slot = Slot {
                part: Some(old(5)),
                ..Slot::default()
            };
            let part = Part {
                made: Made {
                    path: new.path.clone(),
                    ..new
                },
                chunks: vec![true],
                synced: false,
            };
            slot.keep(part, closing, &names);
            assert_eq!(slot.part.unwrap().made.number, new.number);
            assert!(names.has(&new));
        }
    }

    /// When the memory goes too, a part goes only for one that holds all of
    /// it.
    #[test]
    fn closing_removes_no_part_that_has_something_of_its_own() {
        // Chunks of the old and the new part, whether each is synced, and
        // which stay.
        for (old, new, stay) in [
            (
                (vec![false, true], true),
                (vec![true, false], true),
                [true, true],
            ),
            ((vec![true], true), (vec![true, true], true), [false, true]),
            ((vec![true, true], true), (vec![true], true), [true, false]),
            ((vec![true, true], true), (vec![true], false), [true, false]),
            ((vec![true], true), (vec![true, true], false), [true, true]),
            ((vec![true], false), (vec![true, true], false), [true, true]),
            ((vec![true], true), (vec![true], true), [true, false]),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let mut names = Names::default();
            let what = format!("{old:?} {new:?}");
            let mut part = |(chunks, synced): (Vec<bool>, bool)| Part {
                made: create(dir.path(), LoopId::One, 48_000, &mut names)
                    .unwrap()
                    .made,
                chunks,
                synced,
            };
            let (old, new) = (part(old), part(new));
            let paths = [old.made.path.clone(), new.made.path.clone()];
            let mut slot = Slot {
                part: Some(old),
                ..Slot::default()
            };
            slot.keep(new, true, &names);
            assert_eq!(paths.map(|p| p.exists()), stay, "{what}");
        }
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
        is_layer(
            &read_layer(&path, 48_000.0, None).unwrap(),
            1,
            2 * CHUNK_FRAMES,
        );
    }
}
