//! The Import Stems Folder sheet's model: what it shows and sends, the
//! folder's read off the UI thread, and the new project Import makes, which
//! goes again when its import fails or is cancelled. Fakes only.

mod support;

use std::sync::Arc;

use core_control::error::ErrorCode;
use support::FakeSession;
use vizdaw_app::jobs::FileJob;
use vizdaw_app::panels::{self, PanelKind, STEMS_FOLDER};
use vizdaw_app::stems::{StemsSheet, files_label};
use vizdaw_app::testing::{FakeCore, JobRequest, JobScript, seq};
use vizdaw_app::{CoreCalls, DocId, DocumentStore, WindowToken};
use vizdaw_ffi::{
    BitDepthRow, JobKindRow, ProjectFormatRow, ReportRow, StemTrackRow, StemsImportRequestRow,
    StemsInfoRow, VizError,
};

const FOLDER: &str = "/x/Test Song";
const BUSY: &str = "Wait for the running import, export or bounce to finish.";
const PROBLEM: &str = "Test Song (Bass).wav holds no audio.";

fn track(name: &str, audio: bool, midi: bool) -> StemTrackRow {
    StemTrackRow {
        name: name.into(),
        audio,
        midi,
        problem: None,
    }
}

/// Three tracks and 20 beats, the guess being beat 17.
fn info() -> StemsInfoRow {
    StemsInfoRow {
        song: "Test Song".into(),
        sample_rate: 44_100,
        tracks: vec![
            track("Vocals", true, true),
            track("Drums", true, true),
            track("Bass", true, false),
        ],
        tempo_low: Some(132.84),
        tempo_high: Some(134.9),
        downbeat: 17,
        beat_seconds: (0..20).map(|i| f64::from(i) * 0.447).collect(),
        warnings: vec!["Something to know.".into()],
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

/// A store with no document open.
fn store() -> (DocumentStore, Arc<FakeCore>) {
    let core = Arc::new(FakeCore::new());
    (DocumentStore::with_core(core.clone()), core)
}

/// Reads `path`, which holds `row`, for the sheet.
fn read(s: &mut DocumentStore, core: &FakeCore, path: &str, row: StemsInfoRow) {
    core.set_stems_info(path, row);
    s.begin_stems_import(path);
    s.run_reads();
}

/// The store with the sheet up on `row`.
fn showing(row: StemsInfoRow) -> (DocumentStore, Arc<FakeCore>) {
    let (mut s, core) = store();
    read(&mut s, &core, FOLDER, row);
    (s, core)
}

fn sheet(s: &DocumentStore) -> &StemsSheet {
    s.stems().expect("a sheet")
}

/// A new project's session, whose import runs `script`.
fn next_project(core: &FakeCore, script: JobScript) -> Arc<FakeSession> {
    let f = Arc::new(FakeSession::new(vec![seq(9, "New", true, 0)]));
    f.script_job(script);
    core.hand_out("new_project", f.clone());
    f
}

fn new_projects(core: &FakeCore) -> Vec<String> {
    let mut calls = core.calls();
    calls.retain(|c| c.starts_with("new_project"));
    calls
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

fn poll(s: &mut DocumentStore, id: DocId) {
    s.with_document(id, |d, _| d.poll_jobs());
}

// ---- the sheet ----

#[test]
fn the_sheet_starts_at_the_guess() {
    let (mut s, core) = store();
    core.set_stems_info(FOLDER, info());
    s.begin_stems_import(FOLDER);
    assert!(s.stems().is_none(), "the sheet waits for the read");
    assert!(core.calls().is_empty(), "not on this thread");
    s.run_reads();
    assert_eq!(core.calls(), [format!("stems_info({FOLDER})")]);
    assert_eq!(s.count(), 0, "no project is needed, or made");
    let a = sheet(&s);
    assert!(a.shown());
    assert_eq!((a.path(), a.info()), (FOLDER, &info()));
    assert_eq!(a.downbeat, 17);
    assert_eq!(a.bar_label(), "7.6 s");
    assert_eq!(
        a.tempo_label().as_deref(),
        Some("follows the song (132.8-134.9)")
    );
    assert!(a.info().tracks.iter().all(|t| a.ticked(&t.name)));
    assert!(a.left_out.is_empty() && a.tempo_text.is_empty());
    assert!(a.can_import());
    assert_eq!(
        a.request(),
        StemsImportRequestRow {
            path: FOLDER.into(),
            downbeat: Some(17),
            tempo: None,
            leave_out: vec![],
            expected: Some(info().tracks),
        }
    );
}

#[test]
fn one_tempo_is_shown_once() {
    let (s, _) = showing(StemsInfoRow {
        tempo_low: Some(119.98),
        tempo_high: Some(120.04),
        ..info()
    });
    assert_eq!(
        sheet(&s).tempo_label().as_deref(),
        Some("follows the song (120.0)")
    );
    let (s, _) = showing(without_tempo());
    assert_eq!(sheet(&s).tempo_label(), None);
    assert_eq!(sheet(&s).bar_label(), "0.0 s", "the start of the audio");
}

#[test]
fn a_track_says_what_it_has() {
    let said = |audio, midi| files_label(&track("Bass", audio, midi));
    assert_eq!(said(true, true), "audio + MIDI");
    assert_eq!((said(true, false), said(false, true)), ("audio", "MIDI"));
    assert_eq!(said(false, false), "");
}

#[test]
fn the_beat_buttons_stop_at_the_ends() {
    let (mut s, _) = showing(info());
    let mut after = |by: i32| {
        s.edit_stems(|a| a.move_downbeat(by));
        (sheet(&s).downbeat, sheet(&s).bar_label())
    };
    assert_eq!(after(-1), (16, "7.2 s".into()));
    assert_eq!(after(1), (17, "7.6 s".into()));
    assert_eq!(after(5), (19, "8.5 s".into()));
    assert_eq!(after(1), (19, "8.5 s".into()));
    assert_eq!(after(i32::MIN), (0, "0.0 s".into()));
    assert_eq!(after(-1), (0, "0.0 s".into()));
    assert_eq!(after(i32::MAX), (19, "8.5 s".into()));
    assert_eq!(sheet(&s).request().downbeat, Some(19));
    // With no beats there is nothing to move to.
    let (mut s, _) = showing(without_tempo());
    s.edit_stems(|a| a.move_downbeat(1));
    assert_eq!(sheet(&s).downbeat, 0);
}

#[test]
fn a_needed_tempo_holds_import_back() {
    let (mut s, core) = showing(without_tempo());
    assert!(sheet(&s).needs_tempo());
    for text in ["", " ", "4", "4.99", "abc", "1000", "NaN", "inf", "-120"] {
        s.edit_stems(|a| a.tempo_text = text.into());
        assert!(!sheet(&s).can_import(), "{text:?}");
        assert_eq!(s.start_stems_import(), None, "{text:?}");
    }
    assert!(sheet(&s).shown() && new_projects(&core).is_empty());
    for (text, bpm) in [("133.5", 133.5), (" 5 ", 5.0), ("999", 999.0)] {
        s.edit_stems(|a| a.tempo_text = text.into());
        assert!(sheet(&s).can_import(), "{text:?}");
        let r = sheet(&s).request();
        assert_eq!((r.tempo, r.downbeat), (Some(bpm), None), "{text:?}");
    }
    // The MIDI's own tempo is never replaced by a typed one.
    let (mut s, _) = showing(info());
    s.edit_stems(|a| a.tempo_text = "133.5".into());
    assert!(!sheet(&s).needs_tempo() && sheet(&s).can_import());
    assert_eq!(sheet(&s).request().tempo, None);
}

#[test]
fn a_problem_row_holds_import_back_until_it_is_unticked() {
    let mut row = info();
    row.tracks[2].problem = Some(PROBLEM.into());
    let (mut s, core) = showing(row.clone());
    assert!(!sheet(&s).can_import());
    assert_eq!(s.start_stems_import(), None);
    assert!(sheet(&s).shown() && new_projects(&core).is_empty());
    s.edit_stems(|a| a.tick("Bass", false));
    assert!(!sheet(&s).ticked("Bass") && sheet(&s).ticked("Drums"));
    assert!(sheet(&s).can_import());
    let r = sheet(&s).request();
    assert_eq!(r.leave_out, ["Bass"]);
    assert_eq!(r.expected, Some(row.tracks), "the unticked one too");
    // Nothing ticked is nothing to import.
    s.edit_stems(|a| {
        a.tick("Vocals", false);
        a.tick("Drums", false);
    });
    assert!(!sheet(&s).can_import());
    s.edit_stems(|a| a.tick("Drums", true));
    assert!(sheet(&s).can_import());
    assert_eq!(sheet(&s).request().leave_out, ["Vocals", "Bass"]);
}

// ---- the read ----

#[test]
fn only_the_newest_read_lands() {
    let (mut s, core) = store();
    let other = StemsInfoRow {
        song: "Other".into(),
        ..info()
    };
    core.set_stems_info("/x/a", info());
    core.set_stems_info("/x/b", other.clone());
    s.begin_stems_import("/x/a");
    s.begin_stems_import("/x/b");
    // The older read lands last, and is dropped.
    let landed: Vec<_> = s.take_reads().into_iter().map(|r| r.run()).collect();
    for l in landed.into_iter().rev() {
        s.land(l);
    }
    assert_eq!((sheet(&s).path(), sheet(&s).info()), ("/x/b", &other));
    // An older read's failure says nothing either.
    s.begin_stems_import("/x/missing");
    s.begin_stems_import("/x/a");
    s.run_reads();
    assert_eq!(sheet(&s).path(), "/x/a");
    assert!(s.alert().is_none());
}

#[test]
fn a_folder_that_cannot_be_read_is_an_alert() {
    let (mut s, _) = store();
    s.begin_stems_import("/x/missing");
    s.run_reads();
    assert!(s.stems().is_none());
    let a = s.take_alert().unwrap();
    assert_eq!(a.title, "Import Failed");
    assert_eq!(a.message, "/x/missing could not be read");
}

/// What the user chose, on the sheet of `s`.
fn choices(s: &DocumentStore) -> (u32, &str, Vec<&str>) {
    let a = sheet(s);
    let out = a.left_out.iter().map(String::as_str).collect();
    (a.downbeat, &a.tempo_text, out)
}

fn choose(a: &mut StemsSheet) {
    a.move_downbeat(-3);
    a.tempo_text = "133.5".into();
    a.tick("Bass", false);
}

/// The folder read again, after a failed import say, keeps what the user
/// chose when its tracks are the same.
#[test]
fn the_same_folder_read_again_keeps_the_choices() {
    let (mut s, core) = showing(info());
    s.edit_stems(choose);
    s.hide_stems();
    // A problem was put right and a warning is new: the same tracks.
    let mut mended = info();
    mended.tracks[2].problem = Some(PROBLEM.into());
    mended.warnings = vec![];
    read(&mut s, &core, FOLDER, mended.clone());
    assert!(sheet(&s).shown());
    assert_eq!(sheet(&s).info(), &mended, "what was read is new");
    assert_eq!(choices(&s), (14, "133.5", vec!["Bass"]));
    // A shorter song's beats are others: bar 1 is the new guess.
    let mut short = info();
    short.beat_seconds.truncate(10);
    short.downbeat = 1;
    read(&mut s, &core, FOLDER, short);
    assert_eq!(choices(&s), (1, "133.5", vec!["Bass"]));
}

/// A revised song exported into the same folder: a beat the user chose in
/// the old one says nothing about the new one.
#[test]
fn a_moved_downbeat_goes_when_the_beats_are_others() {
    let (mut s, core) = showing(info());
    s.edit_stems(|a| a.move_downbeat(1));
    assert_eq!(sheet(&s).downbeat, 18);
    s.hide_stems();
    let mut revised = info();
    revised.downbeat = 3;
    revised.beat_seconds = (0..20).map(|i| f64::from(i) * 0.448).collect();
    read(&mut s, &core, FOLDER, revised);
    assert_eq!(sheet(&s).downbeat, 3);
    assert_eq!(sheet(&s).request().downbeat, Some(3));
}

/// A downbeat the user didn't move is the new read's guess.
#[test]
fn an_unmoved_downbeat_is_guessed_again() {
    let (mut s, core) = showing(info());
    s.edit_stems(|a| a.tick("Bass", false));
    read(
        &mut s,
        &core,
        FOLDER,
        StemsInfoRow {
            downbeat: 5,
            ..info()
        },
    );
    assert_eq!(choices(&s), (5, "", vec!["Bass"]));
}

#[test]
fn other_tracks_or_another_folder_start_afresh() {
    let mut no_midi = info();
    no_midi.tracks[0].midi = false;
    let mut fewer = info();
    fewer.tracks.pop();
    let renamed = StemsInfoRow {
        song: "Other".into(),
        ..info()
    };
    for (path, row) in [
        (FOLDER, no_midi),
        (FOLDER, fewer),
        (FOLDER, renamed),
        ("/x/Copy", info()),
    ] {
        let (mut s, core) = showing(info());
        s.edit_stems(choose);
        read(&mut s, &core, path, row.clone());
        assert_eq!(choices(&s), (17, "", vec![]), "{path}, {row:?}");
    }
}

// ---- cancel and import ----

/// A store with a document open and its window in front.
fn with_a_document(core: &Arc<FakeCore>) -> (DocumentStore, DocId, Arc<FakeSession>) {
    let mut s = DocumentStore::with_core(core.clone());
    let id = s.new_demo().unwrap();
    s.focus_document(id, WindowToken(1));
    (s, id, core.last_made().unwrap())
}

#[test]
fn cancel_changes_nothing() {
    let core = Arc::new(FakeCore::new());
    let (mut s, id, f) = with_a_document(&core);
    let before = f.calls();
    read(&mut s, &core, FOLDER, info());
    s.edit_stems(choose);
    s.hide_stems();
    assert!(!sheet(&s).shown());
    assert_eq!(s.start_stems_import(), None, "there is no sheet to import");
    assert_eq!((s.count(), s.front()), (1, Some(id)));
    assert!(new_projects(&core).is_empty());
    assert_eq!(f.calls(), before, "no session call");
    // A read still running when the sheet goes doesn't bring it back.
    s.begin_stems_import(FOLDER);
    s.hide_stems();
    s.run_reads();
    assert!(!sheet(&s).shown() && s.alert().is_none());
}

#[test]
fn import_makes_a_project_at_the_stems_rate() {
    let (mut s, core) = showing(info());
    s.set_default_format(ProjectFormatRow {
        sample_rate: 96_000,
        depth: BitDepthRow::Int16,
    });
    let f = next_project(&core, JobScript::done().steps(&[0.5]));
    s.edit_stems(|a| {
        a.move_downbeat(1);
        a.tick("Bass", false);
    });
    let id = s.start_stems_import().expect("a new project");
    assert!(!sheet(&s).shown());
    assert_eq!(new_projects(&core), ["new_project(44100,Int16)"]);
    assert_eq!(
        imports(&f),
        [StemsImportRequestRow {
            path: FOLDER.into(),
            downbeat: Some(18),
            tempo: None,
            leave_out: vec!["Bass".into()],
            expected: Some(info().tracks),
        }]
    );
    let jobs = s.document(id).unwrap().jobs();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].kind, JobKindRow::ImportStems);
    // A second click imports nothing more.
    assert_eq!(s.start_stems_import(), None);
    assert_eq!((s.count(), new_projects(&core).len()), (1, 1));
}

/// The made project goes without a question and the open one stays in front,
/// untouched.
#[test]
fn a_cancelled_import_closes_the_made_project() {
    let core = Arc::new(FakeCore::new());
    let (mut s, open, f) = with_a_document(&core);
    read(&mut s, &core, FOLDER, info());
    let made = next_project(&core, JobScript::cancelled().steps(&[0.5]));
    let before = f.calls();
    let id = s.start_stems_import().unwrap();
    s.focus_document(id, WindowToken(2));
    let job = s.document(id).unwrap().jobs()[0].id;
    s.with_document(id, |d, _| d.cancel_job(job));
    assert_eq!(made.cancelled_jobs(), [job]);
    poll(&mut s, id);
    assert!(s.document(id).is_none());
    assert_eq!(s.take_closed(), [id], "its window closes");
    assert!(made.calls().contains(&"close".to_string()));
    assert!(s.alert().is_none(), "a cancel is no failure");
    assert_eq!((s.document_ids(), s.front()), (vec![open], Some(open)));
    assert_eq!(f.calls(), before);
    assert!(!sheet(&s).shown());
}

#[test]
fn a_failed_import_closes_it_and_alerts() {
    let core = Arc::new(FakeCore::new());
    let (mut s, open, f) = with_a_document(&core);
    let before = f.calls();
    read(&mut s, &core, FOLDER, info());
    let made = next_project(&core, JobScript::failed("It is damaged.").steps(&[0.5]));
    let id = s.start_stems_import().unwrap();
    s.focus_document(id, WindowToken(2));
    poll(&mut s, id);
    assert!(made.calls().contains(&"close".to_string()));
    assert_eq!(s.take_closed(), [id]);
    assert_eq!((s.document_ids(), s.front()), (vec![open], Some(open)));
    assert_eq!(f.calls(), before);
    let a = s.take_alert().unwrap();
    assert_eq!(
        (a.title.as_str(), a.message.as_str()),
        ("Import Failed", "It is damaged.")
    );
    assert!(s.alert().is_none(), "said once");

    // Refused before the job starts: the same.
    read(&mut s, &core, FOLDER, info());
    let made = next_project(&core, JobScript::done());
    let busy = VizError::Busy {
        message: BUSY.into(),
    };
    made.set_call_error("import_stems", Some(busy));
    assert_eq!(s.start_stems_import(), None);
    assert!(made.calls().contains(&"close".to_string()));
    assert_eq!((s.document_ids(), s.front()), (vec![open], Some(open)));
    let a = s.take_alert().unwrap();
    assert_eq!(
        (a.title.as_str(), a.message.as_str()),
        ("Import Failed", BUSY)
    );
}

#[test]
fn the_report_shows_on_the_new_project() {
    let (mut s, core) = showing(info());
    let report = ReportRow {
        summary: "Imported 5 tracks".into(),
        items: vec![],
    };
    let script = JobScript::done().steps(&[0.5]).report(report.clone());
    next_project(&core, script);
    let id = s.start_stems_import().unwrap();
    assert!(s.document(id).unwrap().last_report().is_none());
    poll(&mut s, id);
    let d = s.document(id).expect("the project stays");
    assert_eq!(d.last_report(), Some(&report));
    assert!(d.report_shown() && d.jobs().is_empty());
    assert!(s.alert().is_none() && s.take_closed().is_empty());
}

// ---- the control channel's, and the panel ----

#[test]
fn the_channels_import_makes_a_project_too() {
    let (mut s, core) = store();
    let req = StemsImportRequestRow {
        path: FOLDER.into(),
        downbeat: None,
        tempo: None,
        leave_out: vec![],
        expected: None,
    };
    let f = next_project(&core, JobScript::done().steps(&[0.5]));
    let (id, job) = s
        .import_stems_into_new_project(req.clone(), 88_200)
        .unwrap();
    assert!(s.made_project(id));
    assert_eq!(new_projects(&core), ["new_project(88200,Int24)"]);
    assert_eq!(imports(&f), std::slice::from_ref(&req));
    assert_eq!(f.jobs_started()[0].id, job);
    s.job_ended(id, true, |s, d| s.close(d));
    assert_eq!(s.count(), 0, "a failed job takes it");
    // Refused to start: nothing stays.
    let f = next_project(&core, JobScript::done());
    let busy = VizError::Busy {
        message: BUSY.into(),
    };
    f.set_call_error("import_stems", Some(busy));
    let e = s.import_stems_into_new_project(req, 88_200).unwrap_err();
    assert_eq!((e.code, e.message.as_str()), (ErrorCode::Busy, BUSY));
    assert_eq!(s.count(), 0);
}

#[test]
fn the_job_starts_on_a_session() {
    let f = FakeSession::new(vec![]);
    let req = StemsImportRequestRow {
        path: FOLDER.into(),
        downbeat: Some(2),
        tempo: None,
        leave_out: vec![],
        expected: None,
    };
    let job = FileJob::ImportStems(req.clone());
    assert_eq!(job.kind(), JobKindRow::ImportStems);
    assert_eq!(job.refusal_title(), "Import Failed");
    job.start(&f).unwrap();
    assert_eq!(imports(&f), [req]);
    assert_eq!(f.calls(), [format!("import_stems({FOLDER})")]);
}

#[test]
fn the_folder_panel() {
    let p = STEMS_FOLDER;
    assert_eq!(
        (p.row, p.kind, p.prompt),
        ("21", PanelKind::Folder, "Import")
    );
    assert_eq!(p.message, Some("Choose a folder of stems."));
    assert!(!p.can_create_folders && !p.multiple);
    assert!(panels::ALL.iter().all(|other| other.row != p.row));
}

/// The real core is asked, on a folder that isn't there.
#[test]
fn the_live_core_reads_folders() {
    let e = vizdaw_app::LiveCore
        // An absolute path on this system (`/nowhere` is not on Windows).
        .stems_info(if cfg!(windows) {
            "C:/nowhere/missing"
        } else {
            "/nowhere/missing"
        })
        .unwrap_err();
    let message = vizdaw_app::alerts::error_message(&e);
    assert_eq!(message, "missing is not a folder");
}
