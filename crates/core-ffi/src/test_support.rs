//! Helpers for the unit tests.

/// Makes `link` a symbolic link to `target`, for a test that needs one.
///
/// - **Unix:** `symlink`; a failure panics.
/// - **Windows:** `symlink_dir` when `target` (read from `link`'s folder
///   when relative) is a folder, else `symlink_file`. Without the
///   privilege to make links (no Developer Mode, not elevated) Windows
///   refuses with `ERROR_PRIVILEGE_NOT_HELD`: this returns `false` and the
///   test skips itself (it prints why and returns). Any other failure
///   panics.
#[allow(dead_code)]
pub(crate) fn test_symlink(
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
#[allow(dead_code)]
pub(crate) const NO_SYMLINK: &str =
    "skipped: Windows refused to make a symbolic link (no privilege: Developer Mode is off)";

/// A command that starts and ends at once: `/usr/bin/true` on Unix,
/// `cmd /C exit` on Windows.
#[allow(dead_code)]
pub(crate) fn quick_exit() -> std::process::Command {
    #[cfg(unix)]
    {
        std::process::Command::new("/usr/bin/true")
    }
    #[cfg(windows)]
    {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "exit"]);
        c
    }
}

/// A command that runs for about `secs` seconds: `/bin/sleep` on Unix,
/// `ping` of the loopback address on Windows.
#[allow(dead_code)]
pub(crate) fn sleeper(secs: u32) -> std::process::Command {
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

/// `s`, a Unix-style absolute path in a test (`/tmp/a.vizdaw`), as an
/// absolute path on this system: unchanged on Unix; on Windows the same
/// path on drive `C:` (`C:/tmp/a.vizdaw`).
#[allow(dead_code)]
pub(crate) fn native(s: &str) -> String {
    #[cfg(windows)]
    if s.strip_prefix('/')
        .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_alphanumeric()))
    {
        return format!("C:{s}");
    }
    s.to_string()
}
