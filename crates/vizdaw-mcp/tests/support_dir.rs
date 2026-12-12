//! vizdaw-mcp's support folder on Windows. Its own binary: it changes the
//! roaming override (the library forbids `unsafe`, so not a unit test).

/// Windows: `%APPDATA%\VizDAW` (here a temporary folder through the
/// override), whatever `HOME` says; `VIZDAW_SUPPORT_DIR` still wins; a bad
/// override is an error, never a fallback.
#[cfg(windows)]
#[test]
fn support_dir_is_roaming_on_windows() {
    use std::path::PathBuf;
    use vizdaw_mcp::support_dir_from;
    let tmp = tempfile::tempdir().unwrap();
    // SAFETY: this binary's only test; no other thread reads the
    // environment.
    unsafe { std::env::set_var(core_fsafe::ROAMING_APP_DATA_VAR, tmp.path()) };
    let home = |k: &str| (k == "HOME").then(|| std::ffi::OsString::from("C:\\h"));
    assert_eq!(support_dir_from(home).unwrap(), tmp.path().join("VizDAW"));
    assert_eq!(
        support_dir_from(|_| None).unwrap(),
        tmp.path().join("VizDAW")
    );
    let set = |k: &str| (k == "VIZDAW_SUPPORT_DIR").then(|| "C:\\s\\vizdaw".into());
    assert_eq!(
        support_dir_from(set).unwrap(),
        PathBuf::from("C:\\s\\vizdaw")
    );
    unsafe { std::env::set_var(core_fsafe::ROAMING_APP_DATA_VAR, "relative") };
    let e = support_dir_from(|_| None).unwrap_err();
    assert!(e.contains("VIZDAW_ROAMING_APP_DATA"), "{e}");
}
