//! VizDAW › Licences… (Swift `T/LicencesTests.swift`): the licence folder,
//! VizDAW's own licence first, then the third-party notices, then
//! Multi-Q's.

use std::fs;
use std::path::{Path, PathBuf};

use tempfile::TempDir;
use vizdaw_app::licences::{
    AGPL_LINE, LicenceOs, LicencesModel, MISSING, MISSING_LINUX, PRODUCT_LINE, UNREADABLE,
    bundled_folder,
};

fn folder(files: &[(&str, &str)]) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in files {
        let p = dir.path().join(path);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    dir
}

fn ids(m: &LicencesModel) -> Vec<&str> {
    m.entries.iter().map(|e| e.id.as_str()).collect()
}

#[test]
fn licences_list_names_the_three_sources() {
    let dir = folder(&[
        ("Multi-Q/x.txt", "multi-q text"),
        ("THIRD-PARTY.txt", "third-party text"),
        ("LICENSE", "GNU GENERAL PUBLIC LICENSE"),
    ]);
    let mut m = LicencesModel::new(Some(dir.path()), true);
    assert_eq!(ids(&m), ["LICENSE", "THIRD-PARTY.txt", "Multi-Q/x.txt"]);
    let titles: Vec<_> = m.entries.iter().map(|e| e.title.as_str()).collect();
    assert_eq!(
        titles,
        [
            "VizDAW (GPL-3.0-only)",
            "Third-party notices",
            "Multi-Q: x.txt"
        ]
    );
    assert_eq!(m.note, None);
    // The first file is selected and shown; VizDAW's own carries the
    // bundled plug-in's AGPLv3 line above the GPL text.
    assert_eq!(m.selection.as_deref(), Some("LICENSE"));
    let t = m.text();
    assert!(t.starts_with(PRODUCT_LINE));
    assert!(t.contains(AGPL_LINE));
    assert!(t.contains("GNU GENERAL PUBLIC LICENSE"));
    m.selection = Some("Multi-Q/x.txt".into());
    assert_eq!(m.text(), "multi-q text");
    m.selection = Some("THIRD-PARTY.txt".into());
    assert_eq!(m.text(), "third-party text");
}

#[test]
fn missing_folder_shows_a_plain_note() {
    let dir = tempfile::tempdir().unwrap();
    let gone = dir.path().join("nope");
    let mut m = LicencesModel::new(Some(&gone), true);
    assert!(m.entries.is_empty());
    assert_eq!(m.selection, None);
    assert_eq!(m.note.as_deref(), Some(MISSING));
    assert_eq!(m.text(), MISSING);
    assert_eq!(
        LicencesModel::new(None, true).note.as_deref(),
        Some(MISSING)
    );
    // Elsewhere the note names the share folder.
    let mut l = LicencesModel::new(None, false);
    assert_eq!(l.note.as_deref(), Some(MISSING_LINUX));
    assert_eq!(l.text(), MISSING_LINUX);
    assert_eq!(
        LicencesModel::new(Some(&gone), false).note.as_deref(),
        Some(MISSING_LINUX)
    );
}

#[test]
fn the_agpl_line_is_the_owners_wording() {
    assert_eq!(
        AGPL_LINE,
        "VizDAW bundles Dusk Audio Multi-Q, which includes parts under the GNU AGPLv3 (JUCE)."
    );
}

#[test]
fn an_unreadable_file_says_so() {
    let dir = folder(&[("THIRD-PARTY.txt", "x")]);
    let mut m = LicencesModel::new(Some(dir.path()), true);
    let file = dir.path().join("THIRD-PARTY.txt");
    fs::remove_file(&file).unwrap();
    assert_eq!(m.text(), UNREADABLE);
    // A non-UTF-8 file says so too.
    fs::write(&file, [0xff, 0xfe, 0xfd]).unwrap();
    assert_eq!(m.text(), UNREADABLE);
    // A later fix shows: the unreadable answer was not kept.
    fs::write(&file, "fixed").unwrap();
    assert_eq!(m.text(), "fixed");
}

#[test]
fn the_folder_is_per_platform() {
    assert_eq!(
        bundled_folder(
            Path::new("/A/VizDAW.app/Contents/MacOS/vizdaw-gpui"),
            LicenceOs::Mac
        ),
        Some(PathBuf::from("/A/VizDAW.app/Contents/Resources/Licences"))
    );
    assert_eq!(
        bundled_folder(Path::new("/opt/vizdaw/bin/vizdaw-gpui"), LicenceOs::Other),
        Some(PathBuf::from("/opt/vizdaw/share/vizdaw/Licences"))
    );
    assert_eq!(bundled_folder(Path::new("/"), LicenceOs::Other), None);
}

#[test]
fn windows_licences_sit_beside_the_exe() {
    let p = bundled_folder(Path::new("C:/VizDAW/VizDAW.exe"), LicenceOs::Windows).unwrap();
    assert_eq!(p, Path::new("C:/VizDAW").join("licences"));
}

#[test]
fn mac_and_linux_folders_are_unchanged() {
    assert_eq!(
        bundled_folder(
            Path::new("/A/VizDAW.app/Contents/MacOS/VizDAW"),
            LicenceOs::Mac
        )
        .unwrap(),
        Path::new("/A/VizDAW.app/Contents/Resources/Licences")
    );
    assert_eq!(
        bundled_folder(Path::new("/usr/bin/vizdaw"), LicenceOs::Other).unwrap(),
        Path::new("/usr/share/vizdaw/Licences")
    );
}

#[test]
fn multi_q_files_sort_naturally() {
    let dir = folder(&[
        ("Multi-Q/b.txt", ""),
        ("Multi-Q/A.txt", ""),
        ("Multi-Q/x10.txt", ""),
        ("Multi-Q/x9.txt", ""),
        ("Multi-Q/sub/c.txt", ""),
    ]);
    let m = LicencesModel::new(Some(dir.path()), true);
    assert_eq!(
        ids(&m),
        [
            "Multi-Q/A.txt",
            "Multi-Q/b.txt",
            "Multi-Q/sub/c.txt",
            "Multi-Q/x9.txt",
            "Multi-Q/x10.txt"
        ]
    );
}

#[test]
fn no_bundled_plug_in_no_agpl_line() {
    let dir = folder(&[("LICENSE", "GPL text")]);
    let mut m = LicencesModel::new(Some(dir.path()), true);
    let t = m.text();
    assert!(t.starts_with(PRODUCT_LINE));
    assert!(!t.contains(AGPL_LINE));
    assert!(t.ends_with("GPL text"));
}
