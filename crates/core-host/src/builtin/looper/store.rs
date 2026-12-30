//! The loop store (looper design, "How it is built"): it belongs to the
//! plug-in slot, not to the running effect. It hands the audio thread memory
//! before it is needed, takes finished layers out, makes the engine play what
//! the song says, and holds the engine with its loops while there is no
//! effect.
//!
//! Three locks, none of which the audio thread takes: `presses` and `supply`
//! are held for moments, `desk` while loops are built. A thread that needs
//! two takes `desk` first.

use super::board::{Board, LooperView};
use super::processor::{BOTH, Back, Deck, Ends, Msg, Settings, Switches, Taken};
use super::resample::layer_at_rate;
use core_dsp::looper::{
    CHUNK_FRAMES, Chunk, LayerAudio, LayerFacts, LayerPcm, LengthSpec, LoadedLayer, LoadedLoop,
    LoopId, MAX_LAYERS, Options, Out, Press, SharedChunk, StopAt, Unit,
};
use core_model::ids::MediaId;
use core_model::looper::{LoopLayer, LoopRow, LoopSet, LoopStopAt, LoopUnit};
use rtrb::{Consumer, Producer, PushError, RingBuffer};
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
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
/// The longest a looper records, over all its layers.
const LIMIT_SECONDS: f64 = 600.0;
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
    /// How many blocks the engine played.
    pub blocks: AtomicU32,
    /// How many presses the engine took.
    pub taken: AtomicU32,
    /// How many were made.
    pressed: AtomicU32,
    /// The chunks that the engine and the queue to it hold.
    held: AtomicI64,
    /// Whether an effect runs with the engine.
    running: AtomicBool,
    /// Tells the thread to end.
    over: AtomicBool,
    presses: Mutex<Presses>,
    supply: Mutex<Supply>,
    desk: Mutex<Desk>,
    /// The engine, while no effect has it.
    parked: Mutex<Option<Box<Deck>>>,
}

/// The way in for presses.
struct Presses {
    queue: Producer<(Press, u64)>,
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

/// A layer's audio in chunks, shared with the engine.
#[derive(Clone, Default)]
struct Held {
    chunks: Vec<Option<SharedChunk>>,
    frames: u64,
}

/// A layer's audio as it was captured or came with the song, and at the rate
/// it was last played at. It is always converted from the first.
struct Sound {
    first: First,
    /// The rate, and the audio.
    now: Option<(f64, Held)>,
}

/// A layer's audio as it was first had.
enum First {
    /// In chunks, with its rate.
    Chunks(Held, f64),
    /// The song's.
    File(Arc<LayerPcm>),
}

impl Sound {
    /// A layer as the engine made it.
    fn captured(audio: Held, rate: f64) -> Sound {
        Sound {
            first: First::Chunks(audio, rate),
            now: None,
        }
    }

    /// The audio at `rate`, of a layer made at `speed` in a loop of
    /// `frames_exact` frames at `loop_rate`.
    fn at(&mut self, rate: f64, frames_exact: f64, loop_rate: f64, speed: f32) -> Held {
        if let First::Chunks(audio, own) = &self.first {
            if *own == rate {
                self.now = None;
                return audio.clone();
            }
        }
        if let Some((now, audio)) = &self.now {
            if *now == rate {
                return audio.clone();
            }
        }
        let to_rate =
            |pcm: &LayerPcm| Held::new(&layer_at_rate(pcm, frames_exact, loop_rate, speed, rate));
        let audio = match &self.first {
            First::Chunks(audio, own) => to_rate(&audio.pcm(*own)),
            First::File(pcm) => to_rate(pcm),
        };
        match &self.first {
            // The file is not needed any more.
            First::File(pcm) if pcm.rate == rate => {
                self.first = First::Chunks(audio.clone(), rate);
                self.now = None;
            }
            _ => self.now = Some((rate, audio.clone())),
        }
        audio
    }
}

/// What the song calls a layer of the engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Name {
    /// Nothing yet: it is just finished.
    Unlanded(u32),
    /// This.
    Media(MediaId),
    /// Nothing: the song did not take it.
    Refused,
}

/// A layer the engine has. Its audio is in [`Side::sounds`].
#[derive(Clone, Copy)]
struct Known {
    name: Name,
    speed: f32,
    reversed: bool,
    /// Its audio could not be had: it is silent.
    missing: bool,
}

/// What the store knows of one of the engine's loops.
#[derive(Default)]
struct Side {
    /// Its layers from the front, undone ones included.
    known: Vec<Known>,
    /// How many of them sound.
    shown: u16,
    /// The audio of the layers that the engine or the song has. One that the
    /// engine let go of stays until the song does too.
    sounds: BTreeMap<Name, Sound>,
    /// How many finished layers came from the engine.
    told: u32,
    /// What the loop will be when the message on its way is carried out.
    coming: Option<(Vec<Known>, u16)>,
    /// The loop may not be as the song has it.
    unsettled: bool,
    /// The song changed after that message was sent.
    newer: bool,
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

/// How many chunks of 10 minutes there are.
fn limit(rate: f64) -> usize {
    ((LIMIT_SECONDS * rate).ceil() as usize).div_ceil(CHUNK_FRAMES)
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

impl Held {
    /// The audio in new chunks.
    fn new(pcm: &LayerPcm) -> Held {
        Held::of(&LayerAudio::from_samples(&pcm.left, &pcm.right))
    }

    fn of(audio: &LayerAudio) -> Held {
        Held {
            chunks: (0..audio.places())
                .map(|i| audio.chunk(i).cloned())
                .collect(),
            frames: audio.frames(),
        }
    }

    /// Puts a chunk in its place.
    fn put(&mut self, index: usize, chunk: SharedChunk) {
        if self.chunks.len() <= index {
            self.chunks.resize(index + 1, None);
        }
        if let Some(place) = self.chunks.get_mut(index) {
            *place = Some(chunk);
        }
    }

    /// A layer of the same chunks. Only the last is copied: a layer's length
    /// is what was written to it.
    fn layer(&self) -> LayerAudio {
        let frames = usize::try_from(self.frames).unwrap_or(0);
        let mut layer = LayerAudio::with_capacity(frames.div_ceil(CHUNK_FRAMES));
        let Some(last) = frames.checked_sub(1).map(|f| f / CHUNK_FRAMES) else {
            return layer;
        };
        for (i, chunk) in self.chunks.iter().enumerate().take(last) {
            if let Some(chunk) = chunk {
                let _ = layer.give_at(i, Arc::clone(chunk));
            }
        }
        let _ = layer.give_at(last, Chunk::silent());
        let from = (last * CHUNK_FRAMES) as u64;
        let len = frames - last * CHUNK_FRAMES;
        match self.chunks.get(last).and_then(Option::as_ref) {
            Some(chunk) => {
                let sides = (chunk.left.get(..len), chunk.right.get(..len));
                let (l, r) = (sides.0.unwrap_or_default(), sides.1.unwrap_or_default());
                layer.write_run(from, l, r);
            }
            None => {
                layer.write(self.frames - 1, 0.0, 0.0);
            }
        }
        layer
    }

    /// All of it, one sample after another.
    fn pcm(&self, rate: f64) -> LayerPcm {
        let frames = usize::try_from(self.frames).unwrap_or(0);
        let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
        let sides = left
            .chunks_mut(CHUNK_FRAMES)
            .zip(right.chunks_mut(CHUNK_FRAMES));
        for ((l, r), chunk) in sides.zip(&self.chunks) {
            if let Some(chunk) = chunk {
                l.iter_mut().zip(&chunk.left).for_each(|(to, s)| *to = *s);
                r.iter_mut().zip(&chunk.right).for_each(|(to, s)| *to = *s);
            }
        }
        LayerPcm { left, right, rate }
    }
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
        // The song's lowest level is silence.
        level: if row.level_db <= -144.0 {
            0.0
        } else {
            10f32.powf(row.level_db / 20.0)
        },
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

impl Side {
    /// Whether the engine's layers are, from the front, those of `row`.
    /// A silent one whose audio is there now is not.
    fn has(&self, row: &LoopRow) -> bool {
        let same = |(k, l): (&Known, &LoopLayer)| {
            k.name == Name::Media(l.media)
                && k.speed == l.speed
                && k.reversed == l.reversed
                && !(k.missing && self.sounds.contains_key(&k.name))
        };
        row.layers.len() <= self.known.len() && self.known.iter().zip(&row.layers).all(same)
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
                side.known.push(Known {
                    name: Name::Unlanded(token),
                    speed: facts.speed,
                    reversed: facts.reversed,
                    missing: false,
                });
                let sound = Sound::captured(audio, rate);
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
    fn ask(&mut self, busy: &[AtomicBool; 2], held: &AtomicI64) {
        if self.rate.is_none() {
            return;
        }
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
        for ((id, row), busy) in BOTH.into_iter().zip(&song).zip(busy) {
            self.ask_loop(id, row, busy.load(Ordering::Relaxed), held);
        }
        self.song = Some(song);
    }

    /// The same for the layers of one loop. What cannot be done now is tried
    /// again at the next idle.
    fn ask_loop(&mut self, id: LoopId, row: &LoopRow, busy: bool, held: &AtomicI64) {
        let side = self.side(id);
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
        if empty == side.known.is_empty() && side.has(row) {
            if empty || side.shown == row.shown {
                side.unsettled = false;
                return;
            }
            let (layers, told) = (side.known.len() as u16, side.told);
            let coming = (side.known.clone(), row.shown);
            let msg = Msg::Shown {
                id,
                shown: row.shown,
                layers,
                told,
            };
            if self.msgs.push(msg).is_ok() {
                let side = self.side(id);
                side.coming = Some(coming);
                side.newer = false;
            }
            return;
        }
        if busy || self.msgs.is_full() {
            return;
        }
        let Some(rate) = self.rate else {
            return;
        };
        let mut known = Vec::new();
        let mut layers: Box<[Option<LoadedLayer>]> =
            std::iter::repeat_with(|| None).take(MAX_LAYERS).collect();
        for (place, l) in layers.iter_mut().zip(&row.layers) {
            let name = Name::Media(l.media);
            let sound = self.side(id).sounds.get_mut(&name);
            let audio = sound.map(|s| s.at(rate, row.frames_exact, row.rate, l.speed));
            known.push(Known {
                name,
                speed: l.speed,
                reversed: l.reversed,
                missing: audio.is_none(),
            });
            *place = Some(LoadedLayer {
                audio: audio.unwrap_or_default().layer(),
                speed: l.speed,
                reversed: l.reversed,
            });
        }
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
        let told = self.side(id).told;
        held.fetch_add(chunks, Ordering::AcqRel);
        let msg = Msg::Load {
            id,
            shown,
            told,
            loop_,
        };
        if let Err(PushError::Full(_)) = self.msgs.push(msg) {
            held.fetch_sub(chunks, Ordering::AcqRel);
            return;
        }
        let side = self.side(id);
        side.coming = Some((known, shown));
        side.newer = false;
    }

    /// Takes the loops over into an engine at another rate.
    fn convert(&mut self, taken: &mut [Option<Taken>; 2], from: f64, to: f64) {
        for (side, taken) in self.sides.iter_mut().zip(taken) {
            side.told = 0;
            side.coming = None;
            side.unsettled = true;
            let Some(taken) = taken else {
                continue;
            };
            let layers = taken.loop_.layers.iter().flatten().count();
            side.known.truncate(layers);
            let exact = taken.loop_.frames_exact;
            let mut layers: Box<[Option<LoadedLayer>]> =
                std::iter::repeat_with(|| None).take(MAX_LAYERS).collect();
            let old = taken.loop_.layers.iter().zip(layers.iter_mut());
            for (i, (old, place)) in old.enumerate() {
                let Some(old) = old else {
                    continue;
                };
                // A missing one stays silent, and one that the song did not
                // take becomes so.
                let name = side.known.get(i).map(|k| k.name);
                let sound = name.and_then(|n| side.sounds.get_mut(&n));
                let audio = sound.map(|s| s.at(to, exact, from, old.speed));
                *place = Some(LoadedLayer {
                    audio: audio.unwrap_or_default().layer(),
                    speed: old.speed,
                    reversed: old.reversed,
                });
            }
            taken.loop_.layers = layers;
            taken.loop_.frames_exact = exact * (to / from);
        }
    }
}

impl Shared {
    /// Takes the engine back from an effect that is over.
    pub fn park(&self, deck: Box<Deck>) {
        *lock(&self.parked) = Some(deck);
        self.running.store(false, Ordering::Release);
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
        if self.busy.iter().any(|b| b.load(Ordering::Relaxed)) {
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
            self.top_up();
            // The main thread has it: then that does this.
            if let Ok(mut desk) = self.desk.try_lock() {
                desk.collect(&self.held);
            }
            match self.next_look(&mut seen) {
                Some(soon) => std::thread::park_timeout(soon),
                None => std::thread::park(),
            }
        }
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
    /// Two empty loops. It starts no thread and holds no audio memory before
    /// the first press.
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
        let deck = Deck::new(Ends {
            presses: presses_out,
            msgs: msgs_out,
            chunks: chunks_out,
            layers: layers_out,
            back,
        });
        LoopStore {
            shared: Arc::new(Shared {
                board: Board::new(),
                busy: [AtomicBool::new(false), AtomicBool::new(false)],
                blocks: AtomicU32::new(0),
                taken: AtomicU32::new(0),
                pressed: AtomicU32::new(0),
                held: AtomicI64::new(0),
                running: AtomicBool::new(false),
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
                parked: Mutex::new(Some(Box::new(deck))),
            }),
            thread: Mutex::new(None),
        }
    }

    /// Takes a press made at `host_time_ns` (0: now). It is carried out in
    /// the next block, as if it had come at its time. False if 64 wait
    /// already. Any thread but the audio thread: the first press of a loop
    /// brings the memory for its recording.
    ///
    /// The song must hear of a Clear too: until [`LoopStore::show`] is given
    /// a set without the loop, the store may bring it back.
    pub fn press(&self, p: Press, host_time_ns: u64) -> bool {
        if matches!(p, Press::Loop(_)) {
            self.shared.top_up();
        }
        {
            let mut presses = lock(&self.shared.presses);
            if presses.queue.push((p, host_time_ns)).is_err() {
                return false;
            }
            presses.last = Some(Instant::now());
            self.shared.pressed.fetch_add(1, Ordering::AcqRel);
        }
        self.wake();
        true
    }

    /// Has the thread look at once; starts it the first time.
    fn wake(&self) {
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
    pub fn show(&self, set: &LoopSet, audio: &dyn Fn(MediaId) -> Option<Arc<LayerPcm>>) {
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
            let known = &side.known;
            side.sounds.retain(|name, _| {
                matches!(name, Name::Unlanded(_))
                    || known.iter().any(|k| k.name == *name)
                    || row.layers.iter().any(|l| Name::Media(l.media) == *name)
            });
            for l in &row.layers {
                let name = Name::Media(l.media);
                if side.sounds.contains_key(&name) {
                    continue;
                }
                if let Some(pcm) = audio(l.media) {
                    let first = First::File(pcm);
                    side.sounds.insert(name, Sound { first, now: None });
                }
            }
        }
        desk.song = Some(set.loops.clone());
        desk.ask(&shared.busy, &shared.held);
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
        let desk = &mut *lock(&shared.desk);
        desk.collect(&shared.held);
        desk.ask(&shared.busy, &shared.held);
        if shared.busy.iter().any(|b| b.load(Ordering::Relaxed)) {
            // The thread's work, should it be late.
            shared.top_up();
        }
        desk.events.drain(..).collect()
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
        self.shared.board.read()
    }

    /// Ends all recordings of a looper whose effect no longer runs (its slot
    /// was removed, or the song closes), as if pressed when it stopped:
    /// [`LoopStore::events`] then gives their layers. False, and nothing
    /// happens, while the effect runs.
    pub fn finish(&self) -> bool {
        let shared = &*self.shared;
        let desk = &mut *lock(&shared.desk);
        let mut parked = lock(&shared.parked);
        let Some(deck) = parked.as_mut() else {
            return false;
        };
        shared.settle(deck, desk);
        shared.idle();
        true
    }

    /// How many spare chunks the engine has. For tests.
    #[doc(hidden)]
    pub fn spare_chunks(&self) -> usize {
        let supply = lock(&self.shared.supply);
        SPARE_CHUNKS - supply.chunks.slots()
    }

    /// The engine for an effect that starts at `rate`, with its loops. None
    /// while another effect still has it.
    pub(super) fn start(&self, rate: f64, max_frames: usize) -> Option<Box<Deck>> {
        let shared = &*self.shared;
        let desk = &mut *lock(&shared.desk);
        let mut deck = lock(&shared.parked).take()?;
        if deck.engine.is_none() || deck.rate != rate {
            self.change_rate(&mut deck, desk, rate, max_frames);
        }
        desk.rate = Some(rate);
        if shared.pressed.load(Ordering::Acquire) > 0 {
            // One may wait to record in the first block.
            shared.top_up();
        }
        shared.running.store(true, Ordering::Release);
        desk.ask(&shared.busy, &shared.held);
        if let Some(thread) = &*lock(&self.thread) {
            // Presses may wait.
            thread.thread().unpark();
        }
        Some(deck)
    }

    /// Gives `deck` an engine at `rate` that plays the same loops.
    fn change_rate(&self, deck: &mut Deck, desk: &mut Desk, rate: f64, max_frames: usize) {
        let shared = &*self.shared;
        let from = deck.rate;
        let passed = shared.settle(deck, desk);
        // What was still asked of the old engine is asked again of the new.
        while let Ok(msg) = deck.ends.msgs.pop() {
            if let Msg::Load { loop_, .. } = msg {
                shared.held.fetch_sub(count_all(&loop_), Ordering::AcqRel);
            }
        }
        let mut taken = deck.take_loops(passed);
        desk.collect(&shared.held);
        let had: i64 = taken.iter().flatten().map(|t| count_all(&t.loop_)).sum();
        desk.convert(&mut taken, from, rate);
        let has: i64 = taken.iter().flatten().map(|t| count_all(&t.loop_)).sum();
        shared.held.fetch_add(has - had, Ordering::AcqRel);
        desk.sent = desk.wanted;
        // The old engine goes with the two chunks that each loop may have
        // kept back, so what is held is counted afresh.
        drop(deck.replace(rate, max_frames, &desk.sent, taken));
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

    /// Whether the engine is here, for an effect to take.
    pub(super) fn is_parked(&self) -> bool {
        lock(&self.shared.parked).is_some()
    }
}

impl Shared {
    /// No loop records any more.
    fn idle(&self) {
        for busy in &self.busy {
            busy.store(false, Ordering::Relaxed);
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
        let deck = store.start(48_000.0, 512).unwrap();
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
        shared.park(deck);
        assert_eq!(next_look(), None, "no effect runs");
    }
}
