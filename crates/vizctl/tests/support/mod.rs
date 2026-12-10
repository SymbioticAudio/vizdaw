//! Shared test support for the vizctl integration tests.

#![allow(dead_code)]

/// Makes `link` a symbolic link to `target`, for a test that needs one.
///
/// - **Unix:** `symlink`; a failure panics.
/// - **Windows:** `symlink_dir` when `target` (read from `link`'s folder
///   when relative) is a folder, else `symlink_file`. Without the
///   privilege to make links (no Developer Mode, not elevated) Windows
///   refuses with `ERROR_PRIVILEGE_NOT_HELD`: this returns `false` and the
///   test skips itself (it prints why and returns). Any other failure
///   panics.
pub fn test_symlink(
    target: impl AsRef<std::path::Path>,
    link: impl AsRef<std::path::Path>,
) -> bool {
    let (target, link) = (target.as_ref(), link.as_ref());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).unwrap();
        true
    }
    #[cfg(windows)]
    {
        /// `ERROR_PRIVILEGE_NOT_HELD`.
        const NO_PRIVILEGE: i32 = 1314;
        let resolved = match link.parent() {
            Some(dir) if target.is_relative() => dir.join(target),
            _ => target.to_path_buf(),
        };
        let made = if resolved.is_dir() {
            std::os::windows::fs::symlink_dir(target, link)
        } else {
            std::os::windows::fs::symlink_file(target, link)
        };
        match made {
            Ok(()) => true,
            Err(e) if e.raw_os_error() == Some(NO_PRIVILEGE) => false,
            Err(e) => panic!(
                "symbolic link {} -> {}: {e}",
                link.display(),
                target.display()
            ),
        }
    }
}

/// What a test prints when [`test_symlink`] returns `false`.
pub const NO_SYMLINK: &str =
    "skipped: Windows refused to make a symbolic link (no privilege: Developer Mode is off)";

/// Sets `path`'s Unix permission bits to `mode`, for a test about them.
///
/// - **Unix:** `set_permissions` with `Permissions::from_mode(mode)`.
/// - **Windows:** `Unsupported`; the tests that call it are ignored on
///   Windows, which has no permission bits.
pub fn set_mode(path: &std::path::Path, mode: u32) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
    }
    #[cfg(windows)]
    {
        let _ = (path, mode);
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "Unix permission bits are not available on Windows",
        ))
    }
}

/// A command that runs for about `secs` seconds: `/bin/sleep` on Unix,
/// `ping` of the loopback address on Windows.
pub fn sleeper(secs: u32) -> std::process::Command {
    #[cfg(unix)]
    {
        let mut c = std::process::Command::new("/bin/sleep");
        c.arg(secs.to_string());
        c
    }
    #[cfg(windows)]
    {
        let mut c = std::process::Command::new("ping");
        c.args(["-n", &(secs + 1).to_string(), "127.0.0.1"])
            .stdout(std::process::Stdio::null());
        c
    }
}
