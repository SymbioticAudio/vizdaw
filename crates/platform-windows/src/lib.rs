//! `platform-windows`: the system services the shared code calls on
//! Windows.
//!
//! - [`move_to_trash`]: the Recycle Bin, through `SHFileOperationW`.
//! - [`reveal`]: shows a file selected in Explorer.
//! - [`mark_main_thread`] and [`is_main_thread`]: Windows has no "main
//!   thread" of its own to ask about, so the app records it at startup.
//! - [`open::open_with_default`]: opens a file with the app Windows chose for it.
//! - [`window::show_error`]: a message box for a failure before any window.
//! - [`utc_offset_at`]: the local time zone's offset at an instant.
//!
//! Audio, MIDI and the microphone permission are not here yet: core-ffi
//! says "audio is not available on Windows yet" instead.
//!
//! All `unsafe` lives in `open.rs`, `trash.rs`, `time.rs` and `window.rs`, with a `// SAFETY:`
//! comment per block.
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

mod main_thread;
#[cfg(windows)]
pub mod open;
#[cfg(windows)]
mod reveal;
#[cfg(windows)]
mod time;
#[cfg(windows)]
mod trash;
pub mod wasapi;
#[cfg(windows)]
pub mod window;

pub use main_thread::{is_main_thread, main_thread_marked, mark_main_thread};
#[cfg(windows)]
pub use reveal::reveal;
#[cfg(windows)]
pub use time::utc_offset_at;
#[cfg(windows)]
pub use trash::move_to_trash;
