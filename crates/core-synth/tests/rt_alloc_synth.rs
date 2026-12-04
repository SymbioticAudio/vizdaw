//! The synth node never allocates on the render path (plan H5, Review
//! Focus 1): 2 000 blocks of notes on all 16 channels, past the voice
//! limit (steals), with controllers, program changes, pitch bend, SysEx, a
//! full queue and resets. Runs in the normal workspace tests (preflight F7).

use std::sync::Arc;

use core_engine::backend::{InstrumentNode, StereoBuf};
use core_engine::rt_check::{self, CountingAlloc};
use core_synth::testing::tiny_font;
use core_synth::{GmSynth, SoundFont};

#[global_allocator]
static ALLOC: CountingAlloc = CountingAlloc;

const BLOCK: u32 = 256;

#[test]
fn the_synth_never_allocates() {
    let font = Arc::new(SoundFont::new(&mut &tiny_font()[..]).unwrap());
    let mut s = GmSynth::new(&font, 48_000.0, BLOCK).unwrap();
    let mut out = StereoBuf::new(BLOCK);
    let mut peak = 0.0f32;

    let before = rt_check::count();
    for b in 0..2_000u32 {
        rt_check::arm();
        // 256 notes a block: 8 note-ons and 8 note-offs on each channel,
        // far past the 128 voices.
        for ch in 0..16u8 {
            for k in 0..8u32 {
                let key = 30 + ((b * 8 + k + u32::from(ch)) % 60) as u8;
                let at = k * 32;
                s.midi(at, &[0x90 | ch, key, 100]);
                let old = 30 + (((b + 59) * 8 + k + u32::from(ch)) % 60) as u8;
                s.midi(at + 16, &[0x80 | ch, old, 0]);
            }
        }
        let ch = (b % 16) as u8;
        s.midi(5, &[0xB0 | ch, 7, (b % 128) as u8]);
        s.midi(6, &[0xB0 | ch, 64, if b % 3 == 0 { 127 } else { 0 }]);
        s.midi(7, &[0xC0 | ch, [0u8, 33, 80, 89][(b % 4) as usize]]);
        s.midi(8, &[0xE0 | ch, (b % 128) as u8, 64]);
        s.midi(9, &[0xA0 | ch, 60, 10]);
        s.midi(9, &[0xD0 | ch, 10]);
        if b % 250 == 0 {
            s.midi(100, &[0xF0, 0x7E, 0x7F, 0x09, 0x01, 0xF7]);
            s.midi(101, &[0xF0, 0x41, 0x10, 0x42, 0x12, 0xF7]);
        }
        if b % 500 == 499 {
            // A full queue: 4 200 more messages than one block normally has.
            for i in 0..2_100u32 {
                let key = 30 + (i % 60) as u8;
                s.midi(200, &[0x90 | (i % 16) as u8, key, 90]);
                s.midi(200, &[0x80 | (i % 16) as u8, key, 0]);
            }
        }
        s.render(BLOCK, &mut out);
        if b % 300 == 299 {
            s.reset();
        }
        rt_check::disarm();
        peak = out.left.iter().fold(peak, |p, v| p.max(v.abs()));
    }
    let allocs = rt_check::count() - before;
    assert_eq!(allocs, 0, "the render path allocated {allocs} times");
    assert!(peak > 0.0, "nothing sounded");
}
