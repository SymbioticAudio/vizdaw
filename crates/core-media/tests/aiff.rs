//! AIFF and AIFF-C through VizDAW's own reader (host track H4, Task 4 fix
//! round 2): every encoding sample for sample, chunks in any order, only
//! `COMM` and `SSND` read (no tag in a file is ever parsed), a cut file
//! reads what it holds, and what isn't read says why.

mod common;

use common::{CountingAlloc, aiff16, comm, ext80, form, measure, nested_chaps, ssnd};
use core_media::MediaError;
use core_media::caf::CafReader;
use core_media::export::{Container, ExportFormat, PcmWriter};
use core_media::import::{FileImporter, Imported, MediaImporter, import_file};
use core_model::format::{AudioFormat, BitDepth};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

#[global_allocator]
static ALLOC: CountingAlloc = CountingAlloc;

const KIND: &str = "this kind of audio file isn't read on this system; WAV, AIFF, FLAC, MP3 \
                    and M4A (AAC or ALAC) are";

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

/// Everything `FileImporter` decodes from `path` at `rate`; the probe agrees
/// on the frames.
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
    assert_eq!(info.frames, n);
    Ok(out)
}

fn go(src: &Path, pkg: &Path) -> Result<Vec<Imported>, MediaError> {
    let format = AudioFormat {
        sample_rate: 48_000,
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

/// A mono file at 48 kHz of `data` in `bits` (`code` for an AIFF-C).
fn mono(code: Option<&[u8; 4]>, bits: u16, frames: u32, data: &[u8]) -> Vec<u8> {
    let kind = if code.is_some() { b"AIFC" } else { b"AIFF" };
    form(
        kind,
        &[
            (b"COMM", comm(1, frames, bits, 48_000, code)),
            (b"SSND", ssnd(data)),
        ],
    )
}

/// A case of [`every_encoding_reads_its_samples`]: its name, the AIFF-C
/// compression (none: an AIFF), the bits `COMM` says, the samples' bytes and
/// the container's bits.
type Encoded = (&'static str, Option<&'static [u8; 4]>, u16, Vec<u8>, u32);

/// An attack file: its name, its bytes, and the samples it reads as, or the
/// refusal (`None`: any).
type Attack = (&'static str, Vec<u8>, Result<Vec<f32>, Option<String>>);

fn be(v: &[i64], bytes: usize) -> Vec<u8> {
    v.iter()
        .flat_map(|x| x.to_be_bytes()[8 - bytes..].to_vec())
        .collect()
}

fn le(v: &[i64], bytes: usize) -> Vec<u8> {
    v.iter()
        .flat_map(|x| x.to_le_bytes()[..bytes].to_vec())
        .collect()
}

#[test]
fn every_encoding_reads_its_samples() {
    let dir = tempfile::tempdir().unwrap();
    let want = [-1.0f32, 0.0, 0.5];
    let f32s: Vec<u8> = want.iter().flat_map(|v| v.to_be_bytes()).collect();
    let f64s: Vec<u8> = want
        .iter()
        .flat_map(|v| f64::from(*v).to_be_bytes())
        .collect();
    let cases: Vec<Encoded> = vec![
        ("8-bit", None, 8, be(&[-128, 0, 64], 1), 8),
        ("16-bit", None, 16, be(&[-32_768, 0, 16_384], 2), 16),
        ("24-bit", None, 24, be(&[-0x80_0000, 0, 0x40_0000], 3), 24),
        (
            "32-bit",
            None,
            32,
            be(&[-0x8000_0000, 0, 0x4000_0000], 4),
            32,
        ),
        // 20 bits, left-justified in 3 bytes: read at the container size.
        ("20-bit", None, 20, be(&[-0x80_0000, 0, 0x40_0000], 3), 24),
        ("NONE", Some(b"NONE"), 16, be(&[-32_768, 0, 16_384], 2), 16),
        ("twos", Some(b"twos"), 16, be(&[-32_768, 0, 16_384], 2), 16),
        (
            "sowt 16",
            Some(b"sowt"),
            16,
            le(&[-32_768, 0, 16_384], 2),
            16,
        ),
        (
            "sowt 24",
            Some(b"sowt"),
            24,
            le(&[-0x80_0000, 0, 0x40_0000], 3),
            24,
        ),
        ("fl32", Some(b"fl32"), 32, f32s.clone(), 32),
        ("FL32", Some(b"FL32"), 32, f32s, 32),
        ("fl64", Some(b"fl64"), 64, f64s, 64),
        ("raw", Some(b"raw "), 8, vec![0, 128, 192], 8),
    ];
    for (name, code, bits, data, container) in cases {
        let src = file(dir.path(), "x.aif", &mono(code, bits, 3, &data));
        let info = FileImporter.probe(&src).unwrap();
        assert_eq!(info.format_name, "AIFF", "{name}");
        assert_eq!(
            (info.sample_rate, info.channels, info.bits, info.frames),
            (48_000.0, 1, container, 3),
            "{name}"
        );
        assert_eq!(decoded(&src, 48_000).unwrap(), want, "{name}");
    }
}

#[test]
fn stereo_stays_interleaved() {
    let dir = tempfile::tempdir().unwrap();
    let data = be(&[16_384, -16_384, 0, 8_192], 2);
    let bytes = form(
        b"AIFF",
        &[
            (b"COMM", comm(2, 2, 16, 44_100, None)),
            (b"SSND", ssnd(&data)),
        ],
    );
    let src = file(dir.path(), "x.aif", &bytes);
    assert_eq!(FileImporter.probe(&src).unwrap().sample_rate, 44_100.0);
    assert_eq!(decoded(&src, 44_100).unwrap(), [0.5, -0.5, 0.0, 0.25]);
}

/// The export's own AIFF and AIFF-C (float) files, sample for sample.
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
        let r = CafReader::open(&pkg.join(&got[0].path)).unwrap();
        let mut out = vec![0.0; 2_000];
        r.read(0, &mut out, &mut Vec::new()).unwrap();
        assert!(out == wanted, "{depth:?}");
    }
}

/// A damaged rate (here about 1e308) is refused in a short sentence, not
/// one of 300 digits.
#[test]
fn an_unusable_rate_is_refused_briefly() {
    let dir = tempfile::tempdir().unwrap();
    let mut c = comm(1, 2, 16, 44_100, None);
    c[8..18].copy_from_slice(&[0x43, 0xFE, 0xC0, 0, 0, 0, 0, 0, 0, 0]);
    let src = file(
        dir.path(),
        "huge.aif",
        &form(b"AIFF", &[(b"COMM", c), (b"SSND", ssnd(&[0; 4]))]),
    );
    let e = FileImporter.probe(&src).unwrap_err().to_string();
    assert_eq!(e, refusal(&src, "an unusable sample rate"));
}

#[test]
fn the_rate_is_the_80_bit_one() {
    let dir = tempfile::tempdir().unwrap();
    for rate in [8_000, 22_050, 44_100, 96_000, 768_000] {
        let bytes = form(
            b"AIFF",
            &[
                (b"COMM", comm(1, 2, 16, rate, None)),
                (b"SSND", ssnd(&[0; 4])),
            ],
        );
        let src = file(dir.path(), "x.aif", &bytes);
        assert_eq!(
            FileImporter.probe(&src).unwrap().sample_rate,
            f64::from(rate)
        );
    }
    // An old rate that isn't whole (22 254.545… Hz) rounds to the nearest.
    let mut c = comm(1, 2, 16, 22_254, None);
    c[8..18].copy_from_slice(&[0x40, 0x0D, 0xAD, 0xDD, 0x17, 0x45, 0xD1, 0x74, 0x58, 0x00]);
    let src = file(
        dir.path(),
        "y.aif",
        &form(b"AIFF", &[(b"COMM", c), (b"SSND", ssnd(&[0; 4]))]),
    );
    assert_eq!(FileImporter.probe(&src).unwrap().sample_rate, 22_255.0);
}

/// `SSND` before `COMM`, odd-sized chunks between, and a tag no parser of
/// tags could survive (Task 4 review C1): only `COMM` and `SSND` are read.
#[test]
fn chunks_come_in_any_order_and_the_rest_is_never_read() {
    let dir = tempfile::tempdir().unwrap();
    let data = be(&[16_384, -16_384, 8_192], 2);
    let bytes = form(
        b"AIFF",
        &[
            (b"ID3 ", nested_chaps(39_000)),
            (b"SSND", ssnd(&data)),
            (b"ANNO", b"odd".to_vec()),
            (b"COMM", comm(1, 3, 16, 48_000, None)),
            (b"MARK", vec![0xFF; 7]),
        ],
    );
    let src = file(dir.path(), "x.aif", &bytes);
    let (got, seen) = measure(|| decoded(&src, 48_000));
    assert_eq!(got.unwrap(), [0.5, -0.5, 0.25]);
    assert!(seen.peak < 1 << 20, "peak {} bytes", seen.peak);
    // Behind leading ID3v2 tags too.
    let tagged = [nested_chaps(2_400), bytes].concat();
    let src = file(dir.path(), "y.aif", &tagged);
    assert_eq!(decoded(&src, 48_000).unwrap(), [0.5, -0.5, 0.25]);
}

/// What `COMM` says is cut to what `SSND` and the file hold, in whole frames.
#[test]
fn a_cut_file_reads_what_is_there() {
    let dir = tempfile::tempdir().unwrap();
    let data = be(&(0..1_000).map(|i| i * 30).collect::<Vec<_>>(), 2);
    let mut bytes = form(
        b"AIFF",
        &[
            (b"COMM", comm(2, 500, 16, 48_000, None)),
            (b"SSND", ssnd(&data)),
        ],
    );
    let whole = bytes.len();
    bytes.truncate(whole - 1_000 - 2);
    let src = file(dir.path(), "x.aif", &bytes);
    // 1000 bytes and a half frame gone: 249 whole frames of 4 bytes.
    let got = decoded(&src, 48_000).unwrap();
    assert_eq!(got.len(), 2 * 249);
    assert_eq!(got[3], 90.0 / 32_768.0);
    // `COMM` saying fewer frames than are there: its count.
    let bytes = form(
        b"AIFF",
        &[
            (b"COMM", comm(2, 100, 16, 48_000, None)),
            (b"SSND", ssnd(&data)),
        ],
    );
    let src = file(dir.path(), "y.aif", &bytes);
    assert_eq!(decoded(&src, 48_000).unwrap().len(), 2 * 100);
}

#[test]
fn what_the_reader_does_not_read_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let data = [0u8; 8];
    let ok = |c: Vec<u8>| form(b"AIFC", &[(b"COMM", c), (b"SSND", ssnd(&data))]);
    let mut c0 = comm(1, 2, 16, 48_000, None);
    c0[8..18].copy_from_slice(&[0; 10]);
    let many: Vec<(&[u8; 4], Vec<u8>)> = (0..1_100).map(|_| (b"ANNO", vec![])).collect();
    let cases: Vec<(Vec<u8>, String)> = vec![
        (
            ok(comm(1, 2, 8, 48_000, Some(b"ulaw"))),
            "an AIFF-C compressed as 'ulaw' isn't read".into(),
        ),
        (
            ok(comm(1, 2, 16, 48_000, Some(b"\x01ab\xFF"))),
            "an AIFF-C compressed as '?ab?' isn't read".into(),
        ),
        (
            ok(comm(1, 2, 16, 48_000, Some(b"raw "))),
            "an AIFF-C compressed as 'raw ' isn't read".into(),
        ),
        (
            mono(None, 0, 2, &data),
            "0-bit AIFF isn't read; use 1 to 32-bit PCM or 32 or 64-bit float".into(),
        ),
        (
            mono(None, 33, 2, &data),
            "33-bit AIFF isn't read; use 1 to 32-bit PCM or 32 or 64-bit float".into(),
        ),
        (
            form(b"AIFF", &[(b"COMM", comm(0, 2, 16, 48_000, None))]),
            "0 channels (1 to 64 are read)".into(),
        ),
        (
            form(b"AIFF", &[(b"COMM", c0)]),
            "an unusable sample rate".into(),
        ),
        (
            form(b"AIFF", &[(b"SSND", ssnd(&data))]),
            "no COMM chunk".into(),
        ),
        (
            form(b"AIFF", &[(b"COMM", vec![]), (b"SSND", ssnd(&data))]),
            "damaged COMM chunk".into(),
        ),
        (
            form(b"AIFF", &[(b"SSND", vec![0; 4])]),
            "damaged SSND chunk".into(),
        ),
        (form(b"AIFF", &many), "too many chunks".into()),
    ];
    for (k, (bytes, why)) in cases.into_iter().enumerate() {
        let src = file(dir.path(), &format!("{k}.aif"), &bytes);
        let want = refusal(&src, &why);
        assert_eq!(FileImporter.probe(&src).unwrap_err().to_string(), want);
        assert_eq!(decoded(&src, 48_000).unwrap_err().to_string(), want);
    }
    // No `SSND` and no frames: nothing to read.
    let src = file(
        dir.path(),
        "none.aif",
        &form(b"AIFF", &[(b"COMM", comm(1, 0, 16, 48_000, None))]),
    );
    assert_eq!(FileImporter.probe(&src).unwrap().frames, 0);
}

/// The channel count is checked before anything is read for them.
#[test]
fn a_file_with_65_channels_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    for channels in [65, 30_000, u16::MAX] {
        let src = file(dir.path(), "x.aif", &aiff16(channels, 10, &[0; 1_000]));
        let want = refusal(&src, &format!("{channels} channels (1 to 64 are read)"));
        let (r, seen) = measure(|| FileImporter.probe(&src));
        assert_eq!(r.unwrap_err().to_string(), want);
        assert!(seen.peak < 1 << 20, "peak {} bytes", seen.peak);
    }
    // 64 are read.
    let src = file(dir.path(), "y.aif", &aiff16(64, 10, &[0; 64 * 10 * 2]));
    assert_eq!(FileImporter.probe(&src).unwrap().channels, 64);
    assert_eq!(decoded(&src, 48_000).unwrap().len(), 64 * 10);
}

/// The review's attack files (Task 4 fix round 2). A `FORM` after anything
/// but leading ID3v2 tags is not an AIFF; a `COMM` whose declared length
/// isn't its contents' moves only our walk, which reads nothing else.
#[test]
fn the_reviews_attack_files_are_read_or_refused_in_bounded_memory() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = dir.path().join("pkg");
    let data = be(&[16_384, -16_384, 8_192], 2);
    let tagged = form(
        b"AIFF",
        &[
            (b"COMM", comm(1, 3, 16, 48_000, None)),
            (b"ID3 ", nested_chaps(39_000)),
            (b"SSND", ssnd(&data)),
        ],
    );
    let empty_id3 = b"ID3\x03\x00\x00\x00\x00\x00\x00".to_vec();
    // A COMM that says 100 bytes, holding an `ID3 ` chunk at its byte 18;
    // and one that says 0, its 18 bytes and an `ID3 ` chunk after it.
    let id3_chunk = |levels| {
        let tag = nested_chaps(levels);
        [
            b"ID3 ".to_vec(),
            (tag.len() as u32).to_be_bytes().to_vec(),
            tag,
        ]
        .concat()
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
    let ssnd_chunk = [
        b"SSND".to_vec(),
        (data.len() as u32 + 8).to_be_bytes().to_vec(),
        ssnd(&data),
    ]
    .concat();
    let comm_says = |says: u32| {
        [
            b"COMM".to_vec(),
            says.to_be_bytes().to_vec(),
            comm(1, 3, 16, 48_000, None),
        ]
        .concat()
    };
    // `Err(None)`: refused, the sentence depending on what the tag's bytes
    // look like to the walk or the probe.
    let cases: Vec<Attack> = vec![
        (
            "a.aif",
            [b"x".to_vec(), tagged.clone()].concat(),
            Err(Some(KIND.into())),
        ),
        (
            "b.aif",
            [empty_id3.clone(), b"xyz".to_vec(), tagged.clone()].concat(),
            Err(None),
        ),
        (
            "c.aif",
            raw_form([ssnd_chunk.clone(), comm_says(100), id3_chunk(39_000)].concat()),
            Ok(vec![0.5, -0.5, 0.25]),
        ),
        (
            "d.aif",
            raw_form([comm_says(100), id3_chunk(39_000), ssnd_chunk.clone()].concat()),
            Err(None),
        ),
        (
            "e.aif",
            raw_form([comm_says(0), id3_chunk(39_000), ssnd_chunk].concat()),
            Err(Some("damaged COMM chunk".into())),
        ),
    ];
    for (name, bytes, want) in cases {
        let src = file(dir.path(), name, &bytes);
        let t = Instant::now();
        let ((got, imported), seen) = measure(|| (decoded(&src, 48_000), go(&src, &pkg)));
        let took = t.elapsed();
        println!(
            "{name}: {:?} in {took:?}, peak {} bytes",
            got.as_ref().map(|g| g.len()),
            seen.peak
        );
        assert!(seen.peak < 16 << 20, "{name}: peak {} bytes", seen.peak);
        assert!(took < Duration::from_secs(2), "{name}: {took:?}");
        match want {
            Ok(samples) => {
                assert_eq!(got.unwrap(), samples, "{name}");
                assert_eq!(imported.unwrap()[0].length_frames, 3, "{name}");
            }
            Err(Some(why)) => {
                let want = refusal(&src, &why);
                assert_eq!(got.unwrap_err().to_string(), want, "{name}");
                assert_eq!(imported.unwrap_err().to_string(), want, "{name}");
            }
            Err(None) => {
                // An empty read is refused by the import.
                if let Ok(g) = &got {
                    assert!(g.is_empty(), "{name}");
                }
                for e in [got.err(), imported.err()].into_iter().flatten() {
                    assert!(matches!(e, MediaError::Unsupported(_)), "{name}: {e:?}");
                }
            }
        }
    }
    // The 80-bit rate helper the tests build files with.
    assert_eq!(ext80(48_000), [0x40, 0x0E, 0xBB, 0x80, 0, 0, 0, 0, 0, 0]);
}
