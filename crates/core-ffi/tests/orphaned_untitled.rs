//! Recordings an untitled project lost in a crash (slice 10r Task 1):
//! recording-mode files left under
//! `VizDAW-untitled/<pid>-….vizdaw/Media/Recorded/` by a VizDAW that is no
//! longer running are moved to a folder of their own, never to the Trash
//! and never over another file; a running VizDAW's packages and those a
//! session closed itself are left alone.
//!
//! One test per binary uses the scratch folder override, which is
//! process-wide; every other test gives the call its folders.

use core_media::caf::{CafWriter, WriteMode};
use core_model::format::BitDepth;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use vizdaw_ffi::media::{CLOSED, UNTITLED_DIR, scratch_parent, scratch_root, set_scratch_dir};
use vizdaw_ffi::rescue::{RECOVERED_DIR, recover_untitled_recordings, rescue_untitled};

fn recording(path: &Path, frames: usize, mode: WriteMode) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut w = CafWriter::create(path, 48_000, 1, BitDepth::Int24, mode).unwrap();
    w.write(&vec![0.25; frames]).unwrap();
    if mode == WriteMode::Normal {
        w.finish().unwrap();
    }
}

/// A pid that has exited.
fn dead_pid() -> u32 {
    let mut c = std::process::Command::new("/usr/bin/true").spawn().unwrap();
    c.wait().unwrap();
    c.id()
}

/// A dead VizDAW's package under `parent`, holding `files` in
/// `Media/Recorded`, each with so many frames.
fn lost(parent: &Path, name: &str, files: &[(&str, usize)]) -> PathBuf {
    let package = parent.join(UNTITLED_DIR).join(name);
    for (f, frames) in files {
        recording(
            &package.join("Media/Recorded").join(f),
            *frames,
            WriteMode::Recording,
        );
    }
    package
}

/// The file names directly in `dir`.
fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// Every file under `dir` with its bytes.
fn tree(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.file_type().unwrap().is_dir() {
            out.extend(tree(&e.path()));
        } else {
            out.insert(e.path(), std::fs::read(e.path()).unwrap());
        }
    }
    out
}

/// The one package this process claimed under `parent`.
fn claimed(parent: &Path) -> PathBuf {
    let mine = format!("{}-", std::process::id());
    let all: Vec<String> = names(&parent.join(UNTITLED_DIR))
        .into_iter()
        .filter(|n| n.starts_with(&mine) && n.contains("-r"))
        .collect();
    assert_eq!(all.len(), 1, "{all:?}");
    parent.join(UNTITLED_DIR).join(&all[0])
}

#[test]
fn recordings_a_dead_untitled_project_left_are_moved_to_the_folder() {
    let dir = tempfile::tempdir().unwrap();
    // The overrides: nothing here looks at the real `$TMPDIR` or support
    // folder.
    set_scratch_dir(Some(dir.path().join("scratch")));
    let parent = scratch_parent();
    assert_eq!(parent, dir.path().join("scratch"));
    let untitled = parent.join(UNTITLED_DIR);
    let into = dir.path().join("Recovered");
    // A pid that has exited, one that runs (a child), pid 1 (running, not
    // ours to signal) and this process.
    let dead = dead_pid();
    let mut live = std::process::Command::new("/bin/sleep")
        .arg("30")
        .spawn()
        .unwrap();
    let package = lost(&parent, &format!("{dead}-1.vizdaw"), &[("y.caf", 10)]);
    let take = |name: &str| package.join("Media/Recorded").join(name);
    recording(&take("x.caf"), 12, WriteMode::Recording);
    // Not recordings, or empty: left.
    recording(&take("plain.caf"), 10, WriteMode::Normal);
    recording(&take("empty.caf"), 0, WriteMode::Recording);
    let bytes = |n: &str| std::fs::read(take(n)).unwrap();
    let (x, y) = (bytes("x.caf"), bytes("y.caf"));
    let others = [
        untitled.join(format!("{}-1.vizdaw", live.id())),
        untitled.join("1-1.vizdaw"),
        // This process's own package, by its real name.
        scratch_root(1),
    ];
    for p in &others {
        recording(&p.join("Media/Recorded/x.caf"), 10, WriteMode::Recording);
    }
    std::fs::create_dir_all(untitled.join("junk.vizdaw")).unwrap();

    let row = rescue_untitled(&parent, &into).unwrap();
    assert_eq!(
        row.line,
        format!(
            "2 recordings from an untitled project that was not closed were moved to “{}”: \
             Untitled/x.caf, Untitled/y.caf.",
            into.display()
        )
    );
    assert_eq!(
        row.folder,
        Some(into.join("Untitled").display().to_string())
    );
    assert_eq!(names(&into.join("Untitled")), ["x.caf", "y.caf"]);
    assert_eq!(std::fs::read(into.join("Untitled/x.caf")).unwrap(), x);
    assert_eq!(std::fs::read(into.join("Untitled/y.caf")).unwrap(), y);
    // What is not a recording stays, in the claimed package.
    let c = claimed(&parent);
    assert_eq!(names(&c.join("Media/Recorded")), ["empty.caf", "plain.caf"]);
    assert!(!package.exists());
    for p in &others {
        assert!(p.join("Media/Recorded/x.caf").is_file(), "{p:?} untouched");
    }
    // A later launch finds nothing more, also once the claiming VizDAW is
    // dead: no line, no second folder.
    std::fs::rename(&c, &package).unwrap();
    assert_eq!(rescue_untitled(&parent, &into), None);
    assert!(package.is_dir(), "nothing to move: not claimed");
    assert_eq!(names(&into), ["Untitled"]);

    // The app's call: the scratch folder and the support folder.
    let support = dir.path().join("support");
    vizdaw_ffi::recovery::set_support_dir(support.display().to_string()).unwrap();
    recording(&take("z.caf"), 10, WriteMode::Recording);
    let row = recover_untitled_recordings().unwrap().unwrap();
    let folder = support.join(RECOVERED_DIR);
    assert_eq!(
        row.line,
        format!(
            "1 recording from an untitled project that was not closed was moved to “{}”: \
             Untitled/z.caf.",
            folder.display()
        )
    );
    assert!(folder.join("Untitled/z.caf").is_file());
    assert_eq!(recover_untitled_recordings().unwrap(), None);
    live.kill().unwrap();
    live.wait().unwrap();
    set_scratch_dir(None);
}

#[test]
fn a_second_rescue_never_replaces_the_first() {
    let dir = tempfile::tempdir().unwrap();
    let into = dir.path().join("into");
    lost(
        dir.path(),
        &format!("{}-1.vizdaw", dead_pid()),
        &[("x.caf", 10)],
    );
    rescue_untitled(dir.path(), &into).unwrap();
    let first = std::fs::read(into.join("Untitled/x.caf")).unwrap();
    lost(
        dir.path(),
        &format!("{}-1.vizdaw", dead_pid()),
        &[("x.caf", 999)],
    );
    let row = rescue_untitled(dir.path(), &into).unwrap();
    assert_eq!(
        row.folder,
        Some(into.join("Untitled 2").display().to_string())
    );
    assert!(row.line.ends_with(": Untitled 2/x.caf."), "{}", row.line);
    assert_eq!(std::fs::read(into.join("Untitled/x.caf")).unwrap(), first);
    assert_ne!(std::fs::read(into.join("Untitled 2/x.caf")).unwrap(), first);
}

/// Two lost projects in one launch: a folder each, and the line says
/// "projects".
#[test]
fn two_lost_projects_go_to_a_folder_each() {
    let dir = tempfile::tempdir().unwrap();
    let into = dir.path().join("into");
    let dead = dead_pid();
    lost(
        dir.path(),
        &format!("{dead}-18c0-1.vizdaw"),
        &[("x.caf", 10)],
    );
    lost(
        dir.path(),
        &format!("{dead}-18c0-2.vizdaw"),
        &[("x.caf", 20)],
    );
    let row = rescue_untitled(dir.path(), &into).unwrap();
    assert_eq!(
        row.line,
        format!(
            "2 recordings from untitled projects that were not closed were moved to “{}”: \
             Untitled/x.caf, Untitled 2/x.caf.",
            into.display()
        )
    );
    assert_eq!(
        row.folder,
        Some(into.join("Untitled").display().to_string())
    );
    assert_eq!(tree(&into).len(), 2);
}

#[test]
fn a_rescue_that_fails_leaves_the_originals() {
    let dir = tempfile::tempdir().unwrap();
    let into = dir.path().join("into");
    std::fs::write(&into, b"a file").unwrap();
    lost(
        dir.path(),
        &format!("{}-1.vizdaw", dead_pid()),
        &[("x.caf", 10), ("y.caf", 20)],
    );
    let before: Vec<Vec<u8>> = tree(dir.path()).into_values().collect();
    let row = rescue_untitled(dir.path(), &into).unwrap();
    assert_eq!(row.folder, None);
    let c = claimed(dir.path()).join("Media/Recorded");
    assert_eq!(names(&c), ["x.caf", "y.caf"]);
    assert!(
        row.line.starts_with(&format!(
            "2 recordings could not be moved and are still in place: {} (",
            c.join("x.caf").display()
        )),
        "{}",
        row.line
    );
    let after: Vec<Vec<u8>> = tree(dir.path()).into_values().collect();
    assert_eq!(after.len(), before.len());
    for b in &before {
        assert!(after.contains(b));
    }
    // The next launch, where the folder can be made, moves them.
    std::fs::remove_file(&into).unwrap();
    std::fs::rename(
        claimed(dir.path()),
        dir.path()
            .join(UNTITLED_DIR)
            .join(format!("{}-1.vizdaw", dead_pid())),
    )
    .unwrap();
    rescue_untitled(dir.path(), &into).unwrap();
    assert_eq!(names(&into.join("Untitled")), ["x.caf", "y.caf"]);
}

/// A VizDAW that died between its claim and its move: its pid is dead now.
#[test]
fn a_claimed_package_is_rescued_when_its_vizdaw_died() {
    for tail in ["r1", "18c0ffee-r1"] {
        let dir = tempfile::tempdir().unwrap();
        let into = dir.path().join("into");
        lost(
            dir.path(),
            &format!("{}-{tail}.vizdaw", dead_pid()),
            &[("x.caf", 10)],
        );
        assert!(rescue_untitled(dir.path(), &into).unwrap().folder.is_some());
        assert_eq!(names(&into.join("Untitled")), ["x.caf"]);
    }
}

#[test]
fn a_package_its_session_closed_is_left() {
    let dir = tempfile::tempdir().unwrap();
    let into = dir.path().join("into");
    let package = lost(
        dir.path(),
        &format!("{}-1.vizdaw", dead_pid()),
        &[("x.caf", 10)],
    );
    std::fs::write(package.join(CLOSED), b"").unwrap();
    let before = tree(dir.path());
    assert_eq!(rescue_untitled(dir.path(), &into), None);
    assert_eq!(tree(dir.path()), before);
    assert!(!into.exists());
}

/// A dot-named take (an old build could make one) is moved under a name
/// the folder shows, never over another one.
#[test]
fn a_dot_named_recording_gets_a_name_that_shows() {
    let dir = tempfile::tempdir().unwrap();
    let into = dir.path().join("into");
    lost(
        dir.path(),
        &format!("{}-1.vizdaw", dead_pid()),
        &[
            (".caf", 5),
            (".Vox.caf", 10),
            ("Vox.caf", 20),
            (". .Vox.caf", 30),
        ],
    );
    let before = tree(&dir.path().join(UNTITLED_DIR));
    rescue_untitled(dir.path(), &into).unwrap();
    assert_eq!(
        names(&into.join("Untitled")),
        ["Track.caf", "Vox 2.caf", "Vox 3.caf", "Vox.caf"]
    );
    let after = tree(&into);
    let plain = before
        .iter()
        .find(|(p, _)| p.ends_with("Vox.caf"))
        .unwrap()
        .1;
    assert_eq!(after.get(&into.join("Untitled/Vox.caf")), Some(plain));
    for b in before.values() {
        assert!(after.values().any(|a| a == b), "every take is there");
    }
}

/// A link is no recording of the package, nor is a linked package one.
#[cfg(unix)]
#[test]
fn links_are_left() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let into = dir.path().join("into");
    let dead = dead_pid();
    let elsewhere = dir.path().join("elsewhere.vizdaw");
    recording(
        &elsewhere.join("Media/Recorded/x.caf"),
        10,
        WriteMode::Recording,
    );
    let untitled = dir.path().join(UNTITLED_DIR);
    let recorded = untitled.join(format!("{dead}-2.vizdaw/Media/Recorded"));
    std::fs::create_dir_all(&recorded).unwrap();
    symlink(&elsewhere, untitled.join(format!("{dead}-1.vizdaw"))).unwrap();
    symlink(
        elsewhere.join("Media/Recorded/x.caf"),
        recorded.join("x.caf"),
    )
    .unwrap();
    assert_eq!(rescue_untitled(dir.path(), &into), None);
    assert!(elsewhere.join("Media/Recorded/x.caf").is_file());
    assert!(recorded.join("x.caf").is_symlink());
}

/// Preflight F6: a crash inside Save As leaves takes whose data the saved
/// project shares (hard links). The recovered file is a copy of its own.
#[cfg(unix)]
#[test]
fn a_hard_linked_recording_is_copied_not_moved() {
    let dir = tempfile::tempdir().unwrap();
    let into = dir.path().join("into");
    let package = lost(
        dir.path(),
        &format!("{}-1.vizdaw", dead_pid()),
        &[("x.caf", 10)],
    );
    let saved = dir.path().join("saved.caf");
    std::fs::hard_link(package.join("Media/Recorded/x.caf"), &saved).unwrap();
    let bytes = std::fs::read(&saved).unwrap();
    let row = rescue_untitled(dir.path(), &into).unwrap();
    assert!(row.line.starts_with("1 recording from"), "{}", row.line);
    let moved = into.join("Untitled/x.caf");
    assert_eq!(std::fs::read(&moved).unwrap(), bytes);
    assert_eq!(names(&claimed(dir.path()).join("Media/Recorded")).len(), 0);
    // Written in place, as an editor does.
    std::fs::write(&moved, b"edited").unwrap();
    assert_eq!(std::fs::read(&saved).unwrap(), bytes);
}

/// Folders whose permissions a test took away, given back at the end.
#[cfg(unix)]
struct Shut(PathBuf);

#[cfg(unix)]
impl Shut {
    /// `None` when permissions do not bind this user (root).
    fn new(dir: &Path, mode: u32) -> Option<Shut> {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode)).unwrap();
        let s = Shut(dir.to_path_buf());
        let bound = std::fs::File::create(dir.join(".probe")).is_err();
        bound.then_some(s)
    }
}

#[cfg(unix)]
impl Drop for Shut {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
    }
}

/// Preflight F5: a package that cannot be claimed (its folder is
/// read-only) keeps its recordings, and they are told at their own paths.
#[cfg(unix)]
#[test]
fn a_refused_claim_moves_nothing_and_is_told() {
    let dir = tempfile::tempdir().unwrap();
    let into = dir.path().join("into");
    let package = lost(
        dir.path(),
        &format!("{}-1.vizdaw", dead_pid()),
        &[("x.caf", 10)],
    );
    let before = tree(dir.path());
    let Some(shut) = Shut::new(&dir.path().join(UNTITLED_DIR), 0o555) else {
        return;
    };
    let row = rescue_untitled(dir.path(), &into).unwrap();
    drop(shut);
    assert_eq!(row.folder, None);
    assert!(
        row.line.starts_with(&format!(
            "1 recording could not be moved and is still in place: {} (",
            package.join("Media/Recorded/x.caf").display()
        )),
        "{}",
        row.line
    );
    assert_eq!(tree(dir.path()), before);
    assert!(!into.exists(), "no empty folder");
}

/// A read-only `Media/Recorded`: nothing moves, nothing is copied (else
/// every launch would add a copy), and no empty folder stays.
#[cfg(unix)]
#[test]
fn recordings_that_cannot_leave_their_folder_are_told_and_not_copied() {
    for linked in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let into = dir.path().join("into");
        let package = lost(
            dir.path(),
            &format!("{}-1.vizdaw", dead_pid()),
            &[("x.caf", 10)],
        );
        if linked {
            // This one goes by copy.
            std::fs::hard_link(
                package.join("Media/Recorded/x.caf"),
                dir.path().join("saved.caf"),
            )
            .unwrap();
        }
        let Some(mut shut) = Shut::new(&package.join("Media/Recorded"), 0o555) else {
            return;
        };
        let row = rescue_untitled(dir.path(), &into).unwrap();
        let c = claimed(dir.path()).join("Media/Recorded");
        shut.0 = c.clone();
        assert_eq!(row.folder, None);
        assert!(
            row.line.contains(&c.join("x.caf").display().to_string()),
            "{}",
            row.line
        );
        assert!(c.join("x.caf").is_file());
        assert_eq!(names(&into), Vec::<String>::new());
    }
}

/// A recording the system refuses to read may be one the user wants: it is
/// told, and left. The others are moved.
#[cfg(unix)]
#[test]
fn a_recording_that_cannot_be_read_is_told() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let into = dir.path().join("into");
    let package = lost(
        dir.path(),
        &format!("{}-1.vizdaw", dead_pid()),
        &[("x.caf", 10), ("y.caf", 10)],
    );
    let y = package.join("Media/Recorded/y.caf");
    std::fs::set_permissions(&y, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::File::open(&y).is_ok() {
        return; // root
    }
    let row = rescue_untitled(dir.path(), &into).unwrap();
    let left = claimed(dir.path()).join("Media/Recorded/y.caf");
    assert!(
        row.line.contains(&format!(
            "Untitled/x.caf. 1 recording could not be moved and is still in place: {} (",
            left.display()
        )),
        "{}",
        row.line
    );
    assert!(left.is_file());
    // Alone, it is no reason to touch the package.
    let again = dir
        .path()
        .join(UNTITLED_DIR)
        .join(format!("{}-1.vizdaw", dead_pid()));
    std::fs::rename(claimed(dir.path()), &again).unwrap();
    let row = rescue_untitled(dir.path(), &into).unwrap();
    assert_eq!(row.folder, None);
    assert!(
        row.line
            .contains(&again.join("Media/Recorded/y.caf").display().to_string()),
        "{}",
        row.line
    );
    assert_eq!(names(&into), ["Untitled"]);
}
