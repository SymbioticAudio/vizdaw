//! The loopers of a session (looper design, "How it is built"): what a
//! looper recorded goes into files and into the song, and every looper plays
//! what the song says.
//!
//! **A layer's way.** The looper's store gives its chunks while it is played;
//! they go to the song's [`LoopWriter`], and a second hold on them stays here
//! until the song has the layer. When it has ended and its file is there, it
//! becomes one undo step ([`LooperCmd::AddLayer`]), in the order in which
//! the layers ended. So the song never names a file that is not finished.
//! Like a recorded pass, a layer waits while an edit is open, and also while
//! a recording pass or Co-Producer would take it into its step.
//!
//! **A Clear** is heard at once. In the song it stands in the same line as the
//! layers: those that ended before it go in first, so that one Undo brings
//! back all of the loop. It does not wait for one that cannot be written: its
//! audio is laid aside ([`Aside`]) and comes back with that Undo.
//!
//! **Without blocks** (a bypass, a device that stands still, another song's
//! engine) a looper hands out nothing. [`Inner::poll_loops`] then has the
//! store end what was recorded; nothing else does. Whether a layer may still
//! come only the store knows ([`LoopStore::may_come`]): time says nothing.
//!
//! **The document is the truth.** After every step, undo and redo
//! ([`Inner::reload_host`]) each looper is shown its slot's loops. Their
//! files are read one at a time on a thread.
//!
//! A song without a looper pays one comparison of pointers per idle.

use super::looper_row::{LayerPeaks, Peaks, of_file, whole_frames};
use super::{
    Inner, Session, VizError, edit_open_busy, ffi_guard, host, plugins, recording_busy, slot_name,
};
use crate::loop_to_track::loop_name as name;
use crate::media::OfflineReasonRow;
use crate::snapshot::DocSnapshot;
use core_dsp::looper::{
    Chunk, LayerFacts, LoopId, LoopSource, LoopState, LoopView, Press, SharedChunk, Unit,
};
use core_host::builtin::looper::{LayerSound, LoopStore, LooperView, StoreEvent};
use core_media::MediaError;
use core_media::loops::{LOOPS_DIR, LoopWriter, LoopWritten, read_layer};
use core_model::command::looper::{LooperCmd, NewLoop};
use core_model::command::{Command, NewMedia};
use core_model::document::Document;
use core_model::ids::{AnyId, MediaId, PluginInstanceId, SeqId};
use core_model::looper::{LOOPER_SECONDS, LoopPlace, LoopRow, LoopSet, LoopUnit, is_looper};
use core_model::selection::ViewFilter;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

/// How long an undo, a removal or a close waits for a layer's file: as long
/// as for a recording's.
pub(super) const WAIT: Duration = crate::record::FINISH_WAIT;
/// How often it looks meanwhile.
const LOOK: Duration = Duration::from_millis(5);
/// The longest that a plain edit by hand waits for a loop's step. A layer is
/// handed out half a second after its end.
const EDIT_WAIT: Duration = Duration::from_millis(600);
/// No block came for this long: the device stands still, and what has to wait
/// for a layer no longer waits for blocks. For a bypassed looper it does not
/// even begin to.
const STILL: Duration = Duration::from_millis(250);
/// After such a gap a looper's engine ends its recordings by itself.
const GAP: Duration = Duration::from_millis(1_100);
/// How long after a writer could not start the next try is.
const AGAIN: Duration = Duration::from_secs(1);

pub(super) const BOTH: [LoopId; 2] = [LoopId::One, LoopId::Two];

fn not_ready() -> VizError {
    VizError::Busy {
        message: "The looper is not ready yet.".into(),
    }
}

/// The engine gets a song only when its last plug-in has loaded or failed.
fn plug_ins_load() -> VizError {
    VizError::Busy {
        message: "The song's plug-ins are still loading.".into(),
    }
}

/// "The loop is still being saved."
fn still_saving() -> VizError {
    VizError::Busy {
        message: "The loop is still being saved.".into(),
    }
}

/// "The loop is still loading."
fn still_loading() -> VizError {
    VizError::Busy {
        message: "The loop is still loading.".into(),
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

pub(super) fn not_a_looper() -> VizError {
    crate::events::bad("that plug-in is not a looper")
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
    /// By token: the layers that are not in the song yet.
    open: BTreeMap<u32, Open>,
    /// What the song has yet to take, in order.
    queue: Vec<Item>,
    /// The oldest first.
    aside: Vec<Aside>,
    reader: Reader,
    pub peaks: Peaks,
    /// The song closed: nothing is looked for any more.
    closed: bool,
    /// The step of a loop's that the app was last told is to come.
    told_step: Option<&'static str>,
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
    /// What it was last shown.
    shown: Option<Shown>,
    /// The layers whose audio it asked for and did not get.
    wants: BTreeSet<MediaId>,
    /// The sequence in which each loop was started last.
    made_in: [Option<SeqId>; 2],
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

/// A layer that is not in the song yet: its audio.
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
    /// How often it was given to a writer anew after that had dropped it.
    turn: u32,
    /// Its file, once that is whole: its path in the song folder, its hash.
    file: Option<(String, String)>,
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
#[derive(Clone)]
struct Layer {
    slot: PluginInstanceId,
    token: u32,
    id: LoopId,
    frames: u64,
    rate: f64,
    facts: LayerFacts,
    /// The sequence it was made in.
    seq: Option<SeqId>,
}

/// Layers that were cleared before they could be written.
struct Aside {
    /// The song's step ([`History::present_serial`]) before the Clear: when
    /// Undo is back at it, they are in line again.
    ///
    /// [`History::present_serial`]: core_model::history::History::present_serial
    before: u64,
    layers: Vec<(Layer, Open)>,
}

/// Loops that were cleared.
struct Clear {
    slot: PluginInstanceId,
    loops: [bool; 2],
    /// Whether layers that ended before it may still come.
    open: [bool; 2],
}

/// A file that was read: its audio and its shape.
type ReadLayer = Result<(LayerSound, LayerPeaks), MediaError>;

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

    /// The writer's number for it; `token` is the store's.
    fn key(&self, token: u32) -> u64 {
        u64::from(self.turn) << 32 | u64::from(token)
    }

    /// It is to be written from its start.
    fn restart(&mut self) {
        (self.sent, self.ended) = (0, false);
        (self.file, self.error) = (None, None);
    }
}

impl Aside {
    fn seconds(&self) -> f64 {
        self.layers.iter().map(|(_, o)| o.seconds()).sum()
    }
}

impl Slot {
    fn new(store: Arc<LoopStore>) -> Slot {
        Slot {
            store,
            present: true,
            shown: None,
            wants: BTreeSet::new(),
            made_in: [None; 2],
            moved: false,
            full: [false; 2],
        }
    }

    /// Whether loop `id` recorded in the last block.
    fn records(&self, id: LoopId) -> bool {
        let state = of(&self.store.view().loops, id).state;
        matches!(
            state,
            LoopState::Recording | LoopState::Finishing | LoopState::Overdubbing
        )
    }

    /// Whether anything it recorded or records is still to come.
    fn owes(&self) -> bool {
        BOTH.into_iter().any(|id| self.store.may_come(id))
    }
}

impl Loops {
    /// Whether looper `slot` has a store, which an engine may play.
    pub(super) fn has(&self, slot: PluginInstanceId) -> bool {
        self.slots.contains_key(&slot)
    }

    /// Whether loop `id` of looper `slot` recorded in the last block.
    pub(super) fn records(&self, slot: PluginInstanceId, id: LoopId) -> bool {
        self.slots.get(&slot).is_some_and(|s| s.records(id))
    }

    /// Whether any loop of the song recorded in the last block.
    pub(super) fn any_records(&self) -> bool {
        let mut there = self.slots.values().filter(|s| s.present);
        there.any(|s| BOTH.into_iter().any(|id| s.records(id)))
    }

    /// Why the song does not have all of loop `id` of looper `slot` yet.
    pub(super) fn not_whole(&self, slot: PluginInstanceId, id: LoopId) -> Option<VizError> {
        if self.records(slot, id) {
            return Some(loop_records());
        }
        let mut bad = self.in_line(slot, id).map(|l| self.is_bad(l)).peekable();
        bad.peek()?;
        Some(if bad.any(|b| b) {
            not_saved(id)
        } else {
            still_saving()
        })
    }

    /// The layers of a loop that are in line.
    fn in_line(&self, slot: PluginInstanceId, id: LoopId) -> impl Iterator<Item = &Layer> {
        self.queue.iter().filter_map(move |i| match i {
            Item::Layer(l) if l.slot == slot && l.id == id => Some(l),
            _ => None,
        })
    }

    /// Whether a layer in line has its file.
    fn is_written(&self, l: &Layer) -> bool {
        self.open.get(&l.token).is_some_and(|o| o.file.is_some())
    }

    /// Whether a layer in line could not be written.
    fn is_bad(&self, l: &Layer) -> bool {
        self.open.get(&l.token).is_some_and(|o| o.error.is_some())
    }

    /// How many chunks of audio a looper holds. For tests.
    #[cfg(feature = "test-hooks")]
    pub fn chunks(&self, slot: PluginInstanceId) -> Option<usize> {
        self.slots.get(&slot).map(|s| s.store.sound_chunks())
    }

    /// What the engine of a looper has. For tests.
    #[cfg(feature = "test-hooks")]
    pub fn engine(&self, slot: PluginInstanceId) -> Option<LooperView> {
        self.slots.get(&slot).map(|s| s.store.view())
    }

    /// Whether any layer could not be written.
    pub fn has_bad(&self) -> bool {
        self.open.values().any(|o| o.error.is_some())
    }

    /// Whether anything recorded is not in the song yet, or still records.
    pub fn is_owed(&self) -> bool {
        !self.queue.is_empty() || !self.open.is_empty() || self.slots.values().any(Slot::owes)
    }

    /// The finished files that no version of the song names yet.
    pub fn files(&self) -> impl Iterator<Item = &String> {
        let aside = self.aside.iter().flat_map(|a| &a.layers);
        let open = self.open.values().chain(aside.map(|(_, o)| o));
        open.filter_map(|o| o.file.as_ref().map(|(path, _)| path))
    }

    /// Whether files of the writer's may be there that [`Loops::files`] does
    /// not know.
    pub fn is_writing(&self) -> bool {
        self.open.values().any(|o| o.file.is_none())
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
        for (token, o) in self.open.iter_mut().filter(|(_, o)| o.file.is_none()) {
            let layer = o.key(*token);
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

    /// Takes the files that the writer for the folder `root` finished.
    /// Returns what to tell the user.
    fn take_files(&mut self, root: &Path, written: Vec<LoopWritten>) -> Vec<String> {
        let mut problems = Vec::new();
        let cleared = self.cleared();
        for w in written {
            let mut open = self.open.iter_mut();
            let Some((_, o)) = open.find(|(token, o)| o.key(**token) == w.layer) else {
                continue;
            };
            match w.result {
                Ok(file) => {
                    o.file = Some((relative(root, &file.path), file.hash));
                    o.error = None;
                }
                Err(e) => {
                    // Not for one that a Clear is about to take along.
                    let line = o.fail(&e.to_string(), !cleared.contains(&w.layer));
                    problems.extend(line);
                }
            }
        }
        problems
    }

    /// The layers that a Clear waits for: those in line before it, and those
    /// that have not ended.
    fn cleared(&self) -> Vec<u64> {
        let goes = |(token, o): &(&u32, &Open)| {
            let is_it = |i: &&Item| matches!(i, Item::Layer(l) if l.token == **token);
            let mut later = self.queue.iter().rev().take_while(|i| !is_it(i));
            let meant = (o.slot, index(o.id));
            later.any(|i| matches!(i, Item::Clear(_)) && i.loops().contains(&meant))
        };
        let open = self.open.iter().filter(goes);
        open.map(|(token, o)| o.key(*token)).collect()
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
                writer.retry(o.key(*token));
            }
        }
        if any {
            self.failed_at = None;
        }
        any
    }

    /// The user asks for a save: what fails again is told again.
    pub fn tell_again(&mut self) {
        self.open.values_mut().for_each(|o| o.told = false);
    }

    /// Lays the layers in line before place `i` aside that a Clear of `loops`
    /// takes with it. `before` is the step an Undo of it goes back to; `None`
    /// if it makes none, and they are gone. Returns what to tell the user of
    /// those.
    fn lay_aside(
        &mut self,
        i: usize,
        loops: &[(PluginInstanceId, usize)],
        before: Option<u64>,
    ) -> Vec<String> {
        let mut layers = Vec::new();
        let mut place = 0;
        self.queue.retain(|item| {
            place += 1;
            let goes = |l: &Layer| place <= i && loops.contains(&(l.slot, index(l.id)));
            match item {
                Item::Layer(l) if goes(l) => {
                    layers.push(l.clone());
                    false
                }
                _ => true,
            }
        });
        let mut aside = Vec::new();
        for l in layers {
            self.peaks.landed(l.token, None);
            if let Some(s) = self.slots.get_mut(&l.slot) {
                s.store.landed(l.token, None);
                s.shown = None;
            }
            let Some(o) = self.open.remove(&l.token) else {
                continue;
            };
            if let (Some((_, writer)), None) = (&self.writer, &o.file) {
                writer.drop_layer(o.key(l.token));
            }
            aside.push((l, o));
        }
        let mut gone = Vec::new();
        match before {
            Some(before) if !aside.is_empty() => {
                let layers = aside;
                self.aside.push(Aside { before, layers });
            }
            Some(_) => {}
            None => {
                let mut lost = BOTH.to_vec();
                lost.retain(|id| aside.iter().any(|(l, _)| l.id == *id));
                gone.extend(lost.into_iter().map(|id| {
                    format!(
                        "{} was cleared before it could be saved. Undo cannot bring it back.",
                        name(id)
                    )
                }));
            }
        }
        // No more than a looper holds, but always the newest: a loop that
        // filled the memory is a little longer than that.
        while self.aside.len() > 1
            && self.aside.iter().map(Aside::seconds).sum::<f64>() > LOOPER_SECONDS
        {
            self.aside.remove(0);
        }
        gone
    }

    /// Puts back in line what was laid aside after step `now`.
    fn bring_back(&mut self, now: u64) {
        let mut place = 0;
        while let Some(i) = self.aside.iter().position(|a| a.before == now) {
            for (l, mut o) in self.aside.remove(i).layers {
                let whole = whole_frames(l.facts.frames_exact, l.facts.speed);
                let chunks = o.chunks.clone();
                self.peaks.layer(l.token, chunks, l.frames, whole);
                if o.file.is_none() {
                    o.turn += 1;
                    o.restart();
                }
                self.open.insert(l.token, o);
                self.queue.insert(place, Item::Layer(l));
                place += 1;
            }
        }
    }
}

impl Open {
    /// The file failed. What to tell the user, once, if it is to be `told`.
    fn fail(&mut self, why: &str, told: bool) -> Option<String> {
        self.error = Some(why.to_string());
        let why = bare(why);
        (told && !std::mem::replace(&mut self.told, true)).then(|| {
            format!(
                "{} could not be saved ({why}). It is kept in memory; save the song to try again.",
                name(self.id)
            )
        })
    }
}

/// A reason as a part of another sentence.
fn bare(why: &str) -> &str {
    why.trim_end_matches('.')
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

pub(super) fn row_of(doc: &Document, slot: PluginInstanceId, id: LoopId) -> Option<LoopRow> {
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

    /// Takes what the loopers and the writer have to say, and gives the
    /// writer its work. Where blocks stand still, what was recorded ends: at
    /// once if it is `asked` for, else after [`GAP`].
    fn poll_loops(&mut self, id: u64, asked: bool) {
        let owes = self.loops.slots.values().any(Slot::owes);
        let loaded = owes.then(|| host::position(id)).flatten().map(|p| p.0);
        for slot in self.loops.slots.keys().copied().collect::<Vec<_>>() {
            self.poll_looper(slot, loaded, asked);
        }
        self.write_loops(id, Instant::now());
    }

    fn poll_looper(&mut self, slot: PluginInstanceId, loaded: Option<SeqId>, asked: bool) {
        let bypassed = (self.history.doc().plugin_slot(slot)).is_some_and(|p| p.bypass);
        let loops = &mut self.loops;
        let Some(s) = loops.slots.get_mut(&slot) else {
            return;
        };
        let gap = match (asked, bypassed) {
            (true, true) => Duration::ZERO,
            // Nor does what is asked for cut a take short that may go on.
            (true, false) if !BOTH.into_iter().any(|id| s.records(id)) => STILL,
            _ => GAP,
        };
        if s.owes() {
            // Asked each time: it is measured from one to the next.
            let still = s.store.still_for() >= gap;
            // Its engine is gone, or another song's.
            if still || loaded.is_none() || !s.present {
                s.store.finish();
            }
        }
        if s.store.was_limited() {
            core_fsafe::app_log::write_always(format_args!(
                "looper: the input comes in over 1 second late; the loop is placed for 1 second"
            ));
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
                    let open = loops.open.entry(token);
                    let open = open.or_insert_with(|| Open::new(slot, id, rate));
                    open.frames = Some(frames);
                    if open.chunks.is_empty() {
                        // All of it was silent.
                        open.chunks.push((0, Chunk::silent()));
                    }
                    let chunks = open.chunks.clone();
                    let whole = whole_frames(facts.frames_exact, facts.speed);
                    loops.peaks.layer(token, chunks, frames, whole);
                    let layer = Layer {
                        slot,
                        token,
                        id,
                        frames,
                        rate,
                        facts,
                        seq: of(&s.made_in, id).or(loaded),
                    };
                    let place = place(&loops.queue, &layer);
                    loops.queue.insert(place, Item::Layer(layer));
                }
                StoreEvent::LayerDropped { token } => {
                    let open = loops.open.remove(&token);
                    if let (Some((_, writer)), Some(o)) = (&loops.writer, open) {
                        writer.drop_layer(o.key(token));
                    }
                }
                StoreEvent::Full(id) => put(&mut s.full, id, true),
                StoreEvent::OnChanged(_) => s.moved = true,
            }
        }
        for i in &mut loops.queue {
            if let Item::Clear(c) = i
                && c.slot == slot
            {
                for (open, id) in c.open.iter_mut().zip(BOTH) {
                    *open &= s.store.is_due(id);
                }
            }
        }
    }

    /// Keeps the writer at work in the song's folder.
    fn write_loops(&mut self, id: u64, now: Instant) {
        let root = self.root(id);
        let loops = &mut self.loops;
        let here = loops.writer.as_ref().is_some_and(|(r, _)| *r == root);
        if here {
            let written = loops.writer.as_ref().map(|(_, w)| w.finished());
            let problems = loops.take_files(&root, written.unwrap_or_default());
            self.news.problems.extend(problems);
        } else if loops.writer.is_some() && !loops.is_writing() {
            loops.writer = None;
        }
        if !self.loops.is_writing() || !self.loops.may_write() {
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
                    let cleared = self.loops.cleared();
                    let open = self.loops.open.iter_mut();
                    for (token, o) in open.filter(|(_, o)| o.file.is_none()) {
                        let stays = !cleared.contains(&o.key(*token));
                        lines.extend(o.fail(&e.to_string(), stays));
                    }
                    self.news.problems.extend(lines);
                    return;
                }
            }
        }
        self.loops.feed();
    }

    /// The song went to another folder: so do the layers without a finished
    /// file, and those whose file did not come along, from their start.
    pub(super) fn move_loops(&mut self, id: u64) {
        let root = self.root(id);
        for o in self.loops.open.values_mut() {
            if (o.file.as_ref()).is_some_and(|(path, _)| !root.join(path).is_file()) {
                o.turn += 1;
                o.restart();
            }
        }
        self.loops.failed_at = None;
        self.write_loops(id, Instant::now());
    }

    /// Every looper is shown its loops, if they changed. `playing` is the
    /// sequence about to play; else it is the one that is loaded.
    pub(super) fn show_loops(&mut self, id: u64, playing: Option<SeqId>) {
        self.find_loopers(id);
        self.show_with(id, playing, None);
    }

    /// The same with the audio of a layer that was read.
    fn show_with(&mut self, id: u64, playing: Option<SeqId>, read: Option<(MediaId, LayerSound)>) {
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
                Some((here, sound)) if *here == m => Some(sound.clone()),
                _ => {
                    wants.borrow_mut().insert(m);
                    None
                }
            };
            s.store.show(&shown.loops(), &audio);
            s.wants = wants.into_inner();
            s.shown = Some(shown);
        }
    }

    /// What could not be read may be again: its file is looked at anew.
    pub(super) fn forget_bad_loops(&mut self) {
        self.loops.reader.bad.clear();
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
                Ok((sound, peaks)) => {
                    self.loops.peaks.read(m, peaks);
                    self.show_with(id, None, Some((m, sound)));
                }
                Err(why) => {
                    if let Some(i) = self.history.doc().media().get(&m) {
                        let key = (i.path.clone(), i.content_hash.clone());
                        self.loops.reader.bad.insert(m, key);
                        let line = format!("{} could not be read ({}).", i.name, bare(&why));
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
        let converts = |s: &Slot| BOTH.iter().any(|id| s.store.converts(*id));
        if slots.clone().any(converts) {
            return;
        }
        let Some(item) = self.doc().media().get(&next) else {
            return;
        };
        let path = self.root(id).join(&item.path);
        let sets = loopers(self.doc()).into_iter();
        let mut rows = sets
            .filter_map(|s| set_of(self.doc(), s))
            .flat_map(|s| s.loops);
        // The file may have another rate than its loop.
        let whole = rows.find_map(|r| {
            let l = r.layers.iter().find(|l| l.media == next)?;
            let rate = f64::from(item.sample_rate) / r.rate;
            Some(whole_frames(r.frames_exact * rate, l.speed))
        });
        let whole = whole.unwrap_or(0);
        let (to, from) = channel();
        let thread = std::thread::Builder::new().name("vizdaw-loop-read".into());
        let read = move || {
            let read = read_layer(&path).map(|pcm| {
                let peaks = of_file(&pcm.left, &pcm.right, whole);
                (LayerSound::new(&pcm), peaks)
            });
            let _ = to.send(read);
        };
        if thread.spawn(read).is_ok() {
            self.loops.reader.now = Some((next, from));
        }
    }
}

impl Shown {
    /// What the looper is to play: the song's loops, without those whose
    /// Clear is still to come.
    fn loops(&self) -> Cow<'_, LoopSet> {
        match self.set.as_deref() {
            Some(x) if self.with_song == x.with_song && self.cleared == [false; 2] => {
                Cow::Borrowed(x)
            }
            x => {
                let mut x = x.cloned().unwrap_or_else(|| LoopSet::new(SeqId(0)));
                x.with_song = self.with_song;
                for (row, _) in x.loops.iter_mut().zip(self.cleared).filter(|(_, c)| *c) {
                    *row = row.cleared();
                }
                Cow::Owned(x)
            }
        }
    }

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
            turn: 0,
            file: None,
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
        for (token, o) in self.open.iter_mut().filter(|(_, o)| o.file.is_none()) {
            if let Some((_, old)) = &old {
                old.drop_layer(o.key(*token));
            }
            o.restart();
        }
        self.failed_at = None;
    }
}

/// Where a layer belongs in the line: before a Clear that it ended before.
/// Nothing is recorded anew while that is open ([`Session::looper_press`]).
fn place(queue: &[Item], new: &Layer) -> usize {
    let after = |i: &Item| match i {
        Item::Clear(c) => c.slot == new.slot && of(&c.open, new.id),
        Item::Layer(_) => false,
    };
    queue.iter().position(after).unwrap_or(queue.len())
}

impl Session {
    /// The loopers' step of [`Session::idle`]: layers that ended become undo
    /// steps, and every looper plays what the song says.
    pub fn looper_idle(&self) {
        let mut inner = self.lock_inner();
        self.tick_loops(&mut inner, false);
        if inner.loops.save_after && !inner.loops.is_owed() {
            self.save_after_loops(&mut inner);
        }
    }

    /// The loopers' step before something that must have all they recorded.
    pub(super) fn land_owed_loops(&self, inner: &mut Inner) -> bool {
        self.tick_loops(inner, true)
    }

    /// [`Session::looper_idle`] without the save that is owed; `asked`: see
    /// [`Inner::poll_loops`]. True when a step was made.
    pub(super) fn tick_loops(&self, inner: &mut Inner, asked: bool) -> bool {
        inner.find_loopers(self.id);
        if inner.loops.slots.is_empty() && !inner.loops.is_owed() {
            return false;
        }
        inner.poll_loops(self.id, asked);
        if inner.takes_steps() {
            let now = inner.history.present_serial();
            inner.loops.bring_back(now);
        }
        let landed = self.land_loops(inner);
        // The menu names it before it is a step.
        let owed = inner.owed_step();
        if std::mem::replace(&mut inner.loops.told_step, owed) != owed {
            inner.news.doc_changed = true;
        }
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
            .retain(|id, s| s.present || s.owes() || owed.contains(id) || open.contains(id));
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
        // The loops of which something has to go first: anything, or a Clear.
        let mut waits: BTreeSet<(PluginInstanceId, usize)> = BTreeSet::new();
        let mut clears = waits.clone();
        let mut i = 0;
        while let Some(item) = inner.loops.queue.get(i) {
            let ready = match item {
                Item::Layer(l) if inner.loops.is_written(l) => {
                    !waits.contains(&(l.slot, index(l.id)))
                }
                // A layer waits for those that ended before it, but not for
                // another loop's that could not be written.
                Item::Layer(l) if !inner.loops.is_bad(l) => break,
                Item::Layer(_) => false,
                Item::Clear(c) => {
                    let mut loops = BOTH.into_iter().filter(|id| of(&c.loops, *id));
                    !loops.any(|id| of(&c.open, id) || clears.contains(&(c.slot, index(id))))
                }
            };
            if !ready {
                let loops = item.loops();
                if let Item::Clear(_) = item {
                    clears.extend(&loops);
                }
                waits.extend(loops);
                i += 1;
                continue;
            }
            match inner.loops.queue.remove(i) {
                Item::Layer(l) => self.land_layer(inner, l),
                item @ Item::Clear(_) => {
                    let n = inner.loops.queue.len();
                    self.land_clear(inner, i, &item);
                    // As many less before this place.
                    i -= n - inner.loops.queue.len();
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

    /// Clears loops in the song. What is still in line of them before place
    /// `i` could not be written.
    fn land_clear(&self, inner: &mut Inner, i: usize, item: &Item) {
        let Item::Clear(c) = item else {
            return;
        };
        let (slot, loops) = (c.slot, c.loops);
        let has = |id| row_of(inner.doc(), slot, id).is_some_and(|r| !r.layers.is_empty());
        let mut before = None;
        if BOTH.into_iter().any(|id| of(&loops, id) && has(id)) {
            before = Some(inner.history.present_serial());
            let cmd = Command::Looper(LooperCmd::Clear { slot, loops });
            if let Err(e) = inner.history.execute(&cmd, &ViewFilter::default()) {
                let line = format!("The loop could not be cleared ({e}).");
                inner.news.problems.push(line);
            }
        }
        let gone = inner.loops.lay_aside(i, &item.loops(), before);
        inner.news.problems.extend(gone);
    }

    /// Adds a layer to the song. One that the song does not take keeps its
    /// file, as a recording does.
    fn land_layer(&self, inner: &mut Inner, l: Layer) {
        let open = inner.loops.open.remove(&l.token);
        let Some((path, hash)) = open.and_then(|o| o.file) else {
            return;
        };
        let path = free_path(inner, self.id, path);
        let landed = add_layer(inner, &l, path.clone(), hash);
        let media = match landed {
            Ok(m) => Some(m),
            Err(why) => {
                let line = format!(
                    "{} could not be added to the song ({}). Its file is kept.",
                    name(l.id),
                    bare(&why.to_string())
                );
                inner.news.problems.push(line);
                inner.keep_recordings.insert(path);
                None
            }
        };
        inner.loops.peaks.landed(l.token, media);
        if let Some(s) = inner.loops.slots.get_mut(&l.slot) {
            s.store.landed(l.token, media);
            s.moved = true;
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
    pub(super) fn settle_loops(&self, until: Instant) -> Result<(), VizError> {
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
                self.land_owed_loops(&mut inner);
                let waits = inner.waits_for_loops(|_| true);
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
            if Instant::now() >= until {
                return Err(still_saving());
            }
            std::thread::sleep(LOOK);
        }
    }

    /// Before a plain edit by hand makes its step: a layer or a Clear of a
    /// moment ago makes its own first, so that the next Undo takes back the
    /// edit. After [`EDIT_WAIT`] the edit goes on without that; inside an open
    /// edit, and in a recording, it does not wait at all.
    pub(super) fn settle_before_edit(&self) {
        if self.lock_inner().waits_for_loops(|_| true) {
            let _ = self.settle_loops(Instant::now() + EDIT_WAIT);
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
                let records = s.records(id);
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
                    return Err(still_loading());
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
                inner = self.until_ready(inner, slot, id)?;
                inner.has_room(slot)?;
                let loaded = host::position(self.id).map(|p| p.0);
                if let Some(s) = inner.loops.slots.get_mut(&slot) {
                    put(&mut s.full, id, false);
                    // Not the press that ends it.
                    if !s.records(id) && !s.store.is_due(id) {
                        put(&mut s.made_in, id, loaded);
                    }
                }
            }
            if held {
                self.press_now(&mut inner, slot, press, host_time_ns)?;
            }
            Ok(())
        })
    }

    /// Waits the few blocks until the engine has given all it had of a loop
    /// that was just cleared, so that what is recorded now is known from
    /// that, and until it has what the song said last: after two quick Undos
    /// the press would be an overdub on a loop that is gone, and one on a
    /// loop that gets ready does nothing. Nor does one before the first block
    /// after the engine was another song's, or the device was opened again.
    /// While plug-ins load, that block can be long in coming: the press is
    /// refused at once.
    fn until_ready<'a>(
        &'a self,
        mut inner: std::sync::MutexGuard<'a, Inner>,
        slot: PluginInstanceId,
        id: LoopId,
    ) -> Result<std::sync::MutexGuard<'a, Inner>, VizError> {
        // A restart may still be to come, after which the effect that runs
        // now takes no press.
        self.pump_before_press(&mut inner);
        let start = Instant::now();
        loop {
            let open = |i: &Item| match i {
                Item::Clear(c) => c.slot == slot && of(&c.open, id),
                Item::Layer(_) => false,
            };
            let clears = inner.loops.queue.iter().any(open);
            let slots = &inner.loops.slots;
            // In a bypass, where no block comes, the press does nothing anyway.
            let bypassed = (inner.doc().plugin_slot(slot)).is_some_and(|p| p.bypass);
            let begins = !bypassed && !slots.get(&slot).is_some_and(|s| s.store.has_begun());
            let behind = |s: &Slot| {
                let takes = s.store.is_behind(id) || of(&s.store.view().loading, id);
                let runs = s.store.still_for() < STILL;
                (s.store.converts(id) || takes && runs) && !s.records(id)
            };
            let behind = slots.get(&slot).is_some_and(behind);
            if !clears && !begins && !behind {
                return Ok(inner);
            }
            let load = plugins::with(self.id, |p| p.is_some_and(|p| p.pending() > 0));
            if begins && load == Ok(true) {
                return Err(plug_ins_load());
            }
            if start.elapsed() >= 2 * STILL {
                return Err(match (clears, begins) {
                    (true, _) => still_saving(),
                    (_, true) => not_ready(),
                    _ => still_loading(),
                });
            }
            if begins {
                // After a change of rate the effect starts with this.
                self.pump_before_press(&mut inner);
            }
            drop(inner);
            std::thread::sleep(LOOK);
            inner = self.lock_inner();
            inner.poll_loops(self.id, true);
        }
    }

    /// [`Session::pump`], outside of `idle`, which tells the change later.
    fn pump_before_press(&self, inner: &mut Inner) {
        if self.pump(inner) {
            inner.news.doc_changed = true;
        }
    }

    /// Hands a press to the looper's engine.
    pub(super) fn press_now(
        &self,
        inner: &mut Inner,
        slot: PluginInstanceId,
        press: Press,
        host_time_ns: u64,
    ) -> Result<(), VizError> {
        let source = match press {
            Press::Loop(_) => inner.loop_source(self.id, slot),
            _ => LoopSource::Playback,
        };
        let s = inner.loops.slots.get_mut(&slot).ok_or_else(not_ready)?;
        if !s.store.press_for(press, host_time_ns, source) {
            return Err(VizError::Busy {
                message: "The looper is not running.".into(),
            });
        }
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
        inner.poll_loops(self.id, true);
        let owes = |id| {
            let s = inner.loops.slots.get(&slot);
            of(&loops, id) && s.is_some_and(|s| s.store.may_come(id))
        };
        let open = BOTH.map(owes);
        if host::position(self.id).is_some() {
            self.press_now(inner, slot, press, host_time_ns)?;
        }
        inner
            .loops
            .queue
            .push(Item::Clear(Clear { slot, loops, open }));
        // Where no block comes it is carried out here.
        inner.poll_loops(self.id, true);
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
                    self.settle_loops(Instant::now() + WAIT)?;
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
        inner.loops.tell_again();
        let any = inner.loops.retry();
        inner.poll_loops(self.id, false);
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
        // Its loops are silent while the engine is another song's, or
        // nobody's: only what it recorded is still theirs.
        let plays = host::position(self.id).is_some();
        let cleared = s.shown.as_ref().map_or([false; 2], |s| s.cleared);
        for (id, row) in BOTH.into_iter().zip(&set.loops) {
            let has = !row.layers.is_empty() && !of(&cleared, id);
            // The store knows of no audio that it was not given yet.
            let loading = s.store.converts(id) || (has && inner.is_reading(slot, id));
            put(&mut view.loading, id, loading);
            let mut v = of(&view.loops, id);
            let mut open = inner.loops.open.values();
            if !plays && !has && !open.any(|o| o.slot == slot && o.id == id) {
                v = LoopView {
                    state: LoopState::Empty,
                    on: false,
                    position: 0.0,
                    layers: 0,
                    shown: 0,
                    len_beats: None,
                    frames: 0,
                    ..v
                };
                put(&mut view.loops, id, v);
            } else if !plays && v.state != LoopState::Empty {
                // Whether it is on does not change.
                v.state = LoopState::Stopped;
                put(&mut view.loops, id, v);
            }
            if has && v.state == LoopState::Empty {
                // Its engine takes a loop with the next block, which may be
                // long in coming.
                let stopped = LoopView {
                    state: LoopState::Stopped,
                    on: false,
                    position: 0.0,
                    layers: u16::try_from(row.layers.len()).unwrap_or(u16::MAX),
                    shown: row.shown,
                    len_beats: row
                        .beats
                        .map(|b| if row.half { b.saturating_mul(2) } else { b }),
                    frames: v.frames,
                    bpm: row.bpm,
                    offset_beats: row.offset_beats,
                };
                put(&mut view.loops, id, stopped);
            }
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

    /// After a save, before the song closes: what loopers recorded is waited
    /// for, no longer than [`WAIT`], and saved too. The error says which loop
    /// is not saved.
    pub fn save_loops(&self) -> Result<(), VizError> {
        ffi_guard(|| {
            {
                let inner = self.lock_inner();
                if !inner.loops.is_owed() && !inner.loops.save_after {
                    return Ok(());
                }
                if inner.recording.is_some() || inner.finishing || inner.history.in_group() {
                    // The close ends the pass, and then the loops.
                    let mut open = inner.loops.open.values();
                    let bad = open.find(|o| o.error.is_some());
                    return bad.map_or(Ok(()), |o| Err(not_saved(o.id)));
                }
            }
            let until = Instant::now() + WAIT;
            self.end_loops(&[], until)?;
            self.settle_loops(until)?;
            let mut inner = self.lock_inner();
            if inner.loops.is_owed() {
                return Err(still_saving());
            }
            if let (true, Some(path)) = (inner.loops.save_after, inner.path.clone()) {
                self.save_to(&mut inner, &path)?;
            }
            inner.loops.save_after = false;
            Ok(())
        })
    }

    /// Before slots are removed: a looper among them that records ends as if
    /// it had been pressed, and what it recorded goes into the song first, so
    /// that an Undo of the removal brings the looper back with it.
    pub(super) fn finish_loops(&self, next: &Document, until: Instant) -> Result<(), VizError> {
        self.end_loops(&loopers(next), until)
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
            // They were cleared, and no Undo comes any more.
            inner.loops.aside.clear();
            inner.loops.retry();
            named(&inner)
        };
        let until = Instant::now() + WAIT;
        let ended = self.end_loops(&[], until);
        let ended = ended.and_then(|()| self.settle_loops(until));
        let last = self.last_files(until);
        let mut inner = self.lock_inner();
        if let Some((root, written)) = last {
            let problems = inner.loops.take_files(&root, written);
            inner.news.problems.extend(problems);
            self.land_loops(&mut inner);
        }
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
        if inner.loops.is_writing() {
            // Which files are theirs only the writer knew.
            let known = inner.history.referenced_media_anywhere();
            let mut rest = files_in(&inner.root(self.id));
            rest.retain(|p| !known.contains_key(p));
            inner.keep_recordings.extend(rest);
        }
        if let (Err(e), true) = (ended, inner.loops.is_owed()) {
            inner.news.problems.push(e.to_string());
        }
        inner.loops = Loops {
            closed: true,
            ..Loops::default()
        };
    }

    /// The session goes without a close: its loops' files are finished, as
    /// far as [`WAIT`] allows.
    pub(super) fn write_last_loops(&self) {
        let _ = self.last_files(Instant::now() + WAIT);
    }

    /// The writer tries once more what it could not write, and goes. What it
    /// wrote since it was last asked, and where; none if the disk takes
    /// longer than `until`: then it finishes alone.
    fn last_files(&self, until: Instant) -> Option<(PathBuf, Vec<LoopWritten>)> {
        let (root, writer) = {
            let mut inner = self.lock_inner();
            inner.poll_loops(self.id, true);
            inner.loops.writer.take()?
        };
        let (to, from) = channel();
        let thread = std::thread::Builder::new().name("vizdaw-loops-end".into());
        let finish = move || {
            let _ = to.send(writer.finish());
        };
        thread.spawn(finish).ok()?;
        // Mostly it has nothing left to do.
        let left = until.saturating_duration_since(Instant::now());
        let written = from.recv_timeout(left.max(STILL)).ok()?;
        Some((root, written))
    }

    /// Ends what the loopers other than `there` record, and puts it into the
    /// song, by `until`. The error is for one that cannot be written; it
    /// stops no other.
    fn end_loops(&self, there: &[PluginInstanceId], until: Instant) -> Result<(), VizError> {
        let mut gone: Option<Vec<PluginInstanceId>> = None;
        loop {
            {
                let mut inner = self.lock_inner();
                let gone = gone.get_or_insert_with(|| {
                    let slots = inner.loops.slots.iter().filter(|(_, s)| s.present);
                    let gone = slots.filter(|(id, _)| !there.contains(id));
                    let owes = |(id, s): &(&PluginInstanceId, &Slot)| {
                        s.owes() || inner.loops.queue.iter().any(|i| i.slot() == **id)
                    };
                    gone.filter(owes).map(|(id, _)| *id).collect()
                });
                if gone.is_empty() {
                    return Ok(());
                }
                if inner.history.in_transaction() {
                    return Err(edit_open_busy());
                }
                if inner.history.in_group() {
                    return Err(recording_busy());
                }
                if inner.history.acting() {
                    return Err(loop_records());
                }
                for slot in gone.iter() {
                    if let Some(s) = inner.loops.slots.get(slot) {
                        s.store.finish();
                    }
                }
                inner.poll_loops(self.id, true);
                self.land_loops(&mut inner);
                let theirs = |slot| gone.contains(&slot);
                if !inner.waits_for_loops(theirs) {
                    let slots = inner.loops.slots.iter();
                    let mut theirs = slots.filter(|(id, _)| gone.contains(id));
                    if !theirs.any(|(_, s)| s.owes()) {
                        let mut open = inner.loops.open.values();
                        let bad = open.find(|o| gone.contains(&o.slot));
                        return bad.map_or(Ok(()), |o| Err(not_saved(o.id)));
                    }
                }
            }
            if Instant::now() >= until {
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
    /// Brings [`Inner::unsaved_loops`] up to date: the loop files that the
    /// song has or had and its saved project `saved` does not name.
    fn note_loops(&mut self, saved: &Document) {
        let saved: BTreeSet<&String> = saved.media().values().map(|m| &m.path).collect();
        self.unsaved_loops.retain(|p, _| !saved.contains(p));
        for p in self.history.referenced_media_anywhere().into_keys() {
            if is_loop_file(&p) && !saved.contains(&p) {
                self.unsaved_loops.entry(p).or_insert(false);
            }
        }
    }

    /// Before an autosave or a copy is written to `package`: the loops that
    /// only it may name are on the list of kept recordings first, so that
    /// they are offered wherever the song is opened next. `package` is the
    /// song's own.
    pub(super) fn list_loops(&mut self, package: &Path) {
        // Its folder comes with the first loop file. Without one there is
        // none to offer, and no need to go through the whole history.
        let none = matches!(package.join(LOOPS_DIR).try_exists(), Ok(false));
        if none && self.unsaved_loops.is_empty() {
            return;
        }
        let saved = self.clean.clone();
        self.note_loops(&saved);
        if !self.unsaved_loops.is_empty() {
            self.write_kept(package);
        }
    }

    /// The song was saved: what it does not name now was let go of, though
    /// an Undo may still bring it back.
    pub(super) fn loops_saved(&mut self) {
        let doc = self.doc().clone();
        self.note_loops(&doc);
        self.unsaved_loops
            .values_mut()
            .for_each(|gone| *gone = true);
    }

    /// The song closes, and no Undo comes any more: what a save let go of is
    /// not kept, unless the song has it again.
    pub(super) fn forget_let_go(&mut self) {
        let saved = self.clean.clone();
        self.note_loops(&saved);
        let doc = self.history.doc();
        let now: BTreeSet<&String> = doc.media().values().map(|m| &m.path).collect();
        self.unsaved_loops
            .retain(|p, gone| !*gone || now.contains(p));
    }

    /// Whether a layer that ended, of a looper that `is_meant`, has yet to
    /// become a step, other than one that could not be written and what waits
    /// for that.
    fn waits_for_loops(&self, is_meant: impl Fn(PluginInstanceId) -> bool) -> bool {
        let mut bad = BTreeSet::new();
        for i in self.loops.queue.iter().filter(|i| is_meant(i.slot())) {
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
        let mut slots = self.loops.slots.iter().filter(|(id, _)| is_meant(**id));
        slots.any(|(_, s)| BOTH.into_iter().any(|id| s.store.is_due(id)))
    }

    /// The undo label of the last step that loops will have made when nothing
    /// waits any more ([`Inner::waits_for_loops`]): what an Undo now undoes.
    /// `None` if none is to come, or none can be made now.
    pub(super) fn owed_step(&self) -> Option<&'static str> {
        if !self.takes_steps() || self.loops.slots.is_empty() {
            return None;
        }
        // Whether a loop has layers by then.
        let mut full: BTreeMap<(PluginInstanceId, usize), bool> = BTreeMap::new();
        let has = |full: &BTreeMap<_, bool>, slot, id| {
            let there = full.get(&(slot, index(id))).copied();
            there.unwrap_or_else(|| {
                row_of(self.doc(), slot, id).is_some_and(|r| !r.layers.is_empty())
            })
        };
        let layer = |full| if full { "Overdub Loop" } else { "Record Loop" };
        let mut label = None;
        let mut bad = BTreeSet::new();
        for i in &self.loops.queue {
            let is_bad = matches!(i, Item::Layer(l) if self.loops.is_bad(l));
            if is_bad || i.loops().iter().any(|l| bad.contains(l)) {
                bad.extend(i.loops());
                continue;
            }
            match i {
                Item::Layer(l) => {
                    label = Some(layer(has(&full, l.slot, l.id)));
                    full.insert((l.slot, index(l.id)), true);
                }
                Item::Clear(c) => {
                    let mut any = false;
                    for id in BOTH.into_iter().filter(|id| of(&c.loops, *id)) {
                        any |= of(&c.open, id) || has(&full, c.slot, id);
                        full.insert((c.slot, index(id)), false);
                    }
                    if any {
                        let (slot, loops) = (c.slot, c.loops);
                        label = Some(LooperCmd::Clear { slot, loops }.name());
                    }
                }
            }
        }
        for (slot, s) in &self.loops.slots {
            for id in BOTH {
                // One that a Clear waits for comes before it.
                let before =
                    |i: &Item| matches!(i, Item::Clear(c) if c.slot == *slot && of(&c.open, id));
                let ends = s.store.ends(id) && !self.loops.queue.iter().any(before);
                if ends && !bad.contains(&(*slot, index(id))) {
                    label = Some(layer(has(&full, *slot, id)));
                }
            }
        }
        label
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
        if kept + song < LOOPER_SECONDS {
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
    let row_is_empty = row.layers.is_empty();
    if row_is_empty && !l.facts.first {
        return Err(crate::events::bad("the loop it was played on is gone"));
    }
    let slot = inner.loops.slots.get(&l.slot);
    let on = slot.is_none_or(|s| of(&s.store.view().loops, l.id).on);
    let seq = l.seq.filter(|s| doc.sequence(*s).is_ok());
    let seq = seq
        .or_else(|| inner.selected_seq())
        .ok_or_else(|| crate::events::bad("the song has no sequence"))?;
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
    let filter = ViewFilter::default();
    let r = if l.facts.first && !row_is_empty {
        // The engine could not play the song's loop, and another was recorded
        // in its place: one step.
        let mut loops = [false; 2];
        put(&mut loops, l.id, true);
        let slot = l.slot;
        let clear = Command::Looper(LooperCmd::Clear { slot, loops });
        inner.history.execute(&clear, &filter)?;
        let step = inner.history.present_serial();
        match inner.history.amend(&cmd, &filter, step) {
            Ok(Some(r)) => r,
            r => {
                inner.history.undo()?;
                r?;
                return Err(crate::events::bad("the song is being changed"));
            }
        }
    } else {
        inner.history.execute(&cmd, &filter)?
    };
    let media = r.created.iter().find_map(|id| match id {
        AnyId::Media(m) => Some(*m),
        _ => None,
    });
    media.ok_or_else(|| crate::events::bad("no media item was made"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_model::ids::StripId;
    use core_model::mixer::Output;

    #[test]
    fn a_loop_whose_clear_is_still_to_come_is_shown_empty_with_its_output() {
        let mut set = LoopSet::new(SeqId(0));
        for row in &mut set.loops {
            row.on = true;
            row.level_db = -6.0;
            row.output = Some(Output::Bus(StripId(2)));
        }
        let shown = Shown {
            set: Some(Arc::new(set.clone())),
            with_song: true,
            cleared: [true, false],
        };
        let seen = shown.loops();
        assert_eq!(seen.loops[1], set.loops[1]);
        let one = &seen.loops[0];
        assert!(!one.on);
        assert_eq!((one.level_db, one.output), (-6.0, set.loops[0].output));
    }

    #[test]
    fn a_reason_that_is_a_sentence_brings_no_second_full_stop() {
        let mut o = Open::new(PluginInstanceId(1), LoopId::One, 48_000.0);
        assert_eq!(
            o.fail("The disk is full.", true).as_deref(),
            Some(
                "Loop 1 could not be saved (The disk is full). It is kept in memory; save the song to try again."
            )
        );
    }

    /// Records a loop of `frames` at 48 kHz that is not written yet, and
    /// clears it. `before` is the song's step before that Clear.
    fn record_and_clear(loops: &mut Loops, token: u32, frames: u64, before: u64) {
        let (slot, id, rate) = (PluginInstanceId(1), LoopId::One, 48_000.0);
        let mut o = Open::new(slot, id, rate);
        o.frames = Some(frames);
        loops.open.insert(token, o);
        let facts = LayerFacts {
            first: true,
            spec: core_dsp::looper::LengthSpec {
                unit: core_dsp::looper::Unit::Free,
                count: 0,
            },
            beats: None,
            frames_exact: frames as f64,
            bpm: 120.0,
            speed: 1.0,
            reversed: false,
            offset_beats: 0.0,
            beats_per_bar: 4,
        };
        loops.queue.push(Item::Layer(Layer {
            slot,
            token,
            id,
            frames,
            rate,
            facts,
            seq: None,
        }));
        let gone = loops.lay_aside(1, &[(slot, 0)], Some(before));
        assert!(gone.is_empty() && loops.queue.is_empty());
    }

    /// The tokens of the layers in line.
    fn in_line(loops: &Loops) -> Vec<u32> {
        let layers = loops.queue.iter().filter_map(|i| match i {
            Item::Layer(l) => Some(l.token),
            Item::Clear(_) => None,
        });
        layers.collect()
    }

    #[test]
    fn a_loop_that_filled_the_memory_comes_back_with_undo() {
        let full = core_host::builtin::looper::longest_loop(48_000.0);
        assert!(full as f64 / 48_000.0 > LOOPER_SECONDS);
        let mut loops = Loops::default();
        record_and_clear(&mut loops, 1, 48_000, 10);
        record_and_clear(&mut loops, 2, full, 20);
        loops.bring_back(20);
        assert_eq!(in_line(&loops), [2]);
        assert_eq!(loops.open[&2].frames, Some(full));
        // The older one had to go for it.
        loops.queue.clear();
        loops.bring_back(10);
        assert_eq!(in_line(&loops), [0; 0]);
    }
}
