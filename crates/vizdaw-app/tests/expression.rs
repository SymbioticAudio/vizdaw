//! Swift `ExpressionTests` and `ExpressionPaneTests`: the Piano Roll's
//! expression pane (kinds, geometry, strokes).

mod support;

use std::sync::Arc;

use serde_json::json;
use support::roll_fake;
use vizdaw_app::DocumentModel;
use vizdaw_app::editor::EditorLayout;
use vizdaw_app::piano_roll::{EXPRESSION, ExpressionKind, group_label};
use vizdaw_ffi::events::PerNoteKindRow;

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
