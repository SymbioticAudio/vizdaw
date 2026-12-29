//! The looper's host-neutral parts (looper design): for now its clock
//! arithmetic and its memory.

mod clock;
mod memory;

pub use clock::{Grid, LengthSpec, Unit, meet_beats, round_start, rounded_beats};
pub use memory::{CHUNK_FRAMES, Chunk, Holding, LayerAudio, LayerPcm, SharedChunk};
