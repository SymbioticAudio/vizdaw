//! What may become of a song between two openings, for the tests of what is
//! offered then.

use core_model::file::list_autosaves;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use vizdaw_ffi::host::reset_host;
use vizdaw_ffi::recovery::set_autosave_interval_ms;
use vizdaw_ffi::session::simulate_crash;
use vizdaw_ffi::{EditCommand, LaneEdit, Session};

/// How VizDAW left the song: what became of it before it is opened again.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Left {
    CrashedAndMoved,
    CrashedAndCopied,
    /// A sync service or an archive gave `project.json` a newer date.
    CrashedAndMovedWithNewerDate,
    SaveFailed,
}

impl Left {
    pub const ALL: [Left; 4] = [
        Left::CrashedAndMoved,
        Left::CrashedAndCopied,
        Left::CrashedAndMovedWithNewerDate,
        Left::SaveFailed,
    ];
}

/// Where the song is then.
pub fn leave(s: Arc<Session>, pkg: &Path, left: Left) -> PathBuf {
    let to = pkg.with_file_name("Elsewhere.vizdaw");
    if left == Left::SaveFailed {
        // Nothing can take the place of a folder.
        let pj = pkg.join("project.json");
        let kept = pkg.with_file_name("kept.json");
        std::fs::rename(&pj, &kept).unwrap();
        std::fs::create_dir_all(pj.join("x")).unwrap();
        s.save().unwrap_err();
        s.close().unwrap();
        std::fs::remove_dir_all(&pj).unwrap();
        std::fs::rename(&kept, &pj).unwrap();
        return pkg.to_path_buf();
    }
    simulate_crash(s);
    reset_host();
    if left == Left::CrashedAndCopied {
        copy_all(pkg, &to);
    } else {
        std::fs::rename(pkg, &to).unwrap();
    }
    if left == Left::CrashedAndMovedWithNewerDate {
        let f = std::fs::File::options()
            .write(true)
            .open(to.join("project.json"))
            .unwrap();
        f.set_modified(SystemTime::now() + Duration::from_secs(60))
            .unwrap();
    }
    to
}

pub fn copy_all(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let to = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_all(&e.path(), &to);
        } else {
            std::fs::copy(e.path(), to).unwrap();
        }
    }
}

/// Enough work for every older autosave to go.
pub fn autosave_ten_times(s: &Session, pkg: &Path, seq: u64) {
    let old = list_autosaves(pkg).unwrap();
    set_autosave_interval_ms(1);
    let mut n = 0;
    wait_until("the older autosaves to go", || {
        n += 1;
        let lane = s.lanes(seq).unwrap()[0].id;
        let edit = LaneEdit::Rename {
            seq,
            lane,
            name: format!("Mic {n}"),
        };
        s.edit(EditCommand::Lane { edit }, None).unwrap();
        s.idle().unwrap();
        let now = list_autosaves(pkg).unwrap();
        n >= 10 && !old.iter().any(|a| now.contains(a))
    });
    set_autosave_interval_ms(3_600_000);
}

/// Waits for a new autosave that names the file `rel`; no other comes after it.
pub fn autosaved(s: &Session, pkg: &Path, rel: &str) {
    let old = list_autosaves(pkg).unwrap();
    set_autosave_interval_ms(1);
    wait_until("an autosave", || {
        s.idle().unwrap();
        let all = list_autosaves(pkg).unwrap();
        all.iter()
            .filter(|a| !old.contains(a))
            .any(|a| std::fs::read_to_string(a).unwrap().contains(rel))
    });
    set_autosave_interval_ms(3_600_000);
}

fn wait_until(what: &str, mut ok: impl FnMut() -> bool) {
    let until = Instant::now() + crate::common::wait_limit();
    while !ok() {
        assert!(Instant::now() < until, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}
