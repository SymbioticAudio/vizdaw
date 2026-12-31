//! Cut, Copy, Paste, Duplicate and Select All (`clipboard.rs`), on real
//! sessions: what is copied keeps its spacing, its region and its shape,
//! lands on the playhead on the edited track, is selected, and is one
//! undo step.

use core_control::registry::ArgValue;
use vizdaw_app::arrangement::{
    ArrangementFrame, Geometry, Modifiers, Point, TimeAxis, ToolMachine, hit_test,
};
use vizdaw_app::automation_lane::LaneHit;
use vizdaw_app::clipboard::{self, EditPane};
use vizdaw_app::editor::{DetailEditorKind, DetailSlot, EditorTarget, Tool};
use vizdaw_app::{DocId, DocSession, DocumentModel, DocumentStore};
use vizdaw_ffi::Session;
use vizdaw_ffi::edit::{EditCommand, EventEdit, LaneRef};
use vizdaw_ffi::events::{
    AutomationRow, AutomationTargetRow, EventKindRow, EventRow, SegmentShapeRow,
};
use vizdaw_ffi::pattern::{PatternRow, StepCell, StepRowRow, StepSizeRow};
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

// Points of an automation lane in the arrange window: they are part of the
// song's selection, so the Edit commands and Delete act on them.

const CURVE: SegmentShapeRow = SegmentShapeRow::SCurve { bend: 300 };

/// The app with one lane open on the noted track, on a target it does not
/// automate yet, holding points at bars 1, 2 and 3.
fn laned() -> (App, AutomationTargetRow) {
    let mut a = app();
    let (seq, lane) = (a.seq, a.lane);
    let d = a.d();
    let target = d
        .lane_picker(seq, lane)
        .into_iter()
        .flat_map(|g| g.entries)
        .find(|e| !e.automated && e.also_on.is_none())
        .expect("a target with no automation")
        .target;
    for open in d.arrange_lanes(seq, lane) {
        d.hide_arrange_lane(seq, lane, open);
    }
    d.show_arrange_lane(seq, lane, target).unwrap();
    let events = [(0, 0.2), (BAR, 0.8), (2 * BAR, 0.4)]
        .map(|(tick, value)| EventRow {
            automation: Some(AutomationRow {
                target,
                value,
                shape: CURVE,
            }),
            duration: 0,
            ..EventRow::blank(0, tick, EventKindRow::Automation)
        })
        .to_vec();
    assert!(d.edit(EditCommand::Event {
        edit: EventEdit::Insert { seq, lane, events },
    }));
    (a, target)
}

impl App {
    /// The ticks and shapes of the lane's points.
    fn points(&mut self) -> Vec<(i64, SegmentShapeRow)> {
        let (seq, lane) = (self.seq, self.lane);
        self.d()
            .lane_points(seq, lane, 0)
            .iter()
            .map(|p| (p.tick, p.shape))
            .collect()
    }

    /// A click with the Arrow on `hit` of the lane.
    fn lane_click(&mut self, hit: LaneHit, shift: bool) {
        let (seq, lane) = (self.seq, self.lane);
        let modifiers = Modifiers {
            shift,
            ..Modifiers::NONE
        };
        self.d()
            .lane_click(seq, lane, 0, hit, Tool::Arrow, modifiers);
    }
}

#[test]
fn a_point_picked_in_a_lane_is_the_selection() {
    let (mut a, _) = laned();
    a.pick(2);
    a.lane_click(LaneHit::Point(1), false);
    let picked = a.selected();
    assert_eq!(picked.len(), 1, "the notes are not selected any more");
    assert_eq!(picked[0].kind, EventKindRow::Automation);
    assert_eq!(picked[0].tick, BAR);
    let r = LaneRef {
        seq: a.seq,
        lane: a.lane,
    };
    assert_eq!(
        a.d().selection().lanes,
        [r],
        "its track is the selected one"
    );
    a.lane_click(LaneHit::Point(2), true);
    assert_eq!(a.selected().len(), 2);
    a.lane_click(LaneHit::Point(1), true);
    assert_eq!(a.selected()[0].tick, 2 * BAR);
    // Picking notes elsewhere lets the points go.
    a.pick(1);
    assert!(a.d().lane_selection().is_empty());
}

#[test]
fn delete_takes_the_points_picked_in_a_lane_and_nothing_else() {
    let (mut a, _) = laned();
    // A region was selected before the point was.
    a.d().set_edit_pane(EditPane::Arrange);
    a.run("edit.select_all").unwrap();
    let notes = a.notes();
    a.lane_click(LaneHit::Point(1), false);
    assert!(a.d().arrangement_delete_selected());
    assert_eq!(a.points(), [(0, CURVE), (2 * BAR, CURVE)]);
    assert_eq!(a.notes(), notes, "the regions stay");
}

#[test]
fn points_picked_in_a_lane_copy_and_paste_with_their_shapes() {
    let (mut a, _) = laned();
    a.d().set_edit_pane(EditPane::Arrange);
    a.lane_click(LaneHit::Point(0), false);
    a.lane_click(LaneHit::Point(1), true);
    a.run("edit.duplicate").unwrap();
    // Two points a bar apart: their copies start a bar on.
    let mut want = vec![(0, CURVE), (BAR, CURVE), (BAR, CURVE)];
    want.extend([(2 * BAR, CURVE); 2]);
    assert_eq!(a.points(), want);
    a.d().undo();
    assert_eq!(a.points().len(), 3, "one undo step");

    a.lane_click(LaneHit::Point(1), false);
    a.run("edit.cut").unwrap();
    assert_eq!(a.points(), [(0, CURVE), (2 * BAR, CURVE)]);
    a.run("edit.paste").unwrap();
    assert_eq!(a.points().len(), 3);
    assert_eq!(
        a.d().lane_selection().len(),
        1,
        "the pasted point is picked"
    );
}

#[test]
fn select_all_with_a_point_picked_takes_the_points_of_its_lane() {
    let (mut a, _) = laned();
    a.d().set_edit_pane(EditPane::Arrange);
    a.lane_click(LaneHit::Point(1), false);
    a.run("edit.select_all").unwrap();
    let kinds: Vec<EventKindRow> = a.selected().iter().map(|e| e.kind).collect();
    assert_eq!(kinds, [EventKindRow::Automation; 3]);
    // On a lane's empty space nothing is picked: the whole arrangement.
    let empty = LaneHit::Empty {
        tick: 5 * BAR,
        value: 0.,
    };
    a.lane_click(empty, false);
    assert!(a.d().selection().events.is_empty());
    a.run("edit.select_all").unwrap();
    assert!(
        a.selected()
            .iter()
            .any(|e| e.kind == EventKindRow::MidiRegion)
    );
}

#[test]
fn a_hidden_lane_leaves_none_of_its_points_selected() {
    let (mut a, target) = laned();
    let (seq, lane) = (a.seq, a.lane);
    a.lane_click(LaneHit::Point(1), false);
    a.d().hide_arrange_lane(seq, lane, target);
    assert!(a.d().selection().events.is_empty());
    assert!(a.run("edit.cut").is_err());
}

// Paste in a lane the composer clicked: the points take its value.

/// [`laned`] with a second lane (slot 1) on another target that `fits`.
fn two_lanes(fits: fn(&AutomationTargetRow) -> bool) -> (App, AutomationTargetRow) {
    let (mut a, first) = laned();
    let (seq, lane) = (a.seq, a.lane);
    let d = a.d();
    let second = d
        .lane_picker(seq, lane)
        .into_iter()
        .flat_map(|g| g.entries)
        .map(|e| e.target)
        .find(|t| *t != first && fits(t))
        .expect("another target");
    d.show_arrange_lane(seq, lane, second).unwrap();
    d.set_edit_pane(EditPane::Arrange);
    (a, second)
}

const SPACE: LaneHit = LaneHit::Empty {
    tick: 9 * BAR,
    value: 0.,
};

impl App {
    /// Lane `slot`'s points: value and shape, by tick.
    fn lane_values(&mut self, slot: usize) -> Vec<(f64, SegmentShapeRow)> {
        let (seq, lane) = (self.seq, self.lane);
        let points = self.d().lane_points(seq, lane, slot);
        points.iter().map(|p| (p.value, p.shape)).collect()
    }

    fn click_slot(&mut self, slot: usize, hit: LaneHit) {
        let (seq, lane) = (self.seq, self.lane);
        self.d()
            .lane_click(seq, lane, slot, hit, Tool::Arrow, Modifiers::NONE);
    }

    /// Copies the first lane's points at bars 1 and 2.
    fn copy_two(&mut self) {
        self.lane_click(LaneHit::Point(0), false);
        self.lane_click(LaneHit::Point(1), true);
        self.run("edit.copy").unwrap();
    }
}

fn curves(t: &AutomationTargetRow) -> bool {
    matches!(
        t,
        AutomationTargetRow::StripFader { .. } | AutomationTargetRow::StripPan { .. }
    )
}

#[test]
fn points_paste_into_the_lane_that_was_clicked() {
    let (mut a, _) = two_lanes(curves);
    a.copy_two();
    a.click_slot(1, SPACE);
    a.run("edit.paste").unwrap();
    assert_eq!(a.lane_values(1), [(0.2, CURVE), (0.8, CURVE)]);
    assert_eq!(a.points().len(), 3, "the first lane keeps its own");
    assert_eq!(
        a.d().lane_selection().len(),
        2,
        "the pasted ones are picked"
    );
    // Again without a click: the same lane.
    a.run("edit.paste").unwrap();
    assert_eq!(a.lane_values(1).len(), 4);
    a.d().undo();
    a.d().undo();
    assert!(a.lane_values(1).is_empty(), "an undo step each");
}

#[test]
fn points_pasted_with_no_lane_clicked_keep_their_value() {
    let (mut a, _) = two_lanes(curves);
    let (seq, lane) = (a.seq, a.lane);
    // The track was selected after the lane was clicked.
    a.copy_two();
    a.click_slot(1, SPACE);
    a.d().select_track(lane, false);
    a.run("edit.paste").unwrap();
    assert!(a.lane_values(1).is_empty());
    assert_eq!(a.points().len(), 5);
    a.d().undo();
    // The clicked lane was closed.
    a.click_slot(1, SPACE);
    a.d().close_arrange_lane(seq, lane, 1);
    a.run("edit.paste").unwrap();
    assert_eq!(a.points().len(), 5);
}

#[test]
fn a_lane_changed_to_another_value_takes_the_paste() {
    let (mut a, second) = two_lanes(curves);
    let (seq, lane) = (a.seq, a.lane);
    a.d().close_arrange_lane(seq, lane, 1);
    a.copy_two();
    a.d().set_arrange_lane_target(seq, lane, 0, second);
    a.run("edit.paste").unwrap();
    assert_eq!(a.lane_values(0), [(0.2, CURVE), (0.8, CURVE)]);
}

#[test]
fn a_switchs_lane_takes_points_that_are_on_or_off() {
    let (mut a, _) = two_lanes(|t| matches!(t, AutomationTargetRow::StripMute { .. }));
    a.copy_two();
    a.click_slot(1, SPACE);
    a.run("edit.paste").unwrap();
    // The lane draws steps, as a switch plays; the stored points are plain.
    let hold = SegmentShapeRow::Hold;
    assert_eq!(a.lane_values(1), [(0., hold), (1., hold)]);
    assert!(a.selected().iter().all(|e| {
        e.automation
            .is_some_and(|p| p.shape == SegmentShapeRow::Straight)
    }));
}

#[test]
fn notes_paste_as_notes_with_a_lane_clicked() {
    let (mut a, _) = two_lanes(curves);
    let count = a.notes().len();
    a.pick(1);
    a.run("edit.copy").unwrap();
    a.click_slot(1, SPACE);
    a.run("edit.paste").unwrap();
    assert_eq!(a.notes().len(), count + 1);
    assert!(a.lane_values(1).is_empty());
}

/// A lane's value is its own song's, so points come in from another song.
#[test]
fn points_paste_into_a_clicked_lane_of_another_song() {
    let (mut a, _) = two_lanes(curves);
    a.copy_two();
    let other = a.store.new_demo().unwrap();
    let d = a.store.document_mut(other).unwrap();
    let (seq, lane) = noted(d);
    d.set_edit_pane(EditPane::Arrange);
    d.select_track(lane, false);
    d.paste_clip();
    assert_eq!(d.status(), Some(clipboard::OTHER_SONG), "no lane clicked");
    for open in d.arrange_lanes(seq, lane) {
        d.hide_arrange_lane(seq, lane, open);
    }
    let target = d
        .lane_picker(seq, lane)
        .into_iter()
        .flat_map(|g| g.entries)
        .find(|e| !e.automated && curves(&e.target))
        .expect("a target with no automation")
        .target;
    d.show_arrange_lane(seq, lane, target).unwrap();
    d.lane_click(seq, lane, 0, SPACE, Tool::Arrow, Modifiers::NONE);
    assert!(d.paste_clip());
    assert_eq!(d.lane_points(seq, lane, 0).len(), 2);
}

// Patterns (step sequencer plan Task 5)

/// A row of three sixteenths on `note`: a hit, a rest and a roll.
fn pattern_row(id: u64, note: u8, dest: Option<u64>) -> StepRowRow {
    let step = |velocity, repeats| StepCell { velocity, repeats };
    StepRowRow {
        id,
        name: format!("Row {id}"),
        note,
        dest,
        mute: false,
        size: StepSizeRow::Sixteenth,
        hit_len: 50,
        steps: vec![step(50_000, 1), step(0, 1), step(20_000, 3)],
    }
}

/// A song with a two-bar pattern of `rows` on a track, selected.
fn patterned(rows: Vec<StepRowRow>) -> (App, EventRow) {
    let mut a = app();
    let (seq, lane) = (a.seq, a.lane);
    let row = EventRow {
        duration: 2 * BAR,
        ref_loops: 1,
        region_name: Some("Beat".into()),
        pattern: Some(PatternRow {
            phase: 0,
            swing: 60,
            rows,
        }),
        ..EventRow::blank(0, 40 * BAR, EventKindRow::MidiRegion)
    };
    assert!(a.d().edit(EditCommand::Event {
        edit: EventEdit::Insert {
            seq,
            lane,
            events: vec![row],
        },
    }));
    let made = patterns(a.d(), seq, lane).remove(0);
    select(a.d(), seq, lane, vec![made.id]);
    (a, made)
}

/// The regions with a pattern.
fn patterns(d: &DocumentModel, seq: u64, lane: u64) -> Vec<EventRow> {
    let rows = d.lane_events(seq, lane);
    let with = rows.iter().filter(|e| e.pattern.is_some());
    with.cloned().collect()
}

/// What `region` plays, from its start: step, tick, length, pitch and
/// velocity.
fn hits(d: &DocumentModel, seq: u64, lane: u64, region: &EventRow) -> Vec<Hit> {
    let all = d.session().pattern_hits(seq, lane).unwrap();
    let own = all.iter().filter(|h| h.region == region.id);
    own.map(|h| (h.step, h.tick - region.tick, h.length, h.pitch, h.velocity))
        .collect()
}
type Hit = (u32, i64, i64, u8, u16);

impl App {
    /// Where the patterns start; each must play `want`.
    fn all_play(&mut self, want: &[Hit]) -> Vec<i64> {
        let (seq, lane) = (self.seq, self.lane);
        let d = self.d();
        let all = patterns(d, seq, lane);
        for r in &all {
            assert_eq!(hits(d, seq, lane, r), want, "at {}", r.tick);
        }
        all.iter().map(|r| r.tick).collect()
    }

    fn hits(&mut self, region: &EventRow) -> Vec<Hit> {
        let (seq, lane) = (self.seq, self.lane);
        hits(self.d(), seq, lane, region)
    }
}

fn plain_rows() -> Vec<StepRowRow> {
    vec![pattern_row(1, 36, None), pattern_row(2, 38, None)]
}

#[test]
fn a_pattern_is_copied_and_pasted() {
    let (mut a, made) = patterned(plain_rows());
    let want = a.hits(&made);
    assert!(want.len() > 40);
    a.run(clipboard::COPY).unwrap();
    let lane = a.lane;
    a.d().select_track(lane, false);
    a.run(clipboard::PASTE).unwrap();
    assert_eq!(a.all_play(&want), [0, 40 * BAR]);
    assert_eq!(a.d().status(), Some("Pasted at 1.1.0."));
}

#[test]
fn a_pattern_is_cut_and_pasted() {
    let (mut a, made) = patterned(plain_rows());
    let want = a.hits(&made);
    a.run(clipboard::CUT).unwrap();
    assert_eq!(a.all_play(&want), [0; 0]);
    let lane = a.lane;
    a.d().select_track(lane, false);
    a.run(clipboard::PASTE).unwrap();
    assert_eq!(a.all_play(&want), [0]);
}

#[test]
fn a_pattern_is_duplicated_and_repeated_four_times() {
    let (mut a, made) = patterned(plain_rows());
    let want = a.hits(&made);
    a.run(clipboard::DUPLICATE).unwrap();
    assert_eq!(a.all_play(&want), [40 * BAR, 42 * BAR]);
    repeat(&mut a, 4).unwrap();
    let starts: Vec<i64> = (0..6).map(|n| (40 + 2 * n) * BAR).collect();
    assert_eq!(a.all_play(&want), starts);
}

#[test]
fn an_option_drag_copies_a_pattern() {
    let (mut a, made) = patterned(plain_rows());
    let want = a.hits(&made);
    let lane = a.lane;
    let frame = ArrangementFrame {
        geometry: Geometry::default(),
        axis: TimeAxis::new(384., 40 * BAR),
    };
    let d = a.d();
    let index = d.lanes().iter().position(|l| l.id == lane).unwrap();
    let y = index as f32 * frame.geometry.lane_height + 24.;
    let rows: Vec<_> = d.lanes().iter().map(|l| (l.id, d.blocks(l.id))).collect();
    let (from, to) = (Point { x: 50., y }, Point { x: 690., y });
    let mut machine = ToolMachine::new();
    let mut drag = None;
    let hit = hit_test(&frame.geometry, &frame.axis, &rows, from);
    let events = machine.down(hit, from, 1, Modifiers::OPTION);
    d.block_drag_events(&mut drag, &events, &frame);
    let events = machine.drag(to, Modifiers::OPTION);
    d.block_drag_events(&mut drag, &events, &frame);
    let events = machine.up(to, Modifiers::OPTION);
    d.block_drag_events(&mut drag, &events, &frame);
    // Four bars of 160 points later.
    assert_eq!(a.all_play(&want), [40 * BAR, 44 * BAR]);
}

/// A destination of the song.
fn a_dest(d: &DocumentModel) -> u64 {
    d.session().destinations().unwrap().last().unwrap().id
}

/// `a`'s clipboard pasted into another song: whether it was, the song, and
/// its track.
fn paste_elsewhere(a: &mut App) -> (Result<(), String>, DocId, u64, u64) {
    let other = a.store.new_demo().unwrap();
    let d = a.store.document_mut(other).unwrap();
    let (seq, lane) = noted(d);
    d.select_track(lane, false);
    let done = clipboard::run(clipboard::PASTE, &[], d);
    (done.map(|_| ()).map_err(|e| e.message), other, seq, lane)
}

#[test]
fn a_pattern_pasted_in_its_own_song_keeps_its_instruments() {
    let dest = a_dest(app().d());
    let rows = vec![pattern_row(1, 36, Some(dest)), pattern_row(2, 38, None)];
    let (mut a, made) = patterned(rows);
    a.run(clipboard::COPY).unwrap();
    let (seq, lane) = (a.seq, a.lane);
    a.d().select_track(lane, false);
    a.run(clipboard::PASTE).unwrap();
    let all = patterns(a.d(), seq, lane);
    assert_eq!(all.len(), 2);
    assert!(all.iter().all(|r| r.pattern == made.pattern));
    assert_eq!(a.d().status(), Some("Pasted at 1.1.0."));
}

#[test]
fn a_pattern_pasted_into_another_song_plays_on_the_track() {
    let dest = a_dest(app().d());
    // Row IDs the other song never gave out.
    let rows = vec![
        pattern_row(7_001, 36, Some(dest)),
        pattern_row(7_002, 38, None),
        pattern_row(7_003, 40, Some(dest)),
    ];
    let (mut a, made) = patterned(rows);
    let want = a.hits(&made);
    a.run(clipboard::COPY).unwrap();
    let (done, other, seq, lane) = paste_elsewhere(&mut a);
    done.unwrap();
    let d = a.store.document_mut(other).unwrap();
    // Once, for the two rows.
    let said = format!("Pasted at 1.1.0. {}", clipboard::ROWS_ON_TRACK);
    assert_eq!(d.status(), Some(said.as_str()));
    let pasted = patterns(d, seq, lane).remove(0);
    assert_eq!(hits(d, seq, lane, &pasted), want);
    let mut rows = made.pattern.unwrap().rows;
    rows.iter_mut().for_each(|r| r.dest = None);
    assert_eq!(pasted.pattern.as_ref().unwrap().rows, rows);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("other.vizdaw");
    d.save_as(&path).unwrap();
    a.store.close(other);
    let back = Session::open(path.to_str().unwrap().to_owned()).unwrap();
    assert_eq!(back.pattern(pasted.id).unwrap(), pasted.pattern);
    back.close().unwrap();
}

#[test]
fn rows_that_play_on_the_track_already_need_no_words() {
    let (mut a, _) = patterned(plain_rows());
    a.run(clipboard::COPY).unwrap();
    let (done, other, ..) = paste_elsewhere(&mut a);
    done.unwrap();
    let d = a.store.document_mut(other).unwrap();
    assert_eq!(d.status(), Some("Pasted at 1.1.0."));
}

/// On the track's instrument two rows of one note would be the same row.
#[test]
fn rows_that_would_become_one_are_not_pasted() {
    let dest = a_dest(app().d());
    let rows = vec![pattern_row(1, 36, Some(dest)), pattern_row(2, 36, None)];
    let (mut a, _) = patterned(rows);
    a.run(clipboard::COPY).unwrap();
    let (done, other, seq, lane) = paste_elsewhere(&mut a);
    assert_eq!(done, Err(clipboard::ROWS_CLASH.to_owned()));
    let d = a.store.document_mut(other).unwrap();
    assert!(patterns(d, seq, lane).is_empty());
}
