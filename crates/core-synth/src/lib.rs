//! `core-synth`: the Built-in Synth off macOS (plan H5): a General MIDI
//! SoundFont player wrapped as an engine [`InstrumentNode`].
//!
//! [`InstrumentNode`]: core_engine::backend::InstrumentNode
#![deny(missing_docs)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic
    )
)]

mod node;
#[cfg(feature = "testing")]
pub mod testing;

pub use node::GmSynth;
pub use rustysynth::SoundFont;
