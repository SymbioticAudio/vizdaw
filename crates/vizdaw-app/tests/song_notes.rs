//! Window › Song Notes (slice 10j Task 2): Swift `T/SongNotesTests.swift`
//! ported by name with every assertion, plus the channel's no-parameter
//! rule and the per-platform opener command.

use std::sync::Arc;

use core_control::registry::ArgValue;
use core_control::{ControlError, ErrorCode};
use vizdaw_app::DocumentModel;
use vizdaw_app::commands::{self, Ran};
use vizdaw_app::media_pool::MEDIA_POOL_COMMANDS;
use vizdaw_app::song_notes::{
    self, COMMAND, FakeNotesOpener, TITLE, no_app, not_opened, open_command_for,
};
use vizdaw_app::testing::{FakeSession, media_fake};
use vizdaw_ffi::VizError;

const PATH: &str = "/tmp/Song.vizdaw/Notes.md";
const REFUSED: &str = "Notes.md is not a plain file, so Co-Producer leaves it alone.";

fn model() -> (Arc<FakeSession>, DocumentModel) {
    let f = Arc::new(media_fake());
    let m = DocumentModel::new(f.clone()).unwrap();
    (f, m)
}

fn refuse(f: &FakeSession) {
    f.set_notes_path(Err(VizError::Model {
        message: REFUSED.into(),
    }));
}

fn notes_calls(f: &FakeSession) -> usize {
    f.calls().iter().filter(|c| *c == "notes_path").count()
}

fn failure(r: Result<Ran, ControlError>) -> (ErrorCode, String) {
    let e = r.expect_err("a refusal");
    (e.code, e.message)
}

#[test]
fn opens_the_notes_file() {
    let (f, m) = model();
    let before = f.calls().len();
    let opener = FakeNotesOpener::new(true);
    let alert = song_notes::open(&m, &opener);
    assert_eq!(alert, None);
    assert_eq!(opener.opened(), [PATH]);
    assert_eq!(f.calls()[before..], ["notes_path"]);
}

#[test]
fn no_app_opened_it_says_where_it_is() {
    let (_, m) = model();
    let opener = FakeNotesOpener::new(false);
    let alert = song_notes::open(&m, &opener);
    assert_eq!(
        alert.as_deref(),
        Some("No app opened Notes.md. It is at /tmp/Song.vizdaw/Notes.md.")
    );
    assert_eq!(no_app(PATH), alert.unwrap());
}

#[test]
fn a_refused_notes_file_opens_nothing() {
    let (f, m) = model();
    refuse(&f);
    let opener = FakeNotesOpener::new(true);
    let alert = song_notes::open(&m, &opener);
    assert_eq!(
        alert.as_deref(),
        Some(
            "Song notes could not be opened: Notes.md is not a plain file, so Co-Producer leaves it alone."
        )
    );
    assert!(opener.opened().is_empty());
    // The sentence drops one closing full stop and no more.
    let e = VizError::Model {
        message: "Gone.".into(),
    };
    assert_eq!(not_opened(&e), "Song notes could not be opened: Gone.");
    assert_eq!(song_notes::sentence(&e), "Gone");
    let bare = VizError::Io {
        message: "No stop".into(),
    };
    assert_eq!(song_notes::sentence(&bare), "No stop");
}

#[test]
fn over_the_channel_it_opens_nothing() {
    let (f, mut m) = model();
    let before = f.calls().len();
    let r = commands::run(COMMAND, &[], &mut m).unwrap();
    assert_eq!(r.status.as_deref(), Some(PATH));
    assert_eq!(r.open_notes, None);
    assert!(!r.open_media_pool);
    assert_eq!(f.calls()[before..], ["notes_path"]);
    assert!(m.alert.is_none());
    // A refused file is the call's failure, with no alert.
    refuse(&f);
    assert_eq!(
        failure(commands::run(COMMAND, &[], &mut m)),
        (ErrorCode::Failed, REFUSED.into())
    );
    assert!(m.alert.is_none());
    // Busy stays busy.
    f.set_notes_path(Err(VizError::Busy {
        message: "Recording.".into(),
    }));
    assert_eq!(
        failure(commands::run(COMMAND, &[], &mut m)),
        (ErrorCode::Busy, "Recording.".into())
    );
    assert!(m.alert.is_none());
}

#[test]
fn window_song_notes_takes_no_parameters() {
    let (f, mut m) = model();
    let args = vec![("x".to_owned(), ArgValue::Int(1))];
    let (code, _) = failure(commands::run(COMMAND, &args, &mut m));
    assert_eq!(code, ErrorCode::InvalidParams);
    assert_eq!(notes_calls(&f), 0);
    let (code, _) = failure(song_notes::run(&args, &mut m));
    assert_eq!(code, ErrorCode::InvalidParams);
    assert_eq!(notes_calls(&f), 0);
}

#[test]
fn the_menu_reads_the_path_and_asks_the_ui_to_open_it() {
    let (f, mut m) = model();
    assert_eq!(TITLE, "Song Notes");
    assert!(MEDIA_POOL_COMMANDS.contains(&COMMAND));
    let r = commands::perform_from_menu(COMMAND, &mut m).unwrap();
    assert_eq!(r.open_notes.as_deref(), Some(PATH));
    assert!(!r.open_media_pool);
    assert!(m.alert.is_none());
    assert_eq!(notes_calls(&f), 1);
    // A refusal is the document's alert, and nothing to open.
    refuse(&f);
    let r = commands::perform_from_menu(COMMAND, &mut m).unwrap();
    assert_eq!(r.open_notes, None);
    let a = m.alert.take().expect("the alert");
    assert_eq!(a.title, "Song Notes");
    assert_eq!(
        a.message,
        "Song notes could not be opened: Notes.md is not a plain file, so Co-Producer leaves it alone."
    );
}

#[test]
fn the_live_opener_command_is_per_platform() {
    assert_eq!(
        open_command_for("/a/Notes.md", true),
        ("/usr/bin/open", vec!["/a/Notes.md".to_owned()])
    );
    assert_eq!(
        open_command_for("/a/Notes.md", false),
        ("xdg-open", vec!["/a/Notes.md".to_owned()])
    );
}
