use core_model::modify::Curve;
use core_model::shape::{SegmentShape as S, interpolate};

const SHAPES: [S; 5] = [
    S::Straight,
    S::Hold,
    S::EaseIn { bend: 1 },
    S::EaseOut { bend: 1000 },
    S::SCurve { bend: 750 },
];

const BENDS: [u16; 8] = [1, 2, 250, 499, 500, 501, 999, 1000];

fn curved(bend: u16) -> [S; 3] {
    [S::EaseIn { bend }, S::EaseOut { bend }, S::SCurve { bend }]
}

#[test]
fn ends_are_exact() {
    for s in SHAPES {
        if s != S::Hold {
            assert_eq!(s.apply(0.0), 0.0);
        }
        assert_eq!(s.apply(1.0), 1.0);
    }
}

#[test]
fn bend_500_matches_todays_curves_bit_for_bit() {
    for i in 0..=1000 {
        let x = i as f64 / 1000.0;
        assert_eq!(S::EaseIn { bend: 500 }.apply(x), x * x);
        assert_eq!(
            S::EaseOut { bend: 500 }.apply(x),
            1.0 - (1.0 - x) * (1.0 - x)
        );
        assert_eq!(S::SCurve { bend: 500 }.apply(x), x * x * (3.0 - 2.0 * x));
        assert_eq!(Curve::EaseIn.apply(x), x * x);
        assert_eq!(Curve::EaseOut.apply(x), 1.0 - (1.0 - x) * (1.0 - x));
        assert_eq!(Curve::SCurve.apply(x), x * x * (3.0 - 2.0 * x));
        assert_eq!(Curve::Straight.apply(x), x);
    }
}

#[test]
fn monotonic_and_within_ends_for_every_bend() {
    for bend in BENDS {
        for s in curved(bend) {
            let mut prev = s.apply(0.0);
            for i in 0..=10_000 {
                let y = s.apply(i as f64 / 10_000.0);
                assert!(y >= prev, "{s:?} not monotonic at step {i}");
                assert!((0.0..=1.0).contains(&y), "{s:?} out of range at step {i}");
                prev = y;
            }
        }
    }
}

#[test]
fn ease_in_and_out_mirror() {
    for bend in [1, 500, 1000] {
        for i in 0..=1000 {
            let x = i as f64 / 1000.0;
            let a = S::EaseOut { bend }.apply(x);
            let b = 1.0 - S::EaseIn { bend }.apply(1.0 - x);
            assert!((a - b).abs() < 1e-12, "bend {bend} x {x}");
        }
    }
}

#[test]
fn s_curve_is_symmetric() {
    for bend in BENDS {
        let s = S::SCurve { bend };
        assert!((s.apply(0.5) - 0.5).abs() < 1e-12);
        for i in 0..=1000 {
            let x = i as f64 / 1000.0;
            assert!((s.apply(1.0 - x) - (1.0 - s.apply(x))).abs() < 1e-12);
        }
    }
}

#[test]
fn bend_strength_orders() {
    let at = |bend| S::EaseIn { bend }.apply(0.25);
    assert!(at(1000) < at(500));
    assert!(at(500) < at(1));
    assert!(at(1) < 0.25 + 1e-9);
    assert!(at(1) > 0.249);
}

#[test]
fn hold_holds() {
    assert_eq!(interpolate(S::Hold, 0.999, 2.0, 5.0), 2.0);
    assert_eq!(interpolate(S::Hold, 1.0, 2.0, 5.0), 5.0);
    assert_eq!(interpolate(S::Straight, 0.5, 2.0, 4.0), 3.0);
}

#[test]
fn serde_names() {
    assert_eq!(
        serde_json::to_string(&S::EaseIn { bend: 500 }).unwrap(),
        r#"{"ease_in":{"bend":500}}"#
    );
    assert_eq!(
        serde_json::to_string(&S::Straight).unwrap(),
        r#""straight""#
    );
    assert_eq!(S::default(), S::Straight);
    assert!(S::EaseIn { bend: 0 }.check().is_err());
    assert!(S::SCurve { bend: 1001 }.check().is_err());
    assert!(S::SCurve { bend: 1000 }.check().is_ok());
    assert!(S::Hold.check().is_ok());
}

#[test]
fn helpers() {
    assert_eq!(S::Straight.bend(), None);
    assert_eq!(S::EaseOut { bend: 7 }.bend(), Some(7));
    assert_eq!(S::EaseIn { bend: 7 }.with_bend(0), S::EaseIn { bend: 1 });
    assert_eq!(
        S::SCurve { bend: 7 }.with_bend(5000),
        S::SCurve { bend: 1000 }
    );
    assert_eq!(S::Hold.with_bend(3), S::Hold);
    assert!(S::Straight.is_straight());
    assert!(!S::Hold.ramps());
    assert!(S::Straight.ramps());
    assert_eq!(S::of_curve(Curve::Straight), S::Straight);
    assert_eq!(S::of_curve(Curve::EaseIn), S::EaseIn { bend: 500 });
    assert_eq!(S::of_curve(Curve::EaseOut), S::EaseOut { bend: 500 });
    assert_eq!(S::of_curve(Curve::SCurve), S::SCurve { bend: 500 });
}

#[test]
fn bake_is_within_tolerance() {
    assert!(S::Straight.bake_xs(0.001).is_empty());
    assert!(S::Hold.bake_xs(0.001).is_empty());
    for tol in [0.005, 0.001, 0.0005] {
        for bend in BENDS {
            for s in curved(bend) {
                let xs = s.bake_xs(tol);
                assert!(xs.len() < 1024, "{s:?} {tol}: {} points", xs.len());
                let mut pts = vec![(0.0, 0.0)];
                let mut last = 0.0;
                for &x in &xs {
                    assert!(x > last && x < 1.0, "{s:?} xs not increasing in (0,1)");
                    last = x;
                    pts.push((x, s.apply(x)));
                }
                pts.push((1.0, 1.0));
                for i in 0..=10_000 {
                    let x = i as f64 / 10_000.0;
                    let k = pts.partition_point(|p| p.0 <= x).clamp(1, pts.len() - 1);
                    let (x0, y0) = pts[k - 1];
                    let (x1, y1) = pts[k];
                    let line = y0 + (y1 - y0) * (x - x0) / (x1 - x0);
                    let err = (line - s.apply(x)).abs();
                    assert!(err <= tol, "{s:?} tol {tol} x {x}: err {err}");
                }
            }
        }
    }
}
