//! The File commands over the control channel (Swift `ControlCommands`
//! file half, `InterchangeCommands.run`, `BounceCommands`): nothing here
//! opens a panel, a sheet or a prompt.
//!
//! A command that starts a job answers when the job ends: the pump keeps
//! a [`PendingJob`] per call, polls `session.job` itself (a job the
//! channel started is not in the document's job list, as in Swift) and
//! replies exactly once — done, failed, cancelled, the document gone, or
//! [`JOB_WAIT_MS`] passed (the server's app timeout is extended to
//! 600 s + 5 s first). A file read or a dry run runs off the UI thread
//! on the background executor ([`PendingCall`]); its answer lands on the
//! main thread by its generation, and the pump replies with it (or
//! starts the job it leads to). A project a command made shows its
//! window only once its job succeeded, and the reply names that window;
//! a failed or cancelled one closes again while untouched.

use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::{Duration, Instant};

use core_control::registry::ArgValue;
use core_control::request::{CrashAnswer, RecoveryAnswers};
use core_control::{ControlError, ErrorCode};
use gpui::{App, Global};
use serde_json::Value;
use vizdaw_app::interchange_commands::{
    self as ic, DawprojectNext, DawprojectRead, FileCheck, InterchangeRequest, MidiIntoNewProject,
};
use vizdaw_app::jobs::{self, FileJob, JOB_WAIT_MS};
use vizdaw_app::mixer::commands::thrown;
use vizdaw_app::{DocId, DocSession, JobAnswer, bounce_commands, formats};
use vizdaw_ffi::control::{ControlResult, result_json};
use vizdaw_ffi::{
    AafImportRequestRow, AafInfoRow, DawprojectInfoRow, JobKindRow, MidiFileInfoRow, ReportRow,
    StemsImportRequestRow, StemsInfoRow, VizError,
};

use super::co_producer::{self, AlertMark};
use super::{CallSource, Handled, SourceTag, closed, doc_id, number, ran_json};
use crate::app_state::{AppState, WindowEntry};
use crate::shell::DocumentWindow;

/// How long past [`JOB_WAIT_MS`] the server waits for a job's reply, so
/// the app's own expiry answer is the one the client gets.
const EXTRA_MS: u64 = 5_000;

/// The document File commands this module runs (`command.run` with a
/// target document).
pub const DOC_IDS: [&str; 15] = [
    "media.import",
    "media.convert",
    "media.relink",
    "file.project_settings",
    bounce_commands::ID,
    ic::IMPORT_MIDI,
    ic::EXPORT_MIDI,
    ic::EXPORT_CLIP,
    ic::EXPORT_FOR_DAW,
    ic::IMPORT_DAWPROJECT,
    ic::EXPORT_DAWPROJECT,
    ic::IMPORT_AAF,
    ic::IMPORT_STEMS,
    ic::EXPORT_AAF,
    ic::REPORT,
];

/// The File commands that need no document: the new projects, the demos
/// and the opens.
pub const APP_IDS: [&str; 6] = [
    "file.new",
    "file.create_demo",
    "file.create_demo_audio",
    "file.open",
    "file.open_copy",
    "app.new_demo",
];

/// A job a call waits for.
struct PendingJob {
    token: u64,
    /// The channel the call came on: only its pump answers it.
    tag: SourceTag,
    /// The server of that channel ([`CallSource::epoch`]).
    epoch: u64,
    command: String,
    doc: DocId,
    job: u64,
    deadline: Instant,
    /// The alerts showing when it started: for a Co-Producer call, a new
    /// one is the job's failure, and is taken (Swift `whenJobEnds`,
    /// `coProducer: true`).
    alerts_before: AlertMark,
}

/// What a background call read.
enum ReadOut {
    Report(Result<ReportRow, VizError>),
    Midi(Result<MidiFileInfoRow, VizError>),
    Dawproject(Result<DawprojectInfoRow, VizError>),
    Aaf(Result<AafInfoRow, VizError>),
    Stems(Result<StemsInfoRow, VizError>),
    /// `plugins.default_eq`'s catalogue read.
    Eqs(vizdaw_app::plugin_prefs::EqRead),
    /// `plugins.install_multiq`'s copy.
    Installed(Result<String, VizError>),
    /// `plugins.show_presets_folder`'s folder.
    Folder(Result<String, VizError>),
    /// A preset command's files.
    Preset(Box<vizdaw_ffi::PresetDone>),
}

/// What a background call's answer leads to.
enum Then {
    /// A dry run of `doc`: its report answers.
    Check { command: String, doc: DocId },
    /// `file.import_midi` with `new_project`.
    Midi(MidiIntoNewProject),
    /// `file.import_dawproject`.
    Dawproject(DawprojectRead),
    /// `file.import_aaf` with `new_project`.
    Aaf(AafImportRequestRow),
    /// `file.import_stems`.
    Stems(StemsImportRequestRow),
    /// A preset command on `doc`.
    Preset { id: String, doc: DocId },
    /// A `plugins.*` command whose slow work ran.
    Plugins {
        id: String,
        args: Vec<(String, ArgValue)>,
    },
}

/// A call whose answer is read off the UI thread.
struct PendingCall {
    generation: u64,
    /// The channel the call came on, once the pump took it.
    tag: SourceTag,
    /// The server of that channel ([`CallSource::epoch`]).
    epoch: u64,
    /// Set by the pump (a call made outside the pump has none and is
    /// dropped).
    token: Option<u64>,
    deadline: Option<Instant>,
    then: Then,
    /// The read, once it landed: `None` inside when its work panicked.
    landed: Option<Option<ReadOut>>,
}

/// The jobs and background calls the pump checks every tick.
#[derive(Default)]
struct Deferred {
    jobs: Vec<PendingJob>,
    calls: Vec<PendingCall>,
    next_generation: u64,
}

impl Global for Deferred {}

/// Drops every job and background call channel `tag` waits for (its
/// server stopped: Swift `deferred.removeAll { $0.server === c }`).
pub(super) fn forget(tag: SourceTag, cx: &mut App) {
    if !cx.has_global::<Deferred>() {
        return;
    }
    let d = cx.global_mut::<Deferred>();
    d.jobs.retain(|j| j.tag != tag);
    d.calls.retain(|c| c.token.is_none() || c.tag != tag);
}

/// Pending replies of either kind (the pump's `Tick::deferred`).
pub(super) fn deferred_count(cx: &App) -> usize {
    cx.try_global::<Deferred>()
        .map_or(0, |d| d.jobs.len() + d.calls.len())
}

/// Takes what [`run`] or [`run_app`] answered later: a job joins the
/// list (its call may now wait 600 s + 5 s); a background call learns
/// its token.
pub(super) fn defer(calls: &impl CallSource, token: u64, handled: &Handled, cx: &mut App) {
    let now = cx.background_executor().now();
    let deadline = now + Duration::from_millis(JOB_WAIT_MS);
    match handled {
        Handled::Job { command, doc, job } => {
            calls.extend(token, Duration::from_millis(JOB_WAIT_MS + EXTRA_MS));
            let alerts_before = AlertMark::now(*doc, cx);
            cx.default_global::<Deferred>().jobs.push(PendingJob {
                token,
                tag: calls.tag(),
                epoch: calls.epoch(),
                command: command.clone(),
                doc: *doc,
                job: *job,
                deadline,
                alerts_before,
            });
        }
        Handled::Later(generation) => {
            calls.extend(token, Duration::from_millis(JOB_WAIT_MS + EXTRA_MS));
            if let Some(c) = cx
                .default_global::<Deferred>()
                .calls
                .iter_mut()
                .find(|c| c.generation == *generation)
            {
                c.token = Some(token);
                c.tag = calls.tag();
                c.epoch = calls.epoch();
                c.deadline = Some(deadline);
            }
        }
        Handled::Reply(_) | Handled::Quit => {}
    }
}

/// Answers every background call that landed or expired, then every job
/// that ended or expired: each exactly once, and dropped then.
pub(super) fn check(calls: &impl CallSource, cx: &mut App) {
    if !cx.has_global::<Deferred>() {
        return;
    }
    check_calls(calls, cx);
    check_jobs(calls, cx);
}

fn check_calls(calls: &impl CallSource, cx: &mut App) {
    let now = cx.background_executor().now();
    let tag = calls.tag();
    // Calls of this channel are handled here, and so are those not taken yet
    // (dropped below, unanswered); the other channel's calls are kept for it.
    let (pending, mut kept): (Vec<_>, Vec<_>) =
        std::mem::take(&mut cx.global_mut::<Deferred>().calls)
            .into_iter()
            .partition(|c| c.token.is_none() || c.tag == tag);
    let epoch = calls.epoch();
    for c in pending {
        let Some(token) = c.token else { continue };
        // An earlier server's call is dropped unanswered.
        if c.epoch != epoch {
            continue;
        }
        if !calls.is_waiting(token) {
            continue;
        }
        match c.landed {
            Some(out) => {
                let handled = match out {
                    Some(out) => finish(c.then, out, cx),
                    None => Handled::Reply(Err(ControlError::new(
                        ErrorCode::Failed,
                        "the call failed while it ran",
                    ))),
                };
                match handled {
                    Handled::Reply(r) => {
                        calls.reply(token, r);
                    }
                    other => defer(calls, token, &other, cx),
                }
            }
            None if c.deadline.is_some_and(|d| now >= d) => {
                calls.reply(
                    token,
                    Err(ControlError::new(
                        ErrorCode::Timeout,
                        "the call did not end in time",
                    )),
                );
            }
            None => kept.push(c),
        }
    }
    // A call deferred while answering (none yet) is kept too.
    let d = cx.global_mut::<Deferred>();
    kept.append(&mut d.calls);
    d.calls = kept;
}

fn check_jobs(calls: &impl CallSource, cx: &mut App) {
    let now = cx.background_executor().now();
    let tag = calls.tag();
    let (pending, mut kept): (Vec<_>, Vec<_>) =
        std::mem::take(&mut cx.global_mut::<Deferred>().jobs)
            .into_iter()
            .partition(|j| j.tag == tag);
    let epoch = calls.epoch();
    for j in pending {
        // An earlier server's job is dropped unanswered.
        if j.epoch != epoch || !calls.is_waiting(j.token) {
            continue;
        }
        let expired = now >= j.deadline;
        let step = job_step(&j, expired, cx);
        if step.is_some() {
            // An outward job Co-Producer ran: the files it wrote go in
            // the request's entry (Swift calls it for every job).
            co_producer::job_ended(j.doc, j.job, cx);
        }
        match step {
            Some(r) => {
                calls.reply(j.token, r);
            }
            None => kept.push(j),
        }
    }
    let d = cx.global_mut::<Deferred>();
    kept.append(&mut d.jobs);
    d.jobs = kept;
}

/// Job `j`'s reply now, or `None` while it runs (Swift
/// `ControlChannel.whenJobEnds`).
fn job_step(j: &PendingJob, expired: bool, cx: &mut App) -> Option<Result<Value, ControlError>> {
    let app = AppState::global(cx);
    let doc = j.doc;
    let read = {
        let s = app.read(cx);
        let Some(d) = s.store.document(doc) else {
            return Some(Err(ControlError::new(
                ErrorCode::NoDocument,
                "the document closed",
            )));
        };
        d.session().job(j.job).map(|row| {
            let answer = d.job_answer(&row);
            (row, answer)
        })
    };
    let (row, answer) = match read {
        Ok(r) => r,
        // Busy: read again next tick.
        Err(VizError::Busy { .. }) if !expired => return None,
        Err(VizError::Busy { .. }) => {
            return Some(Err(ControlError::new(
                ErrorCode::Timeout,
                still_running(j.job),
            )));
        }
        Err(_) => {
            return Some(Err(ControlError::new(
                ErrorCode::Failed,
                "the job is unknown",
            )));
        }
    };
    match answer {
        JobAnswer::Wait if expired => Some(Err(ControlError::new(
            ErrorCode::Timeout,
            jobs::expired_message(&row),
        ))),
        JobAnswer::Wait => None,
        JobAnswer::Ok(status) => {
            app.update(cx, |s, cx| {
                s.store.with_document(doc, |d, _| d.refresh_after_job());
                cx.notify();
            });
            // A Co-Producer job's new alert is its failure, and is taken,
            // so no sheet opens for it (Ruling P8).
            if j.tag == SourceTag::CoProducer
                && let Some(a) = j.alerts_before.take_new(doc, cx)
            {
                return Some(Err(co_producer::alert_failure(&a)));
            }
            if !interchange(row.kind) {
                let window = window_number(doc, cx);
                let undo = undo_label(doc, cx);
                return Some(Ok(ran_value(&j.command, doc, window, undo, status)));
            }
            // A project the command made shows its window now, and the
            // reply names it; a window that fails to open is the call's
            // failure (the project closed with it).
            let made = app.read(cx).store.made_project(doc);
            let shown = if made {
                show(doc, cx).map(|_| ())
            } else {
                Ok(())
            };
            app.update(cx, |s, _| s.store.job_ended(doc, false, |_, _| {}));
            if let Err(e) = shown {
                return Some(Err(e));
            }
            let window = window_number(doc, cx);
            let undo = undo_label(doc, cx);
            Some(Ok(result_json(&ControlResult::Interchange {
                command: j.command.clone(),
                doc: doc_id(doc),
                window,
                undo_label: undo,
                report: row.report.clone(),
                written: row.written.clone(),
            })))
        }
        JobAnswer::Failed(message) => {
            // A failed import may still have changed nothing; a refresh
            // is harmless.
            // A Co-Producer job's alert is taken too: its failure is the
            // job's own message (Ruling P8).
            if j.tag == SourceTag::CoProducer {
                let _ = j.alerts_before.take_new(doc, cx);
            }
            let mut gone = None;
            app.update(cx, |s, cx| {
                s.store.with_document(doc, |d, _| d.refresh_after_job());
                s.store.job_ended(doc, true, |store, id| {
                    store.close(id);
                    gone = Some(id);
                });
                cx.notify();
            });
            if let Some(id) = gone {
                close_windows(id, cx);
            }
            Some(Err(ControlError::new(ErrorCode::Failed, message)))
        }
    }
}

/// The expiry text for a job whose row could not be read (Busy).
fn still_running(job: u64) -> String {
    format!(
        "job {job} is still running after {} minutes; it was not cancelled",
        JOB_WAIT_MS / 60_000
    )
}

/// Whether a job of `kind` answers as `interchange` (Swift's list).
fn interchange(kind: JobKindRow) -> bool {
    use JobKindRow as K;
    matches!(
        kind,
        K::ImportMidi
            | K::ExportMidi
            | K::ExportProject
            | K::ExportDawproject
            | K::ImportProject
            | K::MergeDawproject
            | K::ExportAaf
            | K::ImportAaf
            | K::ImportStems
    )
}

fn window_number(doc: DocId, cx: &App) -> Option<i64> {
    AppState::global(cx)
        .read(cx)
        .window_of(doc)
        .map(|w| number(w.handle))
}

fn undo_label(doc: DocId, cx: &App) -> Option<String> {
    AppState::global(cx)
        .read(cx)
        .store
        .document(doc)
        .and_then(|d| d.snapshot().undo_label.clone())
}

fn ran_value(
    command: &str,
    doc: DocId,
    window: Option<i64>,
    undo: Option<String>,
    status: Option<String>,
) -> Value {
    serde_json::json!({
        "command": command, "doc": doc_id(doc), "window": window,
        "undo": undo, "status": status,
    })
}

/// Closes `doc`'s windows (if it has any: a project the channel made has
/// none until its job succeeds) and forgets it.
pub(crate) fn close_windows(doc: DocId, cx: &mut App) {
    let app = AppState::global(cx);
    let handles: Vec<_> = app
        .read(cx)
        .windows()
        .iter()
        // Its plug-in windows close with it (before its session drops).
        .filter(|w| w.doc == doc && w.kind.is_document_window())
        .map(|w| w.handle)
        .collect();
    for h in handles {
        h.update(cx, |_, window, _| window.remove_window()).ok();
    }
    app.update(cx, |s, cx| {
        s.close_document(doc);
        cx.notify();
    });
}

// ---------------------------------------------------------------------
// The commands

/// Runs document File command `id` (one of [`DOC_IDS`]) on `entry`'s
/// document.
pub(super) fn run(
    id: &str,
    args: &[(String, ArgValue)],
    entry: &WindowEntry,
    cx: &mut App,
) -> Handled {
    match request(id, args, entry.doc, cx) {
        Ok(Ask::Job(job)) => start(id, entry.doc, &job, cx),
        Ok(Ask::Report) => Handled::Reply(report(id, entry.doc, cx)),
        Ok(Ask::Later(work, then)) => later(work, then, cx),
        Err(e) => Handled::Reply(Err(e)),
    }
}

/// Runs document File command `id` for a key (`ui.key`), where no caller
/// waits for a later reply: a command that would start a job or a
/// background read is refused before anything starts (it answers when it
/// ends: run it with `command.run`); one answered now (a dialog asked for,
/// the report) answers.
pub(super) fn run_now(
    id: &str,
    args: &[(String, ArgValue)],
    entry: &WindowEntry,
    cx: &mut App,
) -> Result<Value, ControlError> {
    match request(id, args, entry.doc, cx)? {
        Ask::Report => report(id, entry.doc, cx),
        Ask::Job(_) | Ask::Later(..) => Err(ControlError::new(
            ErrorCode::Unavailable,
            format!("{id} answers when it ends: run it with command.run"),
        )),
    }
}

/// What a document File command asks for once its arguments are read.
enum Ask {
    Job(FileJob),
    Report,
    Later(Box<dyn FnOnce() -> ReadOut + Send>, Then),
}

fn request(
    id: &str,
    args: &[(String, ArgValue)],
    doc: DocId,
    cx: &mut App,
) -> Result<Ask, ControlError> {
    let app = AppState::global(cx);
    let default = app.read(cx).store.default_format();
    let core = app.read(cx).store.core();
    app.update(cx, |s, _| {
        let d = s.store.document_mut(doc).ok_or_else(closed)?;
        // A result's `status` is this command's own.
        d.set_status(None);
        let d = s.store.document(doc).ok_or_else(closed)?;
        let session: Arc<dyn DocSession> = d.session().clone();
        Ok(match id {
            "media.import" => Ask::Job(jobs::media_import_request(args)?),
            "media.convert" => Ask::Job(jobs::convert_request(args)?),
            "media.relink" => Ask::Job(jobs::relink_request(args, d)?),
            "file.project_settings" => {
                let base = session.project_info().map_or(default, |i| i.format);
                Ask::Job(FileJob::Format(formats::project_settings_format(
                    args, base,
                )?))
            }
            bounce_commands::ID => Ask::Job(bounce_commands::job(args, d)?),
            _ => match ic::request(id, args, d)? {
                InterchangeRequest::Report => Ask::Report,
                InterchangeRequest::Job(job) => Ask::Job(job),
                InterchangeRequest::Check(check) => Ask::Later(
                    Box::new(move || ReadOut::Report(check_run(&check, session.as_ref()))),
                    Then::Check {
                        command: id.to_owned(),
                        doc,
                    },
                ),
                InterchangeRequest::MidiIntoNewProject(m) => {
                    let path = m.request.path.clone();
                    Ask::Later(
                        Box::new(move || ReadOut::Midi(session.midi_file_info(path))),
                        Then::Midi(m),
                    )
                }
                InterchangeRequest::ReadDawproject(read) => {
                    let path = read.path.clone();
                    Ask::Later(
                        Box::new(move || ReadOut::Dawproject(core.dawproject_info(&path))),
                        Then::Dawproject(read),
                    )
                }
                InterchangeRequest::AafIntoNewProject(req) => {
                    let path = req.path.clone();
                    Ask::Later(
                        Box::new(move || ReadOut::Aaf(core.aaf_info(&path))),
                        Then::Aaf(req),
                    )
                }
                InterchangeRequest::StemsIntoNewProject(req) => {
                    let path = req.path.clone();
                    Ask::Later(
                        Box::new(move || ReadOut::Stems(core.stems_info(&path))),
                        Then::Stems(req),
                    )
                }
            },
        })
    })
}

fn check_run(check: &FileCheck, s: &dyn DocSession) -> Result<ReportRow, VizError> {
    check.run(s)
}

/// Starts `job` on `doc`: the reply waits for its end; a refusal is the
/// call's failure.
fn start(command: &str, doc: DocId, job: &FileJob, cx: &mut App) -> Handled {
    let app = AppState::global(cx);
    let started = {
        let s = app.read(cx);
        let Some(d) = s.store.document(doc) else {
            return Handled::Reply(Err(closed()));
        };
        job.start(d.session().as_ref())
    };
    match started {
        Ok(id) => Handled::Job {
            command: command.to_owned(),
            doc,
            job: id,
        },
        Err(e) => Handled::Reply(Err(thrown(&e, job.refusal_title()))),
    }
}

/// `file.interchange_report`: the session's last report, read once;
/// never a sheet.
fn report(command: &str, doc: DocId, cx: &App) -> Result<Value, ControlError> {
    let s = AppState::global(cx);
    let s = s.read(cx);
    let d = s.store.document(doc).ok_or_else(closed)?;
    let report = d
        .session()
        .interchange_report()
        .map_err(|e| thrown(&e, ic::REPORT_UNAVAILABLE))?;
    Ok(result_json(&ControlResult::Interchange {
        command: command.to_owned(),
        doc: doc_id(doc),
        window: None,
        undo_label: d.snapshot().undo_label.clone(),
        report,
        written: vec![],
    }))
}

/// Runs `work` on the background executor; its answer lands on the main
/// thread by its generation (an answer nobody waits for any more is
/// dropped) and the pump replies with it.
fn later(work: Box<dyn FnOnce() -> ReadOut + Send>, then: Then, cx: &mut App) -> Handled {
    let generation = {
        let d = cx.default_global::<Deferred>();
        d.next_generation += 1;
        d.next_generation
    };
    cx.global_mut::<Deferred>().calls.push(PendingCall {
        generation,
        tag: SourceTag::Developer,
        epoch: 0,
        token: None,
        deadline: None,
        then,
        landed: None,
    });
    let task = cx
        .background_executor()
        .spawn(async move { std::panic::catch_unwind(AssertUnwindSafe(work)).ok() });
    cx.spawn(async move |cx| {
        let out = task.await;
        cx.update(|cx| {
            if !cx.has_global::<Deferred>() {
                return;
            }
            if let Some(c) = cx
                .global_mut::<Deferred>()
                .calls
                .iter_mut()
                .find(|c| c.generation == generation)
            {
                c.landed = Some(out);
            }
        });
    })
    .detach();
    Handled::Later(generation)
}

/// What a background call's answer `out` leads to.
fn finish(then: Then, out: ReadOut, cx: &mut App) -> Handled {
    let app = AppState::global(cx);
    let made = |r: Result<(DocId, u64), ControlError>, command: &str| match r {
        Ok((doc, job)) => Handled::Job {
            command: command.to_owned(),
            doc,
            job,
        },
        Err(e) => Handled::Reply(Err(e)),
    };
    match (then, out) {
        (Then::Check { command, doc }, ReadOut::Report(r)) => {
            let s = app.read(cx);
            // The document closed while it ran: the answer is dropped.
            let Some(d) = s.store.document(doc) else {
                return Handled::Reply(Err(ControlError::new(
                    ErrorCode::NoDocument,
                    "the document closed",
                )));
            };
            Handled::Reply(match r {
                Ok(report) => Ok(result_json(&ControlResult::Interchange {
                    command,
                    doc: doc_id(doc),
                    window: None,
                    undo_label: d.snapshot().undo_label.clone(),
                    report: Some(report),
                    written: vec![],
                })),
                Err(e) => Err(thrown(&e, ic::CHECK_FAILED)),
            })
        }
        (Then::Midi(m), ReadOut::Midi(r)) => match r {
            Err(e) => Handled::Reply(Err(thrown(&e, ic::IMPORT_FAILED))),
            Ok(_) => made(
                app.update(cx, |s, _| s.store.import_midi_into_new_project(&m)),
                ic::IMPORT_MIDI,
            ),
        },
        (Then::Dawproject(read), ReadOut::Dawproject(r)) => {
            let info = match r {
                Err(e) => return Handled::Reply(Err(thrown(&e, ic::IMPORT_FAILED))),
                Ok(info) => info,
            };
            let next = match read.after_read(&info) {
                Err(e) => return Handled::Reply(Err(e)),
                Ok(n) => n,
            };
            let started = app.update(cx, |s, _| match next {
                DawprojectNext::NewProject { path, rate } => {
                    s.store.import_dawproject_into_new_project(&path, rate)
                }
                DawprojectNext::Merge { .. } => {
                    s.store
                        .merge_dawproject(&read, &info, ic::merge_date_today())
                }
            });
            made(started, ic::IMPORT_DAWPROJECT)
        }
        (Then::Aaf(req), ReadOut::Aaf(r)) => match r {
            Err(e) => Handled::Reply(Err(thrown(&e, ic::IMPORT_FAILED))),
            Ok(row) => made(
                app.update(cx, |s, _| {
                    s.store.import_aaf_into_new_project(req, row.sample_rate)
                }),
                ic::IMPORT_AAF,
            ),
        },
        (Then::Stems(req), ReadOut::Stems(r)) => match r {
            Err(e) => Handled::Reply(Err(thrown(&e, ic::IMPORT_FAILED))),
            Ok(info) => made(
                // Everything the folder itself rules out is refused before
                // a project is made.
                ic::stems_after_read(req, &info).and_then(|req| {
                    app.update(cx, |s, _| {
                        s.store.import_stems_into_new_project(req, info.sample_rate)
                    })
                }),
                ic::IMPORT_STEMS,
            ),
        },
        (Then::Preset { id, doc }, ReadOut::Preset(done)) => {
            Handled::Reply(preset_finished(&id, doc, *done, cx))
        }
        (Then::Plugins { id, args }, out) => {
            use vizdaw_app::plugin_prefs::{SHOW_PRESETS_FOLDER, Step, run_plugins_with};
            let step = match out {
                ReadOut::Eqs(r) => Step::Read(r),
                ReadOut::Installed(r) => Step::Installed(r),
                ReadOut::Folder(r) => Step::Folder(r),
                _ => return Handled::Reply(Err(wrong_read())),
            };
            Handled::Reply(plugins_reply(&id, cx, |s, core| {
                let ran = run_plugins_with(&id, &args, &mut s.plugins, &mut s.prefs, core, step)?;
                if let Some(folder) = ran.status.as_deref()
                    && id == SHOW_PRESETS_FOLDER
                {
                    s.plugin_revealer.reveal(folder);
                }
                Ok(ran)
            }))
        }
        _ => Handled::Reply(Err(wrong_read())),
    }
}

fn wrong_read() -> ControlError {
    ControlError::new(ErrorCode::Failed, "the call read the wrong thing")
}

/// Runs `run` over the app's plug-in settings and answers as an app-wide
/// command does (no document, no window).
fn plugins_reply(
    id: &str,
    cx: &mut App,
    run: impl FnOnce(
        &mut AppState,
        &dyn vizdaw_app::session::CoreCalls,
    ) -> Result<vizdaw_app::commands::Ran, ControlError>,
) -> Result<Value, ControlError> {
    let app = AppState::global(cx);
    let ran = app.update(cx, |s, cx| {
        let core = s.store.core();
        let ran = run(s, core.as_ref());
        cx.notify();
        ran
    })?;
    Ok(serde_json::json!({
        "command": id, "doc": Value::Null, "window": Value::Null,
        "undo": ran.undo, "status": ran.status,
    }))
}

/// Preset command `id` on `entry`'s document: its files are read or
/// written off the UI thread, and the answer comes when they are. A factory
/// preset has no file and is answered at once.
pub(super) fn run_preset(
    id: &str,
    args: &[(String, ArgValue)],
    entry: &WindowEntry,
    cx: &mut App,
) -> Handled {
    let doc = entry.doc;
    let begun = AppState::global(cx).update(cx, |s, _| {
        let d = s.store.document_mut(doc).ok_or_else(closed)?;
        d.set_status(None);
        vizdaw_app::presets::begin(id, args, d)
    });
    match begun {
        Err(e) => Handled::Reply(Err(e)),
        Ok(work) if !work.has_files() => Handled::Reply(preset_finished(id, doc, work.run(), cx)),
        Ok(work) => later(
            Box::new(move || ReadOut::Preset(Box::new(work.run()))),
            Then::Preset {
                id: id.to_owned(),
                doc,
            },
            cx,
        ),
    }
}

fn preset_finished(
    id: &str,
    doc: DocId,
    done: vizdaw_ffi::PresetDone,
    cx: &mut App,
) -> Result<Value, ControlError> {
    let ran = AppState::global(cx).update(cx, |s, cx| {
        cx.notify();
        s.store
            .with_document(doc, |d, _| vizdaw_app::presets::finish(id, done, d))
    });
    // A file that was to be written is, all the same.
    let ran =
        ran.ok_or_else(|| ControlError::new(ErrorCode::NoDocument, "the document closed"))??;
    let window = window_number(doc, cx);
    Ok(ran_value(id, doc, window, ran.undo, ran.status))
}

type FolderRead = Box<dyn FnOnce() -> Result<String, VizError> + Send>;

/// How to find the presets folder of slot `slot` in `doc` (without one, the
/// front song), or the one of all presets. It may make the folder: run it
/// off the UI thread.
fn folder_read(
    slot: Option<u64>,
    doc: Option<DocId>,
    cx: &App,
) -> Result<FolderRead, ControlError> {
    let s = AppState::global(cx).read(cx);
    let Some(slot) = slot else {
        let core = s.store.core();
        return Ok(Box::new(move || core.presets_folder()));
    };
    let doc = doc.or_else(|| s.store.front());
    let session = doc
        .and_then(|d| s.store.document(d))
        .map(|d| d.session().clone())
        .ok_or_else(|| ControlError::new(ErrorCode::NoDocument, "Open a song first."))?;
    Ok(Box::new(move || session.presets_folder(slot)))
}

/// Shows the presets folder in the file manager, for a key or a menu on
/// `doc`; a refusal is its status line.
pub fn show_presets_folder(slot: Option<u64>, doc: DocId, cx: &mut App) {
    let app = AppState::global(cx);
    let say = move |message: String, cx: &mut App| {
        app.update(cx, |s, cx| {
            if let Some(d) = s.store.document_mut(doc) {
                d.set_status(Some(message));
            }
            cx.notify();
        });
    };
    let read = match folder_read(slot, Some(doc), cx) {
        Ok(read) => read,
        Err(e) => return say(e.message, cx),
    };
    let read = cx.background_executor().spawn(async move { read() });
    cx.spawn(async move |cx| {
        let folder = read.await;
        cx.update(|cx| match folder {
            Ok(folder) => AppState::global(cx)
                .read(cx)
                .plugin_revealer
                .reveal(&folder),
            Err(e) => say(vizdaw_app::alerts::error_message(&e), cx),
        });
    })
    .detach();
}

/// `plugins.default_eq` (naming an installed plug-in) reads the catalogue
/// and `plugins.install_multiq` copies a bundle: both run off the UI
/// thread and are answered when they land. `plugins.new_channel_eq` and
/// `plugins.default_eq` naming `multi-q` or `builtin:channel-eq`
/// (plugin-suite Task 9) are quick and answer at once.
pub(super) fn run_plugins(id: &str, args: &[(String, ArgValue)], cx: &mut App) -> Handled {
    use vizdaw_app::plugin_prefs::{
        PluginPrefs, SHOW_PRESETS_FOLDER, Step, install_request, run_plugins_with,
    };
    let app = AppState::global(cx);
    let then = || Then::Plugins {
        id: id.to_owned(),
        args: args.to_vec(),
    };
    match id {
        "plugins.install_multiq" => {
            let (replace, dest, core) = {
                let s = app.read(cx);
                match install_request(args, &s.plugins) {
                    Ok(r) => (
                        r,
                        s.plugins.install_destination().map(str::to_owned),
                        s.store.core(),
                    ),
                    Err(e) => return Handled::Reply(Err(e)),
                }
            };
            later(
                Box::new(move || ReadOut::Installed(core.install_multiq(dest, replace))),
                then(),
                cx,
            )
        }
        SHOW_PRESETS_FOLDER => {
            let slot = args.iter().find_map(|(n, v)| match v {
                ArgValue::Int(i) if n == "slot" => u64::try_from(*i).ok(),
                _ => None,
            });
            match folder_read(slot, None, cx) {
                Ok(read) => later(Box::new(move || ReadOut::Folder(read())), then(), cx),
                Err(e) => Handled::Reply(Err(e)),
            }
        }
        "plugins.default_eq"
            if !matches!(
                args.iter().find(|(n, _)| n == "plugin"),
                Some((_, ArgValue::Text(t)))
                    if t == "multi-q" || t == vizdaw_app::plugin_prefs::CHANNEL_EQ_REF
            ) && args.iter().any(|(n, _)| n == "plugin") =>
        {
            let core = app.read(cx).store.core();
            later(
                Box::new(move || ReadOut::Eqs(PluginPrefs::read(core.as_ref()))),
                then(),
                cx,
            )
        }
        _ => Handled::Reply(plugins_reply(id, cx, |s, core| {
            run_plugins_with(id, args, &mut s.plugins, &mut s.prefs, core, Step::Whole)
        })),
    }
}

// ---------------------------------------------------------------------
// The commands that need no document

/// Runs app-wide File command `id` (one of [`APP_IDS`] but `app.new_demo`):
/// a project made or opened shows its window, which the reply names.
pub(super) fn run_app(
    id: &str,
    args: &[(String, ArgValue)],
    cx: &mut App,
) -> Result<Value, ControlError> {
    let app = AppState::global(cx);
    match id {
        "file.new" => {
            let f = formats::new_project_format(args, app.read(cx).store.default_format())?;
            let before = super::alert_id(cx);
            let doc = app.update(cx, |s, cx| {
                cx.notify();
                s.store.new_project(f)
            });
            made(id, doc, before, cx)
        }
        "file.create_demo" => {
            let before = super::alert_id(cx);
            let doc = app.update(cx, |s, cx| {
                cx.notify();
                s.store.new_demo()
            });
            made(id, doc, before, cx)
        }
        "file.create_demo_audio" => {
            let before = super::alert_id(cx);
            let doc = app.update(cx, |s, cx| {
                cx.notify();
                s.store.new_demo_audio()
            });
            made(id, doc, before, cx)
        }
        "file.open" => {
            let Some(path) = formats::text(id, args, "path")? else {
                return Err(ControlError::dialog("Open", &["path"]));
            };
            let answers = recovery_answers(id, args)?;
            let doc = open_answered(std::path::Path::new(path), &answers, cx)?;
            shown(id, doc, cx)
        }
        "file.open_copy" => {
            let Some(path) = formats::text(id, args, "path")? else {
                return Err(ControlError::dialog("Open", &["path"]));
            };
            let before = super::alert_id(cx);
            let opened = app.update(cx, |s, cx| {
                cx.notify();
                s.store.open_copy(std::path::Path::new(path))
            });
            match opened {
                Ok(doc) => shown(id, doc, cx),
                Err(m) => {
                    let raised = super::take_new_alert(before, cx);
                    Err(ControlError::new(
                        ErrorCode::Failed,
                        raised.map_or(m, |a| a.message),
                    ))
                }
            }
        }
        _ => Err(ControlError::new(
            ErrorCode::UnknownId,
            format!("VizDAW has no handler for {id}."),
        )),
    }
}

/// `app.open` and `command.run file.open`: no question is asked (the
/// call's answers settle them).
pub(super) fn open_answered(
    path: &std::path::Path,
    answers: &RecoveryAnswers,
    cx: &mut App,
) -> Result<DocId, ControlError> {
    AppState::global(cx).update(cx, |s, cx| {
        cx.notify();
        s.store.open_answered(path, answers)
    })
}

/// `app.new_demo {audio: true}`: the demo with audio, in a window.
pub(super) fn new_demo_audio(cx: &mut App) -> Result<Value, ControlError> {
    let before = super::alert_id(cx);
    let doc = AppState::global(cx).update(cx, |s, cx| {
        cx.notify();
        s.store.new_demo_audio()
    });
    let Some(doc) = doc else {
        return Err(made_nothing("app.new_demo", before, cx));
    };
    let h = show(doc, cx)?;
    super::opened(h, cx)
}

/// The recovery answers in `command.run file.open`'s arguments.
fn recovery_answers(
    id: &str,
    args: &[(String, ArgValue)],
) -> Result<RecoveryAnswers, ControlError> {
    let plugins = match formats::text(id, args, "plugins")? {
        None => None,
        Some("normal") => Some(CrashAnswer::Normal),
        Some("off") => Some(CrashAnswer::Off),
        Some("disable") => Some(CrashAnswer::Disable),
        Some(_) => {
            return Err(ControlError::params(
                id,
                "`plugins` is normal, off or disable",
            ));
        }
    };
    Ok(RecoveryAnswers {
        plugins,
        restore_autosave: formats::flag(id, args, "restore_autosave")?,
    })
}

/// Swift `ControlCommands.made`: the window of `doc`, or the store's
/// alert ("title: message"), or "<id> made no document.".
fn made(
    id: &str,
    doc: Option<DocId>,
    before: Option<u64>,
    cx: &mut App,
) -> Result<Value, ControlError> {
    match doc {
        Some(doc) => shown(id, doc, cx),
        None => Err(made_nothing(id, before, cx)),
    }
}

/// The alert the call raised since `before` ([`super::alert_id`]), or
/// "<id> made no document.". Never an older one.
fn made_nothing(id: &str, before: Option<u64>, cx: &mut App) -> ControlError {
    match super::take_new_alert(before, cx) {
        Some(a) => ControlError::new(ErrorCode::Failed, format!("{}: {}", a.title, a.message)),
        None => ControlError::new(ErrorCode::Failed, format!("{id} made no document.")),
    }
}

/// `doc`'s window, opened now; the `command.run` reply names it.
fn shown(id: &str, doc: DocId, cx: &mut App) -> Result<Value, ControlError> {
    let h = show(doc, cx)?;
    let entry = AppState::global(cx)
        .read(cx)
        .windows()
        .iter()
        .find(|w| w.handle == h.into())
        .cloned()
        .ok_or_else(super::gone)?;
    Ok(ran_json(id, doc, &entry, None, None))
}

/// Opens `doc`'s window (a failure is the alert it raised).
fn show(doc: DocId, cx: &mut App) -> Result<gpui::WindowHandle<DocumentWindow>, ControlError> {
    let app = AppState::global(cx);
    if let Some(h) = app
        .read(cx)
        .window_of(doc)
        .and_then(|w| w.document_window())
    {
        return Ok(h);
    }
    let before = super::alert_id(cx);
    DocumentWindow::open(&app, doc, cx).map_err(|m| {
        let a = super::take_new_alert(before, cx);
        ControlError::new(ErrorCode::Failed, a.map_or(m, |a| a.message))
    })
}

// ---------------------------------------------------------------------
// The store's own reads and windows

/// Where the store's reads run: on the background executor, landing on
/// the main thread. A read always lands or is cancelled (its work
/// panicked), so [`vizdaw_app::DocumentStore::reading`] never stays true;
/// the windows its answer opens or closes follow at once.
pub(crate) fn install_spawner(cx: &mut App) {
    let exec = cx.background_executor().clone();
    let async_cx = cx.to_async();
    let app = AppState::global(cx);
    app.update(cx, |s, _| {
        s.store.set_spawner(Box::new(move |read| {
            let ticket = read.ticket();
            let task = exec.spawn(async move {
                std::panic::catch_unwind(AssertUnwindSafe(|| read.run())).ok()
            });
            async_cx
                .spawn(async move |cx| {
                    let landed = task.await;
                    cx.update(|cx| {
                        let app = AppState::global(cx);
                        app.update(cx, |s, cx| {
                            // A take read that changed nothing redraws
                            // nothing (plan 8c Task 5 fix round 1).
                            let redraw = match landed {
                                Some(l) => s.store.land(l),
                                None => {
                                    s.store.cancel_read(ticket);
                                    true
                                }
                            };
                            if redraw {
                                cx.notify();
                            }
                        });
                        settle(cx);
                    });
                })
                .detach();
        }));
    });
}

/// Whether the app quits when its last window closes (GPUI's rule: off
/// macOS). A test sets it to check the other platforms' way.
pub struct QuitsWithLastWindow(pub bool);

impl gpui::Global for QuitsWithLastWindow {}

fn quits_with_last_window(cx: &App) -> bool {
    cx.try_global::<QuitsWithLastWindow>()
        .map_or(cfg!(not(target_os = "macos")), |q| q.0)
}

/// Opens the windows of projects the store made for a file that landed
/// ([`vizdaw_app::DocumentStore::take_pending`]) and closes those of
/// projects it closed itself (a failed import; an ID that never had a
/// window is only forgotten). When that was the last project and the app
/// quits with its last window, an empty one opens. Call it outside any
/// update.
pub fn settle(cx: &mut App) {
    let app = AppState::global(cx);
    let (closed, pending) = app.update(cx, |s, _| {
        let closed = s.store.take_closed();
        let mut pending = vec![];
        while let Some(d) = s.store.take_pending() {
            pending.push(d);
        }
        (closed, pending)
    });
    // An empty project first: closing the last window would quit the app
    // (now, or on OK in the alert's own dialog window).
    if !closed.is_empty()
        && quits_with_last_window(cx)
        && app.read(cx).store.document_ids().is_empty()
    {
        crate::new_document(cx);
    }
    for doc in closed {
        close_windows(doc, cx);
    }
    for doc in pending {
        let s = app.read(cx);
        if s.store.document(doc).is_some() && s.window_of(doc).is_none() {
            let _ = DocumentWindow::open(&app, doc, cx);
        }
    }
}
