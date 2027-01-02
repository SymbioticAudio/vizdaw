//! MIDI note input (plan 4c, Plan Ruling 11): notes played on any MIDI
//! source, for the list editor's "play a note to enter it" and step entry
//! (plan 4f, which also needs the note-offs to tell a chord). Recording
//! proper is sub-project 5.

use crate::error::VizError;
use crate::guard::{ffi_guard, lock};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

/// A note-on or note-off played on a MIDI source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Record)]
pub struct NoteInRow {
    /// Note number 0–127.
    pub pitch: u8,
    /// 16-bit velocity (MIDI 2.0 upscale of the 7-bit one); 0 for an off.
    pub velocity: u16,
    /// MIDI channel 0–15.
    pub channel: u8,
    /// A note-on (false: a note-off, plan 4f).
    #[uniffi(default = true)]
    pub on: bool,
}

/// How many notes are kept until taken (the newest win).
pub const CAPACITY: usize = 256;

type Queue = Arc<Mutex<VecDeque<NoteInRow>>>;

/// A MIDI 1.0 velocity as 16 bits by the MIDI 2.0 min-center-max rule.
pub fn upscale_velocity(v: u8) -> u16 {
    let v = u16::from(v & 0x7F);
    let shifted = v << 9;
    if v <= 64 {
        return shifted;
    }
    let rep = v & 0x3F;
    shifted | (rep << 3) | (rep >> 3)
}

/// The note-on or note-off in a MIDI 1.0 message (a note-on with velocity
/// 0 is a note-off).
pub fn note_event(bytes: &[u8]) -> Option<NoteInRow> {
    match bytes {
        [s, p, v] if s & 0xF0 == 0x90 && *v > 0 => Some(NoteInRow {
            pitch: p & 0x7F,
            velocity: upscale_velocity(*v),
            channel: s & 0x0F,
            on: true,
        }),
        [s, p, _] if s & 0xF0 == 0x80 || s & 0xF0 == 0x90 => Some(NoteInRow {
            pitch: p & 0x7F,
            velocity: 0,
            channel: s & 0x0F,
            on: false,
        }),
        _ => None,
    }
}

/// The system's listener and the test hooks push.
#[cfg(any(
    target_os = "macos",
    target_os = "linux",
    windows,
    feature = "test-hooks"
))]
fn push(q: &Queue, bytes: &[u8]) {
    if let Some(n) = note_event(bytes) {
        let mut q = lock(q);
        if q.len() >= CAPACITY {
            q.pop_front();
        }
        q.push_back(n);
    }
}

/// A message from source `port`: what surfaces and learned maps take stays
/// out of note input and step entry (plan 5f-1 Ruling 17).
#[cfg(any(
    target_os = "macos",
    target_os = "linux",
    windows,
    feature = "test-hooks"
))]
fn hear(q: &Queue, port: core_engine::input::SourceKey, bytes: &[u8]) {
    if !crate::surfaces::takes(port, bytes) {
        push(q, bytes);
    }
}

/// Notes played on MIDI sources (the app makes one).
#[derive(uniffi::Object)]
pub struct NoteInput {
    queue: Queue,
    #[cfg(any(
        target_os = "macos",
        all(target_os = "linux", not(feature = "test-hooks")),
        all(windows, not(feature = "test-hooks"))
    ))]
    listener: Mutex<Option<crate::platform::midi::SourceListener>>,
}

/// Connects a listener of its own to every source. On Linux and Windows
/// test builds connect nothing (preflight F8): there the system's MIDI is
/// the real one.
#[cfg(any(
    target_os = "macos",
    all(target_os = "linux", not(feature = "test-hooks")),
    all(windows, not(feature = "test-hooks"))
))]
fn listen(input: &NoteInput) -> Result<u32, VizError> {
    // Drop the old connection first: one client at a time.
    *lock(&input.listener) = None;
    let q = Arc::clone(&input.queue);
    // Through `SourceListener`, which knows each message's port.
    let l = crate::platform::midi::SourceListener::connect_all(
        "VizDAW Note Input",
        Box::new(move |port, _: u64, b: &[u8]| {
            // A panic must not unwind into the system's MIDI thread.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                hear(&q, port, b);
            }));
        }),
    )?;
    let n = u32::try_from(l.sources().len()).unwrap_or(u32::MAX);
    *lock(&input.listener) = Some(l);
    Ok(n)
}

#[cfg(not(any(
    target_os = "macos",
    all(target_os = "linux", not(feature = "test-hooks")),
    all(windows, not(feature = "test-hooks"))
)))]
fn listen(_: &NoteInput) -> Result<u32, VizError> {
    Ok(0)
}

#[cfg(any(
    target_os = "macos",
    all(target_os = "linux", not(feature = "test-hooks")),
    all(windows, not(feature = "test-hooks"))
))]
fn unlisten(input: &NoteInput) {
    *lock(&input.listener) = None;
}

#[cfg(not(any(
    target_os = "macos",
    all(target_os = "linux", not(feature = "test-hooks")),
    all(windows, not(feature = "test-hooks"))
)))]
fn unlisten(_: &NoteInput) {}

#[uniffi::export]
impl NoteInput {
    /// Not listening yet.
    #[uniffi::constructor]
    pub fn new() -> Arc<NoteInput> {
        Arc::new(NoteInput {
            queue: Arc::default(),
            #[cfg(any(
                target_os = "macos",
                all(target_os = "linux", not(feature = "test-hooks")),
                all(windows, not(feature = "test-hooks"))
            ))]
            listener: Mutex::new(None),
        })
    }

    /// Listens to every MIDI source present now (again: picks up new
    /// ones); returns how many.
    pub fn start(&self) -> Result<u32, VizError> {
        ffi_guard(|| listen(self))
    }

    /// Stops listening; queued notes stay until taken.
    pub fn stop(&self) -> Result<(), VizError> {
        ffi_guard(|| {
            unlisten(self);
            Ok(())
        })
    }

    /// The notes played since the last call, oldest first.
    pub fn take(&self) -> Result<Vec<NoteInRow>, VizError> {
        ffi_guard(|| Ok(lock(&self.queue).drain(..).collect()))
    }
}

/// Test hooks.
#[cfg(feature = "test-hooks")]
#[uniffi::export]
impl NoteInput {
    /// Handles `bytes` as if a source sent them.
    pub fn inject(&self, bytes: Vec<u8>) -> Result<(), VizError> {
        ffi_guard(|| {
            push(&self.queue, &bytes);
            Ok(())
        })
    }

    /// Handles `bytes` as if the source named `port` sent them.
    pub fn inject_from(&self, port: String, bytes: Vec<u8>) -> Result<(), VizError> {
        ffi_guard(|| {
            let port = core_engine::input::port_key(&port).into();
            hear(&self.queue, port, &bytes);
            Ok(())
        })
    }
}
