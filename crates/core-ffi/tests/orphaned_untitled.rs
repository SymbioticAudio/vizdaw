//! Recordings an untitled project lost in a crash (slice 10r Task 1):
//! recording-mode files left under `Untitled Song <n>/Media/Recorded/` of
//! the scratch folder by a VizDAW that is no longer running (its owner
//! file says which) are moved to a folder of their own, never to the Trash
//! and never over another file; a running VizDAW's packages, those a
//! session closed itself and folders with no owner file are left alone.
//!
//! One test per binary uses the scratch folder override, which is
//! process-wide; every other test gives the call its folders.

mod common;

use core_media::caf::{CafWriter, WriteMode};
use core_model::format::BitDepth;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use vizdaw_ffi::media::{
    CLOSED, OWNER_PREFIX, make_scratch_root, scratch_parent, set_scratch_dir, this_machine,
};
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
    let mut c = common::quick_exit().spawn().unwrap();
    c.wait().unwrap();
    c.id()
}

/// A package `name` in `parent` whose owner file names `owner`
/// (`<pid>-<start>`), holding `files` in `Media/Recorded`, each with so
/// many frames.
fn owned(parent: &Path, name: &str, owner: &str, files: &[(&str, usize)]) -> PathBuf {
    let package = parent.join(name);
    std::fs::create_dir_all(&package).unwrap();
    std::fs::write(package.join(owner_file(owner)), b"").unwrap();
    for (f, frames) in files {
        recording(
            &package.join("Media/Recorded").join(f),
            *frames,
            WriteMode::Recording,
        );
    }
    package
}

/// The owner file of the VizDAW `owner` (`<pid>-<start>`) on this machine
/// (and in this pid namespace), or `owner` as it is when it names a place.
fn owner_file(owner: &str) -> String {
    if owner.contains('@') {
        format!("{OWNER_PREFIX}{owner}")
    } else {
        format!("{OWNER_PREFIX}{owner}@{}", this_machine())
    }
}

/// A dead VizDAW's package `name` in `parent` ([`owned`]).
fn lost(parent: &Path, name: &str, files: &[(&str, usize)]) -> PathBuf {
    owned(parent, name, &format!("{}-1", dead_pid()), files)
}

/// The owner files in `package`.
fn owners(package: &Path) -> Vec<String> {
    names(package)
        .into_iter()
        .filter(|n| n.starts_with(OWNER_PREFIX))
        .collect()
}

/// `package` was claimed by this process: its one owner file is ours.
fn claimed(package: &Path) -> bool {
    let o = owners(package);
    o.len() == 1 && o[0].starts_with(&format!("{OWNER_PREFIX}{}-", std::process::id()))
}

/// The claiming VizDAW died: its owner file names a dead pid again.
fn unclaim(package: &Path) {
    assert!(claimed(package), "{:?}", owners(package));
    std::fs::rename(
        package.join(&owners(package)[0]),
        package.join(owner_file(&format!("{}-1", dead_pid()))),
    )
    .unwrap();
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

#[test]
fn recordings_a_dead_untitled_project_left_are_moved_to_the_folder() {
    let dir = tempfile::tempdir().unwrap();
    // The overrides: nothing here looks at the real music or support
    // folder.
    set_scratch_dir(Some(dir.path().join("scratch")));
    let parent = scratch_parent();
    assert_eq!(parent, dir.path().join("scratch"));
    let into = dir.path().join("Recovered");
    // A pid that has exited, one that runs (a child), pid 1 (running, not
    // ours to signal) and this process.
    let dead = dead_pid();
    let mut live = common::sleeper(30).spawn().unwrap();
    let package = lost(&parent, "Untitled Song 1", &[("y.caf", 10)]);
    let take = |name: &str| package.join("Media/Recorded").join(name);
    recording(&take("x.caf"), 12, WriteMode::Recording);
    // Not recordings, or empty: left.
    recording(&take("plain.caf"), 10, WriteMode::Normal);
    recording(&take("empty.caf"), 0, WriteMode::Recording);
    let bytes = |n: &str| std::fs::read(take(n)).unwrap();
    let (x, y) = (bytes("x.caf"), bytes("y.caf"));
    let others = [
        owned(&parent, "Untitled Song 2", &format!("{}-1", live.id()), &[]),
        // Windows: pid 4, the System process.
        owned(
            &parent,
            "Untitled Song 3",
            if cfg!(windows) { "4-1" } else { "1-1" },
            &[],
        ),
        // A package with a dead VizDAW's owner file and a live one's.
        owned(&parent, "Untitled Song 4", &format!("{dead}-2"), &[]),
        // This process's own package, as a session makes it.
        make_scratch_root(1).unwrap(),
    ];
    std::fs::write(others[2].join(owner_file(&format!("{}-1", live.id()))), b"").unwrap();
    assert_eq!(others[3], parent.join("Untitled Song 5"));
    for p in &others {
        recording(&p.join("Media/Recorded/x.caf"), 10, WriteMode::Recording);
    }
    std::fs::create_dir_all(parent.join("junk.vizdaw")).unwrap();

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
    assert!(claimed(&package));
    assert_eq!(
        names(&package.join("Media/Recorded")),
        ["empty.caf", "plain.caf"]
    );
    for p in &others {
        assert!(p.join("Media/Recorded/x.caf").is_file(), "{p:?} untouched");
    }
    assert!(!claimed(&others[0]) && !claimed(&others[2]));
    // A later launch finds nothing more, also once the claiming VizDAW is
    // dead: no line, no second folder.
    unclaim(&package);
    assert_eq!(rescue_untitled(&parent, &into), None);
    assert!(!claimed(&package), "nothing to move: not claimed");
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
    lost(dir.path(), "Untitled Song 1", &[("x.caf", 10)]);
    rescue_untitled(dir.path(), &into).unwrap();
    let first = std::fs::read(into.join("Untitled/x.caf")).unwrap();
    lost(dir.path(), "Untitled Song 1", &[("x.caf", 999)]);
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
    owned(
        dir.path(),
        "Untitled Song 1",
        &format!("{dead}-18c0"),
        &[("x.caf", 10)],
    );
    owned(
        dir.path(),
        "Untitled Song 2",
        &format!("{dead}-18c0"),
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
    let package = lost(
        dir.path(),
        "Untitled Song 1",
        &[("x.caf", 10), ("y.caf", 20)],
    );
    let before: Vec<Vec<u8>> = tree(dir.path()).into_values().collect();
    let row = rescue_untitled(dir.path(), &into).unwrap();
    assert_eq!(row.folder, None);
    assert!(claimed(&package));
    let c = package.join("Media/Recorded");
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
    // The next launch, where the folder can be made, moves them, and the
    // package, left with nothing else, goes.
    std::fs::remove_file(&into).unwrap();
    unclaim(&package);
    rescue_untitled(dir.path(), &into).unwrap();
    assert_eq!(names(&into.join("Untitled")), ["x.caf", "y.caf"]);
    assert!(!package.exists());
}

/// A VizDAW that died between its claim and its move: its pid is dead
/// now, and so are both of a package's owner files.
#[test]
fn a_claimed_package_is_rescued_when_its_vizdaw_died() {
    for second in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let into = dir.path().join("into");
        let package = owned(
            dir.path(),
            "Untitled Song 1",
            &format!("{}-18c0ffee", dead_pid()),
            &[("x.caf", 10)],
        );
        if second {
            std::fs::write(package.join(owner_file(&format!("{}-1", dead_pid()))), b"").unwrap();
        }
        assert!(rescue_untitled(dir.path(), &into).unwrap().folder.is_some());
        assert_eq!(names(&into.join("Untitled")), ["x.caf"]);
    }
}

#[test]
fn a_package_its_session_closed_is_left() {
    let dir = tempfile::tempdir().unwrap();
    let into = dir.path().join("into");
    let package = lost(dir.path(), "Untitled Song 1", &[("x.caf", 10)]);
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
    let package = lost(
        dir.path(),
        "Untitled Song 1",
        &[
            (".caf", 5),
            (".Vox.caf", 10),
            ("Vox.caf", 20),
            (". .Vox.caf", 30),
        ],
    );
    let mut before = tree(&package);
    before.retain(|p, _| p.extension().is_some_and(|e| e == "caf"));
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
    let elsewhere = owned(
        &dir.path().join("elsewhere"),
        "Untitled Song 1",
        &format!("{dead}-1"),
        &[("x.caf", 10)],
    );
    let parent = dir.path().join("VizDAW");
    let recorded =
        owned(&parent, "Untitled Song 2", &format!("{dead}-1"), &[]).join("Media/Recorded");
    std::fs::create_dir_all(&recorded).unwrap();
    symlink(&elsewhere, parent.join("Untitled Song 1")).unwrap();
    symlink(
        elsewhere.join("Media/Recorded/x.caf"),
        recorded.join("x.caf"),
    )
    .unwrap();
    assert_eq!(rescue_untitled(&parent, &into), None);
    assert!(elsewhere.join("Media/Recorded/x.caf").is_file());
    assert!(recorded.join("x.caf").is_symlink());
    assert!(!claimed(&elsewhere) && !claimed(recorded.parent().unwrap().parent().unwrap()));
}

/// Preflight F6: a crash inside Save As leaves takes whose data the saved
/// project shares (hard links). The recovered file is a copy of its own.
#[cfg(unix)]
#[test]
fn a_hard_linked_recording_is_copied_not_moved() {
    let dir = tempfile::tempdir().unwrap();
    let into = dir.path().join("into");
    let package = lost(dir.path(), "Untitled Song 1", &[("x.caf", 10)]);
    let saved = dir.path().join("saved.caf");
    std::fs::hard_link(package.join("Media/Recorded/x.caf"), &saved).unwrap();
    let bytes = std::fs::read(&saved).unwrap();
    let row = rescue_untitled(dir.path(), &into).unwrap();
    assert!(row.line.starts_with("1 recording from"), "{}", row.line);
    let moved = into.join("Untitled/x.caf");
    assert_eq!(std::fs::read(&moved).unwrap(), bytes);
    assert!(!package.exists(), "nothing else was in it");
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
    let package = lost(dir.path(), "Untitled Song 1", &[("x.caf", 10)]);
    let before = tree(dir.path());
    let Some(shut) = Shut::new(&package, 0o555) else {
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
        let package = lost(dir.path(), "Untitled Song 1", &[("x.caf", 10)]);
        if linked {
            // This one goes by copy.
            std::fs::hard_link(
                package.join("Media/Recorded/x.caf"),
                dir.path().join("saved.caf"),
            )
            .unwrap();
        }
        let Some(shut) = Shut::new(&package.join("Media/Recorded"), 0o555) else {
            return;
        };
        let row = rescue_untitled(dir.path(), &into).unwrap();
        let c = package.join("Media/Recorded");
        assert!(claimed(&package));
        assert_eq!(row.folder, None);
        assert!(
            row.line.contains(&c.join("x.caf").display().to_string()),
            "{}",
            row.line
        );
        assert!(c.join("x.caf").is_file());
        assert_eq!(names(&into), Vec::<String>::new());
        drop(shut);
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
        "Untitled Song 1",
        &[("x.caf", 10), ("y.caf", 10)],
    );
    let y = package.join("Media/Recorded/y.caf");
    std::fs::set_permissions(&y, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::File::open(&y).is_ok() {
        return; // root
    }
    let row = rescue_untitled(dir.path(), &into).unwrap();
    assert!(claimed(&package));
    let left = package.join("Media/Recorded/y.caf");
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
    unclaim(&package);
    let row = rescue_untitled(dir.path(), &into).unwrap();
    assert_eq!(row.folder, None);
    assert!(
        row.line.contains(&left.display().to_string()),
        "{}",
        row.line
    );
    assert!(!claimed(&package), "not claimed");
    assert_eq!(names(&into), ["Untitled"]);
}

/// The owner's answer (2026-12-04): a folder in the scratch folder with no
/// owner file is the user's, whatever its name and whatever it holds; it is
/// never claimed, rescued or removed. Nor is one whose owner file names no
/// pid.
#[test]
fn a_folder_without_an_owner_file_is_never_taken() {
    let dir = tempfile::tempdir().unwrap();
    let into = dir.path().join("into");
    let mine = dir.path().join("Untitled Song 3");
    recording(&mine.join("Media/Recorded/x.caf"), 10, WriteMode::Recording);
    std::fs::create_dir_all(dir.path().join("Untitled Song 4/Media/Recorded")).unwrap();
    let odd = owned(dir.path(), "Untitled Song 5", "x-1", &[("x.caf", 10)]);
    let before = tree(dir.path());
    assert_eq!(rescue_untitled(dir.path(), &into), None);
    assert_eq!(tree(dir.path()), before);
    assert!(dir.path().join("Untitled Song 4/Media/Recorded").is_dir());
    assert!(!claimed(&odd));
    assert!(!into.exists());
}

/// After the takes are moved, a package left with nothing but VizDAW's own
/// files goes (its marks, caches, document files, empty `Media` folders);
/// one with anything else stays as it is. A lost package with nothing to
/// move and nothing else goes too, untold.
#[test]
fn a_rescued_package_goes_unless_it_holds_more() {
    let dir = tempfile::tempdir().unwrap();
    let into = dir.path().join("into");
    let bare = lost(dir.path(), "Untitled Song 1", &[("x.caf", 10)]);
    for f in [
        "Media/.overviews/ab.ov",
        "Interchange/e.json",
        "project.json",
    ] {
        std::fs::create_dir_all(bare.join(f).parent().unwrap()).unwrap();
        std::fs::write(bare.join(f), b"x").unwrap();
    }
    std::fs::create_dir_all(bare.join("Media/Edits")).unwrap();
    let kept = lost(dir.path(), "Untitled Song 2", &[("x.caf", 10)]);
    std::fs::write(kept.join("notes.txt"), b"mine").unwrap();
    let imported = lost(dir.path(), "Untitled Song 3", &[]);
    std::fs::create_dir(imported.join("Media")).unwrap();
    std::fs::write(imported.join("Media/beat.caf"), b"an import").unwrap();
    let empty = lost(dir.path(), "Untitled Song 4", &[]);
    std::fs::create_dir_all(empty.join("Media/Recorded")).unwrap();
    let row = rescue_untitled(dir.path(), &into).unwrap();
    assert!(
        row.line.ends_with(": Untitled/x.caf, Untitled 2/x.caf."),
        "{}",
        row.line
    );
    assert!(!bare.exists());
    assert!(!empty.exists());
    assert_eq!(std::fs::read(kept.join("notes.txt")).unwrap(), b"mine");
    assert!(kept.join("Media/Recorded").is_dir());
    assert!(claimed(&kept));
    assert_eq!(
        std::fs::read(imported.join("Media/beat.caf")).unwrap(),
        b"an import"
    );
    assert!(!claimed(&imported), "nothing to move: not taken");
    assert_eq!(
        names(dir.path()),
        ["Untitled Song 2", "Untitled Song 3", "into"]
    );
}

/// Final review C1: `~/Music` may be shared or synced between machines,
/// and a sandbox may have a pid namespace of its own. A folder whose owner
/// file names another machine, or another pid namespace, is never taken,
/// whatever its pid: that pid means nothing here. Left alone, untold. The
/// same folder of this machine and namespace with a dead pid is rescued.
#[test]
fn another_machines_or_namespaces_folder_is_never_taken() {
    let dir = tempfile::tempdir().unwrap();
    let into = dir.path().join("into");
    let dead = dead_pid();
    let host = this_machine().split('.').next().unwrap();
    let elsewhere = [
        format!("{dead}-1@another-host"),
        format!("{dead}-1@another-host.4026531836"),
        // This machine, another namespace.
        format!("{dead}-1@{host}.1"),
        // The old name, with no place.
        format!("{dead}-1"),
    ];
    for (k, owner) in elsewhere.iter().enumerate() {
        let p = dir.path().join(format!("Untitled Song {}", k + 1));
        recording(&p.join("Media/Recorded/x.caf"), 10, WriteMode::Recording);
        std::fs::write(p.join(format!("{OWNER_PREFIX}{owner}")), b"").unwrap();
    }
    // An empty one too: not removed either.
    let empty = dir.path().join("Untitled Song 9");
    std::fs::create_dir(&empty).unwrap();
    std::fs::write(
        empty.join(format!("{OWNER_PREFIX}{dead}-1@another-host")),
        b"",
    )
    .unwrap();
    let before = tree(dir.path());
    assert_eq!(rescue_untitled(dir.path(), &into), None);
    assert_eq!(tree(dir.path()), before);
    assert!(empty.is_dir());
    assert!(!into.exists());
    // Here, and dead: rescued.
    let here = lost(dir.path(), "Untitled Song 5", &[("y.caf", 10)]);
    let row = rescue_untitled(dir.path(), &into).unwrap();
    assert!(row.line.ends_with(": Untitled/y.caf."), "{}", row.line);
    assert!(!here.exists());
    let mut after = tree(dir.path());
    after.retain(|p, _| !p.starts_with(&into));
    assert_eq!(after, before);
}

/// A one-sequence song named `name`, for an autosave.
fn song(name: &str) -> core_model::document::Document {
    core_model::command::apply(
        &core_model::document::Document::new(),
        &core_model::command::Command::Sequence(core_model::command::SequenceCmd::New {
            name: name.into(),
        }),
    )
    .unwrap()
    .doc
}

fn sequence_name(package: &Path) -> String {
    let doc = core_model::file::load(package).unwrap();
    doc.sequences().values().next().unwrap().name.clone()
}

/// Owner, 2026-12-23: a never-saved song with an autosave comes back as a
/// song, its takes in it; the newest autosave that reads is used.
#[test]
fn a_lost_song_with_an_autosave_becomes_a_song() {
    let dir = tempfile::tempdir().unwrap();
    let into = dir.path().join("into");
    let parent = dir.path().join("music");
    for (n, words) in [(1, "first"), (2, "second")] {
        let p = lost(&parent, &format!("Untitled Song {n}"), &[("x.caf", 10)]);
        core_model::file::autosave(&song("older"), &p, core_model::history::Timestamp(1)).unwrap();
        core_model::file::autosave(&song(words), &p, core_model::history::Timestamp(2)).unwrap();
        // The newest was cut off by the crash.
        std::fs::write(
            p.join("Autosave/project-00000000000000000003.json"),
            b"{\"docu",
        )
        .unwrap();
    }
    // The name is taken, by a file of the user's.
    std::fs::write(parent.join("Recovered Song.vizdaw"), b"mine").unwrap();

    let row = rescue_untitled(&parent, &into).unwrap();
    let songs = [
        parent.join("Recovered Song 2.vizdaw"),
        parent.join("Recovered Song 3.vizdaw"),
    ];
    assert_eq!(row.songs, songs.each_ref().map(|p| p.display().to_string()));
    assert_eq!(row.folder, None, "the takes stay in their songs");
    assert_eq!(
        row.line,
        format!(
            "2 songs that were never saved were recovered: “{}”, “{}”.",
            songs[0].display(),
            songs[1].display()
        )
    );
    assert_eq!(sequence_name(&songs[0]), "first");
    assert_eq!(sequence_name(&songs[1]), "second");
    for s in &songs {
        assert!(s.join("Media/Recorded/x.caf").is_file());
        assert_eq!(owners(s), Vec::<String>::new(), "the user's from now on");
    }
    assert_eq!(
        std::fs::read(parent.join("Recovered Song.vizdaw")).unwrap(),
        b"mine"
    );
    assert_eq!(names(&parent).len(), 3, "{:?}", names(&parent));
    assert!(!into.exists());
    assert_eq!(rescue_untitled(&parent, &into), None, "told once");
}

/// A recovery cut short after its rename is finished without writing the
/// song again: the user may have worked on it since.
#[test]
fn a_recovered_song_is_never_written_again() {
    let dir = tempfile::tempdir().unwrap();
    let into = dir.path().join("into");
    let p = lost(dir.path(), "Recovered Song.vizdaw", &[("x.caf", 10)]);
    core_model::file::autosave(&song("old"), &p, core_model::history::Timestamp(1)).unwrap();
    core_model::file::save(&song("worked on"), &p).unwrap();
    let row = rescue_untitled(dir.path(), &into).unwrap();
    assert_eq!(row.songs, [p.display().to_string()]);
    assert_eq!(sequence_name(&p), "worked on");
    assert_eq!(owners(&p), Vec::<String>::new());
    assert_eq!(rescue_untitled(dir.path(), &into), None);
}

/// No autosave reads: nothing is moved or removed, and it is told.
#[test]
fn a_song_whose_autosave_cannot_be_read_stays_and_is_told() {
    let dir = tempfile::tempdir().unwrap();
    let into = dir.path().join("into");
    let p = lost(dir.path(), "Untitled Song 1", &[("x.caf", 10)]);
    std::fs::create_dir_all(p.join("Autosave")).unwrap();
    std::fs::write(
        p.join("Autosave/project-00000000000000000001.json"),
        b"not a song",
    )
    .unwrap();
    let before = tree(dir.path());
    let row = rescue_untitled(dir.path(), &into).unwrap();
    assert_eq!((row.songs.len(), &row.folder), (0, &None));
    assert!(
        row.line.starts_with(&format!(
            "1 song that was never saved could not be recovered and is still in place: {} (",
            p.display()
        )),
        "{}",
        row.line
    );
    assert_eq!(tree(dir.path()), before);
}

/// Never through a link in the package.
#[cfg(unix)]
#[test]
fn an_autosave_folder_that_is_a_link_is_not_followed() {
    let dir = tempfile::tempdir().unwrap();
    let parent = dir.path().join("music");
    let p = lost(&parent, "Untitled Song 1", &[]);
    let elsewhere = dir.path().join("elsewhere");
    core_model::file::autosave(&song("x"), &elsewhere, core_model::history::Timestamp(1)).unwrap();
    std::os::unix::fs::symlink(elsewhere.join("Autosave"), p.join("Autosave")).unwrap();
    let before = (tree(&elsewhere), names(&p));
    let row = rescue_untitled(&parent, &dir.path().join("into")).unwrap();
    assert!(row.songs.is_empty(), "{}", row.line);
    assert_eq!((tree(&elsewhere), names(&p)), before);
}
