//! The default support and music folders. One test per platform in its
//! own binary: it sets the variables before the first lookup (Windows
//! looks each folder up once per process).

#[cfg(unix)]
use std::path::PathBuf;
use vizdaw_ffi::{media, recovery};

/// macOS and Linux: today's folders under `HOME`.
#[cfg(unix)]
#[test]
fn support_and_music_folders_are_under_home() {
    // SAFETY: this binary's only test; no other thread reads the
    // environment.
    unsafe {
        std::env::set_var("HOME", "/h");
        std::env::remove_var("XDG_CONFIG_HOME");
    }
    let support = if cfg!(target_os = "macos") {
        "/h/Library/Application Support/VizDAW"
    } else {
        "/h/.local/share/vizdaw"
    };
    assert_eq!(recovery::default_support_dir(), PathBuf::from(support));
    // No `/h/.config/user-dirs.dirs`, so Linux also falls back to Music.
    assert_eq!(media::default_music_dir(), PathBuf::from("/h/Music"));
}

/// Windows: the support folder is `%LOCALAPPDATA%\VizDAW` and the music
/// folder is `FOLDERID_Music`, from their overrides; `HOME` is not read.
#[cfg(windows)]
#[test]
fn support_and_music_folders_are_known_folders() {
    let tmp = tempfile::tempdir().unwrap();
    let local = tmp.path().join("Local");
    let music = tmp.path().join("Music");
    // SAFETY: this binary's only test; no other thread reads the
    // environment.
    unsafe {
        std::env::set_var("HOME", tmp.path().join("home"));
        std::env::set_var(core_fsafe::LOCAL_APP_DATA_VAR, &local);
        std::env::set_var(core_fsafe::MUSIC_VAR, &music);
    }
    assert_eq!(recovery::default_support_dir(), local.join("VizDAW"));
    assert_eq!(media::default_music_dir(), music);
}
