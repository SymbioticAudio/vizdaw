//! Swift `ExpressionTests` and `ExpressionPaneTests`: the Piano Roll's
//! expression pane (kinds, geometry, strokes).

mod support;

use std::collections::HashSet;
use std::sync::Arc;

use serde_json::json;
use support::{FakeSession, roll_fake};
use vizdaw_app::DocumentModel;
use vizdaw_app::arrangement::{Point, TimeAxis};
use vizdaw_app::editor::{
    DetailEditorKind, DetailSlot, EditorLayout, EditorTarget, GESTURE_OPEN, Tool,
};
use vizdaw_app::piano_roll::{
    DRAW_EXPRESSION, ERASE_EXPRESSION, EXPRESSION, ExpressionFrame, ExpressionKind,
    ExpressionStroke, SIDE, Step, ValueAxis, command, group_label, points, steps, targets,
};
use vizdaw_ffi::edit::{EditCommand, EventEdit, LaneRef};
use vizdaw_ffi::events::{EventKindRow, EventRow, PerNoteKindRow, PerNotePoint, PerNoteValueRow};

#[test]
fn kinds_round_trip_and_read_as_swift() {
    assert_eq!(ExpressionKind::CHOICES.len(), 11);
    assert_eq!(ExpressionKind::CHOICES[0], ExpressionKind::PitchBend);
    assert_eq!(ExpressionKind::CHOICES[6], ExpressionKind::Registered(74));
    assert_eq!(ExpressionKind::CHOICES[10], ExpressionKind::Assignable(4));
    for k in ExpressionKind::CHOICES {
        assert_eq!(ExpressionKind::of_row(k.row()), k);
        assert_eq!(ExpressionKind::from_json(&k.json()), Some(k));
    }
    assert_eq!(ExpressionKind::PitchBend.row(), PerNoteKindRow::PitchBend);
    assert_eq!(ExpressionKind::PitchBend.neutral(), 0x8000_0000);
    assert_eq!(ExpressionKind::Registered(1).neutral(), 0);
    assert_eq!(ExpressionKind::PitchBend.title(), "Per-Note Pitch Bend");
    assert_eq!(
        ExpressionKind::Registered(74).title(),
        "Registered 74 (Timbre)"
    );
    assert_eq!(
        ExpressionKind::Registered(3).title(),
        "Registered 3 (Pitch 7.25)"
    );
    assert_eq!(ExpressionKind::Registered(9).title(), "Registered 9");
    assert_eq!(ExpressionKind::Assignable(2).title(), "Assignable 2");
    assert_eq!(ExpressionKind::PitchBend.json(), json!({"pitchBend": {}}));
    assert_eq!(
        ExpressionKind::Registered(74).json(),
        json!({"registered": {"_0": 74}})
    );
    assert_eq!(
        ExpressionKind::from_json(&json!({"registered": {"_0": 300}})),
        None
    );
    assert_eq!(ExpressionKind::from_json(&json!(5)), None);
}

/// Swift `shortTitles`.
#[test]
fn short_titles() {
    assert_eq!(ExpressionKind::PitchBend.short_title(), "Bend");
    assert_eq!(ExpressionKind::Registered(74).short_title(), "Reg 74");
    assert_eq!(ExpressionKind::Assignable(2).short_title(), "Asg 2");
    assert_eq!(
        group_label(ExpressionKind::PitchBend),
        "Expression: Per-Note Pitch Bend"
    );
    assert_eq!(EXPRESSION, "Expression");
}

#[test]
fn the_chosen_kind_is_saved_under_swifts_key() {
    let f = Arc::new(roll_fake());
    let mut m = DocumentModel::new(f).unwrap();
    assert_eq!(
        m.layout().piano_roll.expression_kind(),
        ExpressionKind::PitchBend
    );
    m.set_roll_expression_kind(ExpressionKind::Registered(74));
    assert_eq!(
        m.layout().piano_roll.expression,
        json!({"registered": {"_0": 74}})
    );
    assert_eq!(
        m.layout().piano_roll.expression_kind(),
        ExpressionKind::Registered(74)
    );
    let text = json!({"pianoRoll": {"expression": {"assignable": {"_0": 3}}}}).to_string();
    let back = EditorLayout::decode(Some(&text));
    assert_eq!(
        back.piano_roll.expression_kind(),
        ExpressionKind::Assignable(3)
    );
    let bad = json!({"pianoRoll": {"expression": {"loud": {}}}}).to_string();
    assert_eq!(
        EditorLayout::decode(Some(&bad))
            .piano_roll
            .expression_kind(),
        ExpressionKind::PitchBend
    );
}

const PB: PerNoteKindRow = PerNoteKindRow::PitchBend;

fn time() -> TimeAxis {
    TimeAxis::new(96., 0)
}

fn values() -> ValueAxis {
    ValueAxis::new(96., 3.)
}

fn note(id: u64, tick: i64, length: i64, per_note: Vec<PerNotePoint>) -> EventRow {
    EventRow {
        duration: length,
        per_note,
        pitch: 60,
        ..EventRow::blank(id, tick, EventKindRow::Note)
    }
}

fn pt(x: f32, y: f32) -> Point {
    Point { x, y }
}

fn set(ids: &[u64]) -> HashSet<u64> {
    ids.iter().copied().collect()
}

#[test]
fn steps_hold_each_value_until_the_next() {
    let n = note(
        1,
        1_000,
        100,
        vec![
            PerNotePoint {
                kind: PB,
                offset: 0,
                value: 5,
            },
            PerNotePoint {
                kind: PerNoteKindRow::Registered { index: 1 },
                offset: 10,
                value: 99,
            },
            PerNotePoint {
                kind: PB,
                offset: 50,
                value: 7,
            },
        ],
    );
    assert_eq!(
        steps(&n, PB, 0x8000_0000),
        vec![
            Step {
                from: 1_000,
                to: 1_050,
                value: 5
            },
            Step {
                from: 1_050,
                to: 1_100,
                value: 7
            },
        ]
    );
    let empty = steps(&note(2, 0, 100, vec![]), PB, 0x8000_0000);
    assert_eq!(
        empty,
        vec![Step {
            from: 0,
            to: 100,
            value: 0x8000_0000
        }]
    );
    let late = steps(
        &note(
            3,
            0,
            100,
            vec![PerNotePoint {
                kind: PB,
                offset: 40,
                value: 1,
            }],
        ),
        PB,
        9,
    );
    let vals: Vec<u32> = late.iter().map(|s| s.value).collect();
    assert_eq!(vals, [9, 1], "neutral before the first point");
}

#[test]
fn targets_prefer_the_selected_notes() {
    let notes = [
        note(1, 0, 1_000, vec![]),
        note(2, 0, 1_000, vec![]),
        note(3, 5_000, 1_000, vec![]),
    ];
    assert_eq!(targets(&notes, 100, 200, &set(&[])), [1, 2]);
    assert_eq!(targets(&notes, 100, 200, &set(&[2, 3])), [2]);
    assert_eq!(targets(&notes, 100, 6_000, &set(&[3])), [3]);
    assert!(targets(&notes, 2_000, 3_000, &set(&[])).is_empty());
}

#[test]
fn strokes_are_thinned_to_one_point_per_spacing() {
    // One point per 4 pt = 384 ticks; later stroke points win on one tick.
    let stroke = [
        pt(0., 93.),
        pt(1., 3.),
        pt(4., 48.),
        pt(4., 3.),
        pt(10., 3.),
    ];
    let p = points(&stroke, &time(), &values());
    let ticks: Vec<i64> = p.iter().map(|r| r.tick).collect();
    assert_eq!(ticks, [0, 384, 960]);
    assert_eq!(p[0].value, 0);
    assert_eq!(p[1].value, u32::MAX);
}

#[test]
fn the_strokes_final_point_is_always_kept() {
    let p = points(&[pt(0., 3.), pt(4., 48.), pt(5., 93.)], &time(), &values());
    let ticks: Vec<i64> = p.iter().map(|r| r.tick).collect();
    assert_eq!(ticks, [0, 480]);
    assert_eq!(p.last().unwrap().value, 0);
    let short = points(&[pt(0., 3.), pt(1., 93.)], &time(), &values());
    assert_eq!(
        short,
        vec![
            PerNoteValueRow {
                tick: 0,
                value: u32::MAX
            },
            PerNoteValueRow { tick: 96, value: 0 },
        ]
    );
}

#[test]
fn a_stroke_is_one_set_per_note_over_its_range() {
    let notes = [note(1, 0, 3_000, vec![])];
    let stroke = [pt(0., 3.), pt(10., 93.)];
    let none = set(&[]);
    assert_eq!(
        command(&stroke, false, PB, &notes, &none, &time(), &values()),
        Some(EditCommand::Event {
            edit: EventEdit::SetPerNote {
                events: vec![1],
                kind: PB,
                from: 0,
                to: 960,
                points: vec![
                    PerNoteValueRow {
                        tick: 0,
                        value: u32::MAX
                    },
                    PerNoteValueRow {
                        tick: 960,
                        value: 0
                    },
                ],
            }
        })
    );
    assert_eq!(
        command(&stroke, true, PB, &notes, &none, &time(), &values()),
        Some(EditCommand::Event {
            edit: EventEdit::SetPerNote {
                events: vec![1],
                kind: PB,
                from: 0,
                to: 960,
                points: vec![]
            }
        })
    );
    assert_eq!(
        command(
            &[pt(500., 3.)],
            false,
            PB,
            &notes,
            &none,
            &time(),
            &values()
        ),
        None,
        "no note under the stroke"
    );
    assert_eq!(
        command(&[], false, PB, &notes, &none, &time(), &values()),
        None
    );
}

#[test]
fn the_value_axis_has_its_maximum_on_top() {
    let v = values();
    assert_eq!(v.y(u32::MAX), 3.);
    assert_eq!(v.y(0), 93.);
    assert_eq!(v.value_at(0.), u32::MAX, "above the inset clamps");
    assert_eq!(v.value_at(200.), 0);
    assert_eq!(v.value_at(f32::NAN), 0);
}

const PANE: DetailSlot = DetailSlot::Pane;
const CHORDS: LaneRef = LaneRef { seq: 3, lane: 31 };

/// Swift `ExpressionPaneTests.pane()`: Chords' roll, the pane 96 high.
fn pane() -> (Arc<FakeSession>, DocumentModel) {
    let f = Arc::new(roll_fake());
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.open_detail(
        EditorTarget::Lane { seq: 3, lane: 31 },
        Some(DetailEditorKind::PianoRoll),
    );
    (f, m)
}

fn frame() -> ExpressionFrame {
    ExpressionFrame {
        axis: TimeAxis::new(96., 0),
        height: 96.,
    }
}

fn begins(f: &FakeSession) -> Vec<String> {
    f.calls()
        .into_iter()
        .filter(|c| c.starts_with("begin_edit("))
        .collect()
}

#[test]
fn a_stroke_writes_per_note_values_as_one_step() {
    let (f, mut m) = pane();
    let mut s = ExpressionStroke::default();
    // Over note 1 (C4, 0 to 15 360 = x 0 to 160 in the time area).
    m.expression_began_in(PANE, &mut s, pt(SIDE + 10., 3.));
    m.expression_moved_in(PANE, &mut s, &frame(), pt(SIDE + 20., 48.));
    assert_eq!(m.gesture().map(|g| g.label.as_str()), Some(DRAW_EXPRESSION));
    m.expression_ended_in(PANE, &mut s, &frame());
    assert!(m.gesture().is_none());
    let Some(EditCommand::Event {
        edit:
            EventEdit::SetPerNote {
                events,
                kind,
                from,
                to,
                points,
            },
    }) = f.gesture_edits().last().cloned()
    else {
        panic!("no per-note edit: {:?}", f.gesture_edits());
    };
    assert_eq!((events, kind, from, to), (vec![1], PB, 960, 1_920));
    let ticks: Vec<i64> = points.iter().map(|p| p.tick).collect();
    assert_eq!(ticks, [960, 1_920]);
    assert_eq!(points[0].value, u32::MAX);
}

#[test]
fn the_eraser_erases_and_a_click_writes_one_point() {
    let (f, mut m) = pane();
    let mut s = ExpressionStroke::default();
    m.set_tool(Tool::Eraser);
    m.expression_began_in(PANE, &mut s, pt(SIDE + 10., 3.));
    m.expression_moved_in(PANE, &mut s, &frame(), pt(SIDE + 20., 3.));
    m.expression_ended_in(PANE, &mut s, &frame());
    assert_eq!(
        f.gesture_edits().last(),
        Some(&EditCommand::Event {
            edit: EventEdit::SetPerNote {
                events: vec![1],
                kind: PB,
                from: 960,
                to: 1_920,
                points: vec![]
            }
        })
    );
    m.set_tool(Tool::Pencil);
    m.expression_began_in(PANE, &mut s, pt(SIDE + 10., 93.));
    m.expression_ended_in(PANE, &mut s, &frame());
    // A tap is one step named like a stroke.
    assert_eq!(
        begins(&f).last().map(String::as_str),
        Some("begin_edit(Draw Expression)")
    );
    assert_eq!(
        f.gesture_edits().last(),
        Some(&EditCommand::Event {
            edit: EventEdit::SetPerNote {
                events: vec![1],
                kind: PB,
                from: 960,
                to: 960,
                points: vec![PerNoteValueRow {
                    tick: 960,
                    value: 0
                }],
            }
        })
    );
    assert!(f.edits().is_empty());
    assert!(m.gesture().is_none());
}

#[test]
fn an_eraser_tap_is_named_like_an_eraser_stroke() {
    let (f, mut m) = pane();
    let mut s = ExpressionStroke::default();
    m.set_tool(Tool::Eraser);
    m.expression_began_in(PANE, &mut s, pt(SIDE + 10., 3.));
    m.expression_ended_in(PANE, &mut s, &frame());
    assert_eq!(
        begins(&f).last().map(String::as_str),
        Some(format!("begin_edit({ERASE_EXPRESSION})").as_str())
    );
    assert!(m.gesture().is_none());
}

#[test]
fn leaving_the_window_cancels_the_stroke() {
    let (f, mut m) = pane();
    let mut s = ExpressionStroke::default();
    m.expression_began_in(PANE, &mut s, pt(SIDE + 10., 3.));
    m.expression_moved_in(PANE, &mut s, &frame(), pt(SIDE + 20., 48.));
    assert_eq!(m.gesture().map(|g| g.label.as_str()), Some(DRAW_EXPRESSION));
    assert!(m.expression_cancel_in(PANE, &mut s));
    assert!(m.gesture().is_none());
    assert_eq!(f.calls().last().map(String::as_str), Some("abort_edit"));
    let edits = f.gesture_edits().len();
    m.expression_ended_in(PANE, &mut s, &frame());
    assert_eq!(
        f.gesture_edits().len(),
        edits,
        "the release after it edits nothing"
    );
    assert!(!f.calls().iter().any(|c| c == "end_edit"));
}

#[test]
fn the_side_column_is_not_a_time_area() {
    let (f, mut m) = pane();
    let mut s = ExpressionStroke::default();
    m.expression_began_in(PANE, &mut s, pt(10., 3.));
    assert!(!s.pressing());
    m.expression_moved_in(PANE, &mut s, &frame(), pt(30., 3.));
    m.expression_ended_in(PANE, &mut s, &frame());
    assert!(f.gesture_edits().is_empty() && f.edits().is_empty());
    assert!(m.gesture().is_none());
    assert!(begins(&f).is_empty());
}

#[test]
fn escape_cancels_the_stroke() {
    let (f, mut m) = pane();
    let mut s = ExpressionStroke::default();
    m.expression_began_in(PANE, &mut s, pt(SIDE + 10., 3.));
    m.expression_moved_in(PANE, &mut s, &frame(), pt(SIDE + 20., 48.));
    m.expression_cancel_in(PANE, &mut s);
    assert!(m.gesture().is_none());
    assert_eq!(f.calls().last().map(String::as_str), Some("abort_edit"));
}

/// A pane cancel with no stroke of its own leaves another view's drag.
#[test]
fn a_cancel_leaves_another_views_drag() {
    let (f, mut m) = pane();
    assert!(m.begin_gesture("Move Notes", vec![(3, 31)]));
    let mut s = ExpressionStroke::default();
    assert!(!m.expression_cancel_in(PANE, &mut s));
    assert!(m.gesture().is_some());
    assert!(!f.calls().iter().any(|c| c == "abort_edit"));
}

/// The stroke's gesture was cancelled elsewhere and another drag opened:
/// the release leaves that drag open.
#[test]
fn an_end_never_closes_another_gesture() {
    let (f, mut m) = pane();
    let mut s = ExpressionStroke::default();
    m.expression_began_in(PANE, &mut s, pt(SIDE + 10., 3.));
    m.expression_moved_in(PANE, &mut s, &frame(), pt(SIDE + 20., 48.));
    assert!(m.cancel_gesture());
    assert!(m.begin_gesture("Move Notes", vec![(3, 31)]));
    m.expression_ended_in(PANE, &mut s, &frame());
    assert_eq!(m.gesture().map(|g| g.label.as_str()), Some("Move Notes"));
    assert!(!f.calls().iter().any(|c| c == "end_edit"));
}

#[test]
fn a_tap_waits_for_an_open_drag() {
    let (f, mut m) = pane();
    assert!(m.begin_gesture("Move Notes", vec![(3, 31)]));
    let mut s = ExpressionStroke::default();
    m.expression_began_in(PANE, &mut s, pt(SIDE + 10., 3.));
    m.expression_ended_in(PANE, &mut s, &frame());
    assert_eq!(m.status(), Some(GESTURE_OPEN));
    assert!(f.gesture_edits().is_empty());
    assert_eq!(m.gesture().map(|g| g.label.as_str()), Some("Move Notes"));
}

/// Song's roll shows Chords and Bass; Bass's note 3 also starts at 0, but
/// only the edit track (Chords) is written.
#[test]
fn only_the_edit_tracks_notes_are_written() {
    let f = Arc::new(roll_fake());
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.open_detail(
        EditorTarget::Sequence { seq: 3 },
        Some(DetailEditorKind::PianoRoll),
    );
    m.roll_set_edit_lane_in(PANE, CHORDS);
    m.set_roll_expression_kind(ExpressionKind::Registered(74));
    let mut s = ExpressionStroke::default();
    m.expression_began_in(PANE, &mut s, pt(SIDE + 10., 3.));
    m.expression_moved_in(PANE, &mut s, &frame(), pt(SIDE + 20., 3.));
    // The gesture touches the edit track only.
    let lanes: Vec<(u64, u64)> = m
        .gesture()
        .expect("the stroke opened a gesture")
        .lanes
        .iter()
        .copied()
        .collect();
    assert_eq!(lanes, [(3, 31)]);
    m.expression_ended_in(PANE, &mut s, &frame());
    let Some(EditCommand::Event {
        edit: EventEdit::SetPerNote { events, kind, .. },
    }) = f.gesture_edits().last().cloned()
    else {
        panic!("no per-note edit");
    };
    assert_eq!(events, [1]);
    assert_eq!(kind, PerNoteKindRow::Registered { index: 74 });
    assert!(
        f.calls()
            .contains(&format!("begin_edit({DRAW_EXPRESSION})"))
    );
}

/// Swift `anExpressionStrokeAppliesInExactMode`: no panel for the pane.
#[test]
fn an_expression_stroke_applies_in_exact_mode() {
    let (f, mut m) = pane();
    m.set_exact_mode(true);
    let mut s = ExpressionStroke::default();
    m.expression_began_in(PANE, &mut s, pt(SIDE + 10., 3.));
    m.expression_moved_in(PANE, &mut s, &frame(), pt(SIDE + 20., 48.));
    m.expression_ended_in(PANE, &mut s, &frame());
    assert_eq!(f.calls().last().map(String::as_str), Some("end_edit"));
    assert!(!m.take_modify_present());
}

/// No pane leak: one session, two documents. A stroke of the first, held
/// by the second, edits nothing there and leaves the first's gesture open.
#[test]
fn a_stroke_stays_in_its_document() {
    let f = Arc::new(roll_fake());
    let open = || {
        let mut m = DocumentModel::new(f.clone()).unwrap();
        m.open_detail(
            EditorTarget::Lane { seq: 3, lane: 31 },
            Some(DetailEditorKind::PianoRoll),
        );
        m
    };
    let (mut first, mut second) = (open(), open());
    let mut s = ExpressionStroke::default();
    first.expression_began_in(PANE, &mut s, pt(SIDE + 10., 3.));
    first.expression_moved_in(PANE, &mut s, &frame(), pt(SIDE + 20., 48.));
    assert!(first.gesture().is_some());
    assert!(second.gesture().is_none());
    let edits = f.gesture_edits().len();
    // The second document gets the first's stroke: it is not its own.
    second.expression_ended_in(PANE, &mut s, &frame());
    assert!(second.gesture().is_none());
    assert!(!f.calls().iter().any(|c| c == "end_edit"));
    assert_eq!(f.gesture_edits().len(), edits);
    // The second's cancel, with no stroke of its own, leaves the first's drag.
    assert!(!second.expression_cancel_in(PANE, &mut s.clone()));
    assert!(first.gesture().is_some(), "the first's drag is still open");
    // A stroke of the second reaches only the second's gesture.
    let mut u = ExpressionStroke::default();
    second.expression_began_in(PANE, &mut u, pt(SIDE + 10., 3.));
    assert!(second.expression_cancel_in(PANE, &mut u));
    assert!(first.gesture().is_some());
}
