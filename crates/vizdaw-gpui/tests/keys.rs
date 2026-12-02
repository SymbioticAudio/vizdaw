//! The app's key bindings in GPUI (slice 9c Task 2): the model's keymap
//! drives the menus and the window keys, a change rebinds both at once,
//! saved bindings load at launch, and `keys.*` runs over the channel.

use std::sync::Arc;

use core_control::bindings::Keymap;
use core_control::protocol::{RawRequest, RequestId};
use core_control::{ControlError, ErrorCode};
use gpui::{App, TestAppContext};
use serde_json::{Map, Value, json};
use vizdaw_app::DocumentStore;
use vizdaw_app::testing::{FakeCore, demo_fake};
use vizdaw_gpui::AppState;
use vizdaw_gpui::control::{self, Handled};
use vizdaw_gpui::menus::{self, ItemSpec, RunCommand};

const OPT_CMD_J: &str = "⌥⌘J";
const MINE: &str =
    r#"{"vizdaw_keys": 1, "bindings": {"locator.go_2": ["X"], "track.new_audio": ["⌥⌘J"]}}"#;

fn setup(cx: &mut TestAppContext) {
    let core = Arc::new(FakeCore::new());
    core.hand_out("new_demo", Arc::new(demo_fake()));
    let store = DocumentStore::with_core(core);
    cx.update(|cx| {
        vizdaw_gpui::install(store, cx);
        vizdaw_gpui::new_demo(cx).expect("a demo window");
    });
    cx.run_until_parked();
}

fn run(cx: &mut TestAppContext, id: &str, params: Value) -> Result<Value, ControlError> {
    let mut p = Map::new();
    p.insert("id".into(), id.into());
    p.insert("params".into(), params);
    let raw = RawRequest {
        id: RequestId::Num(1),
        cmd: "command.run".into(),
        params: p,
    };
    let command = core_control::validate(&raw)?;
    let r = cx.update(|cx| match control::handle(&command, cx) {
        Handled::Reply(r) => r,
        _ => panic!("expected a reply"),
    });
    cx.run_until_parked();
    r
}

/// The key the menus show for `id`.
fn menu_key(id: &str, cx: &App) -> Option<String> {
    fn find(items: &[ItemSpec], id: &str) -> Option<Option<String>> {
        for i in items {
            match i {
                ItemSpec::Command { id: i, keys, .. } if *i == id => return Some(keys.clone()),
                ItemSpec::Submenu { items, .. } => {
                    if let Some(k) = find(items, id) {
                        return Some(k);
                    }
                }
                _ => {}
            }
        }
        None
    }
    let shown = menus::shown(cx).expect("menus shown");
    shown
        .menus
        .iter()
        .find_map(|m| find(&m.items, id))
        .flatten()
}

/// The keystrokes bound to `id` in the app's keymap.
fn bound(id: &str, cx: &App) -> Vec<String> {
    let map = cx.key_bindings();
    let map = map.borrow();
    map.bindings_for_action(&RunCommand::new(id))
        .flat_map(|b| b.keystrokes().iter().map(|k| k.inner().key.clone()))
        .collect()
}

#[gpui::test]
fn keys_rebind_moves_the_menu_key_and_the_binding(cx: &mut TestAppContext) {
    setup(cx);
    let before = cx.update(|cx| (menu_key("track.new_audio", cx), bound("locator.go_2", cx)));
    assert_eq!(before.0.as_deref(), Some("⌥⌘A"), "{before:?}");
    assert!(before.1.iter().any(|k| k.contains('2')), "{before:?}");

    cx.update(|cx| {
        AppState::global(cx).update(cx, |s, _| {
            let mut prefs = std::mem::replace(&mut s.prefs, vizdaw_app::Prefs::in_memory());
            s.keys.record("locator.go_2", "X", &mut prefs);
            s.keys.record("track.new_audio", "⌥⌘J", &mut prefs);
            s.prefs = prefs;
        });
        menus::rebind(cx);
    });
    cx.run_until_parked();
    let after = cx.update(|cx| (menu_key("track.new_audio", cx), bound("locator.go_2", cx)));
    assert_eq!(after.0.as_deref(), Some(OPT_CMD_J), "{after:?}");
    assert!(
        after.1.iter().all(|k| !k.contains('2')) && after.1.iter().any(|k| k.contains('x')),
        "{after:?}"
    );
}

#[gpui::test]
fn saved_keys_load_at_launch(cx: &mut TestAppContext) {
    setup(cx);
    let mut prefs = vizdaw_app::Prefs::in_memory();
    prefs
        .set_raw("keys", serde_json::from_str(MINE).unwrap())
        .unwrap();
    cx.update(|cx| {
        AppState::global(cx).update(cx, |s, _| s.set_prefs(prefs));
        menus::rebind(cx);
    });
    cx.run_until_parked();
    let moved = cx.update(|cx| {
        AppState::global(cx)
            .read(cx)
            .keys
            .keymap()
            .chords("locator.go_2")
            .iter()
            .map(|c| c.text())
            .collect::<Vec<_>>()
    });
    assert_eq!(moved, vec!["X".to_string()]);
    let key = cx.update(|cx| menu_key("track.new_audio", cx));
    assert_eq!(key.as_deref(), Some(OPT_CMD_J));
    // Damaged saved keys leave the defaults.
    let mut bad = vizdaw_app::Prefs::in_memory();
    bad.set_raw("keys", json!("nonsense")).unwrap();
    cx.update(|cx| AppState::global(cx).update(cx, |s, _| s.set_prefs(bad)));
    let same = cx.update(|cx| {
        AppState::global(cx)
            .read(cx)
            .keys
            .keymap()
            .chords("locator.go_2")
            == Keymap::default().chords("locator.go_2")
    });
    assert!(same);
}

#[gpui::test]
fn keys_load_over_the_channel_dispatches(cx: &mut TestAppContext) {
    setup(cx);
    let dir = std::env::temp_dir().join(format!("vizkeys-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("mine.vizkeys");
    std::fs::write(&file, MINE).unwrap();

    run(cx, "keys.load", json!({"path": file})).expect("loads");
    assert_eq!(
        cx.update(|cx| menu_key("track.new_audio", cx)).as_deref(),
        Some(OPT_CMD_J)
    );
    assert!(
        cx.update(|cx| bound("locator.go_2", cx))
            .iter()
            .any(|k| k.contains('x'))
    );

    // Save writes what is bound now.
    let out = dir.join("out.vizkeys");
    run(cx, "keys.save", json!({"path": out})).expect("saves");
    assert!(
        std::fs::read_to_string(&out)
            .unwrap()
            .contains("locator.go_2")
    );

    run(cx, "keys.reset", json!({})).expect("resets");
    let k = cx.update(|cx| menu_key("track.new_audio", cx));
    assert!(k.is_some() && k.as_deref() != Some(OPT_CMD_J), "{k:?}");

    // A bad file is a Failed with the title, and changes nothing.
    std::fs::write(&file, "not json").unwrap();
    let e = run(cx, "keys.load", json!({"path": file})).unwrap_err();
    assert_eq!(e.code, ErrorCode::Failed);
    assert!(
        e.message.starts_with("Load Key Bindings Failed: "),
        "{}",
        e.message
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// Keyboard slots (slice 10n Task 8): a sequence's slot key chooses it.
mod slots {
    use super::*;
    use gpui::{Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, VisualTestContext};
    use vizdaw_app::editor::PaneView;
    use vizdaw_app::testing::{FakeSession, lane_row, seq};
    use vizdaw_ffi::VizError;
    use vizdaw_ffi::snapshot::KeySlotRow;
    use vizdaw_ffi::step::StepInputRow;

    const COMMAND: u8 = 8;

    /// Beat has ⌘G (Ctrl+G off macOS, `secondary-g` on both), Groove a
    /// bare Q (a key a field types); Song, the shown one, has none.
    fn fake() -> FakeSession {
        let mut beat = seq(1, "Beat", false, 1);
        beat.keyboard_slot = Some(KeySlotRow {
            key: "g".into(),
            modifiers: COMMAND,
        });
        let mut groove = seq(2, "Groove", false, 2);
        groove.keyboard_slot = Some(KeySlotRow {
            key: "q".into(),
            modifiers: 0,
        });
        let f = FakeSession::new(vec![beat, groove, seq(3, "Song", true, 0)]);
        f.set_lanes(3, vec![lane_row(30, "Chords", false)]);
        f
    }

    struct S {
        fake: Arc<FakeSession>,
        app: gpui::Entity<AppState>,
        window: gpui::WindowHandle<vizdaw_gpui::DocumentWindow>,
        cx: VisualTestContext,
    }

    fn open(cx: &mut TestAppContext, f: FakeSession) -> S {
        let fake = Arc::new(f);
        let shared = fake.clone();
        let store = DocumentStore::new(
            Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
            Box::new(move || Ok(shared.clone())),
            Box::new(|_| Ok(Arc::new(vizdaw_app::testing::demo_fake()))),
        );
        let (app, window) = cx.update(|cx| {
            let app = vizdaw_gpui::install(store, cx);
            (app, vizdaw_gpui::new_demo(cx).expect("a demo window"))
        });
        let vcx = VisualTestContext::from_window(window.into(), cx);
        vcx.run_until_parked();
        S {
            fake,
            app,
            window,
            cx: vcx,
        }
    }

    impl S {
        fn doc(&self) -> vizdaw_app::DocId {
            self.window.read_with(&self.cx, |v, _| v.doc()).unwrap()
        }

        fn model<R>(&mut self, f: impl FnOnce(&vizdaw_app::DocumentModel) -> R) -> R {
            let doc = self.doc();
            self.app
                .read_with(&self.cx, |a, _| f(a.store.document(doc).unwrap()))
        }

        fn update_model(&mut self, f: impl FnOnce(&mut vizdaw_app::DocumentModel)) {
            let doc = self.doc();
            self.app.update(&mut self.cx, |a, cx| {
                a.store.with_document(doc, |d, _| f(d));
                cx.notify();
            });
            self.cx.run_until_parked();
        }

        fn press(&mut self, keys: &str) {
            self.cx.simulate_keystrokes(keys);
            self.cx.run_until_parked();
        }
    }

    #[gpui::test]
    fn a_slot_key_shows_and_plays_its_sequence(cx: &mut TestAppContext) {
        let mut s = open(cx, fake());
        assert_eq!(s.model(|d| d.selected_seq()), Some(3));
        s.press("secondary-g");
        assert_eq!(s.model(|d| d.selected_seq()), Some(1));
        assert_eq!(s.fake.plays_from().last(), Some(&(1, 0, None)));
    }

    #[gpui::test]
    fn during_step_entry_a_slot_enters_a_reference(cx: &mut TestAppContext) {
        let mut s = open(cx, fake());
        s.update_model(|d| d.start_step_entry().expect("step entry"));
        s.press("secondary-g");
        assert_eq!(
            s.fake.step_inputs(),
            [(3, 30, StepInputRow::Reference { seq: 1 })]
        );
        assert_eq!(s.model(|d| d.selected_seq()), Some(3));
        assert!(s.fake.plays_from().is_empty());
    }

    #[gpui::test]
    fn a_slot_key_types_while_a_field_has_the_keyboard(cx: &mut TestAppContext) {
        let mut s = open(cx, fake());
        s.update_model(|d| {
            d.update_layout(|l| {
                let left = &mut l.views.current_mut().left;
                left.view = PaneView::Sequences;
                left.shown = true;
            })
        });
        let at = s
            .window
            .read_with(&s.cx, |v, _| v.registry().borrow().elements().to_vec())
            .unwrap()
            .into_iter()
            .find(|e| e.role == "row" && e.label == "Song")
            .expect("the Song row")
            .bounds
            .center();
        for count in [1, 2] {
            s.cx.simulate_event(MouseDownEvent {
                position: at,
                modifiers: Modifiers::none(),
                button: MouseButton::Left,
                click_count: count,
                first_mouse: false,
            });
            s.cx.simulate_event(MouseUpEvent {
                position: at,
                modifiers: Modifiers::none(),
                button: MouseButton::Left,
                click_count: count,
            });
        }
        s.cx.run_until_parked();
        assert_eq!(s.model(|d| d.renaming_seq()), Some(3));
        s.cx.simulate_input("Q");
        s.press("q");
        assert!(s.fake.plays_from().is_empty());
        assert_eq!(s.model(|d| d.rename_draft().to_owned()), "Qq");
        assert_eq!(s.model(|d| d.selected_seq()), Some(3));
        // A ⌘ chord still plays from the field (Swift `:178`).
        s.press("secondary-g");
        assert_eq!(s.fake.plays_from().last(), Some(&(1, 0, None)));
    }

    #[gpui::test]
    fn a_command_bound_to_the_key_wins_over_the_slot(cx: &mut TestAppContext) {
        let mut s = open(cx, fake());
        s.cx.update(|_, cx| {
            AppState::global(cx).update(cx, |a, _| {
                let mut prefs = std::mem::replace(&mut a.prefs, vizdaw_app::Prefs::in_memory());
                a.keys.record("locator.go_2", "\u{2318}G", &mut prefs);
                a.prefs = prefs;
            });
            menus::rebind(cx);
        });
        s.cx.run_until_parked();
        s.press("secondary-g");
        assert!(s.fake.plays_from().is_empty());
        assert_eq!(s.model(|d| d.selected_seq()), Some(3));
        // The command ran instead (Locator 2 has no position).
        assert_eq!(
            s.model(|d| d.status().map(str::to_owned)).as_deref(),
            Some("Locator 2 is not set.")
        );
    }

    #[gpui::test]
    fn a_refused_slot_press_says_why(cx: &mut TestAppContext) {
        let mut s = open(cx, fake());
        s.fake.set_play_error(Some(VizError::Model {
            message: "The core is busy.".into(),
        }));
        s.press("secondary-g");
        assert_eq!(
            s.model(|d| d.status().map(str::to_owned)),
            Some("The core is busy.".to_owned())
        );
    }

    #[gpui::test]
    fn a_slot_key_acts_on_its_own_window(cx: &mut TestAppContext) {
        let (a, b) = (Arc::new(fake()), Arc::new(fake()));
        let next = std::sync::Mutex::new(vec![b.clone(), a.clone()]);
        let store = DocumentStore::new(
            Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
            Box::new(move || Ok(next.lock().unwrap().pop().expect("two windows"))),
            Box::new(|_| Ok(Arc::new(vizdaw_app::testing::demo_fake()))),
        );
        let (w1, w2) = cx.update(|cx| {
            vizdaw_gpui::install(store, cx);
            (
                vizdaw_gpui::new_demo(cx).expect("window one"),
                vizdaw_gpui::new_demo(cx).expect("window two"),
            )
        });
        let _first = VisualTestContext::from_window(w1.into(), cx);
        let mut second = VisualTestContext::from_window(w2.into(), cx);
        second.run_until_parked();
        second.simulate_keystrokes("secondary-g");
        second.run_until_parked();
        assert!(a.plays_from().is_empty());
        assert_eq!(b.plays_from().last(), Some(&(1, 0, None)));
    }
}
