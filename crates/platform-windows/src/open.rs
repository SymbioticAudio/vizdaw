//! Opens a file with the app Windows has chosen for its kind.

use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::null;

use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::UI::Shell::{SEE_MASK_FLAG_NO_UI, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// `ERROR_FILE_NOT_FOUND`.
const FILE_NOT_FOUND: u32 = 2;
/// `ERROR_PATH_NOT_FOUND`.
const PATH_NOT_FOUND: u32 = 3;
/// `ERROR_NO_ASSOCIATION`: no app is set for the file's kind.
const NO_ASSOCIATION: u32 = 1155;

/// Opens `path` with the app Windows has set for its kind (`ShellExecuteExW`
/// with the verb `open`, and no error dialogs: a failure comes back here).
///
/// - A missing file is `NotFound`; it is checked first, so the answer does
///   not depend on how the shell words it.
/// - A file no app opens is `Unsupported`, "no app opens this kind of
///   file".
///
/// The app is not waited for.
pub fn open_with_default(path: &Path) -> io::Result<()> {
    let path = std::path::absolute(path)?;
    std::fs::metadata(&path)?;
    if path.as_os_str().encode_wide().any(|c| c == 0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the path has a NUL in it",
        ));
    }
    let file: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let verb: Vec<u16> = "open".encode_utf16().chain(Some(0)).collect();
    // SAFETY: the structure is plain data; all-zero is a valid empty value.
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_FLAG_NO_UI;
    info.lpVerb = verb.as_ptr();
    info.lpFile = file.as_ptr();
    info.lpParameters = null();
    info.lpDirectory = null();
    info.nShow = SW_SHOWNORMAL;
    // SAFETY: `info` is filled in as the call needs, and `verb` and `file`
    // are NUL-terminated UTF-16 that outlive the call.
    let ok = unsafe { ShellExecuteExW(&mut info) };
    if ok != 0 {
        return Ok(());
    }
    // SAFETY: plain call, made at once after the failure it reports.
    let code = unsafe { GetLastError() };
    Err(match code {
        NO_ASSOCIATION => {
            io::Error::new(io::ErrorKind::Unsupported, "no app opens this kind of file")
        }
        FILE_NOT_FOUND | PATH_NOT_FOUND => io::Error::from(io::ErrorKind::NotFound),
        other => io::Error::from_raw_os_error(other as i32),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_a_missing_note_says_not_found() {
        let e = open_with_default(Path::new(r"C:\no\such\note.txt")).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::NotFound);
    }
}
