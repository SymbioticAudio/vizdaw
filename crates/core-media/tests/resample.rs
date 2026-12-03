//! The sample-rate converter (host track H4, Task 2): level, place, length
//! and channels stay right at any pair of rates, in any chunk size.

mod common;

use common::{CountingAlloc, measure};
use core_media::MediaError;
use core_media::resample::Resampler;
use std::f64::consts::TAU;

#[global_allocator]
static ALLOC: CountingAlloc = CountingAlloc;

/// Frames left out at each end: a sine that starts and stops hard rings there.
const EDGE: usize = 600;

/// A sine of amplitude 0.5, at phase 0 on frame 0.
fn sine(hz: f64, rate: u32, frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|i| (0.5 * (TAU * hz * i as f64 / f64::from(rate)).sin()) as f32)
        .collect()
}

/// `samples` at `to` Hz, pushed `chunk` frames at a time.
fn convert_in(samples: &[f32], from: u32, to: u32, channels: u16, chunk: usize) -> Vec<f32> {
    let mut out = Vec::new();
    let mut sink = |c: &[f32]| {
        out.extend_from_slice(c);
        Ok(())
    };
    let mut r = Resampler::new(from, to, channels).unwrap();
    for c in samples.chunks(chunk * usize::from(channels)) {
        r.push(c, &mut sink).unwrap();
    }
    let given = r.finish(&mut sink).unwrap();
    assert_eq!(out.len() as u64, given * u64::from(channels));
    out
}

fn convert(samples: &[f32], from: u32, to: u32, channels: u16) -> Vec<f32> {
    convert_in(samples, from, to, channels, 4096)
}

/// `n` frames at `from` Hz in frames at `to` Hz, rounded to the nearest.
fn scaled(n: usize, from: u32, to: u32) -> usize {
    let (n, from, to) = (n as u64, u64::from(from), u64::from(to));
    ((n * to + from / 2) / from) as usize
}

struct Fit {
    amplitude: f64,
    /// How many frames early the sine is, against phase 0 on frame 0.
    phase_in_frames: f64,
    /// The RMS of what isn't the sine.
    rest_rms: f64,
}

/// The least-squares sine of `hz` in `samples`, without the ends.
fn fit(samples: &[f32], hz: f64, rate: u32) -> Fit {
    let w = TAU * hz / f64::from(rate);
    let inner = || {
        samples[EDGE..samples.len() - EDGE]
            .iter()
            .enumerate()
            .map(move |(i, &v)| {
                let (s, c) = (w * (i + EDGE) as f64).sin_cos();
                (s, c, f64::from(v))
            })
    };
    let (mut ss, mut sc, mut cc, mut sv, mut cv) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for (s, c, v) in inner() {
        ss += s * s;
        sc += s * c;
        cc += c * c;
        sv += s * v;
        cv += c * v;
    }
    let det = ss * cc - sc * sc;
    let (a, b) = ((sv * cc - cv * sc) / det, (cv * ss - sv * sc) / det);
    let rest: f64 = inner().map(|(s, c, v)| (v - a * s - b * c).powi(2)).sum();
    Fit {
        amplitude: a.hypot(b),
        phase_in_frames: b.atan2(a) / w,
        rest_rms: (rest / (samples.len() - 2 * EDGE) as f64).sqrt(),
    }
}

fn db(ratio: f64) -> f64 {
    20.0 * ratio.log10()
}

fn peak_at(samples: &[f32]) -> usize {
    (0..samples.len())
        .max_by(|&a, &b| samples[a].abs().total_cmp(&samples[b].abs()))
        .unwrap()
}

fn energy(samples: &[f32]) -> f64 {
    samples.iter().map(|&v| f64::from(v).powi(2)).sum()
}

#[test]
fn a_tone_keeps_its_level_place_and_purity() {
    for (from, to) in [
        (44_100, 48_000),
        (48_000, 44_100),
        (48_000, 96_000),
        (192_000, 44_100),
        (22_050, 48_000),
    ] {
        let out = convert(&sine(997.0, from, from as usize), from, to, 1);
        assert_eq!(out.len() as u64, u64::from(to));
        let f = fit(&out, 997.0, to);
        let (level, rest) = (db(f.amplitude / 0.5), db(f.rest_rms / 0.5));
        println!(
            "{from} to {to}: level {level:.6} dB, place {:.5} frames, rest {rest:.1} dB",
            f.phase_in_frames
        );
        assert!(level.abs() < 0.01, "{from} to {to}: level {level}");
        assert!(
            f.phase_in_frames.abs() <= 0.05,
            "{from} to {to}: place {}",
            f.phase_in_frames
        );
        assert!(rest < -95.0, "{from} to {to}: rest {rest}");
    }
}

/// Rates with no small common ratio can't be put right exactly.
#[test]
fn an_odd_rate_lands_within_half_a_frame() {
    for (from, to) in [(44_056, 48_000), (48_000, 44_099), (96_001, 44_100)] {
        let out = convert(&sine(997.0, from, from as usize), from, to, 1);
        let f = fit(&out, 997.0, to);
        println!("{from} to {to}: place {:.5} frames", f.phase_in_frames);
        assert!(db(f.amplitude / 0.5).abs() < 0.01, "{from} to {to}: level");
        assert!(
            f.phase_in_frames.abs() <= 0.5,
            "{from} to {to}: place {}",
            f.phase_in_frames
        );
    }
}

#[test]
fn eighteen_kilohertz_passes() {
    let out = convert(&sine(18_000.0, 48_000, 48_000), 48_000, 44_100, 1);
    let level = db(fit(&out, 18_000.0, 44_100).amplitude / 0.5);
    assert!(level.abs() < 0.1, "level {level}");
}

/// Without the ends, where a sine that starts hard has sound at every
/// frequency.
#[test]
fn what_does_not_fit_is_gone() {
    for (hz, from, to) in [(23_000.0, 48_000, 44_100), (30_000.0, 96_000, 48_000)] {
        let out = convert(&sine(hz, from, from as usize), from, to, 1);
        let inner = &out[EDGE..out.len() - EDGE];
        let rms = db((energy(inner) / inner.len() as f64).sqrt());
        assert!(rms < -85.0, "{hz} Hz, {from} to {to}: {rms} dBFS");
    }
}

#[test]
fn the_length_is_exact() {
    for (from, to) in [
        (44_100, 48_000),
        (48_000, 44_100),
        (192_000, 44_100),
        (44_056, 96_000),
    ] {
        for frames in [0, 1, 100, 1023, 1024, 1025, 48_001] {
            let out = convert(&sine(440.0, from, frames), from, to, 1);
            assert_eq!(
                out.len(),
                scaled(frames, from, to),
                "{frames} frames, {from} to {to}"
            );
        }
    }
    // The widest factors, where the blocks and the filter are cut.
    for (from, to) in [(3_000, 768_000), (768_000, 3_000), (1_000, 48_000)] {
        for frames in [0, 1, 100, 1025] {
            let out = convert(&vec![0.5; frames * 2], from, to, 2);
            assert_eq!(
                out.len(),
                2 * scaled(frames, from, to),
                "{frames} frames, {from} to {to}"
            );
        }
    }
}

/// At the widest factors the content is right too, not only the length: two
/// seconds of a low sine in each channel, of its own level, come out as the
/// same sines, sample by sample, away from the ends. The library's table reads
/// 1/256 of an input frame early, which is 0.19 output frame at 48 times
/// (−58 dB here); silence would be −6 dB, one frame late at 3 kHz −20 dB.
#[test]
fn the_widest_factors_keep_the_sound() {
    for (from, to) in [(3_000, 768_000), (768_000, 3_000), (1_000, 48_000)] {
        let frames = 2 * from as usize;
        let at = |amplitude: f64, hz: f64, rate: u32, i: usize| {
            amplitude * (TAU * hz * i as f64 / f64::from(rate)).sin()
        };
        let both: Vec<f32> = (0..frames)
            .flat_map(|i| [at(0.5, 97.0, from, i), at(0.25, 41.0, from, i)])
            .map(|v| v as f32)
            .collect();
        let out = convert(&both, from, to, 2);
        let n = out.len() / 2;
        assert_eq!(n, 2 * to as usize);
        let mut worst = 0.0f64;
        for k in n / 4..3 * n / 4 {
            for (c, (amplitude, hz)) in [(0.5, 97.0), (0.25, 41.0)].into_iter().enumerate() {
                let want = at(amplitude, hz, to, k);
                worst = worst.max((f64::from(out[2 * k + c]) - want).abs());
            }
        }
        println!("{from} to {to}: worst error {:.1} dB", db(worst));
        assert!(db(worst) < -50.0, "{from} to {to}: worst error {worst}");
    }
}

/// Also where a block is smaller than 1024 frames (F14): 512 at 1 kHz to
/// 96 kHz, 256 at 3 kHz to 768 kHz.
#[test]
fn chunk_sizes_do_not_change_a_bit() {
    for (from, to, frames, low, high) in [
        (44_100, 48_000, 20_011, 997.0, 3_011.0),
        (96_000, 44_100, 20_011, 997.0, 3_011.0),
        (1_000, 96_000, 1_011, 97.0, 301.0),
        (3_000, 768_000, 611, 97.0, 301.0),
    ] {
        let left = sine(low, from, frames);
        let right = sine(high, from, frames);
        let both: Vec<f32> = left
            .iter()
            .zip(&right)
            .flat_map(|(l, r)| [*l, *r])
            .collect();
        let bits = |chunk| -> Vec<u32> {
            convert_in(&both, from, to, 2, chunk)
                .iter()
                .map(|v| v.to_bits())
                .collect()
        };
        let whole = bits(1024);
        for chunk in [1, 7, 10_000] {
            assert!(bits(chunk) == whole, "{from} to {to}: chunks of {chunk}");
        }
    }
}

/// Review Focus 2: the filter's delay cuts nothing from the start or the end.
/// One second, a whole number of frames at both rates: where the exact length
/// is rounded down, up to half of the last frame is outside by definition.
#[test]
fn an_impulse_at_either_end_survives() {
    for (from, to, keeps_energy) in [
        (44_100, 48_000, true),
        (48_000, 44_100, true),
        (48_000, 96_000, false),
        (22_050, 48_000, false),
    ] {
        let frames = from as usize;
        let impulse = |at: usize| {
            let mut v = vec![0.0f32; frames];
            v[at] = 1.0;
            convert(&v, from, to, 1)
        };
        let whole = energy(&impulse(frames / 2));
        for at in [0, frames / 2, frames - 1] {
            let out = impulse(at);
            let wanted = at as f64 * f64::from(to) / f64::from(from);
            let found = peak_at(&out);
            assert!(
                (found as f64 - wanted).abs() <= 1.0,
                "{from} to {to}: frame {at} is at {found}, not {wanted}"
            );
            // Half of a filter centred on an end is outside, and at the wider
            // steps up that is more of the energy: only the place counts there.
            let kept = energy(&out) / whole;
            println!("{from} to {to}: frame {at} keeps {kept:.3}");
            assert!(
                !keeps_energy || kept > 0.8,
                "{from} to {to}: frame {at} keeps {kept}"
            );
        }
    }
}

/// Each channel keeps its own sound in its own place: the middle one is
/// silent, the outer two have a tone and a level each, so a mix fills the
/// middle and a swap of the outer two moves the tones.
#[test]
fn channels_do_not_mix() {
    let (first, third) = (sine(997.0, 44_100, 44_100), sine(3_011.0, 44_100, 44_100));
    let three: Vec<f32> = first
        .iter()
        .zip(&third)
        .flat_map(|(a, c)| [*a, 0.0, *c * 0.5])
        .collect();
    let out = convert(&three, 44_100, 48_000, 3);
    assert_eq!(out.len(), 3 * 48_000);
    assert!(out.chunks(3).all(|f| f[1] == 0.0));
    for (k, hz, amplitude) in [(0, 997.0, 0.5), (2, 3_011.0, 0.25)] {
        let one: Vec<f32> = out.chunks(3).map(|f| f[k]).collect();
        let f = fit(&one, hz, 48_000);
        let level = db(f.amplitude / amplitude);
        assert!(level.abs() < 0.01, "channel {k}: level {level} dB");
        assert!(
            f.phase_in_frames.abs() <= 0.05,
            "channel {k}: {}",
            f.phase_in_frames
        );
        assert!(
            db(f.rest_rms / amplitude) < -85.0,
            "channel {k}: another sound"
        );
    }
}

/// Review Focus 1: one bad sample isn't smeared over the filter's length.
#[test]
fn a_nan_is_one_silent_sample() {
    let mut bad = sine(997.0, 44_100, 10_000);
    let mut silent = bad.clone();
    for (at, v) in [
        (0, f32::NAN),
        (3_000, f32::NAN),
        (5_001, f32::INFINITY),
        (9_999, f32::NEG_INFINITY),
    ] {
        bad[at] = v;
        silent[at] = 0.0;
    }
    for channels in [1, 2] {
        let bits = |v: &[f32]| -> Vec<u32> {
            convert(v, 44_100, 48_000, channels)
                .iter()
                .map(|s| s.to_bits())
                .collect()
        };
        assert!(bits(&bad) == bits(&silent), "{channels} channels");
        assert!(
            convert(&bad, 44_100, 48_000, channels)
                .iter()
                .all(|v| v.is_finite())
        );
    }
}

#[test]
fn rates_out_of_range_are_refused() {
    for (from, to, channels) in [
        (999, 48_000, 2),
        (48_000, 999, 2),
        (0, 48_000, 2),
        (768_001, 48_000, 2),
        (48_000, 768_001, 2),
        (1_000, 768_000, 2),
        (768_000, 1_000, 2),
        (44_100, 48_000, 0),
        (44_100, 48_000, 65),
    ] {
        match Resampler::new(from, to, channels) {
            Err(MediaError::Unsupported(why)) if channels == 2 => {
                assert_eq!(why, format!("{from} Hz can't be converted to {to} Hz"));
            }
            Err(MediaError::Unsupported(_)) => {}
            Err(e) => panic!("{from} to {to}, {channels} channels: {e:?}"),
            Ok(_) => panic!("{from} to {to}, {channels} channels: not refused"),
        }
    }
    // The edges themselves convert.
    for (from, to, channels) in [
        (1_000, 256_000, 1),
        (768_000, 3_000, 1),
        (44_100, 48_000, 64),
    ] {
        assert!(Resampler::new(from, to, channels).is_ok(), "{from} to {to}");
    }
}

#[test]
fn a_sink_that_stops_stops_the_conversion() {
    let tone = sine(997.0, 44_100, 44_100);
    let mut r = Resampler::new(44_100, 48_000, 1).unwrap();
    let mut calls = 0;
    let mut sink = |_: &[f32]| {
        calls += 1;
        Err(MediaError::Cancelled)
    };
    assert_eq!(r.push(&tone, &mut sink), Err(MediaError::Cancelled));
    assert_eq!(calls, 1);
}

const MIB: usize = 1024 * 1024;

/// A block is smaller when the rate goes up a lot: 1024 frames of 64 channels
/// would be 64 MiB here.
#[test]
fn the_widest_step_up_stays_small() {
    let (given, seen) = measure(|| {
        let mut sink = |_: &[f32]| Ok(());
        let mut r = Resampler::new(1_000, 256_000, 64).unwrap();
        r.push(&[0.25; 64], &mut sink).unwrap();
        r.finish(&mut sink).unwrap()
    });
    assert_eq!(given, 256);
    assert!(seen.peak < 24 * MIB, "{}", seen.peak);
}

#[test]
fn memory_does_not_grow() {
    let chunk = vec![0.25f32; 2 * 4_410];
    let peak = |seconds: usize| {
        let (given, seen) = measure(|| {
            let mut sink = |_: &[f32]| Ok(());
            let mut r = Resampler::new(44_100, 48_000, 2).unwrap();
            for _ in 0..10 * seconds {
                r.push(&chunk, &mut sink).unwrap();
            }
            r.finish(&mut sink).unwrap()
        });
        assert_eq!(given, 48_000 * seconds as u64);
        seen.peak
    };
    let (short, long) = (peak(10), peak(60));
    println!("peak: 10 s {short} bytes, 60 s {long} bytes");
    assert!(short.abs_diff(long) < MIB, "{short} and {long}");
    assert!(long < 16 * MIB, "{long}");
}
