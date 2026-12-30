//! `core-host`: the plugin abstraction (spec §5) and its platform-neutral
//! hosts. A plugin is a main-thread [`PluginInstance`] plus the real-time
//! [`AudioProcessor`] it hands out when activated (Plan Ruling 1);
//! [`adapt`] wraps processors as the engine's inserts and instruments.
//!
//! `unsafe` blocks and impls live only in `clap/ffi.rs`, `vst3/ffi.rs` and
//! `vst3/process_ffi.rs` (the VST3 processor's), with a `// SAFETY:`
//! comment each. The one `unsafe fn` elsewhere,
//! [`ParentView::new`], only declares a contract (its `# Safety` section)
//! and contains no `unsafe` code. Everything marked `// RT` must not
//! allocate, lock or block.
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

pub mod adapt;
pub mod builtin;
pub mod bundled;
pub mod catalog;
pub mod clap;
pub mod error;
pub mod host;
pub mod info;
pub mod instance;
pub mod process;
pub mod queue;
pub mod run_loop;
pub mod scan;
pub mod shelf;
pub mod sound;
pub mod trace;
pub mod vst3;

pub use error::HostError;
pub use host::{
    GESTURE_TIMEOUT, Gesture, IdleReport, OWN_CHANGE_LABEL, OWN_CHANGE_QUIET, PluginHost, SlotState,
};
pub use info::{AudioPortInfo, ParamInfo, PluginInfo, PluginKind, PortRole, Tail};
pub use instance::{
    AudioProcessor, InstanceEvents, LoadRequest, OfflineRender, ParentView, PluginEditor,
    PluginFormat, PluginInstance, PrepareJob, Prepared, Presets, editor_platform,
};
pub use process::{
    MAX_EVENTS, MAX_PARAM_EVENTS, MidiEvent, ParamChange, ParamEvent, ParamOut, ProcessCtx,
};
#[cfg(unix)]
pub use run_loop::{FdFlags, run_loop_fds};
pub use run_loop::{MAX_TIMERS, RunLoopCalls, run_loop_calls, run_loop_pump, run_loop_tick};
pub use scan::default_plugin_folders;
pub use sound::{Sound, SoundError};
pub use vst3::vst3_arch_folder;
