//! The looper's host-neutral parts (looper design): the loop engine, and
//! what it is made of.
//!
//! - `clock`, `place`: arithmetic of beats, lengths and rounds.
//! - `song`: the beats to count by. `rules`: what a press means.
//! - `memory`: chunks, layers and the last 2 seconds of input.
//! - `tape`: one loop, with `capture` (recording) and `playback`.
//! - `port`, `outbox`: what goes in and out.
//! - `engine`: puts them together, block by block.

mod capture;
mod clock;
mod engine;
mod held;
mod memory;
mod outbox;
mod place;
mod playback;
mod port;
mod rules;
mod song;
mod tape;

pub use clock::{Grid, LengthSpec, Unit, meet_beats, round_start, rounded_beats};
pub use engine::{LoopEngine, LoopOut};
pub use memory::{CHUNK_FRAMES, Chunk, Holding, LayerAudio, LayerPcm, SharedChunk};
pub use port::{
    BlockFacts, LayerFacts, LoadedLayer, LoadedLoop, LoopSource, LoopView, MAX_LAYERS, Out, Port,
    Shifts, TimedPress,
};
pub use rules::{Act, Acts, LoopId, LoopState, Options, Press, Rules, StopAt};
