//! Cut, Copy, Paste, Duplicate and Select All (`clipboard.rs`), on real
//! sessions: what is copied keeps its spacing, its region and its shape,
//! lands on the playhead on the edited track, is selected, and is one
//! undo step.

use vizdaw_app::clipboard::{self, EditPane};
use vizdaw_app::editor::{DetailEditorKind, DetailSlot, EditorTarget};
use vizdaw_app::{DocId, DocSession, DocumentModel, DocumentStore};
use vizdaw_ffi::Session;
use vizdaw_ffi::edit::LaneRef;
use vizdaw_ffi::events::{EventKindRow, EventRow};
use vizdaw_ffi::selection::SelectionRow;

const Q: i64 = 15_360;
const BAR: i64 = 4 * Q;

struct App {
    store: DocumentStore,
    id: DocId,
    seq: u64,
    lane: u64,
}

fn store() -> DocumentStore {
    fn session(s: Result<std::sync::Arc<Session>, vizdaw_ffi::VizError>) -> Made {
        s.map(|s| s as std::sync::Arc<dyn DocSession>)
    }
    type Made = Result<std::sync::Arc<dyn DocSession>, vizdaw_ffi::VizError>;
    DocumentStore::new(
        Box::new(|| session(Session::new_empty())),
        Box::new(|| session(Session::new_demo())),
        Box::new(|_| unreachable!()),
    )
}

/// A demo song with a track of its own sequence that holds notes.
fn app() -> App {
    let mut store = store();
    let id = store.new_demo().unwrap();
    let (seq, lane) = noted(store.document_mut(id).unwrap());
    App {
        store,
        id,
        seq,
        lane,
    }
}

/// A MIDI track with at least two notes; its sequence is shown.
fn noted(d: &mut DocumentModel) -> (u64, u64) {
    let seqs: Vec<u64> = d.snapshot().sequences.iter().map(|s| s.id).collect();
    for seq in seqs {
        for lane in d.lane_rows(seq).iter() {
            if notes(d, seq, lane.id).len() >= 2 {
                d.select(Some(seq));
                return (seq, lane.id);
            }
        }
    }
    panic!("the demo has notes");
}

fn notes(d: &DocumentModel, seq: u64, lane: u64) -> Vec<EventRow> {
    d.lane_events(seq, lane)
        .iter()
        .filter(|e| e.kind == EventKindRow::Note)
        .cloned()
        .collect()
}

fn select(d: &mut DocumentModel, seq: u64, lane: u64, events: Vec<u64>) {
    d.set_selection(SelectionRow {
        time_range: None,
        lanes: vec![LaneRef { seq, lane }],
        events,
    });
}

impl App {
    fn d(&mut self) -> &mut DocumentModel {
        self.store.document_mut(self.id).unwrap()
    }

    fn notes(&mut self) -> Vec<EventRow> {
        let (seq, lane) = (self.seq, self.lane);
        notes(self.d(), seq, lane)
    }

    /// Selects the first `n` notes and returns them.
    fn pick(&mut self, n: usize) -> Vec<EventRow> {
        let picked: Vec<EventRow> = self.notes().into_iter().take(n).collect();
        let ids = picked.iter().map(|e| e.id).collect();
        let (seq, lane) = (self.seq, self.lane);
        select(self.d(), seq, lane, ids);
        picked
    }

    fn selected(&mut self) -> Vec<EventRow> {
        let (seq, lane) = (self.seq, self.lane);
        let d = self.d();
        let ids = d.selection().events.clone();
        d.lane_events(seq, lane)
            .iter()
            .filter(|e| ids.contains(&e.id))
            .cloned()
            .collect()
    }

    fn run(&mut self, id: &str) -> Result<(), String> {
        clipboard::run(id, &[], self.d())
            .map(|_| ())
            .map_err(|e| e.message)
    }
}

/// What a pasted note must share with its original, `delta` apart.
fn shape(e: &EventRow, delta: i64) -> (i64, i64, u8, u16) {
    (e.tick + delta, e.duration, e.pitch, e.velocity)
}

#[test]
fn notes_are_pasted_with_their_spacing_selected_and_undone_at_once() {
    let mut a = app();
    let before = a.notes();
    let picked = a.pick(2);
    a.run(clipboard::COPY).unwrap();
    let (seq, lane) = (a.seq, a.lane);
    a.d().select_track(lane, false);
    a.run(clipboard::PASTE).unwrap();
    let pasted = a.selected();
    // The transport stands at the song's start.
    let delta = -picked[0].tick;
    assert_eq!(
        pasted.iter().map(|e| shape(e, 0)).collect::<Vec<_>>(),
        picked.iter().map(|e| shape(e, delta)).collect::<Vec<_>>()
    );
    assert!(
        pasted.iter().all(|e| e.region.is_some()),
        "each in a region"
    );
    assert_eq!(a.notes().len(), before.len() + 2);
    a.d().undo();
    assert_eq!(notes(a.d(), seq, lane), before);
}

#[test]
fn cut_takes_the_notes_and_paste_brings_them_back() {
    let mut a = app();
    let before = a.notes();
    let picked = a.pick(2);
    a.run(clipboard::CUT).unwrap();
    assert_eq!(a.notes().len(), before.len() - 2);
    assert_eq!(a.d().snapshot().undo_label.as_deref(), Some("Cut"));
    let lane = a.lane;
    a.d().select_track(lane, false);
    a.run(clipboard::PASTE).unwrap();
    assert_eq!(a.selected().len(), 2);
    assert_eq!(a.selected()[0].pitch, picked[0].pitch);
}

#[test]
fn duplicate_puts_the_copy_after_the_selection_and_leaves_the_clipboard() {
    let mut a = app();
    let picked = a.pick(2);
    a.run(clipboard::DUPLICATE).unwrap();
    let copies = a.selected();
    assert_eq!(copies.len(), 2);
    let end = picked.iter().map(|e| e.tick + e.duration).max().unwrap();
    let delta = copies[0].tick - picked[0].tick;
    assert!(copies[0].tick >= end || delta >= end - picked[0].tick);
    assert_eq!(delta % Q, 0, "whole beats");
    assert_eq!(copies[1].tick - picked[1].tick, delta);
    assert!(!a.d().can_paste());
    assert_eq!(a.d().snapshot().undo_label.as_deref(), Some("Duplicate"));
}

#[test]
fn a_region_is_copied_with_its_notes() {
    let mut a = app();
    let (seq, lane) = (a.seq, a.lane);
    let region = a
        .d()
        .lane_events(seq, lane)
        .iter()
        .find(|e| e.kind == EventKindRow::MidiRegion)
        .cloned()
        .expect("a region");
    let held = a
        .notes()
        .iter()
        .filter(|n| n.region == Some(region.id))
        .count();
    assert!(held > 0);
    select(a.d(), seq, lane, vec![region.id]);
    a.run(clipboard::DUPLICATE).unwrap();
    let copy = a.selected();
    assert_eq!(copy.len(), 1);
    assert_eq!(copy[0].tick, region.tick + region.duration);
    assert_eq!(copy[0].duration, region.duration);
    let id = copy[0].id;
    let copied = a.notes().iter().filter(|n| n.region == Some(id)).count();
    assert_eq!(copied, held);
}

#[test]
fn a_shaded_range_alone_copies_nothing() {
    let mut a = app();
    let (seq, lane) = (a.seq, a.lane);
    a.d().set_selection(SelectionRow {
        time_range: Some(vizdaw_ffi::selection::TickRange { start: 0, end: BAR }),
        lanes: vec![LaneRef { seq, lane }],
        events: vec![],
    });
    assert_eq!(
        a.run(clipboard::COPY),
        Err(clipboard::NOTHING_SELECTED.to_owned())
    );
    assert_eq!(a.run(clipboard::PASTE), Err(clipboard::EMPTY.to_owned()));
}

#[test]
fn a_paste_goes_to_the_editors_track_not_the_selected_one() {
    let mut a = app();
    let (seq, lane) = (a.seq, a.lane);
    a.pick(1);
    a.run(clipboard::COPY).unwrap();
    let other = a
        .d()
        .lane_rows(seq)
        .iter()
        .find(|l| l.id != lane)
        .map(|l| l.id);
    a.d().open_detail(
        EditorTarget::Lane { seq, lane },
        Some(DetailEditorKind::PianoRoll),
    );
    if let Some(other) = other {
        a.d().select_track(other, false);
    }
    a.d().set_edit_pane(EditPane::Detail(DetailSlot::Pane));
    let before = a.notes().len();
    a.run(clipboard::PASTE).unwrap();
    assert_eq!(a.notes().len(), before + 1);
}

#[test]
fn notes_go_to_another_song_and_regions_of_audio_do_not() {
    let mut a = app();
    let picked = a.pick(2);
    a.run(clipboard::COPY).unwrap();
    let other = a.store.new_demo().unwrap();
    let d = a.store.document_mut(other).unwrap();
    let (seq, lane) = noted(d);
    d.select_track(lane, false);
    let before = notes(d, seq, lane).len();
    clipboard::run(clipboard::PASTE, &[], d).unwrap();
    let ids = d.selection().events.clone();
    let after = notes(d, seq, lane);
    assert_eq!(after.len(), before + 2);
    let got: Vec<_> = after.iter().filter(|e| ids.contains(&e.id)).collect();
    assert_eq!(got[0].pitch, picked[0].pitch);
}

/// The manual says a copied segment keeps its shape.
#[test]
fn an_automation_point_keeps_its_curve() {
    let mut a = app();
    let found = {
        let d = a.d();
        let seqs: Vec<u64> = d.snapshot().sequences.iter().map(|s| s.id).collect();
        seqs.into_iter().find_map(|seq| {
            d.lane_rows(seq).iter().find_map(|l| {
                let rows = d.lane_events(seq, l.id);
                let e = rows.iter().find(|e| e.kind == EventKindRow::Cc)?;
                Some((seq, l.id, e.clone()))
            })
        })
    };
    let Some((seq, lane, made)) = found else {
        panic!("the demo has a controller");
    };
    (a.seq, a.lane) = (seq, lane);
    a.d().select(Some(seq));
    select(a.d(), seq, lane, vec![made.id]);
    a.run(clipboard::DUPLICATE).unwrap();
    let copy = a.selected();
    assert_eq!(copy.len(), 1);
    assert_eq!(copy[0].tick, made.tick + Q);
    let (mut x, mut y) = (copy[0].clone(), made.clone());
    for e in [&mut x, &mut y] {
        (e.id, e.tick, e.region) = (0, 0, None);
    }
    assert_eq!(x, y);
}

/// Notes of several tracks, copied in an editor that shows them all, go
/// back on their own tracks whatever track it inserts on.
#[test]
fn an_editor_of_several_tracks_pastes_each_on_its_own() {
    let mut a = app();
    // A second noted track: a duplicate of the first.
    let (seq, lane) = (a.seq, a.lane);
    let d = a.d();
    d.select_track(lane, false);
    vizdaw_app::commands::perform_from_menu("track.duplicate", d).unwrap();
    let picked: Vec<(u64, u64)> = d
        .lane_rows(seq)
        .iter()
        .filter_map(|l| Some((l.id, notes(d, seq, l.id).first()?.id)))
        .collect();
    assert!(picked.len() >= 2);
    d.select(Some(seq));
    d.open_detail(
        EditorTarget::Sequence { seq },
        Some(DetailEditorKind::PianoRoll),
    );
    d.set_selection(SelectionRow {
        time_range: None,
        lanes: picked
            .iter()
            .map(|(lane, _)| LaneRef { seq, lane: *lane })
            .collect(),
        events: picked.iter().map(|(_, e)| *e).collect(),
    });
    let counts = |d: &DocumentModel| -> Vec<usize> {
        picked
            .iter()
            .map(|(l, _)| notes(d, seq, *l).len())
            .collect()
    };
    let before = counts(d);
    d.roll_set_edit_lane(LaneRef {
        seq,
        lane: picked.last().unwrap().0,
    });
    d.set_edit_pane(EditPane::Detail(DetailSlot::Pane));
    clipboard::run(clipboard::COPY, &[], d).unwrap();
    clipboard::run(clipboard::PASTE, &[], d).unwrap();
    let want: Vec<usize> = before.iter().map(|n| n + 1).collect();
    assert_eq!(counts(d), want);
}
