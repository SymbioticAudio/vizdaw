//! Copies that are on disk before their originals go (slice 10r): shared by
//! the launch rescue ([`crate::rescue`]), Save As
//! ([`crate::media::copy_media`], whose scratch package is then removed)
//! and the desktop's Trash between disks (`crate::trash_xdg`).

use std::fs;
use std::io;
use std::path::Path;
use std::sync::Mutex;

/// A step that [`set_disk_faults`] makes fail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskFault {
    /// Hard links are refused, as between disks.
    Link,
    /// A copy stops.
    Copy,
    /// A copy ends short of its source, with no error.
    Short,
    /// A file cannot be synced.
    FileSync,
    /// A folder that was made, or is in the package, cannot be synced.
    FolderSync,
    /// The folder those are in cannot be synced.
    OuterSync,
}

static FAULTS: Mutex<Vec<DiskFault>> = Mutex::new(Vec::new());

/// Makes the steps `faults` fail from now on (test hook; process-wide).
#[cfg(feature = "test-hooks")]
pub fn set_disk_faults(faults: &[DiskFault]) {
    *crate::guard::lock(&FAULTS) = faults.to_vec();
}

fn faulty(f: DiskFault) -> bool {
    crate::guard::lock(&FAULTS).contains(&f)
}

fn refuse(f: DiskFault) -> io::Result<()> {
    if faulty(f) {
        return Err(io::Error::other(format!("{f:?} refused by a test")));
    }
    Ok(())
}

/// Writes `from`'s bytes and modified time to `out`, synced; the length,
/// which is the source's.
pub(crate) fn write_copy(from: &Path, mut out: fs::File) -> io::Result<u64> {
    let mut source = fs::File::open(from)?;
    let modified = source.metadata()?.modified()?;
    io::copy(&mut source, &mut out)?;
    refuse(DiskFault::Copy)?;
    if faulty(DiskFault::Short) {
        out.set_len(out.metadata()?.len().saturating_sub(1))?;
    }
    // Some network volumes keep no times: no reason to lose the copy.
    let _ = out.set_modified(modified);
    refuse(DiskFault::FileSync)?;
    out.sync_all()?;
    let length = source.metadata()?.len();
    if out.metadata()?.len() != length {
        return Err(io::Error::other("the copy has another length"));
    }
    Ok(length)
}

/// Makes `to`, which must be free, a synced second name or copy of `from`:
/// a hard link when both are on one volume. The link's data is the
/// original's own, so nothing is written twice; it is synced all the same,
/// which costs nothing when its writer did, unless it may not be opened. On
/// an error nothing is at `to`.
pub(crate) fn link_or_copy(from: &Path, to: &Path) -> io::Result<()> {
    let placed = match refuse(DiskFault::Link).and_then(|()| fs::hard_link(from, to)) {
        Ok(()) => refuse(DiskFault::FileSync).and_then(|()| sync_if_allowed(open_file(to))),
        Err(_) => {
            let out = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(to)?;
            write_copy(from, out).map(|_| ())
        }
    };
    if placed.is_err() {
        let _ = fs::remove_file(to);
    }
    placed
}

/// Syncs the file at `path`.
pub(crate) fn sync_file(path: &Path) -> io::Result<()> {
    refuse(DiskFault::FileSync)?;
    open_file(path)?.sync_all()
}

fn open_file(path: &Path) -> io::Result<fs::File> {
    fs::OpenOptions::new()
        .read(true)
        // Windows syncs only what it may write.
        .write(cfg!(windows))
        .open(path)
}

/// Syncs what was `opened`; what this user may not open is left unsynced.
/// A sync that fails is an error all the same.
fn sync_if_allowed(opened: io::Result<fs::File>) -> io::Result<()> {
    match opened {
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Ok(()),
        f => f?.sync_all(),
    }
}

/// Whether [`sync_dir`] may open the folder `dir`.
#[cfg(unix)]
pub(crate) fn check_dir(dir: &Path) -> io::Result<()> {
    fs::File::open(dir).map(|_| ())
}

/// Folders are not synced here.
#[cfg(not(unix))]
pub(crate) fn check_dir(_dir: &Path) -> io::Result<()> {
    Ok(())
}

/// Syncs the folder `dir`: the names in it.
#[cfg(unix)]
pub(crate) fn sync_dir(dir: &Path) -> io::Result<()> {
    refuse(DiskFault::FolderSync)?;
    fs::File::open(dir)?.sync_all()
}

/// Folders cannot be opened to be synced here.
#[cfg(not(unix))]
pub(crate) fn sync_dir(_dir: &Path) -> io::Result<()> {
    refuse(DiskFault::FolderSync)
}

/// [`sync_dir`] for a folder that was there before: it may take files and
/// not be readable (a drop box), which is no reason to refuse a save.
#[cfg(unix)]
pub(crate) fn sync_outer_dir(dir: &Path) -> io::Result<()> {
    refuse(DiskFault::OuterSync)?;
    sync_if_allowed(fs::File::open(dir))
}

/// Folders cannot be opened to be synced here.
#[cfg(not(unix))]
pub(crate) fn sync_outer_dir(_dir: &Path) -> io::Result<()> {
    refuse(DiskFault::OuterSync)
}

/// `create_dir_all`, with the entries of the folders it made on disk.
pub(crate) fn make_dir(dir: &Path) -> io::Result<()> {
    let missing: Vec<&Path> = dir
        .ancestors()
        .take_while(|p| !p.as_os_str().is_empty() && !p.exists())
        .collect();
    fs::create_dir_all(dir)?;
    for made in &missing {
        let Some(parent) = made.parent().filter(|p| !p.as_os_str().is_empty()) else {
            continue;
        };
        if missing.contains(&parent) {
            sync_dir(parent)?;
        } else {
            sync_outer_dir(parent)?;
        }
    }
    Ok(())
}

/// Fails with `AlreadyExists` when something, a link too, is at `to`.
pub(crate) fn refuse_taken(to: &Path) -> io::Result<()> {
    if fs::symlink_metadata(to).is_ok() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    Ok(())
}

/// Renames `from` to `to`, never over something at `to` (`AlreadyExists`).
/// Where the file system cannot refuse it in the rename itself, `to` is
/// looked at just before.
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    match rename_exclusive(from, to) {
        Some(r) => r,
        None => {
            refuse_taken(to)?;
            fs::rename(from, to)
        }
    }
}

/// `renameat2` with `RENAME_NOREPLACE`; `None` where the file system or
/// the kernel does not have it.
#[cfg(target_os = "linux")]
fn rename_exclusive(from: &Path, to: &Path) -> Option<io::Result<()>> {
    use std::os::unix::ffi::OsStrExt;
    let from = std::ffi::CString::new(from.as_os_str().as_bytes()).ok()?;
    let to = std::ffi::CString::new(to.as_os_str().as_bytes()).ok()?;
    // SAFETY: both are valid C strings for the whole call.
    let r = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    exclusive_result(r == 0, &[libc::EINVAL, libc::ENOSYS, libc::EOPNOTSUPP])
}

/// `renamex_np` with `RENAME_EXCL`; `None` where the volume does not have it.
#[cfg(target_os = "macos")]
fn rename_exclusive(from: &Path, to: &Path) -> Option<io::Result<()>> {
    use std::os::unix::ffi::OsStrExt;
    let from = std::ffi::CString::new(from.as_os_str().as_bytes()).ok()?;
    let to = std::ffi::CString::new(to.as_os_str().as_bytes()).ok()?;
    // SAFETY: both are valid C strings for the whole call.
    let r = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) };
    exclusive_result(r == 0, &[libc::EINVAL, libc::ENOTSUP])
}

/// `MoveFileExW` with `MOVEFILE_WRITE_THROUGH` and without
/// `MOVEFILE_REPLACE_EXISTING`: Windows refuses a name that is taken in
/// the move itself.
#[cfg(windows)]
fn rename_exclusive(from: &Path, to: &Path) -> Option<io::Result<()>> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS};
    use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};
    let wide = |p: &Path| -> Vec<u16> { p.as_os_str().encode_wide().chain([0]).collect() };
    let (from, to) = (wide(from), wide(to));
    // SAFETY: both are NUL-terminated UTF-16 strings that live for the
    // whole call.
    let done = unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_WRITE_THROUGH) } != 0;
    if done {
        return Some(Ok(()));
    }
    let e = io::Error::last_os_error();
    Some(match e.raw_os_error() {
        Some(code)
            if u32::try_from(code)
                .is_ok_and(|c| c == ERROR_ALREADY_EXISTS || c == ERROR_FILE_EXISTS) =>
        {
            Err(io::ErrorKind::AlreadyExists.into())
        }
        _ => Err(e),
    })
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn rename_exclusive(_from: &Path, _to: &Path) -> Option<io::Result<()>> {
    None
}

/// The answer of an exclusive rename: `None` for the errors that say it
/// is not to be had here.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn exclusive_result(done: bool, unsupported: &[i32]) -> Option<io::Result<()>> {
    if done {
        return Some(Ok(()));
    }
    let e = io::Error::last_os_error();
    match e.raw_os_error() {
        Some(code) if unsupported.contains(&code) => None,
        _ => Some(Err(e)),
    }
}

/// Moves the regular file `from` to `to`, which must be free, by copy: a
/// dot-named partial, synced and as long as the source, is renamed to `to`
/// (never over anything) and its folder synced before the source goes. On
/// an error the source is whole and nothing is at `to`.
pub(crate) fn place_by_copy(from: &Path, to: &Path) -> io::Result<()> {
    refuse_taken(to)?;
    // Short: the dot and the ending must not push a long name over the
    // file system's limit.
    let short: String = to
        .file_name()
        .map(|n| n.to_string_lossy().chars().take(60).collect())
        .unwrap_or_default();
    let partial = to.with_file_name(format!(".{short}.partial"));
    // Not removed when this fails: it is not ours then.
    let out = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&partial)?;
    let length = match write_copy(from, out).and_then(|n| rename_new(&partial, to).map(|()| n)) {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Over a file, a link or an empty folder (which `rename` replaces),
    /// the rename is refused and both stay.
    #[test]
    fn a_rename_never_replaces() {
        let dir = tempfile::tempdir().unwrap();
        let p = |n: &str| dir.path().join(n);
        fs::write(p("a"), b"a").unwrap();
        fs::write(p("b"), b"b").unwrap();
        if !crate::test_support::test_symlink("nowhere", p("link")) {
            eprintln!("{}", crate::test_support::NO_SYMLINK);
            return;
        }
        fs::create_dir(p("empty")).unwrap();
        fs::create_dir(p("folder")).unwrap();
        for to in ["b", "link"] {
            let e = rename_new(&p("a"), &p(to)).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::AlreadyExists, "{to}");
        }
        let e = rename_new(&p("folder"), &p("empty")).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(p("a")).unwrap(), b"a");
        assert_eq!(fs::read(p("b")).unwrap(), b"b");
        assert_eq!(fs::read_link(p("link")).unwrap(), Path::new("nowhere"));
        assert!(p("folder").is_dir() && p("empty").is_dir());
        rename_new(&p("a"), &p("c")).unwrap();
        assert_eq!(fs::read(p("c")).unwrap(), b"a");
    }
}
