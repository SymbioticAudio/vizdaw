//! The Delay unit (plug-in suite spec §11.3, §13, plan Task 11).

use core_dsp::testing::{
    Event, goertzel_db, impulse, noise, normal_or_zero, prepared, render, sine,
};
use core_dsp::{Category, DIVISIONS, Effect, Taper, Transport, Unit, descriptor};

const SR: f64 = 48_000.0;
const ID: &str = "delay";
/// Every test that depends on the rate runs at each of these.
const RATES: [f64; 3] = [44_100.0, 48_000.0, 96_000.0];

const OFF: f64 = 0.0;
const ON: f64 = 1.0;
/// Division indices.
const EIGHTH: f64 = 5.0;
const QUARTER: f64 = 8.0;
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
        .expect("delay is registered")
        .params
        .iter()
        .position(|p| p.name == name)
        .unwrap_or_else(|| panic!("no parameter {name}"))
}

/// Events at `frame` setting each named parameter.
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

/// Renders `l` and `r` at `bpm` with these events in 512-frame blocks.
fn run(
    fx: &mut dyn Effect,
    l: &[f32],
    r: &[f32],
    events: &[Event],
    bpm: f64,
) -> (Vec<f32>, Vec<f32>) {
    render(fx, l, r, None, 512, events, &transport(bpm))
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

/// A fresh unit at `sr`, Mix 100 and Feedback 0, then these settings.
fn single_echo(sr: f64, values: Settings) -> Box<dyn Effect> {
    let mut all = vec![("Mix", 100.0), ("Feedback", 0.0)];
    all.extend_from_slice(values);
    configured(sr, &all)
}

fn frames(secs: f64, sr: f64) -> usize {
    (secs * sr).round() as usize
}

/// The frame of the largest magnitude in `y[from..to]`.
fn loudest(y: &[f32], from: usize, to: usize) -> usize {
    let to = to.min(y.len());
    from + y[from..to]
        .iter()
        .enumerate()
        .fold((0, 0.0f32), |(bi, bv), (i, &v)| {
            if v.abs() > bv { (i, v.abs()) } else { (bi, bv) }
        })
        .0
}

/// The largest step between neighbouring samples in `y[from..to]`.
fn worst_step(y: &[f32], from: usize, to: usize) -> f32 {
    y[from..to.min(y.len())]
        .windows(2)
        .fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()))
}

/// The largest second difference `|y[n+1] − 2·y[n] + y[n−1]|` in
/// `y[from..to]`: a step or a kink stands out against a tone's curvature.
fn worst_kink(y: &[f32], from: usize, to: usize) -> f32 {
    y[from..to.min(y.len())]
        .windows(3)
        .fold(0.0f32, |m, w| m.max((w[2] - 2.0 * w[1] + w[0]).abs()))
}

/// The first frame at or after `from` that is not 0.
fn first_sound(y: &[f32], from: usize) -> Option<usize> {
    y[from..].iter().position(|&v| v != 0.0).map(|i| from + i)
}

fn peak(y: &[f32]) -> f32 {
    y.iter().fold(0.0f32, |m, &v| m.max(v.abs()))
}

fn bit_equal(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
}

#[test]
fn the_unit_is_registered_with_its_table() {
    let d = descriptor(ID).expect("delay is registered");
    assert_eq!(d.name, "Delay");
    assert_eq!(d.category, Category::Delay);
    assert!(!d.key_input);
    assert_eq!(d.params.len(), 10);
    // (name, min, max, default, taper, unit)
    let want: [(&str, f64, f64, f64, Taper, Unit); 10] = [
        ("Sync", 0.0, 1.0, 1.0, Taper::Linear, Unit::None),
        ("Division", 0.0, 13.0, 8.0, Taper::Linear, Unit::None),
        ("Time", 1.0, 4000.0, 375.0, Taper::Log, Unit::Ms),
        ("Feedback", 0.0, 95.0, 35.0, Taper::Linear, Unit::Percent),
        ("Mix", 0.0, 100.0, 25.0, Taper::Linear, Unit::Percent),
        ("Ping-Pong", 0.0, 1.0, 0.0, Taper::Linear, Unit::None),
        ("Low Cut", 20.0, 2000.0, 80.0, Taper::Log, Unit::Hz),
        ("High Cut", 1000.0, 20_000.0, 8000.0, Taper::Log, Unit::Hz),
        ("Mod Rate", 0.05, 5.0, 0.5, Taper::Log, Unit::Hz),
        ("Mod Depth", 0.0, 100.0, 0.0, Taper::Linear, Unit::Percent),
    ];
    for (i, (p, w)) in d.params.iter().zip(want).enumerate() {
        assert_eq!(p.id, i as u32 + 1);
        assert_eq!(
            (p.name, p.min, p.max, p.default, p.taper, p.unit),
            w,
            "param {}",
            p.id
        );
        assert!(p.automatable, "{} is automatable", p.name);
        assert!(!p.read_only && !p.affects_latency, "{}", p.name);
    }
    assert_eq!(d.params[0].choices, ["Off", "On"]);
    assert_eq!(d.params[5].choices, ["Off", "On"]);
    let texts: Vec<&str> = DIVISIONS.iter().map(|d| d.0).collect();
    assert_eq!(d.params[1].choices, texts.as_slice());
    assert_eq!(
        DIVISIONS,
        [
            ("1/32", 0.125),
            ("1/16 triplet", 1.0 / 6.0),
            ("1/16", 0.25),
            ("1/16 dotted", 0.375),
            ("1/8 triplet", 1.0 / 3.0),
            ("1/8", 0.5),
            ("1/8 dotted", 0.75),
            ("1/4 triplet", 2.0 / 3.0),
            ("1/4", 1.0),
            ("1/4 dotted", 1.5),
            ("1/2 triplet", 4.0 / 3.0),
            ("1/2", 2.0),
            ("1/2 dotted", 3.0),
            ("1/1", 4.0),
        ]
    );
    for (i, p) in d.params.iter().enumerate() {
        if ![0, 1, 5].contains(&i) {
            assert!(p.choices.is_empty(), "{} is continuous", p.name);
        }
    }
    for sr in RATES {
        let fx = prepared(ID, sr);
        assert_eq!(fx.latency(), 0);
        assert!(fx.gain_reduction_db() <= 0.0);
    }
}

#[test]
fn presets_hold_the_spec_values() {
    let d = descriptor(ID).expect("delay is registered");
    let want: [(&str, &[(u32, f64)]); 6] = [
        ("Slapback", &[(1, OFF), (3, 110.0), (4, 10.0), (5, 25.0)]),
        ("Quarter", &[(1, ON), (2, QUARTER), (4, 35.0)]),
        ("Dotted Eighth", &[(1, ON), (2, 6.0), (4, 40.0)]),
        ("Ping-Pong Eighths", &[(1, ON), (2, EIGHTH), (6, ON)]),
        (
            "Tape Echo",
            &[
                (1, OFF),
                (3, 320.0),
                (4, 50.0),
                (7, 150.0),
                (8, 3500.0),
                (9, 0.4),
                (10, 30.0),
            ],
        ),
        ("Long Throw", &[(1, ON), (2, 11.0), (4, 55.0), (5, 20.0)]),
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
    // Whatever the rest of the settings, Mix 0 gives the input bit for bit.
    let cases: [Settings; 3] = [
        &[("Mix", 0.0)],
        &[
            ("Mix", 0.0),
            ("Feedback", 95.0),
            ("Ping-Pong", ON),
            ("Mod Depth", 100.0),
        ],
        &[
            ("Mix", 0.0),
            ("Sync", OFF),
            ("Time", 7.0),
            ("Low Cut", 2000.0),
            ("High Cut", 1000.0),
        ],
    ];
    for sr in RATES {
        let n = 2 * sr as usize;
        let x = noise(3, n);
        let xr = noise(4, n);
        for (c, values) in cases.iter().enumerate() {
            let mut fx = configured(sr, values);
            let (l, r) = run(fx.as_mut(), &x, &xr, &[], 120.0);
            assert!(bit_equal(&l, &x), "{sr} Hz, case {c}: left");
            assert!(bit_equal(&r, &xr), "{sr} Hz, case {c}: right");
        }
        // And the echo is heard once Mix moves off 0.
        let mut fx = configured(sr, &[("Mix", 0.0)]);
        let (l, _) = run(fx.as_mut(), &x, &xr, &at(0, &[("Mix", 50.0)]), 120.0);
        assert_ne!(l, x, "{sr} Hz: Mix 50 changes the sound");
    }
}

#[test]
fn synced_quarter_echoes_at_exactly_half_a_second_at_120() {
    // Sync, 1/4, Mix 100, Feedback 0, 120 bpm: an impulse at 0 comes back
    // at exactly 0.5 s, at full level, and nothing else is heard.
    for sr in RATES {
        let echo = frames(0.5, sr);
        let x = impulse(echo + frames(0.1, sr), 0);
        let mut fx = single_echo(sr, &[("Sync", ON), ("Division", QUARTER)]);
        let (l, r) = run(fx.as_mut(), &x, &x, &[], 120.0);
        for y in [&l, &r] {
            assert_eq!(loudest(y, 0, y.len()), echo, "{sr} Hz");
            assert!(y[echo].abs() >= 0.9, "{sr} Hz: echo level {}", y[echo]);
            for (i, &v) in y.iter().enumerate() {
                if i != echo {
                    assert_eq!(v, 0.0, "{sr} Hz: frame {i} is {v}");
                }
            }
        }
    }
    assert_eq!(frames(0.5, SR), 24_000);
}

#[test]
fn every_division_lands_on_its_frame() {
    for sr in RATES {
        for (i, &(text, quarters)) in DIVISIONS.iter().enumerate() {
            let exact = sr * 0.5 * quarters;
            let want = exact.round() as usize;
            let x = impulse(want + 200, 0);
            let mut fx = single_echo(sr, &[("Sync", ON), ("Division", i as f64)]);
            let (l, r) = run(fx.as_mut(), &x, &x, &[], 120.0);
            // Half a frame (1/16 at 44.1 kHz is 5512.5) reads both
            // neighbours equally: either is the echo's frame.
            let tie = exact.fract() == 0.5;
            for (side, y) in [("left", &l), ("right", &r)] {
                let got = loudest(y, 0, y.len());
                assert!(
                    got == want || (tie && got + 1 == want),
                    "{sr} Hz, {text}, {side}: echo at {got}, want {want}"
                );
                assert!(y[got].abs() >= 0.5, "{sr} Hz, {text}: {}", y[got]);
                if exact.fract() == 0.0 {
                    assert_eq!(y[want], 1.0, "{sr} Hz, {text}: a whole frame is exact");
                }
            }
        }
    }
}

#[test]
fn free_time_echoes_at_its_ms() {
    for (sr, want) in [(44_100.0, 4851), (48_000.0, 5280), (96_000.0, 10_560)] {
        let x = impulse(want + 1000, 0);
        let mut fx = single_echo(sr, &[("Sync", OFF), ("Time", 110.0)]);
        let (l, r) = run(fx.as_mut(), &x, &x, &[], 120.0);
        for y in [&l, &r] {
            assert_eq!(loudest(y, 0, y.len()), want, "{sr} Hz");
            assert_eq!(y[want], 1.0, "{sr} Hz");
        }
    }
}

#[test]
fn synced_time_is_clamped_to_four_seconds() {
    // 1/1 at 30 bpm is 8 s: the echo comes at 4.0 s, the memory's length,
    // not at 8 s. At 60 bpm 1/1 is exactly 4 s.
    for sr in RATES {
        let four = frames(4.0, sr);
        let x = impulse(frames(8.1, sr), 0);
        for bpm in [30.0, 60.0] {
            let mut fx = single_echo(sr, &[("Sync", ON), ("Division", WHOLE)]);
            let (l, r) = run(fx.as_mut(), &x, &x, &[], bpm);
            for y in [&l, &r] {
                assert_eq!(loudest(y, 0, y.len()), four, "{sr} Hz, {bpm} bpm");
                assert_eq!(y[four], 1.0, "{sr} Hz, {bpm} bpm");
                assert!(
                    y[frames(8.0, sr)] == 0.0,
                    "{sr} Hz, {bpm} bpm: no echo at 8 s"
                );
            }
        }
    }
    assert_eq!(frames(4.0, SR), 192_000);
}

#[test]
fn a_missing_tempo_reads_as_120() {
    // No song schedule gives 120 bpm; a tempo of 0, NaN or ∞ is treated so.
    let x = impulse(30_000, 0);
    for bpm in [0.0, -10.0, f64::NAN, f64::INFINITY] {
        let mut fx = single_echo(SR, &[("Sync", ON), ("Division", QUARTER)]);
        let (l, _) = run(fx.as_mut(), &x, &x, &[], bpm);
        assert_eq!(loudest(&l, 0, l.len()), 24_000, "{bpm} bpm");
    }
}

#[test]
fn the_first_block_after_reset_lands_on_its_tempo() {
    // The tempo arrives with the first block, not at reset: that block
    // takes its time at once rather than gliding from 120 bpm's (which
    // would be heard on a time under 100 ms). 1/32 at 90 bpm is 1/12 s:
    // impulses at 0 and 100 echo at 4000 and 4100 exactly.
    let mut x = impulse(6000, 0);
    x[100] = 1.0;
    let mut fx = single_echo(SR, &[("Sync", ON), ("Division", 0.0)]);
    let (l, _) = run(fx.as_mut(), &x, &x, &[], 90.0);
    for (i, &v) in l.iter().enumerate() {
        let want = if i == 4000 || i == 4100 { 1.0 } else { 0.0 };
        assert_eq!(v, want, "frame {i}");
    }
}

/// Renders `x` (both sides) through `fx` at `bpm.0` up to frame `jump`,
/// then at `bpm.1`, on the same instance (a tempo map's jump).
fn across_a_tempo_jump(
    fx: &mut dyn Effect,
    x: &[f32],
    jump: usize,
    bpm: (f64, f64),
) -> (Vec<f32>, Vec<f32>) {
    let (mut l, mut r) = run(fx, &x[..jump], &x[..jump], &[], bpm.0);
    let (l2, r2) = run(fx, &x[jump..], &x[jump..], &[], bpm.1);
    l.extend(l2);
    r.extend(r2);
    (l, r)
}

/// Checks a tone through a tempo jump: no step beyond the larger of
/// `speed` and one, times the steady state's before the jump; and in
/// `window` no more zero crossings than `speed` times the tone's (a pitch
/// at most `speed` times the tone's). Returns the crossing ratio of the
/// all-wet render.
fn tone_through_a_jump(division: f64, bpm: (f64, f64), speed: f64, window: (usize, usize)) -> f64 {
    let jump = 48_000;
    let n = 3 * SR as usize;
    let mut ratio = 0.0;
    // 1005 Hz: the old and new times are never whole cycles apart, so a
    // jump would step.
    for freq in [1000.0, 1005.0] {
        let tone = sine(freq, SR, n, -6.0);
        let input_step = worst_step(&tone, 0, n);
        let tone_c = crossings(&tone, window.0, window.1) as f64;
        for values in [&[("Mix", 100.0), ("Feedback", 0.0)][..], &[][..]] {
            let mut all = vec![("Sync", ON), ("Division", division)];
            all.extend_from_slice(values);
            let mut fx = configured(SR, &all);
            let (l, r) = across_a_tempo_jump(fx.as_mut(), &tone, jump, bpm);
            for y in [&l, &r] {
                // Against the steady state before the jump (at the
                // default Mix the repeats add up louder than the input).
                let steady = worst_step(y, 30_000, jump).max(input_step);
                let step = worst_step(y, jump - 1, n);
                assert!(
                    f64::from(step) <= speed.max(1.0) * f64::from(steady) * 1.01,
                    "{freq} Hz, {values:?}: step {step} against {steady} before"
                );
                let c = crossings(y, window.0, window.1) as f64;
                assert!(
                    c <= speed * tone_c + 2.0,
                    "{freq} Hz, {values:?}: {c} crossings against the tone's {tone_c}"
                );
                if values.len() == 2 {
                    ratio = c / tone_c;
                }
            }
        }
    }
    ratio
}

#[test]
fn synced_time_follows_a_tempo_jump_with_a_glide() {
    // 1/8 at 120 bpm is 0.25 s; from frame 48 000 the tempo is 60, where
    // 1/8 is 0.5 s. A change of 0.25 s glides, like tape, at 0.5 s per
    // second: 500 ms (24 000 frames), the read head at half speed, never
    // backwards. No step beyond the input's, no pitch above it.
    let jump = 48_000;
    let ratio = tone_through_a_jump(EIGHTH, (120.0, 60.0), 1.0, (jump + 100, jump + 23_900));
    assert!(
        (0.45..=0.55).contains(&ratio),
        "half speed through the glide: {ratio}"
    );
    // Where the read is: each impulse is heard once, in order. The read
    // position climbs from 36 000 at frame 48 000 to 48 000 at 72 000 (half
    // a frame per frame), so an impulse at p in between is heard at
    // 2·p − 23 999; after the glide the time is 0.5 s. One at 34 000 was
    // heard before the jump and never again: the read never runs back.
    let n = 80_000;
    let mut x = vec![0.0f32; n];
    let heard = [
        (34_000, 46_000),
        (38_000, 52_001),
        (42_000, 60_001),
        (46_000, 68_001),
        (50_000, 74_000),
    ];
    for (p, _) in heard {
        x[p] = 1.0;
    }
    let mut fx = single_echo(SR, &[("Sync", ON), ("Division", EIGHTH)]);
    let (l, r) = across_a_tempo_jump(fx.as_mut(), &x, jump, (120.0, 60.0));
    for y in [&l, &r] {
        for &(p, at) in &heard {
            assert_eq!(loudest(y, at - 200, at + 200), at, "impulse at {p}");
            assert!(y[at].abs() >= 0.9, "impulse at {p}: {}", y[at]);
        }
        for (i, &v) in y.iter().enumerate() {
            if v.abs() > 0.05 {
                assert!(
                    heard.iter().any(|&(_, at)| i.abs_diff(at) <= 3),
                    "frame {i} sounds ({v}): an impulse heard out of turn"
                );
            }
        }
    }
}

#[test]
fn a_tempo_doubling_glides_at_one_and_a_half_speed() {
    // 1/8 from 60 to 120 bpm: 0.5 s → 0.25 s glides over 500 ms with the
    // read head at 1.5×, no faster; then the time is exactly 0.25 s.
    let jump = 48_000;
    let ratio = tone_through_a_jump(EIGHTH, (60.0, 120.0), 1.5, (jump + 100, jump + 23_900));
    assert!(
        (1.45..=1.55).contains(&ratio),
        "one and a half speed through the glide: {ratio}"
    );
    let n = 3 * SR as usize;
    let tone = sine(1005.0, SR, n, -6.0);
    let mut fx = single_echo(SR, &[("Sync", ON), ("Division", EIGHTH)]);
    let (l, _) = across_a_tempo_jump(fx.as_mut(), &tone, jump, (60.0, 120.0));
    for i in [jump - 1, jump + 23_999, jump + 30_000, n - 1] {
        let d = if i < jump { 24_000 } else { 12_000 };
        assert_eq!(l[i], tone[i - d], "frame {i}");
    }
    assert_ne!(l[jump + 12_000], tone[jump + 12_000 - 12_000], "mid-glide");
}

#[test]
fn a_quarter_from_120_to_60_crossfades() {
    // 1/4: 0.5 s → 1 s is more than 0.25 s, so it crossfades over 30 ms
    // rather than gliding for a second: no step beyond twice the input's,
    // no pitch above it, and from 30 ms on exactly 1 s.
    let jump = 48_000;
    tone_through_a_jump(QUARTER, (120.0, 60.0), 2.0, (jump, jump + 4800));
    let n = 3 * SR as usize;
    let tone = sine(1005.0, SR, n, -6.0);
    let mut fx = single_echo(SR, &[("Sync", ON), ("Division", QUARTER)]);
    let (l, _) = across_a_tempo_jump(fx.as_mut(), &tone, jump, (120.0, 60.0));
    for i in [jump - 1, jump + 1440, jump + 2000, n - 1] {
        let d = if i < jump { 24_000 } else { 48_000 };
        assert_eq!(l[i], tone[i - d], "frame {i}");
    }
}

/// The number of sign changes in `y[from..to]`.
fn crossings(y: &[f32], from: usize, to: usize) -> usize {
    y[from..to]
        .windows(2)
        .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
        .count()
}

/// Time changes: `(frame, ms)`.
type Changes<'a> = &'a [(usize, f64)];

/// A tone through a delay set to Sync off, Time `from_ms`, with these
/// settings, and Time set to each of `to_ms` at its frame.
fn time_change(x: &[f32], from_ms: f64, values: Settings, to_ms: Changes) -> (Vec<f32>, Vec<f32>) {
    let mut all = vec![("Sync", OFF), ("Time", from_ms)];
    all.extend_from_slice(values);
    let mut fx = configured(SR, &all);
    let mut ev = Vec::new();
    for &(frame, ms) in to_ms {
        ev.extend(at(frame, &[("Time", ms)]));
    }
    run(fx.as_mut(), x, x, &ev, 120.0)
}

#[test]
fn a_big_time_jump_crossfades_instead_of_racing() {
    // 0.25 s → 4 s (and back): a 100 ms glide would read backwards at 36×.
    // Instead the output crossfades over 30 ms from the old read position
    // to the new one: no step beyond twice the input's, no pitch above
    // twice the tone's, and then the new time exactly.
    let n = frames(5.5, SR);
    let s = frames(4.5, SR);
    let fade = frames(0.03, SR);
    let tone = sine(1005.0, SR, n, -6.0);
    let input_step = worst_step(&tone, 0, n);
    let tone_crossings = crossings(&tone, s, s + frames(0.1, SR));
    for (from, to) in [(250.0, 4000.0), (4000.0, 250.0)] {
        for values in [&[("Mix", 100.0), ("Feedback", 0.0)][..], &[][..]] {
            let (l, r) = time_change(&tone, from, values, &[(s, to)]);
            for y in [&l, &r] {
                let step = worst_step(y, s - 1, s + frames(0.2, SR));
                assert!(
                    step <= 2.0 * input_step,
                    "{from}→{to} ms, {values:?}: step {step} against {input_step}"
                );
                let c = crossings(y, s, s + frames(0.1, SR));
                assert!(
                    c <= tone_crossings + tone_crossings / 2,
                    "{from}→{to} ms, {values:?}: {c} crossings against the tone's {tone_crossings}"
                );
            }
        }
        // All wet, no feedback: the old time before, the new one after.
        let (l, _) = time_change(
            &tone,
            from,
            &[("Mix", 100.0), ("Feedback", 0.0)],
            &[(s, to)],
        );
        let (d0, d1) = (frames(from / 1000.0, SR), frames(to / 1000.0, SR));
        for i in [s - 1000, s - 1] {
            assert_eq!(l[i], tone[i - d0], "{from}→{to} ms: frame {i}");
        }
        for i in [s + fade, s + fade + 777, n - 1] {
            assert_eq!(l[i], tone[i - d1], "{from}→{to} ms: frame {i}");
        }
    }
}

#[test]
fn two_time_changes_on_one_frame_keep_the_playing_position() {
    // A preset load or a lane can set the time twice on one frame. The
    // second decides afresh from the position that was playing.
    let n = frames(5.5, SR);
    let s = frames(4.5, SR);
    let tone = sine(1005.0, SR, n, -6.0);
    let wet = [("Mix", 100.0), ("Feedback", 0.0)];
    let cases: [(Changes, Changes); 3] = [
        // There and back: as if nothing happened.
        (&[(s, 4000.0), (s, 250.0)], &[]),
        // Far, then elsewhere far: one crossfade to the second.
        (&[(s, 4000.0), (s, 3000.0)], &[(s, 3000.0)]),
        // Far, then near: one glide to the second.
        (&[(s, 4000.0), (s, 400.0)], &[(s, 400.0)]),
    ];
    for (two, one) in cases {
        let a = time_change(&tone, 250.0, &wet, two);
        let b = time_change(&tone, 250.0, &wet, one);
        assert!(bit_equal(&a.0, &b.0) && bit_equal(&a.1, &b.1), "{two:?}");
    }
}

#[test]
fn a_time_change_during_a_crossfade_waits_for_it() {
    // 0.25 s → 4 s, then → 1 s 10 ms later, mid crossfade: the first
    // crossfade ends, then the next runs from 4 s. No step on the way, and
    // then the last time exactly.
    let n = frames(5.5, SR);
    let s = frames(4.5, SR);
    let fade = frames(0.03, SR);
    let tone = sine(1005.0, SR, n, -6.0);
    let input_step = worst_step(&tone, 0, n);
    let (l, _) = time_change(
        &tone,
        250.0,
        &[("Mix", 100.0), ("Feedback", 0.0)],
        &[(s, 4000.0), (s + frames(0.01, SR), 1000.0)],
    );
    let step = worst_step(&l, s - 1, s + frames(0.2, SR));
    assert!(step <= 2.0 * input_step, "step {step} against {input_step}");
    let d = frames(1.0, SR);
    for i in [s + 2 * fade, s + 2 * fade + 500, n - 1] {
        assert_eq!(l[i], tone[i - d], "frame {i}");
    }
    // Mid way, both crossfades are heard in turn: at the end of the first
    // the output is the 4 s read.
    let d4 = frames(4.0, SR);
    assert_eq!(l[s + fade - 1], tone[s + fade - 1 - d4]);
}

#[test]
fn ping_pong_alternates_sides() {
    // An impulse on the left only, 1/8, Feedback 50, Ping-Pong: the first
    // echo is on the left only, the second on the right only, the third
    // on the left again.
    for sr in RATES {
        let d = frames(0.25, sr);
        let n = 4 * d;
        let x = impulse(n, 0);
        let silent = vec![0.0f32; n];
        let mut fx = configured(
            sr,
            &[("Division", EIGHTH), ("Feedback", 50.0), ("Ping-Pong", ON)],
        );
        let (l, r) = run(fx.as_mut(), &x, &silent, &[], 120.0);
        // Mix 25 of the mono sum 0.5: 0.125.
        assert_eq!(l[d], 0.125, "{sr} Hz: first echo on the left");
        assert!(
            r[..2 * d].iter().all(|&v| v == 0.0),
            "{sr} Hz: right silent"
        );
        assert!(
            l[d + 1..3 * d].iter().all(|&v| v == 0.0),
            "{sr} Hz: left silent after its echo"
        );
        // The repeats pass the cuts, so each starts on its frame and
        // rings a little after it.
        assert_eq!(
            first_sound(&r, 0),
            Some(2 * d),
            "{sr} Hz: second echo on the right"
        );
        assert!(peak(&r[2 * d..3 * d]) > 0.02, "{sr} Hz: {}", r[2 * d]);
        assert_eq!(
            first_sound(&l, d + 1),
            Some(3 * d),
            "{sr} Hz: third on the left"
        );
    }
}

#[test]
fn mono_input_ping_pongs_to_both_sides() {
    // The same impulse on both sides (a mono source on a stereo track).
    for sr in RATES {
        let d = frames(0.25, sr);
        let n = 4 * d;
        let x = impulse(n, 0);
        // Ping-pong: the mono sum at full level on the left, then the right.
        let mut fx = configured(
            sr,
            &[
                ("Division", EIGHTH),
                ("Feedback", 50.0),
                ("Mix", 100.0),
                ("Ping-Pong", ON),
            ],
        );
        let (l, r) = run(fx.as_mut(), &x, &x, &[], 120.0);
        assert_eq!(l[d], 1.0, "{sr} Hz");
        assert!(r[..2 * d].iter().all(|&v| v == 0.0), "{sr} Hz: right waits");
        assert!(l[d + 1..3 * d].iter().all(|&v| v == 0.0), "{sr} Hz");
        assert_eq!(first_sound(&r, 0), Some(2 * d), "{sr} Hz");
        let second = peak(&r[2 * d..3 * d]);
        assert!(second > 0.15, "{sr} Hz: second echo {second}");
        // Without ping-pong and without modulation, mono stays mono.
        let mut fx = configured(sr, &[("Feedback", 50.0)]);
        let (l, r) = run(fx.as_mut(), &x, &x, &[], 120.0);
        assert!(bit_equal(&l, &r), "{sr} Hz: mono in, mono out");
        assert!(peak(&l[1..]) > 0.0);
        // The modulation moves the two sides a quarter cycle apart.
        let mut fx = configured(sr, &[("Feedback", 50.0), ("Mod Depth", 60.0)]);
        let (l, r) = run(fx.as_mut(), &x, &x, &[], 120.0);
        assert_ne!(l, r, "{sr} Hz: modulation widens a mono source");
    }
}

#[test]
fn feedback_at_max_never_grows() {
    // Feedback 95, 30 s of noise then 30 s of silence. The time is 50 ms so
    // the tail falls 100 dB within the silence (at 0.5 s it would need
    // about two minutes at 95 %).
    let n = 30 * SR as usize;
    let mut x = noise(11, n);
    x.extend(vec![0.0; n]);
    let mut xr = noise(12, n);
    xr.extend(vec![0.0; n]);
    let input_peak = peak(&x).max(peak(&xr));
    let max_gain = 10f32.powf(descriptor(ID).unwrap().max_gain_db / 20.0);
    let cases: [(Settings, f32); 3] = [
        // The brief's bound, at the default Mix.
        (&[("Sync", OFF), ("Time", 50.0), ("Feedback", 95.0)], 4.0),
        // The worst: all wet, open filters, full modulation, ping-pong.
        (
            &[
                ("Sync", OFF),
                ("Time", 50.0),
                ("Feedback", 95.0),
                ("Mix", 100.0),
                ("Low Cut", 20.0),
                ("High Cut", 20_000.0),
                ("Mod Depth", 100.0),
                ("Mod Rate", 5.0),
            ],
            max_gain,
        ),
        (
            &[
                ("Sync", OFF),
                ("Time", 50.0),
                ("Feedback", 95.0),
                ("Mix", 100.0),
                ("Ping-Pong", ON),
                ("Mod Depth", 100.0),
            ],
            max_gain,
        ),
    ];
    for (values, bound) in cases {
        let mut fx = configured(SR, values);
        let (l, r) = run(fx.as_mut(), &x, &xr, &[], 120.0);
        let got = peak(&l).max(peak(&r));
        assert!(
            got <= bound * input_peak,
            "{values:?}: peak {got} over {bound}× the input's {input_peak}"
        );
        assert!(got > input_peak * 0.5, "{values:?}: the delay is heard");
        let tail = peak(&l[2 * n - frames(1.0, SR)..]).max(peak(&r[2 * n - frames(1.0, SR)..]));
        assert!(
            tail < 1e-5,
            "{values:?}: still {tail} after 29 s of silence"
        );
        for (a, b) in l.iter().zip(&r) {
            assert!(normal_or_zero(*a) && normal_or_zero(*b));
        }
    }
}

#[test]
fn tail_reaches_exact_zero() {
    // At the defaults (1/4 at 120 bpm, Feedback 35) an impulse's echoes
    // fall to exact 0.0 (the loop is flushed below 1e-15), and every
    // sample on the way is 0 or a normal number.
    for sr in RATES {
        let n = frames(25.0, sr);
        let x = impulse(n, 0);
        let mut fx = prepared(ID, sr);
        let (l, r) = run(fx.as_mut(), &x, &x, &[], 120.0);
        let last = l
            .iter()
            .zip(&r)
            .rposition(|(a, b)| *a != 0.0 || *b != 0.0)
            .expect("the delay is heard");
        assert!(last > frames(5.0, sr), "{sr} Hz: echoes ring ({last})");
        assert!(
            last < frames(20.0, sr),
            "{sr} Hz: still sounding at {:.2} s",
            last as f64 / sr
        );
        assert!(
            l.iter().chain(&r).all(|&v| normal_or_zero(v)),
            "{sr} Hz: a subnormal sample"
        );
    }
}

#[test]
fn the_cuts_shape_the_repeats_not_the_first_echo() {
    // The filters sit in the feedback loop: the first echo is the input
    // itself, and each repeat is darker (High Cut) or thinner (Low Cut).
    let d = frames(0.1, SR);
    let n = 4 * d;
    let x = impulse(n, 0);
    let second = |values: Settings| {
        let mut all = vec![
            ("Sync", OFF),
            ("Time", 100.0),
            ("Feedback", 80.0),
            ("Mix", 100.0),
        ];
        all.extend_from_slice(values);
        let mut fx = configured(SR, &all);
        let (l, _) = run(fx.as_mut(), &x, &x, &[], 120.0);
        assert_eq!(l[d], 1.0, "{values:?}: the first echo is untouched");
        assert!(l[..d].iter().chain(&l[d + 1..2 * d]).all(|&v| v == 0.0));
        l[2 * d..3 * d].to_vec()
    };
    let open = second(&[("Low Cut", 20.0), ("High Cut", 20_000.0)]);
    let dark = second(&[("Low Cut", 20.0), ("High Cut", 1000.0)]);
    let thin = second(&[("Low Cut", 2000.0), ("High Cut", 20_000.0)]);
    let level = |y: &[f32], f: f64| goertzel_db(y, f, SR);
    // Open: flat within a dB from 100 Hz to 10 kHz.
    let (o_lo, o_hi) = (level(&open, 100.0), level(&open, 10_000.0));
    assert!((o_lo - o_hi).abs() < 1.0, "open: {o_lo} vs {o_hi}");
    // High Cut 1 kHz: 10 kHz at least 12 dB down against 100 Hz.
    let (lo, hi) = (level(&dark, 100.0), level(&dark, 10_000.0));
    assert!(hi < lo - 12.0, "dark: 100 Hz {lo}, 10 kHz {hi}");
    // Low Cut 2 kHz: 100 Hz at least 20 dB down against 10 kHz.
    let (lo, hi) = (level(&thin, 100.0), level(&thin, 10_000.0));
    assert!(lo < hi - 20.0, "thin: 100 Hz {lo}, 10 kHz {hi}");
}

#[test]
fn modulation_moves_the_echo_within_five_ms() {
    for sr in RATES {
        let d = frames(0.5, sr);
        let x = impulse(d + frames(0.1, sr), 0);
        let mut fx = single_echo(sr, &[("Mod Depth", 100.0), ("Mod Rate", 0.5)]);
        let (l, r) = run(fx.as_mut(), &x, &x, &[], 120.0);
        let (el, er) = (loudest(&l, 0, l.len()), loudest(&r, 0, r.len()));
        let most = d + frames(0.005, sr) + 1;
        assert!(el > d && el <= most, "{sr} Hz: left echo at {el}");
        assert!(er > d && er <= most, "{sr} Hz: right echo at {er}");
        assert_ne!(el, er, "{sr} Hz: the sides move apart");
        assert!(l[..d].iter().all(|&v| v == 0.0), "{sr} Hz: never early");
    }
}

/// A tone into a ringing delay (Sync off, 100 ms, Feedback 50, Mix 100):
/// a 300 Hz tone on the left and 450 Hz on the right.
fn tone_pair(n: usize) -> (Vec<f32>, Vec<f32>) {
    (sine(300.0, SR, n, -6.0), sine(450.0, SR, n, -6.0))
}

fn ringing(pp: f64) -> Box<dyn Effect> {
    configured(
        SR,
        &[
            ("Sync", OFF),
            ("Time", 100.0),
            ("Feedback", 50.0),
            ("Mix", 100.0),
            ("Ping-Pong", pp),
        ],
    )
}

#[test]
fn ping_pong_switch_does_not_click() {
    // Off → on mid-tone. The routing change reaches the output one delay
    // (100 ms) later, crossfaded over 10 ms. A click is a kink: the
    // largest second difference around the switch stays within twice the
    // largest of the steady state before and of the new routing's own
    // (the factor allows the tails of both routings to add for a while).
    // Without the crossfade it is more than ten times that.
    let n = frames(1.5, SR);
    let s = frames(0.6, SR);
    let d = frames(0.1, SR);
    let (x, xr) = tone_pair(n);
    for (from, to) in [(OFF, ON), (ON, OFF)] {
        let mut fx = ringing(from);
        let (l, r) = run(fx.as_mut(), &x, &xr, &at(s, &[("Ping-Pong", to)]), 120.0);
        let mut own = ringing(to);
        let (ol, or) = run(own.as_mut(), &x, &xr, &[], 120.0);
        for (side, y, o) in [("left", &l, &ol), ("right", &r, &or)] {
            let before = worst_kink(y, frames(0.3, SR), s).max(worst_kink(o, frames(0.3, SR), n));
            let around = worst_kink(y, s - 1, s + 2 * d + frames(0.05, SR));
            assert!(
                around <= 2.0 * before,
                "{from}→{to}, {side}: kink {around} against {before}"
            );
        }
        // The switch happened: what follows is not the old routing's.
        let mut keep = ringing(from);
        let (_, kr) = run(keep.as_mut(), &x, &xr, &[], 120.0);
        assert!(
            !bit_equal(&r[s + 2 * d..], &kr[s + 2 * d..]),
            "{from}→{to}: the routing changed"
        );
    }
}

#[test]
fn two_ping_pong_switches_on_one_frame_keep_the_playing_path() {
    // On and back off on one frame (a preset load can do that): the
    // routing that was playing never stops, so the output is the same as
    // with no switch at all.
    let n = frames(1.2, SR);
    let s = frames(0.5, SR);
    let (x, xr) = tone_pair(n);
    for pp in [OFF, ON] {
        let other = 1.0 - pp;
        let mut none = ringing(pp);
        let none = run(none.as_mut(), &x, &xr, &[], 120.0);
        let mut both = ringing(pp);
        let mut ev = at(s, &[("Ping-Pong", other)]);
        ev.extend(at(s, &[("Ping-Pong", pp)]));
        let both = run(both.as_mut(), &x, &xr, &ev, 120.0);
        assert!(bit_equal(&none.0, &both.0), "from {pp}: left changed");
        assert!(bit_equal(&none.1, &both.1), "from {pp}: right changed");
    }
}

#[test]
fn a_ping_pong_switch_back_during_the_fade_does_not_click() {
    // On, then off again 5 ms later, mid crossfade: the fade turns around
    // where it stands. Kinks as in `ping_pong_switch_does_not_click`, but
    // within four times the steady state's: turning a linear fade around
    // makes a corner twice as sharp as its start (2/480 of the routings'
    // difference, about 0.005 here). A jump with no fade is about 0.5.
    let n = frames(1.5, SR);
    let s = frames(0.6, SR);
    let d = frames(0.1, SR);
    let (x, xr) = tone_pair(n);
    let mut ev = at(s, &[("Ping-Pong", ON)]);
    ev.extend(at(s + frames(0.005, SR), &[("Ping-Pong", OFF)]));
    let mut fx = ringing(OFF);
    let (l, r) = run(fx.as_mut(), &x, &xr, &ev, 120.0);
    let mut pp = ringing(ON);
    let (pl, pr) = run(pp.as_mut(), &x, &xr, &[], 120.0);
    for (side, y, o) in [("left", &l, &pl), ("right", &r, &pr)] {
        let before = worst_kink(y, frames(0.3, SR), s).max(worst_kink(o, frames(0.3, SR), n));
        let around = worst_kink(y, s - 1, s + 3 * d);
        assert!(
            around <= 4.0 * before,
            "{side}: kink {around} against {before}"
        );
    }
}

#[test]
fn automation_is_the_same_for_every_block_size() {
    // Every kind of change, at frames inside blocks, and a tempo change
    // between two renders: any split gives the same output.
    let n = 2 * SR as usize;
    let x = noise(51, n);
    let xr = noise(52, n);
    let mut ev = at(0, &[("Mix", 60.0), ("Feedback", 70.0)]);
    ev.extend(at(3001, &[("Mod Depth", 80.0), ("Mod Rate", 3.0)]));
    ev.extend(at(9_007, &[("Division", 3.0)]));
    ev.extend(at(20_011, &[("Ping-Pong", ON), ("High Cut", 2500.0)]));
    ev.extend(at(30_013, &[("Sync", OFF), ("Low Cut", 600.0)]));
    ev.extend(at(41_017, &[("Time", 7.5)]));
    ev.extend(at(55_001, &[("Ping-Pong", OFF), ("Sync", ON)]));
    let split = 60_000;
    let late: Vec<Event> = at(1234, &[("Division", 12.0), ("Feedback", 95.0)]);
    let mut want: Option<(Vec<f32>, Vec<f32>)> = None;
    for block in [1, 17, 64, 480, 4096] {
        let mut fx = prepared(ID, SR);
        let (mut l, mut r) = render(
            fx.as_mut(),
            &x[..split],
            &xr[..split],
            None,
            block,
            &ev,
            &transport(120.0),
        );
        let (l2, r2) = render(
            fx.as_mut(),
            &x[split..],
            &xr[split..],
            None,
            block,
            &late,
            &transport(97.0),
        );
        l.extend(l2);
        r.extend(r2);
        match &want {
            None => want = Some((l, r)),
            Some(w) => {
                for (i, (a, b)) in w.0.iter().zip(&l).enumerate() {
                    assert_eq!(a.to_bits(), b.to_bits(), "block {block}, left {i}");
                }
                for (i, (a, b)) in w.1.iter().zip(&r).enumerate() {
                    assert_eq!(a.to_bits(), b.to_bits(), "block {block}, right {i}");
                }
            }
        }
    }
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

#[test]
fn max_gain_bounds_the_measured_response() {
    // The loop's gain is at most the feedback (95 %): the cuts never boost
    // (a Butterworth high-pass and a one-pole low-pass), so a steady sine
    // whose repeats line up gains at most 1 / (1 − 0.95), 26.0 dB.
    let d = descriptor(ID).expect("delay is registered");
    let bound = 20.0 * (1.0 / (1.0 - 0.95f64)).log10();
    assert!(
        bound <= f64::from(d.max_gain_db),
        "analytic bound {bound:.1} dB over max_gain_db {}",
        d.max_gain_db
    );
    // Measured: the spectrum of the impulse response at the loudest
    // settings (10 ms, 2^18 frames: about 540 repeats, 120 dB down).
    let n = 1 << 18;
    let x = impulse(n, 0);
    for (pp, at_least) in [(OFF, 24.0), (ON, 18.0)] {
        let mut fx = configured(
            SR,
            &[
                ("Sync", OFF),
                ("Time", 10.0),
                ("Feedback", 95.0),
                ("Mix", 100.0),
                ("Low Cut", 20.0),
                ("High Cut", 20_000.0),
                ("Ping-Pong", pp),
            ],
        );
        let (l, r) = run(fx.as_mut(), &x, &x, &[], 120.0);
        let got = spectrum_peak_db(&l).max(spectrum_peak_db(&r));
        assert!(got > at_least, "ping-pong {pp}: resonates ({got:.1} dB)");
        assert!(
            got <= f64::from(d.max_gain_db),
            "ping-pong {pp}: measured {got:.1} dB over max_gain_db {}",
            d.max_gain_db
        );
    }
}
