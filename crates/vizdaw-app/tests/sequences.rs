//! The Sequences pane's sections, the saved order and `choose` (slice 10n
//! Task 1; Swift `SequenceOrderTests` and `SidebarTests`).

mod support;

use std::sync::Arc;

use core_control::bindings::{Chord, Keymap, OPTION, SHIFT};
use support::{block_row, demo_fake, editor_fake};
use vizdaw_app::DocumentModel;
use vizdaw_app::editor::EditorLayout;
use vizdaw_app::sequences::{key_slot_text, moved, slot_at, sorted};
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

fn slot(key: &str, modifiers: u8) -> Option<KeySlotRow> {
    Some(KeySlotRow {
        key: key.into(),
        modifiers,
    })
}

/// Types `key` with the modifier bits into the open slot draft.
fn type_slot(m: &mut DocumentModel, key: &str, modifiers: u8) {
    let mut d = m.slot_draft().cloned().unwrap();
    d.key = key.into();
    d.shift = modifiers & 1 != 0;
    d.control = modifiers & 2 != 0;
    d.option = modifiers & 4 != 0;
    d.command = modifiers & 8 != 0;
    m.set_slot_draft(d);
}

#[test]
fn comments_and_slots_are_commands() {
    let (f, mut m) = model();
    let keys = Keymap::default();
    m.begin_comment(3);
    m.set_comment_text("verse idea");
    m.commit_comment();
    m.begin_slot(3);
    type_slot(&mut m, "a", 4);
    m.commit_slot(&keys);
    m.begin_slot(3);
    type_slot(&mut m, "  ", 0);
    m.commit_slot(&keys);
    assert_eq!(
        f.edits(),
        [
            seq_edit(SequenceEdit::SetComment {
                seq: 3,
                comment: "verse idea".into()
            }),
            seq_edit(SequenceEdit::SetKeyboardSlot {
                seq: 3,
                slot: slot("a", 4)
            }),
            seq_edit(SequenceEdit::SetKeyboardSlot { seq: 3, slot: None }),
        ]
    );
    assert!(m.comment_draft().is_none() && m.slot_draft().is_none());
}

#[test]
fn a_slot_that_is_a_commands_key_is_refused() {
    let (f, mut m) = model();
    let keys = Keymap::default();
    m.begin_slot(3);
    type_slot(&mut m, "s", 8);
    m.commit_slot(&keys);
    assert_eq!(
        m.slot_draft().unwrap().problem.as_deref(),
        Some("⌘S is the key of “Save”.")
    );
    assert!(f.edits().is_empty(), "nothing set");
    type_slot(&mut m, "s", 2);
    m.commit_slot(&keys);
    assert!(m.slot_draft().is_none());
    m.begin_slot(3);
    type_slot(&mut m, "=", 0);
    m.commit_slot(&keys);
    assert_eq!(
        m.slot_draft().unwrap().problem.as_deref(),
        Some("= is the key of “Tie”."),
        "step entry's keys are refused too"
    );
    type_slot(&mut m, "q", 8);
    m.commit_slot(&keys);
    assert_eq!(
        m.slot_draft().unwrap().problem.as_deref(),
        Some("⌘Q is the key of “Quit VizDAW”.")
    );
    m.cancel_slot();
    assert_eq!(
        f.edits().last(),
        Some(&seq_edit(SequenceEdit::SetKeyboardSlot {
            seq: 3,
            slot: slot("s", 2)
        }))
    );
}

#[test]
fn the_slot_and_comment_drafts_hold_the_keyboard() {
    let (_f, mut m) = model();
    m.begin_comment(3);
    assert!(!m.transport_keys_enabled());
    m.cancel_comment();
    assert!(m.transport_keys_enabled());
    assert!(m.comment_draft().is_none());
    m.begin_slot(3);
    assert!(!m.transport_keys_enabled());
    m.cancel_slot();
    assert!(m.transport_keys_enabled());
    assert!(m.slot_draft().is_none());
}

#[test]
fn begin_slot_reads_the_saved_slot() {
    let f = editor_fake();
    let mut s = f.snap();
    s.sequences
        .iter_mut()
        .find(|q| q.id == 3)
        .unwrap()
        .keyboard_slot = slot("g", 4);
    let mut m = DocumentModel::new(Arc::new(f)).unwrap();
    m.apply(s);
    m.begin_slot(3);
    let d = m.slot_draft().unwrap();
    assert_eq!(d.key, "g");
    assert!(d.option && !d.shift && !d.control && !d.command);
    assert_eq!(d.slot(), slot("g", 4));
}

#[test]
fn a_slot_press_finds_its_sequence() {
    let mut r = rows();
    r[1].keyboard_slot = slot("g", 4);
    assert_eq!(slot_at(Chord::of_slot("g", OPTION).unwrap(), &r), Some(2));
    assert_eq!(
        slot_at(Chord::of_slot("g", OPTION | SHIFT).unwrap(), &r),
        None
    );
    assert_eq!(slot_at(Chord::of_slot("h", OPTION).unwrap(), &r), None);
}

fn arg(
    name: &str,
    v: core_control::registry::ArgValue,
) -> (String, core_control::registry::ArgValue) {
    (name.into(), v)
}

fn word(name: &str, t: &str) -> (String, core_control::registry::ArgValue) {
    arg(name, core_control::registry::ArgValue::Text(t.into()))
}

fn id(name: &str, n: i64) -> (String, core_control::registry::ArgValue) {
    arg(name, core_control::registry::ArgValue::Int(n))
}

#[test]
fn the_channel_adds_sequences_through_the_panes_paths() {
    let (f, mut m) = model();
    let mut s = f.snap();
    s.sequences.push(seq(4, "Verse", true, 0));
    f.bump(s);
    let args = [
        word("name", "Verse"),
        word("template", "same_tracks"),
        id("from", 3),
    ];
    let shown = m.selected_seq();
    vizdaw_app::commands::run("sequence.new", &args, &mut m).unwrap();
    assert_eq!(
        f.templates(),
        [(
            "Verse".to_string(),
            SequenceTemplate::SameLanesAs { seq: 3 }
        )]
    );
    assert_ne!(shown, Some(4));
    assert_eq!(
        m.selected_seq(),
        shown,
        "an add leaves the composer's shown sequence"
    );
    vizdaw_app::commands::run(
        "sequence.new",
        &[word("name", " Drums "), word("template", "drum_kit")],
        &mut m,
    )
    .unwrap();
    assert_eq!(
        f.templates().last(),
        Some(&("Drums".to_string(), SequenceTemplate::DrumKit))
    );
    vizdaw_app::commands::run("sequence.duplicate", &[id("seq", 1)], &mut m).unwrap();
    assert_eq!(f.edits(), [seq_edit(SequenceEdit::Duplicate { seq: 1 })]);
}

#[test]
fn the_channels_sequence_adds_refuse_bad_arguments() {
    let (f, mut m) = model();
    let cases = [
        (
            "sequence.new",
            vec![word("name", "Verse"), word("template", "same_tracks")],
            "`from`",
        ),
        (
            "sequence.new",
            vec![
                word("name", "Verse"),
                word("template", "drum_kit"),
                id("from", 3),
            ],
            "`from`",
        ),
        (
            "sequence.new",
            vec![
                word("name", "Verse"),
                word("template", "same_tracks"),
                id("from", 99),
            ],
            "`from`",
        ),
        (
            "sequence.new",
            vec![word("name", "  "), word("template", "empty")],
            "`name`",
        ),
        ("sequence.new", vec![word("name", "Verse")], "`template`"),
        ("sequence.duplicate", vec![id("seq", 99)], "`seq`"),
        (
            "sequence.duplicate",
            vec![id("seq", 1), id("lane", 0)],
            "`lane`",
        ),
    ];
    for (cmd, args, words) in cases {
        let e = vizdaw_app::commands::run(cmd, &args, &mut m).unwrap_err();
        assert_eq!(
            e.code,
            core_control::ErrorCode::InvalidParams,
            "{cmd} {args:?}"
        );
        assert!(e.message.contains(words), "{cmd} {args:?}: {}", e.message);
    }
    assert!(f.templates().is_empty());
    assert!(f.edits().is_empty());
}

#[test]
fn the_channels_key_slot_is_the_sheets() {
    // The slot core-ffi's `sequence_edits_do_what_they_say` stores for key
    // " 3 " and modifiers "opt + ctrl" is the one the sheet makes.
    let draft = vizdaw_app::sequences::KeySlotDraft {
        seq: 3,
        key: " 3 ".into(),
        shift: false,
        control: true,
        option: true,
        command: false,
        problem: None,
    };
    assert_eq!(
        draft.slot(),
        Some(KeySlotRow {
            key: "3".into(),
            modifiers: 2 | 4
        })
    );
}

#[test]
fn the_channels_key_slot_is_refused_on_the_live_keymap() {
    use vizdaw_app::sequences::key_slot_refusal;
    let mut keys = Keymap::default();
    let slot = |key: &str, modifiers: Option<&str>| {
        let mut a = vec![id("seq", 3), word("key", key)];
        a.extend(modifiers.map(|m| word("modifiers", m)));
        a
    };
    let e = key_slot_refusal(&slot("3", None), &keys).expect("Go to Locator's key");
    assert_eq!(
        e.message,
        "3 is the key of \u{201C}Go to Locator 3\u{201D}."
    );
    assert!(key_slot_refusal(&slot("3", Some("ctrl+opt")), &keys).is_none());
    assert!(key_slot_refusal(&slot("none", None), &keys).is_none());
    // A key the composer bound is theirs.
    let chord = Chord::of_slot("3", 2 | 4).unwrap();
    keys.bind("file.save", &[chord], false).unwrap();
    let e = key_slot_refusal(&slot("3", Some("opt+ctrl")), &keys).expect("the composer's key");
    assert_eq!(
        e.message,
        "\u{2303}\u{2325}3 is the key of \u{201C}Save\u{201D}."
    );
}
