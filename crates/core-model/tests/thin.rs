//! Thin Automation: which points go, and what the line still plays.

use core_model::automation::{AutomationTarget, fader_db, fader_norm};
use core_model::command::{Command, EventCmd, SequenceCmd, apply};
use core_model::document::Document;
use core_model::event::{EventBody, EventSpec};
use core_model::ids::{EventId, LaneId, SeqId, StripId};
use core_model::shape::SegmentShape;
use core_model::thin::{NOTHING_TO_THIN, Thinning, keep};
use core_model::time::{PPQ, Tick};
use std::collections::BTreeSet;

const S: SeqId = SeqId(0);
const L0: LaneId = LaneId(0);
const FADER: AutomationTarget = AutomationTarget::StripFader(StripId(1));
const PAN: AutomationTarget = AutomationTarget::StripPan(StripId(1));
const MUTE: AutomationTarget = AutomationTarget::StripMute(StripId(1));

fn song(points: &[(i64, AutomationTarget, f64, SegmentShape)]) -> Document {
    let d = apply(
        &Document::new(),
        &Command::Sequence(SequenceCmd::New { name: "S".into() }),
    )
    .unwrap()
    .doc;
    let events = points
        .iter()
        .map(|(t, target, v, shape)| {
            EventSpec::new(Tick(*t), EventBody::automation_shaped(*target, *v, *shape))
        })
        .collect();
    apply(
        &d,
        &Command::Event(EventCmd::Insert {
            seq: S,
            lane: L0,
            events,
        }),
    )
    .unwrap()
    .doc
}

fn straight(
    target: AutomationTarget,
    vs: &[f64],
) -> Vec<(i64, AutomationTarget, f64, SegmentShape)> {
    vs.iter()
        .enumerate()
        .map(|(i, v)| (i as i64 * PPQ, target, *v, SegmentShape::Straight))
        .collect()
}

fn ids(d: &Document) -> Vec<EventId> {
    let lane = d.lane(S, L0).unwrap();
    lane.active()
        .unwrap()
        .events
        .values()
        .map(|e| e.id)
        .collect()
}

/// The beats of `target`'s points.
fn beats(d: &Document, target: AutomationTarget) -> Vec<i64> {
    let lane = d.lane(S, L0).unwrap();
    lane.active()
        .unwrap()
        .events
        .values()
        .filter(|e| matches!(e.body, EventBody::Automation { target: t, .. } if t == target))
        .map(|e| e.tick.0 / PPQ)
        .collect()
}

fn thin(
    d: &Document,
    events: Vec<EventId>,
    stepped: &[AutomationTarget],
) -> core_model::Result<Document> {
    apply(
        d,
        &Command::Event(EventCmd::ThinAutomation {
            events,
            thinning: Thinning::Medium,
            stepped: stepped.iter().copied().collect::<BTreeSet<_>>(),
        }),
    )
    .map(|a| a.doc)
}

#[test]
fn a_straight_line_loses_its_middle_and_a_peak_stays() {
    let d = song(&straight(PAN, &[0.1, 0.2, 0.3, 0.9, 0.3, 0.2, 0.1]));
    let out = thin(&d, ids(&d), &[]).unwrap();
    assert_eq!(beats(&out, PAN), [0, 2, 3, 4, 6]);
}

#[test]
fn only_the_chosen_points_go() {
    let d = song(&straight(PAN, &[0.1, 0.2, 0.3, 0.4, 0.5]));
    let all = ids(&d);
    let out = thin(&d, vec![all[1], all[2]], &[]).unwrap();
    assert_eq!(beats(&out, PAN), [0, 3, 4], "beat 3 was not chosen");
}

#[test]
fn a_curved_or_held_segment_keeps_both_ends() {
    let mut p = straight(PAN, &[0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7]);
    p[2].3 = SegmentShape::EaseIn { bend: 500 };
    let d = song(&p);
    let out = thin(&d, ids(&d), &[]).unwrap();
    assert_eq!(beats(&out, PAN), [0, 2, 3, 6]);
}

#[test]
fn a_held_target_loses_only_repeats() {
    // Evenly rising values are steps here, not a ramp.
    let vs = [0.0, 0.0, 0.0, 0.0, 0.25, 0.5, 0.75];
    let d = song(&straight(PAN, &vs));
    let out = thin(&d, ids(&d), &[PAN]).unwrap();
    assert_eq!(beats(&out, PAN), [0, 3, 4, 5, 6]);
    let d = song(&straight(MUTE, &[1.0, 1.0, 1.0, 0.0]));
    let out = thin(&d, ids(&d), &[]).unwrap();
    assert_eq!(beats(&out, MUTE), [0, 2, 3]);
}

#[test]
fn two_controls_on_one_track_are_two_lines() {
    let mut p = straight(PAN, &[0.1, 0.2, 0.3]);
    p.extend(straight(FADER, &[0.9, 0.1, 0.9]));
    let d = song(&p);
    let out = thin(&d, ids(&d), &[]).unwrap();
    assert_eq!(beats(&out, PAN), [0, 2]);
    assert_eq!(beats(&out, FADER), [0, 1, 2]);
}

#[test]
fn a_muted_point_is_left_alone_and_is_not_on_the_line() {
    let d = song(&straight(PAN, &[0.1, 0.9, 0.3, 0.4]));
    let all = ids(&d);
    let mute = Command::Event(EventCmd::SetMute {
        events: vec![all[1]],
        mute: true,
    });
    let d = apply(&d, &mute).unwrap().doc;
    let out = thin(&d, all, &[]).unwrap();
    assert_eq!(beats(&out, PAN), [0, 1, 3]);
}

#[test]
fn nothing_to_thin_is_refused() {
    let d = song(&straight(PAN, &[0.1, 0.9, 0.1]));
    let e = thin(&d, ids(&d), &[]).unwrap_err();
    assert!(e.to_string().contains(NOTHING_TO_THIN), "{e}");
    assert!(thin(&d, vec![EventId(9_999)], &[]).is_err());
}

/// A fader's error is heard in dB, along the line playback draws: straight
/// in the stored value, not in dB.
#[test]
fn a_long_fade_even_in_db_keeps_the_points_it_needs() {
    let line: Vec<(f64, f64)> = (0..=100)
        .map(|k| (f64::from(k), fader_norm(-0.6 * f64::from(k))))
        .collect();
    let kept: Vec<(f64, f64)> = line
        .iter()
        .zip(keep(&line, 0.1, true, false))
        .filter(|(_, k)| *k)
        .map(|(p, _)| *p)
        .collect();
    assert!(kept.len() > 2 && kept.len() < 60, "{}", kept.len());
    for (x, v) in &line {
        let i = kept.partition_point(|k| k.0 <= *x).clamp(1, kept.len() - 1);
        let (a, b) = (kept[i - 1], kept[i]);
        let played = a.1 + (b.1 - a.1) * (x - a.0) / (b.0 - a.0);
        assert!(
            (fader_db(played) - fader_db(*v)).abs() <= 0.1 + 1e-9,
            "at {x}"
        );
    }
}
