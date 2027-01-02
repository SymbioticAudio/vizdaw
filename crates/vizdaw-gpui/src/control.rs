//! The control channel (spec `docs/superpowers/specs/2026-10-18-control-
//! channel-design.md`) in the GPUI app: `core_control::Server` on the
//! `--control` socket, pumped on a GPUI timer from the main thread without
//! blocking, at most [`MAX_CALLS_PER_TICK`] calls a tick so a burst cannot
//! stall drawing.
//!
//! Slices 1 to 3 answer `app.new_demo`, `app.open`, `app.quit`,
//! `command.run` for `file.new`, `file.close` (never asks), `file.save`,
//! `file.save_as`, the transport commands, `ui.set_transport_bar`,
//! `ui.reset_transport_bar` and the document commands (`edit.undo`,
//! `edit.redo`, the Track menu), `state.get` `transport`, `windows`,
//! `document` and `editor` (`step` and the transport marks come with
//! their slices); slice 4 adds `editors.snap`, `editors.list`,
//! `editors.close_detail`, `ui.toggle_bottom`, `state.get selection`, the
//! detail kind's `wait` and `ui.click` at a point. `ui.tree`, `ui.click` (an element or a point,
//! with modifiers and a count), `ui.key`, `ui.screenshot` and `wait`.
//! Slice 6a adds the main views and panes (`ui.view_*`, `ui.toggle_*`,
//! `ui.pane`), `automation.set_mode|gesture|release_all`, `mixer.new_bus`
//! and `state.get mixer|layout|automation`; `window.mixer` opens the
//! document's Mixer window (or brings it to the front), which
//! `state.get windows` lists with kind `mixer` and every window call can
//! name by its number. With `VIZDAW_FRAME_STATS` set (a measurement
//! build's switch, see [`crate::frame_stats`]) each `state.get windows`
//! row carries the window's `frames` since the last read.
//! Host H2 adds the plug-in windows (kind `plugin`, titled "‹strip› —
//! ‹plug-in›") and the Built-in Synth windows (kind `other`) to
//! `state.get windows`; `ui.tree`, `ui.click`, `ui.key` and `ui.screenshot`
//! reach them by their number.
//! Slice 7a adds the File commands (see [`files`]): the new projects and
//! demos (`app.new_demo {audio}` too), `file.open` and `app.open` with
//! their recovery answers, `file.open_copy`, the imports, exports,
//! checks, bounce, project settings, convert and relink, whose job
//! replies wait for the job's end, and `state.get media|project`.
//! Slice 8a adds recording and step entry: Record, its loop passes,
//! Record Options (`record.set`), `record.recover` (never the Recovered
//! Recordings alert), the click, arming, the locators, the marker
//! chores, `midi.inject` and the `step.*` commands; `state.get
//! record|input`, step entry and the transport marks in `state.get
//! editor`, the click in `state.get transport`; `ui.key` finds step
//! entry's keys while it is on. Slice 10q adds `ui.drag`, sent whole in
//! one tick. Everything else answers `unavailable`.
//!
//! A `wait` is not answered in the tick it is taken unless it already
//! holds: it joins a list the pump checks every tick against fresh facts,
//! answering it once it holds or its time is up. Pending waits take no
//! share of a tick's [`MAX_CALLS_PER_TICK`] calls.
//!
//! Calls are handled in the pump's own top-level update, never inside
//! `AppState::update` or a window's update, so a call may open windows and
//! update window handles directly (GPUI panics on, or refuses, a nested
//! one). Every other call is answered in the tick it is taken; `app.quit` is
//! answered first and the app quits once that update has ended
//! (`cx.defer`); the server is stopped while quitting so the reply is
//! written before the process goes.

use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use core_control::bindings::{self, Chord, KeyPlace};
use core_control::keys::{self, KeyStroke};
use core_control::params::WindowRef;
use core_control::registry::ArgValue;
use core_control::request::{Button, Command, Pointer, StateTarget};
use core_control::server::Call;
use core_control::wait::{self, DocFacts, Facts, WaitCondition};
use core_control::{Config, ControlError, ErrorCode, Server, StartError};
use gpui::{
    AnyWindowHandle, App, Global, KeyUpEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point, WindowHandle,
};
use serde_json::{Value, json};
use vizdaw_app::audio_prefs;
use vizdaw_app::commands::{
    self, APP_COMMANDS, LANE_INPUT_COMMANDS, MODIFY_COMMANDS, RECORD_COMMANDS, TRANSPORT_COMMANDS,
};
use vizdaw_app::key_prefs as keys_prefs;
use vizdaw_app::step_entry::STEP_COMMANDS;
use vizdaw_app::surface_commands::{self, SURFACE_COMMANDS};
use vizdaw_app::{DocId, SaveAction};
use vizdaw_ffi::control::{
    AlertRow, ControlResult, DetailRow, EditorStateRow, TornRow, TransportMarksRow, result_json,
};

use crate::app_state::{AppState, WindowEntry, WindowKind};
use crate::menus;
use crate::registry::SharedRegistry;
use crate::shell::DocumentWindow;
use crate::transport_fields::NO_FIELDS;

pub mod co_producer;
pub(crate) mod files;
pub use files::{QuitsWithLastWindow, show_presets_folder};
mod measure;
#[cfg(test)]
mod tests;

thread_local! {
    static CHANNEL_CLICK: Cell<bool> = const { Cell::new(false) };
}

/// True while a `ui.click` or `ui.drag` from the control channel is being
/// delivered. A control whose mouse click opens a menu (which would track
/// modally in the app the channel drives) does something else for this
/// one: the Add Track row sets the status, a track header's row toggles
/// mute.
pub fn is_channel_click() -> bool {
    CHANNEL_CLICK.with(Cell::get)
}

/// Marks a channel click or drag for its life; cleared even if a handler
/// panics.
struct ChannelClick;

impl ChannelClick {
    fn begin() -> Self {
        CHANNEL_CLICK.with(|c| c.set(true));
        ChannelClick
    }
}

impl Drop for ChannelClick {
    fn drop(&mut self) {
        CHANNEL_CLICK.with(|c| c.set(false));
    }
}

/// The most calls one pump tick handles.
pub const MAX_CALLS_PER_TICK: usize = 16;

/// How often the pump runs: about once a frame.
pub const PUMP_INTERVAL: Duration = Duration::from_millis(16);

/// Where calls come from and replies go: the server, or a test's queue.
pub trait CallSource {
    /// The oldest call not answered yet.
    fn next_call(&self) -> Option<Call>;
    /// Answers call `token`; false when nobody waits for it any more.
    fn reply(&self, token: u64, outcome: Result<Value, ControlError>) -> bool;
    /// Where a `ui.screenshot` without `path` goes; `None`: a new file in
    /// the system's temporary folder.
    fn screenshot_path(&self) -> Option<PathBuf> {
        None
    }
    /// Whether a client still waits for call `token` (a pending `wait`
    /// whose client left is dropped).
    fn is_waiting(&self, _token: u64) -> bool {
        true
    }
    /// Gives call `token` `by` from now to be answered instead of the
    /// server's app timeout (a job's reply waits up to 600 s).
    fn extend(&self, _token: u64, _by: Duration) -> bool {
        true
    }
    /// Which channel the calls come on: each numbers its calls from 1, so
    /// a pending answer is checked only by its own channel's pump.
    fn tag(&self) -> SourceTag {
        SourceTag::Developer
    }
    /// Which server of its channel the calls come from: a restarted
    /// server numbers its calls from 1 again, so an answer kept for an
    /// earlier one is dropped, never given to a new call (Swift
    /// `Deferred.server`, `S/ControlChannel.swift:88-92`).
    fn epoch(&self) -> u64 {
        0
    }
    /// The front song's loopers, for the channel's command list.
    fn set_loopers(&self, _loopers: Vec<Value>) {}
    /// Whether the front song has a pattern, likewise.
    fn set_has_pattern(&self, _has: bool) {}
}

/// The channel a call came on (Swift `Deferred.server`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceTag {
    /// The developer control channel (`--control`).
    Developer,
    /// Co-Producer's socket ([`co_producer`]).
    CoProducer,
}

impl CallSource for Server {
    fn next_call(&self) -> Option<Call> {
        Server::next_call(self)
    }

    fn reply(&self, token: u64, outcome: Result<Value, ControlError>) -> bool {
        Server::reply(self, token, outcome)
    }

    fn screenshot_path(&self) -> Option<PathBuf> {
        Some(Server::screenshot_path(self))
    }

    fn is_waiting(&self, token: u64) -> bool {
        Server::is_waiting(self, token)
    }

    fn extend(&self, token: u64, by: Duration) -> bool {
        Server::extend(self, token, by)
    }
}

/// What [`handle`] made of a call.
#[derive(Debug, Clone, PartialEq)]
pub enum Handled {
    /// Answer this.
    Reply(Result<Value, ControlError>),
    /// Answer `{quitting: true}`, then quit without asking.
    Quit,
    /// Job `job` of `doc` started: answered when it ends (at most
    /// [`vizdaw_app::jobs::JOB_WAIT_MS`]).
    Job {
        command: String,
        doc: DocId,
        job: u64,
    },
    /// Work runs off the UI thread (a file read, a dry run): answered
    /// once it lands. The number is its generation.
    Later(u64),
}

/// What one pump tick did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Tick {
    /// Calls taken and answered.
    pub handled: usize,
    /// An `app.quit` was answered; the app quits once this update ends.
    pub quit: bool,
    /// `wait` calls still waiting after this tick.
    pub waiting: usize,
    /// Job replies and off-thread calls still waiting after this tick.
    pub deferred: usize,
}

/// The control channel is on (Swift `ControlChannel.active`): a server
/// was started, or calls were pumped. No prompt, sheet or offer shows
/// then; the channel answers and reports them.
#[derive(Default)]
struct ChannelOn(bool);

impl Global for ChannelOn {}

/// Whether the control channel is on ([`start`] ran, or [`pump`] did).
pub fn channel_on(cx: &App) -> bool {
    cx.try_global::<ChannelOn>().is_some_and(|c| c.0)
}

fn set_channel_on(cx: &mut App) {
    if !channel_on(cx) {
        cx.set_global(ChannelOn(true));
        // What may not show under the channel goes now.
        if let Some(app) = AppState::try_global(cx) {
            cx.notify(app.entity_id());
        }
    }
}

/// Takes and answers up to [`MAX_CALLS_PER_TICK`] calls, then checks the
/// pending waits. Call it from a top-level update (the pump timer's), not
/// from inside an entity's or a window's update.
pub fn pump(calls: &impl CallSource, cx: &mut App) -> Tick {
    set_channel_on(cx);
    let mut tick = Tick::default();
    while tick.handled < MAX_CALLS_PER_TICK && !tick.quit {
        let Some(call) = calls.next_call() else { break };
        tick.handled += 1;
        match &call.command {
            Command::Wait {
                condition,
                window,
                timeout_ms,
            } => start_wait(calls, call.token, condition, *window, *timeout_ms, cx),
            Command::UiScreenshot {
                window,
                path,
                scale,
                live,
            } => {
                let path = path.clone().or_else(|| calls.screenshot_path());
                let r = screenshot(window.as_ref(), path, *scale, *live, cx);
                calls.reply(call.token, r);
            }
            Command::CommandRun { id, args, window }
                if id.as_str() == vizdaw_app::destination_commands::MEASURE_RETURN =>
            {
                measure::start(calls, call.token, args, window.as_ref(), cx)
            }
            command => match handle(command, cx) {
                Handled::Reply(r) => {
                    calls.reply(call.token, r);
                }
                Handled::Quit => {
                    calls.reply(call.token, Ok(json!({ "quitting": true })));
                    tick.quit = true;
                    // After this update: the reply is on its way first.
                    cx.defer(crate::quit_now);
                }
                later => files::defer(calls, call.token, &later, cx),
            },
        }
    }
    if !tick.quit {
        check_waits(calls, cx);
        answer_questions(cx);
        files::check(calls, cx);
        measure::check(calls, cx);
        files::settle(cx);
    }
    tick.waiting = cx.try_global::<Waits>().map_or(0, |w| w.0.len());
    tick.deferred = files::deferred_count(cx) + measure::pending(cx);
    tick
}

/// The notes the channel took instead of asking (Swift
/// `ControlChannel.alerts`): `state.get windows` lists the last 20.
#[derive(Default)]
struct Notes(Vec<vizdaw_app::AlertItem>);

impl Global for Notes {}

/// The most notes kept.
const NOTES_KEPT: usize = 20;

/// Under the channel nothing asks: a return prompt is answered Cancel, a
/// crash question Cancel and an autosave question Open Last Saved; each
/// is noted.
fn answer_questions(cx: &mut App) {
    let app = AppState::global(cx);
    let notes = app.update(cx, |s, _| s.store.answer_for_channel());
    if notes.is_empty() {
        return;
    }
    for n in notes {
        note(n, cx);
    }
}

/// Keeps `item` for the channel to report instead of showing it (Swift
/// `ControlChannel.note`); the last [`NOTES_KEPT`] stay.
pub(crate) fn note(item: vizdaw_app::AlertItem, cx: &mut App) {
    core_fsafe::app_log!("alert {}: {}", item.title, item.message);
    let kept = &mut cx.default_global::<Notes>().0;
    kept.push(item);
    if kept.len() > NOTES_KEPT {
        let extra = kept.len() - NOTES_KEPT;
        kept.drain(..extra);
    }
}

/// A `wait` not answered yet.
pub(crate) struct PendingWait {
    token: u64,
    /// The channel it came on: only that channel's pump answers it.
    tag: SourceTag,
    /// The server of that channel it came from ([`CallSource::epoch`]).
    epoch: u64,
    condition: WaitCondition,
    window: Option<WindowRef>,
    started: Instant,
    timeout_ms: u64,
}

/// The waits the pump checks every tick.
#[derive(Default)]
struct Waits(Vec<PendingWait>);

impl Global for Waits {}

/// Takes a `wait`: a stale window number is `no_window` at once (for a
/// condition that reads a document); a condition that holds is answered
/// at once; else it waits in the list.
pub(crate) fn start_wait(
    calls: &impl CallSource,
    token: u64,
    condition: &WaitCondition,
    window: Option<WindowRef>,
    timeout_ms: u64,
    cx: &mut App,
) {
    if condition.needs_document()
        && let Some(WindowRef::Number(n)) = window
        && target(window.as_ref(), cx).is_err()
    {
        calls.reply(
            token,
            Err(ControlError::new(
                ErrorCode::NoWindow,
                format!("no VizDAW window {n}"),
            )),
        );
        return;
    }
    let pending = PendingWait {
        token,
        tag: calls.tag(),
        epoch: calls.epoch(),
        condition: condition.clone(),
        window,
        started: cx.background_executor().now(),
        timeout_ms,
    };
    let facts = facts(window.as_ref(), cx);
    if wait::met(condition, &facts) {
        calls.reply(token, Ok(waited(&pending, pending.started)));
        return;
    }
    cx.default_global::<Waits>().0.push(pending);
}

/// Answers every pending wait of `calls`' channel that holds now or whose
/// time is up; the other channel's are kept for its own pump. The facts
/// are read once per window the waits name.
pub(crate) fn check_waits(calls: &impl CallSource, cx: &mut App) {
    let Some(waits) = cx.try_global::<Waits>() else {
        return;
    };
    if waits.0.is_empty() {
        return;
    }
    let (tag, epoch) = (calls.tag(), calls.epoch());
    let (pending, mut kept): (Vec<_>, Vec<_>) = std::mem::take(&mut cx.global_mut::<Waits>().0)
        .into_iter()
        .partition(|w| w.tag == tag);
    // An earlier server's waits are dropped unanswered.
    let pending = pending.into_iter().filter(|w| w.epoch == epoch);
    let now = cx.background_executor().now();
    let mut seen: Vec<(Option<WindowRef>, Facts)> = Vec::new();
    for w in pending.filter(|w| calls.is_waiting(w.token)) {
        let f = match seen.iter().find(|(r, _)| *r == w.window) {
            Some((_, f)) => f.clone(),
            None => {
                let f = facts(w.window.as_ref(), cx);
                seen.push((w.window, f.clone()));
                f
            }
        };
        if wait::met(&w.condition, &f) {
            calls.reply(w.token, Ok(waited(&w, now)));
        } else if now.saturating_duration_since(w.started) >= Duration::from_millis(w.timeout_ms) {
            let e = ControlError::new(
                ErrorCode::Timeout,
                format!(
                    "{} did not happen within {} ms",
                    w.condition.describe(),
                    w.timeout_ms
                ),
            )
            .with_details(wait::timeout_details(&w.condition, w.timeout_ms, &f));
            calls.reply(w.token, Err(e));
        } else {
            kept.push(w);
        }
    }
    cx.global_mut::<Waits>().0.extend(kept);
}

/// Drops every pending wait of channel `tag` (its server stopped).
pub(crate) fn forget_waits(tag: SourceTag, cx: &mut App) {
    if let Some(w) = cx.try_global::<Waits>()
        && w.0.iter().any(|w| w.tag == tag)
    {
        cx.global_mut::<Waits>().0.retain(|w| w.tag != tag);
    }
}

/// A met wait's answer: `{condition, elapsed_ms}`.
fn waited(w: &PendingWait, now: Instant) -> Value {
    let ms = now.saturating_duration_since(w.started).as_millis();
    json!({ "condition": w.condition.name(), "elapsed_ms": u64::try_from(ms).unwrap_or(u64::MAX) })
}

/// What a wait reads now: the target document's transport (polled fresh)
/// and detail kind, the open documents and the windows' titles.
pub(crate) fn facts(window: Option<&WindowRef>, cx: &mut App) -> Facts {
    let app = AppState::global(cx);
    let doc = target(window, cx).ok().map(|e| e.doc);
    let document = doc.and_then(|doc| {
        app.update(cx, |s, cx| {
            if s.poll(doc) {
                cx.notify();
            }
        });
        let s = app.read(cx);
        let t = s.transport(doc)?.state();
        // The detail's kind, whether or not the bottom pane shows.
        let detail_kind = s.store.document(doc)?.detail_kind_name().into();
        Some(DocFacts {
            playing: t.playing,
            tick: t.tick,
            detail_kind,
        })
    });
    let s = app.read(cx);
    Facts {
        document,
        documents: u32::try_from(s.store.count()).unwrap_or(u32::MAX),
        window_titles: s
            .windows()
            .iter()
            .filter_map(|w| s.window_title(w))
            .collect(),
    }
}

/// Answers one call.
pub fn handle(command: &Command, cx: &mut App) -> Handled {
    match command {
        Command::AppQuit { discard } => quit(*discard, cx),
        // The approval sheet's test hook and the creative command
        // (slice 10l).
        Command::CommandRun { id, args, window }
            if co_producer::DEVELOPER_IDS.contains(&id.as_str()) =>
        {
            co_producer::developer(id, args, window.as_ref(), cx)
        }
        Command::CommandRun { id, args, window } if files::DOC_IDS.contains(&id.as_str()) => {
            match target(window.as_ref(), cx) {
                Ok(entry) => files::run(id, args, &entry, cx),
                Err(e) => Handled::Reply(Err(e)),
            }
        }
        Command::CommandRun { id, args, .. }
            if vizdaw_app::plugin_prefs::PLUGIN_COMMANDS.contains(&id.as_str()) =>
        {
            files::run_plugins(id, args, cx)
        }
        Command::CommandRun { id, args, window }
            if vizdaw_app::presets::IDS.contains(&id.as_str()) =>
        {
            match target(window.as_ref(), cx) {
                Ok(entry) => files::run_preset(id, args, &entry, cx),
                Err(e) => Handled::Reply(Err(e)),
            }
        }
        // A Region command: Reload's import is answered when it ends, as
        // `media.import`'s; so are To Track and Bounce in Place.
        Command::CommandRun { id, args, window }
            if menus::is_region(id)
                || id == "looper.to_track"
                || vizdaw_app::bounce_in_place::is_command(id) =>
        {
            let entry = match target(window.as_ref(), cx) {
                Ok(entry) => entry,
                Err(e) => return Handled::Reply(Err(e)),
            };
            match run_routed(id, args, &entry, cx) {
                Ok(commands::Ran { job: Some(job), .. }) => Handled::Job {
                    command: id.clone(),
                    doc: entry.doc,
                    job,
                },
                Ok(ran) => {
                    Handled::Reply(Ok(ran_json(id, entry.doc, &entry, ran.undo, ran.status)))
                }
                Err(e) => Handled::Reply(Err(e)),
            }
        }
        other => Handled::Reply(answer(other, cx)),
    }
}

fn answer(command: &Command, cx: &mut App) -> Result<Value, ControlError> {
    match command {
        Command::AppNewDemo { audio: true } => files::new_demo_audio(cx),
        Command::AppNewDemo { audio: false } => {
            let before = alert_id(cx);
            match crate::new_demo(cx) {
                Some(h) => opened(h, cx),
                None => Err(failure(before, "no demo was made", cx)),
            }
        }
        Command::AppOpen { path, answers } => {
            let doc = files::open_answered(path, answers, cx)?;
            let app = AppState::global(cx);
            let before = alert_id(cx);
            let h = match app
                .read(cx)
                .window_of(doc)
                .and_then(|w| w.document_window())
            {
                Some(h) => h,
                None => DocumentWindow::open(&app, doc, cx).map_err(|m| failure(before, &m, cx))?,
            };
            opened(h, cx)
        }
        Command::CommandRun { id, args, window } => {
            if let Some(r) = app_wide(id, args, cx) {
                return r;
            }
            let entry = match target(window.as_ref(), cx) {
                Ok(entry) => entry,
                // With no document, `surface.inject` and the learns still
                // check their arguments first (`M/SurfaceCommands.swift:102`).
                Err(e)
                    if window.is_none()
                        && e.code == ErrorCode::NoDocument
                        && SURFACE_COMMANDS.contains(&id.as_str()) =>
                {
                    let core = AppState::global(cx).read(cx).store.core();
                    return surface_commands::run_surface(id, args, None, core.as_ref())
                        .map(|_| Value::Null);
                }
                Err(e) => return Err(e),
            };
            run_command(id, args, &entry, cx)
        }
        Command::StateGet {
            target: StateTarget::Transport,
            window,
        } => {
            let entry = target(window.as_ref(), cx)?;
            transport_state(&entry, cx)
        }
        Command::StateGet {
            target: StateTarget::Windows,
            ..
        } => Ok(windows_state(cx)),
        Command::StateGet {
            target: StateTarget::Document,
            window,
        } => {
            let entry = target(window.as_ref(), cx)?;
            document_state(entry.doc, cx)
        }
        Command::StateGet {
            target: StateTarget::Editor,
            window,
        } => {
            let entry = target(window.as_ref(), cx)?;
            editor_state(entry.doc, cx)
        }
        Command::StateGet {
            target: StateTarget::Selection,
            window,
        } => {
            let entry = target(window.as_ref(), cx)?;
            selection_state(entry.doc, cx)
        }
        Command::StateGet {
            target: what @ (StateTarget::Mixer | StateTarget::Layout | StateTarget::Automation),
            window,
        } => {
            let entry = target(window.as_ref(), cx)?;
            mixer_state(*what, entry.doc, cx)
        }
        Command::StateGet {
            target: what @ (StateTarget::Media | StateTarget::Project),
            window,
        } => {
            let entry = target(window.as_ref(), cx)?;
            file_state(*what, entry.doc, cx)
        }
        Command::StateGet {
            target: what @ (StateTarget::Record | StateTarget::Input),
            window,
        } => {
            let entry = target(window.as_ref(), cx)?;
            record_state(*what, entry.doc, cx)
        }
        Command::StateGet {
            target: StateTarget::Regions { seq, lane },
            window,
        } => {
            let entry = target(window.as_ref(), cx)?;
            regions_state(entry.doc, *seq, *lane, cx)
        }
        Command::StateGet {
            target: StateTarget::Surfaces,
            window,
        } => surfaces_state(window.as_ref(), cx),
        Command::StateGet {
            target: StateTarget::AudioEditor,
            window,
        } => {
            let entry = target(window.as_ref(), cx)?;
            audio_editor_state(entry.doc, cx)
        }
        Command::UiTree { window, .. } => {
            let (handle, registry) = ui_window(window.as_ref(), cx)?;
            fresh_frame(handle, cx)?;
            let mut tree = registry.borrow().tree();
            tree["window"] = json!(number(handle));
            Ok(tree)
        }
        Command::UiClick {
            window,
            at: Pointer::Element(r),
            button,
            count,
            modifiers,
        } => {
            let (handle, registry) = ui_window(window.as_ref(), cx)?;
            click(handle, &registry, &r.id, *button, *count, *modifiers, cx)
        }
        Command::UiClick {
            window,
            at: Pointer::Point { x, y },
            button,
            count,
            modifiers,
        } => {
            let (handle, _) = ui_window(window.as_ref(), cx)?;
            fresh_frame(handle, cx)?;
            let at = gpui::point(gpui::px(*x as f32), gpui::px(*y as f32));
            click_at(handle, at, *button, *count, *modifiers, cx)
        }
        Command::UiDrag {
            window,
            from,
            to,
            steps,
            modifiers,
        } => {
            let (handle, registry) = ui_window(window.as_ref(), cx)?;
            drag(handle, &registry, from, to, *steps, *modifiers, cx)
        }
        Command::UiKey {
            window,
            focus,
            strokes,
        } => {
            let focus = focus.as_ref().map(|f| f.id.as_str());
            if let Some((handle, registry)) = app_window(window.as_ref(), cx)? {
                return manager_keys(handle, &registry, focus, strokes, cx);
            }
            let entry = target(window.as_ref(), cx)?;
            // The Select and Modify panel types into its fields, and its
            // Return is Apply: no stroke runs a document key there.
            if matches!(entry.kind, WindowKind::ModifyPanel | WindowKind::MediaPool) {
                let registry = entry.registry(cx).ok_or_else(gone)?;
                return manager_keys(entry.handle, &registry, focus, strokes, cx);
            }
            key_strokes(&entry, focus, strokes, cx)
        }
        Command::UiScreenshot {
            window,
            path,
            scale,
            live,
        } => screenshot(window.as_ref(), path.clone(), *scale, *live, cx),
        Command::ManualSearch { query, limit } => Ok(manual_search(query, *limit, cx)),
        _ => Err(not_yet("this command")),
    }
}

/// `manual.search` (Help slice Task 5): the embedded manual's hits for
/// `query`, each with its command's title and the key the live keymap
/// (the user's keys file and Settings > Keys edits included) gives it now,
/// `null` when the command is unbound. Reads only; no song is needed or
/// touched.
fn manual_search(query: &str, limit: u32, cx: &App) -> Value {
    let app = AppState::global(cx).read(cx);
    let keymap = app.keys.keymap();
    let in_song = app.store.in_song();
    let results: Vec<Value> = core_control::manual::search_beside(query, limit as usize, in_song)
        .into_iter()
        .map(|h| {
            let command = h.command.map(|id| {
                json!({
                    "id": id,
                    "title": core_control::registry::find(id).map_or(id, |c| c.title),
                    "keys": menus::key_text(id, keymap, cfg!(target_os = "macos")),
                })
            });
            json!({
                "page": h.page,
                "title": h.page_title,
                "section": h.section,
                "anchor": h.anchor,
                "excerpt": h.excerpt,
                "upcoming": h.upcoming,
                "command": command,
            })
        })
        .collect();
    json!({ "results": results })
}

/// `app.quit`: never loses an unsaved song unasked. Without `discard`,
/// unsaved changes answer `unsaved_changes` naming the songs, and nothing
/// is shown or closed. With it, or with nothing unsaved, quits at once.
fn quit(discard: bool, cx: &mut App) -> Handled {
    // A typed name is in the songs checked (and lost only with them).
    crate::commit_renames(cx);
    let unsaved: Vec<String> = {
        let s = AppState::global(cx);
        let s = s.read(cx);
        s.document_windows()
            .filter(|w| s.has_unsaved_changes(w.doc))
            .filter_map(|w| s.store.document(w.doc).map(|d| d.snapshot().title.clone()))
            .collect()
    };
    if !discard && !unsaved.is_empty() {
        return Handled::Reply(Err(ControlError::new(
            ErrorCode::UnsavedChanges,
            quit_refusal(&unsaved),
        )));
    }
    Handled::Quit
}

/// The `unsaved_changes` message (as the Swift app words it).
pub fn quit_refusal(titles: &[String]) -> String {
    let names = titles
        .iter()
        .map(|t| format!("\u{201c}{t}\u{201d}"))
        .collect::<Vec<_>>()
        .join(", ");
    let what = if titles.len() == 1 {
        "1 song has".to_owned()
    } else {
        format!("{} songs have", titles.len())
    };
    format!(
        "{what} unsaved changes: {names}. Save or close them first, or pass discard: true \
         (their changes are lost)."
    )
}

fn run_command(
    id: &str,
    args: &[(String, ArgValue)],
    entry: &WindowEntry,
    cx: &mut App,
) -> Result<Value, ControlError> {
    let app = AppState::global(cx);
    let doc = entry.doc;
    let before = alert_id(cx);
    let path = args.iter().find_map(|(k, v)| match (k.as_str(), v) {
        ("path", ArgValue::Text(p)) => Some(PathBuf::from(p)),
        _ => None,
    });
    // Gap slice Task 10: a keyboard slot the live keymap holds is refused
    // in the Key Slot sheet's words, as the sheet refuses it.
    if id == "sequence.set_key_slot"
        && let Some(e) = vizdaw_app::sequences::key_slot_refusal(args, app.read(cx).keys.keymap())
    {
        return Err(e);
    }
    match id {
        // Gap slice Task 19 (M6): the regions that use a media item, read
        // from the document; nothing changes.
        vizdaw_app::view::MEDIA_USERS => {
            let users = app
                .read(cx)
                .store
                .document(doc)
                .ok_or_else(closed)
                .and_then(|d| vizdaw_app::view::media_users(args, d))?;
            let mut out = ran_json(id, doc, entry, None, None);
            out["regions"] = users["regions"].clone();
            return Ok(out);
        }
        // A pattern as text, read from the document likewise.
        vizdaw_app::pattern_commands::GET => {
            let pattern = app
                .read(cx)
                .store
                .document(doc)
                .ok_or_else(closed)
                .and_then(|d| vizdaw_app::pattern_commands::get(args, d))?;
            let mut out = ran_json(id, doc, entry, None, None);
            out["pattern"] = pattern;
            return Ok(out);
        }
        // Close Detail Editor aimed at an editor window closes that window
        // too (owner ruling 2026-12-01).
        "editors.close_detail" if matches!(entry.kind, WindowKind::Editor(_)) => {
            let h = entry.document_window().ok_or_else(gone)?;
            h.update(cx, |v, window, cx| v.close_by_hand(window, cx))
                .map_err(|_| gone())?;
            return Ok(ran_json(id, doc, entry, None, None));
        }
        // The Modify commands run as the document's; a panel task opens
        // the panel afterwards.
        // The gap slice's new commands (the translator table's own,
        // `vizdaw_app::translated_commands::IDS`) run as the document's
        // too, as do the sequence adds (gap slice Task 10); they take named
        // targets, so no key runs them.
        _ if menus::routed(id)
            || MODIFY_COMMANDS.contains(&id)
            || vizdaw_app::translated_commands::IDS.contains(&id)
            || vizdaw_app::sequences::SEQUENCE_ADDS.contains(&id) =>
        {
            let ran = run_routed(id, args, entry, cx)?;
            return Ok(ran_json(id, doc, entry, ran.undo, ran.status));
        }
        // Record, step entry, the channel's record commands and the track
        // input edits run as the transport's: an alert they raise is the
        // call's failure, and the window reads the transport again (a step
        // moves it).
        _ if TRANSPORT_COMMANDS.contains(&id)
            || RECORD_COMMANDS.contains(&id)
            || LANE_INPUT_COMMANDS.contains(&id)
            || STEP_COMMANDS.contains(&id) =>
        {
            return run_transport(id, args, entry, cx);
        }
        // A key (`ui.key`) runs a File command without arguments: it asks
        // for its dialog, which is the answer. One that would start a job
        // or a background read is refused before it starts: nobody waits
        // for its reply.
        _ if files::DOC_IDS.contains(&id) => return files::run_now(id, args, entry, cx),
        // `surface.inject` and the learns, in the window's document; they
        // answer at once and raise no alert.
        _ if SURFACE_COMMANDS.contains(&id) => {
            let ran = app.update(cx, |s, cx| {
                cx.notify();
                let core = s.store.core();
                s.store.with_document(doc, |d, _| {
                    surface_commands::run_surface(id, args, Some(d), core.as_ref())
                })
            });
            let ran = ran.ok_or_else(closed)??;
            return Ok(ran_json(id, doc, entry, ran.undo, ran.status));
        }
        // Aimed at an editor window, it closes only that window, as its
        // close button does: the document stays (Ruling 10).
        "file.close" if matches!(entry.kind, WindowKind::Editor(_)) => {
            let h = entry.document_window().ok_or_else(gone)?;
            h.update(cx, |v, window, cx| v.close_by_hand(window, cx))
                .map_err(|_| gone())?;
            return Ok(ran_json(id, doc, entry, None, None));
        }
        "file.close" => {
            // Never asks (Swift `control_close_never_prompts`): the window
            // closes without its save prompt and the document goes, saved
            // or not. Aimed at the Mixer window, it is the document's own
            // window that closes; the Mixer window closes itself when it
            // sees its document gone.
            let own = app
                .read(cx)
                .window_of(doc)
                .map_or(entry.handle, |w| w.handle);
            own.update(cx, |_, window, _| window.remove_window())
                .map_err(|_| gone())?;
            app.update(cx, |s, cx| {
                s.close_document(doc);
                cx.notify();
            });
            return Ok(ran_json(id, doc, entry, None, None));
        }
        "file.save" | "file.save_as" => {
            let saved = match (id, path) {
                (_, Some(path)) => app.update(cx, |s, cx| {
                    cx.notify();
                    s.save_as(doc, &path)
                }),
                ("file.save", None) => match app.update(cx, |s, cx| {
                    cx.notify();
                    s.save(doc)
                }) {
                    SaveAction::Saved => Ok(()),
                    SaveAction::NeedsSaveAs => return Err(ControlError::dialog("Save", &["path"])),
                    SaveAction::Failed(m) | SaveAction::Refused(m) => Err(m),
                },
                _ => return Err(ControlError::dialog("Save", &["path"])),
            };
            if let Err(m) = saved {
                return Err(failure(before, &m, cx));
            }
        }
        _ => return Err(not_yet(&format!("command.run {id}"))),
    }
    if alert_id(cx) != before {
        return Err(failure(before, "the command failed", cx));
    }
    let undo = app
        .read(cx)
        .store
        .document(doc)
        .and_then(|d| d.snapshot().undo_label.clone());
    Ok(ran_json(id, doc, entry, undo, None))
}

/// Co-Producer's apply of `id`'s explicit-target form whose model edit is
/// the translator table's (`vizdaw_app::translated_commands::explicit`),
/// as its preview built it: one undo step, answered at once (gap slice
/// Task 8: `file.import_midi` onto a named track).
pub(super) fn run_translated(
    id: &str,
    args: &[(String, ArgValue)],
    entry: &WindowEntry,
    cx: &mut App,
) -> Result<Value, ControlError> {
    let app = AppState::global(cx);
    let doc = entry.doc;
    let before = alert_id(cx);
    let ran = app.update(cx, |s, cx| {
        cx.notify();
        s.store.with_document(doc, |d, _| {
            d.set_status(None);
            vizdaw_app::translated_commands::explicit(id, args, d)
        })
    });
    let ran = ran.ok_or_else(closed)??;
    if alert_id(cx) != before {
        return Err(failure(before, "the command failed", cx));
    }
    Ok(ran_json(id, doc, entry, ran.undo, ran.status))
}

/// A routed command (`menus::routed`) on `entry`'s document, as
/// `commands::run_in` runs it; what it asks the UI for (an editor window,
/// the Mixer window, the Modify panel) opens here. An alert it raised is
/// the call's failure.
fn run_routed(
    id: &str,
    args: &[(String, ArgValue)],
    entry: &WindowEntry,
    cx: &mut App,
) -> Result<commands::Ran, ControlError> {
    let app = AppState::global(cx);
    let doc = entry.doc;
    let before = alert_id(cx);
    let ran = app.update(cx, |s, cx| {
        cx.notify();
        // The nudges read the app's Settings › Editing steps, the Region
        // commands its crossfade and editor (slice 10g Ruling 7).
        let nudge = s.editing.nudge().clone();
        let region = s.region_prefs();
        // `with_document` starts a Normalize the command queued.
        s.store.with_document(doc, |d, _| {
            // A result's `status` is this command's own: what an earlier
            // action left is cleared first.
            d.set_status(None);
            d.set_nudge_settings(nudge);
            d.set_region_prefs(region);
            // Aimed at an editor window, an editor command acts on that
            // window (Ruling 2).
            commands::run_in(id, args, d, entry.kind.torn())
        })
    });
    let ran = ran.ok_or_else(closed)??;
    if alert_id(cx) != before {
        return Err(failure(before, "the command failed", cx));
    }
    if let Some(w) = ran.open_editor_window
        && crate::editor_windows::open_editor_window(doc, w, cx).is_none()
    {
        return Err(failure(before, "the window did not open", cx));
    }
    if ran.open_mixer_window {
        // Opened here, once: the key is not delivered to the window as
        // well (see `key_strokes`), so its binding does not open it again.
        if let Err(m) = DocumentWindow::open_mixer(&app, doc, cx) {
            return Err(failure(before, &m, cx));
        }
    }
    if ran.open_modify_panel {
        crate::modify_panel::open_modify_panel(doc, cx);
        if alert_id(cx) != before {
            return Err(failure(before, "the panel did not open", cx));
        }
    }
    if ran.open_media_pool {
        crate::media_pool::window::open_media_pool(doc, cx);
        if alert_id(cx) != before {
            return Err(failure(before, "the window did not open", cx));
        }
    }
    Ok(ran)
}

/// A command a surface's programmatic event asked for (`surface.inject`,
/// `midi.inject`), run as `command.run` runs it on `doc`'s window with no
/// arguments, so it opens no dialog (pre-flight I9). A failure is the
/// document's status line; a `Later` or `Job` is not waited on
/// (`S/VizDAWApp.swift:178-186`).
pub fn run_quietly(id: &str, doc: DocId, cx: &mut App) {
    let app = AppState::global(cx);
    let Some(n) = app.read(cx).window_of(doc).map(|w| number(w.handle)) else {
        return;
    };
    let command = Command::CommandRun {
        id: id.to_owned(),
        args: vec![],
        window: Some(WindowRef::Number(n)),
    };
    match handle(&command, cx) {
        Handled::Reply(Err(e)) => app.update(cx, |s, cx| {
            if let Some(d) = s.store.document_mut(doc) {
                d.set_status(Some(e.message));
            }
            cx.notify();
        }),
        Handled::Reply(Ok(_)) | Handled::Quit | Handled::Job { .. } | Handled::Later(_) => {}
    }
}

/// A `command.run` reply: `{command, doc, window, undo, status}`.
fn ran_json(
    id: &str,
    doc: DocId,
    entry: &WindowEntry,
    undo: Option<String>,
    status: Option<String>,
) -> Value {
    json!({
        "command": id,
        "doc": doc_id(doc),
        "window": number(entry.handle),
        "undo": undo,
        "status": status,
    })
}

/// A transport command on `entry`'s document, as `commands::run` runs it
/// for the channel: an alert it raised is the call's failure (and is not
/// left showing); the window reads the transport again; a field key's
/// field takes the keyboard.
fn run_transport(
    id: &str,
    args: &[(String, ArgValue)],
    entry: &WindowEntry,
    cx: &mut App,
) -> Result<Value, ControlError> {
    let app = AppState::global(cx);
    let doc = entry.doc;
    let before = alert_id(cx);
    let ran = app
        .update(cx, |s, cx| {
            cx.notify();
            s.store.with_document(doc, |d, _| {
                d.set_status(None);
                commands::run(id, args, d)
            })
        })
        .ok_or_else(closed)?;
    if alert_id(cx) != before {
        return Err(failure(before, "the command failed", cx));
    }
    let ran = ran?;
    // A plug-in window has no transport bar: its document's window reads
    // the transport again.
    let bar = entry
        .document_window()
        .or_else(|| {
            AppState::global(cx)
                .read(cx)
                .window_of(entry.doc)
                .and_then(|w| w.document_window())
        })
        .ok_or_else(gone)?;
    bar.update(cx, |v, window, cx| v.after_transport(window, cx))
        .map_err(|_| gone())?;
    if let Some(focus) = ran.focus {
        let field = focus.field();
        let shown = bar
            .update(cx, |v, window, cx| {
                let shown = v.transport_fields.shown().contains(&field);
                if shown {
                    v.begin_field(field, window, cx);
                }
                shown
            })
            .map_err(|_| gone())?;
        if !shown {
            return Err(ControlError::new(ErrorCode::Unavailable, NO_FIELDS));
        }
    }
    Ok(ran_json(id, doc, entry, ran.undo, ran.status))
}

/// The app-wide verb that opens the Plugin Manager.
const WINDOW_PLUGIN_MANAGER: &str = "window.plugin_manager";
/// Help › VizDAW Manual and Help › Search… (both open the Manual window).
const HELP_MANUAL: &str = "help.manual";
const HELP_SEARCH: &str = "help.search";
/// Show › (`help.show {command}`): points at the command, runs nothing.
const HELP_SHOW: &str = "help.show";
/// Help › Keyboard Shortcuts, its Edit in Settings › and its Print or Save
/// as PDF….
const HELP_SHORTCUTS: &str = "help.shortcuts";
const KEYS_EDIT: &str = "keys.edit";
const HELP_PRINT_SHORTCUTS: &str = "help.print_shortcuts";
/// Help › Save Log File….
const HELP_SAVE_LOG: &str = "help.save_log";

/// A command that needs no document window: `file.new`, the Plugin
/// Manager and the app-wide ones (`ui.set_transport_bar`,
/// `ui.reset_transport_bar`, answered with no `doc` or `window`, as
/// Swift's). `None` for any other.
fn app_wide(
    id: &str,
    args: &[(String, ArgValue)],
    cx: &mut App,
) -> Option<Result<Value, ControlError>> {
    if files::APP_IDS.contains(&id) {
        return Some(files::run_app(id, args, cx));
    }
    if id == WINDOW_PLUGIN_MANAGER {
        // Opens the one Plugin Manager or fronts it (Swift
        // `M/ControlCommands.swift:369-371`): answered with no document.
        if !args.is_empty() {
            return Some(Err(ControlError::params(id, "takes no parameters")));
        }
        crate::plugin_manager_window::open_plugin_manager(cx);
        return Some(Ok(json!({
            "command": id, "doc": Value::Null, "window": Value::Null,
            "undo": Value::Null, "status": Value::Null,
        })));
    }
    if matches!(id, HELP_MANUAL | HELP_SEARCH) {
        // Help slice Task 7: the one Manual window, opened or fronted,
        // at the page asked for or with the search field focused. Reads
        // only: answered with no document, and no song changes.
        let text = |name: &str| {
            args.iter().find_map(|(n, v)| match v {
                ArgValue::Text(t) if n == name => Some(t.clone()),
                _ => None,
            })
        };
        if id == HELP_MANUAL {
            let page = text("page");
            crate::manual_window::open_manual(page.as_deref(), cx);
        } else {
            let query = text("query");
            crate::manual_window::open_search(query.as_deref(), cx);
        }
        return Some(Ok(json!({
            "command": id, "doc": Value::Null, "window": Value::Null,
            "undo": Value::Null, "status": Value::Null,
        })));
    }
    if matches!(id, HELP_SHORTCUTS | KEYS_EDIT | HELP_PRINT_SHORTCUTS) {
        // Help slice Task 10: the one Keyboard Shortcuts window, opened or
        // fronted; Edit in Settings › opens Settings › Keys (the command
        // selected there from Task 11); printing writes the sheet and opens it (Task 12).
        // None changes a song: answered with no document.
        match id {
            HELP_SHORTCUTS => crate::shortcuts_window::open_shortcuts(cx),
            KEYS_EDIT => {
                let command = args.iter().find_map(|(n, v)| match v {
                    ArgValue::Text(t) if n == "command" => Some(t.as_str()),
                    _ => None,
                });
                crate::shortcuts_window::edit_keys(command, cx);
            }
            _ => {
                if let Err(e) = crate::shortcuts_window::print_shortcuts(cx) {
                    return Some(Err(e));
                }
            }
        }
        return Some(Ok(json!({
            "command": id, "doc": Value::Null, "window": Value::Null,
            "undo": Value::Null, "status": Value::Null,
        })));
    }
    if id == HELP_SAVE_LOG {
        let path = args.iter().find_map(|(n, v)| match v {
            ArgValue::Text(t) if n == "path" => Some(t.as_str()),
            _ => None,
        });
        let Some(path) = path else {
            return Some(Err(ControlError::params(id, "needs a path")));
        };
        return Some(
            crate::log_file::write_new(std::path::Path::new(path))
                .map(|()| {
                    json!({
                        "command": id, "doc": Value::Null, "window": Value::Null,
                        "undo": Value::Null, "status": format!("wrote {path}"),
                    })
                })
                .map_err(|e| {
                    ControlError::new(
                        ErrorCode::Unavailable,
                        format!("Could not write the log file: {e}."),
                    )
                }),
        );
    }
    if id == HELP_SHOW {
        // Help slice Task 9 (spec ruling 7): the menu at the item, a copy
        // of it, a flash or a line; answered with where, no song changed.
        let command = args.iter().find_map(|(n, v)| match v {
            ArgValue::Text(t) if n == "command" => Some(t.clone()),
            _ => None,
        });
        let Some(command) = command else {
            return Some(Err(ControlError::params(id, "needs a command")));
        };
        return Some(Ok(crate::help_show::show_command(&command, cx).json()));
    }
    if id == vizdaw_app::plugin_manager::SET_ENABLED {
        // Gap slice Task 17 (L3): the Plugin Manager's own switch, so
        // every open song reloads the plug-in at once; answered with no
        // document, as the window's verb.
        let app = AppState::global(cx);
        let ran = app.update(cx, |s, cx| {
            let s = &mut *s;
            let ran =
                vizdaw_app::plugin_manager::run_set_enabled(args, &mut s.app_plugins, &mut s.store);
            cx.notify();
            ran
        });
        return Some(ran.map(|()| {
            json!({
                "command": id, "doc": Value::Null, "window": Value::Null,
                "undo": Value::Null, "status": Value::Null,
            })
        }));
    }
    if id == vizdaw_app::plugin_manager::RESCAN {
        // Gap slice Task 19 (M5): the Plugin Manager's scan; it refreshes
        // the catalog and reloads nothing. Answered with no document.
        let app = AppState::global(cx);
        let ran = app.update(cx, |s, cx| {
            let ran = vizdaw_app::plugin_manager::run_rescan(args, &mut s.app_plugins);
            cx.notify();
            ran
        });
        return Some(ran.map(|status| {
            json!({
                "command": id, "doc": Value::Null, "window": Value::Null,
                "undo": Value::Null, "status": status,
            })
        }));
    }
    if let Some(r) = co_producer::run_app_wide(id, args, cx) {
        return Some(r);
    }
    if !APP_COMMANDS.contains(&id)
        && !keys_prefs::KEYS_COMMANDS.contains(&id)
        && !surface_commands::APP_WIDE.contains(&id)
    {
        return None;
    }
    let app = AppState::global(cx);
    let ran = app.update(cx, |s, cx| {
        let ran = if id == "audio.set" {
            let core = s.store.core();
            let ran = audio_prefs::run_audio_set(args, &mut s.audio, &mut s.prefs, core.as_ref());
            // A setting that took changes the record defaults too.
            s.store.set_record_defaults(s.audio.record_defaults());
            ran
        } else if id == "ui.theme" {
            s.run_ui_theme(args, cx)
        } else if surface_commands::APP_WIDE.contains(&id) {
            // `surface.add` and `surface.remove` change the app-wide
            // surfaces; the pickers mark their ports again.
            let core = s.store.core();
            let ran = surface_commands::run_surface(id, args, None, core.as_ref());
            if ran.is_ok() {
                s.store.refresh_claimed_ports();
            }
            ran
        } else if keys_prefs::KEYS_COMMANDS.contains(&id) {
            keys_prefs::run_keys(id, args, &mut s.keys, &mut s.prefs)
        } else {
            commands::run_app(id, args, &mut s.prefs)
        };
        // Every window draws its bar from the preferences.
        cx.notify();
        ran
    });
    // A load or a reset changed the keys: bind and show them again.
    if ran.is_ok() && matches!(id, "keys.load" | "keys.reset") {
        menus::rebind(cx);
    }
    Some(ran.map(|ran| {
        json!({
            "command": id, "doc": Value::Null, "window": Value::Null,
            "undo": ran.undo, "status": ran.status,
        })
    }))
}

/// `state.get document`, in the Swift app's fields: the latest snapshot,
/// the shown sequence and its lanes, markers and loop range, the
/// destinations, and the alert the window shows.
fn document_state(doc: DocId, cx: &App) -> Result<Value, ControlError> {
    let s = AppState::global(cx);
    let s = s.read(cx);
    let d = s.store.document(doc).ok_or_else(closed)?;
    let session = d.session();
    let selected_seq = d.selected_seq();
    let alert = d.alert.as_ref().or(s.store.alert()).map(|a| AlertRow {
        title: a.title.clone(),
        message: a.message.clone(),
    });
    Ok(result_json(&ControlResult::Document {
        doc: doc_id(doc),
        path: d.path().map(|p| p.to_string_lossy().into_owned()),
        snapshot: d.snapshot().clone(),
        selected_seq,
        lanes: d.lanes().to_vec(),
        markers: selected_seq
            .and_then(|q| session.markers(q).ok())
            .unwrap_or_default(),
        loop_range: selected_seq
            .and_then(|q| session.sequence_info(q).ok())
            .and_then(|i| i.loop_range),
        destinations: session.destinations().unwrap_or_default(),
        alert,
        read: session.document_read().map_err(read_error)?,
    }))
}

/// `state.get editor`, in the Swift shape (`ControlResult::Editor`): the
/// detail, the torn-off windows, the tool, the grid, no exact mode, whether
/// a drag is open and the status, step entry (`step`, `null` while off
/// or ended; its position read now) and the transport marks (locators,
/// punch points, punch and overdub; `transport` on the wire).
fn editor_state(doc: DocId, cx: &App) -> Result<Value, ControlError> {
    let s = AppState::global(cx);
    let s = s.read(cx);
    let d = s.store.document(doc).ok_or_else(closed)?;
    let row = |detail: &vizdaw_app::editor::DetailState| {
        let t = detail.target;
        let (start, end) = d.target_range(&t).unzip();
        DetailRow {
            kind: detail.kind.name().to_owned(),
            seq: t.seq(),
            lane: t.lane(),
            start,
            end,
        }
    };
    let detail = d.layout().detail.as_ref().map(row);
    // One row per torn-off window (`M/ControlCommands.swift:945`).
    let windows = d
        .layout()
        .windows
        .iter()
        .map(|w| TornRow {
            id: w.id.to_string(),
            detail: row(&w.detail),
        })
        .collect();
    let snap = d.layout().snap;
    let marks = &d.layout().transport;
    Ok(result_json(&ControlResult::Editor {
        doc: doc_id(doc),
        editor: EditorStateRow {
            detail,
            windows,
            tool: d.tool().name().to_owned(),
            snap_enabled: snap.enabled,
            snap_division: snap.division.name().to_owned(),
            exact_mode: d.editor().exact_mode(),
            gesture: d.gesture_open(),
            status: d.status().map(String::from),
            step: d.step_state_row(),
            marks: TransportMarksRow {
                locators: marks.locators.to_vec(),
                punch_in: marks.punch_in,
                punch_out: marks.punch_out,
                punch: marks.punch,
                overdub: marks.overdub,
            },
        },
    }))
}

/// `state.get mixer`, `layout` and `automation`, in the Swift shapes
/// (`ControlResult::{Mixer, Layout, Automation}`), the mixer and the
/// automation read fresh from the session: Busy is the call's `busy`,
/// another refusal its `failed`. The layout's left strip follows the
/// session's mixer and destinations (none when they cannot be read).
fn mixer_state(target: StateTarget, doc: DocId, cx: &App) -> Result<Value, ControlError> {
    let s = AppState::global(cx);
    let s = s.read(cx);
    let d = s.store.document(doc).ok_or_else(closed)?;
    let session = d.session();
    let read = read_error;
    let result = match target {
        StateTarget::Mixer => ControlResult::Mixer {
            doc: doc_id(doc),
            mixer: session.mixer().map_err(read)?,
        },
        StateTarget::Automation => ControlResult::Automation {
            doc: doc_id(doc),
            state: session.automation_state().map_err(read)?,
        },
        _ => {
            let strips = session.mixer().map(|m| m.strips).unwrap_or_default();
            let dests = session.destinations().unwrap_or_default();
            ControlResult::Layout {
                doc: doc_id(doc),
                layout: vizdaw_app::view::layout_row(d, &strips, &dests),
            }
        }
    };
    let mut json = result_json(&result);
    if target == StateTarget::Mixer {
        let l = session.loudness().map_err(read)?;
        // A tenth, as the strip shows.
        let tenth = |v: Option<f64>| v.map(|v| (v * 10.0).round() / 10.0);
        json["loudness"] = json!({
            "momentary_lufs": tenth(l.momentary), "short_term_lufs": tenth(l.short_term),
            "integrated_lufs": tenth(l.integrated), "true_peak_dbtp": tenth(l.true_peak),
        });
        // What the loops are and do.
        json["loopers"] = json!(d.loopers_json());
    }
    Ok(json)
}

/// `state.get media` (the pool, read fresh; none when it cannot be read)
/// and `state.get project` (the format and what does not match it; a
/// refused read is no state at all, Swift's "No document is open in that
/// window.").
fn file_state(target: StateTarget, doc: DocId, cx: &App) -> Result<Value, ControlError> {
    let s = AppState::global(cx);
    let s = s.read(cx);
    let d = s.store.document(doc).ok_or_else(closed)?;
    let session = d.session();
    let result = match target {
        StateTarget::Media => ControlResult::Media {
            doc: doc_id(doc),
            items: session.media().unwrap_or_default(),
        },
        _ => ControlResult::Project {
            doc: doc_id(doc),
            info: session.project_info().map_err(|_| {
                ControlError::new(ErrorCode::NoDocument, "No document is open in that window.")
            })?,
            song_info: session.song_info().map_err(read_error)?,
        },
    };
    Ok(result_json(&result))
}

/// `state.get regions` (gap slice Task 18): the regions and references of
/// `seq`'s tracks (or of track `lane`), read only. An unknown `seq` or
/// `lane` is a refusal naming the parameter.
fn regions_state(doc: DocId, seq: u64, lane: Option<u64>, cx: &App) -> Result<Value, ControlError> {
    let s = AppState::global(cx);
    let s = s.read(cx);
    let d = s.store.document(doc).ok_or_else(closed)?;
    let rows = d.session().regions(seq, lane).map_err(|e| match e {
        vizdaw_ffi::VizError::Model { message } => {
            ControlError::new(ErrorCode::InvalidParams, message)
        }
        _ => ControlError::new(ErrorCode::NoDocument, "No document is open in that window."),
    })?;
    Ok(result_json(&ControlResult::Regions {
        doc: doc_id(doc),
        seq,
        rows,
    }))
}

/// `state.get selection`: the time range, tracks and events selected.
fn selection_state(doc: DocId, cx: &App) -> Result<Value, ControlError> {
    let s = AppState::global(cx);
    let s = s.read(cx);
    let d = s.store.document(doc).ok_or_else(closed)?;
    Ok(result_json(&ControlResult::Selection {
        doc: doc_id(doc),
        selection: d.selection().clone(),
    }))
}

/// `state.get audio_editor` (plan 7c Ruling 10): the window's document's
/// editor, read only.
fn audio_editor_state(doc: DocId, cx: &App) -> Result<Value, ControlError> {
    let s = AppState::global(cx);
    let s = s.read(cx);
    let d = s.store.document(doc).ok_or_else(closed)?;
    Ok(result_json(&ControlResult::AudioEditor {
        doc: doc_id(doc),
        editor: d.audio_editor_state(),
    }))
}

/// `state.get transport`, read fresh.
fn transport_state(entry: &WindowEntry, cx: &mut App) -> Result<Value, ControlError> {
    let app = AppState::global(cx);
    let doc = entry.doc;
    app.update(cx, |s, cx| {
        if s.poll(doc) {
            cx.notify();
        }
    });
    let s = app.read(cx);
    let t = s
        .transport(doc)
        .ok_or_else(|| ControlError::new(ErrorCode::NoDocument, "the document is closed"))?
        .state();
    // The Swift shape, the click (`null` until the session says) with it.
    Ok(result_json(&ControlResult::Transport {
        doc: doc_id(doc),
        state: t.clone(),
    }))
}

/// `state.get record` (what recording is doing, read fresh from the
/// session, nothing else touched) and `state.get input` (what the input
/// offers, read fresh, and each channel's peak since the channel's last
/// read). The peaks come from the document's own hold, which the meters'
/// reads feed too, so neither reader loses a peak to the other. Busy is
/// the call's `busy`, another refusal its `failed`.
fn record_state(target: StateTarget, doc: DocId, cx: &mut App) -> Result<Value, ControlError> {
    let app = AppState::global(cx);
    app.update(cx, |s, _| {
        let d = s.store.document_mut(doc).ok_or_else(closed)?;
        let result = match target {
            StateTarget::Record => ControlResult::Record {
                doc: doc_id(doc),
                state: d.session().record_state().map_err(read_error)?,
            },
            _ => ControlResult::InputState {
                doc: doc_id(doc),
                info: d.session().input_info().map_err(read_error)?,
                levels: d.take_channel_levels().map_err(read_error)?,
            },
        };
        Ok(result_json(&result))
    })
}

/// `state.get surfaces` (`S/ControlChannel.swift:438-449`): the named
/// window's document's, or the front one's when no window is named, with
/// what feedback sent. Unnamed with no document, the app-wide surfaces
/// (`doc` null, no feedback); a named window without a document is
/// `no_document`.
fn surfaces_state(window: Option<&WindowRef>, cx: &App) -> Result<Value, ControlError> {
    let entry = match (target(window, cx), window) {
        (Ok(entry), _) => entry,
        (Err(_), None) => {
            let core = AppState::global(cx).read(cx).store.core();
            return Ok(result_json(&ControlResult::Surfaces {
                doc: None,
                state: core.surfaces_state(),
            }));
        }
        (Err(_), Some(_)) => {
            return Err(ControlError::new(
                ErrorCode::NoDocument,
                "No document is open in that window.",
            ));
        }
    };
    let s = AppState::global(cx);
    let s = s.read(cx);
    let d = s.store.document(entry.doc).ok_or_else(closed)?;
    Ok(result_json(&ControlResult::Surfaces {
        doc: Some(doc_id(entry.doc)),
        state: d.session().surface_state().map_err(read_error)?,
    }))
}

/// A refused session read as the call's error: Busy is `busy`.
fn read_error(e: vizdaw_ffi::VizError) -> ControlError {
    let code = if matches!(e, vizdaw_ffi::VizError::Busy { .. }) {
        ErrorCode::Busy
    } else {
        ErrorCode::Failed
    };
    ControlError::new(code, vizdaw_app::alerts::error_message(&e))
}

/// `state.get windows`: the document and Mixer windows, the front
/// document's first, and the alert the store holds. `frame` is the
/// window's bounds in GPUI's screen coordinates (top-left origin),
/// `content` the size of what it draws (no title bar). `key`
/// (and `main`) is the one window that has the keyboard.
fn windows_state(cx: &mut App) -> Value {
    let app = AppState::global(cx);
    let (mut entries, front) = {
        let s = app.read(cx);
        (s.windows().to_vec(), s.store.front())
    };
    entries.sort_by_key(|w| Some(w.doc) != front);
    let mut rows = Vec::new();
    for w in entries {
        let now = cx.background_executor().now();
        let shown = match w.document_window() {
            Some(h) => h.update(cx, |v, window, _| {
                (
                    window.bounds(),
                    window.viewport_size(),
                    v.take_frame_stats(now),
                )
            }),
            None => w.handle.update(cx, |_, window, _| {
                (window.bounds(), window.viewport_size(), None)
            }),
        };
        let Ok((bounds, content, frames)) = shown else {
            continue;
        };
        let (title, key) = {
            let s = app.read(cx);
            (s.window_title(&w).unwrap_or_default(), s.is_key(&w))
        };
        let mut row = json!({
            "number": number(w.handle),
            "title": title,
            "kind": w.kind.name(),
            "doc": doc_id(w.doc),
            "key": key,
            "main": key,
            "visible": true,
            "frame": {
                "x": f32::from(bounds.origin.x),
                "y": f32::from(bounds.origin.y),
                "width": f32::from(bounds.size.width),
                "height": f32::from(bounds.size.height),
            },
            "content": {
                "width": f32::from(content.width),
                "height": f32::from(content.height),
            },
        });
        if let Some(frames) = frames {
            row["frames"] = frames;
        }
        rows.push(row);
    }
    // The Plugin Manager is no document's (Swift tags it `.pluginManager`
    // with no doc, `S/ControlChannel.swift:687`); nor are the Manual and
    // Keyboard Shortcuts.
    let state = app.read(cx);
    let app_windows: [(Option<AnyWindowHandle>, &str, WindowKind); 3] = [
        (
            state.plugin_manager_window.map(Into::into),
            vizdaw_app::plugin_manager::TITLE,
            WindowKind::PluginManager,
        ),
        (
            state.manual_window.map(Into::into),
            crate::manual_window::TITLE,
            WindowKind::Manual,
        ),
        (
            state.shortcuts_window.map(Into::into),
            crate::shortcuts_window::TITLE,
            WindowKind::Shortcuts,
        ),
    ];
    for (h, title, kind) in app_windows {
        let Some(h) = h else { continue };
        let active = cx.active_window();
        let shown = h.update(cx, |_, window, _| (window.bounds(), window.viewport_size()));
        if let Ok((bounds, content)) = shown {
            let key = active == Some(h);
            rows.push(json!({
                "number": number(h),
                "title": title,
                "kind": kind.name(),
                "doc": Value::Null,
                "key": key,
                "main": key,
                "visible": true,
                "frame": {
                    "x": f32::from(bounds.origin.x),
                    "y": f32::from(bounds.origin.y),
                    "width": f32::from(bounds.size.width),
                    "height": f32::from(bounds.size.height),
                },
                "content": {
                    "width": f32::from(content.width),
                    "height": f32::from(content.height),
                },
            }));
        }
    }
    let notes = cx
        .try_global::<Notes>()
        .map(|n| n.0.clone())
        .unwrap_or_default();
    let alerts: Vec<Value> = notes
        .iter()
        .chain(app.read(cx).store.alert())
        .map(|a| json!({ "title": a.title, "message": a.message }))
        .collect();
    json!({ "windows": rows, "alerts": alerts, "theme": app.read(cx).theme_id() })
}

/// `ui.click {element}`: a mouse down and up at the element's centre,
/// dispatched through the window's hit-testing as a user's click is, with
/// the button, click count and modifiers asked for. Handlers see
/// [`is_channel_click`] while it is delivered. An element partly scrolled
/// out of view is clicked at the centre of the part that shows; one
/// wholly scrolled out is refused (the click would land on whatever is
/// drawn there), but a pop-up list's row is scrolled into view first.
fn click(
    handle: AnyWindowHandle,
    registry: &SharedRegistry,
    id: &str,
    button: Button,
    count: u32,
    modifiers: keys::Modifiers,
    cx: &mut App,
) -> Result<Value, ControlError> {
    fresh_frame(handle, cx)?;
    let moved = registry.borrow().scroll_into_view(id)?;
    if moved {
        fresh_frame(handle, cx)?;
    }
    let at = element_point(registry, id)?;
    click_at(handle, at, button, count, modifiers, cx)
}

/// Where a click or a drag's end on element `id` goes: the centre of the
/// part that shows (a block wider than the canvas is pressed where it is
/// drawn). Read it from a fresh frame.
fn element_point(registry: &SharedRegistry, id: &str) -> Result<Point<Pixels>, ControlError> {
    let registry = registry.borrow();
    let e = registry.resolve(id)?;
    let Some(shown) = registry.visible_part(e) else {
        return Err(ControlError::new(
            ErrorCode::Failed,
            format!("{} is scrolled out of view.", e.label),
        ));
    };
    Ok(shown.center())
}

/// `ui.drag`: the left button pressed at `from`, `steps` moves in a
/// straight line to `to` and the release there, dispatched through the
/// window's hit-testing as a user's drag is, the modifiers on every
/// event. Both ends are found before anything is pressed. Handlers see
/// [`is_channel_click`] for the whole drag. The window is drawn before
/// each event: some listeners are painted only once a press began.
///
/// Nothing but the window closing stops a drag part-way: that answers
/// [`gone`], and [`end_broken_drag`] ends what the press began.
fn drag(
    handle: AnyWindowHandle,
    registry: &SharedRegistry,
    from: &Pointer,
    to: &Pointer,
    steps: u32,
    modifiers: keys::Modifiers,
    cx: &mut App,
) -> Result<Value, ControlError> {
    fresh_frame(handle, cx)?;
    let end = |p: &Pointer| match p {
        Pointer::Element(r) => element_point(registry, &r.id),
        Pointer::Point { x, y } => Ok(gpui::point(gpui::px(*x as f32), gpui::px(*y as f32))),
    };
    let (from, to) = (end(from)?, end(to)?);
    let modifiers = gpui_modifiers(modifiers);
    // The window's document, unless another stroke already holds its
    // gesture (this drag's press then opens none).
    let app = AppState::global(cx);
    let doc = {
        let s = app.read(cx);
        let entry = s.windows().iter().find(|w| w.handle == handle);
        entry
            .map(|w| w.doc)
            .filter(|doc| s.store.document(*doc).is_some_and(|d| !d.gesture_open()))
    };
    let _channel = ChannelClick::begin();
    let press = PlatformInput::MouseDown(MouseDownEvent {
        button: MouseButton::Left,
        position: from,
        modifiers,
        click_count: 1,
        first_mouse: false,
    });
    let moves = (1..=steps).map(|k| {
        PlatformInput::MouseMove(MouseMoveEvent {
            position: from + (to - from) * (k as f32 / steps as f32),
            pressed_button: Some(MouseButton::Left),
            modifiers,
        })
    });
    let release = PlatformInput::MouseUp(MouseUpEvent {
        button: MouseButton::Left,
        position: to,
        modifiers,
        click_count: 1,
    });
    let events = std::iter::once(press).chain(moves).chain([release]);
    for event in events {
        let sent = fresh_frame(handle, cx).and_then(|()| {
            handle
                .update(cx, |_, window, cx| {
                    window.dispatch_event(event, cx);
                })
                .map_err(|_| gone())
        });
        if let Err(e) = sent {
            end_broken_drag(doc, cx);
            return Err(e);
        }
    }
    Ok(json!({
        "window": number(handle),
        "events": steps + 2,
        "x": f32::from(to.x),
        "y": f32::from(to.y),
    }))
}

/// A `ui.drag` lost its window after the press: the gesture it opened on
/// `doc` is cancelled now (the window's views are released only once the
/// tick's update ends), and what GPUI is dragging (a row) is let go, or
/// the next mouse-up in another window would drop it there.
fn end_broken_drag(doc: Option<DocId>, cx: &mut App) {
    if let Some(doc) = doc {
        AppState::global(cx).update(cx, |s, cx| {
            s.store.with_document(doc, |d, _| d.cancel_gesture());
            cx.notify();
        });
    }
    for w in cx.windows() {
        if w.update(cx, |_, window, cx| cx.stop_active_drag(window))
            .is_ok()
        {
            break;
        }
    }
}

/// A mouse down and up at window point `at` (top-left origin, in points),
/// through the window's hit-testing as a user's click: the element under
/// it handles it, as a real press there would. `ui.click {point}` and
/// `ui.click {element}` both end here. A click with a count sends every
/// click of it, as a hand does; a click that closes the window is the last.
fn click_at(
    any: AnyWindowHandle,
    at: gpui::Point<gpui::Pixels>,
    button: Button,
    count: u32,
    modifiers: keys::Modifiers,
    cx: &mut App,
) -> Result<Value, ControlError> {
    let button = match button {
        Button::Left => MouseButton::Left,
        Button::Right => MouseButton::Right,
    };
    let modifiers = gpui_modifiers(modifiers);
    let _channel = ChannelClick::begin();
    let mut events = 0;
    for click_count in 1..=count.max(1) as usize {
        // The next click lands on what the one before it left there.
        if click_count > 1 && fresh_frame(any, cx).is_err() {
            break;
        }
        // Through the window, not its view: the click's handlers update the
        // view, which a view update would hold.
        any.update(cx, |_, window, cx| {
            window.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    button,
                    position: at,
                    modifiers,
                    click_count,
                    first_mouse: false,
                }),
                cx,
            );
            window.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    button,
                    position: at,
                    modifiers,
                    click_count,
                }),
                cx,
            );
        })
        .map_err(|_| gone())?;
        events += 2;
    }
    Ok(json!({
        "window": number(any),
        "events": events,
        "x": f32::from(at.x),
        "y": f32::from(at.y),
    }))
}

/// Draws `entry`'s window now, so its element registry and scene are this
/// moment's. The registry is filled while drawing, and a window draws only
/// on the platform's frame callbacks, which stop while the screen is
/// locked or the window is hidden. The draw marks the frame for the next
/// real frame to present. The pump calls this from its own top-level
/// update (a timer), never from inside a draw. Always drawn: the calls
/// that need it (`ui.tree`, `ui.click`, `ui.drag`, `ui.screenshot`, and
/// `ui.key` before every stroke, so the document's keyboard focus is this
/// moment's when the stroke is routed) are rare next to frames.
fn fresh_frame(any: AnyWindowHandle, cx: &mut App) -> Result<(), ControlError> {
    any.update(cx, |_, window, cx| {
        // Whole, reusing no cached view: what this tick changed may not
        // have reached the window's dirty views yet.
        window.refresh();
        window.draw(cx).clear(cx);
    })
    .map_err(|_| gone())
}

/// The channel's modifiers as GPUI's: ⌘ is `platform` on macOS and
/// Control elsewhere, as the key bindings read it (`menus::keystroke`).
fn gpui_modifiers(m: keys::Modifiers) -> Modifiers {
    let mac = cfg!(target_os = "macos");
    Modifiers {
        shift: m.shift,
        alt: m.option,
        control: m.control || (m.command && !mac),
        platform: m.command && mac,
        function: false,
    }
}

/// `ui.key`: `focus` is clicked first (a plain left click), then each
/// stroke is routed as the keyboard's: a plain key while a text field has
/// the keyboard types into it; else a key the keymap binds runs its
/// command as `command.run` would (one event). A command that answers
/// `unavailable`, `no_document` or `unknown_id` lets the key through
/// (Swift `channelDelivers`); another failure ends the call. A key that
/// runs nothing goes to the window as a key down and up (two events),
/// through GPUI's own dispatch: its key bindings, the focused element and
/// the focused text input.
fn key_strokes(
    entry: &WindowEntry,
    focus: Option<&str>,
    strokes: &[KeyStroke],
    cx: &mut App,
) -> Result<Value, ControlError> {
    if let Some(id) = focus {
        let registry = entry.registry(cx).ok_or_else(gone)?;
        let mods = keys::Modifiers::default();
        click(entry.handle, &registry, id, Button::Left, 1, mods, cx)?;
    }
    let mut sent: u32 = 0;
    for k in strokes {
        // Drawn first, so what the keyboard's focus is now (the List's
        // table, a field) is the document's before the stroke is routed:
        // a window that is not drawing frames (a background app on macOS)
        // would otherwise route it on a stale focus.
        fresh_frame(entry.handle, cx)?;
        if let Some(id) = bound_command(entry, k, cx)
            && !closes_itself(entry, id)
        {
            // A preset key opens a menu or a dialog on the plug-in window.
            if vizdaw_app::presets::IDS.contains(&id) {
                crate::plugin_windows::preset_key(id, entry.handle, cx)?;
                sent += 1;
                continue;
            }
            // In a plug-in window this key shows that plug-in's folder.
            if id == vizdaw_app::plugin_prefs::SHOW_PRESETS_FOLDER
                && let Some(h) = entry
                    .handle
                    .downcast::<crate::plugin_windows::PluginWindowView>()
            {
                let slot = h.read_with(cx, |v, _| v.slot()).map_err(|_| gone())?;
                show_presets_folder(slot, entry.doc, cx);
                sent += 1;
                continue;
            }
            // A Region key runs as the keyboard runs it, through the
            // window (Ruling 9: Open with no editor says so in the status
            // line and never asks).
            if commands::REGION_COMMANDS.contains(&id)
                && let Some(h) = entry.document_window()
            {
                h.update(cx, |v, window, cx| {
                    v.region_command(&menus::RegionCommand::key(id), window, cx)
                })
                .map_err(|_| gone())?;
                sent += 2;
                continue;
            }
            // These scroll the window to the track, as the keyboard's do;
            // the Step Editor's keys run in the window that has it.
            if (commands::TRACK_STEPS.contains(&id) || menus::is_step_editor_key(id))
                && let Some(h) = entry.document_window()
            {
                h.update(cx, |v, window, cx| {
                    v.run_command(&crate::RunCommand::new(id), window, cx)
                })
                .map_err(|_| gone())?;
                sent += 2;
                continue;
            }
            let ran = match app_wide(id, &[], cx) {
                Some(r) => r,
                None => run_command(id, &[], entry, cx),
            };
            match ran {
                Ok(_) => {
                    sent += 1;
                    continue;
                }
                // The window's own key bindings and key handler run the
                // document and transport commands: delivering the key there
                // would run the refused command again (a second refusal in
                // the status line or an alert). Swift delivers it to the
                // first responder only, which does nothing with it; so it is
                // counted as delivered and not sent.
                Err(e) if delivers(e.code) && window_runs(id) => {
                    sent += 2;
                    continue;
                }
                Err(e) if delivers(e.code) => {}
                Err(e) => return Err(e),
            }
        }
        deliver(entry.handle, k, cx)?;
        sent += 2;
    }
    Ok(json!({ "window": number(entry.handle), "events": sent, "x": 0.0, "y": 0.0 }))
}

/// `ui.key` in the Plugin Manager, which is no document's, or in a Select
/// and Modify panel: each stroke goes to the window through GPUI's own
/// dispatch (its ⌘W, the focused field, the panel's Return), after a click
/// on `focus` when given.
fn manager_keys(
    handle: AnyWindowHandle,
    registry: &SharedRegistry,
    focus: Option<&str>,
    strokes: &[KeyStroke],
    cx: &mut App,
) -> Result<Value, ControlError> {
    if let Some(id) = focus {
        let mods = keys::Modifiers::default();
        click(handle, registry, id, Button::Left, 1, mods, cx)?;
    }
    let mut sent: u32 = 0;
    for k in strokes {
        fresh_frame(handle, cx)?;
        deliver(handle, k, cx)?;
        sent += 2;
    }
    Ok(json!({ "window": number(handle), "events": sent, "x": 0.0, "y": 0.0 }))
}

/// Whether `id` is Close in a plug-in, Built-in Synth or editor window,
/// which closes that window, not its document (its own ⌘W binding, as
/// Swift's `performClose`; an editor window by Ruling 10): the key is
/// delivered to the window.
fn closes_itself(entry: &WindowEntry, id: &str) -> bool {
    id == "file.close"
        && matches!(
            entry.kind,
            WindowKind::Plugin | WindowKind::Other | WindowKind::Editor(_)
        )
}

/// Whether a document window's key bindings or key handler run command
/// `id` (`menus::bindings` binds the document, transport and step entry
/// commands; the window's key handler steps Rewind and Fast Forward).
fn window_runs(id: &str) -> bool {
    menus::routed(id) || TRANSPORT_COMMANDS.contains(&id) || STEP_COMMANDS.contains(&id)
}

/// A command refusal after which the key still goes to the window, as
/// the keyboard passes it (Swift `KeyDispatch.channelDelivers`).
fn delivers(code: ErrorCode) -> bool {
    matches!(
        code,
        ErrorCode::Unavailable | ErrorCode::NoDocument | ErrorCode::UnknownId
    )
}

/// The command stroke `k` runs in `entry`'s window, by the app's keymap
/// (the one the key bindings are made from): step entry's chords first
/// while it is on, then the Step Editor's while it has the keyboard (the
/// number row skipped while "reserve number row" keeps it the locators'),
/// then the global ones. A plain key (no ⌘ or
/// ⌃) while a text field has the keyboard runs none: it is typed.
fn bound_command(entry: &WindowEntry, k: &KeyStroke, cx: &mut App) -> Option<&'static str> {
    let window = entry.document_window();
    let place = window.and_then(|h| h.update(cx, |v, w, cx| v.key_place(w, cx)).ok());
    let place = place.unwrap_or_else(|| KeyPlace {
        step_entry: AppState::global(cx)
            .read(cx)
            .store
            .document(entry.doc)
            .is_some_and(|d| d.step_entry_on()),
        step_editor: false,
    });
    let s = AppState::global(cx).read(cx);
    let typing = s
        .store
        .document(entry.doc)
        .is_some_and(|d| !d.transport_keys_enabled());
    let m = k.modifiers;
    if typing && !m.command && !m.control {
        return None;
    }
    let reserve = s.keys.reserve_number_row(&s.prefs);
    let mut mods = 0;
    for (on, bit) in [
        (m.shift, bindings::SHIFT),
        (m.control, bindings::CONTROL),
        (m.option, bindings::OPTION),
        (m.command, bindings::COMMAND),
    ] {
        if on {
            mods |= bit;
        }
    }
    let chord = Chord::new(k.key_code, mods)?;
    // As the keyboard: off macOS a ⌃ chord a ⌘ chord owns runs the ⌘ one.
    let chord = menus::owner(&chord, s.keys.keymap(), cfg!(target_os = "macos")).unwrap_or(chord);
    let id = s.keys.keymap().lookup(chord, place, reserve);
    // A text field takes these before the pane does, so they go in as the
    // keys they are.
    if id.is_some_and(menus::text_key) {
        return None;
    }
    // The bare arrows step the track only in the Arrange window
    // (`menus::ARRANGE_KEYS`).
    if id.is_some_and(|id| vizdaw_app::commands::TRACK_STEPS.contains(&id))
        && !m.command
        && !m.control
        && s.store
            .document(entry.doc)
            .is_some_and(|d| d.edit_pane() != vizdaw_app::clipboard::EditPane::Arrange)
    {
        return None;
    }
    // Step entry's keys win over the List's and the Piano Roll's own
    // (Delete is Delete Last Step there too, as Swift's key monitor).
    if place.step_entry && id.is_some_and(|id| STEP_COMMANDS.contains(&id)) {
        return id;
    }
    // The List's table, with the keyboard, takes Return (it edits the
    // row's Position) and Delete and Forward Delete (they delete the
    // selected rows): Swift `ListEditorView.key`.
    let slot = entry.kind.torn().map_or(
        vizdaw_app::editor::DetailSlot::Pane,
        vizdaw_app::editor::DetailSlot::Window,
    );
    let table = s
        .store
        .document(entry.doc)
        .is_some_and(|d| d.list_focused_in(slot));
    if table && !m.command && !m.control && !m.option && matches!(k.key_code, 36 | 76 | 51 | 117) {
        return None;
    }
    // The Piano Roll's canvas, with the keyboard, takes Delete and
    // Forward Delete (they delete the selected notes): Swift
    // `PianoRollView.keyDown`.
    // The aimed window's own roll: an editor window's, else the pane's.
    let roll = s
        .store
        .document(entry.doc)
        .is_some_and(|d| d.roll_focused_in(slot));
    if roll && !m.command && !m.control && !m.option && matches!(k.key_code, 51 | 117) {
        return None;
    }
    id
}

/// Sends `k` into the window: a key down through GPUI's keystroke
/// dispatch (bindings, then the focused text input), then its key up.
/// One update per stroke, so what a stroke changed (a field taking the
/// keyboard) is drawn before the next.
fn deliver(any: AnyWindowHandle, k: &KeyStroke, cx: &mut App) -> Result<(), ControlError> {
    let keystroke = gpui_keystroke(k);
    any.update(cx, |_, window, cx| {
        window.dispatch_keystroke(keystroke.clone(), cx);
        window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
    })
    .map_err(|_| gone())
}

/// `k` as a GPUI keystroke: the key named as GPUI names it (from the key
/// code: the keypad's keys are the main keys', as GPUI does not tell
/// them apart), and the character it types when no ⌘ or ⌃ is held.
fn gpui_keystroke(k: &KeyStroke) -> Keystroke {
    let modifiers = gpui_modifiers(k.modifiers);
    let key = bindings::key_name(k.key_code)
        .and_then(crate::menus::gpui_key)
        .unwrap_or_else(|| k.unmodified.to_lowercase());
    let typed = !k.modifiers.command
        && !k.modifiers.control
        && k.characters
            .chars()
            .all(|c| !c.is_control() && !is_private_use(c))
        && !k.characters.is_empty();
    Keystroke {
        modifiers,
        key,
        key_char: typed.then(|| k.characters.clone()),
    }
}

/// AppKit's function-key characters (U+F700 and on) type nothing.
fn is_private_use(c: char) -> bool {
    ('\u{e000}'..='\u{f8ff}').contains(&c)
}

/// `ui.screenshot`: the window's PNG at `path` (or the channel's next
/// screenshot path), written atomically. `live` (a capture of what the
/// window server shows) is the Swift app's.
pub(crate) fn screenshot(
    window: Option<&WindowRef>,
    path: Option<PathBuf>,
    scale: Option<f64>,
    live: bool,
    cx: &mut App,
) -> Result<Value, ControlError> {
    if live {
        return Err(ControlError::new(
            ErrorCode::Unavailable,
            "ui.screenshot with `live`: the GPUI app draws the window itself; leave `live` out",
        ));
    }
    let entry = target(window, cx)?;
    let path = path.unwrap_or_else(temp_screenshot_path);
    fresh_frame(entry.handle, cx)?;
    let capture = crate::screenshot::capture_fn(cx);
    let any: AnyWindowHandle = entry.handle;
    let shot = any
        .update(cx, |_, window, _| capture(window, scale))
        .map_err(|_| gone())??;
    crate::screenshot::write_png(&shot, &path)?;
    Ok(json!({
        "window": number(entry.handle),
        "path": path.to_string_lossy(),
        "width": shot.width,
        "height": shot.height,
    }))
}

/// A new screenshot path in the temporary folder (no server to name one).
fn temp_screenshot_path() -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("vizdaw-screenshot-{}-{n}.png", std::process::id()))
}

/// The window `window` names (a number names a document or a Mixer
/// window; `key` and `main` the window with the keyboard); absent: the
/// front document's own window.
pub(crate) fn target(window: Option<&WindowRef>, cx: &App) -> Result<WindowEntry, ControlError> {
    let app = AppState::global(cx);
    let s = app.read(cx);
    match window {
        Some(WindowRef::Number(n)) => s
            .windows()
            .iter()
            .find(|w| number(w.handle) == *n)
            .cloned()
            .ok_or_else(|| ControlError::new(ErrorCode::NoWindow, format!("no VizDAW window {n}"))),
        Some(WindowRef::Key | WindowRef::Main) => s
            .store
            .key_window()
            .and_then(|(doc, token)| {
                // A Mixer window that was key and closed: its document's.
                s.windows()
                    .iter()
                    .find(|w| w.token == token)
                    .or_else(|| s.window_of(doc))
            })
            .cloned()
            .ok_or_else(|| ControlError::new(ErrorCode::NoWindow, "no document window is key")),
        None => s
            .store
            .front()
            .and_then(|d| s.window_of(d))
            .or_else(|| s.document_windows().next())
            .cloned()
            .ok_or_else(|| ControlError::new(ErrorCode::NoDocument, "no document is open")),
    }
}

/// The window `ui.tree`, `ui.click` and `ui.drag` act in, and its element
/// registry: as [`target`], or an app window (the Plugin Manager, the
/// Manual, Keyboard Shortcuts), which is no document's window (so is not in
/// [`AppState::windows`]), when `window` is its number.
fn ui_window(
    window: Option<&WindowRef>,
    cx: &App,
) -> Result<(AnyWindowHandle, SharedRegistry), ControlError> {
    if let Some(found) = app_window(window, cx)? {
        return Ok(found);
    }
    let entry = target(window, cx)?;
    let registry = entry.registry(cx).ok_or_else(gone)?;
    Ok((entry.handle, registry))
}

/// The app window `window` numbers (the Plugin Manager, the Manual or
/// Keyboard Shortcuts) and its registry.
fn app_window(
    window: Option<&WindowRef>,
    cx: &App,
) -> Result<Option<(AnyWindowHandle, SharedRegistry)>, ControlError> {
    let Some(WindowRef::Number(n)) = window else {
        return Ok(None);
    };
    let s = AppState::global(cx).read(cx);
    if let Some(h) = s.plugin_manager_window
        && number(h) == *n
    {
        let registry = h.read(cx).map_err(|_| gone())?.registry().clone();
        return Ok(Some((h.into(), registry)));
    }
    if let Some(h) = s.manual_window
        && number(h) == *n
    {
        let registry = h.read(cx).map_err(|_| gone())?.registry().clone();
        return Ok(Some((h.into(), registry)));
    }
    if let Some(h) = s.shortcuts_window
        && number(h) == *n
    {
        let registry = h.read(cx).map_err(|_| gone())?.registry().clone();
        return Ok(Some((h.into(), registry)));
    }
    Ok(None)
}

/// A window's number, as `state.get windows` lists it.
pub fn number(handle: impl Into<AnyWindowHandle>) -> i64 {
    let any: AnyWindowHandle = handle.into();
    any.window_id().as_u64() as i64
}

/// A document's ID on the channel.
pub fn doc_id(doc: DocId) -> String {
    doc.0.to_string()
}

fn opened(h: WindowHandle<DocumentWindow>, cx: &App) -> Result<Value, ControlError> {
    let doc = h.read(cx).map_err(|_| gone())?.doc();
    Ok(json!({ "doc": doc_id(doc), "window": number(h) }))
}

/// The store alerts a call may raise, oldest first: not the notices
/// (`post_notice`), which no call raised.
fn call_alerts(s: &vizdaw_app::DocumentStore) -> Vec<u64> {
    s.alerts()
        .map(|(_, a)| a.id)
        .filter(|id| !s.is_notice(*id))
        .collect()
}

/// The newest store alert a call could have raised, to see whether a call
/// raises another. Not the first: one may wait there for ever under the
/// channel (the launch's Recovered Recordings), and a failure is posted
/// behind it.
fn alert_id(cx: &App) -> Option<u64> {
    call_alerts(&AppState::global(cx).read(cx).store)
        .last()
        .copied()
}

/// The first store alert posted after `before` ([`alert_id`] then), taken
/// so it is not shown; none when `before` is no longer waiting (it was
/// taken meanwhile, so what follows it cannot be told apart).
fn take_new_alert(before: Option<u64>, cx: &mut App) -> Option<vizdaw_app::AlertItem> {
    AppState::global(cx).update(cx, |s, cx| {
        let ids = call_alerts(&s.store);
        let at = match before {
            None => 0,
            Some(b) => ids.iter().position(|id| *id == b)? + 1,
        };
        let new = *ids.get(at)?;
        cx.notify();
        s.store.take_alert_id(new)
    })
}

/// The call's `failed` error: the alert it raised, taken so it is not
/// shown, or `fallback`.
fn failure(before: Option<u64>, fallback: &str, cx: &mut App) -> ControlError {
    let message = match take_new_alert(before, cx) {
        Some(a) if !a.message.is_empty() => a.message,
        Some(a) => a.title,
        None => fallback.to_owned(),
    };
    ControlError::new(ErrorCode::Failed, message)
}

fn closed() -> ControlError {
    ControlError::new(ErrorCode::NoDocument, "the document is closed")
}

fn gone() -> ControlError {
    ControlError::new(ErrorCode::NoWindow, "the window closed")
}

fn not_yet(what: &str) -> ControlError {
    ControlError::new(
        ErrorCode::Unavailable,
        format!(
            "{what} is not available in the GPUI app yet (slice 8a answers app.new_demo, \
             app.open, app.quit, command.run file.new / file.create_demo / \
             file.create_demo_audio / file.open / file.open_copy / file.close / file.save / \
             file.save_as / file.project_settings / file.bounce / file.import_* / file.export_* / \
             file.interchange_report / media.import / media.convert / media.relink / \
             transport.* / locator.* / record.* / marker.* / midi.inject / step.* / ui.set_transport_bar / \
             ui.reset_transport_bar / audio.set / edit.undo / edit.redo / track.* / editors.snap / \
             editors.list / editors.strip_chart / editors.drum_grid / editors.audio_editor / drum.* / \
             editors.close_detail / editors.insert_event / ui.view_arrange / \
             ui.view_mix / ui.toggle_left / ui.toggle_bottom / ui.toggle_right / ui.pane / \
             automation.set_mode / automation.gesture / automation.release_all / \
             automation.mode.* / automation.suspend / mixer.new_bus / mixer.set_strip / \
             mixer.set_output / mixer.add_send / mixer.set_send / mixer.remove_send / \
             mixer.remove_bus / mixer.add_insert / mixer.remove_insert / mixer.move_insert / \
             mixer.set_bypass / mixer.set_eq / mixer.set_param / mixer.set_colour / \
             mixer.*group* / mixer.*vca* / window.mixer / window.plugin_manager / \
             settings.co_producer / settings.co_producer_metrics / \
             settings.delete_time_records / settings.co_producer_answer / automation.write, \
             state.get transport / windows / document / editor / selection / \
             mixer / layout / automation / media / project / record / input / audio_editor, ui.tree, ui.click, ui.drag, ui.key, ui.screenshot and wait)"
        ),
    )
}

/// Starts the server at `path` and pumps it every [`PUMP_INTERVAL`] for
/// the app's life. Quitting (any quit) stops it first: pending calls are
/// answered `shutting_down` and the last replies written.
pub fn start(path: &Path, cx: &mut App) -> Result<(), StartError> {
    let server = Rc::new(RefCell::new(Server::start(path, Config::default())?));
    eprintln!("control channel on {}", path.display());
    set_channel_on(cx);
    let on_quit = server.clone();
    cx.on_app_quit(move |_| {
        match on_quit.try_borrow_mut() {
            Ok(mut s) => s.stop(),
            Err(_) => eprintln!("control channel: could not stop the server while quitting"),
        }
        async {}
    })
    .detach();
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(PUMP_INTERVAL).await;
            let tick = cx.update(|cx| pump(&*server.borrow(), cx));
            if tick.quit {
                break;
            }
        }
    })
    .detach();
    Ok(())
}

/// What the command line asks for. `-ApplePersistenceIgnoreState YES`
/// (passed by `vizctl launch`) is accepted and ignored, as is anything
/// else unknown.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct LaunchOptions {
    /// `--control PATH`, else `VIZDAW_CONTROL`.
    pub control: Option<PathBuf>,
    /// `--demo`: the first window is the demo project.
    pub demo: bool,
    /// `--no-scan` or `--smoke`: no plug-in scan at launch (Swift
    /// `LaunchArguments`, `S/VizDAWApp.swift:308,625-640`).
    pub no_scan: bool,
    /// The files to open, in order (a file manager's, or typed): see
    /// [`vizdaw_app::open_files::argument_file`].
    pub files: Vec<PathBuf>,
}

impl LaunchOptions {
    /// Reads `args` (without the program name); `env_control` is
    /// `VIZDAW_CONTROL`, and a relative file is in `cwd`.
    pub fn parse(
        args: impl IntoIterator<Item = impl Into<OsString>>,
        env_control: Option<OsString>,
        cwd: &Path,
    ) -> LaunchOptions {
        let mut o = LaunchOptions::default();
        let mut args = args.into_iter().map(Into::into);
        while let Some(a) = args.next() {
            match a.to_str() {
                Some("--control") => o.control = args.next().map(PathBuf::from),
                Some("--demo") => o.demo = true,
                Some("--no-scan" | "--smoke") => o.no_scan = true,
                Some("-ApplePersistenceIgnoreState") => {
                    args.next();
                }
                _ => o
                    .files
                    .extend(vizdaw_app::open_files::argument_file(&a, cwd)),
            }
        }
        if o.control.is_none() {
            o.control = env_control.filter(|c| !c.is_empty()).map(PathBuf::from);
        }
        o
    }

    /// This process's options.
    pub fn from_env() -> LaunchOptions {
        LaunchOptions::parse(
            std::env::args_os().skip(1),
            std::env::var_os("VIZDAW_CONTROL"),
            &std::env::current_dir().unwrap_or_default(),
        )
    }
}
