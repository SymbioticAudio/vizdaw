//! AIFF, FLAC, MP3 and M4A through `FileImporter` (host track H4, Task 4):
//! every decoded file arrives whole, in place and at its level, or is refused
//! with a sentence; the content decides, never the name.

mod common;

use common::{
    Codec, CountingAlloc, SILENT_AAC, Said, aiff16, alac_m4a, flac, flac_at, is_tone, m4a, measure,
    mp3_frame, mp3_frame_at, mp4, nested_chaps, scaled, sine, smpb,
};
use core_media::MediaError;
use core_media::caf::CafReader;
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

/// Task 4 review I1: two MP3s joined, the second at another rate. Its
/// frames all fail to decode, a run far longer than a tag at the end, so the
/// file is refused, not cut after the first. Two failed frames or under
/// 4 KiB at the end are still left out (F7).
#[test]
fn an_mp3_that_changes_rate_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = dir.path().join("pkg");
    let first = mp3_frame(9).repeat(20);
    for (name, rest) in [
        ("a.mp3", mp3_frame_at(48_000, 9).repeat(20)),
        ("b.mp3", mp3_frame_at(48_000, 14).repeat(5)),
    ] {
        let src = file(dir.path(), name, &[first.clone(), rest].concat());
        // 20 frames, less the decoder's delay: 22 511 at 44.1 kHz, 0.51 s.
        let want = refusal(&src, "damaged 0.5 s in");
        assert_eq!(decoded(&src, 44_100).unwrap_err().to_string(), want);
        assert_eq!(go(&src, &pkg).unwrap_err().to_string(), want);
        media_is_empty(&pkg);
    }
    // Two of them, or a short tail of 3 under 4 KiB: left out.
    for (name, rest) in [
        ("c.mp3", mp3_frame_at(48_000, 14).repeat(2)),
        ("d.mp3", mp3_frame_at(48_000, 1).repeat(3)),
    ] {
        let src = file(dir.path(), name, &[first.clone(), rest].concat());
        assert_eq!(
            decoded(&src, 44_100).unwrap().len(),
            2 * 20 * 1152,
            "{name}"
        );
    }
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

/// Final review M-1: a 96 kHz AAC whose sample entry and time scale both say
/// 48 000, with true timing (512 ticks a packet), keeps its whole length: the
/// library's frame count is in the entry's rate, not the decoder's.
#[test]
fn an_m4a_whose_decoder_runs_at_another_rate_keeps_its_length() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = dir.path().join("pkg");
    let packets: Vec<(Vec<u8>, u32)> = (0..10).map(|_| (SILENT_AAC.to_vec(), 512)).collect();
    // LC, 96 kHz (index 0), mono.
    let src = file(
        dir.path(),
        "x.m4a",
        &mp4(
            Codec::Aac(&[0x10, 0x08]),
            1,
            48_000,
            &packets,
            &Said::default(),
        ),
    );
    let info = FileImporter.probe(&src).unwrap();
    assert_eq!(
        (info.sample_rate, info.frames),
        (96_000.0, 10 * 1024 - 2112)
    );
    assert_eq!(decoded(&src, 96_000).unwrap().len(), 10 * 1024 - 2112);
    let got = import_at(&src, &pkg, 96_000).unwrap();
    assert_eq!(got[0].length_frames, 10 * 1024 - 2112);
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

/// Task 5: what the file says of its start and length, as ALAC frames of
/// [`pattern`] (sample-exact) at `rate`: (skip, frames) for each `said`.
#[track_caller]
fn alac_reads_as(dir: &Path, rate: u32, said: &Said, skip: usize, frames: usize) {
    let all = pattern(9_192);
    let src = file(dir, "x.m4a", &alac_m4a(&all, rate, said));
    let exact: Vec<f32> = all[skip..skip + frames]
        .iter()
        .map(|s| f32::from(*s) / 32_768.0)
        .collect();
    let info = FileImporter.probe(&src).unwrap();
    assert_eq!(info.format_name, "ALAC");
    assert_eq!(info.frames, frames as u64, "{said:?}");
    let got = decoded(&src, rate).unwrap();
    assert_eq!(got.len(), frames, "{said:?}");
    assert!(got == exact, "{said:?}: not the frames from {skip}");
}

/// An AAC M4A of ten silent packets saying `said`: the frames read.
fn aac_frames(dir: &Path, said: &Said) -> (u64, usize) {
    let packets: Vec<(Vec<u8>, u32)> = (0..10).map(|_| (SILENT_AAC.to_vec(), 1024)).collect();
    let src = file(
        dir,
        "x.m4a",
        &mp4(Codec::Aac(&LC), 1, 48_000, &packets, said),
    );
    let probed = FileImporter.probe(&src).unwrap().frames;
    (probed, decoded(&src, 48_000).unwrap().len())
}

fn edits(version: u8, entries: &[(u64, i64)]) -> Option<(u8, Vec<(u64, i64)>)> {
    Some((version, entries.to_vec()))
}

/// What the system importer measured (F6 and Task 5): one real edit gives the
/// start and length, rounded down, when a roll group says the track rolls
/// back; empty edits don't count, a duration of 0 runs to the end, and an
/// edit list wins over the tag. Without that roll group the edit list is
/// nothing.
#[test]
fn the_edit_list_gives_skip_and_length() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let roll = Some(vec![-1]);
    let said = |e, roll: &Option<Vec<i16>>| Said {
        edits: e,
        roll: roll.clone(),
        ..Said::default()
    };
    alac_reads_as(
        d,
        48_000,
        &said(edits(0, &[(5_000, 1_000)]), &roll),
        1_000,
        5_000,
    );
    alac_reads_as(
        d,
        48_000,
        &said(edits(1, &[(100, -1), (0, 700)]), &roll),
        700,
        8_492,
    );
    // An encoder that primes 1024 frames: the edit list is the only trim, so
    // the audio lands in place, not 1088 frames early (Task 4 review).
    alac_reads_as(
        d,
        48_000,
        &said(edits(0, &[(5_000, 1_024)]), &roll),
        1_024,
        5_000,
    );
    alac_reads_as(
        d,
        48_000,
        &said(edits(0, &[(9_000, 1_000)]), &roll),
        1_000,
        8_192,
    );
    alac_reads_as(
        d,
        48_000,
        &said(edits(0, &[(5_000, 1_000)]), &Some(vec![])),
        1_000,
        5_000,
    );
    // 105 ms at 44.1 kHz are 4630.5 frames.
    let ms = Said {
        movie_scale: Some(1_000),
        ..said(edits(0, &[(105, 300)]), &roll)
    };
    alac_reads_as(d, 44_100, &ms, 300, 4_630);
    // The edit list wins over the tag.
    let both = Said {
        tag: Some(smpb(10, 0, 100)),
        ..said(edits(0, &[(5_000, 1_000)]), &roll)
    };
    alac_reads_as(d, 48_000, &both, 1_000, 5_000);
    // No roll group, or one that doesn't roll back: the edit list is nothing.
    for roll in [None, Some(vec![0]), Some(vec![1])] {
        alac_reads_as(
            d,
            48_000,
            &said(edits(0, &[(5_000, 1_000)]), &roll),
            0,
            9_192,
        );
    }
    // AAC: the same, and without the roll group its usual 2112 frames.
    let (probed, got) = aac_frames(d, &said(edits(0, &[(6_000, 1_024)]), &roll));
    assert_eq!((probed, got), (6_000, 6_000));
    let (probed, got) = aac_frames(d, &said(edits(0, &[(6_000, 1_024)]), &None));
    assert_eq!((probed, got), (10 * 1024 - 2112, 10 * 1024 - 2112));
}

/// Without an edit list that counts, the `iTunSMPB` tag gives the start
/// (field 2) and the length (field 4); a length of 0, or a tag that isn't
/// hex, says nothing.
#[test]
fn the_tag_stands_in() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let tag = |t: String| Said {
        tag: Some(t),
        ..Said::default()
    };
    alac_reads_as(d, 48_000, &tag(smpb(1_000, 0, 5_000)), 1_000, 5_000);
    alac_reads_as(d, 48_000, &tag(smpb(1_000, 3_000, 5_000)), 1_000, 5_000);
    alac_reads_as(d, 48_000, &tag(smpb(1_000, 0, 0)), 0, 9_192);
    alac_reads_as(d, 48_000, &tag(" 0 zz 0 10".into()), 0, 9_192);
    // An edit list without a roll group doesn't hide the tag.
    let no_roll = Said {
        edits: edits(0, &[(5_000, 1_000)]),
        ..tag(smpb(700, 0, 2_000))
    };
    alac_reads_as(d, 48_000, &no_roll, 700, 2_000);
    // A length past the end: what is there.
    alac_reads_as(d, 48_000, &tag(smpb(1_000, 0, 50_000)), 1_000, 8_192);
    // AAC: the system encoder's own numbers, and others.
    assert_eq!(aac_frames(d, &tag(smpb(2_112, 64, 8_000))), (8_000, 8_000));
    assert_eq!(aac_frames(d, &tag(smpb(1_024, 0, 9_000))), (9_000, 9_000));
    assert_eq!(
        aac_frames(d, &tag(smpb(2_112, 0, 0))),
        (10 * 1024 - 2112, 10 * 1024 - 2112)
    );
}

/// The system importer plays only the first of two real edits; here such a
/// file is refused rather than cut. Without a roll group the edits are
/// nothing, there as here.
#[test]
fn two_edits_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = dir.path().join("pkg");
    let two = edits(0, &[(500, 1_000), (100, -1), (500, 3_000)]);
    let said = Said {
        edits: two.clone(),
        roll: Some(vec![-1]),
        ..Said::default()
    };
    let src = file(
        dir.path(),
        "x.m4a",
        &alac_m4a(&pattern(9_192), 48_000, &said),
    );
    let want = refusal(&src, "an edited M4A isn't read");
    assert_eq!(FileImporter.probe(&src).unwrap_err().to_string(), want);
    assert_eq!(go(&src, &pkg).unwrap_err().to_string(), want);
    media_is_empty(&pkg);
    let said = Said {
        edits: two,
        ..Said::default()
    };
    alac_reads_as(dir.path(), 48_000, &said, 0, 9_192);
}

/// Box sizes that point nowhere, or at themselves: each file is read or
/// refused within a second, and never gives more than its probe says.
#[test]
fn odd_boxes_never_hang() {
    let dir = tempfile::tempdir().unwrap();
    let size = |n: u32, kind: &[u8; 4], rest: &[u8]| -> Vec<u8> {
        [&n.to_be_bytes()[..], kind, rest].concat()
    };
    let odd = [
        size(0, b"free", &[]),
        size(1, b"free", &8u64.to_be_bytes()),
        size(1, b"udta", &(u64::MAX / 2).to_be_bytes()),
        size(7, b"meta", &[]),
    ];
    let edited = Said {
        edits: edits(0, &[(5_000, 1_000)]),
        roll: Some(vec![-1]),
        tag: Some(smpb(10, 0, 100)),
        ..Said::default()
    };
    let samples = pattern(9_192);
    let mut files: Vec<Vec<u8>> = Vec::new();
    // A `moov` in itself, a thousand deep, after a type that says M4A.
    let mut nested = common::iso_box(b"moov", &[]);
    for _ in 0..1_000 {
        nested = common::iso_box(b"moov", &nested);
    }
    files.push([common::iso_box(b"ftyp", b"M4A \0\0\0\0M4A isom"), nested].concat());
    for o in &odd {
        for (in_moov, in_stbl) in [(o.clone(), vec![]), (vec![], o.clone())] {
            let said = Said {
                in_moov,
                in_stbl,
                ..edited.clone()
            };
            files.push(alac_m4a(&samples, 48_000, &said));
        }
        // After the audio, and between the type and the movie.
        let whole = alac_m4a(&samples, 48_000, &edited);
        files.push([whole.clone(), o.clone()].concat());
        files.push([&whole[..24], o, &whole[24..]].concat());
    }
    for (k, bytes) in files.iter().enumerate() {
        let src = file(dir.path(), &format!("{k}.m4a"), bytes);
        let t = Instant::now();
        let probed = FileImporter.probe(&src);
        let got = decoded(&src, 48_000);
        let took = t.elapsed();
        println!(
            "{k}: {:?}, {:?} in {took:?}",
            probed.as_ref().map(|i| i.frames),
            got.as_ref().map(|g| g.len())
        );
        assert!(took < Duration::from_secs(1), "{k}: {took:?}");
        for e in [probed.as_ref().err(), got.as_ref().err()]
            .into_iter()
            .flatten()
        {
            assert!(matches!(e, MediaError::Unsupported(_)), "{k}: {e:?}");
        }
        // A file whose samples moved may decode to less than it states.
        if let (Ok(info), Ok(got)) = (&probed, &got) {
            assert!(got.len() as u64 <= info.frames, "{k}");
        }
    }
}

/// Task 4 review C1: Symphonia's ID3v2 reader nests CHAP frames without a
/// limit, copying the rest of the tag at each level, which no `catch_unwind`
/// survives. Leading tags are skipped before it sees the file, and an AIFF's
/// `ID3 ` chunk is hidden from it: the audio reads, quickly and in bounded
/// memory.
#[test]
fn a_nested_id3_tag_is_skipped() {
    let dir = tempfile::tempdir().unwrap();
    let frames = mp3_frame(9).repeat(40);
    // 64 KiB first: without the fix it fails here, short of 1 MiB's 20 GB.
    for levels in [2_400, 39_000] {
        let tag = nested_chaps(levels);
        let mut aiff_tag = tag.clone();
        if aiff_tag.len() % 2 == 1 {
            aiff_tag.push(0);
        }
        let aiff = {
            let plain = aiff16(1, 100, &[0x12; 200]);
            let mut body = plain[8..].to_vec();
            body.extend_from_slice(b"ID3 ");
            body.extend_from_slice(&(aiff_tag.len() as u32).to_be_bytes());
            body.extend(&aiff_tag);
            [
                b"FORM".to_vec(),
                (body.len() as u32).to_be_bytes().to_vec(),
                body,
            ]
            .concat()
        };
        let cases = [
            (
                "a.mp3",
                [tag.clone(), frames.clone()].concat(),
                40 * 1152,
                2,
            ),
            // Two tags in a row, the first with a footer.
            (
                "b.mp3",
                [
                    b"ID3\x04\x00\x10\x00\x00\x00\x02\0\0".to_vec(),
                    b"3DI\x04\x00\x10\x00\x00\x00\x02".to_vec(),
                    tag.clone(),
                    frames.clone(),
                ]
                .concat(),
                40 * 1152,
                2,
            ),
            ("c.aif", aiff, 100, 1),
        ];
        for (name, bytes, want, channels) in cases {
            let src = file(dir.path(), name, &bytes);
            let t = Instant::now();
            let ((probed, got), seen) = measure(|| {
                let probed = FileImporter.probe(&src);
                let rate = probed.as_ref().map_or(48_000, |i| i.sample_rate as u32);
                (probed, decoded(&src, rate))
            });
            let took = t.elapsed();
            println!(
                "{name}, {levels} levels: {took:?}, peak {} bytes",
                seen.peak
            );
            assert!(seen.peak < 16 << 20, "{name}: peak {} bytes", seen.peak);
            assert!(took < Duration::from_secs(5), "{name}: {took:?}");
            assert_eq!(probed.unwrap().frames, want, "{name}");
            assert_eq!(got.unwrap().len(), want as usize * channels, "{name}");
        }
    }
    // A title that looks like another kind's start: skipped with its tag,
    // never taken for a FLAC stream.
    let mut title = b"TIT2\0\0\0\x09\0\0\0fLaC\0\0\0\x22".to_vec();
    title.truncate(19);
    let tag = [b"ID3\x03\x00\x00\x00\x00\x00\x13".to_vec(), title].concat();
    // A nested tag after junk past the first tag: the probe looks through it
    // for a known start, and its ID3v2 reader isn't one.
    let after_junk = [
        b"ID3\x03\x00\x00\x00\x00\x00\x00".to_vec(),
        b"xyz".to_vec(),
        nested_chaps(2_400),
        frames.clone(),
    ]
    .concat();
    for (name, bytes) in [
        ("e.mp3", [tag, frames.clone()].concat()),
        ("f.mp3", after_junk),
    ] {
        let src = file(dir.path(), name, &bytes);
        let (got, seen) = measure(|| decoded(&src, 44_100));
        println!("{name}: peak {} bytes", seen.peak);
        assert!(seen.peak < 16 << 20, "{name}: peak {} bytes", seen.peak);
        assert_eq!(got.unwrap().len(), 2 * 40 * 1152, "{name}");
    }
    // A tag that says it is longer than the file.
    let mut cut = nested_chaps(100);
    cut.truncate(1_000);
    let src = file(dir.path(), "d.mp3", &cut);
    let e = FileImporter.probe(&src).unwrap_err();
    assert_eq!(e.to_string(), refusal(&src, "damaged 0.0 s in"));
}

/// An M4A behind bytes that aren't a tag (an MPEG sync, `fLaC`) is refused
/// too, before any packet is read: the probe would scan on to `ftyp` and
/// every sample offset would be off by the prefix.
#[test]
fn an_m4a_behind_other_bytes_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = dir.path().join("pkg");
    let samples = pattern(9_192);
    let alac = alac_m4a(&samples, 48_000, &Said::default());
    let packets: Vec<(Vec<u8>, u32)> = (0..10).map(|_| (SILENT_AAC.to_vec(), 1024)).collect();
    let aac = mp4(Codec::Aac(&LC), 1, 48_000, &packets, &Said::default());
    for (k, prefix) in [&[0xFF, 0xFB][..], b"fLaC"].into_iter().enumerate() {
        for (name, m4a) in [("alac", &alac), ("aac", &aac)] {
            let src = file(
                dir.path(),
                &format!("{name}{k}.m4a"),
                &[prefix, m4a.as_slice()].concat(),
            );
            let want = refusal(&src, "an M4A with other bytes in front isn't read");
            let e = FileImporter.probe(&src).unwrap_err().to_string();
            // After `fLaC` the probe may give up first: still refused.
            if k == 1 && e != want {
                assert_eq!(e, refusal(&src, "damaged 0.0 s in"), "{name} {k}");
                continue;
            }
            assert_eq!(e, want, "{name} {k}");
            assert_eq!(go(&src, &pkg).unwrap_err().to_string(), want);
            media_is_empty(&pkg);
        }
    }
}

/// Task 4 fix round 2: an M4A behind ID3v2 tags is refused. Its sample
/// offsets may count the tags or not (a tagger that puts them in front may
/// leave the offsets as they were), and the system importer refuses such a
/// file too. Without the tags the same file reads, with `moov` first or
/// last (the layout of a writer that doesn't move it to the front).
#[test]
fn an_m4a_behind_an_id3_tag_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = dir.path().join("pkg");
    let samples = pattern(9_192);
    let small = b"ID3\x04\x00\x00\x00\x00\x00\x0A\0\0\0\0\0\0\0\0\0\0".to_vec();
    let packets: Vec<(Vec<u8>, u32)> = (0..10).map(|_| (SILENT_AAC.to_vec(), 1024)).collect();
    for moov_last in [false, true] {
        let said = Said {
            edits: edits(0, &[(5_000, 1_000)]),
            roll: Some(vec![-1]),
            moov_last,
            ..Said::default()
        };
        let alac = alac_m4a(&samples, 48_000, &said);
        let src = file(dir.path(), "plain.m4a", &alac);
        let exact: Vec<f32> = samples[1_000..6_000]
            .iter()
            .map(|s| f32::from(*s) / 32_768.0)
            .collect();
        assert!(
            decoded(&src, 48_000).unwrap() == exact,
            "moov last: {moov_last}"
        );
        let aac = mp4(Codec::Aac(&LC), 1, 48_000, &packets, &said);
        for (k, tags) in [
            small.clone(),
            [small.clone(), nested_chaps(2_400)].concat(),
            [small.clone(), b"junk".to_vec()].concat(),
        ]
        .into_iter()
        .enumerate()
        {
            for (name, m4a) in [("alac", &alac), ("aac", &aac)] {
                let src = file(
                    dir.path(),
                    &format!("{name}{k}{moov_last}.m4a"),
                    &[tags.clone(), m4a.clone()].concat(),
                );
                let want = refusal(&src, "an M4A with an ID3 tag in front isn't read");
                let e = FileImporter.probe(&src).unwrap_err().to_string();
                // Junk between the tag and the movie: not found as an M4A
                // at all, or found and refused.
                if k == 2 && e != want {
                    assert_eq!(e, refusal(&src, "damaged 0.0 s in"), "{name} {k}");
                    continue;
                }
                assert_eq!(e, want, "{name} {k} {moov_last}");
                assert_eq!(go(&src, &pkg).unwrap_err().to_string(), want);
                media_is_empty(&pkg);
            }
        }
    }
}
