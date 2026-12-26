//! Co-Producer's note chores and markers through the session (plan 8c
//! Task 2; Rulings 2–5): each builds the command the plan names, its
//! preview lists exactly what its apply does, every one needs the
//! composer's yes, a plan of marker changes runs in order, and every
//! input is hostile.

use core_control::registry::ArgValue;
use core_model::command::{Command, SequenceCmd};
use core_model::document::Document;
use core_model::ids::{LaneId, SeqId};
use core_model::meter::KeySig;
use core_model::modify::{Modify, Quantize, ValueOp};
use core_model::sequence::Marker;
use core_model::shape::SegmentShape;
use core_model::tempo::Bpm;
use core_model::time::Tick;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use vizdaw_ffi::chores::{CHORE_IDS, METER_TAKEN, PREVIEWABLE_CHORES, command_for, label};
use vizdaw_ffi::co_producer::{CoProducerApproval, PlannedRow};
use vizdaw_ffi::control::{ControlArg, ControlResult, ControlValue, result_json};
use vizdaw_ffi::edit::{EditCommand, EventEdit, LaneEdit, SequenceEdit};
use vizdaw_ffi::host::{force_offline, reset_host};
use vizdaw_ffi::input::upscale_velocity;
use vizdaw_ffi::record::set_free_bytes;
use vizdaw_ffi::tracks::TrackKindRow;
use vizdaw_ffi::{EventKindRow, EventRow, MarkerRow, Session, VizError};

const STAMP: &str = "2026-11-17 10-00";
const CHANGED: &str = "The song changed since the preview; preview again.";

static SERIAL: Mutex<()> = Mutex::new(());

/// Test builds keep the support folder in a per-process temporary folder
/// (`recovery::support_dir`), so nothing here reaches the real one.
fn serial() -> MutexGuard<'static, ()> {
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    force_offline();
    reset_host();
    set_free_bytes(None);
    g
}

fn first_seq(s: &Session) -> u64 {
    s.snapshot().unwrap().sequences[0].id
}

fn lane_ids(s: &Session) -> Vec<u64> {
    s.lanes(first_seq(s))
        .unwrap()
        .into_iter()
        .map(|l| l.id)
        .collect()
}

fn add_track(s: &Session) -> u64 {
    let before = lane_ids(s);
    s.new_track(first_seq(s), TrackKindRow::Midi, None).unwrap();
    lane_ids(s)
        .into_iter()
        .find(|id| !before.contains(id))
        .unwrap()
}

/// Four notes off the sixteenth grid.
fn add_notes(s: &Session, lane: u64) {
    let events = [100, 4000, 7600, 11600]
        .iter()
        .map(|t| {
            let mut row = EventRow::blank(0, *t, EventKindRow::Note);
            row.pitch = 60;
            row.velocity = 0x8000;
            row.duration = 480;
            row
        })
        .collect();
    s.edit(
        EditCommand::Event {
            edit: EventEdit::Insert {
                seq: first_seq(s),
                lane,
                events,
            },
        },
        None,
    )
    .unwrap();
}

fn markers(s: &Session) -> Vec<(i64, String)> {
    s.sequence_info(first_seq(s))
        .unwrap()
        .markers
        .into_iter()
        .map(|m| (m.tick, m.name))
        .collect()
}

/// A session saved as `<dir>/P.vizdaw`: two MIDI tracks of four notes,
/// markers "Verse"@0, "Chorus"@15360 and "Outro"@30720.
fn saved(dir: &Path) -> (Arc<Session>, PathBuf, [u64; 2]) {
    let s = Session::new_empty().unwrap();
    let a = add_track(&s);
    let b = add_track(&s);
    add_notes(&s, a);
    add_notes(&s, b);
    s.edit(
        EditCommand::Sequence {
            edit: SequenceEdit::SetMarkers {
                seq: first_seq(&s),
                markers: [(0, "Verse"), (15360, "Chorus"), (30720, "Outro")]
                    .iter()
                    .map(|(tick, name)| MarkerRow {
                        tick: *tick,
                        name: (*name).into(),
                    })
                    .collect(),
            },
        },
        None,
    )
    .unwrap();
    let pkg = dir.join("P.vizdaw");
    s.save_as(pkg.display().to_string()).unwrap();
    (s, pkg, [a, b])
}

fn doc(s: &Session) -> Document {
    core_model::file::from_json(&s.debug_document_json()).unwrap()
}

fn int(name: &str, value: i64) -> ControlArg {
    ControlArg {
        name: name.into(),
        value: ControlValue::Int { value },
    }
}

fn flag(name: &str, value: bool) -> ControlArg {
    ControlArg {
        name: name.into(),
        value: ControlValue::Flag { value },
    }
}

fn text(name: &str, value: &str) -> ControlArg {
    ControlArg {
        name: name.into(),
        value: ControlValue::Text {
            value: value.into(),
        },
    }
}

fn planned(id: &str, args: Vec<ControlArg>) -> PlannedRow {
    PlannedRow {
        id: id.into(),
        args,
    }
}

/// `args` as the registry hands them on.
fn arg_values(args: &[ControlArg]) -> Vec<(String, ArgValue)> {
    args.iter()
        .map(|a| {
            let v = match &a.value {
                ControlValue::Text { value } => ArgValue::Text(value.clone()),
                ControlValue::Flag { value } => ArgValue::Flag(*value),
                ControlValue::Int { value } => ArgValue::Int(*value),
            };
            (a.name.clone(), v)
        })
        .collect()
}

fn notes_cmd(seq: u64, lane: u64, modify: Modify) -> Command {
    Command::ModifyNotes {
        seq: SeqId(seq),
        lanes: vec![LaneId(lane)],
        range: None,
        modify,
    }
}

#[test]
fn chores_build_the_right_commands() {
    let _g = serial();
    let dir = tempfile::tempdir().unwrap();
    let (s, _pkg, [a, _]) = saved(dir.path());
    let seq = first_seq(&s);
    let d = doc(&s);
    let lanes = a.to_string();
    let build = |id: &str, extra: Vec<ControlArg>| {
        let mut args = vec![int("seq", seq as i64), text("lanes", &lanes)];
        args.extend(extra);
        command_for(&d, id, &arg_values(&args)).unwrap()
    };
    assert_eq!(
        build("modify.quantize_notes", vec![text("grid", "1/16t")]),
        notes_cmd(
            seq,
            a,
            Modify::Quantize(Quantize::Grid {
                grid: Tick(2560),
                strength: 100,
            })
        )
    );
    assert_eq!(
        build(
            "modify.velocity_notes",
            vec![text("op", "set"), int("amount", 100)]
        ),
        notes_cmd(
            seq,
            a,
            Modify::Velocity(ValueOp::Set(u32::from(upscale_velocity(100))))
        )
    );
    assert_eq!(
        build(
            "modify.velocity_notes",
            vec![text("op", "add"), int("amount", -10)]
        ),
        notes_cmd(seq, a, Modify::Velocity(ValueOp::Add(-5120)))
    );
    let ranged = command_for(
        &d,
        "modify.transpose_notes",
        &arg_values(&[
            int("seq", seq as i64),
            text("lanes", &lanes),
            int("start", 0),
            int("end", 7680),
            int("semitones", -3),
        ]),
    )
    .unwrap();
    assert_eq!(
        ranged,
        Command::ModifyNotes {
            seq: SeqId(seq),
            lanes: vec![LaneId(a)],
            range: Some((Tick(0), Tick(7680))),
            modify: Modify::Transpose(core_model::modify::Transpose::Interval { semitones: -3 }),
        }
    );
    let add = command_for(
        &d,
        "marker.add",
        &arg_values(&[
            int("seq", seq as i64),
            int("tick", 7680),
            text("name", "Bridge"),
        ]),
    )
    .unwrap();
    let m = |tick: i64, name: &str| Marker {
        tick: Tick(tick),
        name: name.into(),
    };
    assert_eq!(
        add,
        Command::Sequence(SequenceCmd::SetMarkers {
            seq: SeqId(seq),
            markers: [
                m(0, "Verse"),
                m(7680, "Bridge"),
                m(15360, "Chorus"),
                m(30720, "Outro")
            ]
            .into_iter()
            .collect(),
        })
    );
    // A marker with the same tick and name is refused.
    let twice = command_for(
        &d,
        "marker.add",
        &arg_values(&[
            int("seq", seq as i64),
            int("tick", 0),
            text("name", "Verse"),
        ]),
    )
    .unwrap_err();
    assert!(
        twice
            .to_string()
            .contains("There is already a marker \"Verse\" there."),
        "{twice}"
    );
}

#[test]
fn modify_explicit_family_builds_the_right_commands() {
    use core_model::modify::{Amount, ChangeOp, DurationOp, ValueTarget};
    let _g = serial();
    let dir = tempfile::tempdir().unwrap();
    let (s, _pkg, [a, _]) = saved(dir.path());
    let seq = first_seq(&s);
    let d = doc(&s);
    let lanes = a.to_string();
    let build = |id: &str, extra: Vec<ControlArg>| {
        let mut args = vec![int("seq", seq as i64), text("lanes", &lanes)];
        args.extend(extra);
        command_for(&d, id, &arg_values(&args)).unwrap()
    };
    for id in [
        "modify.move_notes",
        "modify.length_notes",
        "modify.humanize_notes",
        "modify.thin_notes",
    ] {
        assert!(
            CHORE_IDS.contains(&id) && PREVIEWABLE_CHORES.contains(&id),
            "{id}"
        );
    }
    let up = |v: u8| i64::from(upscale_velocity(v));
    // move
    assert_eq!(
        build("modify.move_notes", vec![int("ticks", -100)]),
        notes_cmd(seq, a, Modify::Move { delta: Tick(-100) })
    );
    // length: each op
    assert_eq!(
        build(
            "modify.length_notes",
            vec![text("op", "set"), int("amount", 960)]
        ),
        notes_cmd(seq, a, Modify::Duration(DurationOp::Set(Tick(960))))
    );
    assert_eq!(
        build(
            "modify.length_notes",
            vec![text("op", "add"), int("amount", -120)]
        ),
        notes_cmd(
            seq,
            a,
            Modify::Change {
                target: ValueTarget::Duration,
                op: ChangeOp::Add,
                amount: Amount::Constant { value: -120 },
            }
        )
    );
    assert_eq!(
        build(
            "modify.length_notes",
            vec![text("op", "scale"), int("amount", 50)]
        ),
        notes_cmd(seq, a, Modify::Duration(DurationOp::ScalePercent(50)))
    );
    assert_eq!(
        build("modify.length_notes", vec![text("op", "legato")]),
        notes_cmd(seq, a, Modify::Legato)
    );
    // humanize
    assert_eq!(
        build(
            "modify.humanize_notes",
            vec![int("timing_ticks", 30), int("velocity", 10), int("seed", 7)]
        ),
        notes_cmd(
            seq,
            a,
            Modify::Humanize {
                timing: Tick(30),
                velocity: 10 << 9,
                seed: 7,
                floor: Tick(0),
            }
        )
    );
    assert_eq!(
        build(
            "modify.humanize_notes",
            vec![int("timing_ticks", 0), int("velocity", 5)]
        ),
        notes_cmd(
            seq,
            a,
            Modify::Humanize {
                timing: Tick(0),
                velocity: 5 << 9,
                seed: 0,
                floor: Tick(0),
            }
        )
    );
    // thin: the default keeps every second note
    assert_eq!(
        build("modify.thin_notes", vec![]),
        notes_cmd(seq, a, Modify::ThinNotes { keep_every: 2 })
    );
    assert_eq!(
        build("modify.thin_notes", vec![int("keep_every", 4)]),
        notes_cmd(seq, a, Modify::ThinNotes { keep_every: 4 })
    );
    // quantize with a groove
    assert_eq!(
        build(
            "modify.quantize_notes",
            vec![
                text("grid", "1/16"),
                int("strength", 80),
                text("groove", "0, 20,-20")
            ]
        ),
        notes_cmd(
            seq,
            a,
            Modify::Quantize(Quantize::Groove {
                grid: Tick(3840),
                offsets: vec![Tick(0), Tick(20), Tick(-20)],
                strength: 80,
            })
        )
    );
    // velocity: release, limit, compress
    let change = |target, op, value| {
        notes_cmd(
            seq,
            a,
            Modify::Change {
                target,
                op,
                amount: Amount::Constant { value },
            },
        )
    };
    assert_eq!(
        build(
            "modify.velocity_notes",
            vec![flag("release", true), text("op", "set"), int("amount", 64)]
        ),
        change(ValueTarget::ReleaseVelocity, ChangeOp::Set, up(64))
    );
    assert_eq!(
        build(
            "modify.velocity_notes",
            vec![flag("release", true), text("op", "add"), int("amount", -10)]
        ),
        change(ValueTarget::ReleaseVelocity, ChangeOp::Add, -10 << 9)
    );
    assert_eq!(
        build(
            "modify.velocity_notes",
            vec![
                flag("release", true),
                text("op", "scale"),
                int("amount", 150)
            ]
        ),
        change(ValueTarget::ReleaseVelocity, ChangeOp::Scale, 150)
    );
    assert_eq!(
        build("modify.velocity_notes", vec![text("limit", "40,100")]),
        change(
            ValueTarget::Velocity,
            ChangeOp::Limit {
                min: up(40),
                max: up(100)
            },
            0
        )
    );
    assert_eq!(
        build(
            "modify.velocity_notes",
            vec![flag("release", true), text("limit", "40,100")]
        ),
        change(
            ValueTarget::ReleaseVelocity,
            ChangeOp::Limit {
                min: up(40),
                max: up(100)
            },
            0
        )
    );
    assert_eq!(
        build("modify.velocity_notes", vec![text("compress", "50, 90")]),
        change(
            ValueTarget::Velocity,
            ChangeOp::Compress {
                low: up(50),
                high: up(90)
            },
            0
        )
    );
}

#[test]
fn modify_explicit_family_refuses_hostile_input() {
    let _g = serial();
    let dir = tempfile::tempdir().unwrap();
    let (s, _pkg, [a, _]) = saved(dir.path());
    let seq = first_seq(&s) as i64;
    let lanes = a.to_string();
    // An audio track has no notes to change.
    s.new_track(first_seq(&s), TrackKindRow::Audio, None)
        .unwrap();
    let audio = *lane_ids(&s).iter().max().unwrap();
    assert_ne!(audio, a);
    let before = s.debug_document_json();
    let on = |id: &'static str, extra: Vec<ControlArg>| {
        let mut args = vec![int("seq", seq), text("lanes", &lanes)];
        args.extend(extra);
        (id, args)
    };
    let mut cases = vec![
        // unknown seq and lane, audio lane, for every new id
        (
            "modify.thin_notes",
            vec![int("seq", 999), text("lanes", &lanes)],
        ),
        (
            "modify.thin_notes",
            vec![int("seq", seq), text("lanes", "999")],
        ),
        (
            "modify.thin_notes",
            vec![int("seq", seq), text("lanes", &audio.to_string())],
        ),
        (
            "modify.move_notes",
            vec![
                int("seq", seq),
                text("lanes", &audio.to_string()),
                int("ticks", 10),
            ],
        ),
        (
            "modify.humanize_notes",
            vec![
                int("seq", 999),
                text("lanes", &lanes),
                int("timing_ticks", 10),
                int("velocity", 0),
            ],
        ),
        // move
        on("modify.move_notes", vec![]),
        on("modify.move_notes", vec![int("ticks", 0)]),
        on("modify.move_notes", vec![int("ticks", i64::MAX)]),
        on("modify.move_notes", vec![text("ticks", "10")]),
        on("modify.move_notes", vec![int("ticks", -1_000_000)]),
        // length
        on(
            "modify.length_notes",
            vec![text("op", "x"), int("amount", 5)],
        ),
        on("modify.length_notes", vec![text("op", "set")]),
        on(
            "modify.length_notes",
            vec![text("op", "set"), int("amount", 0)],
        ),
        on(
            "modify.length_notes",
            vec![text("op", "add"), int("amount", 0)],
        ),
        on(
            "modify.length_notes",
            vec![text("op", "scale"), int("amount", 9)],
        ),
        on(
            "modify.length_notes",
            vec![text("op", "scale"), int("amount", 401)],
        ),
        on(
            "modify.length_notes",
            vec![text("op", "legato"), int("amount", 5)],
        ),
        on("modify.length_notes", vec![int("amount", 5)]),
        // humanize
        on(
            "modify.humanize_notes",
            vec![int("timing_ticks", 0), int("velocity", 0)],
        ),
        on(
            "modify.humanize_notes",
            vec![int("timing_ticks", -1), int("velocity", 5)],
        ),
        on(
            "modify.humanize_notes",
            vec![int("timing_ticks", 15_361), int("velocity", 5)],
        ),
        on(
            "modify.humanize_notes",
            vec![int("timing_ticks", 5), int("velocity", 128)],
        ),
        on(
            "modify.humanize_notes",
            vec![int("timing_ticks", 5), int("velocity", 5), int("seed", -1)],
        ),
        on("modify.humanize_notes", vec![int("velocity", 5)]),
        // thin
        on("modify.thin_notes", vec![int("keep_every", 0)]),
        on("modify.thin_notes", vec![int("keep_every", 1)]),
        on("modify.thin_notes", vec![int("keep_every", 65)]),
        on("modify.thin_notes", vec![text("keep_every", "2")]),
        // groove
        on(
            "modify.quantize_notes",
            vec![text("grid", "1/16"), text("groove", "a,b")],
        ),
        on(
            "modify.quantize_notes",
            vec![text("grid", "1/16"), text("groove", "")],
        ),
        on(
            "modify.quantize_notes",
            vec![text("grid", "1/16"), text("groove", "1,,2")],
        ),
        on(
            "modify.quantize_notes",
            vec![text("grid", "1/16"), text("groove", "99999")],
        ),
        on(
            "modify.quantize_notes",
            vec![
                text("grid", "1/16"),
                text("groove", "1,".repeat(17).trim_end_matches(',')),
            ],
        ),
        on(
            "modify.quantize_notes",
            vec![text("grid", "1/16"), int("groove", 5)],
        ),
        // velocity: limit, compress, release
        on("modify.velocity_notes", vec![text("limit", "100,40")]),
        on("modify.velocity_notes", vec![text("limit", "0,100")]),
        on("modify.velocity_notes", vec![text("limit", "40,128")]),
        on("modify.velocity_notes", vec![text("limit", "40")]),
        on("modify.velocity_notes", vec![text("limit", "40,50,60")]),
        on("modify.velocity_notes", vec![text("limit", "a,b")]),
        on("modify.velocity_notes", vec![text("compress", "90,40")]),
        on("modify.velocity_notes", vec![text("compress", "1,200")]),
        on(
            "modify.velocity_notes",
            vec![text("limit", "40,90"), text("compress", "40,90")],
        ),
        on(
            "modify.velocity_notes",
            vec![text("limit", "40,90"), text("op", "set"), int("amount", 64)],
        ),
        on(
            "modify.velocity_notes",
            vec![text("op", "set"), int("amount", 64), text("release", "yes")],
        ),
        on("modify.velocity_notes", vec![flag("release", true)]),
        on(
            "modify.velocity_notes",
            vec![flag("release", true), text("op", "set"), int("amount", 0)],
        ),
        on("modify.velocity_notes", vec![]),
    ];
    // The same rules reach a plain run, with the id unknown too.
    cases.push((
        "modify.nudge_notes",
        vec![int("seq", seq), text("lanes", &lanes)],
    ));
    for (id, args) in cases {
        match s.run_chore(id.into(), args.clone()) {
            Err(VizError::Model { .. }) => {}
            other => panic!("{id} {args:?}: {other:?}"),
        }
        assert_eq!(s.debug_document_json(), before, "{id} {args:?}");
    }
}

/// One Co-Producer call that takes `token` for `plan` and runs it.
fn take_and_run(s: &Session, token: String, plan: &[PlannedRow]) -> Result<(), VizError> {
    s.co_producer_enter(STAMP.into()).unwrap();
    let r = s
        .co_producer_take(token, plan.to_vec(), CoProducerApproval::Sheet)
        .and_then(|()| {
            for p in plan {
                s.run_chore(p.id.clone(), p.args.clone())?;
            }
            Ok(())
        });
    s.co_producer_leave();
    r
}

#[test]
fn previews_match_what_the_apply_does() {
    let _g = serial();
    let dir = tempfile::tempdir().unwrap();
    let (s, _pkg, [a, _]) = saved(dir.path());
    let seq = first_seq(&s) as i64;
    // A track Co-Producer added, with notes it wrote.
    s.co_producer_begin("tidy the notes".into()).unwrap();
    s.co_producer_enter(STAMP.into()).unwrap();
    let ours = add_track(&s);
    add_notes(&s, ours);
    s.co_producer_leave();
    assert!(
        s.lanes(first_seq(&s))
            .unwrap()
            .iter()
            .any(|l| l.id == ours && l.co_producer)
    );
    let both = format!("{a},{ours}");
    let chores = vec![
        planned(
            "modify.quantize_notes",
            vec![int("seq", seq), text("lanes", &both), text("grid", "1/16")],
        ),
        planned(
            "modify.transpose_notes",
            vec![
                int("seq", seq),
                text("lanes", &ours.to_string()),
                int("semitones", 2),
            ],
        ),
        planned(
            "modify.velocity_notes",
            vec![
                int("seq", seq),
                text("lanes", &ours.to_string()),
                int("start", 0),
                int("end", 5000),
                text("op", "scale"),
                int("amount", 50),
            ],
        ),
        planned(
            "marker.rename",
            vec![int("seq", seq), int("index", 2), text("name", "Hook")],
        ),
        planned("marker.remove", vec![int("seq", seq), int("index", 3)]),
    ];
    for chore in chores {
        let plan = vec![chore];
        let p = s.co_producer_preview(plan.clone()).unwrap();
        assert!(!p.items.is_empty(), "{}", plan[0].id);
        // Gap slice spec §5.3: changing notes on Co-Producer's own track
        // needs no yes; on the composer's track, or on a marker, it asks.
        match plan[0].id.as_str() {
            "modify.transpose_notes" | "modify.velocity_notes" => {
                assert!(!p.needs_yes, "{p:?}");
                assert!(p.items.iter().all(|i| !i.composers_work), "{p:?}");
            }
            "modify.quantize_notes" => {
                assert!(p.needs_yes, "{p:?}");
                let asks: Vec<(&str, bool)> = p
                    .items
                    .iter()
                    .map(|i| (i.thing.as_str(), i.composers_work))
                    .collect();
                assert_eq!(asks.len(), 2, "{p:?}");
                assert!(asks.iter().all(|(t, w)| t.contains("(Co-Producer)") != *w));
            }
            _ => {
                assert!(p.needs_yes, "{}", plan[0].id);
                assert!(p.items.iter().all(|i| i.composers_work), "{p:?}");
            }
        }
        let before = doc(&s);
        take_and_run(&s, p.token, &plan).unwrap();
        let said: Vec<(String, String)> = core_model::diff::describe(&before, &doc(&s))
            .into_iter()
            .map(|i| (i.thing, i.change))
            .collect();
        let shown: Vec<(String, String)> =
            p.items.into_iter().map(|i| (i.thing, i.change)).collect();
        assert_eq!(said, shown, "{}", plan[0].id);
    }
    // A hand edit between the preview and the take.
    let plan = vec![planned(
        "marker.rename",
        vec![int("seq", seq), int("index", 1), text("name", "Intro")],
    )];
    let p = s.co_producer_preview(plan.clone()).unwrap();
    s.edit(
        EditCommand::Lane {
            edit: LaneEdit::Rename {
                seq: first_seq(&s),
                lane: a,
                name: "Keys".into(),
            },
        },
        None,
    )
    .unwrap();
    let before = s.debug_document_json();
    let e = take_and_run(&s, p.token, &plan).unwrap_err();
    assert_eq!(e.to_string(), CHANGED);
    assert_eq!(s.debug_document_json(), before);
    s.co_producer_end().unwrap();
}

#[test]
fn marker_plans_run_in_order() {
    let _g = serial();
    let dir = tempfile::tempdir().unwrap();
    let (s, _pkg, _) = saved(dir.path());
    let seq = first_seq(&s) as i64;
    s.co_producer_begin("tidy the markers".into()).unwrap();
    let plan = vec![
        planned(
            "marker.rename",
            vec![int("seq", seq), int("index", 2), text("name", "Hook")],
        ),
        planned("marker.remove", vec![int("seq", seq), int("index", 1)]),
    ];
    let p = s.co_producer_preview(plan.clone()).unwrap();
    let shown: Vec<(String, String)> = p
        .items
        .iter()
        .map(|i| (i.thing.clone(), i.change.clone()))
        .collect();
    assert_eq!(
        shown,
        vec![
            ("Marker 2, Chorus".into(), "renamed to \"Hook\"".into()),
            ("Marker 1, Verse".into(), "deleted".into()),
        ]
    );
    take_and_run(&s, p.token, &plan).unwrap();
    assert_eq!(
        markers(&s),
        vec![(15360, "Hook".to_string()), (30720, "Outro".to_string())]
    );
    // An index past the end fails at preview and changes nothing.
    let before = s.debug_document_json();
    let e = s
        .co_producer_preview(vec![planned(
            "marker.remove",
            vec![int("seq", seq), int("index", 9)],
        )])
        .unwrap_err();
    assert_eq!(e.to_string(), format!("Sequence {seq} has 2 markers."));
    assert_eq!(s.debug_document_json(), before);
    s.co_producer_end().unwrap();
    // Three markers, as the plan names it, outside the request.
    let dir = tempfile::tempdir().unwrap();
    let (s, _pkg, _) = saved(dir.path());
    let e = s
        .co_producer_preview(vec![planned(
            "marker.remove",
            vec![int("seq", seq), int("index", 9)],
        )])
        .unwrap_err();
    assert_eq!(e.to_string(), format!("Sequence {seq} has 3 markers."));
}

#[test]
fn markers_reach_the_state() {
    let _g = serial();
    let dir = tempfile::tempdir().unwrap();
    let (s, _pkg, _) = saved(dir.path());
    let seq = first_seq(&s);
    let v = result_json(&ControlResult::Document {
        doc: "D".into(),
        path: None,
        snapshot: s.snapshot().unwrap(),
        selected_seq: Some(seq),
        lanes: s.lanes(seq).unwrap(),
        markers: s.sequence_info(seq).unwrap().markers,
        loop_range: None,
        destinations: vec![],
        read: Default::default(),
        alert: None,
    });
    assert_eq!(
        v["markers"],
        serde_json::json!([
            {"index": 1, "tick": 0, "name": "Verse"},
            {"index": 2, "tick": 15360, "name": "Chorus"},
            {"index": 3, "tick": 30720, "name": "Outro"},
        ])
    );
}

#[test]
fn run_chore_refuses_hostile_input() {
    let _g = serial();
    let dir = tempfile::tempdir().unwrap();
    let (s, _pkg, [a, _]) = saved(dir.path());
    let seq = first_seq(&s) as i64;
    let lanes = a.to_string();
    let before = s.debug_document_json();
    let cases: Vec<(&str, Vec<ControlArg>)> = vec![
        ("modify.nope", vec![int("seq", seq)]),
        ("track.delete", vec![int("seq", seq), int("lane", a as i64)]),
        (
            "modify.transpose_notes",
            vec![int("seq", seq), text("lanes", &lanes)],
        ),
        (
            "modify.transpose_notes",
            vec![
                int("seq", seq),
                text("lanes", &"1".repeat(70_000)),
                int("semitones", 2),
            ],
        ),
        (
            "modify.transpose_notes",
            vec![
                int("seq", u64::MAX as i64),
                text("lanes", &lanes),
                int("semitones", 2),
            ],
        ),
        (
            "modify.transpose_notes",
            vec![
                int("seq", seq),
                text("lanes", &lanes),
                text("semitones", "2"),
            ],
        ),
        (
            "modify.transpose_notes",
            vec![
                int("seq", seq),
                text("lanes", &lanes),
                int("semitones", 2),
                int("extra", 1),
            ],
        ),
        (
            "modify.transpose_notes",
            vec![int("seq", seq), text("lanes", "1,\0"), int("semitones", 2)],
        ),
        (
            "modify.transpose_notes",
            vec![int("seq", 999), text("lanes", &lanes), int("semitones", 2)],
        ),
        (
            "modify.transpose_notes",
            vec![int("seq", seq), text("lanes", "999"), int("semitones", 2)],
        ),
        (
            "marker.rename",
            vec![int("seq", seq), int("index", 4), text("name", "Hook")],
        ),
        (
            "marker.rename",
            vec![
                int("seq", seq),
                int("index", 1),
                text("name", &"x".repeat(70_000)),
            ],
        ),
        (
            "marker.add",
            vec![int("seq", 999), int("tick", 0), text("name", "Intro")],
        ),
        (
            "marker.remove",
            vec![int("seq", seq), int("index", i64::MAX)],
        ),
    ];
    for (id, args) in cases {
        let r = s.run_chore(id.into(), args.clone());
        assert!(r.is_err(), "{id} {args:?}");
        assert_eq!(s.debug_document_json(), before, "{id}");
    }
    assert!(CHORE_IDS.contains(&"marker.add"));
    // A good one outside a request runs as a hand edit.
    s.run_chore(
        "marker.add".into(),
        vec![int("seq", seq), int("tick", 7680), text("name", "Bridge")],
    )
    .unwrap();
    assert_eq!(markers(&s)[1], (7680, "Bridge".to_string()));
    assert_eq!(
        s.snapshot().unwrap().undo_label.as_deref(),
        Some("Add Marker")
    );
}

// ---- Slice s88 Task 10b: Insert Tempo Change and Insert Meter Change ----

/// The demo's Song (120 BPM in 4/4 over its first ten bars).
fn demo_song() -> (Arc<Session>, u64) {
    let s = Session::new_demo().unwrap();
    let seq = s
        .snapshot()
        .unwrap()
        .sequences
        .iter()
        .find(|q| q.name == "Song")
        .unwrap()
        .id;
    (s, seq)
}

/// The Song's tempo points as (tick, milli-BPM, ramp).
fn tempo_of(s: &Session, seq: u64) -> Vec<(i64, u32, bool)> {
    doc(s)
        .sequence(SeqId(seq))
        .unwrap()
        .tempo
        .points()
        .iter()
        .map(|p| (p.tick.0, p.bpm.0, p.ramps()))
        .collect()
}

/// The Song's meter entries as (tick, num, den, key).
fn meter_of(s: &Session, seq: u64) -> Vec<(i64, u8, u8, KeySig)> {
    doc(s)
        .sequence(SeqId(seq))
        .unwrap()
        .meter
        .entries()
        .iter()
        .map(|e| (e.tick.0, e.meter.num, e.meter.den, e.key))
        .collect()
}

#[test]
fn insert_tempo_and_meter_build_from_the_song() {
    const BAR: i64 = 4 * 15_360;
    const TEMPO: &str = "transport.insert_tempo";
    const METER: &str = "transport.insert_meter";
    let _g = serial();
    let (s, seq) = demo_song();
    let id = seq as i64;
    assert!(CHORE_IDS.contains(&TEMPO) && CHORE_IDS.contains(&METER));
    assert!(PREVIEWABLE_CHORES.contains(&TEMPO) && PREVIEWABLE_CHORES.contains(&METER));
    let start = tempo_of(&s, seq);
    assert_eq!(start[0], (0, 120_000, false), "{start:?}");
    assert!(start.iter().all(|p| p.0 == 0 || p.0 > 2 * BAR), "{start:?}");
    // The key the demo has in force, kept on a new entry.
    let key = KeySig {
        sharps: -2,
        minor: true,
    };
    s.edit(
        EditCommand::Sequence {
            edit: SequenceEdit::SetMeter {
                seq,
                meter: vec![vizdaw_ffi::MeterEntryRow {
                    tick: 0,
                    num: 4,
                    den: 4,
                    sharps: key.sharps,
                    minor: key.minor,
                }],
            },
        },
        None,
    )
    .unwrap();

    // The command the preview and the run build.
    let at = |tick: i64| vec![int("seq", id), int("tick", tick)];
    let cmd = command_for(&doc(&s), TEMPO, &arg_values(&at(2 * BAR))).unwrap();
    let Command::Sequence(SequenceCmd::SetTempo { seq: built, tempo }) = &cmd else {
        panic!("{cmd:?}");
    };
    assert_eq!(*built, SeqId(seq));
    assert!(
        tempo
            .points()
            .iter()
            .any(|p| p.tick == Tick(2 * BAR) && p.bpm == Bpm(120_000) && !p.ramps())
    );
    assert_eq!(label(TEMPO, &cmd), "Insert Tempo Change");

    // No `bpm`: a point at the tempo in force; one undo step.
    let before = s.debug_document_json();
    s.run_chore(TEMPO.into(), at(2 * BAR)).unwrap();
    let mut want = start.clone();
    want.push((2 * BAR, 120_000, false));
    want.sort();
    assert_eq!(tempo_of(&s, seq), want);
    assert_eq!(undo_label(&s).as_deref(), Some("Insert Tempo Change"));
    s.undo().unwrap();
    assert_eq!(s.debug_document_json(), before, "one undo step");

    // With `bpm`: 90 000 milli-BPM, and on an existing point its tempo.
    let ninety = || {
        let mut a = at(2 * BAR);
        a.push(text("bpm", "90"));
        a
    };
    s.run_chore(TEMPO.into(), ninety()).unwrap();
    assert!(tempo_of(&s, seq).contains(&(2 * BAR, 90_000, false)));
    let mut slower = at(2 * BAR);
    slower.push(text("bpm", "60.5"));
    s.run_chore(TEMPO.into(), slower).unwrap();
    let now = tempo_of(&s, seq);
    assert!(now.contains(&(2 * BAR, 60_500, false)), "{now:?}");
    assert_eq!(now.len(), start.len() + 1, "changed, not added: {now:?}");
    s.undo().unwrap();
    s.undo().unwrap();
    assert_eq!(s.debug_document_json(), before);

    // Meter: on the next barline, with the key in force there.
    let mut waltz = at(2 * BAR + 100);
    waltz.push(text("meter", "3/4"));
    s.run_chore(METER.into(), waltz.clone()).unwrap();
    assert_eq!(
        meter_of(&s, seq),
        vec![(0, 4, 4, key), (3 * BAR, 3, 4, key)]
    );
    assert_eq!(undo_label(&s).as_deref(), Some("Insert Meter Change"));
    let taken = s.debug_document_json();
    // Already one there: refused.
    let e = s.run_chore(METER.into(), waltz).unwrap_err();
    assert_eq!(e.to_string(), METER_TAKEN);
    assert_eq!(s.debug_document_json(), taken);
    s.undo().unwrap();
    assert_eq!(s.debug_document_json(), before, "one undo step");
    // No `meter`: the one in force; on a barline, there.
    s.run_chore(METER.into(), at(BAR)).unwrap();
    assert_eq!(meter_of(&s, seq), vec![(0, 4, 4, key), (BAR, 4, 4, key)]);
    s.undo().unwrap();

    // Refused, changing nothing.
    let point = start.iter().find(|p| p.0 > 0).unwrap().0;
    let cases: Vec<(&str, Vec<ControlArg>, Option<&str>)> = vec![
        (
            TEMPO,
            at(point),
            Some("There is already a tempo change there."),
        ),
        (METER, at(0), Some(METER_TAKEN)),
        (TEMPO, at(-1), None),
        (METER, at(-1), None),
        (TEMPO, vec![int("seq", 999), int("tick", 0)], None),
        (METER, vec![int("seq", 999), int("tick", BAR)], None),
        (TEMPO, vec![int("seq", id)], None),
        (METER, vec![int("tick", BAR)], None),
        (
            TEMPO,
            vec![int("seq", id), int("tick", BAR), text("bpm", "1000")],
            None,
        ),
        (
            METER,
            vec![int("seq", id), int("tick", BAR), text("meter", "5/5")],
            None,
        ),
    ];
    for (which, args, message) in cases {
        let e = s.run_chore(which.into(), args.clone()).unwrap_err();
        if let Some(m) = message {
            assert_eq!(e.to_string(), m, "{which} {args:?}");
        }
        assert_eq!(s.debug_document_json(), before, "{which} {args:?}");
    }
    s.close().unwrap();
}

// ---- Gap slice Task 11: tempo, meter and marker edits (H5) ----

const SET_TEMPO: &str = "transport.set_tempo";
const SET_METER: &str = "transport.set_meter";
const REMOVE_TEMPO: &str = "transport.remove_tempo";
const REMOVE_METER: &str = "transport.remove_meter";
const MOVE_MARKER: &str = "marker.move";
const MAP_EDITS: [&str; 5] = [
    SET_TEMPO,
    SET_METER,
    REMOVE_TEMPO,
    REMOVE_METER,
    MOVE_MARKER,
];

/// The Song's tempo points as (tick, milli-BPM, shape).
fn shaped_tempo_of(s: &Session, seq: u64) -> Vec<(i64, u32, SegmentShape)> {
    doc(s)
        .sequence(SeqId(seq))
        .unwrap()
        .tempo
        .points()
        .iter()
        .map(|p| (p.tick.0, p.bpm.0, p.shape))
        .collect()
}

/// The Song's markers as (tick, name).
fn markers_of(s: &Session, seq: u64) -> Vec<(i64, String)> {
    doc(s)
        .sequence(SeqId(seq))
        .unwrap()
        .markers
        .iter()
        .map(|m| (m.tick.0, m.name.clone()))
        .collect()
}

/// The demo's Song with a meter change to 3/4 at bar 3 and markers
/// "Intro"@0 and "Verse"@bar 2, as the composer made them.
fn map_song() -> (Arc<Session>, u64) {
    let (s, seq) = demo_song();
    let id = seq as i64;
    s.run_chore(
        "transport.insert_meter".into(),
        vec![int("seq", id), int("tick", 2 * BAR), text("meter", "3/4")],
    )
    .unwrap();
    for (tick, name) in [(0, "Intro"), (BAR, "Verse")] {
        s.run_chore(
            "marker.add".into(),
            vec![int("seq", id), int("tick", tick), text("name", name)],
        )
        .unwrap();
    }
    (s, seq)
}

#[test]
fn map_edits_build_from_the_song() {
    let _g = serial();
    let (s, seq) = map_song();
    let id = seq as i64;
    for e in MAP_EDITS {
        assert!(
            CHORE_IDS.contains(&e) && PREVIEWABLE_CHORES.contains(&e),
            "{e}"
        );
    }
    let start = shaped_tempo_of(&s, seq);
    assert!(
        start.len() >= 2,
        "the demo has a later tempo point: {start:?}"
    );
    let (t1, bpm1, shape1) = start[1];
    let before = s.debug_document_json();
    let args = |more: Vec<ControlArg>| {
        let mut a = vec![int("seq", id)];
        a.extend(more);
        a
    };
    // Each run is one undo step with its own label.
    let step = |which: &str, a: Vec<ControlArg>, want_label: &str| {
        s.run_chore(which.into(), a).unwrap();
        assert_eq!(undo_label(&s).as_deref(), Some(want_label), "{which}");
    };
    let undo = || {
        s.undo().unwrap();
        assert_eq!(s.debug_document_json(), before, "one undo step");
    };

    // The command the preview and the run build.
    let cmd = command_for(
        &doc(&s),
        SET_TEMPO,
        &arg_values(&args(vec![int("index", 1), text("bpm", "96")])),
    )
    .unwrap();
    let Command::Sequence(SequenceCmd::SetTempo { seq: built, tempo }) = &cmd else {
        panic!("{cmd:?}");
    };
    assert_eq!(*built, SeqId(seq));
    assert_eq!(tempo.points()[1].bpm, Bpm(96_000));
    assert_eq!(label(SET_TEMPO, &cmd), "Change Tempo");

    // `bpm` alone: the point's tempo, its tick and shape kept.
    step(
        SET_TEMPO,
        args(vec![int("index", 1), text("bpm", "96")]),
        "Change Tempo",
    );
    let mut want = start.clone();
    want[1] = (t1, 96_000, shape1);
    assert_eq!(shaped_tempo_of(&s, seq), want);
    undo();
    // `shape` alone re-shapes it without restating its tempo.
    step(
        SET_TEMPO,
        args(vec![int("index", 1), text("shape", "s_curve")]),
        "Change Tempo",
    );
    let mut want = start.clone();
    want[1] = (t1, bpm1, SegmentShape::SCurve { bend: 500 });
    assert_eq!(shaped_tempo_of(&s, seq), want);
    undo();
    // `tick` alone moves it.
    step(
        SET_TEMPO,
        args(vec![int("index", 1), int("tick", t1 + 960)]),
        "Change Tempo",
    );
    let mut want = start.clone();
    want[1] = (t1 + 960, bpm1, shape1);
    assert_eq!(shaped_tempo_of(&s, seq), want);
    undo();
    // The first point takes a tempo, and may "move" to where it is.
    step(
        SET_TEMPO,
        args(vec![int("index", 0), int("tick", 0), text("bpm", "100")]),
        "Change Tempo",
    );
    assert_eq!(shaped_tempo_of(&s, seq)[0].1, 100_000);
    undo();
    // Remove: the point goes.
    step(
        REMOVE_TEMPO,
        args(vec![int("index", 1)]),
        "Remove Tempo Change",
    );
    let mut want = start.clone();
    want.remove(1);
    assert_eq!(shaped_tempo_of(&s, seq), want);
    undo();

    // Meter: entry 1 is the 3/4 at bar 3.
    let meter = meter_of(&s, seq);
    assert_eq!((meter[1].0, meter[1].1, meter[1].2), (2 * BAR, 3, 4));
    step(
        SET_METER,
        args(vec![int("index", 1), text("meter", "6/8")]),
        "Change Meter",
    );
    let now = meter_of(&s, seq);
    assert_eq!(
        (now[1].0, now[1].1, now[1].2, now[1].3),
        (2 * BAR, 6, 8, meter[1].3)
    );
    assert_eq!(now.len(), meter.len());
    undo();
    step(
        SET_METER,
        args(vec![int("index", 0), text("meter", "2/4")]),
        "Change Meter",
    );
    assert_eq!((meter_of(&s, seq)[0].1, meter_of(&s, seq)[0].2), (2, 4));
    undo();
    step(
        REMOVE_METER,
        args(vec![int("index", 1)]),
        "Remove Meter Change",
    );
    let mut want = meter.clone();
    want.remove(1);
    assert_eq!(meter_of(&s, seq), want);
    undo();

    // A marker moves, past another: the list stays in tick order.
    step(
        MOVE_MARKER,
        args(vec![int("index", 1), int("tick", 3 * BAR)]),
        "Move Marker",
    );
    assert_eq!(
        markers_of(&s, seq),
        vec![(BAR, "Verse".to_string()), (3 * BAR, "Intro".to_string())]
    );
    undo();
    s.close().unwrap();
}

#[test]
fn map_edits_refuse_hostile_input() {
    let _g = serial();
    let (s, seq) = map_song();
    let id = seq as i64;
    let tempo = shaped_tempo_of(&s, seq);
    let past = tempo.len() as i64;
    let meter_past = meter_of(&s, seq).len() as i64;
    let before = s.debug_document_json();
    let on = |more: Vec<ControlArg>| {
        let mut a = vec![int("seq", id)];
        a.extend(more);
        a
    };
    let cases: Vec<(&str, Vec<ControlArg>, Option<&str>)> = vec![
        // An unknown sequence.
        (
            SET_TEMPO,
            vec![int("seq", 999), int("index", 0), text("bpm", "90")],
            None,
        ),
        (
            SET_METER,
            vec![int("seq", 999), int("index", 0), text("meter", "3/4")],
            None,
        ),
        (REMOVE_TEMPO, vec![int("seq", 999), int("index", 1)], None),
        (REMOVE_METER, vec![int("seq", 999), int("index", 1)], None),
        (
            MOVE_MARKER,
            vec![int("seq", 999), int("index", 1), int("tick", 0)],
            None,
        ),
        // An index past the map.
        (
            SET_TEMPO,
            on(vec![int("index", past), text("bpm", "90")]),
            None,
        ),
        (
            SET_METER,
            on(vec![int("index", meter_past), text("meter", "3/4")]),
            None,
        ),
        (REMOVE_TEMPO, on(vec![int("index", past)]), None),
        (REMOVE_METER, on(vec![int("index", meter_past)]), None),
        (MOVE_MARKER, on(vec![int("index", 3), int("tick", 0)]), None),
        (MOVE_MARKER, on(vec![int("index", 0), int("tick", 0)]), None),
        (
            SET_TEMPO,
            on(vec![int("index", -1), text("bpm", "90")]),
            None,
        ),
        // The first point or entry stays.
        (
            REMOVE_TEMPO,
            on(vec![int("index", 0)]),
            Some("The first tempo can't be removed; change it with transport.set_tempo."),
        ),
        (
            REMOVE_METER,
            on(vec![int("index", 0)]),
            Some("The first meter can't be removed; change it with transport.set_meter."),
        ),
        (SET_TEMPO, on(vec![int("index", 0), int("tick", BAR)]), None),
        // Onto another point.
        (SET_TEMPO, on(vec![int("index", 1), int("tick", 0)]), None),
        // Bad values.
        (
            SET_TEMPO,
            on(vec![int("index", 1), text("bpm", "fast")]),
            None,
        ),
        (
            SET_TEMPO,
            on(vec![int("index", 1), text("shape", "wobble")]),
            None,
        ),
        (SET_TEMPO, on(vec![int("index", 1), int("tick", -1)]), None),
        (
            SET_METER,
            on(vec![int("index", 1), text("meter", "3/0")]),
            None,
        ),
        (SET_METER, on(vec![int("index", 1)]), None),
        (
            MOVE_MARKER,
            on(vec![int("index", 1), int("tick", -1)]),
            None,
        ),
        (MOVE_MARKER, on(vec![int("index", 1)]), None),
        // No field given.
        (SET_TEMPO, on(vec![int("index", 1)]), None),
        // Wrong kinds.
        (
            SET_TEMPO,
            on(vec![text("index", "1"), text("bpm", "90")]),
            None,
        ),
        (SET_TEMPO, on(vec![int("index", 1), int("bpm", 90)]), None),
    ];
    for (which, args, message) in cases {
        let doc_now = doc(&s);
        let built = command_for(&doc_now, which, &arg_values(&args));
        assert!(
            matches!(built, Err(VizError::Model { .. })),
            "{which} {args:?}: {built:?}"
        );
        let e = s.run_chore(which.into(), args.clone()).unwrap_err();
        assert!(
            matches!(e, VizError::Model { .. }),
            "{which} {args:?}: {e:?}"
        );
        if let Some(m) = message {
            assert_eq!(e.to_string(), m, "{which} {args:?}");
        }
        assert_eq!(s.debug_document_json(), before, "{which} {args:?}");
    }
    // Each refusal of a parameter names it.
    for (which, args, name) in [
        (
            SET_TEMPO,
            on(vec![int("index", past), text("bpm", "90")]),
            "`index`",
        ),
        (
            SET_TEMPO,
            on(vec![int("index", 1), text("bpm", "fast")]),
            "`bpm`",
        ),
        (
            SET_METER,
            on(vec![int("index", 1), text("meter", "3/0")]),
            "`meter`",
        ),
        (
            MOVE_MARKER,
            on(vec![int("index", 1), int("tick", -1)]),
            "`tick`",
        ),
    ] {
        let e = command_for(&doc(&s), which, &arg_values(&args)).unwrap_err();
        assert!(e.to_string().contains(name), "{which}: {e}");
    }
    s.close().unwrap();
}

// ---- Plan 8c Task 3: the export plan (Ruling 1), and jobs that land in
// their request (Ruling 6). ----

const DATE: &str = "2026-11-16";
const OPEN_FIRST: &str = "Open a request first (begin_request).";
/// One bar at 120 BPM.
const BAR: i64 = 4 * 15_360;
const FRAMES: u64 = 96_000;

/// `<dir>/<name>.vizdaw` built by `build` (on a sequence "Song" whose
/// first track is "Bass" with no destination) and saved, with
/// `Media/a.caf` written (FRAMES stereo frames). Opened, with a private
/// Trash.
fn song_with(
    dir: &Path,
    name: &str,
    build: impl FnOnce(&mut core_engine::fixtures::Builder, SeqId, LaneId),
) -> (Arc<Session>, PathBuf) {
    use core_media::caf::{CafWriter, WriteMode};
    use core_model::format::BitDepth;
    let pkg = dir.join(format!("{name}.vizdaw"));
    let mut b = core_engine::fixtures::Builder::new();
    let (seq, bass) = b.sequence("Song", "Bass", None).unwrap();
    build(&mut b, seq, bass);
    core_model::file::save(&b.finish(), &pkg).unwrap();
    let media = pkg.join("Media");
    std::fs::create_dir_all(&media).unwrap();
    let mut w = CafWriter::create(
        &media.join("a.caf"),
        48_000,
        2,
        BitDepth::Float32,
        WriteMode::Normal,
    )
    .unwrap();
    w.write(&vec![0.25f32; FRAMES as usize * 2]).unwrap();
    w.finish().unwrap();
    let s = Session::open(pkg.display().to_string()).unwrap();
    s.debug_set_trash_dir(Some(dir.join("Trash").display().to_string()));
    (s, pkg)
}

/// Two audio tracks, "Bass" and "Drums", each playing `Media/a.caf` from
/// tick 0.
fn audio_song(dir: &Path, name: &str) -> (Arc<Session>, PathBuf) {
    use core_model::event::Fade;
    song_with(dir, name, |b, seq, bass| {
        let drums = b.lane(seq, "Drums", None).unwrap();
        let m = b.media("Media/a.caf", FRAMES, 2).unwrap();
        for lane in [bass, drums] {
            b.region(
                seq,
                lane,
                0,
                m,
                0,
                FRAMES,
                0.0,
                Fade::default(),
                Fade::default(),
            )
            .unwrap();
        }
    })
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|r| {
            r.filter_map(Result::ok)
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

fn arg<'a>(args: &'a [ControlArg], name: &str) -> Option<&'a ControlValue> {
    args.iter().find(|a| a.name == name).map(|a| &a.value)
}

fn text_arg(args: &[ControlArg], name: &str) -> Option<String> {
    match arg(args, name) {
        Some(ControlValue::Text { value }) => Some(value.clone()),
        Some(other) => panic!("{name}: {other:?}"),
        None => None,
    }
}

fn shown(p: &Path) -> String {
    p.display().to_string()
}

fn plan(
    s: &Session,
    what: vizdaw_ffi::ExportWhatRow,
    parent: &Path,
    strips: Option<Vec<u64>>,
) -> Result<vizdaw_ffi::chores::ExportPlanRow, VizError> {
    s.co_producer_export_plan(what, DATE.into(), Some(shown(parent)), strips)
}

/// Each planned path passes the Co-Producer output check, as the app
/// runs it.
fn passes_the_check(p: &vizdaw_ffi::chores::ExportPlanRow) {
    use core_control::co_producer::{check_output, output};
    let args = arg_values(&p.args);
    let rule = output(&p.id, &args).unwrap_or_else(|| panic!("{} has no output", p.id));
    let path = text_arg(&p.args, "path").unwrap();
    check_output(Path::new(&path), rule).unwrap_or_else(|e| panic!("{path}: {}", e.message));
    for never in ["replace", "dry_run", "add_to_project"] {
        assert!(arg(&p.args, never).is_none(), "{} sets {never}", p.id);
    }
}

#[test]
fn export_plans_are_new_and_checked() {
    use vizdaw_ffi::ExportWhatRow as W;
    let _g = serial();
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = audio_song(dir.path(), "Night Drive");
    let parent = dir.path().join("Exports");
    std::fs::create_dir(&parent).unwrap();
    s.co_producer_begin("export the song".into()).unwrap();

    let p = plan(&s, W::Dawproject, &parent, None).unwrap();
    let folder = parent.join("Night Drive — DAWproject — 2026-11-16");
    assert_eq!(p.id, "file.export_dawproject");
    assert_eq!(p.folder, shown(&folder));
    assert!(folder.is_dir());
    assert!(names_in(&folder).is_empty(), "the folder starts empty");
    assert_eq!(p.args.len(), 1, "{:?}", p.args);
    assert_eq!(
        text_arg(&p.args, "path"),
        Some(shown(&folder.join("Night Drive.dawproject")))
    );
    passes_the_check(&p);

    // Stems with no strips: For Another DAW's defaults.
    let defaults: Vec<String> = core_io::for_daw::default_strips(&doc(&s), SeqId(first_seq(&s)))
        .unwrap()
        .into_iter()
        .map(|id| id.0.to_string())
        .collect();
    assert!(
        !defaults.is_empty(),
        "the audio tracks play through a strip"
    );
    let p = plan(&s, W::Stems, &parent, None).unwrap();
    let folder = parent.join("Night Drive — Stems — 2026-11-16");
    assert_eq!(p.id, "file.bounce");
    assert_eq!(p.folder, shown(&folder));
    assert_eq!(text_arg(&p.args, "source").as_deref(), Some("stems"));
    assert_eq!(text_arg(&p.args, "strips"), Some(defaults.join(",")));
    assert_eq!(text_arg(&p.args, "path"), Some(shown(&folder)));
    assert_eq!(p.args.len(), 3, "{:?}", p.args);
    passes_the_check(&p);
    let again = plan(&s, W::Stems, &parent, None).unwrap();
    assert_eq!(
        again.folder,
        shown(&parent.join("Night Drive — Stems — 2026-11-16 2"))
    );
    passes_the_check(&again);

    // Ruling 1's table.
    let p = plan(&s, W::Mix, &parent, None).unwrap();
    let folder = parent.join("Night Drive — Mix — 2026-11-16");
    assert_eq!(p.id, "file.bounce");
    assert_eq!(text_arg(&p.args, "source").as_deref(), Some("mix"));
    assert_eq!(
        text_arg(&p.args, "path"),
        Some(shown(&folder.join("Night Drive.wav")))
    );
    assert_eq!(p.args.len(), 2, "{:?}", p.args);
    passes_the_check(&p);

    let p = plan(&s, W::Midi, &parent, None).unwrap();
    let folder = parent.join("Night Drive — MIDI — 2026-11-16");
    assert_eq!(p.id, "file.export_midi");
    assert_eq!(
        text_arg(&p.args, "path"),
        Some(shown(&folder.join("Night Drive.mid")))
    );
    assert_eq!(p.args.len(), 1, "{:?}", p.args);
    passes_the_check(&p);

    let p = plan(&s, W::Aaf, &parent, None).unwrap();
    let folder = parent.join("Night Drive — AAF — 2026-11-16");
    assert_eq!(p.id, "file.export_aaf");
    assert_eq!(text_arg(&p.args, "path"), Some(shown(&folder)));
    assert_eq!(p.args.len(), 1, "{:?}", p.args);
    passes_the_check(&p);

    let p = plan(&s, W::OtherDaw, &parent, None).unwrap();
    let folder = parent.join("Night Drive — Other DAW — 2026-11-16");
    assert_eq!(p.id, "file.export_for_daw");
    assert_eq!(p.folder, shown(&folder));
    assert_eq!(text_arg(&p.args, "path"), Some(shown(&folder)));
    assert_eq!(p.args.len(), 1, "no strips unless given: {:?}", p.args);
    passes_the_check(&p);
    let first: u64 = defaults[0].parse().unwrap();
    let p = plan(&s, W::OtherDaw, &parent, Some(vec![first])).unwrap();
    assert_eq!(text_arg(&p.args, "strips"), Some(first.to_string()));
    passes_the_check(&p);
    let p = plan(&s, W::Stems, &parent, Some(vec![first])).unwrap();
    assert_eq!(text_arg(&p.args, "strips"), Some(first.to_string()));

    s.co_producer_end().unwrap();
    s.close().unwrap();
}

#[test]
fn an_export_plan_is_logged_like_an_export_folder() {
    use vizdaw_ffi::ExportWhatRow as W;
    let _g = serial();
    let dir = tempfile::tempdir().unwrap();
    let (s, pkg) = audio_song(dir.path(), "Night Drive");
    let parent = dir.path().join("Exports");
    std::fs::create_dir(&parent).unwrap();
    s.co_producer_begin("export the song".into()).unwrap();
    s.co_producer_enter(STAMP.into()).unwrap();
    let p = plan(&s, W::Mix, &parent, None).unwrap();
    s.co_producer_leave();
    s.co_producer_end().unwrap();
    let notes = std::fs::read_to_string(pkg.join("Notes.md")).unwrap();
    assert!(
        notes.contains(&format!("\n- Export folder: {}\n", parent.display())),
        "{notes}"
    );
    assert!(notes.contains(&p.folder), "{notes}");
    // The next request remembers the parent.
    s.co_producer_begin("export again".into()).unwrap();
    let p = s
        .co_producer_export_plan(W::Midi, DATE.into(), None, None)
        .unwrap();
    assert!(Path::new(&p.folder).starts_with(&parent), "{}", p.folder);
    s.co_producer_end().unwrap();
    s.close().unwrap();
}

#[test]
fn a_refused_plan_makes_no_folder() {
    use vizdaw_ffi::ExportWhatRow as W;
    let _g = serial();
    let dir = tempfile::tempdir().unwrap();
    let (s, pkg) = audio_song(dir.path(), "Night Drive");
    let parent = dir.path().join("Exports");
    std::fs::create_dir(&parent).unwrap();
    s.co_producer_begin("export the song".into()).unwrap();
    for what in [W::Stems, W::OtherDaw] {
        let e = plan(&s, what, &parent, Some(vec![999])).unwrap_err();
        assert!(e.to_string().contains("999"), "{e}");
    }
    let e = plan(&s, W::Selection, &parent, None).unwrap_err();
    assert!(e.to_string().contains("export_folder"), "{e}");
    let e = plan(&s, W::Mix, &parent, Some(vec![1])).unwrap_err();
    assert!(e.to_string().contains("strips"), "{e}");
    let e = s
        .co_producer_export_plan(W::Mix, "16 Nov".into(), Some(shown(&parent)), None)
        .unwrap_err();
    assert!(e.to_string().contains("YYYY-MM-DD"), "{e}");
    assert!(names_in(&parent).is_empty(), "{:?}", names_in(&parent));

    // A remembered parent inside the package.
    let before = names_in(&pkg);
    std::fs::write(
        pkg.join("Notes.md"),
        format!("# Night Drive\n- Export folder: {}\n", pkg.display()),
    )
    .unwrap();
    let e = s
        .co_producer_export_plan(W::Mix, DATE.into(), None, None)
        .unwrap_err();
    assert!(
        e.to_string().contains("it is inside a project package"),
        "{e}"
    );
    let mut after = names_in(&pkg);
    after.retain(|n| n != "Notes.md");
    let mut was = before.clone();
    was.retain(|n| n != "Notes.md");
    assert_eq!(after, was);
    s.co_producer_end().unwrap();
    s.close().unwrap();

    // Only external MIDI plays: no stems.
    let (s, _) = song_with(dir.path(), "Outboard", |b, seq, bass| {
        let ext = b.dest("Ext", "port:Outboard", 0).unwrap();
        b.run(Command::Lane(core_model::command::LaneCmd::SetDest {
            seq,
            lane: bass,
            dest: Some(ext),
        }))
        .unwrap();
        b.notes(seq, bass, &[(0, 64, 0x8000, 15_360)]).unwrap();
    });
    s.co_producer_begin("export the stems".into()).unwrap();
    let e = plan(&s, W::Stems, &parent, None).unwrap_err();
    assert_eq!(
        e.to_string(),
        "There is nothing to bounce: no strip plays audio."
    );
    assert!(names_in(&parent).is_empty(), "{:?}", names_in(&parent));
    s.co_producer_end().unwrap();
    s.close().unwrap();
}

/// A ":" in a file name is how the Finder shows a "/"; a leading dot is
/// dropped (8b Ruling 6's cleaning).
/// Plan 8c final review, Important 1: an export the app would refuse to
/// start is refused before its folder is made, so no empty folder and no
/// notes line are left, and the retry makes the first-numbered folder.
#[test]
fn a_refused_export_leaves_no_folder_and_no_notes_line() {
    use vizdaw_ffi::ExportWhatRow as W;
    let _g = serial();
    let dir = tempfile::tempdir().unwrap();
    let (s, pkg) = audio_song(dir.path(), "Night Drive");
    let parent = dir.path().join("Exports");
    let out = dir.path().join("out");
    std::fs::create_dir(&parent).unwrap();
    std::fs::create_dir(&out).unwrap();
    s.co_producer_begin("export the stems".into()).unwrap();
    // A bounce is running.
    s.debug_hold_jobs(true).unwrap();
    s.co_producer_enter(STAMP.into()).unwrap();
    let running = stems_onto_tracks(&s, &out);
    let e = plan(&s, W::Stems, &parent, None).unwrap_err();
    s.co_producer_leave();
    assert!(matches!(e, VizError::Busy { .. }), "{e:?}");
    assert!(names_in(&parent).is_empty(), "{:?}", names_in(&parent));
    s.debug_hold_jobs(false).unwrap();
    assert_eq!(wait_job(&s, running).state, vizdaw_ffi::JobStateRow::Done);
    s.co_producer_end().unwrap();
    let notes = std::fs::read_to_string(pkg.join("Notes.md")).unwrap();
    assert!(!notes.contains("Night Drive — Stems"), "{notes}");

    // The retry makes the first-numbered folder, not "… 2".
    s.co_producer_begin("export the stems again".into())
        .unwrap();
    s.co_producer_enter(STAMP.into()).unwrap();
    let p = plan(&s, W::Stems, &parent, None).unwrap();
    s.co_producer_leave();
    let first = parent.join("Night Drive — Stems — 2026-11-16");
    assert_eq!(p.folder, shown(&first));
    assert_eq!(names_in(&parent), ["Night Drive — Stems — 2026-11-16"]);
    s.co_producer_end().unwrap();
    s.close().unwrap();
}

/// A planned export that still did not start: its folder goes while it is
/// empty, with its line; a folder with anything in it, or one the entry
/// does not name, stays.
#[test]
fn a_planned_folder_is_dropped_only_while_empty() {
    use vizdaw_ffi::ExportWhatRow as W;
    let _g = serial();
    let dir = tempfile::tempdir().unwrap();
    let (s, pkg) = audio_song(dir.path(), "Night Drive");
    let parent = dir.path().join("Exports");
    std::fs::create_dir(&parent).unwrap();
    s.co_producer_begin("export".into()).unwrap();
    let mix = plan(&s, W::Mix, &parent, None).unwrap();
    let midi = plan(&s, W::Midi, &parent, None).unwrap();
    std::fs::write(Path::new(&midi.folder).join("kept.txt"), "x").unwrap();
    assert_eq!(s.co_producer_drop_export(mix.folder.clone()), Ok(true));
    assert!(!Path::new(&mix.folder).exists());
    assert_eq!(s.co_producer_drop_export(midi.folder.clone()), Ok(false));
    assert!(Path::new(&midi.folder).join("kept.txt").is_file());
    // Not the entry's: nothing happens.
    let other = parent.join("Other");
    std::fs::create_dir(&other).unwrap();
    assert_eq!(s.co_producer_drop_export(shown(&other)), Ok(false));
    assert!(other.is_dir());
    s.co_producer_end().unwrap();
    let notes = std::fs::read_to_string(pkg.join("Notes.md")).unwrap();
    assert!(!notes.contains(&mix.folder), "{notes}");
    assert!(notes.contains(&midi.folder), "{notes}");
    // No open request.
    assert!(matches!(
        s.co_producer_drop_export(midi.folder.clone()),
        Err(VizError::Model { .. })
    ));
    s.close().unwrap();
}

#[test]
fn odd_song_names_are_cleaned() {
    use vizdaw_ffi::ExportWhatRow as W;
    let _g = serial();
    let dir = tempfile::tempdir().unwrap();
    let parent = dir.path().join("Exports");
    std::fs::create_dir(&parent).unwrap();
    // The song is the package's name, and Windows refuses `:` in a name;
    // there `notes::clean_song`'s unit tests cover the characters.
    let names: &[(&str, &str)] = if cfg!(windows) {
        &[(".hidden", "hidden")]
    } else {
        &[("..:Mix", "-Mix"), ("a:b", "a-b"), (".hidden", "hidden")]
    };
    for &(name, song) in names {
        let (s, _) = audio_song(dir.path(), name);
        s.co_producer_begin("export the song".into()).unwrap();
        let p = plan(&s, W::Dawproject, &parent, None).unwrap();
        let folder = parent.join(format!("{song} — DAWproject — 2026-11-16"));
        assert_eq!(p.folder, shown(&folder), "{name}");
        assert_eq!(
            text_arg(&p.args, "path"),
            Some(shown(&folder.join(format!("{song}.dawproject")))),
            "{name}"
        );
        passes_the_check(&p);
        s.co_producer_end().unwrap();
        s.close().unwrap();
    }
}

#[test]
fn export_needs_a_request() {
    let _g = serial();
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = audio_song(dir.path(), "Night Drive");
    let parent = dir.path().join("Exports");
    std::fs::create_dir(&parent).unwrap();
    let e = plan(&s, vizdaw_ffi::ExportWhatRow::Mix, &parent, None).unwrap_err();
    assert_eq!(e.to_string(), OPEN_FIRST);
    assert!(names_in(&parent).is_empty());
    s.close().unwrap();
}

fn wait_job(s: &Session, id: u64) -> vizdaw_ffi::JobRow {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(180);
    loop {
        s.idle().unwrap();
        let j = s.job(id).unwrap();
        if j.state != vizdaw_ffi::JobStateRow::Running {
            s.idle().unwrap();
            return j;
        }
        assert!(std::time::Instant::now() < until, "job {id} still running");
        std::thread::yield_now();
    }
}

/// Stems of every default strip, one bar, onto new tracks and into `out`.
fn stems_onto_tracks(s: &Session, out: &Path) -> u64 {
    use vizdaw_ffi::{
        BitDepthRow, BounceRangeRow, BounceRequestRow, BounceSourceRow, ContainerRow,
    };
    let strips = core_io::for_daw::default_strips(&doc(s), SeqId(first_seq(s)))
        .unwrap()
        .into_iter()
        .map(|id| id.0)
        .collect();
    s.bounce(BounceRequestRow {
        seq: first_seq(s),
        source: BounceSourceRow::Stems { strips },
        range: BounceRangeRow::Ticks { start: 0, end: BAR },
        container: ContainerRow::Wav,
        depth: BitDepthRow::Int24,
        rate: 48_000,
        dither: false,
        path: Some(shown(out)),
        add_to_project: true,
        replace: false,
        loudness: None,
    })
    .unwrap()
}

fn lane_names(s: &Session) -> Vec<String> {
    s.lanes(first_seq(s))
        .unwrap()
        .into_iter()
        .map(|l| l.name)
        .collect()
}

fn undo_label(s: &Session) -> Option<String> {
    s.snapshot().unwrap().undo_label
}

#[test]
fn jobs_land_inside_their_request() {
    let _g = serial();
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = audio_song(dir.path(), "Night Drive");
    let out = dir.path().join("out");
    std::fs::create_dir(&out).unwrap();
    let label = s
        .co_producer_begin("bounce the stems".into())
        .unwrap()
        .label;
    s.co_producer_enter(STAMP.into()).unwrap();
    let id = stems_onto_tracks(&s, &out);
    s.co_producer_leave();
    let j = wait_job(&s, id);
    assert_eq!(j.state, vizdaw_ffi::JobStateRow::Done, "{j:?}");
    assert_eq!(
        s.co_producer_end().unwrap().as_deref(),
        Some(label.as_str())
    );
    assert_eq!(undo_label(&s).as_deref(), Some(label.as_str()));
    let names = lane_names(&s);
    assert!(names.len() > 2, "{names:?}");
    for n in &names[2..] {
        assert!(n.ends_with(" (Co-Producer)"), "{names:?}");
    }
    assert!(!names[0].ends_with(" (Co-Producer)"), "{names:?}");
    s.undo().unwrap();
    assert_eq!(lane_names(&s), ["Bass", "Drums"], "one undo removes them");

    // A hand rename between the leave and the landing: "(continued)".
    let label = s.co_producer_begin("mark and bounce".into()).unwrap().label;
    s.co_producer_enter(STAMP.into()).unwrap();
    s.run_chore(
        "marker.add".into(),
        vec![
            int("seq", first_seq(&s) as i64),
            int("tick", 0),
            text("name", "Top"),
        ],
    )
    .unwrap();
    s.debug_hold_jobs(true).unwrap();
    let id = stems_onto_tracks(&s, &out);
    s.co_producer_leave();
    let bass = lane_ids(&s)[0];
    s.edit(
        EditCommand::Lane {
            edit: LaneEdit::Rename {
                seq: first_seq(&s),
                lane: bass,
                name: "Low End".into(),
            },
        },
        None,
    )
    .unwrap();
    s.debug_hold_jobs(false).unwrap();
    let j = wait_job(&s, id);
    assert_eq!(j.state, vizdaw_ffi::JobStateRow::Done, "{j:?}");
    let continued = format!("{label} (continued)");
    assert_eq!(
        s.co_producer_end().unwrap().as_deref(),
        Some(continued.as_str())
    );
    assert_eq!(undo_label(&s).as_deref(), Some(continued.as_str()));
    let names = lane_names(&s);
    assert!(names.len() > 2, "{names:?}");
    assert!(
        names[2..].iter().all(|n| n.ends_with(" (Co-Producer)")),
        "{names:?}"
    );
    s.undo().unwrap();
    assert_eq!(lane_names(&s), ["Low End", "Drums"]);
    s.undo().unwrap();
    assert_eq!(lane_names(&s), ["Bass", "Drums"]);
    assert_eq!(undo_label(&s).as_deref(), Some(label.as_str()));
    s.close().unwrap();
}

#[test]
fn a_job_after_its_request_lands_on_its_own() {
    let _g = serial();
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = audio_song(dir.path(), "Night Drive");
    let out = dir.path().join("out");
    std::fs::create_dir(&out).unwrap();
    s.co_producer_begin("bounce the stems".into()).unwrap();
    s.co_producer_enter(STAMP.into()).unwrap();
    s.debug_hold_jobs(true).unwrap();
    let id = stems_onto_tracks(&s, &out);
    s.co_producer_leave();
    assert_eq!(s.co_producer_end().unwrap(), None, "no step yet");
    // A later request does not take it either.
    s.co_producer_begin("something else".into()).unwrap();
    s.debug_hold_jobs(false).unwrap();
    let j = wait_job(&s, id);
    assert_eq!(j.state, vizdaw_ffi::JobStateRow::Done, "{j:?}");
    assert_eq!(s.co_producer_end().unwrap(), None);
    assert_eq!(undo_label(&s).as_deref(), Some("Bounce"));
    let names = lane_names(&s);
    assert!(names.len() > 2, "{names:?}");
    assert!(
        names.iter().all(|n| !n.ends_with(" (Co-Producer)")),
        "{names:?}"
    );
    s.undo().unwrap();
    assert_eq!(lane_names(&s), ["Bass", "Drums"]);
    s.redo().unwrap();
    assert_eq!(lane_names(&s), names, "no step is lost");
    s.close().unwrap();
}

/// 8a final review: a job the composer started lands as the composer's
/// own step, even while a request is open.
#[test]
fn a_composers_job_during_a_request_stays_the_composers() {
    let _g = serial();
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = audio_song(dir.path(), "Night Drive");
    let out = dir.path().join("out");
    std::fs::create_dir(&out).unwrap();
    let label = s.co_producer_begin("add a marker".into()).unwrap().label;
    s.co_producer_enter(STAMP.into()).unwrap();
    s.run_chore(
        "marker.add".into(),
        vec![
            int("seq", first_seq(&s) as i64),
            int("tick", 0),
            text("name", "Top"),
        ],
    )
    .unwrap();
    s.co_producer_leave();
    let id = stems_onto_tracks(&s, &out);
    let j = wait_job(&s, id);
    assert_eq!(j.state, vizdaw_ffi::JobStateRow::Done, "{j:?}");
    assert_eq!(undo_label(&s).as_deref(), Some("Bounce"));
    let names = lane_names(&s);
    assert!(names.len() > 2, "{names:?}");
    assert!(
        names.iter().all(|n| !n.ends_with(" (Co-Producer)")),
        "{names:?}"
    );
    assert_eq!(
        s.co_producer_end().unwrap(),
        None,
        "the hand step closed it"
    );
    s.undo().unwrap();
    assert_eq!(undo_label(&s).as_deref(), Some(label.as_str()));
    s.close().unwrap();
}

#[test]
fn export_result_json() {
    let v = result_json(&ControlResult::CoProducerExported {
        doc: "d".into(),
        folder: "/x/Night Drive — Mix — 2026-11-16".into(),
        written: vec!["/x/Night Drive — Mix — 2026-11-16/Night Drive.wav".into()],
        summary: None,
    });
    assert_eq!(
        v,
        serde_json::json!({
            "doc": "d",
            "folder": "/x/Night Drive — Mix — 2026-11-16",
            "written": ["/x/Night Drive — Mix — 2026-11-16/Night Drive.wav"],
            "summary": null,
        })
    );
    let v = result_json(&ControlResult::CoProducerExported {
        doc: "d".into(),
        folder: "/x".into(),
        written: vec![],
        summary: Some("3 tracks".into()),
    });
    assert_eq!(v["summary"], "3 tracks");
}

/// What, date, parent and strips.
type HostileExport = (
    vizdaw_ffi::ExportWhatRow,
    String,
    Option<String>,
    Option<Vec<u64>>,
);

#[test]
fn export_plan_refuses_hostile_input() {
    use vizdaw_ffi::ExportWhatRow as W;
    let _g = serial();
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = audio_song(dir.path(), "Night Drive");
    let parent = dir.path().join("Exports");
    std::fs::create_dir(&parent).unwrap();
    s.co_producer_begin("export the song".into()).unwrap();
    let good = shown(&parent);
    let cases: Vec<HostileExport> = vec![
        (W::Stems, DATE.into(), Some(good.clone()), Some(vec![])),
        (W::Stems, DATE.into(), Some(good.clone()), Some(vec![0])),
        (W::Stems, DATE.into(), Some(good.clone()), Some(vec![1, 1])),
        (
            W::Stems,
            DATE.into(),
            Some(good.clone()),
            Some(vec![u64::MAX]),
        ),
        (
            W::Stems,
            DATE.into(),
            Some(good.clone()),
            Some((1..=70_000).collect()),
        ),
        (W::Aaf, DATE.into(), Some(good.clone()), Some(vec![1])),
        (W::Mix, "x".repeat(70_000), Some(good.clone()), None),
        (W::Mix, "2026-11-1\0".into(), Some(good.clone()), None),
        (W::Mix, DATE.into(), Some("relative".into()), None),
        (
            W::Mix,
            DATE.into(),
            Some(format!("/{}", "x".repeat(70_000))),
            None,
        ),
        (W::Mix, DATE.into(), Some(format!("{good}\0")), None),
        (
            W::Mix,
            DATE.into(),
            Some(format!("{good}/../Exports")),
            None,
        ),
        (W::Mix, DATE.into(), Some(format!("{good}/")), None),
        (
            W::Mix,
            DATE.into(),
            Some(dir.path().join("missing").display().to_string()),
            None,
        ),
    ];
    for (what, date, parent_arg, strips) in cases {
        let r = s.co_producer_export_plan(what, date.clone(), parent_arg.clone(), strips.clone());
        assert!(
            matches!(r, Err(VizError::Model { .. })),
            "{what:?} {:?} {:?} {:?}: {r:?}",
            date.chars().take(20).collect::<String>(),
            parent_arg.map(|p| p.chars().take(40).collect::<String>()),
            strips.map(|v| v.len())
        );
    }
    assert!(names_in(&parent).is_empty(), "{:?}", names_in(&parent));
    s.co_producer_end().unwrap();
    s.close().unwrap();
}
