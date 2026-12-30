//! The lock two running copies share while they change presets.

use crate::durable::{DiskFault, refuse};
use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

/// How often a held lock is tried again.
const EVERY: Duration = Duration::from_millis(5);

/// The lock, for as long as this lives. The system takes it back when the
/// program ends, however it ends.
#[derive(Debug)]
pub struct Lock {
    /// `None` on a disk that has no locks.
    held: Option<File>,
}

/// What one try gave.
enum Try {
    Held(File),
    Busy,
    /// This disk has no locks.
    None,
}

impl Lock {
    /// The lock on the file `path`, which is made if missing and never
    /// removed: whoever waits for it has it open. An error when another
    /// copy keeps it for longer than `wait`.
    pub fn take(path: &Path, wait: Duration) -> io::Result<Lock> {
        let start = Instant::now();
        loop {
            match try_lock(path)? {
                Try::Held(f) => return Ok(Lock { held: Some(f) }),
                Try::None => return Ok(Lock { held: None }),
                Try::Busy if start.elapsed() >= wait => {
                    return Err(io::Error::new(
                        io::ErrorKind::WouldBlock,
                        "another running copy is changing these presets",
                    ));
                }
                Try::Busy => std::thread::sleep(EVERY),
            }
        }
    }

    /// Whether other copies on this computer are really kept out.
    pub fn is_held(&self) -> bool {
        self.held.is_some()
    }
}

fn options() -> OpenOptions {
    let mut o = OpenOptions::new();
    o.read(true).write(true).create(true).truncate(false);
    o
}

/// `flock`: it belongs to the open file, so it also keeps two threads
/// apart.
#[cfg(unix)]
fn try_lock(path: &Path) -> io::Result<Try> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    let f = options().custom_flags(libc::O_NOFOLLOW).open(path)?;
    if refuse(DiskFault::Lock).is_err() {
        return Ok(Try::None);
    }
    // SAFETY: `f` owns a valid open descriptor for the call.
    if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        return Ok(Try::Held(f));
    }
    match io::Error::last_os_error().kind() {
        io::ErrorKind::WouldBlock => Ok(Try::Busy),
        // What is said for "no locks here" differs from disk to disk.
        _ => Ok(Try::None),
    }
}

/// The file opened for this handle alone.
#[cfg(windows)]
fn try_lock(path: &Path) -> io::Result<Try> {
    use std::os::windows::fs::OpenOptionsExt;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    if refuse(DiskFault::Lock).is_err() {
        return Ok(Try::None);
    }
    match options().share_mode(0).open(path) {
        Ok(f) => Ok(Try::Held(f)),
        Err(e) if e.raw_os_error() == Some(ERROR_SHARING_VIOLATION) => Ok(Try::Busy),
        Err(e) => Err(e),
    }
}

#[cfg(not(any(unix, windows)))]
fn try_lock(_path: &Path) -> io::Result<Try> {
    Ok(Try::None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_holder_at_a_time_and_a_leftover_file_locks_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".lock");
        let first = Lock::take(&path, Duration::ZERO).unwrap();
        let e = Lock::take(&path, Duration::from_millis(20)).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::WouldBlock);
        drop(first);
        assert!(path.exists());
        assert!(Lock::take(&path, Duration::ZERO).is_ok());
    }
}
