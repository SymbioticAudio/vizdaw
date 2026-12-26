//! The file-safety idiom in one place: opening only regular files,
//! positioned reads, file identity, private folders and files, and owner
//! checks.
//!
//! Every function has a Unix arm and a Windows arm. The Unix arms are
//! today's checks moved from `core-model` (`open_regular`) and
//! `core-control` (the control socket's private folder: `prepare` and
//! `verify_dir`), with the same behaviour and error texts. The Windows
//! arms give the same guarantees with handles and access lists: a private
//! folder or file has a protected access list (nothing inherited) whose
//! only entries are for the current user, and that user owns it.

use std::fmt;
use std::fs::File;
use std::io;
use std::path::Path;

pub mod app_log;
mod names;
pub use names::windows_safe_name;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as imp;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as imp;

/// Opens `path` for reading only when it is a regular file.
///
/// A final link is not followed, a FIFO or device is not waited on, and
/// the open file itself is checked, so nothing can be swapped in between
/// the check and the read.
///
/// - **Unix:** `O_NOFOLLOW | O_NONBLOCK`, then the open file must be a
///   regular file.
/// - **Windows:** `CreateFileW` with `FILE_FLAG_OPEN_REPARSE_POINT` (and
///   without backup semantics, so a folder does not open), sharing read,
///   write and delete. The open handle must be a disk file, not a folder,
///   and not a link: a reparse point whose tag is a name surrogate
///   (symbolic link, junction, mount point). Other reparse points
///   (cloud-sync placeholders, deduplicated files) are regular files: the
///   path is opened again normally so the file system can supply the
///   data, and the second handle must be the same file ([`file_id`]) as
///   the first.
///
/// The error for anything else is `"it is not a regular file"`.
pub fn open_regular(path: &Path) -> io::Result<File> {
    imp::open_regular(path)
}

/// Fills `buf` from `file` starting at byte `offset`.
///
/// - **Unix:** `pread` (`FileExt::read_exact_at`); the file cursor does
///   not move.
/// - **Windows:** a `seek_read` loop. **It moves the file cursor**: the
///   cursor ends after the last byte read. Don't mix it with cursor reads
///   on the same handle.
///
/// Running out of file before `buf` is full is `UnexpectedEof`.
pub fn read_exact_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<()> {
    imp::read_exact_at(file, buf, offset)
}

/// Which file an open handle refers to: equal for two opens of one file,
/// different for two files.
///
/// - **Unix:** device and inode.
/// - **Windows:** volume serial number and the 128-bit file id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FileId(u64, u128);

impl FileId {
    /// The volume (device) and the file's number on it.
    pub fn parts(self) -> (u64, u128) {
        (self.0, self.1)
    }
}

/// The identity of the open `file` ([`FileId`]).
pub fn file_id(file: &File) -> io::Result<FileId> {
    imp::file_id(file)
}

/// How many names (hard links) the open `file` has.
///
/// - **Unix:** the metadata's `nlink`.
/// - **Windows:** `GetFileInformationByHandle`'s `nNumberOfLinks`.
pub fn link_count(file: &File) -> io::Result<u64> {
    imp::link_count(file)
}

/// Creates the folder `path`, and any missing parents, private to the
/// current user. A folder already there is left as it is (check it with
/// [`verify_private_dir`]).
///
/// - **Unix:** `DirBuilder`, recursive, mode `0o700` (the parents it
///   makes are `0o700` too).
/// - **Windows:** the parents get the usual inherited access; the folder
///   itself is created with a protected access list whose one entry gives
///   the current user full control (inherited by what goes inside), and
///   the current user as owner. The list is set again on the new folder's
///   handle (`SetSecurityInfo`).
pub fn create_private_dir(path: &Path) -> io::Result<()> {
    imp::create_private_dir(path)
}

/// Checks, without following a link, that `path` is a folder that only
/// the current user can use.
///
/// - **Unix:** not a link, a folder, `mode & 0o077 == 0`, and owned by the
///   effective uid.
/// - **Windows:** not a link (a name-surrogate reparse point), a folder,
///   its access list is
///   protected (nothing inherited) and every entry is for the current
///   user, and the current user owns it.
pub fn verify_private_dir(path: &Path) -> Result<(), PrivateError> {
    imp::verify_private_dir(path)
}

/// Makes the existing folder `path`, which the current user owns, private
/// to that user: the counterpart of `chmod 700`. A final link is not
/// followed (`Link`), and a folder of another user's is left alone
/// (`WrongOwner`). Afterwards [`verify_private_dir`] accepts it.
///
/// - **Unix:** the folder, opened with `O_NOFOLLOW`, must be owned by the
///   effective uid; its mode is set to `0o700` on the open folder.
/// - **Windows:** the folder, opened without following a final reparse
///   point, must be owned by the process token's user or its default
///   owner (as [`owned_by_current_user`]); it gets the protected access
///   list [`create_private_dir`] gives a new folder, and the user as
///   owner, both set on the open handle.
pub fn make_private_dir(path: &Path) -> Result<(), PrivateError> {
    imp::make_private_dir(path)
}

/// Why [`verify_private_dir`] refused a folder.
///
/// The texts are the endings of the control channel's messages; put the
/// folder's path in front: `format!("{} {e}", dir.display())`. A link
/// reads like any other non-folder ("is not a directory"), as today.
#[derive(Debug)]
pub enum PrivateError {
    /// It is not a folder.
    NotADir,
    /// It is a link (on Windows, a reparse point whose tag is a name
    /// surrogate: a symbolic link, junction or mount point).
    Link,
    /// Another user owns it.
    WrongOwner,
    /// Other users can use it.
    TooOpen,
    /// It could not be read.
    Io(io::Error),
}

impl fmt::Display for PrivateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PrivateError::NotADir => f.write_str("is not a directory"),
            PrivateError::Link => f.write_str("is not a directory"),
            PrivateError::WrongOwner => f.write_str("belongs to another user"),
            PrivateError::TooOpen => f.write_str("is open to other users"),
            PrivateError::Io(e) => write!(f, "cannot be read: {e}"),
        }
    }
}

impl std::error::Error for PrivateError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            PrivateError::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for PrivateError {
    fn from(e: io::Error) -> Self {
        PrivateError::Io(e)
    }
}

/// Creates the new file `path` (it must not exist; a link there is not
/// followed) private to the current user, open for reading and writing.
///
/// - **Unix:** `create_new`, mode `0o600`.
/// - **Windows:** `CreateFileW` with `CREATE_NEW` and a protected access
///   list whose one entry gives the current user full control, with the
///   current user as owner; the list is set again on the handle.
pub fn create_private_file(path: &Path) -> io::Result<File> {
    imp::create_private_file(path)
}

/// Whether the current user owns `path`. A final link is not followed:
/// the link itself is checked.
///
/// - **Unix:** `lstat`'s uid against the effective uid.
/// - **Windows:** the owner SID of `path` opened with
///   `FILE_FLAG_OPEN_REPARSE_POINT`, against the process token's user SID
///   *or* its default owner SID. In an elevated administrator's process
///   new files are owned by the Administrators group (the token's default
///   owner), not by the user, and they are still this process's own.
///   (The private folders and files of this crate set the user as owner
///   explicitly, and [`verify_private_dir`] accepts only the user.)
pub fn owned_by_current_user(path: &Path) -> io::Result<bool> {
    imp::owned_by_current_user(path)
}

/// Whether `path` itself (a final link is not followed) is a Unix domain
/// socket.
///
/// - **Unix:** `lstat`'s file type is a socket.
/// - **Windows:** an AF_UNIX socket file is a reparse point with the tag
///   `IO_REPARSE_TAG_AF_UNIX` (`0x8000_0023`). `path` is opened with
///   `FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS` and its
///   attribute and tag are read from the handle
///   (`GetFileInformationByHandleEx(FileAttributeTagInfo)`). A regular
///   file, a folder, a link or any other reparse point is not a socket.
///
/// A missing `path` is an error (`NotFound`).
pub fn is_af_unix_socket(path: &Path) -> io::Result<bool> {
    imp::is_af_unix_socket(path)
}

/// Fills `buf` with random bytes from the system's secure generator.
/// There is no weaker fallback: when the generator cannot be read, this
/// fails.
///
/// - **Unix:** `/dev/urandom`.
/// - **Windows:** `BCryptGenRandom` with the system's preferred generator.
pub fn random_bytes(buf: &mut [u8]) -> io::Result<()> {
    imp::random_bytes(buf)
}

/// Moves the file or folder `from` to `to`, failing with `AlreadyExists`
/// (and changing nothing) when `to` exists. Windows only: `MoveFileExW`
/// with `MOVEFILE_WRITE_THROUGH` and without `MOVEFILE_REPLACE_EXISTING`,
/// so the move itself refuses a taken name (`std::fs::rename` replaces
/// it). On one volume the move is atomic.
#[cfg(windows)]
pub fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    imp::rename_noreplace(from, to)
}

/// Moves the file `from` onto `to`, replacing a file there, for a save
/// that writes a synced temp file and then moves it into place. Windows
/// only: `MoveFileExW` with `MOVEFILE_REPLACE_EXISTING |
/// MOVEFILE_WRITE_THROUGH`, so the call returns only once the move is on
/// the disk. Windows cannot open a folder to sync it, so this is how a
/// replace there is made durable; on Unix the callers keep
/// `std::fs::rename` and sync the folder. A missing `from` fails with
/// `NotFound` (the system's error). It does not replace a folder, and
/// `to` must be on `from`'s volume.
///
/// When `MoveFileExW` answers access denied or a sharing violation (`to`
/// is held open by another program, such as a player with delete
/// sharing), it falls back to `std::fs::rename`, which renames with POSIX
/// semantics where the volume has them and so can replace such a file:
/// a save that worked before this move existed still works. That
/// fallback is **not** write-through. If it fails too, the
/// `MoveFileExW` error is returned.
#[cfg(windows)]
pub fn rename_replace(from: &Path, to: &Path) -> io::Result<()> {
    imp::rename_replace(from, to)
}

/// Claims `from` by renaming it to `to`, for a claim many processes may
/// race for: `Ok(true)` when this call moved it, `Ok(false)` when it is
/// gone or another claimer holds it now. A taken `to` is never replaced.
/// Windows only: `std::fs::rename` (and `MoveFileExW`) open the source
/// shared and rename by handle, so racing claimers can each rename the
/// same file in turn and all succeed. Here the source is opened with no
/// sharing first, so exactly one claimer holds it. (On Unix `rename(2)`
/// is already exclusive: the loser's source is gone.)
#[cfg(windows)]
pub fn claim_rename(from: &Path, to: &Path) -> io::Result<bool> {
    imp::claim_rename(from, to)
}

/// The bytes this user may still write on the volume holding `path` (a
/// folder or file that exists). Windows only: `GetDiskFreeSpaceExW`'s
/// "free bytes available to the caller" (quotas included).
#[cfg(windows)]
pub fn free_bytes(path: &Path) -> io::Result<u64> {
    imp::free_bytes(path)
}

/// Whether process `pid` may still be running: false only when the system
/// says no such process runs. Windows only: `OpenProcess` refusing the
/// pid as unknown (`ERROR_INVALID_PARAMETER`), or a process whose exit
/// code is set. A process this user may not open counts as running, and
/// so does pid 0 (as on Unix, where 0 names a process group).
#[cfg(windows)]
pub fn process_exists(pid: u32) -> bool {
    imp::process_exists(pid)
}

/// The current user: the effective uid on Unix.
#[cfg(unix)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserId(pub u32);

/// The current user: the process token's user SID as a string
/// (`S-1-5-21-…`) on Windows.
#[cfg(windows)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserId(pub String);

/// Who this process runs as ([`UserId`]). On Windows it fails if the
/// process token's user cannot be read; on Unix it cannot fail.
pub fn current_user() -> io::Result<UserId> {
    imp::current_user()
}

/// The current user's local (not roaming) application-data folder,
/// `%LOCALAPPDATA%` (`SHGetKnownFolderPath(FOLDERID_LocalAppData)`).
/// Windows only.
///
/// **Test and automation override:** a non-empty `VIZDAW_LOCAL_APP_DATA`
/// is used instead, and must be an absolute path (otherwise this fails
/// with `InvalidInput`). It is the Windows counterpart of the throwaway
/// `HOME` that Unix tests and `vizctl launch` use, so isolated runs never
/// touch the user's profile.
///
/// The override must name a folder that only this user can change: a
/// caller checks only the private folder it makes inside (the control
/// socket's `VizDAW\control` is verified private), not its parents.
#[cfg(windows)]
pub fn local_app_data() -> io::Result<std::path::PathBuf> {
    overridden(LOCAL_APP_DATA_VAR, imp::local_app_data)
}

/// The current user's roaming application-data folder, `%APPDATA%`
/// (`SHGetKnownFolderPath(FOLDERID_RoamingAppData)`): settings that follow
/// the user to other machines. Windows only.
///
/// **Test and automation override:** a non-empty `VIZDAW_ROAMING_APP_DATA`
/// ([`ROAMING_APP_DATA_VAR`]), as for [`local_app_data`].
#[cfg(windows)]
pub fn roaming_app_data() -> io::Result<std::path::PathBuf> {
    overridden(ROAMING_APP_DATA_VAR, imp::roaming_app_data)
}

/// The current user's music folder (`SHGetKnownFolderPath(FOLDERID_Music)`).
/// Windows only.
///
/// **Test and automation override:** a non-empty `VIZDAW_MUSIC`
/// ([`MUSIC_VAR`]), as for [`local_app_data`].
#[cfg(windows)]
pub fn music_folder() -> io::Result<std::path::PathBuf> {
    overridden(MUSIC_VAR, imp::music_folder)
}

/// `var` when it is set and not empty (it must be absolute, else
/// `InvalidInput`), else the known folder `known`.
#[cfg(windows)]
fn overridden(
    var: &str,
    known: fn() -> io::Result<std::path::PathBuf>,
) -> io::Result<std::path::PathBuf> {
    match std::env::var_os(var).filter(|v| !v.is_empty()) {
        Some(v) => {
            let p = std::path::PathBuf::from(v);
            if p.is_absolute() {
                Ok(p)
            } else {
                Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("{var} must be an absolute path"),
                ))
            }
        }
        None => known(),
    }
}

/// The folder of files shared by all programs,
/// `%COMMONPROGRAMFILES%` (`SHGetKnownFolderPath(FOLDERID_ProgramFilesCommon)`;
/// the plug-in folders `VST3` and `CLAP` are in it). Windows only; no
/// override.
#[cfg(windows)]
pub fn program_files_common() -> io::Result<std::path::PathBuf> {
    imp::program_files_common()
}

/// The environment variable that overrides [`local_app_data`] (Windows).
pub const LOCAL_APP_DATA_VAR: &str = "VIZDAW_LOCAL_APP_DATA";

/// The environment variable that overrides [`roaming_app_data`] (Windows).
pub const ROAMING_APP_DATA_VAR: &str = "VIZDAW_ROAMING_APP_DATA";

/// The environment variable that overrides [`music_folder`] (Windows).
pub const MUSIC_VAR: &str = "VIZDAW_MUSIC";
