//! The external-edit watcher's stable-file rule (slice 10g Task 3):
//! Swift `T/ExternalEditWatcherTests.swift`, ported by name with every
//! assertion. Swift's watch event (`watching.fire(path)`) becomes a stamp
//! change on the probe and a `poll` past `STAT_EVERY` (Ruling 5); the
//! clock is a `FakeClock` the test sets, never a sleep.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

use vizdaw_app::external::watcher::{
    Clock, DiskProbe, ExternalEditWatcher, FakeClock, FakeProbe, FileProbe, FileStamp, STABLE,
    STAT_EVERY,
};

const PATH: &str = "/tmp/vizdaw-watch/Kick edit 1.wav";

struct Rig {
    clock: FakeClock,
    start: Instant,
    probe: FakeProbe,
    /// Saves so far: each save's time differs.
    saves: Cell<u64>,
}

impl Rig {
    fn new() -> Self {
        let clock = FakeClock::new();
        let start = clock.now();
        Rig {
            clock,
            start,
            probe: FakeProbe::default(),
            saves: Cell::new(0),
        }
    }

    /// The fake clock at `s` seconds (Swift `at(_:)`).
    fn at(&self, s: f64) -> Instant {
        let t = self.start + Duration::from_secs_f64(s);
        self.clock.set(t);
        t
    }

    fn now(&self) -> Instant {
        self.clock.now()
    }

    /// The editor writes `size` bytes: a new stamp (its time tells saves
    /// of the same size apart).
    fn write(&self, size: u64) {
        let n = self.saves.get() + 1;
        self.saves.set(n);
        self.probe.set(
            Path::new(PATH),
            FileStamp {
                size,
                modified: UNIX_EPOCH + Duration::from_secs(1_000 + n),
            },
        );
    }

    /// Swift's watch event: a poll now (the stamp already changed, or not).
    fn fire(&self, w: &mut ExternalEditWatcher) {
        w.poll(&self.probe, self.now());
    }

    fn due(&self, w: &mut ExternalEditWatcher) -> Option<FileStamp> {
        w.due(&self.probe, self.now())
    }
}

fn watcher() -> ExternalEditWatcher {
    ExternalEditWatcher::new(PathBuf::from(PATH), None)
}

#[test]
fn a_change_is_due_after_one_stable_second() {
    let r = Rig::new();
    r.write(100);
    let mut w = watcher();
    assert_eq!(w.path(), Path::new(PATH));
    assert!(!w.is_stopped());
    r.at(0.);
    assert_eq!(r.due(&mut w), None, "no change yet");
    r.fire(&mut w);
    r.at(0.5);
    assert_eq!(r.due(&mut w), None);
    r.at(1.0);
    let s = r.due(&mut w).expect("due after a stable second");
    assert_eq!(Some(s), r.probe.stamp(Path::new(PATH)));
    assert_eq!(s.size, 100);
    assert_eq!(r.due(&mut w), Some(s), "still due until it is applied");
    w.applied(s);
    r.at(5.);
    assert_eq!(r.due(&mut w), None);
    assert_eq!(STABLE, Duration::from_secs(1));
}

#[test]
fn a_second_save_restarts_the_second() {
    let r = Rig::new();
    r.write(100);
    let mut w = watcher();
    r.at(0.);
    r.fire(&mut w);
    r.at(0.8);
    r.write(200);
    r.fire(&mut w);
    r.at(1.2);
    assert_eq!(r.due(&mut w), None, "0.4 s after the second save");
    r.at(1.8);
    assert_eq!(r.due(&mut w).map(|s| s.size), Some(200));
}

#[test]
fn a_file_still_growing_is_not_due() {
    let r = Rig::new();
    r.write(100);
    let mut w = watcher();
    r.at(0.);
    r.fire(&mut w);
    r.at(0.9);
    r.write(150); // no poll: the editor is still writing
    r.at(1.0);
    assert_eq!(r.due(&mut w), None, "the stamp differs from the change's");
    r.at(1.9);
    assert_eq!(r.due(&mut w), None);
    r.at(2.0);
    assert_eq!(
        r.due(&mut w).map(|s| s.size),
        Some(150),
        "a second after the tick that saw it grow"
    );
}

#[test]
fn one_change_is_applied_once() {
    let r = Rig::new();
    r.write(100);
    let mut w = watcher();
    r.at(0.);
    r.fire(&mut w);
    r.at(1.);
    let s = r.due(&mut w).expect("due");
    w.applied(s);
    r.at(1.5);
    r.fire(&mut w); // a poll with nothing changed
    r.at(3.);
    assert_eq!(r.due(&mut w), None);
    w.stop();
    assert!(w.is_stopped());
    r.write(300);
    r.at(4.);
    r.fire(&mut w);
    r.at(6.);
    assert_eq!(r.due(&mut w), None);
}

#[test]
fn the_probe_reads_the_file_a_rename_put_there() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Kick edit 1.wav");
    std::fs::write(&path, vec![1u8; 100]).unwrap();
    let clock = FakeClock::new();
    let start = clock.now();
    let mut w = ExternalEditWatcher::new(path.clone(), None);
    let tmp = dir.path().join(".Kick edit 1.tmp");
    std::fs::write(&tmp, vec![2u8; 300]).unwrap();
    std::fs::rename(&tmp, &path).unwrap();
    w.poll(&DiskProbe, start);
    assert_eq!(
        w.due(&DiskProbe, start + Duration::from_secs(1))
            .map(|s| s.size),
        Some(300),
        "the probe reads the path, not the replaced file"
    );
    // The disk probe: regular files only.
    assert_eq!(DiskProbe.stamp(dir.path()), None);
    assert_eq!(DiskProbe.stamp(&dir.path().join("missing.wav")), None);
}

#[test]
fn a_deleted_file_waits_for_its_return() {
    let r = Rig::new();
    r.write(100);
    let mut w = watcher();
    r.probe.remove(Path::new(PATH));
    r.at(0.);
    r.fire(&mut w);
    r.at(5.);
    assert_eq!(r.due(&mut w), None, "never due while it is missing");
    assert!(!w.is_stopped(), "still watched");
    r.write(400);
    r.at(6.);
    r.fire(&mut w);
    r.at(6.5);
    assert_eq!(r.due(&mut w), None);
    r.at(7.);
    assert_eq!(r.due(&mut w).map(|s| s.size), Some(400));
}

/// Ruling 5: each copy's stamp is read at most every `STAT_EVERY`.
#[test]
fn the_disk_is_read_at_most_every_quarter_second() {
    let r = Rig::new();
    r.write(100);
    let mut w = watcher();
    assert_eq!(STAT_EVERY, Duration::from_millis(250));
    let before = r.probe.reads();
    for i in 0..10u64 {
        let t = r.start + Duration::from_millis(i * 20);
        r.clock.set(t);
        w.poll(&r.probe, t);
        let _ = w.due(&r.probe, t);
    }
    assert_eq!(r.probe.reads() - before, 1, "ten polls within 200 ms");
    let t = r.start + Duration::from_millis(250);
    w.poll(&r.probe, t);
    let _ = w.due(&r.probe, t);
    assert_eq!(r.probe.reads() - before, 2, "and a second at 250 ms");
}
