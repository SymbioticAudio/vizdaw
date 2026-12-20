//! The drum rows and takes of the gap slice (Task 12), run through the
//! translator table (`Session::run_translated`) and previewed on the
//! fixture song: each does what it says, the sheet words them plainly,
//! and hostile input is a `Model` error that changes nothing.

use std::sync::{Arc, Mutex, MutexGuard};
use vizdaw_ffi::co_producer::{PlannedRow, PreviewRow};
use vizdaw_ffi::co_producer_fixture::{self, Fixture, int, text};
use vizdaw_ffi::control::{ControlArg, ControlValue};
use vizdaw_ffi::drum::DrumRowRow;
use vizdaw_ffi::{Session, VizError};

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

fn signed(name: &str, value: i64) -> ControlArg {
    ControlArg {
        name: name.into(),
        value: ControlValue::Int { value },
    }
}

fn planned(id: &str, args: Vec<ControlArg>) -> Vec<PlannedRow> {
    vec![PlannedRow {
        id: id.into(),
        args,
    }]
}

fn preview(s: &Session, id: &str, args: Vec<ControlArg>) -> PreviewRow {
    s.co_producer_preview(planned(id, args))
        .expect("the preview")
}

fn rows(s: &Session, fx: &Fixture, lane: u64) -> Vec<DrumRowRow> {
    s.drum_lanes(fx.seq)
        .unwrap()
        .into_iter()
        .find(|l| l.lane == lane)
        .map(|l| l.rows)
        .unwrap_or_default()
}

fn takes(s: &Session, fx: &Fixture) -> (u64, Vec<(u64, String)>) {
    let lane = s
        .lanes(fx.seq)
        .unwrap()
        .into_iter()
        .find(|l| l.id == fx.own_takes)
        .unwrap();
    (
        lane.active_take_id,
        lane.takes.iter().map(|t| (t.id, t.name.clone())).collect(),
    )
}

fn drum(fx: &Fixture, more: Vec<ControlArg>) -> Vec<ControlArg> {
    let mut args = vec![int("seq", fx.seq), int("lane", fx.own_drum)];
    args.extend(more);
    args
}

fn take_args(fx: &Fixture, take: u64, more: Vec<ControlArg>) -> Vec<ControlArg> {
    let mut args = vec![
        int("seq", fx.seq),
        int("lane", fx.own_takes),
        int("take", take),
    ];
    args.extend(more);
    args
}

#[test]
fn drum_rows_are_added_renamed_split_and_removed() {
    let _g = serial();
    let (s, fx) = fixture();
    assert_eq!(rows(&s, &fx, fx.own_drum).len(), 2);

    s.run_translated(
        "drum.add_row".into(),
        drum(&fx, vec![text("name", "Hat"), int("pitch", 42)]),
    )
    .unwrap();
    let now = rows(&s, &fx, fx.own_drum);
    let hat = now.last().unwrap();
    assert_eq!((hat.name.as_str(), hat.note), ("Hat", 42));

    // No name or pitch: the next free kit note, with its drum name.
    s.run_translated("drum.add_row".into(), drum(&fx, vec![]))
        .unwrap();
    let next = rows(&s, &fx, fx.own_drum).pop().unwrap();
    assert_eq!((next.note, next.name.as_str()), (46, "Open Hat"));

    s.run_translated(
        "drum.rename_row".into(),
        drum(
            &fx,
            vec![int("row", fx.own_drum_row), text("name", "Kick 2")],
        ),
    )
    .unwrap();
    assert_eq!(rows(&s, &fx, fx.own_drum)[0].name, "Kick 2");

    let lanes_before = s.lanes(fx.seq).unwrap().len();
    s.run_translated(
        "drum.split_row".into(),
        drum(&fx, vec![int("row", fx.own_drum_row)]),
    )
    .unwrap();
    assert_eq!(s.lanes(fx.seq).unwrap().len(), lanes_before + 1);
    assert!(
        rows(&s, &fx, fx.own_drum)
            .iter()
            .all(|r| r.id != fx.own_drum_row)
    );

    let snare = rows(&s, &fx, fx.own_drum)[0].id;
    s.run_translated("drum.remove_row".into(), drum(&fx, vec![int("row", snare)]))
        .unwrap();
    assert!(rows(&s, &fx, fx.own_drum).iter().all(|r| r.id != snare));
}

#[test]
fn takes_are_chosen_renamed_and_deleted() {
    let _g = serial();
    let (s, fx) = fixture();
    assert_eq!(takes(&s, &fx).0, fx.own_take);

    s.run_translated(
        "track.choose_take".into(),
        take_args(&fx, fx.own_first_take, vec![]),
    )
    .unwrap();
    assert_eq!(takes(&s, &fx).0, fx.own_first_take);

    s.run_translated(
        "track.rename_take".into(),
        take_args(&fx, fx.own_take, vec![text("name", " Best ")]),
    )
    .unwrap();
    assert_eq!(takes(&s, &fx).1[1], (fx.own_take, "Best".to_string()));

    s.run_translated(
        "track.delete_take".into(),
        take_args(&fx, fx.own_take, vec![]),
    )
    .unwrap();
    assert_eq!(takes(&s, &fx).1.len(), 1);
}

#[test]
fn the_sheet_words_rows_and_takes_plainly() {
    let _g = serial();
    let (s, fx) = fixture();
    let change = |p: &PreviewRow| {
        assert_eq!(p.items.len(), 1, "{p:?}");
        p.items[0].change.clone()
    };
    let row = vec![int("row", fx.own_drum_row)];
    assert_eq!(
        change(&preview(
            &s,
            "drum.add_row",
            drum(&fx, vec![text("name", "Hat"), int("pitch", 42)])
        )),
        "drum row \"Hat\" added"
    );
    let mut rename = row.clone();
    rename.push(text("name", "Kick 2"));
    assert_eq!(
        change(&preview(&s, "drum.rename_row", drum(&fx, rename))),
        "drum row \"Kick\" renamed to \"Kick 2\""
    );
    assert_eq!(
        change(&preview(&s, "drum.remove_row", drum(&fx, row.clone()))),
        "drum row \"Kick\" removed"
    );
    // The split's own track is one more item, "added".
    let p = preview(&s, "drum.split_row", drum(&fx, row));
    assert!(
        p.items
            .iter()
            .any(|i| i.change == "drum row \"Kick\" moved to its own track"),
        "{p:?}"
    );
    assert!(p.items.iter().any(|i| i.change == "added"), "{p:?}");

    assert_eq!(
        change(&preview(
            &s,
            "track.choose_take",
            take_args(&fx, fx.own_first_take, vec![])
        )),
        "take \"Take 1\" chosen"
    );
    assert_eq!(
        change(&preview(
            &s,
            "track.rename_take",
            take_args(&fx, fx.own_take, vec![text("name", "Best")])
        )),
        "take \"Take 2\" renamed to \"Best\""
    );
    assert_eq!(
        change(&preview(
            &s,
            "track.delete_take",
            take_args(&fx, fx.own_take, vec![])
        )),
        // MIDI regions Task 19: the fixture's take holds a second,
        // empty region, for a join.
        "take \"Take 2\" deleted, with 2 regions and 4 notes"
    );
}

#[test]
fn content_commands_refuse_hostile_input() {
    let _g = serial();
    let (s, fx) = fixture();
    let before = s.debug_document_json();
    let row = int("row", fx.own_drum_row);
    let not_drum = vec![int("seq", fx.seq), int("lane", fx.own_midi), row.clone()];
    let cases: Vec<(&str, Vec<ControlArg>, &str)> = vec![
        (
            "drum.add_row",
            vec![int("seq", 999), int("lane", fx.own_drum)],
            "`seq`",
        ),
        (
            "drum.add_row",
            vec![int("seq", fx.seq), int("lane", 999)],
            "`lane`",
        ),
        (
            "drum.add_row",
            vec![int("seq", fx.seq), int("lane", fx.own_midi)],
            "`lane`",
        ),
        (
            "drum.add_row",
            drum(&fx, vec![int("pitch", 128)]),
            "`pitch`",
        ),
        (
            "drum.add_row",
            drum(&fx, vec![signed("pitch", -1)]),
            "`pitch`",
        ),
        ("drum.add_row", drum(&fx, vec![int("pitch", 36)]), "`pitch`"),
        (
            "drum.add_row",
            drum(&fx, vec![text("pitch", "36")]),
            "`pitch`",
        ),
        (
            "drum.add_row",
            drum(&fx, vec![text("name", "  "), int("pitch", 42)]),
            "`name`",
        ),
        (
            "drum.rename_row",
            drum(&fx, vec![int("row", 999), text("name", "x")]),
            "`row`",
        ),
        ("drum.rename_row", drum(&fx, vec![row.clone()]), "`name`"),
        (
            "drum.rename_row",
            drum(&fx, vec![row.clone(), text("name", "A\u{200B}B")]),
            "`name`",
        ),
        (
            "drum.rename_row",
            [not_drum.clone(), vec![text("name", "x")]].concat(),
            "`lane`",
        ),
        ("drum.split_row", drum(&fx, vec![int("row", 999)]), "`row`"),
        (
            "drum.split_row",
            drum(&fx, vec![signed("row", -1)]),
            "`row`",
        ),
        ("drum.split_row", drum(&fx, vec![]), "`row`"),
        ("drum.split_row", not_drum.clone(), "`lane`"),
        ("drum.remove_row", drum(&fx, vec![int("row", 999)]), "`row`"),
        ("drum.remove_row", not_drum, "`lane`"),
        ("track.choose_take", take_args(&fx, 999, vec![]), "`take`"),
        (
            "track.choose_take",
            vec![int("seq", fx.seq), int("lane", fx.own_takes)],
            "`take`",
        ),
        (
            "track.choose_take",
            vec![int("seq", 999), int("lane", fx.own_takes), int("take", 1)],
            "`seq`",
        ),
        (
            "track.choose_take",
            vec![int("seq", fx.seq), int("lane", 999), int("take", 1)],
            "`lane`",
        ),
        // A take of another track.
        (
            "track.choose_take",
            vec![
                int("seq", fx.seq),
                int("lane", fx.own_midi),
                int("take", fx.own_take),
            ],
            "`take`",
        ),
        (
            "track.rename_take",
            take_args(&fx, fx.own_take, vec![text("name", "")]),
            "`name`",
        ),
        (
            "track.rename_take",
            take_args(&fx, fx.own_take, vec![]),
            "`name`",
        ),
        (
            "track.rename_take",
            take_args(&fx, 999, vec![text("name", "x")]),
            "`take`",
        ),
        ("track.delete_take", take_args(&fx, 999, vec![]), "`take`"),
        (
            "track.delete_take",
            vec![
                int("seq", fx.seq),
                int("lane", fx.composers_midi),
                int(
                    "take",
                    s.lanes(fx.seq)
                        .unwrap()
                        .into_iter()
                        .find(|l| l.id == fx.composers_midi)
                        .unwrap()
                        .active_take_id,
                ),
            ],
            "only take",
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
        // The preview refuses it the same way.
        assert!(
            s.co_producer_preview(planned(id, args.clone())).is_err(),
            "{id} {args:?} previewed"
        );
    }
}
