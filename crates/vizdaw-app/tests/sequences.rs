//! The Sequences pane's sections, the saved order and `choose` (slice 10n
//! Task 1; Swift `SequenceOrderTests` and `SidebarTests`).

mod support;

use std::sync::Arc;

use support::{block_row, demo_fake, editor_fake};
use vizdaw_app::DocumentModel;
use vizdaw_app::editor::EditorLayout;
use vizdaw_app::sequences::{key_slot_text, moved, sorted};
use vizdaw_app::testing::seq;
use vizdaw_ffi::blocks::BlockRow;
use vizdaw_ffi::snapshot::{KeySlotRow, SeqRow};

fn rows() -> Vec<SeqRow> {
    vec![
        seq(1, "Beat", false, 1),
        seq(2, "Groove", false, 2),
        seq(3, "Song", true, 0),
    ]
}

fn ids(rows: &[SeqRow]) -> Vec<u64> {
    rows.iter().map(|r| r.id).collect()
}

#[test]
fn listed_first_then_the_rest_by_id() {
    let r = rows();
    assert_eq!(ids(&sorted(&r, &[3])), [3, 1, 2]);
    assert_eq!(ids(&sorted(&r, &[])), [1, 2, 3]);
    assert_eq!(
        ids(&sorted(&r, &[99, 2])),
        [2, 1, 3],
        "stale IDs are ignored"
    );
    assert_eq!(ids(&sorted(&r, &[2, 3, 2])), [2, 3, 1], "first rank wins");
}

#[test]
fn moving_within_a_section_keeps_the_others_in_place() {
    let r = rows();
    let order = moved(&r, &[], &[1, 2], &[1], 0);
    assert_eq!(order, [2, 1, 3]);
    assert_eq!(moved(&r, &order, &[2, 1], &[0], 2), [1, 2, 3]);
}

#[test]
fn key_slots_use_the_modifier_order() {
    let slot = |key: &str, modifiers| KeySlotRow {
        key: key.into(),
        modifiers,
    };
    assert_eq!(key_slot_text(Some(&slot("a", 15))), "⌃⌥⇧⌘A");
    assert_eq!(key_slot_text(Some(&slot("F5", 0))), "F5");
    assert_eq!(key_slot_text(None), "");
}

#[test]
fn reordering_a_section_stores_the_order() {
    let mut m = DocumentModel::new(Arc::new(demo_fake())).unwrap();
    let section = m.referenced();
    m.move_sequences(&section, &[1], 0);
    assert_eq!(ids(&m.referenced()), [2, 1]);
    assert_eq!(m.layout().sequence_order, [2, 1, 3]);
    assert_eq!(ids(&m.top_level()), [3]);
}

#[test]
fn the_order_round_trips_through_the_layout() {
    let l = EditorLayout {
        sequence_order: vec![2, 1, 3],
        ..EditorLayout::default()
    };
    let json = l.encoded();
    assert!(json.contains("\"sequenceOrder\":[2,1,3]"), "{json}");
    assert_eq!(EditorLayout::decode(Some(&json)).sequence_order, [2, 1, 3]);
    assert!(EditorLayout::decode(Some("{}")).sequence_order.is_empty());
    assert!(
        EditorLayout::decode(Some(r#"{"sequenceOrder":"x"}"#))
            .sequence_order
            .is_empty()
    );
}

#[test]
fn choosing_a_sequence_starts_the_trail_over() {
    let mut m = DocumentModel::new(Arc::new(editor_fake())).unwrap();
    let groove = BlockRow {
        ref_seq: Some(2),
        label: Some("Groove".into()),
        ..block_row(0, 10, &[7])
    };
    m.open_reference(&groove);
    assert_eq!(m.navigation(), [3]);
    m.choose(Some(1));
    assert_eq!(m.selected_seq(), Some(1));
    assert!(m.navigation().is_empty());
}
