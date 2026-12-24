//! The Region menu's commands (slice 10g Task 1): Swift
//! `T/RegionCommandsTests.swift`, ported by name with every assertion,
//! plus the two-track, second-document and menu-dialog checks of 10g.

use std::sync::Arc;

use core_control::registry::ArgValue;
use core_control::{ControlError, ErrorCode};
use vizdaw_app::DocumentModel;
use vizdaw_app::commands::{self, Ran};
use vizdaw_app::editor::GESTURE_OPEN;
use vizdaw_app::region_commands::{
    self, CROSSFADED_START, NO_CROSSFADE_MESSAGE, NO_CROSSFADE_TARGET, NO_SELECTION,
    ONE_REGION_MESSAGE, OPEN_EXTERNAL, REGION_COMMANDS, RELOAD_EXTERNAL, RegionPrefs,
    SET_FADE_SHAPE,
};
use vizdaw_app::testing::{FakeSession, crossfade_fake, fade_shape_fake, region_fake};
use vizdaw_ffi::VizError;
use vizdaw_ffi::edit::{AudioEdit, CrossfadeLengthRow, EditCommand, LaneRef};
use vizdaw_ffi::events::{EventKindRow, EventRow, FadeRow, FadeShapeRow};
use vizdaw_ffi::selection::SelectionRow;

const CROSSFADE: &str = "region.crossfade";
const REMOVE_CROSSFADE: &str = "region.remove_crossfade";
const NORMALIZE: &str = "region.normalize";
const FADE_IN: &str = "region.fade_in_to_cursor";
const FADE_OUT: &str = "region.fade_out_from_cursor";
const REMOVE_FADES: &str = "region.remove_fades";

type Args = Vec<(String, ArgValue)>;

fn model(f: FakeSession) -> (Arc<FakeSession>, DocumentModel) {
    let f = Arc::new(f);
    let m = DocumentModel::new(f.clone()).unwrap();
    (f, m)
}

fn audio(edit: AudioEdit) -> EditCommand {
    EditCommand::Audio { edit }
}

fn xfade(event: u64, length: CrossfadeLengthRow, shape: FadeShapeRow) -> EditCommand {
    audio(AudioEdit::Crossfade {
        event,
        length,
        shape,
    })
}

fn up_to(frames: u64) -> CrossfadeLengthRow {
    CrossfadeLengthRow::UpTo { frames }
}

fn remove_xfade(event: u64) -> EditCommand {
    audio(AudioEdit::RemoveCrossfade { event })
}

fn select(m: &mut DocumentModel, events: &[u64]) {
    m.set_selection(SelectionRow {
        time_range: None,
        lanes: vec![],
        events: events.to_vec(),
    });
}

/// Swift `pick`: `events` on `lanes` (default: Groove, 3/30).
fn pick_on(m: &mut DocumentModel, events: &[u64], lanes: &[(u64, u64)]) {
    m.set_selection(SelectionRow {
        time_range: None,
        lanes: lanes
            .iter()
            .map(|&(seq, lane)| LaneRef { seq, lane })
            .collect(),
        events: events.to_vec(),
    });
}

/// Runs the waiting Normalize on this thread and lands it (slice 10g
/// Task 2).
fn run_normalize(m: &mut DocumentModel) {
    let req = m.take_normalize_read().expect("a Normalize waits");
    assert!(m.land_normalize(req.run()));
}

fn pick(m: &mut DocumentModel, events: &[u64]) {
    pick_on(m, events, &[(3, 30)]);
}

fn text(name: &str, v: &str) -> (String, ArgValue) {
    (name.to_owned(), ArgValue::Text(v.to_owned()))
}

fn int(name: &str, v: i64) -> (String, ArgValue) {
    (name.to_owned(), ArgValue::Int(v))
}

fn flag(name: &str, v: bool) -> (String, ArgValue) {
    (name.to_owned(), ArgValue::Flag(v))
}

fn ids(seq: i64, lane: i64, event: i64) -> Args {
    vec![int("seq", seq), int("lane", lane), int("event", event)]
}

fn cat(a: &[(String, ArgValue)], b: &[(String, ArgValue)]) -> Args {
    a.iter().chain(b).cloned().collect()
}

fn unavailable(message: &str) -> ControlError {
    ControlError::new(ErrorCode::Unavailable, message)
}

fn status_of(r: &Result<Ran, ControlError>) -> Option<String> {
    r.as_ref().ok().and_then(|r| r.status.clone())
}

fn prefs(ms: f64) -> RegionPrefs {
    RegionPrefs {
        crossfade_ms: ms,
        ..RegionPrefs::default()
    }
}

/// Every command but the crossfades, in menu order.
fn plain_ids() -> Vec<&'static str> {
    REGION_COMMANDS
        .iter()
        .copied()
        .filter(|id| *id != CROSSFADE && *id != REMOVE_CROSSFADE)
        .collect()
}

// Ports of `T/RegionCommandsTests.swift`.

#[test]
fn every_command_needs_selected_events() {
    let (f, mut m) = model(region_fake());
    for id in plain_ids() {
        assert!(!region_commands::enabled(id, &m), "{id}");
        // Normalize asks for its level first; given one, it needs events.
        let args = if id == NORMALIZE {
            vec![text("peak_db", "-0.3")]
        } else {
            vec![]
        };
        // The external pair needs one region (`runExternal`,
        // `M/RegionCommands.swift:399`).
        let message = if id == OPEN_EXTERNAL || id == RELOAD_EXTERNAL {
            ONE_REGION_MESSAGE
        } else {
            NO_SELECTION
        };
        assert_eq!(
            region_commands::run(id, &args, &mut m),
            Err(unavailable(message)),
            "{id}"
        );
    }
    assert!(f.edits().is_empty() && f.normalizations().is_empty());
}

#[test]
fn fades_use_the_transport_position() {
    let (f, mut m) = model(region_fake());
    select(&mut m, &[71]);
    f.set_transport(|t| t.tick = 15_360);
    m.poll_transport().unwrap();
    assert!(region_commands::enabled(FADE_IN, &m));
    assert!(region_commands::run(FADE_IN, &[], &mut m).is_ok());
    assert_eq!(
        f.edits().last(),
        Some(&audio(AudioEdit::FadeTo {
            events: vec![71],
            at: 15_360,
            fade_in: true
        }))
    );
    assert!(region_commands::run(FADE_OUT, &[], &mut m).is_ok());
    assert_eq!(
        f.edits().last(),
        Some(&audio(AudioEdit::FadeTo {
            events: vec![71],
            at: 15_360,
            fade_in: false
        }))
    );
    assert!(region_commands::run(REMOVE_FADES, &[], &mut m).is_ok());
    assert_eq!(
        f.edits().last(),
        Some(&audio(AudioEdit::RemoveFades { events: vec![71] }))
    );
    let sentence = "the cursor is not inside a selected audio region";
    f.set_edit_error(Some(VizError::Model {
        message: sentence.into(),
    }));
    assert_eq!(
        region_commands::run(FADE_IN, &[], &mut m),
        Err(ControlError::new(ErrorCode::Failed, sentence))
    );
}

#[test]
fn normalize_sends_the_peak_and_reports_busy() {
    let (f, mut m) = model(region_fake());
    select(&mut m, &[71, 72]);
    assert!(region_commands::run(NORMALIZE, &[text("peak_db", "-1")], &mut m).is_ok());
    run_normalize(&mut m);
    assert_eq!(f.normalizations().last(), Some(&(vec![71, 72], -1.0)));
    // Without a level the channel names the dialog.
    let e = region_commands::run(NORMALIZE, &[], &mut m).unwrap_err();
    assert_eq!(e.code, ErrorCode::DialogRequired);
    assert_eq!(e.dialog.as_deref(), Some("Normalize"));
    assert!(region_commands::run(NORMALIZE, &[text("peak_db", "\u{2212}0.3")], &mut m).is_ok());
    run_normalize(&mut m);
    assert_eq!(
        f.normalizations().last().map(|n| n.1),
        Some(region_commands::DEFAULT_PEAK_DB as f32)
    );
    f.set_normalize_error(Some(VizError::Busy {
        message: "still being built".into(),
    }));
    // It answers when the measure starts (slice 10g Ruling 2): busy lands
    // later, in the status line.
    assert!(region_commands::run(NORMALIZE, &[text("peak_db", "-1")], &mut m).is_ok());
    run_normalize(&mut m);
    assert_eq!(m.status(), Some("still being built"));
    f.set_normalize_error(None);
    for bad in ["0.5", "-96.5", "nan", "inf"] {
        assert_eq!(
            region_commands::run(NORMALIZE, &[text("peak_db", bad)], &mut m),
            Err(ControlError::new(
                ErrorCode::InvalidParams,
                "`peak_db` must be a level from -96 to 0 dB, like \"-0.3\""
            )),
            "{bad} was accepted"
        );
    }
    assert_eq!(f.normalizations().len(), 2);
}

#[test]
fn peak_text_parses() {
    assert_eq!(region_commands::parse_peak("-0.3"), Some(-0.3));
    assert_eq!(region_commands::parse_peak(" \u{2212}1 "), Some(-1.0));
    assert_eq!(region_commands::parse_peak("0"), Some(0.0));
    for bad in [
        "", "abc", "nan", "inf", "-inf", "1", "-96.01", "1e999", "0x10", "-0.3dB", "-97",
    ] {
        assert_eq!(region_commands::parse_peak(bad), None, "{bad}");
    }
}

#[test]
fn a_gesture_blocks_the_commands() {
    let (f, mut m) = model(region_fake());
    select(&mut m, &[71]);
    assert!(m.begin_gesture("Drag", vec![]));
    assert!(!region_commands::enabled(REMOVE_FADES, &m));
    assert_eq!(
        region_commands::run(REMOVE_FADES, &[], &mut m),
        Err(unavailable(GESTURE_OPEN))
    );
    assert_eq!(
        region_commands::run(NORMALIZE, &[text("peak_db", "-1")], &mut m),
        Err(unavailable(GESTURE_OPEN))
    );
    assert!(f.normalizations().is_empty());
    assert!(f.edits().is_empty());
}

// Crossfades (plan 6c Task 5).

#[test]
fn crossfade_targets_the_later_region() {
    let (f, mut m) = model(crossfade_fake());
    for events in [[11].as_slice(), &[10, 11], &[11, 10]] {
        pick(&mut m, events);
        let t = region_commands::crossfade_target(&m);
        assert_eq!(t.as_ref().map(|t| t.0.id), Some(11), "{events:?}");
        assert_eq!(t.map(|t| t.1), Some((3, 30)));
    }
    pick(&mut m, &[10]);
    assert_eq!(region_commands::crossfade_target(&m), None);
    pick(&mut m, &[]);
    assert_eq!(region_commands::crossfade_target(&m), None);
    pick_on(&mut m, &[1], &[(3, 31)]);
    assert_eq!(region_commands::crossfade_target(&m), None, "the note");
    pick_on(&mut m, &[11, 12], &[(3, 30), (3, 31)]);
    assert_eq!(region_commands::crossfade_target(&m), None, "two tracks");
    pick_on(&mut m, &[10, 11, 12], &[(3, 30), (3, 31)]);
    assert_eq!(region_commands::crossfade_target(&m), None);
    // A duplicated id is no target either.
    pick(&mut m, &[11, 11]);
    assert_eq!(m.selection().events, [11, 11]);
    assert_eq!(region_commands::crossfade_target(&m), None, "duplicated");
    assert!(f.edits().is_empty());
}

#[test]
fn menu_crossfade_sends_the_default_up_to() {
    let (f, mut m) = model(crossfade_fake());
    m.set_region_prefs(prefs(10.));
    pick(&mut m, &[10, 11]);
    assert!(region_commands::enabled(CROSSFADE, &m));
    assert!(region_commands::perform_from_menu(CROSSFADE, &mut m).is_ok());
    assert_eq!(
        f.edits(),
        vec![xfade(11, up_to(480), FadeShapeRow::EqualPower)]
    );
    pick(&mut m, &[10]);
    assert!(!region_commands::enabled(CROSSFADE, &m));
    assert_eq!(
        region_commands::perform_from_menu(CROSSFADE, &mut m),
        Err(unavailable(NO_CROSSFADE_TARGET))
    );
    assert_eq!(m.status(), Some(NO_CROSSFADE_TARGET));
    assert_eq!(f.edits().len(), 1);
}

#[test]
fn crossfade_channel_builds_the_edit() {
    let (f, mut m) = model(crossfade_fake());
    m.set_region_prefs(prefs(10.));
    let by_ids = ids(3, 30, 11);
    let out = region_commands::run(
        CROSSFADE,
        &cat(
            &by_ids,
            &[text("length_ms", "100"), text("shape", "linear")],
        ),
        &mut m,
    );
    assert!(out.is_ok(), "{out:?}");
    // Gap slice Task 14: with its length the ids' form is the translator
    // table's (Co-Producer's preview builds the same).
    assert_eq!(
        f.translated_run().last().map(|(id, _)| id.as_str()),
        Some(CROSSFADE)
    );
    assert!(f.edits().is_empty());
    for (name, shape) in [
        ("equal_power", FadeShapeRow::EqualPower),
        ("exponential", FadeShapeRow::Exponential),
        ("s_curve", FadeShapeRow::SCurve),
    ] {
        let _ = region_commands::run(CROSSFADE, &cat(&by_ids, &[text("shape", name)]), &mut m);
        assert_eq!(f.edits().last(), Some(&xfade(11, up_to(480), shape)));
    }
    // No arguments: the selection, as the menu.
    pick(&mut m, &[10, 11]);
    m.set_region_prefs(prefs(20.));
    let _ = region_commands::run(CROSSFADE, &[], &mut m);
    assert_eq!(
        f.edits().last(),
        Some(&xfade(11, up_to(960), FadeShapeRow::EqualPower))
    );
    // Remove, by ids.
    let r = region_commands::run(REMOVE_CROSSFADE, &by_ids, &mut m);
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(
        f.translated_run().last().map(|(id, _)| id.as_str()),
        Some(REMOVE_CROSSFADE)
    );
}

#[test]
fn crossfade_channel_refuses_hostile_arguments() {
    let (f, mut m) = model(crossfade_fake());
    let mut refused = |id: &str, args: &[(String, ArgValue)], param: &str, why: &str| {
        let out = region_commands::run(id, args, &mut m);
        let Err(e) = out else {
            panic!("{why}: {out:?}");
        };
        assert_eq!(e.code, ErrorCode::InvalidParams, "{why}: {e:?}");
        assert!(
            e.message.contains(id) && e.message.contains(&format!("`{param}`")),
            "{why}: {}",
            e.message
        );
        e.message
    };
    for bad in [
        "0", "-5", "NaN", "inf", "1e400", "", "abc", "3600001", "0x10", " ",
    ] {
        refused(
            CROSSFADE,
            &cat(&ids(3, 30, 11), &[text("length_ms", bad)]),
            "length_ms",
            bad,
        );
    }
    refused(
        CROSSFADE,
        &cat(&ids(3, 30, 11), &[int("length_ms", 5)]),
        "length_ms",
        "int",
    );
    refused(CROSSFADE, &[text("shape", "cubic")], "shape", "cubic");
    refused(CROSSFADE, &[int("shape", 1)], "shape", "int shape");
    let all = ids(3, 30, 11);
    let partials: [(Args, &str); 4] = [
        (all[..2].to_vec(), "event"),
        (vec![all[2].clone()], "seq"),
        (vec![all[0].clone()], "lane"),
        (vec![all[1].clone()], "seq"),
    ];
    for (part, missing) in &partials {
        for id in [CROSSFADE, REMOVE_CROSSFADE] {
            let message = refused(id, part, missing, &format!("partial {part:?} {id}"));
            assert!(
                message.contains(&format!("`{missing}` is missing")),
                "{message}"
            );
        }
    }
    let twice = [text("length_ms", "5"), text("length_ms", "6")];
    refused(
        CROSSFADE,
        &cat(&all, &twice),
        "length_ms",
        "duplicated length_ms",
    );
    refused(
        CROSSFADE,
        &cat(&all, &[all[0].clone()]),
        "seq",
        "duplicated seq",
    );
    refused(
        CROSSFADE,
        &ids(3, 30, i64::MAX),
        "event",
        "event at Int64.max",
    );
    refused(
        CROSSFADE,
        &ids(i64::MAX, 30, 11),
        "lane",
        "seq at Int64.max",
    );
    refused(
        CROSSFADE,
        &[all[0].clone(), all[1].clone(), text("event", "11.5")],
        "event",
        "text id",
    );
    refused(
        CROSSFADE,
        &[all[0].clone(), all[1].clone(), flag("event", true)],
        "event",
        "flag id",
    );
    refused(CROSSFADE, &ids(3, 31, 1), "event", "the note");
    refused(CROSSFADE, &ids(3, 30, 999), "event", "unknown event");
    refused(
        CROSSFADE,
        &ids(3, 30, 12),
        "event",
        "another track's region",
    );
    refused(CROSSFADE, &ids(3, 99, 11), "lane", "unknown track");
    refused(CROSSFADE, &ids(-1, 30, 11), "seq", "negative");
    refused(
        REMOVE_CROSSFADE,
        &ids(3, 31, 1),
        "event",
        "remove on the note",
    );
    let wrong_type = vec![text("seq", "3"), int("lane", 30), int("event", 11)];
    refused(CROSSFADE, &wrong_type, "seq", "text id");
    assert!(
        f.edits().is_empty(),
        "none of them reached the session's edit"
    );
    // A, which starts inside nothing, reaches the core and fails with its
    // sentence.
    f.set_edit_error(Some(VizError::Model {
        message: "that region does not start inside another".into(),
    }));
    let e = region_commands::run(CROSSFADE, &ids(3, 30, 10), &mut m).unwrap_err();
    assert_eq!(e.code, ErrorCode::Failed);
    assert!(
        e.message
            .contains("that region does not start inside another")
    );
    assert!(e.message.contains("Crossfade Failed"));
}

#[test]
fn crossfade_channel_carries_the_settle_notes() {
    let (f, mut m) = model(crossfade_fake());
    pick(&mut m, &[11]);
    let mut s = f.snap();
    s.version += 1;
    s.edit_notes = vec!["The crossfade was shortened to fit.".into()];
    f.bump(s);
    let out = region_commands::run(CROSSFADE, &[], &mut m);
    assert!(
        status_of(&out).is_some_and(|s| s.contains("The crossfade was shortened to fit.")),
        "{out:?}"
    );
}

#[test]
fn crossfade_is_unavailable_during_a_gesture() {
    let (f, mut m) = model(crossfade_fake());
    pick(&mut m, &[11]);
    assert!(m.begin_gesture("Drag", vec![]));
    assert!(!region_commands::enabled(CROSSFADE, &m));
    assert_eq!(
        region_commands::perform_from_menu(CROSSFADE, &mut m),
        Err(unavailable(GESTURE_OPEN))
    );
    assert_eq!(
        region_commands::perform_from_menu(REMOVE_CROSSFADE, &mut m),
        Err(unavailable(GESTURE_OPEN))
    );
    let out = region_commands::run(CROSSFADE, &[], &mut m);
    assert_eq!(out.map_err(|e| e.code), Err(ErrorCode::Unavailable));
    assert!(f.edits().is_empty());
}

#[test]
fn remove_crossfade_needs_a_crossfade() {
    let (f, mut m) = model(crossfade_fake());
    pick(&mut m, &[10, 11]);
    assert!(region_commands::enabled(REMOVE_CROSSFADE, &m));
    assert!(region_commands::perform_from_menu(REMOVE_CROSSFADE, &mut m).is_ok());
    assert_eq!(f.edits(), vec![remove_xfade(11)]);
    // The later region has an overlap but no crossfade flag.
    let mut b = region(11, 30_720, 61_440, 96_000);
    b.overlap_with = Some(10);
    b.overlap_frames = 24_000;
    f.set_events(3, 30, vec![region(10, 0, 61_440, 96_000), b]);
    let mut s = f.snap();
    s.version += 1;
    m.apply(s);
    assert!(!region_commands::enabled(REMOVE_CROSSFADE, &m));
    assert_eq!(
        region_commands::perform_from_menu(REMOVE_CROSSFADE, &mut m),
        Err(unavailable("The selected region has no crossfade."))
    );
    pick(&mut m, &[10]);
    assert_eq!(
        region_commands::perform_from_menu(REMOVE_CROSSFADE, &mut m),
        Err(unavailable(NO_CROSSFADE_MESSAGE))
    );
    assert_eq!(f.edits().len(), 1);
}

#[test]
fn crossfade_ids_never_run_fade_to() {
    let (f, mut m) = model(crossfade_fake());
    pick(&mut m, &[10, 11]);
    for id in [CROSSFADE, REMOVE_CROSSFADE] {
        assert!(REGION_COMMANDS.contains(&id));
        let _ = commands::perform_from_menu(id, &mut m);
        let _ = commands::run(id, &[], &mut m);
    }
    assert_eq!(
        f.edits(),
        vec![
            xfade(11, up_to(480), FadeShapeRow::EqualPower),
            xfade(11, up_to(480), FadeShapeRow::EqualPower),
            remove_xfade(11),
            remove_xfade(11),
        ]
    );
    // No target: nothing is sent, and the sentence is the crossfade's.
    let before = f.edits().len();
    pick_on(&mut m, &[], &[]);
    for id in [CROSSFADE, REMOVE_CROSSFADE] {
        assert!(!commands::enabled(id, &m));
        assert!(commands::perform_from_menu(id, &mut m).is_err());
        let out = commands::run(id, &[], &mut m);
        assert_eq!(out.map_err(|e| e.code), Err(ErrorCode::Unavailable), "{id}");
    }
    assert_eq!(f.edits().len(), before);
    // The default length comes from the settings stamped on the document.
    m.set_region_prefs(prefs(50.));
    pick(&mut m, &[11]);
    let _ = commands::run(CROSSFADE, &[], &mut m);
    assert_eq!(
        f.edits().last(),
        Some(&xfade(11, up_to(2_400), FadeShapeRow::EqualPower))
    );
}

#[test]
fn channel_remove_without_a_crossfade_is_unavailable_before_the_core() {
    let f = crossfade_fake();
    let mut b = region(11, 30_720, 61_440, 96_000);
    b.overlap_with = Some(10);
    b.overlap_frames = 24_000;
    f.set_events(3, 30, vec![region(10, 0, 61_440, 96_000), b]);
    let (f, mut m) = model(f);
    pick(&mut m, &[11]);
    assert_eq!(
        region_commands::run(REMOVE_CROSSFADE, &[], &mut m),
        Err(unavailable("The selected region has no crossfade."))
    );
    assert!(f.edits().is_empty());
}

#[test]
fn a_bad_default_length_still_makes_one_frame() {
    let (f, mut m) = model(crossfade_fake());
    pick(&mut m, &[11]);
    for ms in [f64::NAN, 0., -4.] {
        m.set_region_prefs(prefs(ms));
        assert!(region_commands::perform_from_menu(CROSSFADE, &mut m).is_ok());
        assert_eq!(
            f.edits().last(),
            Some(&xfade(11, up_to(1), FadeShapeRow::EqualPower))
        );
    }
}

// region.set_fade_shape (plan release-fixes Task 7).

fn fade(length: i64, shape: FadeShapeRow) -> FadeRow {
    FadeRow { length, shape }
}

fn set_fades(event: u64, fade_in: FadeRow, fade_out: FadeRow) -> EditCommand {
    audio(AudioEdit::SetFades {
        event,
        fade_in,
        fade_out,
    })
}

/// The ids of `f`'s `run_translated` calls.
fn translated(f: &FakeSession) -> Vec<String> {
    f.translated_run().into_iter().map(|(id, _)| id).collect()
}

#[test]
fn set_fade_shape_keeps_the_length() {
    let (f, mut m) = model(fade_shape_fake());
    let out = region_commands::run(
        SET_FADE_SHAPE,
        &cat(
            &ids(3, 30, 13),
            &[text("fade", "out"), text("shape", "s_curve")],
        ),
        &mut m,
    );
    assert_eq!(
        status_of(&out).as_deref(),
        Some("Fade Out: S-Curve"),
        "{out:?}"
    );
    // Gap slice Task 2: the explicit form (`seq`, `lane`, `event`) builds
    // through the translator table, which keeps the length in the core.
    assert!(f.edits().is_empty(), "{:?}", f.edits());
    assert_eq!(translated(&f), vec![SET_FADE_SHAPE.to_owned()]);
    // The selection, without ids; the fade in of a region that is not
    // crossfaded.
    pick(&mut m, &[13]);
    let sel = region_commands::run(
        SET_FADE_SHAPE,
        &[text("fade", "in"), text("shape", "exponential")],
        &mut m,
    );
    assert_eq!(
        status_of(&sel).as_deref(),
        Some("Fade In: Exponential"),
        "{sel:?}"
    );
    assert_eq!(
        f.edits().last(),
        Some(&set_fades(
            13,
            fade(96, FadeShapeRow::Exponential),
            fade(480, FadeShapeRow::Linear)
        ))
    );
    // A crossfaded region's fade out is its own.
    let _ = region_commands::run(
        SET_FADE_SHAPE,
        &cat(
            &ids(3, 30, 11),
            &[text("fade", "out"), text("shape", "equal_power")],
        ),
        &mut m,
    );
    assert_eq!(translated(&f).len(), 2, "the crossfaded region's fade out");
    // Through the channel's dispatch.
    let routed = commands::run(
        SET_FADE_SHAPE,
        &cat(
            &ids(3, 30, 13),
            &[text("fade", "out"), text("shape", "linear")],
        ),
        &mut m,
    );
    assert!(routed.is_ok(), "{routed:?}");
    assert!(
        !REGION_COMMANDS.contains(&SET_FADE_SHAPE),
        "never a menu item"
    );
}

#[test]
fn set_fade_shape_refuses_hostile_arguments() {
    let (f, mut m) = model(fade_shape_fake());
    let by_ids = ids(3, 30, 13);
    let good = vec![text("fade", "in"), text("shape", "linear")];
    let refused = |m: &mut DocumentModel,
                   args: &[(String, ArgValue)],
                   code: ErrorCode,
                   why: &str,
                   mentions: Option<&str>| {
        let out = region_commands::run(SET_FADE_SHAPE, args, m);
        let Err(e) = out else {
            panic!("{why}: {out:?}");
        };
        assert_eq!(e.code, code, "{why}: {e:?}");
        if let Some(mentions) = mentions {
            assert!(e.message.contains(mentions), "{why}: {}", e.message);
        }
    };
    let invalid = ErrorCode::InvalidParams;
    refused(
        &mut m,
        &cat(&by_ids, &good[1..]),
        invalid,
        "missing fade",
        Some("`fade`"),
    );
    refused(
        &mut m,
        &cat(&by_ids, &good[..1]),
        invalid,
        "missing shape",
        Some("`shape`"),
    );
    refused(&mut m, &by_ids, invalid, "neither", Some("`fade`"));
    refused(
        &mut m,
        &cat(&by_ids, &[text("fade", "middle"), text("shape", "linear")]),
        invalid,
        "middle",
        None,
    );
    refused(
        &mut m,
        &cat(&by_ids, &[text("fade", "in"), int("shape", 3)]),
        invalid,
        "int shape",
        None,
    );
    refused(
        &mut m,
        &cat(&by_ids, &[flag("fade", true), text("shape", "linear")]),
        invalid,
        "flag fade",
        None,
    );
    refused(
        &mut m,
        &cat(
            &by_ids,
            &[text("fade", "in"), text("shape", &"s".repeat(70_000))],
        ),
        invalid,
        "long shape",
        Some("`shape`"),
    );
    refused(
        &mut m,
        &cat(&by_ids, &[text("fade", "in"), text("shape", "linear\u{0}")]),
        invalid,
        "NUL",
        None,
    );
    refused(
        &mut m,
        &cat(&by_ids, &[text("fade", "in\u{0}"), text("shape", "linear")]),
        invalid,
        "NUL fade",
        None,
    );
    refused(
        &mut m,
        &cat(&by_ids[..1], &good),
        invalid,
        "only seq",
        Some("`lane` is missing"),
    );
    refused(
        &mut m,
        &cat(&cat(&by_ids, &good), &[int("extra", 1)]),
        invalid,
        "unknown param",
        Some("`extra`"),
    );
    refused(
        &mut m,
        &cat(&cat(&by_ids, &good), &good[..1]),
        invalid,
        "fade twice",
        Some("`fade`"),
    );
    let unknown = ErrorCode::UnknownId;
    refused(
        &mut m,
        &cat(&ids(3, 30, 999), &good),
        unknown,
        "event 999",
        None,
    );
    refused(
        &mut m,
        &cat(&ids(3, 99, 13), &good),
        unknown,
        "unknown track",
        None,
    );
    refused(
        &mut m,
        &cat(&ids(3, 30, i64::MAX), &good),
        unknown,
        "event at Int64.max",
        None,
    );
    refused(
        &mut m,
        &cat(&ids(-1, 30, 13), &good),
        invalid,
        "negative seq",
        None,
    );
    refused(
        &mut m,
        &cat(
            &[text("seq", "3"), int("lane", 30), int("event", 13)],
            &good,
        ),
        invalid,
        "text seq",
        None,
    );
    refused(
        &mut m,
        &cat(&ids(3, 31, 1), &good),
        invalid,
        "the note",
        Some("`event`"),
    );
    // Decision 9: a crossfaded start's shape is the crossfade's.
    refused(
        &mut m,
        &cat(&ids(3, 30, 11), &good),
        ErrorCode::Failed,
        "crossfaded",
        Some(CROSSFADED_START),
    );
    // No ids and nothing selected.
    pick(&mut m, &[]);
    refused(&mut m, &good, ErrorCode::Unavailable, "no selection", None);
    // An open gesture.
    pick(&mut m, &[13]);
    assert!(m.begin_gesture("Drag", vec![]));
    refused(&mut m, &good, ErrorCode::Unavailable, "a gesture", None);
    refused(
        &mut m,
        &cat(&by_ids, &good),
        ErrorCode::Unavailable,
        "a gesture, by ids",
        None,
    );
    assert!(m.cancel_gesture());
    assert!(
        f.edits().is_empty(),
        "none of them reached the session's edit"
    );
}

// New in 10g.

/// An audio region of media 5 (Swift `regionRow`, `media` aside).
fn region(id: u64, tick: i64, duration: i64, frames: u64) -> EventRow {
    let mut r = EventRow::blank(id, tick, EventKindRow::AudioRegion);
    r.duration = duration;
    r.media = Some(5);
    r.frames = frames;
    r
}

/// Review Focus 2: regions on two tracks are never one crossfade, even
/// when a row claims to overlap a region of the other track.
#[test]
fn the_target_never_spans_two_tracks() {
    let f = crossfade_fake();
    let mut d = region(14, 30_720, 61_440, 96_000);
    d.overlap_with = Some(10);
    d.overlap_frames = 24_000;
    d.crossfade = true;
    f.set_events(3, 31, vec![region(12, 0, 100, 10), d]);
    let (f, mut m) = model(f);
    for events in [[10, 14], [14, 10]] {
        pick_on(&mut m, &events, &[(3, 30), (3, 31)]);
        assert_eq!(region_commands::crossfade_target(&m), None, "{events:?}");
        assert!(!region_commands::enabled(CROSSFADE, &m));
        assert!(!region_commands::enabled(REMOVE_CROSSFADE, &m));
        assert!(region_commands::perform_from_menu(CROSSFADE, &mut m).is_err());
        assert!(region_commands::run(CROSSFADE, &[], &mut m).is_err());
    }
    assert!(f.edits().is_empty());
}

/// 10e Outcome 5: a command acts on the document it is given, never on
/// another's selection.
#[test]
fn the_commands_act_on_their_own_document() {
    let (fa, mut a) = model(region_fake());
    let (fb, mut b) = model(region_fake());
    select(&mut a, &[71]);
    assert!(region_commands::perform_from_menu(REMOVE_FADES, &mut a).is_ok());
    assert_eq!(
        fa.edits(),
        vec![audio(AudioEdit::RemoveFades { events: vec![71] })]
    );
    assert!(fb.edits().is_empty());
    assert!(!region_commands::enabled(REMOVE_FADES, &b));
    assert_eq!(
        region_commands::perform_from_menu(REMOVE_FADES, &mut b),
        Err(unavailable(NO_SELECTION))
    );
    assert_eq!(b.status(), Some(NO_SELECTION));
    assert_eq!(a.status(), None);
    assert_eq!(fa.edits().len(), 1);
    assert!(fb.edits().is_empty());
}

#[test]
fn normalize_from_the_menu_names_its_dialog() {
    let (f, mut m) = model(region_fake());
    select(&mut m, &[71]);
    assert!(region_commands::enabled(NORMALIZE, &m));
    let e = region_commands::perform_from_menu(NORMALIZE, &mut m).unwrap_err();
    assert_eq!(e.dialog.as_deref(), Some("Normalize"));
    assert_eq!(e.code, ErrorCode::DialogRequired);
    // Through the shared entry too.
    let e = commands::perform_from_menu(NORMALIZE, &mut m).unwrap_err();
    assert_eq!(e.dialog.as_deref(), Some("Normalize"));
    assert!(f.normalizations().is_empty());
    assert!(f.edits().is_empty());
}

#[test]
fn the_region_commands_are_never_on_and_route_through_commands() {
    let (_f, mut m) = model(region_fake());
    select(&mut m, &[71]);
    for id in REGION_COMMANDS.iter().chain([&SET_FADE_SHAPE]) {
        assert!(!commands::is_on(id, &m), "{id}");
        assert!(!region_commands::is_on(id, &m), "{id}");
        assert_eq!(
            commands::enabled(id, &m),
            region_commands::enabled(id, &m),
            "{id}"
        );
    }
    assert_eq!(
        REGION_COMMANDS,
        [
            "region.normalize",
            "region.fade_in_to_cursor",
            "region.fade_out_from_cursor",
            "region.remove_fades",
            "region.crossfade",
            "region.remove_crossfade",
            "region.open_external",
            "region.reload_external",
        ]
    );
}

#[test]
fn lengths_and_shapes_parse() {
    assert_eq!(region_commands::parse_length_ms("12.5"), Some(12.5));
    assert_eq!(
        region_commands::parse_length_ms(" 3600000 "),
        Some(3_600_000.)
    );
    for bad in [
        "0", "-5", "NaN", "inf", "1e400", "", " ", "abc", "3600001", "0x10",
    ] {
        assert_eq!(region_commands::parse_length_ms(bad), None, "{bad}");
    }
    assert_eq!(
        region_commands::shape("s_curve"),
        Some(FadeShapeRow::SCurve)
    );
    assert_eq!(region_commands::shape("Linear"), None);
    let (_f, m) = model(crossfade_fake());
    let row = region(11, 0, 1, 1);
    assert_eq!(region_commands::sample_rate(&row, &m), 48_000);
    assert_eq!(region_commands::frames_for_ms(10., &row, &m), 480);
    assert_eq!(
        region_commands::frames_for_ms(1e300, &row, &m),
        1_000_000_000_000_000
    );
    assert_eq!(
        region_commands::frames_for_ms(f64::INFINITY, &row, &m),
        1_000_000_000_000_000
    );
}

/// Gap slice Task 14: Remove Fades of named regions, and a crossfade's
/// explicit form with its length, build through the translator table;
/// the selection's forms keep their edits.
#[test]
fn named_fades_and_crossfades_build_through_the_table() {
    let (f, mut m) = model(crossfade_fake());
    pick(&mut m, &[10, 11]);
    let r = region_commands::run(REMOVE_FADES, &[text("events", "10,11")], &mut m);
    assert!(r.is_ok(), "{r:?}");
    let r = region_commands::run(
        CROSSFADE,
        &cat(&ids(3, 30, 11), &[text("length_ms", "20")]),
        &mut m,
    );
    assert!(r.is_ok(), "{r:?}");
    let r = region_commands::run(REMOVE_CROSSFADE, &ids(3, 30, 11), &mut m);
    assert!(r.is_ok(), "{r:?}");
    let ran: Vec<String> = f.translated_run().into_iter().map(|(id, _)| id).collect();
    assert_eq!(ran, [REMOVE_FADES, CROSSFADE, REMOVE_CROSSFADE]);
    assert!(f.edits().is_empty(), "{:?}", f.edits());
    // No `events`: the selection, as the menu.
    assert!(region_commands::run(REMOVE_FADES, &[], &mut m).is_ok());
    assert_eq!(
        f.edits(),
        vec![audio(AudioEdit::RemoveFades {
            events: vec![10, 11]
        })]
    );
}

/// Gap slice Task 17: Normalize of the regions `events` names, never the
/// selection; with `events`, the level must be named too, and a partly
/// named form normalizes nothing.
#[test]
fn normalize_of_named_regions_ignores_the_selection() {
    let (f, mut m) = model(region_fake());
    select(&mut m, &[71, 72]);
    let ran = region_commands::run(
        NORMALIZE,
        &[text("peak_db", "-1"), text("events", "72")],
        &mut m,
    );
    assert!(ran.is_ok(), "{ran:?}");
    run_normalize(&mut m);
    assert_eq!(f.normalizations().last(), Some(&(vec![72], -1.0)));
    for (args, words) in [
        (vec![text("events", "72")], "give `peak_db`"),
        (
            vec![text("peak_db", "-1"), text("events", "72,72")],
            "`events`",
        ),
        (vec![text("peak_db", "-1"), int("events", 72)], "`events`"),
    ] {
        let e = region_commands::run(NORMALIZE, &args, &mut m).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidParams, "{args:?}");
        assert!(e.message.contains(words), "{args:?}: {}", e.message);
        assert!(m.take_normalize_read().is_none(), "{args:?} normalized");
    }
    assert_eq!(f.normalizations().len(), 1);
}

// MARK: Split at Playhead (slice midi-regions Task 12)

mod split_at_playhead {
    use super::*;
    use vizdaw_app::testing::editor_fake;
    use vizdaw_ffi::edit::RegionEdit;

    const Q: i64 = 15_360;
    const BAR: i64 = 4 * Q;
    const ID: &str = "edit.split_at_playhead";

    fn midi_region(id: u64, tick: i64, length: i64) -> EventRow {
        EventRow {
            duration: length,
            ..EventRow::blank(id, tick, EventKindRow::MidiRegion)
        }
    }

    /// Chords (31) holds MIDI regions 5 (bar 1) and 6 (bar 3); Groove (30)
    /// holds audio region 7 over bar 1. The playhead is at `tick`.
    fn song(tick: i64) -> (Arc<FakeSession>, DocumentModel) {
        let f = Arc::new(editor_fake());
        f.set_blocks(3, 30, vec![]);
        let mut audio = EventRow::blank(7, 0, EventKindRow::AudioRegion);
        audio.duration = BAR;
        audio.media = Some(5);
        audio.frames = 96_000;
        f.set_events(3, 30, vec![audio]);
        f.set_events(
            3,
            31,
            vec![midi_region(5, 0, BAR), midi_region(6, 2 * BAR, BAR)],
        );
        f.set_transport(|t| {
            t.seq = Some(3);
            t.tick = tick;
        });
        let m = DocumentModel::new(f.clone()).unwrap();
        f.clear_calls();
        (f, m)
    }

    fn split(regions: Vec<u64>, at: i64) -> EditCommand {
        EditCommand::Region {
            edit: RegionEdit::Split { regions, at },
        }
    }

    fn pick(m: &mut DocumentModel, lane: u64, region: u64, adding: bool) {
        let block = m
            .blocks(lane)
            .iter()
            .find(|b| b.region == Some(region))
            .cloned()
            .unwrap();
        m.select_block(lane, &block, adding);
    }

    #[test]
    fn split_at_playhead_splits_selected_regions() {
        // Playhead in bar 3's region 6; region 5 is not under it.
        let (f, mut m) = song(2 * BAR + Q);
        pick(&mut m, 31, 6, false);
        pick(&mut m, 30, 7, true);
        f.clear_calls();
        assert!(m.split_at_playhead());
        // Only region 6 is under the playhead; one edit, one undo step.
        assert_eq!(f.edits(), [split(vec![6], 2 * BAR + Q)]);
        // Two selected regions both under it split together.
        let (f, mut m) = song(Q);
        pick(&mut m, 31, 5, false);
        pick(&mut m, 30, 7, true);
        f.clear_calls();
        assert!(m.split_at_playhead());
        let [
            EditCommand::Region {
                edit: RegionEdit::Split { regions, at },
            },
        ] = &f.edits()[..]
        else {
            panic!("{:?}", f.edits())
        };
        let mut regions = regions.clone();
        regions.sort_unstable();
        assert_eq!((regions, *at), (vec![5, 7], Q));
    }

    #[test]
    fn split_at_playhead_with_no_selection_splits_every_region_under_it() {
        let (f, mut m) = song(Q);
        assert!(m.selection().events.is_empty());
        assert!(m.split_at_playhead());
        let [
            EditCommand::Region {
                edit: RegionEdit::Split { regions, at },
            },
        ] = &f.edits()[..]
        else {
            panic!("{:?}", f.edits())
        };
        let mut regions = regions.clone();
        regions.sort_unstable();
        assert_eq!((regions, *at), (vec![5, 7], Q), "region 6 is not under it");
    }

    #[test]
    fn split_at_playhead_with_nothing_under_it_says_nothing_to_split() {
        // Between the regions, on an edge, and with a selection none of
        // whose regions is under the playhead.
        for tick in [BAR + Q, 0, BAR] {
            let (f, mut m) = song(tick);
            assert!(!m.split_at_playhead(), "{tick}");
            assert_eq!(m.status(), Some("Nothing to split here"), "{tick}");
            assert!(f.edits().is_empty(), "{tick}");
        }
        let (f, mut m) = song(Q);
        pick(&mut m, 31, 6, false);
        f.clear_calls();
        assert!(!m.split_at_playhead());
        assert_eq!(m.status(), Some("Nothing to split here"));
        assert!(f.edits().is_empty());
        // The core's refusal shows in plain words.
        let (f, mut m) = song(Q);
        f.set_edit_error(Some(VizError::Model {
            message: "invalid: too many pieces".into(),
        }));
        assert!(!m.split_at_playhead());
        assert_eq!(m.status(), Some("too many pieces"));
    }

    #[test]
    fn the_command_runs_from_the_menu_and_the_channel() {
        assert!(commands::DOCUMENT_COMMANDS.contains(&ID));
        let (f, mut m) = song(Q);
        assert!(commands::enabled(ID, &m));
        commands::perform_from_menu(ID, &mut m).unwrap();
        assert_eq!(f.edits().len(), 1);
        let (f, mut m) = song(Q);
        commands::run(ID, &[], &mut m).unwrap();
        assert_eq!(f.edits().len(), 1);
        let (_, mut m) = song(BAR + Q);
        let e = commands::run(ID, &[], &mut m).unwrap_err();
        assert_eq!(e.message, "Nothing to split here");
        let e = commands::perform_from_menu(ID, &mut m).unwrap_err();
        assert_eq!(e.message, "Nothing to split here");
    }
}

/// MIDI regions Task 19: Edit > Join joins the selected regions.
mod join {
    use super::*;
    use vizdaw_app::testing::editor_fake;
    use vizdaw_ffi::edit::RegionEdit;

    const Q: i64 = 15_360;
    const BAR: i64 = 4 * Q;
    const ID: &str = "edit.join";

    fn midi_region(id: u64, tick: i64, length: i64) -> EventRow {
        EventRow {
            duration: length,
            ..EventRow::blank(id, tick, EventKindRow::MidiRegion)
        }
    }

    /// Chords (31) holds MIDI regions 5 (bar 1) and 6 (bar 3); Groove (30)
    /// holds audio region 7 over bar 1.
    fn song() -> (Arc<FakeSession>, DocumentModel) {
        let f = Arc::new(editor_fake());
        f.set_blocks(3, 30, vec![]);
        let mut audio = EventRow::blank(7, 0, EventKindRow::AudioRegion);
        audio.duration = BAR;
        audio.media = Some(5);
        audio.frames = 96_000;
        f.set_events(3, 30, vec![audio]);
        f.set_events(
            3,
            31,
            vec![midi_region(5, 0, BAR), midi_region(6, 2 * BAR, BAR)],
        );
        let m = DocumentModel::new(f.clone()).unwrap();
        f.clear_calls();
        (f, m)
    }

    fn pick(m: &mut DocumentModel, lane: u64, region: u64, adding: bool) {
        let block = m
            .blocks(lane)
            .iter()
            .find(|b| b.region == Some(region))
            .cloned()
            .unwrap();
        m.select_block(lane, &block, adding);
    }

    fn joined(f: &FakeSession) -> Vec<u64> {
        let [
            EditCommand::Region {
                edit: RegionEdit::Join { regions },
            },
        ] = &f.edits()[..]
        else {
            panic!("{:?}", f.edits())
        };
        let mut regions = regions.clone();
        regions.sort_unstable();
        regions
    }

    #[test]
    fn edit_join_is_enabled_with_two_selected() {
        assert!(commands::DOCUMENT_COMMANDS.contains(&ID));
        let (f, mut m) = song();
        assert!(!commands::enabled(ID, &m), "nothing selected");
        pick(&mut m, 31, 5, false);
        assert!(!commands::enabled(ID, &m), "one region");
        pick(&mut m, 31, 6, true);
        assert!(commands::enabled(ID, &m), "two regions");
        f.clear_calls();
        commands::perform_from_menu(ID, &mut m).unwrap();
        assert_eq!(joined(&f), vec![5, 6], "one edit, one undo step");
        // From the channel too.
        let (f, mut m) = song();
        pick(&mut m, 31, 5, false);
        pick(&mut m, 31, 6, true);
        f.clear_calls();
        commands::run(ID, &[], &mut m).unwrap();
        assert_eq!(joined(&f), vec![5, 6]);
    }

    #[test]
    fn join_with_fewer_than_two_says_so() {
        let (f, mut m) = song();
        pick(&mut m, 31, 5, false);
        f.clear_calls();
        assert!(!m.join_selected_regions());
        assert_eq!(m.status(), Some("Select two or more regions to join"));
        assert!(f.edits().is_empty());
        let e = commands::run(ID, &[], &mut m).unwrap_err();
        assert_eq!(e.message, "Select two or more regions to join");
    }

    #[test]
    fn join_shows_the_cores_words_in_the_status_line() {
        // A refusal: an audio region with a MIDI one.
        let (f, mut m) = song();
        pick(&mut m, 31, 5, false);
        pick(&mut m, 30, 7, true);
        f.set_edit_error(Some(VizError::Model {
            message: "invalid: Join works on MIDI regions".into(),
        }));
        assert!(!m.join_selected_regions());
        assert_eq!(m.status(), Some("Join works on MIDI regions"));
        // The hidden notes it brought back.
        let (f, mut m) = song();
        pick(&mut m, 31, 5, false);
        pick(&mut m, 31, 6, true);
        let mut next = f.snap();
        next.version += 1;
        next.edit_notes = vec!["Join brought back 2 hidden notes".into()];
        f.bump(next);
        assert!(m.join_selected_regions());
        assert_eq!(m.status(), Some("Join brought back 2 hidden notes"));
    }

    /// Fix round 1: through a real session, the core's warning reaches
    /// the status line.
    #[test]
    fn join_brought_back_hidden_notes_says_so_through_a_real_session() {
        use vizdaw_app::session::DocSession;
        use vizdaw_ffi::tracks::TrackKindRow;
        let session = vizdaw_ffi::Session::new_empty().unwrap();
        let seq = session.snapshot().unwrap().sequences[0].id;
        session.new_track(seq, TrackKindRow::Midi, None).unwrap();
        let mut m = DocumentModel::new(session.clone() as Arc<dyn DocSession>).unwrap();
        let lane = m
            .lane_rows(seq)
            .iter()
            .find(|r| r.kind == TrackKindRow::Midi)
            .unwrap()
            .id;
        let note = |tick: i64| EventRow {
            pitch: 60,
            velocity: 0x8000,
            duration: 960,
            ..EventRow::blank(0, tick, EventKindRow::Note)
        };
        // A: two bars with a note in each; trimmed to one, the second
        // note is hidden. B: bar 3, empty.
        for (tick, length, events) in [
            (0, 2 * BAR, vec![note(0), note(BAR + Q)]),
            (2 * BAR, BAR, vec![]),
        ] {
            assert!(m.edit(EditCommand::Region {
                edit: RegionEdit::Insert {
                    seq,
                    lane,
                    tick,
                    length,
                    name: None,
                    events,
                },
            }));
        }
        let region_at = |m: &DocumentModel, tick: i64| {
            m.blocks(lane)
                .iter()
                .find(|b| b.start == tick && b.region.is_some())
                .and_then(|b| b.region)
                .unwrap()
        };
        let (a, b) = (region_at(&m, 0), region_at(&m, 2 * BAR));
        assert!(m.edit(EditCommand::Region {
            edit: RegionEdit::Trim {
                region: a,
                start: 0,
                length: BAR,
            },
        }));
        pick(&mut m, lane, a, false);
        pick(&mut m, lane, b, true);
        assert!(m.join_selected_regions(), "{:?}", m.status());
        assert_eq!(m.status(), Some("Join brought back 1 hidden note"));
    }
}

/// Edit > Mute or Unmute Regions and Rename Region: what a key can be
/// bound to for the region menu's Mute and Rename….
mod selected_region_commands {
    use super::*;
    use vizdaw_app::testing::editor_fake;
    use vizdaw_ffi::edit::{EventEdit, RegionEdit};

    const BAR: i64 = 61_440;
    const MUTE: &str = "edit.mute_regions";
    const RENAME: &str = "edit.rename_region";

    fn song() -> (Arc<FakeSession>, DocumentModel) {
        let f = Arc::new(editor_fake());
        let region = |id, tick| EventRow {
            duration: BAR,
            ..EventRow::blank(id, tick, EventKindRow::MidiRegion)
        };
        f.set_events(3, 31, vec![region(5, 0), region(6, 2 * BAR)]);
        let m = DocumentModel::new(f.clone()).unwrap();
        f.clear_calls();
        (f, m)
    }

    fn pick(m: &mut DocumentModel, region: u64, adding: bool) {
        let block = m
            .blocks(31)
            .iter()
            .find(|b| b.region == Some(region))
            .cloned()
            .unwrap();
        m.select_block(31, &block, adding);
    }

    #[test]
    fn mute_needs_a_selected_region() {
        let (f, mut m) = song();
        assert!(!commands::enabled(MUTE, &m));
        let e = commands::run(MUTE, &[], &mut m).unwrap_err();
        assert_eq!(e.message, "Select a region first.");
        pick(&mut m, 5, false);
        pick(&mut m, 6, true);
        assert!(commands::enabled(MUTE, &m));
        commands::run(MUTE, &[], &mut m).unwrap();
        assert_eq!(
            f.edits(),
            [EditCommand::Event {
                edit: EventEdit::SetMute {
                    events: vec![5, 6],
                    mute: true
                }
            }],
            "one edit, one undo step"
        );
    }

    /// Edit > Loop or Unloop Regions: off when the first selected MIDI
    /// region repeats at all, else until the next region.
    #[test]
    fn loop_switches_the_selected_midi_regions() {
        const LOOP: &str = "edit.loop_regions";
        let (f, mut m) = song();
        assert!(!commands::enabled(LOOP, &m));
        let e = commands::run(LOOP, &[], &mut m).unwrap_err();
        assert_eq!(e.message, "Select a MIDI region first.");
        for (repeats, want) in [(1, 0), (0, 1), (4, 1)] {
            let region = |id, tick, loops| EventRow {
                duration: BAR,
                ref_loops: loops,
                ..EventRow::blank(id, tick, EventKindRow::MidiRegion)
            };
            f.set_events(3, 31, vec![region(5, 0, repeats), region(6, 2 * BAR, 1)]);
            let mut m = DocumentModel::new(f.clone()).unwrap();
            let before = f.edits().len();
            pick(&mut m, 5, false);
            pick(&mut m, 6, true);
            assert!(commands::enabled(LOOP, &m));
            commands::run(LOOP, &[], &mut m).unwrap();
            assert_eq!(
                f.edits()[before..],
                [EditCommand::Region {
                    edit: RegionEdit::SetLoop {
                        regions: vec![5, 6],
                        loops: want
                    }
                }],
                "from {repeats}: one edit, both regions"
            );
        }
    }

    #[test]
    fn rename_takes_a_name_or_asks_for_one() {
        let (f, mut m) = song();
        assert!(!commands::enabled(RENAME, &m), "nothing selected");
        pick(&mut m, 5, false);
        assert!(commands::enabled(RENAME, &m));
        let e = commands::perform_from_menu(RENAME, &mut m).unwrap_err();
        assert_eq!(e.dialog.as_deref(), Some("Rename Region"));
        assert!(f.edits().is_empty());
        let name = [("name".to_owned(), ArgValue::Text("Chorus".into()))];
        commands::run(RENAME, &name, &mut m).unwrap();
        assert_eq!(
            f.edits(),
            [EditCommand::Region {
                edit: RegionEdit::SetName {
                    region: 5,
                    name: Some("Chorus".into())
                }
            }]
        );
        pick(&mut m, 6, true);
        assert!(!commands::enabled(RENAME, &m), "two regions");
        let e = commands::run(RENAME, &name, &mut m).unwrap_err();
        assert_eq!(e.message, "Select one region to rename.");
    }
}
