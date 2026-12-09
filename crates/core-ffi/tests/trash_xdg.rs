//! The desktop's Trash on Linux (slice 10r Task 13; freedesktop.org Trash
//! specification 1.0). Every Trash here is a temporary folder: no test
//! touches the user's Trash or a disk's own `.Trash`.
// Unix only: it tests the `cfg(unix)` freedesktop.org Trash module;
// Windows trashes through platform-windows.
#![cfg(unix)]

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use vizdaw_ffi::durable::{DiskFault, set_disk_faults};
use vizdaw_ffi::trash_xdg::{TrashPlaces, info_text, mount_top, move_to_disk_trash, move_to_trash};

/// The disk faults are process-wide: one test at a time.
static ONE: Mutex<()> = Mutex::new(());

fn one() -> MutexGuard<'static, ()> {
    let g = ONE.lock().unwrap_or_else(|p| p.into_inner());
    set_disk_faults(&[]);
    g
}

fn uid() -> u32 {
    // SAFETY: `geteuid` takes no arguments and cannot fail.
    unsafe { libc::geteuid() }
}

fn root() -> bool {
    uid() == 0
}

/// A temporary folder with `home/Trash` (not made yet) and `work`.
struct Setup {
    dir: tempfile::TempDir,
    places: TrashPlaces,
}

impl Setup {
    fn new() -> Setup {
        Setup::in_dir(tempfile::tempdir().unwrap())
    }

    fn in_dir(dir: tempfile::TempDir) -> Setup {
        let places = TrashPlaces {
            home_trash: dir.path().join("home/.local/share/Trash"),
            uid: uid(),
        };
        fs::create_dir_all(dir.path().join("work")).unwrap();
        Setup { dir, places }
    }

    fn work(&self) -> PathBuf {
        // As the Trash writes it: no link in the parents (macOS: /private).
        fs::canonicalize(self.dir.path().join("work")).unwrap()
    }

    fn trash(&self) -> &Path {
        &self.places.home_trash
    }
}

fn names(dir: &Path) -> Vec<OsString> {
    let mut v: Vec<OsString> = match fs::read_dir(dir) {
        Ok(rd) => rd.map(|e| e.unwrap().file_name()).collect(),
        Err(_) => Vec::new(),
    };
    v.sort();
    v
}

fn strs(v: &[&str]) -> Vec<OsString> {
    v.iter().map(OsString::from).collect()
}

fn info(trash: &Path, name: &str) -> String {
    fs::read_to_string(trash.join("info").join(format!("{name}.trashinfo"))).unwrap()
}

/// The `Path=` line of an info file.
fn info_path(text: &str) -> &str {
    text.lines()
        .find_map(|l| l.strip_prefix("Path="))
        .unwrap_or_else(|| panic!("no Path= in {text:?}"))
}

/// Local time now, as the info file writes it.
fn local_now() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as libc::time_t;
    // SAFETY: `tm` is plain data; `localtime_r` fills it from `now`.
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        assert!(!libc::localtime_r(&now, &mut tm).is_null());
        tm
    };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    )
}

/// The info file: its three lines, `Path=` as given, a deletion time
/// between `before` and now.
fn assert_info(text: &str, path: &str, before: &str) {
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3, "{text:?}");
    assert_eq!(lines[0], "[Trash Info]");
    assert_eq!(lines[1], format!("Path={path}"));
    let date = lines[2].strip_prefix("DeletionDate=").expect(text);
    assert_eq!(date.len(), 19, "{date}");
    assert!(before <= date && date <= local_now().as_str(), "{date}");
}

#[test]
fn a_file_and_a_folder_go_to_the_trash() {
    let _g = one();
    let s = Setup::new();
    let before = local_now();
    let take = s.work().join("Take 1.caf");
    fs::write(&take, b"take").unwrap();
    let song = s.work().join("Song.vizdaw");
    fs::create_dir_all(song.join("Media")).unwrap();
    fs::write(song.join("Media/a.caf"), b"a").unwrap();

    move_to_trash(&s.places, &take).unwrap();
    move_to_trash(&s.places, &song).unwrap();

    assert!(!take.exists() && !song.exists());
    let files = s.trash().join("files");
    assert_eq!(names(&files), strs(&["Song.vizdaw", "Take 1.caf"]));
    assert_eq!(fs::read(files.join("Take 1.caf")).unwrap(), b"take");
    assert_eq!(
        fs::read(files.join("Song.vizdaw/Media/a.caf")).unwrap(),
        b"a"
    );
    assert_eq!(
        names(&s.trash().join("info")),
        strs(&["Song.vizdaw.trashinfo", "Take 1.caf.trashinfo"])
    );
    let work = s.work().to_string_lossy().into_owned();
    let encoded = work.replace(' ', "%20");
    assert_info(
        &info(s.trash(), "Take 1.caf"),
        &format!("{encoded}/Take%201.caf"),
        &before,
    );
    assert_info(
        &info(s.trash(), "Song.vizdaw"),
        &format!("{encoded}/Song.vizdaw"),
        &before,
    );
    // The folders are this user's alone.
    for d in ["", "files", "info"] {
        let m = fs::metadata(s.trash().join(d)).unwrap();
        assert_eq!(m.mode() & 0o777, 0o700, "{d}");
    }
}

#[test]
fn the_info_file_encodes_the_path() {
    let _g = one();
    let raw = OsStr::from_bytes(b"/home/u/My Songs/100% take \xff\xfe.caf");
    assert_eq!(
        info_text(Path::new(raw), "2026-12-03T09:05:01"),
        "[Trash Info]\nPath=/home/u/My%20Songs/100%25%20take%20%FF%FE.caf\n\
         DeletionDate=2026-12-03T09:05:01\n"
    );
    // UTF-8 is written byte by byte; what needs no escape stays.
    assert_eq!(
        info_path(&info_text(Path::new("/a/É-_.~b"), "x")),
        "/a/%C3%89-_.~b"
    );
    assert_eq!(
        info_path(&info_text(Path::new("rel/a#b?c"), "x")),
        "rel/a%23b%3Fc"
    );

    // A real file of such a name (macOS volumes take UTF-8 names only).
    let s = Setup::new();
    let mut odd = b"100% take ".to_vec();
    if cfg!(target_os = "linux") {
        odd.extend_from_slice(b"\xff");
    }
    odd.extend_from_slice(b".caf");
    let name = OsString::from_vec(odd);
    let take = s.work().join(&name);
    fs::write(&take, b"take").unwrap();
    move_to_trash(&s.places, &take).unwrap();
    assert_eq!(names(&s.trash().join("files")), vec![name.clone()]);
    let mut info_name = name.clone();
    info_name.push(".trashinfo");
    let text = fs::read_to_string(s.trash().join("info").join(info_name)).unwrap();
    let tail = if cfg!(target_os = "linux") {
        "100%25%20take%20%FF.caf"
    } else {
        "100%25%20take%20.caf"
    };
    assert!(info_path(&text).ends_with(&format!("/{tail}")), "{text}");
}

#[test]
fn a_second_file_of_the_same_name_keeps_both() {
    let _g = one();
    let s = Setup::new();
    for (d, bytes) in [("a", b"first"), ("b", b"other")] {
        let dir = s.work().join(d);
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("x.caf"), bytes).unwrap();
        move_to_trash(&s.places, &dir.join("x.caf")).unwrap();
    }
    let files = s.trash().join("files");
    assert_eq!(names(&files), strs(&["x 2.caf", "x.caf"]));
    assert_eq!(fs::read(files.join("x.caf")).unwrap(), b"first");
    assert_eq!(fs::read(files.join("x 2.caf")).unwrap(), b"other");
    let work = s.work().to_string_lossy().into_owned();
    assert_eq!(
        info_path(&info(s.trash(), "x.caf")),
        format!("{work}/a/x.caf")
    );
    assert_eq!(
        info_path(&info(s.trash(), "x 2.caf")),
        format!("{work}/b/x.caf")
    );
    // A name with no ending, and a folder.
    for d in ["c", "d"] {
        let dir = s.work().join(d).join("Untitled");
        fs::create_dir_all(&dir).unwrap();
        move_to_trash(&s.places, &dir).unwrap();
    }
    assert_eq!(
        names(&files),
        strs(&["Untitled", "Untitled 2", "x 2.caf", "x.caf"])
    );
}

#[test]
fn an_orphan_in_the_trash_is_not_replaced() {
    let _g = one();
    let s = Setup::new();
    let (files, info_dir) = (s.trash().join("files"), s.trash().join("info"));
    fs::create_dir_all(&files).unwrap();
    fs::create_dir_all(&info_dir).unwrap();
    // A file with no info file, an info file with no file, a link with
    // no target, and an empty folder (a rename would replace it).
    fs::write(files.join("x.caf"), b"orphan").unwrap();
    fs::write(info_dir.join("y.caf.trashinfo"), b"orphan info").unwrap();
    symlink("nowhere", files.join("z.caf")).unwrap();
    fs::create_dir(files.join("Song")).unwrap();
    for n in ["x.caf", "y.caf", "z.caf"] {
        fs::write(s.work().join(n), n).unwrap();
        move_to_trash(&s.places, &s.work().join(n)).unwrap();
    }
    fs::create_dir(s.work().join("Song")).unwrap();
    fs::write(s.work().join("Song/a.caf"), b"a").unwrap();
    move_to_trash(&s.places, &s.work().join("Song")).unwrap();

    assert_eq!(fs::read(files.join("x.caf")).unwrap(), b"orphan");
    assert_eq!(
        fs::read(info_dir.join("y.caf.trashinfo")).unwrap(),
        b"orphan info"
    );
    assert_eq!(
        fs::read_link(files.join("z.caf")).unwrap(),
        Path::new("nowhere")
    );
    assert_eq!(names(&files.join("Song")), Vec::<OsString>::new());
    for n in ["x", "y", "z"] {
        let moved = format!("{n} 2.caf");
        assert_eq!(
            fs::read(files.join(&moved)).unwrap(),
            format!("{n}.caf").as_bytes()
        );
        assert!(info_dir.join(format!("{moved}.trashinfo")).is_file());
    }
    assert_eq!(fs::read(files.join("Song 2/a.caf")).unwrap(), b"a");
    assert!(names(&s.work()).is_empty());
}

#[test]
fn a_trash_that_cannot_be_written_keeps_the_source_and_says_why() {
    let _g = one();
    if root() {
        eprintln!("skipped: root writes anywhere");
        return;
    }
    let s = Setup::new();
    let info_dir = s.trash().join("info");
    fs::create_dir_all(&info_dir).unwrap();
    fs::create_dir_all(s.trash().join("files")).unwrap();
    let take = s.work().join("x.caf");
    fs::write(&take, b"take").unwrap();
    let mode = |m| fs::set_permissions(&info_dir, fs::Permissions::from_mode(m)).unwrap();
    mode(0o500);
    let r = move_to_trash(&s.places, &take);
    let copied = move_to_disk_trash(&s.places, &take, None);
    mode(0o700);
    let e = r.unwrap_err();
    assert!(e.contains(&info_dir.display().to_string()), "{e}");
    assert!(e.contains("ermission denied"), "{e}");
    assert!(copied.unwrap_err().contains("ermission denied"));
    assert_eq!(fs::read(&take).unwrap(), b"take");
    assert!(names(&s.trash().join("files")).is_empty());
    assert!(names(&info_dir).is_empty());

    // `files` refused: the info file goes too.
    let files = s.trash().join("files");
    fs::set_permissions(&files, fs::Permissions::from_mode(0o500)).unwrap();
    let r = move_to_trash(&s.places, &take);
    let copied = move_to_disk_trash(&s.places, &take, None);
    fs::set_permissions(&files, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(r.unwrap_err().contains("ermission denied"));
    assert!(copied.unwrap_err().contains("ermission denied"));
    assert_eq!(fs::read(&take).unwrap(), b"take");
    assert!(names(&files).is_empty());
    assert!(names(&info_dir).is_empty());
}

#[test]
fn a_link_is_trashed_as_a_link() {
    let _g = one();
    let s = Setup::new();
    let target = s.work().join("target.caf");
    fs::write(&target, b"target").unwrap();
    let folder = s.work().join("Folder");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("in.caf"), b"in").unwrap();
    symlink(&target, s.work().join("file link")).unwrap();
    symlink(&folder, s.work().join("folder link")).unwrap();
    symlink("missing", s.work().join("dangling")).unwrap();
    for n in ["file link", "folder link", "dangling"] {
        move_to_trash(&s.places, &s.work().join(n)).unwrap();
    }
    // By copy too.
    symlink(&target, s.work().join("copied link")).unwrap();
    move_to_disk_trash(&s.places, &s.work().join("copied link"), None).unwrap();

    let files = s.trash().join("files");
    assert_eq!(fs::read_link(files.join("file link")).unwrap(), target);
    assert_eq!(fs::read_link(files.join("folder link")).unwrap(), folder);
    assert_eq!(
        fs::read_link(files.join("dangling")).unwrap(),
        Path::new("missing")
    );
    assert_eq!(fs::read_link(files.join("copied link")).unwrap(), target);
    assert_eq!(fs::read(&target).unwrap(), b"target");
    assert_eq!(names(&folder), strs(&["in.caf"]));
    assert_eq!(names(&s.work()), strs(&["Folder", "target.caf"]));
}

/// Another disk: its top's `.Trash/<uid>` when `.Trash` is a real sticky
/// folder, else `.Trash-<uid>`; `Path=` is relative to the top.
#[test]
fn another_disk_uses_its_own_trash() {
    let _g = one();
    let s = Setup::new();
    let top = s.work().join("disk");
    let file = |name: &str| {
        let dir = top.join("Songs");
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join(name);
        fs::write(&f, name).unwrap();
        f
    };
    let uid = uid().to_string();
    let shared = top.join(".Trash");
    let mine = top.join(format!(".Trash-{uid}"));

    // No `.Trash`: `.Trash-<uid>`, made for this user alone.
    move_to_disk_trash(&s.places, &file("a b.caf"), Some(&top)).unwrap();
    assert_eq!(names(&mine.join("files")), strs(&["a b.caf"]));
    assert_eq!(info_path(&info(&mine, "a b.caf")), "Songs/a%20b.caf");
    assert_eq!(fs::metadata(&mine).unwrap().mode() & 0o777, 0o700);
    assert!(!s.trash().exists(), "the home trash is not used");

    // `.Trash` without the sticky bit: not used.
    fs::create_dir(&shared).unwrap();
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o777)).unwrap();
    move_to_disk_trash(&s.places, &file("b.caf"), Some(&top)).unwrap();
    assert!(mine.join("files/b.caf").is_file());
    assert_eq!(names(&shared), Vec::<OsString>::new());

    // `.Trash` as a link to a sticky folder: not used, not followed.
    let elsewhere = s.work().join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    fs::set_permissions(&elsewhere, fs::Permissions::from_mode(0o1777)).unwrap();
    fs::remove_dir(&shared).unwrap();
    symlink(&elsewhere, &shared).unwrap();
    move_to_disk_trash(&s.places, &file("c.caf"), Some(&top)).unwrap();
    assert!(mine.join("files/c.caf").is_file());
    assert_eq!(names(&elsewhere), Vec::<OsString>::new());

    // A real sticky `.Trash`: `.Trash/<uid>`.
    fs::remove_file(&shared).unwrap();
    fs::create_dir(&shared).unwrap();
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o1777)).unwrap();
    move_to_disk_trash(&s.places, &file("d.caf"), Some(&top)).unwrap();
    let theirs = shared.join(&uid);
    assert_eq!(names(&theirs.join("files")), strs(&["d.caf"]));
    assert_eq!(info_path(&info(&theirs, "d.caf")), "Songs/d.caf");
    assert_eq!(fs::metadata(&theirs).unwrap().mode() & 0o777, 0o700);

    // `.Trash/<uid>` as a link: `.Trash-<uid>` again.
    fs::remove_dir_all(&theirs).unwrap();
    symlink(&elsewhere, &theirs).unwrap();
    move_to_disk_trash(&s.places, &file("e.caf"), Some(&top)).unwrap();
    assert!(mine.join("files/e.caf").is_file());
    assert_eq!(names(&elsewhere), Vec::<OsString>::new());

    // No `.Trash`, and `.Trash-<uid>` a link, or its `files` a link: the
    // home Trash, by copy, with the absolute path.
    fs::remove_dir_all(&shared).unwrap();
    fs::remove_dir_all(&mine).unwrap();
    symlink(&elsewhere, &mine).unwrap();
    let f = file("f.caf");
    move_to_disk_trash(&s.places, &f, Some(&top)).unwrap();
    assert_eq!(
        info_path(&info(s.trash(), "f.caf")),
        f.to_string_lossy().as_ref()
    );
    assert_eq!(fs::read(s.trash().join("files/f.caf")).unwrap(), b"f.caf");
    fs::remove_file(&mine).unwrap();
    fs::create_dir_all(top.join(format!(".Trash-{uid}/info"))).unwrap();
    symlink(&elsewhere, mine.join("files")).unwrap();
    let g = file("g.caf");
    move_to_disk_trash(&s.places, &g, Some(&top)).unwrap();
    assert!(s.trash().join("files/g.caf").is_file());
    assert_eq!(names(&elsewhere), Vec::<OsString>::new());
    assert!(names(&top.join("Songs")).is_empty());
}

#[test]
fn the_copy_path_is_whole_before_the_source_goes() {
    let _g = one();
    let s = Setup::new();
    let before = local_now();
    let bytes: Vec<u8> = (0..300_000u32).map(|n| n as u8).collect();
    let take = s.work().join("x.caf");
    fs::write(&take, &bytes).unwrap();
    move_to_disk_trash(&s.places, &take, None).unwrap();
    assert!(!take.exists());
    let files = s.trash().join("files");
    assert_eq!(names(&files), strs(&["x.caf"]), "no partial");
    assert_eq!(fs::read(files.join("x.caf")).unwrap(), bytes);
    assert_info(&info(s.trash(), "x.caf"), &take.to_string_lossy(), &before);

    // A folder is not copied: it stays, and says so.
    let song = s.work().join("Song");
    fs::create_dir(&song).unwrap();
    fs::write(song.join("a.caf"), b"a").unwrap();
    let e = move_to_disk_trash(&s.places, &song, None).unwrap_err();
    assert!(e.contains("folder"), "{e}");
    assert_eq!(fs::read(song.join("a.caf")).unwrap(), b"a");
    assert_eq!(names(&files), strs(&["x.caf"]));
    assert_eq!(names(&s.trash().join("info")), strs(&["x.caf.trashinfo"]));
}

#[test]
fn a_copy_that_fails_leaves_the_source_and_no_partial() {
    let _g = one();
    let s = Setup::new();
    let bytes: Vec<u8> = (0..100_000u32).map(|n| (n * 7) as u8).collect();
    let take = s.work().join("x.caf");
    fs::write(&take, &bytes).unwrap();
    for fault in [
        DiskFault::Copy,
        DiskFault::Short,
        DiskFault::FileSync,
        DiskFault::FolderSync,
    ] {
        set_disk_faults(&[fault]);
        let r = move_to_disk_trash(&s.places, &take, None);
        set_disk_faults(&[]);
        assert!(r.is_err(), "{fault:?}");
        assert_eq!(fs::read(&take).unwrap(), bytes, "{fault:?}");
        assert!(names(&s.trash().join("files")).is_empty(), "{fault:?}");
        assert!(names(&s.trash().join("info")).is_empty(), "{fault:?}");
    }
    // The info file is on disk before the file moves.
    set_disk_faults(&[DiskFault::FolderSync]);
    let r = move_to_trash(&s.places, &take);
    set_disk_faults(&[]);
    assert!(r.is_err());
    assert_eq!(fs::read(&take).unwrap(), bytes);
    assert!(names(&s.trash().join("info")).is_empty());
    // A missing file: nothing made.
    let e = move_to_trash(&s.places, &s.work().join("gone.caf")).unwrap_err();
    assert!(e.contains("gone.caf"), "{e}");
    assert!(names(&s.trash().join("info")).is_empty());
}

#[test]
fn the_trash_folders_come_from_the_environment() {
    let _g = one();
    let p = |x: Option<&str>, h: Option<&str>| {
        TrashPlaces::from_vars(x.map(OsStr::new), h.map(OsStr::new), 7)
            .map(|t| (t.home_trash, t.uid))
    };
    assert_eq!(
        p(Some("/data"), Some("/home/u")),
        Some((PathBuf::from("/data/Trash"), 7))
    );
    // Unset, empty or relative: the default under the home folder.
    for x in [None, Some(""), Some("data")] {
        assert_eq!(
            p(x, Some("/home/u")),
            Some((PathBuf::from("/home/u/.local/share/Trash"), 7)),
            "{x:?}"
        );
    }
    for h in [None, Some(""), Some("home")] {
        assert_eq!(p(None, h), None, "{h:?}");
    }
}

/// The top of a disk is the highest folder on the file's device. Read only.
#[test]
fn the_top_of_a_disk_is_its_highest_folder() {
    let _g = one();
    let s = Setup::new();
    let f = s.work().join("x.caf");
    fs::write(&f, b"x").unwrap();
    let top = mount_top(&f).unwrap();
    let dev = fs::metadata(&f).unwrap().dev();
    assert_eq!(fs::metadata(&top).unwrap().dev(), dev);
    assert!(f.starts_with(&top));
    if let Some(up) = top.parent() {
        assert_ne!(fs::metadata(up).unwrap().dev(), dev, "{}", top.display());
    }
}

/// Two real disks, where this system has them under this build's own
/// folders: the build folder and `/dev/shm`. Nothing is made at either
/// disk's top.
#[test]
fn between_two_real_disks() {
    let _g = one();
    let build = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let shm = Path::new("/dev/shm");
    let dev = |p: &Path| fs::metadata(p).map(|m| m.dev()).ok();
    if !shm.is_dir() || dev(build) == dev(shm) || dev(build).is_none() {
        eprintln!("skipped: no second disk here");
        return;
    }
    let s = Setup::in_dir(tempfile::tempdir_in(build).unwrap());
    let other = tempfile::tempdir_in(shm).unwrap();
    let other_path = fs::canonicalize(other.path()).unwrap();

    // The copy path, between the disks.
    let take = other_path.join("x.caf");
    fs::write(&take, b"take").unwrap();
    move_to_disk_trash(&s.places, &take, None).unwrap();
    assert!(!take.exists());
    assert_eq!(fs::read(s.trash().join("files/x.caf")).unwrap(), b"take");
    assert_eq!(info_path(&info(s.trash(), "x.caf")), take.to_string_lossy());

    // A trash at a top given here (a folder of ours on that disk).
    let take = other_path.join("y.caf");
    fs::write(&take, b"y").unwrap();
    move_to_disk_trash(&s.places, &take, Some(&other_path)).unwrap();
    let mine = other_path.join(format!(".Trash-{}", uid()));
    assert_eq!(fs::read(mine.join("files/y.caf")).unwrap(), b"y");
    assert_eq!(info_path(&info(&mine, "y.caf")), "y.caf");

    // The temporary folder's own disk, when it is another disk than the
    // home trash's: by copy, never into that disk's top.
    let temp = std::env::temp_dir();
    if dev(&temp) != dev(build) {
        let t = tempfile::tempdir().unwrap();
        let take = fs::canonicalize(t.path()).unwrap().join("z.caf");
        fs::write(&take, b"z").unwrap();
        // Review M10: a regression must not leave a Trash at that disk's
        // top. What this call would have made there is looked for, and
        // removed: only folders that were not there, and only `z` entries.
        let top = mount_top(&take).unwrap();
        let theirs = [
            top.join(format!(".Trash-{}", uid())),
            top.join(".Trash").join(uid().to_string()),
        ];
        let existed = theirs.clone().map(|d| fs::symlink_metadata(d).is_ok());
        let listed = |d: &Path| [names(&d.join("files")), names(&d.join("info"))];
        let before = theirs.clone().map(|d| listed(&d));
        let moved = move_to_trash(&s.places, &take);
        let mut left = Vec::new();
        for ((dir, existed), before) in theirs.iter().zip(existed).zip(before) {
            if !existed && fs::symlink_metadata(dir).is_ok() {
                let _ = fs::remove_dir_all(dir);
                left.push(dir.clone());
            } else if existed {
                // Only new entries of this take's name: the rest is the user's.
                for (sub, before) in ["files", "info"].into_iter().zip(before) {
                    for name in names(&dir.join(sub)) {
                        let b = name.as_bytes();
                        if !before.contains(&name)
                            && (b.starts_with(b"z.caf") || b.starts_with(b"z "))
                        {
                            let at = dir.join(sub).join(&name);
                            let _ = fs::remove_file(&at);
                            left.push(at);
                        }
                    }
                }
            }
        }
        assert_eq!(
            left,
            Vec::<PathBuf>::new(),
            "made at the top of the temporary disk"
        );
        moved.unwrap();
        assert_eq!(fs::read(s.trash().join("files/z.caf")).unwrap(), b"z");
        assert_eq!(info_path(&info(s.trash(), "z.caf")), take.to_string_lossy());
    } else {
        eprintln!("skipped: the temporary folder is on the build disk");
    }
}
