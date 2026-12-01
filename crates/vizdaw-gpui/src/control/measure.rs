//! `destination.measure_return` on the channel (slice 10i Task 2): the
//! core blocks for up to 10 s, so it runs off the UI thread
//! ([`crate::measure::spawn`]) and the pump answers when it lands, while
//! every other call keeps being answered.

use core_control::params::WindowRef;
use core_control::registry::ArgValue;
use core_control::{ControlError, ErrorCode};
use gpui::{App, Global};
use std::time::Duration;
use vizdaw_app::DocId;
use vizdaw_app::destination_commands::{MEASURE_EXTRA_MS, measure_failure, measure_target};
use vizdaw_ffi::control::{ControlResult, result_json};
use vizdaw_ffi::synth::MeasureRow;

use super::{CallSource, closed, doc_id, target};
use crate::app_state::AppState;

/// One Measure the channel waits for.
struct Measure {
    token: u64,
    doc: DocId,
    dest: u64,
    /// Set when the task ends: its row, or why not.
    outcome: Option<Result<MeasureRow, ControlError>>,
}

/// The Measures started and not answered yet.
#[derive(Default)]
struct Measures(Vec<Measure>);

impl Global for Measures {}

/// Starts Measure for call `token`: refusals answer at once; otherwise the
/// call's timeout is extended and the core measures in the background.
pub(super) fn start(
    calls: &impl CallSource,
    token: u64,
    args: &[(String, ArgValue)],
    window: Option<&WindowRef>,
    cx: &mut App,
) {
    let checked = target(window, cx).and_then(|entry| {
        let app = AppState::global(cx);
        let s = app.read(cx);
        let d = s.store.document(entry.doc).ok_or_else(closed)?;
        measure_target(args, d).map(|dest| (entry.doc, dest))
    });
    let (doc, dest) = match checked {
        Ok(found) => found,
        Err(e) => {
            calls.reply(token, Err(e));
            return;
        }
    };
    // The client left: nothing runs (`shouldRun`).
    if !calls.extend(token, Duration::from_millis(MEASURE_EXTRA_MS)) {
        return;
    }
    let started = crate::measure::spawn(doc, dest, cx, move |result, cx| {
        let outcome = match result {
            Ok(row) => Ok(row),
            Err(e) => Err(measure_failure(&e)),
        };
        if let Some(m) = cx
            .default_global::<Measures>()
            .0
            .iter_mut()
            .find(|m| m.token == token)
        {
            m.outcome = Some(outcome);
        }
    });
    if started {
        cx.default_global::<Measures>().0.push(Measure {
            token,
            doc,
            dest,
            outcome: None,
        });
    } else {
        calls.reply(token, Err(closed()));
    }
}

/// Answers each Measure that landed, once; one nobody waits for is dropped
/// (its step was applied already).
pub(super) fn check(calls: &impl CallSource, cx: &mut App) {
    if !cx.has_global::<Measures>() {
        return;
    }
    let all = std::mem::take(&mut cx.global_mut::<Measures>().0);
    let mut kept = Vec::new();
    for m in all {
        let Some(outcome) = m.outcome else {
            kept.push(Measure { outcome: None, ..m });
            continue;
        };
        if !calls.is_waiting(m.token) {
            continue;
        }
        let open = AppState::global(cx)
            .read(cx)
            .store
            .document(m.doc)
            .is_some();
        let answer = match outcome {
            _ if !open => Err(ControlError::new(
                ErrorCode::NoDocument,
                "the document closed",
            )),
            Ok(row) => Ok(result_json(&ControlResult::Measured {
                doc: doc_id(m.doc),
                dest: m.dest,
                return_latency_ms: row.return_latency_ms,
                onsets: row.onsets,
            })),
            Err(e) => Err(e),
        };
        calls.reply(m.token, answer);
    }
    kept.append(&mut cx.global_mut::<Measures>().0);
    cx.global_mut::<Measures>().0 = kept;
}

/// Measures still running or not yet answered.
pub(super) fn pending(cx: &App) -> usize {
    cx.try_global::<Measures>().map_or(0, |m| m.0.len())
}
