//! The SoundFont itself (plan H5, Task 3): a broken file is refused in
//! words, never a panic (Review Focus 4), and the real General MIDI font
//! sounds in every program and drum note at a level beside the others.
//!
//! The real-font tests read the font from `VIZDAW_SOUNDFONT` and pass
//! without it, unless `VIZDAW_REQUIRE_SOUNDFONT=1` makes that a failure.

mod common;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use common::rms;
use core_engine::backend::{InstrumentNode, StereoBuf};
use core_synth::testing::{TINY_PRESETS, tiny_font};
use core_synth::{FONT_ENV, GmSynth, SoundFont, load};

const RATE: f64 = 48_000.0;
const MAX: u32 = 1024;

/// A small xorshift generator: the same "random" changes on every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// A 16-bit mono WAV of a short tone.
fn wav() -> Vec<u8> {
    let samples: Vec<u8> = (0..4_800)
        .flat_map(|i| (((i % 100) as i16 - 50) * 300).to_le_bytes())
        .collect();
    let mut fmt = Vec::new();
    fmt.extend(1u16.to_le_bytes()); // PCM
    fmt.extend(1u16.to_le_bytes()); // mono
    fmt.extend(48_000u32.to_le_bytes());
    fmt.extend(96_000u32.to_le_bytes());
    fmt.extend(2u16.to_le_bytes());
    fmt.extend(16u16.to_le_bytes());
    let mut body = b"WAVE".to_vec();
    for (id, data) in [(b"fmt ", &fmt), (b"data", &samples)] {
        body.extend(id);
        body.extend((data.len() as u32).to_le_bytes());
        body.extend(data);
    }
    let mut out = b"RIFF".to_vec();
    out.extend((body.len() as u32).to_le_bytes());
    out.extend(body);
    out
}

/// Where sample header `i`'s rate is in the tiny font.
fn rate_at(font: &[u8], i: usize) -> usize {
    let shdr = font.windows(4).position(|w| w == b"shdr").unwrap();
    shdr + 8 + 46 * i + 36
}

/// The tiny font with sample header `i`'s rate set to `rate`.
fn with_rate(i: usize, rate: i32) -> Vec<u8> {
    let mut f = tiny_font();
    let at = rate_at(&f, i);
    f[at..at + 4].copy_from_slice(&rate.to_le_bytes());
    f
}

/// Plays every tiny preset at its edges (lowest, middle and highest key,
/// pitch bent both ways) for a few blocks: a font that loads must render.
fn plays(font: &Arc<SoundFont>) {
    let Ok(mut s) = GmSynth::new(font, RATE, MAX) else {
        return;
    };
    let mut out = StereoBuf::new(MAX);
    for &(bank, program, _) in &TINY_PRESETS {
        let ch = if bank == 128 { 9 } else { 0 };
        s.midi(0, &[0xC0 | ch, program as u8]);
        for key in [0, 60, 127] {
            s.midi(0, &[0x90 | ch, key, 127]);
        }
        for bend in [[0x00, 0x00], [0x7F, 0x7F]] {
            s.midi(0, &[0xE0 | ch, bend[0], bend[1]]);
            for _ in 0..4 {
                s.render(MAX, &mut out);
            }
        }
        s.reset();
        s.render(MAX, &mut out);
    }
}

#[test]
fn broken_fonts_are_refused() {
    let began = Instant::now();
    let tiny = tiny_font();
    // (what, bytes, refused for certain)
    let mut cases: Vec<(String, Vec<u8>, bool)> = vec![
        ("an empty file".into(), Vec::new(), true),
        ("a WAV".into(), wav(), true),
    ];
    for cut in (0..tiny.len()).step_by(64) {
        cases.push((format!("cut at byte {cut}"), tiny[..cut].to_vec(), true));
    }
    let mut rng = Rng(0x5EED_F0E7);
    let mut all = tiny.clone();
    for n in 0..200 {
        let (at, value) = (rng.below(tiny.len()), rng.next() as u8);
        let mut one = tiny.clone();
        one[at] = value;
        all[at] = value;
        cases.push((format!("change {n}: byte {at} = {value}"), one, false));
    }
    cases.push(("all 200 changes".into(), all, false));
    // A sample the player can't step through (re-review of Task 1, Minor 1).
    for rate in [0, -48_000, i32::MIN, 1_000_001, i32::MAX] {
        cases.push((format!("a sample at {rate} Hz"), with_rate(2, rate), true));
    }

    // The player's own panics on a broken font, caught by `load`, would
    // fill the output: quiet on this test's thread only.
    let noisy = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let player = info
            .location()
            .is_some_and(|l| l.file().contains("rustysynth"));
        if !player || std::thread::current().name() != Some("broken_fonts_are_refused") {
            noisy(info);
        }
    }));
    let dir = tempfile::tempdir().unwrap();
    for (what, bytes, must_refuse) in &cases {
        let path = dir.path().join("font.sf2");
        std::fs::write(&path, bytes).unwrap();
        let loaded = catch_unwind(AssertUnwindSafe(|| load(&path)))
            .unwrap_or_else(|_| panic!("{what}: load panicked"));
        match loaded {
            Err(why) => {
                assert!(why.ends_with('.'), "{what}: {why:?} isn't a sentence");
            }
            Ok(font) => {
                assert!(!must_refuse, "{what}: loaded");
                assert!(
                    catch_unwind(AssertUnwindSafe(|| plays(&font))).is_ok(),
                    "{what}: loaded, then panicked while playing"
                );
            }
        }
    }

    let _ = std::panic::take_hook();

    // Over 1 GB (sparse, so it takes no disk): refused before it is read.
    let big = dir.path().join("big.sf2");
    std::fs::File::create(&big)
        .unwrap()
        .set_len((1 << 30) + 1)
        .unwrap();
    let why = load(&big).unwrap_err();
    assert!(why.contains("1 GB"), "{why}");

    // A chunk claiming more than the file holds (4 GB) is refused by name
    // before the player allocates for it (review Minor 5): an INFO string
    // (ICMT) and the samples (smpl).
    for (find, id) in [(*b"INAM", *b"ICMT"), (*b"smpl", *b"smpl")] {
        let mut f = tiny.clone();
        let at = find_at(&f, &find);
        f[at..at + 4].copy_from_slice(&id);
        f[at + 4..at + 8].copy_from_slice(&0xFFFF_FFF0u32.to_le_bytes());
        let why = load(&write(dir.path(), &f)).unwrap_err();
        let id = std::str::from_utf8(&id).unwrap();
        assert!(
            why.contains(&format!("{id} chunk")) && why.contains("past the end of the file"),
            "{id}: {why}"
        );
    }
    // A list's own size allocates nothing; the player reads past it and
    // refuses what it finds.
    let mut f = tiny.clone();
    let at = find_at(&f, b"sdta") - 4;
    f[at..at + 4].copy_from_slice(&0xFFFF_FFF0u32.to_le_bytes());
    assert!(load(&write(dir.path(), &f)).is_err());

    // Bags whose generator indices go up and down (0, 65535, 0, …) over a
    // full generator list: the player would copy the whole list for every
    // other zone (final review I-2; 64 GB from a 2 MB file). Here 32
    // copies of 256 KB, small enough that the player's own load can't
    // harm the machine; the check refuses before it runs.
    for (bags, gens) in [(*b"ibag", *b"igen"), (*b"pbag", *b"pgen")] {
        let mut f = tiny.clone();
        let up_down: Vec<u8> = (0..64u32)
            .flat_map(|i| [if i % 2 == 0 { 0u16 } else { 65_535 }, 0].map(u16::to_le_bytes))
            .flatten()
            .collect();
        replace_chunk(&mut f, &bags, &up_down);
        replace_chunk(&mut f, &gens, &vec![0u8; 4 * 65_536]);
        let bags = std::str::from_utf8(&bags).unwrap();
        match load(&write(dir.path(), &f)) {
            Err(why) => assert!(why.contains(bags), "{bags}: {why}"),
            Ok(_) => panic!("{bags} up and down: loaded"),
        }
    }

    // The good font still loads and plays.
    std::fs::write(dir.path().join("good.sf2"), &tiny).unwrap();
    plays(&load(&dir.path().join("good.sf2")).unwrap());

    // 0.8 s on an idle Mac: the limit catches a parse that hangs or
    // slows by an order, not a busy runner (review Minor 6).
    let took = began.elapsed();
    assert!(took < Duration::from_secs(10), "took {took:?}");
}

/// Where `id` first is in `f`.
fn find_at(f: &[u8], id: &[u8; 4]) -> usize {
    f.windows(4).position(|w| w == id).unwrap()
}

/// `f` as a file in `dir` (the same name each time).
fn write(dir: &Path, f: &[u8]) -> std::path::PathBuf {
    let path = dir.join("font.sf2");
    std::fs::write(&path, f).unwrap();
    path
}

/// Inserts `bytes` at `at`, growing the list `list` and the RIFF chunk by
/// as much.
fn insert(f: &mut Vec<u8>, at: usize, bytes: &[u8], list: &[u8; 4]) {
    f.splice(at..at, bytes.iter().copied());
    for size_at in [4, find_at(f, list) - 4] {
        let size = u32::from_le_bytes(f[size_at..size_at + 4].try_into().unwrap());
        let size = size + bytes.len() as u32;
        f[size_at..size_at + 4].copy_from_slice(&size.to_le_bytes());
    }
}

/// Replaces the body of chunk `id` (in pdta) with `body`, fixing the
/// chunk's, pdta's and the RIFF chunk's sizes.
fn replace_chunk(f: &mut Vec<u8>, id: &[u8; 4], body: &[u8]) {
    let at = find_at(f, id);
    let old = u32::from_le_bytes(f[at + 4..at + 8].try_into().unwrap()) as usize;
    f.splice(at + 8..at + 8 + old, body.iter().copied());
    f[at + 4..at + 8].copy_from_slice(&(body.len() as u32).to_le_bytes());
    let grow = body.len() as i64 - old as i64;
    for size_at in [4, find_at(f, b"pdta") - 4] {
        let size = u32::from_le_bytes(f[size_at..size_at + 4].try_into().unwrap());
        let size = (i64::from(size) + grow) as u32;
        f[size_at..size_at + 4].copy_from_slice(&size.to_le_bytes());
    }
}

#[test]
fn the_check_reads_the_file_as_the_player_does() {
    // The size check walks the chunks the player reads, in its order and
    // with its steps (re-review N1, N2), so nothing the player reads
    // safely is refused, and every size it allocates for is checked.
    let tiny = tiny_font();
    let dir = tempfile::tempdir().unwrap();
    let loads = |what: &str, f: &[u8]| match load(&write(dir.path(), f)) {
        Ok(font) => plays(&font),
        Err(why) => panic!("{what}: {why}"),
    };

    // The player ignores the RIFF size and anything after the three lists.
    let mut f = tiny.clone();
    f[4..8].copy_from_slice(&0xFFFF_FFF0u32.to_le_bytes());
    loads("a RIFF size past the end", &f);
    let mut f = tiny.clone();
    f.extend(b"JUNK");
    f.extend(0xFFFF_FFF0u32.to_le_bytes());
    f.extend([0u8; 100]);
    loads("bytes after the RIFF chunk", &f);

    // It adds no pad byte after an odd chunk: an unpadded 3-byte sm24.
    let mut f = tiny.clone();
    let smpl = find_at(&f, b"smpl");
    let end = smpl + 8 + u32::from_le_bytes(f[smpl + 4..smpl + 8].try_into().unwrap()) as usize;
    insert(&mut f, end, b"sm24\x03\0\0\0\x01\x02\x03", b"sdta");
    loads("an unpadded odd sm24", &f);

    // Where a walk of its own would part from the player's: ifil claims 8
    // bytes, the player reads its 4 and then an ICMT claiming 4 GB, which
    // a walk trusting ifil's size steps over.
    let mut f = tiny.clone();
    let ifil = find_at(&f, b"ifil");
    f[ifil + 4..ifil + 8].copy_from_slice(&8u32.to_le_bytes());
    let mut hidden = b"ICMT".to_vec();
    hidden.extend(0xFFFF_FFF0u32.to_le_bytes());
    hidden.extend([0u8; 4]);
    insert(&mut f, ifil + 12, &hidden, b"INFO");
    let why = load(&write(dir.path(), &f)).unwrap_err();
    assert!(why.contains("ICMT chunk"), "{why}");

    // Two million empty lists where INFO should be: refused at the first,
    // in constant memory, without reading the rest.
    let mut f = b"RIFF\0\0\0\0sfbk".to_vec();
    for _ in 0..2_000_000 {
        f.extend(b"LIST\x04\0\0\0INFO");
    }
    let riff = (f.len() - 8) as u32;
    f[4..8].copy_from_slice(&riff.to_le_bytes());
    let path = write(dir.path(), &f);
    let began = Instant::now();
    assert!(load(&path).is_err());
    let took = began.elapsed();
    assert!(took < Duration::from_millis(500), "took {took:?}");
}

/// The real font from `VIZDAW_SOUNDFONT`, loaded once for every test here;
/// `None` (skip) without it, unless `VIZDAW_REQUIRE_SOUNDFONT=1`.
fn real_font() -> Option<Arc<SoundFont>> {
    static FONT: OnceLock<Option<Arc<SoundFont>>> = OnceLock::new();
    let font = FONT.get_or_init(|| {
        let path = std::env::var_os(FONT_ENV).filter(|p| !p.is_empty())?;
        Some(load(Path::new(&path)).unwrap())
    });
    if font.is_none() {
        assert!(
            std::env::var("VIZDAW_REQUIRE_SOUNDFONT").as_deref() != Ok("1"),
            "VIZDAW_REQUIRE_SOUNDFONT=1, but {FONT_ENV} names no font"
        );
        eprintln!("skipped: {FONT_ENV} isn't set");
    }
    font.clone()
}

fn db(x: f64) -> f64 {
    20.0 * x.log10()
}

/// One second of `notes` on `ch` after program `program`, at velocity
/// 100, from a new synth: the left channel, then the right (a stereo
/// sample may sound on one side only).
fn play(font: &Arc<SoundFont>, program: u8, ch: u8, notes: &[u8]) -> Vec<f32> {
    let mut s = GmSynth::new(font, RATE, MAX).unwrap();
    s.midi(0, &[0xC0 | ch, program]);
    for &note in notes {
        s.midi(0, &[0x90 | ch, note, 100]);
    }
    let (mut left, mut right) = (Vec::new(), Vec::new());
    let mut out = StereoBuf::new(MAX);
    while left.len() < RATE as usize {
        s.render(MAX, &mut out);
        left.extend_from_slice(&out.left[..MAX as usize]);
        right.extend_from_slice(&out.right[..MAX as usize]);
    }
    left.extend(right);
    left
}

#[test]
fn the_whole_gm_set_sounds() {
    let Some(font) = real_font() else {
        return;
    };
    let quiet = 10f64.powf(-70.0 / 20.0);
    let mut silent = Vec::new();
    // Three octaves: some programs have no sample for every key (the
    // contrabass stops below C4).
    for program in 0..128u8 {
        let level = rms(&play(&font, program, 0, &[48, 60, 72]));
        if level <= quiet {
            silent.push(format!("program {program}: {:.1} dBFS", db(level)));
        }
    }
    for note in 35..=81u8 {
        let level = rms(&play(&font, 0, 9, &[note]));
        if level <= quiet {
            silent.push(format!("drum note {note}: {:.1} dBFS", db(level)));
        }
    }
    assert!(silent.is_empty(), "under -70 dBFS: {silent:?}");
}

#[test]
fn the_five_sounds_differ_and_are_level() {
    let Some(font) = real_font() else {
        return;
    };
    // Piano, Bass, Pad and Lead play C3 (note 48); Drums the snare (38).
    let five = [
        ("Piano", 0, 0, 48),
        ("Bass", 33, 0, 48),
        ("Pad", 89, 0, 48),
        ("Lead", 80, 0, 48),
        ("Drums", 0, 9, 38),
    ];
    let played: Vec<(&str, Vec<f32>)> = five
        .iter()
        .map(|&(name, program, ch, note)| (name, play(&font, program, ch, &[note])))
        .collect();
    for (name, x) in &played {
        let peak = x.iter().fold(0f32, |m, v| m.max(v.abs()));
        let peak = db(f64::from(peak));
        assert!(
            (-30.0..=-3.0).contains(&peak),
            "{name} peaks at {peak:.1} dBFS"
        );
    }
    for (i, (a, x)) in played.iter().enumerate() {
        for (b, y) in played.iter().skip(i + 1) {
            let diff: Vec<f32> = x.iter().zip(y).map(|(p, q)| p - q).collect();
            assert!(
                rms(&diff) > 0.1 * rms(x).max(rms(y)),
                "{a} and {b} sound the same"
            );
        }
    }
}
