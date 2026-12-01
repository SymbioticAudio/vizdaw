//! Normalize off the UI thread (slice 10g Task 2, Ruling 2): the request
//! runs through the store's read path; while it runs the document's
//! edits, drags, undo, redo and a second Normalize are refused; it lands
//! by reading the session's snapshot then.

use std::sync::Arc;
use std::time::Duration;

use core_control::registry::ArgValue;
use core_control::{ControlError, ErrorCode};
use vizdaw_app::audio_editor::AudioBox;
use vizdaw_app::normalize::{NORMALIZE_RUNNING, NORMALIZING};
use vizdaw_app::region_commands;
use vizdaw_app::testing::{FakeSession, audio_fake, crossfade_fake};
use vizdaw_app::{DocId, DocumentModel, DocumentStore};
use vizdaw_ffi::VizError;
use vizdaw_ffi::edit::{AudioEdit, EditCommand, LaneRef};
use vizdaw_ffi::events::{EventKindRow, EventRow};
use vizdaw_ffi::selection::SelectionRow;

fn model(f: FakeSession) -> (Arc<FakeSession>, DocumentModel) {
    let f = Arc::new(f);
    let m = DocumentModel::new(f.clone()).unwrap();
    (f, m)
}

fn select(m: &mut DocumentModel, events: &[u64]) {
    m.set_selection(SelectionRow {
        time_range: None,
        lanes: vec![],
        events: events.to_vec(),
    });
}

fn gain(event: u64, db: f32) -> EditCommand {
    EditCommand::Audio {
        edit: AudioEdit::SetGain { event, gain_db: db },
    }
}

/// Runs the waiting request on this thread and lands it.
fn run_and_land(m: &mut DocumentModel) -> bool {
    let req = m.take_normalize_read().expect("a request waits");
    m.land_normalize(req.run())
}

/// A store whose demo is `a` and whose new document is `b`.
fn store_of(a: &Arc<FakeSession>, b: &Arc<FakeSession>) -> DocumentStore {
    let (a, b) = (a.clone(), b.clone());
    DocumentStore::new(
        Box::new(move || Ok(b.clone())),
        Box::new(move || Ok(a.clone())),
        Box::new(|_| Ok(Arc::new(audio_fake()))),
    )
}

fn store_select(store: &mut DocumentStore, id: DocId, events: &[u64]) {
    select(store.document_mut(id).unwrap(), events);
}

#[test]
fn normalize_runs_off_the_calling_thread() {
    let f = Arc::new(audio_fake());
    let other = Arc::new(audio_fake());
    let mut store = store_of(&f, &other);
    let id = store.new_demo().unwrap();
    store_select(&mut store, id, &[71]);
    let hold = f.hold_normalize();
    assert_eq!(
        store.document_mut(id).unwrap().normalize_events(&[71], -1.),
        Ok(())
    );
    assert!(
        f.normalizations().is_empty(),
        "nothing measured in the call"
    );
    store.start_normalize(id);
    assert!(
        f.normalizations().is_empty(),
        "nothing measured in the start"
    );
    let read = store.take_reads().pop().expect("a read to run");
    let running = std::thread::spawn(move || read.run());
    assert!(hold.wait_started(Duration::from_secs(5)));
    assert!(store.document(id).unwrap().normalizing());
    hold.release();
    assert!(store.land(running.join().unwrap()));
    assert!(!store.document(id).unwrap().normalizing());
    assert_eq!(f.normalizations(), vec![(vec![71], -1.0)]);
    let me = std::thread::current().id();
    let threads = f.normalize_threads();
    assert_eq!(threads.len(), 1);
    assert!(
        threads.iter().all(|t| *t != me),
        "measured off the UI thread"
    );
}

#[test]
fn a_running_normalize_holds_other_edits_off() {
    let (f, mut m) = model(audio_fake());
    select(&mut m, &[71]);
    f.set_undo_label(Some("Gain"));
    m.apply(f.snap());
    assert_eq!(m.normalize_events(&[71], -1.), Ok(()));
    assert_eq!(m.status(), Some(NORMALIZING));
    assert!(m.normalizing());
    assert!(!region_commands::enabled("region.fade_in_to_cursor", &m));

    assert!(!m.edit(gain(71, 3.)));
    assert_eq!(m.status(), Some(NORMALIZE_RUNNING));
    assert!(f.edits().is_empty());

    assert!(!m.begin_gesture("Region Gain", vec![(3, 30)]));
    assert!(!f.calls().iter().any(|c| c.starts_with("begin_edit")));

    m.undo();
    m.redo();
    assert!(!f.calls().iter().any(|c| c == "undo" || c == "redo"));

    assert_eq!(
        m.normalize_events(&[71], -1.),
        Err(NORMALIZE_RUNNING.to_owned())
    );
    assert!(f.normalizations().is_empty());

    // The landing frees the document.
    assert!(run_and_land(&mut m));
    assert!(!m.normalizing());
    assert_eq!(f.normalizations(), vec![(vec![71], -1.0)]);
    assert!(region_commands::enabled("region.fade_in_to_cursor", &m));
    assert!(m.edit(gain(71, 3.)));
}

/// The channel's Crossfade arm edits through the session itself: it is
/// refused too, before any edit.
#[test]
fn a_running_normalize_holds_the_channel_crossfade_off() {
    let (f, mut m) = model(crossfade_fake());
    m.set_selection(SelectionRow {
        time_range: None,
        lanes: vec![LaneRef { seq: 3, lane: 30 }],
        events: vec![10, 11],
    });
    assert_eq!(m.normalize_events(&[10], -1.), Ok(()));
    let args: Vec<(String, ArgValue)> = vec![];
    for id in ["region.crossfade", "region.remove_crossfade"] {
        assert_eq!(
            region_commands::run(id, &args, &mut m).map(|_| ()),
            Err(ControlError::new(ErrorCode::Busy, NORMALIZE_RUNNING)),
            "{id}"
        );
    }
    let shape: Vec<(String, ArgValue)> = vec![
        ("fade".into(), ArgValue::Text("out".into())),
        ("shape".into(), ArgValue::Text("s_curve".into())),
        ("seq".into(), ArgValue::Int(3)),
        ("lane".into(), ArgValue::Int(30)),
        ("event".into(), ArgValue::Int(10)),
    ];
    assert_eq!(
        region_commands::run("region.set_fade_shape", &shape, &mut m).map(|_| ()),
        Err(ControlError::new(ErrorCode::Busy, NORMALIZE_RUNNING))
    );
    assert!(f.edits().is_empty());
    assert!(run_and_land(&mut m));
    let r = region_commands::run("region.crossfade", &args, &mut m);
    assert!(r.is_ok(), "{:?}", r.err());
    assert_eq!(f.edits().len(), 1);
}

#[test]
fn the_landing_reads_a_fresh_snapshot() {
    let (f, mut m) = model(audio_fake());
    select(&mut m, &[71]);
    let before = m.snapshot().version;
    assert_eq!(m.normalize_events(&[71], -1.), Ok(()));
    let reply = m.take_normalize_read().unwrap().run();
    // What the core holds when the reply lands, after the measure.
    let mut rows: Vec<EventRow> = m.lane_events(3, 30).to_vec();
    let r71 = rows.iter_mut().find(|r| r.id == 71).unwrap();
    assert_eq!(r71.kind, EventKindRow::AudioRegion);
    r71.gain_db = 11.04;
    f.set_events(3, 30, rows);
    f.set_undo_label(Some("Normalize"));
    f.log_snapshots(true);
    assert!(m.land_normalize(reply));
    let version = f.snap().version;
    assert!(version > before, "the version moved");
    assert_eq!(m.snapshot().version, version);
    assert_eq!(m.snapshot().undo_label.as_deref(), Some("Normalize"));
    let shown = m.lane_events(3, 30);
    assert_eq!(shown.iter().find(|r| r.id == 71).unwrap().gain_db, 11.04);
    let calls = f.calls();
    let measured = calls.iter().position(|c| c == "normalize_regions").unwrap();
    let read = calls.iter().rposition(|c| c == "snapshot").unwrap();
    assert!(read > measured, "the snapshot is read after the measure");
    assert_eq!(m.status(), None, "Normalizing… is cleared");
}

#[test]
fn a_failed_normalize_releases_the_lock() {
    let (f, mut m) = model(audio_fake());
    select(&mut m, &[71]);
    let message = "The waveform of tone is still being built; try again in a moment.";
    f.set_normalize_error(Some(VizError::Busy {
        message: message.into(),
    }));
    assert_eq!(m.normalize_events(&[71], -1.), Ok(()));
    assert!(run_and_land(&mut m));
    assert_eq!(m.status(), Some(message));
    assert!(m.alert.is_none());
    assert!(!m.normalizing());
    assert!(m.edit(gain(71, 3.)));

    // Another error is reported, and the lock goes too.
    f.set_normalize_error(Some(VizError::Model {
        message: "no audio".into(),
    }));
    assert_eq!(m.normalize_events(&[71], -1.), Ok(()));
    assert!(run_and_land(&mut m));
    assert_eq!(m.status(), Some("no audio"));
    assert!(!m.normalizing());
}

#[test]
fn a_reply_for_another_generation_is_dropped() {
    let (_f, mut m) = model(audio_fake());
    select(&mut m, &[71]);
    assert_eq!(m.normalize_events(&[71], -1.), Ok(()));
    let first = m.take_normalize_read().unwrap().run();
    assert!(m.land_normalize(first.clone()));
    assert!(!m.land_normalize(first), "landed twice");
}

#[test]
fn a_reply_for_a_closed_document_is_dropped() {
    let f = Arc::new(audio_fake());
    let other = Arc::new(audio_fake());
    let mut store = store_of(&f, &other);
    let id = store.new_demo().unwrap();
    let second = store.new_empty().unwrap();
    store_select(&mut store, id, &[71]);
    store_select(&mut store, second, &[72]);
    let hold = f.hold_normalize();
    assert_eq!(
        store.document_mut(id).unwrap().normalize_events(&[71], -1.),
        Ok(())
    );
    store.start_normalize(id);
    let read = store.take_reads().pop().expect("a read to run");
    let running = std::thread::spawn(move || read.run());
    assert!(hold.wait_started(Duration::from_secs(5)));
    let seen = |s: &DocumentStore| {
        let d = s.document(second).unwrap();
        (
            d.snapshot().version,
            d.status().map(str::to_owned),
            d.selection().clone(),
        )
    };
    let before = seen(&store);
    store.close(id);
    hold.release();
    store.land(running.join().unwrap());
    assert!(!store.reading());
    assert_eq!(seen(&store), before);
    assert!(!store.document(second).unwrap().normalizing());
}

#[test]
fn the_audio_editor_normalize_runs_in_the_background() {
    let (f, mut m) = model(audio_fake());
    select(&mut m, &[71]);
    assert!(m.audio_editor_type(AudioBox::Peak, "-2"));
    assert_eq!(m.audio_normalize(), Ok(()));
    assert!(f.normalizations().is_empty());
    let req = m.take_normalize_read().expect("queued");
    assert_eq!(req.events(), &[71]);
    assert_eq!(req.peak_db(), -2.0);
    assert!(f.normalizations().is_empty());
    assert!(m.land_normalize(req.run()));
    assert_eq!(f.normalizations(), vec![(vec![71], -2.0)]);
}

/// A Normalize queued inside `with_document` (every GPUI path: the bar,
/// the menu, the channel) starts at once: nothing is left locked.
#[test]
fn with_document_starts_the_normalize() {
    let f = Arc::new(audio_fake());
    let other = Arc::new(audio_fake());
    let mut store = store_of(&f, &other);
    let id = store.new_demo().unwrap();
    store_select(&mut store, id, &[71]);
    let started = store.with_document(id, |d, _| d.normalize_events(&[71], -1.));
    assert_eq!(started, Some(Ok(())));
    assert!(store.reading(), "the read was started");
    store.run_reads();
    assert!(!store.document(id).unwrap().normalizing());
    assert_eq!(f.normalizations(), vec![(vec![71], -1.0)]);
}
