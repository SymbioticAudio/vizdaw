//! Automation events (editors spec §4d, Plan 4d Rulings 2–7).

use core_model::automation::{
    AutomationTarget, ParamScale, ParamTaper, ParamUnit, SendIndex, check_value, fader_db,
    fader_norm, from_u32, pan_norm, pan_of, param_plain, param_text, switch_on, to_u32,
    velocity_scale_percent,
};
use core_model::command::{Command, EventCmd, SequenceCmd, apply};
use core_model::document::Document;
use core_model::event::{EventBody, EventKind, EventSpec};
use core_model::file::{from_json, to_json};
use core_model::ids::{DestId, EventId, LaneId, PluginInstanceId, SeqId, StripId};
use core_model::mixer::{GAIN_FLOOR_DB, ParamId};
use core_model::rule::{Rule, events_matching};
use core_model::selection::ViewFilter;
use core_model::time::Tick;

fn auto(t: i64, target: AutomationTarget, value: f64) -> EventSpec {
    EventSpec::new(Tick(t), EventBody::automation(target, value))
}

fn doc_with(events: Vec<EventSpec>) -> core_model::Result<Document> {
    let d = apply(
        &Document::new(),
        &Command::Sequence(SequenceCmd::New { name: "S".into() }),
    )?
    .doc;
    Ok(apply(
        &d,
        &Command::Event(EventCmd::Insert {
            seq: SeqId(0),
            lane: LaneId(0),
            events,
        }),
    )?
    .doc)
}

#[test]
fn the_laws_match_the_rulings() {
    assert_eq!(fader_db(1.0), 12.0);
    assert!(fader_db(0.0) == GAIN_FLOOR_DB && fader_db(0.002) == GAIN_FLOOR_DB);
    assert!(
        (fader_db(fader_norm(0.0))).abs() < 1e-9,
        "unity round-trips"
    );
    assert!((fader_norm(0.0) - 0.630_957).abs() < 1e-6);
    assert!((fader_norm(-6.0) - fader_norm(-6.0 + 1e-12)).abs() < 1e-9);
    assert_eq!(fader_norm(GAIN_FLOOR_DB), 0.0);
    assert_eq!(fader_db(f64::NAN), GAIN_FLOOR_DB);
    assert_eq!((pan_of(0.0), pan_of(0.5), pan_of(1.0)), (-1.0, 0.0, 1.0));
    assert_eq!(pan_norm(-1.0), 0.0);
    assert!(!switch_on(0.49) && switch_on(0.5));
    assert_eq!(velocity_scale_percent(0.0), 1.0);
    assert_eq!(velocity_scale_percent(0.5), 100.0);
    assert_eq!(velocity_scale_percent(1.0), 250.0);
    assert_eq!(param_plain(0.25, 0.0, 2.0, false), 0.5);
    assert_eq!(param_plain(0.3, 0.0, 10.0, true), 3.0);
    assert_eq!((to_u32(0.0), to_u32(1.0)), (0, u32::MAX));
    assert_eq!(
        from_u32(to_u32(0.25)),
        to_u32(0.25) as f64 / u32::MAX as f64
    );
    assert!(check_value(0.0) && check_value(1.0));
    assert!(!check_value(-0.1) && !check_value(1.5) && !check_value(f64::NAN));
    assert!(AutomationTarget::StripMute(StripId(1)).is_stepped());
    assert!(!AutomationTarget::StripFader(StripId(1)).is_stepped());
}

#[test]
fn automation_events_check_their_value_and_are_not_midi() {
    let target = AutomationTarget::SendLevel(StripId(3), SendIndex(1));
    let d = doc_with(vec![auto(0, target, 0.25)]).unwrap();
    let (ev, _) = d.event(EventId(0)).unwrap();
    assert_eq!(ev.body.kind(), EventKind::Automation);
    assert!(!ev.body.is_midi());
    for bad in [1.5, -0.5, f64::NAN, f64::INFINITY] {
        assert!(
            doc_with(vec![auto(0, target, bad)]).is_err(),
            "{bad} was accepted"
        );
    }
    // A target that does not exist is accepted (it may come back by undo).
    assert!(
        doc_with(vec![auto(
            0,
            AutomationTarget::StripFader(StripId(999)),
            0.5
        )])
        .is_ok()
    );
}

#[test]
fn the_automation_rule_matches_its_target_only() {
    let fader = AutomationTarget::StripFader(StripId(1));
    let param = AutomationTarget::PluginParam(PluginInstanceId(2), ParamId(7));
    let d = doc_with(vec![
        auto(0, fader, 0.1),
        auto(10, param, 0.2),
        auto(20, AutomationTarget::VelocityScale(DestId(0)), 0.5),
    ])
    .unwrap();
    let lanes = [(SeqId(0), LaneId(0))].into_iter().collect();
    let found = |target| {
        events_matching(
            &d,
            &lanes,
            &Rule::Automation { target },
            &ViewFilter::default(),
        )
        .into_iter()
        .map(|e| e.0)
        .collect::<Vec<_>>()
    };
    assert_eq!(found(fader), vec![0]);
    assert_eq!(found(param), vec![1]);
    let kind = Rule::Kind {
        kinds: vec![EventKind::Automation],
    };
    assert_eq!(
        events_matching(&d, &lanes, &kind, &ViewFilter::default()).len(),
        3
    );
}

#[test]
fn automation_serialises_as_an_appended_variant_and_round_trips() {
    let body = EventBody::automation(AutomationTarget::StripFader(StripId(3)), 0.5);
    assert_eq!(
        serde_json::to_value(&body).unwrap(),
        serde_json::json!({"type": "automation", "target": {"strip_fader": 3}, "value": 0.5})
    );
    let send = serde_json::to_value(EventBody::automation(
        AutomationTarget::SendLevel(StripId(3), SendIndex(2)),
        1.0,
    ))
    .unwrap();
    assert_eq!(send["target"], serde_json::json!({"send_level": [3, 2]}));
    let d = doc_with(vec![auto(5, AutomationTarget::StripPan(StripId(1)), 0.75)]).unwrap();
    let text = to_json(&d).unwrap();
    assert_eq!(from_json(&text).unwrap(), d);
    // A project without automation (every saved project so far) still
    // loads: its JSON has no automation variant at all.
    let plain = doc_with(vec![]).unwrap();
    assert!(!to_json(&plain).unwrap().contains("automation"));
    assert_eq!(from_json(&to_json(&plain).unwrap()).unwrap(), plain);
}

/// Task 9b: a plugin parameter is automated when any lane of any
/// sequence holds automation of it, in any take, muted or not; another
/// slot's or another target's automation does not count.
#[test]
fn automated_params_lists_every_automated_parameter_of_a_slot() {
    use core_model::automation::automated_params;
    use core_model::command::LaneCmd;
    let slot = PluginInstanceId(0);
    let p = |id| AutomationTarget::PluginParam(slot, ParamId(id));
    let d = doc_with(vec![
        auto(0, p(3), 0.5),
        auto(10, p(3), 0.6),
        auto(0, p(7), 0.1),
        auto(
            0,
            AutomationTarget::PluginParam(PluginInstanceId(5), ParamId(1)),
            0.2,
        ),
        auto(0, AutomationTarget::StripFader(StripId(0)), 0.2),
    ])
    .unwrap();
    let want: std::collections::BTreeSet<ParamId> = [ParamId(3), ParamId(7)].into();
    assert_eq!(automated_params(&d, slot), want);
    assert_eq!(
        automated_params(&d, PluginInstanceId(9)),
        Default::default()
    );
    // Muted, and with a new (empty) take playing: still automated.
    let d = apply(
        &d,
        &Command::Lane(LaneCmd::SetFlags {
            seq: SeqId(0),
            lane: LaneId(0),
            mute: Some(true),
            solo: None,
            arm: None,
        }),
    )
    .unwrap()
    .doc;
    let d = apply(
        &d,
        &Command::Lane(LaneCmd::AddTake {
            seq: SeqId(0),
            lane: LaneId(0),
            name: "Take 2".into(),
        }),
    )
    .unwrap()
    .doc;
    assert_eq!(automated_params(&d, slot), want);
    assert!(automated_params(&doc_with(vec![]).unwrap(), slot).is_empty());
}

// Built-in plug-in suite (spec §10): tapers, units and value text.

fn scale(min: f64, max: f64, stepped: bool, taper: ParamTaper) -> ParamScale {
    ParamScale {
        min,
        max,
        stepped,
        taper,
    }
}

#[test]
fn linear_scale_matches_param_plain_bit_for_bit() {
    let ranges = [
        (0.0, 1.0),
        (-60.0, 24.0),
        (20.0, 20_000.0),
        (0.0, 7.0),
        (-1.0, 1.0),
    ];
    for (min, max) in ranges {
        for stepped in [false, true] {
            let s = scale(min, max, stepped, ParamTaper::Linear);
            for i in 0..=1000 {
                let n = f64::from(i) / 1000.0;
                assert_eq!(
                    s.plain(n).to_bits(),
                    param_plain(n, min, max, stepped).to_bits(),
                    "{min}..{max} stepped {stepped} at {n}"
                );
            }
            // Out of range and NaN too.
            for n in [-0.5, 1.5, f64::NAN] {
                assert_eq!(
                    s.plain(n).to_bits(),
                    param_plain(n, min, max, stepped).to_bits()
                );
            }
        }
    }
}

#[test]
fn log_scale_midpoint_is_geometric_mean() {
    let s = scale(10.0, 2000.0, false, ParamTaper::Log);
    let mid = s.plain(0.5);
    assert!((mid - (10.0f64 * 2000.0).sqrt()).abs() < 1e-9, "{mid}");
    assert_eq!(s.plain(0.0), 10.0);
    assert_eq!(s.plain(1.0), 2000.0);
    for i in 0..=1000 {
        let x = f64::from(i) / 1000.0;
        let back = s.normalised(s.plain(x));
        assert!((back - x).abs() < 1e-12, "{x} -> {back}");
    }
    // The inverse clamps and maps NaN to 0.
    assert_eq!(s.normalised(1.0), 0.0);
    assert_eq!(s.normalised(1e9), 1.0);
    assert_eq!(s.normalised(f64::NAN), 0.0);
    assert_eq!(s.normalised(-5.0), 0.0);
    // A stepped log parameter rounds.
    let st = scale(1.0, 100.0, true, ParamTaper::Log);
    assert_eq!(st.plain(0.5), 10.0);
    assert_eq!(st.plain(0.51), st.plain(0.51).round());
}

#[test]
fn log_scale_with_nonpositive_min_falls_back_to_linear() {
    for (min, max) in [(0.0, 100.0), (-10.0, 10.0)] {
        let log = scale(min, max, false, ParamTaper::Log);
        let lin = scale(min, max, false, ParamTaper::Linear);
        for i in 0..=100 {
            let n = f64::from(i) / 100.0;
            assert_eq!(log.plain(n).to_bits(), lin.plain(n).to_bits());
            let p = lin.plain(n);
            assert_eq!(log.normalised(p).to_bits(), lin.normalised(p).to_bits());
        }
    }
    // The linear inverse: clamped, NaN 0, empty range 0.
    let lin = scale(-60.0, 24.0, false, ParamTaper::Linear);
    assert!((lin.normalised(-18.0) - 0.5).abs() < 1e-12);
    assert_eq!(lin.normalised(100.0), 1.0);
    assert_eq!(lin.normalised(f64::NAN), 0.0);
    assert_eq!(
        scale(3.0, 3.0, false, ParamTaper::Linear).normalised(3.0),
        0.0
    );
}

#[test]
fn tapers_and_units_default_and_serialise_in_snake_case() {
    assert_eq!(ParamTaper::default(), ParamTaper::Linear);
    assert_eq!(ParamUnit::default(), ParamUnit::None);
    assert_eq!(serde_json::to_string(&ParamTaper::Log).unwrap(), "\"log\"");
    assert_eq!(
        serde_json::to_string(&ParamUnit::Seconds).unwrap(),
        "\"seconds\""
    );
}

#[test]
fn param_text_follows_the_spec() {
    assert_eq!(param_text(-6.0, ParamUnit::Db, &[], false), "-6.0 dB");
    assert_eq!(param_text(141.42, ParamUnit::Hz, &[], false), "141 Hz");
    assert_eq!(param_text(1200.0, ParamUnit::Hz, &[], false), "1.20 kHz");
    assert_eq!(param_text(18000.0, ParamUnit::Hz, &[], false), "18.0 kHz");
    assert_eq!(param_text(2.5, ParamUnit::Ms, &[], false), "2.50 ms");
    assert_eq!(param_text(37.5, ParamUnit::Ms, &[], false), "37.5 ms");
    assert_eq!(param_text(375.0, ParamUnit::Ms, &[], false), "375 ms");
    assert_eq!(param_text(1.5, ParamUnit::Seconds, &[], false), "1.50 s");
    assert_eq!(param_text(30.0, ParamUnit::Percent, &[], false), "30%");
    assert_eq!(param_text(4.0, ParamUnit::Ratio, &[], false), "4.0:1");
    let c = vec!["Room".to_string(), "Hall".into(), "Plate".into()];
    assert_eq!(param_text(1.4, ParamUnit::None, &c, true), "Hall");
    assert_eq!(param_text(9.0, ParamUnit::None, &c, true), "Plate");
    assert_eq!(param_text(0.123, ParamUnit::None, &[], false), "0.12");
    // Beyond the plan's list: a negative or NaN choice is the first, a
    // plain stepped value is whole, as today's window shows it.
    assert_eq!(param_text(-3.0, ParamUnit::None, &c, true), "Room");
    assert_eq!(param_text(f64::NAN, ParamUnit::None, &c, true), "Room");
    assert_eq!(param_text(2.6, ParamUnit::None, &[], true), "3");
}
