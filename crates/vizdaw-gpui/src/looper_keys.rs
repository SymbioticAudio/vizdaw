//! The looper's commands from the computer's keyboard and from a learned
//! MIDI control. A press counts from the moment of its key event
//! ([`crate::press_time`]) or its MIDI message, not from when the app gets
//! to it, and a held key presses once.

use gpui::App;
use vizdaw_app::{DocId, looper};

use crate::app_state::AppState;
use crate::press_time;

/// Runs looper command `id` on `doc` for the key that is going down, or
/// for a button of the transport bar.
pub(crate) fn down(id: &str, doc: DocId, cx: &mut App) {
    if let Some(pressed) = press_time::down(cx) {
        run(id, doc, Some(pressed), cx);
    }
}

/// Runs looper command `id` on `doc`, pressed at `host_time_ns` (none:
/// now); a refusal is the document's status line.
pub(crate) fn run(id: &str, doc: DocId, host_time_ns: Option<u64>, cx: &mut App) {
    AppState::global(cx).update(cx, |s, cx| {
        cx.notify();
        s.store.with_document(doc, |d, _| {
            let _ = looper::run_key(id, host_time_ns, d);
        });
    });
}
