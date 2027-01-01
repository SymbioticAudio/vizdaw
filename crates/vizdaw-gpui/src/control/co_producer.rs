//! Co-Producer's socket (slice 10l Task 6; Swift
//! `M/CoProducerCommands.swift:34-227,286-453,524-601` and
//! `S/ControlChannel.swift`'s Co-Producer parts): a second
//! `core_control::Server`, `Role::CoProducer`, on while Settings ›
//! Co-Producer is, pumped on its own timer. Its calls run as the menus run
//! them (plan 8a Ruling 13): every one that is not a read runs between the
//! session's `co_producer_enter` and `co_producer_leave`, on the UI
//! thread, in one synchronous stretch, and the leave runs even when the
//! command fails.
//!
//! An apply whose preview needs the composer's yes waits for VizDAW's own
//! sheet ([`vizdaw_app::co_producer::approval`]). The call is kept in
//! this module's list by its token, with the apply's own preview token:
//! a refused wait is taken from `waiting` only by its own call, and an
//! allowed one is run by [`apply_allowed`], whose answer goes straight to
//! its call, never back into `waiting`. The export and the starter also
//! answer from this list once their job ends or their window is up.
//!
//! This channel never sets the developer channel's `ChannelOn`
//! (`S/ControlChannel.swift:18-19`): with only Co-Producer on, the
//! composer's own sheets and alerts show as usual.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use core_control::params::WindowRef;
use core_control::registry::ArgValue;
use core_control::request::{Command, ExportWhat, PluginKindArg, StateTarget};
use core_control::server::{Call, Config, PeerHook, Role, Server};
use core_control::{ControlError, ErrorCode};
use gpui::{App, AsyncApp, Global};
use serde_json::{Value, json};
use vizdaw_app::alerts::AlertItem;
use vizdaw_app::bounce_in_place;
use vizdaw_app::co_producer::approval::{
    self as approval, ApprovalWait, Approve, NOT_ALLOWED, active_wait, answer_hook, approve,
    check_approvals, refuse_all,
};
use vizdaw_app::co_producer::commands::{
    self as rules, ANSWER_HOOK, CANNOT_CALL, DELETE_TIME_RECORDS, HOST_BUSY, METRICS_SETTING,
    NEW_SONG_CLOSED, NEW_SONG_NO_WINDOW, NO_DOCUMENT, NO_WINDOW, NOT_RUN, SETTING, STARTER_BUSY,
    STARTER_NOT_OBJECT, STARTER_WINDOW_WAIT, changes_work, failure, outward_path,
    refused_for_co_producer, starter_title,
};
use vizdaw_app::co_producer::settings::IDLE_MS;
use vizdaw_app::interchange_commands::local_offset;
use vizdaw_app::jobs::{self, JOB_WAIT_MS};
use vizdaw_app::{DocId, DocumentModel, JobAnswer};
use vizdaw_ffi::VizError;
use vizdaw_ffi::catalog::PluginKindTag;
use vizdaw_ffi::co_producer::{CoProducerApproval, PlannedRow, planned_row, validated};
use vizdaw_ffi::control::{
    ControlResult, ExportWhatRow, PeerRow, control_command_reads, control_host_busy, result_json,
};
use vizdaw_ffi::starter::CoProducerStarterRow;
use vizdaw_ffi::{CoProducerPluginsRow, JobKindRow};

use super::{
    CallSource, Handled, MAX_CALLS_PER_TICK, PUMP_INTERVAL, SourceTag, Tick, check_waits, doc_id,
    files, number, ran_json, screenshot, start_wait, target,
};
use crate::app_state::{AppState, WindowEntry};
use crate::shell::DocumentWindow;

/// The developer channel's Co-Producer commands [`super::handle`] sends
/// here: the sheet's test hook and the creative commands.
pub const DEVELOPER_IDS: [&str; 4] = [
    ANSWER_HOOK,
    "automation.write",
    "automation.set_shape",
    "automation.thin",
];

/// The settings the developer channel runs here ([`run_app_wide`]); the
/// Co-Producer socket may not run them, nor the sheet's hook.
const APP_WIDE_IDS: [&str; 3] = [SETTING, METRICS_SETTING, DELETE_TIME_RECORDS];

/// How long past its own wait a job's call may wait (as `files`).
const EXTRA_MS: u64 = 5_000;

/// The pump's ticks between two idle checks: 100, as Swift's (`:141-143`).
const TIDY_EVERY: u64 = 100;

/// The jobs whose answer names their report's summary (`:381`).
const REPORTED: [JobKindRow; 3] = [
    JobKindRow::ExportDawproject,
    JobKindRow::ExportAaf,
    JobKindRow::ExportMidi,
];

// ---------------------------------------------------------------------
// The server

/// The Co-Producer server as a call source: its calls are tagged
/// `CoProducer`, its epoch is its start's number (a restarted server's
/// answers never reach the last one's entries), and its screenshots go
/// where it says.
pub struct CoProducerCalls(pub Server, pub u64);

impl CallSource for CoProducerCalls {
    fn next_call(&self) -> Option<Call> {
        self.0.next_call()
    }

    fn reply(&self, token: u64, outcome: Result<Value, ControlError>) -> bool {
        self.0.reply(token, outcome)
    }

    fn screenshot_path(&self) -> Option<PathBuf> {
        Some(self.0.screenshot_path())
    }

    fn is_waiting(&self, token: u64) -> bool {
        self.0.is_waiting(token)
    }

    fn extend(&self, token: u64, by: Duration) -> bool {
        self.0.extend(token, by)
    }

    fn tag(&self) -> SourceTag {
        SourceTag::CoProducer
    }

    fn epoch(&self) -> u64 {
        self.1
    }

    fn set_loopers(&self, loopers: Vec<Value>) {
        self.0.set_loopers(loopers);
    }

    fn set_has_pattern(&self, has: bool) {
        self.0.set_has_pattern(has);
    }
}

type Shared = Rc<RefCell<CoProducerCalls>>;

/// The listening server and the timer that pumps it. The switch's sink
/// ([`crate::co_producer::live::LiveSink`]) holds one, so it starts and
/// stops the server from inside the settings, where there is no `App`.
#[derive(Clone)]
pub struct Listener(Rc<ListenerState>);

struct ListenerState {
    cx: AsyncApp,
    running: RefCell<Option<(Shared, u64)>>,
    generation: Cell<u64>,
    /// Servers stopped while their own pump held them: stopped as soon
    /// as it lets go.
    stopping: RefCell<Vec<Shared>>,
}

struct ListenerGlobal(Listener);

impl Global for ListenerGlobal {}

/// The app's one listener, made (and stopped at quit) on first use.
pub fn listener(cx: &mut App) -> Listener {
    if let Some(l) = cx.try_global::<ListenerGlobal>() {
        return l.0.clone();
    }
    let l = Listener(Rc::new(ListenerState {
        cx: cx.to_async(),
        running: RefCell::new(None),
        generation: Cell::new(0),
        stopping: RefCell::new(Vec::new()),
    }));
    cx.set_global(ListenerGlobal(l.clone()));
    let on_quit = l.clone();
    cx.on_app_quit(move |_| {
        on_quit.stop();
        async {}
    })
    .detach();
    l
}

impl Listener {
    /// Starts the server at `path` (`S/ControlChannel.swift:74-84`): None
    /// when it listens (or already did), else why it could not.
    pub fn start(&self, path: &Path) -> Option<String> {
        if self.0.running.borrow().is_some() {
            return None;
        }
        let config = Config {
            role: Role::CoProducer,
            app_timeout: Duration::from_secs(60),
            peer: peer_hook(),
            ..Config::default()
        };
        let server = match Server::start(path, config) {
            Ok(s) => s,
            // As Swift's `AlertItem(error, title: "Co-Producer").message`
            // of the FFI's `VizError::Io` (`S/ControlChannel.swift:79`):
            // Settings › Co-Producer shows it as its problem line.
            Err(e) => {
                return Some(vizdaw_app::alerts::error_message(&VizError::Io {
                    message: e.to_string(),
                }));
            }
        };
        eprintln!("vizdaw: Co-Producer on {}", path.display());
        let generation = self.0.generation.get() + 1;
        self.0.generation.set(generation);
        let shared = Rc::new(RefCell::new(CoProducerCalls(server, generation)));
        *self.0.running.borrow_mut() = Some((shared, generation));
        let state = self.0.clone();
        self.0
            .cx
            .spawn(async move |cx| {
                loop {
                    cx.background_executor().timer(PUMP_INTERVAL).await;
                    let calls = match state.running.borrow().as_ref() {
                        Some((c, g)) if *g == generation => c.clone(),
                        _ => break,
                    };
                    cx.update(|cx| pump(&*calls.borrow(), cx));
                    state.finish_stopping();
                }
                state.finish_stopping();
            })
            .detach();
        None
    }

    /// Stops the server (`:88-97`): its queued and waiting calls are
    /// answered `shutting_down`, its connections drop, its socket goes,
    /// and its timer ends.
    pub fn stop(&self) {
        let Some((calls, _)) = self.0.running.borrow_mut().take() else {
            return;
        };
        self.0.stopping.borrow_mut().push(calls);
        self.0.finish_stopping();
    }

    /// Whether the server listens.
    pub fn listening(&self) -> bool {
        self.0.running.borrow().is_some()
    }
}

impl ListenerState {
    fn finish_stopping(&self) {
        let mut left = Vec::new();
        for c in self.stopping.borrow_mut().drain(..) {
            match c.try_borrow_mut() {
                Ok(mut c) => c.0.stop(),
                Err(_) => left.push(c.clone()),
            }
        }
        self.stopping.borrow_mut().extend(left);
    }
}

#[cfg(target_os = "macos")]
fn peer_hook() -> Option<PeerHook> {
    Some(platform_macos::peer::audit_token)
}

#[cfg(target_os = "linux")]
fn peer_hook() -> Option<PeerHook> {
    Some(crate::co_producer::peer_linux::peer_token)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn peer_hook() -> Option<PeerHook> {
    None
}

/// Starts the Co-Producer server at `path` and its pump: None when it
/// listens, else why it could not.
pub fn start(path: &Path, cx: &mut App) -> Option<String> {
    listener(cx).start(path)
}

/// Stops the Co-Producer server and its timer, and drops every answer
/// still kept for its calls (`S/ControlChannel.swift:88-97`): its waits,
/// jobs, sheets' calls, exports and starter. A server stopped from inside
/// the settings (no `App` there) has its answers dropped by their epoch
/// on the next pump instead.
pub fn stop(cx: &mut App) {
    listener(cx).stop();
    forget(cx);
}

/// Drops every answer kept for a Co-Producer call, and the starter slot.
fn forget(cx: &mut App) {
    super::forget_waits(SourceTag::CoProducer, cx);
    files::forget(SourceTag::CoProducer, cx);
    if cx.has_global::<PendingList>() {
        cx.global_mut::<PendingList>().0.clear();
    }
    if let Some(app) = AppState::try_global(cx) {
        app.update(cx, |s, _| {
            if let Some(co) = s.co_producer.as_mut() {
                co.starter = None;
            }
        });
    }
}

// ---------------------------------------------------------------------
// Test seams

type PluginList = Box<dyn Fn(Option<PluginKindTag>) -> CoProducerPluginsRow>;

struct PluginListGlobal(PluginList);

impl Global for PluginListGlobal {}

/// Replaces the catalog read `co_producer.plugins` answers (tests).
#[doc(hidden)]
pub fn set_plugin_list(list: PluginList, cx: &mut App) {
    cx.set_global(PluginListGlobal(list));
}

#[derive(Default)]
struct HoldStarterWindows(bool);

impl Global for HoldStarterWindows {}

/// While on, a starter's new song gets no window (tests: Swift's
/// `windowsAppear = false`).
#[doc(hidden)]
pub fn hold_starter_windows(on: bool, cx: &mut App) {
    cx.set_global(HoldStarterWindows(on));
}

// ---------------------------------------------------------------------
// The pump

/// A call answered later, by its token.
struct Pending {
    token: u64,
    /// The server it came from ([`CallSource::epoch`]).
    epoch: u64,
    deadline: Instant,
    kind: Later,
}

enum Later {
    /// An apply waiting on `doc`'s sheet for the preview `preview`.
    /// `outcome` is set by [`apply_allowed`] when the composer allowed it.
    Approval {
        doc: DocId,
        preview: String,
        outcome: Option<Result<Value, ControlError>>,
    },
    /// The one-call export's job (`:387-420`).
    Export {
        doc: DocId,
        job: u64,
        folder: String,
        alerts_before: AlertMark,
    },
    /// A starter's new song, until its window is up (`:584-601`).
    Starter {
        doc: DocId,
        row: Box<CoProducerStarterRow>,
        shown: bool,
    },
}

#[derive(Default)]
struct PendingList(Vec<Pending>);

impl Global for PendingList {}

#[derive(Default)]
struct Ticks(u64);

impl Global for Ticks {}

/// Takes and answers up to [`MAX_CALLS_PER_TICK`] calls, then the waits,
/// the jobs and this module's pending answers; then VizDAW's approval
/// sheets every tick and the idle requests every 100 ticks
/// (`S/ControlChannel.swift:133-144`). It never turns the developer
/// channel on. Call it from a top-level update.
pub fn pump(calls: &impl CallSource, cx: &mut App) -> Tick {
    let mut tick = Tick::default();
    let store = &AppState::global(cx).read(cx).store;
    let front = store.front().and_then(|d| store.document(d));
    calls.set_loopers(front.map(|d| d.loopers_json()).unwrap_or_default());
    calls.set_has_pattern(front.is_some_and(|d| d.has_pattern()));
    while tick.handled < MAX_CALLS_PER_TICK && switch_on(cx) {
        let Some(call) = calls.next_call() else { break };
        tick.handled += 1;
        execute(&call, calls, cx);
    }
    check_waits(calls, cx);
    files::check(calls, cx);
    let claimed = claimed(calls, cx);
    let app = AppState::global(cx);
    app.update(cx, |s, cx| {
        let s = &mut *s;
        if let Some(co) = s.co_producer.as_mut() {
            let now = (co.now)();
            let before = co.waiting.values().filter(|w| w.outcome.is_none()).count();
            check_approvals(co, &mut s.store, now, |d| {
                claimed.iter().any(|(doc, _)| *doc == d)
            });
            if co.waiting.values().filter(|w| w.outcome.is_none()).count() != before {
                cx.notify();
            }
        }
    });
    check_pending(calls, cx);
    // A refused wait no call claims any more is dropped.
    let claimed = claimed_tokens(cx);
    app.update(cx, |s, _| {
        if let Some(co) = s.co_producer.as_mut() {
            co.waiting
                .retain(|d, w| w.outcome.is_none() || claimed.contains(&(*d, w.token.clone())));
        }
    });
    let ticks = {
        let t = cx.default_global::<Ticks>();
        t.0 += 1;
        t.0
    };
    if ticks % TIDY_EVERY == 0 {
        tidy(false, cx);
    }
    tick.waiting = cx.try_global::<PendingList>().map_or(0, |p| p.0.len());
    tick
}

/// Whether the switch is on (no calls are taken while it is off: its
/// server is stopping).
fn switch_on(cx: &App) -> bool {
    AppState::global(cx)
        .read(cx)
        .co_producer
        .as_ref()
        .is_some_and(|co| co.settings.on())
}

/// The documents and preview tokens of the approvals whose caller still
/// waits.
fn claimed(calls: &impl CallSource, cx: &App) -> Vec<(DocId, String)> {
    cx.try_global::<PendingList>()
        .map(|p| {
            p.0.iter()
                .filter(|e| e.epoch == calls.epoch() && calls.is_waiting(e.token))
                .filter_map(|e| match &e.kind {
                    Later::Approval { doc, preview, .. } => Some((*doc, preview.clone())),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

fn claimed_tokens(cx: &App) -> Vec<(DocId, String)> {
    cx.try_global::<PendingList>()
        .map(|p| {
            p.0.iter()
                .filter_map(|e| match &e.kind {
                    Later::Approval { doc, preview, .. } => Some((*doc, preview.clone())),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

/// One call (`S/ControlChannel.swift:397-425`): a client that left is
/// skipped; a plug-in call on the stack is `busy`; `state.get` (not
/// `input`), `wait` and `ui.screenshot` are read as the developer
/// channel reads them; anything else goes to [`run`].
fn execute(call: &Call, calls: &impl CallSource, cx: &mut App) {
    let token = call.token;
    if !calls.is_waiting(token) {
        return;
    }
    if control_host_busy() {
        calls.reply(token, Err(ControlError::new(ErrorCode::Busy, HOST_BUSY)));
        return;
    }
    match &call.command {
        Command::StateGet {
            target: StateTarget::Input,
            ..
        }
        | Command::UiScreenshot { live: true, .. } => {
            calls.reply(token, Err(ControlError::not_allowed(CANNOT_CALL)));
        }
        Command::StateGet { .. } => {
            if let Handled::Reply(r) = super::handle(&call.command, cx) {
                calls.reply(token, r);
            }
        }
        Command::Wait {
            condition,
            window,
            timeout_ms,
        } => start_wait(calls, token, condition, *window, *timeout_ms, cx),
        Command::UiScreenshot {
            window,
            path,
            scale,
            ..
        } => {
            let path = path.clone().or_else(|| calls.screenshot_path());
            let r = screenshot(window.as_ref(), path, *scale, false, cx);
            calls.reply(token, r);
        }
        command => {
            let peer = call.audit_token.map(|t| PeerRow {
                conn: call.conn,
                audit_token: t.to_vec(),
            });
            let answer = run(command, peer, cx);
            answer_later(calls, token, answer, cx);
        }
    }
}

/// What [`run`] made of a call: an answer now (or a job or read the
/// files module answers), or one of this module's later answers.
enum Answer {
    Now(Handled),
    Later(Later),
}

fn now(r: Result<Value, ControlError>) -> Answer {
    Answer::Now(Handled::Reply(r))
}

fn answer_later(calls: &impl CallSource, token: u64, answer: Answer, cx: &mut App) {
    let start = cx.background_executor().now();
    match answer {
        Answer::Now(Handled::Reply(r)) => {
            calls.reply(token, r);
        }
        Answer::Now(Handled::Quit) => {
            calls.reply(token, Err(ControlError::not_allowed(CANNOT_CALL)));
        }
        Answer::Now(other) => files::defer(calls, token, &other, cx),
        Answer::Later(kind) => {
            let wait = match &kind {
                // The sheet's time plus 30 s, within `vizdaw-mcp`'s 660 s
                // (`S/ControlChannel.swift:194-195`).
                Later::Approval { .. } => approval_wait(cx) + Duration::from_secs(30),
                Later::Export { .. } => Duration::from_millis(JOB_WAIT_MS),
                Later::Starter { .. } => STARTER_WINDOW_WAIT,
            };
            let extend = match &kind {
                Later::Approval { .. } => wait,
                _ => Duration::from_millis(JOB_WAIT_MS + EXTRA_MS),
            };
            calls.extend(token, extend);
            cx.default_global::<PendingList>().0.push(Pending {
                token,
                epoch: calls.epoch(),
                deadline: start + wait,
                kind,
            });
        }
    }
}

fn approval_wait(cx: &App) -> Duration {
    AppState::global(cx)
        .read(cx)
        .co_producer
        .as_ref()
        .map_or(vizdaw_app::co_producer::settings::APPROVAL_WAIT, |co| {
            co.settings.approval_wait()
        })
}

/// Answers every pending answer that is ready or out of time, each once.
fn check_pending(calls: &impl CallSource, cx: &mut App) {
    if !cx.has_global::<PendingList>() {
        return;
    }
    let pending = std::mem::take(&mut cx.global_mut::<PendingList>().0);
    let now = cx.background_executor().now();
    let mut kept = Vec::new();
    let epoch = calls.epoch();
    for mut p in pending {
        // An earlier server's answer, or one whose caller left, is
        // dropped; a starter's slot is freed with it.
        if p.epoch != epoch || !calls.is_waiting(p.token) {
            if let Later::Starter { .. } = p.kind {
                AppState::global(cx).update(cx, |s, _| {
                    if let Some(co) = s.co_producer.as_mut() {
                        co.starter = None;
                    }
                });
            }
            continue;
        }
        let expired = now >= p.deadline;
        match step(&mut p.kind, expired, cx) {
            Some(r) => {
                calls.reply(p.token, r);
            }
            None => kept.push(p),
        }
    }
    // Answers that arrived meanwhile (none yet) stay too.
    let list = cx.default_global::<PendingList>();
    kept.append(&mut list.0);
    list.0 = kept;
}

fn step(kind: &mut Later, expired: bool, cx: &mut App) -> Option<Result<Value, ControlError>> {
    match kind {
        Later::Approval {
            doc,
            preview,
            outcome,
        } => {
            if let Some(o) = outcome.take() {
                return Some(o);
            }
            approval_step(*doc, preview, expired, cx)
        }
        Later::Export {
            doc,
            job,
            folder,
            alerts_before,
        } => export_step(*doc, *job, folder, alerts_before, expired, cx),
        Later::Starter { doc, row, shown } => starter_step(*doc, row, shown, expired, cx),
    }
}

/// An apply's answer from the sheet (`S/ControlChannel.swift:189-205`),
/// matched by its own preview token: the outcome of its refused wait,
/// taken out of `waiting` now; the composer's no when its wait is gone
/// or was replaced; nothing while it still asks.
fn approval_step(
    doc: DocId,
    preview: &str,
    expired: bool,
    cx: &mut App,
) -> Option<Result<Value, ControlError>> {
    let not_allowed = || Err(ControlError::new(ErrorCode::Failed, NOT_ALLOWED));
    AppState::global(cx).update(cx, |s, _| {
        let s = &mut *s;
        let Some(co) = s.co_producer.as_mut() else {
            return Some(not_allowed());
        };
        match co.waiting.get(&doc) {
            Some(w) if w.token == preview => {
                if w.outcome.is_some() {
                    return co.waiting.remove(&doc).and_then(|w| w.outcome);
                }
                if !expired {
                    return None;
                }
                // Out of time: the sheet is a no too, so no later Allow
                // applies what its caller heard refused.
                approval::refuse(co, doc, s.store.document_mut(doc));
                co.waiting.remove(&doc);
                Some(not_allowed())
            }
            _ => Some(not_allowed()),
        }
    })
}

// ---------------------------------------------------------------------
// The calls

/// The document `window` names (`ControlWindows.document`): a number that
/// names no window is `no_window`; no document at all `no_document`.
fn resolve(window: Option<&WindowRef>, cx: &App) -> Result<WindowEntry, ControlError> {
    match target(window, cx) {
        Ok(e) => Ok(e),
        Err(_) if matches!(window, Some(WindowRef::Number(_))) => {
            Err(ControlError::new(ErrorCode::NoWindow, NO_WINDOW))
        }
        Err(_) => Err(ControlError::new(ErrorCode::NoDocument, NO_DOCUMENT)),
    }
}

/// The copy's stamp for now: "yyyy-MM-dd HH-mm", local time (`:455-463`).
fn stamp_now(cx: &App) -> String {
    let ms = AppState::global(cx)
        .read(cx)
        .co_producer
        .as_ref()
        .map_or(0, |co| (co.now)());
    let secs = (ms / 1000) as i64;
    rules::stamp(secs, local_offset(secs))
}

fn session_of(doc: DocId, cx: &App) -> Option<std::sync::Arc<dyn vizdaw_app::DocSession>> {
    AppState::global(cx)
        .read(cx)
        .store
        .document(doc)
        .map(|d| d.session().clone())
}

fn undo_label(doc: DocId, cx: &App) -> Option<String> {
    AppState::global(cx)
        .read(cx)
        .store
        .document(doc)
        .and_then(|d| d.snapshot().undo_label.clone())
}

/// The document again after its request ended: its Undo title
/// (`:519-521`).
fn refresh(doc: DocId, cx: &mut App) {
    AppState::global(cx).update(cx, |s, cx| {
        if let Some(d) = s.store.document_mut(doc) {
            refresh_model(d);
            cx.notify();
        }
    });
}

fn refresh_model(d: &mut DocumentModel) {
    if let Ok(snap) = d.session().snapshot() {
        d.apply(snap);
    }
}

fn request_json(doc: DocId, cx: &App) -> Value {
    let request = session_of(doc, cx).and_then(|s| s.co_producer_request());
    result_json(&ControlResult::CoProducerRequest {
        doc: doc_id(doc),
        request,
        undo_label: undo_label(doc, cx),
    })
}

fn what_row(w: ExportWhat) -> ExportWhatRow {
    match w {
        ExportWhat::Stems => ExportWhatRow::Stems,
        ExportWhat::Mix => ExportWhatRow::Mix,
        ExportWhat::Selection => ExportWhatRow::Selection,
        ExportWhat::Midi => ExportWhatRow::Midi,
        ExportWhat::Dawproject => ExportWhatRow::Dawproject,
        ExportWhat::Aaf => ExportWhatRow::Aaf,
        ExportWhat::OtherDaw => ExportWhatRow::OtherDaw,
    }
}

fn args_of(p: &PlannedRow) -> Result<Vec<(String, ArgValue)>, VizError> {
    validated(&p.id, &p.args)
}

/// Runs Co-Producer call `command` (`M/CoProducerCommands.swift:34-181`);
/// `peer` is who sent it.
fn run(command: &Command, peer: Option<PeerRow>, cx: &mut App) -> Answer {
    let doc = |window: &Option<WindowRef>, cx: &App| resolve(window.as_ref(), cx);
    match command {
        Command::CommandRun { id, args, window } => {
            if control_command_reads(id.clone()) {
                return Answer::Now(super::handle(command, cx));
            }
            // What the gate refuses (`effective_class`) it refuses first; the
            // app refuses it again (`:48-52`). Nor may it run the developer
            // channel's settings or answer its own sheet.
            if refused_for_co_producer(id, args)
                || APP_WIDE_IDS.contains(&id.as_str())
                || id == ANSWER_HOOK
            {
                return now(Err(ControlError::not_allowed(format!(
                    "Co-Producer cannot run {id}."
                ))));
            }
            if changes_work(id, args) {
                return now(Err(ControlError::not_allowed(format!(
                    "{id} changes your work: preview it with co_producer.preview and apply it with the composer's yes."
                ))));
            }
            let entry = match doc(window, cx) {
                Ok(e) => e,
                Err(e) => return now(Err(e)),
            };
            let Some(session) = session_of(entry.doc, cx) else {
                return now(Err(ControlError::new(ErrorCode::NoDocument, NO_DOCUMENT)));
            };
            // One stretch: enter, the command, leave (`:61-67`).
            if let Err(e) = session.co_producer_enter(stamp_now(cx)) {
                return now(Err(failure(&e)));
            }
            let ran = command_in(id, args, &entry, cx);
            session.co_producer_leave();
            Answer::Now(ran)
        }
        Command::CoProducerBegin {
            name,
            asked,
            window,
        } => now(doc(window, cx).and_then(|e| {
            let s = session_of(e.doc, cx).ok_or_else(no_document)?;
            let row = s.co_producer_begin(name.clone()).map_err(|e| failure(&e))?;
            // The time a request that never enters is logged under: its
            // begin's (`:72-74`).
            s.co_producer_set_stamp(stamp_now(cx))
                .map_err(|e| failure(&e))?;
            if let Some(asked) = asked {
                s.co_producer_set_asked(asked.clone())
                    .map_err(|e| failure(&e))?;
            }
            Ok(result_json(&ControlResult::CoProducerRequest {
                doc: doc_id(e.doc),
                request: Some(row),
                undo_label: undo_label(e.doc, cx),
            }))
        })),
        Command::CoProducerEnd { window } => now(doc(window, cx).and_then(|e| {
            let s = session_of(e.doc, cx).ok_or_else(no_document)?;
            s.co_producer_end().map_err(|e| failure(&e))?;
            refresh(e.doc, cx);
            Ok(request_json(e.doc, cx))
        })),
        Command::CoProducerStatus { window } => {
            now(doc(window, cx).map(|e| request_json(e.doc, cx)))
        }
        Command::CoProducerPreview { plan, window } => now(doc(window, cx).and_then(|e| {
            let s = session_of(e.doc, cx).ok_or_else(no_document)?;
            let model = AppState::global(cx).read(cx).store.document(e.doc);
            if let Some(e) = model.and_then(|d| bounce_in_place::preview_refusal(d, plan)) {
                return Err(e);
            }
            // Gap slice Task 17: the layout branches say positions in the
            // meter the window's transport counts in.
            let shown = model.and_then(|d| d.selected_seq());
            let plan = plan.iter().cloned().map(planned_row).collect();
            let preview = s
                .co_producer_preview_shown(plan, shown)
                .map_err(|e| failure(&e))?;
            Ok(result_json(&ControlResult::CoProducerPreview {
                doc: doc_id(e.doc),
                preview,
            }))
        })),
        Command::CoProducerApply {
            token,
            plan,
            window,
            client,
        } => {
            let entry = match doc(window, cx) {
                Ok(e) => e,
                Err(e) => return now(Err(e)),
            };
            let plan: Vec<PlannedRow> = plan.iter().cloned().map(planned_row).collect();
            apply_call(&entry, token, plan, client.as_deref(), peer, cx)
        }
        Command::CoProducerNotes { window } => now(doc(window, cx).and_then(|e| {
            let s = session_of(e.doc, cx).ok_or_else(no_document)?;
            let notes = s.co_producer_notes().map_err(|e| failure(&e))?;
            Ok(result_json(&ControlResult::CoProducerNotes {
                doc: doc_id(e.doc),
                notes,
            }))
        })),
        Command::CoProducerNote { text, window } => now(doc(window, cx).and_then(|e| {
            let s = session_of(e.doc, cx).ok_or_else(no_document)?;
            s.co_producer_note(text.clone()).map_err(|e| failure(&e))?;
            Ok(request_json(e.doc, cx))
        })),
        Command::CoProducerExportFolder {
            what,
            parent,
            window,
        } => now(doc(window, cx).and_then(|e| {
            let s = session_of(e.doc, cx).ok_or_else(no_document)?;
            // The date is the app's, never the caller's (Ruling 6).
            let date = stamp_now(cx)[..10].to_owned();
            let path = s
                .co_producer_export_folder(
                    what_row(*what),
                    date,
                    parent.as_ref().map(|p| p.to_string_lossy().into_owned()),
                )
                .map_err(|e| failure(&e))?;
            Ok(result_json(&ControlResult::CoProducerFolder {
                doc: doc_id(e.doc),
                path,
            }))
        })),
        Command::CoProducerExport {
            what,
            parent,
            strips,
            window,
        } => match doc(window, cx) {
            Ok(e) => export(
                &e,
                what_row(*what),
                parent.as_ref().map(|p| p.to_string_lossy().into_owned()),
                strips.clone(),
                cx,
            ),
            Err(e) => now(Err(e)),
        },
        Command::CoProducerPlugins { kind } => {
            // A read of the catalog: no document, nothing entered.
            let kind = kind.map(|k| match k {
                PluginKindArg::Instrument => PluginKindTag::Instrument,
                PluginKindArg::Effect => PluginKindTag::Effect,
            });
            let list = match cx.try_global::<PluginListGlobal>() {
                Some(l) => (l.0)(kind),
                None => vizdaw_ffi::co_producer_plugins(kind),
            };
            now(Ok(result_json(&ControlResult::CoProducerPlugins {
                plugins: list.plugins,
                truncated: list.truncated,
            })))
        }
        Command::CoProducerParams { slot, window } => now(doc(window, cx).and_then(|e| {
            let s = session_of(e.doc, cx).ok_or_else(no_document)?;
            let row = s.co_producer_params(*slot).map_err(|e| failure(&e))?;
            Ok(result_json(&ControlResult::CoProducerParams {
                doc: doc_id(e.doc),
                row,
            }))
        })),
        // A new song of its own: the composer's document is not used.
        Command::CoProducerStarter { spec } => starter(&spec.to_string(), cx),
        Command::CoProducerMidiNotes {
            seq,
            lane,
            range,
            kinds,
            window,
        } => now(doc(window, cx).and_then(|e| {
            let s = session_of(e.doc, cx).ok_or_else(no_document)?;
            let row = s
                .co_producer_midi_notes(
                    *seq,
                    *lane,
                    range.map(|r| r.0),
                    range.map(|r| r.1),
                    kinds.clone(),
                )
                .map_err(|e| failure(&e))?;
            Ok(result_json(&ControlResult::CoProducerMidiNotes {
                doc: doc_id(e.doc),
                row,
            }))
        })),
        Command::CoProducerAutomation {
            seq,
            target: what,
            start,
            end,
            window,
        } => now(doc(window, cx).and_then(|e| {
            let s = session_of(e.doc, cx).ok_or_else(no_document)?;
            let row = s
                .co_producer_automation(*seq, what.clone(), *start, *end)
                .map_err(|e| failure(&e))?;
            Ok(result_json(&ControlResult::CoProducerAutomation {
                doc: doc_id(e.doc),
                row,
            }))
        })),
        Command::CoProducerMetrics { days, window } => now(metrics(*days, window.as_ref(), cx)),
        _ => now(Err(ControlError::not_allowed(CANNOT_CALL))),
    }
}

fn no_document() -> ControlError {
    ControlError::new(ErrorCode::NoDocument, NO_DOCUMENT)
}

/// `co_producer.metrics` (`:164-177`): a read of the time records with
/// nothing entered; the song is the window's when one is named.
fn metrics(
    days: Option<u32>,
    window: Option<&WindowRef>,
    cx: &mut App,
) -> Result<Value, ControlError> {
    let song_id = match window {
        Some(_) => {
            let entry = target(window, cx)
                .map_err(|_| ControlError::new(ErrorCode::NoWindow, NO_WINDOW))?;
            session_of(entry.doc, cx).and_then(|s| s.project_id().ok().flatten())
        }
        None => None,
    };
    let read = crate::co_producer::probe::read_metrics(days, song_id, cx);
    match read {
        Some(Ok((on, row))) => Ok(result_json(&ControlResult::CoProducerMetrics { on, row })),
        Some(Err(e)) => Err(failure(&e)),
        None => Err(ControlError::new(
            ErrorCode::Unavailable,
            "Co-Producer is not set up.",
        )),
    }
}

/// One registry command as the channel runs it on `entry`'s document
/// (`:220-227`): an alert it raised is its failure and is taken, so no
/// sheet opens; an outward command's file, or its job, is recorded.
fn command_in(id: &str, args: &[(String, ArgValue)], entry: &WindowEntry, cx: &mut App) -> Handled {
    let doc = entry.doc;
    let before = AlertMark::now(doc, cx);
    let command = Command::CommandRun {
        id: id.to_owned(),
        args: args.to_vec(),
        window: Some(WindowRef::Number(number(entry.handle))),
    };
    // Gap slice Task 8: Co-Producer's MIDI import onto a named track runs
    // the translator its preview ran (the file's channel events on that
    // track); the composer's own import keeps its job.
    let handled = if vizdaw_app::interchange_commands::imports_onto_track(id, args) {
        Handled::Reply(super::run_translated(id, args, entry, cx))
    } else if vizdaw_app::presets::IDS.contains(&id) {
        // Co-Producer acts only in this stretch, so the files are read or
        // written in it too.
        Handled::Reply(super::run_command(id, args, entry, cx))
    } else {
        super::handle(&command, cx)
    };
    let handled = match before.take_new(doc, cx) {
        Some(_) if matches!(handled, Handled::Reply(Err(_))) => handled,
        Some(a) => Handled::Reply(Err(alert_failure(&a))),
        None => handled,
    };
    recorded(handled, id, args, doc, cx)
}

/// `handled` of command `id`, with what it wrote recorded for the
/// request's entry (`:293-309`): its path now when it succeeded at once,
/// the files its job wrote when the job ends ([`job_ended`]).
fn recorded(
    handled: Handled,
    id: &str,
    args: &[(String, ArgValue)],
    doc: DocId,
    cx: &mut App,
) -> Handled {
    let Some(path) = outward_path(id, args) else {
        return handled;
    };
    match &handled {
        Handled::Reply(Ok(_)) => {
            // The request may have ended meanwhile; the file is then in
            // no entry.
            if let Some(s) = session_of(doc, cx) {
                let _ = s.co_producer_file(path);
            }
        }
        Handled::Job { doc, job, .. } => {
            let (doc, job) = (*doc, *job);
            AppState::global(cx).update(cx, |s, _| {
                if let Some(co) = s.co_producer.as_mut() {
                    co.outward_jobs.entry(doc).or_default().insert(job);
                }
            });
        }
        Handled::Reply(Err(_)) | Handled::Later(_) | Handled::Quit => {}
    }
    handled
}

/// Job `job` of `doc` ended, well or not (`:323-329`): the files an
/// outward job Co-Producer ran really wrote go in the request's entry,
/// once each, once per job.
pub fn job_ended(doc: DocId, job: u64, cx: &mut App) {
    let removed = AppState::global(cx).update(cx, |s, _| {
        let Some(co) = s.co_producer.as_mut() else {
            return false;
        };
        let Some(set) = co.outward_jobs.get_mut(&doc) else {
            return false;
        };
        let removed = set.remove(&job);
        if set.is_empty() {
            co.outward_jobs.remove(&doc);
        }
        removed
    });
    if !removed {
        return;
    }
    let Some(s) = session_of(doc, cx) else {
        return;
    };
    let Ok(row) = s.job(job) else {
        return;
    };
    // The request may have ended meanwhile; the files are then in no entry.
    for path in written(&row, s.as_ref()) {
        let _ = s.co_producer_file(path);
    }
}

fn written(row: &vizdaw_ffi::JobRow, s: &dyn vizdaw_app::DocSession) -> Vec<String> {
    let files = (row.kind == JobKindRow::Bounce).then(|| {
        s.bounce_result(row.id)
            .ok()
            .flatten()
            .map(|b| b.files.into_iter().map(|f| f.path).collect())
            .unwrap_or_default()
    });
    rules::written(row, files)
}

// ---------------------------------------------------------------------
// Apply (Ruling 11)

/// `co_producer.apply` (`:101-105,677-703`): one sheet per document; a
/// bad token or a preview that needs no yes runs at once with no
/// approval; a standing approval runs it as standing; otherwise the sheet
/// opens and the call waits for it.
fn apply_call(
    entry: &WindowEntry,
    token: &str,
    plan: Vec<PlannedRow>,
    client: Option<&str>,
    peer: Option<PeerRow>,
    cx: &mut App,
) -> Answer {
    let doc = entry.doc;
    let stamp = stamp_now(cx);
    let decided = AppState::global(cx).update(cx, |s, cx| {
        let s = &mut *s;
        let Some(co) = s.co_producer.as_mut() else {
            return Err(ControlError::new(
                ErrorCode::Unavailable,
                "Co-Producer is not set up.",
            ));
        };
        let Some(d) = s.store.document_mut(doc) else {
            return Err(no_document());
        };
        let r = approve(
            co,
            d,
            doc,
            token.to_owned(),
            plan.clone(),
            stamp.clone(),
            client,
            peer.as_ref(),
        );
        cx.notify();
        r
    });
    match decided {
        Err(e) => now(Err(e)),
        Ok(Approve::Run(approval)) => now(apply_plan(token, &plan, doc, &stamp, approval, cx)),
        Ok(Approve::Wait) => {
            // The sheet shows itself; VizDAW asks for the composer's
            // attention, once (`SheetApprover.ask`).
            crate::sheets::co_producer_approval::ask(cx);
            Answer::Later(Later::Approval {
                doc,
                preview: token.to_owned(),
                outcome: None,
            })
        }
    }
}

/// Runs the apply the composer allowed on VizDAW's sheet with the
/// sheet's approval, in one stretch, and answers its call directly: the
/// outcome never goes back into `waiting`. The approval sheet's Allow
/// calls this with the wait `respond_to` handed back. Answers the outcome
/// too.
pub(crate) fn apply_allowed(w: ApprovalWait, cx: &mut App) -> Result<Value, ControlError> {
    let outcome = apply_plan(
        &w.token,
        &w.plan,
        w.doc,
        &w.stamp,
        CoProducerApproval::Sheet,
        cx,
    );
    if cx.has_global::<PendingList>() {
        for p in &mut cx.global_mut::<PendingList>().0 {
            if let Later::Approval {
                doc,
                preview,
                outcome: slot @ None,
            } = &mut p.kind
                && *doc == w.doc
                && *preview == w.token
            {
                *slot = Some(outcome.clone());
                break;
            }
        }
    }
    outcome
}

/// Enter, take, every planned command, leave: one stretch (`:186-216`).
/// A command that fails stops the rest, and every command has its line.
fn apply_plan(
    token: &str,
    plan: &[PlannedRow],
    doc: DocId,
    stamp: &str,
    approval: CoProducerApproval,
    cx: &mut App,
) -> Result<Value, ControlError> {
    let Some(s) = session_of(doc, cx) else {
        return Err(no_document());
    };
    s.co_producer_enter(stamp.to_owned())
        .map_err(|e| failure(&e))?;
    let ran = take_and_run(token, plan, doc, approval, &s, cx);
    s.co_producer_leave();
    let results = ran?;
    Ok(result_json(&ControlResult::CoProducerApplied {
        doc: doc_id(doc),
        results,
        undo_label: undo_label(doc, cx),
    }))
}

/// The version of `doc`'s snapshot.
fn version_of(doc: DocId, cx: &App) -> Option<u64> {
    let store = &AppState::global(cx).read(cx).store;
    store.document(doc).map(|d| d.snapshot().version)
}

fn take_and_run(
    token: &str,
    plan: &[PlannedRow],
    doc: DocId,
    approval: CoProducerApproval,
    s: &std::sync::Arc<dyn vizdaw_app::DocSession>,
    cx: &mut App,
) -> Result<Vec<String>, ControlError> {
    s.co_producer_take(token.to_owned(), plan.to_vec(), approval)
        .map_err(|e| failure(&e))?;
    let entry = AppState::global(cx).read(cx).window_of(doc).cloned();
    let mut results = Vec::with_capacity(plan.len());
    let mut failed = false;
    for p in plan {
        if failed {
            results.push(format!("{}: {NOT_RUN}", p.id));
            continue;
        }
        let version = version_of(doc, cx);
        let outcome = match (&entry, args_of(p)) {
            (_, Err(e)) => Err(failure(&e).message),
            (None, _) => Err(NO_DOCUMENT.to_owned()),
            (Some(entry), Ok(args)) => match command_in(&p.id, &args, entry, cx) {
                Handled::Reply(Err(e)) => Err(e.message),
                _ => Ok(()),
            },
        };
        match outcome {
            Ok(()) => {
                let app = AppState::global(cx).read(cx);
                let looper = app.store.document(doc).zip(args_of(p).ok());
                let asked = looper.and_then(|(d, args)| d.looper_asked(&p.id, &args));
                let asked = asked.or(vizdaw_app::bounce_in_place::asked_text(&p.id));
                let mut line = format!("{}: {}", p.id, asked.unwrap_or("done"));
                // What the edit left as it was, or had to change besides.
                let now = app.store.document(doc).map(|d| d.snapshot());
                if let Some(s) = now.filter(|s| Some(s.version) != version)
                    && !s.edit_notes.is_empty()
                {
                    line = format!("{line}. {}", vizdaw_app::document::sentences(&s.edit_notes));
                }
                results.push(line);
            }
            Err(m) => {
                failed = true;
                results.push(format!("{}: {m}", p.id));
            }
        }
    }
    Ok(results)
}

// ---------------------------------------------------------------------
// The one-call export (plan 8c Ruling 1)

/// `co_producer.export` (`:340-360`): enter, the core's plan (the app's
/// date), the plan's one command as the menus run it, leave. A command
/// that does not start drops the folder while it is empty. The answer
/// comes when the job ends.
fn export(
    entry: &WindowEntry,
    what: ExportWhatRow,
    parent: Option<String>,
    strips: Option<Vec<u64>>,
    cx: &mut App,
) -> Answer {
    let doc = entry.doc;
    let Some(s) = session_of(doc, cx) else {
        return now(Err(no_document()));
    };
    let stamp = stamp_now(cx);
    if let Err(e) = s.co_producer_enter(stamp.clone()) {
        return now(Err(failure(&e)));
    }
    let answer = (|| {
        let plan = match s.co_producer_export_plan(what, stamp[..10].to_owned(), parent, strips) {
            Ok(p) => p,
            Err(e) => return now(Err(failure(&e))),
        };
        let alerts_before = AlertMark::now(doc, cx);
        let started = match validated(&plan.id, &plan.args) {
            Ok(args) => command_in(&plan.id, &args, entry, cx),
            Err(e) => Handled::Reply(Err(failure(&e))),
        };
        if matches!(started, Handled::Reply(Err(_))) {
            let _ = s.co_producer_drop_export(plan.folder.clone());
        }
        match started {
            Handled::Job { doc, job, .. } => Answer::Later(Later::Export {
                doc,
                job,
                folder: plan.folder,
                alerts_before,
            }),
            other => Answer::Now(other),
        }
    })();
    s.co_producer_leave();
    answer
}

/// The export's answer once its job ended (`:387-420`), or None while it
/// runs: a failure alert it left is its failure and is taken, and its
/// files are recorded either way.
fn export_step(
    doc: DocId,
    job: u64,
    folder: &str,
    alerts_before: &AlertMark,
    expired: bool,
    cx: &mut App,
) -> Option<Result<Value, ControlError>> {
    let app = AppState::global(cx);
    let read = {
        let s = app.read(cx);
        let Some(d) = s.store.document(doc) else {
            job_ended(doc, job, cx);
            return Some(Err(ControlError::new(
                ErrorCode::NoDocument,
                "the document closed",
            )));
        };
        d.session().job(job).map(|row| {
            let answer = d.job_answer(&row);
            (row, answer)
        })
    };
    let (row, answer) = match read {
        Ok(r) => r,
        Err(VizError::Busy { .. }) if !expired => return None,
        Err(_) => {
            job_ended(doc, job, cx);
            return Some(Err(ControlError::new(
                ErrorCode::Failed,
                "the job is unknown",
            )));
        }
    };
    let refresh_after = |cx: &mut App| {
        app.update(cx, |s, cx| {
            s.store.with_document(doc, |d, _| d.refresh_after_job());
            cx.notify();
        });
    };
    match answer {
        JobAnswer::Wait if !expired => None,
        JobAnswer::Wait => {
            job_ended(doc, job, cx);
            Some(Err(ControlError::new(
                ErrorCode::Timeout,
                jobs::expired_message(&row),
            )))
        }
        JobAnswer::Ok(_) => {
            refresh_after(cx);
            job_ended(doc, job, cx);
            if let Some(a) = alerts_before.take_new(doc, cx) {
                return Some(Err(alert_failure(&a)));
            }
            let written = session_of(doc, cx)
                .map(|s| written(&row, s.as_ref()))
                .unwrap_or_default();
            Some(Ok(result_json(&ControlResult::CoProducerExported {
                doc: doc_id(doc),
                folder: folder.to_owned(),
                written,
                summary: REPORTED
                    .contains(&row.kind)
                    .then(|| row.report.as_ref().map(|r| r.summary.clone()))
                    .flatten(),
            })))
        }
        JobAnswer::Failed(message) => {
            refresh_after(cx);
            let _ = alerts_before.take_new(doc, cx);
            job_ended(doc, job, cx);
            Some(Err(ControlError::new(ErrorCode::Failed, message)))
        }
    }
}

// ---------------------------------------------------------------------
// Starter projects (plan 8e Ruling 5)

/// `co_producer.starter {spec}` (`:542-580`): a new untitled song in the
/// default format, made with no alert; in it "start <title>" is begun,
/// entered, built, left and ended in one stretch. Only then does its
/// window open. A refusal closes the new song with no sheet and no save
/// question. One at a time.
fn starter(spec: &str, cx: &mut App) -> Answer {
    let app = AppState::global(cx);
    let busy = app
        .read(cx)
        .co_producer
        .as_ref()
        .is_some_and(|co| co.starter.is_some());
    if busy {
        return now(Err(ControlError::new(ErrorCode::Busy, STARTER_BUSY)));
    }
    let Some(title) = starter_title(spec) else {
        return now(Err(ControlError::new(
            ErrorCode::InvalidParams,
            STARTER_NOT_OBJECT,
        )));
    };
    // File › New's failure is the call's, and posts no alert (Swift
    // `newProjectQuietly`): the store's alert is taken back at once.
    let before = AlertMark::store(cx);
    let made = app.update(cx, |s, cx| {
        cx.notify();
        let format = s.store.default_format();
        s.store.new_project(format)
    });
    let Some(id) = made else {
        let message = before
            .take_new_store(cx)
            .map_or_else(|| rules::NO_NEW_SONG.to_owned(), |a| a.message);
        return now(Err(ControlError::new(ErrorCode::Failed, message)));
    };
    let Some(s) = session_of(id, cx) else {
        return now(Err(ControlError::new(
            ErrorCode::Failed,
            rules::NO_NEW_SONG,
        )));
    };
    let stamp = stamp_now(cx);
    let built = (|| {
        s.co_producer_begin(format!("start {title}"))?;
        s.co_producer_set_stamp(stamp.clone())?;
        s.co_producer_enter(stamp.clone())?;
        let row = s.co_producer_starter(spec.to_owned());
        s.co_producer_leave();
        let row = row?;
        // A refused end would leave the song with its request open.
        s.co_producer_end()?;
        Ok::<_, VizError>(row)
    })();
    let row = match built {
        Ok(row) => row,
        Err(e) => {
            // No window was opened: the song goes quietly.
            files::close_windows(id, cx);
            return now(Err(failure(&e)));
        }
    };
    refresh(id, cx);
    app.update(cx, |s, _| {
        if let Some(co) = s.co_producer.as_mut() {
            co.starter = Some(id);
        }
    });
    let mut shown = false;
    show_starter(id, &mut shown, cx);
    Answer::Later(Later::Starter {
        doc: id,
        row: Box::new(row),
        shown,
    })
}

/// Opens the starter's window once (unless held).
fn show_starter(doc: DocId, shown: &mut bool, cx: &mut App) {
    let held = cx.try_global::<HoldStarterWindows>().is_some_and(|h| h.0);
    if *shown || held {
        return;
    }
    *shown = true;
    let app = AppState::global(cx);
    let _ = DocumentWindow::open(&app, doc, cx);
}

/// The starter's answer once song `doc`'s window is up (`:584-601`), or
/// None until then; the next starter may then begin.
fn starter_step(
    doc: DocId,
    row: &CoProducerStarterRow,
    shown: &mut bool,
    expired: bool,
    cx: &mut App,
) -> Option<Result<Value, ControlError>> {
    let app = AppState::global(cx);
    let clear = |cx: &mut App| {
        app.update(cx, |s, _| {
            if let Some(co) = s.co_producer.as_mut() {
                co.starter = None;
            }
        })
    };
    if app.read(cx).store.document(doc).is_none() {
        clear(cx);
        return Some(Err(ControlError::new(
            ErrorCode::NoDocument,
            NEW_SONG_CLOSED,
        )));
    }
    show_starter(doc, shown, cx);
    if let Some(w) = app.read(cx).window_of(doc).map(|w| number(w.handle)) {
        clear(cx);
        return Some(Ok(result_json(&ControlResult::CoProducerStarter {
            doc: doc_id(doc),
            window: w,
            row: row.clone(),
        })));
    }
    if !expired {
        return None;
    }
    clear(cx);
    // The song goes quietly, as a refused build's does.
    files::close_windows(doc, cx);
    Some(Err(ControlError::new(
        ErrorCode::Timeout,
        NEW_SONG_NO_WINDOW,
    )))
}

// ---------------------------------------------------------------------
// Alerts (Ruling P8)

/// The alerts showing at one moment: the store's and a document's own.
#[derive(Debug, Clone, Default)]
pub(crate) struct AlertMark(Vec<u64>);

impl AlertMark {
    /// The store's alerts and `doc`'s own, now.
    pub(crate) fn now(doc: DocId, cx: &App) -> Self {
        let s = AppState::global(cx).read(cx);
        let mut ids: Vec<u64> = s.store.alerts().map(|(_, a)| a.id).collect();
        if let Some(a) = s.store.document(doc).and_then(|d| d.alert.as_ref()) {
            ids.push(a.id);
        }
        Self(ids)
    }

    /// The store's alerts, now.
    fn store(cx: &App) -> Self {
        Self(
            AppState::global(cx)
                .read(cx)
                .store
                .alerts()
                .map(|(_, a)| a.id)
                .collect(),
        )
    }

    /// The first alert of `doc` or the store that was not showing then,
    /// cleared, so no sheet opens for it. Never a notice (the launch's
    /// Recovered Recordings, `post_notice`): no job raised it, and it
    /// waits for the user.
    pub(crate) fn take_new(&self, doc: DocId, cx: &mut App) -> Option<AlertItem> {
        AppState::global(cx).update(cx, |s, cx| {
            if let Some(d) = s.store.document_mut(doc)
                && d.alert.as_ref().is_some_and(|a| !self.0.contains(&a.id))
            {
                cx.notify();
                return d.alert.take();
            }
            let id = s
                .store
                .alerts()
                .map(|(_, a)| a.id)
                .find(|id| !self.0.contains(id) && !s.store.is_notice(*id))?;
            cx.notify();
            s.store.take_alert_id(id)
        })
    }

    fn take_new_store(&self, cx: &mut App) -> Option<AlertItem> {
        AppState::global(cx).update(cx, |s, cx| {
            let id = s
                .store
                .alerts()
                .map(|(_, a)| a.id)
                .find(|id| !self.0.contains(id) && !s.store.is_notice(*id))?;
            cx.notify();
            s.store.take_alert_id(id)
        })
    }
}

/// An alert as a call's failure: "<title>: <message>" (Swift
/// `ControlFailure.alert`).
pub(crate) fn alert_failure(a: &AlertItem) -> ControlError {
    let message = if a.message.is_empty() {
        a.title.clone()
    } else {
        format!("{}: {}", a.title, a.message)
    };
    ControlError::new(ErrorCode::Failed, message)
}

// ---------------------------------------------------------------------
// Requests and the switch

/// The app quits (`S/VizDAWApp.swift:327-331`, `CoProducerSettings.quit`):
/// before any document closes, the server stops (its waiting calls hear
/// `shutting_down`) and every request ends, every open approval sheet a
/// no, so no later Allow applies what its caller was never answered. The
/// off marker and the saved switch stay as they are.
pub fn quit(cx: &mut App) {
    let was_on = AppState::global(cx).update(cx, |s, _| {
        s.co_producer.as_mut().is_some_and(|co| co.settings.quit())
    });
    if was_on {
        stop(cx);
    }
    // Time counting writes what is pending; the open block is dropped
    // (Swift: `MetricsProbe.stop()`, then `coProducerMetrics.quit()`).
    crate::co_producer::probe::quit(cx);
    tidy(true, cx);
}

/// Every document's request (`:441-453`): ended when idle for
/// [`IDLE_MS`], or, when `all` (the switch went off), ended now, every
/// open sheet a no. A document whose sheet is open is not idle.
pub fn tidy(all: bool, cx: &mut App) {
    let app = AppState::global(cx);
    let docs: Vec<DocId> = {
        let s = app.read(cx);
        let mut d: Vec<DocId> = s.windows().iter().map(|w| w.doc).collect();
        d.sort();
        d.dedup();
        d
    };
    app.update(cx, |s, cx| {
        let s = &mut *s;
        let Some(co) = s.co_producer.as_mut() else {
            return;
        };
        if all {
            refuse_all(co, &mut s.store);
        }
        for id in docs {
            if !all && active_wait(co, id).is_some() {
                continue;
            }
            let Some(d) = s.store.document_mut(id) else {
                continue;
            };
            let session = d.session().clone();
            let ended = if all {
                session.co_producer_request().is_some() && session.co_producer_end().is_ok()
            } else {
                session.co_producer_idle(IDLE_MS).is_some()
            };
            if ended {
                refresh_model(d);
            }
        }
        cx.notify();
    });
}

/// The developer channel's Co-Producer settings (`:467-494`): the switch,
/// time counting and Delete All Time Records. The switch turning off
/// stops the server and ends every request and sheet. None for any other
/// id.
pub fn run_app_wide(
    id: &str,
    args: &[(String, ArgValue)],
    cx: &mut App,
) -> Option<Result<Value, ControlError>> {
    if !APP_WIDE_IDS.contains(&id) {
        return None;
    }
    let ran = AppState::global(cx).update(cx, |s, cx| {
        cx.notify();
        let s = &mut *s;
        match s.co_producer.as_mut() {
            Some(co) => rules::run_app_wide(id, args, co, &mut s.prefs),
            None => Some(Err(ControlError::new(
                ErrorCode::Unavailable,
                "Co-Producer is not set up.",
            ))),
        }
    })?;
    Some(ran.map(|ran| {
        if ran.did_turn_off {
            stop(cx);
            tidy(true, cx);
        }
        json!({
            "command": id, "doc": Value::Null, "window": Value::Null,
            "undo": ran.undo, "status": ran.status,
        })
    }))
}

/// The developer channel's `settings.co_producer_answer` (the sheet's
/// test hook: an allowed wait runs with the sheet's approval) and
/// `automation.write` (on the window's document).
pub fn developer(
    id: &str,
    args: &[(String, ArgValue)],
    window: Option<&WindowRef>,
    cx: &mut App,
) -> Handled {
    if id == ANSWER_HOOK {
        return Handled::Reply(answer_sheet(args, window, cx));
    }
    let entry = match target(window, cx) {
        Ok(e) => e,
        Err(e) => return Handled::Reply(Err(e)),
    };
    let doc = entry.doc;
    let ran = AppState::global(cx).update(cx, |s, cx| {
        cx.notify();
        s.store.with_document(doc, |d, _| {
            d.set_status(None);
            vizdaw_app::creative::run(id, args, d)
        })
    });
    Handled::Reply(match ran {
        Some(Ok(ran)) => Ok(ran_json(id, doc, &entry, ran.undo, ran.status)),
        Some(Err(e)) => Err(e),
        None => Err(no_document()),
    })
}

fn answer_sheet(
    args: &[(String, ArgValue)],
    window: Option<&WindowRef>,
    cx: &mut App,
) -> Result<Value, ControlError> {
    let doc = target(window, cx).ok().map(|e| e.doc);
    let answered = AppState::global(cx).update(cx, |s, cx| {
        cx.notify();
        let s = &mut *s;
        let Some(co) = s.co_producer.as_mut() else {
            return Err(ControlError::not_allowed("test hook"));
        };
        answer_hook(co, args, doc, doc.and_then(|d| s.store.document_mut(d)))
    })?;
    let (asked, allowed) = answered;
    if let Some(w) = allowed {
        let _ = apply_allowed(w, cx);
    }
    Ok(asked)
}
