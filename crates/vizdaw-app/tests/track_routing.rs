//! Set Track Output and the routing menus (slice 10h Task 2): Swift
//! `setOutputRefusesHostileInput` (`T/TrackCommandsTests.swift:173-218`),
//! ported with every assertion, plus the output and destination menus'
//! model (`E/LaneHeaderView.swift:474-536`), the header's routing text
//! (`:219-224`) and a stale output pick.

use std::sync::Arc;

use core_control::registry::ArgValue;
use core_control::{ControlError, ErrorCode};
use vizdaw_app::DocumentModel;
use vizdaw_app::commands::{self, Ran};
use vizdaw_app::editor::GESTURE_OPEN;
use vizdaw_app::session::DocSession;
use vizdaw_app::testing::{FakeSession, routing_fake};
use vizdaw_app::track_routing::{
    self, NOT_AUDIO, RECORDING_OUTPUT, ROUTING_COMMANDS, RoutingPick, RoutingRow, routing_text,
};
use vizdaw_ffi::VizError;
use vizdaw_ffi::edit::{EditCommand, LaneEdit, LaneInputRow};
use vizdaw_ffi::mixer::OutputPathRow;
use vizdaw_ffi::record::RecordSpecRow;

const SET_OUTPUT: &str = "lane.set_output";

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

fn failure(r: Result<Ran, ControlError>) -> Option<(ErrorCode, String)> {
    r.err().map(|e| (e.code, e.message))
}

fn lane(m: &DocumentModel, id: u64) -> vizdaw_ffi::snapshot::LaneRow {
    m.lanes().iter().find(|l| l.id == id).cloned().unwrap()
}

fn choice(title: &str, pick: RoutingPick, checked: bool) -> RoutingRow {
    RoutingRow::Choice {
        title: title.into(),
        pick,
        checked,
    }
}

fn set_output(seq: u64, lane: u64, output: Option<u64>) -> EditCommand {
    EditCommand::Lane {
        edit: LaneEdit::SetOutput { seq, lane, output },
    }
}

fn start_recording(f: &FakeSession) {
    let mut lanes = f.lanes_of(3);
    lanes[0].arm = true;
    lanes[0].input = Some(LaneInputRow::Midi {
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
}

/// Release-fixes Task 6: `lane.set_output` sets an audio track's output,
/// or none, as one edit; hostile values send nothing.
#[test]
fn set_output_refuses_hostile_input() {
    let (f, mut m) = model(routing_fake());
    let run =
        |args: Vec<(String, ArgValue)>, m: &mut DocumentModel| commands::run(SET_OUTPUT, &args, m);
    // Wrong types, out of range, unknown ids and the wrong kind of
    // track: refused, nothing sent.
    assert_eq!(
        failure(run(vec![int("lane", 31), int("output", 999)], &mut m)),
        Some((ErrorCode::UnknownId, "There is no output 999.".into()))
    );
    for bad in [
        text("output", "5"),
        int("output", -1),
        text("output", "1e30"),
        ("output".to_owned(), ArgValue::Flag(true)),
    ] {
        assert_eq!(
            failure(run(vec![int("lane", 31), bad.clone()], &mut m)).map(|e| e.0),
            Some(ErrorCode::InvalidParams),
            "{bad:?}"
        );
    }
    assert_eq!(
        failure(run(vec![int("lane", 31), int("output", -1)], &mut m)).map(|e| e.1),
        Some("lane.set_output: `output` is an output id from 0, or null for none".into())
    );
    assert_eq!(
        failure(run(vec![int("lane", 31)], &mut m)).map(|e| e.0),
        Some(ErrorCode::InvalidParams),
        "no output"
    );
    assert_eq!(
        failure(run(vec![int("lane", -1), int("output", 5)], &mut m)).map(|e| e.0),
        Some(ErrorCode::InvalidParams)
    );
    assert_eq!(
        failure(run(vec![int("lane", 999), int("output", 5)], &mut m)).map(|e| e.1),
        Some("There is no track 999 in this sequence.".into())
    );
    assert_eq!(
        failure(run(vec![int("lane", 30), int("output", 5)], &mut m)),
        Some((ErrorCode::Failed, NOT_AUDIO.into()))
    );
    assert_eq!(NOT_AUDIO, "Only an audio track has an output.");
    assert!(f.edits().is_empty());

    // The named track, or the selected one; status names the output.
    run(vec![int("lane", 31), int("output", 6)], &mut m).unwrap();
    assert_eq!(f.edits().last(), Some(&set_output(3, 31, Some(6))));
    assert_eq!(m.status(), Some("Audio 2"));
    m.select_track(31, false);
    let ran = run(vec![text("output", "none")], &mut m).unwrap();
    assert_eq!(f.edits().last(), Some(&set_output(3, 31, None)));
    assert_eq!(m.status(), Some("No Output"));
    assert_eq!(ran.status.as_deref(), Some("No Output"));
    let sent = f.edits().len();

    // While recording: Busy with Swift's words in the status line, no
    // alert, and nothing is sent (Review Focus 2).
    start_recording(&f);
    let calls = f.calls().len();
    m.set_status(None);
    assert_eq!(
        failure(run(vec![int("lane", 31), int("output", 5)], &mut m)),
        Some((ErrorCode::Busy, RECORDING_OUTPUT.into()))
    );
    assert_eq!(m.status(), Some(RECORDING_OUTPUT));
    assert_eq!(
        RECORDING_OUTPUT,
        "Stop recording to change a track's output."
    );
    assert!(m.alert.is_none());
    m.set_status(None);
    assert_eq!(
        failure(track_routing::set_output(&mut m, 3, 31, Some(5))).map(|e| e.0),
        Some(ErrorCode::Busy)
    );
    assert_eq!(m.status(), Some(RECORDING_OUTPUT));
    assert_eq!(f.edits().len(), sent);
    assert!(
        !f.calls()[calls..]
            .iter()
            .any(|c| c == "output_paths" || c == "edit"),
        "{:?}",
        &f.calls()[calls..]
    );
}

#[test]
fn the_output_menu_lists_the_paths() {
    let (f, mut m) = model(routing_fake());
    let chords = lane(&m, 31);
    let menu = track_routing::output_menu(&mut m, &chords);
    assert_eq!(
        menu,
        vec![
            choice("No Output", RoutingPick::Output(None), false),
            RoutingRow::Separator,
            choice("Audio 1", RoutingPick::Output(Some(5)), true),
            choice("Audio 2", RoutingPick::Output(Some(6)), false),
        ]
    );
    assert_eq!(f.count("output_paths"), 1);
    assert!(track_routing::pick(
        &mut m,
        3,
        31,
        &RoutingPick::Output(Some(6))
    ));
    assert_eq!(f.edits(), vec![set_output(3, 31, Some(6))]);
    assert_eq!(m.status(), Some("Audio 2"));
    // The pick reads the paths again (`pathName`).
    assert_eq!(f.count("output_paths"), 2);
}

#[test]
fn a_busy_paths_read_is_a_disabled_row() {
    let (f, mut m) = model(routing_fake());
    let chords = lane(&m, 31);
    m.set_status(Some("before".into()));
    f.set_output_paths_error(Some(VizError::Busy {
        message: "The session is busy.".into(),
    }));
    let menu = track_routing::output_menu(&mut m, &chords);
    assert_eq!(
        menu,
        vec![
            choice("No Output", RoutingPick::Output(None), false),
            RoutingRow::Disabled("Outputs unavailable (busy)".into()),
        ]
    );
    assert!(m.alert.is_none());
    assert_eq!(m.status(), Some("before"));

    f.set_output_paths_error(Some(VizError::Model {
        message: "The paths are gone.".into(),
    }));
    let menu = track_routing::output_menu(&mut m, &chords);
    assert_eq!(
        menu.last(),
        Some(&RoutingRow::Disabled("Outputs unavailable".into()))
    );
    assert_eq!(
        menu.iter()
            .filter(|r| matches!(r, RoutingRow::Disabled(_)))
            .count(),
        1
    );
    assert!(m.alert.is_none());
    assert_eq!(m.status(), Some("The paths are gone."));

    // The destination menu says the same in its words.
    let groove = lane(&m, 30);
    m.set_status(Some("before".into()));
    f.set_call_error(
        "destinations",
        Some(VizError::Busy {
            message: "The session is busy.".into(),
        }),
    );
    assert_eq!(
        track_routing::destination_menu(&mut m, &groove).last(),
        Some(&RoutingRow::Disabled(
            "Destinations unavailable (busy)".into()
        ))
    );
    assert_eq!(m.status(), Some("before"));
    f.set_call_error(
        "destinations",
        Some(VizError::Model {
            message: "No list.".into(),
        }),
    );
    assert_eq!(
        track_routing::destination_menu(&mut m, &groove).last(),
        Some(&RoutingRow::Disabled("Destinations unavailable".into()))
    );
    assert_eq!(m.status(), Some("No list."));
    assert!(f.edits().is_empty());
}

#[test]
fn the_destination_menu_checks_the_tracks() {
    let (f, mut m) = model(routing_fake());
    let groove = lane(&m, 30);
    let menu = track_routing::destination_menu(&mut m, &groove);
    assert_eq!(
        menu[..3],
        [
            choice("No Destination", RoutingPick::Dest(None), false),
            choice("Piano", RoutingPick::Dest(Some(5)), true),
            choice("Bass Synth", RoutingPick::Dest(Some(6)), false),
        ]
    );
    // Task 3: Piano's MPE Output section follows (Off, Lower, Upper).
    assert_eq!(menu[3], RoutingRow::Separator);
    assert_eq!(menu[4], RoutingRow::Title("MPE Output: Piano".into()));
    assert_eq!(menu.len(), 8);
    assert_eq!(f.destination_reads(), 1);
    assert!(track_routing::pick(
        &mut m,
        3,
        30,
        &RoutingPick::Dest(Some(6))
    ));
    assert_eq!(
        f.edits(),
        vec![EditCommand::Lane {
            edit: LaneEdit::SetDest {
                seq: 3,
                lane: 30,
                dest: Some(6)
            }
        }]
    );
}

#[test]
fn routing_text_names_the_output_or_destination() {
    let (_f, m) = model(routing_fake());
    let mut chords = lane(&m, 31);
    assert_eq!(routing_text(&chords), "\u{2192} Audio 1");
    chords.audio_out = None;
    chords.audio_out_name = None;
    assert_eq!(routing_text(&chords), "\u{2192} No Output");
    let mut groove = lane(&m, 30);
    assert_eq!(routing_text(&groove), "\u{25BE} Piano");
    groove.midi_dest = None;
    groove.destination = None;
    assert_eq!(routing_text(&groove), "\u{25BE} No Destination");
}

#[test]
fn a_stale_output_pick_is_refused() {
    let (f, mut m) = model(routing_fake());
    let chords = lane(&m, 31);
    let menu = track_routing::output_menu(&mut m, &chords);
    let RoutingRow::Choice { pick, .. } = menu[3].clone() else {
        panic!("{menu:?}");
    };
    f.set_output_paths(vec![OutputPathRow {
        id: 5,
        name: "Audio 1".into(),
    }]);
    assert!(!track_routing::pick(&mut m, 3, 31, &pick));
    assert_eq!(
        failure(track_routing::set_output(&mut m, 3, 31, Some(6))),
        Some((ErrorCode::UnknownId, "There is no output 6.".into()))
    );
    assert_eq!(m.status(), Some("There is no output 6."));
    assert!(f.edits().is_empty());
}

#[test]
fn the_routing_commands_are_key_only() {
    let (f, mut m) = model(routing_fake());
    for id in ROUTING_COMMANDS {
        assert!(commands::enabled(id, &m), "{id}");
        assert!(!commands::is_on(id, &m), "{id}");
        assert_eq!(
            failure(commands::perform_from_menu(id, &mut m)),
            Some((ErrorCode::Unavailable, format!("There is no command {id}.")))
        );
    }
    // On the channel, each runs (Task 3 filled the last four): with no
    // arguments each is refused before the core.
    let calls = f.calls();
    for id in &ROUTING_COMMANDS[1..] {
        assert_eq!(
            failure(commands::run(id, &[], &mut m)).map(|e| e.0),
            Some(ErrorCode::InvalidParams),
            "{id}"
        );
    }
    assert_eq!(f.calls(), calls);
    assert!(f.edits().is_empty());
    m.select(None);
    assert!(!commands::enabled(SET_OUTPUT, &m));
}

#[test]
fn an_open_drag_refuses_the_output_first() {
    let (f, mut m) = model(routing_fake());
    assert!(m.begin_gesture("Move Block", vec![(3, 31)]));
    let calls = f.calls().len();
    assert_eq!(
        failure(commands::run(
            SET_OUTPUT,
            &[int("lane", 31), int("output", 6)],
            &mut m
        ))
        .map(|e| e.0),
        Some(ErrorCode::Unavailable)
    );
    assert_eq!(
        failure(track_routing::set_output(&mut m, 3, 31, Some(6))),
        Some((ErrorCode::Unavailable, GESTURE_OPEN.into()))
    );
    assert_eq!(f.calls().len(), calls);
}
