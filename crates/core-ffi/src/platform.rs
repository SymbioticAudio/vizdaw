//! The live platform by one name on every system (host track H3): CoreAudio,
//! CoreMIDI and the Mac's real-time threads on macOS; PipeWire, the ALSA
//! sequencer and Linux's real-time threads on Linux; WASAPI (shared mode),
//! WinMM and MMCSS threads on Windows. The three crates have these modules
//! with the same functions. Other systems have no live platform: there the
//! host says so and `VIZDAW_AUDIO=offline` plays.

#[cfg(target_os = "linux")]
pub use platform_linux::{hal, midi, permission, rt, sinks};
#[cfg(target_os = "macos")]
pub use platform_macos::{hal, midi, permission, rt, sinks};
#[cfg(windows)]
pub use platform_windows::{hal, midi, permission, rt, sinks};

/// The audio device's backend.
#[cfg(target_os = "macos")]
pub(crate) type LiveBackend = hal::CoreAudioBackend;
/// The audio device's backend.
#[cfg(target_os = "linux")]
pub(crate) type LiveBackend = hal::PipeWireBackend;
/// The audio device's backend.
#[cfg(windows)]
pub(crate) type LiveBackend = hal::WasapiBackend;

/// The render workers' real-time platform.
#[cfg(target_os = "linux")]
pub(crate) use platform_linux::rt::LinuxRtPlatform as LivePlatform;
/// The render workers' real-time platform.
#[cfg(target_os = "macos")]
pub(crate) use platform_macos::rt::MacRtPlatform as LivePlatform;
/// The render workers' real-time platform.
#[cfg(windows)]
pub(crate) use platform_windows::rt::WindowsRtPlatform as LivePlatform;

/// The engine's MIDI and instrument sinks.
#[cfg(target_os = "linux")]
pub(crate) use platform_linux::sinks::LinuxSinks as LiveSinks;
/// The engine's MIDI and instrument sinks.
#[cfg(target_os = "macos")]
pub(crate) use platform_macos::sinks::MacSinks as LiveSinks;
/// The engine's MIDI and instrument sinks.
#[cfg(windows)]
pub(crate) use platform_windows::sinks::WindowsSinks as LiveSinks;
