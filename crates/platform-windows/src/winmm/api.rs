//! The WinMM calls: the device lists, an output ([`WinmmOut`], a [`Wire`]),
//! an input ([`WinmmIn`]) that hands its messages to a thread's queue
//! (`CALLBACK_THREAD`), that thread's message loop, and the timer period.
//!
//! Every `unsafe` block of the MIDI code is here, each with a
//! `// SAFETY:` comment.

use super::names::from_wide;
use super::outbox::Wire;
use core_engine::error::BackendError;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::Media::Audio::{
    CALLBACK_NULL, CALLBACK_THREAD, HMIDIIN, HMIDIOUT, MHDR_DONE, MIDIHDR, MIDIINCAPSW,
    MIDIOUTCAPSW, midiInAddBuffer, midiInClose, midiInGetDevCapsW, midiInGetNumDevs, midiInOpen,
    midiInPrepareHeader, midiInReset, midiInStart, midiInStop, midiInUnprepareHeader, midiOutClose,
    midiOutGetDevCapsW, midiOutGetNumDevs, midiOutLongMsg, midiOutOpen, midiOutPrepareHeader,
    midiOutReset, midiOutShortMsg, midiOutUnprepareHeader,
};
use windows::Win32::Media::{MMSYSERR_NOERROR, timeBeginPeriod, timeEndPeriod};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, WM_QUIT, WM_USER,
};
use windows::core::PSTR;

/// The buffers an input keeps with WinMM for SysEx.
pub const IN_BUFFERS: usize = 4;
/// Each one's size.
pub const IN_BUFFER_BYTES: usize = 64 * 1024;
/// `MIDIHDR`'s size, as the calls take it.
const HDR: u32 = std::mem::size_of::<MIDIHDR>() as u32;

/// The flags of the live header at `hdr`, which WinMM may be writing from
/// its own thread: read afresh each time.
fn flags(hdr: *const MIDIHDR) -> u32 {
    // SAFETY: `hdr` points to a live header (a box its owner keeps); the
    // structure is packed, so the field is read as bytes (alignment 1),
    // volatile so that each call reads memory WinMM may have written.
    let bytes = unsafe { std::ptr::read_volatile((&raw const (*hdr).dwFlags).cast::<[u8; 4]>()) };
    u32::from_ne_bytes(bytes)
}

fn os(call: &'static str, status: u32) -> BackendError {
    BackendError::Os {
        call,
        status: i32::try_from(status).unwrap_or(i32::MAX),
    }
}

/// The names of the inputs, by device number (an empty one for a device
/// whose caps cannot be read, so that the numbers stay right).
pub fn input_names() -> Vec<String> {
    // SAFETY: takes no argument.
    let n = unsafe { midiInGetNumDevs() };
    (0..n)
        .map(|i| {
            let mut caps = MIDIINCAPSW::default();
            // SAFETY: `caps` is a live, writable MIDIINCAPSW of the size
            // passed.
            let r = unsafe {
                midiInGetDevCapsW(
                    i as usize,
                    &mut caps,
                    std::mem::size_of::<MIDIINCAPSW>() as u32,
                )
            };
            // Copied out of the packed structure, never borrowed.
            let name = caps.szPname;
            if r == MMSYSERR_NOERROR {
                from_wide(&name)
            } else {
                String::new()
            }
        })
        .collect()
}

/// The names of the outputs, by device number (as [`input_names`]).
pub fn output_names() -> Vec<String> {
    // SAFETY: takes no argument.
    let n = unsafe { midiOutGetNumDevs() };
    (0..n)
        .map(|i| {
            let mut caps = MIDIOUTCAPSW::default();
            // SAFETY: `caps` is a live, writable MIDIOUTCAPSW of the size
            // passed.
            let r = unsafe {
                midiOutGetDevCapsW(
                    i as usize,
                    &mut caps,
                    std::mem::size_of::<MIDIOUTCAPSW>() as u32,
                )
            };
            let name = caps.szPname;
            if r == MMSYSERR_NOERROR {
                from_wide(&name)
            } else {
                String::new()
            }
        })
        .collect()
}

/// One open output, with the header and buffer its SysEx goes out of.
/// The header is prepared for one message at a time and unprepared once
/// WinMM is done with it, on the sender's thread, before the next.
pub struct WinmmOut {
    handle: HMIDIOUT,
    /// Boxed: WinMM keeps its address while it is prepared.
    hdr: Box<MIDIHDR>,
    buf: Vec<u8>,
}

// SAFETY: the handle and the header are used by one thread at a time (the
// owner holds the outputs' lock), and WinMM's output calls may come from
// any thread.
unsafe impl Send for WinmmOut {}

impl WinmmOut {
    /// Opens output device `device` (`CALLBACK_NULL`: nothing is told).
    pub fn open(device: u32) -> Result<WinmmOut, BackendError> {
        let mut handle = HMIDIOUT::default();
        // SAFETY: `handle` is a live, writable HMIDIOUT; no callback.
        let r = unsafe { midiOutOpen(&mut handle, device, None, None, CALLBACK_NULL) };
        if r != MMSYSERR_NOERROR {
            return Err(os("midiOutOpen", r));
        }
        Ok(WinmmOut {
            handle,
            hdr: Box::default(),
            buf: Vec::with_capacity(1024),
        })
    }

    /// Waits until WinMM is done with the header (at most `limit`; then
    /// the output is reset, which hands it back), and unprepares it.
    /// `false`: it could not be unprepared; the header and buffer then
    /// stay as they are, and are leaked when the output goes.
    fn finish(&mut self, limit: Duration) -> bool {
        let start = Instant::now();
        let mut reset = false;
        loop {
            if flags(&raw const *self.hdr) & MHDR_DONE != 0 {
                break;
            }
            if start.elapsed() >= limit {
                if reset {
                    return false;
                }
                // SAFETY: a handle opened by `open` and not yet closed.
                unsafe { midiOutReset(self.handle) };
                reset = true;
                continue;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        // SAFETY: the header was prepared on this handle and WinMM marked
        // it done; the box and buffer are live.
        let r = unsafe { midiOutUnprepareHeader(self.handle, &mut *self.hdr, HDR) };
        r == MMSYSERR_NOERROR
    }
}

/// How long a SysEx may take to go out: a second, plus the time it takes
/// on a 31 250-baud cable (320 µs a byte).
fn long_limit(len: usize) -> Duration {
    Duration::from_secs(1) + Duration::from_micros(320).saturating_mul(len as u32)
}

impl Wire for WinmmOut {
    fn short(&mut self, msg: u32) -> bool {
        // SAFETY: a handle opened by `open` and not yet closed.
        unsafe { midiOutShortMsg(self.handle, msg) == MMSYSERR_NOERROR }
    }

    /// Sends `bytes` through `midiOutLongMsg` and waits for WinMM to be
    /// done with them (the sender's thread waits; `long_limit`).
    fn long(&mut self, bytes: &[u8]) -> bool {
        let Ok(len) = u32::try_from(bytes.len()) else {
            return false;
        };
        self.buf.clear();
        self.buf.extend_from_slice(bytes);
        *self.hdr = MIDIHDR {
            lpData: PSTR(self.buf.as_mut_ptr()),
            dwBufferLength: len,
            ..MIDIHDR::default()
        };
        // SAFETY: the header is boxed and points into `buf`, both owned
        // by `self`, which is not touched until `finish` has unprepared
        // the header (or leaks both if it cannot).
        let r = unsafe { midiOutPrepareHeader(self.handle, &mut *self.hdr, HDR) };
        if r != MMSYSERR_NOERROR {
            return false;
        }
        // SAFETY: as above; the header is prepared on this handle.
        let sent = unsafe { midiOutLongMsg(self.handle, &*self.hdr, HDR) };
        if sent != MMSYSERR_NOERROR {
            // Never queued: WinMM does not hold it.
            self.hdr.dwFlags |= MHDR_DONE;
        }
        let finished = self.finish(long_limit(bytes.len()));
        if !finished {
            self.leak();
        }
        finished && sent == MMSYSERR_NOERROR
    }
}

impl WinmmOut {
    /// Gives WinMM the header and buffer for good: it may still write to
    /// them. A new pair takes their place.
    fn leak(&mut self) {
        let hdr = std::mem::take(&mut self.hdr);
        let buf = std::mem::take(&mut self.buf);
        std::mem::forget(hdr);
        std::mem::forget(buf);
    }
}

impl Drop for WinmmOut {
    fn drop(&mut self) {
        // No header is out: `long` waits for each.
        // SAFETY: a handle opened by `open`, closed once here.
        unsafe { midiOutClose(self.handle) };
    }
}

/// The thread id of the caller, which `CALLBACK_THREAD` posts to.
pub fn current_thread() -> u32 {
    // SAFETY: takes no argument.
    unsafe { GetCurrentThreadId() }
}

/// Makes the calling thread's message queue, so that WinMM and
/// [`post_quit`] can post to it from now on.
pub fn make_queue() {
    let mut msg = MSG::default();
    // SAFETY: `msg` is a live, writable MSG; nothing is removed.
    let _ = unsafe { PeekMessageW(&mut msg, None, WM_USER, WM_USER, PM_NOREMOVE) };
}

/// One message from the calling thread's queue.
#[derive(Debug, Clone, Copy)]
pub struct Message {
    /// `MM_MIM_DATA`, `MM_MIM_LONGDATA`, …
    pub message: u32,
    /// The input's handle.
    pub wparam: usize,
    /// The short message, or the header's address.
    pub lparam: isize,
    /// When it was posted, on `GetTickCount`'s clock.
    pub time: u32,
}

/// The next message, waiting for it; `None` at `WM_QUIT` or an error.
pub fn next_message() -> Option<Message> {
    let mut msg = MSG::default();
    // SAFETY: `msg` is a live, writable MSG; any window, any message.
    let r = unsafe { GetMessageW(&mut msg, None, 0, 0) };
    if r.0 <= 0 {
        return None;
    }
    Some(Message {
        message: msg.message,
        wparam: msg.wParam.0,
        lparam: msg.lParam.0,
        time: msg.time,
    })
}

/// Posts `WM_QUIT` to thread `thread`; `false` if it could not.
pub fn post_quit(thread: u32) -> bool {
    // SAFETY: posting copies the values; no pointer is passed.
    unsafe { PostThreadMessageW(thread, WM_QUIT, WPARAM(0), LPARAM(0)) }.is_ok()
}

/// `GetTickCount`: milliseconds, the clock of a message's time.
pub fn tick_ms() -> u32 {
    // SAFETY: takes no argument.
    unsafe { GetTickCount() }
}

/// The system timer at 1 ms while it is held.
pub struct TimerPeriod(bool);

impl TimerPeriod {
    /// Asks for a 1 ms timer period.
    pub fn one_ms() -> TimerPeriod {
        // SAFETY: plain value; ended in `drop` when it worked.
        TimerPeriod(unsafe { timeBeginPeriod(1) } == MMSYSERR_NOERROR)
    }
}

impl Drop for TimerPeriod {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: pairs the `timeBeginPeriod(1)` that worked.
            unsafe { timeEndPeriod(1) };
        }
    }
}

/// One SysEx buffer of an input: the header WinMM fills, and its bytes.
struct InBuffer {
    hdr: Box<MIDIHDR>,
    data: Box<[u8]>,
}

/// One open input, started, with its SysEx buffers out to WinMM. Its
/// messages go to the thread it was opened for. The listener uses it under
/// its routes' lock only, so that a buffer is never added back while the
/// input closes.
pub struct WinmmIn {
    handle: HMIDIIN,
    buffers: Vec<InBuffer>,
    /// `now_ns` and `GetTickCount` right after the start.
    start_ns: u64,
    start_tick: u32,
    /// Buffers could not be unprepared: they are leaked at the close.
    leak: bool,
}

// SAFETY: WinMM's input calls may come from any thread; the owner uses an
// input from one thread at a time (under the routes' lock).
unsafe impl Send for WinmmIn {}

impl WinmmIn {
    /// Opens input device `device`, its messages posted to thread
    /// `thread` (`CALLBACK_THREAD`), with [`IN_BUFFERS`] buffers of
    /// [`IN_BUFFER_BYTES`] prepared and added, and starts it.
    pub fn open(device: u32, thread: u32) -> Result<WinmmIn, BackendError> {
        let mut handle = HMIDIIN::default();
        // SAFETY: `handle` is a live, writable HMIDIIN; the callback is a
        // thread id, as `CALLBACK_THREAD` says.
        let r = unsafe {
            midiInOpen(
                &mut handle,
                device,
                Some(thread as usize),
                None,
                CALLBACK_THREAD,
            )
        };
        if r != MMSYSERR_NOERROR {
            return Err(os("midiInOpen", r));
        }
        let mut input = WinmmIn {
            handle,
            buffers: Vec::with_capacity(IN_BUFFERS),
            start_ns: 0,
            start_tick: 0,
            leak: false,
        };
        for _ in 0..IN_BUFFERS {
            let mut data = vec![0u8; IN_BUFFER_BYTES].into_boxed_slice();
            let mut hdr = Box::new(MIDIHDR {
                lpData: PSTR(data.as_mut_ptr()),
                dwBufferLength: IN_BUFFER_BYTES as u32,
                ..MIDIHDR::default()
            });
            // SAFETY: the header is boxed and points into `data`; both
            // are kept in `buffers` until the drop has unprepared them
            // (or leaks them).
            let r = unsafe { midiInPrepareHeader(handle, &mut *hdr, HDR) };
            if r != MMSYSERR_NOERROR {
                return Err(os("midiInPrepareHeader", r));
            }
            input.buffers.push(InBuffer { hdr, data });
            if let Some(b) = input.buffers.last_mut() {
                // SAFETY: prepared on this handle just now; kept alive
                // as above.
                let r = unsafe { midiInAddBuffer(handle, &mut *b.hdr, HDR) };
                if r != MMSYSERR_NOERROR {
                    return Err(os("midiInAddBuffer", r));
                }
            }
        }
        // SAFETY: a handle opened above.
        let r = unsafe { midiInStart(handle) };
        if r != MMSYSERR_NOERROR {
            return Err(os("midiInStart", r));
        }
        input.start_ns = crate::clock::now_ns();
        input.start_tick = tick_ms();
        Ok(input)
    }

    /// Its handle, as a message's `wparam` carries it.
    pub fn handle(&self) -> usize {
        self.handle.0 as usize
    }

    /// The host time of a message posted at `tick` (`GetTickCount`), read
    /// at `now_ns`.
    pub fn stamp(&self, tick: u32, now_ns: u64) -> u64 {
        super::inbox::stamp_ns(self.start_ns, tick.wrapping_sub(self.start_tick), now_ns)
    }

    /// For `MM_MIM_LONGDATA` with header address `addr`: if it is one of
    /// this input's buffers and WinMM is done with it, hands `f` the bytes
    /// it holds and adds it back. Anything else (a stale message of a
    /// closed input) is not touched.
    pub fn take_long(&mut self, addr: isize, f: impl FnOnce(&[u8])) {
        let handle = self.handle;
        let Some(b) = (self.buffers.iter_mut())
            .find(|b| std::ptr::from_ref::<MIDIHDR>(&*b.hdr) as isize == addr)
        else {
            return;
        };
        // WinMM posted the header back: it no longer writes to it.
        if flags(&raw const *b.hdr) & MHDR_DONE == 0 {
            return;
        }
        let n = (b.hdr.dwBytesRecorded as usize).min(b.data.len());
        f(b.data.get(..n).unwrap_or(&[]));
        // SAFETY: prepared on this handle, which is open (the input is
        // closed only by its drop); the box and data stay alive.
        unsafe { midiInAddBuffer(handle, &mut *b.hdr, HDR) };
    }
}

impl Drop for WinmmIn {
    fn drop(&mut self) {
        // SAFETY: a handle opened by `open` and not yet closed; the reset
        // marks every buffer done and hands it back.
        unsafe {
            midiInStop(self.handle);
            midiInReset(self.handle);
        }
        for b in &mut self.buffers {
            // SAFETY: prepared on this handle; done after the reset.
            let r = unsafe { midiInUnprepareHeader(self.handle, &mut *b.hdr, HDR) };
            if r != MMSYSERR_NOERROR {
                self.leak = true;
            }
        }
        // SAFETY: as above; closed once.
        unsafe { midiInClose(self.handle) };
        if self.leak {
            // WinMM may still hold a buffer: it is never freed.
            std::mem::forget(std::mem::take(&mut self.buffers));
        }
    }
}
