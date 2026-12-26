//! File › Import Stems Folder…: the folder panel (#21), the folder read off
//! the UI thread, then the sheet on the front free document window, or in a
//! dialog window sized for its content. The beat buttons, the tempo field,
//! the tick boxes, Cancel and Import; Import opens the new project's window;
//! a failed import is always said and never leaves the app with no window;
//! nothing shows under the control channel. Fakes only.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use core_control::ControlError;
use core_control::server::Call;
use futures::channel::oneshot;
use gpui::{
    AnyWindowHandle, App, Entity, Modifiers, ScrollDelta, ScrollEvent, TestAppContext,
    VisualTestContext, WindowHandle, point, px, size,
};
use serde_json::Value;
use vizdaw_app::panels::PanelSpec;
use vizdaw_app::testing::{FakeCore, FakeSession, JobRequest, JobScript, demo_fake, seq};
use vizdaw_app::{DocId, DocumentStore};
use vizdaw_ffi::{StemTrackRow, StemsImportRequestRow, StemsInfoRow, VizError};
use vizdaw_gpui::control::{CallSource, QuitsWithLastWindow};
use vizdaw_gpui::file_panels::{Chosen, PanelBackend, PanelPlace, set_backend};
use vizdaw_gpui::sheet_host::{AskDialog, SheetDialog};
use vizdaw_gpui::sheets::stems::choose_import;
use vizdaw_gpui::{AppFileCommand, AppState, DocumentWindow, FileCommand, alerts};

const TITLE: &str = "Import Stems Folder";
const BACK: &str = "\u{25C0} beat";
const ON: &str = "beat \u{25B6}";
const FOLDER: &str = "/x/Test Song";
const PROBLEM: &str = "Test Song (Bass).wav holds no audio.";
const WARNING: &str = "The audio files differ in length, from 0:10 to 0:12.";

/// Panels a test answers itself.
#[derive(Default)]
struct FakePanels {
    shown: RefCell<Vec<(&'static str, oneshot::Sender<Chosen>)>>,
}

impl PanelBackend for FakePanels {
    fn show(
        &self,
        spec: &PanelSpec,
        _: &PanelPlace,
        _: Option<AnyWindowHandle>,
        done: oneshot::Sender<Chosen>,
        _: &mut App,
    ) {
        self.shown.borrow_mut().push((spec.row, done));
    }
}

impl FakePanels {
    fn rows(&self) -> Vec<&'static str> {
        self.shown.borrow().iter().map(|(r, _)| *r).collect()
    }

    fn answer(&self, path: &str) {
        let (_, done) = self.shown.borrow_mut().remove(0);
        done.send(Ok(Some(vec![PathBuf::from(path)]))).unwrap();
    }
}

/// A channel with no calls: pumping it turns the channel on.
struct NoCalls;

impl CallSource for NoCalls {
    fn next_call(&self) -> Option<Call> {
        None
    }
    fn reply(&self, _: u64, _: Result<Value, ControlError>) -> bool {
        true
    }
    fn extend(&self, _: u64, _: Duration) -> bool {
        true
    }
    fn is_waiting(&self, _: u64) -> bool {
        true
    }
}

fn track(name: &str, audio: bool, midi: bool) -> StemTrackRow {
    StemTrackRow {
        name: name.into(),
        audio,
        midi,
        problem: None,
    }
}

/// Four tracks and 20 beats, the guess being beat 17.
fn info() -> StemsInfoRow {
    StemsInfoRow {
        song: "Test Song".into(),
        sample_rate: 44_100,
        tracks: vec![
            track("Vocals", true, true),
            track("Drums", true, true),
            track("Bass", true, false),
            track("Keys", false, true),
        ],
        tempo_low: Some(132.84),
        tempo_high: Some(134.9),
        downbeat: 17,
        beat_seconds: (0..20).map(|i| f64::from(i) * 0.447).collect(),
        warnings: vec![],
    }
}

/// The same folder when its MIDI gives no tempo.
fn without_tempo() -> StemsInfoRow {
    StemsInfoRow {
        tempo_low: None,
        tempo_high: None,
        downbeat: 0,
        beat_seconds: vec![],
        ..info()
    }
}

/// Thirty tracks, three of them with a problem, and eight warnings.
fn thirty_tracks() -> StemsInfoRow {
    let mut row = info();
    row.tracks = (1..=30)
        .map(|i| track(&format!("Track {i}"), true, true))
        .collect();
    for t in &mut row.tracks[..3] {
        t.problem = Some(PROBLEM.into());
    }
    row.warnings = vec![WARNING.into(); 8];
    row
}

struct Setup {
    core: Arc<FakeCore>,
    /// The demo's session and window.
    fake: Arc<FakeSession>,
    window: WindowHandle<DocumentWindow>,
    app: Entity<AppState>,
    panels: Rc<FakePanels>,
    cx: TestAppContext,
}

/// The app with the demo open and `FOLDER` holding `row`.
fn setup(cx: &mut TestAppContext, row: StemsInfoRow) -> Setup {
    let core = Arc::new(FakeCore::new());
    let fake = Arc::new(demo_fake());
    core.hand_out("new_demo", fake.clone());
    core.set_stems_info(FOLDER, row);
    let store = DocumentStore::with_core(core.clone());
    let panels = Rc::new(FakePanels::default());
    let backend: Rc<dyn PanelBackend> = panels.clone();
    let (app, window) = cx.update(|cx| {
        let app = vizdaw_gpui::install(store, cx);
        set_backend(backend, cx);
        (app, vizdaw_gpui::new_demo(cx).expect("a demo window"))
    });
    cx.run_until_parked();
    Setup {
        core,
        fake,
        window,
        app,
        panels,
        cx: cx.clone(),
    }
}

/// [`setup`], then the demo's window closes: no window is open.
fn setup_with_no_window(cx: &mut TestAppContext, row: StemsInfoRow) -> Setup {
    // As on macOS, wherever the test runs.
    cx.update(|cx| cx.set_global(QuitsWithLastWindow(false)));
    let mut s = setup(cx, row);
    let demo = s.window;
    demo.update(&mut s.cx, |_, window, _| window.remove_window())
        .unwrap();
    s.cx.run_until_parked();
    assert!(s.cx.windows().is_empty());
    s
}

/// What `window` (a document's or a dialog) drew last.
fn nodes(window: AnyWindowHandle, cx: &mut TestAppContext) -> Vec<Value> {
    let tree = cx.update(|cx| {
        if let Some(w) = window.downcast::<DocumentWindow>() {
            return w.read(cx).unwrap().registry().borrow().tree();
        }
        let w = window.downcast::<SheetDialog>().expect("a dialog");
        w.read(cx).unwrap().registry().borrow().tree()
    });
    tree["nodes"].as_array().unwrap().clone()
}

/// The frame of `n`: left, top, right, bottom.
fn frame(n: &Value) -> (f64, f64, f64, f64) {
    let f = |k: &str| n["frame"][k].as_f64().unwrap();
    (f("x"), f("y"), f("x") + f("width"), f("y") + f("height"))
}

impl Setup {
    /// The panel, answered with `FOLDER`, and its read.
    fn choose(&mut self) {
        self.cx.update(choose_import);
        self.cx.run_until_parked();
        assert_eq!(self.panels.rows(), ["21"]);
        self.panels.answer(FOLDER);
        self.cx.run_until_parked();
    }

    /// Another read of `path`, which now holds `row`.
    fn read(&mut self, path: &str, row: StemsInfoRow) {
        self.core.set_stems_info(path, row);
        self.app.clone().update(&mut self.cx, |s, cx| {
            s.store.begin_stems_import(path);
            cx.notify();
        });
        self.cx.run_until_parked();
    }

    fn sheet_in(&self, w: WindowHandle<DocumentWindow>) -> Option<String> {
        w.read_with(&self.cx, |v, _| v.sheet_label()).unwrap()
    }

    fn sheet(&self) -> Option<String> {
        self.sheet_in(self.window)
    }

    fn dialogs(&mut self) -> Vec<WindowHandle<SheetDialog>> {
        let all = self.cx.windows();
        all.into_iter().filter_map(|w| w.downcast()).collect()
    }

    /// The one dialog window, showing the sheet.
    fn dialog(&mut self) -> AnyWindowHandle {
        let d = self.dialogs();
        assert_eq!(d.len(), 1);
        let label = d[0].read_with(&self.cx, |d, _| d.label()).unwrap();
        assert_eq!(label.as_deref(), Some(TITLE));
        d[0].into()
    }

    fn document_windows(&self) -> Vec<WindowHandle<DocumentWindow>> {
        self.app.read_with(&self.cx, |a, _| {
            a.document_windows()
                .filter_map(|w| w.document_window())
                .collect()
        })
    }

    fn visual(&self, w: AnyWindowHandle) -> VisualTestContext {
        VisualTestContext::from_window(w, &self.cx)
    }

    fn keys(&mut self, w: AnyWindowHandle, keys: &str) {
        self.visual(w).simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }

    fn type_in(&mut self, w: AnyWindowHandle, text: &str) {
        self.visual(w).simulate_input(text);
        self.cx.run_until_parked();
    }

    fn node(&mut self, w: AnyWindowHandle, role: &str, label: &str) -> Option<Value> {
        let all = nodes(w, &mut self.cx);
        all.into_iter()
            .rfind(|n| n["role"] == role && n["label"] == label)
    }

    fn expect(&mut self, w: AnyWindowHandle, role: &str, label: &str) -> Value {
        let found = self.node(w, role, label);
        found.unwrap_or_else(|| panic!("no {role} {label:?} in {:?}", nodes(w, &mut self.cx)))
    }

    fn enabled(&mut self, w: AnyWindowHandle, label: &str) -> bool {
        self.expect(w, "button", label)["enabled"] == true
    }

    fn click(&mut self, w: AnyWindowHandle, role: &str, label: &str) {
        let (left, top, right, bottom) = frame(&self.expect(w, role, label));
        let at = point(
            px(((left + right) / 2.) as f32),
            px(((top + bottom) / 2.) as f32),
        );
        self.visual(w).simulate_click(at, Modifiers::none());
        self.cx.run_until_parked();
    }

    /// `w`'s buttons are all inside it.
    fn buttons_are_inside(&mut self, w: AnyWindowHandle) {
        let view = w
            .update(&mut self.cx, |_, window, _| window.viewport_size())
            .unwrap();
        for label in [BACK, ON, "Cancel", "Import"] {
            let (left, top, right, bottom) = frame(&self.expect(w, "button", label));
            assert!(
                left >= 0.
                    && top >= 0.
                    && right <= f64::from(f32::from(view.width))
                    && bottom <= f64::from(f32::from(view.height)),
                "{label}: {left} {top} {right} {bottom} in {view:?}"
            );
        }
    }

    /// The next new project's session, whose import runs `script`.
    fn next_project(&self, script: JobScript) -> Arc<FakeSession> {
        let f = Arc::new(FakeSession::new(vec![seq(9, "New", true, 0)]));
        f.script_job(script);
        self.core.hand_out("new_project", f.clone());
        f
    }

    fn new_projects(&self) -> usize {
        let calls = self.core.calls();
        calls
            .iter()
            .filter(|c| c.starts_with("new_project"))
            .count()
    }

    fn keys_on(&self) -> bool {
        self.app.read_with(&self.cx, |a, _| {
            let doc: DocId = a.store.front().unwrap();
            a.store.document(doc).unwrap().transport_keys_enabled()
        })
    }

    /// How many windows were left each time one closed, from now on. Off
    /// macOS the app quits at 0.
    fn watch_closes(&mut self) -> Rc<RefCell<Vec<usize>>> {
        let left = Rc::new(RefCell::new(vec![]));
        let seen = left.clone();
        self.cx.update(|cx| {
            cx.on_window_closed(move |cx, _| seen.borrow_mut().push(cx.windows().len()))
                .detach();
        });
        left
    }

    /// The app-level alert's dialog: its title and message.
    fn alert(&mut self) -> Option<(String, Option<String>)> {
        let d = self.cx.update(|cx| alerts::dialogs(cx));
        let h = d.first()?.downcast::<AskDialog>()?;
        h.read_with(&self.cx, |d, _| {
            (d.ask().message.clone(), d.ask().detail.clone())
        })
        .ok()
    }

    /// Lets the window polls run a while.
    fn tick(&mut self) {
        for _ in 0..6 {
            self.cx.executor().advance_clock(Duration::from_millis(100));
            self.cx.run_until_parked();
        }
    }
}

fn imports(f: &FakeSession) -> Vec<StemsImportRequestRow> {
    let started = f.jobs_started().into_iter();
    started
        .map(|j| match j.request {
            JobRequest::ImportStems(r) => r,
            other => panic!("{other:?}"),
        })
        .collect()
}

// ---- the sheet ----

#[gpui::test]
fn the_panel_then_the_sheet(cx: &mut TestAppContext) {
    let mut s = setup(cx, info());
    let w = s.window.into();
    s.cx.update(choose_import);
    s.cx.run_until_parked();
    assert_eq!(s.panels.rows(), ["21"]);
    assert_eq!(s.sheet(), None, "nothing until a folder is chosen");
    s.panels.answer(FOLDER);
    s.cx.run_until_parked();
    assert!(s.core.calls().contains(&format!("stems_info({FOLDER})")));
    assert_eq!(s.sheet().as_deref(), Some(TITLE));
    assert!(s.dialogs().is_empty());
    for text in [
        TITLE,
        "Test Song",
        "follows the song (132.8-134.9)",
        "7.6 s",
    ] {
        s.expect(w, "text", text);
    }
    assert!(s.node(w, "textfield", "Tempo").is_none());
    let all = nodes(w, &mut s.cx);
    let boxes: Vec<_> = all.iter().filter(|n| n["role"] == "checkbox").collect();
    let labels: Vec<_> = boxes.iter().map(|n| n["label"].as_str().unwrap()).collect();
    assert_eq!(labels, ["Vocals", "Drums", "Bass", "Keys"]);
    assert!(boxes.iter().all(|n| n["selected"] == true));
    let said = |t: &str| {
        let texts = all.iter().filter(|n| n["role"] == "text");
        texts.filter(|n| n["label"] == t).count()
    };
    assert_eq!(
        (said("audio + MIDI"), said("audio"), said("MIDI")),
        (2, 1, 1)
    );
    assert!(s.enabled(w, "Import") && s.enabled(w, "Cancel"));
    // A tick box is the model's: what is not ticked is left out.
    s.click(w, "checkbox", "Drums");
    assert!(s.expect(w, "checkbox", "Drums")["selected"] != true);
    let left_out = s.app.read_with(&s.cx, |a, _| {
        a.store.stems().unwrap().request().leave_out.clone()
    });
    assert_eq!(left_out, ["Drums"]);
    s.click(w, "checkbox", "Drums");
    assert!(s.expect(w, "checkbox", "Drums")["selected"] == true);
}

#[gpui::test]
fn the_beat_buttons_move_the_bar(cx: &mut TestAppContext) {
    let mut s = setup(cx, info());
    let w = s.window.into();
    s.choose();
    s.expect(w, "text", "7.6 s");
    s.click(w, "button", ON);
    s.expect(w, "text", "8.0 s");
    assert!(s.node(w, "text", "7.6 s").is_none());
    s.click(w, "button", BACK);
    s.click(w, "button", BACK);
    s.expect(w, "text", "7.2 s");
}

#[gpui::test]
fn a_tempo_field_shows_when_the_midi_has_none(cx: &mut TestAppContext) {
    let mut s = setup(cx, without_tempo());
    let w = s.window.into();
    let made = s.next_project(JobScript::done().steps(&[0.5]));
    s.choose();
    s.expect(w, "text", "start of the audio");
    s.expect(w, "text", "BPM");
    assert!(s.node(w, "button", ON).is_none() && s.node(w, "button", BACK).is_none());
    assert_eq!(s.expect(w, "textfield", "Tempo")["value"], "");
    assert!(!s.enabled(w, "Import"), "a tempo is needed");
    s.keys(w, "enter");
    assert_eq!(s.sheet().as_deref(), Some(TITLE));
    // Typed keys stay in the field: the document's are off.
    assert!(s.keys_on());
    let before = s.fake.jobs_started().len();
    s.keys(w, "tab");
    assert!(!s.keys_on());
    s.type_in(w, "133.5");
    assert_eq!(s.expect(w, "textfield", "Tempo")["value"], "133.5");
    assert!(s.enabled(w, "Import"));
    s.keys(w, "enter");
    assert!(s.keys_on());
    assert_eq!(s.sheet(), None);
    assert_eq!(s.fake.jobs_started().len(), before);
    let r = imports(&made).pop().expect("an import");
    assert_eq!((r.tempo, r.downbeat), (Some(133.5), None));
}

/// A read that lands while the sheet is up replaces its state, the field's
/// text with it, even while the field has the keyboard.
#[gpui::test]
fn a_new_read_gives_the_tempo_field_its_text(cx: &mut TestAppContext) {
    let mut s = setup(cx, without_tempo());
    let w = s.window.into();
    s.choose();
    s.keys(w, "tab");
    s.type_in(w, "120");
    // The same folder again keeps what was typed.
    s.read(FOLDER, without_tempo());
    assert_eq!(s.expect(w, "textfield", "Tempo")["value"], "120");
    assert!(s.enabled(w, "Import"));
    // Another folder's tempo is not this one's.
    s.read("/x/Other", without_tempo());
    assert_eq!(s.sheet().as_deref(), Some(TITLE));
    assert_eq!(s.expect(w, "textfield", "Tempo")["value"], "");
    assert!(!s.enabled(w, "Import"));
    let text = s
        .app
        .read_with(&s.cx, |a, _| a.store.stems().unwrap().tempo_text.clone());
    assert_eq!(text, "", "the old text was not typed into the new sheet");
    s.type_in(w, "90");
    assert_eq!(s.expect(w, "textfield", "Tempo")["value"], "90");
    // A folder with a tempo has no field.
    s.read("/x/Third", info());
    assert!(s.node(w, "textfield", "Tempo").is_none());
    s.expect(w, "text", "7.6 s");
    s.keys(w, "escape");
    assert_eq!(s.sheet(), None);
}

#[gpui::test]
fn warnings_and_problems_are_listed(cx: &mut TestAppContext) {
    let mut row = info();
    row.tracks[2].problem = Some(PROBLEM.into());
    row.warnings = vec![WARNING.into(), "Something to know.".into()];
    let mut s = setup(cx, row);
    let w = s.window.into();
    s.choose();
    for text in [PROBLEM, WARNING, "Something to know."] {
        s.expect(w, "text", text);
    }
    assert!(!s.enabled(w, "Import"), "a ticked track has a problem");
    s.keys(w, "enter");
    s.click(w, "button", "Import");
    assert_eq!(s.sheet().as_deref(), Some(TITLE));
    assert_eq!(s.new_projects(), 0);
    s.click(w, "checkbox", "Bass");
    assert!(s.enabled(w, "Import"));
    s.expect(w, "text", PROBLEM);
}

/// A problem longer than the card is wide wraps inside it: its end says why
/// Import is off.
#[gpui::test]
fn a_long_problem_wraps_inside_the_card(cx: &mut TestAppContext) {
    const LONG: &str = "The audio file Test Song (Bass).wav could not be read: 12-bit WAV \
                        isn't read; use 8, 16, 24 or 32-bit PCM or 32 or 64-bit float.";
    let mut row = info();
    row.tracks[2].problem = Some(LONG.into());
    let mut s = setup(cx, row);
    let w = s.window.into();
    s.choose();
    let (card_left, _, card_right, _) = frame(&s.expect(w, "sheet", TITLE));
    let (left, top, right, bottom) = frame(&s.expect(w, "text", LONG));
    assert!(
        left >= card_left && right <= card_right,
        "the problem is {left} to {right}, the card {card_left} to {card_right}"
    );
    let line = {
        let (_, top, _, bottom) = frame(&s.expect(w, "text", TITLE));
        bottom - top
    };
    assert!(bottom - top > 1.5 * line, "{} is one line", bottom - top);
}

#[gpui::test]
fn cancel_and_escape_change_nothing(cx: &mut TestAppContext) {
    let mut s = setup(cx, info());
    let w = s.window.into();
    for escape in [false, true] {
        s.choose();
        s.click(w, "button", ON);
        if escape {
            s.keys(w, "escape");
        } else {
            s.click(w, "button", "Cancel");
        }
        assert_eq!(s.sheet(), None);
        assert_eq!((s.new_projects(), s.cx.windows().len()), (0, 1));
        assert!(s.fake.jobs_started().is_empty());
        // It stays away.
        s.tick();
        assert_eq!(s.sheet(), None);
        assert!(s.dialogs().is_empty());
    }
}

#[gpui::test]
fn import_opens_the_new_projects_window(cx: &mut TestAppContext) {
    let mut s = setup(cx, info());
    let w = s.window.into();
    let made = s.next_project(JobScript::done().steps(&[0.5, 0.5, 0.5]));
    s.choose();
    s.click(w, "button", ON);
    s.click(w, "checkbox", "Keys");
    s.click(w, "button", "Import");
    assert_eq!(s.sheet(), None);
    assert_eq!(
        imports(&made),
        [StemsImportRequestRow {
            path: FOLDER.into(),
            downbeat: Some(18),
            tempo: None,
            leave_out: vec!["Keys".into()],
            expected: Some(info().tracks),
        }]
    );
    assert!(s.fake.jobs_started().is_empty(), "not into the open song");
    assert_eq!(s.new_projects(), 1);
    let windows = s.document_windows();
    assert_eq!(windows.len(), 2);
    // The job's progress and its Cancel are the new window's banner.
    let new = *windows.iter().find(|h| **h != s.window).unwrap();
    s.expect(new.into(), "progress", "Importing Stems\u{2026}");
    s.expect(new.into(), "button", "Cancel");
}

// ---- where it shows ----

#[gpui::test]
fn with_no_window_it_is_a_dialog_of_its_own(cx: &mut TestAppContext) {
    let mut s = setup_with_no_window(cx, thirty_tracks());
    s.choose();
    let w = s.dialog();
    s.expect(w, "checkbox", "Track 30");
    s.buttons_are_inside(w);
    // Ten tracks show above the buttons.
    let tenth = frame(&s.expect(w, "checkbox", "Track 10")).3;
    let import = frame(&s.expect(w, "button", "Import")).1;
    assert!(tenth < import, "{tenth} {import}");
    let height = |s: &mut Setup, w: AnyWindowHandle| {
        w.update(&mut s.cx, |_, window, _| window.viewport_size().height)
            .unwrap()
    };
    let tall = height(&mut s, w);
    assert!(tall <= px(720.), "it fits the CI screen: {tall:?}");
    // Whatever notifies, there is one.
    s.app.clone().update(&mut s.cx, |_, cx| cx.notify());
    s.cx.run_until_parked();
    assert_eq!(s.dialog(), w);
    // A press and a new read draw.
    s.click(w, "button", ON);
    s.expect(w, "text", "8.0 s");
    s.read("/x/Other", info());
    assert_eq!(s.dialog(), w);
    s.expect(w, "checkbox", "Vocals");
    assert!(s.node(w, "checkbox", "Track 1").is_none());
    s.buttons_are_inside(w);
    s.keys(w, "escape");
    assert!(s.cx.windows().is_empty());
    // A small folder has a smaller dialog.
    s.read("/x/Other", info());
    let w = s.dialog();
    s.buttons_are_inside(w);
    assert!(height(&mut s, w) < tall);
    // Import: the project's window opens before the dialog goes.
    let closes = s.watch_closes();
    let made = s.next_project(JobScript::done().steps(&[0.5]));
    s.keys(w, "enter");
    assert!(s.dialogs().is_empty());
    assert_eq!(imports(&made).len(), 1);
    assert_eq!(s.document_windows().len(), 1);
    assert_eq!(*closes.borrow(), [1]);
}

/// Return in the dialog's tempo field is Import, as in a window's sheet.
#[gpui::test]
fn the_dialogs_tempo_field_takes_keys_and_return_imports(cx: &mut TestAppContext) {
    let mut s = setup_with_no_window(cx, without_tempo());
    let made = s.next_project(JobScript::done().steps(&[0.5]));
    s.choose();
    let w = s.dialog();
    s.keys(w, "tab");
    s.type_in(w, "133.5");
    assert_eq!(s.expect(w, "textfield", "Tempo")["value"], "133.5");
    assert!(s.enabled(w, "Import"));
    s.keys(w, "enter");
    assert!(s.dialogs().is_empty());
    assert_eq!(imports(&made)[0].tempo, Some(133.5));
}

#[gpui::test]
fn a_window_with_a_sheet_up_is_passed_over(cx: &mut TestAppContext) {
    let mut s = setup(cx, info());
    let w: AnyWindowHandle = s.window.into();
    s.visual(w).dispatch_action(FileCommand {
        id: "file.project_settings".into(),
    });
    s.cx.run_until_parked();
    let other = s.sheet().expect("another sheet");
    s.choose();
    assert_eq!(s.sheet(), Some(other.clone()));
    let d = s.dialog();
    s.keys(d, "escape");
    assert!(s.dialogs().is_empty());
    // With a second window, it is on that one.
    let second = s.cx.update(vizdaw_gpui::new_document).unwrap();
    s.cx.run_until_parked();
    s.choose();
    assert_eq!(s.sheet_in(second).as_deref(), Some(TITLE));
    assert_eq!(s.sheet(), Some(other));
    assert!(s.dialogs().is_empty());
}

/// Its window closing is no answer: it shows again.
#[gpui::test]
fn the_sheet_outlives_its_window(cx: &mut TestAppContext) {
    let mut s = setup(cx, info());
    s.choose();
    assert_eq!(s.sheet().as_deref(), Some(TITLE));
    let demo = s.window;
    demo.update(&mut s.cx, |_, window, _| window.remove_window())
        .unwrap();
    s.cx.run_until_parked();
    s.dialog();
}

/// The windows go as the app quits; the sheet doesn't show again.
#[gpui::test]
fn quitting_ends_the_sheet(cx: &mut TestAppContext) {
    let mut s = setup(cx, info());
    s.choose();
    let demo = s.window;
    s.cx.update(vizdaw_gpui::quit_now);
    demo.update(&mut s.cx, |_, window, _| window.remove_window())
        .unwrap();
    s.cx.run_until_parked();
    assert!(s.cx.windows().is_empty());
}

#[gpui::test]
fn thirty_tracks_fit_the_ci_window(cx: &mut TestAppContext) {
    let mut s = setup(cx, thirty_tracks());
    let w: AnyWindowHandle = s.window.into();
    s.visual(w).simulate_resize(size(px(1152.), px(720.)));
    s.choose();
    s.buttons_are_inside(w);
    let (_, top, _, _) = frame(&s.expect(w, "text", TITLE));
    assert!(top >= 0.);
    // The list scrolls: the last track is below what shows, then in it.
    let shown = |s: &mut Setup, label: &str| {
        s.window
            .read_with(&s.cx, |v, _| {
                let r = v.registry().borrow();
                let e = r.elements().iter().find(|e| e.label == label).unwrap();
                r.visible_part(e).is_some()
            })
            .unwrap()
    };
    assert!(shown(&mut s, "Track 1") && !shown(&mut s, "Track 30"));
    let (left, top, _, _) = frame(&s.expect(w, "checkbox", "Track 2"));
    s.visual(w).simulate_event(ScrollEvent {
        position: point(px(left as f32 + 4.), px(top as f32 + 4.)),
        delta: ScrollDelta::Pixels(point(px(0.), px(-5000.))),
        ..Default::default()
    });
    s.cx.run_until_parked();
    assert!(shown(&mut s, "Track 30") && !shown(&mut s, "Track 1"));
    s.click(w, "checkbox", "Track 30");
    assert!(s.expect(w, "checkbox", "Track 30")["selected"] != true);
    s.buttons_are_inside(w);
}

#[gpui::test]
fn nothing_shows_under_the_channel(cx: &mut TestAppContext) {
    // A sheet that is up goes.
    let mut s = setup(cx, info());
    s.choose();
    assert_eq!(s.sheet().as_deref(), Some(TITLE));
    s.cx.update(|cx| {
        vizdaw_gpui::control::pump(&NoCalls, cx);
        AppState::global(cx).update(cx, |_, cx| cx.notify());
    });
    s.cx.run_until_parked();
    assert_eq!(s.sheet(), None);
    // No panel, and a read that lands shows nothing.
    s.cx.update(choose_import);
    s.cx.run_until_parked();
    assert!(s.panels.rows().is_empty());
    s.read(FOLDER, info());
    assert_eq!(s.sheet(), None);
    assert!(s.dialogs().is_empty());
    assert_eq!(s.new_projects(), 0);
}

/// File › Import Stems Folder…, from a window.
#[gpui::test]
fn the_menu_item_opens_the_folder_panel(cx: &mut TestAppContext) {
    let item = AppFileCommand {
        id: "file.import_stems".into(),
    };
    let s = setup(cx, info());
    let w = s.window.into();
    s.visual(w).dispatch_action(item);
    s.cx.run_until_parked();
    assert_eq!(s.panels.rows(), ["21"]);
    s.panels.answer(FOLDER);
    s.cx.run_until_parked();
    assert_eq!(s.sheet().as_deref(), Some(TITLE));
}

/// The same before any window opens (the test platform keeps a closed window
/// as the active one, so `setup_with_no_window` can't send the item).
#[gpui::test]
fn the_menu_item_needs_no_window(cx: &mut TestAppContext) {
    let panels = Rc::new(FakePanels::default());
    let backend: Rc<dyn PanelBackend> = panels.clone();
    cx.update(|cx| {
        vizdaw_gpui::install(DocumentStore::with_core(Arc::new(FakeCore::new())), cx);
        set_backend(backend, cx);
        cx.dispatch_action(&AppFileCommand {
            id: "file.import_stems".into(),
        });
    });
    cx.run_until_parked();
    assert!(cx.windows().is_empty());
    assert_eq!(panels.rows(), ["21"]);
}

// ---- a failed import with no other window ----

/// The made project's window closes, "Import Failed" shows in a dialog, and
/// there is always a window (off macOS the app quits with the last one).
#[gpui::test]
fn a_failed_import_with_no_other_window_is_said(cx: &mut TestAppContext) {
    let mut s = setup_with_no_window(cx, info());
    s.next_project(JobScript::failed("It is damaged.").steps(&[0.5]));
    s.choose();
    let w = s.dialog();
    let closes = s.watch_closes();
    s.keys(w, "enter");
    assert_eq!(s.document_windows().len(), 1);
    s.tick();
    assert!(s.document_windows().is_empty(), "its window closed");
    assert_eq!(s.app.read_with(&s.cx, |a, _| a.store.count()), 0);
    let said = Some(("Import Failed".into(), Some("It is damaged.".into())));
    assert_eq!(s.alert(), said);
    assert!(s.dialogs().is_empty(), "only the alert");
    assert_eq!(*closes.borrow(), [1, 1], "never without a window");
}

/// Off macOS the app quits with its last window, so an empty project opens
/// and OK on the alert leaves it there.
#[gpui::test]
fn a_failed_import_leaves_an_empty_project_off_macos(cx: &mut TestAppContext) {
    let mut s = setup_with_no_window(cx, info());
    s.cx.update(|cx| cx.set_global(QuitsWithLastWindow(true)));
    s.next_project(JobScript::failed("It is damaged.").steps(&[0.5]));
    s.choose();
    let w = s.dialog();
    let closes = s.watch_closes();
    s.keys(w, "enter");
    s.tick();
    let said = Some(("Import Failed".into(), Some("It is damaged.".into())));
    assert_eq!(s.alert(), said);
    assert_eq!(s.document_windows().len(), 1, "an empty project");
    assert_eq!(s.app.read_with(&s.cx, |a, _| a.store.count()), 1);
    let d = s.cx.update(|cx| alerts::dialogs(cx))[0];
    s.keys(d, "enter");
    s.tick();
    assert_eq!(s.alert(), None);
    assert_eq!(s.document_windows().len(), 1, "it stays");
    assert!(!closes.borrow().contains(&0), "never without a window");
}

/// With another project open, no empty one comes.
#[gpui::test]
fn a_failed_import_beside_a_project_adds_none(cx: &mut TestAppContext) {
    let mut s = setup(cx, info());
    s.cx.update(|cx| cx.set_global(QuitsWithLastWindow(true)));
    s.next_project(JobScript::failed("It is damaged.").steps(&[0.5]));
    s.choose();
    let w = s.window;
    s.keys(w.into(), "enter");
    assert_eq!(s.document_windows().len(), 2);
    s.tick();
    assert_eq!(s.document_windows(), [w]);
    assert!(!s.core.calls().iter().any(|c| c == "new_empty"));
}

/// The same when the job can't start.
#[gpui::test]
fn a_refused_import_with_no_other_window_is_said(cx: &mut TestAppContext) {
    let mut s = setup_with_no_window(cx, info());
    let made = s.next_project(JobScript::done());
    let busy = VizError::Busy {
        message: "Not now.".into(),
    };
    made.set_call_error("import_stems", Some(busy));
    s.choose();
    let w = s.dialog();
    let closes = s.watch_closes();
    s.keys(w, "enter");
    let said = Some(("Import Failed".into(), Some("Not now.".into())));
    assert_eq!(s.alert(), said);
    assert!(s.dialogs().is_empty() && s.document_windows().is_empty());
    assert_eq!(*closes.borrow(), [1]);
}
