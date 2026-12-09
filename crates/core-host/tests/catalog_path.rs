//! Where the plug-in catalog lives by default. One test in its own binary:
//! it changes `HOME`, `XDG_DATA_HOME` or the Windows override.

use core_host::catalog::Catalog;
#[cfg(unix)]
use std::path::PathBuf;

/// macOS and Linux: today's path under `HOME` (Linux: `XDG_DATA_HOME`
/// first).
#[cfg(unix)]
#[test]
fn the_default_catalog_path_is_under_home() {
    // SAFETY: this binary's only test; no other thread reads the
    // environment.
    unsafe {
        std::env::set_var("HOME", "/h");
        std::env::remove_var("XDG_DATA_HOME");
    }
    let p = Catalog::default_path().unwrap();
    if cfg!(target_os = "macos") {
        assert_eq!(
            p,
            PathBuf::from("/h/Library/Application Support/VizDAW/plugins.json")
        );
    } else {
        assert_eq!(p, PathBuf::from("/h/.local/share/vizdaw/plugins.json"));
        unsafe { std::env::set_var("XDG_DATA_HOME", "/x") };
        assert_eq!(
            Catalog::default_path().unwrap(),
            PathBuf::from("/x/vizdaw/plugins.json")
        );
    }
}

/// Windows: `%LOCALAPPDATA%\VizDAW\plugins.json`, never under `HOME`; a
/// bad override is an error, not a fallback.
#[cfg(windows)]
#[test]
fn the_default_catalog_path_is_under_local_app_data() {
    let tmp = tempfile::tempdir().unwrap();
    // SAFETY: this binary's only test; no other thread reads the
    // environment.
    unsafe {
        std::env::set_var("HOME", tmp.path().join("home"));
        std::env::set_var(core_fsafe::LOCAL_APP_DATA_VAR, tmp.path());
    }
    assert_eq!(
        Catalog::default_path().unwrap(),
        tmp.path().join("VizDAW").join("plugins.json")
    );
    unsafe { std::env::set_var(core_fsafe::LOCAL_APP_DATA_VAR, "relative") };
    assert!(Catalog::default_path().is_err());
}
