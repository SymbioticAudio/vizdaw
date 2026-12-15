//! References, Make Reference, open and Back, and the Sequence commands
//! (slice 10m Task 3; Swift `ReferenceWorkflowTests` and `NavigationTests`).

mod support;

use std::sync::Arc;

use core_control::ErrorCode;
use core_control::registry::ArgValue;
use support::{FakeSession, block_row, editor_fake, note_row};
use vizdaw_app::DocumentModel;
use vizdaw_app::commands;
use vizdaw_app::references::{
    BACK_HELP, NEEDS_RANGE, NO_PARENT, ReferenceDraft, SEQUENCE_COMMANDS, re_point_targets,
};
use vizdaw_app::testing::seq;
use vizdaw_ffi::VizError;
use vizdaw_ffi::blocks::BlockRow;
use vizdaw_ffi::edit::{EditCommand, LaneRef, ReferenceEdit};
use vizdaw_ffi::events::{EventKindRow, EventRow};
use vizdaw_ffi::selection::TickRange;

const BAR: i64 = 61_440;
const CHORDS: LaneRef = LaneRef { seq: 3, lane: 31 };

fn doc() -> (Arc<FakeSession>, DocumentModel) {
    let f = Arc::new(editor_fake());
    let m = DocumentModel::new(f.clone()).unwrap();
    (f, m)
}

/// A reference row to sequence 2 (event 7).
fn reference_row(length: Option<i64>, loops: u32, transpose: i8) -> EventRow {
    EventRow {
        kind: EventKindRow::Reference,
        ref_seq: Some(2),
        ref_length: length,
        ref_loops: loops,
        ref_transpose: transpose,
        duration: 4 * BAR,
        ..note_row(7, 0, 60)
    }
}

fn groove_block() -> BlockRow {
    BlockRow {
        ref_seq: Some(2),
        label: Some("Groove".into()),
        ..block_row(0, 10, &[7])
    }
}

#[test]
fn making_a_reference_needs_a_range() {
    let (f, mut m) = doc();
    assert!(!m.make_reference_from_selection(3));
    assert!(m.status().unwrap().contains("time range"));
    assert_eq!(m.status(), Some(NEEDS_RANGE));
    assert!(f.edits().is_empty());
}

#[test]
fn a_reference_is_made_from_the_selection() {
    let (f, mut m) = doc();
    m.set_selection(vizdaw_ffi::selection::SelectionRow {
        time_range: Some(TickRange { start: 0, end: BAR }),
        lanes: vec![CHORDS],
        events: vec![],
    });
    assert!(m.make_reference_from_selection(3));
    assert_eq!(
        f.edits(),
        vec![EditCommand::Reference {
            edit: ReferenceEdit::FromSelection {
                seq: 3,
                per_lane: false,
                round_to_bars: true,
                loop_count: 1
            }
        }]
    );
}

#[test]
fn a_block_becomes_a_reference_by_selecting_it_first() {
    let (f, mut m) = doc();
    assert!(m.make_reference_from_block(31, &block_row(0, BAR, &[1])));
    let sel = m.selection();
    assert_eq!(sel.time_range, Some(TickRange { start: 0, end: BAR }));
    assert_eq!(sel.lanes, vec![CHORDS]);
    assert_eq!(f.edits().len(), 1);
}

#[test]
fn copy_flatten_and_re_point_are_commands() {
    let (f, mut m) = doc();
    m.make_private_copy(7);
    m.flatten_reference(7);
    m.re_point(7, 1);
    let r = |edit| EditCommand::Reference { edit };
    assert_eq!(
        f.edits(),
        vec![
            r(ReferenceEdit::MakePrivateCopy { event: 7 }),
            r(ReferenceEdit::Flatten { event: 7 }),
            r(ReferenceEdit::RePoint {
                event: 7,
                target: 1
            }),
        ]
    );
}

#[test]
fn a_refused_re_point_shows_why() {
    let (f, mut m) = doc();
    f.set_edit_error(Some(VizError::Model {
        message: "reference cycle: Groove uses Song".into(),
    }));
    m.re_point(7, 3);
    assert_eq!(m.status(), Some("reference cycle: Groove uses Song"));
}

#[test]
fn the_parameters_draft_reads_and_writes_the_reference() {
    let mut d = ReferenceDraft::of(&reference_row(None, 0, -2));
    assert!(d.use_sequence_length && d.fill && d.transpose == -2);
    d.use_sequence_length = false;
    d.length_beats = 8;
    d.fill = false;
    d.loops = 3;
    d.transpose = 5;
    assert_eq!(
        d.command(),
        EditCommand::Reference {
            edit: ReferenceEdit::SetParams {
                event: 7,
                length: Some(8 * 15_360),
                loop_count: 3,
                transpose: 5
            }
        }
    );
    let e = ReferenceDraft::of(&reference_row(Some(2 * 15_360), 2, 0));
    assert!(!e.use_sequence_length && e.length_beats == 2 && e.loops == 2 && !e.fill);
}

#[test]
fn editing_a_reference_opens_its_draft_and_commit_sends() {
    let (f, mut m) = doc();
    f.set_events(3, 30, vec![reference_row(None, 2, 0)]);
    m.edit_reference(30, &groove_block());
    assert_eq!(m.reference_draft().map(|d| d.loops), Some(2));
    let mut d = m.reference_draft().cloned();
    d.as_mut().unwrap().transpose = 7;
    m.set_reference_draft(d);
    assert!(m.commit_reference());
    assert!(m.reference_draft().is_none());
    assert_eq!(
        f.edits(),
        vec![EditCommand::Reference {
            edit: ReferenceEdit::SetParams {
                event: 7,
                length: None,
                loop_count: 2,
                transpose: 7
            }
        }]
    );
}

#[test]
fn re_point_targets_skip_the_current_one() {
    let rows = [
        seq(1, "Beat", false, 0),
        seq(2, "Groove", false, 0),
        seq(3, "Song", true, 0),
    ];
    let ids: Vec<u64> = re_point_targets(Some(2), &rows)
        .iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(ids, vec![1, 3]);
}

#[test]
fn opening_a_reference_shows_its_sequence_and_back_returns() {
    let (_f, mut m) = doc();
    assert_eq!(m.selected_seq(), Some(3));
    m.open_reference(&groove_block());
    assert_eq!(m.selected_seq(), Some(2));
    assert_eq!(m.navigation(), &[3]);
    assert_eq!(m.back_title().as_deref(), Some("◀ Song"));
    m.back();
    assert_eq!(m.selected_seq(), Some(3));
    assert!(m.navigation().is_empty());
    assert_eq!(m.back_title(), None);
}

#[test]
fn back_skips_a_parent_that_is_gone() {
    let (f, mut m) = doc();
    m.open_reference(&groove_block());
    assert_eq!(m.navigation(), &[3]);
    f.remove_sequence(3);
    m.apply(vizdaw_app::DocSession::snapshot(f.as_ref()).unwrap());
    m.back();
    assert_eq!(m.selected_seq(), Some(2));
    assert!(m.navigation().is_empty());
    assert_eq!(m.back_title(), None);
}

#[test]
fn the_sequence_commands_refuse_as_swift_did() {
    assert_eq!(
        SEQUENCE_COMMANDS,
        ["sequence.make_reference", "sequence.back"]
    );
    assert_eq!(BACK_HELP, "Back to the sequence this reference sits in");
    let (_f, mut m) = doc();
    assert!(!commands::enabled("sequence.back", &m));
    let e = commands::run("sequence.back", &[], &mut m).unwrap_err();
    assert_eq!(
        (e.code, e.message.as_str()),
        (ErrorCode::Unavailable, NO_PARENT)
    );

    let e = commands::run("sequence.make_reference", &[], &mut m).unwrap_err();
    assert_eq!(
        (e.code, e.message.as_str()),
        (ErrorCode::Failed, NEEDS_RANGE)
    );

    m.select_range(TickRange { start: 0, end: BAR });
    let ran = commands::run("sequence.make_reference", &[], &mut m).unwrap();
    assert_eq!(ran.undo.as_deref(), Some("Make Reference from Selection"));

    let x = [("x".to_owned(), ArgValue::Int(1))];
    let e = commands::run("sequence.back", &x, &mut m).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidParams);
    let e = commands::run("sequence.make_reference", &x, &mut m).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidParams);

    m.open_reference(&groove_block());
    assert!(commands::enabled("sequence.back", &m));
}

/// Back skips a gone parent, so the button names the one Back would open.
#[test]
fn the_back_title_names_the_nearest_live_parent() {
    let (f, mut m) = doc();
    m.open_reference(&groove_block());
    let beat = BlockRow {
        ref_seq: Some(1),
        ..groove_block()
    };
    m.open_reference(&beat);
    assert_eq!(m.navigation(), &[3, 2]);
    assert_eq!(m.back_title().as_deref(), Some("◀ Groove"));
    f.remove_sequence(2);
    m.apply(vizdaw_app::DocSession::snapshot(f.as_ref()).unwrap());
    assert_eq!(m.back_title().as_deref(), Some("◀ Song"));
    m.back();
    assert_eq!(m.selected_seq(), Some(3));
}

fn arg_int(name: &str, v: i64) -> (String, ArgValue) {
    (name.to_owned(), ArgValue::Int(v))
}

fn arg_text(name: &str, v: &str) -> (String, ArgValue) {
    (name.to_owned(), ArgValue::Text(v.to_owned()))
}

/// Gap slice Task 14: Make Reference over named tracks and a range builds
/// through the translator table and leaves the selection as it was.
#[test]
fn make_reference_by_name_builds_through_the_table() {
    let (f, mut m) = doc();
    m.select_range(TickRange { start: 0, end: BAR });
    let selection = m.selection().clone();
    let args = vec![
        arg_int("seq", 3),
        arg_text("lanes", "31"),
        arg_int("start", 0),
        arg_int("end", BAR),
    ];
    assert!(commands::run("sequence.make_reference", &args, &mut m).is_ok());
    let ran = f.translated_run();
    assert_eq!(ran.len(), 1);
    assert_eq!(ran[0].0, "sequence.make_reference");
    assert_eq!(ran[0].1.len(), 4);
    assert!(f.edits().is_empty(), "not the selection's edit");
    assert_eq!(m.selection(), &selection);
}

/// A partly named Make Reference is refused and edits nothing: it never
/// falls back to the selection.
#[test]
fn a_partly_named_make_reference_is_refused_and_edits_nothing() {
    let (f, mut m) = doc();
    m.select_range(TickRange { start: 0, end: BAR });
    let all = [
        arg_int("seq", 3),
        arg_text("lanes", "31"),
        arg_int("start", 0),
        arg_int("end", BAR),
    ];
    for missing in 0..all.len() {
        let part: Vec<_> = all
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != missing)
            .map(|(_, a)| a.clone())
            .collect();
        let e = commands::run("sequence.make_reference", &part, &mut m).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidParams, "{e:?}");
        assert!(
            e.message.contains(&format!("`{}`", all[missing].0)),
            "{e:?}"
        );
    }
    let e = commands::run("sequence.make_reference", &all[..1], &mut m).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidParams);
    assert!(f.edits().is_empty());
    assert!(f.translated_run().is_empty());
}

/// The reference commands by event are the table's own.
#[test]
fn reference_commands_by_event_run_through_the_table() {
    let (f, mut m) = doc();
    for (id, args) in [
        (
            "sequence.set_reference",
            vec![arg_int("event", 7), arg_int("transpose", 3)],
        ),
        ("sequence.make_private_copy", vec![arg_int("event", 7)]),
        ("sequence.flatten", vec![arg_int("event", 7)]),
        (
            "sequence.re_point",
            vec![arg_int("event", 7), arg_int("target", 1)],
        ),
    ] {
        assert!(commands::run(id, &args, &mut m).is_ok(), "{id}");
    }
    let ids: Vec<String> = f.translated_run().into_iter().map(|(id, _)| id).collect();
    assert_eq!(
        ids,
        [
            "sequence.set_reference",
            "sequence.make_private_copy",
            "sequence.flatten",
            "sequence.re_point"
        ]
    );
    assert!(f.edits().is_empty());
}
