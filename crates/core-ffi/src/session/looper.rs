//! The loopers of a session (looper design, "How it is built"): what a
//! looper recorded goes into files and into the song, and every looper plays
//! what the song says.
//!
//! **A layer's way.** The looper's store gives its chunks while it is played;
//! they go to the song's [`LoopWriter`], and a second hold on them stays here
//! until the file is whole. When the layer has ended and its file is there,
//! it becomes one undo step ([`LooperCmd::AddLayer`]), in the order in which
//! the layers ended. So the song never names a file that is not finished.
//! Like a recorded pass, a layer waits while an edit is open, and also while
//! a recording pass or Co-Producer would take it into its step.
//!
//! **A Clear** is heard at once. In the song it stands in the same line as the
//! layers: those that ended before it go in first, so that one Undo brings
//! back all of the loop.
//!
//! **The document is the truth.** After every step, undo and redo
//! ([`Inner::reload_host`]) each looper is shown its slot's loops. Their
//! files are read one at a time on a thread.
//!
//! A song without a looper pays one comparison of pointers per idle.

use super::looper_row::{LayerPeaks, Peaks, of_file};
use super::{
    Inner, Session, VizError, edit_open_busy, ffi_guard, host, plugins, recording_busy, slot_name,
};
use crate::media::OfflineReasonRow;
use crate::snapshot::DocSnapshot;
use core_dsp::looper::{Chunk, LayerFacts, LayerPcm, LoopId, LoopState, Press, SharedChunk, Unit};
use core_host::builtin::looper::{LoopStore, LooperView, StoreEvent};
use core_media::MediaError;
use core_media::loops::{LOOPS_DIR, LoopWriter, read_layer};
use core_model::command::looper::{LooperCmd, NewLoop};
use core_model::command::{Command, MixerCmd, NewMedia};
use core_model::document::Document;
use core_model::ids::{AnyId, MediaId, PluginInstanceId, SeqId};
use core_model::looper::{LoopPlace, LoopRow, LoopSet, LoopUnit, is_looper};
use core_model::selection::ViewFilter;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

/// How long an undo, a removal or a close waits for a layer's file: as long
/// as for a recording's.
const WAIT: Duration = crate::record::FINISH_WAIT;
/// How often it looks meanwhile.
const LOOK: Duration = Duration::from_millis(5);
/// A finished layer is announced no sooner than this after its end...
const SETTLES: Duration = Duration::from_millis(400);
/// ...the engine counts it by this time at the latest...
const COUNTED: Duration = Duration::from_millis(1_100);
/// ...and by this time it is announced.
const ANNOUNCED: Duration = Duration::from_millis(1_700);
/// By this time a press shows in what the looper says of itself.
const TAKEN: Duration = Duration::from_millis(100);
/// How long after a Clear empties the engine the layers come that ended
/// before it.
const HANDED: Duration = Duration::from_millis(400);
/// After this long without news from its engine a looper is bypassed.
const STILL: Duration = Duration::from_millis(500);
/// How long after a writer could not start the next try is.
const AGAIN: Duration = Duration::from_secs(1);
/// The longest a looper records, over all its layers, in seconds.
const LIMIT_SECONDS: f64 = 600.0;

pub(super) const BOTH: [LoopId; 2] = [LoopId::One, LoopId::Two];

/// "The loop is still being saved."
fn still_saving() -> VizError {
    VizError::Busy {
        message: "The loop is still being saved.".into(),
    }
}

/// Why an edit of a loop that records waits.
fn loop_records() -> VizError {
    VizError::Busy {
        message: "Stop recording the loop first.".into(),
    }
}

/// Why an edit of a loop with a layer that could not be written waits.
fn not_saved(id: LoopId) -> VizError {
    VizError::Busy {
        message: format!(
            "{} is not saved yet: its file could not be written. Save the song to try again.",
            name(id)
        ),
    }
}

fn not_a_looper() -> VizError {
    crate::events::bad("that plug-in is not a looper")
}

/// A loop as the user knows it.
fn name(id: LoopId) -> &'static str {
    match id {
        LoopId::One => "Loop 1",
        LoopId::Two => "Loop 2",
    }
}

pub(super) fn index(id: LoopId) -> usize {
    usize::from(id == LoopId::Two)
}

/// The value of loop `id`, of a pair.
pub(super) fn of<T: Copy>(pair: &[T; 2], id: LoopId) -> T {
    let [one, two] = *pair;
    match id {
        LoopId::One => one,
        LoopId::Two => two,
    }
}

fn put<T>(pair: &mut [T; 2], id: LoopId, value: T) {
    if let Some(place) = pair.get_mut(index(id)) {
        *place = value;
    }
}

/// What the app shows of a looper, beside what is in the snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct LooperNow {
    /// The song's loops (a new looper's, until something was changed).
    pub set: LoopSet,
    /// What its engine does. Old, while no engine runs it.
    pub view: LooperView,
    /// Whether the memory or the places for layers ran out while the loop
    /// recorded last.
    pub full: [bool; 2],
    /// Whether the audio of a layer cannot be had: that layer is silent.
    pub missing: [bool; 2],
    /// Why a layer of the loop could not be written. Its audio is kept, and
    /// [`Session::looper_retry`] or a save tries again.
    pub file_error: [Option<String>; 2],
}

/// Everything the session keeps for its loopers.
#[derive(Default)]
pub(super) struct Loops {
    /// The document whose plug-in slots were looked at last.
    seen: Option<Document>,
    /// The loopers of the song, and those removed that still have something
    /// to say.
    slots: BTreeMap<PluginInstanceId, Slot>,
    /// The loop files' writer and the song folder it writes into; there from
    /// the first chunk on.
    writer: Option<(PathBuf, LoopWriter)>,
    /// When a writer last could not start.
    failed_at: Option<Instant>,
    /// By token: the layers without a finished file.
    open: BTreeMap<u32, Open>,
    /// What the song has yet to take, in order.
    queue: Vec<Item>,
    reader: Reader,
    pub peaks: Peaks,
    /// The song closed: nothing is looked for any more.
    closed: bool,
    /// Save again once the loops that record now are in the song.
    pub save_after: bool,
    /// Test hook: no chunk goes to the writer.
    #[cfg(feature = "test-hooks")]
    pub hold: bool,
}

/// A looper of the song.
struct Slot {
    store: Arc<LoopStore>,
    /// Whether the song has it now.
    present: bool,
    /// Whether it may have recorded since [`LoopStore::finish`].
    used: bool,
    /// What it was last shown.
    shown: Option<Shown>,
    /// The layers whose audio it asked for and did not get.
    wants: BTreeSet<MediaId>,
    /// Whether each loop recorded when last looked.
    records: [bool; 2],
    /// When each was last seen to end that.
    ended: [Option<Instant>; 2],
    /// When a layer of each last came.
    came: [Option<Instant>; 2],
    pressed: Option<Instant>,
    /// What it did when last looked, and since when.
    view: Option<(LooperView, Instant)>,
    /// The song has yet to hear which loops are on.
    moved: bool,
    full: [bool; 2],
}

/// What a store was shown.
#[derive(Clone)]
struct Shown {
    set: Option<Arc<LoopSet>>,
    with_song: bool,
    cleared: [bool; 2],
}

/// A layer without a finished file.
struct Open {
    slot: PluginInstanceId,
    id: LoopId,
    rate: f64,
    chunks: Vec<(u32, SharedChunk)>,
    /// Its length, once it has ended.
    frames: Option<u64>,
    /// How many chunks the writer has, and whether it knows the end.
    sent: usize,
    ended: bool,
    /// Why it could not be written.
    error: Option<String>,
    /// The user was told.
    told: bool,
}

/// Something the song has yet to take.
enum Item {
    Layer(Layer),
    Clear(Clear),
}

/// A layer that has ended.
struct Layer {
    slot: PluginInstanceId,
    token: u32,
    id: LoopId,
    frames: u64,
    rate: f64,
    facts: LayerFacts,
    /// The sequence that was loaded.
    seq: Option<SeqId>,
    /// Its file, once that is whole: its path in the song folder, its hash.
    file: Option<(String, String)>,
}

/// Loops that were cleared.
struct Clear {
    slot: PluginInstanceId,
    loops: [bool; 2],
    since: Instant,
    /// Whether layers that ended before it may still come.
    open: [bool; 2],
    /// Since when the engine has none of each loop.
    emptied: [Option<Instant>; 2],
}

/// A file that was read: its audio and its shape.
type ReadLayer = Result<(LayerPcm, LayerPeaks), MediaError>;

/// Reads the layers' files, one at a time.
#[derive(Default)]
struct Reader {
    now: Option<(MediaId, Receiver<ReadLayer>)>,
    /// What could not be read, with the path and hash it had then.
    bad: BTreeMap<MediaId, (String, Option<String>)>,
}

impl Open {
    fn seconds(&self) -> f64 {
        self.frames.unwrap_or(0) as f64 / self.rate.max(1.0)
    }
}

impl Slot {
    fn new(store: Arc<LoopStore>) -> Slot {
        Slot {
            store,
            present: true,
            used: false,
            shown: None,
            wants: BTreeSet::new(),
            records: [false; 2],
            ended: [None; 2],
            came: [None; 2],
            pressed: None,
            view: None,
            moved: false,
            full: [false; 2],
        }
    }

    /// Looks at what the loops do, before the store's news are taken.
    fn look(&mut self, now: Instant) -> LooperView {
        let view = self.store.view();
        for (id, v) in BOTH.into_iter().zip(&view.loops) {
            let records = self.used && does_record(v.state);
            if records {
                put(&mut self.ended, id, None);
            } else if of(&self.records, id) {
                put(&mut self.ended, id, Some(now));
            }
            put(&mut self.records, id, records);
        }
        if self.view.as_ref().is_none_or(|(old, _)| *old != view) {
            self.view = Some((view, now));
        }
        view
    }

    /// Whether a layer of `id` that has ended may still come. `known` is how
    /// many layers of it came so far, those in the song included.
    fn is_coming(&self, id: LoopId, known: usize, now: Instant) -> bool {
        if self.pressed.is_some_and(|at| now - at < TAKEN) {
            return true;
        }
        let Some(end) = of(&self.ended, id) else {
            return false;
        };
        let past = now - end;
        if past < SETTLES {
            return true;
        }
        if of(&self.came, id).is_some_and(|at| at >= end + SETTLES) {
            return false;
        }
        let counted = of(&self.store.view().loops, id).layers;
        past < COUNTED || (usize::from(counted) > known && past < ANNOUNCED)
    }
}

/// Whether a loop in this state records.
fn does_record(state: LoopState) -> bool {
    matches!(
        state,
        LoopState::Recording | LoopState::Finishing | LoopState::Overdubbing
    )
}

impl Loops {
    /// How many layers of a loop are in line, and whether one of them has no
    /// file because writing it failed.
    fn in_line(&self, slot: PluginInstanceId, id: LoopId) -> impl Iterator<Item = &Layer> {
        self.queue.iter().filter_map(move |i| match i {
            Item::Layer(l) if l.slot == slot && l.id == id => Some(l),
            _ => None,
        })
    }

    /// Whether a layer in line could not be written.
    fn is_bad(&self, l: &Layer) -> bool {
        l.file.is_none() && self.open.get(&l.token).is_some_and(|o| o.error.is_some())
    }

    /// Whether anything recorded is not in the song yet, or still records.
    pub fn is_owed(&self) -> bool {
        !self.queue.is_empty()
            || !self.open.is_empty()
            || self.slots.values().any(|s| s.records.contains(&true))
    }

    /// The finished files that no version of the song names yet.
    pub fn files(&self) -> impl Iterator<Item = &String> {
        self.queue.iter().filter_map(|i| match i {
            Item::Layer(l) => l.file.as_ref().map(|(path, _)| path),
            Item::Clear(_) => None,
        })
    }

    /// Whether files of the writer's may be there that [`Loops::files`] does
    /// not know.
    pub fn is_writing(&self) -> bool {
        !self.open.is_empty()
    }

    /// Whether the writer may have chunks now.
    fn may_write(&self) -> bool {
        #[cfg(feature = "test-hooks")]
        let held = self.hold;
        #[cfg(not(feature = "test-hooks"))]
        let held = false;
        !held
    }

    /// Gives the writer what it does not have.
    fn feed(&mut self) {
        let Some((_, writer)) = &self.writer else {
            return;
        };
        for (token, o) in &mut self.open {
            let layer = u64::from(*token);
            for (place, chunk) in o.chunks.iter().skip(o.sent) {
                writer.chunk(layer, o.id, o.rate, *place, Arc::clone(chunk));
            }
            o.sent = o.chunks.len();
            if let (Some(frames), false) = (o.frames, o.ended) {
                writer.done(layer, frames);
                o.ended = true;
            }
        }
    }

    /// Takes the files the writer finished.
    fn collect(&mut self) -> Vec<String> {
        let mut problems = Vec::new();
        let Some((root, writer)) = &self.writer else {
            return problems;
        };
        for w in writer.finished() {
            let Ok(token) = u32::try_from(w.layer) else {
                continue;
            };
            match w.result {
                Ok(file) => {
                    self.open.remove(&token);
                    let rel = relative(root, &file.path);
                    for i in &mut self.queue {
                        if let Item::Layer(l) = i
                            && l.token == token
                        {
                            l.file = Some((rel.clone(), file.hash.clone()));
                        }
                    }
                }
                Err(e) => {
                    if let Some(o) = self.open.get_mut(&token) {
                        problems.extend(o.fail(&e.to_string()));
                    }
                }
            }
        }
        problems
    }

    /// Has the writer try again what failed. True if there was any.
    pub fn retry(&mut self) -> bool {
        let mut any = false;
        for (token, o) in &mut self.open {
            if o.error.take().is_none() {
                continue;
            }
            any = true;
            if let Some((_, writer)) = &self.writer {
                writer.retry(u64::from(*token));
            }
        }
        if any {
            self.failed_at = None;
        }
        any
    }
}

impl Open {
    /// The file failed. What to tell the user, once.
    fn fail(&mut self, why: &str) -> Option<String> {
        self.error = Some(why.to_string());
        (!std::mem::replace(&mut self.told, true)).then(|| {
            format!(
                "{} could not be saved ({why}). It is kept in memory; save the song to try again.",
                name(self.id)
            )
        })
    }
}

/// Every loop file in `package`, as a song names it.
pub(super) fn files_in(package: &Path) -> Vec<String> {
    let Ok(dir) = std::fs::read_dir(package.join(LOOPS_DIR)) else {
        return Vec::new();
    };
    dir.flatten()
        .map(|e| format!("{LOOPS_DIR}/{}", e.file_name().to_string_lossy()))
        .collect()
}

/// Whether a song's media path is a loop file's.
pub(super) fn is_loop_file(rel: &str) -> bool {
    rel.strip_prefix(LOOPS_DIR)
        .is_some_and(|r| r.starts_with('/'))
}

/// `path` as the song names it.
fn relative(root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    let parts: Vec<_> = rel.iter().map(|p| p.to_string_lossy()).collect();
    parts.join("/")
}

/// The loopers of `doc`.
fn loopers(doc: &Document) -> Vec<PluginInstanceId> {
    let inserts = doc.mixer().slots();
    inserts
        .filter(|(_, p)| is_looper(&p.plugin))
        .map(|(_, p)| p.id)
        .collect()
}

/// The loops of slot `id`, if it is a looper.
pub(super) fn set_of(doc: &Document, id: PluginInstanceId) -> Option<LoopSet> {
    let slot = doc.plugin_slot(id).filter(|p| is_looper(&p.plugin))?;
    let set = slot.looper.as_deref().cloned();
    Some(set.unwrap_or_else(|| LoopSet::new(SeqId(0))))
}

fn row_of(doc: &Document, slot: PluginInstanceId, id: LoopId) -> Option<LoopRow> {
    set_of(doc, slot).and_then(|s| s.loops.into_iter().nth(index(id)))
}

impl Inner {
    /// Whether the song takes a step now that is no part of another.
    fn takes_steps(&self) -> bool {
        !self.history.in_transaction() && !self.history.in_group() && !self.history.acting()
    }

    /// Finds the song's loopers, when its plug-in slots changed.
    fn find_loopers(&mut self, id: u64) {
        if self.loops.closed {
            return;
        }
        let doc = self.history.doc();
        let strips = doc.mixer().strips();
        if (self.loops.seen.as_ref()).is_some_and(|d| d.mixer().strips().ptr_eq(strips)) {
            return;
        }
        let there = loopers(doc);
        for (slot, s) in &mut self.loops.slots {
            s.present = there.contains(slot);
        }
        let mut new = there;
        new.retain(|slot| !self.loops.slots.contains_key(slot));
        if !new.is_empty() {
            let stores = plugins::with(id, |p| {
                let p = p?;
                let store = |slot: &PluginInstanceId| Some((*slot, p.looper(*slot)?));
                new.iter().map(store).collect::<Option<Vec<_>>>()
            });
            // Not there before the plug-in host was given the song, nor on
            // another thread: the next idle finds them.
            let Ok(Some(stores)) = stores else {
                return;
            };
            for (slot, store) in stores {
                self.loops.slots.insert(slot, Slot::new(store));
            }
        }
        self.loops.seen = Some(doc.clone());
    }

    /// Whether a layer of loop `id` that has ended may still come.
    fn is_coming(&self, slot: PluginInstanceId, id: LoopId, now: Instant) -> bool {
        let Some(s) = self.loops.slots.get(&slot) else {
            return false;
        };
        let song = row_of(self.doc(), slot, id).map_or(0, |r| r.layers.len());
        let known = song + self.loops.in_line(slot, id).count();
        s.is_coming(id, known, now)
    }

    /// Takes what the loopers and the writer have to say, and gives the
    /// writer its work.
    fn poll_loops(&mut self, id: u64) {
        let now = Instant::now();
        let used = self.loops.slots.values().any(|s| s.used);
        let loaded = used.then(|| host::position(id)).flatten().map(|p| p.0);
        for slot in self.loops.slots.keys().copied().collect::<Vec<_>>() {
            self.poll_looper(slot, loaded, now);
        }
        self.write_loops(id, now);
    }

    fn poll_looper(&mut self, slot: PluginInstanceId, loaded: Option<SeqId>, now: Instant) {
        let song: [usize; 2] =
            BOTH.map(|id| row_of(self.history.doc(), slot, id).map_or(0, |r| r.layers.len()));
        let loops = &mut self.loops;
        let Some(s) = loops.slots.get_mut(&slot) else {
            return;
        };
        let view = s.look(now);
        if s.used && (loaded.is_none() || !s.present) && s.store.finish() {
            // Its engine is gone, or another song's: what recorded has ended.
            s.used = false;
            s.records = [false; 2];
            s.ended = [None; 2];
            s.moved = false;
        }
        let events = s.store.events();
        for c in s.store.chunks() {
            let open = loops.open.entry(c.token);
            let open = open.or_insert_with(|| Open::new(slot, c.loop_, c.rate));
            open.chunks.push((c.index, c.chunk));
        }
        for e in events {
            match e {
                StoreEvent::LayerDone {
                    token,
                    loop_: id,
                    frames,
                    rate,
                    facts,
                } => {
                    put(&mut s.came, id, Some(now));
                    let open = loops.open.entry(token);
                    let open = open.or_insert_with(|| Open::new(slot, id, rate));
                    open.frames = Some(frames);
                    if open.chunks.is_empty() {
                        // All of it was silent.
                        open.chunks.push((0, Chunk::silent()));
                    }
                    let chunks = open.chunks.clone();
                    loops.peaks.layer(token, chunks, frames);
                    let layer = Layer {
                        slot,
                        token,
                        id,
                        frames,
                        rate,
                        facts,
                        seq: loaded,
                        file: None,
                    };
                    let place = place(&loops.queue, &layer, of(&song, id));
                    loops.queue.insert(place, Item::Layer(layer));
                }
                StoreEvent::LayerDropped { token } => {
                    loops.open.remove(&token);
                    if let Some((_, writer)) = &loops.writer {
                        writer.drop_layer(u64::from(token));
                    }
                }
                StoreEvent::Full(id) => put(&mut s.full, id, true),
                StoreEvent::OnChanged(_) => s.moved = true,
            }
        }
        // What the engine still had of a loop comes a few blocks after it
        // is empty.
        for i in &mut loops.queue {
            let Item::Clear(c) = i else { continue };
            if c.slot != slot {
                continue;
            }
            // A bypassed looper takes the Clear, and then hands out what it
            // recorded, only when it runs again.
            let runs = (s.view.as_ref()).is_some_and(|(_, since)| now - *since < STILL);
            let late = (now - c.since >= WAIT && runs) || !s.used;
            let sides = c.open.iter_mut().zip(&mut c.emptied);
            for ((open, emptied), v) in sides.zip(&view.loops) {
                if v.layers == 0 && v.state == LoopState::Empty {
                    emptied.get_or_insert(now);
                }
                *open &= emptied.is_none_or(|at| now - at < HANDED);
                *open &= !late;
            }
        }
    }

    /// Keeps the writer at work in the song's folder.
    fn write_loops(&mut self, id: u64, now: Instant) {
        let root = self.root(id);
        let loops = &mut self.loops;
        let here = loops.writer.as_ref().is_some_and(|(r, _)| *r == root);
        if here {
            let problems = loops.collect();
            self.news.problems.extend(problems);
        } else if loops.writer.is_some() && loops.open.is_empty() {
            loops.writer = None;
        }
        if self.loops.open.is_empty() || !self.loops.may_write() {
            return;
        }
        if !here {
            let waits = self.loops.failed_at.is_some_and(|at| now - at < AGAIN);
            if waits {
                return;
            }
            let started = self.made_root(id).and_then(|root| {
                let writer = LoopWriter::start(&root).map_err(|e| VizError::Io {
                    message: e.to_string(),
                })?;
                Ok((root, writer))
            });
            match started {
                Ok(new) => self.loops.change_writer(new),
                Err(e) => {
                    // Not into the folder the song has left.
                    self.loops.writer = None;
                    self.loops.failed_at = Some(now);
                    let mut lines: Vec<String> = Vec::new();
                    for o in self.loops.open.values_mut() {
                        lines.extend(o.fail(&e.to_string()));
                    }
                    self.news.problems.extend(lines);
                    return;
                }
            }
        }
        self.loops.feed();
    }

    /// The song went to another folder: so do the layers without a finished
    /// file, from their start.
    pub(super) fn move_loops(&mut self, id: u64) {
        self.loops.failed_at = None;
        self.write_loops(id, Instant::now());
    }

    /// The writer gets what the loopers have handed out, finishes, and goes.
    pub(super) fn end_writer(&mut self, id: u64) {
        self.poll_loops(id);
        self.loops.writer = None;
    }

    /// Every looper is shown its loops, if they changed. `playing` is the
    /// sequence about to play; else it is the one that is loaded.
    pub(super) fn show_loops(&mut self, id: u64, playing: Option<SeqId>) {
        self.find_loopers(id);
        self.show_with(id, playing, None);
    }

    /// The same with the audio of a layer that was read.
    fn show_with(
        &mut self,
        id: u64,
        playing: Option<SeqId>,
        read: Option<(MediaId, Arc<LayerPcm>)>,
    ) {
        let doc = self.history.doc();
        let loops = &mut self.loops;
        let mut loaded = playing;
        for (slot, s) in loops.slots.iter_mut().filter(|(_, s)| s.present) {
            let set = doc.plugin_slot(*slot).and_then(|p| p.looper.clone());
            // With Song is for the sequence the loops belong to.
            let mut with_song = set.as_ref().is_none_or(|x| x.with_song);
            if let Some(x) = set.as_deref().filter(|x| x.with_song && !x.is_empty()) {
                if loaded.is_none() {
                    loaded = host::position(id).map(|p| p.0);
                }
                with_song = loaded.is_none_or(|seq| seq == x.seq);
            }
            let mut cleared = [false; 2];
            for i in &loops.queue {
                if let Item::Clear(c) = i
                    && c.slot == *slot
                {
                    cleared.iter_mut().zip(c.loops).for_each(|(to, c)| *to |= c);
                }
            }
            let shown = Shown {
                set,
                with_song,
                cleared,
            };
            let wanted = (read.as_ref()).is_some_and(|(m, _)| s.wants.contains(m));
            if !wanted && s.shown.as_ref().is_some_and(|old| old.is(&shown)) {
                continue;
            }
            let wants = std::cell::RefCell::new(BTreeSet::new());
            let audio = |m: MediaId| match &read {
                Some((here, pcm)) if *here == m => Some(Arc::clone(pcm)),
                _ => {
                    wants.borrow_mut().insert(m);
                    None
                }
            };
            match shown.set.as_deref() {
                Some(x) if shown.with_song == x.with_song && cleared == [false; 2] => {
                    s.store.show(x, &audio);
                }
                x => {
                    let mut x = x.cloned().unwrap_or_else(|| LoopSet::new(SeqId(0)));
                    x.with_song = shown.with_song;
                    for (row, _) in x.loops.iter_mut().zip(cleared).filter(|(_, c)| *c) {
                        *row = LoopRow {
                            unit: row.unit,
                            count: row.count,
                            level_db: row.level_db,
                            ..LoopRow::default()
                        };
                    }
                    s.store.show(&x, &audio);
                }
            }
            s.wants = wants.into_inner();
            s.shown = Some(shown);
        }
    }

    /// Whether a layer's file can be read now.
    fn is_readable(&self, m: MediaId) -> bool {
        let item = self.doc().media().get(&m);
        item.is_some_and(|i| {
            // One that a region uses too must be at the project's rate, but
            // for the region alone.
            matches!(self.offline.get(&m), None | Some(OfflineReasonRow::Format))
                && (self.loops.reader.bad.get(&m))
                    .is_none_or(|(path, hash)| *path != i.path || *hash != i.content_hash)
        })
    }

    /// Whether the audio of a layer of loop `id` is still to be read.
    fn is_reading(&self, slot: PluginInstanceId, id: LoopId) -> bool {
        let Some(s) = self.loops.slots.get(&slot) else {
            return false;
        };
        let layers = row_of(self.doc(), slot, id).map(|r| r.layers);
        let mut layers = layers.iter().flatten().map(|l| l.media);
        // A looper that was shown nothing yet has not asked.
        layers.any(|m| (s.shown.is_none() || s.wants.contains(&m)) && self.is_readable(m))
    }

    /// Reads the files of the layers that the loopers want, one at a time:
    /// the next when the last is ready to be played.
    fn read_loops(&mut self, id: u64) {
        if let Some((m, from)) = &self.loops.reader.now {
            let m = *m;
            let got = match from.try_recv() {
                Err(TryRecvError::Empty) => return,
                Ok(got) => got.map_err(|e| e.to_string()),
                Err(TryRecvError::Disconnected) => Err("it was not read".into()),
            };
            self.loops.reader.now = None;
            match got {
                Ok((pcm, peaks)) => {
                    self.loops.peaks.read(m, peaks);
                    self.show_with(id, None, Some((m, Arc::new(pcm))));
                }
                Err(why) => {
                    if let Some(i) = self.history.doc().media().get(&m) {
                        let key = (i.path.clone(), i.content_hash.clone());
                        self.loops.reader.bad.insert(m, key);
                        let line = format!("{} could not be read ({why}).", i.name);
                        self.news.problems.push(line);
                    }
                }
            }
        }
        let slots = self.loops.slots.values().filter(|s| s.present);
        let mut wants = slots.clone().flat_map(|s| &s.wants).copied();
        let Some(next) = wants.find(|m| self.is_readable(*m)) else {
            return;
        };
        if slots.clone().any(|s| s.store.view().loading != [false; 2]) {
            return;
        }
        let Some(item) = self.doc().media().get(&next) else {
            return;
        };
        let path = self.root(id).join(&item.path);
        let (to, from) = channel();
        let thread = std::thread::Builder::new().name("vizdaw-loop-read".into());
        let read = move || {
            let read = read_layer(&path).map(|pcm| {
                let peaks = of_file(&pcm.left, &pcm.right);
                (pcm, peaks)
            });
            let _ = to.send(read);
        };
        if thread.spawn(read).is_ok() {
            self.loops.reader.now = Some((next, from));
        }
    }
}

impl Shown {
    fn is(&self, other: &Shown) -> bool {
        let same = match (&self.set, &other.set) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        same && self.with_song == other.with_song && self.cleared == other.cleared
    }
}

impl Open {
    fn new(slot: PluginInstanceId, id: LoopId, rate: f64) -> Open {
        Open {
            slot,
            id,
            rate,
            chunks: Vec::new(),
            frames: None,
            sent: 0,
            ended: false,
            error: None,
            told: false,
        }
    }
}

impl Loops {
    /// Goes on in another folder: the new writer gets every layer without a
    /// finished file from its start. What the old one had of them goes.
    fn change_writer(&mut self, new: (PathBuf, LoopWriter)) {
        let old = self.writer.replace(new);
        for (token, o) in &mut self.open {
            if let Some((_, old)) = &old {
                old.drop_layer(u64::from(*token));
            }
            (o.sent, o.ended, o.error) = (0, false, None);
        }
        self.failed_at = None;
    }
}

/// Where a layer belongs in the line: before a Clear that it ended before.
/// `song` is how many layers of its loop the song has.
fn place(queue: &[Item], new: &Layer, song: usize) -> usize {
    let mut had = song > 0;
    for (i, item) in queue.iter().enumerate() {
        match item {
            Item::Layer(l) => had |= l.slot == new.slot && l.id == new.id,
            // The first layer of a loop that had one is of the next loop.
            Item::Clear(c) if c.slot == new.slot && of(&c.loops, new.id) => {
                if of(&c.open, new.id) && !(new.facts.first && had) {
                    return i;
                }
                had = false;
            }
            Item::Clear(_) => {}
        }
    }
    queue.len()
}

impl Session {
    /// The loopers' step of [`Session::idle`]: layers that ended become undo
    /// steps, and every looper plays what the song says.
    pub fn looper_idle(&self) {
        let mut inner = self.lock_inner();
        self.tick_loops(&mut inner);
        if inner.loops.save_after && !inner.loops.is_owed() {
            self.save_after_loops(&mut inner);
        }
    }

    /// [`Session::looper_idle`] without the save that is owed. True when a
    /// step was made.
    pub(super) fn tick_loops(&self, inner: &mut Inner) -> bool {
        inner.find_loopers(self.id);
        if inner.loops.slots.is_empty() && !inner.loops.is_owed() {
            return false;
        }
        inner.poll_loops(self.id);
        let landed = self.land_loops(inner);
        self.keep_places(inner);
        inner.show_loops(self.id, None);
        inner.read_loops(self.id);
        // A looper that is gone and has nothing more to say; an Undo brings
        // the same one back.
        let owed: BTreeSet<_> = inner.loops.queue.iter().map(Item::slot).collect();
        let open: BTreeSet<_> = inner.loops.open.values().map(|o| o.slot).collect();
        inner
            .loops
            .slots
            .retain(|id, s| s.present || s.used || owed.contains(id) || open.contains(id));
        landed
    }

    /// Saved while a loop recorded or its file was not there yet: the song is
    /// saved again now that it has the loop, as after a recording.
    fn save_after_loops(&self, inner: &mut Inner) {
        let Some(path) = inner.path.clone() else {
            inner.loops.save_after = false;
            return;
        };
        if inner.history.in_transaction() {
            return;
        }
        match self.save_to(inner, &path) {
            Err(VizError::Busy { .. }) if plugins::is_busy() => {}
            Err(e) => {
                inner.loops.save_after = false;
                let line = format!("The loop could not be saved: {e}.");
                inner.news.problems.push(line);
            }
            Ok(()) => inner.loops.save_after = false,
        }
    }

    /// Makes undo steps of what is in line, as far as it can be. True when
    /// one was made.
    fn land_loops(&self, inner: &mut Inner) -> bool {
        if inner.loops.queue.is_empty() || !inner.takes_steps() {
            return false;
        }
        let mut changed = false;
        // The loops of which something has to go first.
        let mut waits: BTreeSet<(PluginInstanceId, usize)> = BTreeSet::new();
        let mut i = 0;
        while let Some(item) = inner.loops.queue.get(i) {
            let ready = match item {
                Item::Layer(l) if l.file.is_some() => !waits.contains(&(l.slot, index(l.id))),
                // A layer waits for those that ended before it, but not for
                // another loop's that could not be written.
                Item::Layer(l) if !inner.loops.is_bad(l) => break,
                Item::Layer(_) => false,
                Item::Clear(c) => {
                    let mut loops = BOTH.into_iter().filter(|id| of(&c.loops, *id));
                    !loops.any(|id| of(&c.open, id) || waits.contains(&(c.slot, index(id))))
                }
            };
            if !ready {
                waits.extend(item.loops());
                i += 1;
                continue;
            }
            match inner.loops.queue.remove(i) {
                Item::Layer(l) => self.land_layer(inner, l),
                Item::Clear(c) => {
                    let has =
                        |id| row_of(inner.doc(), c.slot, id).is_some_and(|r| !r.layers.is_empty());
                    if BOTH.into_iter().any(|id| of(&c.loops, id) && has(id)) {
                        let (slot, loops) = (c.slot, c.loops);
                        let cmd = Command::Looper(LooperCmd::Clear { slot, loops });
                        if let Err(e) = inner.history.execute(&cmd, &ViewFilter::default()) {
                            inner
                                .news
                                .problems
                                .push(format!("The loop could not be cleared ({e})."));
                        }
                    }
                }
            }
            changed = true;
        }
        if changed {
            inner.version += 1;
            inner.news.doc_changed = true;
            inner.news.media_changed = true;
            inner.reload_host(self.id);
        }
        changed
    }

    /// Adds a layer to the song. One that the song does not take keeps its
    /// file, as a recording does.
    fn land_layer(&self, inner: &mut Inner, l: Layer) {
        let Some((path, hash)) = l.file.clone() else {
            return;
        };
        let path = free_path(inner, self.id, path);
        let landed = add_layer(inner, &l, path.clone(), hash);
        let media = match landed {
            Ok(m) => Some(m),
            Err(why) => {
                let line = format!(
                    "{} could not be added to the song ({why}). Its file is kept.",
                    name(l.id)
                );
                inner.news.problems.push(line);
                inner.keep_recordings.insert(path);
                None
            }
        };
        inner.loops.peaks.landed(l.token, media);
        if let Some(s) = inner.loops.slots.get_mut(&l.slot) {
            s.store.landed(l.token, media);
            s.moved = s.used;
            // Not what it was shown, if the song did not take the layer.
            s.shown = None;
        }
    }

    /// Keeps in the song which loops are on after presses, without a step.
    fn keep_places(&self, inner: &mut Inner) {
        if !inner.takes_steps() {
            return;
        }
        for slot in inner.loops.slots.keys().copied().collect::<Vec<_>>() {
            let Some(s) = inner.loops.slots.get(&slot) else {
                continue;
            };
            if !s.moved || !s.present || inner.loops.queue.iter().any(|i| i.slot() == slot) {
                continue;
            }
            let Some(set) = set_of(inner.doc(), slot) else {
                continue;
            };
            let view = s.store.view();
            let mut all = true;
            let places = BOTH.map(|id| {
                let row = set.loops.get(index(id)).cloned().unwrap_or_default();
                let v = of(&view.loops, id);
                // The engine may not have the song's loop yet.
                // It keeps layers that the song took back.
                let same = v.shown == row.shown && (v.layers == 0) == row.layers.is_empty();
                all &= same;
                let (on, offset_beats) = if same {
                    (v.on, v.offset_beats)
                } else {
                    (row.on, row.offset_beats)
                };
                LoopPlace { on, offset_beats }
            });
            if !all {
                continue;
            }
            let before = inner.doc().clone();
            let kept = inner.history.capture_loops(slot, places);
            if let Some(s) = inner.loops.slots.get_mut(&slot) {
                s.moved = false;
            }
            if let Err(e) = kept {
                let line = format!("{}: {e}", slot_name(inner.doc(), slot));
                inner.news.problems.push(line);
            } else if *inner.doc() != before {
                inner.version += 1;
                inner.news.doc_changed = true;
            }
        }
    }

    /// Before an undo, a redo or an edit of a loop: waits for layers that
    /// ended a moment ago, so that they are undone, not what was before
    /// them. Holds no lock while it waits.
    pub(super) fn settle_loops(&self) -> Result<(), VizError> {
        let start = Instant::now();
        loop {
            {
                let mut inner = self.lock_inner();
                if inner.history.in_transaction() {
                    return Ok(());
                }
                // The layers are the composer's, as a gesture is.
                let acting = inner.history.acting();
                if acting {
                    inner.set_acting(false);
                }
                self.tick_loops(&mut inner);
                let waits = inner.waits_for_loops();
                let grouped = inner.history.in_group();
                if acting {
                    inner.sync_acting();
                }
                if !waits {
                    return Ok(());
                }
                if grouped {
                    return Err(recording_busy());
                }
            }
            if start.elapsed() >= WAIT {
                return Err(still_saving());
            }
            std::thread::sleep(LOOK);
        }
    }

    /// Refused when the song is to become `next` and a loop changes that
    /// records, or that has a layer which could not be written.
    pub(super) fn check_loops(&self, inner: &Inner, next: &Document) -> Result<(), VizError> {
        for (slot, s) in inner.loops.slots.iter().filter(|(_, s)| s.present) {
            for id in BOTH {
                let bad = inner
                    .loops
                    .in_line(*slot, id)
                    .any(|l| inner.loops.is_bad(l));
                let records = of(&s.records, id);
                if !bad && !records {
                    continue;
                }
                let layers = |d: &Document| row_of(d, *slot, id).map(|r| (r.layers, r.shown));
                if layers(inner.doc()) == layers(next) {
                    continue;
                }
                return Err(if records {
                    loop_records()
                } else {
                    not_saved(id)
                });
            }
        }
        Ok(())
    }

    /// A press on looper `slot`, made at `host_time_ns` (0: now). The engine
    /// is taken for it when it stands idle. A Clear is also a step in the
    /// song: at once, or as soon as the layers are there that it clears.
    pub fn looper_press(&self, slot: u64, press: Press, host_time_ns: u64) -> Result<(), VizError> {
        ffi_guard(|| {
            let slot = PluginInstanceId(slot);
            let mut inner = self.lock_inner();
            if inner.closed {
                return Err(crate::events::bad("this project was closed"));
            }
            if set_of(inner.doc(), slot).is_none() {
                return Err(not_a_looper());
            }
            inner.show_loops(self.id, None);
            let clears = match press {
                Press::Clear(id) => BOTH.map(|b| b == id),
                Press::ClearAll => [true; 2],
                _ => [false; 2],
            };
            if clears != [false; 2] {
                return self.clear_loops(&mut inner, slot, press, clears, host_time_ns);
            }
            let mut held = host::position(self.id).is_some();
            if let Press::Loop(id) = press {
                // It would record a new loop over the one that comes.
                if inner.is_reading(slot, id) {
                    return Err(VizError::Busy {
                        message: "The loop is still loading.".into(),
                    });
                }
                if !held {
                    let seq = inner
                        .selected_seq()
                        .ok_or_else(|| crate::events::bad("the song has no sequence"))?;
                    self.take_idle(&mut inner, seq)?;
                    held = host::position(self.id).is_some();
                    if !held {
                        return Err(VizError::Busy {
                            message: "Stop the other song first.".into(),
                        });
                    }
                }
                inner.has_room(slot)?;
                if let Some(s) = inner.loops.slots.get_mut(&slot) {
                    put(&mut s.full, id, false);
                }
            }
            if held {
                self.press_now(&mut inner, slot, press, host_time_ns)?;
            }
            Ok(())
        })
    }

    /// Hands a press to the looper's engine.
    fn press_now(
        &self,
        inner: &mut Inner,
        slot: PluginInstanceId,
        press: Press,
        host_time_ns: u64,
    ) -> Result<(), VizError> {
        let now = Instant::now();
        let s = inner
            .loops
            .slots
            .get_mut(&slot)
            .ok_or_else(|| VizError::Busy {
                message: "The looper is not ready yet.".into(),
            })?;
        // What records ends now, or in a moment.
        s.look(now);
        if !s.store.press(press, host_time_ns) {
            return Err(VizError::Busy {
                message: "The looper is not running.".into(),
            });
        }
        s.used = true;
        s.pressed = Some(now);
        Ok(())
    }

    /// Clear: silent at once, and in the song when what was played before it
    /// is there.
    fn clear_loops(
        &self,
        inner: &mut Inner,
        slot: PluginInstanceId,
        press: Press,
        loops: [bool; 2],
        host_time_ns: u64,
    ) -> Result<(), VizError> {
        inner.poll_loops(self.id);
        let now = Instant::now();
        let held = host::position(self.id).is_some();
        let records = |inner: &Inner, id| {
            let s = inner.loops.slots.get(&slot);
            s.is_some_and(|s| of(&s.records, id))
        };
        let open = BOTH.map(|id| {
            held && of(&loops, id) && (records(inner, id) || inner.is_coming(slot, id, now))
        });
        if held {
            self.press_now(inner, slot, press, host_time_ns)?;
        }
        inner.loops.queue.push(Item::Clear(Clear {
            slot,
            loops,
            since: now,
            open,
            emptied: [None; 2],
        }));
        self.land_loops(inner);
        inner.show_loops(self.id, None);
        Ok(())
    }

    /// Changes looper settings, shows fewer or more layers, or clears loops:
    /// one undo step, and part of the open edit if there is one (a level that
    /// is dragged).
    pub fn looper_edit(&self, cmd: LooperCmd) -> Result<DocSnapshot, VizError> {
        ffi_guard(|| {
            match &cmd {
                LooperCmd::Clear { slot, loops } => {
                    let press = match *loops {
                        [true, true] => Press::ClearAll,
                        [true, false] => Press::Clear(LoopId::One),
                        [false, true] => Press::Clear(LoopId::Two),
                        [false, false] => return self.lock_inner().snapshot(),
                    };
                    self.looper_press(slot.0, press, 0)?;
                    return self.lock_inner().snapshot();
                }
                LooperCmd::ShowLayers { .. } => {
                    self.settle_loops()?;
                    let inner = self.lock_inner();
                    let next =
                        core_model::command::apply(inner.doc(), &Command::Looper(cmd.clone()))?;
                    self.check_loops(&inner, &next.doc)?;
                }
                _ => {}
            }
            self.execute(Command::Looper(cmd))
        })
    }

    /// Tries again to write the layers whose files failed. True when there
    /// were any.
    pub fn looper_retry(&self) -> bool {
        let mut inner = self.lock_inner();
        let any = inner.loops.retry();
        inner.poll_loops(self.id);
        any
    }

    /// Looper `slot` as its panel shows it; `None` if it is no looper.
    pub fn looper_now(&self, slot: u64) -> Option<LooperNow> {
        let slot = PluginInstanceId(slot);
        let mut inner = self.lock_inner();
        inner.find_loopers(self.id);
        let set = set_of(inner.doc(), slot)?;
        let s = inner.loops.slots.get(&slot)?;
        let missing = set.loops.each_ref().map(|row| {
            let mut wanted = row.layers.iter().filter(|l| s.wants.contains(&l.media));
            wanted.any(|l| !inner.is_readable(l.media))
        });
        let mut view = s.store.view();
        // The store knows of no audio that it was not given yet, and its
        // engine has a loop only some blocks after it runs.
        let held = host::position(self.id).is_some();
        let cleared = s.shown.as_ref().map_or([false; 2], |s| s.cleared);
        for id in BOTH {
            let row = set.loops.get(index(id));
            let has = row.is_some_and(|r| !r.layers.is_empty()) && !of(&cleared, id);
            let v = of(&view.loops, id);
            let comes = held && v.layers == 0 && v.state == LoopState::Empty;
            let late = has && (inner.is_reading(slot, id) || (comes && !of(&missing, id)));
            let loading = of(&view.loading, id) || late;
            put(&mut view.loading, id, loading);
        }
        let file_error = BOTH.map(|id| {
            let mut open = inner.loops.open.values();
            open.find_map(|o| o.error.clone().filter(|_| o.slot == slot && o.id == id))
        });
        Some(LooperNow {
            view,
            full: s.full,
            missing,
            file_error,
            set,
        })
    }

    /// Before slots are removed: a looper among them that records ends as if
    /// it had been pressed, and what it recorded goes into the song first, so
    /// that an Undo of the removal brings the looper back with it.
    pub(super) fn finish_loops(&self, next: &Document) -> Result<(), VizError> {
        self.end_loops(&loopers(next))
    }

    /// The song closes: what its loopers recorded goes into it, as far as
    /// [`WAIT`] allows, and the save that is owed is made. What is not saved
    /// is kept for the next open's recovery offer, as a recording is.
    pub(super) fn close_loops(&self) {
        let named = |inner: &Inner| -> BTreeSet<String> {
            let paths = inner.doc().media().values().map(|m| m.path.clone());
            paths.filter(|p| is_loop_file(p)).collect()
        };
        let before = {
            let mut inner = self.lock_inner();
            if inner.loops.slots.is_empty() && !inner.loops.is_owed() {
                return;
            }
            inner.loops.retry();
            named(&inner)
        };
        let ended = self.end_loops(&[]).and_then(|()| self.settle_loops());
        let mut inner = self.lock_inner();
        inner.end_writer(self.id);
        if inner.loops.save_after && !inner.loops.is_owed() {
            self.save_after_loops(&mut inner);
        }
        // Those that came now, when no save took them.
        if inner.path.is_none() || inner.unsaved() {
            let late: Vec<String> = named(&inner).difference(&before).cloned().collect();
            inner.keep_recordings.extend(late);
        }
        let files: Vec<String> = inner.loops.files().cloned().collect();
        inner.keep_recordings.extend(files);
        if !inner.loops.open.is_empty() {
            // Which files are theirs only the writer knew.
            let known = inner.history.referenced_media_anywhere();
            let mut rest = files_in(&inner.root(self.id));
            rest.retain(|p| !known.contains_key(p));
            inner.keep_recordings.extend(rest);
        }
        if let Err(e) = ended {
            inner.news.problems.push(e.to_string());
        }
        inner.loops = Loops {
            closed: true,
            ..Loops::default()
        };
    }

    /// Ends what the loopers other than `there` record, and puts it into the
    /// song. Their engine lets go of them.
    fn end_loops(&self, there: &[PluginInstanceId]) -> Result<(), VizError> {
        let gone: Vec<PluginInstanceId> = {
            let mut inner = self.lock_inner();
            if inner.loops.slots.is_empty() {
                return Ok(());
            }
            inner.poll_loops(self.id);
            let now = Instant::now();
            let slots = inner.loops.slots.iter().filter(|(_, s)| s.present);
            let gone = slots.filter(|(id, _)| !there.contains(id));
            let owes = |(id, s): &(&PluginInstanceId, &Slot)| {
                let queued = inner.loops.queue.iter().any(|i| i.slot() == **id);
                let mut both = BOTH.into_iter();
                queued || both.any(|l| of(&s.records, l) || inner.is_coming(**id, l, now))
            };
            gone.filter(owes).map(|(id, _)| *id).collect()
        };
        if gone.is_empty() {
            return Ok(());
        }
        let start = Instant::now();
        let mut without = None;
        loop {
            {
                let mut inner = self.lock_inner();
                if inner.history.in_transaction() {
                    return Err(edit_open_busy());
                }
                if inner.history.in_group() {
                    return Err(recording_busy());
                }
                if inner.history.acting() {
                    return Err(loop_records());
                }
                // The engine lets go of an effect that the song does not
                // have.
                let doc = without.get_or_insert_with(|| {
                    let mut doc = inner.doc().clone();
                    for slot in &gone {
                        let slot = *slot;
                        let cmd = Command::Mixer(MixerCmd::RemoveInsert { slot });
                        if let Ok(r) = core_model::command::apply(&doc, &cmd) {
                            doc = r.doc;
                        }
                    }
                    let looped = inner.looped;
                    let _ = plugins::with(self.id, |p| host::reload(self.id, &doc, looped, p));
                    doc
                });
                let _ = plugins::with(self.id, |p| {
                    p.map(|p| {
                        host::service(self.id, doc, p);
                    })
                });
                host::reap_retired();
                for slot in &gone {
                    if let Some(s) = inner.loops.slots.get_mut(slot) {
                        s.used = true;
                        s.present = false;
                    }
                }
                inner.poll_loops(self.id);
                let used = |slot| inner.loops.slots.get(slot).is_some_and(|s| s.used);
                let over = !gone.iter().any(used);
                for slot in &gone {
                    if let Some(s) = inner.loops.slots.get_mut(slot) {
                        s.present = true;
                    }
                }
                let bad = inner.loops.queue.iter().find_map(|i| match i {
                    Item::Layer(l) if gone.contains(&l.slot) && inner.loops.is_bad(l) => Some(l.id),
                    _ => None,
                });
                // The song has its looper back, whatever becomes of the
                // removal.
                inner.reload_owed = true;
                if let Some(id) = bad {
                    return Err(not_saved(id));
                }
                if over {
                    self.land_loops(&mut inner);
                    if !inner.loops.queue.iter().any(|i| gone.contains(&i.slot())) {
                        return Ok(());
                    }
                }
            }
            if start.elapsed() >= WAIT {
                return Err(still_saving());
            }
            std::thread::sleep(LOOK);
        }
    }
}

impl Item {
    fn slot(&self) -> PluginInstanceId {
        match self {
            Item::Layer(l) => l.slot,
            Item::Clear(c) => c.slot,
        }
    }

    /// The loops it is about.
    fn loops(&self) -> Vec<(PluginInstanceId, usize)> {
        match self {
            Item::Layer(l) => vec![(l.slot, index(l.id))],
            Item::Clear(c) => {
                let loops = BOTH.into_iter().filter(|id| of(&c.loops, *id));
                loops.map(|id| (c.slot, index(id))).collect()
            }
        }
    }
}

impl Inner {
    /// Whether a layer that ended has yet to become a step, other than one
    /// that could not be written and what waits for that.
    fn waits_for_loops(&self) -> bool {
        let now = Instant::now();
        let mut bad = BTreeSet::new();
        for i in &self.loops.queue {
            let is_bad = match i {
                Item::Layer(l) => self.loops.is_bad(l),
                Item::Clear(_) => false,
            };
            if is_bad || i.loops().iter().any(|l| bad.contains(l)) {
                bad.extend(i.loops());
                continue;
            }
            return true;
        }
        let slots = self.loops.slots.iter().filter(|(_, s)| s.used);
        let mut loops = slots.flat_map(|(slot, s)| BOTH.map(|id| (*slot, s, id)));
        loops.any(|(slot, s, id)| !of(&s.records, id) && self.is_coming(slot, id, now))
    }

    /// Refused when what looper `slot` holds beside its engine, because it
    /// could not be written, leaves no room for another recording.
    fn has_room(&self, slot: PluginInstanceId) -> Result<(), VizError> {
        let open = self.loops.open.values().filter(|o| o.slot == slot);
        let kept: f64 = open.filter(|o| o.error.is_some()).map(Open::seconds).sum();
        if kept == 0.0 {
            return Ok(());
        }
        let set = set_of(self.doc(), slot);
        let media = self.doc().media();
        let song: f64 = set
            .iter()
            .flat_map(LoopSet::media)
            .filter_map(|m| media.get(&m))
            .map(|i| i.length_frames as f64 / f64::from(i.sample_rate.max(1)))
            .sum();
        if kept + song < LIMIT_SECONDS {
            return Ok(());
        }
        Err(VizError::Busy {
            message: "The looper is full: some of its loops could not be saved. Save the song to try again.".into(),
        })
    }
}

/// The path for a finished file: its own, or a free one when a version of
/// the song names that for other audio (whose file is gone).
fn free_path(inner: &Inner, id: u64, path: String) -> String {
    let named: BTreeSet<String> = inner.kept();
    if !named.contains(&path.to_lowercase()) {
        return path;
    }
    let root = inner.root(id);
    let stem = path.strip_suffix(".caf").unwrap_or(&path);
    // Nobody else puts files there: the song has one writer.
    for n in 2..10_000 {
        let new = format!("{stem} {n}.caf");
        let to = root.join(&new);
        if !named.contains(&new.to_lowercase())
            && std::fs::symlink_metadata(&to).is_err()
            && std::fs::rename(root.join(&path), &to).is_ok()
        {
            return new;
        }
    }
    path
}

/// Makes the undo step of a layer whose file is at `path`.
fn add_layer(
    inner: &mut Inner,
    l: &Layer,
    path: String,
    content_hash: String,
) -> Result<MediaId, VizError> {
    let doc = inner.history.doc();
    let row = row_of(doc, l.slot, l.id)
        .ok_or_else(|| crate::events::bad("the looper is no longer there"))?;
    if row.layers.is_empty() && !l.facts.first {
        return Err(crate::events::bad("the loop it was played on is gone"));
    }
    let slot = inner.loops.slots.get(&l.slot);
    let on = slot.is_none_or(|s| !s.used || of(&s.store.view().loops, l.id).on);
    let seq = l.seq.filter(|s| doc.sequence(*s).is_ok());
    let seq = seq
        .or_else(|| inner.selected_seq())
        .ok_or_else(|| crate::events::bad("the song has no sequence"))?;
    if l.facts.first && !row.layers.is_empty() {
        // The engine could not play the song's loop, and another was
        // recorded in its place.
        let mut loops = [false; 2];
        put(&mut loops, l.id, true);
        let clear = LooperCmd::Clear {
            slot: l.slot,
            loops,
        };
        let filter = ViewFilter::default();
        inner.history.execute(&Command::Looper(clear), &filter)?;
    }
    let (_, stem) = core_model::document::MediaItem::file_parts(&path);
    let media = NewMedia {
        path,
        sample_rate: l.rate.round() as u32,
        channels: 2,
        length_frames: l.frames,
        content_hash,
        name: stem,
    };
    let f = &l.facts;
    let row = NewLoop {
        unit: match f.spec.unit {
            Unit::Bars => LoopUnit::Bars,
            Unit::Beats => LoopUnit::Beats,
            Unit::Free => LoopUnit::Free,
        },
        count: f.spec.count,
        beats: f.beats,
        frames_exact: f.frames_exact,
        rate: l.rate,
        bpm: f.bpm,
        beats_per_bar: f.beats_per_bar,
        offset_beats: f.offset_beats,
        on,
        speed: f.speed,
        reversed: f.reversed,
    };
    let cmd = Command::Looper(LooperCmd::AddLayer {
        slot: l.slot,
        seq,
        loop_: index(l.id) as u8,
        media,
        row,
    });
    let r = inner.history.execute(&cmd, &ViewFilter::default())?;
    let media = r.created.iter().find_map(|id| match id {
        AnyId::Media(m) => Some(*m),
        _ => None,
    });
    media.ok_or_else(|| crate::events::bad("no media item was made"))
}
