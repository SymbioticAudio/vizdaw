//! Recovered Recordings at launch (slice 10r Task 2; Swift
//! `runLaunchRecovery`, `M/DocumentStore.swift:619-628`): the recordings of
//! untitled projects that were not closed are moved out of the temporary
//! folder by the core, and the user is told what was moved, where, and what
//! was not. The second button shows the new folder.

use std::io::Write as _;
use std::path::Path;

use gpui::{App, PromptLevel};
use vizdaw_app::AlertItem;
use vizdaw_app::alerts::error_message;
use vizdaw_app::document::RECOVERY_TITLE;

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
            match (&row.folder, window) {
                (Some(_), Some(window)) if !crate::control::channel_on(cx) => {
                    let ask = Ask::with_labels(
                        PromptLevel::Info,
                        RECOVERY_TITLE,
                        Some(&row.line),
                        &["OK", SHOW],
                    );
                    Some(crate::alerts::ask(window, ask, cx))
                }
                _ => {
                    post(&row.line, cx);
                    None
                }
            }
        });
        let Some(answer) = answer else { return };
        let answer = answer.await;
        cx.update(|cx| match (answer, &row.folder) {
            (Ok(1), Some(folder)) => crate::sheets::report::reveal(Path::new(folder), cx),
            (Ok(_), _) => {}
            // Its window closed first: the message shows again.
            (Err(_), _) => post(&row.line, cx),
        });
    })
    .detach();
}

/// `VizDAW: <line>` on stderr. Not `eprintln!`, which panics when stderr
/// is gone: the files are moved by now, and the user must still be told.
fn log(line: &str) {
    let _ = writeln!(std::io::stderr(), "VizDAW: {line}");
}

fn post(line: &str, cx: &mut App) {
    AppState::global(cx).update(cx, |s, cx| {
        // Never a call's or a job's answer under either channel.
        s.store.post_notice(AlertItem::new(RECOVERY_TITLE, line));
        cx.notify();
    });
}
