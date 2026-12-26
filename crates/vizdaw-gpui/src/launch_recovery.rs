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
///
/// The files are moved by the time it shows, so it is kept in the
/// preferences until the question is answered: a crash or a quit with it
/// up leaves it for the next launch, unless what it names is gone by then.
pub(crate) fn start(cx: &mut App) {
    let state = AppState::global(cx).read(cx);
    let core = state.store.core();
    let kept = state.prefs.recovered();
    let had = kept.is_some();
    let asked = cx.background_executor().spawn(async move {
        let new = core.recover_untitled_recordings().unwrap_or_else(|e| {
            log(&error_message(&e));
            None
        });
        if let Some(new) = &new {
            log(&new.line);
        }
        join(kept.and_then(still_there), new)
    });
    cx.spawn(async move |cx| {
        let Some(row) = asked.await else {
            if had {
                cx.update(|cx| keep(None, cx));
            }
            return;
        };
        let answer = cx.update(|cx| {
            // Nobody answers under the channel: told once, not kept.
            if !crate::control::channel_on(cx) {
                keep(place(&row).map(|_| &row), cx);
            }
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
            if answer.is_ok() {
                keep(None, cx);
            }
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

/// `row` without the songs that went since; `None` when nothing it names
/// is there any more.
fn still_there(mut row: RescuedRecordingsRow) -> Option<RescuedRecordingsRow> {
    row.songs.retain(|s| Path::new(s).exists());
    row.folder = row.folder.filter(|f| Path::new(f).exists());
    place(&row).is_some().then_some(row)
}

/// The message kept from an earlier launch and this one's, as one.
fn join(
    kept: Option<RescuedRecordingsRow>,
    new: Option<RescuedRecordingsRow>,
) -> Option<RescuedRecordingsRow> {
    match (kept, new) {
        (Some(mut row), Some(new)) => {
            row.line = format!("{} {}", row.line, new.line);
            row.folder = row.folder.or(new.folder);
            row.songs.extend(new.songs);
            Some(row)
        }
        (kept, new) => kept.or(new),
    }
}

/// OK on an alert: when it was the kept message (its window closed, or none
/// was open), that is its answer.
pub(crate) fn alert_answered(item: &AlertItem, cx: &mut App) {
    let kept = AppState::global(cx).read(cx).prefs.recovered();
    if kept.is_some_and(|r| r.line == item.message) {
        keep(None, cx);
    }
}

/// Keeps `row` for the next launch, or forgets it. A refusal is a line on
/// stderr: the message still shows now.
fn keep(row: Option<&RescuedRecordingsRow>, cx: &mut App) {
    let kept = AppState::global(cx).update(cx, |s, _| s.prefs.set_recovered(row));
    if let Err(e) = kept {
        log(&e);
    }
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
