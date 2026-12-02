//! Co-Producer's platform seams (slice 10l): the support folder, the
//! socket's sink and peer, the facts about the processes that ask, and
//! where the standing approvals are kept: the platform's password
//! store, and memory under test hooks.
//!
//! The Linux modules are compiled on Linux only and kept thin: every
//! parser and rule they use lives in a module built on both platforms
//! (`vizdaw_app::co_producer::clients`, [`secret`]).

#[cfg(target_os = "linux")]
pub mod facts_linux;
#[cfg(target_os = "macos")]
pub mod facts_macos;
pub mod live;
#[cfg(target_os = "macos")]
pub mod menu_probe_macos;
#[cfg(target_os = "linux")]
pub mod peer_linux;
pub mod press;
pub mod probe;
pub mod secret;
#[cfg(target_os = "linux")]
pub mod store_linux;
#[cfg(target_os = "macos")]
pub mod store_macos;
