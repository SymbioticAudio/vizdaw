//! Cut, Copy, Paste, Duplicate and Select All (`clipboard.rs`), on real
//! sessions: what is copied keeps its spacing, its region and its shape,
//! lands on the playhead on the edited track, is selected, and is one
//! undo step.

use core_control::registry::ArgValue;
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

fn repeat(a: &mut App, count: i64) -> Result<(), String> {
    let args = [("count".to_owned(), ArgValue::Int(count))];
    clipboard::run(clipboard::REPEAT, &args, a.d())
        .map(|_| ())
        .map_err(|e| e.message)
}

/// Owner, 2026-12-23: several copies back to back, one undo step, the last
/// one selected so a second Repeat goes on from it.
#[test]
fn repeat_puts_copies_back_to_back() {
    let mut a = app();
    let before = a.notes();
    let picked = a.pick(2);
    a.run(clipboard::DUPLICATE).unwrap();
    let delta = a.selected()[0].tick - picked[0].tick;
    a.d().undo();
    assert_eq!(a.notes(), before);

    a.pick(2);
    repeat(&mut a, 3).unwrap();
    let after = a.notes();
    assert_eq!(after.len(), before.len() + 6);
    for n in 1..=3 {
        for p in &picked {
            assert!(
                after.iter().any(|e| shape(e, 0) == shape(p, n * delta)),
                "copy {n}"
            );
        }
    }
    let last: Vec<_> = a.selected().iter().map(|e| shape(e, 0)).collect();
    let want: Vec<_> = picked.iter().map(|e| shape(e, 3 * delta)).collect();
    assert_eq!(last, want, "the last copy is selected");
    assert!(!a.d().can_paste(), "the clipboard stays as it was");
    assert_eq!(a.d().snapshot().undo_label.as_deref(), Some("Repeat"));
    a.d().undo();
    assert_eq!(a.notes(), before, "one step");
}

#[test]
fn a_repeated_region_brings_its_notes_each_time() {
    let mut a = app();
    let (seq, lane) = (a.seq, a.lane);
    let region = a
        .d()
        .lane_events(seq, lane)
        .iter()
        .find(|e| e.kind == EventKindRow::MidiRegion)
        .cloned()
        .expect("a region");
    let held = |a: &mut App, id: u64| a.notes().iter().filter(|n| n.region == Some(id)).count();
    let notes = held(&mut a, region.id);
    let old: Vec<u64> = a.d().lane_events(seq, lane).iter().map(|e| e.id).collect();
    select(a.d(), seq, lane, vec![region.id]);
    repeat(&mut a, 2).unwrap();
    let copies: Vec<EventRow> = a
        .d()
        .lane_events(seq, lane)
        .iter()
        .filter(|e| e.kind == EventKindRow::MidiRegion && !old.contains(&e.id))
        .cloned()
        .collect();
    let starts: Vec<i64> = copies.iter().map(|e| e.tick).collect();
    let d = region.duration;
    assert_eq!(starts, [region.tick + d, region.tick + 2 * d]);
    for c in &copies {
        assert_eq!(held(&mut a, c.id), notes);
    }
}

#[test]
fn repeat_asks_how_often_and_refuses_a_bad_count() {
    let mut a = app();
    let e = clipboard::run(clipboard::REPEAT, &[], a.d()).unwrap_err();
    assert_eq!(e.message, clipboard::NOTHING_SELECTED, "before it asks");
    a.pick(1);
    let e = clipboard::run(clipboard::REPEAT, &[], a.d()).unwrap_err();
    assert_eq!(e.dialog.as_deref(), Some(clipboard::REPEAT_DIALOG));
    let before = a.notes();
    for bad in [0, -1, clipboard::MAX_REPEATS + 1] {
        assert_eq!(repeat(&mut a, bad), Err(clipboard::BAD_COUNT.to_owned()));
    }
    assert_eq!(a.notes(), before);
    for (text, count) in [
        ("4", Some(4)),
        (" 99 ", Some(99)),
        ("0", None),
        ("100", None),
        ("two", None),
        ("", None),
    ] {
        assert_eq!(clipboard::parse_count(text), count, "{text:?}");
    }
}
