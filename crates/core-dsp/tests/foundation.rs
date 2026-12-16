//! The foundation of the built-in effects (plug-in suite plan Task 2):
//! parameter sanitising, the ported biquad and delay line, and the ramp.

use core_dsp::dsp::{Biquad, Coeffs, DelayLine, FilterKind, LogRamp, Ramp, butterworth_qs, flush};
use core_dsp::testing::{goertzel_db, sine};
use core_dsp::{descriptor, registry, sanitize_param};

const SR: f64 = 48_000.0;

#[test]
fn sanitize_param_maps_nan_to_default_and_clamps() {
    let d = descriptor("test-gain").expect("test-gain is registered");
    let gain = &d.params[0];
    assert_eq!(gain.name, "Gain");
    assert_eq!(sanitize_param(gain, f64::NAN), gain.default);
    assert_eq!(sanitize_param(gain, f64::INFINITY), gain.max);
    assert_eq!(sanitize_param(gain, f64::NEG_INFINITY), gain.min);
    assert_eq!(sanitize_param(gain, -1e9), gain.min);
    assert_eq!(sanitize_param(gain, 1e9), gain.max);
    assert_eq!(sanitize_param(gain, -6.5), -6.5);

    let mode = &d.params[2];
    assert_eq!(mode.choices, &["A", "B", "C"]);
    assert_eq!(sanitize_param(mode, 1.6), 2.0);
    assert_eq!(sanitize_param(mode, 1.4), 1.0);
    assert_eq!(sanitize_param(mode, 7.0), 2.0);
    assert_eq!(sanitize_param(mode, -3.0), 0.0);
    assert_eq!(sanitize_param(mode, f64::NAN), mode.default);
}

#[test]
fn registry_is_ordered_by_name() {
    let names: Vec<&str> = registry().iter().map(|d| d.name).collect();
    let mut sorted = names.clone();
    sorted.sort_unstable();
    assert_eq!(names, sorted);
    assert!(names.contains(&"Test Gain"));
    assert!(core_dsp::make("no-such-unit").is_none());
    assert!(descriptor("no-such-unit").is_none());
}

#[test]
fn preset_values_fill_defaults_and_skip_read_only() {
    let d = descriptor("test-gain").expect("test-gain is registered");
    let minus_six = d
        .presets
        .iter()
        .find(|p| p.name == "Minus Six")
        .expect("Minus Six preset");
    let v = core_dsp::preset_values(d, minus_six);
    // Params 1–4; 5 (Gain Reduction) is read-only.
    assert_eq!(v, vec![(1, -6.0), (2, 1000.0), (3, 0.0), (4, 0.0)]);
}

#[test]
fn biquad_peak_reads_its_gain_at_centre() {
    let c = Coeffs::design(FilterKind::Peak, 1000.0, 1.0, 6.0, SR);
    let db = c.magnitude_db(1000.0, SR);
    assert!((db - 6.0).abs() <= 0.05, "magnitude at 1 kHz: {db}");

    // 1 s of a 1 kHz sine at −12 dBFS; measure the last 0.5 s (whole cycles).
    let x = sine(1000.0, SR, 48_000, -12.0);
    let mut bq = Biquad::new(c);
    let y: Vec<f32> = x
        .iter()
        .map(|&s| bq.process_sample(f64::from(s)) as f32)
        .collect();
    let gain = goertzel_db(&y[24_000..], 1000.0, SR) - goertzel_db(&x[24_000..], 1000.0, SR);
    assert!((gain - 6.0).abs() <= 0.1, "rendered gain at 1 kHz: {gain}");
}

#[test]
fn butterworth_hp_12db_is_3db_down_at_fc() {
    let qs = butterworth_qs(2);
    assert_eq!(qs.len(), 1);
    let c = Coeffs::design(FilterKind::HighPass, 100.0, qs[0], 0.0, SR);
    let at_fc = c.magnitude_db(100.0, SR);
    assert!((at_fc + 3.0).abs() <= 0.2, "at 100 Hz: {at_fc}");
    let at_25 = c.magnitude_db(25.0, SR);
    assert!(at_25 <= -23.0, "at 25 Hz: {at_25}");
    // The cascade for 24 dB/oct also lands at −3 dB.
    let four: f64 = butterworth_qs(4)
        .iter()
        .map(|&q| Coeffs::design(FilterKind::HighPass, 100.0, q, 0.0, SR).magnitude_db(100.0, SR))
        .sum();
    assert!((four + 3.0).abs() <= 0.2, "order 4 at 100 Hz: {four}");
}

#[test]
fn ramp_lands_exactly_on_target() {
    let target = 10f64.powf(-12.0 / 20.0) as f32;
    let frames = 960;
    let mut r = Ramp::new(1.0);
    assert!(r.is_settled());
    r.set_target(target, frames);
    assert!(!r.is_settled());
    let slope = (1.0 - f64::from(target)) / frames as f64;
    let mut prev = 1.0f32;
    for i in 0..frames {
        let v = r.next();
        assert!(v <= prev, "monotone at frame {i}: {v} after {prev}");
        let step = f64::from(prev - v);
        assert!(
            step <= slope + 1e-6,
            "step {step} at frame {i} exceeds the slope {slope}"
        );
        if i + 1 < frames {
            assert_ne!(v, target, "landed early at frame {i}");
        } else {
            assert_eq!(v, target, "frame {i} is the target exactly");
        }
        prev = v;
    }
    assert!(r.is_settled());
    assert_eq!(r.next(), target);
}

#[test]
fn cubic_read_of_an_integer_delay_is_exact() {
    let mut d = DelayLine::new(1000);
    let x = core_dsp::testing::noise(3, 500);
    for &s in &x {
        d.write(s);
    }
    // The newest sample is x[499]; 100 frames ago is x[399].
    assert_eq!(d.read_frac_cubic(100.0).to_bits(), x[399].to_bits());
    assert_eq!(d.read_frac_linear(100.0).to_bits(), x[399].to_bits());
    assert_eq!(d.read_frac_cubic(0.0).to_bits(), x[499].to_bits());
    let half = d.read_frac_linear(100.5);
    let want = (f64::from(x[399]) + f64::from(x[398])) * 0.5;
    assert!((f64::from(half) - want).abs() < 1e-6);
}

#[test]
fn flush_zeroes_tiny_and_non_finite_values() {
    assert_eq!(flush(1e-16), 0.0);
    assert_eq!(flush(-1e-16), 0.0);
    assert_eq!(flush(f64::NAN), 0.0);
    assert_eq!(flush(f64::INFINITY), 0.0);
    assert_eq!(flush(1e-14), 1e-14);
    assert_eq!(core_dsp::dsp::sanitize_sample(f32::NAN), 0.0);
    assert_eq!(core_dsp::dsp::sanitize_sample(f32::NEG_INFINITY), 0.0);
    assert_eq!(core_dsp::dsp::sanitize_sample(1e-40), 0.0);
    assert_eq!(core_dsp::dsp::sanitize_sample(0.25), 0.25);
}

#[test]
fn first_order_passes_fall_6db_per_octave() {
    // Plan Task 8 ruling: first-order sections for the 6 and 18 dB/oct
    // slopes. −3 dB at the corner, then the theoretical first-order
    // (bilinear, prewarped) magnitude an octave and two away.
    let first = |high: bool, f: f64| {
        let w = (std::f64::consts::PI * f / SR).tan();
        let wc = (std::f64::consts::PI * 1000.0 / SR).tan();
        let ratio = if high { wc / w } else { w / wc };
        -10.0 * (1.0 + ratio * ratio).log10()
    };
    for (kind, high) in [(FilterKind::HighPass1, true), (FilterKind::LowPass1, false)] {
        let c = Coeffs::design(kind, 1000.0, 0.0, 0.0, SR);
        assert_eq!((c.b2, c.a2), (0.0, 0.0), "{kind:?} is first order");
        for f in [250.0, 500.0, 1000.0, 2000.0, 4000.0] {
            let got = c.magnitude_db(f, SR);
            let want = first(high, f);
            assert!(
                (got - want).abs() <= 1e-9,
                "{kind:?} at {f} Hz: {got}, want {want}"
            );
        }
        assert!((c.magnitude_db(1000.0, SR) + 3.0103).abs() <= 1e-3);
    }
    // Order 3: one first-order section and butterworth_qs(3)'s one.
    let qs = butterworth_qs(3);
    assert_eq!(qs, &[1.0]);
    let three = Coeffs::design(FilterKind::HighPass1, 100.0, 0.0, 0.0, SR).magnitude_db(25.0, SR)
        + Coeffs::design(FilterKind::HighPass, 100.0, qs[0], 0.0, SR).magnitude_db(25.0, SR);
    assert!(three <= -35.0, "order 3 at 25 Hz: {three}");
}

#[test]
fn log_ramp_glides_evenly_in_octaves_and_lands_exactly() {
    let mut r = LogRamp::new(100.0);
    assert!(r.is_settled());
    assert_eq!(r.value(), 100.0);
    r.set_target(8000.0, 960);
    assert!(!r.is_settled());
    let mut prev = 100.0;
    for i in 1..=960u32 {
        let v = r.next();
        assert!(v > prev, "rising at frame {i}");
        // Every frame moves by the same ratio: 80^(1/960).
        let ratio = v / prev;
        let want = 80f64.powf(1.0 / 960.0);
        assert!((ratio - want).abs() <= 1e-9, "frame {i}: ratio {ratio}");
        if i == 480 {
            assert!((v - 894.427_191).abs() <= 1e-3, "midpoint {v}");
        }
        prev = v;
    }
    assert_eq!(prev, 8000.0, "lands on the target exactly");
    assert!(r.is_settled());
    assert_eq!(r.next(), 8000.0);
    // Hostile targets are ignored; settle jumps.
    r.set_target(f64::NAN, 10);
    r.set_target(-1.0, 10);
    r.set_target(0.0, 10);
    assert!(r.is_settled());
    r.set_target(50.0, 100);
    r.settle();
    assert_eq!(r.value(), 50.0);
    assert!(r.is_settled());
}
