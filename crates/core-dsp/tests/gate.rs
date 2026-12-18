//! The Gate unit (plug-in suite spec §11.8, §13, §18, plan Task 16): the
//! threshold with hysteresis, ratio and range (expander or gate), attack,
//! hold and release times, the key input and its two filters, and the
//! 10 ms crossfades of its structural switches.

use core_dsp::testing::{Event, noise, peak_db, prepared, render, sine};
use core_dsp::{Category, Effect, Taper, Transport, Unit, descriptor, preset_values};

const ID: &str = "gate";
/// Every test that depends on the rate runs at each of these.
const RATES: [f64; 3] = [44_100.0, 48_000.0, 96_000.0];
const SR: f64 = 48_000.0;

type Settings<'a> = &'a [(&'a str, f64)];
type Key<'a> = Option<(&'a [f32], &'a [f32])>;

fn idx(name: &str) -> usize {
    descriptor(ID)
        .expect("gate is registered")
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

/// A square wave of `period` frames whose magnitude is `level(i)` dBFS at
/// frame `i`: a level detector reads exactly that level every frame, and
/// the gain `y/x` is measurable on every frame.
fn square(n: usize, period: usize, level: impl Fn(usize) -> f64) -> Vec<f32> {
    (0..n)
        .map(|i| {
            let a = lin(level(i)) as f32;
            if (i / (period / 2).max(1)) % 2 == 0 {
                a
            } else {
                -a
            }
        })
        .collect()
}

/// `x` with a raised-cosine fade-in over its first `len` frames.
fn faded_in(x: &[f32], len: usize) -> Vec<f32> {
    x.iter()
        .enumerate()
        .map(|(i, &v)| {
            if i < len {
                let w = 0.5 - 0.5 * (std::f64::consts::PI * i as f64 / len as f64).cos();
                (f64::from(v) * w) as f32
            } else {
                v
            }
        })
        .collect()
}

/// A constant-magnitude signal (a square wave near 1 kHz) at `level` dBFS.
fn steady(n: usize, sr: f64, level: f64) -> Vec<f32> {
    square(n, frames(0.001, sr), |_| level)
}

/// The gain at each frame, `y/x`, where `|x| > floor`; `None` elsewhere.
fn gains(x: &[f32], y: &[f32], floor: f32) -> Vec<Option<f64>> {
    x.iter()
        .zip(y)
        .map(|(&a, &b)| (a.abs() > floor).then(|| f64::from(b) / f64::from(a)))
        .collect()
}

/// Every frame's gain; panics if one cannot be measured.
fn all_gains(x: &[f32], y: &[f32]) -> Vec<f64> {
    gains(x, y, 0.0)
        .into_iter()
        .enumerate()
        .map(|(i, g)| g.unwrap_or_else(|| panic!("frame {i} has no input")))
        .collect()
}

/// A side-chain filter switch: what, the parameter, the key, from, to,
/// the raw path's share at which the gate moves, whether it opens.
type SwitchCase<'a> = (&'a str, &'a str, Vec<f32>, f64, f64, f64, bool);

/// The largest move between consecutive measured gains (frames with no
/// reading are skipped).
fn worst_step(g: &[Option<f64>]) -> f64 {
    let vals: Vec<f64> = g.iter().flatten().copied().collect();
    vals.windows(2)
        .fold(0.0f64, |m, w| m.max((w[1] - w[0]).abs()))
}

/// How many times `open` changes along `g`.
fn transitions(g: &[f64], open: impl Fn(f64) -> bool) -> usize {
    g.windows(2).filter(|w| open(w[0]) != open(w[1])).count()
}

// ---------------------------------------------------------------- descriptor

#[test]
fn the_descriptor_matches_the_spec_table() {
    let d = descriptor(ID).expect("gate is registered");
    assert_eq!(d.name, "Gate");
    assert_eq!(d.category, Category::Dynamics);
    assert!(d.key_input, "the gate takes a key");
    assert_eq!(d.state_version, 1);
    let want: [(&str, f64, f64, f64, Taper, Unit); 10] = [
        ("Threshold", -90.0, 0.0, -40.0, Taper::Linear, Unit::Db),
        ("Hysteresis", 0.0, 12.0, 3.0, Taper::Linear, Unit::Db),
        ("Ratio", 1.0, 100.0, 10.0, Taper::Log, Unit::Ratio),
        ("Range", 0.0, 90.0, 60.0, Taper::Linear, Unit::Db),
        ("Attack", 0.01, 100.0, 1.0, Taper::Log, Unit::Ms),
        ("Hold", 0.0, 2000.0, 50.0, Taper::Linear, Unit::Ms),
        ("Release", 1.0, 3000.0, 150.0, Taper::Log, Unit::Ms),
        ("SC High-Pass", 20.0, 2000.0, 20.0, Taper::Log, Unit::Hz),
        (
            "SC Low-Pass",
            1000.0,
            20_000.0,
            20_000.0,
            Taper::Log,
            Unit::Hz,
        ),
        ("Gain Reduction", -90.0, 0.0, 0.0, Taper::Linear, Unit::Db),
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
        assert!(p.choices.is_empty(), "{} is continuous", p.name);
    }
    for p in &d.params[..9] {
        assert!(p.automatable && !p.read_only, "{} is automatable", p.name);
    }
    let gr = &d.params[9];
    assert!(
        gr.read_only && !gr.automatable,
        "Gain Reduction is read-only"
    );
}

#[test]
fn presets_are_the_spec_four() {
    let d = descriptor(ID).unwrap();
    // (name, threshold, ratio, range, attack, hold, release); the rest take
    // their defaults.
    let want: [(&str, f64, f64, f64, f64, f64, f64); 4] = [
        ("Drum Gate", -30.0, 10.0, 60.0, 1.0, 20.0, 80.0),
        ("Noise Gate", -50.0, 10.0, 40.0, 1.0, 50.0, 150.0),
        ("Gentle Expander", -40.0, 2.0, 15.0, 1.0, 50.0, 150.0),
        ("Keyed Trance Gate", -30.0, 10.0, 60.0, 0.1, 0.0, 30.0),
    ];
    assert_eq!(d.presets.len(), want.len());
    for (pr, (name, thr, ratio, range, att, hold, rel)) in d.presets.iter().zip(want) {
        assert_eq!(pr.name, name);
        assert_eq!(
            preset_values(d, pr),
            vec![
                (1, thr),
                (2, 3.0),
                (3, ratio),
                (4, range),
                (5, att),
                (6, hold),
                (7, rel),
                (8, 20.0),
                (9, 20_000.0),
            ],
            "{name}"
        );
    }
}

#[test]
fn latency_is_zero() {
    for sr in RATES {
        let mut fx = configured(sr, &[("SC High-Pass", 300.0), ("SC Low-Pass", 3000.0)]);
        assert_eq!(fx.latency(), 0, "{sr} Hz");
        let x = sine(997.0, sr, frames(0.1, sr), -6.0);
        let _ = run(fx.as_mut(), &x, &x, Some((&x, &x)), &[]);
        assert_eq!(fx.latency(), 0, "{sr} Hz after processing");
    }
}

#[test]
fn the_gate_never_boosts() {
    // max_gain_db is 0: whatever the settings and the key, no output
    // sample is louder than its input sample.
    let d = descriptor(ID).unwrap();
    assert_eq!(d.max_gain_db, 0.0);
    let settings: [Settings; 4] = [
        &[],
        &[("Ratio", 1.0)],
        &[("Range", 0.0), ("Threshold", 0.0)],
        &[
            ("Threshold", -20.0),
            ("Hysteresis", 0.0),
            ("Ratio", 2.0),
            ("Range", 90.0),
            ("Attack", 0.01),
            ("Hold", 0.0),
            ("Release", 1.0),
            ("SC High-Pass", 400.0),
            ("SC Low-Pass", 2000.0),
        ],
    ];
    for sr in RATES {
        let n = frames(0.5, sr);
        let x: Vec<f32> = noise(71, n).iter().map(|v| v * 2.0).collect();
        let xr: Vec<f32> = noise(72, n).iter().map(|v| v * 0.1).collect();
        for set in settings {
            for key in [None, Some((&xr[..], &x[..]))] {
                let mut fx = configured(sr, set);
                let (l, r) = run(fx.as_mut(), &x, &xr, key, &[]);
                for i in 0..n {
                    assert!(
                        l[i].abs() <= x[i].abs() && r[i].abs() <= xr[i].abs(),
                        "{sr} Hz, {set:?}, keyed {}: frame {i} boosted",
                        key.is_some()
                    );
                }
                assert!(
                    peak_db(&l) <= peak_db(&x) + f64::from(d.max_gain_db),
                    "{sr} Hz: peak over max_gain_db"
                );
                assert!(fx.gain_reduction_db() <= 0.0);
            }
        }
    }
}

// --------------------------------------------------- the brief's six tests

#[test]
fn below_threshold_it_closes_to_its_range() {
    // Open on a −20 dBFS sine first, then drop to −60: once hold, release
    // and 100 ms have passed, the output sits Range (60 dB) under the
    // input.
    for sr in RATES {
        let hold = 0.05;
        let release = 0.15;
        let drop = frames(0.2, sr);
        let n = drop + frames(hold + release + 0.1 + 0.2, sr);
        let loud = sine(1000.0, sr, n, -20.0);
        let quiet = sine(1000.0, sr, n, -60.0);
        let x: Vec<f32> = (0..n)
            .map(|i| if i < drop { loud[i] } else { quiet[i] })
            .collect();
        let mut fx = configured(
            sr,
            &[
                ("Threshold", -40.0),
                ("Ratio", 100.0),
                ("Range", 60.0),
                ("Hold", hold * 1000.0),
                ("Release", release * 1000.0),
            ],
        );
        let (l, r) = run(fx.as_mut(), &x, &x, None, &[]);
        let opened = peak_db(&l[drop - frames(0.05, sr)..drop]);
        assert!((opened - -20.0).abs() <= 0.1, "{sr} Hz: open at {opened}");
        let from = drop + frames(hold + release + 0.1, sr);
        let out = peak_db(&l[from..]);
        assert!(
            (out - (-60.0 - 60.0)).abs() <= 1.0,
            "{sr} Hz: closed output peak {out} dBFS, want −120 ± 1"
        );
        assert!(bit_equal(&l, &r), "{sr} Hz: one gain for both sides");
        let gr = fx.gain_reduction_db();
        assert!((gr - -60.0).abs() <= 0.01, "{sr} Hz: gain reduction {gr}");
    }
}

#[test]
fn above_threshold_it_opens_to_unity() {
    // Closed under a −60 dBFS sine, then a −20 dBFS one: unity ± 0.1 dB once
    // attack + 5 ms have passed.
    for sr in RATES {
        for attack in [1.0, 10.0] {
            let rise = frames(0.5, sr);
            let n = rise + frames(0.3, sr);
            let quiet = sine(1000.0, sr, n, -60.0);
            let loud = sine(1000.0, sr, n, -20.0);
            let x: Vec<f32> = (0..n)
                .map(|i| if i < rise { quiet[i] } else { loud[i] })
                .collect();
            let mut fx = configured(sr, &[("Attack", attack)]);
            let (l, _) = run(fx.as_mut(), &x, &x, None, &[]);
            let shut = peak_db(&l[rise - frames(0.05, sr)..rise]);
            assert!(shut < -60.0 - 50.0, "{sr} Hz: closed before at {shut}");
            let from = rise + frames(attack * 0.001 + 0.005, sr);
            for (i, g) in gains(&x[from..], &l[from..], lin(-30.0) as f32)
                .into_iter()
                .enumerate()
            {
                if let Some(g) = g {
                    assert!(
                        db(g).abs() <= 0.1,
                        "{sr} Hz, attack {attack}: {} dB at {} ms after the rise",
                        db(g),
                        (from - rise + i) as f64 * 1000.0 / sr
                    );
                }
            }
            assert_eq!(fx.gain_reduction_db(), 0.0, "{sr} Hz: open reads 0");
        }
    }
}

#[test]
fn hysteresis_stops_chatter() {
    // Ruling P11: Hold 0, Attack 0.01 ms, Release 1 ms for both halves, so
    // only the hysteresis can stop the chatter. Two signals hover at the
    // −40 dB threshold: one alternating −39/−41 dBFS every 20 ms, one
    // wandering at random within ±1 dB of it every millisecond.
    for sr in RATES {
        let n = frames(2.0, sr);
        let step = frames(0.02, sr);
        let ms = frames(0.001, sr);
        let wander = noise(81, n / ms + 1);
        let signals: [(&str, Vec<f32>); 2] = [
            (
                "alternating",
                square(n, frames(0.001, sr), |i| {
                    if (i / step) % 2 == 0 { -39.0 } else { -41.0 }
                }),
            ),
            (
                "wandering",
                square(n, frames(0.001, sr), |i| {
                    -40.0 + 2.0 * f64::from(wander[i / ms])
                }),
            ),
        ];
        for (what, x) in &signals {
            let count = |hysteresis: f64| {
                let mut fx = configured(
                    sr,
                    &[
                        ("Threshold", -40.0),
                        ("Hysteresis", hysteresis),
                        ("Hold", 0.0),
                        ("Attack", 0.01),
                        ("Release", 1.0),
                    ],
                );
                let (l, _) = run(fx.as_mut(), x, x, None, &[]);
                // Ratio 10: closed at −41 dBFS is −9 dB; call it open above
                // half of that.
                transitions(&all_gains(x, &l), |g| db(g) > -4.5)
            };
            let with = count(4.0);
            assert!(
                with <= 1,
                "{sr} Hz, {what}: {with} transitions at hysteresis 4"
            );
            let without = count(0.0);
            assert!(
                without >= 10,
                "{sr} Hz, {what}: {without} transitions at hysteresis 0"
            );
        }
    }
}

#[test]
fn hold_keeps_it_open() {
    // A −10 dBFS burst, then "silence" at −70 dBFS (under the threshold,
    // but measurable): the gain stays exactly 1 for Hold, then releases.
    for sr in RATES {
        for hold in [5.0, 50.0, 500.0] {
            let end = frames(0.2, sr);
            let n = end + frames(hold * 0.001 + 0.3, sr);
            let x = square(
                n,
                frames(0.001, sr),
                |i| if i < end { -10.0 } else { -70.0 },
            );
            let mut fx = configured(sr, &[("Hold", hold), ("Ratio", 100.0)]);
            let (l, _) = run(fx.as_mut(), &x, &x, None, &[]);
            let g = all_gains(&x, &l);
            let first_shut = (end..n).find(|&i| g[i] < 1.0).expect("it closes");
            let want = end + frames(hold * 0.001, sr);
            assert!(
                first_shut.abs_diff(want) <= 1,
                "{sr} Hz, hold {hold} ms: unity until frame {first_shut}, want {want} ± 1"
            );
            assert!(
                g[end - frames(0.05, sr)..first_shut]
                    .iter()
                    .all(|&v| v == 1.0),
                "{sr} Hz, hold {hold} ms: exactly unity while held"
            );
            assert!(
                (db(g[n - 1]) - -60.0).abs() <= 0.01,
                "{sr} Hz, hold {hold} ms: closes to its range after, {}",
                db(g[n - 1])
            );
        }
    }
}

#[test]
fn the_key_opens_it_when_given() {
    for sr in RATES {
        let n = frames(1.0, sr);
        let x = sine(997.0, sr, n, -60.0);
        let k = sine(211.0, sr, n, -10.0);
        let from = frames(0.3, sr);
        let mut fx = configured(sr, &[]);
        let (l, _) = run(fx.as_mut(), &x, &x, Some((&k, &k)), &[]);
        let g = peak_db(&l[from..]) - peak_db(&x[from..]);
        assert!(g.abs() <= 0.1, "{sr} Hz: {g} dB with the key: open");
        assert_eq!(fx.gain_reduction_db(), 0.0);
        let mut fx = configured(sr, &[]);
        let (l, _) = run(fx.as_mut(), &x, &x, None, &[]);
        let g = peak_db(&l[from..]) - peak_db(&x[from..]);
        assert!(
            (g - -60.0).abs() <= 1.0,
            "{sr} Hz: {g} dB without the key: closed"
        );
    }
}

#[test]
fn sc_filters_shape_the_key() {
    // A 50 Hz key at −10 dBFS: a 500 Hz high-pass takes it 40 dB down,
    // under the threshold, so the gate stays closed; at 20 Hz (off) it
    // opens. Likewise a 10 kHz key and a 1 kHz low-pass, off at 20 kHz.
    for sr in RATES {
        let n = frames(1.0, sr);
        let x = sine(997.0, sr, n, -60.0);
        let from = frames(0.3, sr);
        let cases = [
            ("SC High-Pass", 50.0, 500.0, 20.0),
            ("SC Low-Pass", 10_000.0, 1000.0, 20_000.0),
        ];
        for (name, key_hz, on, off) in cases {
            // Faded in over 50 ms, as a real key starts: a sine switched
            // on at full level rings the filter on its own.
            let k = faded_in(&sine(key_hz, sr, n, -10.0), frames(0.05, sr));
            let mut fx = configured(sr, &[(name, on)]);
            let (l, _) = run(fx.as_mut(), &x, &x, Some((&k, &k)), &[]);
            let g = peak_db(&l) - peak_db(&x);
            assert!(
                g <= -59.0,
                "{sr} Hz, {name} {on}: {g} dB, the gate opened on a filtered-out key"
            );
            let mut fx = configured(sr, &[(name, off)]);
            let (l, _) = run(fx.as_mut(), &x, &x, Some((&k, &k)), &[]);
            let g = peak_db(&l[from..]) - peak_db(&x[from..]);
            assert!(g.abs() <= 0.1, "{sr} Hz, {name} off: {g} dB, want open");
        }
    }
}

// ------------------------------------------------------ threshold and curve

#[test]
fn it_opens_at_the_threshold_and_closes_below_threshold_minus_hysteresis() {
    // Constant levels, fast times, a hard gate: −40.5 stays closed; −39.9
    // opens; −45.9 stays open (hysteresis 6); −46.1 closes.
    for sr in RATES {
        let seg = frames(0.05, sr);
        let levels = [-40.5, -39.9, -45.9, -46.1];
        let n = seg * levels.len();
        let x = square(n, frames(0.001, sr), |i| levels[i / seg]);
        let mut fx = configured(
            sr,
            &[
                ("Threshold", -40.0),
                ("Hysteresis", 6.0),
                ("Ratio", 100.0),
                ("Range", 60.0),
                ("Attack", 0.01),
                ("Hold", 0.0),
                ("Release", 1.0),
            ],
        );
        let (l, _) = run(fx.as_mut(), &x, &x, None, &[]);
        let g = all_gains(&x, &l);
        let end = |s: usize| db(g[(s + 1) * seg - 1]);
        // Closed at −40.5: (−0.5)·(100 − 1) = −49.5 dB, above the range.
        assert!((end(0) - -49.5).abs() < 0.01, "{sr} Hz: −40.5 → {}", end(0));
        assert_eq!(end(1), 0.0, "{sr} Hz: −39.9 opens");
        assert_eq!(end(2), 0.0, "{sr} Hz: −45.9 stays open");
        assert!((end(3) - -60.0).abs() < 0.01, "{sr} Hz: −46.1 → {}", end(3));
    }
}

#[test]
fn a_sine_hovering_at_the_threshold_does_not_chatter() {
    // A real signal: a 1 kHz sine whose peak alternates −39/−41 dBFS every
    // 200 ms, at the default hold, attack and release. Hold bridges the
    // waveform's own zero crossings; the hysteresis keeps it open through
    // the dips.
    for sr in RATES {
        let n = frames(2.0, sr);
        let seg = frames(0.2, sr);
        let hi = sine(1000.0, sr, n, -39.0);
        let lo = sine(1000.0, sr, n, -41.0);
        let x: Vec<f32> = (0..n)
            .map(|i| if (i / seg) % 2 == 0 { hi[i] } else { lo[i] })
            .collect();
        let count = |hysteresis: f64| {
            let mut fx = configured(sr, &[("Threshold", -40.0), ("Hysteresis", hysteresis)]);
            let (l, _) = run(fx.as_mut(), &x, &x, None, &[]);
            // The gain over each 5 ms window (5 cycles), by peaks.
            let w = frames(0.005, sr);
            let g: Vec<f64> = (0..n / w)
                .map(|j| lin(peak_db(&l[j * w..(j + 1) * w]) - peak_db(&x[j * w..(j + 1) * w])))
                .collect();
            transitions(&g, |g| db(g) > -4.5)
        };
        let with = count(4.0);
        assert!(with <= 1, "{sr} Hz: {with} transitions at hysteresis 4");
        let without = count(0.0);
        assert!(
            without >= 8,
            "{sr} Hz: {without} transitions at hysteresis 0"
        );
    }
}

#[test]
fn the_expander_follows_its_ratio_down_to_its_range() {
    // Below the threshold the gain is (level − threshold)·(ratio − 1) dB,
    // never deeper than Range.
    let cases: [(f64, f64, f64, f64); 5] = [
        // (ratio, range, level, want dB)
        (2.0, 15.0, -45.0, -5.0),
        (2.0, 15.0, -50.0, -10.0),
        (2.0, 15.0, -60.0, -15.0),
        (4.0, 30.0, -45.0, -15.0),
        (100.0, 45.0, -41.0, -45.0),
    ];
    for sr in RATES {
        for (ratio, range, level, want) in cases {
            let n = frames(0.2, sr);
            let x = steady(n, sr, level);
            let mut fx = configured(
                sr,
                &[
                    ("Threshold", -40.0),
                    ("Ratio", ratio),
                    ("Range", range),
                    ("Hold", 0.0),
                    ("Attack", 0.01),
                    ("Release", 1.0),
                ],
            );
            let (l, _) = run(fx.as_mut(), &x, &x, None, &[]);
            let got = db(f64::from(l[n - 1]) / f64::from(x[n - 1]));
            assert!(
                (got - want).abs() <= 0.01,
                "{sr} Hz, {ratio}:1, range {range}, {level} dBFS: {got} dB, want {want}"
            );
            let gr = f64::from(fx.gain_reduction_db());
            assert!((gr - want).abs() <= 0.01, "{sr} Hz: reads {gr}");
        }
    }
}

#[test]
fn ratio_one_and_range_zero_are_transparent() {
    for sr in RATES {
        let n = frames(0.5, sr);
        let x: Vec<f32> = noise(11, n).iter().map(|v| v * 0.01).collect();
        let xr: Vec<f32> = noise(12, n).iter().map(|v| v * 0.01).collect();
        let quiet = vec![0.0f32; n];
        for set in [[("Ratio", 1.0)], [("Range", 0.0)]] {
            for key in [
                None,
                Some((&quiet[..], &quiet[..])),
                Some((&xr[..], &x[..])),
            ] {
                let mut fx = configured(sr, &set);
                let (l, r) = run(fx.as_mut(), &x, &xr, key, &[]);
                assert!(
                    bit_equal(&l, &x) && bit_equal(&r, &xr),
                    "{sr} Hz, {set:?}, keyed {}: bit-exact",
                    key.is_some()
                );
                assert_eq!(fx.gain_reduction_db(), 0.0);
            }
        }
    }
}

#[test]
fn a_fresh_gate_starts_closed() {
    // No burst of noise at the start of playback: a new or reset gate is
    // closed until the level reaches the threshold.
    for sr in RATES {
        let n = frames(0.3, sr);
        let x: Vec<f32> = noise(13, n).iter().map(|v| v * 0.001).collect();
        let mut fx = configured(sr, &[]);
        let (l, _) = run(fx.as_mut(), &x, &x, None, &[]);
        for i in 0..n {
            assert!(
                f64::from(l[i].abs()) <= f64::from(x[i].abs()) * lin(-59.99),
                "{sr} Hz: frame {i} passed {} of {}",
                l[i],
                x[i]
            );
        }
    }
}

// --------------------------------------------- attack and release, no clicks

#[test]
fn attack_takes_its_time_without_a_click() {
    // From closed (−60 dB) to open: the gain rises in a straight line and
    // lands on exactly 1 after Attack, no faster.
    for sr in RATES {
        for attack in [0.5, 1.0, 10.0, 100.0] {
            let rise = frames(0.3, sr);
            let n = rise + frames(attack * 0.001 + 0.05, sr);
            let x = square(
                n,
                frames(0.001, sr),
                |i| if i < rise { -70.0 } else { -10.0 },
            );
            let mut fx = configured(sr, &[("Attack", attack), ("Ratio", 100.0)]);
            let (l, _) = run(fx.as_mut(), &x, &x, None, &[]);
            let g = all_gains(&x, &l);
            let floor = lin(-60.0);
            assert!((g[rise - 1] / floor - 1.0).abs() < 1e-5, "{sr} Hz: closed");
            let len = frames(attack * 0.001, sr);
            let landed = (rise..n).find(|&i| g[i] == 1.0).expect("it opens");
            assert!(
                landed.abs_diff(rise + len - 1) <= 1,
                "{sr} Hz, attack {attack} ms: open at frame {} of the rise, want {}",
                landed - rise,
                len - 1
            );
            let step = (1.0 - floor) / len as f64;
            for i in rise - 1..n - 1 {
                let d = g[i + 1] - g[i];
                assert!(
                    (-1e-6..=step * 1.001 + 1e-6).contains(&d),
                    "{sr} Hz, attack {attack} ms: frame {i} moved {d}, the attack's step is {step}"
                );
            }
            let half = g[rise + len / 2 - 1];
            assert!(
                (half - (floor + 0.5 * (1.0 - floor))).abs() < 2.0 * step + 1e-5,
                "{sr} Hz, attack {attack} ms: half way at {half}"
            );
        }
    }
}

#[test]
fn release_takes_its_time_without_a_click() {
    // From open to closed after Hold: the gain falls evenly in dB and lands
    // on the range after Release.
    for sr in RATES {
        for release in [1.0, 30.0, 150.0, 3000.0] {
            for range in [20.0, 60.0, 90.0] {
                let fall = frames(0.2, sr);
                let n = fall + frames(release * 0.001 + 0.05, sr);
                let x = square(
                    n,
                    frames(0.001, sr),
                    |i| if i < fall { -10.0 } else { -60.0 },
                );
                let mut fx = configured(
                    sr,
                    &[
                        ("Release", release),
                        ("Range", range),
                        ("Ratio", 100.0),
                        ("Hold", 0.0),
                    ],
                );
                let (l, _) = run(fx.as_mut(), &x, &x, None, &[]);
                let g = all_gains(&x, &l);
                assert_eq!(g[fall - 1], 1.0, "{sr} Hz: open before");
                let len = frames(release * 0.001, sr);
                let floor = lin(-range);
                let landed = (fall..n)
                    .find(|&i| (g[i] / floor - 1.0).abs() < 1e-5)
                    .expect("it closes");
                assert!(
                    landed.abs_diff(fall + len - 1) <= 1,
                    "{sr} Hz, release {release} ms, range {range}: closed at frame {} \
                     of the fall, want {}",
                    landed - fall,
                    len - 1
                );
                let per_frame = -range / len as f64;
                for i in fall..landed {
                    let d = db(g[i + 1]) - db(g[i]);
                    assert!(
                        (d - per_frame).abs() < 1e-3 || i + 1 == landed,
                        "{sr} Hz, release {release} ms: frame {i} fell {d} dB, \
                         want {per_frame}"
                    );
                }
                // The biggest gain step is the first one.
                let first = 1.0 - lin(per_frame);
                let worst = worst_step(&gains(&x[fall - 10..], &l[fall - 10..], 0.0));
                assert!(
                    worst <= first * 1.001 + 1e-6,
                    "{sr} Hz, release {release} ms: step {worst} > {first}"
                );
            }
        }
    }
}

// ------------------------------------------------------- meters and rows

#[test]
fn gain_reduction_reads_back() {
    for sr in RATES {
        let n = frames(0.5, sr);
        let x = steady(n, sr, -70.0);
        for range in [0.0, 15.0, 60.0, 90.0] {
            let mut fx = configured(sr, &[("Range", range), ("Ratio", 100.0)]);
            let _ = run(fx.as_mut(), &x, &x, None, &[]);
            let gr = f64::from(fx.gain_reduction_db());
            assert!(
                (gr - -range).abs() <= 0.01 && gr <= 0.0,
                "{sr} Hz, range {range}: {gr}"
            );
        }
        let loud = steady(n, sr, -10.0);
        let mut fx = configured(sr, &[]);
        let _ = run(fx.as_mut(), &loud, &loud, None, &[]);
        assert_eq!(fx.gain_reduction_db(), 0.0, "{sr} Hz: open reads 0");
    }
}

#[test]
fn the_read_only_row_takes_no_value() {
    let n = frames(0.3, SR);
    let x = sine(997.0, SR, n, -45.0);
    let mut a = configured(SR, &[]);
    let (want, _) = run(a.as_mut(), &x, &x, None, &[]);
    let mut b = configured(SR, &[]);
    let (got, _) = run(
        b.as_mut(),
        &x,
        &x,
        None,
        &at(1000, &[("Gain Reduction", -90.0)]),
    );
    assert!(bit_equal(&want, &got));
}

#[test]
fn both_sides_get_one_gain_from_the_louder() {
    for sr in RATES {
        let n = frames(0.5, sr);
        let loud = steady(n, sr, -20.0);
        let quiet = steady(n, sr, -70.0);
        let cases: [(&[f32], &[f32], Key); 3] = [
            (&loud, &quiet, None),
            (&quiet, &loud, None),
            (&quiet, &quiet, Some((&quiet[..], &loud[..]))),
        ];
        for (case, (xl, xr, key)) in cases.into_iter().enumerate() {
            let mut fx = configured(sr, &[]);
            let (l, r) = run(fx.as_mut(), xl, xr, key, &[]);
            let from = frames(0.1, sr);
            assert!(
                bit_equal(&l[from..], &xl[from..]) && bit_equal(&r[from..], &xr[from..]),
                "{sr} Hz, case {case}: the louder side opens both"
            );
        }
    }
}

// --------------------------------------------------------------------- key

#[test]
fn no_key_means_the_input_drives_the_detector() {
    // An unrouted key is passed as None and acts as no key at all, not as
    // a silent key: a loud input opens the gate itself.
    for sr in RATES {
        let n = frames(0.5, sr);
        let x = sine(997.0, sr, n, -10.0);
        let from = frames(0.1, sr);
        let mut fx = configured(sr, &[]);
        let (l, _) = run(fx.as_mut(), &x, &x, None, &[]);
        assert!(
            bit_equal(&l[from..], &x[from..]),
            "{sr} Hz: open with no key"
        );
        // A silent key, by contrast, keeps it shut.
        let z = vec![0.0f32; n];
        let mut fx = configured(sr, &[]);
        let (l, _) = run(fx.as_mut(), &x, &x, Some((&z, &z)), &[]);
        let g = peak_db(&l[from..]) - peak_db(&x[from..]);
        assert!(
            (g - -60.0).abs() <= 0.01,
            "{sr} Hz: a silent key shuts it: {g}"
        );
    }
}

#[test]
fn removing_the_key_returns_to_internal_detection() {
    // The input's own detector runs all the time, so when the key goes the
    // gate takes the input's state within the 10 ms crossfade, both ways.
    for sr in RATES {
        let part = frames(0.5, sr);
        let back = frames(0.012, sr);
        for (what, input, key, want) in [
            ("opens on a loud input", -20.0, -80.0, 0.0),
            ("closes on a quiet input", -70.0, -10.0, -60.0),
        ] {
            let x = steady(2 * part, sr, input);
            let k = steady(part, sr, key);
            let mut fx = configured(sr, &[("Ratio", 100.0)]);
            let (a, _) = run(fx.as_mut(), &x[..part], &x[..part], Some((&k, &k)), &[]);
            let keyed = db(f64::from(a[part - 1]) / f64::from(x[part - 1]));
            assert!(
                (keyed - (-60.0 - want)).abs() <= 0.01,
                "{sr} Hz, {what}: {keyed} dB under the key"
            );
            let (b, _) = run(fx.as_mut(), &x[part..], &x[part..], None, &[]);
            for (i, g) in all_gains(&x[part + back..], &b[back..])
                .into_iter()
                .enumerate()
            {
                assert!(
                    (db(g) - want).abs() <= 0.01,
                    "{sr} Hz, {what}: {} dB at {} ms after the key left",
                    db(g),
                    (back + i) as f64 * 1000.0 / sr
                );
            }
        }
    }
}

#[test]
fn the_key_arriving_and_leaving_crossfades_over_ten_ms() {
    // The input alone opens the gate; a silent key, once routed, closes
    // it. Both paths are settled, so the gain glides in a straight line
    // between them over 10 ms each way, never a jump.
    for sr in RATES {
        let part = frames(0.3, sr);
        let x = steady(3 * part, sr, -20.0);
        let k = vec![0.0f32; part];
        let mut fx = configured(sr, &[("Ratio", 100.0)]);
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
        let g = all_gains(&x, &y);
        let fade = frames(0.01, sr);
        let floor = lin(-60.0);
        let delta = 1.0 - floor;
        for (what, from) in [("arrival", part), ("departure", 2 * part)] {
            let window: Vec<Option<f64>> = g[from - 50..from + fade + 50]
                .iter()
                .map(|&v| Some(v))
                .collect();
            let worst = worst_step(&window);
            assert!(
                worst <= delta / fade as f64 * 1.01 + 1e-6,
                "{sr} Hz, {what}: step {worst}, fade step {}",
                delta / fade as f64
            );
            let third = g[from + fade / 3];
            assert!(
                (third - 1.0).abs() > 0.2 * delta && (third - floor).abs() > 0.2 * delta,
                "{sr} Hz, {what}: {third} a third of the way"
            );
        }
        assert!(
            g[part + fade..2 * part]
                .iter()
                .all(|&v| (v / floor - 1.0).abs() < 1e-5)
        );
        assert!(g[2 * part + fade..].iter().all(|&v| v == 1.0));
    }
}

#[test]
fn sc_filters_also_filter_the_internal_detector() {
    for sr in RATES {
        let n = frames(1.0, sr);
        let from = frames(0.3, sr);
        for (name, hz, on, off) in [
            ("SC High-Pass", 50.0, 500.0, 20.0),
            ("SC Low-Pass", 10_000.0, 1000.0, 20_000.0),
        ] {
            let x = sine(hz, sr, n, -10.0);
            let mut fx = configured(sr, &[(name, on)]);
            let (l, _) = run(fx.as_mut(), &x, &x, None, &[]);
            let g = peak_db(&l[from..]) - peak_db(&x[from..]);
            assert!((g - -60.0).abs() <= 1.0, "{sr} Hz, {name} {on}: {g} dB");
            let mut fx = configured(sr, &[(name, off)]);
            let (l, _) = run(fx.as_mut(), &x, &x, None, &[]);
            let g = peak_db(&l[from..]) - peak_db(&x[from..]);
            assert!(g.abs() <= 0.1, "{sr} Hz, {name} off: {g} dB");
        }
    }
}

// ---------------------------------------------------- structural switches

#[test]
fn turning_an_sc_filter_on_or_off_crossfades_the_detector() {
    // Hold 0, hysteresis 0 and a fast attack and release, so the gate
    // follows the detector at once: a hard switch would move it on the
    // switch's frame. With the 10 ms crossfade the detector's input glides
    // from one path to the other, and the gate moves only when the glide
    // crosses the threshold (−40 dB), most of the way through.
    for sr in RATES {
        let fade = frames(0.01, sr);
        let n = frames(0.6, sr);
        let f = frames(0.3, sr);
        let x = steady(n, sr, -70.0);
        let dc = |level: f64| vec![lin(level) as f32; n];
        // ± at the Nyquist rate: every low-pass design has a zero there.
        let nyquist = |level: f64| -> Vec<f32> {
            (0..n)
                .map(|i| {
                    let a = lin(level) as f32;
                    if i % 2 == 0 { a } else { -a }
                })
                .collect()
        };
        let cases: [SwitchCase; 3] = [
            // DC at −39 dBFS, blocked by the high-pass; it opens once the
            // raw share passes lin(−1 dB) = 0.89.
            (
                "high-pass off",
                "SC High-Pass",
                dc(-39.0),
                300.0,
                20.0,
                0.89,
                true,
            ),
            // DC at −10 dBFS; it closes once the raw share falls under
            // lin(−30 dB) = 0.03, 97 % of the way.
            (
                "high-pass on",
                "SC High-Pass",
                dc(-10.0),
                20.0,
                300.0,
                0.968,
                false,
            ),
            // Nyquist at −39 dBFS, blocked by the low-pass.
            (
                "low-pass off",
                "SC Low-Pass",
                nyquist(-39.0),
                1000.0,
                20_000.0,
                0.89,
                true,
            ),
        ];
        for (what, name, key, from, to, share, opens) in &cases {
            let set = [
                ("Hold", 0.0),
                ("Attack", 0.01),
                ("Release", 1.0),
                ("Hysteresis", 0.0),
                ("Ratio", 100.0),
                (*name, *from),
            ];
            let mut fx = configured(sr, &set);
            let (y, _) = run(
                fx.as_mut(),
                &x,
                &x,
                Some((&key[..], &key[..])),
                &at(f, &[(*name, *to)]),
            );
            let g = all_gains(&x, &y);
            let floor = lin(-60.0);
            let (before, after) = if *opens { (floor, 1.0) } else { (1.0, floor) };
            assert!(
                g[f - fade..f]
                    .iter()
                    .all(|&v| (v / before - 1.0).abs() < 1e-5),
                "{sr} Hz, {what}: settled before the switch"
            );
            // Opening: the gain reaches unity (the expander's curve lifts
            // it a little before, just under the threshold). Closing: the
            // gain leaves unity.
            let moved = (f..n)
                .find(|&i| if *opens { g[i] == 1.0 } else { g[i] < 1.0 })
                .expect("the switch moves the gate");
            let lo = f + (share * fade as f64 * 0.95) as usize;
            assert!(
                (lo..=f + fade + 2).contains(&moved),
                "{sr} Hz, {what}: the gate moved {} frames after the switch \
                 (fade {fade}, want about {})",
                moved - f,
                (share * fade as f64) as usize
            );
            assert!(
                (g[n - 1] / after - 1.0).abs() < 1e-5,
                "{sr} Hz, {what}: lands at {} dB",
                db(g[n - 1])
            );
        }
    }
}

#[test]
fn sweeping_an_sc_filter_never_rings_the_gate_open() {
    // A DC key at −10 dBFS, wholly in the high-pass's stop band, while the
    // filter sweeps across its range in 20 ms and back: the detector must
    // stay shut.
    for sr in RATES {
        let n = frames(0.6, sr);
        let f = frames(0.3, sr);
        let x = steady(n, sr, -70.0);
        let dc = vec![lin(-10.0) as f32; n];
        let cases: [(&str, &[f32], f64, f64); 2] = [
            ("SC High-Pass", &dc, 2000.0, 21.0),
            ("SC High-Pass", &dc, 21.0, 2000.0),
        ];
        for (name, key, from, to) in cases {
            let set = [
                ("Hold", 0.0),
                ("Attack", 0.01),
                ("Release", 1.0),
                ("Hysteresis", 0.0),
                ("Ratio", 100.0),
                (name, from),
            ];
            let mut fx = configured(sr, &set);
            let mut ev = at(f, &[(name, to)]);
            ev.extend(at(f + frames(0.1, sr), &[(name, from)]));
            let (y, _) = run(fx.as_mut(), &x, &x, Some((key, key)), &ev);
            let g = all_gains(&x, &y);
            let floor = lin(-60.0);
            for (i, &v) in g.iter().enumerate().skip(frames(0.2, sr)) {
                assert!(
                    (v / floor - 1.0).abs() < 1e-5,
                    "{sr} Hz, {name} {from} → {to}: {} dB at frame {i}",
                    db(v)
                );
            }
        }
    }
}

#[test]
fn two_switches_on_one_frame_keep_the_playing_path() {
    for sr in RATES {
        let n = frames(0.6, sr);
        // Noise hovering about the threshold, so the detector decides on
        // most frames.
        let x: Vec<f32> = noise(41, n).iter().map(|v| v * 0.05).collect();
        let xr: Vec<f32> = noise(42, n).iter().map(|v| v * 0.05).collect();
        let k = sine(61.0, sr, n, -30.0);
        let f = frames(0.3, sr);
        let switches: [(&str, f64, f64); 2] = [
            ("SC High-Pass", 20.0, 250.0),
            ("SC Low-Pass", 20_000.0, 2500.0),
        ];
        for (name, a, b) in switches {
            for (start, other) in [(a, b), (b, a)] {
                for key in [None, Some((&k[..], &k[..]))] {
                    let set = [
                        ("Threshold", -35.0),
                        ("Hold", 0.0),
                        ("Attack", 0.1),
                        ("Release", 5.0),
                        (name, start),
                    ];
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
        let x: Vec<f32> = noise(51, n).iter().map(|v| v * 0.05).collect();
        let xr: Vec<f32> = noise(52, n).iter().map(|v| v * 0.05).collect();
        let k = sine(80.0, sr, n, -30.0);
        let mut ev = at(
            frames(0.1, sr),
            &[("Threshold", -35.0), ("SC Low-Pass", 3000.0)],
        );
        ev.extend(at(
            frames(0.2, sr),
            &[("SC High-Pass", 150.0), ("Hold", 3.0)],
        ));
        ev.extend(at(
            frames(0.2, sr) + 5,
            &[("SC Low-Pass", 20_000.0), ("Range", 30.0)],
        ));
        ev.extend(at(
            frames(0.7, sr),
            &[("SC High-Pass", 20.0), ("Ratio", 2.0), ("Hysteresis", 0.0)],
        ));
        let split = frames(0.5, sr);
        let mut want: Option<(Vec<f32>, Vec<f32>)> = None;
        for block in [1, 7, 64, 512, 4096] {
            let mut fx = configured(sr, &[("Hold", 0.0), ("Attack", 0.1), ("Release", 5.0)]);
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
    let x: Vec<f32> = noise(61, n).iter().map(|v| v * 0.05).collect();
    let xr: Vec<f32> = noise(62, n).iter().map(|v| v * 0.05).collect();
    let set = [
        ("SC High-Pass", 120.0),
        ("SC Low-Pass", 5000.0),
        ("Hold", 10.0),
    ];
    for key in [None, Some((&xr[..], &x[..]))] {
        let mut fresh = configured(SR, &set);
        let (wl, wr) = run(fresh.as_mut(), &x, &xr, key, &[]);
        let mut used = configured(SR, &set);
        let loud: Vec<f32> = x.iter().map(|v| v * 20.0).collect();
        let _ = run(used.as_mut(), &loud, &loud, Some((&loud, &xr)), &[]);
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
