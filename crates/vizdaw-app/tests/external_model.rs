//! One document's external edits (slice 10g Task 3): Swift
//! `T/ExternalEditModelTests.swift`, ported by name with every assertion,
//! through the document's own model and tick (`external_*`, `idle`), plus
//! the second-document check of Review Focus 3. Swift's watch event
//! becomes a stamp change seen by a tick past `STAT_EVERY` (Ruling 5).

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use vizdaw_app::banners::ProjectBanner;
use vizdaw_app::external::ExternalTools;
use vizdaw_app::external::model::{
    ExternalOutcome, FAILED_TITLE, GONE_MESSAGE, IMPORTING_MESSAGE, NO_EDIT_MESSAGE,
    OPEN_FAILED_TITLE, WAITING_MESSAGE,
};
use vizdaw_app::external::opener::FakeOpener;
use vizdaw_app::external::watcher::{Clock, FakeClock, FakeProbe, FileStamp, STAT_EVERY};
use vizdaw_app::testing::{FakeSession, editor_fake};
use vizdaw_app::{DocumentModel, DocumentStore};
use vizdaw_ffi::{ExternalEditRow, ExternalEditStateRow, JobKindRow, JobStateRow, VizError};

const PATH: &str = "/tmp/p.vizdaw/Media/Edits/Kick edit 1.wav";
const BUSY: &str = "Wait for the media job to finish.";

struct Rig {
    f: Arc<FakeSession>,
    m: DocumentModel,
    clock: Rc<FakeClock>,
    probe: Rc<FakeProbe>,
    opener: Rc<FakeOpener>,
}

fn tools(clock: &Rc<FakeClock>, probe: &Rc<FakeProbe>, opener: &Rc<FakeOpener>) -> ExternalTools {
    ExternalTools {
        opener: opener.clone(),
        probe: probe.clone(),
        clock: clock.clone(),
    }
}

/// Swift `model()`: the editor fake, imports running until told.
fn model() -> Rig {
    let f = Arc::new(editor_fake());
    let mut m = DocumentModel::new(f.clone()).unwrap();
    let clock = Rc::new(FakeClock::new());
    let probe = Rc::new(FakeProbe::default());
    let opener = Rc::new(FakeOpener::default());
    m.set_external_tools(tools(&clock, &probe, &opener));
    let r = Rig {
        f,
        m,
        clock,
        probe,
        opener,
    };
    r.set(PATH, 1000);
    r
}

impl Rig {
    fn stamp(&self, size: u64) -> FileStamp {
        // The fake clock's offset as the stamp's time: saves differ.
        let since = self.clock.now() - self.clock.start();
        FileStamp {
            size,
            modified: UNIX_EPOCH + Duration::from_secs(1_000) + since,
        }
    }

    fn set(&self, path: &str, size: u64) {
        self.probe.set(Path::new(path), self.stamp(size));
    }

    fn advance(&self, s: f64) {
        self.clock.advance(Duration::from_secs_f64(s));
    }

    /// The editor saves: a new stamp, which the next tick past
    /// `STAT_EVERY` sees (Swift's watch event).
    fn save(&mut self, size: u64) {
        self.set(PATH, size);
        self.clock.advance(STAT_EVERY);
        self.m.idle();
    }

    fn open(&mut self, region: u64) -> Result<String, VizError> {
        self.m.external_open(region, None)
    }

    fn applies(&self) -> Vec<(u64, String)> {
        self.f.applied_external()
    }
}

/// The `open_external` calls the session took (Swift `externalOpened`).
fn opened(f: &FakeSession) -> Vec<String> {
    f.calls()
        .into_iter()
        .filter(|c| c.starts_with("open_external("))
        .collect()
}

#[test]
fn open_writes_opens_and_watches() {
    let mut r = model();
    let app = PathBuf::from("/Applications/Editor.app");
    assert_eq!(r.m.external_open(7, Some(&app)), Ok(PATH.to_owned()));
    assert_eq!(opened(&r.f), vec!["open_external(7)"]);
    assert_eq!(
        r.opener.opened(),
        vec![(PathBuf::from(PATH), Some(app.clone()))]
    );
    assert_eq!(r.m.external_watched(), vec![7]);
    r.advance(5.);
    r.m.idle();
    assert!(r.applies().is_empty(), "nothing changed yet");
}

#[test]
fn a_stable_change_starts_one_import() {
    let mut r = model();
    r.open(7).unwrap();
    r.advance(0.1);
    r.save(2000);
    r.advance(0.5);
    r.m.idle();
    assert!(r.applies().is_empty(), "not stable for a second yet");
    r.advance(0.6);
    r.m.idle();
    assert_eq!(r.applies(), vec![(7, PATH.to_owned())]);
    assert_eq!(r.m.external_importing(), vec![7]);
    assert!(
        r.m.banners().contains(&ProjectBanner::Job {
            id: 5001,
            kind: JobKindRow::ExternalEdit,
            progress: 0.4,
            text: "Importing the external edit…".into(),
        }),
        "the job's banner"
    );
    r.advance(2.);
    r.m.idle();
    r.m.idle();
    assert_eq!(r.applies().len(), 1, "one import while it runs");
    r.f.set_job_state(5001, JobStateRow::Done);
    r.m.idle();
    r.advance(2.);
    r.m.idle();
    assert_eq!(r.applies().len(), 1, "one change is applied once");
    assert!(r.m.external_importing().is_empty() && r.m.alert.is_none());
}

#[test]
fn a_save_during_an_import_is_applied_after_it() {
    let mut r = model();
    r.open(7).unwrap();
    r.save(2000);
    r.advance(1.);
    r.m.idle();
    assert_eq!(r.applies().len(), 1);
    r.advance(0.2);
    r.save(3000);
    r.advance(1.5);
    r.m.idle();
    assert_eq!(r.applies().len(), 1, "deferred while the import runs");
    r.f.set_job_state(5001, JobStateRow::Done);
    r.m.idle();
    assert_eq!(
        r.applies().len(),
        2,
        "then picked up: stable for over a second"
    );
    r.f.set_job_state(5002, JobStateRow::Done);
    r.advance(3.);
    r.m.idle();
    assert_eq!(r.applies().len(), 2);
}

#[test]
fn reload_re_checks() {
    let mut r = model();
    r.open(7).unwrap();
    assert_eq!(r.m.external_reload(7, true), ExternalOutcome::Unchanged);
    r.set(PATH, 2000); // changed, no tick, no wait
    assert_eq!(
        r.m.external_reload(7, true),
        ExternalOutcome::Importing(5001)
    );
    assert_eq!(r.applies().len(), 1);
    assert_eq!(
        r.m.external_reload(7, true),
        ExternalOutcome::Busy(IMPORTING_MESSAGE.into())
    );
    r.f.set_job_state(5001, JobStateRow::Done);
    assert_eq!(
        r.m.external_reload(7, true),
        ExternalOutcome::Unchanged,
        "the import's stamp is applied"
    );
}

#[test]
fn reload_right_after_open_is_unchanged() {
    let mut r = model();
    r.open(7).unwrap();
    r.m.idle(); // the editor touched the file, nothing changed
    r.advance(3.);
    r.m.idle();
    assert_eq!(r.m.external_reload(7, true), ExternalOutcome::Unchanged);
    assert!(
        r.applies().is_empty(),
        "the copy Open wrote is not imported back"
    );
}

#[test]
fn reload_after_reopen_says_the_copy_is_gone() {
    let mut r = model();
    r.f.set_external_state(7, ExternalEditStateRow::Gone);
    assert_eq!(
        r.m.external_reload(7, true),
        ExternalOutcome::Failed(GONE_MESSAGE.into())
    );
    r.f.set_external_state(7, ExternalEditStateRow::NoEdit);
    assert_eq!(
        r.m.external_reload(7, true),
        ExternalOutcome::Unavailable(NO_EDIT_MESSAGE.into())
    );
    r.f.set_external_state(
        7,
        ExternalEditStateRow::Copy {
            row: ExternalEditRow {
                event: 7,
                path: PATH.into(),
                from: 1,
            },
        },
    );
    r.probe.remove(Path::new(PATH));
    assert_eq!(
        r.m.external_reload(7, true),
        ExternalOutcome::Failed(GONE_MESSAGE.into()),
        "the file is not on disk"
    );
    assert!(r.applies().is_empty() && opened(&r.f).is_empty());
}

#[test]
fn closing_stops_every_watch() {
    let mut r = model();
    let other = "/tmp/p.vizdaw/Media/Edits/Snare edit 1.wav";
    r.open(7).unwrap();
    r.f.set_external_copy(8, other);
    r.set(other, 500);
    r.open(8).unwrap();
    assert_eq!(r.m.external_watched(), vec![7, 8]);
    r.m.external_stop_all();
    assert!(r.m.external_watched().is_empty());
    r.save(2000);
    r.advance(2.);
    r.m.idle();
    assert!(r.applies().is_empty());
    // Through the store: a document's close stops its watches, and no
    // import starts for it after.
    let f = Arc::new(editor_fake());
    let made = f.clone();
    let mut store = DocumentStore::new(
        Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
        Box::new(move || Ok(made.clone())),
        Box::new(|_| Ok(Arc::new(editor_fake()))),
    );
    let id = store.new_demo().unwrap();
    let doc = store.document_mut(id).unwrap();
    doc.set_external_tools(tools(&r.clock, &r.probe, &r.opener));
    doc.external_open(5, None).unwrap();
    assert_eq!(doc.external_watched(), vec![5]);
    let reads = r.probe.reads();
    store.close(id);
    assert!(store.document(id).is_none());
    r.set(PATH, 4000);
    r.advance(2.);
    store.idle_every_document();
    r.advance(2.);
    store.idle_every_document();
    assert_eq!(
        r.probe.reads(),
        reads,
        "nothing polls a closed document's copy"
    );
    assert!(f.applied_external().is_empty());
}

#[test]
fn open_failures_are_reported() {
    let mut r = model();
    r.f.set_call_error(
        "open_external",
        Some(VizError::Model {
            message: "Event 9 is not an audio region; select one audio region.".into(),
        }),
    );
    assert!(r.open(9).is_err());
    r.f.set_call_error("open_external", None);
    r.opener.set_error(Some(VizError::Io {
        message: "/Applications/Nope.app is not an application.".into(),
    }));
    assert!(r.open(7).is_err());
    assert!(
        r.m.external_watched().is_empty() && r.opener.opened().is_empty(),
        "nothing is watched or opened"
    );
    assert_eq!(
        r.m.external_reload(7, true),
        ExternalOutcome::Unchanged,
        "a failed launch's copy is not imported back (fold check M6)"
    );
    assert!(r.applies().is_empty());
    r.opener.set_error(None);
    r.opener
        .set_late_failure(Some("The application could not open the file."));
    r.open(7).unwrap();
    // The late failure arrives at the document's tick.
    r.m.idle();
    let alert = r.m.alert.clone().expect("the late failure's alert");
    assert_eq!(alert.title, OPEN_FAILED_TITLE);
    assert_eq!(alert.message, "The application could not open the file.");
    assert_eq!(
        r.m.external_watched(),
        vec![7],
        "the watch stays: the copy can be opened by hand"
    );
}

#[test]
fn a_cancelled_import_stays_armed() {
    let mut r = model();
    r.open(7).unwrap();
    r.save(2000);
    r.advance(1.);
    r.m.idle();
    r.f.set_job_state(5001, JobStateRow::Cancelled);
    r.m.idle();
    r.advance(3.);
    r.m.idle();
    assert_eq!(
        r.applies().len(),
        1,
        "the cancelled change is not retried by itself"
    );
    assert!(r.m.external_watched() == vec![7] && r.m.alert.is_none());
    r.advance(0.1);
    r.save(3000);
    r.advance(1.);
    r.m.idle();
    assert_eq!(r.applies().len(), 2, "the next save imports");
    r.f.set_job_state(5002, JobStateRow::Cancelled);
    r.m.idle();
    assert_eq!(
        r.m.external_reload(7, true),
        ExternalOutcome::Importing(5003),
        "Reload retries it"
    );
}

#[test]
fn a_deleted_region_stops_its_watch() {
    let mut r = model();
    r.open(7).unwrap();
    r.save(2000);
    r.advance(1.);
    r.m.idle();
    r.f.set_job_state(5001, JobStateRow::Failed);
    r.f.set_job_message(
        5001,
        Some("The region was deleted; the edit was not applied."),
    );
    r.f.set_external_state(7, ExternalEditStateRow::NoEdit); // the core forgot the copy
    r.m.idle();
    let alert = r.m.alert.clone().expect("the job's alert");
    assert_eq!(alert.title, "External Edit Failed");
    assert_eq!(
        alert.message,
        "The region was deleted; the edit was not applied."
    );
    assert!(r.m.external_watched().is_empty());
    r.m.alert = None;
    r.save(3000);
    r.advance(2.);
    r.m.idle();
    assert!(
        r.applies().len() == 1 && r.m.alert.is_none(),
        "later saves raise nothing"
    );
}

#[test]
fn a_busy_import_is_retried() {
    let mut r = model();
    r.open(7).unwrap();
    r.f.set_apply_external_error(Some(VizError::Busy {
        message: BUSY.into(),
    }));
    r.save(2000);
    r.advance(1.);
    r.m.idle();
    assert!(
        r.applies().is_empty() && r.m.alert.is_none(),
        "a busy core is no failure"
    );
    assert_eq!(r.m.status(), Some(WAITING_MESSAGE), "the wait is said once");
    r.f.set_apply_external_error(None);
    r.m.idle();
    assert_eq!(r.applies().len(), 1, "retried at the next tick");
    r.f.set_apply_external_error(Some(VizError::Model {
        message: "This region has no external edit; use Open in External Editor.".into(),
    }));
    r.f.set_job_state(5001, JobStateRow::Done);
    r.m.idle();
    r.save(3000);
    r.advance(1.);
    r.m.idle();
    assert_eq!(
        r.m.alert.as_ref().map(|a| a.title.as_str()),
        Some("External Edit Failed"),
        "another refusal is an alert"
    );
    assert_eq!(FAILED_TITLE, "External Edit Failed");
    r.m.alert = None;
    r.m.idle();
    assert!(r.m.alert.is_none(), "once");
}

/// Review I1: a menu Reload the core refuses Busy waits for the job and
/// then imports, though no change was seen and the second never ran.
#[test]
fn a_busy_reload_is_retried() {
    let mut r = model();
    r.open(7).unwrap();
    r.set(PATH, 2000); // changed, no tick
    r.f.set_apply_external_error(Some(VizError::Busy {
        message: BUSY.into(),
    }));
    assert_eq!(
        r.m.external_reload(7, true),
        ExternalOutcome::Busy(BUSY.into())
    );
    assert_eq!(r.m.status(), Some(WAITING_MESSAGE));
    r.m.set_status(None);
    r.m.idle();
    assert!(
        r.applies().is_empty() && r.m.alert.is_none(),
        "still busy: still waiting"
    );
    assert_eq!(r.m.status(), None, "the wait is said once");
    r.f.set_apply_external_error(None);
    r.advance(2.);
    r.m.idle();
    r.m.idle();
    assert_eq!(r.applies().len(), 1, "the wait the status line promised");
    r.f.set_job_state(5001, JobStateRow::Done);
    r.advance(2.);
    r.m.idle();
    assert!(r.applies().len() == 1 && r.m.external_importing().is_empty());
    assert_eq!(r.m.external_reload(7, true), ExternalOutcome::Unchanged);
}

/// Review I1: a cancelled change is retried by a Reload that first meets
/// a busy core (the skip does not stop the retry).
#[test]
fn a_busy_reload_retries_a_skipped_change() {
    let mut r = model();
    r.open(7).unwrap();
    r.save(2000);
    r.advance(1.);
    r.m.idle();
    r.f.set_job_state(5001, JobStateRow::Cancelled);
    r.m.idle();
    r.f.set_apply_external_error(Some(VizError::Busy {
        message: BUSY.into(),
    }));
    assert_eq!(
        r.m.external_reload(7, true),
        ExternalOutcome::Busy(BUSY.into())
    );
    r.f.set_apply_external_error(None);
    r.m.idle();
    assert_eq!(r.applies().len(), 2, "Reload's retry ignores the skip");
}

/// The channel's Reload (no announce) answers Busy itself: no retry.
#[test]
fn a_busy_channel_reload_is_not_retried() {
    let mut r = model();
    r.open(7).unwrap();
    r.set(PATH, 2000);
    r.f.set_apply_external_error(Some(VizError::Busy {
        message: BUSY.into(),
    }));
    assert_eq!(
        r.m.external_reload(7, false),
        ExternalOutcome::Busy(BUSY.into())
    );
    assert_eq!(r.m.status(), None);
    r.f.set_apply_external_error(None);
    r.advance(2.);
    r.m.idle();
    assert!(r.applies().is_empty(), "the caller retries");
}

/// Review M2 (fold check M7).
#[test]
fn an_untitled_save_as_stops_the_trashed_copies_watches() {
    let mut r = model();
    assert!(r.m.needs_save_as());
    r.open(7).unwrap();
    assert_eq!(r.m.external_watched(), vec![7]);
    // Save As trashes the scratch package's copies: the core says gone.
    r.f.set_external_state(7, ExternalEditStateRow::Gone);
    r.m.save_as(Path::new("/tmp/q.vizdaw")).unwrap();
    assert!(!r.m.needs_save_as());
    assert!(
        r.m.external_watched().is_empty(),
        "the trashed copy is not watched"
    );
    r.save(2000);
    r.advance(2.);
    r.m.idle();
    assert!(
        r.applies().is_empty() && r.m.alert.is_none(),
        "a later save raises nothing"
    );
}

#[test]
fn a_titled_save_as_keeps_watching() {
    let mut r = model();
    r.f.set_path(Some("/tmp/p.vizdaw"));
    r.open(7).unwrap();
    r.m.save_as(Path::new("/tmp/q.vizdaw")).unwrap();
    assert_eq!(
        r.m.external_watched(),
        vec![7],
        "the copy stays in the old package (pre-flight I1)"
    );
    r.save(2000);
    r.advance(1.);
    r.m.idle();
    assert_eq!(r.applies().len(), 1, "and still applies");
}

#[test]
fn an_untitled_save_as_keeps_a_copy_left_behind() {
    let mut r = model();
    r.open(7).unwrap();
    // The Trash refused it: the copy is still a copy.
    r.m.save_as(Path::new("/tmp/q.vizdaw")).unwrap();
    assert_eq!(r.m.external_watched(), vec![7]);
}

/// Review M1: a settled copy is not read each tick (Ruling 5: at most
/// every `STAT_EVERY`).
#[test]
fn a_settled_unchanged_copy_is_not_read_each_tick() {
    let mut r = model();
    r.open(7).unwrap();
    r.m.idle(); // the editor opened it; nothing changed
    r.advance(2.);
    r.m.idle();
    let reads = r.probe.reads();
    r.m.idle();
    r.m.idle();
    assert_eq!(r.probe.reads(), reads, "no time passed, no read");
    r.save(2000);
    r.advance(1.);
    r.m.idle();
    assert!(r.probe.reads() > reads, "the next save is read again");
}

/// Review M3: an import of the old copy ending after Open wrote a new one
/// does not mark the new copy applied.
#[test]
fn reopening_during_an_import_keeps_the_new_copys_stamp() {
    let mut r = model();
    r.open(7).unwrap();
    r.save(2000);
    r.advance(1.);
    r.m.idle();
    assert_eq!(r.m.external_importing(), vec![7]);
    let second = "/tmp/p.vizdaw/Media/Edits/Kick edit 2.wav";
    r.f.set_external_copy(7, second);
    r.set(second, 500);
    r.open(7).unwrap();
    r.f.set_job_state(5001, JobStateRow::Done);
    r.m.idle();
    assert_eq!(
        r.m.external_reload(7, true),
        ExternalOutcome::Unchanged,
        "the new copy is as Open wrote it"
    );
    assert_eq!(r.applies().len(), 1);
}

/// Review Focus 3: each watch belongs to one document.
#[test]
fn a_watch_never_crosses_documents() {
    let mut a = model();
    let b_fake = Arc::new(editor_fake());
    let mut b = DocumentModel::new(b_fake.clone()).unwrap();
    // The same clock and probe, as the app's live tools are shared.
    let b_opener = Rc::new(FakeOpener::default());
    b.set_external_tools(tools(&a.clock, &a.probe, &b_opener));
    let b_copy = "/tmp/b.vizdaw/Media/Edits/Snare edit 1.wav";
    b_fake.set_external_copy(9, b_copy);
    a.set(b_copy, 700);
    a.open(7).unwrap();
    b.external_open(9, None).unwrap();
    assert_eq!(a.m.external_watched(), vec![7]);
    assert_eq!(b.external_watched(), vec![9]);
    a.save(2000);
    b.idle();
    a.advance(1.);
    a.m.idle();
    b.idle();
    assert_eq!(a.applies(), vec![(7, PATH.to_owned())], "one import on A");
    assert!(b_fake.applied_external().is_empty(), "none on B");
    assert_eq!(a.opener.opened().len(), 1);
    assert_eq!(b_opener.opened(), vec![(PathBuf::from(b_copy), None)]);
    a.m.external_stop_all();
    assert!(a.m.external_watched().is_empty());
    assert_eq!(b.external_watched(), vec![9], "B's copy stays watched");
    a.set(b_copy, 900);
    a.advance(0.3);
    b.idle();
    a.advance(1.);
    b.idle();
    assert_eq!(
        b_fake.applied_external(),
        vec![(9, b_copy.to_owned())],
        "and B's save imports on B"
    );
    assert_eq!(a.applies().len(), 1);
}
