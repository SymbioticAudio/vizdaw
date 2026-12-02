//! Helpers shared by the WAV tests: WAV files built by hand, so a test can
//! lie about any field, a per-thread counting allocator and the fuzz case
//! count.

#![allow(dead_code)]

fn chunk(out: &mut Vec<u8>, id: &[u8; 4], body: &[u8]) {
    out.extend_from_slice(id);
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(body);
    if body.len() % 2 == 1 {
        out.push(0);
    }
}

/// A WAV of these parts. `fmt` is the whole fmt body; `before` are chunks
/// between it and the data; every chunk is padded to an even length.
pub fn wav(fmt: &[u8], before: &[(&[u8; 4], &[u8])], data: &[u8]) -> Vec<u8> {
    let mut out = b"RIFF\0\0\0\0WAVE".to_vec();
    chunk(&mut out, b"fmt ", fmt);
    for (id, body) in before {
        chunk(&mut out, id, body);
    }
    chunk(&mut out, b"data", data);
    let size = out.len() as u32 - 8;
    out[4..8].copy_from_slice(&size.to_le_bytes());
    out
}

/// A 16-byte fmt body.
pub fn plain(tag: u16, channels: u16, rate: u32, bits: u16) -> Vec<u8> {
    let align = channels.wrapping_mul(bits / 8);
    let mut f = Vec::with_capacity(40);
    f.extend_from_slice(&tag.to_le_bytes());
    f.extend_from_slice(&channels.to_le_bytes());
    f.extend_from_slice(&rate.to_le_bytes());
    f.extend_from_slice(&rate.wrapping_mul(u32::from(align)).to_le_bytes());
    f.extend_from_slice(&align.to_le_bytes());
    f.extend_from_slice(&bits.to_le_bytes());
    f
}

/// A 40-byte 0xFFFE fmt body; `code` is the subformat's first two bytes.
pub fn extensible(code: u16, channels: u16, rate: u32, bits: u16, valid: u16) -> Vec<u8> {
    let mut f = plain(0xFFFE, channels, rate, bits);
    f.extend_from_slice(&22u16.to_le_bytes());
    f.extend_from_slice(&valid.to_le_bytes());
    // Channel mask: none given.
    f.extend_from_slice(&0u32.to_le_bytes());
    f.extend_from_slice(&code.to_le_bytes());
    f.extend_from_slice(&[0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71]);
    f
}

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
