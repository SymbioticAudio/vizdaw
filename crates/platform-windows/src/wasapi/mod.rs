//! The WASAPI audio backend. The model, the stream plan and the period
//! render are plain Rust and build everywhere, so every system tests them;
//! the COM calls that use them are Windows-only.

#[cfg(windows)]
pub mod backend;
#[cfg(windows)]
pub mod com;
pub mod model;
pub mod period;
pub mod plan;
