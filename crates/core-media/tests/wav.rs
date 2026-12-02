//! The WAV reader (Linux WAV import plan, Task 1).

mod common;

use common::{extensible, plain, wav};
use core_media::MediaError;
use core_media::export::{Container, ExportFormat, PcmWriter};
use core_media::wav::{MAX_CHANNELS, MAX_CHUNKS, WavEncoding, WavReader};
use core_model::format::BitDepth;
use std::path::Path;

/// Opens `bytes` from a temporary file (the open file outlives its folder).
fn open(bytes: &[u8]) -> Result<WavReader, MediaError> {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("x.wav");
    std::fs::write(&p, bytes).unwrap();
    WavReader::open(&p)
}

/// Every sample, interleaved.
fn all(r: &WavReader) -> Vec<f32> {
    let i = r.info();
    let mut out = vec![9.0; i.frames as usize * usize::from(i.channels)];
    assert_eq!(
        r.read(0, &mut out, &mut Vec::new()).unwrap() as u64,
        i.frames
    );
    out
}

fn le16(v: &[i16]) -> Vec<u8> {
    v.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// `fmt` with the 16-bit field at `at` set to `v`.
fn with(mut fmt: Vec<u8>, at: usize, v: u16) -> Vec<u8> {
    fmt[at..at + 2].copy_from_slice(&v.to_le_bytes());
    fmt
}

/// `bytes` is refused as `Unsupported`, naming the file and saying `part`.
#[track_caller]
fn refused(bytes: &[u8], part: &str) {
    match open(bytes) {
        Err(MediaError::Unsupported(m)) => {
            assert!(m.contains("x.wav: ") && m.contains(part), "{part}: {m}");
        }
        other => panic!("{part}: {other:?}"),
    }
}

#[test]
fn every_encoding_reads_its_samples() {
    // −1, 0 and +0.5, in each encoding; the same through tag 0xFFFE.
    let cases: [(u16, u16, Vec<u8>); 4] = [
        (1, 16, le16(&[-32768, 0, 16384])),
        (1, 24, vec![0, 0, 0x80, 0, 0, 0, 0, 0, 0x40]),
        (
            1,
            32,
            [i32::MIN, 0, 1 << 30]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect(),
        ),
        (
            3,
            32,
            [-1.0f32, 0.0, 0.5]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect(),
        ),
    ];
    for (tag, bits, data) in cases {
        for fmt in [
            plain(tag, 1, 48_000, bits),
            extensible(tag, 1, 48_000, bits, bits),
        ] {
            let r = open(&wav(&fmt, &[], &data)).unwrap();
            assert_eq!(
                (r.info().sample_rate, r.info().channels, r.info().frames),
                (48_000, 1, 3)
            );
            assert_eq!(r.info().encoding.bytes() * 8, usize::from(bits));
            assert_eq!(all(&r), [-1.0, 0.0, 0.5], "tag {tag}, {bits}-bit");
        }
    }
}

#[test]
fn stereo_stays_interleaved() {
    let r = open(&wav(
        &plain(1, 2, 44_100, 16),
        &[],
        &le16(&[8192, -8192, 16384, -16384]),
    ))
    .unwrap();
    assert_eq!((r.info().channels, r.info().frames), (2, 2));
    assert_eq!(all(&r), [0.25, -0.25, 0.5, -0.5]);
    let (mut out, mut scratch) = ([9.0; 4], Vec::new());
    assert_eq!(r.read(1, &mut out, &mut scratch).unwrap(), 1);
    assert_eq!(out, [0.5, -0.5, 9.0, 9.0]);
    assert_eq!(r.read(2, &mut out, &mut scratch).unwrap(), 0);
    assert_eq!(r.read(u64::MAX, &mut out, &mut scratch).unwrap(), 0);
    // Room for less than a frame.
    assert_eq!(r.read(0, &mut out[..1], &mut scratch).unwrap(), 0);
}

#[test]
fn twenty_valid_bits_in_24_read_at_the_container_size() {
    let fmt = extensible(1, 1, 48_000, 24, 20);
    let r = open(&wav(&fmt, &[], &[0, 0, 0x80, 0, 0, 0, 0, 0, 0x40])).unwrap();
    assert_eq!(r.info().encoding, WavEncoding::Int24);
    assert_eq!(all(&r), [-1.0, 0.0, 0.5]);
}

#[test]
fn zero_valid_bits_read_at_the_container_size() {
    let fmt = extensible(1, 1, 48_000, 24, 0);
    let r = open(&wav(&fmt, &[], &[0, 0, 0x80, 0, 0, 0, 0, 0, 0x40])).unwrap();
    assert_eq!(r.info().encoding, WavEncoding::Int24);
    assert_eq!(all(&r), [-1.0, 0.0, 0.5]);
}

#[test]
fn a_chunk_after_the_audio_is_never_played() {
    let mut b = wav(
        &plain(1, 1, 48_000, 16),
        &[],
        &le16(&[-32768, 0, 16384, 8192]),
    );
    // The size as written; a LIST chunk follows the audio.
    b.extend_from_slice(b"LIST\x08\0\0\0abcdefgh");
    assert_eq!(open(&b).unwrap().info().frames, 4);
    assert_eq!(all(&open(&b).unwrap()), [-1.0, 0.0, 0.5, 0.25]);
}

#[test]
fn the_low_byte_of_24_bit_samples_counts() {
    // 1 and -1 in the last place, and a value with every byte set.
    let data = [1, 0, 0, 0xFF, 0xFF, 0xFF, 0x34, 0x12, 0x40];
    let r = open(&wav(&plain(1, 1, 48_000, 24), &[], &data)).unwrap();
    let got = all(&r);
    assert_eq!(got[0], 1.0 / 8_388_608.0);
    assert_eq!(got[1], -1.0 / 8_388_608.0);
    assert_eq!(got[2], 0x401234 as f32 / 8_388_608.0);
}

#[test]
fn an_18_byte_fmt_is_read() {
    // The same fields and an empty extension, as many programs write it.
    for (tag, bits, data) in [
        (1, 16, le16(&[-32768, 16384])),
        (
            3,
            32,
            [(-1.0f32).to_le_bytes(), 0.5f32.to_le_bytes()].concat(),
        ),
    ] {
        let mut fmt = plain(tag, 1, 48_000, bits);
        fmt.extend_from_slice(&[0, 0]);
        assert_eq!(all(&open(&wav(&fmt, &[], &data)).unwrap()), [-1.0, 0.5]);
    }
}

#[test]
fn an_odd_chunk_before_the_audio_is_padded() {
    let r = open(&wav(
        &plain(1, 1, 48_000, 16),
        &[(b"LIST", b"abc")],
        &le16(&[-32768, 0, 16384]),
    ))
    .unwrap();
    assert_eq!(all(&r), [-1.0, 0.0, 0.5]);
}

#[test]
fn a_data_size_past_the_end_is_cut_to_whole_frames() {
    let mut b = wav(
        &plain(1, 2, 48_000, 16),
        &[],
        &le16(&[8192, -8192, 16384, -16384]),
    );
    // 12 of RIFF, 24 of fmt, then "data" and its size.
    b[40..44].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(all(&open(&b).unwrap()), [0.25, -0.25, 0.5, -0.5]);
    b.pop();
    assert_eq!(all(&open(&b).unwrap()), [0.25, -0.25]);
    // The size as written, the file cut.
    b[40..44].copy_from_slice(&8u32.to_le_bytes());
    assert_eq!(all(&open(&b).unwrap()), [0.25, -0.25]);
    // A size that ends inside a frame, with more bytes after it.
    b[40..44].copy_from_slice(&5u32.to_le_bytes());
    assert_eq!(all(&open(&b).unwrap()), [0.25, -0.25]);
}

#[test]
fn a_file_cut_after_opening_reads_short() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("x.wav");
    std::fs::write(&p, wav(&plain(1, 1, 48_000, 16), &[], &le16(&[16384; 8]))).unwrap();
    let r = WavReader::open(&p).unwrap();
    let f = std::fs::OpenOptions::new().write(true).open(&p).unwrap();
    f.set_len(44 + 7).unwrap();
    assert_eq!(r.read(0, &mut [0.0; 8], &mut Vec::new()).unwrap(), 3);
}

#[test]
fn what_the_reader_does_not_read_says_so() {
    let data = [0u8; 64];
    let file = |fmt: Vec<u8>| wav(&fmt, &[], &data);
    let good = plain(1, 1, 48_000, 16);

    refused(
        &file(plain(1, 1, 48_000, 8)),
        "8-bit WAV isn't read; use 16, 24 or 32-bit PCM or 32-bit float",
    );
    refused(&file(plain(3, 1, 48_000, 64)), "64-bit WAV isn't read");
    refused(
        &file(plain(0x0055, 1, 48_000, 16)),
        "a compressed WAV (format 85) isn't read",
    );
    refused(
        &file(extensible(0x0055, 1, 48_000, 16, 16)),
        "a compressed WAV (format 85)",
    );
    refused(&file(plain(1, 0, 48_000, 16)), "0 channels");
    refused(&file(plain(1, 65, 48_000, 16)), "65 channels");
    refused(&file(plain(1, 1, 0, 16)), "a sample rate of 0");
    refused(&file(plain(1, 1, 768_001, 16)), "a sample rate of 768001");
    // Block align is at 12.
    for align in [0, 1, 3] {
        refused(&file(with(good.clone(), 12, align)), "block align");
    }
    // Valid bits are at 18.
    for valid in [25, u16::MAX] {
        refused(&file(extensible(1, 1, 48_000, 24, valid)), "valid bits");
    }

    for id in [b"RF64", b"BW64"] {
        let mut b = file(good.clone());
        b[..4].copy_from_slice(id);
        refused(&b, "WAV files over 4 GB (RF64) aren't read yet");
    }
    refused(b"", "not a WAV file");
    refused(b"RIFF\0\0\0\0WAV", "not a WAV file");
    refused(b"RIFF\0\0\0\0AVI LIST", "not a WAV file");
    refused(b"caff\0\x01\0\0desc\0\0\0\0", "not a WAV file");

    // No `fmt `, then `data` before it, then neither.
    let b = file(good.clone());
    let no_fmt = [&b[..12], &b[36..]].concat();
    refused(&no_fmt, "no fmt chunk before the audio");
    refused(
        &[&no_fmt, &b[12..36]].concat(),
        "no fmt chunk before the audio",
    );
    refused(&b[..36], "no data chunk");
    refused(&b[..43], "no data chunk");
    refused(&b[..12], "no data chunk");

    // An fmt body under 16 bytes: declared so, or cut off by the file's end.
    refused(&file(Vec::new()), "damaged fmt chunk");
    refused(&file(good[..14].to_vec()), "damaged fmt chunk");
    refused(&file(good[..15].to_vec()), "damaged fmt chunk");
    refused(&b[..30], "damaged fmt chunk");
    // 0xFFFE without its extension, or cut inside it.
    let ext = extensible(1, 1, 48_000, 16, 16);
    refused(&file(ext[..16].to_vec()), "damaged fmt chunk");
    refused(&file(ext[..39].to_vec()), "damaged fmt chunk");
    for at in 26..40 {
        let mut wrong = ext.clone();
        wrong[at] ^= 1;
        refused(&file(wrong), "an unknown subformat");
    }

    let empty: (&[u8; 4], &[u8]) = (b"junk", b"");
    refused(&wav(&good, &vec![empty; 1025], &data), "too many chunks");
}

#[test]
fn the_limits_themselves_are_read() {
    let fmt = plain(1, MAX_CHANNELS, 768_000, 32);
    let r = open(&wav(&fmt, &[], &[0; 256 * 2])).unwrap();
    assert_eq!((r.info().channels, r.info().frames), (64, 2));
    // `fmt ` is one of the chunks before the audio.
    let empty: (&[u8; 4], &[u8]) = (b"junk", b"");
    let before = vec![empty; MAX_CHUNKS as usize - 1];
    let fmt = plain(1, 1, 48_000, 16);
    assert_eq!(open(&wav(&fmt, &before, &[0; 4])).unwrap().info().frames, 2);
    let before = vec![empty; MAX_CHUNKS as usize];
    refused(&wav(&fmt, &before, &[0; 4]), "too many chunks");
}

#[track_caller]
fn not_regular(p: &Path) {
    match WavReader::open(p) {
        Err(MediaError::Unsupported(m)) => {
            assert_eq!(m, format!("{}: not a regular file", p.display()));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_folder_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    not_regular(dir.path());
}

#[test]
fn a_device_is_refused() {
    not_regular(Path::new("/dev/null"));
}

#[test]
fn a_fifo_is_refused_without_blocking() {
    let dir = tempfile::tempdir().unwrap();
    let fifo = dir.path().join("pipe.wav");
    match std::process::Command::new("mkfifo").arg(&fifo).status() {
        Ok(s) if s.success() => {}
        _ => {
            println!("mkfifo is missing: FIFO case skipped");
            return;
        }
    }
    // On its own thread: a blocked open fails the test instead of hanging it.
    let (tx, rx) = std::sync::mpsc::channel();
    let p = fifo.clone();
    std::thread::spawn(move || {
        let _ = tx.send(WavReader::open(&p).map(|_| ()));
    });
    let got = rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("opening a FIFO blocked");
    assert_eq!(
        got,
        Err(MediaError::Unsupported(format!(
            "{}: not a regular file",
            fifo.display()
        )))
    );
}

#[test]
fn a_missing_file_is_an_io_error() {
    let dir = tempfile::tempdir().unwrap();
    assert!(matches!(
        WavReader::open(&dir.path().join("none.wav")),
        Err(MediaError::Io(_))
    ));
}

#[test]
fn the_projects_own_wavs_read_back() {
    let dir = tempfile::tempdir().unwrap();
    let samples: Vec<f32> = (0..2000i32)
        .map(|k| ((k * 7919) % 65_536 - 32_768) as f32 / 32_768.0)
        .collect();
    for (depth, encoding) in [
        (BitDepth::Int16, WavEncoding::Int16),
        (BitDepth::Int24, WavEncoding::Int24),
        (BitDepth::Float32, WavEncoding::Float32),
    ] {
        let p = dir.path().join(format!("{depth:?}.wav"));
        let fmt = ExportFormat {
            container: Container::Wav,
            depth,
            rate: 48_000,
            dither: false,
            dither_stream: 0,
        };
        let mut w = PcmWriter::create(&p, &fmt, 2).unwrap();
        w.write(&samples).unwrap();
        w.finish().unwrap();
        let r = WavReader::open(&p).unwrap();
        let i = r.info();
        assert_eq!(
            (i.sample_rate, i.channels, i.encoding, i.frames),
            (48_000, 2, encoding, 1000)
        );
        assert_eq!(all(&r), samples, "{depth:?}");
    }
}

// Task 2: the importer that picks the reader.

mod importer {
    use super::common::{plain, wav};
    use core_media::MediaError;
    use core_media::caf::{CafReader, CafWriter, WriteMode};
    use core_media::import::{
        FileImporter, INCOMING_DIR, Imported, MEDIA_DIR, MediaImporter, import_file,
    };
    use core_model::format::{AudioFormat, BitDepth};
    use std::path::Path;
    use std::sync::atomic::AtomicBool;

    const RATE_MESSAGE: &str = "unsupported audio: the file is 44100 Hz and the project is 48000 Hz; this platform can't convert sample rates yet";
    const KIND_MESSAGE: &str = "only WAV and VizDAW CAF files can be read on this platform yet";

    fn import(src: &Path, pkg: &Path, cancel: &AtomicBool) -> Result<Vec<Imported>, MediaError> {
        let format = AudioFormat {
            sample_rate: 48_000,
            depth: BitDepth::Int24,
        };
        import_file(&FileImporter, src, pkg, format, &mut |_| {}, cancel)
    }

    fn go(src: &Path, pkg: &Path) -> Result<Vec<Imported>, MediaError> {
        import(src, pkg, &AtomicBool::new(false))
    }

    /// The 24-bit sample at frame `f`, channel `k`.
    fn value(f: usize, k: usize) -> i32 {
        ((f * 37 + k * 1000) % 16_000_000) as i32 - 8_000_000
    }

    /// A 24-bit WAV of `frames` frames of `ch` channels.
    fn wav24(path: &Path, rate: u32, ch: u16, frames: usize) {
        let mut data = Vec::new();
        for f in 0..frames {
            for k in 0..usize::from(ch) {
                data.extend_from_slice(&value(f, k).to_le_bytes()[..3]);
            }
        }
        std::fs::write(path, wav(&plain(1, ch, rate, 24), &[], &data)).unwrap();
    }

    fn samples(pkg: &Path, i: &Imported) -> Vec<f32> {
        let r = CafReader::open(&pkg.join(&i.path)).unwrap();
        let mut out = vec![0.0; r.info().frames as usize * usize::from(r.info().channels)];
        let n = r.read(0, &mut out, &mut Vec::new()).unwrap();
        assert_eq!(n as u64, r.info().frames);
        out
    }

    fn expected(ch: usize, frames: usize, only: Option<usize>) -> Vec<f32> {
        (0..frames)
            .flat_map(|f| {
                (0..ch)
                    .filter(move |k| only.is_none_or(|o| o == *k))
                    .map(move |k| value(f, k) as f32 / 8_388_608.0)
            })
            .collect()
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

    #[test]
    fn a_wav_imports_into_the_projects_depth() {
        let dir = tempfile::tempdir().unwrap();
        let (src, pkg) = (dir.path().join("x.wav"), dir.path().join("pkg"));
        wav24(&src, 48_000, 2, 20_000);
        let got = go(&src, &pkg).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].channels, 2);
        assert_eq!(got[0].length_frames, 20_000);
        assert_eq!(samples(&pkg, &got[0]), expected(2, 20_000, None));
        let info = FileImporter.probe(&src).unwrap();
        assert_eq!(info.format_name, "WAVE");
        assert_eq!((info.bits, info.channels, info.frames), (24, 2, 20_000));
    }

    #[test]
    fn a_wide_wav_splits_into_mono_files() {
        let dir = tempfile::tempdir().unwrap();
        let (src, pkg) = (dir.path().join("x.wav"), dir.path().join("pkg"));
        wav24(&src, 48_000, 3, 9_000);
        let got = go(&src, &pkg).unwrap();
        let names: Vec<&str> = got.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["x ch1", "x ch2", "x ch3"]);
        for (k, i) in got.iter().enumerate() {
            assert_eq!(i.channels, 1);
            assert_eq!(samples(&pkg, i), expected(3, 9_000, Some(k)));
        }
    }

    #[test]
    fn another_rate_is_refused_and_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let pkg = dir.path().join("pkg");
        let w = dir.path().join("x.wav");
        wav24(&w, 44_100, 2, 1_000);
        let c = dir.path().join("x.caf");
        let mut cw = CafWriter::create(&c, 44_100, 2, BitDepth::Int24, WriteMode::Normal).unwrap();
        cw.write(&[0.25; 2_000]).unwrap();
        cw.finish().unwrap();
        for src in [&w, &c] {
            let e = go(src, &pkg).unwrap_err();
            assert!(matches!(e, MediaError::Unsupported(_)), "{e:?}");
            assert_eq!(e.to_string(), RATE_MESSAGE);
            media_is_empty(&pkg);
        }
        let info = FileImporter.probe(&w).unwrap();
        assert_eq!(info.sample_rate, 44_100.0);
        assert_eq!(info.format_name, "WAVE");
    }

    #[test]
    fn the_content_decides_not_the_name() {
        let dir = tempfile::tempdir().unwrap();
        let pkg = dir.path().join("pkg");
        // A CAF named a.wav, a WAV named b.caf.
        let a = dir.path().join("a.wav");
        let mut cw = CafWriter::create(&a, 48_000, 1, BitDepth::Int24, WriteMode::Normal).unwrap();
        cw.write(&[0.5; 100]).unwrap();
        cw.finish().unwrap();
        let b = dir.path().join("b.caf");
        wav24(&b, 48_000, 1, 100);
        assert_eq!(FileImporter.probe(&a).unwrap().format_name, "CAF");
        assert_eq!(FileImporter.probe(&b).unwrap().format_name, "WAVE");
        for src in [&a, &b] {
            assert_eq!(go(src, &pkg).unwrap()[0].length_frames, 100);
        }
        for (name, bytes) in [
            ("c.wav", b"ID3\x04 and then some".to_vec()),
            ("d.wav", b"abc".to_vec()),
            ("e.wav", Vec::new()),
        ] {
            let p = dir.path().join(name);
            std::fs::write(&p, bytes).unwrap();
            let want = format!("unsupported audio: {}: {KIND_MESSAGE}", p.display());
            assert_eq!(go(&p, &pkg).unwrap_err().to_string(), want);
            assert_eq!(FileImporter.probe(&p).unwrap_err().to_string(), want);
        }
    }

    #[test]
    fn a_folder_is_refused_before_it_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let want = format!(
            "unsupported audio: {}: not a regular file",
            dir.path().display()
        );
        let pkg = dir.path().join("pkg");
        assert_eq!(go(dir.path(), &pkg).unwrap_err().to_string(), want);
        assert_eq!(
            FileImporter.probe(dir.path()).unwrap_err().to_string(),
            want
        );
        let dev = Path::new("/dev/null");
        let want = "unsupported audio: /dev/null: not a regular file";
        assert_eq!(FileImporter.probe(dev).unwrap_err().to_string(), want);
    }

    #[test]
    fn a_wav_with_no_frames_holds_no_audio() {
        let dir = tempfile::tempdir().unwrap();
        let (src, pkg) = (dir.path().join("x.wav"), dir.path().join("pkg"));
        wav24(&src, 48_000, 2, 0);
        let e = go(&src, &pkg).unwrap_err();
        assert_eq!(e.to_string(), "unsupported audio: the file holds no audio");
        media_is_empty(&pkg);
    }

    #[test]
    fn a_set_cancel_flag_stops_the_decode() {
        let dir = tempfile::tempdir().unwrap();
        let (src, pkg) = (dir.path().join("x.wav"), dir.path().join("pkg"));
        wav24(&src, 48_000, 2, 20_000);
        let e = import(&src, &pkg, &AtomicBool::new(true)).unwrap_err();
        assert!(matches!(e, MediaError::Cancelled), "{e:?}");
        media_is_empty(&pkg);
    }
}
