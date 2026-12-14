//! Curve shapes of automation and tempo points: the Set Curve Shape
//! command, Strip Chart lines that write shaped points, and writes that
//! carry a shape.

use core_model::automation::AutomationTarget;
use core_model::command::{AutomationWrite, Command, EventCmd, SequenceCmd, apply};
use core_model::document::Document;
use core_model::event::{EventBody, EventSpec};
use core_model::history::History;
use core_model::ids::{EventId, LaneId, SeqId, StripId};
use core_model::modify::{Curve, Modify, ValueTarget};
use core_model::rule::{Rule, SelectMode};
use core_model::selection::{Selection, ViewFilter};
use core_model::shape::SegmentShape;
use core_model::strip::{Line, LineChange, LineOp, LineShape, LineTarget, Series};
use core_model::tempo::{Bpm, TempoMap, TempoPoint};
use core_model::time::{PPQ, Tick};

const Q: i64 = PPQ;
const S: SeqId = SeqId(0);
const L0: LaneId = LaneId(0);
const FADER: AutomationTarget = AutomationTarget::StripFader(StripId(1));
const MUTE: AutomationTarget = AutomationTarget::StripMute(StripId(1));
const EASE_IN: SegmentShape = SegmentShape::EaseIn { bend: 500 };

fn empty() -> Document {
    apply(
        &Document::new(),
        &Command::Sequence(SequenceCmd::New { name: "S".into() }),
    )
    .unwrap()
    .doc
}

fn with_events(d: &Document, specs: Vec<EventSpec>) -> Document {
    apply(
        d,
        &Command::Event(EventCmd::Insert {
            seq: S,
            lane: L0,
            events: specs,
        }),
    )
    .unwrap()
    .doc
}

fn point(t: i64, target: AutomationTarget, v: f64, shape: SegmentShape) -> EventSpec {
    EventSpec::new(Tick(t), EventBody::automation_shaped(target, v, shape))
}

/// The automation events of `target` in lane 0, by tick: tick, value, shape.
fn points(d: &Document, target: AutomationTarget) -> Vec<(i64, f64, SegmentShape)> {
    d.lane(S, L0)
        .unwrap()
        .active()
        .unwrap()
        .events
        .values()
        .filter_map(|e| match e.body {
            EventBody::Automation {
                target: t,
                value,
                shape,
            } if t == target => Some((e.tick.0, value, shape)),
            _ => None,
        })
        .collect()
}

fn ids_of(d: &Document) -> Vec<EventId> {
    d.lane(S, L0)
        .unwrap()
        .active()
        .unwrap()
        .events
        .values()
        .map(|e| e.id)
        .collect()
}

fn line(from: i64, to: i64, start: i64, end: i64, shape: LineShape) -> Line {
    Line {
        from: Tick(from),
        to: Tick(to),
        start,
        end,
        step: Tick(Q / 4),
        shape,
    }
}

fn run(h: &mut History, change: LineChange) -> core_model::Result<()> {
    h.set_selection(Selection {
        time_range: None,
        lanes: [(S, L0)].into_iter().collect(),
        events: Default::default(),
    });
    let (from, to) = (change.line.from, change.line.to);
    h.execute(
        &Command::SelectAndModify {
            rule: Some(Rule::TimeRange {
                start: from,
                end: to + Tick(1),
            }),
            mode: SelectMode::Select,
            modify: Some(Modify::Line(change)),
            to_copy: false,
        },
        &ViewFilter::default(),
    )
    .map(|_| ())
}

fn draw(target: Series, l: Line) -> LineChange {
    LineChange {
        target: LineTarget::Series(target),
        op: LineOp::Draw,
        line: l,
    }
}

#[test]
fn set_shape_and_undo() {
    let d = with_events(
        &empty(),
        vec![
            point(0, FADER, 0.0, SegmentShape::Straight),
            point(Q, FADER, 1.0, SegmentShape::Straight),
        ],
    );
    let first = ids_of(&d)[0];
    let mut h = History::new(d);
    h.execute(
        &Command::Event(EventCmd::SetShape {
            events: vec![first],
            shape: EASE_IN,
        }),
        &ViewFilter::default(),
    )
    .unwrap();
    assert_eq!(h.undo_label(), Some("Set Curve Shape"));
    assert_eq!(points(h.doc(), FADER)[0].2, EASE_IN);
    h.undo().unwrap();
    assert_eq!(points(h.doc(), FADER)[0].2, SegmentShape::Straight);
    h.redo().unwrap();
    assert_eq!(points(h.doc(), FADER)[0].2, EASE_IN);
}

#[test]
fn set_shape_refuses_mute() {
    let d = with_events(&empty(), vec![point(0, MUTE, 1.0, SegmentShape::Straight)]);
    let id = ids_of(&d)[0];
    let err = apply(
        &d,
        &Command::Event(EventCmd::SetShape {
            events: vec![id],
            shape: EASE_IN,
        }),
    )
    .unwrap_err();
    assert!(
        err.to_string().contains("this value can't be curved"),
        "{err}"
    );
    // A note is refused too.
    let d = with_events(
        &empty(),
        vec![EventSpec::new(Tick(0), EventBody::note(60, 100, Tick(Q)))],
    );
    let id = ids_of(&d)[0];
    assert!(
        apply(
            &d,
            &Command::Event(EventCmd::SetShape {
                events: vec![id],
                shape: EASE_IN,
            }),
        )
        .is_err()
    );
}

#[test]
fn set_shape_checks_the_bend() {
    let d = with_events(&empty(), vec![point(0, FADER, 0.0, SegmentShape::Straight)]);
    let id = ids_of(&d)[0];
    assert!(
        apply(
            &d,
            &Command::Event(EventCmd::SetShape {
                events: vec![id],
                shape: SegmentShape::EaseIn { bend: 0 },
            }),
        )
        .is_err()
    );
}

#[test]
fn draw_curved_line_writes_two_shaped_points() {
    let mut h = History::new(empty());
    let l = line(
        0,
        4 * Q,
        0,
        i64::from(u32::MAX),
        LineShape::Curved {
            curve: Curve::EaseOut,
        },
    );
    run(&mut h, draw(Series::Automation(FADER), l)).unwrap();
    assert_eq!(
        points(h.doc(), FADER),
        vec![
            (0, 0.0, SegmentShape::EaseOut { bend: 500 }),
            (4 * Q, 1.0, SegmentShape::Straight)
        ]
    );
}

#[test]
fn draw_straight_line_writes_two_points() {
    let mut h = History::new(empty());
    let l = line(0, 4 * Q, 0, i64::from(u32::MAX), LineShape::Straight);
    run(&mut h, draw(Series::Automation(FADER), l)).unwrap();
    assert_eq!(
        points(h.doc(), FADER),
        vec![
            (0, 0.0, SegmentShape::Straight),
            (4 * Q, 1.0, SegmentShape::Straight)
        ]
    );
}

#[test]
fn draw_on_mute_still_samples() {
    let mut h = History::new(empty());
    let l = line(
        0,
        4 * Q,
        0,
        i64::from(u32::MAX),
        LineShape::Curved {
            curve: Curve::EaseOut,
        },
    );
    run(&mut h, draw(Series::Automation(MUTE), l)).unwrap();
    let got = points(h.doc(), MUTE);
    assert!(got.len() > 2, "{got:?}");
    assert!(got.iter().all(|p| p.2 == SegmentShape::Straight));
}

#[test]
fn draw_curved_tempo_writes_shaped_point() {
    let bar = 4 * Q;
    let mut h = History::new(empty());
    let l = line(
        bar,
        2 * bar,
        120_000,
        140_000,
        LineShape::Curved {
            curve: Curve::SCurve,
        },
    );
    run(
        &mut h,
        LineChange {
            target: LineTarget::Tempo,
            op: LineOp::Draw,
            line: l,
        },
    )
    .unwrap();
    let got: Vec<TempoPoint> = h
        .doc()
        .sequence(S)
        .unwrap()
        .tempo
        .points()
        .iter()
        .copied()
        .collect();
    assert_eq!(
        got,
        vec![
            TempoPoint::hold(Tick(0), Bpm(120_000)),
            TempoPoint {
                tick: Tick(bar),
                bpm: Bpm(120_000),
                shape: SegmentShape::SCurve { bend: 500 }
            },
            TempoPoint::hold(Tick(2 * bar), Bpm(140_000)),
        ]
    );
    let _ = TempoMap::default();
}

#[test]
fn thicken_samples_curve() {
    let d = with_events(
        &empty(),
        vec![
            point(0, FADER, 0.0, EASE_IN),
            point(4 * Q, FADER, 1.0, SegmentShape::Straight),
        ],
    );
    let mut h = History::new(d);
    let l = Line {
        step: Tick(Q),
        ..line(0, 4 * Q, 0, 0, LineShape::Straight)
    };
    run(
        &mut h,
        LineChange {
            target: LineTarget::Series(Series::Automation(FADER)),
            op: LineOp::Thicken,
            line: l,
        },
    )
    .unwrap();
    let got = points(h.doc(), FADER);
    assert_eq!(got.len(), 5, "{got:?}");
    let want = [0.0, 1.0 / 16.0, 0.25, 9.0 / 16.0, 1.0];
    for (g, w) in got.iter().zip(want) {
        assert!((g.1 - w).abs() < 1e-9, "{got:?}");
        assert_eq!(g.2, SegmentShape::Straight, "{got:?}");
    }
}

#[test]
fn scale_keeps_shape() {
    let d = with_events(&empty(), vec![point(0, FADER, 0.8, EASE_IN)]);
    let mut h = History::new(d);
    let l = line(0, Q, 50, 50, LineShape::Flat);
    run(
        &mut h,
        LineChange {
            target: LineTarget::Series(Series::Automation(FADER)),
            op: LineOp::Scale,
            line: l,
        },
    )
    .unwrap();
    let got = points(h.doc(), FADER);
    assert!((got[0].1 - 0.4).abs() < 1e-6, "{got:?}");
    assert_eq!(got[0].2, EASE_IN);
    let _ = ValueTarget::Value;
}

#[test]
fn automation_write_shape() {
    let d = empty();
    let master = AutomationTarget::StripFader(d.mixer().master());
    let curve = SegmentShape::SCurve { bend: 500 };
    let w = |shape| {
        Command::WriteAutomation(AutomationWrite {
            seq: S,
            target: master,
            start: Tick(0),
            end: Tick(4 * Q),
            points: vec![(Tick(0), 0.1), (Tick(Q), 0.5), (Tick(2 * Q), 0.9)],
            shape,
            end_shape: core_model::shape::SegmentShape::Straight,
            lane_name: "Automation".into(),
        })
    };
    let out = apply(&d, &w(curve)).unwrap().doc;
    let got: Vec<SegmentShape> = out
        .lane(S, out.sequence(S).unwrap().lanes.back().unwrap().id)
        .unwrap()
        .active()
        .unwrap()
        .events
        .values()
        .map(|e| match e.body {
            EventBody::Automation { shape, .. } => shape,
            _ => panic!(),
        })
        .collect();
    assert_eq!(got, vec![curve, curve, SegmentShape::Straight]);
}

#[test]
fn thicken_samples_curve_in_time_under_a_tempo_ramp() {
    // Review I5: under a 60 -> 120 ramp the thickened points follow the
    // curve as it plays (x in time), not the tick fraction.
    let ramp = TempoMap::new(vec![
        TempoPoint::straight(Tick(0), Bpm::whole(60)),
        TempoPoint::hold(Tick(4 * Q), Bpm::whole(120)),
    ])
    .unwrap();
    let d = apply(
        &empty(),
        &Command::Sequence(SequenceCmd::SetTempo {
            seq: S,
            tempo: ramp.clone(),
        }),
    )
    .unwrap()
    .doc;
    let d = with_events(
        &d,
        vec![
            point(0, FADER, 0.0, EASE_IN),
            point(4 * Q, FADER, 1.0, SegmentShape::Straight),
        ],
    );
    let mut h = History::new(d);
    let l = Line {
        step: Tick(Q),
        ..line(0, 4 * Q, 0, 0, LineShape::Straight)
    };
    run(
        &mut h,
        LineChange {
            target: LineTarget::Series(Series::Automation(FADER)),
            op: LineOp::Thicken,
            line: l,
        },
    )
    .unwrap();
    let got = points(h.doc(), FADER);
    assert_eq!(got.len(), 5, "{got:?}");
    let span = ramp.tick_to_seconds(Tick(4 * Q));
    for g in &got {
        let x = ramp.tick_to_seconds(Tick(g.0)) / span;
        assert!((g.1 - x * x).abs() < 1e-6, "{got:?}");
        assert_eq!(g.2, SegmentShape::Straight, "{got:?}");
    }
    // Mid-segment, time and ticks disagree by far more than the tolerance.
    let mid = got.iter().find(|g| g.0 == 2 * Q).unwrap();
    assert!((mid.1 - 0.25).abs() > 0.05, "{got:?}");
    // One undo step.
    h.undo().unwrap();
    assert_eq!(points(h.doc(), FADER).len(), 2);
}
