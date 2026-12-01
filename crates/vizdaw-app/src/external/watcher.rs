//! The stable-file rule for one edit copy (Swift
//! `M/ExternalEditWatcher.swift`; plan 5f-3 Ruling 4). Swift watched with
//! file-system events; here each copy's stamp is polled on the document's
//! tick, at most every [`STAT_EVERY`] (slice 10g Ruling 5). A stamp unlike
//! the last one seen is Swift's watch event.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// How long a copy's stamp must stay the same before it is imported
/// (`M/ExternalEditWatcher.swift:91`).
pub const STABLE: Duration = Duration::from_secs(1);

/// How often each copy's stamp is read at most (Ruling 5).
pub const STAT_EVERY: Duration = Duration::from_millis(250);

/// A file's size and modification time: the stable rule compares them
/// (`M/ExternalEditWatcher.swift:5-13`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStamp {
    pub size: u64,
    pub modified: SystemTime,
}

/// Reads a path's stamp; `None` when it is missing or not a regular file.
pub trait FileProbe {
    fn stamp(&self, path: &Path) -> Option<FileStamp>;
}

/// The disk's stamps: the path itself (`symlink_metadata`), regular files
/// only.
#[derive(Debug, Clone, Copy, Default)]
pub struct DiskProbe;

impl FileProbe for DiskProbe {
    fn stamp(&self, path: &Path) -> Option<FileStamp> {
        let m = std::fs::symlink_metadata(path).ok()?;
        if !m.file_type().is_file() {
            return None;
        }
        Some(FileStamp {
            size: m.len(),
            modified: m.modified().ok()?,
        })
    }
}

/// Stamps a test sets by path, and how many were read.
#[derive(Debug, Default)]
pub struct FakeProbe {
    stamps: RefCell<HashMap<PathBuf, FileStamp>>,
    reads: Cell<usize>,
}

impl FakeProbe {
    /// `path` has `stamp` from now on.
    pub fn set(&self, path: &Path, stamp: FileStamp) {
        self.stamps.borrow_mut().insert(path.to_path_buf(), stamp);
    }

    /// `path` is missing from now on.
    pub fn remove(&self, path: &Path) {
        self.stamps.borrow_mut().remove(path);
    }

    /// How many stamps were read.
    pub fn reads(&self) -> usize {
        self.reads.get()
    }
}

impl FileProbe for FakeProbe {
    fn stamp(&self, path: &Path) -> Option<FileStamp> {
        self.reads.set(self.reads.get() + 1);
        self.stamps.borrow().get(path).copied()
    }
}

/// The watcher's time.
pub trait Clock {
    fn now(&self) -> Instant;
}

/// The system's monotonic clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }
}

/// A clock the test moves; never a sleep.
#[derive(Debug)]
pub struct FakeClock {
    start: Instant,
    now: Cell<Instant>,
}

impl Default for FakeClock {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeClock {
    pub fn new() -> Self {
        let start = Instant::now();
        FakeClock {
            start,
            now: Cell::new(start),
        }
    }

    /// When the clock was made.
    pub fn start(&self) -> Instant {
        self.start
    }

    pub fn advance(&self, by: Duration) {
        self.now.set(self.now.get() + by);
    }

    pub fn set(&self, t: Instant) {
        self.now.set(t);
    }
}

impl Clock for FakeClock {
    fn now(&self) -> Instant {
        self.now.get()
    }
}

/// The 1 s stable rule for one edit copy (`M/ExternalEditWatcher.swift:85-171`):
/// a change is due once the file's stamp has stayed the same for
/// [`STABLE`] since the last change, exists, and is neither the stamp last
/// applied nor the one last skipped.
#[derive(Debug)]
pub struct ExternalEditWatcher {
    path: PathBuf,
    /// When the stamp was last read (`None`: never).
    last_read: Option<Instant>,
    /// The stamp last seen (at first, the one applied).
    seen: Option<FileStamp>,
    /// The last change: when, and the stamp then (`None`: missing).
    change: Option<(Instant, Option<FileStamp>)>,
    /// The stamp last imported (or written by Open).
    applied: Option<FileStamp>,
    /// The stamp of the last import that failed or was cancelled: not
    /// retried by itself.
    skipped: Option<FileStamp>,
    stopped: bool,
}

impl ExternalEditWatcher {
    /// Watches `path`; `applied` is the stamp already in the project (the
    /// copy Open wrote: pre-flight I10). A stamp unlike it at the first
    /// read is a change.
    pub fn new(path: PathBuf, applied: Option<FileStamp>) -> Self {
        ExternalEditWatcher {
            path,
            last_read: None,
            seen: applied,
            change: None,
            applied,
            skipped: None,
            stopped: false,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped
    }

    /// The stamp last imported (or written by Open).
    pub fn applied_stamp(&self) -> Option<FileStamp> {
        self.applied
    }

    /// Reads the stamp, at most every [`STAT_EVERY`]. A stamp unlike the
    /// last one seen is a change (Swift `changed()`, `:120-123`): the
    /// second starts again from `now`. True when it saw one.
    pub fn poll(&mut self, probe: &dyn FileProbe, now: Instant) -> bool {
        if self.stopped {
            return false;
        }
        if self
            .last_read
            .is_some_and(|t| now.saturating_duration_since(t) < STAT_EVERY)
        {
            return false;
        }
        self.last_read = Some(now);
        let s = probe.stamp(&self.path);
        if s == self.seen {
            return false;
        }
        self.seen = s;
        self.change = Some((now, s));
        true
    }

    /// The stamp to import now, or `None` (`:125-144`). A stamp that
    /// differs from the last change's is a change of its own (a file
    /// still growing; pre-flight M1): [`Self::poll`] restarts the second.
    pub fn due(&mut self, probe: &dyn FileProbe, now: Instant) -> Option<FileStamp> {
        if self.stopped {
            return None;
        }
        self.poll(probe, now);
        let (at, stamp) = self.change?;
        let s = stamp?;
        if now.saturating_duration_since(at) < STABLE {
            return None;
        }
        if Some(s) == self.applied || Some(s) == self.skipped {
            // Settled with nothing to import (Task 4 review M1). A missing
            // file's change stays, for its return.
            self.change = None;
            return None;
        }
        Some(s)
    }

    /// The stamp last seen when it differs from the one applied (a menu
    /// Reload's retry, without the second's wait or the skip).
    pub fn unapplied(&self) -> Option<FileStamp> {
        self.seen.filter(|s| Some(*s) != self.applied)
    }

    /// `s` was imported: it is never due again (`:146-150`).
    pub fn applied(&mut self, s: FileStamp) {
        self.applied = Some(s);
        if self.change.is_some_and(|(_, c)| c == Some(s)) {
            self.change = None;
        }
    }

    /// `s` failed or was cancelled: not retried until the file changes
    /// (Reload still retries it; `:152-156`).
    pub fn skip(&mut self, s: FileStamp) {
        self.skipped = Some(s);
    }

    /// Reload's check (no second's wait: the user asked; `:158-163`): the
    /// stamp now when it exists and differs from the one applied.
    pub fn changed_since_applied(&self, probe: &dyn FileProbe) -> Option<FileStamp> {
        let s = probe.stamp(&self.path)?;
        (Some(s) != self.applied).then_some(s)
    }

    /// Stops watching (the document closes, the region is gone).
    pub fn stop(&mut self) {
        self.stopped = true;
        self.change = None;
    }
}
