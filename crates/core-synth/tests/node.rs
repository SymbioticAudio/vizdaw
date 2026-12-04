//! The synth node (plan H5, Task 1): notes start at their offsets, each
//! program plays its own sound, and no path leaves a note stuck.

mod common;

use std::sync::Arc;

use common::{assert_pitch, pitch, render, render_long, rms};
use core_engine::backend::{InstrumentNode, StereoBuf};
use core_synth::testing::{TINY_MONO_CLASS_KEY, TINY_PRESETS, TINY_STEREO_KEYS, tiny_font};
use core_synth::{GmSynth, SoundFont};

const RATE: f64 = 48_000.0;
const MAX: u32 = 4096;
/// Two seconds: every path must be silent by then.
const TWO_S: usize = 96_000;
/// Half a second.
const HALF_S: u32 = 24_000;

fn font() -> Arc<SoundFont> {
    Arc::new(SoundFont::new(&mut &tiny_font()[..]).unwrap())
}

fn synth() -> GmSynth {
    GmSynth::new(&font(), RATE, MAX).unwrap()
}

/// The tiny font's pitch for note 60 of `bank`:`program`.
fn hz(bank: u16, program: u16) -> f64 {
    TINY_PRESETS
        .iter()
        .find(|p| p.0 == bank && p.1 == program)
        .map(|p| p.2)
        .unwrap()
}

/// No reverb on `ch`, so the pitch measures the voice alone.
fn dry(s: &mut GmSynth, ch: u8) {
    s.midi(0, &[0xB0 | ch, 91, 0]);
}

/// The pitch of what `s` plays over the next half second, skipping its
/// first 0.1 s.
fn measure(s: &mut GmSynth) -> f64 {
    let out = render_long(s, HALF_S as usize, MAX);
    pitch(&out[4_800..], RATE)
}

/// Renders two seconds, then the RMS of the next 0.1 s: a stuck note
/// would still sound there.
fn tail_after_two_seconds(s: &mut GmSynth) -> f64 {
    render_long(s, TWO_S, MAX);
    rms(&render_long(s, 4_800, MAX))
}

#[test]
fn a_note_sounds_from_its_offset() {
    let mut s = synth();
    s.midi(100, &[0x90, 60, 100]);
    let out = render(&mut s, 512);
    assert!(out.left[..96].iter().all(|v| *v == 0.0));
    assert!(rms(&out.left[200..512]) > 0.001);
}

#[test]
fn each_sound_plays_its_own_program() {
    for (program, ch) in [(0u8, 0u8), (33, 0), (89, 0), (80, 0), (0, 9)] {
        let mut s = synth();
        dry(&mut s, ch);
        s.midi(0, &[0xC0 | ch, program]);
        s.midi(0, &[0x90 | ch, 60, 100]);
        let bank = if ch == 9 { 128 } else { 0 };
        assert_pitch(
            measure(&mut s),
            hz(bank, u16::from(program)),
            &format!("program {program} on channel {ch}"),
        );
    }
}

#[test]
fn the_kit_ignores_the_channel_zero_program() {
    let mut s = synth();
    dry(&mut s, 9);
    s.midi(0, &[0xC0, 33]);
    s.midi(0, &[0x99, 60, 100]);
    assert_pitch(measure(&mut s), hz(128, 0), "the kit");
}

/// The kit's pitch for `key` (its sample's root key is 60).
fn kit_hz(key: u8) -> f64 {
    hz(128, 0) * 2f64.powf((f64::from(key) - 60.0) / 12.0)
}

/// Renders two seconds, then the RMS of both channels over the next half
/// second: a voice panned to one side still counts.
fn tail_both_sides(s: &mut GmSynth) -> f64 {
    render_long(s, TWO_S, MAX);
    let (left, right) = both_sides(s);
    rms(&left) + rms(&right)
}

/// Half a second of both channels, skipping the first 0.1 s.
fn both_sides(s: &mut GmSynth) -> (Vec<f32>, Vec<f32>) {
    let (mut left, mut right) = (Vec::new(), Vec::new());
    let mut out = StereoBuf::new(MAX);
    while left.len() < HALF_S as usize {
        s.render(MAX, &mut out);
        left.extend_from_slice(&out.left[..MAX as usize]);
        right.extend_from_slice(&out.right[..MAX as usize]);
    }
    (left.split_off(4_800), right.split_off(4_800))
}

#[test]
fn a_stereo_drum_sounds_on_both_sides() {
    // One note, a left and a right zone in one exclusive class: the second
    // zone must not take the voice the first has just started.
    let [key, _] = TINY_STEREO_KEYS;
    let mut s = synth();
    dry(&mut s, 9);
    s.midi(0, &[0x99, key, 100]);
    let (left, right) = both_sides(&mut s);
    assert!(rms(&left) > 0.01, "left: {}", rms(&left));
    assert!(rms(&right) > 0.01, "right: {}", rms(&right));
    assert_pitch(pitch(&left, RATE), kit_hz(key), "left");
    assert_pitch(pitch(&right, RATE), kit_hz(key), "right");
}

#[test]
fn a_later_note_in_the_class_cuts_the_earlier() {
    let [first, later] = TINY_STEREO_KEYS;
    let mut s = synth();
    dry(&mut s, 9);
    s.midi(0, &[0x99, first, 100]);
    render_long(&mut s, 4_800, MAX);
    // The first note never gets a note-off: the class alone ends it.
    s.midi(0, &[0x99, later, 100]);
    let (left, right) = both_sides(&mut s);
    assert!(rms(&left) > 0.01 && rms(&right) > 0.01, "the later note");
    s.midi(0, &[0x89, later, 0]);
    assert_eq!(tail_both_sides(&mut s), 0.0, "the first note still sounds");
}

#[test]
fn a_later_note_in_the_class_cuts_every_voice_of_the_earlier() {
    // Two voices (left and right) ended by a note of one voice.
    let [first, _] = TINY_STEREO_KEYS;
    let mut s = synth();
    dry(&mut s, 9);
    s.midi(0, &[0x99, first, 100]);
    render_long(&mut s, 4_800, MAX);
    s.midi(0, &[0x99, TINY_MONO_CLASS_KEY, 100]);
    render_long(&mut s, 4_800, MAX);
    s.midi(0, &[0x89, TINY_MONO_CLASS_KEY, 0]);
    assert_eq!(tail_both_sides(&mut s), 0.0, "the first note still sounds");
}

#[test]
fn bank_select_then_back_plays_program_0() {
    let mut s = synth();
    dry(&mut s, 0);
    // Bank 1 has no program 33: the player falls back to bank 0's.
    s.midi(0, &[0xB0, 0, 1]);
    s.midi(0, &[0xC0, 33]);
    s.midi(0, &[0x90, 60, 100]);
    assert_pitch(measure(&mut s), hz(0, 33), "bank 1, program 33");
    s.midi(0, &[0x80, 60, 0]);
    render_long(&mut s, HALF_S as usize, MAX);
    s.midi(0, &[0xB0, 0, 0]);
    s.midi(0, &[0xC0, 0]);
    s.midi(0, &[0x90, 60, 100]);
    assert_pitch(measure(&mut s), hz(0, 0), "back to bank 0, program 0");
}

#[test]
fn pitch_bend_range_by_rpn() {
    let mut s = synth();
    dry(&mut s, 0);
    // RPN 0 (pitch-bend range) = 12 semitones.
    for msg in [[0xB0, 101, 0], [0xB0, 100, 0], [0xB0, 6, 12], [0xB0, 38, 0]] {
        s.midi(0, &msg);
    }
    s.midi(0, &[0xE0, 0x7F, 0x7F]);
    s.midi(0, &[0x90, 60, 100]);
    assert_pitch(measure(&mut s), 2.0 * hz(0, 0), "full bend up");
}

#[test]
fn a_note_on_and_off_in_one_block_ends() {
    let mut s = synth();
    s.midi(10, &[0x90, 60, 100]);
    s.midi(20, &[0x80, 60, 0]);
    let first = render(&mut s, 4_096);
    assert!(rms(&first.left) > 1e-4, "the note never sounded");
    assert!(tail_after_two_seconds(&mut s) < 1e-5);
}

#[test]
fn a_full_queue_leaves_no_note() {
    let mut s = synth();
    // One leading message puts a note-on in the queue's last slot and its
    // note-off first past the end (preflight F1).
    s.midi(0, &[0xB0, 7, 100]);
    let pairs = 2_100u32;
    for i in 0..pairs {
        let ch = (i % 16) as u8;
        let key = 36 + (i % 48) as u8;
        let at = i * 512 / pairs;
        s.midi(at, &[0x90 | ch, key, 100]);
        s.midi(at, &[0x80 | ch, key, 0]);
    }
    render(&mut s, 512);
    assert!(tail_after_two_seconds(&mut s) < 1e-5);
}

#[test]
fn reset_ends_held_and_pedalled_notes() {
    let mut s = synth();
    s.midi(0, &[0xB0, 64, 127]);
    s.midi(0, &[0x90, 60, 100]);
    s.midi(0, &[0x91, 64, 100]);
    render_long(&mut s, 4_800, MAX);
    s.midi(0, &[0x80, 60, 0]);
    let held = render_long(&mut s, HALF_S as usize, MAX);
    assert!(rms(&held[20_000..]) > 0.001, "the pedal didn't hold");
    s.reset();
    assert!(tail_after_two_seconds(&mut s) < 1e-5);
}

#[test]
fn a_reset_before_render_leaves_no_note() {
    let mut s = synth();
    s.midi(100, &[0x90, 60, 100]);
    s.reset();
    assert!(tail_after_two_seconds(&mut s) < 1e-5);
}

#[test]
fn all_notes_off_ends_notes() {
    let mut s = synth();
    for ch in 0..16u8 {
        s.midi(0, &[0x90 | ch, 60 + ch, 100]);
    }
    render_long(&mut s, 4_800, MAX);
    for ch in 0..16u8 {
        s.midi(0, &[0xB0 | ch, 123, 0]);
    }
    assert!(tail_after_two_seconds(&mut s) < 1e-5);
}

#[test]
fn block_sizes_do_not_lose_notes() {
    const ON: usize = 1_000;
    const OFF: usize = 30_000;
    for block in [1u32, 31, 64, 4096] {
        let mut s = synth();
        dry(&mut s, 0);
        let mut out = Vec::new();
        let mut buf = StereoBuf::new(block);
        while out.len() < TWO_S {
            let start = out.len();
            let n = (block as usize).min(TWO_S - start);
            for (at, msg) in [(ON, [0x90, 60, 100]), (OFF, [0x80, 60, 0])] {
                if (start..start + n).contains(&at) {
                    s.midi((at - start) as u32, &msg);
                }
            }
            s.render(n as u32, &mut buf);
            out.extend_from_slice(&buf.left[..n]);
        }
        assert!(
            out[..ON].iter().all(|v| *v == 0.0),
            "{block}: sound before the note"
        );
        assert_pitch(
            pitch(&out[ON + 4_800..OFF], RATE),
            hz(0, 0),
            &format!("{block}-frame blocks"),
        );
        assert!(
            rms(&out[TWO_S - 4_800..]) < 1e-5,
            "{block}: the note didn't end"
        );
    }
}

#[test]
fn a_rate_the_player_lacks_is_refused() {
    let font = font();
    for rate in [8_000.0, 384_000.0, f64::NAN] {
        let Err(why) = GmSynth::new(&font, rate, MAX) else {
            panic!("{rate} Hz was accepted");
        };
        // The node's own sentence, not the player's.
        assert!(
            why.starts_with("The Built-in Synth plays at 16 to 192 kHz"),
            "{why}"
        );
    }
    assert!(GmSynth::new(&font, 44_100.0, MAX).is_ok());
    assert!(GmSynth::new(&font, 192_000.0, MAX).is_ok());
}

#[test]
fn gm_system_on_mid_block_resets_the_player() {
    let mut s = synth();
    s.midi(0, &[0xC0, 33]);
    s.midi(0, &[0x90, 60, 100]);
    s.midi(256, &[0xF0, 0x7E, 0x7F, 0x09, 0x01, 0xF7]);
    let out = render(&mut s, 512);
    assert!(rms(&out.left[64..256]) > 0.001, "the note never sounded");
    assert!(rms(&out.left[256..]) < 1e-6, "the note outlived the reset");
    // The reset also put channel 0 back on program 0.
    dry(&mut s, 0);
    s.midi(0, &[0x90, 60, 100]);
    assert_pitch(measure(&mut s), hz(0, 0), "after GM System On");
}

#[test]
fn other_sysex_is_ignored() {
    let mut s = synth();
    dry(&mut s, 0);
    s.midi(0, &[0xC0, 33]);
    s.midi(0, &[0x90, 60, 100]);
    // GM2 System On and a vendor message: neither resets.
    s.midi(10, &[0xF0, 0x7E, 0x7F, 0x09, 0x03, 0xF7]);
    s.midi(20, &[0xF0, 0x41, 0x10, 0x42, 0x12, 0xF7]);
    assert_pitch(measure(&mut s), hz(0, 33), "after other SysEx");
}

#[test]
fn a_late_offset_applies_at_once() {
    let mut s = synth();
    s.midi(300, &[0x90, 60, 100]);
    // Behind the render position: it follows the note-on, never precedes it.
    s.midi(100, &[0x80, 60, 0]);
    let out = render(&mut s, 512);
    assert!(out.left[..288].iter().all(|v| *v == 0.0));
    assert!(rms(&out.left[320..]) > 1e-4, "the note never sounded");
    assert!(tail_after_two_seconds(&mut s) < 1e-5);
}

#[test]
fn a_short_message_is_ignored() {
    let mut s = synth();
    s.midi(0, &[0x90, 60]);
    s.midi(0, &[0x90]);
    s.midi(0, &[0xC0]);
    s.midi(0, &[0xE0, 0x7F]);
    s.midi(0, &[]);
    s.midi(0, &[60, 100]);
    let out = render(&mut s, 4_096);
    assert!(out.left.iter().chain(out.right.iter()).all(|v| *v == 0.0));
}

#[test]
fn data_bytes_are_masked() {
    let mut s = synth();
    dry(&mut s, 0);
    // 0xBC & 0x7F is key 60.
    s.midi(0, &[0x90, 0xBC, 100]);
    assert_pitch(measure(&mut s), hz(0, 0), "a masked key");
}

#[test]
fn frames_past_max_frames_are_silenced() {
    let mut s = GmSynth::new(&font(), RATE, 256).unwrap();
    s.midi(0, &[0x90, 60, 100]);
    let mut out = StereoBuf::new(512);
    out.left.fill(1.0);
    out.right.fill(1.0);
    s.render(512, &mut out);
    assert!(rms(&out.left[64..256]) > 0.001);
    assert!(out.left[256..].iter().all(|v| *v == 0.0));
    assert!(out.right[256..].iter().all(|v| *v == 0.0));
}

#[test]
fn extreme_bends_never_read_past_the_sample() {
    // RPN 0 = 127 semitones and a full bend move a looped voice by more
    // than its loop each sample (review C1): the player must stay inside
    // the sample's data.
    let font = font();
    for rate in [44_100.0, 48_000.0, 96_000.0, 192_000.0] {
        for &(bank, program, _) in &TINY_PRESETS {
            let ch: u8 = if bank == 128 { 9 } else { 0 };
            for bend in [[0x7F, 0x7F], [0x00, 0x00]] {
                for key in [0u8, 127] {
                    let mut s = GmSynth::new(&font, rate, MAX).unwrap();
                    for msg in [
                        [0xB0 | ch, 101, 0],
                        [0xB0 | ch, 100, 0],
                        [0xB0 | ch, 6, 127],
                        [0xB0 | ch, 38, 0],
                    ] {
                        s.midi(0, &msg);
                    }
                    s.midi(0, &[0xC0 | ch, program as u8]);
                    s.midi(0, &[0xE0 | ch, bend[0], bend[1]]);
                    s.midi(0, &[0x90 | ch, key, 100]);
                    let out = render_long(&mut s, 8 * MAX as usize, MAX);
                    assert!(
                        out.iter().all(|v| v.is_finite()),
                        "{rate} Hz, {bank}:{program}, key {key}, bend {bend:?}"
                    );
                }
            }
        }
    }
}
