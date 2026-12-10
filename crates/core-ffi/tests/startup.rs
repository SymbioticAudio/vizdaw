//! The start-up checks.

#[test]
fn a_missing_known_folder_is_named_not_panicked() {
    use std::io::{Error, ErrorKind};
    let ok = || Ok(std::path::PathBuf::from("C:/x"));
    assert_eq!(
        vizdaw_ffi::startup::folders_problem(vec![("Music", ok())]),
        None
    );
    let why = vizdaw_ffi::startup::folders_problem(vec![
        ("local application data", ok()),
        ("Music", Err(Error::new(ErrorKind::NotFound, "gone"))),
    ])
    .unwrap();
    assert_eq!(
        why,
        "VizDAW cannot start: Windows gives no Music folder for this user (gone)."
    );
}

#[cfg(not(windows))]
#[test]
fn other_systems_have_no_known_folders_to_check() {
    assert_eq!(vizdaw_ffi::startup::known_folders_problem(), None);
}
