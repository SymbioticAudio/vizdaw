//! `platform-macos`: CoreAudio HAL output, CoreMIDI output and Apple's DLS
//! synth as the built-in synth, implementing `core-engine`'s backend traits,
//! and the Audio Unit plugin host (`au`).
//!
//! All `unsafe` lives in `hal.rs`, `dls.rs`, `midi.rs`, `rt.rs`,
//! `media.rs`, `trash.rs`, `permission.rs`, `plist.rs`, `peer.rs`,
//! `editor.rs` and `au/ffi.rs`, with a `// SAFETY:` comment per block.
#![cfg(target_os = "macos")]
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

pub mod au;
pub mod dls;
pub mod editor;
pub mod hal;
pub mod media;
pub mod midi;
pub mod peer;
pub mod permission;
pub mod plist;
pub mod rt;
pub mod sinks;
pub mod trash;
