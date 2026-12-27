//! The ExtAudioFile importer (plan 5a Task 5): WAV, AIFF, FLAC and M4A
//! fixtures written here, imported into CAF in a project format, and
//! `FileImporter` compared with it (host track H4).
#![cfg(target_os = "macos")]
#![allow(unsafe_code)]

use core_media::MediaError;
use core_media::caf::CafReader;
use core_media::export::{Container, ExportFormat, PcmWriter};
use core_media::import::{FileImporter, MediaImporter, import_file};
use core_model::format::{AudioFormat, BitDepth};
use objc2_audio_toolbox::{
    AudioFileFlags, ExtAudioFileCreateWithURL, ExtAudioFileDispose, ExtAudioFileRef,
    ExtAudioFileSetProperty, ExtAudioFileWrite, kAudioFileAIFFType, kAudioFileFLACType,
    kAudioFileM4AType, kAudioFileWAVEType, kExtAudioFileProperty_ClientDataFormat,
};
use objc2_core_audio_types::{
    AudioBuffer, AudioBufferList, AudioStreamBasicDescription,
    kAppleLosslessFormatFlag_16BitSourceData, kAudioFormatAppleLossless, kAudioFormatFLAC,
    kAudioFormatFlagIsBigEndian, kAudioFormatFlagIsFloat, kAudioFormatFlagIsPacked,
    kAudioFormatFlagIsSignedInteger, kAudioFormatLinearPCM, kAudioFormatMPEG4AAC,
    kAudioFormatMPEG4AAC_HE,
};
use objc2_core_foundation::CFURL;
use platform_macos::media::ExtAudioImporter;
use std::ffi::c_void;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr::NonNull;
use std::sync::atomic::AtomicBool;

#[derive(Debug, Clone, Copy)]
enum Kind {
    Wav,
    Aiff,
    Flac,
    /// M4A: AAC-LC, HE-AAC and ALAC (16-bit source).
    Aac,
    HeAac,
    Alac,
}

/// An M4A's description: `id` with `frames` per packet.
fn m4a(rate: f64, ch: u32, id: u32, flags: u32, frames: u32) -> AudioStreamBasicDescription {
    AudioStreamBasicDescription {
        mSampleRate: rate,
        mFormatID: id,
        mFormatFlags: flags,
        mBytesPerPacket: 0,
        mFramesPerPacket: frames,
        mBytesPerFrame: 0,
        mChannelsPerFrame: ch,
        mBitsPerChannel: 0,
        mReserved: 0,
    }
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
    let data: Vec<f32> = (0..frames * ch as usize)
        .map(|i| {
            let (fr, k) = (i / ch as usize, i % ch as usize);
            0.5 * (2.0 * std::f32::consts::PI * 441.0 * fr as f32 / rate as f32 + k as f32).sin()
        })
        .collect();
    write(path, kind, rate, ch, data);
}

/// Writes `data` (interleaved, `ch` channels) as a `kind` file through the
/// system's own writer and encoders.
fn write(path: &Path, kind: Kind, rate: f64, ch: u32, mut data: Vec<f32>) {
    let frames = data.len() / ch as usize;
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
        Kind::Aac => (
            kAudioFileM4AType,
            m4a(rate, ch, kAudioFormatMPEG4AAC, 0, 1024),
        ),
        Kind::HeAac => (
            kAudioFileM4AType,
            m4a(rate, ch, kAudioFormatMPEG4AAC_HE, 0, 2048),
        ),
        Kind::Alac => (
            kAudioFileM4AType,
            m4a(
                rate,
                ch,
                kAudioFormatAppleLossless,
                kAppleLosslessFormatFlag_16BitSourceData,
                4096,
            ),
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

/// Apple's decoder reads a FLAC only when each frame says its rate, not
/// when the frames leave it to the file's header.
#[test]
fn our_flac_files_read_back_at_any_rate() {
    let dir = tempfile::tempdir().unwrap();
    let wanted: Vec<f32> = (0..10_000)
        .map(|n| (n * 7_919 % 65_536 - 32_768) as f32 / 65_536.0)
        .collect();
    for rate in [
        8_000, 11_025, 12_000, 37_123, 44_100, 64_000, 65_535, 128_000, 192_000, 352_800, 384_000,
    ] {
        for depth in [BitDepth::Int16, BitDepth::Int24] {
            let p = dir.path().join(format!("{rate}-{depth:?}.flac"));
            let format = ExportFormat {
                container: Container::Flac,
                depth,
                rate,
                dither: false,
                dither_stream: 0,
            };
            let mut w = PcmWriter::create(&p, &format, 2).unwrap();
            w.write(&wanted).unwrap();
            w.finish().unwrap();
            let mut got: Vec<f32> = vec![];
            ExtAudioImporter
                .decode(
                    &p,
                    rate,
                    &mut |s| {
                        got.extend_from_slice(s);
                        Ok(())
                    },
                    &AtomicBool::new(false),
                )
                .unwrap_or_else(|e| panic!("{rate} Hz {depth:?}: {e:?}"));
            assert_eq!(got.len(), wanted.len(), "{rate} Hz {depth:?}");
            for (g, w) in got.iter().zip(&wanted) {
                assert!((g - w).abs() <= 1.0 / 32_768.0, "{rate} Hz {depth:?}");
            }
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

/// The box `kind` among the boxes in `within` of `f`.
fn child(f: &[u8], within: std::ops::Range<usize>, kind: &[u8; 4]) -> std::ops::Range<usize> {
    let mut at = within.start;
    while at + 8 <= within.end {
        let size = u32::from_be_bytes(f[at..at + 4].try_into().unwrap()) as usize;
        assert!(size >= 8, "a box of {size} bytes at {at}");
        if &f[at + 4..at + 8] == kind {
            return at..at + size;
        }
        at += size;
    }
    panic!("no {kind:?}");
}

/// The box at `path` from the top of `f`.
fn at_path(f: &[u8], path: &[&[u8; 4]]) -> std::ops::Range<usize> {
    path.iter().fold(0..f.len(), |r, kind| {
        let body = if r.start == 0 && r.end == f.len() {
            r
        } else {
            r.start + 8..r.end
        };
        child(f, body, kind)
    })
}

/// Puts `new` into the box at `path`, after its child `after`, growing every
/// box on the path, and takes the room from the `free` box the system writer
/// leaves after `moov`, so that no sample moves.
fn insert(f: &mut Vec<u8>, path: &[&[u8; 4]], after: &[u8; 4], new: &[u8]) {
    let n = new.len();
    let free = child(f, at_path(f, &[b"moov"]).end..f.len(), b"free");
    let target = at_path(f, path);
    let at = child(f, target.start + 8..target.end, after).end;
    for k in 1..=path.len() {
        let r = at_path(f, &path[..k]);
        let size = u32::from_be_bytes(f[r.start..r.start + 4].try_into().unwrap()) as usize;
        f[r.start..r.start + 4].copy_from_slice(&((size + n) as u32).to_be_bytes());
    }
    let size = free.end - free.start;
    assert!(size >= n + 8, "free box of {size}");
    f[free.start..free.start + 4].copy_from_slice(&((size - n) as u32).to_be_bytes());
    f.drain(free.end - n..free.end);
    f.splice(at..at, new.iter().copied());
}

/// What a case does to the system encoder's M4A before both read it.
#[derive(Debug, Clone, Copy)]
enum Change {
    /// Nothing: its `iTunSMPB` tag.
    None,
    /// The tag hidden (its `udta` made `free`).
    NoTag,
    /// The tag hidden, and an edit list (start, length) added, with a roll
    /// group if `true`.
    Edit(u32, u32, bool),
    /// An edit list with a roll group, and the tag kept.
    EditAndTag(u32, u32),
    /// The tag's length (its field 4) made this, past what the file holds.
    TagLength(u64),
}

fn change(f: &mut Vec<u8>, c: Change) {
    let hide = |f: &mut Vec<u8>| {
        let u = at_path(f, &[b"moov", b"udta"]);
        f[u.start + 4..u.start + 8].copy_from_slice(b"free");
    };
    let edit = |f: &mut Vec<u8>, start: u32, length: u32, roll: bool| {
        let mut elst = vec![0, 0, 0, 28];
        elst.extend_from_slice(b"elst");
        elst.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 1]);
        elst.extend_from_slice(&length.to_be_bytes());
        elst.extend_from_slice(&start.to_be_bytes());
        elst.extend_from_slice(&[0, 1, 0, 0]);
        let edts = [&36u32.to_be_bytes()[..], b"edts", &elst].concat();
        insert(f, &[b"moov", b"trak"], b"tkhd", &edts);
        if roll {
            let mut sgpd = vec![0, 0, 0, 26];
            sgpd.extend_from_slice(b"sgpd\x01\x00\x00\x00roll");
            sgpd.extend_from_slice(&[0, 0, 0, 2, 0, 0, 0, 1, 0xFF, 0xFF]);
            insert(
                f,
                &[b"moov", b"trak", b"mdia", b"minf", b"stbl"],
                b"stco",
                &sgpd,
            );
        }
    };
    match c {
        Change::None => {}
        Change::NoTag => hide(f),
        Change::Edit(start, length, roll) => {
            hide(f);
            edit(f, start, length, roll);
        }
        Change::EditAndTag(start, length) => edit(f, start, length, true),
        Change::TagLength(n) => {
            let at = f
                .windows(16)
                .position(|w| w == b"000000000000BB80")
                .expect("the system encoder's tag says 48 000 frames");
            f[at..at + 16].copy_from_slice(format!("{n:016X}").as_bytes());
        }
    }
}

/// The frame of the largest magnitude.
fn peak(v: &[f32]) -> usize {
    (0..v.len())
        .max_by(|&a, &b| v[a].abs().total_cmp(&v[b].abs()))
        .unwrap()
}

/// Host track H4, Task 5: an M4A from the system's encoders lands where the
/// system importer puts it, whatever its tag or edit list says (preflight F6
/// and the measurements in the Task 5 report): an impulse at 20 000 of
/// 48 000 frames, mono. ALAC is bit-exact.
#[test]
fn m4a_lands_where_the_system_puts_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut impulse = vec![0.0f32; 48_000];
    impulse[20_000] = 0.5;
    let cases = [
        (Kind::Aac, Change::None),
        (Kind::Aac, Change::NoTag),
        (Kind::Aac, Change::Edit(1_000, 30_000, true)),
        (Kind::Aac, Change::Edit(1_024, 30_000, true)),
        (Kind::Aac, Change::Edit(1_000, 30_000, false)),
        (Kind::Aac, Change::EditAndTag(1_000, 30_000)),
        (Kind::Aac, Change::TagLength(60_000)),
        (Kind::Alac, Change::TagLength(60_000)),
        (Kind::Alac, Change::None),
        (Kind::Alac, Change::NoTag),
        (Kind::Alac, Change::Edit(1_000, 30_000, true)),
        (Kind::Alac, Change::Edit(1_000, 30_000, false)),
    ];
    for (k, (kind, c)) in cases.into_iter().enumerate() {
        let src = dir.path().join(format!("{k}.m4a"));
        write(&src, kind, 48_000.0, 1, impulse.clone());
        let mut bytes = std::fs::read(&src).unwrap();
        change(&mut bytes, c);
        std::fs::write(&src, &bytes).unwrap();
        let system = decode_at(&ExtAudioImporter, &src, 48_000);
        let ours = decode_at(&FileImporter, &src, 48_000);
        let (ps, po) = (peak(&system), peak(&ours));
        println!(
            "{kind:?} {c:?}: the system {} frames (its probe {}), peak at {ps}; ours {} frames, peak at {po}",
            system.len(),
            ExtAudioImporter.probe(&src).unwrap().frames,
            ours.len()
        );
        assert!(
            system.len().abs_diff(ours.len()) <= 1,
            "{kind:?} {c:?}: lengths"
        );
        assert!(ps.abs_diff(po) <= 2, "{kind:?} {c:?}: peaks");
        assert_eq!(
            FileImporter.probe(&src).unwrap().frames,
            ours.len() as u64,
            "{kind:?} {c:?}: probe"
        );
        if matches!(kind, Kind::Alac) {
            assert!(system == ours, "{c:?}: ALAC isn't bit-exact");
        }
    }
    // An M4A behind an ID3v2 tag: the system refuses it, and so does this
    // importer, saying why (Task 4 fix round 2).
    for kind in [Kind::Aac, Kind::Alac] {
        let src = dir.path().join("tagged.m4a");
        write(&src, kind, 48_000.0, 1, impulse.clone());
        let mut bytes = b"ID3\x04\x00\x00\x00\x00\x00\x0A".to_vec();
        bytes.extend_from_slice(&[0; 10]);
        bytes.extend(std::fs::read(&src).unwrap());
        std::fs::write(&src, &bytes).unwrap();
        assert!(ExtAudioImporter.probe(&src).is_err(), "{kind:?}");
        let want = format!(
            "unsupported audio: {}: an M4A with an ID3 tag in front isn't read",
            src.display()
        );
        assert_eq!(FileImporter.probe(&src).unwrap_err().to_string(), want);
    }
    // HE-AAC: refused here, never read as its lower half (F4).
    let src = dir.path().join("he.m4a");
    write(&src, Kind::HeAac, 48_000.0, 1, impulse);
    let want = format!("unsupported audio: {}: only AAC-LC is read", src.display());
    assert_eq!(FileImporter.probe(&src).unwrap_err().to_string(), want);
}
