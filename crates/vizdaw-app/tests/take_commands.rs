//! The take commands (slice 10h Task 1): Swift
//! `T/TakeCommandsTests.swift`, ported by name with every assertion
//! (without the `askTakeName` lines, Ruling 3), plus the Takes menu's
//! model, a stale menu and a second document.

use std::sync::Arc;

use core_control::registry::ArgValue;
use core_control::{ControlError, ErrorCode};
use vizdaw_app::DocumentModel;
use vizdaw_app::commands::{self, Ran};
use vizdaw_app::session::DocSession;
use vizdaw_app::take_commands::{self, ONLY_TAKE, TAKE_COMMANDS, take_track, takes_menu};
use vizdaw_app::testing::{FakeSession, takes_fake};
use vizdaw_ffi::VizError;
use vizdaw_ffi::edit::{EditCommand, LaneEdit, LaneInputRow};
use vizdaw_ffi::record::RecordSpecRow;
use vizdaw_ffi::session::RECORDING_LANES;
use vizdaw_ffi::snapshot::TakeRow;

const CHOOSE: &str = "track.choose_take";
const RENAME: &str = "track.rename_take";
const DELETE: &str = "track.delete_take";

type Args = Vec<(String, ArgValue)>;

fn model(f: FakeSession) -> (Arc<FakeSession>, DocumentModel) {
    let f = Arc::new(f);
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.select(Some(3));
    (f, m)
}

fn int(name: &str, v: i64) -> (String, ArgValue) {
    (name.into(), ArgValue::Int(v))
}

fn text(name: &str, v: &str) -> (String, ArgValue) {
    (name.into(), ArgValue::Text(v.into()))
}

fn lane(edit: LaneEdit) -> EditCommand {
    EditCommand::Lane { edit }
}

fn failure(r: Result<Ran, ControlError>) -> Option<(ErrorCode, String)> {
    r.err().map(|e| (e.code, e.message))
}

fn code(r: Result<Ran, ControlError>) -> Option<ErrorCode> {
    failure(r).map(|(c, _)| c)
}

fn status(r: Result<Ran, ControlError>) -> Option<String> {
    r.ok().and_then(|r| r.status)
}

#[test]
fn choose_rename_delete_run_on_the_track() {
    let (f, mut m) = model(takes_fake());
    let chose = take_commands::run(CHOOSE, &[int("lane", 30), int("take", 300)], &mut m);
    assert_eq!(
        f.edits().last(),
        Some(&lane(LaneEdit::SetActiveTake {
            seq: 3,
            lane: 30,
            take: 300
        }))
    );
    assert_eq!(status(chose).as_deref(), Some("Take 1"));
    let renamed = take_commands::run(
        RENAME,
        &[int("lane", 30), int("take", 300), text("name", "Verse")],
        &mut m,
    );
    assert_eq!(
        f.edits().last(),
        Some(&lane(LaneEdit::RenameTake {
            seq: 3,
            lane: 30,
            take: 300,
            name: "Verse".into()
        }))
    );
    assert_eq!(status(renamed).as_deref(), Some("Verse"));
    let deleted = take_commands::run(DELETE, &[int("lane", 30), int("take", 301)], &mut m);
    assert_eq!(
        f.edits().last(),
        Some(&lane(LaneEdit::RemoveTake {
            seq: 3,
            lane: 30,
            take: 301
        }))
    );
    assert_eq!(status(deleted).as_deref(), Some("Take 2"));
    assert_eq!(f.edits().len(), 3);
    assert_eq!(TAKE_COMMANDS, [CHOOSE, RENAME, DELETE]);
    // The channel's `run` routes them (Swift `ControlCommands.handled`).
    for id in TAKE_COMMANDS {
        assert_ne!(
            code(commands::run(id, &[], &mut m)),
            Some(ErrorCode::UnknownId),
            "{id}"
        );
    }
    assert_eq!(f.edits().len(), 3);
}

#[test]
fn take_commands_refuse_hostile_input() {
    let (f, mut m) = model(takes_fake());
    let on30: Args = vec![int("lane", 30)];
    let with = |base: &Args, more: &[(String, ArgValue)]| -> Args {
        base.iter().cloned().chain(more.iter().cloned()).collect()
    };
    for name in ["a\u{0}b", "  ", "", "a\u{200B}b"] {
        let o = take_commands::run(
            RENAME,
            &with(&on30, &[int("take", 300), text("name", name)]),
            &mut m,
        );
        assert_eq!(code(o), Some(ErrorCode::InvalidParams), "{name:?}");
    }
    assert_eq!(
        code(take_commands::run(
            RENAME,
            &with(&on30, &[int("take", 300), int("name", 5)]),
            &mut m
        )),
        Some(ErrorCode::InvalidParams)
    );
    assert_eq!(
        code(take_commands::run(
            RENAME,
            &with(&on30, &[int("take", 300)]),
            &mut m
        )),
        Some(ErrorCode::InvalidParams)
    );
    let mut ids = TAKE_COMMANDS.to_vec();
    ids.sort_unstable();
    for id in ids {
        let extra: Args = if id == RENAME {
            vec![text("name", "Verse")]
        } else {
            vec![]
        };
        let unknown = failure(take_commands::run(
            id,
            &with(&with(&on30, &[int("take", 999)]), &extra),
            &mut m,
        ));
        assert_eq!(
            unknown,
            Some((
                ErrorCode::UnknownId,
                "There is no take 999 on this track.".into()
            )),
            "{id}"
        );
        assert_eq!(
            code(take_commands::run(id, &with(&on30, &extra), &mut m)),
            Some(ErrorCode::InvalidParams),
            "{id}: no take"
        );
        assert_eq!(
            code(take_commands::run(
                id,
                &with(&with(&on30, &[text("take", "300")]), &extra),
                &mut m
            )),
            Some(ErrorCode::InvalidParams),
            "{id}"
        );
        assert_eq!(
            code(take_commands::run(
                id,
                &with(&with(&on30, &[int("take", -1)]), &extra),
                &mut m
            )),
            Some(ErrorCode::InvalidParams),
            "{id}"
        );
        let no_track = failure(take_commands::run(
            id,
            &with(&vec![int("lane", 99), int("take", 300)], &extra),
            &mut m,
        ));
        assert_eq!(
            no_track.map(|(_, msg)| msg).as_deref(),
            Some("There is no track 99 in this sequence."),
            "{id}"
        );
        let no_seq = failure(take_commands::run(
            id,
            &with(
                &vec![int("seq", 99), int("lane", 30), int("take", 300)],
                &extra,
            ),
            &mut m,
        ));
        assert_eq!(
            no_seq.map(|(_, msg)| msg).as_deref(),
            Some("There is no sequence 99."),
            "{id}"
        );
    }
    let only = failure(take_commands::run(
        DELETE,
        &[int("lane", 31), int("take", 310)],
        &mut m,
    ));
    assert_eq!(only, Some((ErrorCode::Failed, ONLY_TAKE.into())));
    // The menu's entries refuse the same way, in the status line.
    assert_eq!(
        failure(take_commands::delete(&mut m, 3, 31, 310)).map(|(_, msg)| msg),
        Some(ONLY_TAKE.into())
    );
    assert_eq!(m.status(), Some(ONLY_TAKE));
    assert!(take_commands::rename(&mut m, 3, 30, 300, " ").is_err());
    assert!(take_commands::choose(&mut m, 3, 30, 999).is_err());
    assert!(f.edits().is_empty());
    assert!(m.alert.is_none());
}

/// Starts a pass on Song through the fake's `record()`, with Chords armed
/// on a MIDI input.
fn start_recording(f: &FakeSession, m: &mut DocumentModel) {
    let mut lanes = f.lanes_of(3);
    lanes[1].arm = true;
    lanes[1].input = Some(LaneInputRow::Midi {
        port: None,
        channel: None,
    });
    f.set_lanes(3, lanes);
    f.record(
        3,
        RecordSpecRow {
            replace: true,
            punch: None,
            looped: false,
            count_in_bars: 0,
            pre_roll_bars: 0,
            passes_as_takes: true,
        },
    )
    .unwrap();
    m.refresh_record(false);
    assert!(m.record().is_recording());
}

#[test]
fn take_commands_wait_while_recording() {
    let (f, mut m) = model(takes_fake());
    start_recording(&f, &mut m);
    // The fake refuses take edits while recording too: any edit that
    // reached it would answer this instead.
    f.set_edit_error(Some(VizError::Model {
        message: "the core was called".into(),
    }));
    let calls = f.calls();
    let mut ids = TAKE_COMMANDS.to_vec();
    ids.sort_unstable();
    for id in ids {
        let mut args: Args = vec![int("lane", 30), int("take", 300)];
        if id == RENAME {
            args.push(text("name", "Verse"));
        }
        let o = take_commands::run(id, &args, &mut m);
        assert_eq!(
            failure(o),
            Some((ErrorCode::Busy, RECORDING_LANES.into())),
            "{id}"
        );
    }
    let busy = Some((ErrorCode::Busy, RECORDING_LANES.to_owned()));
    assert_eq!(failure(take_commands::choose(&mut m, 3, 30, 300)), busy);
    assert_eq!(
        failure(take_commands::rename(&mut m, 3, 30, 300, "Verse")),
        busy
    );
    assert_eq!(failure(take_commands::delete(&mut m, 3, 30, 301)), busy);
    assert_eq!(m.status(), Some(RECORDING_LANES));
    assert!(f.edits().is_empty());
    assert_eq!(f.calls(), calls);
}

#[test]
fn the_takes_menu_lists_and_titles() {
    let (_f, m) = model(takes_fake());
    let groove = take_track(&m, 3, 30).unwrap();
    let menu = takes_menu(&groove);
    assert_eq!(
        menu.takes,
        [
            (300, "Take 1".to_owned(), false),
            (301, "Take 2".to_owned(), true)
        ]
    );
    assert_eq!(menu.playing, Some((301, "Take 2".to_owned())));
    assert_eq!(menu.rename_title, "Rename \u{201C}Take 2\u{201D}\u{2026}");
    assert_eq!(menu.delete_title, "Delete \u{201C}Take 2\u{201D}");
    assert!(menu.rename_enabled && menu.delete_enabled);
    let chords = takes_menu(&take_track(&m, 3, 31).unwrap());
    assert_eq!(chords.takes, [(310, "Take 1".to_owned(), true)]);
    assert!(chords.rename_enabled);
    assert!(!chords.delete_enabled);
    // No take matches: the titles name the track's active take.
    let mut gone = groove.clone();
    gone.active_take_id = 999;
    let none = takes_menu(&gone);
    assert_eq!(none.playing, None);
    assert_eq!(none.rename_title, "Rename \u{201C}Take 2\u{201D}\u{2026}");
    assert!(!none.rename_enabled && !none.delete_enabled);
}

/// Review Focus 1: a menu built before its take went refuses it at the
/// pick, and sends nothing.
#[test]
fn a_stale_takes_menu_refuses_a_gone_take() {
    let (f, mut m) = model(takes_fake());
    let menu = takes_menu(&take_track(&m, 3, 30).unwrap());
    assert_eq!(menu.takes[0].0, 300);
    // Take 300 goes (as an Undo of its recording would).
    let mut lanes = f.lanes_of(3);
    lanes[0].takes = vec![TakeRow {
        id: 301,
        name: "Take 2".into(),
        midi_event_count: 0,
        region_count: 0,
    }];
    lanes[0].take_count = 1;
    f.set_lanes(3, lanes);
    let mut s = f.snap();
    s.version += 1;
    m.apply(s);
    let gone = "There is no take 300 on this track.";
    assert_eq!(
        failure(take_commands::choose(&mut m, 3, 30, 300)),
        Some((ErrorCode::UnknownId, gone.into()))
    );
    assert_eq!(m.status(), Some(gone));
    assert!(take_commands::rename(&mut m, 3, 30, 300, "Verse").is_err());
    assert!(take_commands::delete(&mut m, 3, 30, 300).is_err());
    assert!(f.edits().is_empty());
}

/// 10e Outcome 5: each entry acts on the document it is given.
#[test]
fn the_take_commands_act_on_their_own_document() {
    let (fa, mut a) = model(takes_fake());
    let (fb, _b) = model(takes_fake());
    take_commands::choose(&mut a, 3, 30, 300).unwrap();
    assert_eq!(
        fa.edits(),
        [lane(LaneEdit::SetActiveTake {
            seq: 3,
            lane: 30,
            take: 300
        })]
    );
    assert!(fb.edits().is_empty());
}

/// Gap slice Task 12: the explicit form (`seq`, `lane` and `take` given)
/// builds through the translator table; the menu form keeps its edit.
#[test]
fn the_explicit_form_runs_through_the_table() {
    let (f, mut m) = model(takes_fake());
    let seq_lane_take = |extra: Vec<(String, ArgValue)>| {
        let mut args = vec![int("seq", 3), int("lane", 30), int("take", 300)];
        args.extend(extra);
        args
    };
    for (id, args, status_is) in [
        (CHOOSE, seq_lane_take(vec![]), "Take 1"),
        (RENAME, seq_lane_take(vec![text("name", "Verse")]), "Verse"),
        (DELETE, seq_lane_take(vec![]), "Take 1"),
    ] {
        f.clear_calls();
        let ran = take_commands::run(id, &args, &mut m);
        assert_eq!(status(ran).as_deref(), Some(status_is), "{id}");
        assert!(
            f.calls().contains(&format!("run_translated({id})")),
            "{id}: {:?}",
            f.calls()
        );
    }
    assert!(f.edits().is_empty(), "{:?}", f.edits());
    // The refusals before the table still hold: a take the track lacks.
    f.clear_calls();
    let bad = take_commands::run(
        CHOOSE,
        &[int("seq", 3), int("lane", 30), int("take", 999)],
        &mut m,
    );
    assert_eq!(code(bad), Some(ErrorCode::UnknownId));
    assert!(f.calls().iter().all(|c| !c.starts_with("run_translated")));
    // Without `seq`, the menu form's edit.
    let _ = take_commands::run(CHOOSE, &[int("lane", 30), int("take", 300)], &mut m);
    assert!(!f.edits().is_empty());
}
