//! Ctrl-C: a handler that only sets a flag, polled by the main loop
//! (`SIGINT` on macOS and Linux; Ctrl+C and Ctrl+Break on Windows).

use std::sync::atomic::{AtomicBool, Ordering};

static INTERRUPTED: AtomicBool = AtomicBool::new(false);

#[cfg(not(windows))]
extern "C" fn on_sigint(_: i32) {
    INTERRUPTED.store(true, Ordering::Relaxed);
}

#[cfg(not(windows))]
unsafe extern "C" {
    fn signal(sig: i32, handler: extern "C" fn(i32)) -> usize;
}

#[cfg(not(windows))]
const SIGINT: i32 = 2;

/// Installs the handler.
#[cfg(not(windows))]
pub fn install() {
    // SAFETY: `on_sigint` is async-signal-safe (one relaxed atomic store);
    // `signal(2)` installs it with BSD (sigaction) semantics on macOS and
    // with glibc, and `SIGINT` is 2 on both.
    unsafe {
        signal(SIGINT, on_sigint);
    }
}

/// Installs the handler.
#[cfg(windows)]
pub fn install() {
    platform_windows::console::install_ctrl_c(&INTERRUPTED);
}

/// True once Ctrl-C was pressed.
pub fn interrupted() -> bool {
    INTERRUPTED.load(Ordering::Relaxed)
}
