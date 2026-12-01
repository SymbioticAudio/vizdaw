//! Window › Song Notes in GPUI (slice 10j Task 2): the menu reads the notes
//! path on the UI thread ([`vizdaw_app::song_notes::from_menu`]); the
//! launch itself runs off it, and an app that did not take the file is the
//! window's alert.

use std::sync::Arc;

use gpui::{App, Global};
use vizdaw_app::DocId;
use vizdaw_app::alerts::AlertItem;
use vizdaw_app::song_notes::{LiveNotesOpener, NotesOpener, TITLE, no_app};

use crate::AppState;

/// What opens the notes file: [`LiveNotesOpener`] at launch; tests set a
/// fake.
pub struct NotesOpenerGlobal(pub Arc<dyn NotesOpener>);

impl Global for NotesOpenerGlobal {}

/// Sets the live opener, unless one is already set.
pub(crate) fn install(cx: &mut App) {
    if !cx.has_global::<NotesOpenerGlobal>() {
        cx.set_global(NotesOpenerGlobal(Arc::new(LiveNotesOpener)));
    }
}

/// Opens `path` for `doc` off the UI thread. When no app took the file,
/// the alert "Song Notes" says where it is, in `doc`'s window.
pub fn launch(doc: DocId, path: String, cx: &mut App) {
    let opener = cx.global::<NotesOpenerGlobal>().0.clone();
    let asked = path.clone();
    let task = cx
        .background_executor()
        .spawn(async move { opener.open(&asked) });
    cx.spawn(async move |cx| {
        if task.await {
            return;
        }
        cx.update(|cx| {
            AppState::global(cx).update(cx, |s, cx| {
                s.store
                    .post_document_alert(doc, AlertItem::new(TITLE, no_app(&path)));
                cx.notify();
            });
        });
    })
    .detach();
}
