//! The track routing commands on the control channel (slice 10h Task 3):
//! `lane.set_mpe` and `destination.set_mpe` (`T/MpeCommandsTests.swift`),
//! `lane.set_input_fx` (`T/InputFxCommandsTests.swift`) and
//! `lane.track_synth` (`T/SynthCommandsTests.swift:54-105,326-344`), each
//! ported with every assertion: hostile arguments never reach the core,
//! the core's refusals are the call's failure, and an open drag keeps
//! every routing command off.

use std::sync::Arc;
use std::time::Instant;

use core_control::registry::ArgValue;
use core_control::{ControlError, ErrorCode};
use vizdaw_app::DocumentModel;
use vizdaw_app::commands::{self, Ran};
use vizdaw_app::editor::GESTURE_OPEN;
use vizdaw_app::testing::{FakeSession, editor_fake, mixer_fake};
use vizdaw_app::track_routing::ROUTING_COMMANDS;
use vizdaw_ffi::VizError;
use vizdaw_ffi::control::ControlValue;
use vizdaw_ffi::events::AutomationTargetRow;

const SET_LANE: &str = "lane.set_mpe";
const SET_DEST: &str = "destination.set_mpe";
const SET_INPUT_FX: &str = "lane.set_input_fx";
const TRACK_SYNTH: &str = "lane.track_synth";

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

fn flag(name: &str, v: bool) -> (String, ArgValue) {
    (name.into(), ArgValue::Flag(v))
}

fn code(r: Result<Ran, ControlError>) -> Option<ErrorCode> {
    r.err().map(|e| e.code)
}

fn failure(r: Result<Ran, ControlError>) -> Option<(ErrorCode, String)> {
    r.err().map(|e| (e.code, e.message))
}

fn model_err(m: &str) -> VizError {
    VizError::Model { message: m.into() }
}

fn busy_err(m: &str) -> VizError {
    VizError::Busy { message: m.into() }
}

/// What `f`'s `run_translated` calls were given, in the channel's own
/// terms: the model edit of the MPE and input effect commands is the
/// translator table's (gap slice Task 13; `translate_routing` checks the
/// values).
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

fn with(mut base: Args, more: Args) -> Args {
    base.extend(more);
    base
}

/// `T/MpeCommandsTests.swift:25-53`.
#[test]
fn mpe_commands_check_their_arguments() {
    let (f, mut m) = model(editor_fake());
    let lane = |a: Args, m: &mut DocumentModel| {
        commands::run(SET_LANE, &with(vec![int("seq", 3), int("lane", 31)], a), m)
    };
    let dest =
        |a: Args, m: &mut DocumentModel| commands::run(SET_DEST, &with(vec![int("dest", 4)], a), m);
    let last = |f: &FakeSession| translated(f).pop().unwrap();
    let on_lane = |a: Args| {
        (
            SET_LANE.to_owned(),
            with(vec![int("seq", 3), int("lane", 31)], a),
        )
    };
    assert_eq!(code(lane(vec![text("zone", "lower")], &mut m)), None);
    assert_eq!(last(&f), on_lane(vec![text("zone", "lower")]));
    let upper = vec![
        text("zone", "upper"),
        int("members", 7),
        int("bend_range", 24),
    ];
    assert_eq!(code(lane(upper.clone(), &mut m)), None);
    assert_eq!(last(&f), on_lane(upper));
    assert_eq!(code(lane(vec![text("zone", "off")], &mut m)), None);
    assert_eq!(last(&f), on_lane(vec![text("zone", "off")]));
    assert!(f.edits().is_empty(), "no edit of the app's own");
    assert_eq!(
        code(dest(vec![text("zone", "upper"), int("members", 2)], &mut m)),
        None
    );
    assert_eq!(
        last(&f),
        (
            SET_DEST.to_owned(),
            vec![int("dest", 4), text("zone", "upper"), int("members", 2)]
        )
    );
    let (edits, calls) = (f.edits(), f.calls());
    for bad in [
        vec![text("zone", "middle")],
        vec![],
        vec![text("zone", "lower"), int("members", 0)],
        vec![text("zone", "lower"), int("members", 16)],
        vec![text("zone", "lower"), int("bend_range", 97)],
        vec![text("zone", "lower"), int("bend_range", 0)],
        vec![text("zone", "off"), int("members", 3)],
        vec![text("zone", "off"), int("bend_range", 48)],
        // Wrong types and repeats.
        vec![int("zone", 1)],
        vec![text("zone", "lower"), text("members", "7")],
        vec![text("zone", "lower"), text("zone", "upper")],
    ] {
        assert_eq!(
            code(lane(bad.clone(), &mut m)),
            Some(ErrorCode::InvalidParams),
            "{bad:?}"
        );
        assert_eq!(
            code(dest(bad.clone(), &mut m)),
            Some(ErrorCode::InvalidParams),
            "{bad:?}"
        );
    }
    let tail = "; `zone` is off, lower or upper, `members` 1 to 15 and `bend_range` 1 to 96 (neither with off)";
    assert_eq!(
        failure(commands::run(
            SET_LANE,
            &[int("seq", 3), text("zone", "lower")],
            &mut m
        )),
        Some((
            ErrorCode::InvalidParams,
            format!("lane.set_mpe: `seq` and `lane` name the track{tail}")
        ))
    );
    assert_eq!(
        failure(commands::run(SET_DEST, &[text("zone", "lower")], &mut m)),
        Some((
            ErrorCode::InvalidParams,
            format!("destination.set_mpe: `dest` names a destination{tail}")
        ))
    );
    assert_eq!(
        code(commands::run(
            SET_DEST,
            &[text("dest", "4"), text("zone", "lower")],
            &mut m
        )),
        Some(ErrorCode::InvalidParams)
    );
    assert_eq!(f.edits(), edits, "nothing reached the core");
    assert_eq!(f.calls(), calls, "nothing reached the core");
    let made = translated(&f).len();
    f.set_edit_error(Some(model_err("unknown lane")));
    assert_eq!(
        failure(lane(vec![text("zone", "lower")], &mut m)),
        Some((ErrorCode::Failed, "unknown lane".into()))
    );
    f.set_edit_error(None);
    f.set_call_error("run_translated", Some(model_err("no destination 4")));
    assert_eq!(
        failure(dest(vec![text("zone", "lower")], &mut m)),
        Some((ErrorCode::Failed, "no destination 4".into()))
    );
    f.set_call_error("run_translated", Some(busy_err("Busy now.")));
    assert_eq!(
        code(dest(vec![text("zone", "lower")], &mut m)),
        Some(ErrorCode::Busy)
    );
    assert_eq!(translated(&f).len(), made, "refused ones made no edit");
}

/// `T/InputFxCommandsTests.swift:26-50`.
#[test]
fn input_fx_commands_check_their_arguments() {
    let (f, mut m) = model(editor_fake());
    let run = |args: Args, m: &mut DocumentModel| commands::run(SET_INPUT_FX, &args, m);
    let chain = r#"[{"kind": {"transpose": {"semitones": 12}}}]"#;
    assert_eq!(
        code(run(
            vec![int("seq", 3), int("lane", 31), text("chain", chain)],
            &mut m
        )),
        None
    );
    let on = |chain: &str| {
        (
            SET_INPUT_FX.to_owned(),
            vec![int("seq", 3), int("lane", 31), text("chain", chain)],
        )
    };
    assert_eq!(translated(&f).last(), Some(&on(chain)));
    assert_eq!(
        code(run(
            vec![int("seq", 3), int("lane", 31), text("chain", "[]")],
            &mut m
        )),
        None
    );
    assert_eq!(translated(&f).last(), Some(&on("[]")));
    let (edits, calls) = (f.edits(), f.calls());
    for bad in [
        "",
        "{",
        "[1]",
        r#"[{"kind": {"flanger": {}}}]"#,
        r#"[{"kind": {"transpose": {"semitones": 300}}}]"#,
    ] {
        let e = failure(run(
            vec![int("seq", 3), int("lane", 31), text("chain", bad)],
            &mut m,
        ));
        let (c, message) = e.expect(bad);
        assert_eq!(c, ErrorCode::InvalidParams, "{bad}");
        assert!(
            message.starts_with("lane.set_input_fx: not an input effect chain"),
            "{bad}: {message}"
        );
    }
    assert_eq!(
        failure(run(vec![int("lane", 31), text("chain", "[]")], &mut m)),
        Some((
            ErrorCode::InvalidParams,
            "lane.set_input_fx: `seq` and `lane` name the track".into()
        ))
    );
    assert_eq!(
        code(run(vec![int("seq", 3), text("chain", "[]")], &mut m)),
        Some(ErrorCode::InvalidParams)
    );
    assert_eq!(
        failure(run(vec![int("seq", 3), int("lane", 31)], &mut m)),
        Some((
            ErrorCode::InvalidParams,
            "lane.set_input_fx: `chain` is the effect chain as JSON".into()
        ))
    );
    assert_eq!(
        code(run(
            vec![int("seq", -3), int("lane", 31), text("chain", "[]")],
            &mut m
        )),
        Some(ErrorCode::InvalidParams)
    );
    assert_eq!(
        code(run(
            vec![int("seq", 3), int("lane", 31), int("chain", 1)],
            &mut m
        )),
        Some(ErrorCode::InvalidParams)
    );
    assert_eq!(f.edits(), edits, "nothing reached the core");
    assert_eq!(f.calls(), calls, "nothing reached the core");
    f.set_edit_error(Some(model_err("out of range: arpeggiator.octaves")));
    assert_eq!(
        failure(run(
            vec![int("seq", 3), int("lane", 31), text("chain", "[]")],
            &mut m
        )),
        Some((
            ErrorCode::Failed,
            "out of range: arpeggiator.octaves".into()
        ))
    );
    f.set_edit_error(Some(busy_err("Finish the open edit first.")));
    assert_eq!(
        code(run(
            vec![int("seq", 3), int("lane", 31), text("chain", "[]")],
            &mut m
        )),
        Some(ErrorCode::Busy)
    );
    f.set_edit_error(None);
}

/// A chain that parses but breaks the model's rules (nine effects, one
/// over the eight) reaches the translator table, whose refusal is
/// `failed` (`translate_routing` checks the refusal itself).
#[test]
fn nine_effects_reach_the_core_and_fail() {
    let (f, mut m) = model(editor_fake());
    let one = r#"{"kind": {"transpose": {"semitones": 1}}}"#;
    let chain = format!("[{}]", [one; 9].join(", "));
    f.set_call_error("run_translated", Some(model_err("too many input effects")));
    let before = translated(&f).len();
    let e = failure(commands::run(
        SET_INPUT_FX,
        &[int("seq", 3), int("lane", 31), text("chain", &chain)],
        &mut m,
    ));
    assert_eq!(
        e,
        Some((ErrorCode::Failed, "too many input effects".into()))
    );
    assert_eq!(translated(&f).len(), before, "refused: no edit made");
    f.set_call_error("run_translated", None);
    commands::run(
        SET_INPUT_FX,
        &[int("seq", 3), int("lane", 31), text("chain", &chain)],
        &mut m,
    )
    .unwrap();
    assert_eq!(
        translated(&f).last().map(|c| c.0.as_str()),
        Some(SET_INPUT_FX),
        "the nine effects went to the table whole"
    );
}

/// `T/InputFxCommandsTests.swift:52-60`, for every routing command: an
/// open drag keeps each off, and nothing is sent.
#[test]
fn a_drag_keeps_the_channel_off() {
    let (f, mut m) = model(editor_fake());
    assert!(m.begin_gesture("Move Block", vec![(3, 31)]));
    let (edits, calls) = (f.edits(), f.calls());
    let synths = f.track_synth_calls().len();
    let args: [(&str, Args); 5] = [
        ("lane.set_output", vec![int("lane", 31), int("output", 5)]),
        (
            SET_LANE,
            vec![int("seq", 3), int("lane", 31), text("zone", "lower")],
        ),
        (SET_DEST, vec![int("dest", 4), text("zone", "lower")]),
        (
            SET_INPUT_FX,
            vec![int("seq", 3), int("lane", 31), text("chain", "[]")],
        ),
        (TRACK_SYNTH, vec![int("seq", 3), int("lane", 31)]),
    ];
    assert_eq!(
        args.iter().map(|a| a.0).collect::<Vec<_>>(),
        ROUTING_COMMANDS
    );
    for (id, a) in args {
        assert_eq!(
            failure(commands::run(id, &a, &mut m)),
            Some((ErrorCode::Unavailable, GESTURE_OPEN.into())),
            "{id}"
        );
    }
    assert_eq!(f.edits(), edits);
    assert_eq!(f.calls(), calls);
    assert_eq!(f.track_synth_calls().len(), synths);
}

/// `T/SynthCommandsTests.swift:54-105`.
#[test]
fn track_synth_asks_the_core_with_channels_from_one() {
    let (f, mut m) = model(editor_fake());
    let run = |a: Args, m: &mut DocumentModel| commands::run(TRACK_SYNTH, &a, m);
    let ids = || vec![int("seq", 3), int("lane", 31)];
    let o = run(
        with(
            ids(),
            vec![
                int("channel", 3),
                flag("stereo", true),
                flag("arm_midi", true),
                flag("mute_after", true),
            ],
        ),
        &mut m,
    );
    assert_eq!(failure(o), None);
    assert_eq!(
        f.track_synth_calls().last(),
        Some(&(3, 31, 2, true, true, true))
    );
    // Defaults: channel 1, mono, the MIDI track disarmed, no mute.
    run(ids(), &mut m).unwrap();
    assert_eq!(
        f.track_synth_calls().last(),
        Some(&(3, 31, 0, false, false, false))
    );
    // Hostile channels and missing ids never reach the core.
    let before = f.track_synth_calls().len();
    let (edits, calls) = (f.edits(), f.calls());
    for extra in [
        int("channel", 0),
        int("channel", 257),
        int("channel", -1),
        int("channel", i64::MAX),
        text("channel", "3"),
        text("stereo", "yes"),
    ] {
        assert_eq!(
            code(run(with(ids(), vec![extra.clone()]), &mut m)),
            Some(ErrorCode::InvalidParams),
            "{extra:?}"
        );
    }
    assert_eq!(
        failure(run(with(ids(), vec![int("channel", 0)]), &mut m)).map(|e| e.1),
        Some("lane.track_synth: `channel` is 1 to 256".into())
    );
    for bad in [
        vec![int("lane", 31)],
        vec![int("seq", 3)],
        vec![],
        vec![int("seq", -3), int("lane", 31)],
        // Wrong types: the ids are missing.
        vec![text("seq", "3"), int("lane", 31)],
        vec![int("seq", 3), flag("lane", true)],
    ] {
        assert_eq!(
            code(run(bad.clone(), &mut m)),
            Some(ErrorCode::InvalidParams),
            "{bad:?}"
        );
    }
    assert_eq!(
        failure(run(vec![int("lane", 31)], &mut m)).map(|e| e.1),
        Some("lane.track_synth: `seq` and `lane` name the MIDI track".into())
    );
    assert_eq!(f.track_synth_calls().len(), before);
    assert_eq!(f.edits(), edits);
    assert_eq!(f.calls(), calls);
    // The core's refusals are the call's failure: a track that plays no
    // external synth (the built-in one), an unknown track...
    f.set_synth_error(Some(model_err("Piano is not an external MIDI destination")));
    let e = failure(run(vec![int("seq", 3), int("lane", 30)], &mut m)).unwrap();
    assert!(
        e.0 == ErrorCode::Failed && e.1.contains("external"),
        "{e:?}"
    );
    f.set_synth_error(Some(model_err("no lane 999")));
    assert_eq!(
        failure(run(vec![int("seq", 3), int("lane", 999)], &mut m)),
        Some((ErrorCode::Failed, "no lane 999".into()))
    );
    // ...and recording is `busy`, its message unchanged.
    f.set_synth_error(Some(busy_err("Stop recording first.")));
    assert_eq!(
        failure(run(ids(), &mut m)),
        Some((ErrorCode::Busy, "Stop recording first.".into()))
    );
    assert_eq!(f.track_synth_calls().len(), before);
}

/// `T/SynthCommandsTests.swift:326-344`, the `lane.track_synth` half: an
/// open edit the editor does not see as a gesture (a mixer fader drag)
/// reaches the core, whose refusal is `busy`.
#[test]
fn track_synth_with_a_fader_drag_open_is_busy() {
    let f = Arc::new(mixer_fake());
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.select(Some(3));
    assert!(m.ensure_mixer());
    let fader = AutomationTargetRow::StripFader { strip: 1 };
    m.with_mixer(|x, d| x.touch(d, fader, false)).unwrap();
    assert!(!m.gesture_open());
    let busy = "Finish the open edit first.";
    f.set_synth_error(Some(busy_err(busy)));
    assert_eq!(
        failure(commands::run(
            TRACK_SYNTH,
            &[int("seq", 3), int("lane", 31)],
            &mut m
        )),
        Some((ErrorCode::Busy, busy.into()))
    );
    m.with_mixer(|x, d| x.release(d, fader, Instant::now()))
        .unwrap();
    assert!(f.track_synth_calls().is_empty());
}
