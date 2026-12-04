//! Hostile AIFF files never crash VizDAW's AIFF reader or the importer
//! (host track H4, Task 4 fix round 2): byte damage to valid files, random
//! chunk sequences, and tags no tag parser could survive either read or are
//! refused, quickly and in bounded memory. `VIZDAW_FUZZ_CASES` sets the case
//! count for a long run.

mod common;

use common::{Allocated, CountingAlloc, cases, comm, form, measure, nested_chaps, scaled, ssnd};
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
/// holds, converted when it is at another rate. At most 16 MiB held, or
/// 32 MiB with the converter's filter.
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
    let refusal = |e: &MediaError| matches!(e, MediaError::Unsupported(_));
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
    let p = dir.path().join("x.aif");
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

/// The encodings: AIFF at 8, 16, 20, 24 and 32 bits, and AIFF-C as `NONE`,
/// `sowt`, `fl32`, `fl64` and `raw `.
const ENCODINGS: [(Option<&[u8; 4]>, u16, usize); 10] = [
    (None, 8, 1),
    (None, 16, 2),
    (None, 20, 3),
    (None, 24, 3),
    (None, 32, 4),
    (Some(b"NONE"), 16, 2),
    (Some(b"sowt"), 24, 3),
    (Some(b"fl32"), 32, 4),
    (Some(b"fl64"), 64, 8),
    (Some(b"raw "), 8, 1),
];

/// A valid AIFF: 100 frames of one encoding, 1, 2 or 64 channels, with or
/// without an odd `ANNO` and an `ID3 ` chunk of nested frames, `SSND` before
/// or after `COMM`, sometimes behind an ID3v2 tag. Half at 48 kHz, the rest
/// at other rates.
fn valid_aiff() -> impl Strategy<Value = Vec<u8>> {
    (
        0..ENCODINGS.len(),
        prop::sample::select(vec![1u16, 2, 64]),
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
        prop_oneof![
            Just(RATE),
            prop::sample::select(vec![999u32, 1_000, 44_100, 96_000, 768_000])
        ],
    )
        .prop_map(|(enc, channels, extra, ssnd_first, behind_tag, rate)| {
            let (code, bits, bytes) = ENCODINGS[enc];
            let kind = if code.is_some() { b"AIFC" } else { b"AIFF" };
            let data = vec![0x40u8; 100 * usize::from(channels) * bytes];
            let c = (b"COMM", comm(channels, 100, bits, rate, code));
            let s = (b"SSND", ssnd(&data));
            let mut chunks = if ssnd_first { vec![s, c] } else { vec![c, s] };
            if extra {
                chunks.insert(1, (b"ANNO", b"odd".to_vec()));
                chunks.insert(0, (b"ID3 ", nested_chaps(30)));
            }
            let file = form(kind, &chunks);
            if behind_tag {
                [nested_chaps(10), file].concat()
            } else {
                file
            }
        })
}

/// A chunk: any kind, any size field, up to 64 bytes of body.
fn chunk() -> impl Strategy<Value = Vec<u8>> {
    let kind = prop_oneof![
        Just(*b"COMM"),
        Just(*b"SSND"),
        Just(*b"ID3 "),
        Just(*b"MARK"),
        any::<[u8; 4]>()
    ];
    let body = prop_oneof![
        prop::collection::vec(any::<u8>(), 0..=64),
        Just(comm(2, 10, 16, 48_000, None)),
        Just(comm(1, u32::MAX, 32, 44_100, Some(b"fl32"))),
        Just(nested_chaps(3)),
    ];
    (kind, 0u8..5, any::<u32>(), body).prop_map(|(kind, how, random, body)| {
        let size = match how {
            0 => body.len() as u32,
            1 => 0,
            2 => 1,
            3 => u32::MAX,
            _ => random,
        };
        let mut out = kind.to_vec();
        out.extend_from_slice(&size.to_be_bytes());
        out.extend(body);
        out
    })
}

/// The generator's files are really read (else the damage tests would only
/// ever test refusals).
#[test]
fn the_generated_files_read_in_full() {
    for (code, bits, bytes) in ENCODINGS {
        let kind = if code.is_some() { b"AIFC" } else { b"AIFF" };
        let data = vec![0x40u8; 100 * 2 * bytes];
        let file = form(
            kind,
            &[
                (b"ID3 ", nested_chaps(30)),
                (b"SSND", ssnd(&data)),
                (b"ANNO", b"odd".to_vec()),
                (b"COMM", comm(2, 100, bits, RATE, code)),
            ],
        );
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.aif");
        std::fs::write(&p, [nested_chaps(10), file].concat()).unwrap();
        let info = FileImporter.probe(&p).unwrap();
        assert_eq!((info.channels, info.frames), (2, 100), "{code:?} {bits}");
        let mut n = 0;
        FileImporter
            .decode(
                &p,
                RATE,
                &mut |c| {
                    n += c.len();
                    Ok(())
                },
                &AtomicBool::new(false),
            )
            .unwrap();
        assert_eq!(n, 200);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(cases(256)))]

    #[test]
    fn damaged_aiffs_read_or_are_refused(
        mut bytes in valid_aiff(),
        damages in prop::collection::vec(damage(), 1..=8),
    ) {
        for d in &damages {
            apply(&mut bytes, d);
        }
        check(&bytes)?;
    }

    #[test]
    fn random_chunks_read_or_are_refused(
        chunks in prop::collection::vec(chunk(), 0..=20),
        aifc in any::<bool>(),
    ) {
        let mut bytes = b"FORM\0\0\0\0AIFF".to_vec();
        if aifc {
            bytes[8..].copy_from_slice(b"AIFC");
        }
        bytes.extend(chunks.concat());
        check(&bytes)?;
    }
}

/// A sparse gigabyte of zeros: `FORM....AIFF`, then empty chunks with no
/// name for ever; the walk stops at its limit instead of reading them all.
#[test]
fn a_gigabyte_of_empty_chunks_is_refused_at_once() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("x.aif");
    let mut f = std::fs::File::create(&p).unwrap();
    f.write_all(b"FORM\0\0\0\0AIFF").unwrap();
    f.set_len(1 << 30).unwrap();
    drop(f);
    for _ in 0..2 {
        let t = Instant::now();
        let r = FileImporter.probe(&p);
        assert!(t.elapsed() < LIMIT, "took {:?}", t.elapsed());
        match r {
            Err(MediaError::Unsupported(m)) => assert!(m.contains("too many chunks"), "{m}"),
            other => panic!("{other:?}"),
        }
        let t = Instant::now();
        let r = FileImporter.decode(&p, RATE, &mut |_| Ok(()), &AtomicBool::new(false));
        assert!(t.elapsed() < LIMIT, "took {:?}", t.elapsed());
        assert!(matches!(r, Err(MediaError::Unsupported(_))), "{r:?}");
    }
}

/// `COMM` promising 4 billion frames over 100 bytes: the frames are those
/// present, and nothing is allocated for the rest.
#[test]
fn a_header_promising_4_billion_frames_allocates_nothing_for_it() {
    let bytes = form(
        b"AIFF",
        &[
            (b"COMM", comm(2, u32::MAX, 16, RATE, None)),
            (b"SSND", ssnd(&[0x10; 100])),
        ],
    );
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("x.aif");
    std::fs::write(&p, &bytes).unwrap();
    let seen = check_file(&p, bytes.len()).unwrap();
    assert!(seen.peak < 16 * MIB, "peak {} bytes", seen.peak);
    assert_eq!(FileImporter.probe(&p).unwrap().frames, 25);
}
