//! `platform-windows`: the system services the shared code calls on
//! Windows.
//!
//! - [`move_to_trash`]: the Recycle Bin, through `SHFileOperationW`.
//! - [`reveal`]: shows a file selected in Explorer.
//! - [`mark_main_thread`] and [`is_main_thread`]: Windows has no "main
//!   thread" of its own to ask about, so the app records it at startup.
//! - [`open::open_with_default`]: opens a file with the app Windows chose for it.
//! - [`window::show_error`]: a message box for a failure before any window;
//!   [`window::create_container`] and the rest: the plug-in editor's container.
//! - [`utc_offset_at`]: the local time zone's offset at an instant.
//!
//! - [`clock`], [`rt`] and [`permission`]: the QPC clock, MMCSS workers and
//!   the microphone setting.
//! - `hal` and `wasapi`: live audio through WASAPI, shared mode
//!   (Windows only).
//! - `midi` and [`winmm`]: MIDI in and out through WinMM (`midi` is
//!   Windows only).
//!
//! - `sinks`: the sink factory, MIDI out and the Built-in Synth (Windows only).
//! - `console`: Ctrl+C and Ctrl+Break in a console program (Windows only).
//!
//! All `unsafe` lives in `open.rs`, `trash.rs`, `time.rs`, `window.rs`, `clock.rs`, `rt.rs`,
//! `permission.rs`, `console.rs`, `wasapi/com.rs`, `wasapi/backend.rs` and `winmm/api.rs`, with a
//! `// SAFETY:` comment per block.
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

pub mod clock;
#[cfg(windows)]
pub mod console;
#[cfg(windows)]
pub mod hal;
mod main_thread;
#[cfg(windows)]
pub mod midi;
#[cfg(windows)]
pub mod open;
pub mod permission;
#[cfg(windows)]
mod reveal;
pub mod rt;
#[cfg(windows)]
pub mod sinks;
#[cfg(windows)]
mod time;
#[cfg(windows)]
mod trash;
pub mod wasapi;
#[cfg(windows)]
pub mod window;
pub mod winmm;

pub use main_thread::{is_main_thread, main_thread_marked, mark_main_thread};
#[cfg(windows)]
pub use reveal::reveal;
#[cfg(windows)]
pub use time::utc_offset_at;
#[cfg(windows)]
pub use trash::move_to_trash;
