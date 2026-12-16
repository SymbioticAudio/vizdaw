//! Format version 15: lanes carry an optional `acts_on` and chains may hold
//! a Euclidean effect (MIDI effects on playback, Task 1).

use core_model::ModelError;
use core_model::command::{Command, SequenceCmd, apply};
use core_model::document::Document;
use core_model::file::{VERSION, from_json, to_json};
use serde_json::json;

fn doc() -> Document {
    apply(
        &Document::new(),
        &Command::Sequence(SequenceCmd::New { name: "S".into() }),
    )
    .unwrap()
    .doc
}

#[test]
fn this_build_writes_version_15() {
    assert_eq!(VERSION, 15);
}

#[test]
fn version_16_is_refused_as_newer() {
    let mut v: serde_json::Value = serde_json::from_str(&to_json(&doc()).unwrap()).unwrap();
    v["version"] = json!(16);
    assert_eq!(
        from_json(&v.to_string()),
        Err(ModelError::NewerFormat { found: 16 })
    );
}
