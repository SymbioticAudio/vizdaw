//! Format version 14: tempo points and automation events carry a segment
//! shape (automation curves slice, Task 2).

use core_model::ModelError;
use core_model::automation::AutomationTarget;
use core_model::command::{Command, EventCmd, SequenceCmd, apply};
use core_model::document::Document;
use core_model::event::{EventBody, EventSpec};
use core_model::file::{VERSION, from_json, to_json};
use core_model::ids::{LaneId, SeqId};
use core_model::shape::SegmentShape;
use core_model::tempo::{Bpm, TempoMap, TempoPoint};
use core_model::time::Tick;
use serde_json::{Value, json};

fn doc_with(shape: Option<SegmentShape>) -> Document {
    let d = apply(
        &Document::new(),
        &Command::Sequence(SequenceCmd::New { name: "S".into() }),
    )
    .unwrap()
    .doc;
    let d = apply(
        &d,
        &Command::Sequence(SequenceCmd::SetTempo {
            seq: SeqId(0),
            tempo: TempoMap::new(vec![
                TempoPoint::straight(Tick(0), Bpm::whole(120)),
                TempoPoint::hold(Tick(15360), Bpm::whole(140)),
            ])
            .unwrap(),
        }),
    )
    .unwrap()
    .doc;
    let Some(shape) = shape else { return d };
    let target = AutomationTarget::StripFader(d.mixer().master());
    apply(
        &d,
        &Command::Event(EventCmd::Insert {
            seq: SeqId(0),
            lane: LaneId(0),
            events: vec![EventSpec::new(
                Tick(0),
                EventBody::automation_shaped(target, 0.5, shape),
            )],
        }),
    )
    .unwrap()
    .doc
}

fn json_of(d: &Document) -> Value {
    serde_json::from_str(&to_json(d).unwrap()).unwrap()
}

fn tempo_points(v: &Value) -> &Vec<Value> {
    v["document"]["sequences"][0]["tempo"]["points"]
        .as_array()
        .unwrap()
}

fn automation_event(v: &mut Value) -> &mut Value {
    let is_auto = |ev: &Value| ev["body"]["type"] == "automation";
    let mut found = None;
    let lanes = v["document"]["sequences"][0]["lanes"].as_array().unwrap();
    for (l, lane) in lanes.iter().enumerate() {
        for (t, take) in lane["takes"].as_array().unwrap().iter().enumerate() {
            for (e, ev) in take["events"].as_array().unwrap().iter().enumerate() {
                if is_auto(ev) {
                    found = Some((l, t, e));
                }
            }
        }
    }
    let (l, t, e) = found.unwrap_or_else(|| panic!("no automation event in {v}"));
    &mut v["document"]["sequences"][0]["lanes"][l]["takes"][t]["events"][e]
}

fn body_of(ev: &mut Value) -> &mut Value {
    &mut ev["body"]
}

#[test]
fn v13_tempo_ramp_becomes_shape() {
    let mut v = json_of(&doc_with(None));
    assert_eq!(v["version"], VERSION);
    v["version"] = json!(13);
    let pts = v["document"]["sequences"][0]["tempo"]["points"]
        .as_array_mut()
        .unwrap();
    for (p, ramp) in pts.iter_mut().zip([true, false]) {
        let o = p.as_object_mut().unwrap();
        o.remove("shape");
        o.insert("ramp".into(), json!(ramp));
    }
    let doc = from_json(&v.to_string()).unwrap();
    let shapes: Vec<_> = doc
        .sequence(SeqId(0))
        .unwrap()
        .tempo
        .points()
        .iter()
        .map(|p| p.shape)
        .collect();
    assert_eq!(shapes, vec![SegmentShape::Straight, SegmentShape::Hold]);
    let saved = json_of(&doc);
    assert_eq!(tempo_points(&saved)[0]["shape"], "straight");
    assert_eq!(tempo_points(&saved)[1]["shape"], "hold");
    assert!(tempo_points(&saved)[0].get("ramp").is_none());
}

#[test]
fn v13_automation_events_open_straight() {
    let mut v = json_of(&doc_with(Some(SegmentShape::Straight)));
    v["version"] = json!(13);
    for p in v["document"]["sequences"][0]["tempo"]["points"]
        .as_array_mut()
        .unwrap()
    {
        let o = p.as_object_mut().unwrap();
        o.remove("shape");
        o.insert("ramp".into(), json!(false));
    }
    assert!(body_of(automation_event(&mut v)).get("shape").is_none());
    let doc = from_json(&v.to_string()).unwrap();
    let found = doc
        .sequence(SeqId(0))
        .unwrap()
        .lanes
        .iter()
        .flat_map(|l| l.takes.iter())
        .flat_map(|t| t.events.values())
        .find_map(|e| match &e.body {
            EventBody::Automation { shape, .. } => Some(*shape),
            _ => None,
        });
    assert_eq!(found, Some(SegmentShape::Straight));
}

#[test]
fn straight_automation_is_saved_without_a_shape_field() {
    let mut v = json_of(&doc_with(Some(SegmentShape::Straight)));
    assert!(body_of(automation_event(&mut v)).get("shape").is_none());

    let eased = doc_with(Some(SegmentShape::EaseIn { bend: 500 }));
    let mut v = json_of(&eased);
    assert_eq!(
        body_of(automation_event(&mut v))["shape"],
        json!({"ease_in": {"bend": 500}})
    );
    assert_eq!(from_json(&v.to_string()).unwrap(), eased);
}

#[test]
fn version_15_is_refused_as_newer() {
    let mut v = json_of(&doc_with(None));
    v["version"] = json!(15);
    assert_eq!(
        from_json(&v.to_string()),
        Err(ModelError::NewerFormat { found: 15 })
    );
}

#[test]
fn bend_zero_in_file_is_refused() {
    let mut v = json_of(&doc_with(Some(SegmentShape::Straight)));
    body_of(automation_event(&mut v))
        .as_object_mut()
        .unwrap()
        .insert("shape".into(), json!({"ease_in": {"bend": 0}}));
    let Err(ModelError::Corrupt { problems }) = from_json(&v.to_string()) else {
        panic!("a bend of 0 must be refused");
    };
    assert!(
        problems.iter().any(|p| p.contains("shape.bend")),
        "{problems:?}"
    );
}
