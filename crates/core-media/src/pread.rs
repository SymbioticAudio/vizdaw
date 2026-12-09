//! One positioned read: up to `buf.len()` bytes of a file at an offset,
//! fewer (even none) where the file ends. The callers loop over short
//! reads themselves and never read through the file's cursor.

use std::fs::File;
use std::io;

/// Reads into `buf` from `file` at byte `at`; returns how many bytes.
///
/// - **Unix:** `pread` (`FileExt::read_at`); the cursor doesn't move.
/// - **Windows:** `FileExt::seek_read`, which moves the cursor to after
///   the bytes read. No caller of this reads from the cursor: each keeps
///   its own position.
pub(crate) fn read_at(file: &File, buf: &mut [u8], at: u64) -> io::Result<usize> {
    #[cfg(unix)]
    {
        std::os::unix::fs::FileExt::read_at(file, buf, at)
    }
    #[cfg(windows)]
    {
        std::os::windows::fs::FileExt::seek_read(file, buf, at)
    }
}
