//! The Utility unit (plug-in suite spec §11.4, plan Task 12).

use core_dsp::testing::{Event, impulse, noise, normal_or_zero, prepared, render, sine};
use core_dsp::{Category, Effect, Taper, Transport, Unit, descriptor};

const ID: &str = "utility";
/// Every test that depends on the rate runs at each of these.
const RATES: [f64; 3] = [44_100.0, 48_000.0, 96_000.0];
const SR: f64 = 48_000.0;
const OFF: f64 = 0.0;
const ON: f64 = 1.0;

type Settings<'a> = &'a [(&'a str, f64)];

fn idx(name: &str) -> usize {
    descriptor(ID)
        .expect("utility is registered")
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

/// A fresh unit at `sr` with these settings in place (as after a state
/// load: each set, then `reset` lands every glide).
fn configured(sr: f64, values: Settings) -> Box<dyn Effect> {
    let mut fx = prepared(ID, sr);
    for &(name, v) in values {
        fx.set_param(idx(name), v);
    }
    fx.reset();
    fx
}

/// `x` through a unit configured with `values`.
fn through(sr: f64, values: Settings, l: &[f32], r: &[f32]) -> (Vec<f32>, Vec<f32>) {
    let mut fx = configured(sr, values);
    run(fx.as_mut(), l, r, &[])
}

fn bit_equal(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
}

fn max_diff(a: &[f32], b: &[f32]) -> f64 {
    a.iter().zip(b).fold(0.0f64, |m, (x, y)| {
        m.max((f64::from(*x) - f64::from(*y)).abs())
    })
}

fn worst_step(y: &[f32], from: usize, to: usize) -> f32 {
    y[from..to.min(y.len())]
        .windows(2)
        .fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()))
}

fn frames(secs: f64, sr: f64) -> usize {
    (secs * sr).round() as usize
}

/// Two different tones, so every arrangement of them differs.
fn tones(sr: f64, n: usize) -> (Vec<f32>, Vec<f32>) {
    (sine(997.0, sr, n, -6.0), sine(1_313.0, sr, n, -8.0))
}

#[test]
fn descriptor_matches_the_spec() {
    let d = descriptor(ID).expect("utility is registered");
    assert_eq!(d.category, Category::Utility);
    assert_eq!(d.params.len(), 9);
    assert_eq!(d.presets.len(), 7);
    assert!(!d.key_input);
    let names: Vec<_> = d.params.iter().map(|p| p.name).collect();
    assert_eq!(
        names,
        [
            "Gain",
            "Balance",
            "Width",
            "Mono",
            "Invert Left",
            "Invert Right",
            "Swap",
            "Channel Mode",
            "DC Filter"
        ]
    );
    let p = |n: &str| &d.params[idx(n)];
    assert_eq!(
        (p("Gain").min, p("Gain").max, p("Gain").default),
        (-60.0, 24.0, 0.0)
    );
    assert_eq!(p("Gain").unit, Unit::Db);
    assert_eq!(p("Balance").unit, Unit::Percent);
    assert_eq!(
        (p("Width").min, p("Width").max, p("Width").default),
        (0.0, 200.0, 100.0)
    );
    assert!(
        d.params
            .iter()
            .all(|p| p.taper == Taper::Linear && p.automatable)
    );
    assert_eq!(
        p("Channel Mode").choices,
        ["Stereo", "Mid Only", "Side Only"]
    );
    let mut fx = prepared(ID, SR);
    assert_eq!(fx.latency(), 0);
    fx.reset();
}

#[test]
fn defaults_are_a_bit_exact_null() {
    for sr in RATES {
        let n = frames(1.0, sr);
        let (l, r) = (noise(1, n), noise(2, n));
        for block in [1usize, 64, 4096] {
            let mut fx = prepared(ID, sr);
            let (yl, yr) = render(fx.as_mut(), &l, &r, None, block, &[], &Transport::default());
            assert!(bit_equal(&yl, &l), "{sr} Hz block {block}: left");
            assert!(bit_equal(&yr, &r), "{sr} Hz block {block}: right");
        }
    }
}

#[test]
fn setting_everything_back_to_default_is_a_null_again() {
    // Away and back: once the glides and crossfades land, the null returns.
    let n = frames(1.0, SR);
    let (l, r) = (noise(3, n), noise(4, n));
    let mut fx = prepared(ID, SR);
    let mut ev = at(
        0,
        &[
            ("Gain", -9.0),
            ("Balance", 40.0),
            ("Width", 150.0),
            ("Mono", ON),
            ("Swap", ON),
            ("Invert Left", ON),
            ("Channel Mode", 2.0),
        ],
    );
    ev.extend(at(
        frames(0.3, SR),
        &[
            ("Gain", 0.0),
            ("Balance", 0.0),
            ("Width", 100.0),
            ("Mono", OFF),
            ("Swap", OFF),
            ("Invert Left", OFF),
            ("Channel Mode", 0.0),
        ],
    ));
    let (yl, yr) = run(fx.as_mut(), &l, &r, &ev);
    let from = frames(0.6, SR);
    assert!(bit_equal(&yl[from..], &l[from..]));
    assert!(bit_equal(&yr[from..], &r[from..]));
}

#[test]
fn gain_minus_six_is_exact() {
    for sr in RATES {
        let n = 4096;
        let (l, r) = (noise(5, n), noise(6, n));
        let (yl, yr) = through(sr, &[("Gain", -6.0)], &l, &r);
        let g = 10f64.powf(-6.0 / 20.0);
        for (x, y) in l.iter().chain(&r).zip(yl.iter().chain(&yr)) {
            let want = f64::from(*x) * g;
            assert!(
                (f64::from(*y) - want).abs() <= 1e-7,
                "{sr} Hz: {y} against {want}"
            );
        }
        // And a gain of +24 dB reads x·10^(24/20).
        let (hl, _) = through(sr, &[("Gain", 24.0)], &l, &r);
        let want = f64::from(l[100]) * 10f64.powf(1.2);
        assert!((f64::from(hl[100]) - want).abs() <= 1e-6);
    }
}

#[test]
fn a_gain_step_lands_exactly_after_the_ramp_and_never_zippers() {
    for sr in RATES {
        let n = frames(0.2, sr);
        let ones = vec![1.0f32; n];
        let ramp = (0.02 * sr).round() as usize;
        let s = 100;
        let mut fx = prepared(ID, sr);
        let (y, _) = run(fx.as_mut(), &ones, &ones, &at(s, &[("Gain", -12.0)]));
        let target = 10f64.powf(-12.0 / 20.0) as f32;
        assert_eq!(y[s - 1], 1.0);
        assert_ne!(
            y[s + ramp - 2],
            target,
            "{sr} Hz: still gliding a frame early"
        );
        assert_eq!(y[s + ramp - 1], target, "{sr} Hz: lands on frame {ramp}");
        assert_eq!(y[s + ramp], target);
        let slope = (1.0 - f64::from(target)) / ramp as f64;
        assert!(
            f64::from(worst_step(&y, s - 1, n)) <= slope + 1e-6,
            "{sr} Hz: a step bigger than the ramp's slope"
        );
    }
}

#[test]
fn balance_is_unity_at_centre_and_attenuates_one_side() {
    for sr in RATES {
        let n = 2048;
        let (l, r) = (noise(7, n), noise(8, n));
        let (cl, cr) = through(sr, &[("Balance", 0.0)], &l, &r);
        assert!(bit_equal(&cl, &l) && bit_equal(&cr, &r));
        // b = +100: left silent (<= -120 dB), right unity.
        let (yl, yr) = through(sr, &[("Balance", 100.0)], &l, &r);
        assert!(yl.iter().all(|v| v.abs() < 1e-6), "{sr} Hz: left is silent");
        assert!(max_diff(&yr, &r) <= 1e-6);
        // b = -100: the mirror.
        let (yl, yr) = through(sr, &[("Balance", -100.0)], &l, &r);
        assert!(yr.iter().all(|v| v.abs() < 1e-6));
        assert!(max_diff(&yl, &l) <= 1e-6);
        // b = +50: right unity, left = sqrt(2)·cos(3π/8).
        let (yl, yr) = through(sr, &[("Balance", 50.0)], &l, &r);
        let g = std::f64::consts::SQRT_2 * (3.0 * std::f64::consts::PI / 8.0).cos();
        assert!(max_diff(&yr, &r) <= 1e-6);
        for (x, y) in l.iter().zip(&yl) {
            assert!((f64::from(*y) - f64::from(*x) * g).abs() <= 1e-6, "{sr} Hz");
        }
        // b = -50: the mirror.
        let (yl, yr) = through(sr, &[("Balance", -50.0)], &l, &r);
        assert!(max_diff(&yl, &l) <= 1e-6);
        for (x, y) in r.iter().zip(&yr) {
            assert!((f64::from(*y) - f64::from(*x) * g).abs() <= 1e-6);
        }
    }
}

#[test]
fn a_balance_move_glides_without_zipper() {
    for sr in RATES {
        let n = frames(0.2, sr);
        let ones = vec![1.0f32; n];
        let mut fx = prepared(ID, sr);
        let (yl, _) = run(fx.as_mut(), &ones, &ones, &at(50, &[("Balance", 100.0)]));
        // The gain's steepest slope is 100·sqrt(2)·pi/400 per percent,
        // per frame of the 100 % over 20 ms ramp.
        let ramp = 0.02 * sr;
        let bound = 100.0 / ramp * std::f64::consts::SQRT_2 * std::f64::consts::PI / 400.0;
        assert!(
            f64::from(worst_step(&yl, 40, n)) <= bound * 1.05 + 1e-6,
            "{sr} Hz: balance zippers"
        );
        assert!(yl[n - 1].abs() < 1e-6, "lands on silence");
        assert!(yl[50 + 5] < 1.0, "it began to move");
    }
}

#[test]
fn width_zero_equals_mono_and_200_doubles_side() {
    for sr in RATES {
        let n = 4096;
        let (l, r) = (noise(9, n), noise(10, n));
        let (wl, wr) = through(sr, &[("Width", 0.0)], &l, &r);
        let (ml, mr) = through(sr, &[("Mono", ON)], &l, &r);
        assert!(
            max_diff(&wl, &ml) <= 1e-7 && max_diff(&wr, &mr) <= 1e-7,
            "{sr} Hz"
        );
        assert!(bit_equal(&ml, &mr), "mono is the same on both sides");
        let (dl, dr) = through(sr, &[("Width", 200.0)], &l, &r);
        for i in 0..n {
            let (m, s) = (
                (f64::from(l[i]) + f64::from(r[i])) / 2.0,
                (f64::from(l[i]) - f64::from(r[i])) / 2.0,
            );
            assert!((f64::from(dl[i]) - (m + 2.0 * s)).abs() <= 1e-6, "{sr} Hz");
            assert!((f64::from(dr[i]) - (m - 2.0 * s)).abs() <= 1e-6);
        }
    }
}

#[test]
fn mid_only_and_side_only_match_their_formulas() {
    for sr in RATES {
        let n = 4096;
        let (l, r) = (noise(11, n), noise(12, n));
        let (ml, mr) = through(sr, &[("Channel Mode", 1.0)], &l, &r);
        let (sl, sr_) = through(sr, &[("Channel Mode", 2.0)], &l, &r);
        for i in 0..n {
            let (a, b) = (f64::from(l[i]), f64::from(r[i]));
            assert!((f64::from(ml[i]) - (a + b) / 2.0).abs() <= 1e-7);
            assert!((f64::from(mr[i]) - (a + b) / 2.0).abs() <= 1e-7);
            assert!((f64::from(sl[i]) - (a - b) / 2.0).abs() <= 1e-7);
            assert!((f64::from(sr_[i]) + (a - b) / 2.0).abs() <= 1e-7);
        }
    }
}

#[test]
fn swap_and_invert_are_exact() {
    for sr in RATES {
        let n = 4096;
        let (l, r) = (noise(13, n), noise(14, n));
        let neg = |v: &[f32]| v.iter().map(|x| -x).collect::<Vec<_>>();
        let (a, b) = through(sr, &[("Swap", ON)], &l, &r);
        assert!(bit_equal(&a, &r) && bit_equal(&b, &l));
        let (a, b) = through(sr, &[("Invert Left", ON)], &l, &r);
        assert!(bit_equal(&a, &neg(&l)) && bit_equal(&b, &r));
        let (a, b) = through(sr, &[("Invert Right", ON)], &l, &r);
        assert!(bit_equal(&a, &l) && bit_equal(&b, &neg(&r)));
        // Swap first, then invert: Invert Left flips what was the right.
        let (a, b) = through(sr, &[("Swap", ON), ("Invert Left", ON)], &l, &r);
        assert!(bit_equal(&a, &neg(&r)) && bit_equal(&b, &l));
    }
}

#[test]
fn a_mono_source_in_a_stereo_chain_comes_out_stereo() {
    // A mono source reaches the unit as the left side alone (or on both):
    // Swap moves it right, Side Only and Width spread it.
    for sr in RATES {
        let n = 2048;
        let x = noise(15, n);
        let z = vec![0.0f32; n];
        let (a, b) = through(sr, &[("Swap", ON)], &x, &z);
        assert!(bit_equal(&b, &x) && a.iter().all(|v| *v == 0.0));
        let (a, b) = through(sr, &[("Channel Mode", 2.0)], &x, &z);
        for i in 0..n {
            assert!((f64::from(a[i]) - f64::from(x[i]) / 2.0).abs() <= 1e-7);
            assert!((f64::from(b[i]) + f64::from(x[i]) / 2.0).abs() <= 1e-7);
        }
        let (a, b) = through(sr, &[("Width", 200.0)], &x, &x);
        assert!(
            bit_equal(&a, &b),
            "a centred source stays centred at any width"
        );
        let (a, b) = through(sr, &[("Width", 0.0)], &x, &z);
        assert!(
            bit_equal(&a, &b),
            "width 0 puts a one-sided source in the middle"
        );
        assert!(max_diff(&a, &x.iter().map(|v| v / 2.0).collect::<Vec<_>>()) <= 1e-7);
    }
}

#[test]
fn dc_filter_removes_offset() {
    for sr in RATES {
        let n = frames(2.5, sr);
        let x = vec![0.25f32; n];
        let (yl, yr) = through(sr, &[("DC Filter", ON)], &x, &x);
        for y in [&yl, &yr] {
            let tail = &y[frames(2.0, sr)..];
            let mean = tail.iter().map(|v| f64::from(*v)).sum::<f64>() / tail.len() as f64;
            assert!(mean.abs() < 1e-4, "{sr} Hz: mean {mean}");
        }
        // Off, the offset stays.
        let (ol, _) = through(sr, &[], &x, &x);
        assert!(bit_equal(&ol, &x));
    }
}

#[test]
fn dc_filter_leaves_the_music_alone_and_reaches_exact_silence() {
    // 5 Hz corner: a 1 kHz tone passes within 0.01 dB.
    let n = frames(1.0, SR);
    let x = sine(1_000.0, SR, n, -6.0);
    let (y, _) = through(SR, &[("DC Filter", ON)], &x, &x);
    let tail = frames(0.5, SR);
    let gain = core_dsp::testing::goertzel_db(&y[tail..], 1000.0, SR)
        - core_dsp::testing::goertzel_db(&x[tail..], 1000.0, SR);
    assert!(gain.abs() < 0.01, "{gain} dB");
    // An impulse then silence: every sample is 0 or normal, exact 0 by 4 s.
    let n = frames(6.0, SR);
    let imp = impulse(n, 0);
    let (y, _) = through(SR, &[("DC Filter", ON)], &imp, &imp);
    assert!(y.iter().all(|v| normal_or_zero(*v)));
    assert!(y[frames(4.0, SR)..].iter().all(|v| *v == 0.0));
}

#[test]
fn switching_the_dc_filter_on_does_not_click() {
    for sr in RATES {
        let n = frames(1.0, sr);
        let s = frames(0.5, sr);
        // Offset plus a tone: the filter's output differs from the input
        // by the whole offset.
        let tone = sine(300.0, sr, n, -12.0);
        let x: Vec<f32> = tone.iter().map(|v| v + 0.3).collect();
        let mut fx = prepared(ID, sr);
        let (y, _) = run(fx.as_mut(), &x, &x, &at(s, &[("DC Filter", ON)]));
        let steady = worst_step(&x, 0, n);
        let around = worst_step(&y, s - 2, s + frames(0.05, sr));
        assert!(
            around <= steady * 1.2,
            "{sr} Hz: step {around} against the tone's {steady}"
        );
        assert!(
            y[n - 1].abs() < 0.3
                && !bit_equal(&y[s + frames(0.2, sr)..], &x[s + frames(0.2, sr)..])
        );
    }
}

/// One settings change and a tone pair, to look for clicks.
const SWITCHES: [(&str, f64); 5] = [
    ("Mono", ON),
    ("Invert Left", ON),
    ("Invert Right", ON),
    ("Swap", ON),
    ("Channel Mode", 2.0),
];

#[test]
fn structural_switches_crossfade_and_do_not_click() {
    for sr in RATES {
        let n = frames(0.6, sr);
        let s = frames(0.3, sr);
        let (l, r) = tones(sr, n);
        // The input's own worst step bounds what a smooth path can do.
        let own = worst_step(&l, 0, n).max(worst_step(&r, 0, n));
        for (name, v) in SWITCHES {
            let mut fx = prepared(ID, sr);
            let (yl, yr) = run(fx.as_mut(), &l, &r, &at(s, &[(name, v)]));
            let end = s + frames(0.03, sr);
            for (side, y) in [("left", &yl), ("right", &yr)] {
                let around = worst_step(y, s - 2, end);
                assert!(
                    around <= own * 1.5,
                    "{sr} Hz {name} {side}: step {around} against the input's {own}"
                );
            }
            // The switch did happen.
            let mut keep = prepared(ID, sr);
            let (kl, kr) = run(keep.as_mut(), &l, &r, &[]);
            assert!(
                !bit_equal(&yl[end..], &kl[end..]) || !bit_equal(&yr[end..], &kr[end..]),
                "{name}: nothing changed"
            );
        }
    }
}

#[test]
fn two_switches_on_one_frame_keep_the_playing_arrangement() {
    // A preset load can flip a switch and flip it back on one frame: the
    // arrangement that was playing never stops, so the output is the same
    // as with no change at all (and no fade runs).
    for sr in RATES {
        let n = frames(0.5, sr);
        let s = frames(0.2, sr);
        let (l, r) = tones(sr, n);
        for (name, v) in SWITCHES {
            let back = 0.0;
            for start in [None, Some((name, v))] {
                let base: Vec<(&str, f64)> = start.into_iter().collect();
                let mut none = configured(sr, &base);
                let none = run(none.as_mut(), &l, &r, &[]);
                let held = base.iter().find(|b| b.0 == name).map_or(back, |b| b.1);
                let other = if held == back { v } else { back };
                let mut ev = at(s, &[(name, other)]);
                ev.extend(at(s, &[(name, held)]));
                let mut both = configured(sr, &base);
                let both = run(both.as_mut(), &l, &r, &ev);
                assert!(
                    bit_equal(&none.0, &both.0),
                    "{sr} Hz {name} from {held}: left"
                );
                assert!(
                    bit_equal(&none.1, &both.1),
                    "{sr} Hz {name} from {held}: right"
                );
            }
        }
    }
}

#[test]
fn a_switch_during_a_crossfade_waits_and_lands_without_a_click() {
    for sr in RATES {
        let n = frames(0.8, sr);
        let s = frames(0.3, sr);
        let (l, r) = tones(sr, n);
        let own = worst_step(&l, 0, n).max(worst_step(&r, 0, n));
        // Invert Left on, then Swap on 5 ms later (mid-fade), then
        // Invert Left off again at 7 ms.
        let mut ev = at(s, &[("Invert Left", ON)]);
        ev.extend(at(s + frames(0.005, sr), &[("Swap", ON)]));
        ev.extend(at(s + frames(0.007, sr), &[("Invert Left", OFF)]));
        let mut fx = prepared(ID, sr);
        let (yl, yr) = run(fx.as_mut(), &l, &r, &ev);
        for (side, y) in [("left", &yl), ("right", &yr)] {
            assert!(
                worst_step(y, s - 2, s + frames(0.05, sr)) <= own * 1.5,
                "{sr} Hz {side}: clicks"
            );
        }
        // It ends on the final settings (only Swap on).
        let mut want = configured(sr, &[("Swap", ON)]);
        let (wl, wr) = run(want.as_mut(), &l, &r, &[]);
        let from = s + frames(0.1, sr);
        assert!(bit_equal(&yl[from..], &wl[from..]) && bit_equal(&yr[from..], &wr[from..]));
    }
}

#[test]
fn max_gain_bounds_the_measured_response() {
    let d = descriptor(ID).expect("utility is registered");
    let declared = f64::from(d.max_gain_db);
    // Stacked worst case: Gain +24, Width 200, DC filter on. Width 200 on
    // L = 1, R = -1 doubles both sides; a slow square wave of such steps
    // makes the DC filter pass each edge in full.
    let n = frames(1.0, SR);
    let half = frames(0.1, SR);
    let sq: Vec<f32> = (0..n)
        .map(|i| if (i / half) % 2 == 0 { -1.0 } else { 1.0 })
        .collect();
    let neg: Vec<f32> = sq.iter().map(|v| -v).collect();
    let mut fx = configured(SR, &[("Gain", 24.0), ("Width", 200.0), ("DC Filter", ON)]);
    let (yl, yr) = run(fx.as_mut(), &sq, &neg, &[]);
    let peak = yl
        .iter()
        .chain(&yr)
        .fold(0.0f64, |m, v| m.max(f64::from(*v).abs()));
    let got = 20.0 * peak.log10();
    assert!(
        got <= declared,
        "measured {got:.2} dB over max_gain_db {declared}"
    );
    assert!(
        got >= declared - 2.0,
        "measured {got:.2} dB is far below max_gain_db {declared}"
    );
    // The same square without the filter, and without width, measure
    // their own stages: +30 dB and +24 dB.
    let mut fx = configured(SR, &[("Gain", 24.0), ("Width", 200.0)]);
    let (yl, _) = run(fx.as_mut(), &sq, &neg, &[]);
    let p = yl.iter().fold(0.0f64, |m, v| m.max(f64::from(*v).abs()));
    assert!((20.0 * p.log10() - 30.0).abs() < 0.1);
}

#[test]
fn presets_do_what_their_names_say() {
    let d = descriptor(ID).expect("utility is registered");
    let n = 2048;
    let (l, r) = (noise(21, n), noise(22, n));
    for preset in d.presets {
        let mut fx = prepared(ID, SR);
        for &(id, v) in preset.values {
            let i = d.params.iter().position(|p| p.id == id).expect("known id");
            fx.set_param(i, v);
        }
        fx.reset();
        let (yl, yr) = run(fx.as_mut(), &l, &r, &[]);
        assert!(
            !(bit_equal(&yl, &l) && bit_equal(&yr, &r)),
            "{}: changes nothing",
            preset.name
        );
        match preset.name {
            "Mono" => assert!(bit_equal(&yl, &yr)),
            "Swap L/R" => assert!(bit_equal(&yl, &r) && bit_equal(&yr, &l)),
            "\u{2212}6 dB Pad" => {
                assert!((f64::from(yl[7]) / f64::from(l[7]) - 0.501_187).abs() < 1e-5)
            }
            "Flip Polarity" => assert!(f64::from(yl[7]) == -f64::from(l[7])),
            _ => {}
        }
    }
}

#[test]
fn automation_is_the_same_for_every_block_size() {
    for sr in [44_100.0, 96_000.0] {
        let n = 2 * sr as usize;
        let (l, r) = (noise(31, n), noise(32, n));
        let mut ev = at(1000, &[("Gain", -7.0), ("Balance", 30.0), ("Width", 60.0)]);
        ev.extend(at(30_001, &[("Mono", ON), ("DC Filter", ON)]));
        ev.extend(at(30_100, &[("Swap", ON)]));
        ev.extend(at(
            60_000,
            &[("Mono", OFF), ("Channel Mode", 2.0), ("Invert Right", ON)],
        ));
        let mut reference = prepared(ID, sr);
        let want = render(
            reference.as_mut(),
            &l,
            &r,
            None,
            4096,
            &ev,
            &Transport::default(),
        );
        for block in [1usize, 17, 64, 480] {
            let mut fx = prepared(ID, sr);
            let got = render(fx.as_mut(), &l, &r, None, block, &ev, &Transport::default());
            assert!(
                bit_equal(&got.0, &want.0) && bit_equal(&got.1, &want.1),
                "{sr} Hz block {block}"
            );
        }
    }
}
