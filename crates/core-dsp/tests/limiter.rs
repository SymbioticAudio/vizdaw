//! The Limiter unit (plug-in suite spec §11.5, §18, plan Task 13) and its
//! true-peak interpolator (`core_dsp::dsp::true_peak`).

use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

use core_dsp::dsp::{Interpolator, PolyphaseBank, TAPS_PER_PHASE, true_peak_factor};
use core_dsp::testing::{Event, impulse, noise, peak_db, prepared, render, sine};
use core_dsp::{Category, Effect, Taper, Transport, Unit, descriptor, preset_values};

const ID: &str = "limiter";
/// Every test that depends on the rate runs at each of these.
const RATES: [f64; 3] = [44_100.0, 48_000.0, 96_000.0];
const SR: f64 = 48_000.0;
const OFF: f64 = 0.0;
const ON: f64 = 1.0;

type Settings<'a> = &'a [(&'a str, f64)];

fn idx(name: &str) -> usize {
    descriptor(ID)
        .expect("limiter is registered")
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

fn run(fx: &mut dyn Effect, l: &[f32], r: &[f32], events: &[Event]) -> (Vec<f32>, Vec<f32>) {
    render(fx, l, r, None, 512, events, &Transport::default())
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

fn bit_equal(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
}

/// A sine at a quarter of the rate, phase 45°: every sample sits at
/// ±0.707 of the peak, so its true peak is 3 dB above its sample peak.
fn quarter_rate_sine(n: usize, peak_db: f64) -> Vec<f32> {
    let a = lin(peak_db);
    (0..n)
        .map(|i| (a * (FRAC_PI_2 * i as f64 + FRAC_PI_4).sin()) as f32)
        .collect()
}

/// An independent 4× true-peak estimate in dBFS: windowed-sinc
/// interpolation in `f64` with 64 taps either side (a Blackman window),
/// over `buf[from..len − 64]` (the end is cut so the kernel is whole). Not
/// the unit's interpolator.
fn true_peak_db_4x(buf: &[f32], from: usize) -> f64 {
    const HALF: i64 = 64;
    let n = buf.len() as i64;
    let mut peak = 0.0f64;
    for i in from as i64..(n - HALF) {
        peak = peak.max(f64::from(buf[i as usize]).abs());
        for k in 1..4 {
            let t = i as f64 + k as f64 / 4.0;
            let mut v = 0.0;
            for j in (i - HALF + 1)..=(i + HALF) {
                if j < 0 || j >= n {
                    continue;
                }
                let d = t - j as f64;
                let sinc = (PI * d).sin() / (PI * d);
                let w = {
                    let u = (d + HALF as f64) / (2.0 * HALF as f64);
                    0.42 - 0.5 * (2.0 * PI * u).cos() + 0.08 * (4.0 * PI * u).cos()
                };
                v += f64::from(buf[j as usize]) * sinc * w;
            }
            peak = peak.max(v.abs());
        }
    }
    20.0 * peak.log10()
}

/// The gain the unit applied at each output frame, where the input that
/// frame carries (`x[n − latency]`) is louder than `floor`; `None`
/// elsewhere.
fn gains(x: &[f32], y: &[f32], lat: usize, floor: f32) -> Vec<Option<f64>> {
    (0..y.len())
        .map(|n| {
            let xi = *x.get(n.checked_sub(lat)?)?;
            (xi.abs() > floor).then(|| f64::from(y[n]) / f64::from(xi))
        })
        .collect()
}

/// The gain at every output frame `n ≥ lat` (`y[n] / x[n − lat]`); NaN
/// before the latency. For signals with no small samples.
fn out_gains(x: &[f32], y: &[f32], lat: usize) -> Vec<f64> {
    (0..y.len())
        .map(|n| match n.checked_sub(lat) {
            Some(i) => f64::from(y[n]) / f64::from(x[i]),
            None => f64::NAN,
        })
        .collect()
}

// ---------------------------------------------------------------- descriptor

#[test]
fn the_descriptor_matches_the_spec_table() {
    let d = descriptor(ID).expect("limiter is registered");
    assert_eq!(d.name, "Limiter");
    assert_eq!(d.category, Category::Dynamics);
    assert!(!d.key_input);
    assert_eq!(d.state_version, 1);
    let want: [(&str, f64, f64, f64, Taper, Unit); 5] = [
        ("Input Gain", 0.0, 24.0, 0.0, Taper::Linear, Unit::Db),
        ("Ceiling", -24.0, 0.0, -1.0, Taper::Linear, Unit::Db),
        ("Release", 1.0, 1000.0, 60.0, Taper::Log, Unit::Ms),
        ("True Peak", 0.0, 1.0, 1.0, Taper::Linear, Unit::None),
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
        // No setting changes the latency (spec §11.5: True Peak never
        // restarts the unit).
        assert!(!p.affects_latency, "{} affects latency", p.name);
    }
    assert_eq!(d.params[3].choices, &["Off", "On"]);
    let gr = &d.params[4];
    assert!(
        gr.read_only && !gr.automatable,
        "Gain Reduction is read-only"
    );
    for p in &d.params[..4] {
        assert!(p.automatable && !p.read_only, "{} is automatable", p.name);
    }
}

#[test]
fn presets_are_the_spec_five() {
    let d = descriptor(ID).unwrap();
    // (name, input gain, ceiling, release, true peak)
    let want: [(&str, f64, f64, f64, f64); 5] = [
        ("Master \u{2212}1 dBTP", 0.0, -1.0, 60.0, ON),
        ("Master \u{2212}0.3 dB", 0.0, -0.3, 60.0, OFF),
        ("Loud", 6.0, -0.5, 30.0, ON),
        ("Safety", 0.0, -0.1, 200.0, ON),
        ("Gentle", 0.0, -1.0, 300.0, ON),
    ];
    assert_eq!(d.presets.len(), want.len());
    for (pr, (name, gain, ceiling, release, tp)) in d.presets.iter().zip(want) {
        assert_eq!(pr.name, name);
        let v = preset_values(d, pr);
        assert_eq!(
            v,
            vec![(1, gain), (2, ceiling), (3, release), (4, tp)],
            "{name}"
        );
    }
}

// ------------------------------------------------------------------ latency

#[test]
fn latency_is_fixed_whatever_true_peak_says() {
    for (sr, want) in [
        (44_100.0, 229),
        (48_000.0, 248),
        (96_000.0, 488),
        (192_000.0, 968),
    ] {
        for tp in [OFF, ON] {
            let mut fx = configured(sr, &[("True Peak", tp)]);
            assert_eq!(fx.latency(), want, "{sr} Hz, true peak {tp}");
            // Toggling it while running leaves the latency alone.
            fx.set_param(idx("True Peak"), 1.0 - tp);
            assert_eq!(fx.latency(), want, "{sr} Hz, after toggling true peak");
            // And the report is exact: a quiet impulse comes out there.
            let mut fx = configured(sr, &[("True Peak", tp)]);
            let x: Vec<f32> = impulse(want as usize * 3, 0)
                .iter()
                .map(|v| v * 0.25)
                .collect();
            let (y, _) = run(fx.as_mut(), &x, &x, &[]);
            let argmax = (0..y.len())
                .max_by(|&a, &b| y[a].abs().total_cmp(&y[b].abs()))
                .unwrap();
            assert_eq!(argmax, want as usize, "{sr} Hz, true peak {tp}: impulse");
            assert_eq!(y[want as usize], 0.25, "{sr} Hz: the impulse passes whole");
        }
    }
}

#[test]
fn below_the_ceiling_it_is_a_pure_delay() {
    for sr in RATES {
        for tp in [OFF, ON] {
            let n = frames(0.5, sr);
            let x = sine(997.0, sr, n, -20.0);
            let xr = sine(1_499.0, sr, n, -20.0);
            let mut fx = configured(sr, &[("True Peak", tp)]);
            let lat = fx.latency() as usize;
            let (l, r) = run(fx.as_mut(), &x, &xr, &[]);
            for i in 0..lat {
                assert_eq!(
                    (l[i], r[i]),
                    (0.0, 0.0),
                    "{sr} Hz: frame {i} before the latency"
                );
            }
            for i in lat..n {
                assert!(
                    (l[i] - x[i - lat]).abs() <= 1e-6 && (r[i] - xr[i - lat]).abs() <= 1e-6,
                    "{sr} Hz, true peak {tp}: frame {i}: {} vs {}",
                    l[i],
                    x[i - lat]
                );
            }
            assert_eq!(fx.gain_reduction_db(), 0.0, "{sr} Hz: no reduction");
        }
    }
}

// --------------------------------------------------------------- the ceiling

/// Loud noise (+12 dB of drive) with full-scale square bursts in it.
fn hot_material(sr: f64, n: usize) -> (Vec<f32>, Vec<f32>) {
    let mut l = noise(11, n);
    let mut r = noise(12, n);
    let period = frames(0.25, sr);
    let burst = frames(0.03, sr);
    let half = frames(0.001, sr).max(1);
    for i in 0..n {
        if i % period < burst {
            let s = if (i / half) % 2 == 0 { 1.0 } else { -1.0 };
            l[i] = s;
            r[i] = -s;
        }
    }
    (l, r)
}

#[test]
fn sample_peak_never_exceeds_the_ceiling_at_any_block_size() {
    let ceiling = lin(-1.0) as f32 + 1e-6;
    for sr in RATES {
        let n = frames(1.0, sr);
        let (x, xr) = hot_material(sr, n);
        for tp in [OFF, ON] {
            for block in [1, 7, 64, 512, 4096] {
                let mut fx = configured(
                    sr,
                    &[("Input Gain", 12.0), ("Ceiling", -1.0), ("True Peak", tp)],
                );
                let (l, r) = render(
                    fx.as_mut(),
                    &x,
                    &xr,
                    None,
                    block,
                    &[],
                    &Transport::default(),
                );
                for (i, (a, b)) in l.iter().zip(&r).enumerate() {
                    assert!(
                        a.abs() <= ceiling && b.abs() <= ceiling,
                        "{sr} Hz, tp {tp}, block {block}: frame {i}: {a}, {b}"
                    );
                }
                // It limits, rather than passing silence. (With true peak
                // on, the bursts' overshoot between samples keeps the
                // sample peak lower.)
                let floor = if tp == OFF { -1.5 } else { -6.0 };
                assert!(peak_db(&l) > floor, "{sr} Hz: peak {}", peak_db(&l));
            }
        }
    }
}

#[test]
fn true_peak_stays_within_six_tenths_of_a_db() {
    for sr in RATES {
        let n = frames(0.5, sr);
        let x = quarter_rate_sine(n, 6.0);
        let mut fx = configured(sr, &[("Ceiling", -1.0), ("True Peak", ON)]);
        let (l, _) = run(fx.as_mut(), &x, &x, &[]);
        let tp = true_peak_db_4x(&l, frames(0.1, sr));
        assert!(tp <= -0.4, "{sr} Hz: true peak {tp:.3} dBTP");
        // And it is a limiter, not a mute: within 0.6 dB under the ceiling.
        assert!(tp >= -1.6, "{sr} Hz: true peak {tp:.3} dBTP");
        // With true peak off, the same signal overshoots between samples
        // (the test's signal is a real check).
        let mut fx = configured(sr, &[("Ceiling", -1.0), ("True Peak", OFF)]);
        let (l, _) = run(fx.as_mut(), &x, &x, &[]);
        let off = true_peak_db_4x(&l, frames(0.1, sr));
        assert!(off > 1.5, "{sr} Hz: sample-peak mode reads {off:.3} dBTP");
    }
}

#[test]
fn true_peak_holds_on_hot_band_limited_material() {
    // The hot noise and square bursts, band-limited at 20 kHz as music is
    // (the detector's 16 taps a phase under-read content in the last few
    // kHz below Nyquist; see the report).
    use core_dsp::dsp::{Biquad, Coeffs, FilterKind};
    for sr in RATES {
        let n = frames(1.0, sr);
        let (x, xr) = hot_material(sr, n);
        let band_limit = |v: &[f32]| -> Vec<f32> {
            let c = Coeffs::design(FilterKind::LowPass, 20_000.0, 0.707, 0.0, sr);
            let (mut a, mut b) = (Biquad::new(c), Biquad::new(c));
            v.iter()
                .map(|&s| b.process_sample(a.process_sample(f64::from(s))) as f32)
                .collect()
        };
        let (x, xr) = (band_limit(&x), band_limit(&xr));
        let mut fx = configured(sr, &[("Input Gain", 12.0), ("Ceiling", -1.0)]);
        let (l, r) = run(fx.as_mut(), &x, &xr, &[]);
        let tp = true_peak_db_4x(&l, 0).max(true_peak_db_4x(&r, 0));
        assert!(tp <= -0.4, "{sr} Hz: true peak {tp:.3} dBTP");
        assert!(tp >= -1.6, "{sr} Hz: true peak {tp:.3} dBTP");
    }
}

/// A sharp true-peak reference in dBFS: 16× windowed-sinc interpolation
/// in `f64`, 256 taps either side (a Blackman window), over
/// `buf[from..len − 256]`.
fn true_peak_db_16x(buf: &[f32], from: usize) -> f64 {
    const HALF: usize = 256;
    const UP: usize = 16;
    // The kernel at every sub-sample offset, computed once.
    let kernel: Vec<Vec<f64>> = (1..UP)
        .map(|k| {
            (0..2 * HALF)
                .map(|j| {
                    // Tap j multiplies buf[i + 1 + j − HALF]; t is the
                    // point's distance from it.
                    let d = k as f64 / UP as f64 - (j as f64 + 1.0 - HALF as f64);
                    let u = (d + HALF as f64) / (2.0 * HALF as f64);
                    let w = 0.42 - 0.5 * (2.0 * PI * u).cos() + 0.08 * (4.0 * PI * u).cos();
                    (PI * d).sin() / (PI * d) * w
                })
                .collect()
        })
        .collect();
    let mut peak = 0.0f64;
    for i in from.max(HALF)..buf.len() - HALF {
        peak = peak.max(f64::from(buf[i]).abs());
        let win = &buf[i + 1 - HALF..i + 1 + HALF];
        for k in &kernel {
            let v: f64 = k.iter().zip(win).map(|(c, &x)| c * f64::from(x)).sum();
            peak = peak.max(v.abs());
        }
    }
    20.0 * peak.log10()
}

/// A true-peak meter of the broadcast standard's type, written apart
/// from the unit's detector: the signal zero-stuffed to 4×, run through
/// one 48-tap Kaiser-windowed sinc low-pass (cut-off 0.95 of the original
/// Nyquist, β 5) with a gain of 4, and the largest magnitude read, in
/// dBTP. Skips the first `from` frames.
fn standard_meter_dbtp(buf: &[f32], from: usize) -> f64 {
    const UP: usize = 4;
    const LEN: usize = 48;
    fn i0(x: f64) -> f64 {
        let (mut sum, mut term) = (1.0, 1.0);
        for k in 1..60 {
            term *= (x / 2.0) * (x / 2.0) / (k * k) as f64;
            sum += term;
        }
        sum
    }
    let centre = (LEN - 1) as f64 / 2.0;
    let mut h: Vec<f64> = (0..LEN)
        .map(|m| {
            let d = m as f64 - centre;
            let t = 0.95 * d / UP as f64;
            let sinc = if t == 0.0 {
                1.0
            } else {
                (PI * t).sin() / (PI * t)
            };
            let r = d / (centre + 1.0);
            sinc * i0(5.0 * (1.0 - r * r).sqrt()) / i0(5.0)
        })
        .collect();
    // Unity gain at DC for the 4× stream.
    let dc: f64 = h.iter().sum();
    h.iter_mut().for_each(|c| *c *= UP as f64 / dc);
    let up: Vec<f64> = buf[from..]
        .iter()
        .flat_map(|&x| {
            let mut v = [0.0; UP];
            v[0] = f64::from(x);
            v
        })
        .collect();
    let mut peak = 0.0f64;
    for k in LEN..up.len() {
        let y: f64 = h.iter().enumerate().map(|(m, c)| c * up[k - m]).sum();
        peak = peak.max(y.abs());
    }
    20.0 * peak.log10()
}

/// `v` low-passed at 19 kHz (three 12 dB/oct sections).
fn low_pass_19k(v: &[f32], sr: f64) -> Vec<f32> {
    use core_dsp::dsp::{Biquad, Coeffs, FilterKind};
    let c = Coeffs::design(FilterKind::LowPass, 19_000.0, 0.707, 0.0, sr);
    let mut f = [Biquad::new(c), Biquad::new(c), Biquad::new(c)];
    v.iter()
        .map(|&s| f.iter_mut().fold(f64::from(s), |x, b| b.process_sample(x)) as f32)
        .collect()
}

#[test]
fn true_peak_holds_on_full_band_white_noise_by_the_standard_meter() {
    // Bright material (cymbals, noise synths) reaches up to Nyquist. dBTP
    // is what a meter of the standard's type reads: within 0.1 dB of the
    // ceiling on one.
    for sr in RATES {
        let n = frames(1.0, sr);
        let (x, xr) = (noise(21, n), noise(22, n));
        let mut fx = configured(sr, &[("Input Gain", 12.0), ("Ceiling", -1.0)]);
        let (l, r) = run(fx.as_mut(), &x, &xr, &[]);
        let from = fx.latency() as usize;
        let tp = standard_meter_dbtp(&l, from).max(standard_meter_dbtp(&r, from));
        assert!(tp <= -0.9, "{sr} Hz: {tp:.3} dBTP");
        // It limits to near the ceiling, rather than far below it.
        assert!(tp >= -2.0, "{sr} Hz: {tp:.3} dBTP");
    }
}

#[test]
fn true_peak_holds_on_noise_low_passed_at_19_khz_by_a_sharp_reference() {
    // Against a 16× reference sharper than any meter: within 0.3 dB of
    // the ceiling at 48 and 96 kHz, 0.5 dB at 44.1 kHz (the 4× detector
    // under-reads such material by about 0.25 dB at 48 kHz, more nearer
    // Nyquist).
    for sr in RATES {
        let n = frames(1.0, sr);
        let x = low_pass_19k(&noise(23, n), sr);
        let xr = low_pass_19k(&noise(24, n), sr);
        let mut fx = configured(sr, &[("Input Gain", 12.0), ("Ceiling", -1.0)]);
        let (l, r) = run(fx.as_mut(), &x, &xr, &[]);
        let from = fx.latency() as usize;
        let tp = true_peak_db_16x(&l, from).max(true_peak_db_16x(&r, from));
        // 19 kHz sits closer to Nyquist at 44.1 kHz (0.86 of it, against
        // 0.79 at 48 kHz), where the 4× detector under-reads more: measured
        // −0.59 dBTP there, −0.84 at 48 kHz and −0.98 at 96 kHz.
        let bound = if sr < 48_000.0 { -0.5 } else { -0.7 };
        assert!(tp <= bound, "{sr} Hz: {tp:.3} dBTP");
        assert!(tp >= -2.0, "{sr} Hz: {tp:.3} dBTP");
    }
}

#[test]
fn a_ceiling_move_glides_and_the_output_never_passes_it() {
    for sr in RATES {
        let n = frames(1.0, sr);
        let x = sine(997.0, sr, n, 6.0);
        let mut fx = configured(sr, &[("Ceiling", -1.0), ("True Peak", OFF)]);
        let lat = fx.latency() as usize;
        let at_frame = frames(0.4, sr);
        let ev = at(at_frame, &[("Ceiling", -6.0)]);
        let (l, _) = run(fx.as_mut(), &x, &x, &ev);
        let hi = lin(-1.0) as f32 + 1e-6;
        let lo = lin(-6.0) as f32 + 1e-6;
        for (i, v) in l.iter().enumerate() {
            assert!(v.abs() <= hi, "{sr} Hz: frame {i}");
        }
        // The old ceiling holds until the change reaches the output…
        let before = &l[frames(0.2, sr)..at_frame + lat];
        assert!(peak_db(before) > -1.1, "{sr} Hz: {}", peak_db(before));
        // …and the new one from its 20 ms glide on.
        let settle = at_frame + lat + frames(0.02, sr);
        for (i, v) in l[settle..].iter().enumerate() {
            assert!(v.abs() <= lo, "{sr} Hz: frame {} {v}", settle + i);
        }
        assert!(
            peak_db(&l[settle..]) > -6.1,
            "{sr} Hz: limits to the new ceiling"
        );
        // It glides: half-way through, the output is still well above the
        // new ceiling (a jump would hold it at −6 dB from `look` frames
        // after the change).
        let look = lat - 8;
        let ramp = frames(0.02, sr);
        let mid = &l[at_frame + look + ramp / 4..at_frame + look + ramp / 2];
        assert!(peak_db(mid) > -4.0, "{sr} Hz: mid-glide {}", peak_db(mid));
        // No sample is clipped on the way down: the applied gain moves
        // smoothly (the clamp uses the ceiling each sample was detected
        // against).
        let g = gains(&x, &l, lat, 1.0);
        for n in at_frame..settle + lat {
            if let (Some(a), Some(b)) = (g[n - 1], g[n]) {
                assert!(
                    (b - a).abs() < 0.005,
                    "{sr} Hz: gain jumps at {n}: {a} → {b}"
                );
            }
        }
        // The glide never jumps by more than the signal's own step.
        let steady_step = x.windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
        let worst = l[at_frame..settle + lat]
            .windows(2)
            .fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
        assert!(
            worst <= steady_step,
            "{sr} Hz: step {worst} > {steady_step}"
        );
    }
}

// ---------------------------------------------------------- gain behaviour

#[test]
fn gain_reduction_reads_back() {
    for sr in RATES {
        let n = frames(0.5, sr);
        let x = sine(997.0, sr, n, -6.0);
        let mut fx = configured(sr, &[("Input Gain", 12.0), ("Ceiling", -1.0)]);
        let _ = run(fx.as_mut(), &x, &x, &[]);
        let gr = fx.gain_reduction_db();
        // +6 dBFS peaks into −1: about −7 dB.
        assert!(gr <= -6.0, "{sr} Hz: {gr}");
        assert!(gr >= -8.0, "{sr} Hz: {gr}");
        // A quiet signal reads none.
        let q = sine(997.0, sr, n, -30.0);
        let mut fx = configured(sr, &[]);
        let _ = run(fx.as_mut(), &q, &q, &[]);
        assert_eq!(fx.gain_reduction_db(), 0.0);
    }
}

#[test]
fn gain_reduction_reads_within_its_row() {
    // Absurd drive: the reading stays in −40…0.
    let n = frames(0.2, SR);
    let x: Vec<f32> = vec![1.0e6; n];
    let mut fx = configured(SR, &[("Input Gain", 24.0), ("Ceiling", -24.0)]);
    let (l, _) = run(fx.as_mut(), &x, &x, &[]);
    let gr = fx.gain_reduction_db();
    assert!((-40.0..=0.0).contains(&gr), "{gr}");
    assert!(l.iter().all(|v| v.abs() <= lin(-24.0) as f32 + 1e-6));
}

#[test]
fn the_read_only_row_takes_no_value() {
    let n = frames(0.3, SR);
    let x = sine(997.0, SR, n, 6.0);
    let mut a = configured(SR, &[]);
    let (want, _) = run(a.as_mut(), &x, &x, &[]);
    let mut b = configured(SR, &[]);
    let ev = at(1000, &[("Gain Reduction", -40.0)]);
    let (got, _) = run(b.as_mut(), &x, &x, &ev);
    assert!(bit_equal(&want, &got));
}

#[test]
fn a_sustained_overload_neither_pumps_nor_clicks() {
    for sr in RATES {
        for tp in [OFF, ON] {
            for freq in [200.0, 997.0] {
                let n = frames(2.0, sr);
                let x = sine(freq, sr, n, 12.0);
                let mut fx = configured(sr, &[("Ceiling", -1.0), ("True Peak", tp)]);
                let lat = fx.latency() as usize;
                let (l, _) = run(fx.as_mut(), &x, &x, &[]);
                // After the attack settles, the applied gain is constant:
                // no pumping between cycles.
                let g: Vec<f64> = gains(&x, &l, lat, 1.0)[frames(0.2, sr)..]
                    .iter()
                    .flatten()
                    .copied()
                    .collect();
                let (lo, hi) = g
                    .iter()
                    .fold((f64::MAX, f64::MIN), |(a, b), &v| (a.min(v), b.max(v)));
                let spread_db = 20.0 * (hi / lo).log10();
                assert!(
                    spread_db < 0.05,
                    "{sr} Hz, tp {tp}, {freq} Hz: gain moves {spread_db} dB"
                );
                // Every cycle's peak sits just under the ceiling.
                let cycle = (sr / freq).ceil() as usize + 1;
                for c in l[frames(0.2, sr)..]
                    .chunks(cycle)
                    .filter(|c| c.len() == cycle)
                {
                    let p = peak_db(c);
                    assert!(
                        (-1.6..=-0.99).contains(&p),
                        "{sr} Hz, tp {tp}, {freq} Hz: cycle peak {p}"
                    );
                }
                // No step larger than the input's own, scaled by the gain.
                let x_step = x
                    .windows(2)
                    .fold(0.0f64, |m, w| m.max(f64::from((w[1] - w[0]).abs())));
                let y_step = l[frames(0.2, sr)..]
                    .windows(2)
                    .fold(0.0f64, |m, w| m.max(f64::from((w[1] - w[0]).abs())));
                assert!(
                    y_step <= x_step * hi + 1e-6,
                    "{sr} Hz, tp {tp}, {freq} Hz: step {y_step}"
                );
            }
        }
    }
}

#[test]
fn release_is_smooth_and_follows_its_setting() {
    for sr in RATES {
        let mut recovered_at = Vec::new();
        for release in [30.0, 300.0] {
            // A loud stretch, then a quiet one: the gain on the quiet part
            // is the release curve.
            let loud = frames(0.2, sr);
            let n = loud + frames(2.0, sr);
            let x: Vec<f32> = (0..n).map(|i| if i < loud { 4.0 } else { 0.1 }).collect();
            // Release is set by an event (the automation path), the rest
            // as after a state load.
            let mut fx = configured(sr, &[("Ceiling", -1.0), ("True Peak", OFF)]);
            let lat = fx.latency() as usize;
            let look = lat - 8;
            let (l, _) = run(fx.as_mut(), &x, &x, &at(0, &[("Release", release)]));
            let g: Vec<f64> = l[loud + lat..]
                .iter()
                .map(|&v| f64::from(v) / 0.1)
                .collect();
            // Rises without a step: the moving average bounds each frame's
            // move by 1/(look + 1).
            let bound = 1.0 / (look as f64 + 1.0) + 1e-6;
            for (i, w) in g.windows(2).enumerate() {
                assert!(
                    w[1] >= w[0] - 1e-7,
                    "{sr} Hz, {release} ms: the gain falls at {i}"
                );
                assert!(
                    w[1] - w[0] <= bound,
                    "{sr} Hz, {release} ms: step {} at {i}",
                    w[1] - w[0]
                );
                assert!(w[1] <= 1.0 + 1e-6, "{sr} Hz: overshoots unity");
            }
            let back = g
                .iter()
                .position(|&v| v >= lin(-0.1))
                .expect("the gain recovers");
            recovered_at.push(back);
        }
        // A slower release takes longer (it follows the setting): ~10× here.
        assert!(
            recovered_at[1] > 5 * recovered_at[0],
            "{sr} Hz: recoveries {recovered_at:?}"
        );
    }
}

#[test]
fn silence_after_a_loud_burst_decays_to_exactly_zero() {
    for sr in RATES {
        for tp in [OFF, ON] {
            let burst = frames(0.3, sr);
            let n = burst + frames(1.0, sr);
            let mut x = noise(3, n);
            let mut xr = noise(4, n);
            for v in x[burst..].iter_mut().chain(xr[burst..].iter_mut()) {
                *v = 0.0;
            }
            let mut fx = configured(sr, &[("Input Gain", 18.0), ("True Peak", tp)]);
            let lat = fx.latency() as usize;
            let (l, r) = run(fx.as_mut(), &x, &xr, &[]);
            assert!(l[burst + lat - 1] != 0.0, "{sr} Hz: the burst's last frame");
            for i in burst + lat..n {
                assert!(
                    l[i] == 0.0 && r[i] == 0.0,
                    "{sr} Hz, tp {tp}: frame {i} is {} {}",
                    l[i],
                    r[i]
                );
            }
        }
    }
}

#[test]
fn max_gain_bounds_the_measured_response() {
    let d = descriptor(ID).unwrap();
    for sr in RATES {
        let n = frames(0.3, sr);
        let x = sine(997.0, sr, n, -40.0);
        let mut fx = configured(sr, &[("Input Gain", 24.0), ("Ceiling", 0.0)]);
        let (l, _) = run(fx.as_mut(), &x, &x, &[]);
        let gain = peak_db(&l[frames(0.1, sr)..]) - peak_db(&x);
        assert!(gain <= f64::from(d.max_gain_db) + 1e-3, "{sr} Hz: {gain}");
        assert!(gain >= f64::from(d.max_gain_db) - 0.1, "{sr} Hz: {gain}");
    }
}

#[test]
fn input_gain_glides_over_twenty_ms() {
    for sr in RATES {
        let n = frames(0.3, sr);
        let x: Vec<f32> = vec![0.01; n];
        let mut fx = configured(sr, &[("Ceiling", 0.0)]);
        let lat = fx.latency() as usize;
        let ev = at(1000, &[("Input Gain", 12.0)]);
        let (l, _) = run(fx.as_mut(), &x, &x, &ev);
        let ramp = frames(0.02, sr);
        let want = (f64::from(0.01f32) * f64::from(lin(12.0) as f32)) as f32;
        // Lands exactly after round(0.02·sr) frames (plus the latency).
        assert_eq!(l[1000 + lat + ramp - 1], want, "{sr} Hz: landed");
        assert!(l[1000 + lat + ramp - 2] < want, "{sr} Hz: still gliding");
        let slope = f64::from(want - 0.01) / ramp as f64;
        for w in l[1000 + lat..].windows(2) {
            assert!(f64::from(w[1] - w[0]) <= slope + 1e-6, "{sr} Hz: zipper");
        }
    }
}

// ----------------------------------------------------- the true peak switch

#[test]
fn turning_true_peak_off_and_on_crossfades_the_gain_without_a_click_or_gap() {
    // The latency never changes (spec §11.5), so the audio path is not
    // touched: the output stays the input delayed by the same frames, and
    // only the gain moves, gliding linearly between the sample-peak and
    // the true-peak gains over 10 ms. Both detectors always run, so the
    // one switched to is already settled.
    for sr in RATES {
        let n = frames(1.0, sr);
        let x = quarter_rate_sine(n, 6.0);
        // A 10 ms release, so the onset's recovery is long over by 0.2 s.
        let mut fx = configured(
            sr,
            &[("Ceiling", -1.0), ("True Peak", ON), ("Release", 10.0)],
        );
        let lat = fx.latency() as usize;
        let off_at = frames(0.3, sr);
        let on_at = frames(0.6, sr);
        let mut ev = at(off_at, &[("True Peak", OFF)]);
        ev.extend(at(on_at, &[("True Peak", ON)]));
        let (l, _) = run(fx.as_mut(), &x, &x, &ev);
        assert_eq!(fx.latency() as usize, lat, "{sr} Hz: latency moved");
        // The gain at each output frame (the switch acts on the output at
        // its event's frame).
        let g = out_gains(&x, &l, lat);
        let fade = frames(0.01, sr);
        let g_tp = g[off_at - 10];
        let g_sp = g[on_at - 10];
        // The two gains differ by about 3 dB (the signal's inter-sample
        // overshoot), so an unfaded switch would be a 3 dB step.
        let delta = g_sp - g_tp;
        assert!(
            20.0 * (g_sp / g_tp).log10() > 2.5,
            "{sr} Hz: {g_tp} vs {g_sp}"
        );
        // No gap: the gain never drops out, and the output keeps the
        // input's sign at the same latency.
        assert!(
            g[frames(0.2, sr)..].iter().all(|&v| v >= g_tp - 1e-6),
            "{sr} Hz: a dip"
        );
        // No click: each frame moves at most delta/fade.
        let worst = g[frames(0.2, sr)..]
            .windows(2)
            .fold(0.0f64, |m, w| m.max((w[1] - w[0]).abs()));
        assert!(
            worst <= delta / fade as f64 * 1.01 + 1e-6,
            "{sr} Hz: step {worst}, fade step {}",
            delta / fade as f64
        );
        // It lands within 10 ms each way.
        for (i, v) in g[off_at + fade..on_at].iter().enumerate() {
            assert!((v - g_sp).abs() < 1e-5, "{sr} Hz: off, frame {i}: {v}");
        }
        for (i, v) in g[on_at + fade..].iter().enumerate() {
            assert!((v - g_tp).abs() < 1e-5, "{sr} Hz: on, frame {i}: {v}");
        }
        // And during the fade it is still moving.
        assert!((g[off_at + fade / 2] - g_sp).abs() > delta / 4.0, "{sr} Hz");
    }
}

#[test]
fn two_switches_on_one_frame_keep_the_playing_detector() {
    for sr in RATES {
        let n = frames(0.6, sr);
        let x = quarter_rate_sine(n, 6.0);
        let xr = noise(5, n).iter().map(|v| v * 4.0).collect::<Vec<f32>>();
        for start in [ON, OFF] {
            let mut a = configured(sr, &[("True Peak", start)]);
            let (wl, wr) = run(a.as_mut(), &x, &xr, &[]);
            let f = frames(0.3, sr);
            let mut ev = at(f, &[("True Peak", 1.0 - start)]);
            ev.extend(at(f, &[("True Peak", start)]));
            let mut b = configured(sr, &[("True Peak", start)]);
            let (gl, gr) = run(b.as_mut(), &x, &xr, &ev);
            assert!(
                bit_equal(&wl, &gl) && bit_equal(&wr, &gr),
                "{sr} Hz: start {start}: a same-frame double switch changed the output"
            );
        }
    }
}

#[test]
fn a_switch_back_during_the_fade_reverses_without_a_click() {
    let n = frames(1.0, SR);
    let x = quarter_rate_sine(n, 6.0);
    let mut fx = configured(SR, &[("True Peak", ON), ("Release", 10.0)]);
    let lat = fx.latency() as usize;
    let f = frames(0.3, SR);
    let fade = frames(0.01, SR);
    let mut ev = at(f, &[("True Peak", OFF)]);
    ev.extend(at(f + fade / 3, &[("True Peak", ON)]));
    let (l, _) = run(fx.as_mut(), &x, &x, &ev);
    let g = out_gains(&x, &l, lat);
    let g_tp = g[f - 10];
    assert!(g_tp < 0.5, "the signal is limited: {g_tp}");
    let worst = g[frames(0.2, SR)..]
        .windows(2)
        .fold(0.0f64, |m, w| m.max((w[1] - w[0]).abs()));
    // The full sample-peak gain is about 1.41× the true-peak one, so a
    // fade moves at most about 0.41·g_tp over `fade` frames.
    let fade_step = g_tp * 0.5 / fade as f64;
    assert!(worst <= fade_step, "step {worst} vs {fade_step}");
    assert!((g[g.len() - 1] - g_tp).abs() < 1e-5, "back on true peak");
}

#[test]
fn output_is_identical_for_every_block_size_with_switches_and_moves() {
    for sr in RATES {
        let n = frames(1.0, sr);
        let (x, xr) = hot_material(sr, n);
        let mut ev = at(frames(0.1, sr), &[("Input Gain", 18.0), ("Release", 5.0)]);
        ev.extend(at(
            frames(0.3, sr),
            &[("True Peak", OFF), ("Ceiling", -6.0)],
        ));
        ev.extend(at(frames(0.3, sr) + 3, &[("True Peak", ON)]));
        ev.extend(at(
            frames(0.7, sr),
            &[("Ceiling", -0.1), ("Release", 900.0)],
        ));
        let mut want: Option<(Vec<f32>, Vec<f32>)> = None;
        for block in [1, 7, 64, 512, 4096] {
            let mut fx = configured(sr, &[]);
            let got = render(
                fx.as_mut(),
                &x,
                &xr,
                None,
                block,
                &ev,
                &Transport::default(),
            );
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
    let (x, xr) = hot_material(SR, n);
    let mut fresh = configured(SR, &[("Input Gain", 6.0)]);
    let (wl, wr) = run(fresh.as_mut(), &x, &xr, &[]);
    let mut used = configured(SR, &[("Input Gain", 6.0)]);
    let _ = run(used.as_mut(), &xr, &x, &[]);
    used.reset();
    let (gl, gr) = run(used.as_mut(), &x, &xr, &[]);
    assert!(bit_equal(&wl, &gl) && bit_equal(&wr, &gr));
}

// ------------------------------------------------- the true-peak interpolator

#[test]
fn true_peak_factor_reaches_176_4_khz() {
    for (rate, factor) in [
        (44_100.0, 4),
        (48_000.0, 4),
        (88_200.0, 2),
        (96_000.0, 2),
        (176_400.0, 1),
        (192_000.0, 1),
    ] {
        assert_eq!(true_peak_factor(rate), factor, "{rate} Hz");
    }
    for rate in [1_000.0, 8_000.0, 22_050.0, 32_000.0, 60_000.0, 100_000.0] {
        let f = true_peak_factor(rate);
        assert!(f as f64 * rate >= 176_400.0, "{rate} Hz: {f}");
        assert!((f - 1) as f64 * rate < 176_400.0, "{rate} Hz: {f}");
    }
    for rate in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(true_peak_factor(rate), 4, "{rate}");
    }
}

#[test]
fn the_interpolator_has_unity_dc_and_finds_the_peak_between_samples() {
    for factor in [2, 4] {
        let bank = PolyphaseBank::new(factor);
        assert_eq!(bank.factor(), factor);
        assert_eq!(bank.delay(), TAPS_PER_PHASE / 2);
        // Unity DC: a constant reads back as itself.
        let mut ip = Interpolator::default();
        let mut last = 0.0;
        for _ in 0..64 {
            last = ip.push_peak(&bank, 0.5);
        }
        assert!((last - 0.5).abs() < 1e-5, "factor {factor}: DC {last}");
        // A quarter-rate sine at 45°: samples at ±0.707, true peak 1.0.
        let mut ip = Interpolator::default();
        let mut peak = 0.0f32;
        for i in 0..400 {
            let x = (FRAC_PI_2 * i as f64 + FRAC_PI_4).sin() as f32;
            let p = ip.push_peak(&bank, x);
            if i > 40 {
                peak = peak.max(p);
            }
        }
        if factor == 4 {
            assert!((peak - 1.0).abs() < 0.02, "factor {factor}: peak {peak}");
        } else {
            assert!(peak > 0.9, "factor {factor}: peak {peak}");
        }
        // Reset clears its history.
        ip.reset();
        assert_eq!(ip.push_peak(&bank, 0.0), 0.0);
    }
    // Factor 1 is the sample peak.
    let bank = PolyphaseBank::new(1);
    let mut ip = Interpolator::default();
    assert_eq!(ip.push_peak(&bank, -0.3), 0.3);
}
