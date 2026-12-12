use core_model::ModelError;
use core_model::tempo::{Bpm, TempoMap, TempoPoint};
use core_model::time::{PPQ, Tick};
use proptest::prelude::*;

fn pt(tick: i64, bpm: u32, ramp: bool) -> TempoPoint {
    if ramp {
        TempoPoint::straight(Tick(tick), Bpm::whole(bpm))
    } else {
        TempoPoint::hold(Tick(tick), Bpm::whole(bpm))
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn constant_tempo_converts_quarters_to_seconds() {
    let m = TempoMap::constant(Bpm::whole(120)).unwrap();
    assert!(close(m.tick_to_seconds(Tick(PPQ)), 0.5));
    assert!(close(m.tick_to_seconds(Tick(-PPQ)), -0.5));
    assert_eq!(m.seconds_to_tick(0.5), Tick(PPQ));
    assert_eq!(m.seconds_to_tick(-0.5), Tick(-PPQ));
}

#[test]
fn step_change_accumulates_segments() {
    let m = TempoMap::new(vec![pt(0, 120, false), pt(PPQ * 4, 60, false)]).unwrap();
    // 4 beats at 120 = 2 s, then 1 beat at 60 = 1 s.
    assert!(close(m.tick_to_seconds(Tick(PPQ * 5)), 3.0));
    assert_eq!(m.seconds_to_tick(3.0), Tick(PPQ * 5));
}

#[test]
fn linear_ramp_matches_closed_form() {
    // Ramp 60 -> 120 BPM over 4 beats: t = 60/(PPQ*k) * ln(b1/b0), k = 60/(4*PPQ).
    let m = TempoMap::new(vec![pt(0, 60, true), pt(PPQ * 4, 120, false)]).unwrap();
    let expected = 4.0 * std::f64::consts::LN_2;
    assert!(close(m.tick_to_seconds(Tick(PPQ * 4)), expected));
    assert_eq!(m.seconds_to_tick(expected), Tick(PPQ * 4));
    // After the ramp, constant 120.
    assert!(close(m.tick_to_seconds(Tick(PPQ * 5)), expected + 0.5));
}

#[test]
fn ramp_flag_on_last_point_is_ignored() {
    let m = TempoMap::new(vec![pt(0, 120, true)]).unwrap();
    assert!(close(m.tick_to_seconds(Tick(PPQ)), 0.5));
}

#[test]
fn validation_rejects_bad_maps() {
    assert!(matches!(
        TempoMap::new(vec![pt(0, 4, false)]),
        Err(ModelError::OutOfRange {
            field: "tempo.bpm",
            ..
        })
    ));
    assert!(matches!(
        TempoMap::new(vec![pt(0, 1000, false)]),
        Err(ModelError::OutOfRange { .. })
    ));
    assert!(matches!(
        TempoMap::new(vec![pt(10, 120, false)]),
        Err(ModelError::OutOfRange {
            field: "tempo.first_tick",
            ..
        })
    ));
    assert!(matches!(
        TempoMap::new(vec![pt(0, 120, false), pt(0, 90, false)]),
        Err(ModelError::OutOfRange {
            field: "tempo.tick_order",
            ..
        })
    ));
    assert!(TempoMap::new(vec![]).is_err());
}

#[test]
fn non_finite_seconds_do_not_panic() {
    let m = TempoMap::default();
    assert_eq!(m.seconds_to_tick(f64::INFINITY), Tick::MAX);
    assert_eq!(m.seconds_to_tick(f64::NEG_INFINITY), Tick::MIN);
    assert_eq!(m.seconds_to_tick(f64::NAN), Tick::MIN);
}

fn arb_map() -> impl Strategy<Value = TempoMap> {
    prop::collection::vec((1i64..PPQ * 16, 5u32..=999, any::<bool>()), 0..6).prop_map(|rest| {
        let mut pts = vec![pt(0, 120, true)];
        let mut t = 0;
        for (gap, bpm, ramp) in rest {
            t += gap;
            pts.push(pt(t, bpm, ramp));
        }
        TempoMap::new(pts).unwrap()
    })
}

proptest! {
    // Review focus #3: tick <-> seconds across linear tempo ramps.
    #[test]
    fn tick_seconds_round_trip(m in arb_map(), t in -PPQ * 8..PPQ * 2_000) {
        let s = m.tick_to_seconds(Tick(t));
        prop_assert_eq!(m.seconds_to_tick(s), Tick(t));
    }

    #[test]
    fn seconds_are_monotonic(m in arb_map(), t in 0i64..PPQ * 200) {
        prop_assert!(m.tick_to_seconds(Tick(t + 1)) > m.tick_to_seconds(Tick(t)));
    }
}

proptest! {
    // The indexed clock is the map, bit for bit (crossfade partners and an
    // import placing crossfades both use it).
    #[test]
    fn clock_agrees_with_the_map(
        m in arb_map(),
        t in -PPQ * 8..PPQ * 200,
        s in -4.0f64..400.0,
    ) {
        let c = m.clock();
        prop_assert_eq!(
            c.tick_to_seconds(Tick(t)).to_bits(),
            m.tick_to_seconds(Tick(t)).to_bits()
        );
        prop_assert_eq!(c.seconds_to_tick(s), m.seconds_to_tick(s));
        // At each point, where segments meet.
        for p in m.points() {
            prop_assert_eq!(
                c.tick_to_seconds(p.tick).to_bits(),
                m.tick_to_seconds(p.tick).to_bits()
            );
            let at = m.tick_to_seconds(p.tick);
            prop_assert_eq!(c.seconds_to_tick(at), m.seconds_to_tick(at));
        }
    }
}

#[test]
fn clock_handles_the_edges() {
    let m = TempoMap::default();
    let c = m.clock();
    for s in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN, -0.5, 0.0, 1e300] {
        assert_eq!(c.seconds_to_tick(s), m.seconds_to_tick(s), "{s}");
    }
    for t in [i64::MIN, -1, 0, i64::MAX] {
        assert_eq!(
            c.tick_to_seconds(Tick(t)).to_bits(),
            m.tick_to_seconds(Tick(t)).to_bits(),
            "{t}"
        );
    }
}
