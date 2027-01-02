//! The Region menu in GPUI (slice 10g Task 5): Normalize…'s sheet, the
//! fades at the transport, Crossfade at Settings › Editing's length, Open
//! in External Editor asking for an editor from the menu item only
//! (Ruling 9), and each window's menu and sheet acting on that window's
//! document (Review Focus 5). Driven through GPUI's test platform with the
//! scripted session, `FakeOpener` and a fake panel backend.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use futures::channel::oneshot;
use gpui::{AnyWindowHandle, App, Entity, TestAppContext, VisualTestContext, WindowHandle};
use serde_json::Value;
use vizdaw_app::external::ExternalTools;
use vizdaw_app::external::opener::FakeOpener;
use vizdaw_app::external::watcher::{FakeClock, FakeProbe};
use vizdaw_app::panels::PanelSpec;
use vizdaw_app::region_commands::{
    CROSSFADE, FADE_IN, JOIN, LOOP, LOOP_OFF, LOOP_UNTIL_NEXT, MUTE, NO_EDITOR, NORMALIZE,
    NORMALIZE_BAD_LEVEL, NORMALIZE_LABEL, OPEN_EXTERNAL, OPEN_IN_DRUM_EDITOR, RENAME,
    SPLIT_AT_PLAYHEAD, UNMUTE,
};
use vizdaw_app::testing::{FakeSession, JobRequest, crossfade_fake, editor_fake, region_fake};
use vizdaw_app::{DocId, DocumentModel, DocumentStore};
use vizdaw_ffi::edit::{
    AudioEdit, CrossfadeLengthRow, EditCommand, EventEdit, LaneRef, RegionEdit,
};
use vizdaw_ffi::events::{EventKindRow, EventRow, FadeShapeRow};
use vizdaw_ffi::selection::SelectionRow;
use vizdaw_gpui::file_panels::{Chosen, PanelBackend, PanelPlace, set_backend};
use vizdaw_gpui::menus::{self, ItemSpec, MenuModel};
use vizdaw_gpui::{AppState, DocumentWindow};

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

    fn answer(&self, chosen: Option<&Path>) {
        let (_, done) = self.shown.borrow_mut().remove(0);
        done.send(Ok(chosen.map(|p| vec![p.to_path_buf()])))
            .unwrap();
    }
}

/// One demo window: its session, its document's opener and the window.
struct Win {
    fake: Arc<FakeSession>,
    opener: Rc<FakeOpener>,
    window: WindowHandle<DocumentWindow>,
    cx: VisualTestContext,
}

struct Setup {
    app: Entity<AppState>,
    panels: Rc<FakePanels>,
    wins: Vec<Win>,
}

/// The app with one demo window per fake, in order; each document has
/// its own `FakeOpener`.
fn setup(cx: &mut TestAppContext, fakes: Vec<FakeSession>) -> Setup {
    let fakes: Vec<Arc<FakeSession>> = fakes.into_iter().map(Arc::new).collect();
    let queue = Mutex::new(fakes.iter().cloned().collect::<VecDeque<_>>());
    let store = DocumentStore::new(
        Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
        Box::new(move || {
            let f = queue.lock().unwrap().pop_front().expect("a fake left");
            Ok(f as Arc<dyn vizdaw_app::session::DocSession>)
        }),
        Box::new(|_| Ok(Arc::new(region_fake()))),
    );
    let panels = Rc::new(FakePanels::default());
    let backend: Rc<dyn PanelBackend> = panels.clone();
    let app = cx.update(|cx| {
        let app = vizdaw_gpui::install(store, cx);
        set_backend(backend, cx);
        app
    });
    let mut wins = Vec::new();
    for fake in fakes {
        let window = cx.update(|cx| vizdaw_gpui::new_demo(cx).expect("a demo window"));
        let vcx = VisualTestContext::from_window(window.into(), cx);
        vcx.run_until_parked();
        let opener = Rc::new(FakeOpener::default());
        let tools = ExternalTools {
            opener: opener.clone(),
            probe: Rc::new(FakeProbe::default()),
            clock: Rc::new(FakeClock::new()),
        };
        let doc = window.read_with(&vcx, |v, _| v.doc()).unwrap();
        app.update(cx, |a, _| {
            a.store.document_mut(doc).unwrap().set_external_tools(tools)
        });
        fake.clear_calls();
        wins.push(Win {
            fake,
            opener,
            window,
            cx: vcx,
        });
    }
    Setup { app, panels, wins }
}

impl Win {
    fn doc(&self) -> DocId {
        self.window.read_with(&self.cx, |v, _| v.doc()).unwrap()
    }

    fn model<R>(&mut self, app: &Entity<AppState>, f: impl FnOnce(&DocumentModel) -> R) -> R {
        let doc = self.doc();
        app.read_with(&self.cx, |a, _| f(a.store.document(doc).unwrap()))
    }

    fn update_model(&mut self, app: &Entity<AppState>, f: impl FnOnce(&mut DocumentModel)) {
        let doc = self.doc();
        app.update(&mut self.cx, |a, cx| {
            a.store.with_document(doc, |d, _| f(d));
            cx.notify();
        });
        self.cx.run_until_parked();
    }

    /// `events` selected on `lanes`.
    fn pick(&mut self, app: &Entity<AppState>, events: &[u64], lanes: &[(u64, u64)]) {
        let row = SelectionRow {
            time_range: None,
            lanes: lanes
                .iter()
                .map(|&(seq, lane)| LaneRef { seq, lane })
                .collect(),
            events: events.to_vec(),
        };
        self.update_model(app, move |d| d.set_selection(row));
    }

    /// The Region menu item `id`, chosen in this window.
    fn menu(&mut self, id: &str) {
        let id = id.to_owned();
        self.window
            .update(&mut self.cx, |_, window, cx| {
                window.dispatch_action(menus::action_for(&id), cx)
            })
            .unwrap();
        self.cx.run_until_parked();
    }

    fn sheet(&mut self) -> Option<String> {
        self.window
            .read_with(&self.cx, |v, _| v.sheet_label())
            .unwrap()
    }

    fn nodes(&mut self) -> Vec<Value> {
        let tree = self
            .window
            .read_with(&self.cx, |v, _| v.registry().borrow().tree())
            .unwrap();
        tree["nodes"].as_array().unwrap().clone()
    }

    fn node(&mut self, role: &str, label: &str) -> Option<Value> {
        self.nodes()
            .into_iter()
            .find(|n| n["role"] == role && n["label"] == label)
    }

    fn type_text(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.cx.run_until_parked();
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }

    fn activate(&mut self) {
        self.window
            .update(&mut self.cx, |_, window, _| window.activate_window())
            .unwrap();
        self.cx.run_until_parked();
    }
}

fn audio(edit: AudioEdit) -> EditCommand {
    EditCommand::Audio { edit }
}

/// An editor the checks accept: a `.app` folder on macOS, an executable
/// file elsewhere (Ruling 6).
fn real_editor(dir: &Path) -> PathBuf {
    let p = dir.join(if cfg!(windows) {
        "Editor.exe"
    } else {
        "Editor.app"
    });
    if cfg!(target_os = "macos") {
        std::fs::create_dir_all(&p).unwrap();
    } else {
        std::fs::write(&p, "#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    p
}

fn editor_of(app: &Entity<AppState>, cx: &mut VisualTestContext) -> Option<PathBuf> {
    app.read_with(cx, |a, _| {
        a.editing.external_editor().map(Path::to_path_buf)
    })
}

/// README 121: the item shows the sheet with the default level; its OK
/// normalizes the selection at the typed level, one undo step.
#[gpui::test]
fn normalize_opens_the_sheet_with_the_default_level(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![region_fake()]);
    let app = s.app.clone();
    let w = &mut s.wins[0];
    w.pick(&app, &[71], &[]);
    w.menu(NORMALIZE);
    assert_eq!(w.sheet().as_deref(), Some("Normalize"));
    let field = w.node("textfield", NORMALIZE_LABEL).expect("the level");
    assert_eq!(field["value"], "-0.3");
    assert!(w.fake.normalizations().is_empty(), "nothing yet");
    // The core's label for the step (the fake labels no edit itself).
    w.fake.set_undo_label(Some("Normalize"));
    w.type_text("-1");
    w.keys("enter");
    assert_eq!(w.sheet(), None);
    assert_eq!(w.fake.normalizations(), [(vec![71], -1.0)]);
    assert_eq!(w.model(&app, |d| d.undo_title()), "Undo Normalize");
}

/// A level out of range is Swift's alert, and nothing is normalized.
#[gpui::test]
fn a_bad_level_is_an_alert_and_normalizes_nothing(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![region_fake()]);
    let app = s.app.clone();
    let w = &mut s.wins[0];
    w.pick(&app, &[71], &[]);
    w.menu(NORMALIZE);
    w.type_text("1");
    w.keys("enter");
    assert_eq!(w.sheet(), None);
    assert_eq!(
        cx.pending_prompt(),
        Some(("Normalize".into(), NORMALIZE_BAD_LEVEL.into()))
    );
    assert!(s.wins[0].fake.normalizations().is_empty());
}

#[gpui::test]
fn escape_cancels_the_sheet(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![region_fake()]);
    let app = s.app.clone();
    let w = &mut s.wins[0];
    w.pick(&app, &[71], &[]);
    w.menu(NORMALIZE);
    w.type_text("-1");
    w.keys("escape");
    assert_eq!(w.sheet(), None);
    assert!(w.fake.normalizations().is_empty());
    assert!(w.fake.edits().is_empty());
}

/// README 121: Fade In to Cursor fades to the transport's position.
#[gpui::test]
fn fade_in_to_cursor_uses_the_transport(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![region_fake()]);
    let app = s.app.clone();
    let w = &mut s.wins[0];
    w.pick(&app, &[71], &[]);
    w.fake.set_transport(|t| t.tick = 15_360);
    w.update_model(&app, |d| {
        d.poll_transport().unwrap();
    });
    w.menu(FADE_IN);
    assert_eq!(
        w.fake.edits().last(),
        Some(&audio(AudioEdit::FadeTo {
            events: vec![71],
            at: 15_360,
            fade_in: true
        }))
    );
}

/// README 281: Crossfade takes Settings › Editing's default length.
#[gpui::test]
fn crossfade_uses_the_settings_length(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![crossfade_fake()]);
    let app = s.app.clone();
    let w = &mut s.wins[0];
    app.update(&mut w.cx, |a, _| {
        let AppState { editing, prefs, .. } = a;
        editing.set_crossfade_ms(50., prefs).unwrap();
    });
    w.pick(&app, &[11], &[(3, 30)]);
    w.menu(CROSSFADE);
    assert_eq!(
        w.fake.edits().last(),
        Some(&audio(AudioEdit::Crossfade {
            event: 11,
            length: CrossfadeLengthRow::UpTo { frames: 2_400 },
            shape: FadeShapeRow::EqualPower,
        }))
    );
}

/// README 185 and Ruling 9: with no editor set the menu item asks for
/// one, keeps it, then opens the copy with it; a cancelled panel opens
/// nothing.
#[gpui::test]
fn open_external_with_no_editor_asks_first(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let editor = real_editor(dir.path());
    let mut s = setup(cx, vec![region_fake()]);
    let app = s.app.clone();
    let panels = s.panels.clone();
    let w = &mut s.wins[0];
    w.pick(&app, &[71], &[]);
    // Cancelled: nothing is kept or opened.
    w.menu(OPEN_EXTERNAL);
    assert_eq!(panels.rows(), ["editing-external-editor"]);
    panels.answer(None);
    w.cx.run_until_parked();
    assert_eq!(editor_of(&app, &mut w.cx), None);
    assert!(w.opener.opened().is_empty());
    assert!(
        !w.fake
            .calls()
            .iter()
            .any(|c| c.starts_with("open_external("))
    );
    // Chosen: kept, then the copy opens with it.
    w.menu(OPEN_EXTERNAL);
    assert_eq!(panels.rows(), ["editing-external-editor"]);
    panels.answer(Some(&editor));
    w.cx.run_until_parked();
    assert_eq!(editor_of(&app, &mut w.cx), Some(editor.clone()));
    let opened = w.opener.opened();
    assert_eq!(opened.len(), 1, "{opened:?}");
    assert_eq!(opened[0].1.as_deref(), Some(editor.as_path()));
    // Asked once only: the editor is set now.
    w.menu(OPEN_EXTERNAL);
    assert!(panels.rows().is_empty());
    assert_eq!(w.opener.opened().len(), 2);
}

/// Ruling 9: a key bound to Open with no editor says so in the status
/// line and never shows the chooser.
#[gpui::test]
fn a_bound_key_with_no_editor_says_so_and_never_asks(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![region_fake()]);
    let app = s.app.clone();
    let panels = s.panels.clone();
    let w = &mut s.wins[0];
    w.cx.update(|_, cx| {
        AppState::global(cx).update(cx, |a, _| {
            let AppState { keys, prefs, .. } = a;
            keys.record(OPEN_EXTERNAL, "⌥⌘J", prefs);
            assert_eq!(keys.message(), None);
        });
        menus::rebind(cx);
    });
    w.pick(&app, &[71], &[]);
    w.keys("secondary-alt-j");
    assert!(panels.rows().is_empty(), "the key never asks");
    assert!(w.opener.opened().is_empty());
    assert_eq!(
        w.model(&app, |d| d.status().map(str::to_owned)).as_deref(),
        Some(NO_EDITOR)
    );
    // The menu item still asks.
    w.menu(OPEN_EXTERNAL);
    assert_eq!(panels.rows(), ["editing-external-editor"]);
}

fn region_items(m: &MenuModel) -> Vec<(&'static str, bool)> {
    m.menus
        .iter()
        .find(|s| s.title == "Audio")
        .expect("an Audio menu")
        .items
        .iter()
        .filter_map(|i| match i {
            ItemSpec::Command { id, enabled, .. } if id.starts_with("region.") => {
                Some((*id, *enabled))
            }
            _ => None,
        })
        .collect()
}

fn model_for(app: &Entity<AppState>, doc: DocId, cx: &mut VisualTestContext) -> MenuModel {
    app.read_with(cx, |a, _| {
        menus::menu_model(a.store.document(doc), a.keys.keymap())
    })
}

/// Review Focus 5: each window's menu reads and acts on its own document.
#[gpui::test]
fn the_menu_acts_on_its_own_windows_document(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![crossfade_fake(), crossfade_fake()]);
    let app = s.app.clone();
    s.wins[0].pick(&app, &[11], &[(3, 30)]);
    let (a_doc, b_doc) = (s.wins[0].doc(), s.wins[1].doc());
    s.wins[1].activate();
    let b_model = model_for(&app, b_doc, &mut s.wins[1].cx);
    assert!(region_items(&b_model).contains(&(CROSSFADE, false)));
    let a_model = model_for(&app, a_doc, &mut s.wins[1].cx);
    assert!(region_items(&a_model).contains(&(CROSSFADE, true)));
    // From B's window: B has nothing to cross, and A is left alone.
    s.wins[1].menu(CROSSFADE);
    assert!(s.wins[0].fake.edits().is_empty(), "A untouched");
    assert!(s.wins[1].fake.edits().is_empty());
    // From A's window: A's pair.
    s.wins[0].activate();
    s.wins[0].menu(CROSSFADE);
    assert_eq!(s.wins[0].fake.edits().len(), 1);
    assert!(s.wins[1].fake.edits().is_empty());
}

/// Review Focus 5: the sheet's OK acts on the window that opened it, even
/// with another window key.
#[gpui::test]
fn the_normalize_sheet_keeps_its_window(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![region_fake(), region_fake()]);
    let app = s.app.clone();
    s.wins[0].pick(&app, &[71], &[]);
    s.wins[1].pick(&app, &[71], &[]);
    s.wins[0].activate();
    s.wins[0].menu(NORMALIZE);
    assert_eq!(s.wins[0].sheet().as_deref(), Some("Normalize"));
    s.wins[1].activate();
    assert_eq!(s.wins[1].sheet(), None);
    s.wins[0].type_text("-1");
    s.wins[0].keys("enter");
    assert_eq!(s.wins[0].fake.normalizations(), [(vec![71], -1.0)]);
    assert!(s.wins[1].fake.normalizations().is_empty());
}

/// No per-frame writes: redrawing a steady window calls nothing and
/// changes no menu.
#[gpui::test]
fn a_steady_window_rebuilds_nothing(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![crossfade_fake()]);
    let app = s.app.clone();
    let w = &mut s.wins[0];
    w.pick(&app, &[11], &[(3, 30)]);
    // One frame first: the mixer model is made once, when first drawn.
    w.cx.update(|_, cx| cx.refresh_windows());
    w.cx.run_until_parked();
    let doc = w.doc();
    let calls = w.fake.calls().len();
    let model = model_for(&app, doc, &mut w.cx);
    let shown = w.cx.update(|_, cx| menus::shown(cx));
    for _ in 0..3 {
        w.cx.update(|_, cx| cx.refresh_windows());
        w.cx.run_until_parked();
    }
    assert_eq!(w.fake.calls().len(), calls, "{:?}", w.fake.calls());
    assert_eq!(model_for(&app, doc, &mut w.cx), model);
    assert_eq!(w.cx.update(|_, cx| menus::shown(cx)), shown);
}

/// Ruling 7: a document takes Settings › Editing's Region parts when its
/// window opens, and again when they change, before any command runs.
#[gpui::test]
fn a_document_takes_the_editing_settings_when_it_opens(cx: &mut TestAppContext) {
    use vizdaw_app::region_commands::ExternalEditorChoice;
    let dir = tempfile::tempdir().unwrap();
    let editor = real_editor(dir.path());
    let store = DocumentStore::new(
        Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
        Box::new(|| Ok(Arc::new(region_fake()))),
        Box::new(|_| Ok(Arc::new(region_fake()))),
    );
    let app = cx.update(|cx| {
        let app = vizdaw_gpui::install(store, cx);
        app.update(cx, |a, _| {
            let AppState { editing, prefs, .. } = a;
            editing
                .set_external_editor(Some(editor.clone()), prefs)
                .unwrap();
            editing.set_crossfade_ms(50., prefs).unwrap();
        });
        app
    });
    let window = cx.update(|cx| vizdaw_gpui::new_demo(cx).expect("a demo window"));
    cx.run_until_parked();
    let doc = window.read_with(cx, |v, _| v.doc()).unwrap();
    let prefs = |cx: &mut TestAppContext| {
        app.read_with(cx, |a, _| {
            a.store.document(doc).unwrap().region_prefs().clone()
        })
    };
    let p = prefs(cx);
    assert_eq!(p.editor, ExternalEditorChoice::App(editor));
    assert_eq!(p.crossfade_ms, 50.);
    // Settings › Editing's Clear: the open document follows.
    app.update(cx, |a, _| {
        let AppState { editing, prefs, .. } = a;
        editing.set_external_editor(None, prefs).unwrap();
        a.push_region_prefs();
    });
    assert_eq!(prefs(cx).editor, ExternalEditorChoice::None);
}

// MARK: The region block menu (slice midi-regions Task 12)

const BAR: i64 = 4 * 15_360;

/// Chords (31) holds MIDI region 5 (named "Verse", bar 1) and a muted MIDI
/// region 6 (bar 3); Groove (30) holds audio region 7 over bar 1. The
/// transport stands inside region 5.
fn regions_fake(drum: bool) -> FakeSession {
    let f = editor_fake();
    f.set_blocks(3, 30, vec![]);
    let mut audio = EventRow::blank(7, 0, EventKindRow::AudioRegion);
    audio.duration = BAR;
    audio.media = Some(5);
    audio.frames = 96_000;
    f.set_events(3, 30, vec![audio]);
    let mut a = EventRow::blank(5, 0, EventKindRow::MidiRegion);
    a.duration = BAR;
    a.region_name = Some("Verse".into());
    a.ref_loops = 1;
    let mut b = EventRow::blank(6, 2 * BAR, EventKindRow::MidiRegion);
    b.duration = BAR;
    b.mute = true;
    b.ref_loops = 1;
    f.set_events(3, 31, vec![a, b]);
    if drum {
        use vizdaw_app::session::DocSession;
        let mut lanes = f.lanes(3).unwrap();
        for l in lanes.iter_mut().filter(|l| l.id == 31) {
            l.is_drum = true;
        }
        f.set_lanes(3, lanes);
    }
    f.set_transport(|t| {
        t.seq = Some(3);
        t.tick = BAR / 2;
    });
    f
}

impl Win {
    fn buttons(&mut self) -> Vec<(String, gpui::Point<gpui::Pixels>)> {
        self.window
            .read_with(&self.cx, |v, _| v.registry().borrow().elements().to_vec())
            .unwrap()
            .into_iter()
            .filter(|e| e.role == "button")
            .map(|e| (e.label, e.bounds.center()))
            .collect()
    }

    /// Right-clicks the block whose label starts with `label`.
    fn right_click_block(&mut self, label: &str) {
        let buttons = self.buttons();
        let at = buttons
            .iter()
            .find(|(l, _)| l.starts_with(label))
            .unwrap_or_else(|| panic!("no block {label}: {buttons:?}"))
            .1;
        self.cx
            .simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::none());
        self.cx
            .simulate_mouse_up(at, gpui::MouseButton::Right, gpui::Modifiers::none());
        self.cx.run_until_parked();
    }

    fn titles(&mut self) -> Vec<String> {
        self.window
            .read_with(&self.cx, |v, _| v.registry().borrow().elements().to_vec())
            .unwrap()
            .into_iter()
            .filter(|e| e.role == "menuitem")
            .map(|e| e.label)
            .collect()
    }

    fn choose(&mut self, title: &str) {
        let at = self
            .window
            .read_with(&self.cx, |v, _| v.registry().borrow().elements().to_vec())
            .unwrap()
            .into_iter()
            .find(|e| e.role == "menuitem" && e.label == title)
            .unwrap_or_else(|| panic!("no item {title}"))
            .bounds
            .center();
        self.cx.simulate_click(at, gpui::Modifiers::none());
        self.cx.run_until_parked();
    }
}

fn block_label(w: &mut Win, needle: &str) -> String {
    w.buttons()
        .into_iter()
        .map(|b| b.0)
        .find(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("no block with {needle}"))
}

#[gpui::test]
fn a_midi_region_menu_lists_its_entries_in_order(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![regions_fake(false)]);
    let w = &mut s.wins[0];
    let label = block_label(w, "Verse");
    w.right_click_block(&label);
    assert_eq!(
        w.titles(),
        [
            "Open in Piano Roll",
            "Open in List",
            RENAME,
            MUTE,
            BOUNCE,
            LOOP,
            SPLIT_AT_PLAYHEAD,
            JOIN,
            "Make Reference",
            "Takes",
            "Delete",
        ]
    );
    assert_eq!(RENAME, "Rename\u{2026}");
    // A muted region offers Unmute; a drum track adds the Drum Editor.
    let mut s = setup(cx, vec![regions_fake(true)]);
    let w = &mut s.wins[0];
    let label = block_label(w, "Verse");
    w.right_click_block(&label);
    let titles = w.titles();
    assert_eq!(
        titles[..3],
        ["Open in Piano Roll", "Open in List", OPEN_IN_DRUM_EDITOR]
    );
    assert_eq!(titles[3], RENAME);
}

const BOUNCE: &str = "Bounce in Place";

/// Bounce in Place bounces its own region, or every selected one.
#[gpui::test]
fn bounce_in_place_bounces_the_regions(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![regions_fake(false)]);
    let app = s.app.clone();
    let w = &mut s.wins[0];
    let label = block_label(w, "Verse");
    w.right_click_block(&label);
    w.choose(BOUNCE);
    w.update_model(&app, |d| {
        while !d.jobs().is_empty() {
            d.poll_jobs();
        }
    });
    w.pick(&app, &[7, 5], &[(3, 30), (3, 31)]);
    w.right_click_block(&label);
    w.choose(BOUNCE);
    let jobs = w.fake.jobs_started().into_iter();
    let asked: Vec<Vec<u64>> = jobs
        .filter_map(|j| match j.request {
            JobRequest::BounceInPlace(r) => Some(r.regions),
            _ => None,
        })
        .collect();
    assert_eq!(asked, [vec![5], vec![7, 5]]);
}

/// A key of the user's bounces the selected regions, and asks as the menu does.
#[gpui::test]
fn bounce_in_place_from_a_key(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![regions_fake(false)]);
    let app = s.app.clone();
    let w = &mut s.wins[0];
    w.cx.update(|_, cx| {
        AppState::global(cx).update(cx, |a, _| {
            let AppState { keys, prefs, .. } = a;
            keys.record("region.bounce_in_place", "⌥⌘J", prefs);
            assert_eq!(keys.message(), None);
        });
        menus::rebind(cx);
    });
    w.fake.set_in_place_check(vizdaw_ffi::InPlaceCheckRow {
        question: Some("Reverb X is missing. Bounce Chords without it?".into()),
        ..Default::default()
    });
    w.pick(&app, &[5, 7], &[(3, 30), (3, 31)]);
    w.keys("secondary-alt-j");
    assert_eq!(w.sheet().as_deref(), Some(BOUNCE));
    w.keys("escape");
    assert_eq!(w.sheet(), None);
    assert!(w.fake.jobs_started().is_empty());
    w.keys("secondary-alt-j");
    w.keys("enter");
    assert_eq!(w.sheet(), None);
    let jobs = w.fake.jobs_started();
    let want = vizdaw_ffi::InPlaceRequestRow {
        seq: 3,
        lanes: vec![],
        regions: vec![7, 5],
    };
    assert_eq!(jobs[0].request, JobRequest::BounceInPlace(want));
    let yes = "bounce_in_place without_missing=true".to_owned();
    assert!(w.fake.calls().contains(&yes), "{:?}", w.fake.calls());
}

fn set_mute(events: &[u64], mute: bool) -> EditCommand {
    EditCommand::Event {
        edit: EventEdit::SetMute {
            events: events.to_vec(),
            mute,
        },
    }
}

#[gpui::test]
fn mute_toggles_and_undoes(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![regions_fake(false)]);
    let app = s.app.clone();
    let w = &mut s.wins[0];
    // An unmuted region mutes: one edit on the region event.
    w.right_click_block("MIDI region Verse");
    w.choose(MUTE);
    assert!(w.titles().is_empty(), "the menu closes");
    assert_eq!(w.fake.edits(), [set_mute(&[5], true)]);
    // A muted one offers Unmute and sends the opposite.
    w.right_click_block("MIDI region on Chords, bar 3");
    assert!(w.titles().contains(&UNMUTE.to_owned()));
    assert!(!w.titles().contains(&MUTE.to_owned()));
    w.choose(UNMUTE);
    assert_eq!(w.fake.edits().last(), Some(&set_mute(&[6], false)));
    // One undo step each: Undo reaches the session for the last.
    w.fake.set_undo_label(Some("Unmute"));
    w.update_model(&app, |d| {
        let mut n = d.snapshot().clone();
        n.version += 1;
        n.undo_label = Some("Unmute".into());
        d.apply(n);
        d.undo();
    });
    assert!(
        w.fake.calls().contains(&"undo".to_owned()),
        "{:?}",
        w.fake.calls()
    );
}

#[gpui::test]
fn rename_opens_the_sheet_and_renames(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![regions_fake(false)]);
    let w = &mut s.wins[0];
    w.right_click_block("MIDI region Verse");
    w.choose(RENAME);
    assert_eq!(w.sheet().as_deref(), Some("Rename Region"));
    assert!(
        w.node("text", "A new name for \u{201C}Verse\u{201D}:")
            .is_some()
    );
    let field = w.node("textfield", "Region name").expect("the field");
    assert_eq!(field["value"], "Verse");
    assert!(w.fake.edits().is_empty(), "nothing yet");
    // The field has the keyboard with its text selected.
    w.type_text("Chorus");
    w.keys("enter");
    assert_eq!(w.sheet(), None);
    assert_eq!(
        w.fake.edits(),
        [EditCommand::Region {
            edit: RegionEdit::SetName {
                region: 5,
                name: Some("Chorus".into())
            }
        }]
    );
    // Cancel renames nothing; a blank name clears it.
    w.right_click_block("MIDI region Verse");
    w.choose(RENAME);
    w.keys("escape");
    assert_eq!(w.fake.edits().len(), 1);
    w.right_click_block("MIDI region Verse");
    w.choose(RENAME);
    w.keys("backspace");
    w.keys("enter");
    assert_eq!(
        w.fake.edits().last(),
        Some(&EditCommand::Region {
            edit: RegionEdit::SetName {
                region: 5,
                name: None
            }
        })
    );
}

#[gpui::test]
fn split_at_playhead_from_the_menus_splits_the_region(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![regions_fake(false)]);
    let w = &mut s.wins[0];
    let split = |regions: Vec<u64>| EditCommand::Region {
        edit: RegionEdit::Split {
            regions,
            at: BAR / 2,
        },
    };
    // The region menu acts on the selected (here the clicked) region.
    w.right_click_block("MIDI region Verse");
    w.choose(SPLIT_AT_PLAYHEAD);
    assert_eq!(w.fake.edits(), [split(vec![5])]);
    // The Edit menu's command, with nothing selected: every region under
    // the playhead on the shown tracks.
    let app = s.app.clone();
    let w = &mut s.wins[0];
    w.pick(&app, &[], &[]);
    w.menu("edit.split_at_playhead");
    let edits = w.fake.edits();
    assert_eq!(edits.len(), 2, "one more edit: {edits:?}");
    let Some(EditCommand::Region {
        edit: RegionEdit::Split { regions, at },
    }) = edits.last()
    else {
        panic!("{edits:?}")
    };
    let mut regions = regions.clone();
    regions.sort_unstable();
    assert_eq!((regions, *at), (vec![5, 7], BAR / 2));
}

fn set_loop(regions: Vec<u64>, loops: u32) -> EditCommand {
    EditCommand::Region {
        edit: RegionEdit::SetLoop { regions, loops },
    }
}

/// The open menu's checked items.
fn checked(w: &mut Win) -> Vec<String> {
    w.nodes()
        .into_iter()
        .filter(|n| n["role"] == "menuitem" && n["selected"] == true)
        .map(|n| n["label"].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// MIDI regions Task 18: Loop ▸ lists Off, 2 to 16 and Until next region
/// with the region's own loop checked, and an entry loops the region in
/// one edit. An audio region's menu has no Loop.
#[gpui::test]
fn the_loop_submenu_checks_the_current_count(cx: &mut TestAppContext) {
    for (loops, current) in [(1, LOOP_OFF), (4, "4"), (0, LOOP_UNTIL_NEXT)] {
        let f = regions_fake(false);
        let mut rows = {
            use vizdaw_app::session::DocSession;
            f.lane_events(3, 31).unwrap().events
        };
        for r in rows.iter_mut().filter(|r| r.id == 5) {
            r.ref_loops = loops;
        }
        f.set_events(3, 31, rows);
        let mut s = setup(cx, vec![f]);
        let w = &mut s.wins[0];
        w.right_click_block("MIDI region Verse");
        w.choose(LOOP);
        let titles = w.titles();
        let at = titles.iter().position(|t| t == LOOP_OFF).expect("Off");
        let mut want = vec![LOOP_OFF.to_owned()];
        want.extend((2..=16).map(|n| n.to_string()));
        want.push(LOOP_UNTIL_NEXT.to_owned());
        assert_eq!(titles[at..at + 17], want[..], "{titles:?}");
        assert_eq!(checked(w), [current], "loops {loops}");
        // An entry loops the region; the menu closes.
        w.choose("8");
        assert!(w.titles().is_empty(), "the menu closes");
        assert_eq!(w.fake.edits(), [set_loop(vec![5], 8)]);
        w.right_click_block("MIDI region Verse");
        w.choose(LOOP);
        w.choose(LOOP_UNTIL_NEXT);
        assert_eq!(w.fake.edits().last(), Some(&set_loop(vec![5], 0)));
    }
    assert_eq!(LOOP_UNTIL_NEXT, "Until next region");
    // An audio region's box offers no Loop.
    let mut s = setup(cx, vec![regions_fake(false)]);
    let w = &mut s.wins[0];
    w.right_click_block("Audio region on Groove");
    let titles = w.titles();
    assert!(titles.contains(&RENAME.to_owned()), "{titles:?}");
    assert!(!titles.contains(&LOOP.to_owned()), "{titles:?}");
}

/// MIDI regions Task 19: Join comes after Split at Playhead (ruling R11),
/// enabled with two or more regions selected, and joins them; Edit > Join
/// does the same.
#[gpui::test]
fn join_from_the_menus_joins_the_selected_regions(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![regions_fake(false)]);
    let app = s.app.clone();
    let w = &mut s.wins[0];
    let joined = |regions: Vec<u64>| EditCommand::Region {
        edit: RegionEdit::Join { regions },
    };
    // One region (the clicked one): Join is there but off.
    w.right_click_block("MIDI region Verse");
    let item = w.node("menuitem", JOIN).expect("Join");
    assert_eq!(item["enabled"], false, "{item}");
    w.choose(JOIN);
    assert!(w.fake.edits().is_empty());
    w.keys("escape");
    // Two selected: on, and it joins both.
    w.pick(&app, &[5, 6], &[]);
    w.right_click_block("MIDI region Verse");
    let item = w.node("menuitem", JOIN).expect("Join");
    assert_eq!(item["enabled"], true, "{item}");
    w.choose(JOIN);
    assert!(w.titles().is_empty(), "the menu closes");
    assert_eq!(w.fake.edits(), [joined(vec![5, 6])]);
    // The Edit menu's command acts on the selection too.
    let w = &mut s.wins[0];
    w.pick(&app, &[5, 6], &[]);
    w.menu("edit.join");
    assert_eq!(w.fake.edits().len(), 2, "{:?}", w.fake.edits());
    assert_eq!(w.fake.edits().last(), Some(&joined(vec![5, 6])));
}

/// Edit > Mute or Unmute Regions, so a key can be bound to it: the
/// selected regions all take the opposite of the first one's mute, as
/// the region menu's Mute; with none selected it says so.
#[gpui::test]
fn mute_regions_acts_on_the_selection(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![regions_fake(false)]);
    let app = s.app.clone();
    let w = &mut s.wins[0];
    w.pick(&app, &[5], &[]);
    w.menu("edit.mute_regions");
    assert_eq!(w.fake.edits(), [set_mute(&[5], true)]);
    // 6 is muted already: alone it unmutes, after 5 it mutes with it.
    w.pick(&app, &[6], &[]);
    w.menu("edit.mute_regions");
    assert_eq!(w.fake.edits().last(), Some(&set_mute(&[6], false)));
    w.pick(&app, &[5, 6], &[]);
    w.menu("edit.mute_regions");
    assert_eq!(w.fake.edits().last(), Some(&set_mute(&[5, 6], true)));
    w.pick(&app, &[], &[]);
    w.menu("edit.mute_regions");
    assert_eq!(w.fake.edits().len(), 3, "nothing selected, no edit");
}

/// ⌘L (Edit > Loop or Unloop Regions) loops the selected MIDI regions
/// until the next one; with an audio region among them it leaves that be.
#[gpui::test]
fn loop_regions_has_a_key(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![regions_fake(false)]);
    let app = s.app.clone();
    let w = &mut s.wins[0];
    w.pick(&app, &[7, 5], &[]);
    w.menu("edit.loop_regions");
    assert_eq!(w.fake.edits(), [set_loop(vec![5], 0)]);
    let spec = core_control::registry::find("edit.loop_regions").unwrap();
    assert_eq!(spec.shortcut, Some("⌘L"));
    w.pick(&app, &[7], &[]);
    w.menu("edit.loop_regions");
    assert_eq!(w.fake.edits().len(), 1, "audio only: no edit");
}

/// ⌘K (Edit > Repeat) asks how many copies, and makes them on Enter.
#[gpui::test]
fn repeat_asks_for_the_copies(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![regions_fake(false)]);
    let app = s.app.clone();
    let w = &mut s.wins[0];
    let spec = core_control::registry::find("edit.repeat").unwrap();
    assert_eq!(spec.shortcut, Some("⌘K"));
    w.menu("edit.repeat");
    assert_eq!(w.sheet(), None, "nothing selected");
    w.pick(&app, &[5], &[]);
    w.menu("edit.repeat");
    assert_eq!(w.sheet().as_deref(), Some("Repeat"));
    let field = w.node("textfield", "Copies").expect("the field");
    assert_eq!(field["value"], "1");
    w.type_text("3");
    w.keys("enter");
    assert_eq!(w.sheet(), None);
    let steps: Vec<(String, usize)> = w
        .fake
        .edit_alls()
        .into_iter()
        .map(|(label, cmds)| (label, cmds.len()))
        .collect();
    assert_eq!(steps, [("Repeat".to_owned(), 3)]);
}

/// Edit > Rename Region… opens the region menu's own sheet on the one
/// selected region.
#[gpui::test]
fn rename_region_opens_the_sheet_on_the_selection(cx: &mut TestAppContext) {
    let mut s = setup(cx, vec![regions_fake(false)]);
    let app = s.app.clone();
    let w = &mut s.wins[0];
    w.pick(&app, &[5, 6], &[]);
    w.menu("edit.rename_region");
    assert_eq!(w.sheet(), None, "two regions: which one?");
    w.pick(&app, &[5], &[]);
    w.menu("edit.rename_region");
    assert_eq!(w.sheet().as_deref(), Some("Rename Region"));
    let field = w.node("textfield", "Region name").expect("the field");
    assert_eq!(field["value"], "Verse");
    w.type_text("Chorus");
    w.keys("enter");
    assert_eq!(
        w.fake.edits(),
        [EditCommand::Region {
            edit: RegionEdit::SetName {
                region: 5,
                name: Some("Chorus".into())
            }
        }]
    );
}
