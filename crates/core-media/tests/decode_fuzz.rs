//! Hostile AIFF, FLAC, MP3 and M4A files never crash, hang or flood the
//! importer (host track H4, Task 4; Review Focus 5): byte damage to valid
//! files, and random bytes after each kind's magic, either read or are
//! refused, quickly and in bounded memory. A panic inside a decoder that is
//! caught as a refusal passes; each is counted by where it happened and
//! printed. `VIZDAW_FUZZ_CASES` sets the case count for a long run.

mod common;

use common::{
    Allocated, Codec, CountingAlloc, SILENT_AAC, Said, aiff16, alac_m4a, cases, flac, m4a, measure,
    mp3_frame, mp4, nested_chaps, smpb,
};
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

/// What an M4A says of its trim (Task 5): an edit list with a roll group,
/// and a tag.
fn trimmed() -> Said {
    Said {
        edits: Some((0, vec![(100, -1), (3_000, 1_024)])),
        roll: Some(vec![-1]),
        tag: Some(smpb(2_112, 0, 2_000)),
        ..Said::default()
    }
}

/// An AIFF with an `ID3 ` chunk of nested CHAP frames.
fn aiff_with_id3() -> Vec<u8> {
    let tag = nested_chaps(40);
    let mut body = aiff16(2, 100, &[0x12; 400])[8..].to_vec();
    body.extend_from_slice(b"ID3 ");
    body.extend_from_slice(&(tag.len() as u32).to_be_bytes());
    body.extend(&tag);
    if tag.len() % 2 == 1 {
        body.push(0);
    }
    [
        b"FORM".to_vec(),
        (body.len() as u32).to_be_bytes().to_vec(),
        body,
    ]
    .concat()
}

/// The valid files the damage starts from: AIFF, AIFF-C, FLAC (two blocks),
/// MP3 bare and after an ID3 tag, MP3 and AIFF with a tag of nested CHAP
/// frames (Task 4 review C1), an AAC M4A plain and with an edit list and a
/// tag, and an ALAC M4A with them.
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
        [nested_chaps(40), mp3_frame(9).repeat(6)].concat(),
        aiff_with_id3(),
        m4a(
            &[0x11, 0x88, 0x56, 0xE5, 0x00],
            1,
            48_000,
            &vec![SILENT_AAC.to_vec(); 4],
        ),
        mp4(
            Codec::Aac(&[0x11, 0x88]),
            1,
            48_000,
            &vec![(SILENT_AAC.to_vec(), 1024); 4],
            &trimmed(),
        ),
        alac_m4a(&samples[..4_500], 48_000, &trimmed()),
    ]
}

/// The Task 4 review's attack files (fix round 2): an AIFF with a nested
/// tag in an `ID3 ` chunk after a byte of junk, after an empty ID3v2 tag and
/// junk, and with a `COMM` whose declared length (100, 0) hides that chunk.
fn attacks() -> Vec<Vec<u8>> {
    let aiff = aiff_with_id3();
    let tag = nested_chaps(40);
    let id3 = [
        b"ID3 ".to_vec(),
        (tag.len() as u32).to_be_bytes().to_vec(),
        tag,
    ]
    .concat();
    let comm = |says: u32| {
        let mut c = b"COMM".to_vec();
        c.extend_from_slice(&says.to_be_bytes());
        c.extend_from_slice(&aiff16(2, 100, &[])[20..38]);
        c
    };
    let ssnd = |data: &[u8]| {
        let mut c = b"SSND".to_vec();
        c.extend_from_slice(&(data.len() as u32 + 8).to_be_bytes());
        c.extend_from_slice(&[0; 8]);
        c.extend_from_slice(data);
        c
    };
    let raw_form = |body: Vec<u8>| {
        [
            b"FORM".to_vec(),
            (body.len() as u32 + 4).to_be_bytes().to_vec(),
            b"AIFF".to_vec(),
            body,
        ]
        .concat()
    };
    vec![
        [b"x".to_vec(), aiff.clone()].concat(),
        [b"ID3\x03\x00\x00\x00\x00\x00\x00xyz".to_vec(), aiff].concat(),
        raw_form([ssnd(&[0x12; 400]), comm(100), id3.clone()].concat()),
        raw_form([comm(100), id3.clone(), ssnd(&[0x12; 400])].concat()),
        raw_form([comm(0), id3, ssnd(&[0x12; 400])].concat()),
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

/// A box of `kind` around `body`, whose size field is right, 0, 1 (with a
/// 64-bit size that may be anything), or anything.
#[derive(Debug, Clone)]
enum Size {
    Right,
    Zero,
    Large(u64),
    Any(u32),
}

fn sized(kind: &[u8; 4], size: &Size, body: &[u8]) -> Vec<u8> {
    let right = body.len() as u64 + 8;
    let mut out = match size {
        Size::Right => (right as u32).to_be_bytes().to_vec(),
        Size::Zero => vec![0; 4],
        Size::Large(_) => 1u32.to_be_bytes().to_vec(),
        Size::Any(n) => n.to_be_bytes().to_vec(),
    };
    out.extend_from_slice(kind);
    if let Size::Large(n) = size {
        out.extend_from_slice(&n.to_be_bytes());
    }
    out.extend_from_slice(body);
    out
}

/// The kinds the trim walk looks into or at.
const KINDS: [&[u8; 4]; 14] = [
    b"moov", b"trak", b"mdia", b"minf", b"stbl", b"edts", b"elst", b"sgpd", b"udta", b"meta",
    b"ilst", b"----", b"name", b"data",
];

/// A tree of boxes of [`KINDS`], with any sizes, up to `depth` deep.
fn tree(depth: u32) -> impl Strategy<Value = Vec<u8>> {
    let size = prop_oneof![
        4 => Just(Size::Right),
        1 => Just(Size::Zero),
        1 => any::<u64>().prop_map(Size::Large),
        1 => (0u32..64).prop_map(Size::Any),
        1 => any::<u32>().prop_map(Size::Any),
    ];
    let leaf = (
        0..KINDS.len(),
        size.clone(),
        prop::collection::vec(any::<u8>(), 0..48),
    )
        .prop_map(|(k, s, body)| sized(KINDS[k], &s, &body));
    leaf.prop_recursive(depth, 64, 4, move |inner| {
        (
            0..KINDS.len(),
            size.clone(),
            prop::collection::vec(inner, 1..4),
        )
            .prop_map(|(k, s, children)| sized(KINDS[k], &s, &children.concat()))
    })
}

/// Hostile box trees where the trim walk reads them (Task 5): in the movie,
/// in the sample table, and after the audio, of an M4A that is otherwise
/// whole. Each reads or is refused, quickly and in bounded memory.
#[test]
fn odd_box_trees_read_or_are_refused() {
    count_decoder_panics();
    let strategy = (0..3usize, tree(6), any::<bool>());
    let mut runner = TestRunner::new(config());
    let t = Instant::now();
    runner
        .run(&strategy, |(place, odd, alac)| {
            let mut said = trimmed();
            match place {
                0 => said.in_moov = odd.clone(),
                1 => said.in_stbl = odd.clone(),
                _ => {}
            }
            let mut bytes = if alac {
                let samples: Vec<i16> = (0..5_000).map(|i| (i * 13) as i16).collect();
                alac_m4a(&samples, 48_000, &said)
            } else {
                mp4(
                    Codec::Aac(&[0x11, 0x88]),
                    1,
                    48_000,
                    &vec![(SILENT_AAC.to_vec(), 1024); 4],
                    &said,
                )
            };
            if place == 2 {
                bytes.extend(odd);
            }
            check(&bytes)
        })
        .unwrap();
    println!("{:?}", t.elapsed());
    print_caught("odd box trees");
}

#[test]
fn the_reviews_attack_files_read_or_are_refused() {
    count_decoder_panics();
    let all = attacks();
    for bytes in &all {
        check(bytes).unwrap();
    }
    let strategy = (0..all.len(), prop::collection::vec(damage(), 0..=8));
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
    print_caught("attack files");
}
