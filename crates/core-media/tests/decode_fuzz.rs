//! Hostile AIFF, FLAC, MP3 and M4A files never crash, hang or flood the
//! importer (host track H4, Task 4; Review Focus 5): byte damage to valid
//! files, and random bytes after each kind's magic, either read or are
//! refused, quickly and in bounded memory. A panic inside a decoder that is
//! caught as a refusal passes; each is counted by where it happened and
//! printed. `VIZDAW_FUZZ_CASES` sets the case count for a long run.

mod common;

use common::{Allocated, CountingAlloc, SILENT_AAC, aiff16, cases, flac, m4a, measure, mp3_frame};
use core_media::MediaError;
use core_media::export::{Container, ExportFormat, PcmWriter};
use core_media::import::{FileImporter, MediaImporter};
use core_model::format::BitDepth;
use proptest::prelude::*;
use proptest::test_runner::{Config, TestRunner};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, Once};
use std::time::{Duration, Instant};

#[global_allocator]
static ALLOC: CountingAlloc = CountingAlloc;

const MIB: usize = 1024 * 1024;
/// The rate every file is decoded at (the MP3s convert from 44.1 kHz).
const RATE: u32 = 48_000;
/// How long probing and decoding one file may take together.
const LIMIT: Duration = Duration::from_secs(2);
/// The most held at once.
const PEAK: usize = 64 * MIB;

/// Panics in the decoders' code, by where they happened.
static CAUGHT: Mutex<BTreeMap<String, usize>> = Mutex::new(BTreeMap::new());

/// A panic hook that counts the decoders' panics (`catch_unwind` turns them
/// into refusals) without printing them; any other panic prints as usual.
fn count_decoder_panics() {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| {
        let default = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let at = info
                .location()
                .map(|l| format!("{}:{}", l.file(), l.line()))
                .unwrap_or_default();
            if at.contains("symphonia") {
                *CAUGHT.lock().unwrap().entry(at).or_default() += 1;
            } else {
                default(info);
            }
        }));
    });
}

/// What both tests have seen so far (they run side by side).
fn print_caught(name: &str) {
    let caught = CAUGHT.lock().unwrap();
    println!(
        "after {name}: {} decoded, {} refused",
        DECODED.load(Ordering::Relaxed),
        REFUSED.load(Ordering::Relaxed),
    );
    println!(
        "{name}: {} decoder panics caught",
        caught.values().sum::<usize>()
    );
    for (at, n) in caught.iter() {
        println!("  {n} at {at}");
    }
}

/// `cases(256)` cases, and no failure file (there is no source file to put
/// it beside).
fn config() -> Config {
    Config {
        failure_persistence: None,
        ..Config::with_cases(cases(256))
    }
}

/// Files decoded, and refused.
static DECODED: AtomicUsize = AtomicUsize::new(0);
static REFUSED: AtomicUsize = AtomicUsize::new(0);

/// Probes and decodes `path`: both end in time, with `Ok` or a refusal, in
/// bounded memory, and what decodes is whole frames of what the probe says.
fn check_file(path: &std::path::Path) -> Result<Allocated, TestCaseError> {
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
    let counter = if got.is_ok() { &DECODED } else { &REFUSED };
    counter.fetch_add(1, Ordering::Relaxed);
    match &got {
        Ok(n) => {
            let info = probe
                .as_ref()
                .map_err(|e| TestCaseError::fail(format!("decoded but probe said {e:?}")))?;
            prop_assert_eq!(given, n * u64::from(info.channels));
        }
        Err(e) => prop_assert!(refusal(e), "decode: {e:?}"),
    }
    prop_assert!(seen.peak <= PEAK, "peak {} bytes: {probe:?}", seen.peak);
    Ok(seen)
}

/// Writes `bytes` to a temporary file and checks it.
fn check(bytes: &[u8]) -> Result<(), TestCaseError> {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("x");
    std::fs::write(&p, bytes).unwrap();
    check_file(&p)?;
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

/// An AIFF-C of floats, as the export writes it.
fn aifc() -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("x.aif");
    let fmt = ExportFormat {
        container: Container::Aiff,
        depth: BitDepth::Float32,
        rate: 48_000,
        dither: false,
        dither_stream: 0,
    };
    let mut w = PcmWriter::create(&p, &fmt, 2).unwrap();
    w.write(&[0.25; 400]).unwrap();
    w.finish().unwrap();
    std::fs::read(&p).unwrap()
}

/// The valid files the damage starts from: AIFF, AIFF-C, FLAC (two blocks),
/// MP3 bare and after an ID3 tag, and an AAC M4A.
fn fixtures() -> Vec<Vec<u8>> {
    let samples: Vec<i16> = (0..5_000).map(|i| ((i * 7_919) % 65_536) as i16).collect();
    let mut id3 = b"ID3\x04\x00\x00\x00\x00\x00\x0A".to_vec();
    id3.extend_from_slice(&[0; 10]);
    id3.extend(mp3_frame(9).repeat(6));
    vec![
        aiff16(2, 100, &[0x12; 400]),
        aifc(),
        flac(&samples, 5_000),
        mp3_frame(9).repeat(8),
        id3,
        m4a(
            &[0x11, 0x88, 0x56, 0xE5, 0x00],
            1,
            48_000,
            &vec![SILENT_AAC.to_vec(); 4],
        ),
    ]
}

/// The magic bytes `FileImporter` sends to the decoders.
fn magics() -> Vec<Vec<u8>> {
    vec![
        b"FORM\0\0\x10\0AIFF".to_vec(),
        b"FORM\0\0\x10\0AIFC".to_vec(),
        b"fLaC".to_vec(),
        b"ID3".to_vec(),
        vec![0xFF, 0xFB],
        vec![0xFF, 0xF3],
        b"\0\0\0\x20ftyp".to_vec(),
    ]
}

/// The fixtures themselves read (else the damage would only test refusals).
#[test]
fn the_fixtures_read_in_full() {
    for (k, bytes) in fixtures().iter().enumerate() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x");
        std::fs::write(&p, bytes).unwrap();
        let info = FileImporter.probe(&p).unwrap();
        let mut frames = 0u64;
        let n = FileImporter
            .decode(
                &p,
                info.sample_rate as u32,
                &mut |c| {
                    frames += (c.len() / usize::from(info.channels)) as u64;
                    Ok(())
                },
                &AtomicBool::new(false),
            )
            .unwrap();
        assert!(n > 0 && n == frames, "fixture {k}: {info:?}");
    }
}

#[test]
fn damaged_files_read_or_are_refused() {
    count_decoder_panics();
    let all = fixtures();
    let strategy = (0..all.len(), prop::collection::vec(damage(), 1..=8));
    let mut runner = TestRunner::new(config());
    let t = Instant::now();
    runner
        .run(&strategy, |(k, damages)| {
            let mut bytes = all[k].clone();
            for d in &damages {
                apply(&mut bytes, d);
            }
            check(&bytes)
        })
        .unwrap();
    println!("{:?}", t.elapsed());
    print_caught("damaged files");
}

#[test]
fn random_bytes_after_a_magic_read_or_are_refused() {
    count_decoder_panics();
    let all = magics();
    let strategy = (0..all.len(), prop::collection::vec(any::<u8>(), 0..=1024));
    let mut runner = TestRunner::new(config());
    let t = Instant::now();
    runner
        .run(&strategy, |(k, rest)| {
            let mut bytes = all[k].clone();
            bytes.extend(rest);
            check(&bytes)
        })
        .unwrap();
    println!("{:?}", t.elapsed());
    print_caught("random bytes");
}
