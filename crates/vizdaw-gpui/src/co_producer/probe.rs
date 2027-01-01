//! Where the composer's time goes (Swift `S/MetricsProbe.swift`), while
//! Settings › Co-Producer › Count where my time goes is on: a timer
//! samples the window in use, the windows' input captures note only when
//! the last input was, the main menu's sessions are timed, and each
//! document's steps and undos are passed on. Nothing here records a key,
//! a position, a note or a file name.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{AnyWindowHandle, App, Global, InteractiveElement, Subscription, Task};
use vizdaw_app::co_producer::CoProducerMetrics;
use vizdaw_app::co_producer::metrics::{MetricsContext, MetricsRecording, MetricsWindow, classify};
use vizdaw_app::co_producer::ticker::MetricsTicker;
use vizdaw_app::document::StepEvent;
use vizdaw_app::editor::{DetailEditorKind, Tool};
use vizdaw_app::{DocumentModel, DocumentStore};
use vizdaw_ffi::metrics::{MetricsClockRow, MetricsSongRow};

use crate::app_state::{AppState, WindowKind};

/// What a running probe holds; dropping it stops it.
struct Running {
    ticker: MetricsTicker,
    /// The sample timer.
    _timer: Task<()>,
    /// The keystroke observer.
    _keys: Subscription,
    /// The last key window, for samples while VizDAW is in the background.
    last_key: Option<AnyWindowHandle>,
    #[cfg(target_os = "macos")]
    _menus: Option<super::menu_probe_macos::Observers>,
}

#[derive(Default)]
struct Probe {
    running: Option<Running>,
}

#[derive(Clone, Default)]
struct ProbeGlobal(Rc<RefCell<Probe>>);

impl Global for ProbeGlobal {}

fn probe(cx: &mut App) -> Rc<RefCell<Probe>> {
    if cx.try_global::<ProbeGlobal>().is_none() {
        cx.set_global(ProbeGlobal::default());
    }
    cx.global::<ProbeGlobal>().0.clone()
}

/// Starts the probe while counting is on and stops it when off, now and at
/// each change of the app's state.
pub fn follow(cx: &mut App) {
    let Some(state) = AppState::try_global(cx) else {
        return;
    };
    probe(cx);
    cx.observe(&state, |_, cx| sync(cx)).detach();
    sync(cx);
}

fn counting(cx: &App) -> bool {
    AppState::try_global(cx).is_some_and(|s| {
        s.read(cx)
            .co_producer
            .as_ref()
            .is_some_and(|c| c.metrics.on())
    })
}

fn sync(cx: &mut App) {
    let running = running(cx);
    match (counting(cx), running) {
        (true, false) => start(cx),
        (false, true) => stop(cx),
        _ => {}
    }
}

/// The probe is sampling.
pub fn running(cx: &mut App) -> bool {
    probe(cx).borrow().running.is_some()
}

/// The recorder's clock now; None with no Co-Producer.
fn now(cx: &App) -> Option<MetricsClockRow> {
    let state = AppState::try_global(cx)?;
    let co = state.read(cx).co_producer.as_ref()?;
    Some(CoProducerMetrics::clock((co.metrics.now)()))
}

/// `co_producer.metrics`: the steps and undos still waiting in the open
/// documents go to the recorder first (as the tick does), then the
/// recorder is flushed and read, so a read at once counts them. None
/// with no Co-Producer.
pub fn read_metrics(
    days: Option<u32>,
    song_id: Option<String>,
    cx: &mut App,
) -> Option<Result<(bool, vizdaw_ffi::metrics::MetricsSummaryRow), vizdaw_ffi::VizError>> {
    let state = AppState::try_global(cx)?;
    state.update(cx, |s, _| {
        let co = s.co_producer.as_ref()?;
        if let Some(recorder) = co.metrics.recorder() {
            let clock = CoProducerMetrics::clock((co.metrics.now)());
            pass_on_steps(&mut s.store, recorder.as_ref(), &clock);
        }
        Some(co.metrics.read(days, song_id))
    })
}

/// The app quits (Swift `applicationWillTerminate`): the steps and undos
/// still waiting go to the recorder, the probe stops, and the recorder
/// is closed so it writes what is pending (the open block is dropped).
pub fn quit(cx: &mut App) {
    let Some(state) = AppState::try_global(cx) else {
        return;
    };
    state.update(cx, |s, _| {
        let Some(co) = s.co_producer.as_ref() else {
            return;
        };
        if let Some(recorder) = co.metrics.recorder() {
            let clock = CoProducerMetrics::clock((co.metrics.now)());
            pass_on_steps(&mut s.store, recorder.as_ref(), &clock);
        }
    });
    stop(cx);
    state.update(cx, |s, _| {
        if let Some(co) = s.co_producer.as_mut() {
            co.metrics.quit();
        }
    });
}

/// Starts sampling; a second start is a no-op.
fn start(cx: &mut App) {
    let p = probe(cx);
    if p.borrow().running.is_some() {
        return;
    }
    let env = std::env::vars().collect();
    let sample_ms = CoProducerMetrics::timing(&env).1;
    let timer = cx.spawn(async move |cx| {
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(sample_ms))
                .await;
            cx.update(tick);
        }
    });
    // Only that input happened.
    let keys = cx.observe_keystrokes(|_, _, cx| note_input(cx));
    p.borrow_mut().running = Some(Running {
        ticker: MetricsTicker::new(sample_ms),
        _timer: timer,
        _keys: keys,
        last_key: cx.active_window(),
        #[cfg(target_os = "macos")]
        _menus: super::menu_probe_macos::observe(cx),
    });
    // The grid starts now, before the timer's first tick.
    tick(cx);
}

/// Stops sampling: the timer and the observers go, and no document keeps
/// steps.
fn stop(cx: &mut App) {
    let p = probe(cx);
    let gone = p.borrow_mut().running.take();
    drop(gone);
    if let Some(state) = AppState::try_global(cx) {
        state.update(cx, |s, _| {
            for id in s.store.document_ids() {
                if let Some(d) = s.store.document_mut(id) {
                    d.watch_steps = false;
                    d.take_steps();
                }
            }
        });
    }
}

/// Input happened; only its time is kept, and only while the probe runs.
pub fn note_input(cx: &mut App) {
    let p = probe(cx);
    if p.borrow().running.is_none() {
        return;
    }
    let Some(clock) = now(cx) else { return };
    if let Some(r) = p.borrow_mut().running.as_mut() {
        r.ticker.input(clock.ms);
    }
}

/// A window root's mouse presses and scrolls note input (the event goes
/// on unchanged).
pub fn watch_input<E: InteractiveElement>(el: E) -> E {
    el.capture_any_mouse_down(|_, _, cx| note_input(cx))
        .on_scroll(|_, _, cx| note_input(cx))
}

/// The in-window menu opened (Linux; macOS observes the main menu).
pub fn menu_began(cx: &mut App) {
    let Some(clock) = now(cx) else { return };
    menu_began_at(clock.ms, cx);
}

/// A menu session began at `ms`.
pub(crate) fn menu_began_at(ms: u64, cx: &mut App) {
    if let Some(r) = probe(cx).borrow_mut().running.as_mut() {
        r.ticker.menu_began(ms);
    }
}

/// An item of the open menu was chosen.
pub fn menu_chose(title: &str, cx: &mut App) {
    if let Some(r) = probe(cx).borrow_mut().running.as_mut() {
        r.ticker.menu_chose(title);
    }
}

/// The menu closed; the session ends on the next turn, after a chosen
/// item's action was sent.
pub fn menu_ended(cx: &mut App) {
    let Some(clock) = now(cx) else { return };
    cx.defer(move |cx| menu_ended_at(clock, cx));
}

/// Closes the session at `end`; the recorder keeps it only when long.
pub(crate) fn menu_ended_at(end: MetricsClockRow, cx: &mut App) {
    let p = probe(cx);
    let made = p
        .borrow_mut()
        .running
        .as_mut()
        .and_then(|r| r.ticker.menu_ended(end.ms));
    let Some((duration_ms, chosen)) = made else {
        return;
    };
    if let Some(recorder) = recorder(cx) {
        recorder.note_menu(end, duration_ms, chosen);
    }
}

fn recorder(cx: &App) -> Option<Arc<dyn MetricsRecording>> {
    AppState::try_global(cx)?
        .read(cx)
        .co_producer
        .as_ref()?
        .metrics
        .recorder()
}

/// One turn of the probe: the documents' steps are passed on, and when a
/// sample is due, the window in use is sampled.
pub fn tick(cx: &mut App) {
    let p = probe(cx);
    if p.borrow().running.is_none() {
        return;
    }
    let Some(state) = AppState::try_global(cx) else {
        return;
    };
    let active = cx.active_window();
    let settings = state.read(cx).settings_window.map(AnyWindowHandle::from);
    let manager = state
        .read(cx)
        .plugin_manager_window
        .map(AnyWindowHandle::from);
    state.update(cx, |s, _| {
        let Some(co) = s.co_producer.as_ref() else {
            return;
        };
        let Some(recorder) = co.metrics.recorder() else {
            return;
        };
        let clock = CoProducerMetrics::clock((co.metrics.now)());
        let mut probe = p.borrow_mut();
        let Some(run) = probe.running.as_mut() else {
            return;
        };
        pass_on_steps(&mut s.store, recorder.as_ref(), &clock);
        if !run.ticker.due(clock.ms) {
            return;
        }
        let app_active = active.is_some();
        let window = if app_active { active } else { run.last_key };
        if app_active {
            run.last_key = active;
        }
        let tag = window.map(|w| window_tag(s, w, settings, manager));
        let window_doc = tag.as_ref().and_then(|t| t.doc);
        let recording_doc = s.store.document_ids().into_iter().find(|id| {
            s.store
                .document(*id)
                .is_some_and(|d| d.record().is_recording())
        });
        let song_doc = recording_doc.or(window_doc).or_else(|| s.store.front());
        let wd = window_doc.and_then(|id| s.store.document(id));
        let detail = tag.as_ref().zip(wd).and_then(|(t, d)| detail_of(t, d));
        let context = MetricsContext {
            recording: recording_doc.is_some(),
            playing: window_doc
                .or(song_doc)
                .and_then(|id| s.store.document(id))
                .is_some_and(|d| d.is_playing()),
            app_active,
            seconds_since_input: run.ticker.seconds_since_input(clock.ms),
            window: tag.as_ref().map(|t| t.kind),
            notes_editor: matches!(
                detail,
                Some(
                    DetailEditorKind::PianoRoll
                        | DetailEditorKind::DrumGrid
                        | DetailEditorKind::StepEditor
                )
            ),
            pencil: wd.is_some_and(|d| d.tool() == Tool::Pencil),
            step_entry: wd.is_some_and(|d| d.step_entry_on()),
        };
        let song = song_doc.and_then(|id| s.store.document(id)).map(song_row);
        recorder.sample(clock, classify(&context), song);
    });
}

/// The window in use: its kind for the sample, its document, and the
/// torn-off editor it shows.
struct Tag {
    kind: MetricsWindow,
    doc: Option<vizdaw_app::DocId>,
    torn: Option<vizdaw_app::editor::TornId>,
}

fn window_tag(
    s: &AppState,
    w: AnyWindowHandle,
    settings: Option<AnyWindowHandle>,
    manager: Option<AnyWindowHandle>,
) -> Tag {
    if let Some(e) = s.windows().iter().find(|e| e.handle == w) {
        let kind = match e.kind {
            WindowKind::Document => MetricsWindow::Document,
            WindowKind::Mixer => MetricsWindow::Mixer,
            WindowKind::Plugin => MetricsWindow::Plugin,
            WindowKind::Other => MetricsWindow::Other,
            WindowKind::PluginManager => MetricsWindow::PluginManager,
            WindowKind::Manual | WindowKind::Shortcuts => MetricsWindow::Other,
            WindowKind::ModifyPanel => MetricsWindow::ModifyPanel,
            WindowKind::MediaPool => MetricsWindow::MediaPool,
            WindowKind::Editor(_) => MetricsWindow::Editor,
        };
        return Tag {
            kind,
            doc: Some(e.doc),
            torn: e.kind.torn(),
        };
    }
    let kind = if settings == Some(w) {
        MetricsWindow::Settings
    } else if manager == Some(w) {
        MetricsWindow::PluginManager
    } else {
        MetricsWindow::Other
    };
    Tag {
        kind,
        doc: None,
        torn: None,
    }
}

/// The detail editor in use: an editor window's own, else the pane's.
fn detail_of(tag: &Tag, d: &DocumentModel) -> Option<DetailEditorKind> {
    let layout = d.layout();
    match tag.torn {
        Some(id) => layout
            .windows
            .iter()
            .find(|w| w.id == id)
            .map(|w| w.detail.kind),
        None => layout.detail.as_ref().map(|x| x.kind),
    }
}

/// The song row: its project ID and its own name, never a path.
fn song_row(d: &DocumentModel) -> MetricsSongRow {
    MetricsSongRow {
        id: d.session().project_id().ok().flatten(),
        name: d.snapshot().title.clone(),
    }
}

/// Every document's new steps and undos (redos are not counted); each
/// keeps its steps from now on.
fn pass_on_steps(
    store: &mut DocumentStore,
    recorder: &dyn MetricsRecording,
    clock: &MetricsClockRow,
) {
    for id in store.document_ids() {
        let Some(d) = store.document_mut(id) else {
            continue;
        };
        d.watch_steps = true;
        let events = d.take_steps();
        if events.is_empty() {
            continue;
        }
        let song = song_row(d);
        for e in events {
            match e {
                StepEvent::NewStep(label) => {
                    recorder.note_step(clock.clone(), Some(song.clone()), label)
                }
                StepEvent::Undo => recorder.note_undo(clock.clone(), Some(song.clone())),
                StepEvent::Redo => {}
            }
        }
    }
}
