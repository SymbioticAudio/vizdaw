//! Loudness of a rendered file and the gain that brings it to a target
//! (EBU R 128): measured on tones whose loudness the standard gives.

use core_media::MediaError;
use core_media::caf::{CafWriter, WriteMode};
use core_media::export::{Container, ExportFormat, write_partial_at};
use core_media::import::FileImporter;
use core_media::loudness::{Loudness, measure, normalize};
use core_model::format::BitDepth;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

const RATE: u32 = 48_000;

/// A stereo sine of `amplitude` for `seconds`, then `quiet` seconds of
/// nothing.
fn tone(dir: &Path, hz: f64, amplitude: f64, seconds: u32, quiet: u32) -> PathBuf {
    let p = dir.join(format!("tone {amplitude} {seconds} {quiet}.caf"));
    let mut w = CafWriter::create(&p, RATE, 2, BitDepth::Float32, WriteMode::Normal).unwrap();
    let mut v = Vec::new();
    for i in 0..(seconds + quiet) * RATE {
        let x = if i < seconds * RATE {
            amplitude * (std::f64::consts::TAU * hz * f64::from(i) / f64::from(RATE)).sin()
        } else {
            0.0
        };
        v.extend([x as f32, x as f32]);
    }
    w.write(&v).unwrap();
    w.finish().unwrap();
    p
}

fn read(p: &Path, frames: Option<u64>) -> Loudness {
    measure(p, frames, &mut |_| {}, &AtomicBool::new(false)).unwrap()
}

fn near(a: Option<f64>, b: f64, by: f64) {
    let a = a.unwrap();
    assert!((a - b).abs() <= by, "{a} is not {b} ± {by}");
}

/// EBU Tech 3341, case 1: a stereo 1 kHz sine at −23 dBFS reads −23 LUFS.
#[test]
fn the_reference_tone_reads_its_level() {
    let d = tempfile::tempdir().unwrap();
    let p = tone(d.path(), 1000.0, 10f64.powf(-23.0 / 20.0), 20, 0);
    let l = read(&p, None);
    near(l.lufs, -23.0, 0.1);
    near(l.true_peak, -23.0, 0.2);
}

/// The silence of a tail is gated out, and only `frames` frames count.
#[test]
fn silence_is_gated_and_the_rest_of_the_file_is_not_read() {
    let d = tempfile::tempdir().unwrap();
    let p = tone(d.path(), 1000.0, 0.1, 10, 20);
    near(read(&p, None).lufs, -20.0, 0.2);
    near(read(&p, Some(10 * u64::from(RATE))).lufs, -20.0, 0.1);
    let quiet = tone(d.path(), 1000.0, 0.0, 5, 0);
    assert_eq!(
        read(&quiet, None),
        Loudness {
            lufs: None,
            true_peak: None
        }
    );
    // Too short for one 400 ms block: no loudness, but a peak.
    let l = read(&tone(d.path(), 1000.0, 0.5, 1, 0), Some(4_800));
    assert_eq!(l.lufs, None);
    near(l.true_peak, -6.0, 0.3);
}

/// Peaks between the samples count: a quarter-rate sine sampled off its
/// tops peaks 3 dB above its samples.
#[test]
fn a_peak_between_samples_is_found() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("t.caf");
    let mut w = CafWriter::create(&p, RATE, 2, BitDepth::Float32, WriteMode::Normal).unwrap();
    let v: Vec<f32> = (0..RATE)
        .flat_map(|i| {
            let x = if i % 4 < 2 { 0.5f32 } else { -0.5 };
            [x, x]
        })
        .collect();
    w.write(&v).unwrap();
    w.finish().unwrap();
    near(read(&p, None).true_peak, -3.0, 0.4);
}

#[test]
fn a_cancel_stops_the_measuring() {
    let d = tempfile::tempdir().unwrap();
    let p = tone(d.path(), 1000.0, 0.1, 5, 0);
    let r = measure(&p, None, &mut |_| {}, &AtomicBool::new(true));
    assert!(matches!(r, Err(MediaError::Cancelled)));
}

#[test]
fn normalizing_moves_the_level_to_the_target() {
    let l = |lufs, peak| Loudness {
        lufs: Some(lufs),
        true_peak: Some(peak),
    };
    // Up and down, as far as it takes.
    let n = normalize(&l(-20.0, -10.0), -14.0, -1.0);
    assert!((n.gain_db - 6.0).abs() < 1e-9 && !n.limited);
    let n = normalize(&l(-9.0, 0.5), -14.0, -1.0);
    assert!((n.gain_db + 5.0).abs() < 1e-9 && !n.limited);
    // The ceiling holds a gain back, and says so.
    let n = normalize(&l(-20.0, -4.0), -14.0, -1.0);
    assert!((n.gain_db - 3.0).abs() < 1e-9 && n.limited);
    // Going down, the ceiling still counts.
    let n = normalize(&l(-14.5, 3.0), -15.0, -1.0);
    assert!((n.gain_db + 4.0).abs() < 1e-9 && n.limited);
    // Silence, or too short to have a loudness: as it is.
    let none = Loudness {
        lufs: None,
        true_peak: None,
    };
    let n = normalize(&none, -14.0, -1.0);
    assert!(n.gain_db == 0.0 && !n.limited);
}

/// The gain is in the file written: it reads the target.
#[test]
fn a_file_written_with_the_gain_reads_the_target() {
    let d = tempfile::tempdir().unwrap();
    let p = tone(d.path(), 1000.0, 0.1, 10, 0);
    let n = normalize(&read(&p, None), -14.0, -1.0);
    let go = AtomicBool::new(false);
    let out = d.path().join("out.caf");
    let fmt = ExportFormat {
        container: Container::Caf,
        depth: BitDepth::Float32,
        rate: RATE,
        dither: false,
        dither_stream: 0,
    };
    write_partial_at(
        &FileImporter,
        &p,
        &out,
        &fmt,
        None,
        false,
        n.gain_db,
        &mut |_| {},
        &go,
    )
    .unwrap()
    .commit()
    .unwrap();
    near(read(&out, None).lufs, -14.0, 0.1);
}
