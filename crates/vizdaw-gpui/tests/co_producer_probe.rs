//! The time probe (slice 10l Task 9; Swift `S/MetricsProbe.swift`,
//! README 422-431): while counting is on it samples the key window, notes
//! only the time of input, passes on steps and undos, times the in-window
//! menu, and with the switch off does nothing at all. The recorder is a
//! fake and the clock is a fake; nothing sleeps.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use gpui::{TestAppContext, VisualTestContext, WindowHandle};
use vizdaw_app::co_producer::metrics::MetricsRecording;
use vizdaw_app::co_producer::{
    CoProducer, CoProducerMetrics, CoProducerSettings, MemoryApprovalStore, StandInFolders,
};
use vizdaw_app::editor::{DetailEditorKind, EditorTarget, Tool};
use vizdaw_app::testing::{
    FakeClientFacts, FakeCore, FakeRecorder, FakeSession, FakeSink, demo_fake,
};
use vizdaw_app::{DocId, DocumentStore, Prefs};
use vizdaw_ffi::metrics::MetricsCategoryRow as Cat;
use vizdaw_gpui::co_producer::probe;
use vizdaw_gpui::{AppState, DocumentWindow};

/// 2026-11-16 12:00 UTC.
const NOW_MS: u64 = 1_794_830_400_000;
const SAMPLE_MS: u64 = CoProducerMetrics::SAMPLE_MS;

struct Rig {
    fake: Arc<FakeSession>,
    rec: FakeRecorder,
    clock: Arc<AtomicU64>,
    window: WindowHandle<DocumentWindow>,
    v: VisualTestContext,
    doc: DocId,
    dir: tempfile::TempDir,
}

/// One demo document with counting off and the probe following.
fn rig(cx: &mut TestAppContext) -> Rig {
    let fake = Arc::new(demo_fake());
    let core = Arc::new(FakeCore::new());
    core.hand_out("new_demo", fake.clone());
    let store = DocumentStore::with_core(core);
    let dir = tempfile::tempdir().unwrap();
    let rec = FakeRecorder::new();
    let clock = Arc::new(AtomicU64::new(NOW_MS));
    let window = cx.update(|cx| {
        vizdaw_gpui::install(store, cx);
        let support = dir.path().to_path_buf();
        let (rec2, clock2, clock3) = (rec.clone(), clock.clone(), clock.clone());
        AppState::global(cx).update(cx, |s, _| {
            let mut prefs = Prefs::in_memory();
            let env: HashMap<String, String> = HashMap::new();
            let settings = CoProducerSettings::new(
                &mut prefs,
                support.clone(),
                Box::new(FakeSink::new()),
                Box::new(FakeClientFacts::good_chain()),
                Box::new(MemoryApprovalStore::new()),
                env.clone(),
            );
            let mut metrics = CoProducerMetrics::new(
                &mut prefs,
                support.clone(),
                env,
                Box::new(|_: &Path| None),
                Box::new(move |_: &Path, _, _| {
                    let r: Arc<dyn MetricsRecording> = Arc::new(rec2.clone());
                    Ok(r)
                }),
            );
            metrics.now = Box::new(move || clock3.load(Ordering::SeqCst));
            let stand_ins = StandInFolders::new(support.clone(), Box::new(|| Ok(vec![])));
            s.co_producer = Some(CoProducer::new(
                settings,
                metrics,
                stand_ins,
                Box::new(move || clock2.load(Ordering::SeqCst)),
            ));
        });
        probe::follow(cx);
        vizdaw_gpui::new_demo(cx).expect("a window")
    });
    let v = VisualTestContext::from_window(window.into(), cx);
    v.run_until_parked();
    let doc = window.read_with(&v, |w, _| w.doc()).unwrap();
    Rig {
        fake,
        rec,
        clock,
        window,
        v,
        doc,
        dir,
    }
}

impl Rig {
    fn counting(&mut self, on: bool) {
        self.v.cx.update(|cx| {
            AppState::global(cx).update(cx, |s, cx| {
                let prefs = &mut s.prefs;
                s.co_producer.as_mut().unwrap().metrics.set_on(on, prefs);
                cx.notify();
            });
        });
        self.v.run_until_parked();
    }

    fn running(&mut self) -> bool {
        self.v.cx.update(probe::running)
    }

    fn input(&mut self) {
        self.v.cx.update(probe::note_input);
    }

    /// The clock moves on `ms`, then one tick.
    fn tick_after(&mut self, ms: u64) {
        self.clock.fetch_add(ms, Ordering::SeqCst);
        self.v.cx.update(probe::tick);
    }

    fn samples(&self) -> Vec<Option<Cat>> {
        self.rec
            .samples
            .lock()
            .unwrap()
            .iter()
            .map(|(c, _)| *c)
            .collect()
    }

    fn model(&mut self, f: impl FnOnce(&mut vizdaw_app::DocumentModel)) {
        let doc = self.doc;
        self.v.cx.update(|cx| {
            AppState::global(cx).update(cx, |s, _| f(s.store.document_mut(doc).unwrap()))
        });
    }
}

#[gpui::test]
fn the_probe_samples_the_key_window(cx: &mut TestAppContext) {
    let mut r = rig(cx);
    r.counting(true);
    assert!(r.running());
    // Starting samples once at once: no input yet, so not counted.
    assert_eq!(r.samples(), vec![None]);
    r.input();
    r.tick_after(SAMPLE_MS);
    assert_eq!(r.samples().last(), Some(&Some(Cat::Editing)));

    // The pencil in the piano roll is composing.
    r.model(|d| {
        d.set_tool(Tool::Pencil);
        d.open_detail(
            EditorTarget::Lane { seq: 3, lane: 31 },
            Some(DetailEditorKind::PianoRoll),
        );
    });
    r.input();
    r.tick_after(SAMPLE_MS);
    assert_eq!(r.samples().last(), Some(&Some(Cat::Composing)));

    // The song row is the song's name, never a path.
    let (_, song) = r.rec.samples.lock().unwrap().last().cloned().unwrap();
    assert_eq!(song.as_deref(), Some("Untitled"));

    // The Mixer window key.
    let doc = r.doc;
    let mixer = r.v.cx.update(|cx| {
        let app = AppState::global(cx);
        DocumentWindow::open_mixer(&app, doc, cx).expect("the mixer window")
    });
    let _mv = VisualTestContext::from_window(mixer.into(), &r.v.cx);
    r.input();
    r.tick_after(SAMPLE_MS);
    assert_eq!(r.samples().last(), Some(&Some(Cat::Mixing)));
    let _ = r.window;
}

#[gpui::test]
fn idle_is_not_counted(cx: &mut TestAppContext) {
    let mut r = rig(cx);
    r.counting(true);
    r.input();
    r.tick_after(SAMPLE_MS);
    assert_eq!(r.samples().last(), Some(&Some(Cat::Editing)));
    // 91 s without input, nothing playing.
    r.tick_after(91_000);
    assert_eq!(r.samples().last(), Some(&None));
}

#[gpui::test]
fn steps_and_undos_reach_the_recorder(cx: &mut TestAppContext) {
    let mut r = rig(cx);
    r.counting(true);
    r.rec.clear_log();
    let fake = r.fake.clone();
    let snap = move |step: u64, label: Option<&str>| {
        let mut s = fake.snap();
        s.version += 1;
        s.step = step;
        s.undo_label = label.map(str::to_owned);
        s
    };
    r.model(|d| d.apply(snap(0, None)));
    r.model(|d| d.apply(snap(1, Some("Rename Track"))));
    r.model(|d| d.apply(snap(2, Some("Rename Track"))));
    r.model(|d| d.apply(snap(1, Some("Rename Track"))));
    r.tick_after(10);
    let calls: Vec<String> = r
        .rec
        .calls()
        .into_iter()
        .filter(|c| c != "sample")
        .collect();
    assert_eq!(
        calls,
        vec!["step Rename Track", "step Rename Track", "undo"]
    );
}

#[gpui::test]
fn a_read_at_once_counts_the_waiting_steps(cx: &mut TestAppContext) {
    let mut r = rig(cx);
    r.counting(true);
    r.rec.clear_log();
    let fake = r.fake.clone();
    let snap = move |step: u64, label: Option<&str>| {
        let mut s = fake.snap();
        s.version += 1;
        s.step = step;
        s.undo_label = label.map(str::to_owned);
        s
    };
    r.model(|d| d.apply(snap(0, None)));
    r.model(|d| d.apply(snap(1, Some("Rename Track"))));
    r.model(|d| d.apply(snap(0, None)));
    // No tick: the read itself passes them on.
    let _ = r.v.cx.update(|cx| probe::read_metrics(None, None, cx));
    let calls: Vec<String> = r
        .rec
        .calls()
        .into_iter()
        .filter(|c| c != "sample" && c != "flush")
        .collect();
    assert_eq!(calls, vec!["step Rename Track", "undo"]);
}

#[gpui::test]
fn quit_passes_on_the_waiting_steps_and_closes_the_recorder(cx: &mut TestAppContext) {
    let mut r = rig(cx);
    r.counting(true);
    r.rec.clear_log();
    let fake = r.fake.clone();
    let snap = move |step: u64, label: Option<&str>| {
        let mut s = fake.snap();
        s.version += 1;
        s.step = step;
        s.undo_label = label.map(str::to_owned);
        s
    };
    r.model(|d| d.apply(snap(0, None)));
    r.model(|d| d.apply(snap(1, Some("Rename Track"))));
    r.model(|d| d.apply(snap(0, None)));
    // No tick: quit itself passes them on, then closes the recorder.
    r.v.cx.update(vizdaw_gpui::control::co_producer::quit);
    let calls: Vec<String> = r
        .rec
        .calls()
        .into_iter()
        .filter(|c| c != "sample")
        .collect();
    assert_eq!(calls, vec!["step Rename Track", "undo", "close"]);
    assert!(!r.running(), "the probe stopped before the recorder closed");
}

#[gpui::test]
fn the_probe_stops_with_the_switch(cx: &mut TestAppContext) {
    let mut r = rig(cx);
    r.counting(true);
    assert!(r.running());
    r.counting(false);
    assert!(!r.running());
    r.rec.clear_log();
    r.input();
    r.tick_after(SAMPLE_MS);
    // The timer's own turn finds nothing either.
    r.v.cx
        .executor()
        .advance_clock(std::time::Duration::from_millis(SAMPLE_MS));
    r.v.run_until_parked();
    assert!(r.rec.calls().is_empty(), "{:?}", r.rec.calls());
    let doc = r.doc;
    let watching = r.v.cx.update(|cx| {
        AppState::global(cx)
            .read(cx)
            .store
            .document(doc)
            .unwrap()
            .watch_steps
    });
    assert!(!watching);
    assert!(!r.dir.path().join("Metrics").exists());
}

#[gpui::test]
fn the_timer_samples_each_interval(cx: &mut TestAppContext) {
    let mut r = rig(cx);
    r.counting(true);
    let before = r.samples().len();
    r.clock.fetch_add(SAMPLE_MS, Ordering::SeqCst);
    r.v.cx
        .executor()
        .advance_clock(std::time::Duration::from_millis(SAMPLE_MS));
    r.v.run_until_parked();
    assert_eq!(r.samples().len(), before + 1);
}

#[gpui::test]
fn a_linux_menu_session_is_timed(cx: &mut TestAppContext) {
    let mut r = rig(cx);
    r.counting(true);
    r.v.cx.update(probe::menu_began);
    r.v.cx.update(|cx| probe::menu_chose("Mixer", cx));
    r.clock.fetch_add(12_000, Ordering::SeqCst);
    r.v.cx.update(probe::menu_ended);
    r.v.run_until_parked();
    assert_eq!(
        *r.rec.menus.lock().unwrap(),
        vec![(12_000, Some("Mixer".to_owned()))]
    );
}

#[gpui::test]
fn a_press_on_a_window_notes_input(cx: &mut TestAppContext) {
    let mut r = rig(cx);
    r.counting(true);
    // No input yet: not counted.
    r.tick_after(SAMPLE_MS);
    assert_eq!(r.samples().last(), Some(&None));
    r.v.simulate_click(
        gpui::point(gpui::px(300.), gpui::px(300.)),
        gpui::Modifiers::none(),
    );
    r.tick_after(SAMPLE_MS);
    assert_eq!(r.samples().last(), Some(&Some(Cat::Editing)));
}
