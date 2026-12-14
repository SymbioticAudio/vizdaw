use core_model::shape::SegmentShape;
use core_model::tempo::{Bpm, TempoMap, TempoPoint};
use core_model::time::{PPQ, Tick};

const T: i64 = 4 * 4 * PPQ;

fn ease_in_map() -> TempoMap {
    TempoMap::new(vec![
        TempoPoint {
            tick: Tick(0),
            bpm: Bpm::whole(60),
            shape: SegmentShape::EaseIn { bend: 500 },
        },
        TempoPoint::hold(Tick(T), Bpm::whole(120)),
    ])
    .unwrap()
}

/// Exact seconds to the end of the ramp, by Simpson's rule.
fn reference() -> f64 {
    let n = 1_000_000usize;
    let f = |t: f64| {
        let x = t / T as f64;
        60.0 / (PPQ as f64 * (60.0 + 60.0 * x * x))
    };
    let h = T as f64 / n as f64;
    let mut sum = f(0.0) + f(T as f64);
    for i in 1..n {
        sum += f(i as f64 * h) * if i % 2 == 1 { 4.0 } else { 2.0 };
    }
    sum * h / 3.0
}

#[test]
fn curved_ramp_bar_position() {
    let map = ease_in_map();
    let r = reference();
    let got = map.tick_to_seconds(Tick(T));
    assert!((got - r).abs() < 0.25 / 48_000.0, "{got} vs {r}");
    let back = map.seconds_to_tick(r);
    assert!((back.0 - T).abs() <= 1, "{back:?}");
}

#[test]
fn curved_bpm_stays_between_ends() {
    let map = ease_in_map();
    let mut t = 0;
    while t <= T {
        let x = t as f64 / T as f64;
        let exact = 60.0 + 60.0 * x * x;
        let got = map.bpm_at(Tick(t));
        assert!((60.0..=120.0).contains(&got), "{t}: {got}");
        assert!((got - exact).abs() <= 0.01, "{t}: {got} vs {exact}");
        t += 97;
    }
}

fn seg_seconds(dx: f64, len: f64, b0: f64, b1: f64) -> f64 {
    let k = (b1 - b0) / len;
    60.0 / (PPQ as f64 * k) * (k * dx / b0).ln_1p()
}

#[test]
fn straight_and_hold_are_unchanged() {
    let len = 2.0 * 4.0 * PPQ as f64;
    let map = TempoMap::new(vec![
        TempoPoint::straight(Tick(0), Bpm::whole(120)),
        TempoPoint::hold(Tick(len as i64), Bpm::whole(60)),
    ])
    .unwrap();
    let t = 50;
    assert_eq!(
        map.tick_to_seconds(Tick(t)).to_bits(),
        seg_seconds(t as f64, len, 120.0, 60.0).to_bits()
    );
    let flat = TempoMap::constant(Bpm::whole(100)).unwrap();
    assert_eq!(
        flat.tick_to_seconds(Tick(777)).to_bits(),
        (777.0 * (60.0 / (100.0 * PPQ as f64))).to_bits()
    );
}

#[test]
fn clock_matches_map_on_curves() {
    let map = TempoMap::new(vec![
        TempoPoint::hold(Tick(0), Bpm::whole(90)),
        TempoPoint {
            tick: Tick(T),
            bpm: Bpm::whole(90),
            shape: SegmentShape::SCurve { bend: 500 },
        },
        TempoPoint {
            tick: Tick(2 * T),
            bpm: Bpm::whole(150),
            shape: SegmentShape::EaseOut { bend: 300 },
        },
        TempoPoint::hold(Tick(3 * T), Bpm::whole(70)),
    ])
    .unwrap();
    let clock = map.clock();
    for i in 0..1000 {
        let t = Tick(i * 3 * T / 1000 + i);
        let s = map.tick_to_seconds(t);
        assert_eq!(clock.tick_to_seconds(t), s);
        assert_eq!(clock.seconds_to_tick(s), map.seconds_to_tick(s));
    }
}

#[test]
fn equal_ends_curve_is_flat() {
    let map = TempoMap::new(vec![
        TempoPoint {
            tick: Tick(0),
            bpm: Bpm::whole(100),
            shape: SegmentShape::SCurve { bend: 500 },
        },
        TempoPoint::hold(Tick(T), Bpm::whole(100)),
    ])
    .unwrap();
    assert_eq!(map.bpm_at(Tick(T / 3)), 100.0);
}
