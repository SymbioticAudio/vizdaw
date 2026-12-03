//! AIFF, FLAC, MP3 and M4A through `FileImporter` (host track H4, Task 4):
//! every decoded file arrives whole, in place and at its level, or is refused
//! with a sentence; the content decides, never the name.

mod common;

use common::{
    CountingAlloc, SILENT_AAC, aiff16, flac, flac_at, is_tone, m4a, measure, mp3_frame, scaled,
    sine,
};
use core_media::MediaError;
use core_media::caf::CafReader;
use core_media::export::{Container, ExportFormat, PcmWriter};
use core_media::import::{
    FileImporter, INCOMING_DIR, Imported, MEDIA_DIR, MediaImporter, import_file,
};
use core_model::format::{AudioFormat, BitDepth};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[global_allocator]
static ALLOC: CountingAlloc = CountingAlloc;

const KIND: &str = "this kind of audio file isn't read on this system; WAV, AIFF, FLAC, MP3 \
                    and M4A (AAC or ALAC) are";
const CAF: &str = "only VizDAW's own CAF files are read on this system";

fn import_at(src: &Path, pkg: &Path, rate: u32) -> Result<Vec<Imported>, MediaError> {
    let format = AudioFormat {
        sample_rate: rate,
        depth: BitDepth::Float32,
    };
    import_file(
        &FileImporter,
        src,
        pkg,
        format,
        &mut |_| {},
        &AtomicBool::new(false),
    )
}

fn go(src: &Path, pkg: &Path) -> Result<Vec<Imported>, MediaError> {
    import_at(src, pkg, 48_000)
}

fn samples(pkg: &Path, i: &Imported) -> Vec<f32> {
    let r = CafReader::open(&pkg.join(&i.path)).unwrap();
    let mut out = vec![0.0; r.info().frames as usize * usize::from(r.info().channels)];
    let n = r.read(0, &mut out, &mut Vec::new()).unwrap();
    assert_eq!(n as u64, r.info().frames);
    out
}

/// Everything `FileImporter` decodes from `path` at `rate`.
fn decoded(path: &Path, rate: u32) -> Result<Vec<f32>, MediaError> {
    let mut out = Vec::new();
    let n = FileImporter.decode(
        path,
        rate,
        &mut |c| {
            out.extend_from_slice(c);
            Ok(())
        },
        &AtomicBool::new(false),
    )?;
    let info = FileImporter.probe(path)?;
    assert_eq!(out.len() as u64, n * u64::from(info.channels));
    Ok(out)
}

fn media_is_empty(pkg: &Path) {
    for d in [MEDIA_DIR, INCOMING_DIR] {
        let n = std::fs::read_dir(pkg.join(d))
            .map(|r| {
                r.filter_map(|e| e.ok())
                    .filter(|e| e.path().is_file())
                    .count()
            })
            .unwrap_or(0);
        assert_eq!(n, 0, "{d} holds files");
    }
}

/// `bytes` written to `name` in `dir`.
fn file(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, bytes).unwrap();
    p
}

/// The message `Unsupported` gives for `path`.
fn refusal(path: &Path, why: &str) -> String {
    format!("unsupported audio: {}: {why}", path.display())
}

/// 16-bit samples of a pattern that reaches both ends.
fn pattern(n: usize) -> Vec<i16> {
    (0..n)
        .map(|i| match i % 7 {
            0 => i16::MIN,
            1 => i16::MAX,
            _ => ((i * 7919) % 65_536) as i32 as i16,
        })
        .collect()
}

#[test]
fn our_own_aiffs_read_back() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = dir.path().join("pkg");
    for (depth, bits) in [
        (BitDepth::Int16, 16),
        (BitDepth::Int24, 24),
        (BitDepth::Float32, 32),
    ] {
        let full = match depth {
            BitDepth::Int16 => 32_768.0,
            BitDepth::Int24 => 8_388_608.0,
            _ => 1.0,
        };
        // Values each depth holds exactly, in both channels.
        let wanted: Vec<f32> = (0..2_000)
            .map(|i| {
                if full == 1.0 {
                    ((i as f32) * 0.013).sin() * 0.9
                } else {
                    ((i * 37 % 2_001) as f32 - 1_000.0) / full
                }
            })
            .collect();
        let src = dir.path().join(format!("x{bits}.aif"));
        let fmt = ExportFormat {
            container: Container::Aiff,
            depth,
            rate: 48_000,
            dither: false,
            dither_stream: 0,
        };
        let mut w = PcmWriter::create(&src, &fmt, 2).unwrap();
        w.write(&wanted).unwrap();
        w.finish().unwrap();
        let info = FileImporter.probe(&src).unwrap();
        assert_eq!(info.format_name, "AIFF");
        assert_eq!(
            (info.sample_rate, info.bits, info.channels, info.frames),
            (48_000.0, bits, 2, 1_000)
        );
        let got = go(&src, &pkg).unwrap();
        assert_eq!(got[0].length_frames, 1_000);
        assert!(samples(&pkg, &got[0]) == wanted, "{depth:?}");
    }
}

#[test]
fn a_flac_reads_bit_for_bit() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = dir.path().join("pkg");
    let wanted = pattern(10_000);
    let exact: Vec<f32> = wanted.iter().map(|s| f32::from(*s) / 32_768.0).collect();
    for (name, total) in [("a.flac", 10_000), ("b.flac", 0)] {
        let src = file(dir.path(), name, &flac(&wanted, total));
        let info = FileImporter.probe(&src).unwrap();
        assert_eq!(info.format_name, "FLAC");
        assert_eq!(
            (info.sample_rate, info.bits, info.channels, info.frames),
            (48_000.0, 16, 1, total)
        );
        let got = go(&src, &pkg).unwrap();
        assert_eq!(got[0].length_frames, 10_000, "{name}");
        assert!(samples(&pkg, &got[0]) == exact, "{name}");
    }
}

#[test]
fn an_mp3_of_silence_has_its_length() {
    let dir = tempfile::tempdir().unwrap();
    let src = file(dir.path(), "x.mp3", &mp3_frame(9).repeat(40));
    assert_eq!(mp3_frame(9).len(), 417);
    let info = FileImporter.probe(&src).unwrap();
    assert_eq!(info.format_name, "MP3");
    assert_eq!(
        (info.sample_rate, info.bits, info.channels, info.frames),
        (44_100.0, 0, 2, 40 * 1152)
    );
    let got = decoded(&src, 44_100).unwrap();
    assert_eq!(got.len(), 2 * 40 * 1152);
    assert!(got.iter().all(|v| *v == 0.0));
}

/// F1: with no length tag the library guesses the length from the first
/// packets; the packets are counted instead, so nothing is cut.
#[test]
fn an_mp3_without_a_length_tag_is_counted() {
    let dir = tempfile::tempdir().unwrap();
    let mut bytes = mp3_frame(14).repeat(20);
    bytes.extend(mp3_frame(1).repeat(200));
    let src = file(dir.path(), "x.mp3", &bytes);
    assert_eq!(FileImporter.probe(&src).unwrap().frames, 220 * 1152);
    assert_eq!(decoded(&src, 44_100).unwrap().len(), 2 * 220 * 1152);
}

/// Ruling 8 and F7: an MP3 packet that fails to decode is silence of its
/// length before the first good one, refuses the file when a good one
/// follows, and is left out at the end.
#[test]
fn a_bad_mp3_frame_is_silence_damage_or_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let good = mp3_frame(9);
    // Scale factors of 74 bits in a granule that says it has none.
    let mut bad = good.clone();
    bad[4 + 6] = 0x78;
    let src = file(
        dir.path(),
        "a.mp3",
        &[bad.clone(), good.repeat(39)].concat(),
    );
    assert_eq!(decoded(&src, 44_100).unwrap().len(), 2 * 40 * 1152);
    let src = file(
        dir.path(),
        "b.mp3",
        &[good.repeat(20), bad.clone(), good.repeat(19)].concat(),
    );
    // 20 frames, less the decoder's delay, are 0.51 s.
    let e = decoded(&src, 44_100).unwrap_err();
    assert_eq!(
        e,
        MediaError::Unsupported(format!("{}: damaged 0.5 s in", src.display()))
    );
    let src = file(dir.path(), "c.mp3", &[good.repeat(39), bad].concat());
    assert_eq!(decoded(&src, 44_100).unwrap().len(), 2 * 39 * 1152);
}

/// Whether `lame` runs here; without it the test is skipped, unless
/// `VIZDAW_REQUIRE_LAME` is `1` (CI on Linux).
fn lame() -> bool {
    let found = std::process::Command::new("lame")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !found {
        assert!(
            std::env::var("VIZDAW_REQUIRE_LAME").as_deref() != Ok("1"),
            "lame is required here (VIZDAW_REQUIRE_LAME=1) but doesn't run"
        );
        println!("lame isn't on PATH: skipped");
    }
    found
}

/// An encoder's MP3: with its tag the delay and padding come off; without it
/// (`-t`) the length is the packets' and 529 frames come off the start, as
/// the system importer does (F6).
#[test]
fn a_real_mp3_lands_in_place() {
    if !lame() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let mut pcm = vec![0i16; 44_100];
    pcm[20_000] = 16_384;
    let data: Vec<u8> = pcm.iter().flat_map(|s| s.to_le_bytes()).collect();
    let wav = file(
        dir.path(),
        "in.wav",
        &common::wav(&common::plain(1, 1, 44_100, 16), &[], &data),
    );
    for (flags, frames, place) in [(&[][..], None, 20_000), (&["-t"][..], Some(46_080), 20_576)] {
        let mp3 = dir.path().join("out.mp3");
        let status = std::process::Command::new("lame")
            .args(["--silent", "-b", "192"])
            .args(flags)
            .arg(&wav)
            .arg(&mp3)
            .status()
            .unwrap();
        assert!(status.success());
        let got = decoded(&mp3, 44_100).unwrap();
        let peak = (0..got.len())
            .max_by(|&a, &b| got[a].abs().total_cmp(&got[b].abs()))
            .unwrap();
        println!("{flags:?}: {} frames, peak at {peak}", got.len());
        match frames {
            None => assert!(got.len().abs_diff(44_100) <= 1, "{} frames", got.len()),
            Some(n) => assert_eq!(got.len(), n),
        }
        assert!(peak.abs_diff(place) <= 2, "{flags:?}: peak at {peak}");
        assert_eq!(FileImporter.probe(&mp3).unwrap().frames, got.len() as u64);
    }
}

#[test]
fn other_kinds_say_what_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = dir.path().join("pkg");
    // A CAF of compressed audio: not one of VizDAW's.
    let mut caf = b"caff\x00\x01\x00\x00desc".to_vec();
    caf.extend_from_slice(&32u64.to_be_bytes());
    caf.extend_from_slice(&48_000f64.to_be_bytes());
    caf.extend_from_slice(b"aac ");
    caf.extend_from_slice(&[0; 20]);
    caf.extend_from_slice(b"data");
    caf.extend_from_slice(&(-1i64).to_be_bytes());
    caf.extend_from_slice(&[0; 100]);
    let mut adts = vec![0xFF, 0xF1, 0x4C, 0x80, 0x01, 0x3F, 0xFC];
    adts.extend_from_slice(&[0; 32]);
    for (name, bytes, why) in [
        ("a.ogg", b"OggS\0\x02\0\0\0\0\0\0\0\0".to_vec(), KIND),
        ("b.png", b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec(), KIND),
        ("c.wav", b"abc".to_vec(), KIND),
        ("d.aac", adts, KIND),
        ("e.caf", caf, CAF),
    ] {
        let p = file(dir.path(), name, &bytes);
        let want = refusal(&p, why);
        assert_eq!(go(&p, &pkg).unwrap_err().to_string(), want);
        assert_eq!(FileImporter.probe(&p).unwrap_err().to_string(), want);
        media_is_empty(&pkg);
    }
}

/// Ten frames of 4096 at 48 kHz, of a pattern.
fn ten_frames() -> Vec<u8> {
    flac(&pattern(40_960), 40_960)
}

/// Where FLAC frame `k` of [`ten_frames`] starts: after the marker and
/// STREAMINFO, frames of a 7-byte header, 4096 samples and a CRC.
fn frame_start(k: usize) -> usize {
    42 + k * (7 + 2 * 4096 + 2)
}

/// F2: the parser drops a frame whose CRC fails; the gap it leaves refuses
/// the file instead of moving the rest earlier.
#[test]
fn a_damaged_middle_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = dir.path().join("pkg");
    let mut bytes = ten_frames();
    let at = frame_start(4) + 3_000;
    bytes[at] ^= 0x10;
    let src = file(dir.path(), "x.flac", &bytes);
    let e = go(&src, &pkg).unwrap_err();
    assert_eq!(e.to_string(), refusal(&src, "damaged 0.3 s in"));
    media_is_empty(&pkg);
    // A lost first frame is a gap too.
    let mut bytes = ten_frames();
    let (a, b) = (frame_start(0), frame_start(1));
    bytes.drain(a..b);
    let src = file(dir.path(), "y.flac", &bytes);
    let e = go(&src, &pkg).unwrap_err();
    assert_eq!(e.to_string(), refusal(&src, "damaged 0.0 s in"));
    media_is_empty(&pkg);
}

#[test]
fn a_cut_file_keeps_what_it_has() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = dir.path().join("pkg");
    let mut bytes = ten_frames();
    bytes.truncate(frame_start(6) + 3_000);
    let src = file(dir.path(), "x.flac", &bytes);
    let got = go(&src, &pkg).unwrap();
    assert_eq!(got[0].length_frames, 6 * 4096);
    let exact: Vec<f32> = pattern(6 * 4096)
        .iter()
        .map(|s| f32::from(*s) / 32_768.0)
        .collect();
    assert!(samples(&pkg, &got[0]) == exact);
}

#[test]
fn a_compressed_file_converts_too() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = dir.path().join("pkg");
    let tone: Vec<i16> = sine(0.5, 441.0, 44_100, 44_100)
        .iter()
        .map(|v| (v * 32_768.0).round() as i16)
        .collect();
    let src = file(dir.path(), "x.flac", &flac_at(44_100, &tone, 44_100));
    let got = go(&src, &pkg).unwrap();
    assert_eq!(got[0].length_frames, scaled(44_100, 44_100, 48_000));
    is_tone(&samples(&pkg, &got[0]), 1, 0, 48_000, 0.5);
}

/// The configuration of an AAC-LC encoder that says, after the LC part, that
/// there is no SBR (F4): it is read.
const LC: [u8; 5] = [0x11, 0x88, 0x56, 0xE5, 0x00];

/// F6: an AAC M4A with neither an edit list nor a tag loses the 2112 frames
/// the system importer leaves out.
#[test]
fn an_aac_m4a_leaves_its_priming_out() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = dir.path().join("pkg");
    let src = file(
        dir.path(),
        "x.m4a",
        &m4a(&LC, 1, 48_000, &vec![SILENT_AAC.to_vec(); 10]),
    );
    let info = FileImporter.probe(&src).unwrap();
    assert_eq!(info.format_name, "AAC");
    assert_eq!(
        (info.sample_rate, info.bits, info.channels, info.frames),
        (48_000.0, 0, 1, 10 * 1024 - 2112)
    );
    let got = go(&src, &pkg).unwrap();
    assert_eq!(got[0].length_frames, 10 * 1024 - 2112);
    assert!(samples(&pkg, &got[0]).iter().all(|v| *v == 0.0));
}

/// F5: a sample entry can't hold 96 000 Hz; the rate is the decoder's, from
/// the configuration, and the length comes from the time scale.
#[test]
fn a_96_khz_m4a_keeps_its_rate() {
    let dir = tempfile::tempdir().unwrap();
    // LC, 96 kHz (index 0), mono.
    let src = file(
        dir.path(),
        "x.m4a",
        &m4a(&[0x10, 0x08], 1, 96_000, &vec![SILENT_AAC.to_vec(); 10]),
    );
    let info = FileImporter.probe(&src).unwrap();
    assert_eq!(
        (info.sample_rate, info.frames),
        (96_000.0, 10 * 1024 - 2112)
    );
    assert_eq!(decoded(&src, 96_000).unwrap().len(), 10 * 1024 - 2112);
}

/// F4: HE-AAC said as LC with an SBR extension after it, or as its own
/// object type, is refused, never read as its lower half.
#[test]
fn an_he_aac_m4a_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = dir.path().join("pkg");
    for (name, config) in [
        ("a.m4a", &[0x13, 0x08, 0x56, 0xE5, 0x98, 0x80][..]),
        ("b.m4a", &[0x2B, 0x09, 0x88][..]),
    ] {
        let src = file(
            dir.path(),
            name,
            &m4a(config, 1, 24_000, &vec![SILENT_AAC.to_vec(); 4]),
        );
        let want = refusal(&src, "only AAC-LC is read");
        assert_eq!(FileImporter.probe(&src).unwrap_err().to_string(), want);
        assert_eq!(go(&src, &pkg).unwrap_err().to_string(), want);
        media_is_empty(&pkg);
    }
}

/// F8: wider M4A files would come in another channel order here.
#[test]
fn a_wide_m4a_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = dir.path().join("pkg");
    // LC, 48 kHz, channel configuration 6 (5.1).
    let src = file(
        dir.path(),
        "x.m4a",
        &m4a(&[0x11, 0xB0], 6, 48_000, &vec![SILENT_AAC.to_vec(); 4]),
    );
    let want = refusal(
        &src,
        "an M4A with 6 channels isn't read on this system; mono and stereo are",
    );
    assert_eq!(FileImporter.probe(&src).unwrap_err().to_string(), want);
    assert_eq!(go(&src, &pkg).unwrap_err().to_string(), want);
    media_is_empty(&pkg);
}

/// F14: the channel count is checked before a decoder is made for it.
#[test]
fn a_file_with_65_channels_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let src = file(dir.path(), "x.aif", &aiff16(65, 10, &[0; 65 * 10 * 2]));
    let want = refusal(&src, "65 channels (1 to 64 are read)");
    assert_eq!(FileImporter.probe(&src).unwrap_err().to_string(), want);
    // Refused before a decoder takes room for them.
    let src = file(dir.path(), "z.aif", &aiff16(30_000, 10, &[0; 1_000]));
    let (r, seen) = measure(|| FileImporter.probe(&src));
    let want = refusal(&src, "30000 channels (1 to 64 are read)");
    assert_eq!(r.unwrap_err().to_string(), want);
    assert!(seen.peak < 4 << 20, "peak {} bytes", seen.peak);
    // From 32 768 the reader's frame size overflows: a panic in a debug
    // build (caught: damaged), a wrap in release (then refused as above).
    let src = file(dir.path(), "w.aif", &aiff16(u16::MAX, 10, &[0; 1_000]));
    assert!(matches!(
        FileImporter.probe(&src),
        Err(MediaError::Unsupported(_))
    ));
    // 64 are read.
    let src = file(dir.path(), "y.aif", &aiff16(64, 10, &[0; 64 * 10 * 2]));
    assert_eq!(FileImporter.probe(&src).unwrap().channels, 64);
    assert_eq!(decoded(&src, 48_000).unwrap().len(), 64 * 10);
}

/// F9: the sink's own errors come back as they are, never as damage.
#[test]
fn the_sinks_error_comes_back_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let srcs = [
        file(dir.path(), "x.flac", &ten_frames()),
        file(dir.path(), "x.mp3", &mp3_frame(9).repeat(40)),
    ];
    for src in &srcs {
        for rate in [48_000, 44_100, 96_000] {
            let mut calls = 0;
            let e = FileImporter.decode(
                src,
                rate,
                &mut |_| {
                    calls += 1;
                    if calls == 3 {
                        Err(MediaError::Refused("no room".into()))
                    } else {
                        Ok(())
                    }
                },
                &AtomicBool::new(false),
            );
            assert_eq!(e, Err(MediaError::Refused("no room".into())), "{src:?}");
        }
    }
}

/// F9: a cancel stops a decode while the demuxer looks through a gigabyte for
/// its next frame, inside one call.
#[test]
fn a_cancel_stops_a_long_scan() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("x.mp3");
    std::fs::write(&src, mp3_frame(9).repeat(4)).unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&src)
        .unwrap()
        .set_len(4 << 30)
        .unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let setter = {
        let cancel = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            cancel.store(true, Ordering::Relaxed);
        })
    };
    let t = Instant::now();
    let r = FileImporter.decode(&src, 44_100, &mut |_| Ok(()), &cancel);
    let took = t.elapsed();
    setter.join().unwrap();
    println!("stopped after {took:?}");
    assert_eq!(r, Err(MediaError::Cancelled));
    assert!(took < Duration::from_secs(2), "took {took:?}");
}

/// Review Focus 5: a panic in the decode (here the sink's) is a refusal of
/// the file, with the time it reached.
#[test]
fn a_panic_is_a_refusal() {
    let dir = tempfile::tempdir().unwrap();
    let src = file(dir.path(), "x.flac", &ten_frames());
    let mut calls = 0;
    let e = FileImporter.decode(
        &src,
        48_000,
        &mut |_| {
            calls += 1;
            assert!(calls < 4, "the sink gives up");
            Ok(())
        },
        &AtomicBool::new(false),
    );
    let want = format!("{}: damaged 0.3 s in", src.display());
    assert_eq!(e, Err(MediaError::Unsupported(want)));
}
