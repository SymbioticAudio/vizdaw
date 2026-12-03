//! The live platform by one name on both systems, as `core-ffi`'s: CoreAudio,
//! CoreMIDI and the Mac's real-time threads on macOS; PipeWire, the ALSA
//! sequencer and Linux's real-time threads on Linux.

#[cfg(target_os = "linux")]
pub use platform_linux::{hal, midi, rt};
#[cfg(target_os = "macos")]
pub use platform_macos::{hal, midi, rt};

/// The audio device's backend.
#[cfg(target_os = "macos")]
pub type LiveBackend = hal::CoreAudioBackend;
/// The audio device's backend.
#[cfg(target_os = "linux")]
pub type LiveBackend = hal::PipeWireBackend;

#[cfg(target_os = "linux")]
pub use platform_linux::rt::LinuxRtPlatform as LivePlatform;
#[cfg(target_os = "macos")]
pub use platform_macos::rt::MacRtPlatform as LivePlatform;

#[cfg(target_os = "linux")]
pub use platform_linux::sinks::LinuxSinks as LiveSinks;
#[cfg(target_os = "macos")]
pub use platform_macos::sinks::MacSinks as LiveSinks;
