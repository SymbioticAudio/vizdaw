use std::fs;
use vizdaw_ffi::{DocSnapshot, Session, VizError};

fn without_version(mut s: DocSnapshot) -> DocSnapshot {
    s.version = 0;
    s
}

#[test]
fn save_as_then_open_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let s = Session::new_demo().unwrap();
    // `.vizdaw` is appended when missing.
    let path = dir.path().join("demo");
    s.save_as(path.to_string_lossy().into_owned()).unwrap();
    let saved = dir.path().join("demo.vizdaw");
    assert!(saved.join("project.json").is_file());
    assert_eq!(
        s.path().unwrap(),
        Some(saved.to_string_lossy().into_owned())
    );
    let before = s.snapshot().unwrap();
    assert!(!before.dirty);
    assert_eq!(before.title, "demo");

    // One session per package (Task 9 review I-2): the first lets go.
    s.close().unwrap();
    let reopened = Session::open(saved.to_string_lossy().into_owned()).unwrap();
    assert_eq!(
        without_version(reopened.snapshot().unwrap()),
        without_version(before)
    );
}

#[test]
fn save_keeps_an_existing_extension() {
    let dir = tempfile::tempdir().unwrap();
    let saved = dir.path().join("p.vizdaw");
    let s = Session::new_demo().unwrap();
    s.save_as(saved.to_string_lossy().into_owned()).unwrap();
    assert!(saved.join("project.json").is_file());
    assert!(!dir.path().join("p.vizdaw.vizdaw").exists());
    // Saving again to the current path works.
    s.save().unwrap();
    assert!(!s.snapshot().unwrap().dirty);
}

#[test]
fn save_while_untitled_is_an_io_error() {
    let s = Session::new_demo().unwrap();
    assert!(matches!(s.save(), Err(VizError::Io { .. })));
}

#[test]
fn open_missing_path_is_not_found() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir
        .path()
        .join("nope.vizdaw")
        .to_string_lossy()
        .into_owned();
    let e = Session::open(p.clone()).unwrap_err();
    assert_eq!(e, VizError::NotFound { path: p });
    // A folder without project.json is not a project either.
    let empty = dir.path().join("empty.vizdaw");
    fs::create_dir(&empty).unwrap();
    let e = Session::open(empty.to_string_lossy().into_owned()).unwrap_err();
    assert!(matches!(e, VizError::NotFound { .. }), "{e:?}");
}

#[test]
fn open_corrupt_json_is_a_model_error() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("bad.vizdaw");
    fs::create_dir(&p).unwrap();
    fs::write(p.join("project.json"), "{ not json").unwrap();
    let e = Session::open(p.to_string_lossy().into_owned()).unwrap_err();
    assert!(matches!(e, VizError::Model { .. }), "{e:?}");
}

#[test]
fn open_newer_format_names_the_version() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("new.vizdaw");
    fs::create_dir(&p).unwrap();
    fs::write(
        p.join("project.json"),
        r#"{"format":"vizdaw-project","version":999,"document":{}}"#,
    )
    .unwrap();
    let e = Session::open(p.to_string_lossy().into_owned()).unwrap_err();
    match e {
        VizError::Model { message } => assert!(message.contains("999"), "{message}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn save_into_an_unwritable_place_is_an_io_error() {
    let dir = tempfile::tempdir().unwrap();
    // A regular file where the package's parent directory should be.
    let blocker = dir.path().join("file");
    fs::write(&blocker, "x").unwrap();
    let s = Session::new_empty().unwrap();
    let e = s
        .save_as(blocker.join("p.vizdaw").to_string_lossy().into_owned())
        .unwrap_err();
    assert!(matches!(e, VizError::Io { .. }), "{e:?}");
    assert_eq!(s.path().unwrap(), None);
}

#[test]
fn opens_the_checked_in_demo_fixture() {
    let p = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/demo.vizdaw");
    let s = Session::open(p.to_string()).unwrap();
    let snap = s.snapshot().unwrap();
    assert_eq!(snap.title, "demo");
    assert_eq!(snap.sequences.len(), 3);
    assert!(!snap.dirty);
}

/// The project ID in the package at `p`.
fn project_id(p: &std::path::Path) -> Option<String> {
    core_model::file::load(p)
        .unwrap()
        .settings()
        .project_id
        .clone()
}

#[test]
fn save_stamps_a_project_id_and_save_as_keeps_it() {
    vizdaw_ffi::host::force_offline();
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.vizdaw");
    let s = Session::new_empty().unwrap();
    s.save_as(a.to_string_lossy().into_owned()).unwrap();
    let id = project_id(&a).expect("stamped on the first save");
    assert!(core_model::document::check_project_id(&id), "{id}");
    assert!(!s.snapshot().unwrap().dirty);
    // Save As is the same song: the same ID (Ruling T1-a).
    let b = dir.path().join("b.vizdaw");
    s.save_as(b.to_string_lossy().into_owned()).unwrap();
    assert_eq!(project_id(&b).as_deref(), Some(id.as_str()));
    s.save().unwrap();
    assert_eq!(project_id(&b).as_deref(), Some(id.as_str()));
    s.close().unwrap();
    let again = Session::open(b.to_string_lossy().into_owned()).unwrap();
    again.save().unwrap();
    assert_eq!(project_id(&b).as_deref(), Some(id.as_str()));
    again.close().unwrap();

    // Another project gets another ID.
    let c = dir.path().join("c.vizdaw");
    let other = Session::new_empty().unwrap();
    other.save_as(c.to_string_lossy().into_owned()).unwrap();
    assert_ne!(project_id(&c), Some(id.clone()));
    other.close().unwrap();

    // A version-7 project gets one on its next save.
    let old = dir.path().join("old.vizdaw");
    fs::create_dir(&old).unwrap();
    let json = core_model::file::to_json(&core_model::document::Document::new()).unwrap();
    let v7 = json.replacen(
        &format!("\"version\": {}", core_model::file::VERSION),
        "\"version\": 7",
        1,
    );
    assert_ne!(v7, json, "the version was rewritten");
    fs::write(old.join("project.json"), v7).unwrap();
    assert_eq!(project_id(&old), None);
    let s = Session::open(old.to_string_lossy().into_owned()).unwrap();
    s.save().unwrap();
    let stamped = project_id(&old).expect("stamped");
    assert!(core_model::document::check_project_id(&stamped));
    s.close().unwrap();

    // A save while an edit is open skips the stamp; the next save stamps.
    let d = dir.path().join("d.vizdaw");
    let s = Session::new_empty().unwrap();
    s.begin_edit("Drag".into()).unwrap();
    s.save_as(d.to_string_lossy().into_owned()).unwrap();
    assert_eq!(project_id(&d), None);
    s.end_edit().unwrap();
    s.save().unwrap();
    assert!(project_id(&d).is_some_and(|i| core_model::document::check_project_id(&i)));
    s.close().unwrap();
}

/// Final review M6: a save that fails leaves no fresh project ID behind,
/// so an untouched document does not read Edited; the next save stamps.
#[test]
fn a_failed_save_stamps_no_project_id() {
    vizdaw_ffi::host::force_offline();
    let dir = tempfile::tempdir().unwrap();
    let blocker = dir.path().join("file");
    fs::write(&blocker, "x").unwrap();
    let s = Session::new_empty().unwrap();
    assert!(!s.snapshot().unwrap().dirty);
    let e = s
        .save_as(blocker.join("p.vizdaw").to_string_lossy().into_owned())
        .unwrap_err();
    assert!(matches!(e, VizError::Io { .. }), "{e:?}");
    assert!(!s.snapshot().unwrap().dirty, "still reads unedited");
    let a = dir.path().join("a.vizdaw");
    s.save_as(a.to_string_lossy().into_owned()).unwrap();
    assert!(project_id(&a).is_some_and(|i| core_model::document::check_project_id(&i)));
    assert!(!s.snapshot().unwrap().dirty);
    s.close().unwrap();
}

/// Release gate B1: the close and quit prompts read this flag.
#[test]
fn unsaved_changes_follow_edits_and_saves() {
    vizdaw_ffi::host::force_offline();
    let dir = tempfile::tempdir().unwrap();
    let s = Session::new_empty().unwrap();
    assert!(!s.has_unsaved_changes().unwrap(), "fresh untitled song");
    s.add_bus("Bus".into()).unwrap();
    assert!(s.has_unsaved_changes().unwrap(), "after an edit");
    let p = dir.path().join("u.vizdaw");
    s.save_as(p.to_string_lossy().into_owned()).unwrap();
    assert!(!s.has_unsaved_changes().unwrap(), "after a save");
    s.undo().unwrap();
    assert!(
        s.has_unsaved_changes().unwrap(),
        "after an undo past the save"
    );
    s.close().unwrap();
}

/// Next small fixes Task 6: Don't Save on a song that is not recording
/// changes nothing: the edits stay unsaved and no save is owed.
#[test]
fn cancel_save_after_pass_on_a_song_not_recording_changes_nothing() {
    vizdaw_ffi::host::force_offline();
    let s = Session::new_empty().unwrap();
    s.add_bus("Bus".into()).unwrap();
    s.cancel_save_after_pass().unwrap();
    assert!(!s.saves_after_pass().unwrap());
    assert!(
        s.has_unsaved_changes().unwrap(),
        "the edit is still unsaved"
    );
    assert!(s.snapshot().unwrap().dirty);
    s.close().unwrap();
}

/// Windows step 1, Review Focus 4: a media file at `Audio\take 1.wav`
/// under the package (a Windows path where `\` is the separator) is
/// written as `Audio/take 1.wav`, so the project opens on every system,
/// and the project reopens with the media found.
#[test]
fn a_windows_relative_path_is_saved_with_slashes() {
    use core_media::caf::{CafWriter, WriteMode};
    use core_model::command::{Command, MediaCmd, apply};
    use core_model::document::Document;
    vizdaw_ffi::host::force_offline();
    let dir = tempfile::tempdir().unwrap();
    let pkg = dir.path().join("P.vizdaw");
    let file = pkg.join(std::path::Path::new("Audio").join("take 1.wav"));
    let doc = Document::new();
    let f = doc.settings().format;
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    // The pool knows its files by their content: a CAF under this name.
    let mut w = CafWriter::create(&file, f.sample_rate, 2, f.depth, WriteMode::Normal).unwrap();
    w.write(&[0.25; 2000]).unwrap();
    w.finish().unwrap();
    let path = vizdaw_ffi::external::package_relative(&file, &pkg).unwrap();
    assert_eq!(path, "Audio/take 1.wav");
    let doc = apply(
        &doc,
        &Command::Media(MediaCmd::Add {
            path,
            sample_rate: f.sample_rate,
            channels: 2,
            length_frames: 1000,
            content_hash: None,
            name: None,
            origin: None,
        }),
    )
    .unwrap()
    .doc;
    core_model::file::save(&doc, &pkg).unwrap();

    // Saved by a session.
    let s = Session::open(pkg.to_string_lossy().into_owned()).unwrap();
    s.add_bus("Bus".into()).unwrap();
    s.save().unwrap();
    s.close().unwrap();
    let text = fs::read_to_string(pkg.join("project.json")).unwrap();
    assert!(text.contains("\"Audio/take 1.wav\""), "{text}");
    assert!(!text.contains("Audio\\"), "{text}");

    let s = Session::open(pkg.to_string_lossy().into_owned()).unwrap();
    let rows = s.media().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].path, "Audio/take 1.wav");
    assert_eq!(rows[0].offline, None, "the media is found");
    s.close().unwrap();
}
