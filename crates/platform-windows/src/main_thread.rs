//! The main thread, as the app recorded it at startup.
//!
//! Windows has no call that says whether a thread is the process's first,
//! so the thread the app starts on marks itself, once, before it opens any
//! window. The check is plain Rust and builds everywhere.

use std::sync::OnceLock;
use std::thread::ThreadId;

/// The thread [`mark_main_thread`] ran on.
static MAIN: OnceLock<ThreadId> = OnceLock::new();

/// Records the calling thread as the main thread. Only the first call
/// counts: a later one, from any thread, changes nothing.
pub fn mark_main_thread() {
    let _ = MAIN.set(std::thread::current().id());
}

/// Whether the calling thread is the one [`mark_main_thread`] recorded.
/// `false` when nothing was recorded: no thread is known to be main.
pub fn is_main_thread() -> bool {
    MAIN.get()
        .is_some_and(|main| *main == std::thread::current().id())
}

/// Whether any thread was recorded as the main thread.
pub fn main_thread_marked() -> bool {
    MAIN.get().is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_main_thread_is_true_only_on_the_marking_thread() {
        mark_main_thread();
        assert!(main_thread_marked());
        assert!(is_main_thread());
        let elsewhere = std::thread::spawn(|| {
            // A second mark does not move the main thread.
            mark_main_thread();
            is_main_thread()
        })
        .join()
        .expect("the other thread ran");
        assert!(!elsewhere);
        assert!(is_main_thread());
    }
}
