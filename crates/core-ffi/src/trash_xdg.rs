//! The desktop's Trash off macOS (slice 10r Task 13): the freedesktop.org
//! Trash specification 1.0, as file managers on Linux read it. Compiled on
//! every unix so its tests run everywhere; [`crate::retention`] uses it
//! only off macOS.
//!
//! A file goes to `files/<name>` of a Trash, with `info/<name>.trashinfo`
//! saying where it was and when it went. The info file is made first,
//! exclusively: it reserves the name. Nothing already in a Trash is ever
//! replaced or deleted, and no link is followed: a link goes as a link.
//!
//! Which Trash: the home Trash for a file on its disk. On another disk,
//! that disk's own (`<top>/.Trash/<uid>`, else `<top>/.Trash-<uid>`). When
//! neither can be used, or the file is on the temporary folder's disk (no
//! file manager shows a Trash there, and a restart empties it), the file is
//! copied to the home Trash and only then removed ([`place_by_copy`]).

use crate::durable::{place_by_copy, rename_new, sync_dir};
use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::fs;
use std::io::{self, Write as _};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, symlink};
use std::path::{Path, PathBuf};

/// How many numbered names are tried in one Trash.
const MAX_NAMES: u32 = 100_000;

/// The sticky bit: in a shared `.Trash`, only an entry's owner may rename
/// or remove it.
const STICKY: u32 = 0o1000;

/// Where the desktop's Trash is, for a file on the home disk and elsewhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrashPlaces {
    /// `$XDG_DATA_HOME/Trash`, else `~/.local/share/Trash`.
    pub home_trash: PathBuf,
    /// This user's id: other disks' Trash folders are named by it.
    pub uid: u32,
}

impl TrashPlaces {
    /// This user's, from the environment; an error without a home folder.
    pub fn of_this_user() -> Result<TrashPlaces, String> {
        // SAFETY: `geteuid` takes no arguments and cannot fail.
        let uid = unsafe { libc::geteuid() };
        TrashPlaces::from_vars(
            std::env::var_os("XDG_DATA_HOME").as_deref(),
            std::env::var_os("HOME").as_deref(),
            uid,
        )
        .ok_or_else(|| "no home folder for the Trash".into())
    }

    /// From the values of `XDG_DATA_HOME` and `HOME`: one that is unset,
    /// empty or relative counts as unset. `None` without either.
    pub fn from_vars(
        xdg_data_home: Option<&OsStr>,
        home: Option<&OsStr>,
        uid: u32,
    ) -> Option<TrashPlaces> {
        fn absolute(v: Option<&OsStr>) -> Option<&Path> {
            v.map(Path::new).filter(|p| p.is_absolute())
        }
        let data = match absolute(xdg_data_home) {
            Some(d) => d.to_path_buf(),
            None => absolute(home)?.join(".local/share"),
        };
        Some(TrashPlaces {
            home_trash: data.join("Trash"),
            uid,
        })
    }
}

/// Moves the file or folder at `path` to the desktop's Trash
/// (freedesktop.org Trash specification 1.0). On an error it is where it
/// was, and the error says why.
pub fn move_to_trash(places: &TrashPlaces, path: &Path) -> Result<(), String> {
    let item = Item::find(path)?;
    let dev = item.meta.dev();
    if nearest_dev(&places.home_trash) == Some(dev) {
        return into_home_trash(places, &item, How::Rename);
    }
    let on_temp_disk = fs::metadata(std::env::temp_dir()).is_ok_and(|m| m.dev() == dev);
    let top = if on_temp_disk {
        None
    } else {
        top_of(&item.parent, dev)
    };
    from_other_disk(places, &item, top.as_deref())
}

/// [`move_to_trash`] for a file on another disk than the home Trash, whose
/// top folder is `top` (a path without links). `None`: that disk's Trash is
/// not to be used.
pub fn move_to_disk_trash(
    places: &TrashPlaces,
    path: &Path,
    top: Option<&Path>,
) -> Result<(), String> {
    from_other_disk(places, &Item::find(path)?, top)
}

/// The top of the disk the file or folder at `path` is on: the highest
/// folder above it on the same device. Reads only.
pub fn mount_top(path: &Path) -> Option<PathBuf> {
    let item = Item::find(path).ok()?;
    top_of(&item.parent, item.meta.dev())
}

/// The text of an info file: `path` percent-encoded byte by byte (all but
/// letters, digits, `-_.~` and `/`), and the deletion date as given.
pub fn info_text(path: &Path, deletion_date: &str) -> String {
    let mut text = String::from("[Trash Info]\nPath=");
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~/".contains(&b) {
            text.push(char::from(b));
        } else {
            let _ = write!(text, "%{b:02X}");
        }
    }
    let _ = write!(text, "\nDeletionDate={deletion_date}\n");
    text
}

/// What is being trashed.
struct Item {
    /// Its folder, without links.
    parent: PathBuf,
    /// Its own name.
    name: OsString,
    /// `parent/name`.
    path: PathBuf,
    /// Its own, not a link's target.
    meta: fs::Metadata,
}

impl Item {
    fn find(path: &Path) -> Result<Item, String> {
        let told = |e: io::Error| told(path, &e);
        let name = path
            .file_name()
            .ok_or_else(|| format!("{}: not the name of a file or folder", path.display()))?;
        let parent = match path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        let parent = fs::canonicalize(parent).map_err(told)?;
        let path = parent.join(name);
        let meta = fs::symlink_metadata(&path).map_err(told)?;
        Ok(Item {
            parent,
            name: name.to_os_string(),
            path,
            meta,
        })
    }
}

/// How a file gets into a Trash.
#[derive(Clone, Copy, PartialEq, Eq)]
enum How {
    /// The file system's rename: one disk.
    Rename,
    /// [`place_by_copy`], then the source goes.
    Copy,
}

fn told(path: &Path, e: &dyn std::fmt::Display) -> String {
    format!("{}: {e}", path.display())
}

/// The device of `path`, or of the nearest folder above it that exists.
fn nearest_dev(path: &Path) -> Option<u64> {
    path.ancestors()
        .find_map(|a| fs::metadata(a).ok())
        .map(|m| m.dev())
}

/// The highest of `dir` and the folders above it on device `dev`.
fn top_of(dir: &Path, dev: u64) -> Option<PathBuf> {
    dir.ancestors()
        .take_while(|a| fs::metadata(a).is_ok_and(|m| m.dev() == dev))
        .last()
        .map(Path::to_path_buf)
}

fn from_other_disk(places: &TrashPlaces, item: &Item, top: Option<&Path>) -> Result<(), String> {
    if let Some((top, shown)) = top.and_then(|t| Some((t, item.path.strip_prefix(t).ok()?))) {
        if let Some(trash) = disk_trash(top, places.uid) {
            return put(&trash, item, shown, How::Rename);
        }
    }
    into_home_trash(places, item, How::Copy)
}

fn into_home_trash(places: &TrashPlaces, item: &Item, how: How) -> Result<(), String> {
    if how == How::Copy && !(item.meta.is_file() || item.meta.is_symlink()) {
        return Err(format!(
            "{}: a folder on another disk than the Trash is not moved to it",
            item.path.display()
        ));
    }
    let trash = &places.home_trash;
    for dir in [trash.join("files"), trash.join("info")] {
        let made = fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .and_then(|()| real_dir(&dir, None));
        made.map_err(|e| told(&dir, &e))?;
    }
    put(trash, item, &item.path, how)
}

/// The Trash of the disk whose top is `top`, made when missing:
/// `.Trash/<uid>` when `.Trash` is a real folder with the sticky bit,
/// else `.Trash-<uid>`. `None` when neither can be used.
fn disk_trash(top: &Path, uid: u32) -> Option<PathBuf> {
    let shared = top.join(".Trash");
    if fs::symlink_metadata(&shared).is_ok_and(|m| m.is_dir() && m.mode() & STICKY != 0) {
        let mine = shared.join(uid.to_string());
        if usable(&mine, uid) {
            return Some(mine);
        }
    }
    let mine = top.join(format!(".Trash-{uid}"));
    usable(&mine, uid).then_some(mine)
}

/// `trash`, `files` and `info` in it are real folders of `uid`, made
/// (for this user alone) when missing.
fn usable(trash: &Path, uid: u32) -> bool {
    [trash.to_path_buf(), trash.join("files"), trash.join("info")]
        .iter()
        .all(|dir| {
            match fs::DirBuilder::new().mode(0o700).create(dir) {
                Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return false,
                _ => {}
            }
            real_dir(dir, Some(uid)).is_ok()
        })
}

/// `dir` is a folder, not a link to one, and `uid`'s when given.
fn real_dir(dir: &Path, uid: Option<u32>) -> io::Result<()> {
    let m = fs::symlink_metadata(dir)?;
    if !m.is_dir() {
        return Err(io::Error::other("not a folder"));
    }
    if uid.is_some_and(|u| u != m.uid()) {
        return Err(io::Error::other("another user's folder"));
    }
    Ok(())
}

/// Puts `item` into `trash` (whose `files` and `info` are there) under its
/// own name, or the first numbered one free in both folders; `shown` is
/// what the info file says. The info file reserves the name and is on disk
/// before the item moves; when the move fails it goes, and the item stays.
fn put(trash: &Path, item: &Item, shown: &Path, how: How) -> Result<(), String> {
    let (files, info) = (trash.join("files"), trash.join("info"));
    let text = info_text(shown, &deletion_date()?);
    for n in 1..=MAX_NAMES {
        let name = numbered(&item.name, n);
        let to = files.join(&name);
        if fs::symlink_metadata(&to).is_ok() {
            continue;
        }
        let mut info_name = name;
        info_name.push(".trashinfo");
        let at = info.join(info_name);
        let file = match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&at)
        {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(told(&at, &e)),
        };
        let moved = match write_info(file, &text).and_then(|()| sync_dir(&info)) {
            Err(e) => Err((e.kind(), told(&at, &e))),
            Ok(()) => match how {
                How::Rename => rename_new(&item.path, &to),
                How::Copy => copy(item, &to),
            }
            .map_err(|e| (e.kind(), told(&to, &e))),
        };
        match moved {
            Ok(()) => return Ok(()),
            // Only the info file this call made.
            Err((kind, why)) => {
                let _ = fs::remove_file(&at);
                if kind != io::ErrorKind::AlreadyExists {
                    return Err(why);
                }
            }
        }
    }
    Err(format!("{}: no free name", files.display()))
}

fn write_info(mut file: fs::File, text: &str) -> io::Result<()> {
    file.write_all(text.as_bytes())?;
    file.sync_all()
}

/// `name`, or with ` <n>` before its ending: `x.caf`, `x 2.caf`, ….
fn numbered(name: &OsStr, n: u32) -> OsString {
    if n == 1 {
        return name.to_os_string();
    }
    let bytes = name.as_bytes();
    let (stem, ending) = match bytes.iter().rposition(|&b| b == b'.') {
        Some(dot) if dot > 0 => bytes.split_at(dot),
        _ => (bytes, &[][..]),
    };
    let mut out = stem.to_vec();
    out.extend_from_slice(format!(" {n}").as_bytes());
    out.extend_from_slice(ending);
    OsString::from_vec(out)
}

/// Moves `item` to `to`, which must be free, by copy: a file through
/// [`place_by_copy`], a link as a new link to the same target.
fn copy(item: &Item, to: &Path) -> io::Result<()> {
    if item.meta.is_file() {
        return place_by_copy(&item.path, to);
    }
    if !item.meta.is_symlink() {
        return Err(io::Error::other("neither a file nor a link"));
    }
    symlink(fs::read_link(&item.path)?, to)?;
    let placed = to
        .parent()
        .map_or(Ok(()), sync_dir)
        .and_then(|()| fs::remove_file(&item.path));
    if placed.is_err() {
        let _ = fs::remove_file(to);
    }
    placed
}

/// Local time now, `YYYY-MM-DDThh:mm:ss`.
fn deletion_date() -> Result<String, String> {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_secs();
    let now = libc::time_t::try_from(secs).map_err(|e| e.to_string())?;
    // SAFETY: `tm` is plain data that `localtime_r` fills from `now`; both
    // outlive the call.
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&now, &mut tm).is_null() {
            return Err("the local time is not known".into());
        }
        tm
    };
    Ok(format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        i64::from(tm.tm_year) + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    ))
}
