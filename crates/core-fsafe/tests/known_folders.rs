//! The per-user known folders on Windows and their overrides. One test in
//! its own binary: it changes the override variables, which nothing else
//! here reads.

/// `%APPDATA%` and the music folder are absolute; a non-empty override is
/// used as it is, an empty one is ignored and a relative one is refused.
#[cfg(windows)]
#[test]
fn roaming_and_music_folders_honour_their_overrides() {
    use core_fsafe::{MUSIC_VAR, ROAMING_APP_DATA_VAR, music_folder, roaming_app_data};
    type Lookup = fn() -> std::io::Result<std::path::PathBuf>;
    let pairs: [(&str, Lookup); 2] = [
        (ROAMING_APP_DATA_VAR, roaming_app_data),
        (MUSIC_VAR, music_folder),
    ];
    let tmp = tempfile::tempdir().unwrap();
    for (var, lookup) in pairs {
        // SAFETY: this binary's only test; no other thread reads the
        // environment.
        unsafe { std::env::remove_var(var) };
        let real = lookup().unwrap();
        assert!(real.is_absolute(), "{var}: {}", real.display());

        unsafe { std::env::set_var(var, tmp.path()) };
        assert_eq!(lookup().unwrap(), tmp.path(), "{var}");

        unsafe { std::env::set_var(var, "") };
        assert_eq!(lookup().unwrap(), real, "{var}: empty is ignored");

        unsafe { std::env::set_var(var, "relative\\dir") };
        let e = lookup().unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::InvalidInput, "{var}");
        assert_eq!(e.to_string(), format!("{var} must be an absolute path"));
        unsafe { std::env::remove_var(var) };
    }
}

/// The override variables' names are the ones `vizctl launch` sets.
#[test]
fn override_names() {
    assert_eq!(core_fsafe::LOCAL_APP_DATA_VAR, "VIZDAW_LOCAL_APP_DATA");
    assert_eq!(core_fsafe::ROAMING_APP_DATA_VAR, "VIZDAW_ROAMING_APP_DATA");
    assert_eq!(core_fsafe::MUSIC_VAR, "VIZDAW_MUSIC");
}
