//! The preset commands from their beginning to their end (own presets).

mod support;

use std::sync::Arc;

use core_control::ErrorCode;
use core_control::registry::ArgValue;
use support::mixer_fake;
use vizdaw_app::presets::{self, DELETE, IDS, LOAD, RENAME, SAVE};
use vizdaw_app::{DocumentModel, commands};
use vizdaw_ffi::{PresetFrom, VizError};

fn no(message: &str) -> VizError {
    VizError::Model {
        message: message.into(),
    }
}

fn args(rest: &[(&str, &str)]) -> Vec<(String, ArgValue)> {
    let text = |(n, v): &(&str, &str)| ((*n).to_owned(), ArgValue::Text((*v).to_owned()));
    let mut args = vec![("slot".to_owned(), ArgValue::Int(7))];
    args.extend(rest.iter().map(text));
    args
}

#[test]
fn a_command_begins_and_finishes() {
    let f = Arc::new(mixer_fake());
    let mut d = DocumentModel::new(f.clone()).unwrap();
    for (id, a, title) in [
        (LOAD, args(&[("preset", "Bass")]), "Load Preset"),
        (SAVE, args(&[("name", "Bass")]), "Save Preset"),
        (
            RENAME,
            args(&[("preset", "Bass"), ("name", "Low")]),
            "Rename Preset",
        ),
        (DELETE, args(&[("preset", "Bass")]), "Delete Preset"),
    ] {
        assert!(IDS.contains(&id));
        let work = presets::begin(id, &a, &d).unwrap();
        assert!(
            f.calls()
                .last()
                .unwrap()
                .starts_with(&format!("{id} slot=7"))
        );
        let ran = presets::finish(id, work.run(), &mut d).unwrap();
        assert_eq!(ran.status.as_deref(), Some(title));
        assert_eq!(f.calls().last().unwrap(), "preset_finish slot=7");
    }
}

#[test]
fn a_row_of_the_menu_goes_by_its_mark() {
    let f = Arc::new(mixer_fake());
    let d = DocumentModel::new(f.clone()).unwrap();
    let mark = || "ab".to_owned();
    let _ = presets::load(&d, 7, "Bass", PresetFrom::Yours, Some(mark())).unwrap();
    let _ = presets::save(&d, 7, "Bass", Some(mark())).unwrap();
    let _ = presets::rename(&d, 7, "Bass", "Low", mark()).unwrap();
    let _ = presets::delete(&d, 7, "Bass", mark()).unwrap();
    let calls = f.calls();
    let calls: Vec<&String> = calls.iter().filter(|c| c.starts_with("preset_")).collect();
    assert_eq!(calls.len(), 4);
    for (call, name) in calls.iter().zip(["load", "save", "rename", "delete"]) {
        assert!(call.starts_with(&format!("preset_{name} slot=7")), "{call}");
        assert!(call.contains("ab"), "{call}");
    }
}

#[test]
fn a_refusal_is_the_cores_sentence() {
    let f = Arc::new(mixer_fake());
    let mut d = DocumentModel::new(f.clone()).unwrap();
    let a = args(&[("name", "Bass")]);
    f.set_call_error(SAVE, Some(no("No.")));
    let e = presets::begin(SAVE, &a, &d).unwrap_err();
    assert_eq!((e.code, e.message.as_str()), (ErrorCode::Failed, "No."));
    f.set_call_error(SAVE, None);
    let work = presets::begin(SAVE, &a, &d).unwrap();
    f.set_call_error("preset_finish", Some(no("Taken.")));
    let e = presets::finish(SAVE, work.run(), &mut d).unwrap_err();
    assert_eq!(e.message, "Taken.");
    // In a drag nothing begins.
    let calls = f.calls().len();
    assert!(d.begin_gesture("Move", vec![]));
    let e = presets::begin(SAVE, &a, &d).unwrap_err();
    assert_eq!(e.code, ErrorCode::Unavailable);
    assert!(!f.calls()[calls..].iter().any(|c| c.starts_with(SAVE)));
    assert!(commands::MIXER_COMMANDS.contains(&SAVE));
}
