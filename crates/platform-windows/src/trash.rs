//! The Recycle Bin, through `SHFileOperationW`.

use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows_sys::Win32::UI::Shell::{
    FO_DELETE, FOF_ALLOWUNDO, FOF_NO_UI, SHFILEOPSTRUCTW, SHFileOperationW,
};

/// Moves the file or folder at `path` to the Recycle Bin, without any
/// dialog. An error names the path.
pub fn move_to_trash(path: &Path) -> io::Result<()> {
    let path = std::path::absolute(path)?;
    // A missing file is said plainly; the shell's own code for it is not.
    path.symlink_metadata().map_err(|e| {
        io::Error::new(e.kind(), format!("could not trash {}: {e}", path.display()))
    })?;
    // `pFrom` is a list of names, each ended by a NUL, the list by another.
    let from: Vec<u16> = path.as_os_str().encode_wide().chain([0, 0]).collect();
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: from.as_ptr(),
        // Both flags fit the field's 16 bits (0x40 | 0x614).
        fFlags: (FOF_ALLOWUNDO | FOF_NO_UI) as u16,
        ..Default::default()
    };
    // SAFETY: `op` is a valid `SHFILEOPSTRUCTW` for the call: `pFrom`
    // points into `from`, a double-NUL-terminated wide string that outlives
    // the call; `pTo`, `hwnd`, `hNameMappings` and the title are null,
    // which `FO_DELETE` with `FOF_NO_UI` allows.
    let code = unsafe { SHFileOperationW(&mut op) };
    if code != 0 {
        return Err(io::Error::other(format!(
            "could not move {} to the Recycle Bin (shell error {code:#x})",
            path.display()
        )));
    }
    if op.fAnyOperationsAborted != 0 {
        return Err(io::Error::other(format!(
            "moving {} to the Recycle Bin was cancelled",
            path.display()
        )));
    }
    Ok(())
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
    fn trashing_a_missing_file_names_it() {
        let file = std::env::temp_dir().join("platform-windows-no-such-file.wav");
        let e = move_to_trash(&file).expect_err("nothing to trash");
        assert!(
            e.to_string().contains("platform-windows-no-such-file.wav"),
            "{e}"
        );
    }
}
