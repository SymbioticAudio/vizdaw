//! The Modulation unit (plug-in suite spec §11.7, §13, plan Task 15):
//! chorus, flanger and phaser behind one Mode switch, the LFO (free and
//! synced), Spread, smoothing, the 10 ms crossfades of Mode and Stages,
//! and the loop's largest gain.

use core_dsp::testing::{
    Event, goertzel_db, impulse, noise, peak_db, prepared, render, rms_db, sine,
};
use core_dsp::{Category, DIVISIONS, Effect, Taper, Transport, Unit, descriptor};

const ID: &str = "modulation";
const SR: f64 = 48_000.0;
/// Every test that depends on the rate runs at each of these.
const RATES: [f64; 3] = [44_100.0, 48_000.0, 96_000.0];

const ON: f64 = 1.0;
/// Mode indices.
const CHORUS: f64 = 0.0;
const FLANGER: f64 = 1.0;
const PHASER: f64 = 2.0;
const MODES: [f64; 3] = [CHORUS, FLANGER, PHASER];
/// Stages indices (2, 4, 6, 8, 12).
const TWO_STAGES: f64 = 0.0;
const SIX_STAGES: f64 = 2.0;
/// Division indices.
const QUARTER: f64 = 8.0;
const HALF: f64 = 11.0;
const WHOLE: f64 = 13.0;

/// Named parameter values.
type Settings<'a> = &'a [(&'a str, f64)];

fn transport(bpm: f64) -> Transport {
    Transport {
        playing: true,
        beats: 0.0,
        tempo_bpm: bpm,
    }
}

/// The index of the parameter called `name`.
fn idx(name: &str) -> usize {
    descriptor(ID)
        .expect("modulation is registered")
        .params
        .iter()
        .position(|p| p.name == name)
        .unwrap_or_else(|| panic!("no parameter {name}"))
}

/// Events at `frame` setting each named parameter, in order.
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

/// Renders `l` and `r` at 120 bpm with these events in 512-frame blocks.
fn run(fx: &mut dyn Effect, l: &[f32], r: &[f32], events: &[Event]) -> (Vec<f32>, Vec<f32>) {
    render(fx, l, r, None, 512, events, &transport(120.0))
}

/// A fresh unit at `sr` with these settings already in place, as after a
/// state load: each set, then `reset` lands every glide.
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

/// The largest step between neighbouring samples in `y[from..to]`.
fn worst_step(y: &[f32], from: usize, to: usize) -> f32 {
    y[from..to.min(y.len())]
        .windows(2)
        .fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()))
}

fn bit_equal(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
}

fn diff(a: &[f32], b: &[f32]) -> Vec<f32> {
    a.iter().zip(b).map(|(x, y)| x - y).collect()
}

// ---------------------------------------------------------------------
// The LFO probe. With Phaser, 2 stages, Feedback 0 and Mix 100, an
// impulse into silent state comes out at its own frame as k², where k is
// the all-pass coefficient of the two stages, `(t − 1)/(t + 1)` with
// `t = tan(π·f/sr)`. Two stages put the notch exactly at `f`, so reading
// k reads the notch frequency, and with Depth 100 (± 2 octaves round the
// Centre) the notch gives the LFO's sine: `s = log2(f/Centre)/2`.
// ---------------------------------------------------------------------

const PROBE: Settings = &[
    ("Mode", PHASER),
    ("Stages", TWO_STAGES),
    ("Feedback", 0.0),
    ("Mix", 100.0),
    ("Depth", 100.0),
    ("Centre", 800.0),
];

/// The probe's two outputs (left, right) for an impulse at frame `n`,
/// after `extra` settings and these events, at `bpm`.
fn probe_raw(sr: f64, extra: Settings, events: &[Event], n: usize, bpm: f64) -> (f32, f32) {
    let mut all = PROBE.to_vec();
    all.extend_from_slice(extra);
    let mut fx = configured(sr, &all);
    let x = impulse(n + 1, n);
    let (l, r) = render(fx.as_mut(), &x, &x, None, 512, events, &transport(bpm));
    (l[n], r[n])
}

/// The notch frequency the probe output `v` = k² reads.
fn notch_hz(v: f32, sr: f64) -> f64 {
    let k = -f64::from(v).sqrt();
    let t = (1.0 + k) / (1.0 - k);
    t.atan() * sr / std::f64::consts::PI
}

/// The LFO's sine at frame `n` on each side (Depth 100, Centre 800).
fn lfo_sin(sr: f64, extra: Settings, events: &[Event], n: usize) -> (f64, f64) {
    let (l, r) = probe_raw(sr, extra, events, n, 120.0);
    let s = |v| (notch_hz(v, sr) / 800.0).log2() / 2.0;
    (s(l), s(r))
}

// ---------------------------------------------------------------------

#[test]
fn the_unit_is_registered_with_its_table() {
    let d = descriptor(ID).expect("modulation is registered");
    assert_eq!(d.name, "Modulation");
    assert_eq!(d.category, Category::Modulation);
    assert!(!d.key_input);
    assert_eq!(d.params.len(), 11);
    // (name, min, max, default, taper, unit, automatable)
    let want: [(&str, f64, f64, f64, Taper, Unit, bool); 11] = [
        ("Mode", 0.0, 2.0, 0.0, Taper::Linear, Unit::None, false),
        ("Rate", 0.02, 10.0, 0.8, Taper::Log, Unit::Hz, true),
        ("Sync", 0.0, 1.0, 0.0, Taper::Linear, Unit::None, true),
        (
            "Division",
            0.0,
            13.0,
            WHOLE,
            Taper::Linear,
            Unit::None,
            true,
        ),
        (
            "Depth",
            0.0,
            100.0,
            50.0,
            Taper::Linear,
            Unit::Percent,
            true,
        ),
        ("Delay", 0.1, 30.0, 12.0, Taper::Linear, Unit::Ms, true),
        (
            "Feedback",
            -95.0,
            95.0,
            0.0,
            Taper::Linear,
            Unit::Percent,
            true,
        ),
        (
            "Stages",
            0.0,
            4.0,
            SIX_STAGES,
            Taper::Linear,
            Unit::None,
            true,
        ),
        ("Centre", 100.0, 4000.0, 800.0, Taper::Log, Unit::Hz, true),
        (
            "Spread",
            0.0,
            100.0,
            100.0,
            Taper::Linear,
            Unit::Percent,
            true,
        ),
        ("Mix", 0.0, 100.0, 50.0, Taper::Linear, Unit::Percent, true),
    ];
    for (i, (p, w)) in d.params.iter().zip(want).enumerate() {
        assert_eq!(p.id, i as u32 + 1);
        assert_eq!(
            (
                p.name,
                p.min,
                p.max,
                p.default,
                p.taper,
                p.unit,
                p.automatable
            ),
            w,
            "param {}",
            p.id
        );
        assert!(!p.read_only && !p.affects_latency, "{}", p.name);
    }
    assert_eq!(d.params[0].choices, ["Chorus", "Flanger", "Phaser"]);
    assert_eq!(d.params[2].choices, ["Off", "On"]);
    let texts: Vec<&str> = DIVISIONS.iter().map(|d| d.0).collect();
    assert_eq!(d.params[3].choices, texts.as_slice());
    assert_eq!(d.params[7].choices, ["2", "4", "6", "8", "12"]);
    for (i, p) in d.params.iter().enumerate() {
        if ![0, 2, 3, 7].contains(&i) {
            assert!(p.choices.is_empty(), "{} is continuous", p.name);
        }
    }
    for sr in RATES {
        let mut fx = prepared(ID, sr);
        assert_eq!(fx.latency(), 0);
        let x = noise(1, 4096);
        let _ = run(fx.as_mut(), &x, &x, &[]);
        assert_eq!(fx.latency(), 0);
        assert!(fx.gain_reduction_db() <= 0.0);
    }
}

#[test]
fn presets_hold_the_spec_values() {
    let d = descriptor(ID).expect("modulation is registered");
    let want: [(&str, &[(u32, f64)]); 6] = [
        ("Classic Chorus", &[(1, CHORUS)]),
        ("Wide Chorus", &[(1, CHORUS), (5, 70.0), (10, 100.0)]),
        ("Jet Flange", &[(1, FLANGER), (2, 0.2), (6, 2.0), (7, 60.0)]),
        ("Slow Phase", &[(1, PHASER), (2, 0.25), (8, SIX_STAGES)]),
        ("Vibrato", &[(1, CHORUS), (5, 30.0), (6, 5.0), (11, 100.0)]),
        ("Synced Phase", &[(1, PHASER), (3, ON), (4, HALF)]),
    ];
    assert_eq!(d.presets.len(), want.len());
    for (p, (name, values)) in d.presets.iter().zip(want) {
        assert_eq!(p.name, name);
        let mut got = p.values.to_vec();
        got.sort_by_key(|v| v.0);
        assert_eq!(got, values, "preset {name}");
    }
}

#[test]
fn mix_zero_is_a_bit_exact_null() {
    for sr in RATES {
        let n = sr as usize;
        let x = noise(3, n);
        let xr = noise(4, n);
        for mode in MODES {
            let loud: Settings = &[
                ("Mode", mode),
                ("Mix", 0.0),
                ("Feedback", 95.0),
                ("Depth", 100.0),
                ("Rate", 10.0),
            ];
            for values in [&[("Mode", mode), ("Mix", 0.0)][..], loud] {
                let mut fx = configured(sr, values);
                let (l, r) = run(fx.as_mut(), &x, &xr, &[]);
                assert!(bit_equal(&l, &x), "{sr} Hz, mode {mode}: left");
                assert!(bit_equal(&r, &xr), "{sr} Hz, mode {mode}: right");
            }
            // And the effect is heard once Mix moves off 0.
            let mut fx = configured(sr, &[("Mode", mode), ("Mix", 0.0)]);
            let (l, _) = run(fx.as_mut(), &x, &xr, &at(0, &[("Mix", 50.0)]));
            assert_ne!(l, x, "{sr} Hz, mode {mode}: Mix 50 changes the sound");
        }
    }
}

#[test]
fn chorus_with_zero_depth_is_a_pure_delay() {
    // Depth 0, Feedback 0, Mix 100: y[n] == x[n − d] ± 1e-6, the cubic
    // read at a whole delay being exact. 12 ms is 576 frames at 48 kHz
    // and 1152 at 96; at 44.1 kHz 12 ms is not whole, so 10 ms (441).
    for (sr, ms, d) in [
        (48_000.0, 12.0, 576),
        (96_000.0, 12.0, 1152),
        (44_100.0, 10.0, 441),
    ] {
        let n = sr as usize / 2;
        let x = noise(5, n);
        let xr = noise(6, n);
        for mode in [CHORUS, FLANGER] {
            let mut fx = configured(
                sr,
                &[
                    ("Mode", mode),
                    ("Depth", 0.0),
                    ("Feedback", 0.0),
                    ("Mix", 100.0),
                    ("Delay", ms),
                ],
            );
            let (l, r) = run(fx.as_mut(), &x, &xr, &[]);
            for i in 0..n {
                let (wl, wr) = if i >= d {
                    (x[i - d], xr[i - d])
                } else {
                    (0.0, 0.0)
                };
                assert!(
                    (l[i] - wl).abs() <= 1e-6 && (r[i] - wr).abs() <= 1e-6,
                    "{sr} Hz, mode {mode}, frame {i}: {} {} want {wl} {wr}",
                    l[i],
                    r[i]
                );
            }
        }
    }
}

#[test]
fn flanger_feedback_makes_comb_peaks() {
    // Flanger, Depth 0, Delay 2 ms, Feedback +60: the comb peaks at
    // multiples of 500 Hz, with notches between, so 500 Hz is ≥ 6 dB over
    // 250 Hz. Negative feedback turns the comb around (heard alone, at
    // Mix 100: at Mix 50 the dry tone cancels its inverted peaks).
    for sr in RATES {
        let n = frames(1.0, sr);
        let level = |fb: f64, mix: f64, hz: f64| {
            let mut fx = configured(
                sr,
                &[
                    ("Mode", FLANGER),
                    ("Depth", 0.0),
                    ("Delay", 2.0),
                    ("Feedback", fb),
                    ("Mix", mix),
                ],
            );
            let x = sine(hz, sr, n, -6.0);
            let (l, r) = run(fx.as_mut(), &x, &x, &[]);
            // The last 0.5 s, whole cycles of both tones.
            let from = n - frames(0.5, sr);
            (
                goertzel_db(&l[from..], hz, sr),
                goertzel_db(&r[from..], hz, sr),
            )
        };
        let (p500, q500) = level(60.0, 50.0, 500.0);
        let (p250, q250) = level(60.0, 50.0, 250.0);
        assert!(
            p500 - p250 >= 6.0,
            "{sr} Hz: +60: 500 {p500:.1} vs 250 {p250:.1}"
        );
        assert!(q500 - q250 >= 6.0, "{sr} Hz: +60 right");
        let (n500, _) = level(-60.0, 100.0, 500.0);
        let (n250, _) = level(-60.0, 100.0, 250.0);
        assert!(
            n250 - n500 >= 6.0,
            "{sr} Hz: −60: 250 {n250:.1} vs 500 {n500:.1}"
        );
    }
}

#[test]
fn phaser_notches_move_with_the_lfo() {
    // Two stages, Mix 50: the notch sits at the swept frequency. At
    // Rate 0.02 Hz, Depth 50, the LFO starts at its centre (800 Hz) and
    // a quarter cycle later (12.5 s) is an octave up, at 1600 Hz. An
    // 800 Hz tone is deep in the notch at the start and well clear of it
    // at the top of the sweep.
    let sr = SR;
    let n = frames(12.6, sr);
    let x = sine(800.0, sr, n, -6.0);
    let mut fx = configured(
        sr,
        &[
            ("Mode", PHASER),
            ("Stages", TWO_STAGES),
            ("Rate", 0.02),
            ("Depth", 50.0),
            ("Feedback", 0.0),
            ("Mix", 50.0),
        ],
    );
    let (l, _) = run(fx.as_mut(), &x, &x, &[]);
    let start = goertzel_db(&l[frames(0.05, sr)..frames(0.15, sr)], 800.0, sr);
    let top = goertzel_db(&l[frames(12.4, sr)..frames(12.5, sr)], 800.0, sr);
    assert!(
        top - start >= 15.0,
        "800 Hz: {start:.1} dB in the notch, {top:.1} dB a quarter cycle on"
    );
    // The probe reads the notch itself (Rate 1, Depth 100: ±2 octaves):
    // centre, two octaves up a quarter cycle on, two down at three
    // quarters.
    for sr in RATES {
        let q = frames(0.25, sr);
        for (n, want) in [(0, 800.0), (q, 3200.0), (2 * q, 800.0), (3 * q, 200.0)] {
            let (l, _) = probe_raw(sr, &[("Rate", 1.0)], &[], n, 120.0);
            let got = notch_hz(l, sr);
            assert!(
                (got / want - 1.0).abs() < 0.005,
                "{sr} Hz, frame {n}: notch {got:.1} Hz, want {want}"
            );
        }
    }
}

/// Asserts that the probe's output repeats after exactly `period` frames
/// (±1 frame tells apart): of the frames `period − 2 … period + 2`, the
/// one that reads the same as frame 0 is `period` itself.
fn assert_period(sr: f64, extra: Settings, period: usize, bpm: f64) {
    let (v0, _) = probe_raw(sr, extra, &[], 0, bpm);
    let errs: Vec<f64> = (-2i64..=2)
        .map(|k| {
            let n = (period as i64 + k) as usize;
            let (v, _) = probe_raw(sr, extra, &[], n, bpm);
            (f64::from(v) - f64::from(v0)).abs()
        })
        .collect();
    let best = errs
        .iter()
        .enumerate()
        .fold(
            (0, f64::INFINITY),
            |b, (i, &e)| if e < b.1 { (i, e) } else { b },
        )
        .0;
    assert_eq!(best, 2, "{sr} Hz, {extra:?}: errors {errs:?}");
    assert!(
        errs[2] * 4.0 < errs[1].min(errs[3]),
        "{sr} Hz, {extra:?}: one frame off is not told apart: {errs:?}"
    );
}

#[test]
fn synced_rate_completes_one_cycle_per_division() {
    // Sync, 1/1 at 120 bpm: one LFO cycle is 2.0 s ± 1 frame, measured by
    // the phaser's notch sweep. A quarter at 120 is 0.5 s.
    for sr in RATES {
        assert_period(
            sr,
            &[("Sync", ON), ("Division", WHOLE)],
            frames(2.0, sr),
            120.0,
        );
        assert_period(
            sr,
            &[("Sync", ON), ("Division", QUARTER)],
            frames(0.5, sr),
            120.0,
        );
    }
    // The tempo comes with the block: 1/4 at 90 bpm is 2/3 s (32 000
    // frames, not a whole number of 120 bpm cycles).
    assert_period(SR, &[("Sync", ON), ("Division", QUARTER)], 32_000, 90.0);
    // A missing tempo reads as 120 bpm.
    assert_period(
        SR,
        &[("Sync", ON), ("Division", WHOLE)],
        frames(2.0, SR),
        f64::NAN,
    );
}

#[test]
fn free_rate_sets_the_lfo_period() {
    for sr in RATES {
        assert_period(sr, &[("Rate", 1.0)], frames(1.0, sr), 120.0);
        // Sync off ignores the Division.
        assert_period(
            sr,
            &[("Rate", 4.0), ("Division", HALF)],
            frames(0.25, sr),
            120.0,
        );
    }
}

#[test]
fn spread_sets_the_right_lfo_phase() {
    // Spread is the right side's lead, 0–180°. At an eighth of a cycle the
    // left reads sin(45°); Spread 100 puts the right at 225°, Spread 50 at
    // 135°, Spread 0 with the left.
    for sr in RATES {
        let n = frames(0.125, sr);
        let h = std::f64::consts::FRAC_1_SQRT_2;
        for (spread, right) in [(100.0, -h), (50.0, h), (0.0, h)] {
            let (l, r) = lfo_sin(sr, &[("Rate", 1.0), ("Spread", spread)], &[], n);
            assert!((l - h).abs() < 0.005, "{sr} Hz: left {l}");
            assert!(
                (r - right).abs() < 0.005,
                "{sr} Hz, spread {spread}: right {r}"
            );
        }
    }
}

#[test]
fn spread_zero_keeps_left_and_right_equal_on_mono_input() {
    for sr in RATES {
        let n = sr as usize;
        let x = noise(9, n);
        for mode in MODES {
            let mut fx = configured(
                sr,
                &[
                    ("Mode", mode),
                    ("Spread", 0.0),
                    ("Feedback", 60.0),
                    ("Depth", 80.0),
                ],
            );
            let (l, r) = run(fx.as_mut(), &x, &x, &[]);
            assert!(bit_equal(&l, &r), "{sr} Hz, mode {mode}: L ≠ R");
        }
    }
}

#[test]
fn spread_makes_stereo_from_a_mono_source() {
    // A mono source comes out wide: L − R is within 20 dB of L in every
    // mode at the default Spread (100) and Depth.
    for sr in RATES {
        let n = 2 * sr as usize;
        let x = noise(10, n);
        for mode in MODES {
            let mut fx = configured(sr, &[("Mode", mode)]);
            let (l, r) = run(fx.as_mut(), &x, &x, &[]);
            let side = rms_db(&diff(&l, &r));
            let left = rms_db(&l);
            assert!(
                side > left - 20.0,
                "{sr} Hz, mode {mode}: L−R {side:.1} dB vs L {left:.1} dB"
            );
        }
    }
}

/// A 220 Hz sine at −6 dBFS through a unit with `values`, then `events`.
fn tone(sr: f64, values: Settings, events: &[Event], secs: f64) -> (Vec<f32>, Vec<f32>) {
    let n = frames(secs, sr);
    let x = sine(220.0, sr, n, -6.0);
    let mut fx = configured(sr, values);
    run(fx.as_mut(), &x, &x, events)
}

/// Asserts that around a switch at frame `f` (judged over `[f − 2,
/// f + span)`) no step between neighbouring samples exceeds the steady
/// steps before and after, plus the slope a 10 ms linear crossfade adds
/// between two paths (at most `2·peak / fade` per frame). A hard switch
/// steps by the paths' difference, a sizeable part of `peak`.
fn assert_no_click(y: &[f32], f: usize, span: usize, sr: f64, what: &str) {
    let before = worst_step(y, f - frames(0.2, sr), f - frames(0.02, sr));
    let after = worst_step(y, f + span + frames(0.04, sr), f + span + frames(0.24, sr));
    let switch = worst_step(y, f - 2, f + span);
    let fade = 2.0 * y.iter().fold(0.0f32, |m, &v| m.max(v.abs())) / frames(0.01, sr) as f32;
    let bound = 1.1 * before.max(after) + fade;
    assert!(
        switch <= bound,
        "{what}: step {switch} over {bound} (steady {before} / {after}, fade {fade})"
    );
}

#[test]
fn mode_switch_does_not_click() {
    // A 220 Hz tone at the defaults (Mix 50); Mode moves Chorus → Flanger
    // → Phaser → Chorus. No switch steps more than the tone does.
    for sr in RATES {
        let s = |secs: f64| frames(secs, sr);
        let mut ev = at(s(1.0), &[("Mode", FLANGER)]);
        ev.extend(at(s(1.5), &[("Mode", PHASER)]));
        ev.extend(at(s(2.0), &[("Mode", CHORUS)]));
        let (l, r) = tone(sr, &[("Feedback", 40.0)], &ev, 2.5);
        for e in &ev {
            let f = e.frame;
            for (side, y) in [("left", &l), ("right", &r)] {
                let what = format!("{sr} Hz, {side}, switch to {} at {f}", e.value);
                assert_no_click(y, f, s(0.012), sr, &what);
            }
        }
    }
}

#[test]
fn two_mode_switches_on_one_frame_keep_the_playing_path() {
    // A preset load can flip Mode and flip it back on one frame: nothing
    // changes. Chorus → Flanger → Phaser on one frame fades from Chorus,
    // exactly like Chorus → Phaser.
    let sr = SR;
    let f = frames(0.5, sr);
    let base: Settings = &[("Feedback", 50.0)];
    let (l0, r0) = tone(sr, base, &[], 1.0);
    let mut ev = at(f, &[("Mode", FLANGER), ("Mode", CHORUS)]);
    let (l1, r1) = tone(sr, base, &ev, 1.0);
    assert!(bit_equal(&l0, &l1) && bit_equal(&r0, &r1), "there and back");
    ev = at(f, &[("Mode", FLANGER), ("Mode", PHASER)]);
    let (l2, r2) = tone(sr, base, &ev, 1.0);
    let (l3, r3) = tone(sr, base, &at(f, &[("Mode", PHASER)]), 1.0);
    assert!(bit_equal(&l2, &l3) && bit_equal(&r2, &r3), "via Flanger");
    // And the switch did happen.
    assert!(!bit_equal(&l0, &l3));
}

#[test]
fn a_mode_switch_during_the_fade_waits_for_it() {
    // A second switch 5 ms into the fade does not click either, and the
    // unit ends up in the mode last asked for.
    for sr in RATES {
        let f = frames(0.5, sr);
        let mut ev = at(f, &[("Mode", FLANGER)]);
        ev.extend(at(f + frames(0.005, sr), &[("Mode", PHASER)]));
        let (l, _) = tone(sr, &[], &ev, 1.0);
        assert_no_click(&l, f, frames(0.03, sr), sr, &format!("{sr} Hz"));
        let (want, _) = tone(sr, &[], &at(f, &[("Mode", PHASER)]), 1.0);
        let tail = f + frames(0.1, sr);
        assert!(
            bit_equal(&l[tail..], &want[tail..]),
            "{sr} Hz: ends in Phaser"
        );
    }
}

#[test]
fn stages_switch_does_not_click() {
    for sr in RATES {
        let f = frames(0.5, sr);
        let values: Settings = &[("Mode", PHASER), ("Feedback", 50.0), ("Rate", 0.2)];
        let mut ev = at(f, &[("Stages", 4.0)]);
        ev.extend(at(2 * f, &[("Stages", TWO_STAGES)]));
        let (l, _) = tone(sr, values, &ev, 1.5);
        for e in &ev {
            let what = format!("{sr} Hz, stages {} at {}", e.value, e.frame);
            assert_no_click(&l, e.frame, frames(0.012, sr), sr, &what);
        }
        // A same-frame double switch keeps the stages playing.
        let (l0, _) = tone(sr, values, &[], 1.0);
        let (l1, _) = tone(
            sr,
            values,
            &at(f, &[("Stages", 4.0), ("Stages", SIX_STAGES)]),
            1.0,
        );
        assert!(bit_equal(&l0, &l1), "{sr} Hz: stages there and back");
    }
}

#[test]
fn rate_change_keeps_the_lfo_phase_continuous() {
    // Chorus, Mix 100, Depth 100: the read sweeps 6 ms. A jump of the
    // LFO's phase would jump the read; a rate change only bends the pitch,
    // so no step exceeds the input's largest times the read's top speed
    // (1 + 3 ms · 2π · 10 Hz ≈ 1.19).
    let n = frames(1.5, SR);
    let x = sine(100.0, SR, n, -6.0);
    let input = worst_step(&x, 0, n);
    let values: Settings = &[("Depth", 100.0), ("Mix", 100.0), ("Rate", 1.0)];
    let mut ev = at(frames(0.3, SR), &[("Rate", 10.0)]);
    ev.extend(at(frames(0.77, SR), &[("Rate", 0.02)]));
    ev.extend(at(frames(1.1, SR), &[("Sync", ON), ("Division", QUARTER)]));
    let mut fx = configured(SR, values);
    let (l, r) = run(fx.as_mut(), &x, &x, &ev);
    for (side, y) in [("left", &l), ("right", &r)] {
        let got = worst_step(y, frames(0.05, SR), n);
        assert!(got <= 1.25 * input, "{side}: step {got} vs input {input}");
    }
}

#[test]
fn rate_changes_glide_evenly_in_octaves_over_20_ms() {
    // Rate 1 → 10 Hz after exactly one cycle (phase 0). Over the 20 ms
    // glide the phase grows by Σ rate/sr of a glide even in log; read
    // through the probe 20 ms later. Without the glide it would be a
    // fifth of a cycle on.
    for sr in RATES {
        let f = frames(1.0, sr);
        let len = frames(0.02, sr);
        let mut phase = 0.0f64;
        for j in 1..=len {
            phase += (10f64.ln() * j as f64 / len as f64).exp() / sr;
        }
        let want = (std::f64::consts::TAU * phase).sin();
        let ev = at(f, &[("Rate", 10.0)]);
        let (got, _) = lfo_sin(sr, &[("Rate", 1.0), ("Spread", 0.0)], &ev, f + len);
        assert!(
            (got - want).abs() < 0.01,
            "{sr} Hz: sin {got:.4}, want {want:.4}"
        );
        let jump = (std::f64::consts::TAU * 0.2).sin();
        assert!((got - jump).abs() > 0.2, "{sr} Hz: no glide");
    }
}

#[test]
fn depth_and_delay_changes_are_smoothed() {
    // Depth 0 → 100 with the LFO near its top would move the chorus read
    // by about 6 ms at once; the 20 ms glide keeps its speed near 0.3.
    // Delay 0.1 → 30 ms glides at half speed (0.5 ms per ms), like the
    // Delay unit: the pitch bends, never a jump.
    let n = frames(1.5, SR);
    let x = sine(100.0, SR, n, -6.0);
    let input = worst_step(&x, 0, n);
    for mode in [CHORUS, FLANGER] {
        let values: Settings = &[
            ("Mode", mode),
            ("Mix", 100.0),
            ("Depth", 0.0),
            ("Rate", 1.0),
        ];
        let mut ev = at(frames(0.25, SR), &[("Depth", 100.0)]);
        ev.extend(at(frames(0.6, SR), &[("Depth", 0.0)]));
        ev.extend(at(frames(0.7, SR), &[("Delay", 0.1)]));
        ev.extend(at(frames(1.0, SR), &[("Delay", 30.0)]));
        let mut fx = configured(SR, values);
        let (l, _) = run(fx.as_mut(), &x, &x, &ev);
        let got = worst_step(&l, frames(0.05, SR), n);
        // Flanger at Depth 100, Delay 12 at 1 Hz reads at up to
        // 1 + 6 ms·2π·1 Hz; Depth's glide adds 0.6 at most. 2.0 bounds
        // both; a jump of 6 ms is ~280 frames' worth.
        assert!(
            got <= 2.0 * input,
            "mode {mode}: step {got} vs input {input}"
        );
    }
}

#[test]
fn max_gain_bounds_the_measured_response() {
    // Each loop's gain is at most the feedback, 95 %: the delay read is
    // a whole or interpolated sample, and the phaser's all-passes are
    // lossless. So a steady tone in line with the loop gains at most
    // 1 / (1 − 0.95), 26.0 dB; Mix only blends towards the dry level.
    let d = descriptor(ID).expect("modulation is registered");
    let bound = 20.0 * (1.0 / (1.0 - 0.95f64)).log10();
    assert!(bound <= f64::from(d.max_gain_db), "analytic {bound:.2}");
    let n = 1 << 18;
    let x = impulse(n, 0);
    for mode in MODES {
        for fb in [95.0, -95.0] {
            let mut fx = configured(
                SR,
                &[
                    ("Mode", mode),
                    ("Depth", 0.0),
                    ("Delay", 2.0),
                    ("Feedback", fb),
                    ("Mix", 100.0),
                    ("Stages", 4.0),
                ],
            );
            let (l, r) = run(fx.as_mut(), &x, &x, &[]);
            let got = spectrum_peak_db(&l).max(spectrum_peak_db(&r));
            assert!(got > 24.0, "mode {mode}, fb {fb}: resonates ({got:.2} dB)");
            assert!(
                got <= f64::from(d.max_gain_db),
                "mode {mode}, fb {fb}: {got:.2} dB over max_gain_db {}",
                d.max_gain_db
            );
        }
    }
}

#[test]
fn feedback_at_max_is_stable_at_every_rate() {
    // ±95 % feedback, Depth 100, every LFO rate, both ends of Delay, every
    // mode: 1 s of noise, then 5 s of silence. The output stays finite and
    // within the fuzz bound, and the tail dies away.
    let d = descriptor(ID).expect("modulation is registered");
    let check = |sr: f64, values: Settings| {
        let n = frames(6.0, sr);
        let mut x = noise(11, frames(1.0, sr));
        x.resize(n, 0.0);
        let mut xr = noise(12, frames(1.0, sr));
        xr.resize(n, 0.0);
        let mut fx = configured(sr, values);
        let (l, r) = run(fx.as_mut(), &x, &xr, &[]);
        assert!(
            l.iter().chain(&r).all(|v| v.is_finite()),
            "{sr} Hz {values:?}: not finite"
        );
        let peak = peak_db(&l).max(peak_db(&r));
        let bound = peak_db(&x).max(peak_db(&xr)) + f64::from(d.max_gain_db) + 6.0;
        assert!(
            peak <= bound,
            "{sr} Hz {values:?}: peak {peak:.1} over {bound:.1}"
        );
        let tail = rms_db(&l[n - frames(1.0, sr)..]);
        let level = rms_db(&x[..frames(1.0, sr)]);
        assert!(
            tail < level - 30.0,
            "{sr} Hz {values:?}: tail {tail:.1} vs {level:.1}"
        );
    };
    for mode in MODES {
        for rate in [0.02, 0.5, 2.0, 10.0] {
            for fb in [95.0, -95.0] {
                let delays: &[f64] = if mode == PHASER {
                    &[12.0]
                } else {
                    &[0.1, 30.0]
                };
                for &delay in delays {
                    for stages in [0.0, 4.0] {
                        if stages != 0.0 && mode != PHASER {
                            continue;
                        }
                        check(
                            SR,
                            &[
                                ("Mode", mode),
                                ("Rate", rate),
                                ("Feedback", fb),
                                ("Depth", 100.0),
                                ("Delay", delay),
                                ("Stages", stages),
                                ("Mix", 100.0),
                            ],
                        );
                    }
                }
            }
        }
        for sr in [44_100.0, 96_000.0] {
            check(
                sr,
                &[
                    ("Mode", mode),
                    ("Rate", 10.0),
                    ("Feedback", 95.0),
                    ("Depth", 100.0),
                    ("Mix", 100.0),
                ],
            );
        }
    }
}

#[test]
fn tail_reaches_exact_zero() {
    // After an impulse, Feedback 50: every engine's state flushes to 0,
    // so the output is exactly 0.0 well before 10 s.
    for mode in MODES {
        let n = frames(10.0, SR);
        let x = impulse(n, 0);
        let mut fx = configured(SR, &[("Mode", mode), ("Feedback", 50.0), ("Depth", 100.0)]);
        let (l, r) = run(fx.as_mut(), &x, &x, &[]);
        let from = n - frames(1.0, SR);
        assert!(
            l[from..].iter().chain(&r[from..]).all(|&v| v == 0.0),
            "mode {mode}: the last second is not silent"
        );
    }
}

#[test]
fn flushed_state_reaches_zero_early() {
    // The flush (spec §9.4) zeroes state below 1e-15, so silence comes
    // long before the values would underflow on their own.
    let n = frames(1.0, SR);
    let x = impulse(n, 0);
    // The phaser at a fixed corner (Depth 0, 800 Hz): two all-passes with
    // pole |k| ring as (n + 1)·|k|^n; the flush ends them once that is
    // below 1e-15. Unflushed, the f32 output would run on to ~1e-38.
    let t = (std::f64::consts::PI * 800.0 / SR).tan();
    let k = ((1.0 - t) / (1.0 + t)).abs();
    let zero_by = (0..n)
        .find(|&i| (i as f64 + 1.0) * k.powi(i as i32) < 1e-16)
        .expect("decays")
        + 16;
    let mut fx = configured(
        SR,
        &[
            ("Mode", PHASER),
            ("Stages", TWO_STAGES),
            ("Depth", 0.0),
            ("Feedback", 0.0),
            ("Mix", 100.0),
        ],
    );
    let (l, _) = run(fx.as_mut(), &x, &x, &[]);
    assert!(l[1] != 0.0, "the phaser rings");
    let last = l.iter().rposition(|&v| v != 0.0).unwrap_or(0);
    assert!(
        last < zero_by,
        "phaser: last sound at {last}, want before {zero_by}"
    );
    // The flanger's comb, 1 ms (48 frames), Feedback 50: echo j is 0.5^j,
    // and 0.5^50 is below 1e-15, so nothing is heard after echo 50.
    let d = 48;
    let mut fx = configured(
        SR,
        &[
            ("Mode", FLANGER),
            ("Depth", 0.0),
            ("Delay", 1.0),
            ("Feedback", 50.0),
            ("Mix", 100.0),
        ],
    );
    let (l, _) = run(fx.as_mut(), &x, &x, &[]);
    let last = l.iter().rposition(|&v| v != 0.0).unwrap_or(0);
    assert!(last >= 40 * d, "the comb rings ({last})");
    assert!(
        last <= 51 * d,
        "comb: last sound at {last}, want by {}",
        51 * d
    );
}

/// An in-place radix-2 FFT of `re` + i·`im` (length a power of two).
fn fft(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    assert!(n.is_power_of_two() && im.len() == n);
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -2.0 * std::f64::consts::PI / len as f64;
        let (wr, wi) = (ang.cos(), ang.sin());
        for start in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1.0f64, 0.0f64);
            for k in 0..len / 2 {
                let (a, b) = (start + k, start + k + len / 2);
                let tr = re[b] * cr - im[b] * ci;
                let ti = re[b] * ci + im[b] * cr;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
                let nr = cr * wr - ci * wi;
                ci = cr * wi + ci * wr;
                cr = nr;
            }
        }
        len <<= 1;
    }
}

/// The largest magnitude, in dB, of the spectrum of `y`.
fn spectrum_peak_db(y: &[f32]) -> f64 {
    let mut re: Vec<f64> = y.iter().map(|&s| f64::from(s)).collect();
    let mut im = vec![0.0; re.len()];
    fft(&mut re, &mut im);
    let peak = re
        .iter()
        .zip(&im)
        .map(|(a, b)| a.hypot(*b))
        .fold(0.0f64, f64::max);
    20.0 * peak.log10()
}
