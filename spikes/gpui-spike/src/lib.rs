//! Throwaway GPUI spike for 27.1.0 phase 0 (see README.md).
// The control channel's own error type is large (core_control::ControlError).
#![allow(clippy::result_large_err)]
pub mod control;
pub mod frame_stats;
pub mod meters;
pub mod mixer;
pub mod plugin_window;
pub mod registry;
pub mod shell;
pub mod text_input;
