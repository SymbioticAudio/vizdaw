//! Measure Return Latency off the UI thread (slice 10i Task 2; Swift
//! `M/MeasureJob.swift`): the core blocks for up to 10 s, so the call runs
//! on the background executor and its result lands on the main thread.

use gpui::App;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use vizdaw_app::destination_commands::apply_measured;
use vizdaw_app::{DocId, DocSession};
use vizdaw_ffi::VizError;
use vizdaw_ffi::synth::MeasureRow;

use crate::app_state::AppState;

/// Measures destination `dest` of document `doc` in the background; false,
/// and nothing runs, when `doc` is not open.
///
/// When the task ends, an `Ok` row is applied to `doc` (if it is still
/// open) and the app state notified, then `done` runs with the result. A
/// panic in the task is `VizError::Internal` "the measurement stopped".
/// The session `Arc` goes with the task and is dropped inside the update
/// that follows (`M/MeasureJob.swift:30-34,41-50`).
pub fn spawn(
    doc: DocId,
    dest: u64,
    cx: &mut App,
    done: impl FnOnce(Result<MeasureRow, VizError>, &mut App) + 'static,
) -> bool {
    let app = AppState::global(cx);
    let Some(session) = app
        .read(cx)
        .store
        .document(doc)
        .map(|d| Arc::clone(d.session()))
    else {
        return false;
    };
    let task = cx.background_executor().spawn(async move {
        let result = catch_unwind(AssertUnwindSafe(|| session.measure_return(dest)))
            .unwrap_or_else(|_| {
                Err(VizError::Internal {
                    message: "the measurement stopped".into(),
                })
            });
        (session, result)
    });
    cx.spawn(async move |cx| {
        let (session, result) = task.await;
        cx.update(|cx| {
            drop::<Arc<dyn DocSession>>(session);
            if let Ok(row) = &result {
                let app = AppState::global(cx);
                app.update(cx, |s, cx| {
                    if let Some(d) = s.store.document_mut(doc) {
                        apply_measured(d, row);
                    }
                    cx.notify();
                });
            }
            done(result, cx);
        });
    })
    .detach();
    true
}
