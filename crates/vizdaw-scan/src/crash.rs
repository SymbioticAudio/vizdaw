//! Ends the scanner by itself when a plug-in crashes it.
//!
//! A process that dies from a signal is a crash to the system too: macOS
//! writes a report and shows "quit unexpectedly", Linux leaves a core file.
//! So the fatal signals ([`SIGNALS`]) are caught, and the handler writes
//! one line (`core_host::scan::crash_line`) and ends the process at once
//! with `_exit` and `core_host::scan::CRASH_STATUS` plus the signal, which
//! `core_host::scan` reads as the crash it was. Both have to be there: the
//! status alone could be a plug-in's own `exit`.
//!
//! The handlers are in place before any plug-in code runs. A plug-in that
//! replaces them gets what it had before: its own handler, and a death by
//! signal, which the caller still understands.

use core_host::scan::{CRASH_STATUS, crash_line};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicI32, Ordering};

/// The signals a crash raises.
const SIGNALS: [libc::c_int; 6] = [
    libc::SIGABRT,
    libc::SIGSEGV,
    libc::SIGBUS,
    libc::SIGILL,
    libc::SIGFPE,
    libc::SIGTRAP,
];

/// The handlers' stack (bytes): a stack overflow leaves no other. The main
/// thread's only; on a plug-in's own thread a stack overflow is still a
/// death by signal, as before.
const STACK: usize = 64 * 1024;

/// The line of each of [`SIGNALS`], made before a handler can run.
static LINES: OnceLock<[String; SIGNALS.len()]> = OnceLock::new();

/// Where the line goes: a copy of stderr, since a plug-in may close or
/// redirect the original.
static STDERR: AtomicI32 = AtomicI32::new(2);

/// Async-signal-safe: an atomic load, a read of a filled `OnceLock` (an
/// atomic load too), `write` and `_exit`.
extern "C" fn handler(sig: libc::c_int) {
    let line = SIGNALS
        .iter()
        .position(|s| *s == sig)
        .and_then(|i| LINES.get()?.get(i));
    // SAFETY: `write` reads the line's own bytes; `_exit` doesn't return.
    unsafe {
        if let Some(l) = line {
            libc::write(STDERR.load(Ordering::Relaxed), l.as_ptr().cast(), l.len());
        }
        libc::_exit(CRASH_STATUS + sig);
    }
}

/// Installs the handlers and the main thread's alternate stack. Called
/// once, first thing in `main`. Whatever fails leaves that signal as it
/// was: a death by signal.
pub fn install() {
    LINES.get_or_init(|| SIGNALS.map(crash_line));
    // SAFETY: plain calls. The stack is leaked, so it outlives every
    // handler; the zeroed `sigaction` has its handler, mask and flags set.
    unsafe {
        // Well above the descriptors a plug-in closes or reuses by number.
        let fd = libc::fcntl(2, libc::F_DUPFD_CLOEXEC, 100);
        if fd >= 0 {
            STDERR.store(fd, Ordering::Relaxed);
        }
        let stack = Box::leak(vec![0u8; STACK].into_boxed_slice());
        let ss = libc::stack_t {
            ss_sp: stack.as_mut_ptr().cast(),
            ss_flags: 0,
            ss_size: STACK,
        };
        libc::sigaltstack(&ss, std::ptr::null_mut());
        let mut act: libc::sigaction = std::mem::zeroed();
        act.sa_sigaction = handler as extern "C" fn(libc::c_int) as libc::sighandler_t;
        act.sa_flags = libc::SA_ONSTACK;
        libc::sigfillset(&mut act.sa_mask);
        for sig in SIGNALS {
            libc::sigaction(sig, &act, std::ptr::null_mut());
        }
    }
}
