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
    // (ICMT), the samples (smpl), and a whole list (sdta's LIST).
    for (find, id, back) in [
        (*b"INAM", *b"ICMT", 0),
        (*b"smpl", *b"smpl", 0),
        (*b"sdta", *b"LIST", 8),
    ] {
        let mut f = tiny.clone();
        let at = f.windows(4).position(|w| w == find).unwrap() - back;
        f[at..at + 4].copy_from_slice(&id);
        f[at + 4..at + 8].copy_from_slice(&0xFFFF_FFF0u32.to_le_bytes());
        let path = dir.path().join("huge.sf2");
        std::fs::write(&path, &f).unwrap();
        let why = load(&path).unwrap_err();
        let id = std::str::from_utf8(&id).unwrap();
        assert!(
            why.contains(&format!("{id} chunk")) && why.contains("past the end of the file"),
            "{id}: {why}"
        );
    }

    // The good font still loads and plays.
    std::fs::write(dir.path().join("good.sf2"), &tiny).unwrap();
    plays(&load(&dir.path().join("good.sf2")).unwrap());

    // 0.8 s on an idle Mac: the limit catches a parse that hangs or
    // slows by an order, not a busy runner (review Minor 6).
    let took = began.elapsed();
    assert!(took < Duration::from_secs(10), "took {took:?}");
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
