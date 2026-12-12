//! Checks the app makes before it opens anything.

use std::path::PathBuf;

/// The first of `found` that failed, as the message the app shows and
/// exits with; `None` when every folder was found. Each entry is a
/// folder's name for people and what Windows answered for it.
pub fn folders_problem(found: Vec<(&'static str, std::io::Result<PathBuf>)>) -> Option<String> {
    found.into_iter().find_map(|(what, result)| {
        result.err().map(|e| {
            format!("VizDAW cannot start: Windows gives no {what} folder for this user ({e}).")
        })
    })
}

/// Why the app cannot start for want of a Windows Known Folder, if it
/// cannot. Elsewhere there is nothing to check, so always `None`.
pub fn known_folders_problem() -> Option<String> {
    #[cfg(windows)]
    {
        folders_problem(vec![
            ("local application data", core_fsafe::local_app_data()),
            ("roaming application data", core_fsafe::roaming_app_data()),
            ("Music", core_fsafe::music_folder()),
        ])
    }
    #[cfg(not(windows))]
    {
        None
    }
}
