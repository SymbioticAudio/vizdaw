//! Settings › Co-Producer (slice 10l Task 7; Swift
//! `CoProducerSettingsView.swift`): the switch, the server's path, the
//! unsaved songs' line, the approvals, time counting, and the two alerts
//! only the composer's own click asks. Nothing here touches the real home or
//! the platform's password store.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use core_control::protocol::{RawRequest, RequestId};
use gpui::{Modifiers, TestAppContext, VisualTestContext, WindowHandle, px};
use serde_json::{Map, json};
use vizdaw_app::co_producer::ApprovalStore;
use vizdaw_app::co_producer::metrics::MetricsRecording;
use vizdaw_app::co_producer::settings::{
    APPROVALS_EMPTY, APPROVALS_TITLE, OFF_SENTENCE, ON_SENTENCE,
};
use vizdaw_app::co_producer::{
    CoProducer, CoProducerMetrics, CoProducerSettings, MemoryApprovalStore, StandInFolders,
    StandingApproval,
};
use vizdaw_app::song_notes::{FakeNotesOpener, NotesOpener};
use vizdaw_app::testing::{
    FakeClientFacts, FakeCore, FakeRecorder, FakeSession, FakeSink, demo_fake,
};
use vizdaw_app::{DocumentStore, Prefs};
use vizdaw_ffi::metrics::MetricsOverviewRow;
use vizdaw_ffi::stand_ins::StandIn;
use vizdaw_gpui::registry::Element;
use vizdaw_gpui::settings_window::{SettingsTab, SettingsWindow, open_settings};
use vizdaw_gpui::song_notes::NotesOpenerGlobal;
use vizdaw_gpui::{AppState, DocumentWindow};

const SWITCH: &str = "Co-Producer";
const TIME_SWITCH: &str = "Count where my time goes";
const DELETE_TIME: &str = "Delete all time records";
const PATH_BUTTON: &str = "Copy the Co-Producer server's path";
const NOTES_DELETE: &str = "Delete the notes and copies of unsaved songs";

struct Setup {
    app: gpui::Entity<AppState>,
    fake: Arc<FakeSession>,
    _doc: WindowHandle<DocumentWindow>,
    cx: VisualTestContext,
    sink: FakeSink,
    rec: FakeRecorder,
    opener: Arc<FakeNotesOpener>,
    list_calls: Arc<AtomicUsize>,
    deletes: Arc<Mutex<Vec<Vec<String>>>>,
    _dir: tempfile::TempDir,
}

struct Seed {
    stand_ins: Vec<StandIn>,
    approvals: Vec<StandingApproval>,
}

fn stand_in(id: &str, bytes: u64) -> StandIn {
    StandIn {
        id: id.into(),
        bytes,
        modified: 0,
    }
}

fn approval(key: &str, name: &str) -> StandingApproval {
    StandingApproval {
        granted: 1_794_830_400.0,
        identifier: None,
        key: key.into(),
        label: Some(name.into()),
        name: name.into(),
        path: Some(format!("/apps/{name}")),
        team: None,
        verified: false,
    }
}

fn no_seed() -> Seed {
    Seed {
        stand_ins: vec![],
        approvals: vec![],
    }
}

fn setup(cx: &mut TestAppContext, seed: Seed) -> Setup {
    let core = Arc::new(FakeCore::new());
    let fake = Arc::new(demo_fake());
    fake.set_path(Some("/songs/Open.vizdaw"));
    fake.set_project_id(Some("open-1"));
    core.hand_out("new_demo", fake.clone());
    let store = DocumentStore::with_core(core);
    let dir = tempfile::tempdir().unwrap();
    let sink = FakeSink::new();
    let rec = FakeRecorder::new();
    let opener = Arc::new(FakeNotesOpener::new(true));
    let list_calls = Arc::new(AtomicUsize::new(0));
    let deletes: Arc<Mutex<Vec<Vec<String>>>> = Arc::default();
    let (app, doc) = cx.update(|cx| {
        let app = vizdaw_gpui::install(store, cx);
        let shared: Arc<dyn NotesOpener> = opener.clone();
        cx.set_global(NotesOpenerGlobal(shared));
        let open_ids = vizdaw_gpui::co_producer::live::open_ids_for_tests(cx);
        let support = dir.path().to_path_buf();
        let (sink2, rec2) = (sink.clone(), rec.clone());
        let (lc, dl) = (list_calls.clone(), deletes.clone());
        app.update(cx, |s, _| {
            s.set_prefs(Prefs::in_memory());
            let store = MemoryApprovalStore::new();
            store.save(&seed.approvals).unwrap();
            let settings = CoProducerSettings::new(
                &mut s.prefs,
                support.clone(),
                Box::new(sink2),
                Box::new(FakeClientFacts::good_chain()),
                Box::new(store),
                Default::default(),
            );
            let metrics = CoProducerMetrics::new(
                &mut s.prefs,
                support.clone(),
                Default::default(),
                Box::new(|_: &Path| None),
                Box::new(move |_: &Path, _, _| {
                    let r: Arc<dyn MetricsRecording> = Arc::new(rec2.clone());
                    Ok(r)
                }),
            );
            let mut stand_ins = StandInFolders::new(support.clone(), open_ids);
            let rows = seed.stand_ins;
            stand_ins.list = Box::new(move || {
                lc.fetch_add(1, Ordering::SeqCst);
                Ok(rows.clone())
            });
            stand_ins.delete = Box::new(move |ids| {
                dl.lock().unwrap().push(ids);
                Ok(0)
            });
            s.co_producer = Some(CoProducer::new(
                settings,
                metrics,
                stand_ins,
                Box::new(|| 0),
            ));
        });
        let doc = vizdaw_gpui::new_demo(cx).expect("a demo window");
        (app, doc)
    });
    let vcx = VisualTestContext::from_window(doc.into(), cx);
    vcx.run_until_parked();
    let mut s = Setup {
        app,
        fake,
        _doc: doc,
        cx: vcx,
        sink,
        rec,
        opener,
        list_calls,
        deletes,
        _dir: dir,
    };
    s.cx.update(|_, cx| open_settings(Some(SettingsTab::CoProducer), cx));
    s.settle();
    s
}

impl Setup {
    fn settle(&mut self) {
        for _ in 0..10 {
            self.cx.run_until_parked();
            self.cx.executor().advance_clock(Duration::from_millis(20));
        }
        self.cx.run_until_parked();
    }

    fn handle(&mut self) -> WindowHandle<SettingsWindow> {
        self.app
            .read_with(&self.cx, |a, _| a.settings_window)
            .expect("the settings window")
    }

    fn window(&mut self) -> VisualTestContext {
        let h = self.handle();
        VisualTestContext::from_window(h.into(), &self.cx)
    }

    fn elements(&mut self) -> Vec<Element> {
        let h = self.handle();
        let mut vcx = self.window();
        vcx.run_until_parked();
        vcx.update(|w, _| w.refresh());
        vcx.run_until_parked();
        h.read_with(&self.cx, |v, _| v.registry().borrow().elements().to_vec())
            .unwrap()
    }

    fn find(&mut self, role: &str, label: &str) -> Option<Element> {
        self.elements()
            .into_iter()
            .find(|e| e.role == role && e.label == label)
    }

    fn click(&mut self, role: &str, label: &str) {
        let e = self
            .find(role, label)
            .unwrap_or_else(|| panic!("no {role} {label}: {:#?}", self.elements()));
        let mut vcx = self.window();
        vcx.simulate_click(e.bounds.center(), Modifiers::none());
        vcx.run_until_parked();
    }

    fn has_text(&mut self, t: &str) -> bool {
        self.find("text", t).is_some()
    }

    fn switch_value(&mut self, label: &str) -> String {
        self.find("checkbox", label)
            .unwrap_or_else(|| panic!("no switch {label}"))
            .value
            .unwrap_or_default()
    }

    fn enabled(&mut self, role: &str, label: &str) -> bool {
        self.find(role, label)
            .unwrap_or_else(|| panic!("no {role} {label}"))
            .enabled
    }

    fn prompt(&mut self) -> Option<(String, String)> {
        let vcx = self.window();
        vcx.has_pending_prompt()
            .then(|| vcx.pending_prompt().expect("the question"))
    }

    fn answer(&mut self, button: &str) {
        let vcx = self.window();
        vcx.simulate_prompt_answer(button);
        vcx.run_until_parked();
        self.settle();
    }

    fn with_co<R>(&mut self, f: impl FnOnce(&mut CoProducer) -> R) -> R {
        self.app
            .update(&mut self.cx, |s, _| f(s.co_producer.as_mut().unwrap()))
    }
}

fn overview() -> MetricsOverviewRow {
    MetricsOverviewRow {
        songs: 2,
        since: Some("2026-11-01".into()),
        total_seconds: 3_600,
    }
}

#[gpui::test]
fn the_tab_shows_the_switch_off_by_default(cx: &mut TestAppContext) {
    let mut s = setup(cx, no_seed());
    assert_eq!(s.switch_value(SWITCH), "off");
    assert!(s.has_text(OFF_SENTENCE));
    assert_eq!(
        OFF_SENTENCE,
        "Co-Producer is off: your assistant cannot reach VizDAW."
    );
    assert!(s.has_text("No time records."));
    assert!(!s.enabled("button", DELETE_TIME), "no overview, no delete");
    assert!(s.find("button", PATH_BUTTON).is_none(), "no path row");
    assert!(s.has_text(APPROVALS_TITLE));
    assert!(s.has_text(APPROVALS_EMPTY));
    assert!(s.has_text("Time"));
    assert!(s.has_text("Saved copies in open projects: 0 (0.0 MB)"));
}

#[gpui::test]
fn turning_it_on_shows_the_path(cx: &mut TestAppContext) {
    let mut s = setup(cx, no_seed());
    s.click("checkbox", SWITCH);
    assert_eq!(s.switch_value(SWITCH), "on");
    assert!(s.sink.calls().iter().any(|c| c.starts_with("start ")));
    assert!(s.has_text(ON_SENTENCE));
    let path = vizdaw_gpui::co_producer::live::server_path();
    let path = path.display().to_string();
    assert!(s.has_text(&format!("The Co-Producer server's path: {path}")));
    s.click("button", PATH_BUTTON);
    let copied = s.cx.read_from_clipboard().and_then(|c| c.text());
    assert_eq!(copied.as_deref(), Some(path.as_str()));
    // And off again: the path goes.
    s.click("checkbox", SWITCH);
    assert_eq!(s.switch_value(SWITCH), "off");
    assert!(s.find("button", PATH_BUTTON).is_none());
}

#[gpui::test]
fn a_failed_start_says_why(cx: &mut TestAppContext) {
    let mut s = setup(cx, no_seed());
    s.sink
        .set_start_problem(Some("the folder /x belongs to another user"));
    s.click("checkbox", SWITCH);
    assert_eq!(s.switch_value(SWITCH), "off");
    assert!(s.has_text("Co-Producer could not start: the folder /x belongs to another user"));
}

#[gpui::test]
fn the_unsaved_songs_line_and_its_delete(cx: &mut TestAppContext) {
    let mut s = setup(
        cx,
        Seed {
            stand_ins: vec![stand_in("a", 1_000_000), stand_in("b", 500_000)],
            approvals: vec![],
        },
    );
    assert!(s.has_text("Notes and copies kept for 2 unsaved songs (1.5 MB)"));
    let show = if cfg!(target_os = "macos") {
        "Show the notes and copies of unsaved songs in Finder"
    } else {
        "Show the notes and copies of unsaved songs in Files"
    };
    let folder = s.with_co(|co| co.stand_ins.folder());
    s.click("button", show);
    s.settle();
    assert_eq!(s.opener.opened(), [folder.display().to_string()]);

    s.click("button", NOTES_DELETE);
    let (title, detail) = s.prompt().expect("it asks");
    assert_eq!(title, "Delete notes and copies?");
    assert_eq!(
        detail,
        "Delete the notes and copies Co-Producer kept for 2 songs that were never saved?"
    );
    s.answer("Cancel");
    assert!(
        s.deletes.lock().unwrap().is_empty(),
        "Cancel deletes nothing"
    );

    s.click("button", NOTES_DELETE);
    assert!(s.prompt().is_some());
    s.answer("Delete");
    assert_eq!(*s.deletes.lock().unwrap(), [vec!["open-1".to_owned()]]);
}

#[gpui::test]
fn the_approvals_list_and_revoke(cx: &mut TestAppContext) {
    let mut s = setup(
        cx,
        Seed {
            stand_ins: vec![],
            approvals: vec![
                approval("unverified:/apps/one", "one"),
                approval("unverified:/apps/two", "two"),
            ],
        },
    );
    let rows: Vec<(String, String)> = s.with_co(|co| {
        co.settings
            .approval_rows()
            .iter()
            .map(|r| (r.text.clone(), r.accessibility.clone()))
            .collect()
    });
    assert_eq!(rows.len(), 2);
    for (text, accessibility) in &rows {
        assert!(s.has_text(accessibility), "{text}");
        assert!(
            s.find("button", &format!("Revoke: {accessibility}"))
                .is_some()
        );
    }
    assert!(!s.has_text(APPROVALS_EMPTY));
    s.click("button", &format!("Revoke: {}", rows[0].1));
    assert!(!s.has_text(&rows[0].1));
    assert!(s.has_text(&rows[1].1));
    s.click("button", "Revoke all approvals");
    assert!(s.has_text(APPROVALS_EMPTY));
    assert!(s.find("button", "Revoke all approvals").is_none());
}

#[gpui::test]
fn delete_all_time_records_asks_first(cx: &mut TestAppContext) {
    let mut s = setup(cx, no_seed());
    s.click("checkbox", TIME_SWITCH);
    assert_eq!(s.switch_value(TIME_SWITCH), "on");
    s.with_co(|co| co.metrics.set_overview(Some(overview())));
    s.settle();
    assert!(s.has_text("Time records: 2 songs since 2026-11-01, 1 h 0 min in all."));
    assert!(s.enabled("button", DELETE_TIME));

    s.click("button", DELETE_TIME);
    let (title, detail) = s.prompt().expect("it asks");
    assert_eq!(title, "Delete all time records?");
    assert_eq!(
        detail,
        "This deletes everything VizDAW has counted about where your time goes, for every song. It cannot be undone."
    );
    s.answer("Cancel");
    assert!(!s.rec.calls().contains(&"clearAndDeleteAll".to_owned()));
    assert!(s.has_text("Time records: 2 songs since 2026-11-01, 1 h 0 min in all."));

    s.click("button", DELETE_TIME);
    s.answer("Delete");
    assert!(s.rec.calls().contains(&"clearAndDeleteAll".to_owned()));
    assert!(s.has_text("No time records."));
}

#[gpui::test]
fn delete_over_the_channel_asks_nothing(cx: &mut TestAppContext) {
    let mut s = setup(cx, no_seed());
    s.click("checkbox", TIME_SWITCH);
    s.with_co(|co| co.metrics.set_overview(Some(overview())));
    let raw = RawRequest {
        id: RequestId::Num(1),
        cmd: "command.run".into(),
        params: match json!({ "id": "settings.delete_time_records", "params": {} }) {
            serde_json::Value::Object(m) => m,
            _ => Map::new(),
        },
    };
    let command = core_control::validate(&raw).expect("a valid request");
    s.cx.update(|_, cx| {
        let _ = vizdaw_gpui::control::handle(&command, cx);
    });
    s.settle();
    assert!(s.prompt().is_none(), "the channel's delete asks nothing");
    assert!(s.rec.calls().contains(&"clearAndDeleteAll".to_owned()));
}

#[gpui::test]
fn the_tab_reads_once_per_show(cx: &mut TestAppContext) {
    let mut s = setup(
        cx,
        Seed {
            stand_ins: vec![stand_in("a", 10)],
            approvals: vec![],
        },
    );
    let lists = s.list_calls.load(Ordering::SeqCst);
    let sizes = s.fake.reads("co_producer_copies_size");
    assert_eq!(lists, 1, "read when the tab showed");
    assert!(sizes >= 1, "read when the tab showed");
    // Drawing again reads nothing (the clock is still, so the menus'
    // own throttled count does not run either).
    for _ in 0..3 {
        let _ = s.elements();
        s.cx.run_until_parked();
    }
    assert_eq!(s.list_calls.load(Ordering::SeqCst), lists);
    assert_eq!(s.fake.reads("co_producer_copies_size"), sizes);
}

#[gpui::test]
fn the_fullest_tab_fits_its_window(cx: &mut TestAppContext) {
    let mut s = setup(
        cx,
        Seed {
            stand_ins: vec![stand_in("gone-1", 3_000_000)],
            approvals: vec![
                approval("unverified:/apps/one", "one"),
                approval("unverified:/apps/two", "two"),
            ],
        },
    );
    s.click("checkbox", SWITCH);
    s.click("checkbox", TIME_SWITCH);
    s.with_co(|co| co.metrics.set_overview(Some(overview())));
    s.settle();
    for label in [
        PATH_BUTTON,
        NOTES_DELETE,
        "Revoke all approvals",
        DELETE_TIME,
    ] {
        assert!(s.enabled("button", label), "{label}");
    }
    // The body doesn't scroll, so what doesn't fit is lost.
    let height = s.window().update(|w, _| w.viewport_size().height);
    for e in s.elements() {
        // The tab's padding.
        assert!(e.bounds.bottom() + px(16.) <= height, "{height:?}: {e:?}");
    }
}
