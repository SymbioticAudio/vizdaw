//! Automation lanes follow each point's segment shape.

use core_engine::fixtures::{Builder, Q};
use core_engine::schedule::{
    AutoDest, CompileOptions, Schedule, StripParam, TargetKind, TargetTable, compile,
};
use core_model::automation::AutomationTarget;
use core_model::event::{EventBody, EventSpec};
use core_model::ids::{SeqId, StripId};
use core_model::mixer::StripKind;
use core_model::shape::SegmentShape;
use core_model::time::Tick;

const SR: f64 = 48_000.0;
/// A quarter at 120 BPM is 24 000 frames.
const QF: u64 = 24_000;

fn pt(t: i64, target: AutomationTarget, v: f64, shape: SegmentShape) -> EventSpec {
    EventSpec::new(Tick(t), EventBody::automation_shaped(target, v, shape))
}

/// A schedule with the given points on one strip's lane, plus the strip.
fn build(
    make: impl Fn(StripId) -> Vec<EventSpec>,
) -> (Schedule, StripId, core_model::document::Document, SeqId) {
    let mut b = Builder::new();
    let d = b.dest("Synth", "builtin:synth", 0).unwrap();
    let (seq, notes) = b.sequence("S", "Notes", Some(d)).unwrap();
    b.notes(seq, notes, &[(0, 60, 0x8000, 4 * Q)]).unwrap();
    let s = b.strip_of(StripKind::BuiltinSynth).unwrap();
    let lane = b.lane(seq, "Auto", None).unwrap();
    b.events(seq, lane, make(s)).unwrap();
    let doc = b.doc().clone();
    let mut table = TargetTable::new();
    let (sch, _) = compile(
        &doc,
        seq,
        &CompileOptions::new(SR),
        &mut |k: &TargetKind| table.intern(k.clone()).map(Ok),
    )
    .unwrap();
    (sch, s, doc, seq)
}

fn lane_of(sch: &Schedule, d: AutoDest) -> core_engine::schedule::AutoLane {
    *sch.automation.lanes().iter().find(|l| l.dest == d).unwrap()
}

#[test]
fn curve_plays_against_a_sampled_reference() {
    let shape = SegmentShape::EaseOut { bend: 750 };
    let (sch, s, ..) = build(|s| {
        vec![
            pt(Q, AutomationTarget::StripFader(s), 0.2, shape),
            pt(
                3 * Q,
                AutomationTarget::StripFader(s),
                0.9,
                SegmentShape::Straight,
            ),
        ]
    });
    let lane = lane_of(&sch, AutoDest::Strip(s, StripParam::Fader));
    let (fa, fb) = (QF, 3 * QF);
    for i in 0..1_000u64 {
        let f = fa + i * (fb - fa) / 1_000;
        let x = (f - fa) as f64 / (fb - fa) as f64;
        let want = 0.2 + 0.7 * shape.apply(x);
        assert_eq!(sch.automation.value(&lane, f, false), want);
    }
    assert_eq!(sch.automation.value(&lane, fb, false), 0.9);
}

#[test]
fn hold_shape_steps() {
    let (sch, s, ..) = build(|s| {
        vec![
            pt(0, AutomationTarget::StripFader(s), 0.25, SegmentShape::Hold),
            pt(
                Q,
                AutomationTarget::StripFader(s),
                0.75,
                SegmentShape::Straight,
            ),
        ]
    });
    let lane = lane_of(&sch, AutoDest::Strip(s, StripParam::Fader));
    for f in [0, 1, QF / 2, QF - 1] {
        assert_eq!(sch.automation.value(&lane, f, false), 0.25);
    }
    assert_eq!(sch.automation.value(&lane, QF, false), 0.75);
}

#[test]
fn stepped_lane_ignores_shape() {
    let (sch, s, ..) = build(|s| {
        vec![
            pt(
                0,
                AutomationTarget::StripMute(s),
                0.0,
                SegmentShape::EaseIn { bend: 750 },
            ),
            pt(
                Q,
                AutomationTarget::StripMute(s),
                1.0,
                SegmentShape::Straight,
            ),
        ]
    });
    let lane = lane_of(&sch, AutoDest::Strip(s, StripParam::Mute));
    assert!(lane.stepped);
    assert_eq!(sch.automation.value(&lane, QF / 2, false), 0.0);
    assert_eq!(sch.automation.value(&lane, QF, false), 1.0);
}

#[test]
fn straight_lane_is_bit_identical_to_linear() {
    let (sch, s, ..) = build(|s| {
        vec![
            pt(
                0,
                AutomationTarget::StripFader(s),
                0.13,
                SegmentShape::Straight,
            ),
            pt(
                3 * Q,
                AutomationTarget::StripFader(s),
                0.87,
                SegmentShape::Straight,
            ),
        ]
    });
    let lane = lane_of(&sch, AutoDest::Strip(s, StripParam::Fader));
    let (v0, v1) = (0.13f64, 0.87f64);
    for f in (0..3 * QF).step_by(997) {
        let x = f as f64 / (3 * QF) as f64;
        let want = v0 + (v1 - v0) * x;
        assert_eq!(
            sch.automation.value(&lane, f, false).to_bits(),
            want.to_bits()
        );
    }
}

#[test]
fn zero_length_curved_segment_holds() {
    let (sch, s, ..) = build(|s| {
        vec![
            pt(
                Q,
                AutomationTarget::StripFader(s),
                0.2,
                SegmentShape::EaseIn { bend: 750 },
            ),
            pt(
                Q,
                AutomationTarget::StripFader(s),
                0.8,
                SegmentShape::Straight,
            ),
        ]
    });
    let lane = lane_of(&sch, AutoDest::Strip(s, StripParam::Fader));
    for f in [QF, QF + 1, 2 * QF] {
        let v = sch.automation.value(&lane, f, false);
        assert!(v.is_finite());
        assert_eq!(v, 0.8);
    }
    assert!(sch.automation.value(&lane, QF, true).is_finite());
}

#[test]
fn velocity_scale_ignores_shape() {
    let run = |shape: SegmentShape| {
        let mut b = Builder::new();
        let a = b.dest("A", "builtin:synth", 0).unwrap();
        let (seq, la) = b.sequence("S", "A", Some(a)).unwrap();
        b.notes(
            seq,
            la,
            &[
                (0, 60, 0x8000, Q),
                (Q, 62, 0x8000, Q),
                (3 * Q, 64, 0x8000, Q),
            ],
        )
        .unwrap();
        let al = b.lane(seq, "Auto", None).unwrap();
        b.events(
            seq,
            al,
            vec![
                pt(0, AutomationTarget::VelocityScale(a), 0.5, shape),
                pt(
                    4 * Q,
                    AutomationTarget::VelocityScale(a),
                    1.0,
                    SegmentShape::Straight,
                ),
            ],
        )
        .unwrap();
        let mut table = TargetTable::new();
        let (sch, _) = compile(
            b.doc(),
            seq,
            &CompileOptions::new(SR),
            &mut |k: &TargetKind| table.intern(k.clone()).map(Ok),
        )
        .unwrap();
        sch.entries
            .iter()
            .map(|e| sch.bytes(&e.msg).to_vec())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        run(SegmentShape::EaseIn { bend: 750 }),
        run(SegmentShape::Straight)
    );
}

#[test]
fn hold_left_limit_at_the_next_point_is_the_held_value() {
    let (sch, s, ..) = build(|s| {
        vec![
            pt(0, AutomationTarget::StripFader(s), 0.25, SegmentShape::Hold),
            pt(
                Q,
                AutomationTarget::StripFader(s),
                0.75,
                SegmentShape::Straight,
            ),
        ]
    });
    let lane = lane_of(&sch, AutoDest::Strip(s, StripParam::Fader));
    assert_eq!(sch.automation.value(&lane, QF, true), 0.25);
    assert_eq!(sch.automation.value(&lane, QF, false), 0.75);
}

#[test]
fn straight_left_limit_at_the_next_point_is_the_next_value() {
    let (sch, s, ..) = build(|s| {
        vec![
            pt(
                0,
                AutomationTarget::StripFader(s),
                0.25,
                SegmentShape::Straight,
            ),
            pt(
                Q,
                AutomationTarget::StripFader(s),
                0.75,
                SegmentShape::Straight,
            ),
        ]
    });
    let lane = lane_of(&sch, AutoDest::Strip(s, StripParam::Fader));
    assert_eq!(sch.automation.value(&lane, QF, true), 0.75);
}
