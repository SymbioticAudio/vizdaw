mod support;

use std::sync::Arc;

use core_control::registry::ArgValue;
use core_control::{ControlError, ErrorCode};
use support::{demo_fake, editor_fake, mixer_fake};
use vizdaw_app::session::DocSession;
use vizdaw_app::{DocumentModel, commands};
use vizdaw_ffi::VizError;
use vizdaw_ffi::edit::{EditCommand, LaneEdit, LaneInputRow};
use vizdaw_ffi::record::RecordSpecRow;
use vizdaw_ffi::session::RECORDING_LANES;

fn model(f: &Arc<support::FakeSession>) -> DocumentModel {
    DocumentModel::new(f.clone()).unwrap()
}

#[test]
fn blank_or_unchanged_rename_sends_no_command() {
    let f = Arc::new(demo_fake());
    let mut m = model(&f);
    m.rename_track(31, "   ");
    m.rename_track(31, "Chords");
    m.rename_track(31, "  Chords ");
    assert_eq!(f.count("edit"), 0);
    m.rename_track(31, "  Keys ");
    assert_eq!(
        f.edits(),
        [EditCommand::Lane {
            edit: LaneEdit::Rename {
                seq: 3,
                lane: 31,
                name: "Keys".into()
            }
        }]
    );
    assert_eq!(m.lanes()[1].name, "Keys");
}

#[test]
fn toggle_mute_flips_the_lane_flag() {
    let f = Arc::new(demo_fake());
    let mut m = model(&f);
    let before = f.snap().version;
    m.toggle_mute(31);
    assert_eq!(f.snap().version, before + 1);
    assert!(m.alert.is_none());
    assert_eq!(f.calls(), ["set_lane_mute(3,31,true)"]);
    assert!(m.lanes()[1].mute);
}

#[test]
fn toggle_mute_unmutes_a_muted_lane() {
    let f = Arc::new(demo_fake());
    f.set_lanes(
        3,
        vec![
            support::lane_row(30, "Groove", false),
            support::lane_row(31, "Chords", true),
        ],
    );
    let mut m = model(&f);
    m.toggle_mute(31);
    assert_eq!(f.calls(), ["set_lane_mute(3,31,false)"]);
}

#[test]
fn set_flags_sends_one_edit() {
    let f = Arc::new(demo_fake());
    let mut m = model(&f);
    m.set_flags(30, None, Some(true), None);
    assert_eq!(
        f.edits(),
        [EditCommand::Lane {
            edit: LaneEdit::SetFlags {
                seq: 3,
                lane: 30,
                mute: None,
                solo: Some(true),
                arm: None
            }
        }]
    );
    assert!(m.lanes()[0].solo);
}

#[test]
fn edit_errors_alert_and_busy_is_a_status() {
    let f = Arc::new(demo_fake());
    let mut m = model(&f);
    f.set_edit_error(Some(VizError::Model {
        message: "no such lane".into(),
    }));
    m.rename_track(31, "Keys");
    assert_eq!(m.alert.as_ref().unwrap().title, "Rename Failed");
    m.alert = None;
    m.toggle_mute(31);
    assert_eq!(m.alert.as_ref().unwrap().title, "Mute Failed");
    m.alert = None;
    f.set_edit_error(Some(VizError::Busy {
        message: "plugin host is busy".into(),
    }));
    m.rename_track(31, "Keys");
    assert!(m.alert.is_none());
    assert_eq!(m.status(), Some("plugin host is busy"));
    m.set_status(None);
    assert_eq!(m.status(), None);
}

// ---- Slice 10h Task 1: Make Mine and the recording refusal ----

fn int(name: &str, v: i64) -> (String, ArgValue) {
    (name.into(), ArgValue::Int(v))
}

fn text(name: &str, v: &str) -> (String, ArgValue) {
    (name.into(), ArgValue::Text(v.into()))
}

fn shown(f: &Arc<support::FakeSession>, lane: u64) -> DocumentModel {
    let mut m = model(f);
    m.select(Some(3));
    m.select_track(lane, false);
    m
}

fn make_mine_calls(f: &support::FakeSession) -> Vec<String> {
    f.calls()
        .into_iter()
        .filter(|c| c.starts_with("make_mine"))
        .collect()
}

/// Plan 8b Ruling 1 (Swift `makeMineNeedsACoProducerTrack`): Make Mine is
/// enabled only for a Co-Producer track, and acts on the selection's
/// first track, or the header's.
#[test]
fn make_mine_needs_a_co_producer_track() {
    let plain = shown(&Arc::new(editor_fake()), 31);
    assert!(!commands::enabled("track.make_mine", &plain));
    let f = Arc::new(editor_fake());
    f.set_co_producer(3, 31, true);
    let mut m = shown(&f, 31);
    assert!(commands::enabled("track.make_mine", &m));
    commands::perform_from_menu("track.make_mine", &mut m).unwrap();
    assert_eq!(make_mine_calls(&f), ["make_mine_track(3,31)"]);
    commands::make_mine_track(&mut m, 3, 30).unwrap();
    assert_eq!(
        make_mine_calls(&f),
        ["make_mine_track(3,31)", "make_mine_track(3,30)"]
    );
}

/// Review Focus 2 and Ruling 8 (Swift `waitRefusal`): while a pass
/// records, the Track commands are refused before any call, in the
/// core's words, and the status line says it.
#[test]
fn track_commands_wait_while_recording() {
    let f = Arc::new(editor_fake());
    f.set_co_producer(3, 31, true);
    let mut lanes = f.lanes_of(3);
    lanes[1].arm = true;
    lanes[1].input = Some(LaneInputRow::Midi {
        port: None,
        channel: None,
    });
    f.set_lanes(3, lanes);
    let mut m = shown(&f, 31);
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
    let calls = f.calls();
    let busy = Some((ErrorCode::Busy, RECORDING_LANES.to_owned()));
    let refusal = |r: Result<commands::Ran, ControlError>| r.err().map(|e| (e.code, e.message));
    for (id, args) in [
        ("track.delete", vec![]),
        ("track.rename", vec![text("name", "Keys")]),
        ("track.make_mine", vec![]),
        ("track.new_midi", vec![]),
        ("track.duplicate", vec![int("lane", 30)]),
    ] {
        m.set_status(None);
        assert_eq!(refusal(commands::run(id, &args, &mut m)), busy, "{id}");
        assert_eq!(m.status(), Some(RECORDING_LANES), "{id}");
    }
    for id in ["track.delete", "track.rename", "track.make_mine"] {
        m.set_status(None);
        assert_eq!(
            refusal(commands::perform_from_menu(id, &mut m)),
            busy,
            "{id}"
        );
        assert_eq!(m.status(), Some(RECORDING_LANES), "{id}");
    }
    m.set_status(None);
    assert_eq!(refusal(commands::make_mine_track(&mut m, 3, 31)), busy);
    assert_eq!(m.status(), Some(RECORDING_LANES));
    assert!(f.edits().is_empty());
    assert_eq!(f.calls(), calls);
    assert!(m.alert.is_none());
}

/// Swift `runStrip` (`M/ControlCommands.swift:738-740`) and
/// `MixerModel.makeMine` (`M/MixerModel.swift:580-583`).
#[test]
fn mixer_make_mine_checks_its_strip() {
    let f = Arc::new(mixer_fake());
    let mut m = model(&f);
    let bad = "mixer.make_mine: `strip` is a strip ID (see state.get mixer)";
    for args in [vec![text("strip", "x")], vec![int("strip", -1)], vec![]] {
        let e = commands::run("mixer.make_mine", &args, &mut m).unwrap_err();
        assert_eq!(
            (e.code, e.message.as_str()),
            (ErrorCode::InvalidParams, bad)
        );
    }
    assert!(make_mine_calls(&f).is_empty());
    commands::run("mixer.make_mine", &[int("strip", 4)], &mut m).unwrap();
    assert_eq!(make_mine_calls(&f), ["make_mine_strip(4)"]);

    // The strip's menu: only a Co-Producer strip is taken over.
    let f = Arc::new(mixer_fake());
    let mut m = model(&f);
    assert!(m.ensure_mixer());
    m.with_mixer(|mx, d| mx.make_mine(d, 1)).unwrap();
    assert!(make_mine_calls(&f).is_empty());
    let f = Arc::new(mixer_fake());
    f.set_strip_co_producer(1, true);
    let mut m = model(&f);
    assert!(m.ensure_mixer());
    m.with_mixer(|mx, d| mx.make_mine(d, 1)).unwrap();
    assert_eq!(make_mine_calls(&f), ["make_mine_strip(1)"]);
    assert!(m.alert.is_none());
}
