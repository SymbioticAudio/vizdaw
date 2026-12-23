//! `automation.write` (slice 10l Task 3; Swift `CreativeCommandsTests`):
//! one session call with the arguments as given, its snapshot applied,
//! answering its title.

use std::sync::Arc;

use core_control::registry::ArgValue;
use core_control::{ControlError, ErrorCode};
use vizdaw_app::DocumentModel;
use vizdaw_app::commands::Ran;
use vizdaw_app::creative::{self, IDS, TITLE};
use vizdaw_app::editor::GESTURE_OPEN;
use vizdaw_app::testing::{FakeSession, demo_fake};
use vizdaw_ffi::VizError;
use vizdaw_ffi::control::{ControlArg, ControlValue};

const ID: &str = "automation.write";

type Args = Vec<(String, ArgValue)>;

fn demo() -> (Arc<FakeSession>, DocumentModel) {
    let f = Arc::new(demo_fake());
    let m = DocumentModel::new(f.clone()).unwrap();
    (f, m)
}

fn given() -> Args {
    vec![
        ("seq".into(), ArgValue::Int(1)),
        ("target".into(), ArgValue::Text("fader:1".into())),
        ("start".into(), ArgValue::Int(0)),
        ("end".into(), ArgValue::Int(61_440)),
        ("points".into(), ArgValue::Text("0:0 61440:-144".into())),
    ]
}

fn as_control(args: &Args) -> Vec<ControlArg> {
    args.iter()
        .map(|(name, v)| ControlArg {
            name: name.clone(),
            value: match v {
                ArgValue::Text(value) => ControlValue::Text {
                    value: value.clone(),
                },
                ArgValue::Flag(value) => ControlValue::Flag { value: *value },
                ArgValue::Int(value) => ControlValue::Int { value: *value },
            },
        })
        .collect()
}

fn failure(r: Result<Ran, ControlError>) -> ControlError {
    r.expect_err("a refusal")
}

#[test]
fn creative_edits_run_through_one_call() {
    assert_eq!(IDS, [ID, "automation.set_shape", "automation.thin"]);
    assert_eq!(TITLE, "Write Automation");
    assert!(core_control::registry::find(ID).is_some());
    let (f, mut m) = demo();
    let before = m.snapshot().version;
    let ran = creative::run(ID, &given(), &mut m).unwrap();
    assert_eq!(ran.status.as_deref(), Some("Write Automation"));
    let runs = f.creatives_run();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].0, ID);
    assert_eq!(runs[0].1, as_control(&given()));
    assert!(m.snapshot().version > before, "the snapshot is applied");
    assert_eq!(
        f.calls().last().map(String::as_str),
        Some("run_creative(automation.write)")
    );
}

#[test]
fn a_refused_creative_edit_is_failed_or_busy() {
    let (f, mut m) = demo();
    f.set_co_producer_error(
        "run_creative",
        VizError::Model {
            message: "This song has no fader:9.".into(),
        },
    );
    let e = failure(creative::run(ID, &given(), &mut m));
    assert_eq!(e.code, ErrorCode::Failed);
    assert_eq!(e.message, "This song has no fader:9.");
    f.set_co_producer_error(
        "run_creative",
        VizError::Busy {
            message: "Finish the edit first.".into(),
        },
    );
    let e = failure(creative::run(ID, &given(), &mut m));
    assert_eq!(e.code, ErrorCode::Busy);
    assert_eq!(e.message, "Finish the edit first.");
}

#[test]
fn a_gesture_stops_the_creative_edit() {
    let (f, mut m) = demo();
    assert!(m.begin_gesture("drag", vec![(3, 10)]));
    let e = failure(creative::run(ID, &given(), &mut m));
    assert_eq!(e.code, ErrorCode::Unavailable);
    assert_eq!(e.message, GESTURE_OPEN);
    assert!(f.creatives_run().is_empty());
}

#[test]
fn hostile_arguments_go_to_the_core_as_given() {
    let (f, mut m) = demo();
    let hostile: Args = vec![
        ("seq".into(), ArgValue::Text("one".into())),
        ("target".into(), ArgValue::Text("x".repeat(70_000))),
        ("points".into(), ArgValue::Text("0:\0".into())),
        ("extra".into(), ArgValue::Flag(true)),
    ];
    f.set_co_producer_error(
        "run_creative",
        VizError::Model {
            message: "seq is a sequence ID.".into(),
        },
    );
    let e = failure(creative::run(ID, &hostile, &mut m));
    assert_eq!(e.code, ErrorCode::Failed);
    let runs = f.creatives_run();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].1, as_control(&hostile));
    let e = failure(creative::run("midi.add_notes", &[], &mut m));
    assert_eq!(e.code, ErrorCode::UnknownId);
    assert_eq!(f.creatives_run().len(), 1);
}
