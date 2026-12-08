//! Shared test support for the core-ffi integration tests.

use std::path::Path;
use std::time::Duration;

/// `VIZDAW_TEST_WAIT_SECS` when set to a whole number of seconds, else
/// `default`.
fn limit(default: u64) -> Duration {
    Duration::from_secs(
        std::env::var("VIZDAW_TEST_WAIT_SECS")
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(default),
    )
}

/// The deadline for a job or the overview worker to finish (180 s unless
/// `VIZDAW_TEST_WAIT_SECS` says otherwise). A deadline, never a sleep: a
/// healthy run finishes long before it; it is wide because a freshly
/// built test binary's first audio-file open can wait on the system's
/// code scan under load.
#[allow(dead_code)]
pub fn wait_limit() -> Duration {
    limit(180)
}

/// The deadline for an Audio Unit editor to load (60 s unless
/// `VIZDAW_TEST_WAIT_SECS` says otherwise).
#[allow(dead_code)]
pub fn au_wait_limit() -> Duration {
    assert_exe_dir_small();
    limit(60)
}

/// Most entries the test executable's directory may hold before Audio Unit
/// tests are refused.
const MAX_EXE_DIR_ENTRIES: usize = 50_000;

/// Fails with an explanation when `dir` holds more than `max` entries.
fn check_dir_entries(dir: &Path, max: usize) -> Result<(), String> {
    let n = std::fs::read_dir(dir).map_or(0, |d| d.count());
    if n > max {
        Err(format!(
            "{} has {n} entries - run `cargo clean`; see split-debuginfo in Cargo.toml",
            dir.display()
        ))
    } else {
        Ok(())
    }
}

/// Panics when the test executable's directory (target/debug/deps) has grown
/// huge: CoreFoundation enumerates it as the main bundle on the first Audio
/// Unit call, which otherwise shows up as a mysterious multi-minute timeout.
#[allow(dead_code)]
pub fn assert_exe_dir_small() {
    let dir = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf));
    if let Some(dir) = dir {
        if let Err(m) = check_dir_entries(&dir, MAX_EXE_DIR_ENTRIES) {
            panic!("{m}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_entry_count_guard_trips_over_its_threshold() {
        let d = std::env::temp_dir().join(format!("vizdaw-guard-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        for i in 0..3 {
            std::fs::write(d.join(i.to_string()), b"").unwrap();
        }
        let over = check_dir_entries(&d, 2).unwrap_err();
        let under = check_dir_entries(&d, 10);
        std::fs::remove_dir_all(&d).unwrap();
        assert!(
            over.contains("3 entries") && over.contains("cargo clean"),
            "{over}"
        );
        assert!(under.is_ok());
    }
}
pub mod dawproject;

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
#[allow(dead_code)]
pub const NO_SYMLINK: &str =
    "skipped: Windows refused to make a symbolic link (no privilege: Developer Mode is off)";

/// Sets `path`'s Unix permission bits to `mode`, for a test about them.
///
/// - **Unix:** `set_permissions` with `Permissions::from_mode(mode)`.
/// - **Windows:** `Unsupported`; the tests that call it are ignored on
///   Windows, which has no permission bits.
#[allow(dead_code)]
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

/// A command that starts and ends at once: `/usr/bin/true` on Unix,
/// `cmd /C exit` on Windows.
#[allow(dead_code)]
pub fn quick_exit() -> std::process::Command {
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

/// `s`, a Unix-style absolute path in a test (`/tmp/a.vizdaw`), as an
/// absolute path on this system: unchanged on Unix; on Windows the same
/// path on drive `C:` (`C:/tmp/a.vizdaw`).
#[allow(dead_code)]
pub fn native(s: &str) -> String {
    #[cfg(windows)]
    if s.strip_prefix('/')
        .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_alphanumeric()))
    {
        return format!("C:{s}");
    }
    s.to_string()
}
