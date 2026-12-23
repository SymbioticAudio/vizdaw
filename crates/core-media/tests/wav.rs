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

/// A writer that streams can't go back to fill its sizes in: 0xFFFFFFFF
/// says "to the end of the file", past 4 GiB too.
#[test]
fn a_streamed_wav_past_four_gigabytes_is_read_to_its_end() {
    use std::io::{Seek, SeekFrom, Write};
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("x.wav");
    let mut b = wav(&plain(1, 1, 48_000, 16), &[], &[]);
    b[40..44].copy_from_slice(&u32::MAX.to_le_bytes());
    // A sparse file: 4 GiB of silence, then one sample.
    let mut f = std::fs::File::create(&p).unwrap();
    f.write_all(&b).unwrap();
    f.seek(SeekFrom::Start(b.len() as u64 + (1u64 << 32)))
        .unwrap();
    f.write_all(&le16(&[16384])).unwrap();
    drop(f);
    let r = WavReader::open(&p).unwrap();
    assert_eq!(r.info().frames, (1 << 31) + 1);
    let mut out = [9.0; 2];
    assert_eq!(r.read(1 << 31, &mut out, &mut Vec::new()).unwrap(), 1);
    assert_eq!(out[0], 0.5);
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

    // Depths that exist, but not with that tag.
    let left = "isn't read; use 8, 16, 24 or 32-bit PCM or 32 or 64-bit float";
    refused(
        &file(plain(1, 1, 48_000, 64)),
        &format!("64-bit WAV {left}"),
    );
    refused(
        &file(plain(3, 1, 48_000, 16)),
        &format!("16-bit WAV {left}"),
    );
    refused(&file(plain(3, 1, 48_000, 8)), &format!("8-bit WAV {left}"));
    refused(
        &file(plain(1, 1, 48_000, 12)),
        &format!("12-bit WAV {left}"),
    );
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
fn eight_bit_and_sixty_four_bit_read() {
    // 8-bit PCM is unsigned: 0 is full negative, 128 silence.
    let u8s = wav(&plain(1, 1, 48_000, 8), &[], &[0u8, 128, 192]);
    assert_eq!(all(&open(&u8s).unwrap()), [-1.0, 0.0, 0.5]);
    assert_eq!(open(&u8s).unwrap().info().encoding, WavEncoding::UInt8);
    // The top of the range, and two channels staying in order.
    let two = wav(&plain(1, 2, 48_000, 8), &[], &[255, 1, 64, 128]);
    assert_eq!(
        all(&open(&two).unwrap()),
        [127.0 / 128.0, -127.0 / 128.0, -0.5, 0.0]
    );
    let f64s: Vec<u8> = [-1.0f64, 0.0, 0.5]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let r = open(&wav(&plain(3, 1, 48_000, 64), &[], &f64s)).unwrap();
    assert_eq!(r.info().encoding, WavEncoding::Float64);
    assert_eq!(all(&r), [-1.0, 0.0, 0.5]);
    // Through 0xFFFE too, and a double that doesn't fit an f32 exactly.
    let f64s: Vec<u8> = [0.1f64, -0.3]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let r = open(&wav(&extensible(3, 1, 48_000, 64, 64), &[], &f64s)).unwrap();
    assert_eq!(all(&r), [0.1f64 as f32, -0.3f64 as f32]);
    let r = open(&wav(&extensible(1, 1, 48_000, 8, 8), &[], &[0, 128, 192])).unwrap();
    assert_eq!(all(&r), [-1.0, 0.0, 0.5]);
}

/// An RF64 or BW64 file: `ds64` first with `data_size` in it, then `fmt `,
/// then `data` saying `field` and holding `data`, then `after`.
fn rf64(
    id: &[u8; 4],
    ds64_data: u64,
    field: u32,
    fmt: &[u8],
    data: &[u8],
    after: &[u8],
) -> Vec<u8> {
    let mut ds = Vec::new();
    ds.extend_from_slice(&0u64.to_le_bytes());
    ds.extend_from_slice(&ds64_data.to_le_bytes());
    ds.extend_from_slice(&0u64.to_le_bytes());
    ds.extend_from_slice(&0u32.to_le_bytes());
    rf64_with(id, &ds, field, fmt, data, after)
}

/// As [`rf64`], with the whole `ds64` body given.
fn rf64_with(
    id: &[u8; 4],
    ds: &[u8],
    field: u32,
    fmt: &[u8],
    data: &[u8],
    after: &[u8],
) -> Vec<u8> {
    let mut out = id.to_vec();
    out.extend_from_slice(&u32::MAX.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    for (id, body) in [(b"ds64", ds), (b"fmt ", fmt)] {
        out.extend_from_slice(id);
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(body);
        if body.len() % 2 == 1 {
            out.push(0);
        }
    }
    out.extend_from_slice(b"data");
    out.extend_from_slice(&field.to_le_bytes());
    out.extend_from_slice(data);
    out.extend_from_slice(after);
    out
}

#[test]
fn rf64_takes_its_size_from_ds64() {
    let data = le16(&[8192, -8192, 16384, -16384, 4096, -4096]);
    let fmt = plain(1, 2, 48_000, 16);
    for id in [b"RF64", b"BW64"] {
        // `data` says "see ds64"; a LIST chunk follows the audio.
        let b = rf64(
            id,
            data.len() as u64,
            u32::MAX,
            &fmt,
            &data,
            b"LIST\x08\0\0\0abcdefgh",
        );
        let r = open(&b).unwrap();
        assert_eq!(
            (r.info().sample_rate, r.info().channels, r.info().frames),
            (48_000, 2, 3)
        );
        assert_eq!(all(&r), [0.25, -0.25, 0.5, -0.5, 0.125, -0.125]);
        // The size in ds64 is used only when `data` asks for it: a size
        // written there wins (a short one stops early).
        let b = rf64(id, 1 << 40, 8, &fmt, &data, b"");
        assert_eq!(all(&open(&b).unwrap()), [0.25, -0.25, 0.5, -0.5]);
        let b = rf64(id, 4, u32::MAX, &fmt, &data, b"");
        assert_eq!(all(&open(&b).unwrap()), [0.25, -0.25]);
    }
    // More than the 28 bytes: the rest is skipped, as is an odd length.
    for extra in [8usize, 9] {
        let mut ds = Vec::new();
        ds.extend_from_slice(&0u64.to_le_bytes());
        ds.extend_from_slice(&(data.len() as u64).to_le_bytes());
        ds.extend_from_slice(&[0; 12]);
        ds.extend_from_slice(&vec![0xEE; extra]);
        let b = rf64_with(b"RF64", &ds, u32::MAX, &fmt, &data, b"LIST\0\0\0\0");
        assert_eq!(open(&b).unwrap().info().frames, 3, "{extra} extra bytes");
        assert_eq!(all(&open(&b).unwrap())[5], -0.125);
    }
}

#[test]
fn rf64_reads_past_four_gigabytes() {
    // A sparse file: a JUNK chunk of 4 GiB (its size is 0xFFFFFFFF, and a
    // pad byte follows) comes before `data`, which sits past 32 bits.
    use std::io::{Seek, SeekFrom, Write};
    let fmt = plain(1, 1, 48_000, 16);
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("x.wav");
    let b = rf64(b"RF64", 6, u32::MAX, &fmt, &le16(&[-32768, 0, 16384]), b"");
    let at = b.len() - 8 - 6;
    let mut f = std::fs::File::create(&p).unwrap();
    f.write_all(&b[..at]).unwrap();
    f.write_all(b"JUNK").unwrap();
    f.write_all(&u32::MAX.to_le_bytes()).unwrap();
    let data_at = at as u64 + 8 + (1u64 << 32);
    f.seek(SeekFrom::Start(data_at)).unwrap();
    f.write_all(&b[at..]).unwrap();
    drop(f);
    let r = WavReader::open(&p).unwrap();
    assert_eq!(r.info().frames, 3);
    assert_eq!(r.info().data_offset, data_at + 8);
    let mut out = [9.0; 3];
    assert_eq!(r.read(0, &mut out, &mut Vec::new()).unwrap(), 3);
    assert_eq!(out, [-1.0, 0.0, 0.5]);
}

#[test]
fn a_ds64_size_past_the_end_is_cut() {
    let data = le16(&[8192, -8192, 16384, -16384]);
    let fmt = plain(1, 2, 48_000, 16);
    for claim in [1u64 << 33, 5 << 30, u64::MAX, u64::from(u32::MAX) + 1] {
        let b = rf64(b"RF64", claim, u32::MAX, &fmt, &data, b"");
        assert_eq!(all(&open(&b).unwrap()), [0.25, -0.25, 0.5, -0.5], "{claim}");
    }
    // Cut inside a frame: whole frames only.
    let mut b = rf64(b"RF64", 1 << 40, u32::MAX, &fmt, &data, b"");
    b.pop();
    assert_eq!(all(&open(&b).unwrap()), [0.25, -0.25, 0.5, -0.5][..2]);
    // A plain RIFF saying 0xFFFFFFFF is read to the end of the file,
    // or to 4 GB.
    let mut b = wav(&fmt, &[], &data);
    b[40..44].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(open(&b).unwrap().info().frames, 2);
}

#[test]
fn rf64_without_ds64_is_refused() {
    let data = [0u8; 8];
    let fmt = plain(1, 2, 48_000, 16);
    let good = rf64(b"RF64", 8, u32::MAX, &fmt, &data, b"");
    assert_eq!(open(&good).unwrap().info().frames, 2);
    let part = "damaged RF64 header";
    for id in [b"RF64", b"BW64"] {
        // `fmt ` first.
        let mut b = good.clone();
        b[12..16].copy_from_slice(b"fmt ");
        refused(&b, part);
        // A plain RIFF's layout under the RF64 name.
        let mut b = wav(&fmt, &[], &data);
        b[..4].copy_from_slice(id);
        refused(&b, part);
        // ds64 too small (27), or cut off by the end of the file.
        let b = rf64_with(id, &[0; 27], u32::MAX, &fmt, &data, b"");
        refused(&b, part);
        let b = rf64_with(id, &[0; 28], u32::MAX, &fmt, &data, b"");
        assert_eq!(open(&b).unwrap().info().frames, 0);
        refused(&good[..12 + 8 + 27], part);
        refused(&good[..12], part);
        refused(&good[..16], part);
    }
    // Not WAVE.
    let mut b = good.clone();
    b[8..12].copy_from_slice(b"AVI ");
    refused(&b, "not a WAV file");
    refused(b"RF64", "not a WAV file");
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
#[cfg_attr(windows, ignore = "Windows has no /dev/null device file")]
fn a_device_is_refused() {
    not_regular(Path::new("/dev/null"));
}

#[test]
#[cfg_attr(
    windows,
    ignore = "Windows has no FIFOs (the CI shell's mkfifo makes a plain file)"
)]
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
    use super::common::{aiff16, flac, is_tone, plain, sine, wav};
    use core_media::MediaError;
    use core_media::caf::{CafReader, CafWriter, WriteMode};
    use core_media::import::{
        FileImporter, INCOMING_DIR, Imported, MEDIA_DIR, MediaImporter, import_file,
    };
    use core_model::format::{AudioFormat, BitDepth};
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, Ordering};

    const KIND_MESSAGE: &str = "this kind of audio file isn't read on this system; WAV, AIFF, \
                                FLAC, MP3 and M4A (AAC or ALAC) are";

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

    /// Replaces the file with `with` once it has been probed.
    struct Swap<'a> {
        with: &'a Path,
    }

    impl MediaImporter for Swap<'_> {
        fn probe(&self, p: &Path) -> Result<core_media::import::SourceInfo, MediaError> {
            let info = FileImporter.probe(p)?;
            // Gone after the first time.
            let _ = std::fs::rename(self.with, p);
            Ok(info)
        }

        fn decode(
            &self,
            p: &Path,
            rate: u32,
            sink: &mut dyn FnMut(&[f32]) -> Result<(), MediaError>,
            cancel: &AtomicBool,
        ) -> Result<u64, MediaError> {
            FileImporter.decode(p, rate, sink, cancel)
        }
    }

    fn swapped(first: (u32, u16), then: (u32, u16)) -> Result<Vec<Imported>, MediaError> {
        let dir = tempfile::tempdir().unwrap();
        let (src, new) = (dir.path().join("a.wav"), dir.path().join("new.wav"));
        wav24(&src, first.0, first.1, 4800);
        wav24(&new, then.0, then.1, 6000);
        let pkg = dir.path().join("P.vizdaw");
        let format = AudioFormat {
            sample_rate: 48_000,
            depth: BitDepth::Int24,
        };
        let r = import_file(
            &Swap { with: &new },
            &src,
            &pkg,
            format,
            &mut |_| {},
            &AtomicBool::new(false),
        );
        if r.is_err() {
            media_is_empty(&pkg);
        }
        r
    }

    #[test]
    fn a_file_replaced_by_one_of_another_shape_is_refused() {
        for (first, then) in [
            ((48_000, 1), (48_000, 2)),
            ((48_000, 2), (48_000, 1)),
            ((48_000, 2), (48_000, 6)),
            ((48_000, 2), (44_100, 2)),
        ] {
            match swapped(first, then) {
                Err(MediaError::Refused(m)) => assert!(m.contains("changed"), "{m}"),
                other => panic!("{first:?} to {then:?}: {other:?}"),
            }
        }
    }

    #[test]
    fn a_file_replaced_by_one_of_the_same_shape_imports() {
        let made = swapped((48_000, 2), (48_000, 2)).unwrap();
        assert_eq!((made[0].channels, made[0].length_frames), (2, 6000));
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

    /// A 24-bit WAV at `rate`, one second: a 441 Hz sine in each channel, of
    /// the amplitudes given.
    fn tone_wav(path: &Path, rate: u32, amplitudes: &[f64]) {
        let mut data = Vec::new();
        for v in tones(rate, rate as usize, amplitudes) {
            data.extend_from_slice(&((v * 8_388_608.0) as i32).to_le_bytes()[..3]);
        }
        let fmt = plain(1, amplitudes.len() as u16, rate, 24);
        std::fs::write(path, wav(&fmt, &[], &data)).unwrap();
    }

    /// The same as a VizDAW CAF.
    fn tone_caf(path: &Path, rate: u32, amplitudes: &[f64]) {
        let ch = amplitudes.len() as u16;
        let mut w = CafWriter::create(path, rate, ch, BitDepth::Int24, WriteMode::Normal).unwrap();
        w.write(&tones(rate, rate as usize, amplitudes)).unwrap();
        w.finish().unwrap();
    }

    fn tones(rate: u32, frames: usize, amplitudes: &[f64]) -> Vec<f32> {
        let all: Vec<_> = amplitudes
            .iter()
            .map(|a| sine(*a, 441.0, rate, frames))
            .collect();
        (0..frames)
            .flat_map(|f| all.iter().map(move |c| c[f]))
            .collect()
    }

    #[test]
    fn another_rate_is_converted() {
        let dir = tempfile::tempdir().unwrap();
        let pkg = dir.path().join("pkg");
        let (w, c) = (dir.path().join("w.wav"), dir.path().join("c.caf"));
        tone_wav(&w, 44_100, &[0.5, 0.25]);
        tone_caf(&c, 44_100, &[0.5, 0.25]);
        for src in [&w, &c] {
            let got = go(src, &pkg).unwrap();
            assert_eq!(got.len(), 1);
            let i = &got[0];
            assert_eq!(
                (i.length_frames, i.sample_rate, i.channels, i.clipped),
                (48_000, 48_000, 2, 0)
            );
            let r = CafReader::open(&pkg.join(&i.path)).unwrap();
            assert_eq!((r.info().sample_rate, r.info().frames), (48_000, 48_000));
            let out = samples(&pkg, i);
            is_tone(&out, 2, 0, 48_000, 0.5);
            is_tone(&out, 2, 1, 48_000, 0.25);
        }
        // The probe still says what the file holds.
        let info = FileImporter.probe(&w).unwrap();
        assert_eq!((info.sample_rate, info.frames), (44_100.0, 44_100));
        assert_eq!(info.format_name, "WAVE");
    }

    #[test]
    fn a_wide_wav_at_another_rate_keeps_its_channels_apart() {
        let dir = tempfile::tempdir().unwrap();
        let (src, pkg) = (dir.path().join("x.wav"), dir.path().join("pkg"));
        let amplitudes = [0.5, 0.25, 0.125];
        tone_wav(&src, 96_000, &amplitudes);
        let got = go(&src, &pkg).unwrap();
        assert_eq!(got.len(), 3);
        for (i, a) in got.iter().zip(amplitudes) {
            assert_eq!((i.length_frames, i.channels), (48_000, 1));
            is_tone(&samples(&pkg, i), 1, 0, 48_000, a);
        }
    }

    /// Review Focus 4.
    #[test]
    fn a_cancel_mid_conversion_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (w, c) = (dir.path().join("w.wav"), dir.path().join("c.caf"));
        wav24(&w, 44_100, 2, 441_000);
        let mut cw = CafWriter::create(&c, 44_100, 2, BitDepth::Int24, WriteMode::Normal).unwrap();
        cw.write(&vec![0.25; 882_000]).unwrap();
        cw.finish().unwrap();
        let format = AudioFormat {
            sample_rate: 48_000,
            depth: BitDepth::Int24,
        };
        for src in [&w, &c] {
            let pkg = dir.path().join("pkg");
            let cancel = AtomicBool::new(false);
            let mut seen = Vec::new();
            let mut progress = |p: f32| {
                seen.push(p);
                if p > 0.3 {
                    cancel.store(true, Ordering::Relaxed);
                }
            };
            let e = import_file(&FileImporter, src, &pkg, format, &mut progress, &cancel);
            assert_eq!(e, Err(MediaError::Cancelled));
            let last = seen.last().copied().unwrap();
            assert!(last > 0.3 && last < 0.4, "stopped at {last}");
            assert!(pkg.join(INCOMING_DIR).is_dir(), "it had begun to write");
            media_is_empty(&pkg);

            // The decoder sees the flag itself, within one chunk.
            let cancel = AtomicBool::new(false);
            let mut frames = 0;
            let mut sink = |chunk: &[f32]| {
                frames += chunk.len() / 2;
                cancel.store(true, Ordering::Relaxed);
                Ok(())
            };
            let e = FileImporter.decode(src, 48_000, &mut sink, &cancel);
            assert_eq!(e, Err(MediaError::Cancelled));
            assert!(frames <= 8_920, "{frames} frames after the cancel");
        }
    }

    /// What the caller says stops a conversion comes back as it was said: in
    /// the middle, and from the tail (a short file comes out all at the end).
    #[test]
    fn the_sinks_error_comes_back_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let (long, short) = (dir.path().join("long.wav"), dir.path().join("short.wav"));
        wav24(&long, 44_100, 2, 44_100);
        wav24(&short, 44_100, 2, 50);
        for src in [&long, &short] {
            for said in [
                MediaError::Refused("no room".into()),
                MediaError::Io("the disk went away".into()),
                MediaError::Cancelled,
                MediaError::Unsupported("as it was".into()),
            ] {
                let mut calls = 0;
                let mut sink = |_: &[f32]| {
                    calls += 1;
                    Err(said.clone())
                };
                let cancel = AtomicBool::new(false);
                let e = FileImporter.decode(src, 48_000, &mut sink, &cancel);
                assert_eq!((e, calls), (Err(said), 1));
            }
        }
    }

    #[test]
    fn a_rate_that_cannot_convert_says_so_and_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let pkg = dir.path().join("pkg");
        let (w, c) = (dir.path().join("w.wav"), dir.path().join("c.caf"));
        wav24(&w, 999, 2, 999);
        let mut cw = CafWriter::create(&c, 999, 2, BitDepth::Int24, WriteMode::Normal).unwrap();
        cw.write(&[0.25; 1_998]).unwrap();
        cw.finish().unwrap();
        for src in [&w, &c] {
            let e = go(src, &pkg).unwrap_err();
            assert_eq!(
                e.to_string(),
                format!(
                    "unsupported audio: {}: 999 Hz can't be converted to 48000 Hz",
                    src.display()
                )
            );
            media_is_empty(&pkg);
            // At its own rate nothing is converted, so nothing is refused.
            let cancel = AtomicBool::new(false);
            assert_eq!(
                FileImporter.decode(src, 999, &mut |_| Ok(()), &cancel),
                Ok(999)
            );
        }
    }

    /// Review Focus 3.
    #[test]
    fn the_content_decides_not_the_name() {
        let dir = tempfile::tempdir().unwrap();
        let pkg = dir.path().join("pkg");
        // A CAF named a.wav, a WAV named b.caf, an AIFF named c.mp3, a FLAC
        // named d.wav.
        let a = dir.path().join("a.wav");
        let mut cw = CafWriter::create(&a, 48_000, 1, BitDepth::Int24, WriteMode::Normal).unwrap();
        cw.write(&[0.5; 100]).unwrap();
        cw.finish().unwrap();
        let b = dir.path().join("b.caf");
        wav24(&b, 48_000, 1, 100);
        let c = dir.path().join("c.mp3");
        std::fs::write(&c, aiff16(1, 100, &[0x10; 200])).unwrap();
        let d = dir.path().join("d.wav");
        std::fs::write(&d, flac(&[0x1000; 100], 100)).unwrap();
        for (src, kind) in [(&a, "CAF"), (&b, "WAVE"), (&c, "AIFF"), (&d, "FLAC")] {
            assert_eq!(FileImporter.probe(src).unwrap().format_name, kind);
            assert_eq!(go(src, &pkg).unwrap()[0].length_frames, 100, "{kind}");
        }
        for (name, bytes, why) in [
            // It starts like an MP3's tag, and can't be opened.
            (
                "e.wav",
                b"ID3\x04 and then some".to_vec(),
                "damaged 0.0 s in",
            ),
            ("f.wav", b"abc".to_vec(), KIND_MESSAGE),
            ("g.wav", Vec::new(), KIND_MESSAGE),
        ] {
            let p = dir.path().join(name);
            std::fs::write(&p, bytes).unwrap();
            let want = format!("unsupported audio: {}: {why}", p.display());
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
        // Windows has no /dev/null device file.
        #[cfg(unix)]
        {
            let dev = Path::new("/dev/null");
            let want = "unsupported audio: /dev/null: not a regular file";
            assert_eq!(FileImporter.probe(dev).unwrap_err().to_string(), want);
        }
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

    /// So short at a higher rate that nothing of it is left at the project's:
    /// the same answer, never an empty region.
    #[test]
    fn a_wav_too_short_for_the_projects_rate_holds_no_audio() {
        let dir = tempfile::tempdir().unwrap();
        let (src, pkg) = (dir.path().join("x.wav"), dir.path().join("pkg"));
        for ch in [2, 3] {
            wav24(&src, 192_000, ch, 1);
            let e = go(&src, &pkg).unwrap_err();
            assert_eq!(e.to_string(), "unsupported audio: the file holds no audio");
            media_is_empty(&pkg);
        }
        // The shortest that leaves a frame imports.
        wav24(&src, 192_000, 2, 2);
        let got = go(&src, &pkg).unwrap();
        assert_eq!(got[0].length_frames, 1);
        assert_eq!(samples(&pkg, &got[0]).len(), 2);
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
