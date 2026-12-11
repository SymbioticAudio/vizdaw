//! Ctrl+C and Ctrl+Break in a console program: a handler that only sets a
//! flag, which the program's main loop polls (as `SIGINT` does on Unix).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::Foundation::{FALSE, TRUE};
use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT, SetConsoleCtrlHandler};
use windows_sys::core::BOOL;

/// The flag the handler sets: the first one installed.
static FLAG: OnceLock<&'static AtomicBool> = OnceLock::new();

/// Sets `flag` on Ctrl+C or Ctrl+Break instead of ending the process.
/// Other console events (the window closing, log-off, shut-down) end it as
/// before. A second call keeps the first flag.
pub fn install_ctrl_c(flag: &'static AtomicBool) {
    if FLAG.set(flag).is_err() {
        return;
    }
    // SAFETY: `on_ctrl` is a valid `PHANDLER_ROUTINE` for the life of the
    // process (a plain function); Windows calls it on a thread of its own,
    // and it only reads a `OnceLock` set before and stores an atomic.
    unsafe {
        SetConsoleCtrlHandler(Some(on_ctrl), TRUE);
    }
}

/// The console's handler: true (handled) for Ctrl+C and Ctrl+Break once a
/// flag is installed.
unsafe extern "system" fn on_ctrl(kind: u32) -> BOOL {
    if handle(kind) { TRUE } else { FALSE }
}

/// Sets the flag for Ctrl+C and Ctrl+Break; false for any other event or
/// before a flag is installed.
fn handle(kind: u32) -> bool {
    match FLAG.get() {
        Some(flag) if kind == CTRL_C_EVENT || kind == CTRL_BREAK_EVENT => {
            flag.store(true, Ordering::Relaxed);
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Console::CTRL_CLOSE_EVENT;

    static PRESSED: AtomicBool = AtomicBool::new(false);
    static OTHER: AtomicBool = AtomicBool::new(false);

    #[test]
    fn ctrl_c_and_ctrl_break_set_the_flag_and_nothing_else_does() {
        install_ctrl_c(&PRESSED);
        // A second flag is not installed over the first.
        install_ctrl_c(&OTHER);
        assert!(!handle(CTRL_CLOSE_EVENT), "the window closing ends it");
        assert!(!PRESSED.load(Ordering::Relaxed));
        assert!(handle(CTRL_C_EVENT));
        assert!(PRESSED.load(Ordering::Relaxed));
        PRESSED.store(false, Ordering::Relaxed);
        // SAFETY: the handler only reads the flag and stores an atomic.
        assert_eq!(unsafe { on_ctrl(CTRL_BREAK_EVENT) }, TRUE);
        assert!(PRESSED.load(Ordering::Relaxed));
        assert!(!OTHER.load(Ordering::Relaxed));
    }
}
