//! Format version 19 (step sequencer plan Task 2): a MIDI region may hold
//! a pattern. A version-18 song opens unchanged.

use core_model::ModelError;
use core_model::command::{Command, EventCmd, PasteEvent, PasteTrack, SequenceCmd, apply};
use core_model::document::{Document, DocumentRepr};
use core_model::event::{EventBody, EventSpec, LoopCount};
use core_model::file::{VERSION, from_json, migrate_v18_to_v19, to_json};
use core_model::history::History;
use core_model::ids::{Counters, EventId, LaneId, SeqId, StepRowId};
use core_model::midi_region::NOT_A_HOME;
use core_model::pattern::{NEW_HIT, Step, StepPattern, StepRow, StepSize};
use core_model::selection::ViewFilter;
use core_model::time::Tick;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::{Duration, Instant};

const BAR: i64 = 61_440;

/// A song with one note, in the region the insert made for it.
fn plain_song() -> Document {
    let new = Command::Sequence(SequenceCmd::New { name: "S".into() });
    let d = apply(&Document::new(), &new).unwrap().doc;
    let insert = Command::Event(EventCmd::Insert {
        seq: SeqId(0),
        lane: LaneId(0),
        events: vec![EventSpec::new(
            Tick(4 * BAR),
            EventBody::note(60, 100, Tick(BAR)),
        )],
    });
    apply(&d, &insert).unwrap().doc
}

/// [`plain_song`] with a two-row pattern in bars 1 and 2. This edits the
/// document's parts, as no command makes a pattern yet.
fn pattern_song() -> (Document, EventId) {
    let mut repr = DocumentRepr::from(plain_song());
    let mut row = |name: &str, note, size, len| StepRow {
        id: repr.counters.alloc_step_row(),
        name: name.into(),
        note,
        dest: None,
        mute: note == 42,
        size,
        hit_len: 50,
        steps: (0..len)
            .map(|i| Step {
                velocity: if i % 2 == 0 { NEW_HIT } else { 0 },
                repeats: i + 1,
            })
            .collect(),
    };
    let rows = vec![
        row("Kick", 36, StepSize::Quarter, 4),
        row("Hat", 42, StepSize::SixteenthT, 7),
    ];
    let pattern = StepPattern {
        phase: Tick(-1_920),
        swing: 62,
        rows,
    };
    let body = EventBody::MidiRegion {
        length: Tick(2 * BAR),
        name: Some("Beat".into()),
        loop_count: LoopCount::Count(2),
        fill_cap: None,
        pattern: Some(Arc::new(pattern)),
    };
    let id = repr.counters.alloc_event();
    let e = EventSpec::new(Tick(0), body).with_id(id);
    repr.sequences[0].lanes[0].takes[0]
        .events
        .insert(e.key(), e);
    (Document::from_parts(repr).unwrap(), id)
}

fn json_of(d: &Document) -> Value {
    serde_json::from_str(&to_json(d).unwrap()).unwrap()
}

/// The events of the song's one take, as the file has them.
fn events(v: &mut Value) -> &mut Vec<Value> {
    let take = &mut v["document"]["sequences"][0]["lanes"][0]["takes"][0];
    take["events"].as_array_mut().unwrap()
}

/// The pattern region of [`pattern_song`] in a file.
fn region(v: &mut Value) -> &mut Value {
    let has = |e: &&mut Value| e["body"].get("pattern").is_some();
    events(v).iter_mut().find(has).unwrap()
}

/// The problems a file is refused with.
fn problems(v: &Value) -> Vec<String> {
    match from_json(&v.to_string()) {
        Err(ModelError::Corrupt { problems }) => problems,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_v18_song_opens_unchanged() {
    assert_eq!(VERSION, 20);
    let d = plain_song();
    let now = to_json(&d).unwrap();
    let old = now.replace("\"version\": 20", "\"version\": 18");
    assert_ne!(old, now);
    let v: Value = serde_json::from_str(&old).unwrap();
    assert_eq!(migrate_v18_to_v19(v.clone()).unwrap(), v);
    let back = from_json(&old).unwrap();
    assert_eq!(back, d);
    // Every other byte is the same.
    assert_eq!(to_json(&back).unwrap(), now);
}

#[test]
fn a_song_without_a_pattern_has_no_new_key() {
    let text = to_json(&plain_song()).unwrap();
    assert!(text.contains("\"midi_region\""), "{text}");
    assert!(!text.contains("pattern"), "{text}");
    assert!(!text.contains("step"), "{text}");
}

#[test]
fn a_pattern_comes_back_equal() {
    let (d, id) = pattern_song();
    let text = to_json(&d).unwrap();
    let back = from_json(&text).unwrap();
    assert_eq!(back, d);
    assert_eq!(to_json(&back).unwrap(), text);
    let pattern = back.event(id).unwrap().0.pattern().unwrap();
    assert_eq!(pattern.rows.len(), 2);
    assert_eq!(pattern.rows[1].size, StepSize::SixteenthT);
    // The next row gets an ID of its own.
    let mut counters: Counters = back.counters().clone();
    assert_eq!(counters.alloc_step_row(), StepRowId(2));
}

#[test]
fn an_older_build_is_told_the_song_is_newer() {
    // A build stops at the header when the version is above its own, so
    // it never sees the unknown field.
    let mut v = json_of(&pattern_song().0);
    assert_eq!(v["version"], json!(20));
    v["version"] = json!(21);
    region(&mut v)["body"]["something_new"] = json!(1);
    let refused = from_json(&v.to_string());
    assert_eq!(refused, Err(ModelError::NewerFormat { found: 21 }));
    assert!(refused.unwrap_err().to_string().contains("newer"));
}

#[test]
fn a_bad_pattern_is_refused_with_its_region_named() {
    let (d, id) = pattern_song();
    let good = json_of(&d);
    assert!(from_json(&good.to_string()).is_ok());
    type Change = fn(&mut Value);
    let bad: [(&str, &str, Change); 9] = [
        ("33 rows", "pattern.rows", |p| {
            let row = p["rows"][0].clone();
            p["rows"] = Value::Array(vec![row; 33]);
        }),
        ("no rows", "pattern.rows", |p| p["rows"] = json!([])),
        ("65 steps", "pattern.steps", |p| {
            let step = p["rows"][0]["steps"][0].clone();
            p["rows"][0]["steps"] = Value::Array(vec![step; 65]);
        }),
        ("9 repeats", "pattern.repeats", |p| {
            p["rows"][1]["steps"][0]["repeats"] = json!(9)
        }),
        ("swing", "pattern.swing", |p| p["swing"] = json!(76)),
        ("destination", "dest7", |p| p["rows"][1]["dest"] = json!(7)),
        ("two rows with one ID", "steprow0", |p| {
            p["rows"][1]["id"] = json!(0)
        }),
        ("a row ID to come", "steprow2", |p| {
            p["rows"][1]["id"] = json!(2)
        }),
        ("the last row ID", "steprow18446744073709551615", |p| {
            p["rows"][1]["id"] = json!(u64::MAX)
        }),
    ];
    for (what, says, change) in bad {
        let mut v = good.clone();
        change(&mut region(&mut v)["body"]["pattern"]);
        let p = problems(&v);
        assert!(
            p.iter()
                .any(|p| p.contains(&id.to_string()) && p.contains(says)),
            "{what}: {p:?}"
        );
    }
    // Rows without the counter that made them.
    let mut v = good.clone();
    let counters = v["document"]["counters"].as_object_mut().unwrap();
    assert_eq!(counters.remove("step_row"), Some(json!(2)));
    assert!(problems(&v).iter().any(|p| p.contains("steprow0")));
}

#[test]
fn a_note_owned_by_a_pattern_is_refused() {
    let (d, id) = pattern_song();
    let mut v = json_of(&d);
    let is_note = |e: &&mut Value| e["body"]["type"] == "note";
    let note = events(&mut v).iter_mut().find(is_note).unwrap();
    note["region"] = json!(id.0);
    let p = problems(&v);
    assert!(p.iter().any(|p| p.contains(NOT_A_HOME)), "{p:?}");
}

#[test]
fn a_hostile_pattern_is_refused_soon() {
    let good = json_of(&pattern_song().0);
    let started = Instant::now();
    for phase in [i64::MIN, 0, i64::MAX] {
        for length in [1i64 << 40, i64::MAX] {
            let mut v = good.clone();
            let r = region(&mut v);
            r["body"]["length"] = json!(length);
            let p = &mut r["body"]["pattern"];
            p["phase"] = json!(phase);
            for (i, step) in p["rows"][0]["steps"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .enumerate()
            {
                step["velocity"] = json!(u16::from(i == 0));
            }
            problems(&v);
        }
    }
    // A far phase alone is no harm: the pattern goes round.
    let mut v = good;
    region(&mut v)["body"]["pattern"]["phase"] = json!(i64::MIN);
    assert!(from_json(&v.to_string()).is_ok());
    assert!(started.elapsed() < Duration::from_secs(300));
}

/// A bar of one row with the ID `row`.
fn beat(row: u64) -> EventSpec {
    let row = StepRow {
        id: StepRowId(row),
        name: "Kick".into(),
        note: 36,
        dest: None,
        mute: false,
        size: StepSize::Quarter,
        hit_len: 50,
        steps: vec![Step {
            velocity: NEW_HIT,
            repeats: 1,
        }],
    };
    let mut body = EventBody::midi_region(Tick(BAR));
    if let EventBody::MidiRegion { pattern, .. } = &mut body {
        *pattern = Some(Arc::new(StepPattern {
            phase: Tick(0),
            swing: 50,
            rows: vec![row],
        }));
    }
    EventSpec::new(Tick(0), body)
}

fn insert(spec: EventSpec) -> Command {
    Command::Event(EventCmd::Insert {
        seq: SeqId(0),
        lane: LaneId(0),
        events: vec![spec],
    })
}

fn paste(spec: EventSpec) -> Command {
    let event = PasteEvent {
        key: 0,
        owner: None,
        spec,
    };
    Command::Event(EventCmd::Paste {
        seq: SeqId(0),
        tracks: vec![PasteTrack {
            lane: LaneId(0),
            events: vec![event],
        }],
    })
}

/// Makes the empty region of [`with_empty_region`] a pattern.
fn replace(spec: EventSpec) -> Command {
    Command::Event(EventCmd::Replace {
        event: EventId(0),
        spec,
    })
}

fn with_empty_region() -> Document {
    let new = Command::Sequence(SequenceCmd::New { name: "S".into() });
    let d = apply(&Document::new(), &new).unwrap().doc;
    let empty = EventSpec::new(Tick(0), EventBody::midi_region(Tick(BAR)));
    let d = apply(&d, &insert(empty)).unwrap().doc;
    assert!(d.event(EventId(0)).is_ok());
    d
}

#[test]
fn a_stored_pattern_saves_and_opens() {
    for store in [insert, paste, replace] {
        let d = apply(&with_empty_region(), &store(beat(7))).unwrap().doc;
        assert_eq!(from_json(&to_json(&d).unwrap()).unwrap(), d);
        // The next row made gets an ID of its own, and a lower ID later
        // does not take the counter back.
        assert_eq!(d.counters().step_row, 8);
        let d = apply(&d, &insert(beat(2))).unwrap().doc;
        assert_eq!(d.counters().step_row, 8);
        // No ID could follow the last one.
        let r = apply(&with_empty_region(), &store(beat(u64::MAX)));
        assert!(r.unwrap_err().to_string().contains("step_row.id"));
    }
}

#[test]
fn a_pattern_pasted_after_undoing_it_saves_and_opens() {
    let mut h = History::new(with_empty_region());
    h.execute(&insert(beat(0)), &ViewFilter::default()).unwrap();
    let has = |d: &Document| {
        let mut all = d.all_events().map(|(_, e)| e.clone());
        all.find(|e| e.pattern().is_some())
    };
    let copied = has(h.doc()).unwrap().spec();
    h.undo().unwrap();
    assert!(has(h.doc()).is_none());
    assert_eq!(h.doc().counters().step_row, 0);
    h.execute(&paste(copied), &ViewFilter::default()).unwrap();
    assert!(has(h.doc()).is_some());
    assert_eq!(&from_json(&to_json(h.doc()).unwrap()).unwrap(), h.doc());
}
