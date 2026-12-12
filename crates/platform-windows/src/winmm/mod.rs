//! MIDI through WinMM: the parts that are plain Rust (names, the send
//! rings, unpacking what an input hands over) build and are tested on every
//! system; the calls themselves (`api`) are Windows-only.

#[cfg(windows)]
pub(crate) mod api;
pub mod inbox;
pub mod names;
pub mod outbox;
