//! The ExtAudioFile importer (plan 5a Task 5): WAV, AIFF and FLAC
//! fixtures written here, imported into CAF in a project format.
#![cfg(target_os = "macos")]
#![allow(unsafe_code)]

use core_media::MediaError;
use core_media::caf::CafReader;
use core_media::import::{FileImporter, MediaImporter, import_file};
use core_model::format::{AudioFormat, BitDepth};
use objc2_audio_toolbox::{
    AudioFileFlags, ExtAudioFileCreateWithURL, ExtAudioFileDispose, ExtAudioFileRef,
    ExtAudioFileSetProperty, ExtAudioFileWrite, kAudioFileAIFFType, kAudioFileFLACType,
    kAudioFileWAVEType, kExtAudioFileProperty_ClientDataFormat,
};
use objc2_core_audio_types::{
    AudioBuffer, AudioBufferList, AudioStreamBasicDescription,
    kAppleLosslessFormatFlag_16BitSourceData, kAudioFormatFLAC, kAudioFormatFlagIsBigEndian,
    kAudioFormatFlagIsFloat, kAudioFormatFlagIsPacked, kAudioFormatFlagIsSignedInteger,
    kAudioFormatLinearPCM,
};
use objc2_core_foundation::CFURL;
use platform_macos::media::ExtAudioImporter;
use std::ffi::c_void;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr::NonNull;
use std::sync::atomic::AtomicBool;

#[derive(Clone, Copy)]
enum Kind {
    Wav,
    Aiff,
    Flac,
}

fn pcm(rate: f64, ch: u32, flags: u32) -> AudioStreamBasicDescription {
    AudioStreamBasicDescription {
        mSampleRate: rate,
        mFormatID: kAudioFormatLinearPCM,
        mFormatFlags: flags | kAudioFormatFlagIsPacked,
        mBytesPerPacket: 2 * ch,
        mFramesPerPacket: 1,
        mBytesPerFrame: 2 * ch,
        mChannelsPerFrame: ch,
        mBitsPerChannel: 16,
        mReserved: 0,
    }
}

/// Writes `frames` frames of a 441 Hz sine at amplitude 0.5 (channel k
/// phase-shifted by k) as a 16-bit `kind` file.
fn fixture(path: &Path, kind: Kind, rate: f64, ch: u32, frames: usize) {
    let (file_type, mut desc) = match kind {
        Kind::Wav => (
            kAudioFileWAVEType,
            pcm(rate, ch, kAudioFormatFlagIsSignedInteger),
        ),
        Kind::Aiff => (
            kAudioFileAIFFType,
            pcm(
                rate,
                ch,
                kAudioFormatFlagIsSignedInteger | kAudioFormatFlagIsBigEndian,
            ),
        ),
        Kind::Flac => (
            kAudioFileFLACType,
            AudioStreamBasicDescription {
                mSampleRate: rate,
                mFormatID: kAudioFormatFLAC,
                mFormatFlags: kAppleLosslessFormatFlag_16BitSourceData,
                mBytesPerPacket: 0,
                mFramesPerPacket: 0,
                mBytesPerFrame: 0,
                mChannelsPerFrame: ch,
                mBitsPerChannel: 0,
                mReserved: 0,
            },
        ),
    };
    let bytes = path.as_os_str().as_bytes();
    // SAFETY: `bytes` is a valid buffer of the given length.
    let url = unsafe {
        CFURL::from_file_system_representation(None, bytes.as_ptr(), bytes.len() as isize, false)
    }
    .unwrap();
    let mut f: ExtAudioFileRef = std::ptr::null_mut();
    // SAFETY: valid pointers for the duration of the call.
    let st = unsafe {
        ExtAudioFileCreateWithURL(
            &url,
            file_type,
            NonNull::from(&mut desc),
            std::ptr::null(),
            AudioFileFlags::EraseFile.0,
            NonNull::from(&mut f),
        )
    };
    assert_eq!(st, 0, "create {path:?}");
    let mut client = AudioStreamBasicDescription {
        mSampleRate: rate,
        mFormatID: kAudioFormatLinearPCM,
        mFormatFlags: kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked,
        mBytesPerPacket: 4 * ch,
        mFramesPerPacket: 1,
        mBytesPerFrame: 4 * ch,
        mChannelsPerFrame: ch,
        mBitsPerChannel: 32,
        mReserved: 0,
    };
    // SAFETY: `client` is a valid ASBD of the stated size.
    let st = unsafe {
        ExtAudioFileSetProperty(
            f,
            kExtAudioFileProperty_ClientDataFormat,
            size_of::<AudioStreamBasicDescription>() as u32,
            NonNull::from(&mut client).cast::<c_void>(),
        )
    };
    assert_eq!(st, 0);
    let mut data: Vec<f32> = (0..frames * ch as usize)
        .map(|i| {
            let (fr, k) = (i / ch as usize, i % ch as usize);
            0.5 * (2.0 * std::f32::consts::PI * 441.0 * fr as f32 / rate as f32 + k as f32).sin()
        })
        .collect();
    let mut abl = AudioBufferList {
        mNumberBuffers: 1,
        mBuffers: [AudioBuffer {
            mNumberChannels: ch,
            mDataByteSize: (data.len() * 4) as u32,
            mData: data.as_mut_ptr().cast::<c_void>(),
        }],
    };
    // SAFETY: `abl` describes `data`, alive for the call.
    let st = unsafe { ExtAudioFileWrite(f, frames as u32, NonNull::from(&mut abl)) };
    assert_eq!(st, 0, "write {path:?}");
    // SAFETY: `f` was created above and is disposed once.
    unsafe { ExtAudioFileDispose(f) };
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
}

fn import(
    src: &Path,
    pkg: &Path,
    rate: u32,
    depth: BitDepth,
) -> Result<Vec<core_media::import::Imported>, MediaError> {
    import_file(
        &ExtAudioImporter,
        src,
        pkg,
        AudioFormat {
            sample_rate: rate,
            depth,
        },
        &mut |_| {},
        &AtomicBool::new(false),
    )
}

#[test]
fn probe_reads_the_source_format() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("a.wav");
    fixture(&p, Kind::Wav, 44_100.0, 2, 44_100);
    let i = ExtAudioImporter.probe(&p).unwrap();
    assert_eq!(
        (i.sample_rate, i.channels, i.bits, i.frames),
        (44_100.0, 2, 16, 44_100)
    );
    assert_eq!(i.format_name, "lpcm");
}

#[test]
fn importing_44k1_into_a_48k_project_converts() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("in.wav");
    fixture(&src, Kind::Wav, 44_100.0, 2, 44_100);
    let pkg = dir.path().join("p.vizdaw");
    let got = import(&src, &pkg, 48_000, BitDepth::Int24).unwrap();
    assert_eq!(got.len(), 1);
    let i = &got[0];
    assert!(i.length_frames.abs_diff(48_000) <= 1, "{}", i.length_frames);
    let r = CafReader::open(&pkg.join(&i.path)).unwrap();
    assert_eq!(
        (r.info().sample_rate, r.info().channels, r.info().depth),
        (48_000, 2, BitDepth::Int24)
    );
    let mut out = vec![0.0; r.info().frames as usize * 2];
    r.read(0, &mut out, &mut Vec::new()).unwrap();
    // A 0.5 sine has an RMS of 0.3536; the converter keeps it.
    let left: Vec<f32> = out
        .iter()
        .step_by(2)
        .skip(1000)
        .take(40_000)
        .copied()
        .collect();
    assert!((rms(&left) - 0.3536).abs() < 0.005, "{}", rms(&left));
}

/// Every sample of `path` at `rate`, interleaved, by `importer`.
fn decode_at(importer: &dyn MediaImporter, path: &Path, rate: u32) -> Vec<f32> {
    let mut out = Vec::new();
    let mut sink = |c: &[f32]| {
        out.extend_from_slice(c);
        Ok(())
    };
    importer
        .decode(path, rate, &mut sink, &AtomicBool::new(false))
        .unwrap();
    out
}

/// How many frames later than `a` the same 441 Hz sine is in `b`: the peak of
/// their cross-correlation (less than half a period either way), with a
/// parabola through it. The 32 000 frames are whole periods at 44.1 and 48 kHz.
fn later(a: &[f32], b: &[f32]) -> f64 {
    const FROM: usize = 2_000;
    const LAGS: usize = 40;
    let sums: Vec<f64> = (0..=2 * LAGS)
        .map(|lag| {
            let b = &b[FROM + lag - LAGS..];
            a[FROM..FROM + 32_000]
                .iter()
                .zip(b)
                .map(|(x, y)| f64::from(*x) * f64::from(*y))
                .sum()
        })
        .collect();
    let top = (1..2 * LAGS)
        .max_by(|&i, &j| sums[i].total_cmp(&sums[j]))
        .unwrap();
    let (l, m, r) = (sums[top - 1], sums[top], sums[top + 1]);
    top as f64 - LAGS as f64 + 0.5 * (l - r) / (l - 2.0 * m + r)
}

/// Host track H4: what Linux imports at another rate is as long, as loud and
/// in the same place as what the system importer makes here.
#[test]
fn file_importer_agrees_with_the_system() {
    let dir = tempfile::tempdir().unwrap();
    for (from, to) in [(44_100u32, 48_000u32), (48_000, 44_100)] {
        let src = dir.path().join(format!("{from}.wav"));
        fixture(&src, Kind::Wav, f64::from(from), 2, from as usize);
        let system = decode_at(&ExtAudioImporter, &src, to);
        let ours = decode_at(&FileImporter, &src, to);
        assert_eq!(ours.len(), 2 * to as usize);
        assert!(
            (system.len() / 2).abs_diff(ours.len() / 2) <= 1,
            "{from} to {to}: {} and {} frames",
            system.len() / 2,
            ours.len() / 2
        );
        for k in 0..2 {
            let one = |v: &[f32]| -> Vec<f32> { v.iter().skip(k).step_by(2).copied().collect() };
            let (s, o) = (one(&system), one(&ours));
            let level = 20.0 * (rms(&o[2_000..34_000]) / rms(&s[2_000..34_000])).log10();
            let place = later(&s, &o);
            println!("{from} to {to}, channel {k}: {level} dB, {place} frames later");
            assert!(level.abs() < 0.05, "{from} to {to}: {level} dB");
            assert!(place.abs() < 0.5, "{from} to {to}: {place} frames later");
            // A whole period late would look the same above: the starts agree.
            let start = 20.0 * (rms(&o[..50]) / rms(&s[..50])).log10();
            println!("{from} to {to}, channel {k}: the start {start} dB");
            assert!(start.abs() < 1.0, "{from} to {to}: the start {start} dB");
        }
    }
}

#[test]
fn wav_aiff_and_flac_import_sample_for_sample() {
    let dir = tempfile::tempdir().unwrap();
    for (kind, name) in [
        (Kind::Wav, "a.wav"),
        (Kind::Aiff, "a.aiff"),
        (Kind::Flac, "a.flac"),
    ] {
        let src = dir.path().join(name);
        fixture(&src, kind, 48_000.0, 1, 48_000);
        let pkg = dir.path().join(format!("{name}.vizdaw"));
        let got = import(&src, &pkg, 48_000, BitDepth::Float32).unwrap();
        assert_eq!(got[0].length_frames, 48_000, "{name}");
        let r = CafReader::open(&pkg.join(&got[0].path)).unwrap();
        let mut out = vec![0.0; 48_000];
        r.read(0, &mut out, &mut Vec::new()).unwrap();
        for (f, x) in out.iter().enumerate().step_by(997) {
            let want = 0.5 * (2.0 * std::f32::consts::PI * 441.0 * f as f32 / 48_000.0).sin();
            // 16-bit source: within two steps.
            assert!(
                (x - want).abs() <= 2.0 / 32_768.0,
                "{name} frame {f}: {x} vs {want}"
            );
        }
    }
}

#[test]
fn garbage_is_an_error_not_a_crash() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("bad.wav");
    std::fs::write(&p, "RIFF but not really").unwrap();
    assert!(ExtAudioImporter.probe(&p).is_err());
    assert!(import(&p, &dir.path().join("p.vizdaw"), 48_000, BitDepth::Int24).is_err());
    assert!(
        ExtAudioImporter
            .probe(&dir.path().join("missing.wav"))
            .is_err()
    );
}

#[test]
fn decode_stops_when_cancelled() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("long.wav");
    fixture(&src, Kind::Wav, 48_000.0, 2, 480_000);
    let cancel = AtomicBool::new(true);
    let r = ExtAudioImporter.decode(&src, 48_000, &mut |_| Ok(()), &cancel);
    assert_eq!(r, Err(MediaError::Cancelled));
}

/// A 48 kHz stereo float CAF of a ramp, `frames` frames, in `dir`.
fn render_caf(dir: &Path, frames: usize) -> std::path::PathBuf {
    let p = dir.join("render.caf");
    let mut w = core_media::caf::CafWriter::create(
        &p,
        48_000,
        2,
        BitDepth::Float32,
        core_media::caf::WriteMode::Normal,
    )
    .unwrap();
    let data: Vec<f32> = (0..frames)
        .flat_map(|f| {
            let x = ((f % 97) as f32 / 97.0) - 0.5;
            [x * 0.9, -x * 0.5]
        })
        .collect();
    w.write(&data).unwrap();
    w.finish().unwrap();
    p
}

/// Every frame of `path` decoded at 48 kHz by the system reader.
fn decode_all(path: &Path) -> Vec<f32> {
    let mut out = Vec::new();
    ExtAudioImporter
        .decode(
            path,
            48_000,
            &mut |c| {
                out.extend_from_slice(c);
                Ok(())
            },
            &AtomicBool::new(false),
        )
        .unwrap();
    out
}

/// Plan 5f-2 Task 1: the system reader reads every WAV and AIFF VizDAW
/// writes, with its channels, rate, bits and frames, and the samples
/// within one step of the source (exact for float).
#[test]
fn the_system_reader_reads_every_export() {
    use core_media::export::{Container, ExportFormat, export};
    let d = tempfile::tempdir().unwrap();
    let src = render_caf(d.path(), 4800);
    let want = decode_all(&src);
    for (c, depth) in [
        (Container::Wav, BitDepth::Int16),
        (Container::Wav, BitDepth::Int24),
        (Container::Wav, BitDepth::Float32),
        (Container::Aiff, BitDepth::Int16),
        (Container::Aiff, BitDepth::Int24),
        (Container::Aiff, BitDepth::Float32),
    ] {
        let dest = d.path().join(format!("out {depth:?}.{}", c.extension()));
        let f = ExportFormat {
            container: c,
            depth,
            rate: 48_000,
            dither: false,
            dither_stream: 0,
        };
        export(
            &ExtAudioImporter,
            &src,
            &dest,
            &f,
            None,
            false,
            &mut |_| {},
            &AtomicBool::new(false),
        )
        .unwrap();
        let info = ExtAudioImporter.probe(&dest).unwrap();
        assert_eq!(
            (info.channels, info.sample_rate, info.bits, info.frames),
            (2, 48_000.0, depth.bits(), 4800),
            "{c:?} {depth:?}"
        );
        let got = decode_all(&dest);
        let step = match depth {
            BitDepth::Int16 => 1.0 / 32_768.0,
            BitDepth::Int24 => 1.0 / 8_388_608.0,
            BitDepth::Float32 => 0.0,
        };
        assert_eq!(got.len(), want.len());
        for (i, (g, w)) in got.iter().zip(&want).enumerate() {
            assert!(
                (g - w).abs() <= step * 1.01,
                "{c:?} {depth:?} sample {i}: {g} vs {w}"
            );
        }
    }
}

/// Plan 5f-2 Task 1: a rate change goes through ExtAudioFile.
#[test]
fn export_resamples_48k_to_44k1() {
    use core_media::export::{Container, ExportFormat, export};
    let d = tempfile::tempdir().unwrap();
    let src = render_caf(d.path(), 48_000);
    let dest = d.path().join("44k1.wav");
    let f = ExportFormat {
        container: Container::Wav,
        depth: BitDepth::Int24,
        rate: 44_100,
        dither: false,
        dither_stream: 0,
    };
    let e = export(
        &ExtAudioImporter,
        &src,
        &dest,
        &f,
        None,
        false,
        &mut |_| {},
        &AtomicBool::new(false),
    )
    .unwrap();
    assert!(e.frames.abs_diff(44_100) <= 1, "{}", e.frames);
    let info = ExtAudioImporter.probe(&dest).unwrap();
    assert_eq!(info.sample_rate, 44_100.0);
    assert!(info.frames.abs_diff(44_100) <= 1);
}
