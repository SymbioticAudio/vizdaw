//! The sequence edits of the gap slice (Task 10: H4, L7), run through
//! the translator table (`Session::run_translated`) and previewed on the
//! fixture song: each does what it says, every sequence-level item asks
//! (spec §12 C4), and hostile input is a `Model` error that changes
//! nothing.

use std::sync::{Arc, Mutex, MutexGuard};
use vizdaw_ffi::co_producer::{PlannedRow, PreviewRow};
use vizdaw_ffi::co_producer_fixture::{self, Fixture, int, text};
use vizdaw_ffi::control::{ControlArg, ControlValue};
use vizdaw_ffi::snapshot::{KeySlotRow, SeqRow};
use vizdaw_ffi::{SequenceTemplate, Session, VizError};

static SERIAL: Mutex<()> = Mutex::new(());

/// One test at a time; offline; the test plug-ins in the catalog.
fn serial() -> MutexGuard<'static, ()> {
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    vizdaw_ffi::host::force_offline();
    vizdaw_ffi::host::set_offline_rate(48_000.0);
    vizdaw_ffi::catalog::add_test_bundle(&test_plugins::bundle()).unwrap();
    g
}

fn fixture() -> (Arc<Session>, Fixture) {
    co_producer_fixture::build().expect("the fixture song")
}

fn planned(id: &str, args: Vec<ControlArg>) -> Vec<PlannedRow> {
    vec![PlannedRow {
        id: id.into(),
        args,
    }]
}

fn rename_seq(seq: u64, name: &str) -> Vec<PlannedRow> {
    planned("sequence.rename", vec![int("seq", seq), text("name", name)])
}

fn comment(seq: u64, words: &str) -> Vec<PlannedRow> {
    planned(
        "sequence.set_comment",
        vec![int("seq", seq), text("text", words)],
    )
}

fn key_slot(seq: u64, slot: Option<u64>) -> Vec<PlannedRow> {
    let slot = match slot {
        Some(n) => int("slot", n),
        None => text("slot", "none"),
    };
    planned("sequence.set_key_slot", vec![int("seq", seq), slot])
}

fn delete_seq(seq: u64) -> Vec<PlannedRow> {
    planned("sequence.delete", vec![int("seq", seq)])
}

fn preview(s: &Session, plan: Vec<PlannedRow>) -> PreviewRow {
    s.co_producer_preview(plan).expect("the preview")
}

fn asks_all(p: &PreviewRow) -> bool {
    p.needs_yes && !p.items.is_empty() && p.items.iter().all(|i| i.composers_work)
}

/// A signed whole-number argument.
fn signed(name: &str, value: i64) -> ControlArg {
    ControlArg {
        name: name.into(),
        value: ControlValue::Int { value },
    }
}

fn sequence(s: &Session, seq: u64) -> Option<SeqRow> {
    s.snapshot()
        .unwrap()
        .sequences
        .into_iter()
        .find(|q| q.id == seq)
}

#[test]
fn sequence_items_always_ask() {
    let _g = serial();
    let (s, fx) = fixture();
    for plan in [
        rename_seq(fx.seq, "Verse"),
        comment(fx.seq, "rough"),
        key_slot(fx.seq, Some(3)),
    ] {
        let p = preview(&s, plan);
        assert!(asks_all(&p), "{p:?}");
        assert_eq!(p.items.len(), 1, "{p:?}");
        assert!(p.items[0].thing.ends_with(", Song"), "{p:?}");
    }
    let p = preview(&s, rename_seq(fx.seq, "Verse"));
    assert_eq!(p.items[0].change, "renamed to \"Verse\"");
    let p = preview(&s, comment(fx.seq, "rough"));
    assert_eq!(p.items[0].change, "comment changed");
    let p = preview(&s, key_slot(fx.seq, Some(3)));
    assert_eq!(p.items[0].change, "key slot none → 3");
}

#[test]
fn deleting_a_sequence_lists_the_references_that_go() {
    let _g = serial();
    let (s, fx) = fixture();
    // The demo's Groove is used twice in Song.
    assert_eq!(sequence(&s, fx.referenced_seq).unwrap().use_count, 2);
    let p = preview(&s, delete_seq(fx.referenced_seq));
    assert!(asks_all(&p), "{p:?}");
    assert_eq!(p.items.len(), 1, "{p:?}");
    assert!(p.items[0].thing.ends_with(", Groove"), "{p:?}");
    assert_eq!(p.items[0].change, "deleted, with 2 references");
}

#[test]
fn a_sequence_made_by_co_producer_is_still_asked_about() {
    let _g = serial();
    let (s, fx) = fixture();
    let before: Vec<u64> = s
        .snapshot()
        .unwrap()
        .sequences
        .iter()
        .map(|q| q.id)
        .collect();
    s.co_producer_begin("a sequence".into()).unwrap();
    s.co_producer_enter("2026-12-14 13-00".into()).unwrap();
    s.new_sequence_from_template("Bridge".into(), SequenceTemplate::Empty)
        .unwrap();
    s.co_producer_leave();
    s.co_producer_end().unwrap();
    let made = s
        .snapshot()
        .unwrap()
        .sequences
        .into_iter()
        .find(|q| !before.contains(&q.id))
        .expect("the new sequence");
    assert_eq!(made.name, "Bridge");
    for plan in [
        rename_seq(made.id, "Outro"),
        comment(made.id, "rough"),
        key_slot(made.id, Some(4)),
        delete_seq(made.id),
    ] {
        let p = preview(&s, plan);
        assert!(asks_all(&p), "{p:?}");
    }
    // The fixture's own sequence asks too.
    assert!(asks_all(&preview(&s, rename_seq(fx.seq, "Verse"))));
}

#[test]
fn sequence_edits_do_what_they_say() {
    let _g = serial();
    let (s, fx) = fixture();
    let run = |id: &str, args: Vec<ControlArg>| s.run_translated(id.into(), args).unwrap();
    run(
        "sequence.rename",
        vec![int("seq", fx.seq), text("name", "  Verse ")],
    );
    assert_eq!(sequence(&s, fx.seq).unwrap().name, "Verse");
    run(
        "sequence.set_comment",
        vec![int("seq", fx.seq), text("text", "rough mix")],
    );
    assert_eq!(sequence(&s, fx.seq).unwrap().comment, "rough mix");
    run(
        "sequence.set_key_slot",
        vec![int("seq", fx.seq), int("slot", 3)],
    );
    assert_eq!(
        sequence(&s, fx.seq).unwrap().keyboard_slot,
        Some(KeySlotRow {
            key: "3".into(),
            modifiers: 0
        })
    );
    run(
        "sequence.set_key_slot",
        vec![int("seq", fx.seq), text("slot", "none")],
    );
    assert_eq!(sequence(&s, fx.seq).unwrap().keyboard_slot, None);
    run("sequence.delete", vec![int("seq", fx.referenced_seq)]);
    assert!(sequence(&s, fx.referenced_seq).is_none());
    // Its references went with it, in one undo step.
    assert_eq!(
        s.snapshot().unwrap().undo_label.as_deref(),
        Some("Delete Sequence")
    );
    s.undo().unwrap();
    assert_eq!(sequence(&s, fx.referenced_seq).unwrap().use_count, 2);
}

#[test]
fn sequence_commands_refuse_hostile_input() {
    let _g = serial();
    let (s, fx) = fixture();
    // Another sequence holds slot 5.
    s.run_translated(
        "sequence.set_key_slot".into(),
        vec![int("seq", fx.referenced_seq), int("slot", 5)],
    )
    .unwrap();
    let before = s.debug_document_json();
    let cases: Vec<(&str, Vec<ControlArg>, &str)> = vec![
        (
            "sequence.rename",
            vec![int("seq", 999), text("name", "Verse")],
            "`seq`",
        ),
        (
            "sequence.rename",
            vec![int("seq", fx.seq), text("name", "  ")],
            "`name`",
        ),
        (
            "sequence.rename",
            vec![int("seq", fx.seq), text("name", "A\u{200B}B")],
            "`name`",
        ),
        ("sequence.rename", vec![int("seq", fx.seq)], "`name`"),
        ("sequence.delete", vec![int("seq", 999)], "`seq`"),
        ("sequence.delete", vec![signed("seq", -1)], "`seq`"),
        (
            "sequence.set_comment",
            vec![int("seq", 999), text("text", "x")],
            "`seq`",
        ),
        ("sequence.set_comment", vec![int("seq", fx.seq)], "`text`"),
        (
            "sequence.set_key_slot",
            vec![int("seq", 999), int("slot", 3)],
            "`seq`",
        ),
        (
            "sequence.set_key_slot",
            vec![int("seq", fx.seq), int("slot", 10)],
            "`slot`",
        ),
        (
            "sequence.set_key_slot",
            vec![int("seq", fx.seq), signed("slot", -1)],
            "`slot`",
        ),
        (
            "sequence.set_key_slot",
            vec![int("seq", fx.seq), text("slot", "F5")],
            "`slot`",
        ),
        (
            "sequence.set_key_slot",
            vec![int("seq", fx.seq), int("slot", 5)],
            "`slot`",
        ),
    ];
    for (id, args, words) in cases {
        match s.run_translated(id.into(), args.clone()) {
            Err(VizError::Model { message }) => {
                assert!(message.contains(words), "{id} {args:?}: {message}")
            }
            other => panic!("{id} {args:?}: {other:?}"),
        }
        assert_eq!(s.debug_document_json(), before, "{id} changed the song");
    }
    // The last sequence stays.
    let others: Vec<u64> = s
        .snapshot()
        .unwrap()
        .sequences
        .iter()
        .map(|q| q.id)
        .filter(|id| *id != fx.seq)
        .collect();
    for seq in others {
        s.run_translated("sequence.delete".into(), vec![int("seq", seq)])
            .unwrap();
    }
    let before = s.debug_document_json();
    match s.run_translated("sequence.delete".into(), vec![int("seq", fx.seq)]) {
        Err(VizError::Model { message }) => {
            assert_eq!(message, "A song keeps at least one sequence.")
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(s.debug_document_json(), before);
    let p = s.co_producer_preview(delete_seq(fx.seq));
    assert!(
        matches!(&p, Err(VizError::Model { message }) if message == "A song keeps at least one sequence."),
        "{p:?}"
    );
}
