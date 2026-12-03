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
    /// A folder cannot be synced.
    FolderSync,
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
/// which costs nothing when its writer did. On an error nothing is at `to`.
pub(crate) fn link_or_copy(from: &Path, to: &Path) -> io::Result<()> {
    let placed = match refuse(DiskFault::Link).and_then(|()| fs::hard_link(from, to)) {
        Ok(()) => sync_file(to),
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
    fs::OpenOptions::new()
        .read(true)
        // Windows syncs only what it may write.
        .write(cfg!(windows))
        .open(path)?
        .sync_all()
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

/// `create_dir_all`, with the entries of the folders it made on disk.
pub(crate) fn make_dir(dir: &Path) -> io::Result<()> {
    let missing: Vec<&Path> = dir
        .ancestors()
        .take_while(|p| !p.as_os_str().is_empty() && !p.exists())
        .collect();
    fs::create_dir_all(dir)?;
    missing
        .iter()
        .filter_map(|p| p.parent())
        .filter(|p| !p.as_os_str().is_empty())
        .try_for_each(sync_dir)
}
