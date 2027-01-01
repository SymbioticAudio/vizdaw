//! The Preset menu of a plug-in window on the real core: files are listed
//! and loaded on a worker, one load at a time (own presets).

use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use gpui::{AnyWindowHandle, Modifiers, TestAppContext, VisualTestContext};
use vizdaw_app::testing::FakeSession;
use vizdaw_app::{DocId, DocSession, DocumentStore};
use vizdaw_ffi::snapshot::{PluginFormatTag, PluginRefRow, SlotStatus};
use vizdaw_ffi::{PresetFrom, Session};
use vizdaw_gpui::plugin_windows::{self, PluginWindowView};
use vizdaw_gpui::registry::Element;

struct Song {
    session: Arc<Session>,
    slot: u64,
    doc: DocId,
    window: AnyWindowHandle,
    cx: VisualTestContext,
    _trash: tempfile::TempDir,
}

/// Offline, in a support folder of the test's own.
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

/// The demo song with a Compressor that runs; its slot.
fn demo() -> (Arc<Session>, u64) {
    let s = Session::new_demo().unwrap();
    let strip = s.mixer().unwrap().strips[0].id;
    let compressor = PluginRefRow {
        format: PluginFormatTag::Builtin,
        id: "compressor".into(),
        name: "Compressor".into(),
        vendor: "VizDAW".into(),
        version: "1".into(),
    };
    s.add_insert(strip, None, compressor).unwrap();
    let start = Instant::now();
    loop {
        let slots = s.plugin_slots().unwrap();
        let ours = slots.iter().find(|x| x.plugin.id == "compressor").unwrap();
        if ours.status == SlotStatus::Live {
            return (s, ours.id);
        }
        assert!(start.elapsed() < Duration::from_secs(20), "it never ran");
        s.idle().unwrap();
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// That song with the window of the Compressor open.
fn song(cx: &mut TestAppContext) -> Song {
    offline();
    let (session, slot) = demo();
    let trash = tempfile::tempdir().unwrap();
    session.debug_set_trash_dir(Some(trash.path().to_string_lossy().into_owned()));
    let shared: Arc<dyn DocSession> = session.clone();
    let store = DocumentStore::new(
        Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
        Box::new(move || Ok(shared.clone())),
        Box::new(|_| Ok(Arc::new(FakeSession::new(vec![])))),
    );
    let (doc, window) = cx.update(|cx| {
        vizdaw_gpui::install(store, cx);
        let demo = vizdaw_gpui::new_demo(cx).expect("a demo window");
        let doc = demo.read_with(cx, |v, _| v.doc()).unwrap();
        let window = plugin_windows::show_plugin_window(doc, slot, cx).expect("a window");
        (doc, window)
    });
    cx.run_until_parked();
    Song {
        session,
        slot,
        doc,
        window,
        cx: VisualTestContext::from_window(window, cx),
        _trash: trash,
    }
}

impl Song {
    fn elements(&mut self) -> Vec<Element> {
        self.cx.run_until_parked();
        let h = self.window.downcast::<PluginWindowView>().unwrap();
        h.read_with(&self.cx, |v, _| v.registry().borrow().elements().to_vec())
            .unwrap()
    }

    fn find(&mut self, label: &str) -> Option<Element> {
        self.elements().into_iter().find(|e| e.label == label)
    }

    fn click(&mut self, label: &str) {
        let at = self.find(label).unwrap_or_else(|| panic!("no {label}"));
        self.cx
            .simulate_click(at.bounds.center(), Modifiers::none());
    }

    fn face(&mut self) -> String {
        self.find("Preset").unwrap().value.unwrap()
    }

    fn turn(&self, to: &str) {
        use core_control::registry::ArgValue::{Int, Text};
        let args = [
            ("slot".to_owned(), Int(self.slot as i64)),
            ("param".to_owned(), Int(1)),
            ("value".to_owned(), Text(to.to_owned())),
        ];
        let doc = self.doc;
        self.cx.cx.clone().update(|cx| {
            vizdaw_gpui::AppState::global(cx).update(cx, |s, cx| {
                let ran = s.store.with_document(doc, |d, _| {
                    vizdaw_app::commands::run("mixer.set_param", &args, d)
                });
                ran.unwrap().unwrap();
                cx.notify();
            })
        });
    }

    /// Saves the sound as another running copy would: no window hears it.
    fn save_elsewhere(&self, name: &str) {
        let work = self.session.preset_save(self.slot, name.into(), None);
        let _ = work.unwrap().run();
    }

    fn last_step(&self) -> Option<String> {
        let snapshot = self.session.snapshot().unwrap();
        snapshot.undo_label
    }
}

#[gpui::test]
fn a_preset_of_the_users_is_listed_and_loaded(cx: &mut TestAppContext) {
    let mut s = song(cx);
    s.turn("-40");
    s.save_elsewhere("Listed Later");
    assert!(s.session.plugin_presets(s.slot).unwrap().yours.is_empty());
    s.turn("-10");
    s.click("Preset");
    assert!(s.find("Listed Later").is_some(), "read as the menu opened");
    s.click("Listed Later");
    assert_eq!(s.face(), "Listed Later");
    assert_eq!(s.last_step().as_deref(), Some("Load Preset"));
    s.click("Preset");
    assert!(s.find("Listed Later").unwrap().selected, "ticked");
    s.click("Gentle Bus");
    assert_eq!(s.face(), "Gentle Bus");
}

/// The first of two picks loads; the second is not queued behind it.
#[gpui::test]
fn one_preset_loads_at_a_time(cx: &mut TestAppContext) {
    let mut s = song(cx);
    s.turn("-40");
    s.save_elsewhere("First");
    s.turn("-10");
    s.save_elsewhere("Second");
    s.turn("-20");
    let (doc, slot) = (s.doc, s.slot);
    let load = move |name: &str, cx: &mut gpui::App| {
        plugin_windows::load_preset(doc, slot, name, PresetFrom::Yours, None, cx);
    };
    s.cx.update(|_, cx| {
        load("First", cx);
        load("Second", cx);
        let app = vizdaw_gpui::AppState::global(cx).read(cx);
        assert!(app.plugin_windows().is_preset_loading(doc, slot));
    });
    assert_eq!(s.face(), "First");
    let loading = |s: &Song| {
        s.cx.cx.clone().update(|cx| {
            let app = vizdaw_gpui::AppState::global(cx).read(cx);
            app.plugin_windows().is_preset_loading(doc, slot)
        })
    };
    assert!(!loading(&s));
    // Then the next may, also after one that failed.
    s.cx.update(|_, cx| load("Not There", cx));
    s.cx.run_until_parked();
    assert_eq!(s.face(), "First");
    s.cx.update(|_, cx| load("Second", cx));
    assert_eq!(s.face(), "Second");
}
