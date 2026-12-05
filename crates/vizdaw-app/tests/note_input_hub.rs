//! Notes played on MIDI sources reach the focused document's step entry
//! (Swift `NoteInputHub` and its tests in `ListEditorModelTests` and
//! `StepEntryTests`, with step entry as the listener: the list editor's
//! MIDI In is not built). Over the fake core: no port is opened.

mod support;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use support::{FakeSession, demo_fake};
use vizdaw_app::commands::run;
use vizdaw_app::note_input_hub::{NO_SOURCES, NoteInputHub, Polled, START_FAILED};
use vizdaw_app::session::CoreCalls;
use vizdaw_app::testing::FakeCore;
use vizdaw_app::{DocId, DocumentModel, DocumentStore};
use vizdaw_ffi::NoteInRow;
use vizdaw_ffi::VizError;
use vizdaw_ffi::step::{StepInputRow, StepNoteRow};

type Docs = HashMap<DocId, DocumentModel>;

const START: &str = "note_input_start";
const STOP: &str = "note_input_stop";

fn d4_loud() -> NoteInRow {
    NoteInRow {
        pitch: 62,
        velocity: 0xC924,
        channel: 0,
        on: true,
    }
}

fn note(pitch: u8, on: bool) -> NoteInRow {
    NoteInRow {
        pitch,
        velocity: if on { 0x8000 } else { 0 },
        channel: 0,
        on,
    }
}

/// `n` demo documents, ids 1…n, with their sessions.
fn demos(n: u64) -> (Vec<Arc<FakeSession>>, Docs) {
    let mut fakes = vec![];
    let mut docs = Docs::new();
    for id in 1..=n {
        let f = Arc::new(demo_fake());
        docs.insert(DocId(id), DocumentModel::new(f.clone()).unwrap());
        fakes.push(f);
    }
    (fakes, docs)
}

fn step_entry(docs: &mut Docs, id: u64) {
    run("step.entry", &[], docs.get_mut(&DocId(id)).unwrap()).unwrap();
}

fn doc(docs: &Docs, id: u64) -> &DocumentModel {
    &docs[&DocId(id)]
}

fn note_inputs(f: &FakeSession) -> Vec<StepInputRow> {
    f.step_inputs()
        .into_iter()
        .map(|(_, _, i)| i)
        .filter(|i| {
            matches!(
                i,
                StepInputRow::NoteOn { .. } | StepInputRow::NoteOff { .. }
            )
        })
        .collect()
}

/// One timer tick, with a start the poll asks for run at once, as the
/// store's read would run it off the UI thread and land it.
fn tick(hub: &mut NoteInputHub, core: &FakeCore, docs: &mut Docs, focused: u64, now: Instant) {
    let focused = Some(DocId(focused));
    if hub.poll(core, docs, focused, now) == Polled::Start {
        let answer = core.note_input_start();
        hub.started(answer, core, docs, focused, now);
    }
}

#[test]
fn note_input_goes_only_to_listening_documents() {
    let (f, mut docs) = demos(1);
    let core = FakeCore::new();
    let mut hub = NoteInputHub::new();
    let now = Instant::now();
    core.play_notes(&[d4_loud()]);
    tick(&mut hub, &core, &mut docs, 1, now);
    assert_eq!(core.call_count(START), 0, "nobody listens");
    assert_eq!(core.queued_notes(), 1, "nothing is read");
    step_entry(&mut docs, 1);
    tick(&mut hub, &core, &mut docs, 1, now);
    assert!(core.call_count(START) == 1 && hub.is_listening());
    assert_eq!(core.queued_notes(), 0);
    assert!(
        note_inputs(&f[0]).is_empty(),
        "notes played before it started are discarded"
    );
    core.play_notes(&[d4_loud()]);
    tick(&mut hub, &core, &mut docs, 1, now);
    assert_eq!(note_inputs(&f[0]).len(), 1);
    tick(&mut hub, &core, &mut docs, 1, now);
    assert_eq!(core.call_count(START), 1, "started once");
}

#[test]
fn note_input_stops_when_the_last_listener_goes_and_rescans_on_restart() {
    let (_f, mut docs) = demos(1);
    let core = FakeCore::new();
    let mut hub = NoteInputHub::new();
    let now = Instant::now();
    step_entry(&mut docs, 1);
    tick(&mut hub, &core, &mut docs, 1, now);
    step_entry(&mut docs, 1);
    tick(&mut hub, &core, &mut docs, 1, now);
    assert!(core.call_count(STOP) == 1 && !hub.is_listening());
    assert!(!core.note_input_listening());
    core.play_notes(&[d4_loud()]);
    tick(&mut hub, &core, &mut docs, 1, now);
    assert_eq!(core.call_count(STOP), 1);
    assert_eq!(core.queued_notes(), 1, "no reads while nobody listens");
    step_entry(&mut docs, 1);
    tick(&mut hub, &core, &mut docs, 1, now);
    assert_eq!(
        core.call_count(START),
        2,
        "sources are scanned again on each start"
    );
}

#[test]
fn a_failed_note_input_start_backs_off() {
    let (_f, mut docs) = demos(1);
    let core = FakeCore::new();
    core.set_call_error(
        START,
        Some(VizError::Model {
            message: "no MIDI".into(),
        }),
    );
    let mut hub = NoteInputHub::with_retry_delay(Duration::from_secs(5));
    let mut clock = Instant::now();
    step_entry(&mut docs, 1);
    for _ in 0..100 {
        tick(&mut hub, &core, &mut docs, 1, clock);
    }
    assert_eq!(core.call_count(START), 1, "no retry storm");
    clock += Duration::from_secs(6);
    tick(&mut hub, &core, &mut docs, 1, clock);
    assert_eq!(core.call_count(START), 2);
    core.set_call_error(START, None);
    clock += Duration::from_secs(6);
    tick(&mut hub, &core, &mut docs, 1, clock);
    assert!(core.call_count(START) == 3 && hub.is_listening());
}

#[test]
fn a_failed_input_start_is_reported_once() {
    let (_f, mut docs) = demos(1);
    let core = FakeCore::new();
    core.set_call_error(
        START,
        Some(VizError::Model {
            message: "no MIDI".into(),
        }),
    );
    let mut hub = NoteInputHub::with_retry_delay(Duration::from_secs(5));
    let mut clock = Instant::now();
    step_entry(&mut docs, 1);
    tick(&mut hub, &core, &mut docs, 1, clock);
    assert_eq!(doc(&docs, 1).status(), Some(START_FAILED));
    assert_eq!(START_FAILED, "MIDI input couldn't start.");
    docs.get_mut(&DocId(1)).unwrap().set_status(None);
    clock += Duration::from_secs(6);
    tick(&mut hub, &core, &mut docs, 1, clock);
    assert_eq!(core.call_count(START), 2);
    assert_eq!(doc(&docs, 1).status(), None, "retries stay silent");
}

#[test]
fn no_source_is_said_in_words() {
    let (_f, mut docs) = demos(1);
    let core = FakeCore::new();
    core.set_note_sources(0);
    let mut hub = NoteInputHub::new();
    step_entry(&mut docs, 1);
    tick(&mut hub, &core, &mut docs, 1, Instant::now());
    assert_eq!(doc(&docs, 1).status(), Some(NO_SOURCES));
    assert!(hub.is_listening(), "a source plugged in later is no error");
}

#[test]
fn notes_go_only_to_the_focused_document() {
    let (f, mut docs) = demos(2);
    let core = FakeCore::new();
    let mut hub = NoteInputHub::new();
    let now = Instant::now();
    step_entry(&mut docs, 1);
    step_entry(&mut docs, 2);
    tick(&mut hub, &core, &mut docs, 2, now);
    core.play_notes(&[d4_loud()]);
    tick(&mut hub, &core, &mut docs, 2, now);
    assert!(note_inputs(&f[0]).is_empty());
    assert_eq!(note_inputs(&f[1]).len(), 1);
}

#[test]
fn a_focused_document_that_does_not_listen_gets_nothing() {
    let (f, mut docs) = demos(2);
    let core = FakeCore::new();
    let mut hub = NoteInputHub::new();
    let now = Instant::now();
    step_entry(&mut docs, 1);
    tick(&mut hub, &core, &mut docs, 2, now);
    assert!(
        hub.is_listening(),
        "a listening document keeps input running"
    );
    core.play_notes(&[d4_loud()]);
    tick(&mut hub, &core, &mut docs, 2, now);
    assert!(note_inputs(&f[0]).is_empty() && note_inputs(&f[1]).is_empty());
    assert_eq!(core.queued_notes(), 0, "taken, and dropped");
}

/// Swift `playedNotesGoToStepEntryFirst`.
#[test]
fn played_notes_go_to_step_entry() {
    let (f, mut docs) = demos(1);
    let core = FakeCore::new();
    let mut hub = NoteInputHub::new();
    let now = Instant::now();
    assert!(!doc(&docs, 1).listens_for_notes());
    step_entry(&mut docs, 1);
    assert!(doc(&docs, 1).listens_for_notes());
    tick(&mut hub, &core, &mut docs, 1, now);
    assert_eq!(core.call_count(START), 1);
    core.play_notes(&[note(60, true), note(60, false)]);
    tick(&mut hub, &core, &mut docs, 1, now);
    assert_eq!(
        note_inputs(&f[0]),
        [
            StepInputRow::NoteOn {
                note: StepNoteRow {
                    pitch: 60,
                    velocity: 0x8000
                }
            },
            StepInputRow::NoteOff { pitch: 60 }
        ]
    );
    step_entry(&mut docs, 1);
    tick(&mut hub, &core, &mut docs, 1, now);
    assert_eq!(core.call_count(STOP), 1, "nobody listens any more");
}

/// Swift `stepEntryEndsAtOnceWhenItsLaneIsGone`'s last line.
#[test]
fn step_entry_that_ended_stops_listening() {
    let (f, mut docs) = demos(1);
    let core = FakeCore::new();
    let mut hub = NoteInputHub::new();
    let now = Instant::now();
    step_entry(&mut docs, 1);
    tick(&mut hub, &core, &mut docs, 1, now);
    assert!(hub.is_listening());
    docs.get_mut(&DocId(1)).unwrap().select(Some(1));
    assert!(!doc(&docs, 1).listens_for_notes());
    core.play_notes(&[d4_loud()]);
    tick(&mut hub, &core, &mut docs, 1, now);
    assert!(note_inputs(&f[0]).is_empty());
    assert!(core.call_count(STOP) == 1 && !hub.is_listening());
}

#[test]
fn a_start_runs_apart_from_the_poll() {
    let (_f, mut docs) = demos(1);
    let core = FakeCore::new();
    let mut hub = NoteInputHub::new();
    let now = Instant::now();
    step_entry(&mut docs, 1);
    let focused = Some(DocId(1));
    assert_eq!(hub.poll(&core, &mut docs, focused, now), Polled::Start);
    assert_eq!(core.call_count(START), 0, "the poll opens nothing itself");
    assert_eq!(
        hub.poll(&core, &mut docs, focused, now),
        Polled::Nothing,
        "one start at a time"
    );
    hub.started(core.note_input_start(), &core, &mut docs, focused, now);
    assert!(hub.is_listening());
}

#[test]
fn a_start_that_lands_after_the_last_listener_went_stops_input() {
    let (_f, mut docs) = demos(1);
    let core = FakeCore::new();
    let mut hub = NoteInputHub::new();
    let now = Instant::now();
    let focused = Some(DocId(1));
    step_entry(&mut docs, 1);
    assert_eq!(hub.poll(&core, &mut docs, focused, now), Polled::Start);
    step_entry(&mut docs, 1);
    assert_eq!(hub.poll(&core, &mut docs, focused, now), Polled::Nothing);
    hub.started(core.note_input_start(), &core, &mut docs, focused, now);
    assert!(!hub.is_listening());
    assert!(!core.note_input_listening(), "stopped as it landed");
}

#[test]
fn a_held_note_is_let_go_when_the_notes_go_elsewhere() {
    let (f, mut docs) = demos(2);
    let core = FakeCore::new();
    let mut hub = NoteInputHub::new();
    let now = Instant::now();
    step_entry(&mut docs, 1);
    step_entry(&mut docs, 2);
    tick(&mut hub, &core, &mut docs, 1, now);
    core.play_notes(&[note(60, true)]);
    tick(&mut hub, &core, &mut docs, 1, now);
    assert_eq!(doc(&docs, 1).step_entry().state().unwrap().held, [60]);
    // The key comes up while the other document has the focus.
    core.play_notes(&[note(60, false)]);
    tick(&mut hub, &core, &mut docs, 2, now);
    let s = doc(&docs, 1).step_entry().state().unwrap();
    assert!(s.held.is_empty() && s.chord.is_empty(), "nothing stuck");
    assert!(s.history.is_empty(), "and nothing entered");
    assert!(
        doc(&docs, 2)
            .step_entry()
            .state()
            .unwrap()
            .history
            .is_empty()
    );
    // Back in the first: the next note is entered on its own.
    core.play_notes(&[note(62, true), note(62, false)]);
    tick(&mut hub, &core, &mut docs, 1, now);
    let s = doc(&docs, 1).step_entry().state().unwrap();
    assert_eq!(s.history.len(), 1, "{s:?}");
    assert_eq!(note_inputs(&f[0]).len(), 3);
}

// The store: the start off the UI thread, the stop when the last listener
// closes.

fn store_with_demo() -> (Arc<FakeCore>, DocumentStore, DocId) {
    let core = Arc::new(FakeCore::new());
    let mut store = DocumentStore::with_core(core.clone());
    let id = store.new_demo().unwrap();
    (core, store, id)
}

#[test]
fn the_store_starts_note_input_as_a_read() {
    let (core, mut store, id) = store_with_demo();
    let w = vizdaw_app::WindowToken(1);
    store.focus_document(id, w);
    assert!(!store.hears_notes());
    run("step.entry", &[], store.document_mut(id).unwrap()).unwrap();
    assert!(store.hears_notes(), "the timer polls fast from now on");
    store.poll_note_input(Instant::now());
    assert_eq!(core.call_count(START), 0, "not on the UI thread");
    assert!(store.reading());
    store.run_reads();
    assert_eq!(core.call_count(START), 1);
    core.play_notes(&[note(60, true), note(60, false)]);
    assert!(store.poll_note_input(Instant::now()), "a step to draw");
    let s = store.document(id).unwrap().step_entry().state().unwrap();
    assert_eq!(s.history.len(), 1);
}

#[test]
fn a_lost_start_is_tried_again_later() {
    let (core, mut store, id) = store_with_demo();
    store.focus_document(id, vizdaw_app::WindowToken(1));
    run("step.entry", &[], store.document_mut(id).unwrap()).unwrap();
    store.poll_note_input(Instant::now());
    let reads = store.take_reads();
    assert_eq!(reads.len(), 1);
    store.cancel_read(reads[0].ticket());
    assert!(!store.reading());
    store.poll_note_input(Instant::now());
    assert!(!store.reading(), "not at once");
    store.poll_note_input(Instant::now() + Duration::from_secs(6));
    store.run_reads();
    assert_eq!(core.call_count(START), 1);
    assert!(core.note_input_listening());
}

#[test]
fn closing_the_last_listening_document_stops_note_input() {
    let (core, mut store, id) = store_with_demo();
    let other = store.new_demo().unwrap();
    store.focus_document(id, vizdaw_app::WindowToken(1));
    run("step.entry", &[], store.document_mut(id).unwrap()).unwrap();
    store.poll_note_input(Instant::now());
    store.run_reads();
    assert!(core.note_input_listening());
    store.close(other);
    assert!(core.note_input_listening(), "its listener is still open");
    store.close_all();
    assert_eq!(core.call_count(STOP), 1, "quit stops it too");
    assert!(!core.note_input_listening() && !store.hears_notes());
}
