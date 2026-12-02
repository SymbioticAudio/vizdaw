//! Swift `ExpressionTests` and `ExpressionPaneTests`: the Piano Roll's
//! expression pane (kinds, geometry, strokes).

mod support;

use std::collections::HashSet;
use std::sync::Arc;

use serde_json::json;
use support::roll_fake;
use vizdaw_app::DocumentModel;
use vizdaw_app::arrangement::{Point, TimeAxis};
use vizdaw_app::editor::EditorLayout;
use vizdaw_app::piano_roll::{
    EXPRESSION, ExpressionKind, Step, ValueAxis, command, group_label, points, steps, targets,
};
use vizdaw_ffi::edit::{EditCommand, EventEdit};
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
