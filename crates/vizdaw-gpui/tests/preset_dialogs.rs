//! The dialogs that save, rename and delete the user's own presets, on the
//! real core and on the scripted session, and the keys of the preset
//! commands (own presets).

mod mixer_support;

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use core_control::protocol::{RawRequest, RequestId};
use core_control::server::Call;
use core_control::{ControlError, ErrorCode};
use gpui::{
    AnyWindowHandle, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point,
    TestAppContext, VisualTestContext, WindowHandle, px,
};
use mixer_support::setup;
use serde_json::{Value, json};
use vizdaw_app::testing::{FakeSession, mixer_fake, slot_row};
use vizdaw_app::{DocId, DocSession, DocumentStore};
use vizdaw_ffi::snapshot::{PluginFormatTag, PluginRefRow, SlotStatus};
use vizdaw_ffi::{OwnPresetRow, PluginPresetsRow, PresetFrom, Session, VizError};
use vizdaw_gpui::control::{self, CallSource};
use vizdaw_gpui::plugin_windows::{self, PluginWindowView, Subject};
use vizdaw_gpui::registry::Element;
use vizdaw_gpui::sheet_host::SheetDialog;
use vizdaw_gpui::{AppState, menus};

const TAKEN: &str =
    "You already have a Compressor preset with this name. The old one goes to the Trash.";
const OPEN_FIRST: &str = "Open a plug-in window first.";

/// Offline, in a support folder of the tests' own: they share it, so each
/// test has preset names of its own.
fn offline() {
    static SUPPORT: OnceLock<tempfile::TempDir> = OnceLock::new();
    SUPPORT.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        vizdaw_ffi::recovery::set_support_dir(dir.path().to_string_lossy().into_owned()).unwrap();
        dir
    });
    vizdaw_ffi::host::force_offline();
    vizdaw_ffi::host::set_fake_synth(Some(0.0));
    vizdaw_ffi::host::set_offline_rate(48_000.0);
}

fn builtin(id: &str, name: &str) -> PluginRefRow {
    PluginRefRow {
        format: PluginFormatTag::Builtin,
        id: id.into(),
        name: name.into(),
        vendor: "VizDAW".into(),
        version: "1".into(),
    }
}

/// The demo song with built-in `id` that runs; its slot.
fn demo(id: &str, name: &str) -> (Arc<Session>, u64) {
    let s = Session::new_demo().unwrap();
    let strip = s.mixer().unwrap().strips[0].id;
    s.add_insert(strip, None, builtin(id, name)).unwrap();
    let start = Instant::now();
    loop {
        let slots = s.plugin_slots().unwrap();
        let ours = slots.iter().find(|x| x.plugin.id == id).unwrap();
        if ours.status == SlotStatus::Live {
            return (s, ours.id);
        }
        assert!(start.elapsed() < Duration::from_secs(20), "it never ran");
        s.idle().unwrap();
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// A song with a plug-in window open.
struct Song<S> {
    session: Arc<S>,
    slot: u64,
    doc: DocId,
    plugin: AnyWindowHandle,
    cx: TestAppContext,
}

fn opened<S: DocSession + 'static>(session: Arc<S>, slot: u64, cx: &mut TestAppContext) -> Song<S> {
    let shared: Arc<dyn DocSession> = session.clone();
    let store = DocumentStore::new(
        Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
        Box::new(move || Ok(shared.clone())),
        Box::new(|_| Ok(Arc::new(FakeSession::new(vec![])))),
    );
    let (doc, plugin) = cx.update(|cx| {
        vizdaw_gpui::install(store, cx);
        let demo = vizdaw_gpui::new_demo(cx).expect("a demo window");
        let doc = demo.read_with(cx, |v, _| v.doc()).unwrap();
        let window = plugin_windows::show_plugin_window(doc, slot, cx).expect("a window");
        (doc, window)
    });
    cx.run_until_parked();
    // Room for a long menu: the tests' presets are in one folder.
    VisualTestContext::from_window(plugin, cx).simulate_resize(gpui::size(px(700.), px(1600.)));
    cx.run_until_parked();
    Song {
        session,
        slot,
        doc,
        plugin,
        cx: cx.clone(),
    }
}

/// On the real core; the folder is its Trash.
fn song(cx: &mut TestAppContext) -> (Song<Session>, tempfile::TempDir) {
    offline();
    let (session, slot) = demo("compressor", "Compressor");
    let trash = tempfile::tempdir().unwrap();
    session.debug_set_trash_dir(Some(trash.path().to_string_lossy().into_owned()));
    (opened(session, slot, cx), trash)
}

fn own(name: &str, mark: &str) -> OwnPresetRow {
    OwnPresetRow {
        name: name.into(),
        mark: mark.into(),
    }
}

/// On the scripted session, with Bass and Lead of the user's.
fn scripted(cx: &mut TestAppContext) -> Song<FakeSession> {
    let f = mixer_fake();
    f.edit_mixer(|m| m.strips[0].inserts = vec![slot_row(10, "Compressor")]);
    f.set_preset_row(
        10,
        PluginPresetsRow {
            factory: vec!["Vocal".into()],
            yours: vec![own("Bass", "b1"), own("Lead", "1e")],
            offered: true,
            ..Default::default()
        },
    );
    opened(Arc::new(f), 10, cx)
}

impl<S> Song<S> {
    fn dialogs(&mut self) -> Vec<WindowHandle<SheetDialog>> {
        self.cx.run_until_parked();
        let all = self.cx.windows();
        all.into_iter().filter_map(|w| w.downcast()).collect()
    }

    /// The one dialog, which says it is `title`.
    fn dialog(&mut self, title: &str) -> WindowHandle<SheetDialog> {
        let all = self.dialogs();
        assert_eq!(all.len(), 1);
        let label = all[0].read_with(&self.cx, |d, _| d.label()).unwrap();
        let label = label.unwrap();
        let begins = label.strip_prefix(title);
        assert!(
            begins.is_some_and(|of| of.starts_with(" \u{2014} ")),
            "{label}"
        );
        all[0]
    }

    fn drawn(&mut self) -> Vec<Element> {
        let d = self.dialogs()[0];
        d.read_with(&self.cx, |d, _| d.registry().borrow().elements().to_vec())
            .unwrap()
    }

    fn in_dialog(&mut self) -> VisualTestContext {
        let d = self.dialogs()[0];
        VisualTestContext::from_window(d.into(), &self.cx)
    }

    fn typed(&mut self, text: &str) {
        self.in_dialog().simulate_input(text);
        assert_eq!(self.field(), text);
    }

    fn keys(&mut self, keys: &str) {
        self.in_dialog().simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }

    fn field(&mut self) -> String {
        let all = self.drawn();
        let field = all.iter().find(|e| e.role == "textfield");
        field.unwrap().value.clone().unwrap_or_default()
    }

    /// The button's label and whether it can be pressed.
    fn buttons(&mut self) -> Vec<(String, bool)> {
        let all = self.drawn().into_iter().filter(|e| e.role == "button");
        all.map(|e| (e.label, e.enabled)).collect()
    }

    fn can(&mut self, button: &str) -> bool {
        let all = self.buttons();
        let found = all.iter().find(|(l, _)| l == button);
        found.unwrap_or_else(|| panic!("no {button}: {all:?}")).1
    }

    fn says(&mut self, text: &str) -> bool {
        self.drawn().iter().any(|e| e.label == text)
    }

    /// The middle of a button.
    fn at(&mut self, button: &str) -> Point<Pixels> {
        let all = self.drawn();
        let b = all.iter().find(|e| e.role == "button" && e.label == button);
        b.unwrap().bounds.center()
    }

    /// The mouse goes down at `at`, for the `count`th click of a multiple
    /// click.
    fn down(&mut self, at: Point<Pixels>, count: usize) {
        self.in_dialog().simulate_event(MouseDownEvent {
            position: at,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count: count,
            first_mouse: false,
        });
        self.cx.run_until_parked();
    }

    fn up(&mut self, at: Point<Pixels>, count: usize) {
        // After a key only a move tells GPUI that the mouse is there.
        let mut w = self.in_dialog();
        w.simulate_mouse_move(at, MouseButton::Left, Modifiers::none());
        self.in_dialog().simulate_event(MouseUpEvent {
            position: at,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count: count,
        });
        self.cx.run_until_parked();
    }

    /// Both clicks of a double-click where the button is.
    fn twice(&mut self, button: &str) {
        let at = self.at(button);
        for n in 1..=2 {
            self.down(at, n);
            self.up(at, n);
        }
    }

    fn press(&mut self, button: &str) {
        let at = self.at(button);
        self.in_dialog().simulate_click(at, Modifiers::none());
        self.cx.run_until_parked();
    }

    fn header(&mut self) -> Vec<Element> {
        self.cx.run_until_parked();
        let h = self.plugin.downcast::<PluginWindowView>().unwrap();
        h.read_with(&self.cx, |v, _| v.registry().borrow().elements().to_vec())
            .unwrap()
    }

    /// Clicks the last element with this label in the plug-in window: a
    /// submenu's rows come after the menu's.
    fn pick(&mut self, label: &str) {
        let all = self.header();
        let e = all.iter().rfind(|e| e.label == label);
        let at = e
            .unwrap_or_else(|| panic!("no {label}: {all:#?}"))
            .bounds
            .center();
        VisualTestContext::from_window(self.plugin, &self.cx).simulate_click(at, Modifiers::none());
        self.cx.run_until_parked();
    }

    /// Opens a dialog from the menu: Save Preset…, or `act` on `preset`.
    fn ask(&mut self, act: &str, preset: Option<&str>) {
        self.pick("Preset");
        self.pick(act);
        if let Some(preset) = preset {
            self.pick(preset);
        }
    }

    fn status(&mut self) -> Option<String> {
        let doc = self.doc;
        self.cx.update(|cx| {
            let d = AppState::global(cx).read(cx).store.document(doc).unwrap();
            d.status().map(String::from)
        })
    }
}

const SAVE: &str = "Save Preset\u{2026}";

impl Song<Session> {
    fn turn(&mut self, to: &str) {
        use core_control::registry::ArgValue::{Int, Text};
        let args = [
            ("slot".to_owned(), Int(self.slot as i64)),
            ("param".to_owned(), Int(1)),
            ("value".to_owned(), Text(to.to_owned())),
        ];
        let doc = self.doc;
        self.cx.update(|cx| {
            AppState::global(cx).update(cx, |s, cx| {
                let ran = s.store.with_document(doc, |d, _| {
                    vizdaw_app::commands::run("mixer.set_param", &args, d)
                });
                ran.unwrap().unwrap();
                cx.notify();
            })
        });
    }

    /// The threshold the plug-in has.
    fn threshold(&self) -> f64 {
        let all = self.session.params(self.slot).unwrap();
        all.iter().find(|p| p.id == 1).unwrap().value
    }

    /// Saves the sound as another running copy would: no window hears it.
    fn save_elsewhere(&self, name: &str) {
        let work = self.session.preset_save(self.slot, name.into(), None);
        let _ = work.unwrap().run();
    }

    fn load(&mut self, name: &str) {
        let (doc, slot, name) = (self.doc, self.slot, name.to_owned());
        self.cx.update(|cx| {
            plugin_windows::load_preset(doc, slot, &name, PresetFrom::Yours, None, cx);
        });
        self.cx.run_until_parked();
    }

    fn file(&self, name: &str) -> PathBuf {
        let folder = self.session.presets_folder(self.slot).unwrap();
        PathBuf::from(folder).join(format!("{name}.vizpreset"))
    }

    fn bytes(&self, name: &str) -> Option<Vec<u8>> {
        std::fs::read(self.file(name)).ok()
    }
}

fn files(dir: &tempfile::TempDir) -> usize {
    std::fs::read_dir(dir.path()).unwrap().count()
}

#[gpui::test]
fn a_taken_name_turns_save_into_replace(cx: &mut TestAppContext) {
    let (mut s, trash) = song(cx);
    s.turn("-40");
    s.save_elsewhere("Taken One");
    s.turn("-10");
    let old = s.bytes("Taken One").unwrap();
    s.ask(SAVE, None);
    s.dialog("Save Preset");
    assert!(!s.can("Save"), "no name yet");
    s.typed("taken one");
    assert!(s.says(TAKEN), "capitals make no new name");
    assert_eq!(
        s.buttons(),
        [("Cancel".into(), true), ("Replace".into(), true)]
    );
    // Return is Cancel.
    s.keys("enter");
    assert!(s.dialogs().is_empty());
    assert_eq!(s.bytes("Taken One").unwrap(), old);
    assert_eq!(files(&trash), 0);
    s.ask(SAVE, None);
    s.typed("Taken One");
    s.press("Replace");
    assert!(s.dialogs().is_empty());
    assert_ne!(s.bytes("Taken One").unwrap(), old);
    assert_eq!(files(&trash), 1, "the old one");
    s.turn("-30");
    s.load("Taken One");
    assert_eq!(s.threshold(), -10.);
}

#[gpui::test]
fn return_saves_a_new_name(cx: &mut TestAppContext) {
    let (mut s, _trash) = song(cx);
    s.ask(SAVE, None);
    s.typed("Return Saves");
    assert!(s.can("Save"));
    s.keys("enter");
    assert!(s.dialogs().is_empty());
    assert!(s.file("Return Saves").exists());
    assert_eq!(s.status().as_deref(), Some("Save Preset"));
    let face = s.header().into_iter().find(|e| e.label == "Preset");
    assert_eq!(face.unwrap().value.as_deref(), Some("Return Saves"));
}

#[gpui::test]
fn a_name_taken_while_the_dialog_was_open_asks_again(cx: &mut TestAppContext) {
    let (mut s, trash) = song(cx);
    s.ask(SAVE, None);
    s.typed("Just Taken");
    assert!(s.can("Save"));
    s.turn("-40");
    s.save_elsewhere("Just Taken");
    let theirs = s.bytes("Just Taken").unwrap();
    s.turn("-10");
    s.press("Save");
    s.dialog("Save Preset");
    assert_eq!(s.field(), "Just Taken");
    assert!(s.says(TAKEN) && s.can("Replace"));
    assert_eq!(s.bytes("Just Taken").unwrap(), theirs);
    // It is replaced by another before the answer: asked once more.
    std::fs::remove_file(s.file("Just Taken")).unwrap();
    s.turn("-20");
    s.save_elsewhere("Just Taken");
    let theirs = s.bytes("Just Taken").unwrap();
    s.press("Replace");
    s.dialog("Save Preset");
    assert!(s.says(TAKEN) && s.can("Replace"));
    let changed = "The preset \"Just Taken\" is not the one you saw: it was changed. Nothing was changed now.";
    assert!(s.says(changed), "{:#?}", s.drawn());
    assert_eq!(s.bytes("Just Taken").unwrap(), theirs);
    assert_eq!(files(&trash), 0);
    s.press("Replace");
    assert!(s.dialogs().is_empty());
    assert_eq!(files(&trash), 1);
}

#[gpui::test]
fn a_factory_or_bad_name_cannot_be_saved(cx: &mut TestAppContext) {
    let (mut s, _trash) = song(cx);
    s.ask(SAVE, None);
    let texts = |s: &mut Song<Session>| {
        let all = s.drawn().into_iter().filter(|e| e.role == "text");
        all.map(|e| e.label).collect::<Vec<_>>()
    };
    let empty = texts(&mut s);
    assert!(!s.can("Save"));
    s.keys("enter");
    s.dialog("Save Preset");
    s.typed("gentle bus");
    let factory = "\"Gentle Bus\" is a factory preset. Choose another name.";
    assert!(s.says(factory) && !s.can("Save"));
    s.keys("enter");
    s.dialog("Save Preset");
    for (bad, why) in [
        (
            "a\u{200B}b".to_owned(),
            "The name has a character that cannot be seen. Type it again.",
        ),
        (
            "x".repeat(101),
            "The name of a preset has at most 100 characters.",
        ),
    ] {
        s.keys(if cfg!(target_os = "macos") {
            "cmd-a"
        } else {
            "ctrl-a"
        });
        s.typed(&bad);
        assert!(s.says(why) && !s.can("Save"));
    }
    s.keys(if cfg!(target_os = "macos") {
        "cmd-a backspace"
    } else {
        "ctrl-a backspace"
    });
    assert_eq!(texts(&mut s), empty, "an empty one only greys Save");
    assert!(!s.can("Save"));
    s.keys("escape");
    assert!(s.dialogs().is_empty());
}

#[gpui::test]
fn the_sound_saved_is_the_one_playing_when_save_is_pressed(cx: &mut TestAppContext) {
    let (mut s, _trash) = song(cx);
    s.turn("-40");
    s.ask(SAVE, None);
    s.typed("As Pressed");
    s.turn("-30");
    s.press("Save");
    s.turn("-10");
    s.load("As Pressed");
    assert_eq!(s.threshold(), -30.);
}

#[gpui::test]
fn rename_keeps_the_sound(cx: &mut TestAppContext) {
    let (mut s, trash) = song(cx);
    s.turn("-40");
    s.save_elsewhere("Before It");
    s.save_elsewhere("In The Way");
    s.ask("Rename", Some("Before It"));
    s.dialog("Rename Preset");
    assert_eq!(s.field(), "Before It");
    assert!(!s.can("Rename"), "no other name yet");
    // All of it is selected.
    s.typed("In The Way");
    assert!(!s.can("Rename"), "never replaces");
    s.keys("backspace");
    s.in_dialog().simulate_input("y After");
    s.keys("enter");
    assert!(s.dialogs().is_empty());
    assert!(!s.file("Before It").exists() && s.file("In The Way After").exists());
    assert_eq!(files(&trash), 1);
}

#[gpui::test]
fn delete_names_the_preset_and_the_trash(cx: &mut TestAppContext) {
    let (mut s, trash) = song(cx);
    s.save_elsewhere("To Go");
    s.ask("Delete", Some("To Go"));
    s.dialog("Delete Preset");
    assert!(s.says("Delete the Compressor preset \"To Go\"? It goes to the Trash."));
    assert_eq!(
        s.buttons(),
        [("Cancel".into(), true), ("Delete".into(), true)]
    );
    s.keys("enter");
    assert!(s.dialogs().is_empty() && s.file("To Go").exists());
    s.ask("Delete", Some("To Go"));
    s.press("Delete");
    assert!(s.dialogs().is_empty() && !s.file("To Go").exists());
    assert_eq!(files(&trash), 1);
}

/// It was written again after the question: that one is asked about first.
#[gpui::test]
fn a_preset_that_changed_is_not_deleted(cx: &mut TestAppContext) {
    let (mut s, trash) = song(cx);
    s.turn("-40");
    s.save_elsewhere("Moving");
    s.ask("Delete", Some("Moving"));
    std::fs::remove_file(s.file("Moving")).unwrap();
    s.turn("-10");
    s.save_elsewhere("Moving");
    s.press("Delete");
    s.dialog("Delete Preset");
    assert!(s.file("Moving").exists());
    let changed =
        "The preset \"Moving\" is not the one you saw: it was changed. Nothing was changed now.";
    assert!(s.says(changed));
    s.press("Delete");
    assert!(s.dialogs().is_empty() && !s.file("Moving").exists());
    assert_eq!(files(&trash), 1);
}

#[gpui::test]
fn a_slot_removed_while_the_dialog_is_open_closes_it(cx: &mut TestAppContext) {
    let (mut s, _trash) = song(cx);
    s.ask(SAVE, None);
    s.typed("Never Saved");
    let (doc, slot) = (s.doc, s.slot);
    s.cx.update(|cx| {
        AppState::global(cx).update(cx, |a, cx| {
            let gone = a.store.with_document(doc, |d, _| {
                let args = [(
                    "slot".to_owned(),
                    core_control::registry::ArgValue::Int(slot as i64),
                )];
                vizdaw_app::commands::run("mixer.remove_insert", &args, d)
            });
            gone.unwrap().unwrap();
            cx.notify();
        })
    });
    assert!(s.dialogs().is_empty());
    assert!(!s.cx.windows().is_empty(), "the song stays");
}

/// The dialog is the song's: it goes with it.
#[gpui::test]
fn a_closed_song_takes_its_dialog_along(cx: &mut TestAppContext) {
    let mut s = scripted(cx);
    s.ask(SAVE, None);
    s.dialog("Save Preset");
    let doc = s.doc;
    s.cx.update(|cx| {
        AppState::global(cx).update(cx, |a, cx| {
            a.close_document(doc);
            cx.notify();
        })
    });
    assert!(s.dialogs().is_empty());
}

/// The disk refuses: the reason shows, the name stays, and the next try
/// works.
#[gpui::test]
fn a_failed_write_leaves_the_dialog_open(cx: &mut TestAppContext) {
    offline();
    let (session, slot) = demo("gate", "Gate");
    let mut s = opened(session, slot, cx);
    // A file is where the folder should be.
    let folder = PathBuf::from(s.session.presets_folder(slot).unwrap());
    std::fs::remove_dir(&folder).unwrap();
    std::fs::write(&folder, "in the way").unwrap();
    s.ask(SAVE, None);
    s.typed("Try Again");
    s.press("Save");
    s.dialog("Save Preset");
    assert_eq!(s.field(), "Try Again");
    let told = |s: &mut Song<Session>| {
        let all = s.drawn();
        all.iter()
            .any(|e| e.label.starts_with("The preset \"Try Again\" could not be"))
    };
    assert!(told(&mut s), "{:#?}", s.drawn());
    // The name has the keyboard again.
    s.keys("backspace");
    assert_eq!(s.field(), "Try Agai");
    s.in_dialog().simulate_input("n");
    std::fs::remove_file(&folder).unwrap();
    s.press("Save");
    assert!(s.dialogs().is_empty());
    assert!(folder.join("Try Again.vizpreset").exists());
}

/// Whatever is busy, the user reads it in the dialog and the name stays.
#[gpui::test]
fn what_is_busy_is_said_in_the_dialog(cx: &mut TestAppContext) {
    let other = "Another running copy of VizDAW is changing your presets. Wait until it is done, or quit it, and try again.";
    let io = VizError::Io {
        message: other.into(),
    };
    let busy = |m: &str| VizError::Busy { message: m.into() };
    let edit = "Finish the open edit first.";
    let held = "Compressor is still being changed. Let go of its controls and try again.";
    let mut s = scripted(cx);
    for (act, call) in [
        (SAVE, "preset_save"),
        ("Rename", "preset_rename"),
        ("Delete", "preset_delete"),
    ] {
        let preset = (act != SAVE).then_some("Lead");
        let button = act.split(' ').next().unwrap();
        s.ask(act, preset);
        if act != "Delete" {
            s.typed("Solo");
        }
        for (at, e, why) in [
            (call, busy(edit), edit),
            (call, busy(held), held),
            ("preset_finish", io.clone(), other),
        ] {
            s.session.set_call_error(at, Some(e));
            s.press(button);
            assert!(s.says(why), "{act}: {why}");
            if act != "Delete" {
                assert_eq!(s.field(), "Solo");
            }
            s.session.set_call_error(at, None);
        }
        // A drag of the app's own.
        let doc = s.doc;
        let drag = |s: &mut Song<FakeSession>, on: bool| {
            s.cx.update(|cx| {
                AppState::global(cx).update(cx, |a, _| {
                    a.store.with_document(doc, |d, _| match on {
                        true => assert!(d.begin_gesture("Move", vec![])),
                        false => {
                            d.cancel_gesture();
                        }
                    })
                })
            });
        };
        drag(&mut s, true);
        s.press(button);
        assert!(s.says("Finish the drag first."), "{act}");
        drag(&mut s, false);
        s.press(button);
        assert!(s.dialogs().is_empty(), "{act}: done");
    }
}

/// While the files are written the dialog waits, and says so when it takes
/// a while.
#[gpui::test]
fn a_slow_save_says_so(cx: &mut TestAppContext) {
    let mut s = scripted(cx);
    s.cx.update(|cx| plugin_windows::set_preset_delay(Some(Duration::from_secs(3)), cx));
    s.ask(SAVE, None);
    s.typed("Slow");
    s.press("Save");
    assert!(!s.says("Saving\u{2026}"));
    assert!(!s.can("Save") && !s.can("Cancel"));
    s.keys("enter escape");
    s.dialog("Save Preset");
    s.cx.executor().advance_clock(Duration::from_millis(600));
    assert!(s.says("Saving\u{2026}"));
    s.cx.executor().advance_clock(Duration::from_secs(3));
    assert!(s.dialogs().is_empty());
    let calls = s.session.calls();
    assert_eq!(
        calls
            .iter()
            .filter(|c| c.starts_with("preset_save"))
            .count(),
        1
    );
}

/// The window was closed by its close button meanwhile: an error is an
/// alert. The file was written and only the song refused the news, so the
/// alert does not say that the preset was not saved.
#[gpui::test]
fn what_the_song_refuses_after_the_dialog_is_gone_is_an_alert(cx: &mut TestAppContext) {
    let mut s = scripted(cx);
    s.cx.update(|cx| plugin_windows::set_preset_delay(Some(Duration::from_secs(1)), cx));
    s.ask(SAVE, None);
    s.typed("Slow");
    let e = VizError::Io {
        message: "The plug-in host is busy.".into(),
    };
    s.session.set_call_error("preset_finish", Some(e));
    s.press("Save");
    let d = s.dialog("Save Preset");
    d.update(&mut s.cx, |_, w, _| w.remove_window()).unwrap();
    s.cx.executor().advance_clock(Duration::from_secs(2));
    s.cx.run_until_parked();
    let shown = s.cx.update(|cx| vizdaw_gpui::alerts::showing(cx));
    let told = shown.iter().any(|(_, what)| {
        matches!(what, vizdaw_gpui::alerts::Showing::Alert(_, a)
            if a.title == "Preset Failed"
                && a.message == "The preset \"Slow\" was saved, but the plug-in's window may \
                    not show it. The plug-in host is busy.")
    });
    assert!(told, "{shown:?}");
}

/// So was the song: the alert says which preset was not saved, and why.
#[gpui::test]
fn a_failure_after_the_song_is_closed_is_an_alert(cx: &mut TestAppContext) {
    offline();
    let (session, slot) = demo("limiter", "Limiter");
    let mut s = opened(session, slot, cx);
    let folder = PathBuf::from(s.session.presets_folder(slot).unwrap());
    std::fs::remove_dir(&folder).unwrap();
    std::fs::write(&folder, "in the way").unwrap();
    s.cx.update(|cx| plugin_windows::set_preset_delay(Some(Duration::from_secs(1)), cx));
    s.ask(SAVE, None);
    s.typed("Too Late");
    s.press("Save");
    let doc = s.doc;
    s.cx.update(|cx| {
        AppState::global(cx).update(cx, |a, cx| {
            a.close_document(doc);
            cx.notify();
        })
    });
    assert!(s.dialogs().is_empty());
    s.cx.executor().advance_clock(Duration::from_secs(2));
    s.cx.run_until_parked();
    let mut told: Vec<String> = s.cx.update(|cx| {
        let waiting = AppState::global(cx).read(cx).store.alerts();
        waiting.map(|(_, a)| a.message.clone()).collect()
    });
    let shown = s.cx.update(|cx| vizdaw_gpui::alerts::showing(cx));
    told.extend(shown.into_iter().filter_map(|(_, what)| match what {
        vizdaw_gpui::alerts::Showing::Alert(_, a) => Some(a.message),
        _ => None,
    }));
    for window in s.cx.windows() {
        if let Some(d) = window.downcast::<vizdaw_gpui::sheet_host::AskDialog>() {
            told.extend(d.read_with(&s.cx, |d, _| d.ask().detail.clone()).unwrap());
        }
    }
    let begins = "The preset \"Too Late\" was not saved. The preset \"Too Late\" could not be";
    assert!(told.iter().any(|t| t.starts_with(begins)), "{told:?}");
}

/// Another copy saves the name while it is typed: the first click of a
/// double-click is refused, and the second does not say yes to "Replace?".
#[gpui::test]
fn a_double_click_on_save_replaces_nothing(cx: &mut TestAppContext) {
    let (mut s, trash) = song(cx);
    s.ask(SAVE, None);
    s.typed("Twice Save");
    s.turn("-40");
    s.save_elsewhere("Twice Save");
    let theirs = s.bytes("Twice Save").unwrap();
    s.turn("-10");
    s.twice("Save");
    s.dialog("Save Preset");
    assert!(s.can("Replace") && s.says(TAKEN));
    assert_eq!(s.bytes("Twice Save").unwrap(), theirs);
    assert_eq!(files(&trash), 0);
    // A click of its own does.
    s.press("Replace");
    assert!(s.dialogs().is_empty());
    assert_ne!(s.bytes("Twice Save").unwrap(), theirs);
    assert_eq!(files(&trash), 1);
}

#[gpui::test]
fn a_double_click_on_delete_leaves_a_changed_one(cx: &mut TestAppContext) {
    let (mut s, trash) = song(cx);
    s.turn("-40");
    s.save_elsewhere("Twice Delete");
    s.ask("Delete", Some("Twice Delete"));
    std::fs::remove_file(s.file("Twice Delete")).unwrap();
    s.turn("-10");
    s.save_elsewhere("Twice Delete");
    s.twice("Delete");
    s.dialog("Delete Preset");
    assert!(s.file("Twice Delete").exists());
    assert_eq!(files(&trash), 0);
}

/// The button under the mouse became "Replace" while it was down.
#[gpui::test]
fn a_press_that_began_on_save_does_not_replace(cx: &mut TestAppContext) {
    let mut s = scripted(cx);
    s.ask(SAVE, None);
    s.typed("Lea");
    let at = s.at("Save");
    s.down(at, 1);
    // The press took the keyboard from the name.
    s.keys("tab");
    s.in_dialog().simulate_input("d");
    assert_eq!(s.field(), "Lead");
    assert!(s.can("Replace"));
    s.up(at, 1);
    let saves = |s: &Song<FakeSession>| {
        let calls = s.session.calls();
        calls
            .iter()
            .filter(|c| c.starts_with("preset_save"))
            .count()
    };
    s.dialog("Save Preset");
    assert_eq!(saves(&s), 0);
    s.press("Replace");
    assert!(s.dialogs().is_empty());
    assert_eq!(saves(&s), 1);
}

/// The refusal comes while the mouse is down on "Save": no yes either.
#[gpui::test]
fn a_press_answers_only_the_question_it_began_on(cx: &mut TestAppContext) {
    let (mut s, trash) = song(cx);
    s.ask(SAVE, None);
    s.typed("Held Save");
    s.turn("-40");
    s.save_elsewhere("Held Save");
    let theirs = s.bytes("Held Save").unwrap();
    s.turn("-10");
    let at = s.at("Save");
    s.down(at, 1);
    s.keys("enter");
    assert!(s.can("Replace"), "the question came while it was down");
    s.up(at, 1);
    s.dialog("Save Preset");
    assert_eq!(s.bytes("Held Save").unwrap(), theirs);
    assert_eq!(files(&trash), 0);
    // The same for the one file and then another of the name.
    std::fs::remove_file(s.file("Held Save")).unwrap();
    s.turn("-20");
    s.save_elsewhere("Held Save");
    let theirs = s.bytes("Held Save").unwrap();
    s.turn("-5");
    s.press("Replace");
    assert!(s.can("Replace"), "asked again");
    assert_eq!(s.bytes("Held Save").unwrap(), theirs);
    s.press("Replace");
    assert!(s.dialogs().is_empty());
    assert_ne!(s.bytes("Held Save").unwrap(), theirs);
}

/// The write failed for another reason, and the file changed meanwhile: the
/// next press is still about the one that was asked about.
#[gpui::test]
fn after_another_failure_the_question_is_about_the_same_file(cx: &mut TestAppContext) {
    for act in ["Replace", "Delete", "Rename"] {
        let mut s = scripted(cx);
        match act {
            "Replace" => s.ask(SAVE, None),
            act => s.ask(act, Some("Lead")),
        }
        match act {
            "Replace" => s.typed("Lead"),
            "Rename" => s.typed("Solo"),
            _ => {}
        }
        let busy = "Another copy is busy.";
        let e = VizError::Io {
            message: busy.into(),
        };
        s.session.set_call_error("preset_finish", Some(e));
        s.session.set_preset_row(
            10,
            PluginPresetsRow {
                yours: vec![own("Bass", "b1"), own("Lead", "ff")],
                offered: true,
                ..Default::default()
            },
        );
        s.press(act);
        assert!(s.says(busy), "{act}");
        s.session.set_call_error("preset_finish", None);
        s.press(act);
        let calls = s.session.calls();
        let ours = ["preset_save", "preset_rename", "preset_delete"];
        let ours = calls
            .iter()
            .filter(|c| ours.iter().any(|o| c.starts_with(o)))
            .collect::<Vec<_>>();
        assert_eq!(ours.len(), 2, "{act}: {ours:?}");
        assert!(ours.iter().all(|c| c.contains("1e")), "{act}: {ours:?}");
    }
}

/// The preset to replace is gone: the user reads so, and the name is free.
#[gpui::test]
fn a_name_that_is_free_again_is_saved(cx: &mut TestAppContext) {
    let (mut s, trash) = song(cx);
    s.save_elsewhere("Free Again");
    s.ask(SAVE, None);
    s.typed("Free Again");
    assert!(s.can("Replace"));
    std::fs::remove_file(s.file("Free Again")).unwrap();
    s.press("Replace");
    s.dialog("Save Preset");
    assert!(!s.file("Free Again").exists());
    s.press("Save");
    assert!(s.dialogs().is_empty() && s.file("Free Again").exists());
    assert_eq!(files(&trash), 0);
}

/// Two dialogs are told apart by the track and plug-in in their titles.
#[gpui::test]
fn the_title_names_the_track_and_the_plug_in(cx: &mut TestAppContext) {
    let mut s = scripted(cx);
    let window = s.cx.update(|cx| {
        let windows = AppState::global(cx).read(cx).plugin_windows();
        windows.plugin_model(s.doc, 10).unwrap().title()
    });
    assert!(window.ends_with(" \u{2014} Compressor"), "{window}");
    for act in ["Save", "Rename", "Delete"] {
        match act {
            "Save" => s.ask(SAVE, None),
            act => s.ask(act, Some("Lead")),
        }
        let title = format!("{act} Preset");
        let label = s.dialog(&title).read_with(&s.cx, |d, _| d.label()).unwrap();
        assert_eq!(label, Some(format!("{title} \u{2014} {window}")));
        s.keys("escape");
    }
}

/// The sound is about to change: nothing is saved while a preset loads.
#[gpui::test]
fn nothing_is_saved_while_a_preset_loads(cx: &mut TestAppContext) {
    let mut s = scripted(cx);
    s.ask(SAVE, None);
    s.typed("Solo");
    s.cx.update(|cx| plugin_windows::set_preset_delay(Some(Duration::from_secs(3)), cx));
    let doc = s.doc;
    s.cx.update(|cx| {
        plugin_windows::load_preset(doc, 10, "Bass", PresetFrom::Yours, Some("b1".into()), cx);
    });
    let saves = |s: &Song<FakeSession>| {
        let calls = s.session.calls();
        calls
            .iter()
            .filter(|c| c.starts_with("preset_save"))
            .count()
    };
    s.press("Save");
    assert!(s.says("A preset is still loading. Try again when it is done."));
    assert_eq!(saves(&s), 0);
    s.cx.executor().advance_clock(Duration::from_secs(4));
    s.press("Save");
    s.cx.executor().advance_clock(Duration::from_secs(4));
    assert!(s.dialogs().is_empty());
    assert_eq!(saves(&s), 1);
}

/// The dialog would save the sound of another plug-in.
#[gpui::test]
fn a_slot_with_another_plug_in_closes_the_dialog(cx: &mut TestAppContext) {
    let mut s = scripted(cx);
    for (name, stays) in [("Compressor", true), ("Gate", false)] {
        if !stays {
            s.keys("escape");
        }
        s.ask(SAVE, None);
        s.dialog("Save Preset");
        let f = s.session.clone();
        f.edit_mixer(|m| m.strips[0].inserts = vec![slot_row(10, name)]);
        f.set_idle_slots_changed();
        let doc = s.doc;
        s.cx.update(|cx| {
            AppState::global(cx).update(cx, |a, cx| {
                a.store.with_document(doc, |d, _| d.idle());
                cx.notify();
            })
        });
        assert_eq!(s.dialogs().len(), usize::from(stays), "{name}");
    }
}

/// A key asks without the menu, which would have read the files: the dialog
/// reads them, and says at once that another copy has the name.
#[gpui::test]
fn the_dialog_reads_the_presets_as_it_opens(cx: &mut TestAppContext) {
    let (mut s, _trash) = song(cx);
    bind(&mut s);
    s.save_elsewhere("Read Anew");
    let plugin = s.plugin;
    strike(&mut s, plugin, "h");
    s.typed("Read Anew");
    assert!(s.can("Replace") && s.says(TAKEN));
}

/// One dialog for a slot: the same question comes to the front with what
/// was typed, another takes its place.
#[gpui::test]
fn one_dialog_for_a_slot(cx: &mut TestAppContext) {
    let mut s = scripted(cx);
    s.ask(SAVE, None);
    s.typed("Half a na");
    s.ask(SAVE, None);
    s.dialog("Save Preset");
    assert_eq!(s.field(), "Half a na");
    s.ask("Delete", Some("Bass"));
    s.dialog("Delete Preset");
    s.ask("Delete", Some("Lead"));
    assert!(s.says("Delete the Compressor preset \"Lead\"? It goes to the Trash."));
}

/// The app's keys, each with ⌘ (off macOS Ctrl) and ⌥.
fn bind<S>(s: &mut Song<S>) {
    s.cx.update(|cx| {
        AppState::global(cx).update(cx, |a, _| {
            let a = &mut *a;
            for (id, key) in KEYS {
                a.keys.record(id, key, &mut a.prefs);
            }
        });
        menus::rebind(cx);
    });
    s.cx.run_until_parked();
}

const KEYS: [(&str, &str); 5] = [
    ("mixer.load_preset", "⌥⌘G"),
    ("mixer.save_preset", "⌥⌘H"),
    ("mixer.rename_preset", "⌥⌘J"),
    ("mixer.delete_preset", "⌥⌘U"),
    ("plugins.show_presets_folder", "⌥⌘Y"),
];

fn strike<S>(s: &mut Song<S>, window: AnyWindowHandle, letter: &str) {
    let cmd = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    let mut w = VisualTestContext::from_window(window, &s.cx);
    w.update(|window, _| window.activate_window());
    w.run_until_parked();
    w.simulate_keystrokes(&format!("{cmd}-alt-{letter}"));
    w.run_until_parked();
}

#[derive(Default)]
struct Reveals(std::sync::Mutex<Vec<String>>);

impl vizdaw_app::plugin_manager::Revealer for Reveals {
    fn reveal(&self, path: &str) {
        self.0.lock().unwrap().push(path.to_owned());
    }
}

#[gpui::test]
fn a_key_acts_on_the_front_plugin_window(cx: &mut TestAppContext) {
    let mut s = scripted(cx);
    bind(&mut s);
    let shown = Arc::new(Reveals::default());
    let to = shown.clone();
    s.cx.update(|cx| AppState::global(cx).update(cx, |a, _| a.plugin_revealer = to));
    let plugin = s.plugin;
    let rows = |s: &mut Song<FakeSession>| {
        let all = s.header().into_iter().filter(|e| e.role == "menuitem");
        all.map(|e| e.label).collect::<Vec<_>>()
    };
    assert!(rows(&mut s).is_empty());
    strike(&mut s, plugin, "g");
    let menu = rows(&mut s);
    assert!(menu.contains(&"Vocal".to_owned()) && menu.contains(&SAVE.to_owned()));
    strike(&mut s, plugin, "h");
    assert!(rows(&mut s).is_empty(), "the menu closes for the dialog");
    s.dialog("Save Preset");
    s.keys("escape");
    for (letter, act) in [("j", "Rename"), ("u", "Delete")] {
        strike(&mut s, plugin, letter);
        // Its list is open: a pick there asks, and loads nothing.
        s.pick("Lead");
        s.dialog(&format!("{act} Preset"));
        s.keys("escape");
        assert!(s.dialogs().is_empty());
    }
    strike(&mut s, plugin, "y");
    assert_eq!(*shown.0.lock().unwrap(), ["/presets/slot 10"]);

    // The song's own window in front.
    let doc = s.doc;
    let song = s.cx.update(|cx| {
        let app = AppState::global(cx).read(cx);
        app.document_windows()
            .find(|w| w.doc == doc)
            .unwrap()
            .handle
    });
    for letter in ["g", "h", "j", "u"] {
        s.cx.update(|cx| {
            AppState::global(cx).update(cx, |a, _| {
                a.store.with_document(doc, |d, _| d.set_status(None));
            })
        });
        strike(&mut s, song, letter);
        assert_eq!(s.status().as_deref(), Some(OPEN_FIRST), "{letter}");
    }
    assert!(s.dialogs().is_empty() && rows(&mut s).is_empty());
    strike(&mut s, song, "y");
    // The folder of all presets, which this core has not.
    assert_eq!(shown.0.lock().unwrap().len(), 1);
    assert_eq!(
        s.status().as_deref(),
        Some("There is no presets folder here.")
    );
}

/// A window without presets, and a plug-in that is not running.
#[gpui::test]
fn a_key_says_why_there_are_no_presets(cx: &mut TestAppContext) {
    let mut s = scripted(cx);
    bind(&mut s);
    let plugin = s.plugin;
    let off = "Compressor is not running.";
    for (row, why) in [
        (PluginPresetsRow::default(), "This plug-in has no presets."),
        (
            PluginPresetsRow {
                offered: true,
                off_reason: Some(off.into()),
                ..Default::default()
            },
            off,
        ),
    ] {
        s.session.set_preset_row(10, row);
        let doc = s.doc;
        s.cx.update(|cx| {
            plugin_windows::close_window(doc, Subject::Plugin(10), cx);
            plugin_windows::tick(cx);
        });
        s.cx.run_until_parked();
        let again =
            s.cx.update(|cx| plugin_windows::show_plugin_window(doc, 10, cx));
        s.plugin = again.unwrap_or(plugin);
        s.cx.run_until_parked();
        let plugin = s.plugin;
        for letter in ["g", "h", "j", "u"] {
            strike(&mut s, plugin, letter);
            assert_eq!(s.status().as_deref(), Some(why), "{letter}");
        }
        assert!(s.dialogs().is_empty());
    }
}

/// Its window is no plug-in's.
#[gpui::test]
fn a_key_in_the_built_in_synths_window_says_it_has_no_presets(cx: &mut TestAppContext) {
    let (mut s, _trash) = song(cx);
    bind(&mut s);
    let (doc, dests) = (s.doc, s.session.destinations().unwrap());
    let windows = s.cx.update(|cx| {
        let mut all = dests.iter();
        all.find_map(|d| plugin_windows::show_builtin_synth_window(doc, d.id, cx))
    });
    let window = windows.expect("a Built-in Synth");
    for letter in ["g", "h", "j", "u"] {
        strike(&mut s, window, letter);
        let why = "The Built-in Synth has its five sounds and no presets.";
        assert_eq!(s.status().as_deref(), Some(why), "{letter}");
    }
    assert!(s.dialogs().is_empty());
}

#[derive(Default)]
struct Calls {
    queue: RefCell<Vec<Call>>,
    replies: RefCell<Vec<Result<Value, ControlError>>>,
}

impl CallSource for Calls {
    fn next_call(&self) -> Option<Call> {
        self.queue.borrow_mut().pop()
    }
    fn reply(&self, _: u64, outcome: Result<Value, ControlError>) -> bool {
        self.replies.borrow_mut().push(outcome);
        true
    }
    fn extend(&self, _: u64, _: Duration) -> bool {
        true
    }
    fn is_waiting(&self, _: u64) -> bool {
        true
    }
}

fn call(
    calls: &Calls,
    cx: &mut TestAppContext,
    cmd: &str,
    params: Value,
) -> Result<Value, ControlError> {
    let raw = RawRequest {
        id: RequestId::Num(1),
        cmd: cmd.into(),
        params: params.as_object().unwrap().clone(),
    };
    calls.queue.borrow_mut().push(Call {
        token: 1,
        command: core_control::validate(&raw)?,
        conn: 1,
        audit_token: None,
    });
    for _ in 0..20 {
        cx.update(|cx| control::pump(calls, cx));
        cx.run_until_parked();
        if let Some(r) = calls.replies.borrow_mut().pop() {
            return r;
        }
    }
    panic!("{cmd} was never answered");
}

#[gpui::test]
fn under_the_control_channel_no_dialog_opens(cx: &mut TestAppContext) {
    let mut s = scripted(cx);
    bind(&mut s);
    // One that is open goes.
    s.ask(SAVE, None);
    s.dialog("Save Preset");
    let calls = Calls::default();
    let mut c = s.cx.clone();
    for (id, params, dialog) in [
        ("mixer.save_preset", json!({"slot": 10}), "Save Preset"),
        (
            "mixer.rename_preset",
            json!({"slot": 10, "preset": "Lead"}),
            "Rename Preset",
        ),
        ("mixer.delete_preset", json!({"slot": 10}), "Delete Preset"),
    ] {
        let run = json!({"id": id, "params": params});
        let e = call(&calls, &mut c, "command.run", run).unwrap_err();
        assert_eq!(e.code, ErrorCode::DialogRequired, "{id}");
        assert_eq!(e.dialog.as_deref(), Some(dialog));
    }
    call(&calls, &mut c, "state.get", json!({"target": "windows"})).unwrap();
    assert!(s.dialogs().is_empty());
    // With the name it runs, and asks nothing.
    let args = json!({"slot": 10, "name": "New"});
    let run = json!({"id": "mixer.save_preset", "params": args});
    call(&calls, &mut c, "command.run", run).unwrap();
    // A pick in the menu.
    s.ask("Delete", Some("Lead"));
    assert!(s.dialogs().is_empty());
    let said = s.status().unwrap();
    assert!(said.contains("\"Delete Preset\" dialog"), "{said}");
    // The key, in the plug-in window and in the song's.
    let windows = call(&calls, &mut c, "state.get", json!({"target": "windows"})).unwrap();
    let windows = windows["windows"].as_array().unwrap().clone();
    let number = |kind: &str| {
        let w = windows.iter().find(|w| w["kind"] == kind);
        w.unwrap_or_else(|| panic!("no {kind}: {windows:#?}"))["number"].clone()
    };
    let key =
        |window: Value| json!({"key": "h", "modifiers": ["option", "command"], "window": window});
    let e = call(&calls, &mut c, "ui.key", key(number("plugin"))).unwrap_err();
    assert_eq!(e.code, ErrorCode::DialogRequired);
    let e = call(&calls, &mut c, "ui.key", key(number("document"))).unwrap_err();
    assert_eq!(e.message, OPEN_FIRST);
    assert!(s.dialogs().is_empty());
}

/// Both clicks of a double-click arrive, as from a hand: the first picks.
#[gpui::test]
fn a_double_click_over_the_channel_picks_in_the_menu(cx: &mut TestAppContext) {
    let s = scripted(cx);
    let calls = Calls::default();
    let mut c = s.cx.clone();
    let windows = call(&calls, &mut c, "state.get", json!({"target": "windows"})).unwrap();
    let all = windows["windows"].as_array().unwrap();
    let window = &all.iter().find(|w| w["kind"] == "plugin").unwrap()["number"];
    for (label, count, events) in [("Preset", 1, 2), ("Vocal", 2, 4)] {
        let tree = call(&calls, &mut c, "ui.tree", json!({"window": window})).unwrap();
        let nodes = tree["nodes"].as_array().unwrap();
        let node = nodes.iter().rfind(|n| n["label"] == label);
        let id = &node.unwrap_or_else(|| panic!("no {label}: {nodes:#?}"))["id"];
        let click = json!({"window": window, "element": id, "count": count});
        let did = call(&calls, &mut c, "ui.click", click).unwrap();
        assert_eq!(did["events"], events, "{label}");
    }
    let ran = s.session.calls();
    let loads = ran.iter().filter(|c| c.contains("Vocal")).count();
    assert_eq!(loads, 1, "{ran:#?}");
}

/// A name as long as can be and a long reason leave the buttons where they
/// can be pressed.
#[gpui::test]
fn the_buttons_stay_in_the_window(cx: &mut TestAppContext) {
    let mut s = scripted(cx);
    let long = "W".repeat(100);
    s.session.set_preset_row(
        10,
        PluginPresetsRow {
            yours: vec![own(&long, "1")],
            offered: true,
            ..Default::default()
        },
    );
    let why = "No room. ".repeat(60);
    for (act, button) in [("Rename", "Rename"), ("Delete", "Delete")] {
        s.ask(act, Some(&long));
        if act == "Rename" {
            s.typed(&"M".repeat(100));
        }
        let e = VizError::Io {
            message: why.clone(),
        };
        s.session.set_call_error("preset_finish", Some(e));
        s.press(button);
        assert!(s.says(&why));
        let size = s.in_dialog().update(|w, _| w.viewport_size());
        let all = s.drawn();
        for b in all.iter().filter(|e| e.role == "button") {
            assert!(
                b.bounds.bottom() <= size.height - px(8.),
                "{act} {}",
                b.label
            );
            assert!(b.bounds.right() <= size.width, "{act} {}", b.label);
        }
        s.session.set_call_error("preset_finish", None);
    }
}

/// The mixer's window is no plug-in window either.
#[gpui::test]
fn a_menu_command_without_a_plugin_window_says_so(cx: &mut TestAppContext) {
    let mut s = setup(cx, mixer_fake());
    for (id, _) in &KEYS[..4] {
        s.cx.dispatch_action(vizdaw_gpui::RunCommand::new(*id));
        s.cx.run_until_parked();
        s.model(|d| assert_eq!(d.status(), Some(OPEN_FIRST)));
    }
}

/// The menu gives the keyboard back to the plug-in's editor a turn after
/// the dialog was asked for. The dialog is the window in front all the
/// same: what is typed, at once and later, goes into the name.
#[gpui::test]
fn the_dialog_keeps_the_keyboard_from_the_editor(cx: &mut TestAppContext) {
    let f = mixer_fake();
    f.edit_mixer(|m| m.strips[0].inserts = vec![slot_row(10, "Gain")]);
    f.set_editor(
        10,
        Some(vizdaw_ffi::EditorSize {
            width: 500,
            height: 500,
            resizable: false,
        }),
    );
    let row = PluginPresetsRow {
        yours: vec![own("Lead", "1e")],
        offered: true,
        ..Default::default()
    };
    f.set_preset_row(10, row);
    let mut s = opened(Arc::new(f), 10, cx);
    bind(&mut s);
    let (doc, plugin) = (s.doc, s.plugin);
    let later = |s: &mut Song<FakeSession>| {
        for _ in 0..4 {
            s.cx.executor().advance_clock(Duration::from_millis(300));
            s.cx.run_until_parked();
        }
    };
    // Only on macOS does the test platform have an editor, which takes
    // GPUI's focus.
    let editor = |s: &mut Song<FakeSession>| {
        let has = s.cx.update(|cx| {
            plugin.update(cx, |_, window, cx| {
                let app = AppState::global(cx).read(cx);
                app.plugin_windows().editor_focused(doc, 10, window, cx)
            })
        });
        assert_eq!(has.unwrap(), cfg!(target_os = "macos").then_some(true));
    };
    // To the window in front, as the system sends it.
    let front = |s: &mut Song<FakeSession>, text: &str| {
        let window = s.cx.update(|cx| cx.active_window()).unwrap();
        assert!(window.downcast::<SheetDialog>().is_some(), "in front");
        VisualTestContext::from_window(window, &s.cx).simulate_input(text);
    };
    type Ask = fn(&mut Song<FakeSession>, &str);
    let asks: [(&str, Ask); 3] = [
        ("menu", |s, act| match act {
            "Save" => s.ask(SAVE, None),
            act => s.ask(act, Some("Lead")),
        }),
        ("key", |s, act| {
            let letter = ["h", "j", "u"][["Save", "Rename", "Delete"]
                .iter()
                .position(|a| *a == act)
                .unwrap()];
            let window = s.plugin;
            strike(s, window, letter);
            if act != "Save" {
                s.pick("Lead");
            }
        }),
        ("command", |s, act| {
            let id = format!("mixer.{}_preset", act.to_lowercase());
            let mut w = VisualTestContext::from_window(s.plugin, &s.cx);
            w.dispatch_action(vizdaw_gpui::RunCommand::new(
                KEYS.iter().find(|(k, _)| *k == id).unwrap().0,
            ));
            if act != "Save" {
                s.pick("Lead");
            }
        }),
    ];
    for (how, ask) in asks {
        for act in ["Save", "Rename", "Delete"] {
            s.cx.update(|cx| plugin.update(cx, |_, w, _| w.activate_window()))
                .unwrap();
            later(&mut s);
            editor(&mut s);
            ask(&mut s, act);
            s.dialog(&format!("{act} Preset"));
            front(&mut s, "ab");
            later(&mut s);
            front(&mut s, "c");
            if act != "Delete" {
                assert_eq!(s.field(), "abc", "{how}: {act}");
            }
            // The editor has its own window's focus for when that is in
            // front again.
            editor(&mut s);
            s.keys("escape");
            assert!(s.dialogs().is_empty());
        }
    }
}
