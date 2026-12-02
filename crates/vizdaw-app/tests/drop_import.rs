//! Files dropped on the arrangement (Swift `AudioDropTests`, and the drop
//! tests of `InterchangeTests` and `MergeModelTests`): where a drop lands,
//! which paths are files, and the queue the MIDI files wait in.

mod support;

use std::sync::Arc;

use support::{FakeSession, demo_fake, editor_fake, mixer_fake};
use vizdaw_app::DocumentModel;
use vizdaw_app::drop_import::{drop_request, drop_target, drop_tick, dropped_files, is_midi};
use vizdaw_app::editor::Snap;
use vizdaw_app::testing::{JobRequest, JobScript};
use vizdaw_ffi::events::MeterEntryRow;
use vizdaw_ffi::{
    BitDepthRow, ForDawCheckRow, ImportTargetRow, JobKindRow, MidiImportRequestRow,
    ProjectFormatRow, ProjectInfoRow, ReportRow, VizError,
};

fn meter() -> Vec<MeterEntryRow> {
    vec![MeterEntryRow {
        tick: 0,
        num: 4,
        den: 4,
        sharps: 0,
        minor: false,
    }]
}

fn target(seq: u64, lane: Option<u64>, tick: i64) -> ImportTargetRow {
    ImportTargetRow { seq, lane, tick }
}

fn report(summary: &str) -> ReportRow {
    ReportRow {
        summary: summary.into(),
        items: vec![],
    }
}

/// The fake of the For Another DAW tests: 44.1 kHz 16-bit, default stems [2].
fn fake() -> Arc<FakeSession> {
    let f = mixer_fake();
    f.set_project_info(ProjectInfoRow {
        format: ProjectFormatRow {
            sample_rate: 44_100,
            depth: BitDepthRow::Int16,
        },
        mismatched: 0,
        rate_mismatch: false,
        device_rate: 0.0,
    });
    f.set_for_daw_check(ForDawCheckRow {
        report: report("Exported 2 tracks"),
        folder: "Song for another DAW".into(),
        files: vec![],
        strips: vec![2],
        start: "Every file starts at bar 1.".into(),
        frames: 44_100,
        warning: None,
    });
    f.set_check_report("export_dawproject_check", report("check"));
    Arc::new(f)
}

fn imports(f: &FakeSession) -> Vec<MidiImportRequestRow> {
    f.jobs_started()
        .into_iter()
        .filter_map(|j| match j.request {
            JobRequest::ImportMidi(r) => Some(r),
            _ => None,
        })
        .collect()
}

fn paths(f: &FakeSession) -> Vec<String> {
    imports(f).into_iter().map(|r| r.path).collect()
}

fn audio_imports(f: &FakeSession) -> Vec<(Vec<String>, Option<ImportTargetRow>)> {
    f.jobs_started()
        .into_iter()
        .filter_map(|j| match j.request {
            JobRequest::Import { paths, target } => Some((paths, target)),
            _ => None,
        })
        .collect()
}

fn for_daw_exports(f: &FakeSession) -> usize {
    f.jobs_started()
        .iter()
        .filter(|j| j.kind == JobKindRow::ExportProject)
        .count()
}

/// The For Another DAW sheet shown, its first check landed.
fn shown(f: &Arc<FakeSession>) -> DocumentModel {
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.show_for_daw();
    m.run_for_daw_check();
    m
}

fn model(message: &str) -> VizError {
    VizError::Model {
        message: message.into(),
    }
}

/// Swift `aDropLandsOnTheLaneUnderItAtTheSnappedTick`.
#[test]
fn a_drop_lands_on_the_track_under_it_at_the_snapped_tick() {
    let m = meter();
    let lanes = [30, 31];
    let mut snap = Snap::default();
    assert_eq!(
        drop_target(Some(3), &lanes, Some(1), 31_104, &snap, &m),
        Some(target(3, Some(31), 30_720))
    );
    // Below the tracks: new tracks.
    assert_eq!(
        drop_target(Some(3), &lanes, None, 31_104, &snap, &m),
        Some(target(3, None, 30_720))
    );
    assert_eq!(
        drop_target(Some(3), &lanes, Some(9), 0, &snap, &m)
            .unwrap()
            .lane,
        None
    );
    // Never before 0; no sequence, no target.
    assert_eq!(
        drop_target(Some(3), &lanes, Some(0), -900, &snap, &m)
            .unwrap()
            .tick,
        0
    );
    assert_eq!(drop_target(None, &lanes, Some(0), 0, &snap, &m), None);
    snap.enabled = false;
    assert_eq!(drop_tick(31_104, &snap, &m), 31_104);
}

/// Swift `onlyFilesAreTaken`.
#[test]
fn only_files_are_taken() {
    let dir = std::env::temp_dir().join(format!("vizdaw-drop-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("a.wav");
    std::fs::write(&file, b"x").unwrap();
    let got = dropped_files(&[
        file.clone(),
        dir.clone(),
        dir.join("missing.wav"),
        "https://example.com/b.wav".into(),
    ]);
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(got, [file.to_str().unwrap()]);
}

/// Swift `droppedMidiImportsWithDefaults`.
#[test]
fn dropped_midi_imports_with_defaults() {
    let f = Arc::new(editor_fake());
    let mut m = DocumentModel::new(f.clone()).unwrap();
    let t = target(3, None, 3840);
    m.import_dropped(
        vec![
            "/tmp/a.MID".into(),
            "/tmp/b.wav".into(),
            "/tmp/c.smf".into(),
        ],
        t,
    );
    assert_eq!(paths(&f), ["/tmp/a.MID", "/tmp/c.smf"]);
    assert!(
        imports(&f)
            .iter()
            .all(|r| { r.seq == 3 && r.tick == 3840 && r.lane.is_none() && !r.new_project })
    );
    assert!(imports(&f).iter().all(|r| {
        r.channel_map.is_empty() && r.split_channels.is_none() && !r.mpe && !r.use_tempo
    }));
    assert_eq!(
        audio_imports(&f),
        [(vec!["/tmp/b.wav".to_owned()], Some(t))]
    );
    assert_eq!(drop_request("/x.mid", &t).seq, 3);
    assert!(is_midi("/x/y.MIDI") && !is_midi("a.mid2"));
    assert!(is_midi("a.midi2") && is_midi("a.Smf") && !is_midi("a.wav"));
    assert!(m.alert.is_none(), "the second file is not refused as busy");
}

/// Swift `severalDroppedMidiFilesImportOneAfterAnother`: each starts when
/// the one before ends, as its own job, and a failure is reported and the
/// queue moves on.
#[test]
fn several_dropped_midi_files_import_one_after_another() {
    let f = Arc::new(editor_fake());
    f.script_job(
        JobScript::done()
            .steps(&[0.4, 0.4])
            .report(report("Imported 1")),
    );
    f.script_job(JobScript::failed("not a MIDI file").steps(&[0.4]));
    f.script_job(JobScript::done().steps(&[0.4]));
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.import_dropped(
        vec![
            "/tmp/a.mid".into(),
            "/tmp/b.mid".into(),
            "/tmp/c.mid".into(),
        ],
        target(3, None, 0),
    );
    assert_eq!(paths(&f), ["/tmp/a.mid"]);
    assert!(m.alert.is_none() && m.drops_waiting() == 2);
    m.poll_jobs();
    assert_eq!(imports(&f).len(), 1, "still running: the next waits");
    m.poll_jobs();
    assert_eq!(paths(&f), ["/tmp/a.mid", "/tmp/b.mid"]);
    assert!(m.alert.is_none());
    assert_eq!(m.last_report().unwrap().summary, "Imported 1");
    m.poll_jobs();
    let a = m.alert.take().unwrap();
    assert_eq!(
        (a.title.as_str(), a.message.as_str()),
        ("MIDI Import Failed", "not a MIDI file")
    );
    assert_eq!(
        paths(&f),
        ["/tmp/a.mid", "/tmp/b.mid", "/tmp/c.mid"],
        "moved on"
    );
    m.poll_jobs();
    assert!(m.jobs().is_empty() && imports(&f).len() == 3 && m.drops_waiting() == 0);
    assert!(
        imports(&f)
            .iter()
            .all(|r| r.seq == 3 && r.lane.is_none() && !r.new_project)
    );
}

/// Swift `twoDroppedFilesThatEndAtOnceBothImport`: two files whose jobs
/// end on `start_job`'s own poll, and a file the core refuses at the
/// start: each is tried once, in order.
#[test]
fn two_dropped_files_that_end_at_once_both_import() {
    let f = Arc::new(editor_fake());
    let mut m = DocumentModel::new(f.clone()).unwrap();
    let t = target(3, Some(31), 0);
    m.import_dropped(vec!["/tmp/a.mid".into(), "/tmp/b.mid".into()], t);
    assert_eq!(paths(&f), ["/tmp/a.mid", "/tmp/b.mid"]);
    assert!(m.alert.is_none() && m.jobs().is_empty());
    f.fail_next("import_midi", model("bad"));
    m.import_dropped(vec!["/tmp/c.mid".into(), "/tmp/d.mid".into()], t);
    assert_eq!(m.alert.take().unwrap().title, "MIDI Import Failed");
    assert_eq!(m.drops_waiting(), 0);
    assert_eq!(
        paths(&f),
        ["/tmp/a.mid", "/tmp/b.mid", "/tmp/d.mid"],
        "the refused file is not tried again; the next goes at once"
    );
    // A cancelled drop stops the files after it.
    f.script_job(JobScript::cancelled().steps(&[0.4]));
    m.import_dropped(vec!["/tmp/e.mid".into(), "/tmp/f.mid".into()], t);
    assert_eq!(m.jobs().len(), 1);
    m.poll_jobs();
    assert_eq!(paths(&f).last().unwrap(), "/tmp/e.mid");
    assert!(m.drops_waiting() == 0 && m.alert.is_none());
}

/// Swift `droppedMidiWaitsForTheExport`.
#[test]
fn dropped_midi_waits_for_the_export() {
    let f = fake();
    f.script_job(JobScript::done().steps(&[0.3, 0.3]));
    // The files, once they start, keep running.
    f.script_job(JobScript::done().steps(&[0.3]));
    f.script_job(JobScript::done().steps(&[0.3]));
    let mut m = shown(&f);
    m.start_for_daw("/tmp/x");
    assert_eq!(for_daw_exports(&f), 1);
    m.import_dropped(
        vec!["/tmp/a.mid".into(), "/tmp/b.mid".into()],
        target(3, None, 0),
    );
    assert!(imports(&f).is_empty() && m.alert.is_none() && m.drops_waiting() == 2);
    m.poll_jobs();
    assert!(imports(&f).is_empty(), "the export still runs");
    m.poll_jobs();
    assert_eq!(paths(&f), ["/tmp/a.mid"]);
    assert!(m.alert.is_none());
}

/// Swift `cancelledExportKeepsTheDropQueue`: only a cancelled drop job
/// clears the queue; a cancelled export leaves the waiting drops, and the
/// first then starts.
#[test]
fn cancelled_export_keeps_the_drop_queue() {
    let f = fake();
    f.script_job(JobScript::done().steps(&[0.3, 0.3]));
    f.script_job(JobScript::done().steps(&[0.3]));
    let mut m = shown(&f);
    m.start_for_daw("/tmp/x");
    m.import_dropped(
        vec!["/tmp/a.mid".into(), "/tmp/b.mid".into()],
        target(3, None, 0),
    );
    m.cancel_for_daw();
    m.poll_jobs();
    assert_eq!(paths(&f), ["/tmp/a.mid"]);
    assert!(m.drops_waiting() == 1 && m.alert.is_none());
}

/// Swift `aDroppedFileWaitsForAHeldMerge`: with a merge held a drop starts
/// nothing; letting it go starts the drop first, and a kept export waits
/// for it.
#[test]
fn a_dropped_file_waits_for_a_held_merge() {
    let f = fake();
    f.script_job(JobScript::done().steps(&[0.3]));
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.set_merge_held(true);
    m.import_dropped(vec!["/tmp/a.mid".into()], target(3, None, 0));
    assert!(imports(&f).is_empty() && m.drops_waiting() == 1);
    m.show_dawproject();
    m.run_dawproject_check();
    m.start_dawproject("/tmp/out.dawproject", false);
    assert!(m.dawproject().waiting());
    m.set_merge_held(false);
    assert_eq!(paths(&f), ["/tmp/a.mid"], "the drop starts");
    assert!(m.dawproject().waiting(), "the export still waits for it");
    assert!(
        f.jobs_started()
            .iter()
            .all(|j| j.kind != JobKindRow::ExportDawproject)
    );
}

/// Dropping on the arrangement needs paths and a shown sequence.
#[test]
fn drop_on_arrangement_needs_a_sequence_and_paths() {
    let f = Arc::new(editor_fake());
    let mut m = DocumentModel::new(f.clone()).unwrap();
    assert_eq!(m.selected_seq(), Some(3));
    assert!(!m.drop_on_arrangement(vec![], Some(0), 0));
    assert!(f.jobs_started().is_empty());
    // On row 1 at a tick: the track's ID and the snapped tick.
    assert!(m.drop_on_arrangement(
        vec!["/tmp/a.mid".into(), "/tmp/b.wav".into()],
        Some(1),
        31_104
    ));
    let r = imports(&f).pop().unwrap();
    assert_eq!((r.seq, r.lane, r.tick), (3, Some(31), 30_720));
    assert_eq!(
        audio_imports(&f),
        [(
            vec!["/tmp/b.wav".to_owned()],
            Some(target(3, Some(31), 30_720))
        )]
    );
    m.select(None);
    let before = f.jobs_started().len();
    assert!(!m.drop_on_arrangement(vec!["/tmp/c.mid".into()], Some(0), 0));
    assert_eq!(f.jobs_started().len(), before);
    // A document that has no sequence at all.
    let none = Arc::new(FakeSession::new(vec![]));
    let mut m = DocumentModel::new(none.clone()).unwrap();
    assert!(!m.drop_on_arrangement(vec!["/tmp/c.mid".into()], None, 0));
    assert!(none.jobs_started().is_empty());
    let _ = demo_fake;
}
