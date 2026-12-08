//! Helpers shared by the package tests: a hand-built ZIP writer that can lie
//! about any field, a per-thread counting allocator and the fuzz case count.

#![allow(dead_code)]

pub mod aaf;
pub mod generators;
pub mod merge;
pub mod package;
pub mod rawzip_builder;
pub mod xmllint;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

/// Cases per property: `VIZDAW_FUZZ_CASES` (a long local run), else `n`.
pub fn cases(n: u32) -> u32 {
    std::env::var("VIZDAW_FUZZ_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(n)
}

thread_local! {
    static ARMED: Cell<bool> = const { Cell::new(false) };
    static LIVE: Cell<usize> = const { Cell::new(0) };
    static PEAK: Cell<usize> = const { Cell::new(0) };
    static TOTAL: Cell<usize> = const { Cell::new(0) };
}

/// Forwards to the system allocator and, on an armed thread, counts the
/// bytes allocated (in total and at the peak above the arming point). Other
/// threads' allocations are never counted (S8).
pub struct CountingAlloc;

fn grew(n: usize) {
    if ARMED.try_with(Cell::get).unwrap_or(false) {
        let _ = TOTAL.try_with(|t| t.set(t.get().saturating_add(n)));
        let _ = LIVE.try_with(|l| {
            let now = l.get().saturating_add(n);
            l.set(now);
            let _ = PEAK.try_with(|p| p.set(p.get().max(now)));
        });
    }
}

fn shrank(n: usize) {
    if ARMED.try_with(Cell::get).unwrap_or(false) {
        let _ = LIVE.try_with(|l| l.set(l.get().saturating_sub(n)));
    }
}

// SAFETY: every method forwards to `System` with the caller's arguments.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        grew(layout.size());
        // SAFETY: forwarded contract.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        shrank(layout.size());
        // SAFETY: forwarded contract.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        grew(layout.size());
        // SAFETY: forwarded contract.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // Counted as an allocation then a free: while it moves, both exist.
        grew(new_size);
        shrank(layout.size());
        // SAFETY: forwarded contract.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

/// What `measure` saw on its thread.
#[derive(Debug, Clone, Copy)]
pub struct Allocated {
    /// Every byte allocated, freed or not.
    pub total: usize,
    /// The most bytes held at once (counting only what `f` allocated).
    pub peak: usize,
}

/// Runs `f` with this thread's counting armed.
pub fn measure<T>(f: impl FnOnce() -> T) -> (T, Allocated) {
    LIVE.with(|l| l.set(0));
    PEAK.with(|p| p.set(0));
    TOTAL.with(|t| t.set(0));
    ARMED.with(|a| a.set(true));
    let out = f();
    ARMED.with(|a| a.set(false));
    let seen = Allocated {
        total: TOTAL.with(Cell::get),
        peak: PEAK.with(Cell::get),
    };
    (out, seen)
}

/// Makes `link` a symbolic link to `target`, for a test that needs one.
///
/// - **Unix:** `symlink`; a failure panics.
/// - **Windows:** `symlink_dir` when `target` (read from `link`'s folder
///   when relative) is a folder, else `symlink_file`. Without the
///   privilege to make links (no Developer Mode, not elevated) Windows
///   refuses with `ERROR_PRIVILEGE_NOT_HELD`: this returns `false` and the
///   test skips itself (it prints why and returns). Any other failure
///   panics.
pub fn test_symlink(
    target: impl AsRef<std::path::Path>,
    link: impl AsRef<std::path::Path>,
) -> bool {
    let (target, link) = (target.as_ref(), link.as_ref());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).unwrap();
        true
    }
    #[cfg(windows)]
    {
        /// `ERROR_PRIVILEGE_NOT_HELD`.
        const NO_PRIVILEGE: i32 = 1314;
        let resolved = match link.parent() {
            Some(dir) if target.is_relative() => dir.join(target),
            _ => target.to_path_buf(),
        };
        let made = if resolved.is_dir() {
            std::os::windows::fs::symlink_dir(target, link)
        } else {
            std::os::windows::fs::symlink_file(target, link)
        };
        match made {
            Ok(()) => true,
            Err(e) if e.raw_os_error() == Some(NO_PRIVILEGE) => false,
            Err(e) => panic!(
                "symbolic link {} -> {}: {e}",
                link.display(),
                target.display()
            ),
        }
    }
}

/// What a test prints when [`test_symlink`] returns `false`.
pub const NO_SYMLINK: &str =
    "skipped: Windows refused to make a symbolic link (no privilege: Developer Mode is off)";
