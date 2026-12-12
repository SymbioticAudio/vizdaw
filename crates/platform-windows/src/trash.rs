//! The Recycle Bin, through `SHFileOperationW`.

use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetVolumePathNameW};
use windows_sys::Win32::System::WindowsProgramming::DRIVE_FIXED;
use windows_sys::Win32::UI::Shell::{
    FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING,
    SHFILEOPSTRUCTW, SHFileOperationW,
};

/// Moves the file or folder at `path` to the Recycle Bin. An error names
/// the path. It never deletes for good without the user's say:
///
/// - A path on a drive that is not a fixed local disk (a USB stick, a
///   network share), where Windows has no Recycle Bin, is refused before
///   the shell is asked: nothing is deleted.
/// - The shell runs with `FOF_ALLOWUNDO | FOF_SILENT | FOF_NOERRORUI |
///   FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING`: no progress, no error
///   dialogs and no "are you sure", except when the file cannot go to the
///   Recycle Bin after all (the Bin is off or full, the file is over its
///   size limit). Then `FOF_WANTNUKEWARNING` makes Windows ask before
///   deleting it for good, and a Cancel is an error: the file stays.
pub fn move_to_trash(path: &Path) -> io::Result<()> {
    let path = plain(&std::path::absolute(path)?);
    // A missing file is said plainly; the shell's own code for it is not.
    path.symlink_metadata().map_err(|e| {
        io::Error::new(e.kind(), format!("could not trash {}: {e}", path.display()))
    })?;
    refuse_without_bin(&path, drive_type(&path)?)?;
    // `pFrom` is a list of names, each ended by a NUL, the list by another.
    let from: Vec<u16> = path.as_os_str().encode_wide().chain([0, 0]).collect();
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: from.as_ptr(),
        // The flags fit the field's 16 bits (0x40 | 0x4 | 0x400 | 0x10 | 0x4000).
        fFlags: (FOF_ALLOWUNDO
            | FOF_SILENT
            | FOF_NOERRORUI
            | FOF_NOCONFIRMATION
            | FOF_WANTNUKEWARNING) as u16,
        ..Default::default()
    };
    // SAFETY: `op` is a valid `SHFILEOPSTRUCTW` for the call: `pFrom`
    // points into `from`, a double-NUL-terminated wide string that outlives
    // the call; `pTo`, `hwnd`, `hNameMappings` and the title are null,
    // which `FO_DELETE` allows.
    let code = unsafe { SHFileOperationW(&mut op) };
    if code != 0 {
        return Err(io::Error::other(format!(
            "could not move {} to the Recycle Bin (shell error {code:#x})",
            path.display()
        )));
    }
    if op.fAnyOperationsAborted != 0 {
        return Err(io::Error::other(format!(
            "{} was not moved to the Recycle Bin",
            path.display()
        )));
    }
    Ok(())
}

/// `path` without a `\\?\` prefix (`\\?\UNC\server\share` becomes
/// `\\server\share`): the shell does not take the long-path form.
fn plain(path: &Path) -> PathBuf {
    let s = path.as_os_str().encode_wide().collect::<Vec<u16>>();
    let w = |t: &str| t.encode_utf16().collect::<Vec<u16>>();
    let rest = if let Some(r) = s.strip_prefix(w(r"\\?\UNC\").as_slice()) {
        [w(r"\\"), r.to_vec()].concat()
    } else if let Some(r) = s.strip_prefix(w(r"\\?\").as_slice()) {
        r.to_vec()
    } else {
        return path.to_path_buf();
    };
    PathBuf::from(OsString::from_wide(&rest))
}

/// The type of the drive (`GetDriveTypeW`) whose volume holds `path`.
fn drive_type(path: &Path) -> io::Result<u32> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut root = vec![0u16; wide.len() + 1];
    // SAFETY: `wide` is NUL-terminated; `root` holds `root.len()` u16s,
    // the length passed, and a volume path is never longer than the path.
    let ok = unsafe {
        GetVolumePathNameW(
            wide.as_ptr(),
            root.as_mut_ptr(),
            u32::try_from(root.len()).unwrap_or(u32::MAX),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `root` is NUL-terminated by the call above.
    Ok(unsafe { GetDriveTypeW(root.as_ptr()) })
}

/// Only a fixed local disk has a Recycle Bin: anything else is refused,
/// so the shell never deletes there for good.
fn refuse_without_bin(path: &Path, drive_type: u32) -> io::Result<()> {
    if drive_type == DRIVE_FIXED {
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        format!(
            "{} is on a drive without a Recycle Bin; VizDAW did not delete it",
            path.display()
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trash_moves_a_file_out_of_place() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "platform-windows-trash-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("made the folder");
        let file = dir.join("old take.wav");
        std::fs::write(&file, b"RIFF").expect("wrote the file");

        move_to_trash(&file).expect("trashed");

        assert!(!file.exists(), "the file is still in its folder");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_drive_without_a_recycle_bin_is_refused() {
        use windows_sys::Win32::System::WindowsProgramming::{DRIVE_REMOTE, DRIVE_REMOVABLE};
        let p = Path::new(r"E:\Song\take.wav");
        assert!(refuse_without_bin(p, DRIVE_FIXED).is_ok());
        for t in [DRIVE_REMOVABLE, DRIVE_REMOTE] {
            let e = refuse_without_bin(p, t).expect_err("no Recycle Bin there");
            assert_eq!(e.kind(), io::ErrorKind::Unsupported);
            assert_eq!(
                e.to_string(),
                r"E:\Song\take.wav is on a drive without a Recycle Bin; VizDAW did not delete it"
            );
        }
    }

    #[test]
    fn the_long_path_prefix_is_dropped() {
        assert_eq!(
            plain(Path::new(r"\\?\C:\a\b.wav")),
            Path::new(r"C:\a\b.wav")
        );
        assert_eq!(
            plain(Path::new(r"\\?\UNC\server\share\b.wav")),
            Path::new(r"\\server\share\b.wav")
        );
        assert_eq!(plain(Path::new(r"C:\a\b.wav")), Path::new(r"C:\a\b.wav"));
    }

    #[test]
    fn trashing_a_missing_file_names_it() {
        let file = std::env::temp_dir().join("platform-windows-no-such-file.wav");
        let e = move_to_trash(&file).expect_err("nothing to trash");
        assert!(
            e.to_string().contains("platform-windows-no-such-file.wav"),
            "{e}"
        );
    }
}
