//! The loop store (looper design, "How it is built"): it belongs to the
//! plug-in slot, not to the running effect. It hands the audio thread memory
//! before it is needed, takes finished layers out, makes the engine play what
//! the song says, and keeps the engine with its loops, also while there is
//! no effect.
//!
//! Three locks, none of which the audio thread takes: `presses` and `supply`
//! are held for moments, `desk` while messages are built. A thread that needs
//! two takes `desk` first. Layers are made ready at the engine's rate by the
//! store's thread, with no lock: until then the engine holds their loop as
//! long as it is, but silent, so that it keeps its place.

use super::board::{Board, LooperView};
use super::processor::{BOTH, Back, Deck, Ends, Msg, Pressed, Settings, Switches, Taken, records};
use super::resample::layer_frames;
use super::sounds::{Held, Job, Known, LayerSound, Name, Side, Sound};
use core_dsp::looper::{
    CHUNK_FRAMES, Chunk, LayerAudio, LayerFacts, LengthSpec, LoadedLoop, LoopId, LoopSource,
    Options, Out, Press, SharedChunk, StopAt, Unit,
};
use core_engine::backend::BlockInfo;
use core_model::ids::MediaId;
use core_model::looper::{LOOPER_SECONDS, LoopRow, LoopSet, LoopStopAt, LoopUnit};
use crossbeam_queue::ArrayQueue;
use rtrb::{Consumer, Producer, PushError, RingBuffer};
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How many presses can wait.
const PRESSES: usize = 64;
/// The spare chunks kept ready: 2.7 seconds of one loop at 48 kHz.
const SPARE_CHUNKS: usize = 8;
/// The spare layers kept ready. A loop of 20 ms may take one each round.
const SPARE_LAYERS: usize = 16;
/// How many messages can wait to go in, and how much to come out. What does
/// not fit is offered again.
const MSGS: usize = 64;
const BACK: usize = 1_024;
/// Chunks the engine keeps back while it records.
const KEPT_BACK: i64 = 2;
/// How often the store's thread looks while a loop records, or was just
/// pressed; and while a press waits for audio that does not run.
const OFTEN: Duration = Duration::from_millis(20);
const SELDOM: Duration = Duration::from_millis(250);
/// How long a press counts as just made.
const JUST: Duration = Duration::from_secs(1);
/// After this long without a block, the effect is bypassed or the device
/// stands still.
const STILL: Duration = Duration::from_millis(500);

/// The next layer's token: no two of the app's loopers share one.
static NEXT_TOKEN: AtomicU32 = AtomicU32::new(1);

/// What a looper has to say to the main thread.
#[derive(Debug, Clone, PartialEq)]
pub enum StoreEvent {
    /// A layer is finished. [`LoopStore::chunks`] has given or now gives all
    /// its chunks. Answer with [`LoopStore::landed`].
    LayerDone {
        /// The layer. No other layer of any looper has this number while the
        /// app runs.
        token: u32,
        /// The loop it belongs to.
        loop_: LoopId,
        /// Its length. A chunk that was not given is silent, and the last
        /// one may hold other samples after the end.
        frames: u64,
        /// The rate it was captured at.
        rate: f64,
        /// How it was made.
        facts: LayerFacts,
    },
    /// A layer of which chunks were given will not be finished.
    LayerDropped {
        /// The layer.
        token: u32,
    },
    /// The memory ran out while this loop recorded.
    Full(LoopId),
    /// Which loops are on, after that or a loop's distance from the origin
    /// changed: [`LoopStore::view`] has both.
    OnChanged([bool; 2]),
}

/// A piece of a layer for its file.
#[derive(Clone)]
pub struct LayerChunk {
    /// The layer, as in [`StoreEvent`].
    pub token: u32,
    /// The loop it belongs to.
    pub loop_: LoopId,
    /// The rate it was captured at.
    pub rate: f64,
    /// Its place in the layer, in chunks of [`CHUNK_FRAMES`].
    pub index: u32,
    /// The audio. It is not written again.
    pub chunk: SharedChunk,
}

impl std::fmt::Debug for LayerChunk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LayerChunk")
            .field("token", &self.token)
            .field("loop_", &self.loop_)
            .field("index", &self.index)
            .finish_non_exhaustive()
    }
}

/// A plug-in slot's loops. See the module's comment.
pub struct LoopStore {
    shared: Arc<Shared>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

/// What the store, its thread and the running effect share.
pub(super) struct Shared {
    pub board: Board,
    /// Whether each loop records, or has layers that the store has not heard
    /// of. Written by the audio thread.
    pub busy: [AtomicBool; 2],
    /// The same without a loop that still records: whether the store has not
    /// heard of a layer of one that has ended.
    pub due: [AtomicBool; 2],
    /// Whether each loop is not ready yet, so that its buttons do nothing.
    /// Written with the desk.
    pub loading: [AtomicBool; 2],
    /// Makes no layer ready meanwhile. For tests.
    hold: AtomicBool,
    /// How many blocks the engine played.
    pub blocks: AtomicU32,
    /// The engine has had no block since the effect started or the store
    /// ended its recordings: a Loop press now would start nothing.
    pub fresh: AtomicBool,
    /// How many presses the engine took.
    pub taken: AtomicU32,
    /// How many were made.
    pressed: AtomicU32,
    /// The chunks that the engine and the queue to it hold.
    held: AtomicI64,
    /// Whether an effect runs with the engine.
    running: AtomicBool,
    /// A recording was to read the input later than the engine can.
    pub limited: AtomicBool,
    /// The place Play counts as started from, for a bounce.
    pub from: OnceLock<BlockInfo>,
    /// Tells the thread to end.
    over: AtomicBool,
    presses: Mutex<Presses>,
    supply: Mutex<Supply>,
    desk: Mutex<Desk>,
    /// The engine's one place. Whoever works with it takes it out and puts
    /// it back: the effect for a block, the store to end a take, or to give
    /// it to a new effect. The queue itself waits for one that is stopped
    /// within the few instructions of a push or a pop; the store does that
    /// only when blocks stand still, another song plays, or the slot goes.
    pub deck: ArrayQueue<Box<Deck>>,
    /// How many blocks there were when last looked, and since when.
    seen: Mutex<(u32, Instant)>,
}

/// The way in for presses.
struct Presses {
    queue: Producer<Pressed>,
    /// When the last one was made.
    last: Option<Instant>,
}

/// The way in for memory.
struct Supply {
    chunks: Producer<SharedChunk>,
    layers: Producer<LayerAudio>,
    /// How many chunks a layer has places for: 10 minutes. 0 until the rate
    /// is known.
    places: usize,
}

/// Everything the main thread and the store's thread do.
struct Desk {
    back: Consumer<Back>,
    msgs: Producer<Msg>,
    /// The engine's rate, once there is one.
    rate: Option<f64>,
    sides: [Side; 2],
    /// The song's loops.
    song: Option<[LoopRow; 2]>,
    /// The settings that the song wants, and those that were sent.
    wanted: Settings,
    sent: Settings,
    /// By the engine's number: the layers of which something came, and have
    /// not been finished.
    arriving: BTreeMap<u32, (u32, Held)>,
    chunks: VecDeque<LayerChunk>,
    events: VecDeque<StoreEvent>,
}

/// A lock that a panic elsewhere does not spoil.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// How many chunks of [`LOOPER_SECONDS`] there are.
fn limit(rate: f64) -> usize {
    ((LOOPER_SECONDS * rate).ceil() as usize).div_ceil(CHUNK_FRAMES)
}

/// The frames of the longest loop that a looper records at `rate`: its whole
/// memory.
pub fn longest_loop(rate: f64) -> u64 {
    (limit(rate) * CHUNK_FRAMES) as u64
}

/// The chunks a layer holds.
fn count(audio: &LayerAudio) -> i64 {
    (0..audio.places())
        .filter(|i| audio.chunk(*i).is_some())
        .count() as i64
}

fn count_all(loop_: &LoadedLoop) -> i64 {
    loop_.layers.iter().flatten().map(|l| count(&l.audio)).sum()
}

/// The options as the engine takes them.
fn options(set: &LoopSet) -> Options {
    Options {
        take_turns: set.take_turns,
        stop_at: match set.stop_at {
            LoopStopAt::Now => StopAt::Now,
            LoopStopAt::LoopEnd => StopAt::LoopEnd,
            LoopStopAt::Fade => StopAt::Fade,
        },
        with_song: set.with_song,
    }
}

/// The length setting as the engine takes it.
fn length(row: &LoopRow) -> LengthSpec {
    LengthSpec {
        unit: match row.unit {
            LoopUnit::Bars => Unit::Bars,
            LoopUnit::Beats => Unit::Beats,
            LoopUnit::Free => Unit::Free,
        },
        count: row.count,
    }
}

/// The switches and the level as the engine takes them.
fn switches(row: &LoopRow) -> Switches {
    Switches {
        reverse: row.reverse,
        half: row.half,
        level: loop_level(row.level_db),
    }
}

/// A loop's level in dB as its engine takes it. The song's lowest level is
/// silence.
pub fn loop_level(db: f32) -> f32 {
    if db <= -144.0 {
        0.0
    } else {
        10f32.powf(db / 20.0)
    }
}

impl Supply {
    /// Fills the queues to the engine.
    fn top_up(&mut self, held: &AtomicI64) {
        if self.places == 0 {
            return;
        }
        let most = self.places as i64 + KEPT_BACK;
        while !self.chunks.is_full() && held.load(Ordering::Acquire) < most {
            if self.chunks.push(Chunk::silent()).is_err() {
                break;
            }
            held.fetch_add(1, Ordering::AcqRel);
        }
        while !self.layers.is_full() {
            let layer = LayerAudio::with_capacity(self.places);
            if self.layers.push(layer).is_err() {
                break;
            }
        }
    }
}

impl Desk {
    /// Takes in what the engine sent.
    fn collect(&mut self, held: &AtomicI64) {
        while let Ok(back) = self.back.pop() {
            match back {
                Back::Out(out) => self.take_out(out, held),
                Back::Old(old) => {
                    held.fetch_sub(count_all(&old), Ordering::AcqRel);
                }
                Back::Applied(id) => {
                    let side = self.side(id);
                    if let Some((known, shown)) = side.coming.take() {
                        side.known = known;
                        side.shown = shown;
                    }
                }
                Back::Refused { id, has } => {
                    let side = self.side(id);
                    side.coming = None;
                    if let Some((layers, shown)) = has {
                        // An overdub that came to nothing took the undone
                        // layers with it.
                        side.known.truncate(usize::from(layers));
                        side.shown = shown;
                    }
                }
                Back::Rejected(id) => {
                    // It would be again: the song has to say something else.
                    let side = self.side(id);
                    side.coming = None;
                    side.unsettled = side.newer;
                }
                Back::Emptied(id) => {
                    let side = self.side(id);
                    side.known.clear();
                    side.shown = 0;
                }
                Back::On(on) => self.events.push_back(StoreEvent::OnChanged(on)),
            }
        }
    }

    fn side(&mut self, id: LoopId) -> &mut Side {
        let [one, two] = &mut self.sides;
        match id {
            LoopId::One => one,
            LoopId::Two => two,
        }
    }

    /// The token of the engine's layer `layer`, and what came of it.
    fn arrival(&mut self, layer: u32) -> &mut (u32, Held) {
        self.arriving.entry(layer).or_insert_with(|| {
            let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
            (token, Held::default())
        })
    }

    fn take_out(&mut self, out: Out, held: &AtomicI64) {
        let rate = self.rate.unwrap_or(0.0);
        match out {
            Out::LayerChunk {
                layer,
                index,
                chunk,
            } => {
                let (token, audio) = self.arrival(layer);
                let token = *token;
                audio.put(index as usize, Arc::clone(&chunk));
                self.chunks.push_back(LayerChunk {
                    token,
                    // The engine gives loop 1 the even numbers (a test holds
                    // it to that).
                    loop_: if layer % 2 == 0 {
                        LoopId::One
                    } else {
                        LoopId::Two
                    },
                    rate,
                    index,
                    chunk,
                });
            }
            Out::LayerDone {
                layer,
                id,
                frames,
                facts,
            } => {
                let (token, mut audio) = std::mem::take(self.arrival(layer));
                self.arriving.remove(&layer);
                audio.frames = frames;
                let side = self.side(id);
                // The engine let the undone layers go when it added this.
                let kept = if facts.first { 0 } else { side.shown };
                side.known.truncate(usize::from(kept));
                let whole = layer_frames(facts.frames_exact, facts.speed);
                side.known.push(Known {
                    name: Name::Unlanded(token),
                    speed: facts.speed,
                    reversed: facts.reversed,
                    frames: whole,
                    missing: false,
                });
                let sound = Sound::captured(audio, rate, whole);
                side.sounds.insert(Name::Unlanded(token), sound);
                side.shown = side.known.len() as u16;
                side.told = side.told.wrapping_add(1);
                self.events.push_back(StoreEvent::LayerDone {
                    token,
                    loop_: id,
                    frames,
                    rate,
                    facts,
                });
            }
            Out::LayerDropped { layer } => {
                if let Some((token, _)) = self.arriving.remove(&layer) {
                    self.chunks.retain(|c| c.token != token);
                    self.events.push_back(StoreEvent::LayerDropped { token });
                }
            }
            Out::Retired(audio) => {
                held.fetch_sub(count(&audio), Ordering::AcqRel);
            }
            Out::Full(id) => self.events.push_back(StoreEvent::Full(id)),
            // `Back::On` tells what must be known at once; the rest is on
            // the board.
            Out::Changed => {}
        }
    }

    /// Asks the engine for all in which it differs from the song.
    fn ask(&mut self, shared: &Shared) {
        let Some(rate) = self.rate else {
            return;
        };
        if self.sent.options != self.wanted.options
            && self.msgs.push(Msg::Options(self.wanted.options)).is_ok()
        {
            self.sent.options = self.wanted.options;
        }
        let loops = self.sent.lengths.iter_mut().zip(self.wanted.lengths);
        let loops = loops.zip(self.sent.switches.iter_mut().zip(self.wanted.switches));
        for (id, ((length, new_length), (switches, new))) in BOTH.into_iter().zip(loops) {
            if *length != new_length && self.msgs.push(Msg::Length(id, new_length)).is_ok() {
                *length = new_length;
            }
            if *switches != new && self.msgs.push(Msg::Switches(id, new)).is_ok() {
                *switches = new;
            }
        }
        let Some(song) = self.song.take() else {
            return;
        };
        let flags = shared.busy.iter().zip(&shared.loading);
        for ((id, row), (busy, loading)) in BOTH.into_iter().zip(&song).zip(flags) {
            let busy = busy.load(Ordering::Relaxed);
            self.ask_loop(id, row, rate, busy, &shared.held);
            let side = self.side(id);
            // After a Clear its audio goes, whether or not an edit follows.
            side.prune(row);
            let now = !busy && (side.is_silent() || side.waits(row, rate));
            loading.store(now, Ordering::Relaxed);
        }
        self.song = Some(song);
    }

    /// The same for the layers of one loop. What cannot be done now is tried
    /// again at the next idle.
    fn ask_loop(&mut self, id: LoopId, row: &LoopRow, rate: f64, busy: bool, held: &AtomicI64) {
        let [one, two] = &mut self.sides;
        let side = match id {
            LoopId::One => one,
            LoopId::Two => two,
        };
        if !side.unsettled || side.coming.is_some() {
            return;
        }
        if side
            .known
            .iter()
            .any(|k| matches!(k.name, Name::Unlanded(_)))
        {
            // The song has yet to hear of a layer.
            return;
        }
        let empty = row.layers.is_empty();
        let (waits, same) = (side.waits(row, rate), side.is(row, rate));
        if same && (waits || !side.is_silent()) {
            if empty || side.shown == row.shown {
                side.unsettled = waits;
                return;
            }
            let msg = Msg::Shown {
                id,
                shown: row.shown,
                layers: side.known.len() as u16,
                told: side.told,
            };
            if self.msgs.push(msg).is_ok() {
                side.coming = Some((side.known.clone(), row.shown));
                side.newer = false;
            }
            return;
        }
        if waits && side.is_edit(row) {
            // What sounds goes on until all of the rest is ready.
            return;
        }
        if busy || self.msgs.is_full() {
            return;
        }
        let (layers, known) = side.build(row, rate);
        let loop_ = LoadedLoop {
            layers,
            len_beats: row.beats,
            frames_exact: if empty {
                0.0
            } else {
                row.frames_exact * (rate / row.rate)
            },
            bpm: row.bpm,
            offset_beats: row.offset_beats,
            // A loop without a layer cannot be on.
            on: row.on && !empty,
        };
        let chunks = count_all(&loop_);
        let shown = if empty { 0 } else { row.shown };
        held.fetch_add(chunks, Ordering::AcqRel);
        let msg = Msg::Load {
            id,
            shown,
            told: side.told,
            same: same && !empty,
            loop_,
        };
        if let Err(PushError::Full(_)) = self.msgs.push(msg) {
            held.fetch_sub(chunks, Ordering::AcqRel);
            return;
        }
        side.coming = Some((known, shown));
        side.newer = false;
    }

    /// Takes the loops over into an engine at another rate: silent, if they
    /// are not ready at that.
    fn convert(&mut self, taken: &mut [Option<Taken>; 2], from: f64, to: f64) {
        for (side, taken) in self.sides.iter_mut().zip(taken) {
            side.told = 0;
            side.coming = None;
            side.unsettled = true;
            let Some(taken) = taken else {
                continue;
            };
            let count = taken.loop_.layers.iter().flatten().count();
            side.known.truncate(count);
            taken.loop_.frames_exact *= to / from;
            (taken.loop_.layers, side.known) = side.rebuild(to, taken.loop_.frames_exact);
        }
    }

    /// The next layer that is to be made ready.
    fn job(&self) -> Option<Job> {
        let (rate, song) = (self.rate?, self.song.as_ref()?);
        let sides = BOTH.into_iter().zip(&self.sides).zip(song);
        sides
            .into_iter()
            .find_map(|((id, side), row)| side.job(id, row, rate))
    }

    /// Whether what `job` makes is still wanted.
    fn wants(&mut self, job: &Job) -> bool {
        self.rate == Some(job.rate) && self.side(job.loop_()).wants(job)
    }
}

impl Shared {
    /// The effect is over. Not for the audio thread.
    pub fn park(&self) {
        // The store is done with it in a moment.
        if let Some(mut deck) = self.take_deck(Duration::from_secs(5)) {
            deck.stop();
            self.put_deck(deck);
        }
        lock(&self.seen).1 = Instant::now();
        self.running.store(false, Ordering::Release);
    }

    /// Takes the engine out of its place, waiting for it up to `up_to`. Not
    /// for the audio thread.
    fn take_deck(&self, up_to: Duration) -> Option<Box<Deck>> {
        let start = Instant::now();
        loop {
            if let Some(deck) = self.deck.pop() {
                return Some(deck);
            }
            if start.elapsed() >= up_to {
                return None;
            }
            std::thread::sleep(Duration::from_micros(200));
        }
    }

    fn put_deck(&self, deck: Box<Deck>) {
        // Its place is free: there is one engine.
        let _ = self.deck.push(deck);
    }

    /// Fills the queues to the engine.
    fn top_up(&self) {
        lock(&self.supply).top_up(&self.held);
    }

    /// Whether the thread is needed, and how soon again.
    /// `seen` is how many blocks there were, and since when.
    fn next_look(&self, seen: &mut (u32, Instant)) -> Option<Duration> {
        if !self.running.load(Ordering::Acquire) {
            return None;
        }
        // In this order: see `Deck::play`.
        let taken = self.taken.load(Ordering::Acquire);
        let waits = taken != self.pressed.load(Ordering::Acquire);
        let blocks = self.blocks.load(Ordering::Relaxed);
        if blocks != seen.0 {
            *seen = (blocks, Instant::now());
        }
        let mut busy = self.busy.iter().chain(&self.loading);
        if busy.any(|b| b.load(Ordering::Relaxed)) {
            let still = seen.1.elapsed() >= STILL;
            return Some(if still { SELDOM } else { OFTEN });
        }
        let just = lock(&self.presses)
            .last
            .is_some_and(|at| at.elapsed() < JUST);
        match (waits, just) {
            (true, true) => Some(OFTEN),
            (true, false) => Some(SELDOM),
            (false, _) => None,
        }
    }

    /// The thread's work, until the store goes.
    fn serve(&self) {
        let mut seen = (0, Instant::now());
        while !self.over.load(Ordering::Acquire) {
            self.keep_up();
            if self.work() {
                continue;
            }
            match self.next_look(&mut seen) {
                Some(soon) => std::thread::park_timeout(soon),
                None => std::thread::park(),
            }
        }
    }

    /// What a recording needs all the time.
    fn keep_up(&self) {
        if self.pressed.load(Ordering::Acquire) > 0 {
            self.top_up();
        }
        // The main thread has it: then that does this.
        if let Ok(mut desk) = self.desk.try_lock() {
            desk.collect(&self.held);
            if self.is_loading() {
                desk.ask(self);
            }
        }
    }

    fn is_loading(&self) -> bool {
        self.loading.iter().any(|l| l.load(Ordering::Relaxed))
    }

    /// Makes one layer ready, without a lock while it takes long. False if
    /// there is none to be done.
    fn work(&self) -> bool {
        if self.hold.load(Ordering::Acquire) {
            return false;
        }
        let Some(job) = lock(&self.desk).job() else {
            return false;
        };
        let mut last = Instant::now();
        let audio = job.run(&mut || {
            if self.over.load(Ordering::Acquire) {
                return false;
            }
            if last.elapsed() < OFTEN {
                return true;
            }
            last = Instant::now();
            self.keep_up();
            // The song may have changed, or the rate.
            let desk = self.desk.try_lock();
            desk.map_or(true, |mut desk| desk.wants(&job))
        });
        let desk = &mut *lock(&self.desk);
        if let Some(audio) = audio.filter(|_| desk.wants(&job)) {
            desk.side(job.loop_()).done(&job, audio);
            desk.ask(self);
        }
        true
    }

    /// Ends all recordings of `deck` and takes in its layers. Returns how
    /// many frames that took.
    fn settle(&self, deck: &mut Deck, desk: &mut Desk) -> u64 {
        deck.settle(&mut || {
            desk.collect(&self.held);
            self.top_up();
        })
    }
}

impl Default for LoopStore {
    fn default() -> LoopStore {
        LoopStore::new()
    }
}

impl LoopStore {
    /// Two empty loops. It holds no audio memory before the first press, and
    /// starts no thread before that or the first loop from the song.
    pub fn new() -> LoopStore {
        LoopStore::with_return_queue(BACK)
    }

    /// One whose queue from the audio thread has room for `back`. For tests.
    #[doc(hidden)]
    pub fn with_return_queue(back: usize) -> LoopStore {
        let (presses, presses_out) = RingBuffer::new(PRESSES);
        let (msgs, msgs_out) = RingBuffer::new(MSGS);
        let (chunks, chunks_out) = RingBuffer::new(SPARE_CHUNKS);
        let (layers, layers_out) = RingBuffer::new(SPARE_LAYERS);
        let (back, back_out) = RingBuffer::new(back);
        let place = ArrayQueue::new(1);
        let _ = place.push(Box::new(Deck::new(Ends {
            presses: presses_out,
            msgs: msgs_out,
            chunks: chunks_out,
            layers: layers_out,
            back,
        })));
        LoopStore {
            shared: Arc::new(Shared {
                board: Board::new(),
                busy: [AtomicBool::new(false), AtomicBool::new(false)],
                due: [AtomicBool::new(false), AtomicBool::new(false)],
                loading: [AtomicBool::new(false), AtomicBool::new(false)],
                hold: AtomicBool::new(false),
                blocks: AtomicU32::new(0),
                fresh: AtomicBool::new(true),
                taken: AtomicU32::new(0),
                pressed: AtomicU32::new(0),
                held: AtomicI64::new(0),
                running: AtomicBool::new(false),
                limited: AtomicBool::new(false),
                from: OnceLock::new(),
                over: AtomicBool::new(false),
                presses: Mutex::new(Presses {
                    queue: presses,
                    last: None,
                }),
                supply: Mutex::new(Supply {
                    chunks,
                    layers,
                    places: 0,
                }),
                desk: Mutex::new(Desk {
                    back: back_out,
                    msgs,
                    rate: None,
                    sides: [Side::default(), Side::default()],
                    song: None,
                    wanted: Settings::NEW,
                    sent: Settings::NEW,
                    arriving: BTreeMap::new(),
                    chunks: VecDeque::new(),
                    events: VecDeque::new(),
                }),
                deck: place,
                seen: Mutex::new((0, Instant::now())),
            }),
            thread: Mutex::new(None),
        }
    }

    /// For a bounce, before its first block: the loops start as if Play had
    /// begun at the place `from` in the song, wherever it does begin. A Play
    /// after that place comes in where the loops would be by now; for one
    /// before it they are silent until then. No press is taken from now on, so
    /// nothing is recorded. Only the first call counts.
    pub fn play_from(&self, from: BlockInfo) {
        let _ = self.shared.from.set(from);
    }

    /// Takes a press made at `host_time_ns` (0: now). It is carried out in
    /// the next block, as if it had come at its time. False if 64 wait
    /// already, and in a bounce. Any thread but the audio thread: the first
    /// press of a loop brings the memory for its recording.
    ///
    /// Once the effect has run, a press made before the first block after a
    /// restart, or after a bypass long enough to end a take, starts nothing:
    /// a Stop or a Clear is carried out in that block, any other is dropped.
    ///
    /// The song must hear of a Clear too: until [`LoopStore::show`] is given
    /// a set without the loop, the store may bring it back.
    ///
    /// It records an audio input: see [`LoopStore::press_for`].
    pub fn press(&self, p: Press, host_time_ns: u64) -> bool {
        self.press_for(p, host_time_ns, LoopSource::LiveAudio)
    }

    /// [`LoopStore::press`], where what there is to record comes from
    /// `source`: should the press start a recording, that says how late it
    /// comes in.
    pub fn press_for(&self, press: Press, host_time_ns: u64, source: LoopSource) -> bool {
        if self.shared.from.get().is_some() {
            return false;
        }
        if matches!(press, Press::Loop(_)) {
            self.shared.top_up();
        }
        {
            let mut presses = lock(&self.shared.presses);
            let pressed = Pressed {
                press,
                at: host_time_ns,
                source,
            };
            if presses.queue.push(pressed).is_err() {
                return false;
            }
            presses.last = Some(Instant::now());
            self.shared.pressed.fetch_add(1, Ordering::AcqRel);
        }
        self.wake();
        true
    }

    /// Whether, since the last call, a recording was started for a sound that
    /// comes in more than 1 second late: it is read 1 second late, and the
    /// loop lies late by the rest.
    pub fn was_limited(&self) -> bool {
        self.shared.limited.swap(false, Ordering::Relaxed)
    }

    /// Has the thread look at once; starts it the first time. False if it
    /// cannot be started.
    fn wake(&self) -> bool {
        let mut thread = lock(&self.thread);
        if thread.is_none() {
            let shared = Arc::clone(&self.shared);
            // Should it not start, `events` does its work.
            *thread = std::thread::Builder::new()
                .name("vizdaw-looper".into())
                .spawn(move || shared.serve())
                .ok();
        }
        if let Some(thread) = &*thread {
            thread.thread().unpark();
        }
        thread.is_some()
    }

    /// Makes the engine play what the song says: `set` is the slot's loops,
    /// `audio` gives a layer's audio at any rate, or None if it is missing.
    /// It is asked only for layers that the engine does not have. Call it
    /// after every edit, undo and redo and after a song is opened. Main
    /// thread.
    ///
    /// Nothing clicks and no recording is cut: a loop that records, or has a
    /// finished layer the song has not answered for ([`LoopStore::landed`]),
    /// is changed when that is over, by [`LoopStore::events`]. Whether a loop
    /// is on, and its distance, are taken only with a loop the engine did not
    /// have: the looper itself knows them best.
    ///
    /// It returns at once. A loop whose audio must first be brought to the
    /// device's rate is silent until then, and [`LooperView::loading`] says
    /// so; an edit of a loop that sounds is heard when all of it is ready.
    pub fn show(&self, set: &LoopSet, audio: &dyn Fn(MediaId) -> Option<LayerSound>) {
        let shared = &*self.shared;
        let desk = &mut *lock(&shared.desk);
        desk.collect(&shared.held);
        desk.wanted = Settings {
            options: options(set),
            lengths: set.loops.each_ref().map(length),
            switches: set.loops.each_ref().map(switches),
        };
        for (side, row) in desk.sides.iter_mut().zip(&set.loops) {
            side.unsettled = true;
            side.newer = true;
            side.prune(row);
            for l in &row.layers {
                let name = Name::Media(l.media);
                if side.sounds.contains_key(&name) {
                    continue;
                }
                if let Some(file) = audio(l.media) {
                    side.sounds.insert(name, Sound::file(file, row, l));
                }
            }
        }
        desk.song = Some(set.loops.clone());
        desk.ask(shared);
        if shared.is_loading() {
            self.wake();
        }
    }

    /// The song took layer `token` as `media`, or did not take it (None). To
    /// be called for every [`StoreEvent::LayerDone`], before the
    /// [`LoopStore::show`] that follows the edit. Main thread.
    pub fn landed(&self, token: u32, media: Option<MediaId>) {
        let desk = &mut *lock(&self.shared.desk);
        let old = Name::Unlanded(token);
        let name = media.map_or(Name::Refused, Name::Media);
        for side in &mut desk.sides {
            for k in side.known.iter_mut().filter(|k| k.name == old) {
                k.name = name;
                // One that the song did not take goes.
                side.unsettled |= media.is_none();
            }
            if let (Some(sound), true) = (side.sounds.remove(&old), media.is_some()) {
                side.sounds.insert(name, sound);
            }
        }
    }

    /// What happened since the last call, in order. Main thread, on idle: it
    /// also carries on what [`LoopStore::show`] could not finish.
    pub fn events(&self) -> Vec<StoreEvent> {
        let shared = &*self.shared;
        let mut desk = lock(&shared.desk);
        desk.collect(&shared.held);
        desk.ask(shared);
        if shared.busy.iter().any(|b| b.load(Ordering::Relaxed)) {
            // The thread's work, should it be late.
            shared.top_up();
        }
        let events = desk.events.drain(..).collect();
        drop(desk);
        if shared.is_loading() && !self.wake() {
            shared.work();
        }
        events
    }

    /// The chunks for the loop files since the last call, in the order they
    /// were finished. Each comes once and is kept until it is taken, however
    /// late that is. After [`LoopStore::events`] gave a layer's end, this has
    /// given or gives all of the layer. Any thread but the audio thread.
    pub fn chunks(&self) -> Vec<LayerChunk> {
        let desk = &mut *lock(&self.shared.desk);
        desk.collect(&self.shared.held);
        desk.chunks.drain(..).collect()
    }

    /// Both loops as they are after the last block.
    pub fn view(&self) -> LooperView {
        let loading = self.shared.loading.each_ref();
        LooperView {
            loading: loading.map(|l| l.load(Ordering::Relaxed)),
            ..self.shared.board.read()
        }
    }

    /// Whether a finished layer of loop `id` may still come: it records, or
    /// has a layer that was not handed out, or a press waits that nobody
    /// knows the outcome of. When this is false, [`LoopStore::events`] and
    /// [`LoopStore::chunks`] have given all there is.
    pub fn may_come(&self, id: LoopId) -> bool {
        self.is_owed(id, &self.shared.busy)
    }

    /// The same, but not while loop `id` records: whether a layer of a
    /// recording that is over is still to come, or a press waits.
    pub fn is_due(&self, id: LoopId) -> bool {
        self.is_owed(id, &self.shared.due)
    }

    /// Whether a take of loop `id` is over whose layer is still to come, as
    /// far as that is known: a press that waits while it records may end it.
    pub fn ends(&self, id: LoopId) -> bool {
        let shared = &*self.shared;
        let i = usize::from(id == LoopId::Two);
        let waits = shared.taken.load(Ordering::Acquire) != shared.pressed.load(Ordering::Acquire);
        let due = shared.due.get(i).is_some_and(|d| d.load(Ordering::Acquire));
        if due {
            return true;
        }
        let state = shared.board.read().loops.get(i).map(|v| v.state);
        if waits && state.is_some_and(records) {
            return true;
        }
        let desk = lock(&shared.desk);
        let mut events = desk.events.iter();
        events.any(|e| matches!(e, StoreEvent::LayerDone { loop_, .. } if *loop_ == id))
    }

    fn is_owed(&self, id: LoopId, flags: &[AtomicBool; 2]) -> bool {
        let shared = &*self.shared;
        // In this order: see `Deck::play`.
        let taken = shared.taken.load(Ordering::Acquire);
        if taken != shared.pressed.load(Ordering::Acquire) {
            return true;
        }
        let [one, two] = flags;
        let flag = match id {
            LoopId::One => one,
            LoopId::Two => two,
        };
        if flag.load(Ordering::Acquire) {
            return true;
        }
        let desk = lock(&shared.desk);
        !desk.back.is_empty()
            || desk.chunks.iter().any(|c| c.loop_ == id)
            || (desk.events.iter())
                .any(|e| matches!(e, StoreEvent::LayerDone { loop_, .. } if *loop_ == id))
    }

    /// Whether what [`LoopStore::show`] said last of loop `id` waits for the
    /// engine to carry out what it said before: a press now would be for the
    /// older loop.
    pub fn is_behind(&self, id: LoopId) -> bool {
        let desk = &mut *lock(&self.shared.desk);
        let side = desk.side(id);
        side.coming.is_some() && side.newer
    }

    /// Whether audio of loop `id` is still being brought to the engine's rate:
    /// unlike [`LooperView::loading`], not while the loop only waits for a
    /// block to take it.
    pub fn converts(&self, id: LoopId) -> bool {
        let desk = &mut *lock(&self.shared.desk);
        let (Some(rate), Some(song)) = (desk.rate, &desk.song) else {
            return false;
        };
        let mut sides = BOTH.into_iter().zip(&desk.sides).zip(song);
        sides.any(|((at, side), row)| at == id && side.waits(row, rate))
    }

    /// Whether the effect runs and has had its first block: only then does a
    /// press on a loop count, see [`LoopStore::press`].
    pub fn has_begun(&self) -> bool {
        !self.is_parked() && !self.shared.fresh.load(Ordering::Acquire)
    }

    /// For how long no block has come, as far as this was asked: the effect
    /// is bypassed or gone, or the device stands still.
    pub fn still_for(&self) -> Duration {
        let blocks = self.shared.blocks.load(Ordering::Relaxed);
        if blocks == 0 && self.is_parked() {
            // It has yet to begin.
            return Duration::ZERO;
        }
        let mut seen = lock(&self.shared.seen);
        if seen.0 != blocks {
            *seen = (blocks, Instant::now());
        }
        seen.1.elapsed()
    }

    /// Ends all recordings, as if pressed after the last block, and carries
    /// out a Stop or a Clear that waits; another press that waits goes, as
    /// after a restart. [`LoopStore::events`] then gives the layers, and
    /// [`LoopStore::may_come`] is false once they are taken.
    ///
    /// No block has to come for it, and the effect stays where it is: nothing
    /// else in the song is touched. The loops go on in their time when blocks
    /// come again; if they come meanwhile, the sound passes without the loops
    /// for that moment. Main thread. False if the engine could not be had.
    pub fn finish(&self) -> bool {
        let shared = &*self.shared;
        let desk = &mut *lock(&shared.desk);
        let Some(mut deck) = shared.take_deck(Duration::from_millis(100)) else {
            return false;
        };
        desk.collect(&shared.held);
        let taken = shared.taken.load(Ordering::Acquire);
        let waits = taken != shared.pressed.load(Ordering::Acquire);
        if waits || shared.busy.iter().any(|b| b.load(Ordering::Acquire)) {
            let paused = deck.stopped_at();
            deck.stop();
            let mut passed = shared.settle(&mut deck, desk);
            passed += deck.carry_out(shared, &mut || desk.collect(&shared.held));
            deck.show_on(shared);
            if deck.engine.is_some() {
                let rate = deck.rate;
                self.renew(&mut deck, desk, rate, Some(passed));
                deck.paused = paused;
                shared.fresh.store(true, Ordering::Release);
            }
            shared.idle();
        }
        shared.put_deck(deck);
        if shared.running.load(Ordering::Acquire) {
            desk.ask(shared);
        }
        true
    }

    /// Another song had the audio engine: the loops are stopped, and do not go
    /// on in their time as after [`LoopStore::finish`]. Those that were on
    /// stay on, for the song's Play. To be called before this song's blocks
    /// come again. Main thread. False if the engine could not be had.
    pub fn rest(&self) -> bool {
        let shared = &*self.shared;
        let desk = &mut *lock(&shared.desk);
        let Some(mut deck) = shared.take_deck(Duration::from_millis(100)) else {
            return false;
        };
        if deck.engine.is_some() {
            deck.stop();
            let rate = deck.rate;
            self.renew(&mut deck, desk, rate, None);
            deck.song_stopped();
            deck.show_on(shared);
            shared.fresh.store(true, Ordering::Release);
        }
        shared.put_deck(deck);
        if shared.running.load(Ordering::Acquire) {
            desk.ask(shared);
        }
        true
    }

    /// How many spare chunks the engine has. For tests.
    #[doc(hidden)]
    pub fn spare_chunks(&self) -> usize {
        let supply = lock(&self.shared.supply);
        SPARE_CHUNKS - supply.chunks.slots()
    }

    /// How many chunks of audio are held for the song's layers. For tests.
    #[doc(hidden)]
    pub fn sound_chunks(&self) -> usize {
        let desk = lock(&self.shared.desk);
        let sounds = desk.sides.iter().flat_map(|s| s.sounds.values());
        sounds.map(Sound::chunks).sum()
    }

    /// Whether layers are being made ready. For tests.
    #[doc(hidden)]
    pub fn is_converting(&self) -> bool {
        !self.shared.hold.load(Ordering::Acquire) && lock(&self.shared.desk).job().is_some()
    }

    /// Makes no layer ready while `hold`. For tests.
    #[doc(hidden)]
    pub fn hold_conversion(&self, hold: bool) {
        self.shared.hold.store(hold, Ordering::Release);
        self.wake();
    }

    /// Readies the engine, with its loops, for an effect that starts at
    /// `rate`. False while another effect still has it.
    pub(super) fn start(&self, rate: f64) -> bool {
        let shared = &*self.shared;
        let desk = &mut *lock(&shared.desk);
        if shared.running.load(Ordering::Acquire) {
            return false;
        }
        let Some(mut deck) = shared.take_deck(Duration::from_millis(100)) else {
            return false;
        };
        // A take ends with a restart, and one that waits is given up: a new
        // engine has neither.
        if deck.engine.is_none() || deck.rate != rate || deck.records() {
            self.renew(&mut deck, desk, rate, Some(0));
        }
        // The effect before may have gone with a loop's gate closed.
        deck.open_gates();
        shared.fresh.store(true, Ordering::Release);
        shared.put_deck(deck);
        lock(&shared.seen).1 = Instant::now();
        desk.rate = Some(rate);
        if shared.pressed.load(Ordering::Acquire) > 0 {
            // One may wait to record in the first block.
            shared.top_up();
        }
        shared.running.store(true, Ordering::Release);
        desk.ask(shared);
        let waits = shared.pressed.load(Ordering::Acquire) > 0;
        if waits || shared.is_loading() {
            self.wake();
        }
        true
    }

    /// Gives `deck` a new engine at `rate` with the same loops. They play on:
    /// it has run for `passed` frames after the last block. None: they are
    /// stopped.
    fn renew(&self, deck: &mut Deck, desk: &mut Desk, rate: f64, passed: Option<u64>) {
        let shared = &*self.shared;
        let from = deck.rate;
        let settled = shared.settle(deck, desk);
        // What was still asked of the old engine is asked again of the new.
        while let Ok(msg) = deck.ends.msgs.pop() {
            if let Msg::Load { loop_, .. } = msg {
                shared.held.fetch_sub(count_all(&loop_), Ordering::AcqRel);
            }
        }
        let mut taken = deck.take_loops(passed.unwrap_or(0) + settled);
        if passed.is_none() {
            (taken.iter_mut().flatten()).for_each(|t| t.playing = None);
        }
        desk.collect(&shared.held);
        let had: i64 = taken.iter().flatten().map(|t| count_all(&t.loop_)).sum();
        desk.convert(&mut taken, from, rate);
        let has: i64 = taken.iter().flatten().map(|t| count_all(&t.loop_)).sum();
        shared.held.fetch_add(has - had, Ordering::AcqRel);
        desk.sent = desk.wanted;
        // The old engine goes with the two chunks that each loop may have
        // kept back, so what is held is counted afresh.
        drop(deck.replace(rate, &desk.sent, taken));
        desk.arriving.clear();
        let mut supply = lock(&shared.supply);
        supply.places = limit(rate);
        while deck.ends.layers.pop().is_ok() {}
        let waiting = deck.ends.chunks.slots() as i64;
        shared.held.store(has + waiting, Ordering::Release);
        drop(supply);
        shared.idle();
    }

    /// What the effect shares with the store.
    pub(super) fn shared(&self) -> Arc<Shared> {
        Arc::clone(&self.shared)
    }

    /// Whether no effect has the engine.
    pub(super) fn is_parked(&self) -> bool {
        !self.shared.running.load(Ordering::Acquire)
    }
}

impl Shared {
    /// No loop records any more.
    fn idle(&self) {
        for busy in self.busy.iter().chain(&self.due) {
            busy.store(false, Ordering::Release);
        }
    }
}

impl Drop for LoopStore {
    fn drop(&mut self) {
        self.shared.over.store(true, Ordering::Release);
        if let Some(thread) = lock(&self.thread).take() {
            thread.thread().unpark();
            let _ = thread.join();
        }
    }
}

impl std::fmt::Debug for LoopStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoopStore")
            .field("view", &self.view())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_thread_sleeps_unless_a_loop_records_or_was_pressed() {
        let store = LoopStore::new();
        let shared = store.shared();
        let mut seen = (0, Instant::now());
        let mut next_look = || shared.next_look(&mut seen);
        assert!(store.press(Press::Stop, 0));
        assert_eq!(next_look(), None, "no effect runs");
        assert!(store.start(48_000.0));
        assert_eq!(next_look(), Some(OFTEN), "a press waits");
        shared.taken.fetch_add(1, Ordering::Release);
        assert_eq!(next_look(), None);
        shared.blocks.fetch_add(1, Ordering::Relaxed);
        shared.busy[1].store(true, Ordering::Relaxed);
        assert_eq!(next_look(), Some(OFTEN), "Loop 2 records");
        // Bypassed: no block comes any more.
        std::thread::sleep(STILL);
        assert_eq!(next_look(), Some(SELDOM));
        shared.blocks.fetch_add(1, Ordering::Relaxed);
        assert_eq!(next_look(), Some(OFTEN), "and on again");
        shared.park();
        assert_eq!(next_look(), None, "no effect runs");
    }
}
