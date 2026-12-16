//! The Compressor unit (plug-in suite spec §11.6, §13, §18, plan Task 14):
//! the static curve, ballistics, auto makeup, the key input and its
//! high-pass, mix, and the 10 ms crossfades of its structural switches.

use core_dsp::testing::{Event, noise, peak_db, prepared, render, sine};
use core_dsp::{Category, Effect, Taper, Transport, Unit, descriptor, preset_values};

const ID: &str = "compressor";
/// Every test that depends on the rate runs at each of these.
const RATES: [f64; 3] = [44_100.0, 48_000.0, 96_000.0];
const SR: f64 = 48_000.0;
const PEAK: f64 = 0.0;
const RMS: f64 = 1.0;
const OFF: f64 = 0.0;
const ON: f64 = 1.0;

type Settings<'a> = &'a [(&'a str, f64)];
type Key<'a> = Option<(&'a [f32], &'a [f32])>;

fn idx(name: &str) -> usize {
    descriptor(ID)
        .expect("compressor is registered")
        .params
        .iter()
        .position(|p| p.name == name)
        .unwrap_or_else(|| panic!("no parameter {name}"))
}

fn at(frame: usize, values: Settings) -> Vec<Event> {
    values
        .iter()
        .map(|&(name, value)| Event {
            frame,
            index: idx(name),
            value,
        })
        .collect()
}

fn run(
    fx: &mut dyn Effect,
    l: &[f32],
    r: &[f32],
    key: Key,
    events: &[Event],
) -> (Vec<f32>, Vec<f32>) {
    render(fx, l, r, key, 512, events, &Transport::default())
}

/// A fresh unit at `sr` with these settings in place (each set, then
/// `reset` lands every glide, as after a state load).
fn configured(sr: f64, values: Settings) -> Box<dyn Effect> {
    let mut fx = prepared(ID, sr);
    for &(name, v) in values {
        fx.set_param(idx(name), v);
    }
    fx.reset();
    fx
}

fn frames(secs: f64, sr: f64) -> usize {
    (secs * sr).round() as usize
}

fn lin(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

fn db(g: f64) -> f64 {
    20.0 * g.log10()
}

fn bit_equal(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
}

fn constant(v: f32, n: usize) -> Vec<f32> {
    vec![v; n]
}

/// A quarter-rate pattern `a, 0, −a, 0, …`: the peak detector sees `a`
/// every other frame, the RMS detector `a/√2`.
fn quarter_pattern(n: usize, a: f32) -> Vec<f32> {
    (0..n)
        .map(|i| match i % 4 {
            0 => a,
            2 => -a,
            _ => 0.0,
        })
        .collect()
}

/// The gain at each frame, `y/x`, where `|x| > floor`; `None` elsewhere.
fn gains(x: &[f32], y: &[f32], floor: f32) -> Vec<Option<f64>> {
    x.iter()
        .zip(y)
        .map(|(&a, &b)| (a.abs() > floor).then(|| f64::from(b) / f64::from(a)))
        .collect()
}

/// The largest move between consecutive measured gains (frames with no
/// reading are skipped).
fn worst_step(g: &[Option<f64>]) -> f64 {
    let vals: Vec<f64> = g.iter().flatten().copied().collect();
    vals.windows(2)
        .fold(0.0f64, |m, w| m.max((w[1] - w[0]).abs()))
}

/// The spec's gain computer, written out independently: the reduction in
/// dB (≤ 0) for a detector level `x` dB.
fn reduction(x: f64, threshold: f64, ratio: f64, knee: f64) -> f64 {
    let d = x - threshold;
    let slope = 1.0 / ratio - 1.0;
    if knee > 0.0 && d.abs() <= knee / 2.0 {
        slope * (d + knee / 2.0).powi(2) / (2.0 * knee)
    } else if d > 0.0 {
        slope * d
    } else {
        0.0
    }
}

// ---------------------------------------------------------------- descriptor

#[test]
fn the_descriptor_matches_the_spec_table() {
    let d = descriptor(ID).expect("compressor is registered");
    assert_eq!(d.name, "Compressor");
    assert_eq!(d.category, Category::Dynamics);
    assert!(d.key_input, "the compressor takes a key");
    assert_eq!(d.state_version, 1);
    let want: [(&str, f64, f64, f64, Taper, Unit); 11] = [
        ("Threshold", -60.0, 0.0, -20.0, Taper::Linear, Unit::Db),
        ("Ratio", 1.0, 30.0, 4.0, Taper::Log, Unit::Ratio),
        ("Knee", 0.0, 24.0, 6.0, Taper::Linear, Unit::Db),
        ("Attack", 0.01, 300.0, 10.0, Taper::Log, Unit::Ms),
        ("Release", 1.0, 3000.0, 100.0, Taper::Log, Unit::Ms),
        ("Makeup", -40.0, 40.0, 0.0, Taper::Linear, Unit::Db),
        ("Auto Makeup", 0.0, 1.0, 0.0, Taper::Linear, Unit::None),
        ("Detector", 0.0, 1.0, 0.0, Taper::Linear, Unit::None),
        ("SC High-Pass", 20.0, 500.0, 20.0, Taper::Log, Unit::Hz),
        ("Mix", 0.0, 100.0, 100.0, Taper::Linear, Unit::Percent),
        ("Gain Reduction", -40.0, 0.0, 0.0, Taper::Linear, Unit::Db),
    ];
    assert_eq!(d.params.len(), want.len());
    for (i, (p, w)) in d.params.iter().zip(want.iter()).enumerate() {
        assert_eq!(p.id, i as u32 + 1);
        assert_eq!(
            (p.name, p.min, p.max, p.default, p.taper, p.unit),
            *w,
            "param {}",
            p.id
        );
        assert!(!p.affects_latency, "{} affects latency", p.name);
    }
    assert_eq!(d.params[6].choices, &["Off", "On"]);
    assert_eq!(d.params[7].choices, &["Peak", "RMS"]);
    for p in &d.params[..10] {
        assert!(p.automatable && !p.read_only, "{} is automatable", p.name);
        if p.name != "Auto Makeup" && p.name != "Detector" {
            assert!(p.choices.is_empty(), "{} is continuous", p.name);
        }
    }
    let gr = &d.params[10];
    assert!(
        gr.read_only && !gr.automatable,
        "Gain Reduction is read-only"
    );
}

#[test]
fn presets_are_the_spec_five() {
    let d = descriptor(ID).unwrap();
    // (name, threshold, ratio, attack, release, auto makeup, mix); the
    // rest take their defaults.
    let want: [(&str, f64, f64, f64, f64, f64, f64); 5] = [
        ("Gentle Bus", -18.0, 2.0, 30.0, 200.0, ON, 100.0),
        ("Vocal", -24.0, 3.0, 5.0, 100.0, OFF, 100.0),
        ("Drum Smash", -30.0, 10.0, 1.0, 60.0, OFF, 50.0),
        ("Bass Glue", -20.0, 4.0, 20.0, 150.0, OFF, 100.0),
        ("Sidechain Pump", -30.0, 8.0, 1.0, 150.0, OFF, 100.0),
    ];
    assert_eq!(d.presets.len(), want.len());
    for (pr, (name, thr, ratio, att, rel, auto, mix)) in d.presets.iter().zip(want) {
        assert_eq!(pr.name, name);
        let v = preset_values(d, pr);
        assert_eq!(
            v,
            vec![
                (1, thr),
                (2, ratio),
                (3, 6.0),
                (4, att),
                (5, rel),
                (6, 0.0),
                (7, auto),
                (8, PEAK),
                (9, 20.0),
                (10, mix),
            ],
            "{name}"
        );
    }
}

#[test]
fn latency_is_zero() {
    for sr in RATES {
        let mut fx = configured(sr, &[("Detector", RMS), ("SC High-Pass", 300.0)]);
        assert_eq!(fx.latency(), 0, "{sr} Hz");
        let x = sine(997.0, sr, frames(0.1, sr), -6.0);
        let _ = run(fx.as_mut(), &x, &x, Some((&x, &x)), &[]);
        assert_eq!(fx.latency(), 0, "{sr} Hz after processing");
    }
}

// ------------------------------------------------------------ static curve

#[test]
fn ratio_one_is_transparent() {
    for sr in RATES {
        let n = frames(1.0, sr);
        let x: Vec<f32> = noise(11, n).iter().map(|v| v * 4.0).collect();
        let xr: Vec<f32> = noise(12, n).iter().map(|v| v * 4.0).collect();
        for detector in [PEAK, RMS] {
            for key in [None, Some((&xr[..], &x[..]))] {
                let mut fx = configured(
                    sr,
                    &[
                        ("Ratio", 1.0),
                        ("Threshold", -60.0),
                        ("Knee", 12.0),
                        ("Detector", detector),
                    ],
                );
                let (l, r) = run(fx.as_mut(), &x, &xr, key, &[]);
                for i in 0..n {
                    assert!(
                        (l[i] - x[i]).abs() <= 1e-6 && (r[i] - xr[i]).abs() <= 1e-6,
                        "{sr} Hz, detector {detector}, keyed {}: frame {i}",
                        key.is_some()
                    );
                }
                // Beyond the brief's 1e-6: the curve gives exactly no
                // reduction at 1:1, so the unit is bit-transparent.
                assert!(
                    bit_equal(&l, &x) && bit_equal(&r, &xr),
                    "{sr} Hz: bit-exact"
                );
                assert_eq!(fx.gain_reduction_db(), 0.0);
            }
        }
    }
}

#[test]
fn steady_state_gain_reduction_matches_the_curve() {
    for sr in RATES {
        let x = sine(1000.0, sr, frames(1.5, sr), -10.0);
        let mut fx = configured(
            sr,
            &[
                ("Threshold", -20.0),
                ("Ratio", 4.0),
                ("Knee", 0.0),
                ("Attack", 1.0),
                ("Release", 500.0),
                ("Makeup", 0.0),
            ],
        );
        let (l, r) = run(fx.as_mut(), &x, &x, None, &[]);
        let p = peak_db(&l[frames(1.0, sr)..]);
        assert!((p - -17.5).abs() <= 0.5, "{sr} Hz: output peak {p} dBFS");
        assert!(bit_equal(&l, &r), "{sr} Hz: one gain for both sides");
    }
}

#[test]
fn the_static_curve_matches_threshold_ratio_and_knee() {
    // Constant levels (DC, opposite signs left and right), fast ballistics:
    // the settled gain is the curve's, for both detectors (a constant's
    // RMS is its peak).
    let cases: [(f64, f64, f64); 5] = [
        (-20.0, 4.0, 0.0),
        (-20.0, 4.0, 12.0),
        (-40.0, 10.0, 24.0),
        (-6.0, 1.5, 6.0),
        (-50.0, 30.0, 3.0),
    ];
    // Hand values of the curve itself, so the test's formula is pinned too:
    // 4:1 at −20 with no knee turns 0 dBFS into −15 and −10 into −17.5; a
    // 12 dB knee at its centre gives (1/4 − 1)·6²/24 = −1.125.
    assert_eq!(reduction(0.0, -20.0, 4.0, 0.0), -15.0);
    assert_eq!(reduction(-10.0, -20.0, 4.0, 0.0), -7.5);
    assert_eq!(reduction(-20.0, -20.0, 4.0, 12.0), -1.125);
    assert_eq!(reduction(-26.0, -20.0, 4.0, 12.0), 0.0);
    assert_eq!(reduction(-14.0, -20.0, 4.0, 12.0), -4.5);
    for sr in RATES {
        for (thr, ratio, knee) in cases {
            for detector in [PEAK, RMS] {
                let mut levels: Vec<f64> = (0..=20).map(|i| -60.0 + 3.0 * f64::from(i)).collect();
                levels.extend([thr - knee / 2.0, thr, thr + knee / 2.0, thr + knee / 4.0]);
                for level in levels.into_iter().filter(|l| *l <= 0.0) {
                    let n = frames(0.25, sr);
                    let v = lin(level) as f32;
                    let x = constant(v, n);
                    let xr = constant(-v, n);
                    let mut fx = configured(
                        sr,
                        &[
                            ("Threshold", thr),
                            ("Ratio", ratio),
                            ("Knee", knee),
                            ("Attack", 0.01),
                            ("Release", 1.0),
                            ("Detector", detector),
                        ],
                    );
                    let (l, r) = run(fx.as_mut(), &x, &xr, None, &[]);
                    let got = db(f64::from(l[n - 1]) / f64::from(v));
                    let want = reduction(level, thr, ratio, knee);
                    assert!(
                        (got - want).abs() <= 0.01,
                        "{sr} Hz, {thr}/{ratio}:1/knee {knee}, detector {detector}: \
                         {level} dBFS in, {got} dB applied, want {want}"
                    );
                    assert_eq!(l[n - 1], -r[n - 1], "linked");
                    let gr = f64::from(fx.gain_reduction_db());
                    assert!(gr <= 0.0, "gain reduction reads 0 or below: {gr}");
                }
            }
        }
    }
}

// -------------------------------------------------------------- ballistics

#[test]
fn attack_and_release_follow_their_time_constants() {
    // A step from −40 dBFS to 0 dBFS and back, into −20/20:1 with no knee:
    // the full reduction is −19 dB. After one attack time constant 63.2 %
    // of it is applied; one release time constant after the drop, 36.8 %
    // remains (one-pole ballistics on the gain in dB).
    let full = reduction(0.0, -20.0, 20.0, 0.0);
    assert_eq!(full, -19.0);
    for sr in RATES {
        for (attack, release) in [(1.0, 50.0), (10.0, 300.0)] {
            let up = frames(0.1, sr);
            let down = up + frames(1.0, sr);
            let n = down + frames(2.0, sr);
            let x: Vec<f32> = (0..n)
                .map(|i| if (up..down).contains(&i) { 1.0 } else { 0.01 })
                .collect();
            let mut fx = configured(
                sr,
                &[
                    ("Threshold", -20.0),
                    ("Ratio", 20.0),
                    ("Knee", 0.0),
                    ("Attack", attack),
                    ("Release", release),
                ],
            );
            let (l, _) = run(fx.as_mut(), &x, &x, None, &[]);
            let g = |i: usize| db(f64::from(l[i]) / f64::from(x[i]));
            assert_eq!(g(up - 1), 0.0, "{sr} Hz: unity before the step");
            let tau_a = frames(attack * 0.001, sr);
            let a = g(up + tau_a - 1) / full;
            assert!(
                (a - 0.632).abs() <= 0.01,
                "{sr} Hz, attack {attack} ms: {a} of the reduction after one time constant"
            );
            assert!(
                (g(down - 1) - full).abs() <= 0.01,
                "{sr} Hz: settled at {}",
                g(down - 1)
            );
            let tau_r = frames(release * 0.001, sr);
            let rel = g(down + tau_r - 1) / full;
            assert!(
                (rel - 0.368).abs() <= 0.01,
                "{sr} Hz, release {release} ms: {rel} of the reduction left after one time constant"
            );
        }
    }
}

#[test]
fn a_steady_tone_does_not_pump() {
    // A peak detector on a sine re-triggers twice a cycle; between peaks
    // the gain releases. The design's ripple is the release's drift over
    // half a cycle; the RMS detector's is smaller. Nothing beyond that.
    for sr in RATES {
        for freq in [100.0, 1000.0] {
            for detector in [PEAK, RMS] {
                let n = frames(1.0, sr);
                let x = sine(freq, sr, n, -10.0);
                let mut fx = configured(sr, &[("Detector", detector), ("Knee", 0.0)]);
                let (l, _) = run(fx.as_mut(), &x, &x, None, &[]);
                let from = frames(0.5, sr);
                let g: Vec<f64> = gains(&x[from..], &l[from..], lin(-16.0) as f32)
                    .into_iter()
                    .flatten()
                    .collect();
                let (lo, hi) = g
                    .iter()
                    .fold((f64::MAX, f64::MIN), |(a, b), &v| (a.min(v), b.max(v)));
                let spread = db(hi / lo);
                // −10 dBFS into −20/4:1: 7.5 dB of reduction, released at
                // 100 ms for half a cycle.
                let drift = 7.5 * (1.0 - (-(0.5 / freq) / 0.1f64).exp());
                assert!(
                    spread <= drift + 0.05,
                    "{sr} Hz, {freq} Hz, detector {detector}: the gain moves {spread} dB \
                     within a steady tone (design ripple {drift} dB)"
                );
                // And the level sits where the curve says: the peak
                // detector reads −10 dBFS (7.5 dB of reduction), the RMS one
                // 3 dB less (5.24 dB).
                let want = if detector == PEAK {
                    -7.5
                } else {
                    -0.75 * (10.0 - 3.0103)
                };
                let mid = db((hi * lo).sqrt());
                assert!(
                    (mid - want).abs() <= 1.0 + drift,
                    "{sr} Hz, {freq} Hz, detector {detector}: gain {mid} dB"
                );
            }
        }
    }
}

// ------------------------------------------------------ makeup, mix, gains

#[test]
fn auto_makeup_adds_its_formula() {
    // −0.5 · threshold · (1 − 1/ratio): −20 and 4:1 give +7.5 dB; −60 and
    // 30:1 give +29 dB. Makeup adds on top.
    for sr in RATES {
        for (thr, ratio, makeup, want) in [
            (-20.0, 4.0, 0.0, 7.5),
            (-60.0, 30.0, 0.0, 29.0),
            (-20.0, 4.0, -3.0, 4.5),
        ] {
            let n = frames(0.3, sr);
            let x = sine(997.0, sr, n, -100.0);
            let mut fx = configured(
                sr,
                &[
                    ("Threshold", thr),
                    ("Ratio", ratio),
                    ("Makeup", makeup),
                    ("Auto Makeup", ON),
                ],
            );
            let (l, _) = run(fx.as_mut(), &x, &x, None, &[]);
            let g = peak_db(&l) - peak_db(&x);
            assert!(
                (g - want).abs() <= 0.1,
                "{sr} Hz, {thr}/{ratio}:1, makeup {makeup}: +{g} dB, want +{want}"
            );
            assert_eq!(fx.gain_reduction_db(), 0.0, "makeup is not reduction");
        }
        // Off adds nothing.
        let x = sine(997.0, sr, frames(0.3, sr), -100.0);
        let mut fx = configured(sr, &[("Auto Makeup", OFF)]);
        let (l, _) = run(fx.as_mut(), &x, &x, None, &[]);
        assert!(
            bit_equal(&l, &x),
            "{sr} Hz: below the knee with no makeup is unity"
        );
    }
}

#[test]
fn makeup_glides_over_twenty_ms() {
    for sr in RATES {
        let n = frames(0.3, sr);
        let x = constant(0.01, n);
        let mut fx = configured(sr, &[]);
        let ev = at(1000, &[("Makeup", 12.0)]);
        let (l, _) = run(fx.as_mut(), &x, &x, None, &ev);
        let ramp = frames(0.02, sr);
        let want = 0.01 * lin(12.0);
        let landed = f64::from(l[1000 + ramp - 1]);
        assert!(
            (landed / want - 1.0).abs() <= 1e-6,
            "{sr} Hz: landed at {landed}, want {want}"
        );
        assert!(
            f64::from(l[1000 + ramp - 2]) < want * (1.0 - 1e-4),
            "{sr} Hz: still gliding a frame before"
        );
        assert_eq!(l[999], 0.01, "{sr} Hz: untouched before the event");
        let slope = (want - 0.01) / ramp as f64;
        for w in l[999..].windows(2) {
            assert!(
                f64::from(w[1] - w[0]) <= slope + 1e-6,
                "{sr} Hz: zipper {}",
                w[1] - w[0]
            );
        }
        assert!(l[1000 + ramp..].iter().all(|&v| v == l[1000 + ramp - 1]));
    }
}

#[test]
fn mix_zero_is_the_dry_signal() {
    for sr in RATES {
        let n = frames(0.5, sr);
        let x: Vec<f32> = noise(21, n).iter().map(|v| v * 4.0).collect();
        let xr: Vec<f32> = noise(22, n).iter().map(|v| v * 4.0).collect();
        for key in [None, Some((&xr[..], &x[..]))] {
            let mut fx = configured(
                sr,
                &[
                    ("Threshold", -50.0),
                    ("Ratio", 30.0),
                    ("Makeup", 12.0),
                    ("Mix", 0.0),
                ],
            );
            let (l, r) = run(fx.as_mut(), &x, &xr, key, &[]);
            assert!(
                bit_equal(&l, &x) && bit_equal(&r, &xr),
                "{sr} Hz, keyed {}: Mix 0 is the dry signal",
                key.is_some()
            );
            // It still meters: the detector runs.
            assert!(fx.gain_reduction_db() < -10.0, "{sr} Hz: meters at Mix 0");
        }
    }
}

#[test]
fn mix_blends_dry_and_compressed_and_glides() {
    for sr in RATES {
        let n = frames(0.5, sr);
        let x: Vec<f32> = noise(31, n).iter().map(|v| v * 2.0).collect();
        let set = [("Threshold", -30.0), ("Ratio", 8.0)];
        let mut wet_fx = configured(sr, &set);
        let (w, _) = run(wet_fx.as_mut(), &x, &x, None, &[]);
        let mut half = configured(sr, &[set[0], set[1], ("Mix", 50.0)]);
        let (h, _) = run(half.as_mut(), &x, &x, None, &[]);
        for i in 0..n {
            let want = f64::from(x[i]) + (f64::from(w[i]) - f64::from(x[i])) * 0.5;
            assert!(
                (f64::from(h[i]) - want).abs() <= 1e-6,
                "{sr} Hz: frame {i}: {} vs {want}",
                h[i]
            );
        }
        // From 100 to 0 the mix glides 20 ms and lands on the dry signal.
        let f = frames(0.2, sr);
        let ramp = frames(0.02, sr);
        let mut fx = configured(sr, &set);
        let (y, _) = run(fx.as_mut(), &x, &x, None, &at(f, &[("Mix", 0.0)]));
        assert!(bit_equal(&y[..f], &w[..f]), "{sr} Hz: wet before");
        assert!(
            bit_equal(&y[f + ramp - 1..], &x[f + ramp - 1..]),
            "{sr} Hz: dry once landed"
        );
        // The (ramp/2)-th frame of the glide: the mix is exactly 0.5.
        let k = f + ramp / 2 - 1;
        let mid = f64::from(x[k]) + (f64::from(w[k]) - f64::from(x[k])) * 0.5;
        assert!(
            (f64::from(y[k]) - mid).abs() <= 1e-6,
            "{sr} Hz: half way through the glide"
        );
    }
}

#[test]
fn max_gain_bounds_the_measured_response() {
    // Makeup +40 and auto makeup at −60/30:1 (+29) stack to +69 dB on a
    // signal under the knee; the compressor itself only reduces.
    let d = descriptor(ID).unwrap();
    assert_eq!(d.max_gain_db, 69.0);
    for sr in RATES {
        let n = frames(0.3, sr);
        let x = sine(997.0, sr, n, -110.0);
        let mut fx = configured(
            sr,
            &[
                ("Makeup", 40.0),
                ("Auto Makeup", ON),
                ("Threshold", -60.0),
                ("Ratio", 30.0),
                ("Knee", 0.0),
            ],
        );
        let (l, _) = run(fx.as_mut(), &x, &x, None, &[]);
        let gain = peak_db(&l) - peak_db(&x);
        assert!(gain <= f64::from(d.max_gain_db) + 1e-3, "{sr} Hz: {gain}");
        assert!(gain >= f64::from(d.max_gain_db) - 0.1, "{sr} Hz: {gain}");
    }
}

#[test]
fn gain_reduction_reads_back() {
    for sr in RATES {
        let n = frames(0.5, sr);
        let x = sine(997.0, sr, n, -10.0);
        // The steady-state test's fast attack and slow release, so the
        // envelope sits on the curve.
        let mut fx = configured(sr, &[("Knee", 0.0), ("Attack", 1.0), ("Release", 500.0)]);
        let _ = run(fx.as_mut(), &x, &x, None, &[]);
        let gr = fx.gain_reduction_db();
        // −10 into −20/4:1: 7.5 dB.
        assert!((-8.0..=-7.0).contains(&gr), "{sr} Hz: {gr}");
        let q = sine(997.0, sr, n, -40.0);
        let mut fx = configured(sr, &[]);
        let _ = run(fx.as_mut(), &q, &q, None, &[]);
        assert_eq!(fx.gain_reduction_db(), 0.0, "{sr} Hz: none below threshold");
    }
    // Absurd drive reads within the row's −40…0.
    let x = constant(1.0e6, frames(0.2, SR));
    let mut fx = configured(SR, &[("Threshold", -60.0), ("Ratio", 30.0)]);
    let (l, _) = run(fx.as_mut(), &x, &x, None, &[]);
    assert_eq!(fx.gain_reduction_db(), -40.0);
    assert!(l.iter().all(|v| v.is_finite()));
}

#[test]
fn the_read_only_row_takes_no_value() {
    let n = frames(0.3, SR);
    let x = sine(997.0, SR, n, -3.0);
    let mut a = configured(SR, &[]);
    let (want, _) = run(a.as_mut(), &x, &x, None, &[]);
    let mut b = configured(SR, &[]);
    let (got, _) = run(
        b.as_mut(),
        &x,
        &x,
        None,
        &at(1000, &[("Gain Reduction", -40.0)]),
    );
    assert!(bit_equal(&want, &got));
}

#[test]
fn both_sides_get_one_gain_from_the_louder() {
    for sr in RATES {
        let n = frames(0.5, sr);
        let loud = sine(997.0, sr, n, -6.0);
        let quiet = sine(331.0, sr, n, -40.0);
        // The input on one side only, then the key on one side only.
        let cases: [(&[f32], &[f32], Key); 3] = [
            (&loud, &quiet, None),
            (&quiet, &loud, None),
            (&quiet, &quiet, Some((&quiet[..], &loud[..]))),
        ];
        for (case, (xl, xr, key)) in cases.into_iter().enumerate() {
            let mut fx = configured(sr, &[]);
            let (l, r) = run(fx.as_mut(), xl, xr, key, &[]);
            let gl = gains(xl, &l, 1e-4);
            let gr = gains(xr, &r, 1e-4);
            let mut checked = 0;
            for (i, (a, b)) in gl.iter().zip(&gr).enumerate() {
                if let (Some(a), Some(b)) = (a, b) {
                    assert!(
                        (a - b).abs() <= 1e-4 * a.abs(),
                        "{sr} Hz, case {case}: frame {i}: {a} vs {b}"
                    );
                    checked += 1;
                }
            }
            assert!(checked > n / 2, "{sr} Hz, case {case}: {checked} frames");
            assert!(
                fx.gain_reduction_db() < -5.0,
                "{sr} Hz, case {case}: compressed"
            );
        }
    }
}

#[test]
fn silence_after_a_loud_burst_decays_to_exactly_zero() {
    for sr in RATES {
        for detector in [PEAK, RMS] {
            let burst = frames(0.3, sr);
            let n = burst + frames(1.0, sr);
            let mut x: Vec<f32> = noise(3, n).iter().map(|v| v * 4.0).collect();
            let mut xr: Vec<f32> = noise(4, n).iter().map(|v| v * 4.0).collect();
            for v in x[burst..].iter_mut().chain(xr[burst..].iter_mut()) {
                *v = 0.0;
            }
            let mut fx = configured(
                sr,
                &[
                    ("Detector", detector),
                    ("Makeup", 20.0),
                    ("Auto Makeup", ON),
                    ("SC High-Pass", 200.0),
                    ("Mix", 60.0),
                ],
            );
            let (l, r) = run(fx.as_mut(), &x, &xr, None, &[]);
            assert!(l[burst - 1] != 0.0);
            for i in burst..n {
                assert!(
                    l[i] == 0.0 && r[i] == 0.0,
                    "{sr} Hz, detector {detector}: frame {i} is {} {}",
                    l[i],
                    r[i]
                );
            }
            // The meter's envelope flushes to exactly 0 too.
            let z = constant(0.0, frames(5.0, sr));
            let _ = run(fx.as_mut(), &z, &z, None, &[]);
            assert_eq!(
                fx.gain_reduction_db(),
                0.0,
                "{sr} Hz, detector {detector}: the reduction settles at exactly 0"
            );
        }
    }
}

// --------------------------------------------------------------------- key

#[test]
fn no_key_means_the_input_drives_the_detector() {
    // An unrouted key is passed as None and must act as no key at all, not
    // as a silent key: a loud input still compresses itself.
    for sr in RATES {
        let n = frames(0.5, sr);
        let x = sine(997.0, sr, n, -6.0);
        let mut fx = configured(sr, &[]);
        let (l, _) = run(fx.as_mut(), &x, &x, None, &[]);
        let g = peak_db(&l[frames(0.3, sr)..]) - peak_db(&x);
        assert!(g <= -5.0, "{sr} Hz: {g} dB with no key");
        // A silent key, by contrast, would leave it alone.
        let z = constant(0.0, n);
        let mut fx = configured(sr, &[]);
        let (l, _) = run(fx.as_mut(), &x, &x, Some((&z, &z)), &[]);
        assert!(
            bit_equal(&l, &x),
            "{sr} Hz: a silent key drives no reduction"
        );
    }
}

#[test]
fn the_key_drives_the_detector_when_given() {
    for sr in RATES {
        let n = frames(1.0, sr);
        let x = sine(997.0, sr, n, -30.0);
        let k = sine(211.0, sr, n, 0.0);
        let mut fx = configured(sr, &[]);
        let (l, _) = run(fx.as_mut(), &x, &x, Some((&k, &k)), &[]);
        let from = frames(0.5, sr);
        let g = peak_db(&l[from..]) - peak_db(&x[from..]);
        assert!(g <= -10.0, "{sr} Hz: {g} dB with the key");
        assert!(fx.gain_reduction_db() <= -10.0);
        let mut fx = configured(sr, &[]);
        let (l, _) = run(fx.as_mut(), &x, &x, None, &[]);
        assert!(bit_equal(&l, &x), "{sr} Hz: no reduction without the key");
        assert_eq!(fx.gain_reduction_db(), 0.0);
    }
}

#[test]
fn removing_the_key_returns_to_internal_detection() {
    for sr in RATES {
        let n = frames(1.0, sr);
        let x = sine(997.0, sr, 2 * n, -30.0);
        let k = sine(211.0, sr, n, 0.0);
        let mut fx = configured(sr, &[]);
        let (a, _) = run(fx.as_mut(), &x[..n], &x[..n], Some((&k, &k)), &[]);
        let ducked = peak_db(&a[n / 2..]) - peak_db(&x[n / 2..n]);
        assert!(ducked <= -10.0, "{sr} Hz: ducked {ducked} dB under the key");
        let (b, _) = run(fx.as_mut(), &x[n..], &x[n..], None, &[]);
        // Release 100 ms + 50 ms.
        let back = frames(0.15, sr);
        for (i, g) in gains(&x[n + back..], &b[back..], lin(-40.0) as f32)
            .into_iter()
            .enumerate()
        {
            if let Some(g) = g {
                assert!(
                    db(g).abs() <= 0.1,
                    "{sr} Hz: {} dB at {} ms after the key left",
                    db(g),
                    (back + i) as f64 * 1000.0 / sr
                );
            }
        }
    }
}

#[test]
fn sc_high_pass_ignores_low_key_content() {
    for sr in RATES {
        let n = frames(1.0, sr);
        let x = sine(997.0, sr, n, -30.0);
        let k = sine(40.0, sr, n, 0.0);
        let from = frames(0.5, sr);
        let mut fx = configured(sr, &[("SC High-Pass", 300.0)]);
        let (l, _) = run(fx.as_mut(), &x, &x, Some((&k, &k)), &[]);
        let g = peak_db(&l[from..]) - peak_db(&x[from..]);
        assert!(g >= -2.0, "{sr} Hz: {g} dB with the high-pass at 300 Hz");
        let mut fx = configured(sr, &[("SC High-Pass", 20.0)]);
        let (l, _) = run(fx.as_mut(), &x, &x, Some((&k, &k)), &[]);
        let g = peak_db(&l[from..]) - peak_db(&x[from..]);
        assert!(g <= -10.0, "{sr} Hz: {g} dB with the high-pass off");
    }
}

#[test]
fn sc_high_pass_also_filters_the_internal_detector() {
    for sr in RATES {
        let n = frames(1.0, sr);
        let x = sine(40.0, sr, n, -6.0);
        let from = frames(0.5, sr);
        let mut fx = configured(sr, &[("SC High-Pass", 300.0)]);
        let (l, _) = run(fx.as_mut(), &x, &x, None, &[]);
        let g = peak_db(&l[from..]) - peak_db(&x[from..]);
        assert!(g >= -2.0, "{sr} Hz: {g} dB with the high-pass at 300 Hz");
        let mut fx = configured(sr, &[]);
        let (l, _) = run(fx.as_mut(), &x, &x, None, &[]);
        let g = peak_db(&l[from..]) - peak_db(&x[from..]);
        assert!(g <= -5.0, "{sr} Hz: {g} dB with the high-pass off");
    }
}

// ---------------------------------------------------- structural switches

#[test]
fn switching_the_detector_crossfades_over_ten_ms() {
    // The quarter-rate pattern reads 0 dBFS on the peak detector and −3 dB
    // on the RMS one, so the two gains differ by about 2.9 dB. Both
    // detectors always run; the switch glides the gain linearly between
    // them over 10 ms.
    for sr in RATES {
        let n = frames(1.0, sr);
        let x = quarter_pattern(n, 1.0);
        let set = [
            ("Threshold", -40.0),
            ("Ratio", 30.0),
            ("Knee", 0.0),
            ("Attack", 10.0),
            ("Release", 3000.0),
        ];
        let mut fx = configured(sr, &set);
        let to_rms = frames(0.4, sr);
        let to_peak = frames(0.7, sr);
        let mut ev = at(to_rms, &[("Detector", RMS)]);
        ev.extend(at(to_peak, &[("Detector", PEAK)]));
        let (l, _) = run(fx.as_mut(), &x, &x, None, &ev);
        let g = gains(&x, &l, 0.5);
        let fade = frames(0.01, sr);
        let g_peak = g[to_rms - 4].unwrap();
        let g_rms = g[to_peak - 4].unwrap();
        let delta = g_rms - g_peak;
        assert!(db(g_rms / g_peak) > 2.5, "{sr} Hz: {g_peak} vs {g_rms}");
        // No click: measured every other frame, the gain moves at most two
        // frames' share of the fade.
        let worst = worst_step(&g[frames(0.3, sr)..]);
        assert!(
            worst <= 2.0 * delta / fade as f64 * 1.05,
            "{sr} Hz: step {worst}, fade step {}",
            delta / fade as f64
        );
        // Still moving half way, landed by 10 ms (each detector was warm).
        let mid = g[to_rms + fade / 2 - (fade / 2) % 2].unwrap();
        assert!(
            (mid - g_peak).abs() > delta / 4.0 && (g_rms - mid).abs() > delta / 4.0,
            "{sr} Hz: mid-fade {mid}"
        );
        for v in g[to_rms + fade..to_peak].iter().flatten() {
            assert!(
                (v / g_rms - 1.0).abs() < 1e-3,
                "{sr} Hz: RMS {v} vs {g_rms}"
            );
        }
        for v in g[to_peak + fade..].iter().flatten() {
            assert!(
                (v / g_peak - 1.0).abs() < 1e-3,
                "{sr} Hz: peak {v} vs {g_peak}"
            );
        }
    }
}

#[test]
fn the_key_arriving_and_leaving_crossfades_over_ten_ms() {
    // The input, a constant under the threshold (unity on its own, and
    // every frame measurable); a 0 dBFS key with a near-instant attack ducks
    // it 15 dB. Its departure glides linearly over 10 ms from one warm path
    // to the other. On arrival the key paths were fed silence, so the fade
    // carries their own (near-instant) attack: at most a few fade steps a
    // frame, never the whole 15 dB at once.
    for sr in RATES {
        let part = frames(0.3, sr);
        let x = constant(lin(-30.0) as f32, 3 * part);
        let k = constant(1.0, part);
        let mut fx = configured(sr, &[("Knee", 0.0), ("Attack", 0.01), ("Release", 3000.0)]);
        let fade = frames(0.01, sr);
        let (a, _) = run(fx.as_mut(), &x[..part], &x[..part], None, &[]);
        let (b, _) = run(
            fx.as_mut(),
            &x[part..2 * part],
            &x[part..2 * part],
            Some((&k, &k)),
            &[],
        );
        let (c, _) = run(fx.as_mut(), &x[2 * part..], &x[2 * part..], None, &[]);
        let y: Vec<f32> = [a, b, c].concat();
        let g = gains(&x, &y, lin(-40.0) as f32);
        let ducked = lin(-15.0);
        let delta = 1.0 - ducked;
        for (what, from, bound) in [("arrival", part, 3.0), ("departure", 2 * part, 1.01)] {
            let window = &g[from - 50..from + fade + 50];
            let worst = worst_step(window);
            assert!(
                worst <= bound * delta / fade as f64 + 1e-7,
                "{sr} Hz, {what}: step {worst}, fade step {}",
                delta / fade as f64
            );
            // Still on the way at a third of the fade.
            let third = g[from + fade / 3..from + fade / 3 + 20]
                .iter()
                .flatten()
                .copied()
                .next()
                .unwrap();
            assert!(
                (third - 1.0).abs() > 0.1 * delta && (third - ducked).abs() > 0.1 * delta,
                "{sr} Hz, {what}: {third} a third of the way"
            );
        }
        // Landed: ducked under the key, unity after it.
        for v in g[part + fade + 20..2 * part].iter().flatten() {
            assert!((v / ducked - 1.0).abs() < 1e-3, "{sr} Hz: ducked {v}");
        }
        for v in g[2 * part + fade..].iter().flatten() {
            assert!((v - 1.0).abs() < 1e-6, "{sr} Hz: back to unity {v}");
        }
    }
}

#[test]
fn turning_the_sc_high_pass_off_crossfades_the_detector() {
    // A DC key is all below any high-pass: with the filter on it drives
    // nothing; turning the filter off fades the raw key in over 10 ms, so
    // even a near-instant attack ducks over that time, not in one frame.
    for sr in RATES {
        let n = frames(0.6, sr);
        // A constant input under the threshold: every frame measurable.
        let x = constant(lin(-30.0) as f32, n);
        let k = constant(1.0, n);
        let mut fx = configured(
            sr,
            &[
                ("SC High-Pass", 300.0),
                ("Knee", 0.0),
                ("Attack", 0.01),
                // Fast, so the filter's onset transient is long released by
                // the switch (a rising level never releases anyway).
                ("Release", 1.0),
            ],
        );
        let f = frames(0.3, sr);
        let (y, _) = run(
            fx.as_mut(),
            &x,
            &x,
            Some((&k, &k)),
            &at(f, &[("SC High-Pass", 20.0)]),
        );
        let g = gains(&x, &y, lin(-40.0) as f32);
        for v in g[frames(0.2, sr)..f].iter().flatten() {
            assert!(
                (v - 1.0).abs() < 1e-3,
                "{sr} Hz: filtered key drives nothing: {v}"
            );
        }
        let worst = worst_step(&g[f - 50..]);
        assert!(worst <= 0.05, "{sr} Hz: step {worst}");
        let end = g[n - 1].unwrap_or(g[n - 2].unwrap_or(0.0));
        assert!(
            (db(end) - -15.0).abs() < 0.1,
            "{sr} Hz: ducked to {} dB",
            db(end)
        );
    }
}

#[test]
fn two_switches_on_one_frame_keep_the_playing_path() {
    for sr in RATES {
        let n = frames(0.6, sr);
        let x: Vec<f32> = noise(41, n).iter().map(|v| v * 3.0).collect();
        let xr: Vec<f32> = noise(42, n).iter().map(|v| v * 3.0).collect();
        let k = sine(61.0, sr, n, -3.0);
        let f = frames(0.3, sr);
        let switches: [(&str, f64, f64); 3] = [
            ("Detector", PEAK, RMS),
            ("SC High-Pass", 20.0, 250.0),
            ("Auto Makeup", OFF, ON),
        ];
        for (name, a, b) in switches {
            for (start, other) in [(a, b), (b, a)] {
                for key in [None, Some((&k[..], &k[..]))] {
                    let set = [("Threshold", -30.0), ("Attack", 0.5), (name, start)];
                    let mut plain = configured(sr, &set);
                    let (wl, wr) = run(plain.as_mut(), &x, &xr, key, &[]);
                    let mut ev = at(f, &[(name, other)]);
                    ev.extend(at(f, &[(name, start)]));
                    let mut twice = configured(sr, &set);
                    let (gl, gr) = run(twice.as_mut(), &x, &xr, key, &ev);
                    assert!(
                        bit_equal(&wl, &gl) && bit_equal(&wr, &gr),
                        "{sr} Hz: {name} {start} → {other} → {start} on one frame \
                         (keyed {}) changed the output",
                        key.is_some()
                    );
                }
            }
        }
    }
}

// ------------------------------------------------------------- invariance

#[test]
fn output_is_identical_for_every_block_size_with_switches_and_keys() {
    for sr in RATES {
        let n = frames(1.0, sr);
        let x: Vec<f32> = noise(51, n).iter().map(|v| v * 2.0).collect();
        let xr: Vec<f32> = noise(52, n).iter().map(|v| v * 2.0).collect();
        let k = sine(80.0, sr, n, 0.0);
        let mut ev = at(frames(0.1, sr), &[("Threshold", -35.0), ("Detector", RMS)]);
        ev.extend(at(
            frames(0.2, sr),
            &[("SC High-Pass", 150.0), ("Auto Makeup", ON)],
        ));
        ev.extend(at(
            frames(0.2, sr) + 5,
            &[("Detector", PEAK), ("Mix", 70.0)],
        ));
        ev.extend(at(
            frames(0.7, sr),
            &[("SC High-Pass", 20.0), ("Makeup", -6.0)],
        ));
        let split = frames(0.5, sr);
        let mut want: Option<(Vec<f32>, Vec<f32>)> = None;
        for block in [1, 7, 64, 512, 4096] {
            let mut fx = configured(sr, &[]);
            let t = Transport::default();
            let (a, ar) = render(
                fx.as_mut(),
                &x[..split],
                &xr[..split],
                Some((&k[..split], &k[..split])),
                block,
                &ev,
                &t,
            );
            let later: Vec<Event> = ev
                .iter()
                .filter(|e| e.frame >= split)
                .map(|e| Event {
                    frame: e.frame - split,
                    ..*e
                })
                .collect();
            let (b, br) = render(
                fx.as_mut(),
                &x[split..],
                &xr[split..],
                None,
                block,
                &later,
                &t,
            );
            let got = ([a, b].concat(), [ar, br].concat());
            match &want {
                None => want = Some(got),
                Some(w) => assert!(
                    bit_equal(&w.0, &got.0) && bit_equal(&w.1, &got.1),
                    "{sr} Hz: block {block} differs"
                ),
            }
        }
    }
}

#[test]
fn reset_clears_every_state() {
    let n = frames(0.5, SR);
    let x: Vec<f32> = noise(61, n).iter().map(|v| v * 3.0).collect();
    let xr: Vec<f32> = noise(62, n).iter().map(|v| v * 3.0).collect();
    let set = [
        ("Detector", RMS),
        ("SC High-Pass", 120.0),
        ("Auto Makeup", ON),
    ];
    // Both the input's and the key's detectors: run after reset without
    // and with a key.
    for key in [None, Some((&xr[..], &x[..]))] {
        let mut fresh = configured(SR, &set);
        let (wl, wr) = run(fresh.as_mut(), &x, &xr, key, &[]);
        let mut used = configured(SR, &set);
        let _ = run(used.as_mut(), &xr, &x, Some((&x, &xr)), &[]);
        used.reset();
        let (gl, gr) = run(used.as_mut(), &x, &xr, key, &[]);
        assert!(
            bit_equal(&wl, &gl) && bit_equal(&wr, &gr),
            "keyed {}",
            key.is_some()
        );
        assert_eq!(used.gain_reduction_db(), fresh.gain_reduction_db());
    }
}
