//! The Sequences pane's sections, the saved order and `choose` (slice 10n
//! Task 1; Swift `SequenceOrderTests` and `SidebarTests`).

mod support;

use std::sync::Arc;

use support::{block_row, demo_fake, editor_fake};
use vizdaw_app::DocumentModel;
use vizdaw_app::editor::EditorLayout;
use vizdaw_app::sequences::{key_slot_text, moved, sorted};
use vizdaw_app::testing::seq;
use vizdaw_ffi::SequenceTemplate;
use vizdaw_ffi::VizError;
use vizdaw_ffi::blocks::BlockRow;
use vizdaw_ffi::edit::{EditCommand, SequenceEdit};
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

fn model() -> (Arc<vizdaw_app::testing::FakeSession>, DocumentModel) {
    let f = Arc::new(editor_fake());
    let m = DocumentModel::new(f.clone()).unwrap();
    (f, m)
}

fn seq_edit(edit: SequenceEdit) -> EditCommand {
    EditCommand::Sequence { edit }
}

#[test]
fn duplicate_is_a_command() {
    let (f, mut m) = model();
    m.duplicate_sequence(1);
    assert_eq!(f.edits(), [seq_edit(SequenceEdit::Duplicate { seq: 1 })]);
}

#[test]
fn a_new_sequence_from_a_template_is_selected() {
    let (f, mut m) = model();
    let mut s = f.snap();
    s.sequences.push(seq(4, "Sequence 1", true, 0));
    f.bump(s);
    m.new_sequence(SequenceTemplate::DrumKit);
    assert_eq!(
        f.templates(),
        [("Sequence 1".to_string(), SequenceTemplate::DrumKit)]
    );
    assert_eq!(m.selected_seq(), Some(4));
}

#[test]
fn new_names_skip_taken_ones() {
    let f = editor_fake();
    let mut s = f.snap();
    s.sequences.push(seq(4, "Sequence 1", true, 0));
    let mut m = DocumentModel::new(Arc::new(f)).unwrap();
    assert_eq!(m.unique_name("Sequence"), "Sequence 1");
    m.apply(s);
    assert_eq!(m.unique_name("Sequence"), "Sequence 2");
}

#[test]
fn deleting_a_used_sequence_asks_first() {
    let (f, mut m) = model();
    m.request_delete(1);
    assert_eq!(m.pending_delete(), Some(1));
    assert!(f.edits().is_empty());
    m.confirm_delete();
    assert_eq!(
        f.edits(),
        [seq_edit(SequenceEdit::Delete {
            seq: 1,
            delete_references: true
        })]
    );
    m.request_delete(3);
    assert_eq!(
        f.edits().last(),
        Some(&seq_edit(SequenceEdit::Delete {
            seq: 3,
            delete_references: false
        }))
    );
    assert_eq!(m.pending_delete(), None);
}

#[test]
fn cancel_delete_sends_nothing() {
    let (f, mut m) = model();
    m.request_delete(1);
    m.cancel_delete();
    m.confirm_delete();
    assert!(f.edits().is_empty());
    assert_eq!(m.pending_delete(), None);
}

#[test]
fn blank_or_unchanged_rename_sends_no_command() {
    let (f, mut m) = model();
    m.begin_rename(1);
    assert_eq!(m.rename_draft(), "Beat");
    assert!(!m.transport_keys_enabled());
    m.set_rename_draft("   ");
    m.commit_rename();
    assert!(f.edits().is_empty());
    assert!(m.transport_keys_enabled());
    m.begin_rename(1);
    m.set_rename_draft("Beat");
    m.commit_rename();
    assert!(f.edits().is_empty());
    m.begin_rename(1);
    m.set_rename_draft("  Kit ");
    m.commit_rename();
    assert_eq!(
        f.edits(),
        [seq_edit(SequenceEdit::Rename {
            seq: 1,
            name: "Kit".into()
        })]
    );
    assert_eq!(m.renaming_seq(), None);
}

#[test]
fn a_rename_of_a_sequence_that_is_gone_is_dropped() {
    let (f, mut m) = model();
    m.begin_rename(1);
    let mut s = f.snap();
    s.sequences.retain(|q| q.id != 1);
    s.undo_label = Some("x".into());
    f.bump(s);
    m.undo();
    assert_eq!(m.renaming_seq(), None);
    assert!(m.transport_keys_enabled());
    m.commit_rename();
    assert!(f.edits().is_empty());
}

#[test]
fn a_refused_template_says_why() {
    let (f, mut m) = model();
    f.refuse_next(
        "new_sequence_from_template",
        VizError::Model {
            message: "no".into(),
        },
    );
    let before = m.selected_seq();
    m.new_sequence(SequenceTemplate::Empty);
    assert_eq!(m.selected_seq(), before);
    assert_eq!(m.status(), Some("no"));
    assert!(f.templates().is_empty());
}
