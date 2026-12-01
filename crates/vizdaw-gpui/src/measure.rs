//! Measure Return Latency off the UI thread (slice 10i Task 2; Swift
//! `M/MeasureJob.swift`): the core blocks for up to 10 s, so the call runs
//! on the background executor and its result lands on the main thread.
//!
//! Like Swift's per-document `measuring` (`M/SynthSheets.swift:167-187`),
//! each document records the Measures running on it, whoever started them
//! (a sheet or the channel). The destination sheets read the record to
//! show Measure off and "Measuring…", and every open sheet on the measured
//! destination hears the result when it lands.

use gpui::{AnyWeakEntity, App, Global};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use vizdaw_app::destination_commands::apply_measured;
use vizdaw_app::{DocId, DocSession};
use vizdaw_ffi::VizError;
use vizdaw_ffi::synth::MeasureRow;

use crate::app_state::AppState;

/// What an open sheet does when a Measure of its document lands: given the
/// destination and the result.
type Landed = Box<dyn FnMut(u64, &Result<MeasureRow, VizError>, &mut App)>;

/// The Measures running, per document, and the open sheets that hear them.
#[derive(Default)]
struct Running {
    /// (document, destination), one entry per Measure running.
    running: Vec<(DocId, u64)>,
    /// (document, the sheet's state, what it does when a Measure lands).
    sheets: Vec<(DocId, AnyWeakEntity, Landed)>,
}

impl Global for Running {}

/// True while a Measure runs on document `doc` (one per document, as in
/// Swift). Only reads.
pub fn running(doc: DocId, cx: &App) -> bool {
    cx.try_global::<Running>()
        .is_some_and(|r| r.running.iter().any(|(d, _)| *d == doc))
}

/// Calls `landed` each time a Measure of document `doc` lands, while
/// `sheet` is alive; after the step is applied and the record cleared.
pub fn on_landed(
    doc: DocId,
    sheet: AnyWeakEntity,
    landed: impl FnMut(u64, &Result<MeasureRow, VizError>, &mut App) + 'static,
    cx: &mut App,
) {
    let r = cx.default_global::<Running>();
    r.sheets.retain(|(_, s, _)| s.upgrade().is_some());
    r.sheets.push((doc, sheet, Box::new(landed)));
}

/// Clears one record of `dest` on `doc`, then tells `doc`'s live sheets.
fn landed(doc: DocId, dest: u64, result: &Result<MeasureRow, VizError>, cx: &mut App) {
    let mut sheets = {
        let r = cx.default_global::<Running>();
        if let Some(i) = r.running.iter().position(|e| *e == (doc, dest)) {
            r.running.remove(i);
        }
        std::mem::take(&mut r.sheets)
    };
    sheets.retain(|(_, s, _)| s.upgrade().is_some());
    for (d, _, f) in &mut sheets {
        if *d == doc {
            f(dest, result, cx);
        }
    }
    let r = cx.default_global::<Running>();
    sheets.append(&mut r.sheets);
    r.sheets = sheets;
}

/// Measures destination `dest` of document `doc` in the background; false,
/// and nothing runs, when `doc` is not open.
///
/// While it runs, `doc` records it ([`running`]). When the task ends, an
/// `Ok` row is applied to `doc` (if it is still open), the record cleared,
/// the open sheets told ([`on_landed`]) and the app state notified, then
/// `done` runs with the result. The step is applied here only. A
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
    cx.default_global::<Running>().running.push((doc, dest));
    // The open sheets show Measuring….
    app.update(cx, |_, cx| cx.notify());
    cx.spawn(async move |cx| {
        let (session, result) = task.await;
        cx.update(|cx| {
            drop::<Arc<dyn DocSession>>(session);
            let app = AppState::global(cx);
            if let Ok(row) = &result {
                app.update(cx, |s, _| {
                    if let Some(d) = s.store.document_mut(doc) {
                        apply_measured(d, row);
                    }
                });
            }
            landed(doc, dest, &result, cx);
            app.update(cx, |_, cx| cx.notify());
            done(result, cx);
        });
    })
    .detach();
    true
}
