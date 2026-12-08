//! Shared test support for the core-control integration tests.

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

/// `s`, a Unix-style absolute path in a test (`/tmp/a.vizdaw`), as an
/// absolute path on this system: unchanged on Unix; on Windows the same
/// path on drive `C:` (`C:/tmp/a.vizdaw`).
pub fn native(s: &str) -> String {
    #[cfg(windows)]
    if s.strip_prefix('/')
        .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_alphanumeric()))
    {
        return format!("C:{s}");
    }
    s.to_string()
}

/// `v` with every string that is a Unix-style absolute path made absolute
/// on this system ([`native`]): unchanged on Unix.
pub fn native_paths(v: serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    match v {
        Value::String(s) => Value::String(native(&s)),
        Value::Array(a) => Value::Array(a.into_iter().map(native_paths).collect()),
        Value::Object(o) => {
            Value::Object(o.into_iter().map(|(k, v)| (k, native_paths(v))).collect())
        }
        other => other,
    }
}
