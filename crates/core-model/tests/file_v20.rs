//! Format version 20 (hide and lock Task 3): a track may be hidden and
//! locked. A version-19 song opens unchanged.

use core_model::ModelError;
use core_model::command::{Command, EventCmd, LaneCmd, SequenceCmd, apply};
use core_model::document::Document;
use core_model::event::{EventBody, EventSpec, LoopCount};
use core_model::file::{VERSION, from_json, migrate_v19_to_v20, to_json};
use core_model::ids::{LaneId, SeqId, StepRowId};
use core_model::pattern::{NEW_HIT, Step, StepPattern, StepRow, StepSize};
use core_model::time::Tick;
use serde_json::{Value, json};
use std::sync::Arc;

const S0: SeqId = SeqId(0);

/// A song with two tracks.
fn plain_song() -> Document {
    let new = Command::Sequence(SequenceCmd::New { name: "S".into() });
    let d = apply(&Document::new(), &new).unwrap().doc;
    let add = LaneCmd::Add {
        seq: S0,
        name: "B".into(),
        index: None,
    };
    apply(&d, &Command::Lane(add)).unwrap().doc
}

/// [`plain_song`] with its first track hidden and its second locked.
fn flagged_song() -> Document {
    let hide = LaneCmd::SetHidden {
        seq: S0,
        lanes: vec![LaneId(0)],
        hidden: true,
    };
    let lock = LaneCmd::SetLocked {
        seq: S0,
        lanes: vec![LaneId(1)],
        locked: true,
    };
    let d = apply(&plain_song(), &Command::Lane(hide)).unwrap().doc;
    apply(&d, &Command::Lane(lock)).unwrap().doc
}

fn json_of(d: &Document) -> Value {
    serde_json::from_str(&to_json(d).unwrap()).unwrap()
}

#[test]
fn this_build_writes_version_20() {
    assert_eq!(VERSION, 20);
    assert_eq!(json_of(&plain_song())["version"], json!(20));
}

#[test]
fn a_song_without_flags_saves_with_only_the_version_changed() {
    let d = plain_song();
    let now = to_json(&d).unwrap();
    assert!(!now.contains("hidden"), "{now}");
    assert!(!now.contains("\"locked\""), "{now}");
    let old = now.replace("\"version\": 20", "\"version\": 19");
    assert_ne!(old, now);
    let v: Value = serde_json::from_str(&old).unwrap();
    assert_eq!(migrate_v19_to_v20(v.clone()).unwrap(), v);
    let back = from_json(&old).unwrap();
    assert_eq!(back, d);
    // Every other byte is the same.
    assert_eq!(to_json(&back).unwrap(), now);
}

#[test]
fn hidden_and_locked_round_trip() {
    let d = flagged_song();
    let v = json_of(&d);
    let lanes = &v["document"]["sequences"][0]["lanes"];
    assert_eq!(lanes[0]["hidden"], json!(true));
    assert_eq!(lanes[0].get("locked"), None);
    assert_eq!(lanes[1].get("hidden"), None);
    assert_eq!(lanes[1]["locked"], json!(true));
    let text = to_json(&d).unwrap();
    let back = from_json(&text).unwrap();
    assert_eq!(back, d);
    assert_eq!(to_json(&back).unwrap(), text);
}

#[test]
fn an_older_build_says_newer_format() {
    // A build stops at the header when the version is above its own, so
    // it never sees the unknown field.
    let mut v = json_of(&flagged_song());
    v["version"] = json!(21);
    v["document"]["sequences"][0]["lanes"][0]["something_new"] = json!(1);
    let refused = from_json(&v.to_string());
    assert_eq!(refused, Err(ModelError::NewerFormat { found: 21 }));
    assert!(refused.unwrap_err().to_string().contains("newer"));
}

#[test]
fn a_hidden_or_locked_track_loads_unarmed() {
    // Only another program or a hand edit writes such a song.
    let add = LaneCmd::Add {
        seq: S0,
        name: "C".into(),
        index: None,
    };
    let d = apply(&flagged_song(), &Command::Lane(add)).unwrap().doc;
    let mut v = json_of(&d);
    for lane in 0..3 {
        v["document"]["sequences"][0]["lanes"][lane]["arm"] = json!(true);
    }
    let back = from_json(&v.to_string()).unwrap();
    let lanes = &back.sequence(S0).unwrap().lanes;
    let flags: Vec<_> = lanes.iter().map(|l| (l.hidden, l.locked, l.arm)).collect();
    assert_eq!(
        flags,
        [
            (true, false, false),
            (false, true, false),
            (false, false, true)
        ]
    );
}

/// The flags came with version 20 and patterns with 19: a version-19 song
/// with a pattern opens, and one song holds both.
#[test]
fn a_pattern_beside_the_flags() {
    let with_pattern = |d: &Document| {
        let row = StepRow {
            id: StepRowId(1),
            name: "Kick".into(),
            note: 36,
            dest: None,
            mute: false,
            size: StepSize::Quarter,
            hit_len: 50,
            steps: vec![
                Step {
                    velocity: NEW_HIT,
                    repeats: 2,
                };
                4
            ],
        };
        let body = EventBody::MidiRegion {
            length: Tick(61_440),
            name: Some("Beat".into()),
            loop_count: LoopCount::Count(2),
            fill_cap: None,
            pattern: Some(Arc::new(StepPattern {
                phase: Tick(0),
                swing: 50,
                rows: vec![row],
            })),
        };
        let insert = EventCmd::Insert {
            seq: S0,
            lane: LaneId(0),
            events: vec![EventSpec::new(Tick(0), body)],
        };
        apply(d, &Command::Event(insert)).unwrap().doc
    };
    let patterns = |d: &Document| {
        let take = d.lane(S0, LaneId(0)).unwrap().active().unwrap();
        take.events.values().filter_map(|e| e.pattern()).count()
    };

    let plain = with_pattern(&plain_song());
    let old = to_json(&plain)
        .unwrap()
        .replace("\"version\": 20", "\"version\": 19");
    assert!(old.contains("\"version\": 19"));
    let back = from_json(&old).unwrap();
    assert_eq!(back, plain);
    assert_eq!(patterns(&back), 1);

    let flag = |d: &Document, cmd| apply(d, &Command::Lane(cmd)).unwrap().doc;
    let (seq, lanes) = (S0, vec![LaneId(0)]);
    let hide = LaneCmd::SetHidden {
        seq,
        lanes: lanes.clone(),
        hidden: true,
    };
    let lock = LaneCmd::SetLocked {
        seq,
        lanes,
        locked: true,
    };
    let both = flag(&flag(&plain, hide), lock);
    let text = to_json(&both).unwrap();
    let back = from_json(&text).unwrap();
    assert_eq!(back, both);
    assert_eq!(to_json(&back).unwrap(), text);
    let lane = back.lane(S0, LaneId(0)).unwrap();
    assert!(lane.hidden && lane.locked);
    assert_eq!(patterns(&back), 1);
}
