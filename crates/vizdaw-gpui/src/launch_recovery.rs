//! Recovered Recordings at launch (slice 10r Task 2; Swift
//! `runLaunchRecovery`, `M/DocumentStore.swift:619-628`): the recordings of
//! untitled projects that were not closed are moved out of the temporary
//! folder by the core, and the user is told what was moved, where, and what
//! was not. The second button shows the new folder. A never-saved song with an
//! autosave is a song again, and the message offers to open it.

use std::io::Write as _;
use std::path::Path;

use gpui::{App, PromptLevel};
use vizdaw_app::AlertItem;
use vizdaw_app::alerts::error_message;
use vizdaw_app::document::{OPEN_RECOVERED, RECOVERED_SONG_TITLE, RECOVERY_LATER, RECOVERY_TITLE};
use vizdaw_ffi::rescue::RescuedRecordingsRow;

use crate::app_state::AppState;
use crate::settings_window::co_producer::SHOW;
use crate::sheet_host::Ask;

/// Asks the core once, off the UI thread (a copy across disks can be
/// large), so the launch never waits for it. A refusal is a line on stderr
/// and nothing else: the originals are where they were.
///
/// The message is a question on the front window; under the control
/// channel, with nothing moved or with no window it is a store alert, and
/// it becomes one when its window closes before the answer.
pub(crate) fn start(cx: &mut App) {
    let core = AppState::global(cx).read(cx).store.core();
    let asked = cx
        .background_executor()
        .spawn(async move { core.recover_untitled_recordings() });
    cx.spawn(async move |cx| {
        let row = match asked.await {
            Ok(Some(row)) => row,
            Ok(None) => return,
            Err(e) => return log(&error_message(&e)),
        };
        log(&row.line);
        let answer = cx.update(|cx| {
            let window = crate::alerts::front_window(cx);
            let buttons: &[&str] = if row.songs.is_empty() {
                &["OK", SHOW]
            } else {
                &[OPEN_RECOVERED, RECOVERY_LATER, SHOW]
            };
            match (place(&row), window) {
                (Some(_), Some(window)) if !crate::control::channel_on(cx) => {
                    let ask =
                        Ask::with_labels(PromptLevel::Info, title(&row), Some(&row.line), buttons);
                    Some(crate::alerts::ask(window, ask, cx))
                }
                _ => {
                    post(&row, cx);
                    None
                }
            }
        });
        let Some(answer) = answer else { return };
        let answer = answer.await;
        cx.update(|cx| {
            let show = if row.songs.is_empty() { 1 } else { 2 };
            match (answer, place(&row)) {
                (Ok(0), _) => {
                    for song in &row.songs {
                        crate::open_path(Path::new(song), cx);
                    }
                }
                (Ok(i), Some(place)) if i == show => {
                    crate::sheets::report::reveal(Path::new(place), cx);
                }
                (Ok(_), _) => {}
                // Its window closed first: the message shows again.
                (Err(_), _) => post(&row, cx),
            }
        });
    })
    .detach();
}

/// What Show in Finder (Files) shows: the first song, else the folder of
/// recordings.
fn place(row: &RescuedRecordingsRow) -> Option<&String> {
    row.songs.first().or(row.folder.as_ref())
}

fn title(row: &RescuedRecordingsRow) -> &'static str {
    if row.songs.is_empty() {
        RECOVERY_TITLE
    } else {
        RECOVERED_SONG_TITLE
    }
}

/// `VizDAW: <line>` on stderr. Not `eprintln!`, which panics when stderr
/// is gone: the files are moved by now, and the user must still be told.
fn log(line: &str) {
    let _ = writeln!(std::io::stderr(), "VizDAW: {line}");
}

fn post(row: &RescuedRecordingsRow, cx: &mut App) {
    AppState::global(cx).update(cx, |s, cx| {
        // Never a call's or a job's answer under either channel.
        s.store.post_notice(AlertItem::new(title(row), &row.line));
        cx.notify();
    });
}
