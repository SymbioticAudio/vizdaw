//! Recordings of untitled projects that were not closed (slice 10r Task
//! 1): at launch, the takes a crashed VizDAW left in its scratch packages
//! are moved out of the temporary folder into a folder of their own under
//! the support folder. Nothing is replaced, nothing goes to the Trash, and
//! an original goes only once its copy is whole and on disk.
//!
//! Two VizDAWs may start at once. Renaming the package to a name of this
//! process is the claim: only one rename can win. A VizDAW that dies after
//! its claim leaves a dead pid's package again, for the next launch.

use crate::error::VizError;
use crate::media::{CLOSED, UNTITLED_DIR};
use crate::record::RECORDED_DIR;
use core_media::MediaError;
use core_media::caf::CafReader;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The folder under the support folder.
pub const RECOVERED_DIR: &str = "Recovered Recordings";

/// How many numbered names are tried for a package or a folder.
const MAX_NAMES: u32 = 100_000;

/// What a launch moved to safety ([`recover_untitled_recordings`]).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RescuedRecordingsRow {
    /// What to tell the user: what was moved and where, and what was not.
    pub line: String,
    /// The new folder of the first package, when something was moved.
    pub folder: Option<String>,
}

/// For the app to call once at launch, off the UI thread:
/// [`rescue_untitled`] from [`crate::media::scratch_parent`] into
/// [`RECOVERED_DIR`] of the support folder. `None`: nothing to tell.
#[uniffi::export]
pub fn recover_untitled_recordings() -> Result<Option<RescuedRecordingsRow>, VizError> {
    crate::guard::ffi_guard(|| {
        Ok(rescue_untitled(
            &crate::media::scratch_parent(),
            &crate::recovery::support_dir().join(RECOVERED_DIR),
        ))
    })
}

/// Moves the recordings of every lost package under `parent`
/// ([`lost_packages`], [`recordings`]) into a new folder of `into` each:
/// "Untitled", "Untitled 2", …. The rest of a package stays as it is. What
/// cannot be moved stays where the line says.
pub fn rescue_untitled(parent: &Path, into: &Path) -> Option<RescuedRecordingsRow> {
    let (mut moved, mut left) = (Vec::new(), Vec::new());
    let (mut projects, mut first) = (0, None);
    for package in lost_packages(parent) {
        let found = recordings(&package);
        let mut at = package.clone();
        if !found.names.is_empty() {
            let (claimed, target) = match claim(&package) {
                // Another VizDAW took it, and tells.
                Ok(None) => continue,
                Ok(Some(c)) => (c, new_folder(into)),
                Err(e) => (package, Err(e)),
            };
            at = claimed;
            let recorded = at.join(RECORDED_DIR);
            match target {
                Err(e) => left.extend(found.names.iter().map(|n| told(&recorded.join(n), &e))),
                Ok(folder) => {
                    let before = moved.len();
                    for name in &found.names {
                        let from = recorded.join(name);
                        let new = free_name(&folder, name);
                        match place(&from, &folder.join(&new), |a, b| fs::rename(a, b)) {
                            Ok(()) => moved.push(format!("{}/{new}", file_name(&folder))),
                            Err(e) => left.push(told(&from, &e)),
                        }
                    }
                    if moved.len() > before {
                        projects += 1;
                        first.get_or_insert_with(|| folder.to_string_lossy().into_owned());
                    } else {
                        // Only when empty.
                        let _ = fs::remove_dir(&folder);
                    }
                }
            }
        }
        left.extend(found.unread.iter().map(|(p, why)| told(&at.join(p), why)));
    }
    line(&moved, projects, into, &left).map(|line| RescuedRecordingsRow {
        line,
        folder: first,
    })
}

/// What [`rescue_untitled`] tells; `None` when there is nothing.
fn line(moved: &[String], projects: usize, into: &Path, left: &[String]) -> Option<String> {
    let mut parts = Vec::new();
    if !moved.is_empty() {
        parts.push(format!(
            "{} from {} not closed {} moved to “{}”: {}.",
            count(moved.len()),
            if projects == 1 {
                "an untitled project that was"
            } else {
                "untitled projects that were"
            },
            if moved.len() == 1 { "was" } else { "were" },
            into.display(),
            moved.join(", ")
        ));
    }
    if !left.is_empty() {
        parts.push(format!(
            "{} could not be moved and {} still in place: {}.",
            count(left.len()),
            if left.len() == 1 { "is" } else { "are" },
            left.join(", ")
        ));
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

fn count(n: usize) -> String {
    if n == 1 {
        "1 recording".into()
    } else {
        format!("{n} recordings")
    }
}

fn told(path: &Path, why: &dyn std::fmt::Display) -> String {
    format!("{} ({why})", path.display())
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The packages of untitled projects that were not closed: real folders of
/// this user, `<pid>-….vizdaw`, whose process is not this one and is gone,
/// and which no session marked [`CLOSED`].
fn lost_packages(parent: &Path) -> Vec<PathBuf> {
    let Ok(rd) = fs::read_dir(parent.join(UNTITLED_DIR)) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = rd
        .flatten()
        .filter(|e| {
            let name = e.file_name();
            let pid = name
                .to_str()
                .and_then(|n| n.strip_suffix(".vizdaw"))
                .and_then(|n| n.split_once('-'))
                .and_then(|(pid, _)| pid.parse::<u32>().ok());
            pid.is_some_and(|p| p != std::process::id() && !core_media::record::process_exists(p))
        })
        .map(|e| e.path())
        // Never through a link: `/tmp` is shared on some systems.
        .filter(|p| fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && ours(&m)))
        .filter(|p| !p.join(CLOSED).exists())
        .collect();
    out.sort();
    out
}

/// This user owns it.
#[cfg(unix)]
fn ours(m: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: `geteuid` takes no arguments and cannot fail.
    m.uid() == unsafe { libc::geteuid() }
}

#[cfg(not(unix))]
fn ours(_m: &fs::Metadata) -> bool {
    true
}

/// What a package's `Media/Recorded` holds.
#[derive(Default)]
struct Found {
    /// The recordings' file names, those that show first.
    names: Vec<OsString>,
    /// Package-relative paths the system refused to read, with why: they
    /// may be recordings, so they are told.
    unread: Vec<(PathBuf, String)>,
}

/// The recordings in `package`: every regular file directly in
/// `Media/Recorded`, dot-named too, that reads as a VizDAW recording with
/// frames. The mark stays in a finished file, so finished takes count.
fn recordings(package: &Path) -> Found {
    let mut out = Found::default();
    let recorded = Path::new(RECORDED_DIR);
    let rd = match fs::read_dir(package.join(recorded)) {
        Ok(rd) => rd,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return out,
        Err(e) => {
            out.unread.push((recorded.into(), e.to_string()));
            return out;
        }
    };
    for e in rd {
        let e = match e {
            Ok(e) => e,
            Err(e) => {
                out.unread.push((recorded.into(), e.to_string()));
                continue;
            }
        };
        let name = e.file_name();
        if !fs::symlink_metadata(e.path()).is_ok_and(|m| m.is_file()) {
            continue;
        }
        match CafReader::open(&e.path()) {
            Ok(r) if r.info().recording && r.info().frames > 0 => out.names.push(name),
            Err(MediaError::Io(why)) => out.unread.push((recorded.join(name), why)),
            _ => {}
        }
    }
    out.names
        .sort_by_key(|n| (n.to_string_lossy().starts_with('.'), n.clone()));
    out.unread.sort();
    out
}

/// Takes `package` for this process: renamed to the first free
/// `<pid>-<start>-r<k>.vizdaw` beside it. `None` when it is gone: another
/// VizDAW took it.
fn claim(package: &Path) -> io::Result<Option<PathBuf>> {
    for k in 1..=MAX_NAMES {
        let to = package.with_file_name(crate::media::own_package(&format!("r{k}")));
        // A rename replaces an empty folder.
        if fs::symlink_metadata(&to).is_ok() {
            continue;
        }
        return match fs::rename(package, &to) {
            Ok(()) => Ok(Some(to)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            // Another thread's claim meanwhile.
            Err(e) if e.kind() == io::ErrorKind::DirectoryNotEmpty => continue,
            Err(e) => Err(e),
        };
    }
    Err(io::Error::other("no free name"))
}

/// A new folder in `into`: "Untitled", "Untitled 2", …. `create_dir` is
/// exclusive, so nothing in it can be replaced. Its entry, and those of the
/// folders made on the way, are on disk when this returns.
fn new_folder(into: &Path) -> io::Result<PathBuf> {
    let missing: Vec<&Path> = into
        .ancestors()
        .take_while(|p| !p.as_os_str().is_empty() && !p.exists())
        .collect();
    fs::create_dir_all(into)?;
    for n in 1..=MAX_NAMES {
        let folder = into.join(if n == 1 {
            "Untitled".into()
        } else {
            format!("Untitled {n}")
        });
        match fs::create_dir(&folder) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
            Ok(()) => {}
        }
        let synced = missing
            .iter()
            .filter_map(|p| p.parent())
            .chain([into])
            .try_for_each(sync_dir);
        if let Err(e) = synced {
            let _ = fs::remove_dir(&folder);
            return Err(e);
        }
        return Ok(folder);
    }
    Err(io::Error::other("no free folder name"))
}

/// `name` as a free name in `folder`: a dot-named take would be hidden
/// there, so its leading dots go as [`crate::record::file_safe`] takes them
/// from a track's name.
fn free_name(folder: &Path, name: &OsStr) -> String {
    let mut name = name.to_string_lossy().into_owned();
    if name.starts_with('.') {
        name = match name.strip_suffix(".caf") {
            Some(stem) => format!("{}.caf", crate::record::file_safe(stem)),
            None => crate::record::file_safe(&name),
        };
    }
    let (stem, ext) = match name.strip_suffix(".caf") {
        Some(stem) => (stem, ".caf"),
        None => (name.as_str(), ""),
    };
    let mut n = 1u32;
    loop {
        let free = if n == 1 {
            name.clone()
        } else {
            format!("{stem} {n}{ext}")
        };
        if n == u32::MAX || fs::symlink_metadata(folder.join(&free)).is_err() {
            return free;
        }
        n += 1;
    }
}

/// Moves `from` to `to`, which must be free: by `rename` (the file
/// system's), or by copy across disks and when the file has other names:
/// a saved project's media may share its data (preflight F6).
fn place(
    from: &Path,
    to: &Path,
    rename: impl Fn(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    if linked(&fs::symlink_metadata(from)?) {
        return place_by_copy(from, to);
    }
    refuse_taken(to)?;
    match rename(from, to) {
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => place_by_copy(from, to),
        r => r,
    }
}

/// The file has more names than this one.
#[cfg(unix)]
fn linked(m: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    m.nlink() > 1
}

#[cfg(not(unix))]
fn linked(_m: &fs::Metadata) -> bool {
    false
}

fn refuse_taken(to: &Path) -> io::Result<()> {
    if fs::symlink_metadata(to).is_ok() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    Ok(())
}

/// Moves `from` to `to` by copy: a dot-named partial, synced and as long
/// as the source, is renamed to `to` and its folder synced before the
/// source goes. On an error the source is whole and nothing is at `to`.
fn place_by_copy(from: &Path, to: &Path) -> io::Result<()> {
    refuse_taken(to)?;
    // Short: the dot and the ending must not push a long name over the
    // file system's limit.
    let short: String = file_name(to).chars().take(60).collect();
    let partial = to.with_file_name(format!(".{short}.partial"));
    // Not removed when this fails: it is not ours then.
    let out = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&partial)?;
    let length = match write_copy(from, out).and_then(|n| fs::rename(&partial, to).map(|()| n)) {
        Ok(n) => n,
        Err(e) => {
            let _ = fs::remove_file(&partial);
            return Err(e);
        }
    };
    if let Err(e) = to.parent().map_or(Ok(()), sync_dir) {
        let _ = fs::remove_file(to);
        return Err(e);
    }
    if let Err(e) = fs::remove_file(from) {
        // The new copy goes (preflight F5: else every launch adds one), but
        // only while the source is seen to be whole: it may be gone all the
        // same, and then the copy is the recording.
        if fs::symlink_metadata(from).is_ok_and(|m| m.is_file() && m.len() == length) {
            let _ = fs::remove_file(to);
            return Err(e);
        }
    }
    Ok(())
}

/// Writes `from`'s bytes and modified time to `out`, synced; the length.
fn write_copy(from: &Path, mut out: fs::File) -> io::Result<u64> {
    let mut source = fs::File::open(from)?;
    let modified = source.metadata()?.modified()?;
    io::copy(&mut source, &mut out)?;
    out.set_modified(modified)?;
    out.sync_all()?;
    let length = source.metadata()?.len();
    if out.metadata()?.len() != length {
        return Err(io::Error::other("the copy has another length"));
    }
    Ok(length)
}

#[cfg(unix)]
fn sync_dir(dir: &Path) -> io::Result<()> {
    fs::File::open(dir)?.sync_all()
}

/// Folders cannot be opened to be synced here.
#[cfg(not(unix))]
fn sync_dir(_dir: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn a_package_taken_by_another_vizdaw_is_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let package = |n: u32| dir.path().join(format!("9-{n}.vizdaw"));
        // Another VizDAW renamed it away first.
        assert_eq!(claim(&package(1)).unwrap(), None);
        assert_eq!(names(dir.path()), Vec::<String>::new());
        let mut taken = Vec::new();
        for n in 1..=2 {
            fs::create_dir(package(n)).unwrap();
            // Empty packages: a rename would replace the first claim.
            taken.push(claim(&package(n)).unwrap().unwrap());
            assert!(!package(n).exists());
        }
        for (k, p) in taken.iter().enumerate() {
            assert!(p.is_dir());
            let name = file_name(p);
            let parts: Vec<&str> = name.split('-').collect();
            assert_eq!(parts.len(), 3, "{name}");
            assert_eq!(parts[0], std::process::id().to_string());
            assert!(u128::from_str_radix(parts[1], 16).unwrap() > 0, "{name}");
            assert_eq!(parts[2], format!("r{}.vizdaw", k + 1));
        }
    }

    #[test]
    fn a_copy_is_whole_or_not_there() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("x.caf");
        let into = dir.path().join("into");
        let bytes: Vec<u8> = (0..300_000u32).map(|n| n as u8).collect();
        let write = || {
            fs::write(&from, &bytes).unwrap();
            let t = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
            let f = fs::OpenOptions::new().write(true).open(&from).unwrap();
            f.set_modified(t).unwrap();
            t
        };
        let t = write();
        // No folder: an error, the source kept, nothing made.
        assert!(place_by_copy(&from, &into.join("x.caf")).is_err());
        assert_eq!(fs::read(&from).unwrap(), bytes);
        assert_eq!(names(dir.path()), ["x.caf"]);

        fs::create_dir(&into).unwrap();
        place_by_copy(&from, &into.join("x.caf")).unwrap();
        assert_eq!(fs::read(into.join("x.caf")).unwrap(), bytes);
        let m = fs::metadata(into.join("x.caf")).unwrap();
        assert_eq!(m.modified().unwrap(), t);
        assert!(!from.exists());
        assert_eq!(names(&into), ["x.caf"], "no partial");

        // A taken name, or another's partial: nothing is replaced.
        write();
        fs::write(into.join("x.caf"), b"first").unwrap();
        assert!(place_by_copy(&from, &into.join("x.caf")).is_err());
        fs::write(into.join(".y.caf.partial"), b"theirs").unwrap();
        assert!(place_by_copy(&from, &into.join("y.caf")).is_err());
        assert_eq!(fs::read(into.join("x.caf")).unwrap(), b"first");
        assert_eq!(fs::read(into.join(".y.caf.partial")).unwrap(), b"theirs");
        assert_eq!(names(&into), [".y.caf.partial", "x.caf"]);
        assert_eq!(fs::read(&from).unwrap(), bytes);

        // The longest name the file system takes.
        let long = format!("{}.caf", "x".repeat(251));
        place_by_copy(&from, &into.join(&long)).unwrap();
        assert_eq!(fs::read(into.join(&long)).unwrap(), bytes);
    }

    /// Preflight F5: a source that cannot be removed is kept alone, or
    /// every launch would add a copy.
    #[cfg(unix)]
    #[test]
    fn a_copy_goes_when_its_source_cannot() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (recorded, into) = (dir.path().join("Recorded"), dir.path().join("into"));
        fs::create_dir(&recorded).unwrap();
        fs::create_dir(&into).unwrap();
        let from = recorded.join("x.caf");
        fs::write(&from, b"take").unwrap();
        let mode = |m| fs::set_permissions(&recorded, fs::Permissions::from_mode(m)).unwrap();
        mode(0o555);
        let bound = fs::File::create(recorded.join("probe")).is_err();
        let r = bound.then(|| place_by_copy(&from, &into.join("x.caf")));
        mode(0o755);
        let Some(r) = r else { return }; // root
        assert_eq!(r.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(fs::read(&from).unwrap(), b"take");
        assert_eq!(names(&into), Vec::<String>::new());
    }

    /// Between disks a rename is refused and the copy takes over; another
    /// refusal moves nothing; a taken name is never replaced.
    #[test]
    fn a_rename_across_disks_becomes_a_copy() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("x.caf"), dir.path().join("y.caf"));
        fs::write(&from, b"take").unwrap();
        let refuse = |kind: io::ErrorKind| move |_: &Path, _: &Path| Err(kind.into());
        assert!(place(&from, &to, refuse(io::ErrorKind::PermissionDenied)).is_err());
        assert_eq!(names(dir.path()), ["x.caf"]);
        place(&from, &to, refuse(io::ErrorKind::CrossesDevices)).unwrap();
        assert_eq!(names(dir.path()), ["y.caf"]);
        assert_eq!(fs::read(&to).unwrap(), b"take");
        fs::write(&from, b"other").unwrap();
        assert!(place(&from, &to, |a, b| fs::rename(a, b)).is_err());
        assert_eq!(fs::read(&to).unwrap(), b"take");
        assert_eq!(fs::read(&from).unwrap(), b"other");
    }

    /// Another user's packages may be in a shared temporary folder.
    #[cfg(unix)]
    #[test]
    fn only_this_users_folders_count() {
        let dir = tempfile::tempdir().unwrap();
        let mine = fs::metadata(dir.path()).unwrap();
        assert!(ours(&mine));
        // SAFETY: `geteuid` takes no arguments and cannot fail.
        if unsafe { libc::geteuid() } != 0 {
            assert!(!ours(&fs::metadata("/").unwrap()));
        }
    }
}
