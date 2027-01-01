//! Co-Producer's command rules in the app (slice 10l Task 3; Swift
//! `CoProducerCommandsTests`, the tests that need no window): the stamp,
//! the three settings on the developer channel, this version's refusals, what
//! changes the composer's work, and the session seams.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use core_control::registry::ArgValue;
use core_control::{ControlError, ErrorCode};
use vizdaw_app::co_producer::commands::{
    ANSWER_HOOK, CANNOT_CALL, DELETE_TIME_RECORDS, HOST_BUSY, METRICS_SETTING, NO_DOCUMENT,
    NO_NEW_SONG, NO_WINDOW, NOT_RUN, OPEN_COPY, SETTING, STARTER_BUSY, STARTER_WINDOW_WAIT,
    changes_work, failure, outward_path, refused_for_co_producer, run_app_wide, stamp,
    starter_title, written,
};
use vizdaw_app::co_producer::metrics::MetricsRecording;
use vizdaw_app::co_producer::{
    CoProducer, CoProducerMetrics, CoProducerSettings, MemoryApprovalStore, NoClientFacts,
    StandInFolders,
};
use vizdaw_app::commands::Ran;
use vizdaw_app::testing::{FakeRecorder, FakeSink, demo_fake};
use vizdaw_app::{DocSession, Prefs};
use vizdaw_ffi::VizError;
use vizdaw_ffi::co_producer::{CoProducerApproval, PlannedRow};
use vizdaw_ffi::control::ExportWhatRow;
use vizdaw_ffi::{JobKindRow, JobRow, JobStateRow};

type Args = Vec<(String, ArgValue)>;

fn text(name: &str, v: &str) -> (String, ArgValue) {
    (name.into(), ArgValue::Text(v.into()))
}

fn int(name: &str, v: i64) -> (String, ArgValue) {
    (name.into(), ArgValue::Int(v))
}

fn flag(name: &str, v: bool) -> (String, ArgValue) {
    (name.into(), ArgValue::Flag(v))
}

struct Rig {
    co: CoProducer,
    prefs: Prefs,
    sink: FakeSink,
    recorder: FakeRecorder,
    dir: tempfile::TempDir,
    private_problem: Arc<Mutex<Option<String>>>,
}

fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let mut prefs = Prefs::in_memory();
    let sink = FakeSink::new();
    let recorder = FakeRecorder::new();
    let private_problem = Arc::new(Mutex::new(None::<String>));
    let settings = CoProducerSettings::new(
        &mut prefs,
        dir.path().to_path_buf(),
        Box::new(sink.clone()),
        Box::new(NoClientFacts),
        Box::new(MemoryApprovalStore::new()),
        HashMap::new(),
    );
    let problem = private_problem.clone();
    let rec = recorder.clone();
    let metrics = CoProducerMetrics::new(
        &mut prefs,
        dir.path().to_path_buf(),
        HashMap::new(),
        Box::new(move |_: &Path| problem.lock().unwrap().clone()),
        Box::new(move |_: &Path, _, _| {
            let r: Arc<dyn MetricsRecording> = Arc::new(rec.clone());
            Ok(r)
        }),
    );
    let stand_ins = StandInFolders::new(dir.path().to_path_buf(), Box::new(|| Ok(vec![])));
    Rig {
        co: CoProducer::new(settings, metrics, stand_ins, Box::new(|| 0)),
        prefs,
        sink,
        recorder,
        dir,
        private_problem,
    }
}

impl Rig {
    fn run(&mut self, id: &str, args: &Args) -> Option<Result<Ran, ControlError>> {
        run_app_wide(id, args, &mut self.co, &mut self.prefs)
    }
}

fn code(r: Option<Result<Ran, ControlError>>) -> Option<ErrorCode> {
    r.and_then(|r| r.err()).map(|e| e.code)
}

#[test]
fn stamp_is_local_minutes() {
    // 2026-11-14 15:02:59 UTC.
    let t = 1_794_668_579;
    assert_eq!(stamp(t, 0), "2026-11-14 15-02");
    assert_eq!(stamp(t, -8 * 3600), "2026-11-14 07-02");
    assert_eq!(stamp(t, 10 * 3600), "2026-11-15 01-02");
    assert_eq!(stamp(0, 0), "1970-01-01 00-00");
}

#[test]
fn constants_are_swifts() {
    assert_eq!(SETTING, "settings.co_producer");
    assert_eq!(OPEN_COPY, "file.open_copy");
    assert_eq!(METRICS_SETTING, "settings.co_producer_metrics");
    assert_eq!(DELETE_TIME_RECORDS, "settings.delete_time_records");
    assert_eq!(ANSWER_HOOK, "settings.co_producer_answer");
    assert_eq!(NO_WINDOW, "No such VizDAW window (see state.get windows).");
    assert_eq!(NOT_RUN, "not run (an earlier command failed)");
    assert_eq!(
        HOST_BUSY,
        "a plugin call is running on the main thread; try again"
    );
    assert_eq!(NO_DOCUMENT, "No document is open.");
    assert_eq!(CANNOT_CALL, "Co-Producer cannot make that call.");
    assert_eq!(STARTER_BUSY, "A starter project is being made.");
    assert_eq!(NO_NEW_SONG, "No new song was made.");
    assert_eq!(STARTER_WINDOW_WAIT, std::time::Duration::from_secs(30));
}

#[test]
fn setting_and_open_copy_commands_refuse_bad_input() {
    let mut r = rig();
    let on = r.run(SETTING, &vec![flag("on", true)]).unwrap();
    assert!(on.is_ok());
    assert!(r.co.settings.on());
    // A missing or wrongly typed `on` changes nothing.
    let no_on = r.run(SETTING, &vec![]);
    assert_eq!(code(no_on), Some(ErrorCode::InvalidParams));
    for bad in [
        ArgValue::Text("yes".into()),
        ArgValue::Text("a".repeat(70_000)),
        ArgValue::Int(1),
    ] {
        let o = r.run(SETTING, &vec![("on".into(), bad)]);
        assert_eq!(code(o), Some(ErrorCode::InvalidParams));
    }
    let e = r.run(SETTING, &vec![]).unwrap().unwrap_err();
    assert_eq!(e.message, "settings.co_producer: `on` is true or false");
    assert!(r.co.settings.on());
    // `file.open_copy` is not app-wide here (a later task opens songs).
    assert!(r.run(OPEN_COPY, &vec![text("path", "/x")]).is_none());
    assert!(r.run("track.rename", &vec![]).is_none());
}

#[test]
fn a_failed_start_is_failed_with_the_problem() {
    let mut r = rig();
    r.sink.set_start_problem(Some("the socket is taken"));
    let e = r
        .run(SETTING, &vec![flag("on", true)])
        .unwrap()
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::Failed);
    assert_eq!(
        e.message,
        "Co-Producer could not start: the socket is taken"
    );
    assert!(!r.co.settings.on());
}

#[test]
fn the_switch_over_the_channel_starts_and_stops() {
    let mut r = rig();
    let ran = r.run(SETTING, &vec![flag("on", true)]).unwrap().unwrap();
    assert!(!ran.did_turn_off);
    #[cfg(unix)]
    let socket = r.dir.path().join("co-producer.sock");
    // Windows: a private folder under the local app data, which the test
    // overrides.
    #[cfg(windows)]
    let socket = core_control::co_producer_socket_path(r.dir.path()).unwrap();
    let calls = r.sink.calls();
    assert!(
        calls.contains(&format!("start {}", socket.display())),
        "{calls:?}"
    );
    assert!(calls.contains(&"markOff false".to_string()), "{calls:?}");
    let ran = r.run(SETTING, &vec![flag("on", false)]).unwrap().unwrap();
    assert!(ran.did_turn_off, "requests must end");
    let calls = r.sink.calls();
    assert!(calls.contains(&"stop".to_string()), "{calls:?}");
    assert!(calls.contains(&"markOff true".to_string()), "{calls:?}");
    // Off again: nothing turned off.
    let ran = r.run(SETTING, &vec![flag("on", false)]).unwrap().unwrap();
    assert!(!ran.did_turn_off);
}

#[test]
fn time_settings_over_the_developer_channel() {
    let mut r = rig();
    let on = r.run(METRICS_SETTING, &vec![flag("on", true)]).unwrap();
    assert!(on.is_ok());
    assert!(r.co.metrics.on());
    // Hostile input: a missing or wrongly typed `on` changes nothing.
    assert_eq!(
        code(r.run(METRICS_SETTING, &vec![])),
        Some(ErrorCode::InvalidParams)
    );
    for bad in [
        ArgValue::Text("yes".into()),
        ArgValue::Text("a".repeat(70_000)),
        ArgValue::Text("\0".into()),
        ArgValue::Int(1),
    ] {
        let o = r.run(METRICS_SETTING, &vec![("on".into(), bad)]);
        assert_eq!(code(o), Some(ErrorCode::InvalidParams));
    }
    let e = r.run(METRICS_SETTING, &vec![]).unwrap().unwrap_err();
    assert_eq!(
        e.message,
        "settings.co_producer_metrics: `on` is true or false"
    );
    assert!(r.co.metrics.on());
    // Delete All without the alert: programmatic calls open nothing.
    let del = r.run(DELETE_TIME_RECORDS, &vec![]).unwrap();
    assert!(del.is_ok());
    assert_eq!(r.recorder.calls(), vec!["clearAndDeleteAll".to_string()]);
    assert!(!r.co.metrics.confirming_delete);
    assert!(r.co.metrics.on());
    // Off; a start that fails is a failure with its reason.
    let off = r.run(METRICS_SETTING, &vec![flag("on", false)]).unwrap();
    assert!(off.is_ok());
    assert!(!r.co.metrics.on());
    *r.private_problem.lock().unwrap() = Some("the folder belongs to another user".into());
    let e = r
        .run(METRICS_SETTING, &vec![flag("on", true)])
        .unwrap()
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::Failed);
    assert_eq!(
        e.message,
        "Time counting could not start: the folder belongs to another user"
    );
    assert!(!r.co.metrics.on());
}

#[test]
fn co_producer_import_classes() {
    let lane_import = vec![
        text("path", "/tmp/a.mid"),
        int("seq", 1),
        int("lane", 2),
        int("tick", 0),
    ];
    // A MIDI import onto a track is a change, not a refusal.
    assert!(!refused_for_co_producer("file.import_midi", &lane_import));
    assert!(changes_work("file.import_midi", &lane_import));
    // Adds: a new project from a MIDI file, and both duplicate forms.
    let adds: [(&str, Args); 4] = [
        ("file.import_midi", vec![text("path", "/tmp/a.mid")]),
        (
            "file.import_midi",
            vec![text("path", "/tmp/a.mid"), flag("new_project", true)],
        ),
        ("track.duplicate", vec![]),
        ("track.duplicate", vec![int("seq", 1), int("lane", 2)]),
    ];
    for (id, a) in &adds {
        assert!(!refused_for_co_producer(id, a), "{id} {a:?}");
        assert!(!changes_work(id, a), "{id} {a:?}");
    }
    // An audio import onto a track stays refused.
    let refused: [(&str, Args); 2] = [
        (
            "media.import",
            vec![
                text("path", "/tmp/a.wav"),
                int("seq", 1),
                int("lane", 2),
                int("tick", 0),
            ],
        ),
        (
            "media.import",
            vec![text("path", "/tmp/a.wav"), int("lane", 0)],
        ),
    ];
    for (id, a) in &refused {
        assert!(refused_for_co_producer(id, a), "{id} {a:?}");
    }
    assert!(!refused_for_co_producer(
        "media.import",
        &[text("path", "/tmp/a.wav"), int("seq", 1)]
    ));
    assert!(!refused_for_co_producer("track.new_midi", &[]));
}

#[test]
fn fixes_changes_are_refused_on_command_run() {
    let fades: Args = vec![
        int("seq", 1),
        int("lane", 2),
        int("event", 3),
        text("fade", "in"),
        text("shape", "s_curve"),
    ];
    assert!(changes_work("region.set_fade_shape", &fades));
    assert!(changes_work(
        "destination.set_sound",
        &[int("dest", 1), text("sound", "pad")]
    ));
    assert!(changes_work(
        "lane.set_output",
        &[int("seq", 1), int("lane", 2), int("output", 0)]
    ));
    assert!(changes_work("automation.write", &[]));
    assert!(changes_work("track.set_instrument", &[]));
    // Chores that change or remove work.
    for id in ["track.delete", "track.rename", "edit.undo", "marker.remove"] {
        assert!(changes_work(id, &[]), "{id}");
    }
    // Adds and reads do not.
    for id in [
        "marker.add",
        "track.new_midi",
        "track.new_plugin_instrument",
        "state.get",
    ] {
        assert!(!changes_work(id, &[]), "{id}");
    }
    assert!(!changes_work(
        "track.new_plugin_instrument",
        &[int("seq", 1)]
    ));
}

#[test]
fn empty_groups_and_vcas_are_adds() {
    for new in ["mixer.new_group", "mixer.new_vca"] {
        assert!(!changes_work(new, &[]), "{new}");
        assert!(!changes_work(new, &[text("name", "Kit")]), "{new}");
        assert!(changes_work(new, &[text("strips", "2")]), "{new}");
    }
    assert!(!changes_work("mixer.new_bus", &[text("name", "Verb")]));
    assert!(changes_work("mixer.new_bus", &[int("strip", 2)]));
    // Every other group and VCA command changes work, whatever its args.
    for edit in core_control::registry::GROUP_IDS {
        if matches!(*edit, "mixer.new_group" | "mixer.new_vca") {
            continue;
        }
        assert!(changes_work(edit, &[]), "{edit}");
    }
}

#[test]
fn outward_paths_skip_dry_runs() {
    let a: Args = vec![text("path", "/tmp/out.wav")];
    assert_eq!(
        outward_path("file.bounce", &a).as_deref(),
        Some("/tmp/out.wav")
    );
    let dry: Args = vec![text("path", "/tmp/out.wav"), flag("dry_run", true)];
    assert_eq!(outward_path("file.bounce", &dry), None);
    assert_eq!(outward_path("track.rename", &a), None);
    for id in [
        "file.export_midi",
        "file.export_midi_clip",
        "file.export_dawproject",
        "file.export_aaf",
        "file.export_for_daw",
    ] {
        assert!(outward_path(id, &a).is_some(), "{id}");
    }
    assert_eq!(outward_path("file.bounce", &[]), None);
}

#[test]
fn starter_titles_are_trimmed_text() {
    assert_eq!(
        starter_title(r#"{"title":"  Night Drive "}"#).as_deref(),
        Some("Night Drive")
    );
    for bad in [
        "",
        "[]",
        "{}",
        r#"{"title":3}"#,
        r#"{"title":"   "}"#,
        "not json",
    ] {
        assert_eq!(starter_title(bad), None, "{bad}");
    }
}

#[test]
fn a_busy_core_is_busy_and_the_rest_failed() {
    let busy = failure(&VizError::Busy {
        message: "Finish the edit first.".into(),
    });
    assert_eq!(busy.code, ErrorCode::Busy);
    assert_eq!(busy.message, "Finish the edit first.");
    let other = failure(&VizError::Model {
        message: "No such slot.".into(),
    });
    assert_eq!(other.code, ErrorCode::Failed);
    assert_eq!(other.message, "No such slot.");
}

fn job(kind: JobKindRow, written: &[&str]) -> JobRow {
    JobRow {
        id: 1,
        kind,
        progress: 1.0,
        state: JobStateRow::Done,
        message: None,
        problems: vec![],
        created: vec![],
        report: None,
        written: written.iter().map(|s| s.to_string()).collect(),
        merge: None,
    }
}

#[test]
fn written_lists_each_file_once() {
    let export = job(JobKindRow::ExportMidi, &["/a.mid", "/b.mid", "/a.mid"]);
    assert_eq!(written(&export, None), ["/a.mid", "/b.mid"]);
    // A bounce's files come from its result, not `written`.
    let bounce = job(JobKindRow::Bounce, &["/ignored.wav"]);
    assert_eq!(
        written(
            &bounce,
            Some(vec!["/x.wav".into(), "/x.wav".into(), "/y.wav".into()])
        ),
        ["/x.wav", "/y.wav"]
    );
    assert!(written(&bounce, None).is_empty());
}

#[test]
fn every_seam_reaches_the_fake() {
    let f = demo_fake();
    let plan = vec![PlannedRow {
        id: "track.rename".into(),
        args: vec![],
    }];
    f.clear_calls();
    f.co_producer_begin("make a beat".into()).unwrap();
    f.co_producer_set_stamp("2026-11-14 15-02".into()).unwrap();
    f.co_producer_set_asked("a beat".into()).unwrap();
    f.co_producer_enter("2026-11-14 15-02".into()).unwrap();
    f.co_producer_leave();
    f.co_producer_idle(300_000);
    let _ = f.co_producer_request();
    f.co_producer_preview(plan.clone()).unwrap();
    let _ = f.co_producer_pending("tok".into(), plan.clone());
    f.co_producer_take("tok".into(), plan, CoProducerApproval::Sheet)
        .unwrap();
    f.co_producer_forget("tok".into());
    f.co_producer_notes().unwrap();
    f.co_producer_note("hello".into()).unwrap();
    f.co_producer_file("/tmp/out.wav".into()).unwrap();
    f.co_producer_export_folder(ExportWhatRow::Stems, "2026-11-14".into(), None)
        .unwrap();
    f.co_producer_export_plan(ExportWhatRow::Mix, "2026-11-14".into(), None, None)
        .unwrap();
    f.co_producer_drop_export("/tmp/folder".into()).unwrap();
    f.co_producer_params(1).unwrap();
    f.co_producer_starter(r#"{"title":"T"}"#.into()).unwrap();
    f.co_producer_midi_notes(1, 2, None, None, vec![]).unwrap();
    f.co_producer_automation(1, "fader:1".into(), 0, 100)
        .unwrap();
    f.run_creative("automation.write".into(), vec![]).unwrap();
    f.co_producer_end().unwrap();
    let calls = f.calls();
    for want in [
        "co_producer_begin(make a beat)",
        "co_producer_set_stamp(2026-11-14 15-02)",
        "co_producer_set_asked(a beat)",
        "co_producer_enter(2026-11-14 15-02)",
        "co_producer_leave",
        "co_producer_idle(300000)",
        "co_producer_preview(1 commands)",
        "co_producer_take(tok,1 commands,Sheet)",
        "co_producer_forget(tok)",
        "co_producer_notes",
        "co_producer_note(hello)",
        "co_producer_file(/tmp/out.wav)",
        "co_producer_export_folder(Stems,2026-11-14)",
        "co_producer_export_plan(Mix,2026-11-14)",
        "co_producer_drop_export(/tmp/folder)",
        "co_producer_params(1)",
        "co_producer_starter",
        "co_producer_midi_notes(1,2)",
        "co_producer_automation(1,fader:1)",
        "run_creative(automation.write)",
        "co_producer_end",
    ] {
        assert_eq!(
            calls.iter().filter(|c| c.as_str() == want).count(),
            1,
            "{want} in {calls:?}"
        );
    }
    // Reads are not logged.
    assert!(!calls.iter().any(|c| c.starts_with("co_producer_request")));
    assert!(!calls.iter().any(|c| c.starts_with("co_producer_pending")));
}

#[test]
fn the_fake_scripts_what_the_core_answers() {
    use vizdaw_ffi::co_producer::{ChangeItemRow, PreviewRow};
    let f = demo_fake();
    assert_eq!(f.co_producer_request(), None);
    f.co_producer_begin("beat".into()).unwrap();
    assert_eq!(f.co_producer_request().unwrap().name, "beat");
    f.co_producer_end().unwrap();
    assert_eq!(f.co_producer_request(), None);
    let row = PreviewRow {
        token: "abc".into(),
        needs_yes: true,
        always_asks: false,
        items: vec![ChangeItemRow {
            thing: "Track".into(),
            change: "Deleted".into(),
            composers_work: true,
        }],
    };
    f.set_pending(Ok(row.clone()));
    assert_eq!(f.co_producer_pending("abc".into(), vec![]).unwrap(), row);
    f.set_pending(Err(VizError::Model {
        message: "gone".into(),
    }));
    assert!(f.co_producer_pending("abc".into(), vec![]).is_err());
    f.set_co_producer_idle(Some("Co-Producer: beat".into()));
    assert_eq!(f.co_producer_idle(1), Some("Co-Producer: beat".into()));
    f.set_co_producer_error(
        "co_producer_note",
        VizError::Busy {
            message: "busy".into(),
        },
    );
    assert!(f.co_producer_note("x".into()).is_err());
}

/// Slice s88 Task 10: a previewed loop range applies as the plan's one
/// command, `seq` named, through the channel's run: one undo step "Set
/// Loop Range", with Loop's switch left alone. (Its preview items are the
/// core's: core-ffi `a_loop_range_previews_as_its_sequences_item`.)
#[test]
fn a_loop_range_applies_as_one_step() {
    use vizdaw_app::DocumentModel;
    use vizdaw_app::commands::run;
    use vizdaw_ffi::edit::{EditCommand, SequenceEdit};
    use vizdaw_ffi::selection::TickRange;
    const BAR: i64 = 61_440;
    let f = Arc::new(demo_fake());
    let mut m = DocumentModel::new(f.clone()).unwrap();
    f.clear_calls();
    let args: Args = vec![int("seq", 3), int("start", 2 * BAR), int("end", 4 * BAR)];
    let ran = run("transport.set_loop_range", &args, &mut m).unwrap();
    assert_eq!(ran.undo.as_deref(), Some("Set Loop Range"));
    let range = Some(TickRange {
        start: 2 * BAR,
        end: 4 * BAR,
    });
    assert_eq!(
        f.edits(),
        [EditCommand::Sequence {
            edit: SequenceEdit::SetLoopRange { seq: 3, range },
        }]
    );
    assert_eq!(f.calls(), ["edit"], "one step, Loop untouched");
    assert_eq!(f.sequence_info(3).unwrap().loop_range, range);
    assert!(!m.looping());
}

// ---------------------------------------------------------------------
// Gap slice Task 2: explicit forms run through the translator table.

/// `f`'s `run_translated` calls, by id.
fn translated_ids(f: &vizdaw_app::testing::FakeSession) -> Vec<String> {
    f.translated_run().into_iter().map(|(id, _)| id).collect()
}

#[test]
fn explicit_forms_run_through_the_table() {
    use vizdaw_app::DocumentModel;
    use vizdaw_app::commands;
    use vizdaw_app::testing::{fade_shape_fake, routing_fake};
    use vizdaw_ffi::control::{ControlArg, ControlValue};
    use vizdaw_ffi::edit::{EditCommand, LaneEdit, LaneRef};
    use vizdaw_ffi::selection::SelectionRow;

    let as_control = |args: &Args| -> Vec<ControlArg> {
        args.iter()
            .map(|(name, v)| ControlArg {
                name: name.clone(),
                value: match v {
                    ArgValue::Text(value) => ControlValue::Text {
                        value: value.clone(),
                    },
                    ArgValue::Flag(value) => ControlValue::Flag { value: *value },
                    ArgValue::Int(value) => ControlValue::Int { value: *value },
                },
            })
            .collect()
    };
    let cases: Vec<(vizdaw_app::testing::FakeSession, &str, Args)> = vec![
        (
            fade_shape_fake(),
            "region.set_fade_shape",
            vec![
                int("seq", 3),
                int("lane", 30),
                int("event", 13),
                text("fade", "out"),
                text("shape", "s_curve"),
            ],
        ),
        (
            routing_fake(),
            "lane.set_output",
            vec![int("seq", 3), int("lane", 31), int("output", 6)],
        ),
        (
            demo_fake(),
            "track.rename",
            vec![int("seq", 3), int("lane", 30), text("name", "Lead")],
        ),
    ];
    for (fake, id, args) in cases {
        let f = Arc::new(fake);
        let mut m = DocumentModel::new(f.clone()).unwrap();
        f.clear_calls();
        let out = commands::run(id, &args, &mut m);
        assert!(out.is_ok(), "{id}: {out:?}");
        assert!(
            f.calls().contains(&format!("run_translated({id})")),
            "{id}: {:?}",
            f.calls()
        );
        assert_eq!(
            f.translated_run(),
            vec![(id.to_owned(), as_control(&args))],
            "{id}"
        );
        assert!(f.edits().is_empty(), "{id}: {:?}", f.edits());
    }

    // Without `seq` and `lane`, each keeps its menu path: the selection
    // or the selected track, through `edit`.
    let f = Arc::new(fade_shape_fake());
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.set_selection(SelectionRow {
        time_range: None,
        lanes: vec![LaneRef { seq: 3, lane: 30 }],
        events: vec![13],
    });
    let out = commands::run(
        "region.set_fade_shape",
        &[text("fade", "out"), text("shape", "s_curve")],
        &mut m,
    );
    assert!(out.is_ok(), "{out:?}");
    assert!(translated_ids(&f).is_empty());
    assert_eq!(f.edits().len(), 1, "{:?}", f.edits());

    let f = Arc::new(routing_fake());
    let mut m = DocumentModel::new(f.clone()).unwrap();
    let out = commands::run(
        "lane.set_output",
        &[int("lane", 31), int("output", 6)],
        &mut m,
    );
    assert!(out.is_ok(), "{out:?}");
    assert!(translated_ids(&f).is_empty());
    assert_eq!(f.edits().len(), 1, "{:?}", f.edits());

    let f = Arc::new(demo_fake());
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.select_track(30, false);
    let out = commands::run("track.rename", &[text("name", "Lead")], &mut m);
    assert!(out.is_ok(), "{out:?}");
    assert!(translated_ids(&f).is_empty());
    assert_eq!(
        f.edits(),
        vec![EditCommand::Lane {
            edit: LaneEdit::Rename {
                seq: 3,
                lane: 30,
                name: "Lead".into()
            }
        }]
    );
}

/// Gap slice Task 19 (M1, M2, M5, M6), on the real core: `sequence.show`
/// and `selection.set` change only what the window shows, `media.users`
/// lists the regions that use a media item, and `plugins.rescan` only
/// starts the catalog's scan (no document idles, so no plug-in reloads).
/// None changes the song or the undo history; a sequence, track, event or
/// media item the song does not have is refused naming its parameter,
/// and the window stays as it was.
#[test]
fn the_new_reads_change_nothing() {
    use vizdaw_app::commands::run;
    use vizdaw_app::view::media_users;
    use vizdaw_app::{DocumentModel, DocumentStore};
    use vizdaw_ffi::edit::LaneRef;
    use vizdaw_ffi::selection::{SelectionRow, TickRange};
    let session = vizdaw_ffi::Session::new_demo_audio().unwrap();
    let mut m = DocumentModel::new(session.clone() as Arc<dyn DocSession>).unwrap();
    let snap = session.snapshot().unwrap();
    let seq_of = |name: &str| snap.sequences.iter().find(|q| q.name == name).unwrap().id;
    let (song, beat) = (seq_of("Song"), seq_of("Beat"));
    let lanes = session.lanes(beat).unwrap();
    let picked: Vec<u64> = lanes.iter().take(2).map(|l| l.id).collect();
    let a = picked[0];
    let event = session
        .lane_events(beat, a)
        .unwrap()
        .events
        .first()
        .map(|e| e.id)
        .expect("Beat's first track has events");
    let media = session.media().unwrap()[0].id;
    let users = session.media_users(media).unwrap();
    assert!(!users.is_empty());
    let json = session.debug_document_json();
    let history = |s: &vizdaw_ffi::Session| {
        let snap = s.snapshot().unwrap();
        (snap.version, snap.undo_label, snap.redo_label)
    };
    let before = history(&session);

    run("sequence.show", &[int("seq", beat as i64)], &mut m).unwrap();
    assert_eq!(m.selected_seq(), Some(beat));
    let args = vec![
        int("seq", beat as i64),
        text(
            "lanes",
            &picked
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(","),
        ),
        int("start", 0),
        int("end", 15_360),
        text("events", &event.to_string()),
    ];
    run("selection.set", &args, &mut m).unwrap();
    let want = SelectionRow {
        time_range: Some(TickRange {
            start: 0,
            end: 15_360,
        }),
        lanes: picked
            .iter()
            .map(|&lane| LaneRef { seq: beat, lane })
            .collect(),
        events: vec![event],
    };
    assert_eq!(*m.selection(), want);
    assert_eq!(session.selection().unwrap(), want);
    // Ids in any order read back sorted, as the document keeps them.
    let mut two: Vec<u64> = session
        .lane_events(beat, a)
        .unwrap()
        .events
        .iter()
        .map(|e| e.id)
        .take(2)
        .collect();
    assert_eq!(two.len(), 2, "Beat's first track has two events");
    let mut both = picked.clone();
    both.reverse();
    two.sort_unstable();
    let backwards = vec![
        int("seq", beat as i64),
        text(
            "lanes",
            &both
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(","),
        ),
        text("events", &format!("{},{}", two[1], two[0])),
    ];
    run("selection.set", &backwards, &mut m).unwrap();
    let mut sorted = picked.clone();
    sorted.sort_unstable();
    assert_eq!(
        *m.selection(),
        SelectionRow {
            time_range: None,
            lanes: sorted
                .iter()
                .map(|&lane| LaneRef { seq: beat, lane })
                .collect(),
            events: two.clone(),
        }
    );
    // A repeated id is refused naming the parameter.
    for (name, list) in [
        ("events", format!("{},{},{}", two[1], two[0], two[1])),
        ("lanes", format!("{a},{a}")),
    ] {
        let e = run(
            "selection.set",
            &[int("seq", beat as i64), text(name, &list)],
            &mut m,
        )
        .unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidParams, "{}", e.message);
        assert!(e.message.contains(name), "{}", e.message);
    }
    run("selection.set", &args, &mut m).unwrap();
    assert_eq!(*m.selection(), want);
    // Another sequence's selection shows that sequence.
    run("selection.set", &[int("seq", song as i64)], &mut m).unwrap();
    assert_eq!(m.selected_seq(), Some(song));
    assert!(m.selection().lanes.is_empty() && m.selection().events.is_empty());
    run("selection.set", &args, &mut m).unwrap();
    // The regions that use the media item.
    let got = media_users(&[int("media", media as i64)], &m).unwrap();
    let regions = got["regions"].as_array().unwrap();
    assert_eq!(regions.len(), users.len());
    for (r, u) in regions.iter().zip(&users) {
        assert_eq!(r["event"], u.event);
        assert_eq!(
            (r["seq"].clone(), r["lane"].clone()),
            (u.seq.into(), u.lane.into())
        );
        assert_eq!(r["name"], u.lane_name.as_str());
    }

    // Refusals name the parameter and leave the window as it was.
    let other_lane = session.lanes(song).unwrap()[0].id;
    let foreign_event = session
        .lane_events(song, other_lane)
        .unwrap()
        .events
        .iter()
        .map(|e| e.id)
        .find(|e| *e != event)
        .expect("Song's first track has an event");
    assert!(
        !lanes.iter().any(|l| l.id == other_lane),
        "Song's first track is not in Beat"
    );
    let mut refusals = vec![
        ("sequence.show", vec![int("seq", 999_999)], "seq"),
        ("selection.set", vec![int("seq", 999_999)], "seq"),
        (
            "selection.set",
            vec![int("seq", beat as i64), text("lanes", "999999")],
            "lanes",
        ),
        (
            "selection.set",
            vec![int("seq", beat as i64), text("events", "999999")],
            "events",
        ),
        (
            "selection.set",
            vec![int("seq", beat as i64), int("start", 10)],
            "start",
        ),
    ];
    refusals.push((
        "selection.set",
        vec![
            int("seq", beat as i64),
            text("events", &foreign_event.to_string()),
        ],
        "events",
    ));
    refusals.push((
        "selection.set",
        vec![
            int("seq", beat as i64),
            text("lanes", &other_lane.to_string()),
        ],
        "lanes",
    ));
    for (id, args, name) in refusals {
        let e = run(id, &args, &mut m).unwrap_err();
        assert_eq!(
            e.code,
            ErrorCode::InvalidParams,
            "{id} {args:?}: {}",
            e.message
        );
        assert!(e.message.contains(name), "{id} {args:?}: {}", e.message);
        assert_eq!(m.selected_seq(), Some(beat), "{id} {args:?}");
        assert_eq!(*m.selection(), want, "{id} {args:?}");
    }
    let e = media_users(&[int("media", 999_999)], &m).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidParams);
    assert!(e.message.contains("media"), "{}", e.message);
    // Nothing in the song or its undo history changed.
    assert_eq!(session.debug_document_json(), json);
    assert_eq!(history(&session), before);

    // plugins.rescan starts the catalog's scan and idles no document.
    use vizdaw_app::plugin_manager::run_rescan;
    use vizdaw_app::plugins::AppPlugins;
    use vizdaw_app::testing::{FakeCatalog, FakeSession};
    let cat = Arc::new(FakeCatalog::new());
    let mut plugins = AppPlugins::new(cat.clone());
    plugins.start(false);
    let open = Arc::new(FakeSession::new(vec![]));
    let fopen = open.clone();
    let mut store = DocumentStore::new(
        Box::new(move || Ok(fopen.clone() as Arc<dyn DocSession>)),
        Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
        Box::new(|_| Ok(Arc::new(FakeSession::new(vec![])))),
    );
    store.new_empty().expect("a document");
    let idles = open.idle_calls();
    let status = run_rescan(&[text("scope", "new")], &mut plugins).unwrap();
    assert_eq!(status, "Scanning new or changed plug-ins.");
    run_rescan(&[text("scope", "all")], &mut plugins).unwrap();
    assert_eq!(cat.state().scans, vec![false, true]);
    assert_eq!(open.idle_calls(), idles, "a rescan reloads no song");
    for bad in [vec![], vec![text("scope", "some")], vec![int("scope", 1)]] {
        let e = run_rescan(&bad, &mut plugins).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidParams, "{bad:?}");
    }
    cat.state().progress = std::collections::VecDeque::from([vizdaw_ffi::ScanProgress {
        running: true,
        done: 1,
        total: 3,
    }]);
    plugins.poll();
    let e = run_rescan(&[text("scope", "new")], &mut plugins).unwrap_err();
    assert_eq!(e.code, ErrorCode::Busy);
    cat.state().fail_scan = Some(VizError::Engine {
        message: "no".into(),
    });
    cat.state().progress.clear();
    plugins.poll();
    let e = run_rescan(&[text("scope", "new")], &mut plugins).unwrap_err();
    assert_eq!(e.code, ErrorCode::Failed);
    assert_eq!(cat.state().scans, vec![false, true]);
    let e = run_rescan(&[text("scope", "new")], &mut AppPlugins::default()).unwrap_err();
    assert_eq!(e.code, ErrorCode::Unavailable);
    assert_eq!(open.idle_calls(), idles);
}
