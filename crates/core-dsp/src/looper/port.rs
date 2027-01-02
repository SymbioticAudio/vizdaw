//! What goes into and out of the loop engine: facts about the song,
//! timed presses, memory, and loops as the song holds them.

use super::clock::{Grid, LengthSpec};
use super::memory::{LayerAudio, SharedChunk};
use super::rules::{LoopId, LoopState, Press};

/// The most layers one loop can have.
pub const MAX_LAYERS: usize = 128;

/// The song and the device at one block's first frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlockFacts {
    /// Device frames since the engine started. It moves while the song is
    /// stopped, and over blocks that were skipped.
    pub run: u64,
    /// Whether the song is playing.
    pub playing: bool,
    /// The song's position, in quarter notes.
    pub beats: f64,
    /// The bar line at or before `beats`, in quarter notes.
    pub bar_start_beats: f64,
    /// The tempo and meter there.
    pub grid: Grid,
    /// The position moved since the last block other than by playing.
    pub jumped: bool,
    /// The song started with this block.
    pub song_started: bool,
    /// The song stopped with this block.
    pub song_stopped: bool,
    /// How much later the input is read, for what was played live. Taken when
    /// a recording or an overdub starts, and kept within 0 and 1 second.
    pub shift: Shifts,
    /// How many frames after `run` the sound of this place in the song comes
    /// by here. The loops are timed by that. If it changes while the song
    /// plays, they move with it.
    pub arrival: u64,
}

/// Where the sound comes from that a loop records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopSource {
    /// Tracks the song plays.
    Playback,
    /// An audio input that is heard.
    LiveAudio,
    /// An instrument that is played.
    LiveInstrument,
}

/// How many frames after its place in the loop each kind of live sound comes
/// in. What the song plays comes in on its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Shifts {
    /// For [`LoopSource::LiveAudio`].
    pub audio: i64,
    /// For [`LoopSource::LiveInstrument`].
    pub instrument: i64,
}

impl Shifts {
    /// The one for `source`. // RT
    pub fn of(&self, source: LoopSource) -> i64 {
        match source {
            LoopSource::Playback => 0,
            LoopSource::LiveAudio => self.audio,
            LoopSource::LiveInstrument => self.instrument,
        }
    }
}

/// A press and the run frame at which it happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimedPress {
    /// What was pressed.
    pub press: Press,
    /// When, in run frames; it may be in the past.
    pub run: u64,
    /// What there is to record, should it start a recording.
    pub source: LoopSource,
}

/// How a layer was made.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayerFacts {
    /// The loop's first layer, which made its length.
    pub first: bool,
    /// The length setting the loop was made with. A [`LoadedLoop`] does not
    /// say: an overdub on it has [`super::Unit::Bars`] and 0 here, and 4 as
    /// `beats_per_bar`.
    pub spec: LengthSpec,
    /// The loop's length in beats of the meter with Half off. None for a
    /// free loop, and for an odd number of beats made with Half on.
    pub beats: Option<u32>,
    /// The loop's exact length in frames with Half off: what
    /// [`LoadedLoop::frames_exact`] takes back.
    pub frames_exact: f64,
    /// The tempo the loop was made at.
    pub bpm: f64,
    /// How many of the layer's frames pass per output frame with Half off:
    /// 1, or 2 if it was made with Half on.
    pub speed: f32,
    /// Whether the loop was reversed when the layer was made.
    pub reversed: bool,
    /// The loop's distance from the looper's origin, in quarter notes.
    pub offset_beats: f64,
    /// The meter's numerator at the loop's start.
    pub beats_per_bar: u16,
}

/// What the engine hands to its host.
pub enum Out {
    /// A chunk of a layer that will not be written again. A chunk that is
    /// never sent is silent.
    LayerChunk {
        /// The layer.
        layer: u32,
        /// The chunk's place in the layer.
        index: u32,
        /// The audio, shared with the engine.
        chunk: SharedChunk,
    },
    /// A layer is finished; all its chunks were sent.
    LayerDone {
        /// The layer.
        layer: u32,
        /// The loop it belongs to.
        id: LoopId,
        /// Its length. The last chunk may hold other samples after it.
        frames: u64,
        /// How it was made.
        facts: LayerFacts,
    },
    /// A layer of which chunks were sent will not be finished.
    LayerDropped {
        /// The layer.
        layer: u32,
    },
    /// Audio the engine has let go of, to be freed off the audio thread.
    Retired(LayerAudio),
    /// The memory, or the places for layers, ran out while this loop was
    /// recording.
    Full(LoopId),
    /// What [`super::LoopEngine::view`] gives has changed, other than the
    /// position.
    Changed,
}

/// The engine's host, as the audio thread sees it. No method may allocate,
/// free, lock or block.
pub trait Port {
    /// A silent chunk; None when the memory is used up. // RT
    fn chunk(&mut self) -> Option<SharedChunk>;
    /// An empty layer with places for the longest loop. // RT
    fn layer(&mut self) -> Option<LayerAudio>;
    /// Takes `o`, or gives it back to be offered again next block. // RT
    fn send(&mut self, o: Out) -> Result<(), Out>;
}

/// A loop as the song holds it.
pub struct LoadedLoop {
    /// The layers from the front, undone ones included. The list should
    /// have [`MAX_LAYERS`] places: an overdub needs a free one. For a layer
    /// whose audio is missing, put an empty [`LayerAudio`] in its place.
    pub layers: Box<[Option<LoadedLayer>]>,
    /// The length in beats of the meter with Half off; None if it is free.
    pub len_beats: Option<u32>,
    /// The exact length in frames with Half off.
    pub frames_exact: f64,
    /// The tempo it was made at.
    pub bpm: f64,
    /// Its distance from the looper's origin, in quarter notes.
    pub offset_beats: f64,
    /// Whether the song's Play starts it.
    pub on: bool,
}

/// One layer of a [`LoadedLoop`].
pub struct LoadedLayer {
    /// The audio, as it was played.
    pub audio: LayerAudio,
    /// As [`LayerFacts::speed`].
    pub speed: f32,
    /// As [`LayerFacts::reversed`].
    pub reversed: bool,
}

/// One loop as its card shows it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoopView {
    /// What it is doing.
    pub state: LoopState,
    /// Whether the song's Play starts it.
    pub on: bool,
    /// How far round the loop it is, 0 to 1. While recording to a known
    /// end, how far towards it.
    pub position: f32,
    /// How many layers it has, undone ones included.
    pub layers: u16,
    /// How many of them sound.
    pub shown: u16,
    /// The length in beats of the meter as it sounds now, so doubled by
    /// Half. None for a free loop.
    pub len_beats: Option<u32>,
    /// The length in frames as it sounds now; while recording, so far.
    pub frames: u64,
    /// The tempo it was recorded at.
    pub bpm: f64,
    /// Its distance from the looper's origin, in quarter notes.
    pub offset_beats: f64,
}
