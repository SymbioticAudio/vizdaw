//! Time counting in the app (slice 10l Task 2; Swift `CoProducerMetricsTests`,
//! `MetricsCategoryTests`, `MetricsTickerTests`, `StepWatchTests`): the
//! switch, the category rules, the sample clock and the step watch.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde_json::Value;
use vizdaw_app::co_producer::metrics::{
    CoProducerMetrics, IDLE_SECONDS, MetricsContext, MetricsRecording, MetricsWindow, classify,
};
use vizdaw_app::co_producer::ticker::MetricsTicker;
use vizdaw_app::co_producer::{CoProducerSettings, MemoryApprovalStore, NoClientFacts};
use vizdaw_app::document::{StepEvent, StepWatch};
use vizdaw_app::testing::{FakeRecorder, FakeSink, demo_fake};
use vizdaw_app::{DocumentModel, Prefs};
use vizdaw_ffi::VizError;
use vizdaw_ffi::metrics::{MetricsCategoryRow as Cat, MetricsOverviewRow};

type Calls = Arc<Mutex<Vec<String>>>;

struct Rig {
    recorder: FakeRecorder,
    calls: Calls,
    dir: tempfile::TempDir,
}

impl Rig {
    fn new() -> Self {
        Self {
            recorder: FakeRecorder::new(),
            calls: Calls::default(),
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn path(&self) -> PathBuf {
        self.dir.path().to_path_buf()
    }

    fn model(
        &self,
        prefs: &mut Prefs,
        env: &[(&str, &str)],
        private_problem: Option<&str>,
        open_error: Option<VizError>,
    ) -> CoProducerMetrics {
        let calls = self.calls.clone();
        let problem = private_problem.map(str::to_owned);
        let calls2 = self.calls.clone();
        let recorder = self.recorder.clone();
        let env: HashMap<String, String> = env
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        CoProducerMetrics::new(
            prefs,
            self.path(),
            env,
            Box::new(move |p: &Path| {
                calls
                    .lock()
                    .unwrap()
                    .push(format!("private {}", p.display()));
                problem.clone()
            }),
            Box::new(move |p: &Path, block, sample| {
                calls2
                    .lock()
                    .unwrap()
                    .push(format!("open {} {block} {sample}", p.display()));
                if let Some(e) = &open_error {
                    return Err(e.clone());
                }
                let r: Arc<dyn MetricsRecording> = Arc::new(recorder.clone());
                Ok(r)
            }),
        )
    }

    fn log(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }

    fn metrics_dir(&self) -> PathBuf {
        self.path().join("Metrics")
    }
}

fn stored(prefs: &Prefs) -> Option<&Value> {
    prefs.raw(CoProducerMetrics::KEY)
}

#[test]
fn nothing_is_counted_while_off() {
    let rig = Rig::new();
    let mut prefs = Prefs::in_memory();
    let m = rig.model(&mut prefs, &[], None, None);
    assert!(!m.on());
    assert!(m.recorder().is_none());
    assert!(rig.log().is_empty());

    prefs
        .set_raw(CoProducerMetrics::KEY, Value::String("true".into()))
        .unwrap();
    let from_string = rig.model(&mut prefs, &[], None, None);
    assert!(!from_string.on());
    assert!(rig.log().is_empty());

    // Co-Producer's own switch is a different one.
    let mut prefs = Prefs::in_memory();
    let sink = FakeSink::default();
    let mut co = CoProducerSettings::new(
        &mut prefs,
        rig.path(),
        Box::new(sink),
        Box::new(NoClientFacts),
        Box::new(MemoryApprovalStore::new()),
        HashMap::new(),
    );
    co.set_on(true, &mut prefs);
    assert!(co.on());
    let after = rig.model(&mut prefs, &[], None, None);
    assert!(!after.on());
    assert!(rig.log().is_empty());
    assert!(!rig.metrics_dir().exists());
}

#[test]
fn turning_on_opens_and_persists() {
    let rig = Rig::new();
    let dir = rig.path().display().to_string();
    let mut prefs = Prefs::in_memory();
    let mut m = rig.model(&mut prefs, &[], None, None);
    m.set_on(true, &mut prefs);
    assert!(m.on());
    assert!(m.recorder().is_some());
    assert_eq!(
        rig.log(),
        vec![format!("private {dir}"), format!("open {dir} 60000 5000")]
    );
    assert_eq!(stored(&prefs), Some(&Value::Bool(true)));

    // Turning it on again opens nothing more.
    m.set_on(true, &mut prefs);
    assert_eq!(rig.log().len(), 2);

    rig.calls.lock().unwrap().clear();
    let again = rig.model(&mut prefs, &[], None, None);
    assert!(again.on());
    assert_eq!(
        rig.log(),
        vec![format!("private {dir}"), format!("open {dir} 60000 5000")]
    );
}

#[test]
fn turning_off_drops_the_open_block() {
    let rig = Rig::new();
    let mut prefs = Prefs::in_memory();
    let mut m = rig.model(&mut prefs, &[], None, None);
    m.set_on(true, &mut prefs);
    m.set_on(false, &mut prefs);
    assert_eq!(rig.recorder.calls(), vec!["close"]);
    assert!(!m.on());
    assert!(m.recorder().is_none());
    assert_eq!(stored(&prefs), Some(&Value::Bool(false)));

    // Quitting closes, and the setting is kept.
    rig.recorder.clear_log();
    m.set_on(true, &mut prefs);
    m.quit();
    assert_eq!(rig.recorder.calls(), vec!["close"]);
    assert!(m.recorder().is_none());
    assert_eq!(stored(&prefs), Some(&Value::Bool(true)));
}

#[test]
fn a_failed_start_says_why() {
    let rig = Rig::new();
    let mut prefs = Prefs::in_memory();
    let mut refused = rig.model(
        &mut prefs,
        &[],
        Some("the folder belongs to another user"),
        None,
    );
    refused.set_on(true, &mut prefs);
    assert!(!refused.on());
    assert!(refused.recorder().is_none());
    assert_eq!(stored(&prefs), Some(&Value::Bool(false)));
    assert_eq!(
        refused.problem(),
        Some("Time counting could not start: the folder belongs to another user")
    );
    // The folder refused, nothing was opened.
    assert!(!rig.log().iter().any(|l| l.starts_with("open")));

    let io = VizError::Io {
        message: "The Metrics folder is not VizDAW's (a link).".into(),
    };
    let mut thrown = rig.model(&mut prefs, &[], None, Some(io));
    thrown.set_on(true, &mut prefs);
    assert!(!thrown.on());
    assert_eq!(stored(&prefs), Some(&Value::Bool(false)));
    assert_eq!(
        thrown.problem(),
        Some("Time counting could not start: The Metrics folder is not VizDAW's (a link).")
    );

    // A stored `true` that cannot start is stored `false`.
    prefs
        .set_raw(CoProducerMetrics::KEY, Value::Bool(true))
        .unwrap();
    let at_launch = rig.model(&mut prefs, &[], Some("no room"), None);
    assert!(!at_launch.on());
    assert_eq!(stored(&prefs), Some(&Value::Bool(false)));

    // The recorder's own problem shows after a good open.
    let why = "The time records could not be read, so they were set aside as time.damaged.json and counting started afresh.";
    *rig.recorder.problem_answer.lock().unwrap() = Some(why.into());
    let mut opened = rig.model(&mut prefs, &[], None, None);
    opened.set_on(true, &mut prefs);
    assert!(opened.on());
    assert_eq!(opened.problem(), Some(why));
}

#[test]
fn delete_all_clears_then_deletes() {
    let rig = Rig::new();
    let mut prefs = Prefs::in_memory();
    // Off: the folder goes through `metrics_delete_all`.
    std::fs::create_dir(rig.metrics_dir()).unwrap();
    std::fs::write(rig.metrics_dir().join("time.json"), b"{}").unwrap();
    let mut m = rig.model(&mut prefs, &[], None, None);
    assert!(m.delete_all());
    assert!(!rig.metrics_dir().exists());
    assert!(m.overview().is_none());
    assert!(m.problem().is_none());

    // On: the recorder clears and deletes under its own lock, and stays.
    m.set_on(true, &mut prefs);
    m.confirming_delete = true;
    assert!(m.delete_all());
    assert_eq!(rig.recorder.calls(), vec!["clearAndDeleteAll"]);
    assert!(m.recorder().is_some());
    assert!(m.on());
    assert!(m.overview().is_none());
    assert!(!m.confirming_delete);

    // A failed delete says why.
    *rig.recorder.delete_error.lock().unwrap() = Some(VizError::Io {
        message: "The time records could not be deleted: busy.".into(),
    });
    assert!(!m.delete_all());
    assert_eq!(
        m.problem(),
        Some("The time records could not be deleted: busy.")
    );
}

fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

#[test]
fn fast_timing_only_for_tests() {
    let slow = (60_000, 5_000);
    assert_eq!(CoProducerMetrics::timing(&env(&[])), slow);
    assert_eq!(
        CoProducerMetrics::timing(&env(&[("VIZDAW_METRICS_FAST", "1")])),
        slow
    );
    assert_eq!(
        CoProducerMetrics::timing(&env(&[("VIZDAW_SUPPORT_DIR", "/x")])),
        slow
    );
    assert_eq!(
        CoProducerMetrics::timing(&env(&[
            ("VIZDAW_METRICS_FAST", "true"),
            ("VIZDAW_SUPPORT_DIR", "/x")
        ])),
        slow
    );
    assert_eq!(
        CoProducerMetrics::timing(&env(&[
            ("VIZDAW_METRICS_FAST", "1"),
            ("VIZDAW_SUPPORT_DIR", "/x")
        ])),
        (2_000, 200)
    );
}

#[test]
fn fast_timing_opens_fast() {
    let rig = Rig::new();
    let dir = rig.path().display().to_string();
    let mut prefs = Prefs::in_memory();
    let mut m = rig.model(
        &mut prefs,
        &[("VIZDAW_METRICS_FAST", "1"), ("VIZDAW_SUPPORT_DIR", &dir)],
        None,
        None,
    );
    m.set_on(true, &mut prefs);
    assert_eq!(rig.log().last(), Some(&format!("open {dir} 2000 200")));
}

/// Unix seconds of a local wall-clock time on a Gregorian day.
fn local_secs(y: i64, mo: i64, d: i64, h: i64, mi: i64) -> u64 {
    // Days from civil (Hinnant).
    let y2 = if mo <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let naive = days * 86_400 + h * 3_600 + mi * 60;
    let mut guess = naive;
    for _ in 0..2 {
        guess = naive - vizdaw_app::interchange_commands::local_offset(guess);
    }
    guess as u64
}

#[test]
fn clock_is_local_days() {
    let late = local_secs(2026, 11, 16, 23, 59) * 1000;
    assert_eq!(CoProducerMetrics::clock(late).day, "2026-11-16");
    let early = local_secs(2026, 11, 17, 0, 1) * 1000;
    assert_eq!(CoProducerMetrics::clock(early).day, "2026-11-17");
    assert!(CoProducerMetrics::clock(early).ms > CoProducerMetrics::clock(late).ms);
}

#[test]
fn overview_line_reads() {
    let rig = Rig::new();
    let mut prefs = Prefs::in_memory();
    let mut m = rig.model(&mut prefs, &[], None, None);
    assert!(m.overview().is_none());
    assert_eq!(m.overview_line(), "No time records.");
    let row = |songs, total_seconds| MetricsOverviewRow {
        songs,
        since: Some("2026-11-16".into()),
        total_seconds,
    };
    m.set_overview(Some(row(3, 15_120)));
    assert_eq!(
        m.overview_line(),
        "Time records: 3 songs since 2026-11-16, 4 h 12 min in all."
    );
    m.set_overview(Some(row(1, 600)));
    assert_eq!(
        m.overview_line(),
        "Time records: 1 song since 2026-11-16, 10 min in all."
    );
    m.set_overview(Some(row(1, 30)));
    assert_eq!(
        m.overview_line(),
        "Time records: 1 song since 2026-11-16, under a minute in all."
    );
}

// ---- categories ----

fn context(window: Option<MetricsWindow>) -> MetricsContext {
    MetricsContext {
        recording: false,
        playing: false,
        app_active: true,
        seconds_since_input: Some(1.0),
        window,
        notes_editor: false,
        pencil: false,
        step_entry: false,
    }
}

fn notes(window: MetricsWindow, pencil: bool) -> MetricsContext {
    MetricsContext {
        notes_editor: true,
        pencil,
        ..context(Some(window))
    }
}

#[test]
fn every_rule_in_order() {
    use MetricsWindow as W;
    // 1. Recording wins over a mixer window, and over idleness.
    let mut c = context(Some(W::Mixer));
    c.recording = true;
    assert_eq!(classify(&c), Some(Cat::Recording));
    c.app_active = false;
    c.seconds_since_input = None;
    assert_eq!(classify(&c), Some(Cat::Recording));

    // 2. Idle: not playing, and no input for more than 90 s.
    let mut c = notes(W::Document, true);
    c.seconds_since_input = Some(91.0);
    assert_eq!(classify(&c), None);
    c.seconds_since_input = Some(90.0);
    assert_eq!(classify(&c), Some(Cat::Composing));
    c.seconds_since_input = None;
    assert_eq!(classify(&c), None);
    // The app inactive and not playing is idle, whatever the input.
    let mut c = context(Some(W::Mixer));
    c.app_active = false;
    assert_eq!(classify(&c), None);
    // Playing with the app inactive still counts.
    c.playing = true;
    c.seconds_since_input = None;
    assert_eq!(classify(&c), Some(Cat::Mixing));

    // 3. The mixer and plug-ins are mixing.
    assert_eq!(classify(&context(Some(W::Mixer))), Some(Cat::Mixing));
    assert_eq!(classify(&context(Some(W::Plugin))), Some(Cat::Mixing));

    // 4. Documents and editors: composing with the pencil or step entry
    // in a piano roll or drum grid; else editing.
    assert_eq!(classify(&notes(W::Editor, true)), Some(Cat::Composing));
    assert_eq!(classify(&notes(W::Editor, false)), Some(Cat::Editing));
    assert_eq!(classify(&notes(W::Document, false)), Some(Cat::Editing));
    let mut drum = notes(W::Document, false);
    drum.step_entry = true;
    assert_eq!(classify(&drum), Some(Cat::Composing));
    // A list, a strip chart or no detail is not a notes editor.
    let mut list = context(Some(W::Document));
    list.pencil = true;
    assert_eq!(classify(&list), Some(Cat::Editing));

    // 5. The media pool and the modify panel are editing.
    assert_eq!(classify(&context(Some(W::MediaPool))), Some(Cat::Editing));
    assert_eq!(classify(&context(Some(W::ModifyPanel))), Some(Cat::Editing));

    // 6. Everything else is other.
    assert_eq!(classify(&context(Some(W::Settings))), Some(Cat::Other));
    assert_eq!(classify(&context(Some(W::PluginManager))), Some(Cat::Other));
    assert_eq!(classify(&context(Some(W::Other))), Some(Cat::Other));
    assert_eq!(classify(&context(None)), Some(Cat::Other));
    assert_eq!(IDLE_SECONDS, 90.0);
}

// ---- ticker ----

#[test]
fn samples_are_due_once_per_interval() {
    let mut t = MetricsTicker::new(5_000);
    assert!(t.due(0));
    assert!(!t.due(0));
    assert!(!t.due(4_999));
    assert!(t.due(5_000));
    assert!(!t.due(5_001));
    // A 3-minute gap (sleep, a stall): due once, not once per missed tick.
    assert!(t.due(185_000));
    assert!(!t.due(185_000));
    assert!(!t.due(186_000));
}

#[test]
fn a_late_tick_does_not_shift_the_next_one() {
    let mut t = MetricsTicker::new(5_000);
    assert!(t.due(0));
    // The timer fired 3 ms late; the next on-time tick is still due.
    assert!(t.due(5_003));
    assert!(t.due(10_000));
}

#[test]
fn input_age_only() {
    let mut t = MetricsTicker::new(5_000);
    assert_eq!(t.seconds_since_input(1_000), None);
    t.input(1_000);
    assert_eq!(t.seconds_since_input(91_000), Some(90.0));
    // A clock set back reads as just now, never negative.
    assert_eq!(t.seconds_since_input(500), Some(0.0));
}

#[test]
fn menu_sessions_are_timed() {
    let mut t = MetricsTicker::new(5_000);
    // An end with no begin is nothing.
    assert_eq!(t.menu_ended(1_000), None);
    // A choice outside a session is not kept.
    t.menu_chose("Bounce…");
    t.menu_began(0);
    t.menu_chose("Quantize…");
    assert_eq!(t.menu_ended(9_000), Some((9_000, Some("Quantize…".into()))));
    assert_eq!(t.menu_ended(10_000), None);
    // Nothing chosen.
    t.menu_began(20_000);
    assert_eq!(t.menu_ended(21_000), Some((1_000, None)));
    // A second begin restarts the session and forgets the choice.
    t.menu_began(30_000);
    t.menu_chose("Quantize…");
    t.menu_began(35_000);
    assert_eq!(t.menu_ended(36_000), Some((1_000, None)));
}

// ---- step watch ----

#[test]
fn steps_undos_and_redos_are_told() {
    let mut w = StepWatch::default();
    assert_eq!(w.observe(4, Some("Add Track")), None);
    assert_eq!(
        w.observe(5, Some("Rename Track")),
        Some(StepEvent::NewStep("Rename Track".into()))
    );
    assert_eq!(w.observe(4, Some("Add Track")), Some(StepEvent::Undo));
    assert_eq!(w.observe(5, Some("Rename Track")), Some(StepEvent::Redo));
    assert_eq!(
        w.observe(6, Some("Delete Track")),
        Some(StepEvent::NewStep("Delete Track".into()))
    );
    assert_eq!(w.observe(6, Some("Delete Track")), None);
    // A fall of several steps at once is one undo, and climbing back
    // below the highest is a redo.
    assert_eq!(w.observe(2, None), Some(StepEvent::Undo));
    assert_eq!(w.observe(4, Some("Add Track")), Some(StepEvent::Redo));
    // A step with no undo label is still a step.
    assert_eq!(w.observe(7, None), Some(StepEvent::NewStep(String::new())));
}

fn snap(
    f: &vizdaw_app::testing::FakeSession,
    step: u64,
    label: Option<&str>,
) -> vizdaw_ffi::snapshot::DocSnapshot {
    let mut s = f.snap();
    s.version += 1;
    s.step = step;
    s.undo_label = label.map(str::to_owned);
    s
}

#[test]
fn documents_forward_their_steps() {
    let f = Arc::new(demo_fake());
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.watch_steps = true;
    m.apply(snap(&f, 1, Some("Rename Track")));
    m.apply(snap(&f, 1, Some("Rename Track")));
    m.apply(snap(&f, 0, None));
    m.apply(snap(&f, 1, Some("Rename Track")));
    assert_eq!(
        m.take_steps(),
        vec![
            StepEvent::NewStep("Rename Track".into()),
            StepEvent::Undo,
            StepEvent::Redo
        ]
    );
    // Taken once, they are gone.
    assert!(m.take_steps().is_empty());

    // A new snapshot's step after the take is told afresh.
    m.apply(snap(&f, 2, Some("Add Track")));
    assert_eq!(m.take_steps(), vec![StepEvent::NewStep("Add Track".into())]);
}

#[test]
fn steps_are_kept_only_while_watched() {
    let f = Arc::new(demo_fake());
    let mut m = DocumentModel::new(f.clone()).unwrap();
    assert!(!m.watch_steps);
    m.apply(snap(&f, 1, Some("A")));
    m.apply(snap(&f, 2, Some("B")));
    m.apply(snap(&f, 3, Some("C")));
    assert!(m.take_steps().is_empty());
}
