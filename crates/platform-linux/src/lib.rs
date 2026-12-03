//! `platform-linux`: live audio through PipeWire and MIDI through the ALSA
//! sequencer.
//!
//! `libpipewire-0.3.so.0` and `libasound.so.2` are opened at run time
//! through declarations of our own: nothing links them, the app starts
//! without them, and the crate builds and is tested on the Mac too.
//! `tests/ffi_headers.rs` compares the declarations with the installed
//! headers (`docs/testing/linux-audio-build.md`).
//!
//! All `unsafe` lives in `pipewire/ffi.rs`, `pipewire/client.rs`,
//! `pipewire/backend.rs`, `seq/ffi.rs` (there also through `cabi.rs`'s
//! `functions!`), `seq/api.rs`, `cycle.rs`, `rt.rs` and `clock.rs`, with a
//! `// SAFETY:` comment per block.
#![cfg(unix)]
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

pub mod cabi;
pub mod clock;
pub mod cycle;
pub mod hal;
pub mod midi;
pub mod permission;
pub mod pipewire;
pub mod rt;
pub mod seq;
pub mod sinks;
#[cfg(feature = "test-daemon")]
pub mod testing;
