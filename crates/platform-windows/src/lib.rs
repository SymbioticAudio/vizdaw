//! `platform-windows`: the system services the shared code calls on
//! Windows.
//!
//! - [`move_to_trash`]: the Recycle Bin, through `SHFileOperationW`.
//! - [`reveal`]: shows a file selected in Explorer.
//! - [`mark_main_thread`] and [`is_main_thread`]: Windows has no "main
//!   thread" of its own to ask about, so the app records it at startup.
//! - [`utc_offset_at`]: the local time zone's offset at an instant.
//!
//! Audio, MIDI and the microphone permission are not here yet: core-ffi
//! says "audio is not available on Windows yet" instead.
//!
//! All `unsafe` lives in `trash.rs` and `time.rs`, with a `// SAFETY:`
//! comment per block.
#![deny(missing_docs)]

mod main_thread;
#[cfg(windows)]
mod reveal;
#[cfg(windows)]
mod time;
#[cfg(windows)]
mod trash;

pub use main_thread::{is_main_thread, main_thread_marked, mark_main_thread};
#[cfg(windows)]
pub use reveal::reveal;
#[cfg(windows)]
pub use time::utc_offset_at;
#[cfg(windows)]
pub use trash::move_to_trash;
