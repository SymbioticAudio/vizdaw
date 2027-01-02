//! Swift `ArrangementLayoutTests` (hit testing and block drags) and the
//! drag cases of `ArrangementViewTests`, played against the model: the
//! tool machine, the hit test and the block drag together.

mod support;

use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

use support::{FakeSession, block_row, editor_fake, lane_row};
use vizdaw_app::DocumentModel;
use vizdaw_app::arrangement::{
    ArrangementFrame, ArrangementHit, BlockDrag, BlockDragState, Carries, Geometry, MachineEvent,
    Modifiers, Point, TimeAxis, ToolMachine, hit_test,
};
use vizdaw_app::editor::Snap;
use vizdaw_ffi::VizError;
use vizdaw_ffi::blocks::{BlockKind, BlockRow};
use vizdaw_ffi::edit::{EditCommand, EventEdit, LaneRef, RegionEdit};
use vizdaw_ffi::events::{EventKindRow, EventRow, MeterEntryRow};
use vizdaw_ffi::tracks::{AUDIO_ON_MIDI, MIDI_ON_AUDIO};
use vizdaw_ffi::{LaneInputRow, LaneRow, TrackKindRow};

const Q: i64 = 15_360;
const BAR: i64 = 4 * Q;
const FOUR_FOUR: [MeterEntryRow; 1] = [MeterEntryRow {
    tick: 0,
    num: 4,
    den: 4,
    sharps: 0,
    minor: false,
}];

const A: LaneRef = LaneRef { seq: 3, lane: 30 };
const B: LaneRef = LaneRef { seq: 3, lane: 31 };

fn p(x: f32, y: f32) -> Point {
    Point { x, y }
}

fn reference(start: i64, end: i64, ids: &[u64]) -> BlockRow {
    BlockRow {
        kind: BlockKind::Reference,
        label: Some("Groove".into()),
        ref_seq: Some(2),
        ..block_row(start, end, ids)
    }
}

fn row(id: u64, tick: i64) -> EventRow {
    EventRow {
        pitch: 60,
        velocity: 0x8000,
        duration: Q,
        ..EventRow::blank(id, tick, EventKindRow::Note)
    }
}

fn mv(events: &[u64], delta: i64, to_lane: Option<LaneRef>) -> EditCommand {
    EditCommand::Event {
        edit: EventEdit::Move {
            events: events.to_vec(),
            delta,
            to_lane,
        },
    }
}

fn region_mv(regions: &[u64], delta: i64, to_lane: Option<LaneRef>) -> EditCommand {
    EditCommand::Region {
        edit: RegionEdit::Move {
            regions: regions.to_vec(),
            delta,
            to_lane,
        },
    }
}

fn axis() -> TimeAxis {
    TimeAxis::new(384., 0)
}

// MARK: ArrangementLayoutTests

#[test]
fn hitting_prefers_the_topmost_block() {
    let rows = vec![
        (
            30,
            vec![
                block_row(0, 2 * BAR, &[1, 2]),
                reference(BAR, 2 * BAR, &[9]),
            ],
        ),
        (31, vec![]),
    ];
    let g = Geometry::default();
    assert_eq!(
        hit_test(&g, &axis(), &rows, p(200., 10.)),
        ArrangementHit::Block { lane: 30, index: 1 }
    );
    assert_eq!(
        hit_test(&g, &axis(), &rows, p(10., 60.)),
        ArrangementHit::Empty {
            lane: Some(31),
            tick: 3_840
        }
    );
    assert_eq!(
        hit_test(&g, &axis(), &rows, p(10., 500.)),
        ArrangementHit::Empty {
            lane: None,
            tick: 3_840
        }
    );
}

#[test]
fn drag_delta_snaps_the_block_start() {
    // 1000 ticks per point: 15 points is 15 000 ticks.
    let axis = TimeAxis::new(1_000., 0);
    assert_eq!(
        BlockDrag::delta(&axis, 0, 15., 1_000, &Snap::default(), &FOUR_FOUR),
        14_360
    );
    let off = Snap {
        enabled: false,
        ..Snap::default()
    };
    assert_eq!(
        BlockDrag::delta(&axis, 0, 15., 1_000, &off, &FOUR_FOUR),
        15_000
    );
}

#[test]
fn moves_stay_in_their_lane_or_merge_into_another() {
    assert_eq!(
        BlockDrag::command(&[1], &[], A, A, 0, false, Carries::Events),
        None
    );
    assert_eq!(
        BlockDrag::command(&[1], &[], A, A, Q, false, Carries::Events),
        Some(mv(&[1], Q, None))
    );
    assert_eq!(
        BlockDrag::command(&[1], &[], A, B, 0, false, Carries::Events),
        Some(mv(&[1], 0, Some(B)))
    );
}

#[test]
fn option_copies_shifted_rows_into_the_target_lane() {
    let rows = [row(1, 0), row(2, Q), row(3, 5 * BAR)];
    let cmd = BlockDrag::command(&[1, 2], &rows, A, B, BAR, true, Carries::Events);
    let Some(EditCommand::Event {
        edit: EventEdit::Insert { seq, lane, events },
    }) = cmd
    else {
        panic!("expected an insert, got {cmd:?}");
    };
    assert_eq!((seq, lane), (3, 31));
    let ticks: Vec<_> = events.iter().map(|e| e.tick).collect();
    assert_eq!(ticks, [BAR, BAR + Q]);
    assert_eq!(BlockDrag::label(true, false), "Copy Block");
    assert_eq!(BlockDrag::label(false, false), "Move Block");
}

#[test]
fn option_copies_in_the_same_lane_duplicate_the_shifted_events() {
    let rows = [row(1, 0), row(2, Q), row(3, 5 * BAR)];
    assert_eq!(
        BlockDrag::command(&[1, 2], &rows, A, A, BAR, true, Carries::Events),
        Some(EditCommand::Event {
            edit: EventEdit::Duplicate {
                events: vec![1, 2],
                ticks: BAR,
                semitones: 0
            }
        })
    );
    assert_eq!(
        BlockDrag::command(&[1, 2], &rows, A, A, 0, true, Carries::Events),
        None
    );
    assert_eq!(
        BlockDrag::command(&[9], &rows, A, A, BAR, true, Carries::Events),
        None
    );
}

#[test]
fn dragging_a_selected_block_carries_the_other_selected_blocks_of_its_lane() {
    let lane = [
        block_row(0, BAR, &[1, 2]),
        block_row(2 * BAR, 3 * BAR, &[3]),
        block_row(4 * BAR, 5 * BAR, &[4]),
    ];
    let selected: HashSet<u64> = [1, 2, 4].into();
    assert_eq!(BlockDrag::events(&lane[0], &lane, &selected), [1, 2, 4]);
    assert_eq!(BlockDrag::events(&lane[1], &lane, &selected), [3]);
}

// MARK: ArrangementViewTests, as model tests

/// Song's rows: Groove (30) is row 0, Chords (31) row 1; the Chords block
/// spans x 0–160 at the default zoom.
const ON_CHORDS: Point = Point { x: 50., y: 70. };

/// What the arrangement canvas does with the pointer: the machine's
/// events, hit tested, become a block drag (clicks are the canvas's own).
struct Canvas {
    machine: ToolMachine<ArrangementHit>,
    drag: Option<BlockDragState>,
    frame: ArrangementFrame,
    /// The serial of the last gesture this canvas opened.
    own: Option<u64>,
}

impl Canvas {
    fn new() -> Self {
        Canvas {
            machine: ToolMachine::new(),
            drag: None,
            frame: ArrangementFrame {
                geometry: Geometry::default(),
                axis: axis(),
            },
            own: None,
        }
    }

    fn handle(&mut self, m: &mut DocumentModel, events: Vec<MachineEvent<ArrangementHit>>) {
        let idle = self.drag.is_none();
        m.block_drag_events(&mut self.drag, &events, &self.frame);
        if idle && self.drag.is_some() {
            self.own = m.gesture_serial().or(self.own);
        }
    }

    fn down(&mut self, m: &mut DocumentModel, at: Point, modifiers: Modifiers) {
        let rows: Vec<(u64, Arc<[BlockRow]>)> =
            m.lanes().iter().map(|l| (l.id, m.blocks(l.id))).collect();
        let hit = hit_test(&self.frame.geometry, &self.frame.axis, &rows, at);
        let fx = self.machine.down(hit, at, 1, modifiers);
        self.handle(m, fx);
    }

    fn drag(&mut self, m: &mut DocumentModel, to: Point, modifiers: Modifiers) {
        let fx = self.machine.drag(to, modifiers);
        self.handle(m, fx);
    }

    fn up(&mut self, m: &mut DocumentModel, at: Point, modifiers: Modifiers) {
        let fx = self.machine.up(at, modifiers);
        self.handle(m, fx);
    }

    /// Escape: also aborts a drag whose final edit waits on Busy.
    fn cancel(&mut self, m: &mut DocumentModel) {
        m.cancel_block_drag(&mut self.machine, &mut self.drag, self.own, &self.frame);
    }
}

fn arrangement() -> (Arc<FakeSession>, DocumentModel, Canvas) {
    let f = Arc::new(editor_fake());
    let m = DocumentModel::new(f.clone()).unwrap();
    f.clear_calls();
    (f, m, Canvas::new())
}

const NONE: Modifiers = Modifiers::NONE;
const OPTION: Modifiers = Modifiers::OPTION;

#[test]
fn a_plain_move_is_one_begin_end_pair() {
    let (f, mut m, mut v) = arrangement();
    v.down(&mut m, ON_CHORDS, NONE);
    v.drag(&mut m, p(300., 70.), NONE);
    v.up(&mut m, p(300., 70.), NONE);
    assert_eq!(
        f.calls(),
        ["begin_edit(Move Block)", "edit_gesture", "end_edit"]
    );
    let last = f.gesture_edits().last().cloned();
    let Some(EditCommand::Event {
        edit:
            EventEdit::Move {
                events,
                delta,
                to_lane,
            },
    }) = last
    else {
        panic!("expected a move, got {:?}", f.gesture_edits());
    };
    assert!(events == [1] && delta > 0 && to_lane.is_none());
    assert!(!m.gesture_open());
    assert_eq!(m.snapshot().undo_label.as_deref(), Some("Move Block"));
}

#[test]
fn an_option_drag_copies_into_the_target_lane() {
    let (f, mut m, mut v) = arrangement();
    v.down(&mut m, ON_CHORDS, OPTION);
    v.drag(&mut m, p(300., 20.), OPTION);
    v.up(&mut m, p(300., 20.), OPTION);
    assert_eq!(
        f.calls(),
        ["begin_edit(Copy Block)", "edit_gesture", "end_edit"]
    );
    let last = f.gesture_edits().last().cloned();
    let Some(EditCommand::Event {
        edit: EventEdit::Insert { seq, lane, events },
    }) = last
    else {
        panic!("expected an insert, got {:?}", f.gesture_edits());
    };
    assert_eq!((seq, lane), (3, 30));
    assert!(events.len() == 1 && events[0].tick > 0);
}

#[test]
fn a_drag_onto_another_row_merges_into_its_lane() {
    let (f, mut m, mut v) = arrangement();
    v.down(&mut m, ON_CHORDS, NONE);
    v.drag(&mut m, p(50., 20.), NONE);
    v.up(&mut m, p(50., 20.), NONE);
    assert_eq!(
        f.calls(),
        ["begin_edit(Move Block)", "edit_gesture", "end_edit"]
    );
    assert_eq!(f.gesture_edits(), [mv(&[1], 0, Some(A))]);
}

#[test]
fn escape_mid_drag_leaves_no_change() {
    let (f, mut m, mut v) = arrangement();
    v.down(&mut m, ON_CHORDS, NONE);
    v.drag(&mut m, p(300., 70.), NONE);
    v.cancel(&mut m);
    v.up(&mut m, p(300., 70.), NONE);
    assert_eq!(
        f.calls(),
        ["begin_edit(Move Block)", "edit_gesture", "abort_edit"]
    );
    assert!(!m.gesture_open());
    assert_eq!(m.snapshot().undo_label, None);
}

#[test]
fn option_pressed_mid_drag_does_not_turn_a_move_into_a_copy() {
    let (f, mut m, mut v) = arrangement();
    v.down(&mut m, ON_CHORDS, NONE);
    v.drag(&mut m, p(300., 70.), NONE);
    v.drag(&mut m, p(300., 20.), OPTION);
    v.up(&mut m, p(300., 20.), OPTION);
    let calls = f.calls();
    assert_eq!(calls.first().unwrap(), "begin_edit(Move Block)");
    assert_eq!(calls.last().unwrap(), "end_edit");
    for e in f.gesture_edits() {
        assert!(
            matches!(
                e,
                EditCommand::Event {
                    edit: EventEdit::Move { .. }
                }
            ),
            "expected only moves, got {e:?}"
        );
    }
    let Some(EditCommand::Event {
        edit: EventEdit::Move { to_lane, .. },
    }) = f.gesture_edits().last().cloned()
    else {
        panic!("no move");
    };
    assert_eq!(to_lane, Some(A));
}

#[test]
fn escape_aborts_a_final_edit_still_pending_on_busy() {
    let (f, mut m, mut v) = arrangement();
    v.down(&mut m, ON_CHORDS, NONE);
    v.drag(&mut m, p(300., 70.), NONE);
    assert!(m.gesture_open());
    f.fail_next(
        "edit_gesture",
        VizError::Busy {
            message: "busy".into(),
        },
    );
    v.up(&mut m, p(600., 70.), NONE);
    assert!(
        m.gesture().unwrap().finishing,
        "the final edit waits for the plugin timer"
    );
    v.cancel(&mut m);
    assert!(!m.gesture_open());
    assert_eq!(f.calls().last().unwrap(), "abort_edit");
    assert!(!f.calls().iter().any(|c| c == "end_edit"));
}

#[test]
fn a_drag_watches_its_source_and_target_lanes() {
    let (f, mut m, mut v) = arrangement();
    let lanes = |m: &DocumentModel| m.gesture().unwrap().lanes.clone();
    let both: BTreeSet<_> = [(3, 31), (3, 30)].into();
    let chords: BTreeSet<_> = [(3, 31)].into();
    v.down(&mut m, ON_CHORDS, NONE);
    v.drag(&mut m, p(300., 20.), NONE);
    assert_eq!(lanes(&m), both, "begun straight onto the Groove row");
    v.drag(&mut m, p(300., 70.), NONE);
    assert_eq!(lanes(&m), chords);
    v.drag(&mut m, p(300., 20.), NONE);
    assert_eq!(lanes(&m), both);
    let mut s = f.snap();
    s.version += 1;
    s.lane_revs.retain(|r| r.lane != 30);
    f.set_idle(Some(s));
    m.idle();
    assert!(
        !m.gesture_open(),
        "the target lane vanished: the drag is aborted"
    );
    assert_eq!(f.calls().last().unwrap(), "abort_edit");
}

// Beyond the Swift suites.

#[test]
fn only_the_arrow_drags_blocks() {
    let (f, mut m, mut v) = arrangement();
    m.set_tool(vizdaw_app::editor::Tool::Eraser);
    v.down(&mut m, ON_CHORDS, NONE);
    v.drag(&mut m, p(300., 70.), NONE);
    v.up(&mut m, p(300., 70.), NONE);
    assert!(f.calls().is_empty());
}

#[test]
fn a_drag_from_empty_space_opens_nothing() {
    let (f, mut m, mut v) = arrangement();
    v.down(&mut m, p(400., 70.), NONE);
    v.drag(&mut m, p(500., 70.), NONE);
    v.up(&mut m, p(500., 70.), NONE);
    assert!(f.calls().is_empty());
}

// Slice s88 Task 14a (owner bug B-002): a region goes only on a track of
// its kind. Over a track of another kind a drag shows no drop target (the
// blocks stay put); a release there sends the drop, which the core refuses
// with one sentence, and that sentence is the status.

/// A track row as a routed track of `kind` shows it: an audio track has
/// an output path, a MIDI or instrument track a MIDI input (not blank).
fn routed(row: &mut LaneRow, kind: TrackKindRow) {
    row.kind = kind;
    if kind == TrackKindRow::Audio {
        row.audio_out = Some(7);
    } else {
        row.input = Some(LaneInputRow::Midi {
            port: None,
            channel: None,
        });
    }
}

/// The arrangement with Groove (30) a routed track of kind `groove` and
/// Chords (31) of kind `chords`, Chords' one event (1) being a `event`
/// row.
fn kinds(
    groove: TrackKindRow,
    chords: TrackKindRow,
    event: EventKindRow,
) -> (Arc<FakeSession>, DocumentModel, Canvas) {
    with_groove(chords, event, |g| routed(g, groove))
}

/// [`kinds`] with Groove's row as `groove` makes it.
fn with_groove(
    chords: TrackKindRow,
    event: EventKindRow,
    groove: impl FnOnce(&mut LaneRow),
) -> (Arc<FakeSession>, DocumentModel, Canvas) {
    let f = Arc::new(editor_fake());
    let mut lanes = f.lanes_of(3);
    groove(&mut lanes[0]);
    routed(&mut lanes[1], chords);
    f.set_lanes(3, lanes);
    f.set_events(
        3,
        31,
        vec![EventRow {
            duration: BAR,
            ..EventRow::blank(1, 0, event)
        }],
    );
    let m = DocumentModel::new(f.clone()).unwrap();
    f.clear_calls();
    (f, m, Canvas::new())
}

fn to_groove(e: &EditCommand) -> bool {
    match e {
        EditCommand::Event {
            edit: EventEdit::Move { to_lane, .. },
        } => *to_lane == Some(A),
        EditCommand::Event {
            edit: EventEdit::Insert { lane, .. },
        } => *lane == A.lane,
        EditCommand::Region {
            edit: RegionEdit::Move { to_lane, .. } | RegionEdit::Copy { to_lane, .. },
        } => *to_lane == Some(A),
        _ => false,
    }
}

/// Drags Chords' block onto Groove's row and back, then releases on Groove
/// with the core refusing `sentence`.
fn drag_onto_groove_refused(
    f: &FakeSession,
    m: &mut DocumentModel,
    v: &mut Canvas,
    modifiers: Modifiers,
    sentence: &str,
) {
    v.down(m, ON_CHORDS, modifiers);
    v.drag(m, p(300., 20.), modifiers);
    assert!(
        !f.gesture_edits().iter().any(to_groove),
        "no drop target on Groove: {:?}",
        f.gesture_edits()
    );
    v.drag(m, p(300., 70.), modifiers);
    v.drag(m, p(300., 20.), modifiers);
    assert!(!f.gesture_edits().iter().any(to_groove));
    f.fail_next(
        "edit_gesture",
        VizError::Model {
            message: sentence.into(),
        },
    );
    let sent = f.calls().len();
    v.up(m, p(300., 20.), modifiers);
    assert_eq!(
        f.calls()[sent..],
        ["edit_gesture refused", "abort_edit"],
        "the drop goes to the core, which refuses it"
    );
    assert!(!m.gesture_open());
    assert_eq!(m.status(), Some(sentence));
    assert_eq!(f.calls().last().unwrap(), "abort_edit");
    assert!(!f.calls().iter().any(|c| c == "end_edit"));
}

#[test]
fn a_midi_block_shows_no_target_on_an_audio_track() {
    for modifiers in [NONE, OPTION] {
        let (f, mut m, mut v) = kinds(TrackKindRow::Audio, TrackKindRow::Midi, EventKindRow::Note);
        drag_onto_groove_refused(&f, &mut m, &mut v, modifiers, MIDI_ON_AUDIO);
    }
    // An instrument track takes it.
    let (f, mut m, mut v) = kinds(
        TrackKindRow::Instrument,
        TrackKindRow::Midi,
        EventKindRow::Note,
    );
    v.down(&mut m, ON_CHORDS, NONE);
    v.drag(&mut m, p(50., 20.), NONE);
    v.up(&mut m, p(50., 20.), NONE);
    assert_eq!(f.gesture_edits(), [mv(&[1], 0, Some(A))]);
}

#[test]
fn an_audio_region_shows_no_target_on_a_midi_or_instrument_track() {
    for groove in [TrackKindRow::Midi, TrackKindRow::Instrument] {
        for modifiers in [NONE, OPTION] {
            let (f, mut m, mut v) = kinds(groove, TrackKindRow::Audio, EventKindRow::AudioRegion);
            drag_onto_groove_refused(&f, &mut m, &mut v, modifiers, AUDIO_ON_MIDI);
        }
    }
    // An audio track takes it: an audio region's block is a region, so
    // the drag is a region move.
    let (f, mut m, mut v) = kinds(
        TrackKindRow::Audio,
        TrackKindRow::Audio,
        EventKindRow::AudioRegion,
    );
    v.down(&mut m, ON_CHORDS, NONE);
    v.drag(&mut m, p(50., 20.), NONE);
    v.up(&mut m, p(50., 20.), NONE);
    assert_eq!(f.gesture_edits(), [region_mv(&[1], 0, Some(A))]);
    assert_eq!(m.snapshot().undo_label.as_deref(), Some("Move Region"));
}

// Fix round 1.

/// A blank track (no input, destination or output, nothing on it) takes
/// either kind; one holding notes refuses audio.
#[test]
fn a_blank_track_takes_a_block_of_either_kind() {
    for event in [EventKindRow::AudioRegion, EventKindRow::Note] {
        let chords = if event == EventKindRow::Note {
            TrackKindRow::Midi
        } else {
            TrackKindRow::Audio
        };
        for modifiers in [NONE, OPTION] {
            let (f, mut m, mut v) = with_groove(chords, event, |_| {});
            v.down(&mut m, ON_CHORDS, modifiers);
            v.drag(&mut m, p(50., 20.), modifiers);
            v.up(&mut m, p(50., 20.), modifiers);
            assert!(
                f.gesture_edits().iter().any(to_groove),
                "{event:?} {modifiers:?}: {:?}",
                f.gesture_edits()
            );
            assert_eq!(f.calls().last().unwrap(), "end_edit");
        }
    }
    let (f, mut m, mut v) = with_groove(TrackKindRow::Audio, EventKindRow::AudioRegion, |g| {
        g.midi_event_count = 2;
    });
    drag_onto_groove_refused(&f, &mut m, &mut v, NONE, AUDIO_ON_MIDI);
}

/// Minor 1: the kinds are the drag's own, read when it began. Once a move
/// has taken the events off Chords (as passing over another track does),
/// an audio track still shows no target.
#[test]
fn a_drag_keeps_its_kinds_after_its_events_left_the_source_track() {
    let (f, mut m, mut v) = kinds(TrackKindRow::Audio, TrackKindRow::Midi, EventKindRow::Note);
    v.down(&mut m, ON_CHORDS, NONE);
    v.drag(&mut m, p(300., 70.), NONE);
    assert_eq!(f.calls().last().unwrap(), "edit_gesture");
    // The events are elsewhere now: Chords reads empty.
    f.set_events(3, 31, vec![]);
    let mut s = f.snap();
    s.version += 1;
    for r in &mut s.lane_revs {
        r.rev += 1;
    }
    f.set_idle(Some(s));
    m.idle();
    assert!(m.gesture_open());
    assert!(m.shown_lane_events(31).is_empty());
    v.drag(&mut m, p(300., 20.), NONE);
    assert!(
        !f.gesture_edits().iter().any(to_groove),
        "{:?}",
        f.gesture_edits()
    );
}

/// Puts another view's gesture in place of the drag's.
fn replaced(m: &mut DocumentModel) {
    assert!(m.cancel_gesture());
    assert!(m.begin_gesture("Other", vec![(3, 31)]));
}

#[test]
fn a_late_release_never_ends_another_gesture() {
    let (f, mut m, mut v) = arrangement();
    v.down(&mut m, ON_CHORDS, NONE);
    v.drag(&mut m, p(300., 70.), NONE);
    replaced(&mut m);
    f.clear_calls();
    v.drag(&mut m, p(400., 20.), NONE);
    v.up(&mut m, p(400., 20.), NONE);
    assert!(f.calls().is_empty(), "{:?}", f.calls());
    let g = m.gesture().unwrap();
    assert_eq!((g.label.as_str(), g.finishing), ("Other", false));
    assert_eq!(g.lanes, BTreeSet::from([(3, 31)]), "its tracks are its own");
}

#[test]
fn a_block_drag_ends_when_another_sequence_is_shown() {
    let (f, mut m, mut v) = arrangement();
    v.down(&mut m, ON_CHORDS, NONE);
    v.drag(&mut m, p(300., 70.), NONE);
    m.select(Some(2));
    let sent = f.gesture_edits().len();
    v.up(&mut m, p(300., 20.), NONE);
    assert_eq!(f.gesture_edits().len(), sent);
    assert!(!m.gesture_open());
    assert_eq!(f.calls().last().unwrap(), "abort_edit");
}

/// A move with another sequence shown cancels the drag's own gesture and
/// drops the drag: its tracks are not rewritten, and the release sends
/// nothing more.
#[test]
fn a_move_on_another_sequence_drops_the_drag() {
    let (f, mut m, mut v) = arrangement();
    v.down(&mut m, ON_CHORDS, NONE);
    v.drag(&mut m, p(300., 70.), NONE);
    m.select(Some(2));
    let sent = f.gesture_edits().len();
    v.drag(&mut m, p(300., 20.), NONE);
    assert!(!m.gesture_open());
    assert_eq!(f.gesture_edits().len(), sent);
    assert_eq!(f.calls().last().unwrap(), "abort_edit");
    assert!(v.drag.is_none());
    f.clear_calls();
    v.up(&mut m, p(300., 20.), NONE);
    assert!(f.calls().is_empty(), "{:?}", f.calls());
}

/// Escape on the canvas leaves another view's gesture open, and a pending
/// End that is not the canvas's own.
#[test]
fn escape_leaves_another_views_gesture() {
    let (f, mut m, mut v) = arrangement();
    v.down(&mut m, ON_CHORDS, NONE);
    v.drag(&mut m, p(300., 70.), NONE);
    replaced(&mut m);
    f.clear_calls();
    v.cancel(&mut m);
    v.up(&mut m, p(300., 70.), NONE);
    assert!(f.calls().is_empty(), "{:?}", f.calls());
    assert_eq!(m.gesture().unwrap().label, "Other");
    f.fail_next(
        "end_edit",
        VizError::Busy {
            message: "busy".into(),
        },
    );
    m.end_gesture(None);
    assert!(m.gesture().unwrap().finishing);
    v.cancel(&mut m);
    assert!(
        m.gesture()
            .is_some_and(|g| g.label == "Other" && g.finishing)
    );
    assert!(
        !f.calls().iter().any(|c| c == "abort_edit"),
        "{:?}",
        f.calls()
    );
}

// Slice midi-regions Task 9: region boxes move and copy as regions.

/// A MIDI region row `id` over `[tick, tick + length)`.
fn midi_region(id: u64, tick: i64, length: i64) -> EventRow {
    EventRow {
        duration: length,
        ..EventRow::blank(id, tick, EventKindRow::MidiRegion)
    }
}

/// Note `id` at `tick`, owned by `region`.
fn owned(id: u64, tick: i64, region: u64) -> EventRow {
    EventRow {
        region: Some(region),
        ..row(id, tick)
    }
}

/// The arrangement with Chords (31) holding region 5 over bar 1 (owning
/// note 1) and region 6 over bar 3 (owning note 2), as the core gives
/// them: one region block each.
fn two_regions() -> (Arc<FakeSession>, DocumentModel, Canvas) {
    let f = Arc::new(editor_fake());
    f.set_events(
        3,
        31,
        vec![
            midi_region(5, 0, BAR),
            owned(1, 0, 5),
            midi_region(6, 2 * BAR, BAR),
            owned(2, 2 * BAR, 6),
        ],
    );
    let m = DocumentModel::new(f.clone()).unwrap();
    f.clear_calls();
    (f, m, Canvas::new())
}

#[test]
fn dragging_a_region_block_sends_one_region_move() {
    let (f, mut m, mut v) = two_regions();
    let kinds: Vec<_> = m.blocks(31).iter().map(|b| b.kind).collect();
    assert_eq!(kinds, [BlockKind::MidiRegion, BlockKind::MidiRegion]);
    v.down(&mut m, ON_CHORDS, NONE);
    v.drag(&mut m, p(300., 70.), NONE);
    v.up(&mut m, p(300., 70.), NONE);
    assert_eq!(
        f.calls(),
        ["begin_edit(Move Region)", "edit_gesture", "end_edit"]
    );
    let edits = f.gesture_edits();
    let [
        EditCommand::Region {
            edit:
                RegionEdit::Move {
                    regions,
                    delta,
                    to_lane,
                },
        },
    ] = edits.as_slice()
    else {
        panic!("expected one region move, got {edits:?}");
    };
    assert!(regions == &[5] && *delta > 0 && to_lane.is_none());
    assert_eq!(m.snapshot().undo_label.as_deref(), Some("Move Region"));
    // Onto another track: one region move there.
    let (f, mut m, mut v) = two_regions();
    v.down(&mut m, ON_CHORDS, NONE);
    v.drag(&mut m, p(50., 20.), NONE);
    v.up(&mut m, p(50., 20.), NONE);
    assert_eq!(f.gesture_edits(), [region_mv(&[5], 0, Some(A))]);
}

#[test]
fn option_dragging_a_region_block_sends_a_region_copy() {
    let (f, mut m, mut v) = two_regions();
    v.down(&mut m, ON_CHORDS, OPTION);
    v.drag(&mut m, p(50., 20.), OPTION);
    v.up(&mut m, p(50., 20.), OPTION);
    assert_eq!(
        f.calls(),
        ["begin_edit(Copy Region)", "edit_gesture", "end_edit"]
    );
    assert_eq!(
        f.gesture_edits(),
        [EditCommand::Region {
            edit: RegionEdit::Copy {
                regions: vec![5],
                delta: 0,
                to_lane: Some(A),
            },
        }]
    );
    // In its own track: a copy there, never a duplicate of the rows.
    let (f, mut m, mut v) = two_regions();
    v.down(&mut m, ON_CHORDS, OPTION);
    v.drag(&mut m, p(370., 70.), OPTION);
    v.up(&mut m, p(370., 70.), OPTION);
    let edits = f.gesture_edits();
    let [
        EditCommand::Region {
            edit: RegionEdit::Copy {
                regions, to_lane, ..
            },
        },
    ] = edits.as_slice()
    else {
        panic!("expected one region copy, got {edits:?}");
    };
    assert!(regions == &[5] && to_lane.is_none());
    assert_eq!(BlockDrag::label(true, true), "Copy Region");
    assert_eq!(BlockDrag::label(false, true), "Move Region");
}

#[test]
fn dragging_selected_regions_carries_them_all() {
    let (f, mut m, mut v) = two_regions();
    let blocks = m.blocks(31);
    m.select_block(31, &blocks[0], false);
    m.select_block(31, &blocks[1], true);
    assert_eq!(m.selection().events, [5, 6], "the region events");
    f.clear_calls();
    v.down(&mut m, ON_CHORDS, NONE);
    v.drag(&mut m, p(50., 20.), NONE);
    v.up(&mut m, p(50., 20.), NONE);
    assert_eq!(f.gesture_edits(), [region_mv(&[5, 6], 0, Some(A))]);
}

#[test]
fn a_refused_target_says_why_in_the_status_line() {
    for (groove, chords, event, words) in [
        (
            TrackKindRow::Audio,
            TrackKindRow::Midi,
            EventKindRow::MidiRegion,
            MIDI_ON_AUDIO,
        ),
        (
            TrackKindRow::Midi,
            TrackKindRow::Audio,
            EventKindRow::AudioRegion,
            AUDIO_ON_MIDI,
        ),
        (
            TrackKindRow::Audio,
            TrackKindRow::Midi,
            EventKindRow::Note,
            MIDI_ON_AUDIO,
        ),
    ] {
        let (f, mut m, mut v) = kinds(groove, chords, event);
        v.down(&mut m, ON_CHORDS, NONE);
        v.drag(&mut m, p(300., 70.), NONE);
        assert_eq!(m.status(), None, "{event:?}: its own track takes it");
        v.drag(&mut m, p(300., 20.), NONE);
        assert_eq!(m.status(), Some(words), "{event:?}: never silent");
        assert!(!f.gesture_edits().iter().any(to_groove));
        // Back over a track that takes it: the words go.
        v.drag(&mut m, p(300., 70.), NONE);
        assert_eq!(m.status(), None, "{event:?}");
        v.up(&mut m, p(300., 70.), NONE);
        assert_eq!(f.calls().last().unwrap(), "end_edit");
        // Escape over the refusing track: nothing dropped, no words left.
        v.down(&mut m, ON_CHORDS, NONE);
        v.drag(&mut m, p(300., 20.), NONE);
        assert_eq!(m.status(), Some(words));
        v.cancel(&mut m);
        assert_eq!(m.status(), None, "{event:?}: the words go with the drag");
    }
}

// Task 9 fix round 1: Select All carries a region with a reference on the
// same track. An ⌥-drag of them onto another track is one Region Copy
// naming both (the core copies the region's notes and the reference); a
// plain drag is one Event Move, which carries the region's notes.

/// Chords (31) holding region 5 over bar 1 (owning note 1) and a
/// reference (9) over bar 3, everything selected.
fn region_and_reference() -> (Arc<FakeSession>, DocumentModel, Canvas) {
    let f = Arc::new(editor_fake());
    f.set_events(
        3,
        31,
        vec![
            midi_region(5, 0, BAR),
            owned(1, 0, 5),
            EventRow {
                duration: BAR,
                ref_seq: Some(2),
                ..EventRow::blank(9, 2 * BAR, EventKindRow::Reference)
            },
        ],
    );
    f.set_blocks(3, 31, vec![reference(2 * BAR, 3 * BAR, &[9])]);
    let mut m = DocumentModel::new(f.clone()).unwrap();
    assert!(m.arrangement_select_all());
    f.clear_calls();
    (f, m, Canvas::new())
}

#[test]
fn select_all_then_option_drag_of_a_region_and_a_reference_is_one_region_copy() {
    for pressed in [ON_CHORDS, p(330., 70.)] {
        let (f, mut m, mut v) = region_and_reference();
        v.down(&mut m, pressed, OPTION);
        v.drag(&mut m, p(pressed.x, 20.), OPTION);
        v.up(&mut m, p(pressed.x, 20.), OPTION);
        assert_eq!(
            f.calls(),
            ["begin_edit(Copy Region)", "edit_gesture", "end_edit"],
            "pressed at {pressed:?}"
        );
        assert_eq!(
            f.gesture_edits(),
            [EditCommand::Region {
                edit: RegionEdit::Copy {
                    regions: vec![5, 9],
                    delta: 0,
                    to_lane: Some(A),
                },
            }],
            "pressed at {pressed:?}: no insert of a bare region row"
        );
    }
    // A plain drag is one Event Move of both.
    let (f, mut m, mut v) = region_and_reference();
    v.down(&mut m, ON_CHORDS, NONE);
    v.drag(&mut m, p(50., 20.), NONE);
    v.up(&mut m, p(50., 20.), NONE);
    assert_eq!(
        f.calls(),
        ["begin_edit(Move Block)", "edit_gesture", "end_edit"]
    );
    assert_eq!(f.gesture_edits(), [mv(&[5, 9], 0, Some(A))]);
}

#[test]
fn what_a_drag_carries_picks_its_command() {
    use EventKindRow as K;
    assert_eq!(Carries::of(&[K::Note, K::Reference]), Carries::Events);
    assert_eq!(
        Carries::of(&[K::MidiRegion, K::AudioRegion]),
        Carries::Regions
    );
    assert_eq!(Carries::of(&[K::MidiRegion, K::Reference]), Carries::Mixed);
    assert!(Carries::Mixed.region_command(true));
    assert!(!Carries::Mixed.region_command(false));
    assert!(Carries::Regions.region_command(false));
    assert!(!Carries::Events.region_command(true));
    let rows = [row(1, 0)];
    assert_eq!(
        BlockDrag::command(&[5, 1], &rows, A, B, BAR, true, Carries::Mixed),
        Some(EditCommand::Region {
            edit: RegionEdit::Copy {
                regions: vec![5, 1],
                delta: BAR,
                to_lane: Some(B),
            },
        })
    );
}

/// With track 2 of 4 hidden, one row down from track 1 is track 3.
#[test]
fn a_drag_down_one_row_lands_on_track_3() {
    let f = editor_fake();
    let mut hidden = lane_row(41, "Two", false);
    hidden.hidden = true;
    f.set_lanes(
        3,
        vec![
            lane_row(31, "Chords", false),
            hidden,
            lane_row(43, "Three", false),
            lane_row(44, "Four", false),
        ],
    );
    let f = Arc::new(f);
    let mut m = DocumentModel::new(f.clone()).unwrap();
    let mut v = Canvas::new();
    let row = v.frame.geometry.row_top(1);
    v.down(&mut m, p(10., 10.), NONE);
    v.drag(&mut m, p(10., row + 10.), NONE);
    v.up(&mut m, p(10., row + 10.), NONE);
    let last = f.gesture_edits().last().cloned();
    let Some(EditCommand::Event {
        edit: EventEdit::Move { to_lane, .. },
    }) = last
    else {
        panic!("expected a move, got {last:?}");
    };
    assert_eq!(to_lane, Some(LaneRef { seq: 3, lane: 43 }));
}
