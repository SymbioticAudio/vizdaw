//! The Channel EQ unit (plug-in suite spec §11.1, plan Task 8).

use core_dsp::dsp::{Coeffs, FilterKind};
use core_dsp::testing::{
    Event, goertzel_db, impulse, noise, normal_or_zero, peak_db, prepared, render, sine,
};
use core_dsp::{Category, Effect, Transport, descriptor};

const SR: f64 = 48_000.0;
const ID: &str = "channel-eq";

fn transport() -> Transport {
    Transport {
        playing: true,
        beats: 0.0,
        tempo_bpm: 120.0,
    }
}

/// The index of the parameter called `name`.
fn idx(name: &str) -> usize {
    descriptor(ID)
        .expect("channel-eq is registered")
        .params
        .iter()
        .position(|p| p.name == name)
        .unwrap_or_else(|| panic!("no parameter {name}"))
}

/// Events at frame 0 setting each named parameter.
fn at_start(values: &[(&str, f64)]) -> Vec<Event> {
    values
        .iter()
        .map(|&(name, value)| Event {
            frame: 0,
            index: idx(name),
            value,
        })
        .collect()
}

/// Renders the same mono signal on both sides, returns the left output.
fn run(fx: &mut dyn Effect, x: &[f32], events: &[Event]) -> Vec<f32> {
    let (l, r) = render(fx, x, x, None, 512, events, &transport());
    assert_eq!(l, r, "both sides match for the same input");
    l
}

/// The gain at `freq` with these settings: a 2 s sine at −12 dBFS, measured
/// over its second second (whole cycles for every frequency used here).
fn gain_at(freq: f64, sr: f64, values: &[(&str, f64)]) -> f64 {
    let n = 2 * sr as usize;
    let x = sine(freq, sr, n, -12.0);
    let mut fx = prepared(ID, sr);
    let y = run(fx.as_mut(), &x, &at_start(values));
    let half = n / 2;
    goertzel_db(&y[half..], freq, sr) - goertzel_db(&x[half..], freq, sr)
}

#[test]
fn the_unit_is_registered_with_its_table() {
    let d = descriptor(ID).expect("channel-eq is registered");
    assert_eq!(d.name, "Channel EQ");
    assert_eq!(d.category, Category::Eq);
    assert_eq!(d.params.len(), 23);
    assert_eq!(d.presets.len(), 7);
    assert!(!d.key_input);
    let names: Vec<&str> = d.params.iter().map(|p| p.name).collect();
    assert_eq!(
        names,
        [
            "Input",
            "HPF",
            "HPF Freq",
            "HPF Slope",
            "LF Freq",
            "LF Gain",
            "LF Q",
            "LMF Freq",
            "LMF Gain",
            "LMF Q",
            "MF Freq",
            "MF Gain",
            "MF Q",
            "HMF Freq",
            "HMF Gain",
            "HMF Q",
            "HF Freq",
            "HF Gain",
            "HF Q",
            "LPF",
            "LPF Freq",
            "LPF Slope",
            "Output",
        ]
    );
    let hpf_freq = &d.params[idx("HPF Freq")];
    assert_eq!(
        (hpf_freq.min, hpf_freq.max, hpf_freq.default),
        (10.0, 2000.0, 80.0)
    );
    assert_eq!(hpf_freq.taper, core_dsp::Taper::Log);
    assert_eq!(
        d.params[idx("LPF Slope")].choices,
        &["6 dB/oct", "12 dB/oct", "18 dB/oct", "24 dB/oct"]
    );
    assert_eq!(d.params[idx("LPF Slope")].default, 1.0);
    assert_eq!(d.params[idx("LPF Freq")].default, 18_000.0);
    assert_eq!(d.params[idx("LF Q")].default, 0.707);
    let presets: Vec<&str> = d.presets.iter().map(|p| p.name).collect();
    assert_eq!(
        presets,
        [
            "Flat",
            "Low Cut",
            "Vocal Presence",
            "Kick Punch",
            "Bass Clarity",
            "Bright Air",
            "Telephone",
        ]
    );
    let fx = prepared(ID, SR);
    assert_eq!(fx.latency(), 0);
    assert_eq!(fx.gain_reduction_db(), 0.0);
}

#[test]
fn defaults_are_a_bit_exact_null() {
    let n = 2 * SR as usize;
    let x = noise(3, n);
    let xr = noise(4, n);
    let mut fx = prepared(ID, SR);
    let (l, r) = render(fx.as_mut(), &x, &xr, None, 512, &[], &transport());
    for (i, (a, b)) in x.iter().zip(&l).enumerate() {
        assert_eq!(a.to_bits(), b.to_bits(), "left frame {i}");
    }
    for (i, (a, b)) in xr.iter().zip(&r).enumerate() {
        assert_eq!(a.to_bits(), b.to_bits(), "right frame {i}");
    }
}

#[test]
fn a_band_set_back_to_zero_is_a_null_again() {
    // MF +6 dB, then back to 0 at 0.5 s: after its 20 ms ramp the band is
    // skipped again, so the output is the input bit for bit.
    let n = SR as usize;
    let x = noise(11, n);
    let mf = idx("MF Gain");
    let ev = [
        Event {
            frame: 0,
            index: mf,
            value: 6.0,
        },
        Event {
            frame: 24_000,
            index: mf,
            value: 0.0,
        },
    ];
    let mut fx = prepared(ID, SR);
    let y = run(fx.as_mut(), &x, &ev);
    assert_ne!(y[..24_000], x[..24_000], "the band is heard while on");
    let from = 24_000 + 960;
    for i in from..n {
        assert_eq!(y[i].to_bits(), x[i].to_bits(), "frame {i}");
    }
}

#[test]
fn mid_band_peak_reads_its_gain() {
    let set = [("MF Gain", 6.0), ("MF Freq", 1000.0), ("MF Q", 1.0)];
    let at_1k = gain_at(1000.0, SR, &set);
    assert!((at_1k - 6.0).abs() <= 0.1, "at 1 kHz: {at_1k}");
    let at_100 = gain_at(100.0, SR, &set);
    assert!(at_100.abs() <= 0.1, "at 100 Hz: {at_100}");
}

#[test]
fn hpf_slopes_meet_their_orders() {
    let hpf = |slope: f64| [("HPF", 1.0), ("HPF Freq", 100.0), ("HPF Slope", slope)];
    let at_fc = gain_at(100.0, SR, &hpf(1.0));
    assert!((at_fc + 3.0).abs() <= 0.2, "12 dB/oct at 100 Hz: {at_fc}");
    let at_25 = gain_at(25.0, SR, &hpf(1.0));
    assert!(at_25 <= -23.0, "12 dB/oct at 25 Hz: {at_25}");
    let at_25 = gain_at(25.0, SR, &hpf(3.0));
    assert!(at_25 <= -47.0, "24 dB/oct at 25 Hz: {at_25}");
}

/// The magnitude in dB of an `order`-th order digital Butterworth pass
/// (bilinear, prewarped at `fc`) at `f`.
fn butterworth_db(order: i32, high: bool, fc: f64, f: f64, sr: f64) -> f64 {
    let w = (std::f64::consts::PI * f / sr).tan();
    let wc = (std::f64::consts::PI * fc / sr).tan();
    let ratio = if high { wc / w } else { w / wc };
    -10.0 * (1.0 + ratio.powi(2 * order)).log10()
}

#[test]
fn every_pass_slope_matches_its_butterworth_response() {
    // Slope index 0..=3 is order 1..=4 (6 to 24 dB/oct); 18 dB/oct is a
    // first-order section and a second-order one.
    for slope in 0..4 {
        let order = slope + 1;
        for f in [25.0, 50.0, 100.0, 200.0, 400.0] {
            let got = gain_at(
                f,
                SR,
                &[
                    ("HPF", 1.0),
                    ("HPF Freq", 100.0),
                    ("HPF Slope", slope as f64),
                ],
            );
            let want = butterworth_db(order, true, 100.0, f, SR);
            assert!(
                (got - want).abs() <= 0.1,
                "HPF order {order} at {f} Hz: {got}, want {want}"
            );
        }
        for f in [250.0, 500.0, 1000.0, 2000.0, 4000.0] {
            let got = gain_at(
                f,
                SR,
                &[
                    ("LPF", 1.0),
                    ("LPF Freq", 1000.0),
                    ("LPF Slope", slope as f64),
                ],
            );
            let want = butterworth_db(order, false, 1000.0, f, SR);
            assert!(
                (got - want).abs() <= 0.1,
                "LPF order {order} at {f} Hz: {got}, want {want}"
            );
        }
    }
}

#[test]
fn shelves_reach_their_gain_far_from_the_corner() {
    let lf = gain_at(20.0, SR, &[("LF Gain", 4.0), ("LF Freq", 100.0)]);
    assert!((lf - 4.0).abs() <= 0.2, "LF shelf at 20 Hz: {lf}");
    let hf = gain_at(20_000.0, SR, &[("HF Gain", 4.0), ("HF Freq", 8000.0)]);
    assert!((hf - 4.0).abs() <= 0.2, "HF shelf at 20 kHz: {hf}");
    // Half the shelf's gain at its corner.
    let corner = gain_at(100.0, SR, &[("LF Gain", 4.0), ("LF Freq", 100.0)]);
    assert!((corner - 2.0).abs() <= 0.2, "LF shelf at 100 Hz: {corner}");
}

#[test]
fn in_and_out_gain_are_exact() {
    let n = SR as usize;
    let x = sine(440.0, SR, n, -6.0);
    let mut fx = prepared(ID, SR);
    let y = run(
        fx.as_mut(),
        &x,
        &at_start(&[("Input", 6.0), ("Output", -6.0)]),
    );
    for (i, (a, b)) in x.iter().zip(&y).enumerate() {
        assert!((a - b).abs() <= 1e-6, "frame {i}: {a} became {b}");
    }
    // Input alone: +6 dB exactly once its 20 ms ramp has landed.
    let mut fx = prepared(ID, SR);
    let y = run(fx.as_mut(), &x, &at_start(&[("Input", 6.0)]));
    let g = 10f64.powf(6.0 / 20.0);
    for i in 960..n {
        let want = f64::from(x[i]) * g;
        assert!(
            (f64::from(y[i]) - want).abs() <= 1e-6,
            "frame {i}: {} want {want}",
            y[i]
        );
    }
    // The ramp takes round(0.02·sr) frames, never jumping.
    assert!(y[10].abs() < (f64::from(x[10]).abs() * g) as f32 || x[10] == 0.0);
}

#[test]
fn frequencies_above_nyquist_are_clamped() {
    for (sr, extra) in [(44_100.0, false), (32_000.0, true)] {
        let n = sr as usize;
        let x = noise(5, n);
        let mut set = vec![("HMF Freq", 20_000.0), ("HMF Gain", 12.0)];
        if extra {
            set.extend([
                ("HF Freq", 20_000.0),
                ("HF Gain", 12.0),
                ("LPF", 1.0),
                ("LPF Freq", 20_000.0),
                ("HPF", 1.0),
                ("HPF Freq", 2000.0),
            ]);
        }
        let mut fx = prepared(ID, sr);
        let y = run(fx.as_mut(), &x, &at_start(&set));
        assert!(y.iter().all(|s| s.is_finite()), "{sr} Hz: non-finite");
        let peak = peak_db(&y) - peak_db(&x);
        assert!(peak <= 26.0, "{sr} Hz: the output grew by {peak} dB");
        assert!(peak > 0.0, "{sr} Hz: the band does something");
    }
}

/// The largest step between neighbouring samples.
fn worst_step(y: &[f32]) -> f32 {
    y.windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()))
}

#[test]
fn sweeping_a_frequency_has_no_zipper() {
    // MF at +12 dB on a 440 Hz sine at −12 dBFS (peak 1.0 after the band,
    // a natural step of at most 0.058 between samples).
    let n = SR as usize;
    let x = sine(440.0, SR, n, -12.0);
    let f = idx("MF Freq");
    let start = || at_start(&[("MF Gain", 12.0), ("MF Freq", 100.0)]);

    // Automated 100 → 8000 Hz over 1 s, in 100 log steps.
    let mut ev = start();
    for k in 1..100 {
        ev.push(Event {
            frame: k * 480,
            index: f,
            value: 100.0 * 80f64.powf(k as f64 / 99.0),
        });
    }
    let mut fx = prepared(ID, SR);
    let y = run(fx.as_mut(), &x, &ev);
    let worst = worst_step(&y);
    assert!(worst <= 0.1, "swept: largest step between samples: {worst}");
    assert!(peak_db(&y) > -6.0, "the band boosts the sine somewhere");

    // The same range in one automation step at 0.5 s: the 20 ms glide and
    // the 16-frame updates keep it smooth (an instant jump steps by 0.13).
    let mut ev = start();
    ev.push(Event {
        frame: 24_000,
        index: f,
        value: 8000.0,
    });
    let mut fx = prepared(ID, SR);
    let y = run(fx.as_mut(), &x, &ev);
    let worst = worst_step(&y);
    assert!(
        worst <= 0.1,
        "one step: largest step between samples: {worst}"
    );
}

/// Every stage active: both passes and all five bands.
fn everything_on() -> Vec<(&'static str, f64)> {
    vec![
        ("HPF", 1.0),
        ("HPF Freq", 40.0),
        ("HPF Slope", 2.0),
        ("LF Gain", 3.0),
        ("LMF Gain", -4.0),
        ("MF Gain", 5.0),
        ("HMF Gain", -2.0),
        ("HF Gain", 6.0),
        ("LPF", 1.0),
        ("LPF Freq", 15_000.0),
        ("LPF Slope", 0.0),
        ("Input", 3.0),
    ]
}

#[test]
fn band_automation_is_the_same_for_every_block_size() {
    let n = 2 * SR as usize;
    let x = noise(21, n);
    let xr = noise(22, n);
    let mut ev = at_start(&everything_on());
    for (frame, name, value) in [
        (1_000, "MF Freq", 5000.0),
        (7_777, "MF Q", 4.0),
        (12_345, "HPF Slope", 3.0),
        (20_001, "LMF Gain", 0.0),
        (30_000, "LPF", 0.0),
        (40_003, "HF Freq", 1500.0),
        (50_000, "Output", -9.0),
    ] {
        ev.push(Event {
            frame,
            index: idx(name),
            value,
        });
    }
    let mut want: Option<(Vec<f32>, Vec<f32>)> = None;
    for block in [1, 16, 17, 64, 480, 4096] {
        let mut fx = prepared(ID, SR);
        let got = render(fx.as_mut(), &x, &xr, None, block, &ev, &transport());
        match &want {
            None => want = Some(got),
            Some(w) => {
                for i in 0..n {
                    assert_eq!(w.0[i].to_bits(), got.0[i].to_bits(), "block {block} L {i}");
                    assert_eq!(w.1[i].to_bits(), got.1[i].to_bits(), "block {block} R {i}");
                }
            }
        }
    }
}

#[test]
fn every_stage_on_stays_normal_after_an_impulse_and_goes_silent() {
    let n = 10 * SR as usize;
    let x = impulse(n, 0);
    let mut fx = prepared(ID, SR);
    let y = run(fx.as_mut(), &x, &at_start(&everything_on()));
    for (i, s) in y.iter().enumerate() {
        assert!(normal_or_zero(*s), "frame {i} is {s:e}");
    }
    assert!(y[0] != 0.0, "the impulse passes");
    let tail = &y[n - 4800..];
    assert!(tail.iter().all(|&s| s == 0.0), "exact silence by 10 s");
}

#[test]
fn nan_input_with_every_stage_on_never_reaches_the_output() {
    let n = SR as usize;
    let mut x: Vec<f32> = (0..512)
        .map(|i| if i % 2 == 0 { f32::NAN } else { f32::INFINITY })
        .collect();
    x.extend(noise(31, n));
    let mut fx = prepared(ID, SR);
    let y = run(fx.as_mut(), &x, &at_start(&everything_on()));
    for (i, s) in y.iter().enumerate() {
        assert!(s.is_finite() && normal_or_zero(*s), "frame {i} is {s}");
    }
    assert!(peak_db(&y[512..]) > -30.0, "noise still passes afterwards");
}

#[test]
fn presets_shape_the_sound_as_named() {
    let d = descriptor(ID).expect("channel-eq is registered");
    let preset = |name: &str| -> Vec<(&'static str, f64)> {
        let p = d
            .presets
            .iter()
            .find(|p| p.name == name)
            .unwrap_or_else(|| panic!("no preset {name}"));
        core_dsp::preset_values(d, p)
            .into_iter()
            .map(|(id, v)| (d.params[(id - 1) as usize].name, v))
            .collect()
    };
    // Telephone: a band around 1.5 kHz, both ends cut hard.
    let tel = preset("Telephone");
    let mid = gain_at(1500.0, SR, &tel);
    let low = gain_at(100.0, SR, &tel);
    let high = gain_at(12_000.0, SR, &tel);
    assert!(mid > 2.0, "Telephone at 1.5 kHz: {mid}");
    assert!(low < -40.0, "Telephone at 100 Hz: {low}");
    assert!(high < -40.0, "Telephone at 12 kHz: {high}");
    // Low Cut: −3 dB at 80 Hz.
    let cut = gain_at(80.0, SR, &preset("Low Cut"));
    assert!((cut + 3.0).abs() <= 0.2, "Low Cut at 80 Hz: {cut}");
    // Flat is the null.
    let flat = gain_at(1000.0, SR, &preset("Flat"));
    assert_eq!(flat, 0.0, "Flat at 1 kHz");
}

#[test]
fn max_gain_bounds_every_static_response() {
    // Input + Output at +24 each, then every band at +24 stacked at its
    // worst frequency and Q (a shelf with a high Q overshoots its gain).
    let d = descriptor(ID).expect("channel-eq is registered");
    let range = |name: &str| {
        let p = &d.params[idx(name)];
        (p.min, p.max)
    };
    let bands = [
        (FilterKind::LowShelf, "LF"),
        (FilterKind::Peak, "LMF"),
        (FilterKind::Peak, "MF"),
        (FilterKind::Peak, "HMF"),
        (FilterKind::HighShelf, "HF"),
    ];
    for sr in [44_100.0, 48_000.0, 96_000.0, 192_000.0] {
        let mut total = 48.0;
        for (kind, band) in bands {
            let (fmin, fmax) = range(&format!("{band} Freq"));
            let (qmin, qmax) = range(&format!("{band} Q"));
            let mut worst = f64::MIN;
            for fi in 0..=8 {
                let f = fmin * (fmax / fmin).powf(f64::from(fi) / 8.0);
                for qi in 0..=4 {
                    let q = qmin * (qmax / qmin).powf(f64::from(qi) / 4.0);
                    let c = Coeffs::design(kind, f, q, 24.0, sr);
                    for k in 0..=400 {
                        let at = 10.0 * (sr * 0.5 / 10.0).powf(f64::from(k) / 400.0);
                        worst = worst.max(c.magnitude_db(at, sr));
                    }
                }
            }
            total += worst;
        }
        assert!(
            total <= f64::from(d.max_gain_db),
            "{sr} Hz: stacked worst case {total} dB over max_gain_db {}",
            d.max_gain_db
        );
    }
}

/// The largest step between samples in `y[from..to]`.
fn worst_step_in(y: &[f32], from: usize, to: usize) -> f32 {
    worst_step(&y[from..to])
}

/// A name, the sine's frequency, the settings before, and the switch.
type SwitchCase = (
    &'static str,
    f64,
    Vec<(&'static str, f64)>,
    (&'static str, f64),
);

#[test]
fn switching_a_pass_or_its_slope_does_not_click() {
    // Each case: the signal, the settings before, and the switch at 0.5 s.
    // A hard switch steps far beyond the signal's own sample-to-sample
    // change (turning the HPF off under a 50 Hz sine jumps from ~0 to the
    // sine); the 10 ms crossfade keeps every step within it + 0.002.
    let n = SR as usize;
    let cases: [SwitchCase; 6] = [
        (
            "HPF on",
            50.0,
            vec![("HPF Freq", 400.0), ("HPF Slope", 3.0)],
            ("HPF", 1.0),
        ),
        (
            "HPF off",
            50.0,
            vec![("HPF", 1.0), ("HPF Freq", 400.0), ("HPF Slope", 3.0)],
            ("HPF", 0.0),
        ),
        (
            "HPF slope",
            400.0,
            vec![("HPF", 1.0), ("HPF Freq", 400.0), ("HPF Slope", 0.0)],
            ("HPF Slope", 3.0),
        ),
        (
            "LPF on",
            2000.0,
            vec![("LPF Freq", 1000.0), ("LPF Slope", 3.0)],
            ("LPF", 1.0),
        ),
        (
            "LPF off",
            2000.0,
            vec![("LPF", 1.0), ("LPF Freq", 1000.0), ("LPF Slope", 3.0)],
            ("LPF", 0.0),
        ),
        (
            "LPF slope",
            1000.0,
            vec![("LPF", 1.0), ("LPF Freq", 1000.0), ("LPF Slope", 0.0)],
            ("LPF Slope", 3.0),
        ),
    ];
    let mut clicks = Vec::new();
    for (what, freq, before, (name, value)) in cases {
        let x = sine(freq, SR, n, -6.0);
        let own = worst_step(&x);
        // Switch a quarter cycle past 0.5 s, at a peak of the sine.
        let at = n / 2 + (SR / (4.0 * freq)).round() as usize;
        let mut ev = at_start(&before);
        ev.push(Event {
            frame: at,
            index: idx(name),
            value,
        });
        let mut fx = prepared(ID, SR);
        let y = run(fx.as_mut(), &x, &ev);
        // From well after the start-up transient to the end.
        let worst = worst_step_in(&y, n / 4, n);
        if worst > own + 0.002 {
            clicks.push(format!(
                "{what}: a step of {worst} against the signal's own {own}"
            ));
        }
    }
    assert!(clicks.is_empty(), "{}", clicks.join("\n"));
}

#[test]
fn two_switches_on_one_frame_still_crossfade() {
    // A preset load applies On and then Slope on the same frame (ids in
    // order). The second switch must keep the path that was playing as the
    // one fading out. Telephone from the defaults turns both passes on and
    // to 24 dB/oct; Flat afterwards turns them off and back to 12 dB/oct.
    // A 50 Hz sine, switched at its peaks.
    let d = descriptor(ID).expect("channel-eq is registered");
    let n = SR as usize;
    let x = sine(50.0, SR, n, -6.0);
    let own = worst_step(&x);
    let preset_at = |name: &str, frame: usize| -> Vec<Event> {
        let p = d
            .presets
            .iter()
            .find(|p| p.name == name)
            .unwrap_or_else(|| panic!("no preset {name}"));
        core_dsp::preset_values(d, p)
            .into_iter()
            .map(|(id, value)| Event {
                frame,
                index: (id - 1) as usize,
                value,
            })
            .collect()
    };
    let mut clicks = Vec::new();
    // Plain On + Slope on one frame, for each pass.
    for (what, on, slope) in [("HPF", "HPF", "HPF Slope"), ("LPF", "LPF", "LPF Slope")] {
        let mut ev = at_start(&[("HPF Freq", 400.0), ("LPF Freq", 1000.0)]);
        let at = n / 2 + 240;
        for (name, value) in [(on, 1.0), (slope, 3.0)] {
            ev.push(Event {
                frame: at,
                index: idx(name),
                value,
            });
        }
        let sig = if what == "HPF" {
            x.clone()
        } else {
            sine(2000.0, SR, n, -6.0)
        };
        let own = worst_step(&sig);
        let mut fx = prepared(ID, SR);
        let y = run(fx.as_mut(), &sig, &ev);
        let worst = worst_step_in(&y, n / 4, n);
        if worst > own + 0.002 {
            clicks.push(format!(
                "{what} on + slope: a step of {worst} against {own}"
            ));
        }
    }
    // Telephone at 0.25 s, Flat at 0.75 s.
    let mut ev = preset_at("Telephone", n / 4 + 240);
    ev.extend(preset_at("Flat", 3 * n / 4 + 240));
    let mut fx = prepared(ID, SR);
    let y = run(fx.as_mut(), &x, &ev);
    let worst = worst_step(&y);
    if worst > own + 0.002 {
        clicks.push(format!(
            "Telephone then Flat: a step of {worst} against {own}"
        ));
    }
    assert!(clicks.is_empty(), "{}", clicks.join("\n"));
}

/// The largest pole radius of a section (first or second order).
fn pole_radius(c: &Coeffs) -> f64 {
    let disc = c.a1 * c.a1 - 4.0 * c.a2;
    if disc < 0.0 {
        c.a2.sqrt()
    } else {
        let s = disc.sqrt();
        ((-c.a1 + s) / 2.0).abs().max(((-c.a1 - s) / 2.0).abs())
    }
}

#[test]
fn every_section_is_stable_up_to_nyquist() {
    // Every kind the unit designs, at every rate, frequency up to just
    // below Nyquist (the design clamps to 0.49·sr), Q over the widest
    // range any parameter or Butterworth set uses, gain at ±24 and 0.
    let kinds = [
        FilterKind::Peak,
        FilterKind::LowShelf,
        FilterKind::HighShelf,
        FilterKind::HighPass,
        FilterKind::LowPass,
        FilterKind::HighPass1,
        FilterKind::LowPass1,
    ];
    let mut qs: Vec<f64> = (0..=40)
        .map(|i| 0.1 * 100f64.powf(f64::from(i) / 40.0))
        .collect();
    qs.extend([
        0.3,
        0.541_196_100_146_197,
        0.707,
        1.306_562_964_876_376_5,
        2.0,
    ]);
    let mut checked = 0;
    for sr in [44_100.0f64, 48_000.0, 96_000.0, 192_000.0] {
        for kind in kinds {
            for fi in 0..=200 {
                let f = 10.0 * (sr * 0.4999 / 10.0).powf(f64::from(fi) / 200.0);
                for &q in &qs {
                    for gain in [-24.0, 0.0, 24.0] {
                        let c = Coeffs::design(kind, f, q, gain, sr);
                        let r = pole_radius(&c);
                        assert!(
                            r < 1.0,
                            "{kind:?} at {f} Hz, Q {q}, {gain} dB, {sr} Hz: pole radius {r}"
                        );
                        checked += 1;
                    }
                }
            }
        }
    }
    assert!(checked > 100_000, "{checked} designs checked");
}
