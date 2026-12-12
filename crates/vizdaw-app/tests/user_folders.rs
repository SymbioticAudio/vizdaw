//! The preferences file and the Co-Producer support folder by default.
//! Its own binary: the Unix test changes `HOME`.

use std::path::PathBuf;
use vizdaw_app::prefs::Prefs;

/// macOS and Linux: today's preferences file under `HOME`.
#[cfg(unix)]
#[test]
fn the_preferences_file_is_under_home() {
    // SAFETY: this binary's only test; no other thread reads the
    // environment.
    unsafe { std::env::set_var("HOME", "/h") };
    let want = if cfg!(target_os = "macos") {
        "/h/Library/Preferences/VizDAW/preferences.json"
    } else {
        "/h/.config/vizdaw/preferences.json"
    };
    assert_eq!(Prefs::default_file(), Some(PathBuf::from(want)));
}

/// Windows: the preferences file and the Co-Producer support folder are
/// under the roaming application-data folder (here this test's own), and
/// `HOME` is not read; `VIZDAW_SUPPORT_DIR` still wins.
#[cfg(windows)]
#[test]
fn preferences_and_co_producer_folder_are_roaming() {
    use std::collections::HashMap;
    use vizdaw_app::co_producer::support_path;
    vizdaw_app::testing::isolate_user_folders();
    let roaming = core_fsafe::roaming_app_data().unwrap();
    assert!(
        roaming.starts_with(std::env::temp_dir()),
        "{}",
        roaming.display()
    );
    assert_eq!(
        Prefs::default_file(),
        Some(roaming.join("VizDAW").join("preferences.json"))
    );
    let env = |pairs: &[(&str, &str)]| -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    };
    let home = env(&[("HOME", "C:\\Users\\x")]);
    assert_eq!(support_path(&home), Some(roaming.join("VizDAW")));
    assert_eq!(support_path(&env(&[])), Some(roaming.join("VizDAW")));
    assert_eq!(
        support_path(&env(&[("VIZDAW_SUPPORT_DIR", "C:\\s")])),
        Some(PathBuf::from("C:\\s"))
    );
    assert_eq!(support_path(&env(&[("VIZDAW_SUPPORT_DIR", "rel")])), None);
}
