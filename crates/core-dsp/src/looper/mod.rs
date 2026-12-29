//! The looper's host-neutral parts (looper design): for now its clock
//! arithmetic.

mod clock;

pub use clock::{Grid, LengthSpec, Unit, meet_beats, round_start, rounded_beats};
