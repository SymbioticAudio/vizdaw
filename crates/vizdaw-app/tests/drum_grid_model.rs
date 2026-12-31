//! What the Drum Grid shows (Swift `T/DrumGridModelTests.swift`; slice
//! 10d Task 2): the drum tracks of the shown sequence, read once per
//! snapshot; the layout; the selected row; and opening a track, which
//! marks it a drum track once.

mod support;

use std::sync::Arc;

use support::{FakeSession, drum_fake, edit_calls};
use vizdaw_app::DocumentModel;
use vizdaw_app::drum_grid::{
    DrumRowKey, NO_ROW, NO_TRACK_TO_ADD, drum_grid_offers, drum_quantize_choices,
    drum_quantize_title, every_note_taken,
};
use vizdaw_app::editor::{DetailEditorKind, DetailSlot, EditorTarget, GESTURE_OPEN, LANE_REMOVED};
use vizdaw_app::pattern_hits::PATTERN_REFUSAL;
use vizdaw_ffi::VizError;
use vizdaw_ffi::drum::{
    DrumEdit, DrumGridSettingsRow, DrumHitRow, DrumPaintHitRow, DrumSpotRow, DrumStrokeRow,
};
use vizdaw_ffi::edit::{EditCommand, EventEdit, LaneEdit, LaneRef};
use vizdaw_ffi::selection::TickRange;

const DRUM: Option<DetailEditorKind> = Some(DetailEditorKind::DrumGrid);

fn busy() -> VizError {
    VizError::Busy {
        message: "busy".into(),
    }
}

fn gone() -> VizError {
    VizError::Model {
        message: "gone".into(),
    }
}

fn lane(seq: u64, lane: u64) -> EditorTarget {
    EditorTarget::Lane { seq, lane }
}

fn mark(lane: u64, drum: bool) -> EditCommand {
    EditCommand::Drum {
        edit: DrumEdit::MarkLane { seq: 3, lane, drum },
    }
}

/// `drum_fake` with the pane's Drum Grid on Drums (40), calls cleared.
fn make() -> (Arc<FakeSession>, DocumentModel) {
    let f = Arc::new(drum_fake());
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.open_detail(lane(3, 40), DRUM);
    f.clear_calls();
    (f, m)
}

/// An edit that bumps the snapshot version (Swift's `nextSnapshot` and
/// `markLane`).
fn bump(m: &mut DocumentModel, drum: bool) {
    assert!(m.mark_drum_lane(3, 30, drum));
}

#[test]
fn opening_a_midi_lane_gives_it_a_default_layout() {
    let f = Arc::new(drum_fake());
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.open_detail(lane(3, 30), DRUM);
    assert_eq!(f.edits(), [mark(30, true)]);
    assert_eq!(m.layout().detail.as_ref().unwrap().target, lane(3, 30));
    assert!(m.drum_showing());
    m.open_detail(lane(3, 30), DRUM);
    assert_eq!(
        f.edits(),
        [mark(30, true)],
        "opening it again sends nothing"
    );
}

#[test]
fn a_lane_with_a_layout_keeps_it_and_an_audio_lane_is_not_offered() {
    let f = Arc::new(drum_fake());
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.open_detail(lane(3, 40), DRUM);
    m.open_detail(
        EditorTarget::Block {
            seq: 3,
            lane: 41,
            start: 0,
            end: 100,
        },
        DRUM,
    );
    m.open_detail(lane(3, 42), DRUM);
    m.open_detail(EditorTarget::Sequence { seq: 3 }, DRUM);
    assert!(f.edits().is_empty());
    let tracks = m.drum_tracks();
    assert_eq!(
        tracks.iter().map(|l| l.id).collect::<Vec<_>>(),
        [30, 40, 41]
    );
    assert_eq!(
        tracks.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(),
        ["Groove", "Drums", "Perc"]
    );
    assert!(!drum_grid_offers(&m.lane_rows(3)[3]), "Vocals is audio");
    // Another editor kind marks nothing.
    m.open_detail(lane(3, 30), Some(DetailEditorKind::List));
    assert!(f.edits().is_empty());
    // A track the sequence does not have marks nothing.
    m.open_detail(lane(3, 99), DRUM);
    assert!(f.edits().is_empty());
}

#[test]
fn a_busy_track_read_does_not_mark_the_track_twice() {
    let f = Arc::new(drum_fake());
    let mut m = DocumentModel::new(f.clone()).unwrap();
    // Every tracks read after the mark is Busy, for a while: the older
    // rows say Groove is not a drum track, but they are not this
    // version's.
    for _ in 0..4 {
        f.fail_next("lanes", busy());
    }
    m.open_detail(lane(3, 30), DRUM);
    assert_eq!(f.edits(), [mark(30, true)]);
    m.open_detail(lane(3, 30), DRUM);
    assert_eq!(f.edits(), [mark(30, true)], "not marked twice");
}

#[test]
fn the_drum_grid_opens_a_track_of_the_shown_sequence() {
    let (f, mut m) = make();
    m.drum_open_lane(30);
    assert_eq!(f.edits(), [mark(30, true)]);
    assert_eq!(m.layout().detail.as_ref().unwrap().target, lane(3, 30));
    assert_eq!(
        m.layout().detail.as_ref().unwrap().kind,
        DetailEditorKind::DrumGrid
    );
    assert_eq!(m.drum_seq(), Some(3));
}

#[test]
fn a_block_target_scrolls_to_its_range() {
    let (_f, mut m) = make();
    assert_eq!(m.drum_focus_range(), None);
    m.open_detail(
        EditorTarget::Block {
            seq: 3,
            lane: 41,
            start: 50,
            end: 50,
        },
        DRUM,
    );
    assert_eq!(m.drum_focus_range(), Some(TickRange { start: 50, end: 51 }));
}

#[test]
fn shows_the_drum_lanes_of_the_shown_sequence() {
    let (f, m) = make();
    let names: Vec<String> = m.drum_lanes().iter().map(|l| l.name.clone()).collect();
    assert_eq!(names, ["Drums", "Perc"]);
    // Header, Kick, Snare, header, Clap, the new-lane band.
    assert_eq!(m.drum_layout().bands.len(), 6);
    assert_eq!(
        m.drum_spot(30.),
        DrumSpotRow::Row {
            lane: 0,
            row: 0,
            velocity: None
        }
    );
    assert_eq!(m.drum_spot(10.), DrumSpotRow::Header { lane: 0 });
    assert_eq!(m.drum_spot(1000.), DrumSpotRow::NewLane);
    assert_eq!(m.drum_current_lane().map(|l| l.lane), Some(40));
    let _ = m.drum_lanes();
    let _ = m.drum_layout();
    assert_eq!(f.drum_lanes_reads(), 1, "read once per snapshot");
    assert_eq!(m.drum_row(0, 1).map(|r| r.name), Some("Snare".into()));
    assert_eq!(m.drum_row(2, 0), None);
    let mut m = m;
    assert_eq!(m.drum_command_slot(), Some(DetailSlot::Pane));
    // A torn window's grid pressed in is the one the menu acts on.
    let w = m.tear_off(DetailEditorKind::DrumGrid).unwrap();
    let ws = DetailSlot::Window(w);
    m.drum_grid_pressed(ws);
    assert_eq!(m.drum_command_slot(), Some(ws));
    assert_eq!(m.active_drum_grid(), Some(ws));
    m.open_detail(lane(3, 40), Some(DetailEditorKind::List));
    m.close_window(w);
    assert_eq!(
        m.drum_command_slot(),
        None,
        "only while a slot shows a drum grid"
    );
    assert_eq!(m.active_drum_grid(), None);
}

#[test]
fn busy_keeps_the_lanes_and_a_failure_shows_once() {
    let (f, mut m) = make();
    assert_eq!(m.drum_lanes().len(), 2);
    f.set_call_error("drum_lanes", Some(busy()));
    bump(&mut m, true);
    assert_eq!(m.drum_lanes().len(), 2, "Busy keeps what was read");
    f.set_call_error("drum_lanes", Some(gone()));
    bump(&mut m, false);
    assert!(m.drum_lanes().is_empty());
    let reads = f.drum_lanes_reads();
    let _ = m.drum_lanes();
    assert_eq!(
        f.drum_lanes_reads(),
        reads,
        "not retried at the same version"
    );
    assert_eq!(m.status(), None, "a read does not set the status");
    m.idle();
    assert_eq!(m.status(), Some("gone"));
    m.set_status(None);
    m.idle();
    assert_eq!(m.status(), None, "it shows once");
}

#[test]
fn a_busy_read_then_a_fresh_one_does_not_trap() {
    let (f, mut m) = make();
    let two = m.drum_lanes();
    assert_eq!(two.len(), 2);
    bump(&mut m, true);
    // The first read is Busy (the two old tracks); every later one has one.
    f.fail_next("drum_lanes", busy());
    f.set_drum_lanes(3, vec![two[0].clone()]);
    m.drum_select(1, 0);
    assert_eq!(m.drum_selected_row(), Some(DrumRowKey { lane: 41, row: 3 }));
    // Fresh data has no track 1 any more: refused, not a trap.
    assert_eq!(m.drum_row(1, 0), None);
    assert!(m.drum_selected().is_none());
    assert_eq!(m.drum_current_lane().map(|l| l.lane), Some(40));
}

#[test]
fn a_failure_forgets_the_rows_read_before_it() {
    let (f, mut m) = make();
    assert_eq!(m.drum_lanes().len(), 2);
    f.set_call_error("drum_lanes", Some(gone()));
    bump(&mut m, true);
    assert!(m.drum_lanes().is_empty());
    f.set_call_error("drum_lanes", Some(busy()));
    bump(&mut m, false);
    assert!(
        m.drum_lanes().is_empty(),
        "Busy after a failure must not bring the old rows back"
    );
}

#[test]
fn selecting_a_row_and_out_of_range_indexes() {
    let (_f, mut m) = make();
    assert_eq!(m.drum_selected_row(), None);
    m.drum_select(0, 1);
    let (l, r) = m.drum_selected().unwrap();
    assert_eq!((l.lane, r.name.as_str()), (40, "Snare"));
    m.drum_select(5, 0);
    m.drum_select(0, 9);
    assert_eq!(m.drum_selected_row(), Some(DrumRowKey { lane: 40, row: 2 }));
    m.drum_select(1, 0);
    assert_eq!(m.drum_current_lane().map(|l| l.lane), Some(41));
}

#[test]
fn leaving_the_drum_grid_clears_the_selected_row() {
    let (_f, mut m) = make();
    m.drum_select(0, 1);
    assert_eq!(m.drum_selected_row(), Some(DrumRowKey { lane: 40, row: 2 }));
    m.show_detail(DetailEditorKind::List);
    assert_eq!(m.drum_selected_row(), None);
    assert!(!m.drum_showing());
    assert!(m.drum_lanes().is_empty(), "no grid shown: no tracks");
}

#[test]
fn the_settings_and_a_ruler_range() {
    let (f, mut m) = make();
    let step = m.drum_settings().step;
    m.update_drum_settings(|s| s.step = step * 2);
    assert_eq!(m.drum_settings().step, step * 2);
    assert_eq!(m.layout().drum_grid.step, step * 2);
    m.drum_select_range(TickRange { start: 0, end: 960 });
    let sel = m.selection().clone();
    assert_eq!(sel.time_range, Some(TickRange { start: 0, end: 960 }));
    assert_eq!(
        sel.lanes,
        [LaneRef { seq: 3, lane: 40 }, LaneRef { seq: 3, lane: 41 }]
    );
    assert!(sel.events.is_empty());
    assert!(edit_calls(&f).is_empty(), "no edit");
}

// MARK: Strokes (Task 3, `T/DrumGridModelTests.swift:107-247`)

const Q: i64 = 15_360;
const S16: i64 = Q / 4;

fn paint(row: u64, hits: Vec<DrumPaintHitRow>) -> EditCommand {
    EditCommand::Drum {
        edit: DrumEdit::Paint {
            seq: 3,
            lane: 40,
            row,
            hits,
            window: S16,
            duration: Q / 8,
        },
    }
}

fn hit(tick: i64, velocity: u16) -> DrumPaintHitRow {
    DrumPaintHitRow {
        tick,
        velocity: velocity << 9,
    }
}

#[test]
fn a_click_on_an_empty_cell_paints_one_hit() {
    let (f, mut m) = make();
    m.drum_stroke_began(0, 1, 2 * S16 + 5, 2 * S16, 1, None, false);
    m.drum_stroke_ended(2 * S16 + 5, 1, None);
    assert_eq!(
        edit_calls(&f),
        ["begin_edit(Paint Drum Hits)", "edit_gesture", "end_edit"]
    );
    assert_eq!(
        f.gesture_edits().last(),
        Some(&paint(2, vec![hit(2 * S16, 100)]))
    );
    assert_eq!(m.drum_selected_row(), Some(DrumRowKey { lane: 40, row: 2 }));
    assert!(m.drum_stroke().is_none());
}

#[test]
fn a_click_on_a_hit_erases_it() {
    let (f, mut m) = make();
    m.drum_stroke_began(0, 0, Q + 9, Q, 1, None, false);
    m.drum_stroke_ended(Q + 9, 1, None);
    assert_eq!(
        edit_calls(&f).first().map(String::as_str),
        Some("begin_edit(Erase Drum Hits)")
    );
    assert_eq!(
        f.gesture_edits().last(),
        Some(&EditCommand::Event {
            edit: EventEdit::Delete { events: vec![12] }
        })
    );
}

#[test]
fn a_drag_paints_a_run_and_the_velocity_lane_sets_each_hit() {
    let (f, mut m) = make();
    m.update_drum_settings(|s| s.spacing = Q / 2);
    m.drum_stroke_began(0, 1, 0, 0, 1, Some(20), false);
    m.drum_stroke_moved(2 * Q + 1, 1, Some(90));
    let hits = vec![
        hit(0, 20),
        hit(Q / 2, 90),
        hit(Q, 90),
        hit(3 * Q / 2, 90),
        hit(2 * Q, 90),
    ];
    assert_eq!(f.gesture_edits().last(), Some(&paint(2, hits.clone())));
    m.drum_stroke_ended(Q / 2 + 3, 1, Some(127));
    assert_eq!(
        f.gesture_edits().last(),
        Some(&paint(2, hits[..2].to_vec())),
        "back towards the start: the run shrinks, each hit keeps its velocity"
    );
    assert_eq!(edit_calls(&f).last().map(String::as_str), Some("end_edit"));
    assert!(m.gesture().is_none());
}

#[test]
fn escape_and_refusals_leave_no_undo_step() {
    let (f, mut m) = make();
    m.drum_stroke_began(0, 1, 0, 0, 1, None, false);
    m.drum_stroke_moved(Q, 1, None);
    m.drum_stroke_cancelled();
    assert_eq!(
        edit_calls(&f),
        ["begin_edit(Paint Drum Hits)", "edit_gesture", "abort_edit"]
    );
    assert!(m.drum_stroke().is_none() && m.gesture().is_none());
    // The eraser on an empty cell erases nothing: no gesture at all.
    f.clear_calls();
    m.drum_stroke_began(1, 0, 0, 0, 1, None, true);
    m.drum_stroke_ended(0, 1, None);
    assert!(edit_calls(&f).is_empty());
    // Another drag still finishing: the stroke is refused and says so.
    let sent = f.gesture_edits().len();
    assert!(m.begin_gesture("Move", vec![(3, 40)]));
    m.drum_stroke_began(0, 1, 0, 0, 1, None, false);
    m.drum_stroke_ended(0, 1, None);
    assert_eq!(m.status(), Some(GESTURE_OPEN));
    assert_eq!(f.gesture_edits().len(), sent);
    assert!(m.drum_stroke().is_none());
}

fn bad_extend(
    _: DrumStrokeRow,
    _: Vec<DrumHitRow>,
    _: i64,
    _: i64,
    _: Option<u8>,
    _: DrumGridSettingsRow,
) -> Result<DrumStrokeRow, VizError> {
    Err(VizError::Model {
        message: "bad".into(),
    })
}

#[test]
fn a_failed_extend_on_mouse_up_aborts_the_gesture() {
    let (f, mut m) = make();
    m.drum_stroke_began(0, 1, 0, 0, 1, None, false);
    m.drum_stroke_moved(Q, 1, None);
    m.set_drum_extend_for_test(bad_extend);
    m.drum_stroke_ended(Q, 1, None);
    assert_eq!(
        edit_calls(&f).last().map(String::as_str),
        Some("abort_edit")
    );
    assert!(m.drum_stroke().is_none() && m.gesture().is_none());
}

#[test]
fn a_new_press_cancels_a_stroke_whose_release_was_lost() {
    let (f, mut m) = make();
    m.drum_stroke_began(0, 1, 0, 0, 1, None, false);
    m.drum_stroke_moved(Q, 1, None);
    assert!(m.gesture().is_some());
    m.drum_stroke_began(0, 0, 2 * S16, 2 * S16, 1, None, false);
    assert_eq!(
        edit_calls(&f).last().map(String::as_str),
        Some("abort_edit")
    );
    assert!(m.gesture().is_none());
    let s = m.drum_stroke().expect("the new stroke");
    assert_eq!((s.lane, s.row), (0, 0));
    assert_eq!(m.drum_selected_row(), Some(DrumRowKey { lane: 40, row: 1 }));
}

#[test]
fn a_grid_that_stops_showing_drops_its_stroke() {
    let (f, mut m) = make();
    m.drum_stroke_began(0, 1, 0, 0, 1, None, false);
    m.drum_stroke_moved(Q, 1, None);
    m.show_detail(DetailEditorKind::List);
    assert_eq!(
        edit_calls(&f).last().map(String::as_str),
        Some("abort_edit")
    );
    assert!(m.gesture().is_none() && m.drum_stroke().is_none());

    let (f, mut m) = make();
    m.drum_stroke_began(0, 1, 0, 0, 1, None, false);
    m.drum_stroke_moved(Q, 1, None);
    m.close_detail();
    assert_eq!(
        edit_calls(&f).last().map(String::as_str),
        Some("abort_edit")
    );
    assert!(m.gesture().is_none() && m.drum_stroke().is_none());

    // Another target in the grid drops it too; the same one keeps it.
    let (_f, mut m) = make();
    m.drum_stroke_began(0, 1, 0, 0, 1, None, false);
    m.open_detail(lane(3, 40), DRUM);
    assert!(m.drum_stroke().is_some(), "the same detail keeps it");
    m.open_detail(lane(3, 41), DRUM);
    assert!(m.drum_stroke().is_none());
}

#[test]
fn a_stroke_paints_the_row_it_began_on_after_the_rows_reorder() {
    let (f, mut m) = make();
    m.drum_stroke_began(0, 1, 2 * S16, 2 * S16, 1, None, false);
    let mut lanes = m.drum_lanes().to_vec();
    lanes[0].rows.swap(0, 1);
    f.set_drum_lanes(3, lanes);
    bump(&mut m, true);
    assert_eq!(m.drum_row(0, 1).map(|r| r.id), Some(1), "Kick is row 1 now");
    m.drum_stroke_moved(3 * S16, 1, None);
    m.drum_stroke_ended(3 * S16, 1, None);
    let Some(EditCommand::Drum {
        edit: DrumEdit::Paint { row, .. },
    }) = f.gesture_edits().last().cloned()
    else {
        panic!("a paint")
    };
    assert_eq!(row, 2, "Snare's ID");
    assert_eq!(edit_calls(&f).last().map(String::as_str), Some("end_edit"));
}

fn drum(edit: DrumEdit) -> EditCommand {
    EditCommand::Drum { edit }
}

/// The last edit sent, and that it was the only one since `before`
/// edits (one undo step, no gesture).
fn one_edit(f: &FakeSession, before: usize) -> EditCommand {
    let edits = f.edits();
    assert_eq!(edits.len(), before + 1, "one edit: {edits:?}");
    assert!(
        !f.calls().iter().any(|c| c.starts_with("begin_edit")),
        "no gesture"
    );
    edits.last().cloned().unwrap()
}

/// Swift `rowCommandsActOnTheSelectedRow` (`T/DrumGridModelTests.swift:177-203`).
#[test]
fn row_commands_act_on_the_selected_row() {
    let (f, mut m) = make();
    assert!(!m.drum_remove_selected_row());
    assert_eq!(m.status(), Some(NO_ROW));
    assert!(f.edits().is_empty());
    assert!(m.drum_add_row());
    assert_eq!(
        one_edit(&f, 0),
        drum(DrumEdit::AddRow {
            seq: 3,
            lane: 40,
            name: "Closed Hat".into(),
            note: 42,
            dest: None,
        })
    );
    m.drum_select(0, 1);
    assert_eq!(m.drum_selected().unwrap().1.name, "Snare");
    let n = f.edits().len();
    assert!(m.drum_show_velocity(None));
    assert_eq!(
        one_edit(&f, n),
        drum(DrumEdit::ShowVelocity {
            seq: 3,
            lane: 40,
            row: 2,
            show: true,
        })
    );
    let n = f.edits().len();
    assert!(m.drum_split_selected_row());
    assert_eq!(
        one_edit(&f, n),
        drum(DrumEdit::SplitRow {
            seq: 3,
            lane: 40,
            row: 2,
        })
    );
    let n = f.edits().len();
    assert!(m.drum_remove_selected_row());
    assert_eq!(
        one_edit(&f, n),
        drum(DrumEdit::RemoveRow {
            seq: 3,
            lane: 40,
            row: 2,
        })
    );
    let kick = DrumRowKey { lane: 40, row: 1 };
    let n = f.edits().len();
    assert!(m.drum_rename(kick, "  Bass Drum "));
    assert_eq!(
        one_edit(&f, n),
        drum(DrumEdit::RenameRow {
            seq: 3,
            lane: 40,
            row: 1,
            name: "Bass Drum".into(),
        })
    );
    let n = f.edits().len();
    assert!(!m.drum_rename(kick, "Kick"), "unchanged: no undo step");
    assert!(!m.drum_rename(kick, "   "), "empty: no undo step");
    assert_eq!(f.edits().len(), n);
    // Kick dropped on Clap's band moves it into Perc; far below splits it.
    assert!(m.drum_drop(0, 0, 90.));
    assert_eq!(
        one_edit(&f, n),
        drum(DrumEdit::MoveRowToLane {
            seq: 3,
            lane: 40,
            row: 1,
            to_lane: 41,
        })
    );
    let n = f.edits().len();
    assert!(m.drum_drop(0, 0, 500.));
    assert_eq!(
        one_edit(&f, n),
        drum(DrumEdit::SplitRow {
            seq: 3,
            lane: 40,
            row: 1,
        })
    );
    let n = f.edits().len();
    assert!(!m.drum_drop(0, 0, 30.), "its own place");
    assert!(!m.drum_drop(0, 9, 90.), "a stale row index");
    assert!(!m.drum_drop(9, 0, 90.), "a stale track index");
    assert_eq!(f.edits().len(), n);
}

/// Asking Show Velocity for the state the row is already in sends
/// nothing and is done; with no selection each row command is refused.
#[test]
fn show_velocity_sets_and_toggles_and_needs_a_row() {
    let (f, mut m) = make();
    assert!(!m.drum_show_velocity(Some(true)));
    assert_eq!(m.status(), Some(NO_ROW));
    m.set_status(None);
    assert!(!m.drum_split_selected_row());
    assert_eq!(m.status(), Some(NO_ROW));
    m.drum_select(0, 0);
    assert!(m.drum_show_velocity(Some(false)), "already hidden");
    assert!(f.edits().is_empty());
    assert!(m.drum_show_velocity(Some(true)));
    assert_eq!(
        one_edit(&f, 0),
        drum(DrumEdit::ShowVelocity {
            seq: 3,
            lane: 40,
            row: 1,
            show: true,
        })
    );
}

/// The row edits act on the selected row by track and row ID: the row of
/// another track, a row that moved and a row that went (Review Focus 2).
#[test]
fn row_edits_never_touch_another_row_or_track() {
    let (f, mut m) = make();
    // Clap of Perc: the edit names Perc, never Drums.
    m.drum_select(1, 0);
    assert!(m.drum_split_selected_row());
    assert_eq!(
        one_edit(&f, 0),
        drum(DrumEdit::SplitRow {
            seq: 3,
            lane: 41,
            row: 3,
        })
    );
    // Add Row adds to the selected row's track.
    let next = vizdaw_ffi::drum::drum_next_row(vec![39]).unwrap().unwrap();
    let n = f.edits().len();
    assert!(m.drum_add_row());
    assert_eq!(
        one_edit(&f, n),
        drum(DrumEdit::AddRow {
            seq: 3,
            lane: 41,
            name: next.name,
            note: next.note,
            dest: None,
        })
    );
    // Snare selected, then the rows swap: Remove still names Snare.
    m.drum_select(0, 1);
    let mut lanes = m.drum_lanes().to_vec();
    lanes[0].rows.swap(0, 1);
    f.set_drum_lanes(3, lanes.clone());
    bump(&mut m, true);
    assert_eq!(m.drum_row(0, 1).unwrap().name, "Kick");
    let n = f.edits().len();
    assert!(m.drum_remove_selected_row());
    assert_eq!(
        one_edit(&f, n),
        drum(DrumEdit::RemoveRow {
            seq: 3,
            lane: 40,
            row: 2,
        })
    );
    // Snare goes: no row is selected, and nothing else is removed.
    lanes[0].rows.retain(|r| r.id != 2);
    f.set_drum_lanes(3, lanes);
    bump(&mut m, false);
    m.set_status(None);
    let n = f.edits().len();
    assert!(!m.drum_remove_selected_row());
    assert!(!m.drum_split_selected_row());
    assert!(!m.drum_show_velocity(None));
    assert_eq!(m.status(), Some(NO_ROW));
    assert_eq!(f.edits().len(), n);
    // A renamed row that is not in the grid is refused.
    assert!(!m.drum_rename(DrumRowKey { lane: 40, row: 2 }, "Snare 2"));
    assert!(!m.drum_rename(DrumRowKey { lane: 42, row: 1 }, "Kick 2"));
    assert_eq!(f.edits().len(), n);
}

/// A grid that no longer shows (another editor) has no row for the row
/// edits, and Add Row has no track.
#[test]
fn row_edits_need_the_grid_to_show() {
    let (f, mut m) = make();
    m.drum_select(0, 1);
    m.open_detail(lane(3, 40), Some(DetailEditorKind::List));
    assert!(!m.drum_remove_selected_row());
    assert!(!m.drum_add_row());
    assert_eq!(m.status(), Some(NO_TRACK_TO_ADD));
    assert!(!m.drum_drop(0, 0, 90.));
    assert!(!m.drum_rename(DrumRowKey { lane: 40, row: 1 }, "Bass Drum"));
    assert!(!m.drum_set_quantize(40, None));
    assert!(!m.drum_nudge(40, 1));
    assert!(f.edits().is_empty());
}

/// Every note has a row: Add Row says so and sends nothing.
#[test]
fn add_row_with_every_note_taken() {
    let (f, mut m) = make();
    let mut lanes = m.drum_lanes().to_vec();
    lanes[0].rows = (0..=127u8)
        .map(|n| vizdaw_app::testing::drum_row(100 + u64::from(n), "R", n, vec![]))
        .collect();
    f.set_drum_lanes(3, lanes);
    bump(&mut m, true);
    let n = f.edits().len();
    assert!(!m.drum_add_row());
    assert_eq!(m.status(), Some(every_note_taken("Drums").as_str()));
    assert_eq!(f.edits().len(), n);
}

/// Swift `laneQuantizeNudgeAndDrumLaneMarking` (`:205-217`), and nudge
/// stopping at its end (Review Focus 5).
#[test]
fn lane_quantize_and_nudge() {
    let (f, mut m) = make();
    let swing = drum_quantize_choices()
        .iter()
        .find(|c| c.title == "1/16 Swing 62%")
        .expect("a swing choice");
    assert!(std::ptr::eq(
        drum_quantize_choices(),
        drum_quantize_choices()
    ));
    assert!(m.drum_set_quantize(40, swing.quantize.clone()));
    assert_eq!(
        one_edit(&f, 0),
        EditCommand::Lane {
            edit: LaneEdit::SetPlayQuantize {
                seq: 3,
                lane: 40,
                quantize: swing.quantize.clone(),
            }
        }
    );
    assert_eq!(drum_quantize_title(&m.drum_lanes()[0]), "Off");
    let n = f.edits().len();
    assert!(m.drum_nudge(40, -2));
    assert_eq!(
        one_edit(&f, n),
        EditCommand::Lane {
            edit: LaneEdit::SetPlayShift {
                seq: 3,
                lane: 40,
                shift: -240,
            }
        }
    );
    assert!(m.mark_drum_lane(3, 30, true));
    assert_eq!(f.edits().last(), Some(&mark(30, true)));
    // At the end of its range a nudge sends nothing and is done.
    let mut lanes = m.drum_lanes().to_vec();
    lanes[0].play_shift = 3_840;
    f.set_drum_lanes(3, lanes);
    bump(&mut m, false);
    let n = f.edits().len();
    assert!(m.drum_nudge(40, 1));
    assert_eq!(f.edits().len(), n);
    assert!(!m.drum_nudge(99, 1), "a track the grid does not show");
    assert_eq!(f.edits().len(), n);
}

/// Prune → `slots_changed` (slice 10e Task 1): the pane's stroke ends with
/// no open edit when its track goes, says why, and the grid forgets its
/// stroke and selected row.
#[test]
fn a_pruned_pane_drops_its_stroke_and_selected_row() {
    let (f, mut m) = make();
    m.drum_stroke_began(0, 1, 0, 0, 1, None, false);
    m.drum_stroke_moved(Q, 1, None);
    assert!(m.gesture().is_some());
    assert_eq!(m.drum_selected_row(), Some(DrumRowKey { lane: 40, row: 2 }));
    let mut next = f.snap();
    next.version += 1;
    next.lane_revs.retain(|r| r.lane != 40);
    f.set_idle(Some(next));
    assert!(m.idle());
    assert!(m.layout().detail.is_none());
    assert!(m.gesture().is_none());
    assert_eq!(
        edit_calls(&f).last().map(String::as_str),
        Some("abort_edit")
    );
    assert_eq!(m.status(), Some(LANE_REMOVED));
    assert!(m.drum_stroke().is_none());
    assert_eq!(m.drum_selected_row(), None);
}

// MARK: Torn-off windows (slice 10e Task 2)

#[test]
fn a_click_in_the_pane_makes_it_the_active_grid() {
    let (_f, mut m) = make();
    assert_eq!(m.active_drum_grid(), None);
    m.drum_stroke_began(0, 1, 2 * S16 + 5, 2 * S16, 1, None, false);
    m.drum_stroke_ended(2 * S16 + 5, 1, None);
    assert_eq!(m.active_drum_grid(), Some(DetailSlot::Pane));
    assert_eq!(m.drum_selected_row(), Some(DrumRowKey { lane: 40, row: 2 }));
}

#[test]
fn a_window_grid_keeps_its_own_lanes_and_selection() {
    let (f, mut m) = make();
    let w = m.tear_off(DetailEditorKind::DrumGrid).unwrap();
    let ws = DetailSlot::Window(w);
    m.set_window_target(w, lane(3, 41));
    assert!(m.drum_showing_in(ws));
    let names: Vec<String> = m.drum_lanes_in(ws).iter().map(|l| l.name.clone()).collect();
    assert_eq!(names, ["Drums", "Perc"]);
    m.drum_select_in(ws, 1, 0);
    m.drum_select(0, 1);
    assert_eq!(
        m.drum_selected_row_in(ws),
        Some(DrumRowKey { lane: 41, row: 3 })
    );
    assert_eq!(m.drum_selected_row(), Some(DrumRowKey { lane: 40, row: 2 }));
    // A window stroke selects in its own grid and is pressed in.
    m.drum_stroke_began_in(ws, 0, 0, 0, 0, 1, None, false);
    assert_eq!(m.active_drum_grid(), Some(ws));
    assert_eq!(
        m.drum_selected_row_in(ws),
        Some(DrumRowKey { lane: 40, row: 1 })
    );
    assert_eq!(m.drum_selected_row(), Some(DrumRowKey { lane: 40, row: 2 }));
    m.drum_stroke_cancelled_in(ws);
    // Each slot reads its own lanes once per snapshot.
    let n = f.drum_lanes_reads();
    let _ = m.drum_lanes_in(ws);
    let _ = m.drum_lanes();
    assert_eq!(f.drum_lanes_reads(), n);
    // A stale window answers nothing and writes nothing.
    m.close_window(w);
    assert!(!m.drum_showing_in(ws));
    assert!(m.drum_lanes_in(ws).is_empty());
    m.drum_select_in(ws, 0, 0);
    assert_eq!(m.drum_selected_row_in(ws), None);
    assert_eq!(m.drum_selected_row(), Some(DrumRowKey { lane: 40, row: 2 }));
}

#[test]
fn a_window_grid_that_stops_showing_drops_its_stroke() {
    for close in [false, true] {
        let (f, mut m) = make();
        let w = m.tear_off(DetailEditorKind::DrumGrid).unwrap();
        let ws = DetailSlot::Window(w);
        // A pane press (not yet open) stays through it all.
        m.drum_stroke_began(0, 0, 0, 0, 1, None, false);
        m.drum_stroke_began_in(ws, 0, 1, 0, 0, 1, None, false);
        m.drum_stroke_moved_in(ws, Q, 1, None);
        assert!(m.gesture_open());
        if close {
            m.close_window(w);
        } else {
            m.set_window_target(w, lane(3, 41));
        }
        assert_eq!(
            edit_calls(&f).last().map(String::as_str),
            Some("abort_edit"),
            "close: {close}"
        );
        assert!(!m.gesture_open() && !f.edit_is_open());
        assert!(m.drum_stroke_in(ws).is_none());
        assert!(m.drum_stroke().is_some(), "the pane's stays");
    }
}

#[test]
fn choose_a_track_in_a_window_retargets_the_window() {
    let (f, mut m) = make();
    let w = m.tear_off(DetailEditorKind::DrumGrid).unwrap();
    let pane = m.layout().detail.clone();
    f.clear_calls();
    m.drum_open_lane_in(DetailSlot::Window(w), 30);
    assert_eq!(m.editor_window(w).unwrap().detail.target, lane(3, 30));
    assert_eq!(
        m.editor_window(w).unwrap().detail.kind,
        DetailEditorKind::DrumGrid
    );
    assert_eq!(f.edits(), [mark(30, true)]);
    assert_eq!(m.layout().detail, pane, "the pane's detail is unchanged");
}

/// A window's nudge reads its own grid's tracks, never the pane's (fix
/// round 1): with the pane on no grid, and with the pane on another
/// sequence that shows a track of the same ID.
#[test]
fn a_window_grids_nudge_shifts_its_own_track() {
    let (f, mut m) = make();
    let w = m.tear_off(DetailEditorKind::DrumGrid).unwrap();
    let ws = DetailSlot::Window(w);
    m.set_window_target(w, lane(3, 41));
    let perc = m.drum_lanes_in(ws)[1].clone();
    assert_eq!((perc.lane, perc.play_shift), (41, 0));
    let shifted = |shift| EditCommand::Lane {
        edit: LaneEdit::SetPlayShift {
            seq: 3,
            lane: 41,
            shift,
        },
    };
    m.open_detail(lane(3, 40), Some(DetailEditorKind::List));
    let n = f.edits().len();
    assert!(m.drum_nudge_in(ws, 41, -2));
    assert_eq!(one_edit(&f, n), shifted(-240));
    // The pane on sequence 2, whose grid shows a track 41 shifted already.
    let mut other = perc.clone();
    other.play_shift = 480;
    f.set_drum_lanes(2, vec![other]);
    m.open_detail(lane(2, 20), DRUM);
    assert_eq!(m.drum_lanes()[0].play_shift, 480);
    let n = f.edits().len();
    assert!(m.drum_nudge_in(ws, 41, -2));
    assert_eq!(one_edit(&f, n), shifted(-240), "the window's own shift");
}

// MARK: Patterns

const BAR: i64 = 61_440;

/// The grid on Drums (40) with a one-bar pattern, 5, at bar 2.
fn with_pattern() -> (Arc<FakeSession>, DocumentModel) {
    let f = Arc::new(drum_fake());
    f.set_events(3, 40, vec![vizdaw_app::testing::beat_row(5, BAR, 1)]);
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.open_detail(lane(3, 40), DRUM);
    f.clear_calls();
    (f, m)
}

#[test]
fn the_grid_has_its_patterns_hits_beside_the_rows() {
    let (_, mut m) = with_pattern();
    let patterns = m.drum_patterns_in(DetailSlot::Pane);
    assert_eq!(patterns.len(), m.drum_lanes().len());
    assert_eq!(patterns[0].all_hits().len(), 4);
    assert!(patterns[1].is_empty());
    let hits: usize = m.drum_lanes()[0].rows.iter().map(|r| r.hits.len()).sum();
    assert_eq!(hits, 3, "the rows hold the track's own only");
    assert!(m.drum_select_all_in(DetailSlot::Pane));
    assert_eq!(m.selection().events, [11, 12, 13]);
    // A press on a pattern's hit picks nothing.
    m.clear_selection();
    m.drum_select_hit_in(DetailSlot::Pane, 0, 0, BAR, 100);
    assert!(m.selection().events.is_empty());
}

#[test]
fn painting_into_a_pattern_is_refused() {
    let (f, mut m) = with_pattern();
    m.drum_stroke_began(0, 0, BAR + 100, BAR, 384, None, false);
    m.drum_stroke_ended(BAR + 100, 384, None);
    assert_eq!(m.status(), Some(PATTERN_REFUSAL));
    assert_eq!(m.pattern_offer(), Some(5));
    assert!(edit_calls(&f).is_empty(), "{:?}", f.calls());
    // Erasing there too: the hits are the pattern's.
    m.set_status(None);
    m.drum_stroke_began(0, 0, BAR + 100, BAR, 384, None, true);
    m.drum_stroke_ended(BAR + 100, 384, None);
    assert_eq!(m.status(), Some(PATTERN_REFUSAL));
    assert!(edit_calls(&f).is_empty());
}

/// A run that crosses into the pattern paints up to it.
#[test]
fn a_run_stops_at_a_pattern() {
    let (f, mut m) = with_pattern();
    let from = BAR - 15_360;
    m.drum_stroke_began(0, 1, from, from, 384, None, false);
    m.drum_stroke_moved(BAR + 20_000, 384, None);
    m.drum_stroke_ended(BAR + 20_000, 384, None);
    let Some(EditCommand::Drum {
        edit: DrumEdit::Paint { hits, .. },
    }) = f.gesture_edits().last().cloned()
    else {
        panic!("{:?}", f.gesture_edits());
    };
    assert!(!hits.is_empty());
    assert!(hits.iter().all(|h| h.tick < BAR), "{hits:?}");
    assert_eq!(m.status(), Some(PATTERN_REFUSAL));
    assert!(m.gesture().is_none());
}

/// The eraser takes the track's own hit inside a pattern's range.
#[test]
fn erasing_a_hit_over_a_pattern_is_not_refused() {
    let f = Arc::new(drum_fake());
    f.set_events(3, 40, vec![vizdaw_app::testing::beat_row(5, 0, 1)]);
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.open_detail(lane(3, 40), DRUM);
    m.drum_stroke_began(0, 0, Q + 9, Q, 1, None, true);
    m.drum_stroke_ended(Q + 9, 1, None);
    assert_eq!(
        f.gesture_edits().last(),
        Some(&EditCommand::Event {
            edit: EventEdit::Delete { events: vec![12] }
        })
    );
    assert_eq!(m.status(), None);
}

/// Hits the grid has no row for are named by track.
#[test]
fn a_track_with_a_hit_without_a_row_is_named() {
    let named = |change: &dyn Fn(&mut vizdaw_ffi::pattern::PatternRow)| {
        let f = Arc::new(drum_fake());
        let mut beat = vizdaw_app::testing::beat_row(5, BAR, 1);
        change(beat.pattern.as_mut().unwrap());
        f.set_events(3, 40, vec![beat]);
        let mut m = DocumentModel::new(f).unwrap();
        m.open_detail(lane(3, 40), DRUM);
        m.drum_notes_without_row_in(DetailSlot::Pane)
    };
    let none: [&str; 0] = [];
    assert_eq!(named(&|_| ()), none);
    assert_eq!(named(&|p| p.rows[1].note = 50), ["Drums"]);
    assert_eq!(named(&|p| p.rows[1].dest = Some(77)), ["Drums"]);
    // A muted row plays nothing.
    let muted = |p: &mut vizdaw_ffi::pattern::PatternRow| {
        (p.rows[1].note, p.rows[1].mute) = (50, true);
    };
    assert_eq!(named(&muted), none);
}
