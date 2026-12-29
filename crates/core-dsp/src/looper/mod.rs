//! The looper's host-neutral parts (looper design): for now its clock
//! arithmetic, its memory and its button rules.

mod clock;
mod memory;
mod rules;

pub use clock::{Grid, LengthSpec, Unit, meet_beats, round_start, rounded_beats};
pub use memory::{CHUNK_FRAMES, Chunk, Holding, LayerAudio, LayerPcm, SharedChunk};
pub use rules::{Act, Acts, LoopId, LoopState, Options, Press, Rules, StopAt};
