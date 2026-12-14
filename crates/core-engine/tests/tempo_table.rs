use core_engine::EngineError;
use core_engine::backend::MidiPortInfo;
use core_engine::schedule::TempoTable;
use core_engine::schedule::targets::{
    BuiltinRoute, MAX_TARGETS, TargetIdx, TargetKind, TargetTable, find_port, kinds_for,
};
use core_model::document::DestKind;
use core_model::ids::PluginInstanceId;
use core_model::tempo::{Bpm, TempoMap, TempoPoint};
use core_model::time::Tick;
use proptest::prelude::*;

const SR: f64 = 48_000.0;
const Q: i64 = 15_360;
const BAR: i64 = 4 * Q;

#[test]
fn tempo_table_is_exact_for_constant_tempo() {
    let tempo = TempoMap::constant(Bpm::whole(120)).unwrap();
    let t = TempoTable::build(&tempo, Tick::ZERO, SR);
    assert_eq!(t.tick_to_frame(Tick(Q)), 24_000);
    assert_eq!(t.frame_to_tick(24_000), Tick(Q));
    assert_eq!(t.frame_to_tick(10 * 96_000), Tick(40 * Q));
    assert_eq!(t.tick_to_frame(Tick(-5)), 0);
}

#[test]
fn ramp_knots_are_at_most_a_sixteenth_apart() {
    let tempo = TempoMap::new(vec![
        TempoPoint::straight(Tick(0), Bpm::whole(120)),
        TempoPoint::hold(Tick(4 * BAR), Bpm::whole(60)),
    ])
    .unwrap();
    let t = TempoTable::build(&tempo, Tick::ZERO, SR);
    let knots = t.knots();
    assert!(knots.len() > (4 * BAR / 960) as usize);
    for w in knots.windows(2) {
        assert!(w[1].tick - w[0].tick <= 960, "{:?}", w);
        assert!(w[1].frame > w[0].frame);
    }
}

#[test]
fn target_table_interns_and_caps_at_max_targets() {
    let mut t = TargetTable::new();
    assert_eq!(t.intern(TargetKind::BuiltinSynth).unwrap(), TargetIdx(0));
    assert_eq!(
        t.intern(TargetKind::MidiVirtualSource).unwrap(),
        TargetIdx(1)
    );
    assert_eq!(t.intern(TargetKind::BuiltinSynth).unwrap(), TargetIdx(0));
    for i in 0..MAX_TARGETS - 2 {
        let p = MidiPortInfo {
            name: format!("P{i}"),
            short: String::new(),
            unique_id: None,
        };
        t.intern(TargetKind::MidiDestination(p)).unwrap();
    }
    assert_eq!(t.len(), MAX_TARGETS);
    let p = MidiPortInfo {
        name: "one too many".into(),
        short: String::new(),
        unique_id: None,
    };
    assert_eq!(
        t.intern(TargetKind::MidiDestination(p)),
        Err(EngineError::TooManyTargets)
    );
    assert_eq!(t.get(TargetIdx(1)), Some(&TargetKind::MidiVirtualSource));
    assert_eq!(t.iter().count(), MAX_TARGETS);
    // A released index is reused only after `recycle` (the next load).
    t.release(TargetIdx(1));
    assert_eq!(t.get(TargetIdx(1)), None);
    assert_eq!(t.next_index(), None, "released, not free");
    t.recycle();
    assert_eq!(t.next_index(), Some(TargetIdx(1)));
    assert_eq!(
        t.intern(TargetKind::PluginInstrument(PluginInstanceId(7))),
        Ok(TargetIdx(1))
    );
}

#[test]
fn endpoint_refs_map_to_target_kinds() {
    let ports = vec![
        MidiPortInfo {
            name: "IAC Bus 1".into(),
            short: String::new(),
            unique_id: Some(11),
        },
        MidiPortInfo {
            name: "Synth".into(),
            short: String::new(),
            unique_id: Some(-5),
        },
    ];
    let ep = |r: &str| DestKind::MidiEndpoint {
        endpoint_ref: r.into(),
        group: 0,
        channel: 0,
    };
    assert_eq!(
        kinds_for(&ep("builtin:synth"), BuiltinRoute::Builtin, &ports),
        Ok(vec![TargetKind::BuiltinSynth])
    );
    assert_eq!(
        kinds_for(&ep("builtin:synth"), BuiltinRoute::Virtual, &ports),
        Ok(vec![TargetKind::MidiVirtualSource])
    );
    assert_eq!(
        kinds_for(&ep("builtin:synth"), BuiltinRoute::Both, &ports),
        Ok(vec![
            TargetKind::BuiltinSynth,
            TargetKind::MidiVirtualSource
        ])
    );
    assert_eq!(
        kinds_for(&ep("virtual:out"), BuiltinRoute::Both, &ports),
        Ok(vec![TargetKind::MidiVirtualSource])
    );
    assert_eq!(
        kinds_for(&ep("Synth"), BuiltinRoute::Builtin, &ports),
        Ok(vec![TargetKind::MidiDestination(ports[1].clone())])
    );
    assert!(
        kinds_for(&ep("Nope"), BuiltinRoute::Builtin, &ports)
            .unwrap_err()
            .contains("Nope")
    );
    // A short name saved by an older build: its port; shared by two: none,
    // and the reason says so.
    let mut ports = ports;
    for (device, id) in [("Box A", 20), ("Box B", 21)] {
        ports.push(MidiPortInfo {
            name: format!("{device} Ctrl"),
            short: "Ctrl".into(),
            unique_id: Some(id),
        });
    }
    assert_eq!(
        kinds_for(&ep("Ctrl"), BuiltinRoute::Builtin, &ports),
        Err("more than one MIDI destination is named \"Ctrl\"; choose one again".into())
    );
    ports.pop();
    assert_eq!(
        kinds_for(&ep("Ctrl"), BuiltinRoute::Builtin, &ports),
        Ok(vec![TargetKind::MidiDestination(ports[2].clone())])
    );
    let plugin = DestKind::plugin("au:x");
    assert_eq!(
        kinds_for(&plugin, BuiltinRoute::Builtin, &ports),
        Ok(vec![TargetKind::PluginInstrument(PluginInstanceId(0))])
    );
    assert_eq!(find_port("11", &ports), Some(&ports[0]));
    assert_eq!(find_port("-5", &ports), Some(&ports[1]));
    assert_eq!(find_port("12", &ports), None);
}

fn arb_tempo() -> impl Strategy<Value = TempoMap> {
    prop::collection::vec((1i64..4 * BAR, 5_000u32..=999_000, any::<bool>()), 0..6).prop_map(
        |steps| {
            let mut points = vec![];
            let mut tick = 0i64;
            let mut first = true;
            for (gap, bpm, ramp) in steps {
                if !first {
                    tick += gap;
                }
                first = false;
                points.push(TempoPoint {
                    tick: Tick(tick),
                    bpm: Bpm(bpm),
                    shape: if ramp {
                        core_model::shape::SegmentShape::Straight
                    } else {
                        core_model::shape::SegmentShape::Hold
                    },
                });
            }
            if points.is_empty() {
                points.push(TempoPoint::hold(Tick(0), Bpm(120_000)));
            }
            TempoMap::new(points).unwrap()
        },
    )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn table_lookups_stay_within_one(tempo in arb_tempo(), probes in prop::collection::vec(0i64..16 * BAR, 1..40)) {
        let table = TempoTable::build(&tempo, Tick::ZERO, SR);
        for t in probes {
            let secs = tempo.tick_to_seconds(Tick(t));
            let frame_exact = secs * SR;
            let f = table.tick_to_frame(Tick(t));
            prop_assert!((f as f64 - frame_exact).abs() <= 1.0, "tick {} -> {} vs {}", t, f, frame_exact);
            let frame = frame_exact.round() as u64;
            let back = table.frame_to_tick(frame);
            let want = tempo.seconds_to_tick(frame as f64 / SR);
            prop_assert!((back.0 - want.0).abs() <= 1, "frame {} -> {:?} vs {:?}", frame, back, want);
        }
    }
}

#[test]
fn curved_ramp_knots_within_error() {
    use core_model::shape::SegmentShape;
    let map = TempoMap::new(vec![
        TempoPoint {
            tick: Tick(0),
            bpm: Bpm::whole(60),
            shape: SegmentShape::EaseIn { bend: 500 },
        },
        TempoPoint::hold(Tick(BAR), Bpm::whole(120)),
    ])
    .unwrap();
    let table = TempoTable::build(&map, Tick::ZERO, SR);
    for i in 0..500 {
        let t = Tick(i * (BAR + 1000) / 500);
        let want = map.tick_to_seconds(t) * SR;
        let got = table.tick_to_frame(t) as f64;
        assert!((got - want).abs() <= 0.75, "{t:?}: {got} vs {want}");
    }
}
