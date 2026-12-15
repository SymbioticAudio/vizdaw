//! The Destination commands on the control channel (slice 10i Task 1):
//! `destination.set_return_latency`, `destination.edit_midi`,
//! `destination.add_midi` and `destination.set_sound`
//! (`T/SynthCommandsTests.swift:109-173,377-436`,
//! `T/AudioCommandsTests.swift:94-134`), each ported with every assertion,
//! and Measure's pure parts. Hostile arguments never reach the core, and an
//! open drag keeps every command off.

use std::sync::Arc;

use core_control::registry::ArgValue;
use core_control::{ControlError, ErrorCode};
use vizdaw_app::DocumentModel;
use vizdaw_app::builtin_synth_window::NOT_BUILTIN_SYNTH;
use vizdaw_app::commands::{self, DESTINATION_COMMANDS, Ran};
use vizdaw_app::destination_commands::{
    ADD_MIDI, EDIT_MIDI, MEASURE_RETURN, SET_RETURN_LATENCY, SET_SOUND, apply_measured,
    external_destinations, fits_core, measure_failure, measure_target, measured_message, parse_ms,
};
use vizdaw_app::editor::GESTURE_OPEN;
use vizdaw_app::testing::{FakeSession, dest_row, editor_fake, ext_dest, synth_fake};
use vizdaw_ffi::BuiltinSound;
use vizdaw_ffi::VizError;
use vizdaw_ffi::control::ControlValue;
use vizdaw_ffi::synth::MeasureRow;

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

fn code(r: Result<Ran, ControlError>) -> Option<ErrorCode> {
    r.err().map(|e| e.code)
}

fn model_err(m: &str) -> VizError {
    VizError::Model { message: m.into() }
}

fn busy_err(m: &str) -> VizError {
    VizError::Busy { message: m.into() }
}

/// What `f`'s `run_translated` calls were given, as `id` and the
/// arguments' names and values in the channel's own terms.
fn translated(f: &FakeSession) -> Vec<(String, Args)> {
    f.translated_run()
        .into_iter()
        .map(|(id, args)| {
            let args = args
                .into_iter()
                .map(|a| {
                    let v = match a.value {
                        ControlValue::Text { value } => ArgValue::Text(value),
                        ControlValue::Flag { value } => ArgValue::Flag(value),
                        ControlValue::Int { value } => ArgValue::Int(value),
                    };
                    (a.name, v)
                })
                .collect();
            (id, args)
        })
        .collect()
}

/// `args` without `key`, then with `v` when given (Swift's `with`).
fn with(good: &Args, key: &str, v: Option<(String, ArgValue)>) -> Args {
    let mut a: Args = good.iter().filter(|(n, _)| n != key).cloned().collect();
    a.extend(v);
    a
}

/// `T/SynthCommandsTests.swift:109-135`: `destination.edit_midi` takes
/// every key, a 1-based channel and an external MIDI destination; the
/// model edit is the translator table's (gap slice Task 13), which trims
/// the name and counts the channel from 0 (`translate_routing`).
#[test]
fn edit_midi_takes_a_name_port_and_channel() {
    let (f, mut m) = model(synth_fake());
    let good: Args = vec![
        int("dest", 7),
        text("name", " Fake Synth 2 "),
        text("port", "Fake Synth"),
        int("channel", 16),
    ];
    assert_eq!(code(commands::run(EDIT_MIDI, &good, &mut m)), None);
    assert_eq!(translated(&f), vec![(EDIT_MIDI.to_owned(), good.clone())]);
    let long = "x".repeat(256);
    for bad in [
        with(&good, "dest", None),
        with(&good, "name", None),
        with(&good, "port", None),
        with(&good, "channel", None),
        with(&good, "dest", Some(int("dest", 5))),
        with(&good, "dest", Some(int("dest", 99))),
        with(&good, "dest", Some(int("dest", -7))),
        with(&good, "name", Some(text("name", "  "))),
        with(&good, "name", Some(text("name", &long))),
        with(&good, "name", Some(text("name", "a\nb"))),
        with(&good, "port", Some(text("port", ""))),
        with(&good, "port", Some(text("port", "P\u{7}"))),
        with(&good, "channel", Some(int("channel", 0))),
        with(&good, "channel", Some(int("channel", 17))),
        with(&good, "channel", Some(text("channel", "1"))),
    ] {
        assert_eq!(
            code(commands::run(EDIT_MIDI, &bad, &mut m)),
            Some(ErrorCode::InvalidParams),
            "{bad:?}"
        );
    }
    assert_eq!(translated(&f).len(), 1);
    f.set_call_error(
        "run_translated",
        Some(model_err("no MIDI destination named \"Gone\"")),
    );
    let e = commands::run(EDIT_MIDI, &good, &mut m).unwrap_err();
    assert_eq!(e.code, ErrorCode::Failed);
    assert!(e.message.starts_with("Edit Destination Failed"), "{e:?}");
    assert_eq!(translated(&f).len(), 1);
}

/// `T/SynthCommandsTests.swift:137-173`.
#[test]
fn return_latency_is_text_milliseconds_from_0_to_500() {
    let (f, mut m) = model(synth_fake());
    let run = |a: Args, m: &mut DocumentModel| commands::run(SET_RETURN_LATENCY, &a, m);
    assert_eq!(
        code(run(vec![int("dest", 7), text("ms", "12.5")], &mut m)),
        None
    );
    assert_eq!(
        translated(&f),
        vec![(
            SET_RETURN_LATENCY.to_owned(),
            vec![int("dest", 7), text("ms", "12.5")]
        )]
    );
    let forty = "1".repeat(40);
    let huge = "9".repeat(100_000);
    for bad in [
        "", " ", "abc", "-1", "-0.5", "500.5", "501", "nan", "NaN", "inf", "-inf", "1e9", "1e2",
        "0x10", "1.2.3", ".", "12 ms", "١٢", &forty, &huge,
    ] {
        assert_eq!(
            code(run(vec![int("dest", 7), text("ms", bad)], &mut m)),
            Some(ErrorCode::InvalidParams),
            "{}",
            &bad[..bad.len().min(10)]
        );
    }
    for args in [
        vec![text("ms", "3")],
        vec![int("dest", 7)],
        vec![int("dest", -7), text("ms", "3")],
        // The milliseconds are text; a number is absent.
        vec![int("dest", 7), int("ms", 3)],
        // The built-in synth and an unknown destination are not external.
        vec![int("dest", 5), text("ms", "3")],
        vec![int("dest", 99), text("ms", "3")],
        vec![text("dest", "x"), text("ms", "3")],
        vec![int("dest", i64::MAX), text("ms", "3")],
    ] {
        assert_eq!(
            code(run(args.clone(), &mut m)),
            Some(ErrorCode::InvalidParams),
            "{args:?}"
        );
    }
    assert_eq!(translated(&f).len(), 1);
    assert_eq!(parse_ms(" 0 "), Some(0.));
    assert_eq!(parse_ms("500"), Some(500.));
    assert_eq!(parse_ms("0.001"), Some(0.001));
    assert_eq!(parse_ms("500.0001"), None);
    f.set_call_error(
        "run_translated",
        Some(model_err("return_latency_ms out of range")),
    );
    let e = run(vec![int("dest", 7), text("ms", "3")], &mut m).unwrap_err();
    assert_eq!(e.code, ErrorCode::Failed);
    assert!(e.message.starts_with("Set Return Latency Failed"), "{e:?}");
    f.set_call_error("run_translated", Some(busy_err("Stop recording first.")));
    let e = run(vec![int("dest", 7), text("ms", "3")], &mut m).unwrap_err();
    assert_eq!(
        (e.code, e.message.as_str()),
        (ErrorCode::Busy, "Stop recording first.")
    );
    assert_eq!(translated(&f).len(), 1);
}

/// `T/AudioCommandsTests.swift:94-134` (its `noDocument` line is the
/// GPUI's `target()`, Task 2).
#[test]
fn add_midi_destination_checks_its_values() {
    let (f, mut m) = model(synth_fake());
    let run = |a: Args, m: &mut DocumentModel| commands::run(ADD_MIDI, &a, m);
    assert_eq!(
        code(run(
            vec![
                text("name", " Fake Synth "),
                text("port", "Fake Synth"),
                int("channel", 3)
            ],
            &mut m
        )),
        None
    );
    // The values go to the translator table as given: it trims the name,
    // keeps the port untrimmed (a port name may have edge spaces, and the
    // core matches it so) and counts the channel from 0.
    let last = translated(&f).pop().unwrap();
    assert_eq!(
        last,
        (
            ADD_MIDI.to_owned(),
            vec![
                text("name", " Fake Synth "),
                text("port", "Fake Synth"),
                int("channel", 3)
            ]
        )
    );
    assert_eq!(
        code(run(
            vec![text("name", "J"), text("port", " Fake Synth ")],
            &mut m
        )),
        None
    );
    assert_eq!(
        translated(&f).last().unwrap().1,
        vec![text("name", "J"), text("port", " Fake Synth ")]
    );
    assert_eq!(
        code(run(vec![text("name", "A"), text("port", "P")], &mut m)),
        None
    );
    assert_eq!(
        translated(&f).last().unwrap().1,
        vec![text("name", "A"), text("port", "P")],
        "no channel: the translator's default, 1"
    );
    let before = translated(&f).len();
    let (edits, calls) = (f.edits(), f.calls());
    let long = "x".repeat(256);
    let combining = "e\u{301}".repeat(200);
    for bad in [
        vec![text("port", "P")],
        vec![text("name", "A")],
        vec![text("name", " "), text("port", "P")],
        vec![text("name", "A"), text("port", "  ")],
        vec![text("name", "A"), text("port", "P"), int("channel", 0)],
        vec![text("name", "A"), text("port", "P"), int("channel", 17)],
        vec![text("name", "A"), text("port", "P"), text("channel", "1")],
        vec![text("name", &long), text("port", "P")],
        vec![text("name", "A\tB"), text("port", "P")],
        vec![text("name", "A"), text("port", "P\u{7}")],
        vec![text("name", &combining), text("port", "P")],
    ] {
        assert_eq!(
            code(run(bad.clone(), &mut m)),
            Some(ErrorCode::InvalidParams),
            "{bad:?}"
        );
    }
    assert_eq!(translated(&f).len(), before);
    assert_eq!(f.edits(), edits);
    assert_eq!(f.calls(), calls);
    f.set_call_error(
        "run_translated",
        Some(model_err("the destination's name is 1 to 255 characters")),
    );
    let e = run(vec![text("name", "A"), text("port", "P")], &mut m).unwrap_err();
    assert_eq!(e.code, ErrorCode::Failed);
    assert!(
        e.message.starts_with("New MIDI Destination Failed"),
        "{e:?}"
    );
    assert!(fits_core(&"x".repeat(255)) && !fits_core(&long));
}

/// `T/SynthCommandsTests.swift:431-` (plan release-fixes Task 8):
/// `destination.set_sound` on the Built-in Synth (7); Fake Synth (9) is
/// external.
#[test]
fn set_sound_refuses_hostile_input() {
    let f = editor_fake();
    f.set_destinations(vec![
        vizdaw_ffi::mixer::DestRow {
            channel: Some(0),
            builtin_sound: Some(BuiltinSound::Piano),
            ..dest_row(7, "Built-in Synth")
        },
        vizdaw_ffi::mixer::DestRow {
            channel: Some(0),
            ..ext_dest(9, "Fake Synth", Default::default())
        },
    ]);
    let (f, mut m) = model(f);
    let run = |a: Args, m: &mut DocumentModel| commands::run(SET_SOUND, &a, m);
    let good = run(vec![int("dest", 7), text("sound", "drums")], &mut m).unwrap();
    assert_eq!(good.status.as_deref(), Some("Drums"));
    assert_eq!(m.status(), Some("Drums"));
    assert_eq!(f.builtin_sounds(), vec![(7, BuiltinSound::Drums)]);
    let long = "x".repeat(70_000);
    let (edits, calls, reads) = (f.edits(), f.calls(), f.destination_reads());
    for args in [
        vec![int("dest", 7), text("sound", "kazoo")],
        vec![int("dest", 7), text("sound", "Drums")],
        vec![int("dest", 7), text("sound", "organ")],
        vec![int("dest", 7), int("sound", 3)],
        vec![text("dest", "7"), text("sound", "drums")],
        vec![text("sound", "drums")],
        vec![int("dest", 7)],
        vec![int("dest", 7), text("sound", &long)],
        vec![int("dest", 7), text("sound", "drums\u{0}")],
        vec![int("dest", -7), text("sound", "drums")],
        vec![int("dest", 7), text("sound", "drums"), int("extra", 1)],
        vec![
            int("dest", 7),
            text("sound", "drums"),
            text("sound", "bass"),
        ],
    ] {
        assert_eq!(
            code(run(args.clone(), &mut m)),
            Some(ErrorCode::InvalidParams),
            "{args:?}"
        );
    }
    assert_eq!(f.edits(), edits);
    assert_eq!(f.calls(), calls);
    assert_eq!(f.destination_reads(), reads, "no read for a bad argument");
    let e = run(vec![int("dest", 999), text("sound", "drums")], &mut m).unwrap_err();
    assert_eq!(
        (e.code, e.message.as_str()),
        (
            ErrorCode::UnknownId,
            "destination.set_sound: there is no destination 999"
        )
    );
    let e = run(vec![int("dest", 9), text("sound", "drums")], &mut m).unwrap_err();
    assert_eq!(
        (e.code, e.message.as_str()),
        (ErrorCode::Failed, NOT_BUILTIN_SYNTH)
    );
    f.set_call_error(
        "destinations",
        Some(VizError::Internal {
            message: "no list".into(),
        }),
    );
    let e = run(vec![int("dest", 7), text("sound", "bass")], &mut m).unwrap_err();
    assert_eq!(
        (e.code, e.message.as_str()),
        (
            ErrorCode::Failed,
            "Set Built-in Synth Sound Failed: the destinations cannot be read"
        )
    );
    assert_eq!(f.builtin_sounds().len(), 1, "no call for any refusal");
    assert!(DESTINATION_COMMANDS.contains(&SET_SOUND));
}

/// `T/SynthCommandsTests.swift:377-399`, the `set_return_latency` half (a
/// destination list that cannot be read is no verdict on the id: the
/// core, which checks it again, decides), and Measure's check.
#[test]
fn an_unreadable_destination_list_leaves_the_check_to_the_core() {
    let (f, mut m) = model(synth_fake());
    f.set_call_error(
        "destinations",
        Some(VizError::Internal {
            message: "no list".into(),
        }),
    );
    assert_eq!(
        code(commands::run(
            SET_RETURN_LATENCY,
            &[int("dest", 7), text("ms", "3")],
            &mut m
        )),
        None
    );
    assert_eq!(
        translated(&f).last().map(|r| r.0.as_str()),
        Some(SET_RETURN_LATENCY)
    );
    assert_eq!(measure_target(&[int("dest", 5)], &m), Ok(5));
    assert_eq!(external_destinations(&m), vec![], "a failed read is empty");
    // The core's own refusal is then the answer.
    f.set_call_error(
        "run_translated",
        Some(model_err("Piano is not an external MIDI destination")),
    );
    assert_eq!(
        code(commands::run(
            SET_RETURN_LATENCY,
            &[int("dest", 5), text("ms", "3")],
            &mut m
        )),
        Some(ErrorCode::Failed)
    );
}

/// `T/SynthCommandsTests.swift:420-423`.
#[test]
fn external_destinations_are_the_ones_track_synth_offers() {
    let (_, m) = model(synth_fake());
    let ids: Vec<u64> = external_destinations(&m).iter().map(|d| d.id).collect();
    assert_eq!(ids, vec![7]);
}

/// The gesture-serial guard: with a drag open, each command is
/// `unavailable` and nothing reaches the core.
#[test]
fn the_destination_commands_wait_for_a_drag() {
    let (f, mut m) = model(synth_fake());
    assert!(m.begin_gesture("Move Block", vec![(3, 31)]));
    let (edits, calls) = (f.edits(), f.calls());
    let args: [(&str, Args); 4] = [
        (SET_RETURN_LATENCY, vec![int("dest", 7), text("ms", "3")]),
        (SET_SOUND, vec![int("dest", 5), text("sound", "drums")]),
        (ADD_MIDI, vec![text("name", "A"), text("port", "P")]),
        (
            EDIT_MIDI,
            vec![
                int("dest", 7),
                text("name", "N"),
                text("port", "P"),
                int("channel", 1),
            ],
        ),
    ];
    for (id, a) in args {
        let e = commands::run(id, &a, &mut m).unwrap_err();
        assert_eq!(
            (e.code, e.message.as_str()),
            (ErrorCode::Unavailable, GESTURE_OPEN),
            "{id}"
        );
    }
    let e = measure_target(&[int("dest", 7)], &m).unwrap_err();
    assert_eq!(
        (e.code, e.message.as_str()),
        (ErrorCode::Unavailable, GESTURE_OPEN)
    );
    assert_eq!(f.edits(), edits);
    assert_eq!(f.calls(), calls);
    assert!(translated(&f).is_empty());
    assert!(f.measures().is_empty());
    assert!(f.builtin_sounds().is_empty());
}

/// The routing through `commands`: every id is listed, enabled with a
/// document, never checked, key-only from a menu or key, and Measure is
/// the channel pump's alone.
#[test]
fn the_destination_commands_route_through_commands() {
    let (f, mut m) = model(synth_fake());
    assert_eq!(
        DESTINATION_COMMANDS,
        &[
            SET_RETURN_LATENCY,
            SET_SOUND,
            MEASURE_RETURN,
            ADD_MIDI,
            EDIT_MIDI
        ]
    );
    for id in DESTINATION_COMMANDS {
        assert!(commands::enabled(id, &m), "{id}");
        assert!(!commands::is_on(id, &m), "{id}");
        let e = commands::perform_from_menu(id, &mut m).unwrap_err();
        assert_eq!(
            (e.code, e.message),
            (ErrorCode::Unavailable, format!("There is no command {id}.")),
            "{id}"
        );
    }
    let e = commands::run(MEASURE_RETURN, &[int("dest", 7)], &mut m).unwrap_err();
    assert_eq!(
        (e.code, e.message.as_str()),
        (
            ErrorCode::Unavailable,
            "There is no command destination.measure_return."
        )
    );
    assert!(f.measures().is_empty());
    assert!(translated(&f).is_empty());
}

/// Measure's checks run before the core: bad ids are `invalid_params`,
/// and nothing is measured.
#[test]
fn measure_target_checks_before_the_core() {
    let (f, m) = model(synth_fake());
    for args in [
        vec![int("dest", 5)],
        vec![int("dest", 99)],
        vec![int("dest", -1)],
        vec![text("dest", "x")],
        vec![int("dest", i64::MAX)],
        vec![],
    ] {
        let e = measure_target(&args, &m).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidParams, "{args:?}");
    }
    assert_eq!(
        measure_target(&[], &m).unwrap_err().message,
        "destination.measure_return: `dest` names a destination"
    );
    assert_eq!(
        measure_target(&[int("dest", 5)], &m).unwrap_err().message,
        "destination.measure_return: destination 5 is not an external MIDI destination"
    );
    assert!(f.measures().is_empty());
    assert_eq!(measure_target(&[int("dest", 7)], &m), Ok(7));
}

/// `applyMeasured` (`M/SynthCommands.swift:106-108`): no stale snapshot.
#[test]
fn apply_measured_keeps_a_newer_document() {
    let (f, mut m) = model(synth_fake());
    commands::run(
        SET_RETURN_LATENCY,
        &[int("dest", 7), text("ms", "3")],
        &mut m,
    )
    .unwrap();
    let now = m.snapshot().version;
    assert!(now > 0);
    f.set_undo_label(Some("Set Return Latency"));
    let mut stale = m.snapshot().clone();
    stale.version = now - 1;
    stale.undo_label = Some("Stale".into());
    f.log_snapshots(true);
    let before = f.calls().iter().filter(|c| *c == "snapshot").count();
    apply_measured(
        &mut m,
        &MeasureRow {
            return_latency_ms: 25.,
            onsets: 5,
            snapshot: stale,
        },
    );
    assert_eq!(m.snapshot().version, now);
    assert_eq!(
        m.snapshot().undo_label.as_deref(),
        Some("Set Return Latency")
    );
    let reads = f.calls().iter().filter(|c| *c == "snapshot").count();
    assert_eq!(reads - before, 1, "one fresh read");
    let mut newer = m.snapshot().clone();
    newer.version = now + 1;
    newer.undo_label = Some("Measured".into());
    apply_measured(
        &mut m,
        &MeasureRow {
            return_latency_ms: 25.,
            onsets: 5,
            snapshot: newer,
        },
    );
    assert_eq!(m.snapshot().version, now + 1);
    assert_eq!(m.snapshot().undo_label.as_deref(), Some("Measured"));
    assert_eq!(
        f.calls().iter().filter(|c| *c == "snapshot").count(),
        reads,
        "no read for a newer row"
    );
    assert_eq!(
        measured_message(&MeasureRow {
            return_latency_ms: 25.,
            onsets: 5,
            snapshot: m.snapshot().clone(),
        }),
        "Return latency 25.0 ms (5 of 5 notes heard)."
    );
}

/// `T/SynthCommandsTests.swift:268-296`: the core's Busy messages pass
/// through unchanged; its other refusals are `failed` "Measure Failed: "
/// and its words (`thrown(_, "Measure Failed")`), no dialog.
#[test]
fn measure_failure_keeps_the_cores_words() {
    for busy in [
        "Finish the open edit first (measured 25.0 ms).",
        "Finish the open edit first.",
        "Another measurement is running.",
        "Stop the transport first: Measure runs with it stopped.",
        "Stop recording first.",
    ] {
        let e = measure_failure(&busy_err(busy));
        assert_eq!((e.code, e.message.as_str()), (ErrorCode::Busy, busy));
    }
    for (error, words) in [
        (
            VizError::Engine {
                message:
                    "the measurement did not finish: it timed out, or the audio device stopped"
                        .into(),
            },
            "did not finish",
        ),
        (
            VizError::Engine {
                message: "the measurement stopped before it finished: the audio device went away"
                    .into(),
            },
            "stopped before it finished",
        ),
        (
            model_err(
                "no lane records the return of Fake Synth: set one up with Track Synth first",
            ),
            "Track Synth first",
        ),
        (
            model_err("No signal on the synth's return input"),
            "No signal",
        ),
    ] {
        let e = measure_failure(&error);
        assert_eq!(e.code, ErrorCode::Failed, "{words}");
        assert!(e.message.contains(words), "{words}: {}", e.message);
        assert!(e.message.starts_with("Measure Failed: "), "{}", e.message);
        assert_eq!(e.dialog, None);
    }
}

/// Gap slice Task 13: a destination command that names only some of its
/// targets is refused; it is never completed from anything else, and
/// nothing is edited.
#[test]
fn partly_named_destination_forms_are_refused() {
    let (f, mut m) = model(synth_fake());
    let (edits, calls) = (f.edits(), f.calls());
    for (id, args) in [
        (EDIT_MIDI, vec![int("dest", 7)]),
        (EDIT_MIDI, vec![int("dest", 7), text("name", "Synth 2")]),
        (
            EDIT_MIDI,
            vec![text("name", "Synth 2"), text("port", "Fake Synth")],
        ),
        (SET_RETURN_LATENCY, vec![int("dest", 7)]),
        (SET_RETURN_LATENCY, vec![text("ms", "3")]),
        (ADD_MIDI, vec![text("name", "Synth 2")]),
        (ADD_MIDI, vec![text("port", "Fake Synth")]),
    ] {
        assert_eq!(
            code(commands::run(id, &args, &mut m)),
            Some(ErrorCode::InvalidParams),
            "{id} {args:?}"
        );
    }
    assert!(translated(&f).is_empty());
    assert_eq!((f.edits(), f.calls()), (edits, calls));
}
