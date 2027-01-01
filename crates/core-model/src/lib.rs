//! `core-model`: the VizDAW project model.
//!
//! A pure-Rust crate holding a VizDAW project and every edit that can be made
//! to it. It has no audio, MIDI I/O, UI or OS dependencies. All edits are
//! [`command::Command`] values applied by the pure function
//! [`command::apply`]; documents are immutable values that share structure.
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

pub mod arc_map;
pub mod automation;
pub mod command;
pub mod crossfade;
pub mod diff;
pub mod document;
pub mod error;
pub mod event;
pub mod file;
pub mod format;
pub mod groups;
pub mod history;
pub mod ids;
pub mod input_fx;
pub mod lane;
pub mod learn;
pub mod lock;
pub mod looper;
pub mod marks;
pub mod meter;
pub mod midi_region;
pub mod mixer;
pub mod mixer_rules;
pub mod modify;
pub mod mpe;
pub mod pattern;
pub mod placement;
pub mod query;
pub mod rule;
pub mod rules;
pub mod selection;
pub mod sequence;
pub mod shape;
pub mod state;
pub mod strip;
pub mod tempo;
pub mod thin;
pub mod time;

pub use error::{ModelError, Result};
