//! Window › Song Notes (slice 10j Task 2; Swift `M/SongNotes.swift`, plan
//! 8b Ruling 4): the song's `Notes.md`, made when absent, opened in the
//! composer's own editor. The menu asks the UI to open it (off the UI
//! thread, [`LiveNotesOpener`]); over the channel the command only answers
//! the path, and a programmatic call launches nothing.

use std::sync::Mutex;

use core_control::ControlError;
use core_control::registry::ArgValue;
use vizdaw_ffi::VizError;

use crate::alerts::{AlertItem, error_message};
use crate::commands::{Ran, check_names, from_viz, ran};
use crate::document::DocumentModel;

/// The command (`S/AppCommands.swift:168`).
pub const COMMAND: &str = "window.song_notes";
/// The alert's title (`M/SongNotes.swift:26`).
pub const TITLE: &str = "Song Notes";

/// The alert text when the notes path cannot be had
/// (`M/SongNotes.swift:18`).
pub fn not_opened(e: &VizError) -> String {
    format!("Song notes could not be opened: {}.", sentence(e))
}

/// The alert text when no app took the file (`M/SongNotes.swift:20`).
pub fn no_app(path: &str) -> String {
    format!("No app opened Notes.md. It is at {path}.")
}

/// The session's words without their closing full stop, to end a sentence
/// of ours (`M/SongNotes.swift:42-45`).
pub fn sentence(e: &VizError) -> String {
    let text = error_message(e);
    text.strip_suffix('.').map(str::to_owned).unwrap_or(text)
}

/// Whatever opens a file in the composer's own editor.
pub trait NotesOpener: Send + Sync {
    /// Opens `path`; whether an app took it.
    fn open(&self, path: &str) -> bool;
}

/// The command that opens `path` on macOS (`mac`) or Linux:
/// `/usr/bin/open` there, `xdg-open` on Linux (Ruling 7).
pub fn open_command_for(path: &str, mac: bool) -> (&'static str, Vec<String>) {
    let program = if mac { "/usr/bin/open" } else { "xdg-open" };
    (program, vec![path.to_owned()])
}

/// Opens the file with the system's own command; true when it exited 0
/// (on Windows: when the shell found an app for the file and started it).
/// It blocks until the command ends, so call it off the UI thread.
pub struct LiveNotesOpener;

impl NotesOpener for LiveNotesOpener {
    /// The shell opens a file with the app the user chose for it; a
    /// missing file or a kind no app opens is false.
    #[cfg(windows)]
    fn open(&self, path: &str) -> bool {
        platform_windows::open::open_with_default(std::path::Path::new(path)).is_ok()
    }

    #[cfg(not(windows))]
    fn open(&self, path: &str) -> bool {
        let (program, args) = open_command_for(path, cfg!(target_os = "macos"));
        std::process::Command::new(program)
            .args(args)
            .status()
            .is_ok_and(|s| s.success())
    }
}

/// An opener that records the paths it was asked for and answers a
/// scripted bool (for tests).
pub struct FakeNotesOpener {
    answer: Mutex<bool>,
    opened: Mutex<Vec<String>>,
}

impl FakeNotesOpener {
    pub fn new(answer: bool) -> Self {
        FakeNotesOpener {
            answer: Mutex::new(answer),
            opened: Mutex::new(Vec::new()),
        }
    }

    /// What it answers from now on.
    pub fn set_answer(&self, answer: bool) {
        *self.answer.lock().unwrap() = answer;
    }

    /// Every path it was asked to open, in order.
    pub fn opened(&self) -> Vec<String> {
        self.opened.lock().unwrap().clone()
    }
}

impl NotesOpener for FakeNotesOpener {
    fn open(&self, path: &str) -> bool {
        self.opened.lock().unwrap().push(path.to_owned());
        *self.answer.lock().unwrap()
    }
}

/// Makes the notes file if needed and opens it with `opener`; the alert
/// text when it cannot (`M/SongNotes.swift:13-22`).
pub fn open(doc: &DocumentModel, opener: &dyn NotesOpener) -> Option<String> {
    let path = match doc.session().notes_path() {
        Ok(p) => p,
        Err(e) => return Some(not_opened(&e)),
    };
    if opener.open(&path) {
        None
    } else {
        Some(no_app(&path))
    }
}

/// The menu item: the path is read here, on the UI thread (one small file
/// operation, as Swift did), and the UI opens it off the thread. A failure
/// is the document's alert, and nothing to open.
pub fn from_menu(doc: &mut DocumentModel) -> Result<Ran, ControlError> {
    match doc.session().notes_path() {
        Ok(path) => Ok(Ran {
            open_notes: Some(path),
            did_turn_off: false,
            ..ran(doc)
        }),
        Err(e) => {
            doc.alert = Some(AlertItem::new(TITLE, not_opened(&e)));
            Ok(ran(doc))
        }
    }
}

/// The channel's `window.song_notes`: the path, made if needed, as the
/// status; nothing is opened and no alert shows
/// (`M/SongNotes.swift:31-38`, `M/CoProducerCommands.swift:511-514`).
pub fn run(args: &[(String, ArgValue)], doc: &mut DocumentModel) -> Result<Ran, ControlError> {
    check_names(COMMAND, args)?;
    let path = doc.session().notes_path().map_err(|e| from_viz(&e))?;
    Ok(Ran {
        status: Some(path),
        ..ran(doc)
    })
}
