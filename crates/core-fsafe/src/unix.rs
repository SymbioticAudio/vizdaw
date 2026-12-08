//! The Unix arms: today's checks, moved here unchanged.

use std::fs::{self, File};
use std::io;
use std::os::unix::fs::{DirBuilderExt, FileExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;

use crate::{FileId, PrivateError, UserId};

/// `core_model::file::open_regular`: a final link is not followed and a
/// FIFO is not waited on (`O_NOFOLLOW | O_NONBLOCK`), and the open file
/// itself is checked.
pub(crate) fn open_regular(path: &Path) -> io::Result<File> {
    let f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !f.metadata()?.file_type().is_file() {
        return Err(io::Error::other("it is not a regular file"));
    }
    Ok(f)
}

pub(crate) fn read_exact_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<()> {
    file.read_exact_at(buf, offset)
}

/// Device and inode, as `core-control`'s `DirIdentity` keeps them.
pub(crate) fn file_id(file: &File) -> io::Result<FileId> {
    let m = file.metadata()?;
    Ok(FileId(m.dev(), u128::from(m.ino())))
}

pub(crate) fn link_count(file: &File) -> io::Result<u64> {
    Ok(file.metadata()?.nlink())
}

/// `core-control`'s `prepare`: a missing folder is made, with its
/// parents, mode `0o700`.
pub(crate) fn create_private_dir(path: &Path) -> io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
}

/// `core-control`'s `prepare` and `verify_dir` checks, in their order:
/// not a link, a folder, nothing for group or others, owned by this user.
pub(crate) fn verify_private_dir(path: &Path) -> Result<(), PrivateError> {
    let m = fs::symlink_metadata(path)?;
    if m.file_type().is_symlink() {
        return Err(PrivateError::Link);
    }
    if !m.is_dir() {
        return Err(PrivateError::NotADir);
    }
    if m.permissions().mode() & 0o077 != 0 {
        return Err(PrivateError::TooOpen);
    }
    if m.uid() != euid() {
        return Err(PrivateError::WrongOwner);
    }
    Ok(())
}

/// `chmod 700` on the folder itself: opened without following a final
/// link, checked, and changed through the open descriptor.
pub(crate) fn make_private_dir(path: &Path) -> Result<(), PrivateError> {
    if fs::symlink_metadata(path)?.file_type().is_symlink() {
        return Err(PrivateError::Link);
    }
    let dir = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY | libc::O_NONBLOCK)
        .open(path)
        .map_err(|e| match e.raw_os_error() {
            Some(libc::ELOOP) => PrivateError::Link,
            Some(libc::ENOTDIR) => PrivateError::NotADir,
            _ => PrivateError::Io(e),
        })?;
    let m = dir.metadata()?;
    if !m.is_dir() {
        return Err(PrivateError::NotADir);
    }
    if m.uid() != euid() {
        return Err(PrivateError::WrongOwner);
    }
    dir.set_permissions(fs::Permissions::from_mode(0o700))?;
    Ok(())
}

pub(crate) fn create_private_file(path: &Path) -> io::Result<File> {
    fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

pub(crate) fn owned_by_current_user(path: &Path) -> io::Result<bool> {
    Ok(fs::symlink_metadata(path)?.uid() == euid())
}

pub(crate) fn current_user() -> io::Result<UserId> {
    Ok(UserId(euid()))
}

fn euid() -> u32 {
    // SAFETY: `geteuid` takes no arguments and cannot fail.
    unsafe { libc::geteuid() }
}

pub(crate) fn is_af_unix_socket(path: &Path) -> io::Result<bool> {
    use std::os::unix::fs::FileTypeExt;
    Ok(fs::symlink_metadata(path)?.file_type().is_socket())
}

pub(crate) fn random_bytes(buf: &mut [u8]) -> io::Result<()> {
    use std::io::Read;
    File::open("/dev/urandom").and_then(|mut f| f.read_exact(buf))
}
