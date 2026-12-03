//! Hostile WAV files never crash the reader or the content-sniffing
//! importer (Linux WAV import plan, Task 3): byte damage to valid files and
//! random headers either read or are refused, quickly and in bounded memory.
//! `VIZDAW_FUZZ_CASES` sets the case count for a long run.

mod common;

use common::{Allocated, CountingAlloc, cases, extensible, measure, plain, scaled, wav};
use core_media::MediaError;
use core_media::import::{FileImporter, MediaImporter};
use proptest::prelude::*;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

#[global_allocator]
static ALLOC: CountingAlloc = CountingAlloc;

const MIB: usize = 1024 * 1024;
/// The rate every file is decoded at.
const RATE: u32 = 48_000;
/// How long probing and decoding one file may take together.
const LIMIT: Duration = Duration::from_secs(2);

/// Probes and decodes the file at `path` (`len` bytes) at [`RATE`]: both
/// end in time, with `Ok` or a refusal, and what decodes is what the file
/// holds, converted when it is at another rate. The most held at once is
/// 16 MiB (64 channels of 8192 frames take about 4), or 32 MiB with the
/// converter's filter.
fn check_file(path: &std::path::Path, len: usize) -> Result<Allocated, TestCaseError> {
    let cancel = AtomicBool::new(false);
    let t = Instant::now();
    let ((probe, got, given), seen) = measure(|| {
        let probe = FileImporter.probe(path);
        let mut given = 0u64;
        let got = FileImporter.decode(
            path,
            RATE,
            &mut |c| {
                given += c.len() as u64;
                Ok(())
            },
            &cancel,
        );
        (probe, got, given)
    });
    prop_assert!(t.elapsed() < LIMIT, "took {:?}", t.elapsed());
    let refusal = |e: &MediaError| matches!(e, MediaError::Unsupported(_) | MediaError::NotCaf(_));
    if let Err(e) = &probe {
        prop_assert!(refusal(e), "probe: {e:?}");
    }
    match &got {
        Ok(n) => {
            let info = probe
                .as_ref()
                .map_err(|e| TestCaseError::fail(format!("decoded but probe said {e:?}")))?;
            let ch = u64::from(info.channels);
            let rate = info.sample_rate as u32;
            prop_assert_eq!(*n, scaled(info.frames, rate, RATE));
            prop_assert_eq!(given, n * ch);
            // No audio is made up: the encoding's bytes a sample at least.
            let held = info.frames * ch * u64::from(info.bits / 8);
            prop_assert!(held <= len as u64, "{held} bytes from {len}");
        }
        Err(e) => {
            prop_assert!(refusal(e), "decode: {e:?}");
            // What the probe reads decodes, unless the rate can't convert.
            if let Ok(info) = &probe {
                prop_assert!(info.sample_rate < 1_000.0, "{info:?}: {e:?}");
            }
        }
    }
    let converted = matches!(&probe, Ok(i) if i.sample_rate != f64::from(RATE));
    let most = if converted { 32 * MIB } else { 16 * MIB };
    prop_assert!(seen.peak <= most, "peak {} bytes: {probe:?}", seen.peak);
    Ok(seen)
}

/// Writes `bytes` to a temporary file and checks it.
fn check(bytes: &[u8]) -> Result<(), TestCaseError> {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("x.wav");
    std::fs::write(&p, bytes).unwrap();
    check_file(&p, bytes.len())?;
    Ok(())
}

#[derive(Debug, Clone)]
enum Damage {
    Flip(usize, u8),
    Insert(usize, u8),
    Delete(usize),
    Truncate(usize),
}

fn damage() -> impl Strategy<Value = Damage> {
    prop_oneof![
        (any::<usize>(), 0u8..8).prop_map(|(i, b)| Damage::Flip(i, b)),
        (any::<usize>(), any::<u8>()).prop_map(|(i, b)| Damage::Insert(i, b)),
        any::<usize>().prop_map(Damage::Delete),
        any::<usize>().prop_map(Damage::Truncate),
    ]
}

fn apply(bytes: &mut Vec<u8>, d: &Damage) {
    let n = bytes.len();
    match *d {
        Damage::Flip(i, b) if n > 0 => bytes[i % n] ^= 1 << b,
        Damage::Insert(i, b) => bytes.insert(i % (n + 1), b),
        Damage::Delete(i) if n > 0 => {
            bytes.remove(i % n);
        }
        Damage::Truncate(i) => bytes.truncate(i % (n + 1)),
        _ => {}
    }
}

/// `bytes` (from [`wav`], its data chunk the last `data_len` bytes) as an
/// `RF64` or `BW64` file: a `ds64` first, and `data` saying "see ds64".
fn as_rf64(bytes: &[u8], bw64: bool, data_len: usize) -> Vec<u8> {
    let mut ds64 = b"ds64".to_vec();
    ds64.extend_from_slice(&28u32.to_le_bytes());
    ds64.extend_from_slice(&0u64.to_le_bytes());
    ds64.extend_from_slice(&(data_len as u64).to_le_bytes());
    ds64.extend_from_slice(&[0; 12]);
    let mut out = if bw64 { b"BW64" } else { b"RF64" }.to_vec();
    out.extend_from_slice(&u32::MAX.to_le_bytes());
    out.extend_from_slice(bytes.get(8..12).unwrap_or(&[]));
    out.extend(ds64);
    let size_at = bytes.len() - data_len - 4;
    out.extend_from_slice(bytes.get(12..size_at).unwrap_or(&[]));
    out.extend_from_slice(&u32::MAX.to_le_bytes());
    out.extend_from_slice(bytes.get(size_at + 4..).unwrap_or(&[]));
    out
}

/// A valid WAV: 100 frames of one encoding (8, 16, 24, 32-bit integer or 32,
/// 64-bit float), plain or `0xFFFE`, with or without an odd `LIST`, as `RIFF`,
/// `RF64` or `BW64`. Half of the files are at 48 kHz, the rest at other rates:
/// the widest steps that convert and one that doesn't are among them.
fn valid_wav() -> impl Strategy<Value = Vec<u8>> {
    (
        0usize..6,
        any::<bool>(),
        prop::sample::select(vec![1u16, 2, 64]),
        any::<bool>(),
        0u8..3,
        prop_oneof![
            Just(RATE),
            prop::sample::select(vec![999u32, 1_000, 44_100, 96_000, 768_000])
        ],
    )
        .prop_map(|(enc, ext, channels, list, kind, rate)| {
            let (code, bits) = [(1u16, 8u16), (1, 16), (1, 24), (1, 32), (3, 32), (3, 64)][enc];
            let fmt = if ext {
                extensible(code, channels, rate, bits, bits)
            } else {
                plain(code, channels, rate, bits)
            };
            let data = vec![0x40u8; 100 * usize::from(channels) * usize::from(bits / 8)];
            let odd: &[(&[u8; 4], &[u8])] = &[(b"LIST", b"odd")];
            let bytes = wav(&fmt, if list { odd } else { &[] }, &data);
            // The `LIST` goes before the audio, so `data` is the last chunk.
            match kind {
                0 => bytes,
                k => as_rf64(&bytes, k == 2, data.len()),
            }
        })
}

/// A chunk: any kind, any size field, up to 64 bytes of body.
fn chunk() -> impl Strategy<Value = Vec<u8>> {
    let kind = prop_oneof![
        Just(*b"fmt "),
        Just(*b"data"),
        Just(*b"ds64"),
        Just(*b"LIST"),
        any::<[u8; 4]>()
    ];
    let body = prop::collection::vec(any::<u8>(), 0..=64);
    (kind, 0u8..5, any::<u32>(), body).prop_map(|(kind, how, random, body)| {
        let size = match how {
            0 => body.len() as u32,
            1 => 0,
            2 => 1,
            3 => u32::MAX,
            _ => random,
        };
        let mut out = kind.to_vec();
        out.extend_from_slice(&size.to_le_bytes());
        out.extend(body);
        out
    })
}

/// 64 channels through the longest filter and the widest step up: the most
/// that a file's rate can ask for here.
#[test]
fn the_widest_conversions_stay_small_and_quick() {
    for rate in [1_000, 768_000] {
        let bytes = wav(&plain(1, 64, rate, 16), &[], &[0x40; 100 * 64 * 2]);
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.wav");
        std::fs::write(&p, &bytes).unwrap();
        let t = Instant::now();
        let seen = check_file(&p, bytes.len()).unwrap();
        println!("{rate} Hz: peak {} bytes, {:?}", seen.peak, t.elapsed());
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(cases(256)))]

    #[test]
    fn damaged_wavs_read_or_are_refused(
        mut bytes in valid_wav(),
        damages in prop::collection::vec(damage(), 1..=8),
    ) {
        for d in &damages {
            apply(&mut bytes, d);
        }
        check(&bytes)?;
    }

    #[test]
    fn random_headers_read_or_are_refused(
        chunks in prop::collection::vec(chunk(), 0..=20),
    ) {
        let mut bytes = b"RIFF\0\0\0\0WAVE".to_vec();
        bytes.extend(chunks.concat());
        check(&bytes)?;
        // The same chunks under the other magics (`ds64`, when the walk
        // meets it, is a chunk like the rest of them).
        for id in [b"RF64", b"BW64"] {
            bytes[..4].copy_from_slice(id);
            check(&bytes)?;
        }
    }
}

/// A sparse gigabyte of zeros: `RIFF....WAVE`, then empty chunks with no
/// name for ever; the walk stops at its limit instead of reading them all.
#[test]
fn a_gigabyte_of_empty_chunks_is_refused_at_once() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("x.wav");
    let mut f = std::fs::File::create(&p).unwrap();
    f.write_all(b"RIFF\0\0\0\0WAVE").unwrap();
    f.set_len(1 << 30).unwrap();
    drop(f);
    let t = Instant::now();
    let r = FileImporter.probe(&p);
    assert!(t.elapsed() < LIMIT, "took {:?}", t.elapsed());
    match r {
        Err(MediaError::Unsupported(m)) => assert!(m.contains("too many chunks"), "{m}"),
        other => panic!("{other:?}"),
    }
    // The decode refuses as quickly.
    let t = Instant::now();
    let r = FileImporter.decode(&p, 48_000, &mut |_| Ok(()), &AtomicBool::new(false));
    assert!(t.elapsed() < LIMIT, "took {:?}", t.elapsed());
    assert!(matches!(r, Err(MediaError::Unsupported(_))), "{r:?}");
}

/// A `data` size of 4 GB over 100 bytes: the frames are those present, and
/// nothing is allocated for the rest.
#[test]
fn a_header_promising_4_gb_allocates_nothing_for_it() {
    let mut bytes = wav(&plain(1, 2, 48_000, 16), &[], &[0x10; 100]);
    // The data size field is the 4 bytes before the last 100.
    let at = bytes.len() - 100 - 4;
    bytes[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("x.wav");
    std::fs::write(&p, &bytes).unwrap();
    let seen = check_file(&p, bytes.len()).unwrap();
    assert!(seen.peak < 16 * MIB, "peak {} bytes", seen.peak);
    assert_eq!(FileImporter.probe(&p).unwrap().frames, 25);
}

/// The generator's `RF64` files are really read (else the damage tests
/// would only ever test refusals).
#[test]
fn the_generated_rf64_files_read_in_full() {
    let data = vec![0x40u8; 100 * 2 * 3];
    let odd: &[(&[u8; 4], &[u8])] = &[(b"LIST", b"odd")];
    for bw64 in [false, true] {
        let bytes = wav(&plain(1, 2, 48_000, 24), odd, &data);
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.wav");
        std::fs::write(&p, as_rf64(&bytes, bw64, data.len())).unwrap();
        let info = FileImporter.probe(&p).unwrap();
        assert_eq!((info.channels, info.frames, info.bits), (2, 100, 24));
    }
}
