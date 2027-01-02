//! A trimmed MIDI region in the editors, on a real session: a note its end
//! cuts is as long as it is heard, a note it hides is there to see and not
//! to edit, and growing the region says what it removed.

use std::collections::HashSet;
use std::sync::Arc;

use vizdaw_app::arrangement::{MeterBars, Point, Rect, TimeAxis};
use vizdaw_app::clipboard::EditPane;
use vizdaw_app::editor::{DetailEditorKind, DetailSlot, EditorTarget, Snap};
use vizdaw_app::piano_roll::{
    NoteDrag, NoteZone, PitchAxis, RollGeometry, RollHit, a11y_label, targets,
};
use vizdaw_app::session::DocSession;
use vizdaw_app::{DocumentModel, list::ListColumn};
use vizdaw_ffi::Session;
use vizdaw_ffi::edit::{EditCommand, EventEdit, LaneRef, RegionEdit};
use vizdaw_ffi::events::{EventKindRow, EventRow};
use vizdaw_ffi::selection::SelectionRow;
use vizdaw_ffi::tracks::TrackKindRow;

const Q: i64 = 15_360;
const BAR: i64 = 4 * Q;
const HIDDEN: &str = "These notes are hidden by the region's edge.";
const REMOVED: &str = "1 note hidden by the trim was removed.";

struct Song {
    m: DocumentModel,
    key: LaneRef,
    region: u64,
}

/// Two bars trimmed to one: 60 on beat 3, four beats long, which the end
/// cuts to two; 62 on beat 2; 64 in bar 2, hidden.
fn song() -> Song {
    let session = Session::new_empty().unwrap();
    let seq = session.snapshot().unwrap().sequences[0].id;
    session.new_track(seq, TrackKindRow::Midi, None).unwrap();
    let mut m = DocumentModel::new(session as Arc<dyn DocSession>).unwrap();
    let lane = m
        .lane_rows(seq)
        .iter()
        .find(|r| r.kind == TrackKindRow::Midi)
        .unwrap()
        .id;
    let note = |tick: i64, pitch: u8, duration: i64| EventRow {
        pitch,
        velocity: 0x8000,
        duration,
        ..EventRow::blank(0, tick, EventKindRow::Note)
    };
    let events = vec![
        note(2 * Q, 60, 4 * Q),
        note(Q, 62, Q),
        note(BAR + 2 * Q, 64, Q),
    ];
    assert!(m.edit(EditCommand::Region {
        edit: RegionEdit::Insert {
            seq,
            lane,
            tick: 0,
            length: 2 * BAR,
            name: None,
            events,
        },
    }));
    let region = m.blocks(lane)[0].region.unwrap();
    let mut s = Song {
        m,
        key: LaneRef { seq, lane },
        region,
    };
    assert!(s.m.edit(s.trim(BAR)));
    s
}

impl Song {
    fn trim(&self, length: i64) -> EditCommand {
        EditCommand::Region {
            edit: RegionEdit::Trim {
                region: self.region,
                start: 0,
                length,
            },
        }
    }

    fn notes(&self) -> Vec<EventRow> {
        self.m
            .lane_events(self.key.seq, self.key.lane)
            .iter()
            .filter(|e| e.kind == EventKindRow::Note)
            .cloned()
            .collect()
    }

    fn note(&self, pitch: u8) -> EventRow {
        self.notes().into_iter().find(|n| n.pitch == pitch).unwrap()
    }

    /// `(tick, pitch, length)` of the notes not hidden.
    fn heard(&self) -> Vec<(i64, u8, i64)> {
        self.notes()
            .iter()
            .filter(|n| !n.hidden)
            .map(|n| (n.tick, n.pitch, n.duration))
            .collect()
    }

    fn select(&mut self, pitches: &[u8]) {
        let events = pitches.iter().map(|p| self.note(*p).id).collect();
        self.m.set_selection(SelectionRow {
            time_range: None,
            lanes: vec![self.key],
            events,
        });
    }

    fn open(&mut self, kind: DetailEditorKind) {
        let target = EditorTarget::Lane {
            seq: self.key.seq,
            lane: self.key.lane,
        };
        self.m.open_detail(target, Some(kind));
        self.m.set_edit_pane(EditPane::Detail(DetailSlot::Pane));
    }

    fn selected(&self) -> Vec<u8> {
        let ids = &self.m.selection().events;
        self.notes()
            .iter()
            .filter(|n| ids.contains(&n.id))
            .map(|n| n.pitch)
            .collect()
    }
}

#[test]
fn a_row_has_the_heard_length_and_says_hidden() {
    let mut s = song();
    let rows: Vec<_> = s
        .notes()
        .iter()
        .map(|n| (n.pitch, n.duration, n.hidden))
        .collect();
    assert_eq!(rows, [(62, Q, false), (60, 2 * Q, false), (64, Q, true)]);
    // The Drum Grid's rows too.
    assert!(s.m.mark_drum_lane(s.key.seq, s.key.lane, true));
    s.open(DetailEditorKind::DrumGrid);
    let mut hits: Vec<_> = s.m.drum_lanes()[0]
        .rows
        .iter()
        .flat_map(|r| r.hits.iter().map(|h| (h.tick, h.duration, h.hidden)))
        .collect();
    hits.sort_unstable();
    assert_eq!(
        hits,
        [(Q, Q, false), (2 * Q, 2 * Q, false), (BAR + 2 * Q, Q, true)]
    );
}

#[test]
fn a_hidden_note_cannot_be_grabbed() {
    let mut s = song();
    s.open(DetailEditorKind::PianoRoll);
    let time = TimeAxis::new(96., 0);
    let pitch = PitchAxis::new(10., 0.);
    let lanes = s.m.roll_lane_notes();
    let at = |tick: i64, p: u8| Point {
        x: time.x(tick),
        y: pitch.center(p),
    };
    let hit = |tick: i64, p: u8| RollGeometry::hit(at(tick, p), &lanes, None, &time, &pitch);
    assert!(matches!(hit(BAR + 2 * Q + 10, 64), RollHit::Empty { .. }));
    // The cut note ends at the region's end, and there is its end zone.
    assert!(matches!(hit(BAR + 10, 60), RollHit::Empty { .. }));
    assert!(matches!(hit(BAR - 10, 60), RollHit::Note(n) if n.zone == NoteZone::End));
    // Neither the band nor the eraser finds the hidden one.
    let all = Rect {
        x: 0.,
        y: 0.,
        width: 10_000.,
        height: 1_280.,
    };
    assert_eq!(RollGeometry::notes_in(&all, &lanes, &time, &pitch).len(), 2);
    let crossed = RollGeometry::crossed(at(0, 64), at(3 * BAR, 64), &lanes, &time, &pitch);
    assert!(crossed.is_empty());
    let hidden = s.note(64);
    let label = a11y_label(&hidden, None, &MeterBars::new(&[]));
    assert!(label.ends_with(", hidden"), "{label}");
    // Nor a drag of a selected note, or a stroke of the expression pane.
    let picked: HashSet<u64> = s.notes().iter().map(|n| n.id).collect();
    let cut = s.note(60).id;
    let dragged = NoteDrag::events(cut, &picked, &lanes);
    assert_eq!(dragged, [cut, s.note(62).id]);
    assert_eq!(targets(&s.notes(), BAR, 2 * BAR, &HashSet::new()), [cut]);
}

#[test]
fn select_all_leaves_the_hidden_notes_out() {
    let mut s = song();
    s.open(DetailEditorKind::PianoRoll);
    assert!(s.m.select_all_in_pane());
    assert_eq!(s.selected(), [62, 60]);
    s.open(DetailEditorKind::List);
    assert!(s.m.select_all_in_pane());
    assert_eq!(s.selected(), [62, 60]);
    s.open(DetailEditorKind::StripChart);
    assert!(s.m.select_all_in_pane());
    assert_eq!(s.selected(), [62, 60]);
    assert!(s.m.mark_drum_lane(s.key.seq, s.key.lane, true));
    s.open(DetailEditorKind::DrumGrid);
    assert!(s.m.select_all_in_pane());
    assert_eq!(s.selected(), [62, 60]);
}

/// A drag of a cut note's end measures from where it is drawn.
#[test]
fn the_dragged_end_lands_under_the_pointer() {
    let mut s = song();
    let snap = Snap {
        enabled: false,
        ..Snap::default()
    };
    let cut = s.note(60);
    let drag = NoteDrag::new(
        NoteZone::End,
        cut.clone(),
        s.key,
        vec![cut.id],
        60,
        60,
        false,
    );
    let by = |d: i64| drag.command(d, 0., 10., &snap, &[]);
    assert!(s.m.begin_gesture(drag.label(), vec![(s.key.seq, s.key.lane)]));
    // Out past the region's end, then in: nothing is said on the way.
    s.m.update_gesture(by(3 * Q));
    assert_eq!(s.m.status(), None);
    assert_eq!(s.heard(), [(Q, 62, Q), (2 * Q, 60, 5 * Q)]);
    s.m.update_gesture(by(-Q));
    s.m.end_gesture(by(-Q));
    assert_eq!(s.heard(), [(Q, 62, Q), (2 * Q, 60, Q)]);
    assert!(s.note(64).hidden);
    assert_eq!(s.m.status(), None);
}

/// The region's edge, dragged out: what it removed is said at the end.
#[test]
fn growing_by_the_handle_says_what_it_removed() {
    let mut s = song();
    let lanes = vec![(s.key.seq, s.key.lane)];
    assert!(s.m.begin_gesture("Trim Region", lanes));
    s.m.update_gesture(Some(s.trim(2 * BAR)));
    assert_eq!(s.m.status(), None);
    s.m.end_gesture(Some(s.trim(3 * BAR)));
    assert_eq!(s.m.status(), Some(REMOVED));
    assert_eq!(s.heard(), [(Q, 62, Q), (2 * Q, 60, 2 * Q)]);
    assert_eq!(s.notes().len(), 2);
}

#[test]
fn a_start_typed_in_the_list_keeps_the_heard_length() {
    let mut s = song();
    s.open(DetailEditorKind::List);
    let id = |s: &Song, pitch: u8| {
        let note = s.note(pitch).id;
        let rows = s.m.list_rows();
        rows.iter()
            .find(|r| r.event().is_some_and(|e| e.id == note))
            .unwrap()
            .id()
            .to_owned()
    };
    let cut = id(&s, 60);
    assert!(s.m.list_commit("1.1", &cut, ListColumn::Position));
    assert_eq!(s.heard(), [(0, 60, 2 * Q), (Q, 62, Q)]);
    // The hidden one is refused.
    let hidden = id(&s, 64);
    s.m.list_commit("1.1", &hidden, ListColumn::Position);
    assert_eq!(s.m.status(), Some(HIDDEN));
    assert_eq!(s.note(64).tick, BAR + 2 * Q);
}

#[test]
fn copies_are_as_long_as_heard_and_leave_hidden_notes_out() {
    // Duplicate.
    let mut s = song();
    s.select(&[60, 64]);
    assert!(s.m.duplicate_selection(), "{:?}", s.m.status());
    assert_eq!(
        s.heard(),
        [(Q, 62, Q), (2 * Q, 60, 2 * Q), (BAR, 60, 2 * Q)]
    );
    // Cut and Paste.
    let mut s = song();
    s.select(&[60, 64]);
    assert!(s.m.cut_selection());
    assert_eq!(s.heard(), [(Q, 62, Q)]);
    assert!(s.note(64).hidden, "a hidden note is not cut");
    s.m.select_track(s.key.lane, false);
    assert!(s.m.paste_clip(), "{:?}", s.m.status());
    assert_eq!(s.heard(), [(0, 60, 2 * Q), (Q, 62, Q)]);
    // Only hidden ones: nothing, and why.
    let mut s = song();
    s.select(&[64]);
    for run in [
        DocumentModel::copy_selection,
        DocumentModel::cut_selection,
        DocumentModel::duplicate_selection,
    ] {
        assert!(!run(&mut s.m));
        assert_eq!(s.m.status(), Some(HIDDEN));
    }
    assert!(!s.m.can_paste());
    // A region brings all it owns.
    let mut s = song();
    let region = s.region;
    s.m.set_selection(SelectionRow {
        time_range: None,
        lanes: vec![s.key],
        events: vec![region],
    });
    assert!(s.m.duplicate_selection());
    assert_eq!(s.notes().len(), 6);
    assert_eq!(s.notes().iter().filter(|n| n.hidden).count(), 2);
}

#[test]
fn an_edit_of_only_hidden_notes_says_why() {
    let mut s = song();
    let events = vec![s.note(64).id];
    let label = s.m.snapshot().undo_label.clone();
    assert!(!s.m.edit(EditCommand::Event {
        edit: EventEdit::Resize { events, delta: Q },
    }));
    assert_eq!(s.m.status(), Some(HIDDEN));
    assert_eq!(s.m.snapshot().undo_label, label);
}
