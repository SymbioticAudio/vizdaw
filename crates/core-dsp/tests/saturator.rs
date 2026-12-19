//! The Saturator unit (plug-in suite spec §11.9, §18, plan Task 17) and its
//! 2×/4× oversampler (`core_dsp::dsp::oversample`).

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use core_dsp::dsp::{HALFBAND_TAPS, Oversampler, oversampling_latency};
use core_dsp::testing::{Event, goertzel_db, impulse, noise, normal_or_zero, render, sine};
use core_dsp::{Category, Effect, Taper, Transport, Unit, descriptor, make};

const ID: &str = "saturator";
/// Every test that depends on the rate runs at each of these.
const RATES: [f64; 3] = [44_100.0, 48_000.0, 96_000.0];
const SR: f64 = 48_000.0;

// Choice values.
const SOFT: f64 = 0.0;
const TAPE: f64 = 1.0;
const TUBE: f64 = 2.0;
const HARD: f64 = 3.0;
const OS_OFF: f64 = 0.0;
const OS_2X: f64 = 1.0;
const OS_4X: f64 = 2.0;
/// Each Oversampling choice with its latency in frames.
const SETTINGS: [(f64, usize); 3] = [(OS_OFF, 0), (OS_2X, 15), (OS_4X, 23)];

type Settings<'a> = &'a [(&'a str, f64)];

fn idx(name: &str) -> usize {
    descriptor(ID)
        .expect("saturator is registered")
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

/// A fresh unit with these settings in place before it is prepared at
/// `sr`, as the host does after a state load or a restart (Oversampling
/// takes effect at `prepare`).
fn configured(sr: f64, values: Settings) -> Box<dyn Effect> {
    let mut fx = make(ID).expect("saturator is registered");
    for &(name, v) in values {
        fx.set_param(idx(name), v);
    }
    fx.prepare(sr, 4096);
    fx.reset();
    fx
}

/// `x` (both sides) through a unit configured with `values`; the left side.
fn through(sr: f64, values: Settings, x: &[f32]) -> Vec<f32> {
    let mut fx = configured(sr, values);
    run(fx.as_mut(), x, x, &[]).0
}

fn frames(secs: f64, sr: f64) -> usize {
    (secs * sr).round() as usize
}

fn bit_equal(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
}

fn max_diff(a: &[f32], b: &[f32]) -> f64 {
    a.iter().zip(b).fold(0.0f64, |m, (x, y)| {
        m.max((f64::from(*x) - f64::from(*y)).abs())
    })
}

fn argmax_abs(y: &[f32]) -> usize {
    y.iter()
        .enumerate()
        .fold((0, 0.0f32), |(bi, bv), (i, v)| {
            if v.abs() > bv { (i, v.abs()) } else { (bi, bv) }
        })
        .0
}

/// The test's own copy of the wet path's 5 Hz DC blocker (spec §11.9): a
/// one-pole high-pass `y = x − x₁ + p·y₁`, `p = e^(−2π·5/sr)`.
fn dc_block(x: &[f64], sr: f64) -> Vec<f64> {
    let p = (-TAU * 5.0 / sr).exp();
    let (mut x1, mut y1) = (0.0, 0.0);
    x.iter()
        .map(|&v| {
            let y = v - x1 + p * y1;
            x1 = v;
            y1 = y;
            y
        })
        .collect()
}

/// The spec's curves `f(u)`.
fn curve(c: f64, u: f64) -> f64 {
    match c as u32 {
        0 => u.tanh(),
        1 => 2.0 / PI * (FRAC_PI_2 * u).atan(),
        2 => {
            if u >= 0.0 {
                u.tanh()
            } else {
                (0.7 * u).tanh() / 0.7
            }
        }
        _ => u.clamp(-1.0, 1.0),
    }
}

/// A parameter row of the spec's table: name, min, max, default, taper,
/// unit, choices.
type Row = (
    &'static str,
    f64,
    f64,
    f64,
    Taper,
    Unit,
    &'static [&'static str],
);

#[test]
fn descriptor_matches_the_spec() {
    let d = descriptor(ID).expect("saturator is registered");
    assert_eq!(d.name, "Saturator");
    assert_eq!(d.category, Category::Distortion);
    assert!(!d.key_input);
    assert_eq!(d.state_version, 1);
    assert_eq!(d.params.len(), 7);
    // (name, min, max, default, taper, unit, choices)
    let want: [Row; 7] = [
        ("Drive", 0.0, 36.0, 6.0, Taper::Linear, Unit::Db, &[]),
        (
            "Curve",
            0.0,
            3.0,
            0.0,
            Taper::Linear,
            Unit::None,
            &["Soft", "Tape", "Tube", "Hard"],
        ),
        (
            "Asymmetry",
            0.0,
            100.0,
            0.0,
            Taper::Linear,
            Unit::Percent,
            &[],
        ),
        (
            "Tone",
            1000.0,
            20_000.0,
            20_000.0,
            Taper::Log,
            Unit::Hz,
            &[],
        ),
        ("Mix", 0.0, 100.0, 100.0, Taper::Linear, Unit::Percent, &[]),
        ("Output", -24.0, 12.0, 0.0, Taper::Linear, Unit::Db, &[]),
        (
            "Oversampling",
            0.0,
            2.0,
            1.0,
            Taper::Linear,
            Unit::None,
            &["Off", "2\u{d7}", "4\u{d7}"],
        ),
    ];
    for (i, (p, w)) in d.params.iter().zip(want.iter()).enumerate() {
        assert_eq!(p.id, i as u32 + 1);
        assert_eq!(p.name, w.0);
        assert_eq!((p.min, p.max, p.default), (w.1, w.2, w.3), "{}", p.name);
        assert_eq!(p.taper, w.4, "{}", p.name);
        assert_eq!(p.unit, w.5, "{}", p.name);
        assert_eq!(p.choices, w.6, "{}", p.name);
        assert!(!p.read_only, "{}", p.name);
        let os = p.name == "Oversampling";
        assert_eq!(p.affects_latency, os, "{}", p.name);
        assert_eq!(p.automatable, !os, "{}", p.name);
    }
    let presets: Vec<(&str, Vec<(u32, f64)>)> = d
        .presets
        .iter()
        .map(|p| (p.name, p.values.to_vec()))
        .collect();
    assert_eq!(
        presets,
        vec![
            ("Warm", vec![(2, SOFT), (1, 6.0)]),
            ("Tape-ish", vec![(2, TAPE), (1, 9.0), (4, 12_000.0)]),
            ("Crunch", vec![(2, HARD), (1, 18.0), (5, 70.0)]),
            ("Bass Grit", vec![(2, TUBE), (1, 12.0), (3, 30.0)]),
            (
                "Lo-Fi-ish",
                vec![(2, HARD), (1, 24.0), (4, 4000.0), (7, OS_OFF)]
            ),
        ]
    );
    // Drive +36 dB, Output +12 dB and the wet path's linear filters (the
    // DC blocker and the oversampling round trip, +7.5 dB measured);
    // `max_gain_bounds_the_measured_response` checks it.
    assert_eq!(d.max_gain_db, 56.0);
}

#[test]
fn the_oversampler_has_the_spec_taps_and_latencies() {
    assert_eq!(HALFBAND_TAPS, 31);
    assert_eq!(oversampling_latency(1), 0);
    assert_eq!(oversampling_latency(2), 15);
    assert_eq!(oversampling_latency(4), 23);
    for factor in [1, 2, 4] {
        let mut os = Oversampler::new(factor);
        assert_eq!(os.factor(), factor);
        let lat = oversampling_latency(factor) as usize;
        // An identity shaper: the round trip is a linear-phase low-pass
        // whose impulse response peaks at, and is symmetric about, the
        // latency, with unity DC gain.
        let y: Vec<f64> = (0..80)
            .map(|n| os.process(if n == 0 { 1.0 } else { 0.0 }, |v| v))
            .collect();
        let peak = y
            .iter()
            .enumerate()
            .fold(0, |b, (i, v)| if v.abs() > y[b].abs() { i } else { b });
        assert_eq!(peak, lat, "{factor}×");
        for k in 1..=lat {
            assert!((y[lat - k] - y[lat + k]).abs() < 1e-12, "{factor}× tap {k}");
        }
        let dc: f64 = y.iter().sum();
        assert!((dc - 1.0).abs() < 1e-9, "{factor}× DC gain {dc}");
        // The shaper runs at the high rate: `factor` calls per frame.
        let mut calls = 0;
        os.reset();
        os.process(0.5, |v| {
            calls += 1;
            v
        });
        assert_eq!(calls, factor);
    }
}

#[test]
fn latency_per_oversampling_setting() {
    for sr in RATES {
        for (os, want) in SETTINGS {
            let fx = configured(sr, &[("Oversampling", os)]);
            assert_eq!(fx.latency(), want as u32, "{sr} Hz, setting {os}");
        }
        // The default is 2×.
        let fx = configured(sr, &[]);
        assert_eq!(fx.latency(), 15, "{sr} Hz default");
    }
}

#[test]
fn an_oversampling_change_waits_for_the_restart() {
    // Spec §11.9: a change sets the wanted latency, which `latency()`
    // reports at once so the host restarts the instance; the audio keeps
    // its old latency (so PDC stays right) until `prepare`.
    for sr in RATES {
        let n = frames(0.2, sr);
        let x = noise(3, n);
        let mut keep = configured(sr, &[("Curve", HARD), ("Drive", 18.0)]);
        let want = run(keep.as_mut(), &x, &x, &[]);
        let mut fx = configured(sr, &[("Curve", HARD), ("Drive", 18.0)]);
        let got = run(
            fx.as_mut(),
            &x,
            &x,
            &at(frames(0.05, sr), &[("Oversampling", OS_4X)]),
        );
        assert!(
            bit_equal(&want.0, &got.0),
            "{sr} Hz: audio changed before restart"
        );
        assert_eq!(fx.latency(), 23, "{sr} Hz: wanted latency");
        // The restart: prepare and reset apply it.
        fx.prepare(sr, 4096);
        fx.reset();
        fx.set_param(idx("Drive"), 0.0);
        fx.set_param(idx("Curve"), SOFT);
        fx.reset();
        let imp: Vec<f32> = impulse(200, 10).iter().map(|v| v * 0.01).collect();
        let (y, _) = run(fx.as_mut(), &imp, &imp, &[]);
        assert_eq!(argmax_abs(&y), 10 + 23, "{sr} Hz: after restart");
    }
}

#[test]
fn mix_zero_is_the_input_delayed_by_the_latency() {
    for sr in RATES {
        let n = frames(0.3, sr);
        let x = noise(11, n);
        let xr = noise(12, n);
        for (os, lat) in SETTINGS {
            // The wet path runs hot (and is thrown away).
            let mut fx = configured(
                sr,
                &[
                    ("Oversampling", os),
                    ("Mix", 0.0),
                    ("Drive", 36.0),
                    ("Curve", TUBE),
                    ("Asymmetry", 70.0),
                    ("Tone", 3000.0),
                ],
            );
            let (yl, yr) = run(fx.as_mut(), &x, &xr, &[]);
            for (y, src) in [(&yl, &x), (&yr, &xr)] {
                assert!(y[..lat].iter().all(|v| *v == 0.0), "{sr} Hz {os}: lead-in");
                assert!(
                    bit_equal(&y[lat..], &src[..n - lat]),
                    "{sr} Hz setting {os}: not the input delayed by {lat}"
                );
            }
        }
    }
}

#[test]
fn near_linear_drive_puts_the_impulse_at_the_latency() {
    for sr in RATES {
        for (os, lat) in SETTINGS {
            let x: Vec<f32> = impulse(400, 50).iter().map(|v| v * 0.01).collect();
            let y = through(
                sr,
                &[("Oversampling", os), ("Curve", SOFT), ("Drive", 0.0)],
                &x,
            );
            assert_eq!(argmax_abs(&y), 50 + lat, "{sr} Hz setting {os}");
            // Near linear: the peak is the impulse, give or take the
            // curve and the filters' passband.
            let p = f64::from(y[50 + lat]);
            assert!(p > 0.0085 && p < 0.0101, "{sr} Hz setting {os}: peak {p}");
        }
    }
}

/// The frequencies a 15 kHz tone's odd harmonics (3rd to 59th) fold to at
/// `sr`, other than the tone's own harmonics: where aliasing shows.
fn alias_bins(sr: f64) -> Vec<f64> {
    let f0 = 15_000.0;
    let mut out: Vec<f64> = Vec::new();
    for k in (3..60).step_by(2) {
        let mut f = (f64::from(k) * f0) % sr;
        if f > sr / 2.0 {
            f = sr - f;
        }
        let near_harmonic = (f - (f / f0).round() * f0).abs() < 200.0;
        if f > 100.0 && !near_harmonic && !out.iter().any(|g| (g - f).abs() < 1.0) {
            out.push(f);
        }
    }
    out
}

/// For a 15 kHz sine at −6 dBFS through `settings`: the fundamental, the
/// strongest alias (both in dB) and the reading at `probe` Hz. Measured
/// over 0.2 s (a whole number of cycles of every bin) after 0.05 s.
fn alias_levels(sr: f64, settings: Settings, probe: f64) -> (f64, f64, f64) {
    let n = frames(0.25, sr);
    let x = sine(15_000.0, sr, n, -6.0);
    let y = through(sr, settings, &x);
    let w = &y[frames(0.05, sr)..frames(0.05, sr) + frames(0.2, sr)];
    let fund = goertzel_db(w, 15_000.0, sr);
    let worst = alias_bins(sr)
        .into_iter()
        .map(|f| goertzel_db(w, f, sr))
        .fold(f64::NEG_INFINITY, f64::max);
    (fund, worst, goertzel_db(w, probe, sr))
}

#[test]
fn oversampling_cuts_aliasing() {
    // Measured, at every rate: a 15 kHz sine driven 12 dB into the Soft
    // curve. With 4× every alias is at least 60 dB under the fundamental
    // and 20 dB under the aliases with oversampling Off; 2× gains 10 dB.
    for sr in RATES {
        let base = [("Curve", SOFT), ("Drive", 12.0)];
        let level = |os: f64| {
            let mut s = base.to_vec();
            s.push(("Oversampling", os));
            let (fund, worst, _) = alias_levels(sr, &s, 1000.0);
            worst - fund
        };
        let (off, x2, x4) = (level(OS_OFF), level(OS_2X), level(OS_4X));
        assert!(
            off > -40.0,
            "{sr} Hz: Off should alias audibly ({off:.1} dB)"
        );
        assert!(x4 <= -60.0, "{sr} Hz 4×: alias {x4:.1} dB re fundamental");
        assert!(x4 <= off - 20.0, "{sr} Hz 4×: {x4:.1} against Off {off:.1}");
        assert!(x2 <= off - 10.0, "{sr} Hz 2×: {x2:.1} against Off {off:.1}");
    }
}

#[test]
fn oversampling_cuts_hard_clipping_aliasing() {
    // The plan's case: 15 kHz at −6 dBFS, Hard, Drive 24. A hard clip has
    // harmonics without end, and at 4× (192 kHz) the 13th (195 kHz) folds
    // to 3 kHz itself, about 27 dB under the fundamental; Off puts the 3rd
    // there at about −10 dB. So 4× gains about 16 dB at 3 kHz (not the
    // plan's 20; see the task report), and the strongest alias drops by at
    // least 12 dB at every rate.
    let settings = |os: f64| [("Curve", HARD), ("Drive", 24.0), ("Oversampling", os)];
    let (_, _, off3k) = alias_levels(SR, &settings(OS_OFF), 3000.0);
    let (_, _, x43k) = alias_levels(SR, &settings(OS_4X), 3000.0);
    assert!(
        x43k <= off3k - 15.0,
        "48 kHz, 3 kHz: 4× {x43k:.1} dB against Off {off3k:.1} dB"
    );
    for sr in RATES {
        let (f_off, w_off, _) = alias_levels(sr, &settings(OS_OFF), 1000.0);
        let (f_4, w_4, _) = alias_levels(sr, &settings(OS_4X), 1000.0);
        assert!(
            w_4 - f_4 <= w_off - f_off - 12.0,
            "{sr} Hz: worst alias 4× {:.1} against Off {:.1}",
            w_4 - f_4,
            w_off - f_off
        );
    }
}

#[test]
fn each_curve_matches_its_formula_at_low_level() {
    // Oversampling Off, Drive 0 (g = 1): y = dc_block(f(u) − f(b)) with
    // u = x + b, Tone at 20 kHz bypassed.
    for sr in RATES {
        let n = frames(0.1, sr);
        let x = sine(997.0, sr, n, -20.0);
        let cases = [
            (SOFT, 0.0),
            (TAPE, 0.0),
            (TUBE, 0.0),
            (HARD, 0.0),
            (SOFT, 50.0),
            (TUBE, 50.0),
        ];
        for (c, asym) in cases {
            let y = through(
                sr,
                &[
                    ("Oversampling", OS_OFF),
                    ("Drive", 0.0),
                    ("Curve", c),
                    ("Asymmetry", asym),
                ],
                &x,
            );
            let b = 0.5 * asym / 100.0;
            let shaped: Vec<f64> = x
                .iter()
                .map(|&v| curve(c, f64::from(v) + b) - curve(c, b))
                .collect();
            let want = dc_block(&shaped, sr);
            let worst = y
                .iter()
                .zip(&want)
                .fold(0.0f64, |m, (a, w)| m.max((f64::from(*a) - w).abs()));
            assert!(
                worst < 1e-6,
                "{sr} Hz curve {c} asym {asym}: off the formula by {worst:e}"
            );
        }
    }
}

#[test]
fn asymmetry_adds_even_harmonics_and_no_dc() {
    for sr in RATES {
        let n = frames(2.0, sr);
        let x = sine(1000.0, sr, n, -6.0);
        let second = frames(1.0, sr)..n;
        for (os, _) in SETTINGS {
            let h2 = |asym: f64| {
                let y = through(sr, &[("Oversampling", os), ("Asymmetry", asym)], &x);
                (goertzel_db(&y[second.clone()], 2000.0, sr), y)
            };
            let (sym, _) = h2(0.0);
            let (asy, y) = h2(50.0);
            assert!(
                asy >= sym + 20.0,
                "{sr} Hz setting {os}: 2 kHz {sym:.1} → {asy:.1} dB"
            );
            let w = &y[second.clone()];
            let mean = w.iter().map(|v| f64::from(*v)).sum::<f64>() / w.len() as f64;
            assert!(mean.abs() < 1e-4, "{sr} Hz setting {os}: DC {mean:e}");
            // Tube is asymmetric even at Asymmetry 0; its DC goes too.
            let y = through(
                sr,
                &[("Oversampling", os), ("Curve", TUBE), ("Drive", 18.0)],
                &x,
            );
            let w = &y[second.clone()];
            let mean = w.iter().map(|v| f64::from(*v)).sum::<f64>() / w.len() as f64;
            assert!(mean.abs() < 1e-4, "{sr} Hz setting {os}: Tube DC {mean:e}");
        }
    }
}

#[test]
fn tone_low_passes_the_wet_path() {
    for sr in RATES {
        let n = frames(0.5, sr);
        let w = frames(0.1, sr)..n;
        for (f, max_drop, min_drop) in [(100.0, 0.5, -0.5), (8000.0, f64::INFINITY, 12.0)] {
            let x = sine(f, sr, n, -30.0);
            let open = through(sr, &[("Drive", 0.0)], &x);
            let shut = through(sr, &[("Drive", 0.0), ("Tone", 1000.0)], &x);
            let drop = goertzel_db(&open[w.clone()], f, sr) - goertzel_db(&shut[w.clone()], f, sr);
            assert!(
                drop <= max_drop && drop >= min_drop,
                "{sr} Hz, {f} Hz: Tone 1 kHz drops {drop:.2} dB"
            );
        }
    }
}

/// Renders 0.8 s of a 50 Hz sine (−6 dBFS, Drive 12) at `sr` through
/// `start`, with `events`. The left side.
fn curve_render(sr: f64, os: f64, start: f64, events: &[Event]) -> Vec<f32> {
    let n = frames(0.8, sr);
    let x = sine(50.0, sr, n, -6.0);
    let mut fx = configured(
        sr,
        &[("Oversampling", os), ("Drive", 12.0), ("Curve", start)],
    );
    run(fx.as_mut(), &x, &x, events).0
}

#[test]
fn a_curve_switch_crossfades_without_a_click() {
    for sr in RATES {
        for (os, lat) in SETTINGS {
            let soft = curve_render(sr, os, SOFT, &[]);
            let hard = curve_render(sr, os, HARD, &[]);
            // Switch where the curves differ most, so a hard switch would
            // jump by that much.
            let from = frames(0.2, sr);
            let to = frames(0.22, sr);
            let s = (from..to)
                .max_by(|&a, &b| {
                    let da = (soft[a + lat] - hard[a + lat]).abs();
                    let db = (soft[b + lat] - hard[b + lat]).abs();
                    da.total_cmp(&db)
                })
                .unwrap();
            let gap = f64::from((soft[s + lat] - hard[s + lat]).abs());
            assert!(gap > 0.05, "{sr} Hz setting {os}: the curves barely differ");
            let y = curve_render(sr, os, SOFT, &at(s, &[("Curve", HARD)]));
            // Before the switch reaches the output: Soft, exactly.
            assert!(bit_equal(&y[..s], &soft[..s]), "{sr} Hz setting {os}");
            // The first 1 ms after it: still close to Soft (a fade, not a
            // jump).
            let first = frames(0.001, sr);
            let jump = max_diff(
                &y[s + lat..s + lat + first],
                &soft[s + lat..s + lat + first],
            );
            assert!(
                jump <= 0.2 * gap,
                "{sr} Hz setting {os}: jumped {jump:.4} of {gap:.4}"
            );
            // 10 ms on: Hard, give or take the DC blocker's memory of the
            // switch (a 5 Hz high-pass's transient, a few % of the change).
            let mut checked = 0;
            for i in s + lat + frames(0.012, sr)..s + lat + frames(0.03, sr) {
                let d = f64::from((hard[i] - soft[i]).abs());
                if d < 0.5 * gap {
                    continue;
                }
                checked += 1;
                let off = f64::from((y[i] - hard[i]).abs());
                assert!(
                    off <= 0.1 * d + 0.005,
                    "{sr} Hz setting {os}: frame {i} not Hard after the fade ({off} of {d})"
                );
            }
            assert!(checked > 10, "{sr} Hz setting {os}: checked {checked}");
            // Once the DC blocker has forgotten it: Hard.
            let after = s + frames(0.3, sr);
            let left = max_diff(&y[after..], &hard[after..]);
            assert!(left < 1e-4, "{sr} Hz setting {os}: not Hard ({left})");
        }
    }
}

#[test]
fn two_curve_switches_on_one_frame_keep_the_playing_curve() {
    // A preset load can switch the curve and switch it back on one frame:
    // the curve that was playing never stops, so nothing changes.
    for sr in RATES {
        for (os, _) in SETTINGS {
            for (start, other) in [(SOFT, HARD), (TUBE, TAPE)] {
                let none = curve_render(sr, os, start, &[]);
                let mut ev = at(frames(0.2, sr), &[("Curve", other)]);
                ev.extend(at(frames(0.2, sr), &[("Curve", start)]));
                let both = curve_render(sr, os, start, &ev);
                assert!(
                    bit_equal(&none, &both),
                    "{sr} Hz setting {os}: {start} → {other} → {start} changed the output"
                );
            }
        }
    }
}

#[test]
fn a_curve_switch_during_a_crossfade_waits_and_lands() {
    for sr in RATES {
        for (os, lat) in SETTINGS {
            let s = frames(0.2, sr);
            let mut ev = at(s, &[("Curve", HARD)]);
            ev.extend(at(s + frames(0.004, sr), &[("Curve", TAPE)]));
            let y = curve_render(sr, os, SOFT, &ev);
            let tape = curve_render(sr, os, TAPE, &[]);
            let soft = curve_render(sr, os, SOFT, &[]);
            let hard = curve_render(sr, os, HARD, &[]);
            // Every output sample of the fades lies within the three
            // curves' outputs (a blend of them), give or take the filters
            // and the DC blocker's transient.
            for i in s..s + lat + frames(0.03, sr) {
                let lo = soft[i].min(hard[i]).min(tape[i]) - 1e-2;
                let hi = soft[i].max(hard[i]).max(tape[i]) + 1e-2;
                assert!(
                    (lo..=hi).contains(&y[i]),
                    "{sr} Hz setting {os}: frame {i} {} outside {lo}…{hi}",
                    y[i]
                );
            }
            let after = s + frames(0.3, sr);
            assert!(
                max_diff(&y[after..], &tape[after..]) < 1e-4,
                "{sr} Hz setting {os}: did not land on Tape"
            );
        }
    }
}

#[test]
fn output_and_mix_glide_over_twenty_ms() {
    // Mix 0 with a DC input passes `Output · x` (the dry path), so an Output
    // move is a pure gain glide; a Mix move from 0 to 100 then glides to the
    // wet path, which has blocked the DC.
    for sr in RATES {
        let ramp = frames(0.02, sr);
        let n = frames(3.0, sr);
        let x = vec![0.5f32; n];
        for (os, lat) in SETTINGS {
            let s = frames(2.0, sr);
            let mut fx = configured(sr, &[("Oversampling", os), ("Mix", 0.0)]);
            let mut ev = at(s, &[("Output", 12.0)]);
            ev.extend(at(s + 2 * ramp, &[("Mix", 100.0)]));
            let (y, _) = run(fx.as_mut(), &x, &x, &ev);
            let top = 0.5 * 10f64.powf(12.0 / 20.0);
            let slope = (top - 0.5) / ramp as f64;
            for i in s..s + ramp {
                let step = f64::from(y[i + 1] - y[i]).abs();
                assert!(
                    step <= slope + 1e-6,
                    "{sr} Hz {os}: Output step {step} at {i}"
                );
            }
            assert!(
                (f64::from(y[s + ramp - 1]) - top).abs() < 1e-6,
                "{sr} Hz {os}: Output lands after {ramp} frames"
            );
            assert!(
                f64::from(y[s + ramp - 2]) < top - 1e-4,
                "{sr} Hz {os}: too fast"
            );
            // Mix 0 → 100: from `top` to the wet path's ~0 in a straight
            // line, no steps.
            let m = s + 2 * ramp;
            let worst = y[m..m + ramp + lat + 1]
                .windows(2)
                .fold(0.0f64, |w, p| w.max(f64::from(p[1] - p[0]).abs()));
            assert!(
                worst <= top / ramp as f64 + 1e-4,
                "{sr} Hz {os}: Mix step {worst}"
            );
            assert!(
                f64::from(y[m + ramp / 2]) > 0.4 * top,
                "{sr} Hz {os}: Mix too fast"
            );
            assert!(
                f64::from(y[m + ramp + lat + 10]).abs() < 1e-3,
                "{sr} Hz {os}: the wet path blocks DC"
            );
        }
    }
}

#[test]
fn a_drive_move_is_a_linear_glide_of_the_gain() {
    // Oversampling Off and the Hard curve at a low level (|u| < 1) make the
    // unit `dc_block(g·x)`, so the glide shows exactly: the gain moves in a
    // straight line from 1 to 10^(36/20) and lands after round(0.02·sr)
    // frames.
    for sr in RATES {
        let ramp = frames(0.02, sr);
        let n = frames(0.3, sr);
        let s = frames(0.1, sr);
        let x = sine(440.0, sr, n, -40.0);
        let mut fx = configured(
            sr,
            &[("Oversampling", OS_OFF), ("Curve", HARD), ("Drive", 0.0)],
        );
        let (y, _) = run(fx.as_mut(), &x, &x, &at(s, &[("Drive", 36.0)]));
        let top = 10f64.powf(36.0 / 20.0) as f32;
        let gained: Vec<f64> = x
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                let g = if i < s {
                    1.0
                } else if i + 1 - s >= ramp {
                    top
                } else {
                    let k = (i + 1 - s) as f64;
                    (1.0 + (f64::from(top) - 1.0) * k / ramp as f64) as f32
                };
                f64::from(g) * f64::from(v)
            })
            .collect();
        let want = dc_block(&gained, sr);
        let worst = y
            .iter()
            .zip(&want)
            .fold(0.0f64, |m, (a, w)| m.max((f64::from(*a) - w).abs()));
        assert!(worst < 1e-6, "{sr} Hz: off the glide by {worst:e}");
    }
}

#[test]
fn a_drive_move_glides_and_lands() {
    for sr in RATES {
        let ramp = frames(0.02, sr);
        let n = frames(0.8, sr);
        let x = sine(200.0, sr, n, -12.0);
        for (os, lat) in SETTINGS {
            let s = frames(0.2, sr);
            let mut fx = configured(sr, &[("Oversampling", os), ("Drive", 0.0)]);
            let (y, _) = run(fx.as_mut(), &x, &x, &at(s, &[("Drive", 36.0)]));
            let hot = through(sr, &[("Oversampling", os), ("Drive", 36.0)], &x);
            let cold = through(sr, &[("Oversampling", os), ("Drive", 0.0)], &x);
            // Half way through the glide it is neither.
            let mid = s + lat + ramp / 2..s + lat + ramp / 2 + 20;
            assert!(
                max_diff(&y[mid.clone()], &hot[mid.clone()]) > 1e-2,
                "{sr} {os}"
            );
            assert!(
                max_diff(&y[mid.clone()], &cold[mid.clone()]) > 1e-2,
                "{sr} {os}"
            );
            // Landed, once the DC blocker has forgotten the glide.
            let after = s + frames(0.3, sr);
            assert!(
                max_diff(&y[after..], &hot[after..]) < 1e-3,
                "{sr} Hz {os}: Drive did not land"
            );
        }
    }
}

#[test]
fn silence_and_bad_input_at_every_oversampling_setting() {
    for (os, _) in SETTINGS {
        // An impulse, then silence: never subnormal, exactly 0 within 2 s.
        let n = frames(4.0, SR);
        let x = impulse(n, 0);
        let mut fx = configured(
            SR,
            &[
                ("Oversampling", os),
                ("Asymmetry", 60.0),
                ("Tone", 2000.0),
                ("Curve", TUBE),
            ],
        );
        let (l, r) = run(fx.as_mut(), &x, &x, &[]);
        for (i, (a, b)) in l.iter().zip(&r).enumerate() {
            assert!(normal_or_zero(*a) && normal_or_zero(*b), "{os}: frame {i}");
            if i >= frames(2.0, SR) {
                assert!(*a == 0.0 && *b == 0.0, "{os}: frame {i} is {a:e}");
            }
        }
        // NaN and ∞ in, then noise: never non-finite, normal afterwards.
        let mut x: Vec<f32> = (0..300)
            .map(|i| [f32::NAN, f32::INFINITY, f32::NEG_INFINITY][i % 3])
            .collect();
        x.extend(noise(4, frames(1.0, SR)));
        let mut fx = configured(SR, &[("Oversampling", os), ("Drive", 36.0)]);
        let (l, _) = run(fx.as_mut(), &x, &x, &[]);
        assert!(l.iter().all(|v| v.is_finite()), "{os}: non-finite");
        assert!(
            l[300..].iter().all(|v| normal_or_zero(*v)),
            "{os}: subnormal"
        );
    }
}

#[test]
fn output_is_identical_for_every_block_size_at_every_setting() {
    let n = frames(1.0, SR);
    let x = noise(21, n);
    let xr = noise(22, n);
    for (os, _) in SETTINGS {
        let mut ev = at(2000, &[("Drive", 30.0), ("Curve", HARD)]);
        ev.extend(at(9000, &[("Asymmetry", 80.0), ("Tone", 3000.0)]));
        ev.extend(at(
            20_000,
            &[("Curve", TUBE), ("Mix", 40.0), ("Output", -6.0)],
        ));
        ev.extend(at(20_100, &[("Curve", SOFT)]));
        let mut want: Option<(Vec<f32>, Vec<f32>)> = None;
        for block in [1, 17, 64, 480, 4096] {
            let mut fx = configured(SR, &[("Oversampling", os)]);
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
                    "setting {os}: block {block} differs"
                ),
            }
        }
    }
}

#[test]
fn max_gain_bounds_the_measured_response() {
    let d = descriptor(ID).expect("saturator is registered");
    let declared = f64::from(d.max_gain_db);
    for sr in RATES {
        for (os, lat) in SETTINGS {
            // At a low level the Hard curve is linear (|u| < 1), so the
            // unit is a linear filter times Drive and Output: its impulse
            // response's absolute sum, in dB, plus 48 dB is the largest gain
            // any input can see. Every other curve's slope is at most 1.
            let x: Vec<f32> = impulse(frames(2.0, sr), 0)
                .iter()
                .map(|v| v * 1e-3)
                .collect();
            let y = through(
                sr,
                &[("Oversampling", os), ("Curve", HARD), ("Drive", 0.0)],
                &x,
            );
            let l1: f64 = y.iter().map(|v| f64::from(v.abs())).sum::<f64>() / 1e-3;
            let bound = 20.0 * l1.log10() + 36.0 + 12.0;
            assert!(
                bound <= declared,
                "{sr} Hz setting {os}: impulse L1 bound {bound:.2} over {declared}"
            );
            // A low-level square wave at full Drive and Output comes close.
            let half = frames(0.05, sr);
            let sq: Vec<f32> = (0..frames(0.5, sr))
                .map(|i| if (i / half) % 2 == 0 { -1e-3 } else { 1e-3 })
                .collect();
            let y = through(
                sr,
                &[
                    ("Oversampling", os),
                    ("Curve", HARD),
                    ("Drive", 36.0),
                    ("Output", 12.0),
                ],
                &sq,
            );
            let peak = y[lat..]
                .iter()
                .fold(0.0f64, |m, v| m.max(f64::from(v.abs())));
            let got = 20.0 * (peak / 1e-3).log10();
            assert!(got <= declared, "{sr} Hz setting {os}: measured {got:.2}");
            assert!(
                got >= declared - 4.0,
                "{sr} Hz setting {os}: measured {got:.2} far below {declared}"
            );
        }
    }
}
