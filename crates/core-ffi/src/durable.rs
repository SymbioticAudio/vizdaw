//! Copies that are on disk before their originals go (slice 10r): shared by
//! the launch rescue ([`crate::rescue`]) and Save As
//! ([`crate::media::copy_media`], whose scratch package is then removed).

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
