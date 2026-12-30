//! What the looper shows: written by the audio thread after each block,
//! read by any other, without a lock.

use core_dsp::looper::{LoopState, LoopView};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering, fence};

/// The words one loop takes, and all of them.
const WORDS: usize = 6;
const ALL: usize = 2 * WORDS + 1;
/// How often a reader tries again while the audio thread writes.
const TRIES: usize = 1_000;

/// Both loops as their cards show them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LooperView {
    /// Loop 1 and Loop 2.
    pub loops: [LoopView; 2],
    /// How many beats pass from one common start of the loops to the next.
    /// None unless both are recorded, counted in beats and in tempo.
    pub meet_beats: Option<u32>,
    /// Whether each loop was recorded at another tempo than the song has
    /// now. False for an empty and for a free loop.
    pub out_of_tempo: [bool; 2],
}

/// Two empty loops.
pub(super) const NOTHING: LooperView = LooperView {
    loops: [LoopView {
        state: LoopState::Empty,
        on: false,
        position: 0.0,
        layers: 0,
        shown: 0,
        len_beats: None,
        frames: 0,
        bpm: 0.0,
        offset_beats: 0.0,
    }; 2],
    meet_beats: None,
    out_of_tempo: [false; 2],
};

/// The shared copy of a [`LooperView`]. `count` is odd while it is written.
pub(super) struct Board {
    count: AtomicU32,
    words: [AtomicU64; ALL],
}

const STATES: [LoopState; 8] = [
    LoopState::Empty,
    LoopState::Waiting,
    LoopState::Recording,
    LoopState::Finishing,
    LoopState::Playing,
    LoopState::Overdubbing,
    LoopState::Ending,
    LoopState::Stopped,
];

/// None as 0, which no length is. // RT
fn beats_word(beats: Option<u32>) -> u64 {
    u64::from(beats.unwrap_or(0))
}

/// The other way. // RT
fn word_beats(word: u64) -> Option<u32> {
    u32::try_from(word).ok().filter(|b| *b > 0)
}

/// A loop's view as words. // RT
fn pack(v: &LoopView, out_of_tempo: bool) -> [u64; WORDS] {
    let state = STATES.iter().position(|s| *s == v.state).unwrap_or(0) as u64;
    [
        state
            | u64::from(v.on) << 8
            | u64::from(out_of_tempo) << 9
            | u64::from(v.layers) << 16
            | u64::from(v.shown) << 32,
        u64::from(v.position.to_bits()),
        beats_word(v.len_beats),
        v.frames,
        v.bpm.to_bits(),
        v.offset_beats.to_bits(),
    ]
}

/// The view, and whether the loop is out of tempo.
fn unpack([head, position, beats, frames, bpm, offset]: [u64; WORDS]) -> (LoopView, bool) {
    let view = LoopView {
        state: STATES
            .get((head & 0xff) as usize)
            .copied()
            .unwrap_or(LoopState::Empty),
        on: head >> 8 & 1 == 1,
        layers: (head >> 16) as u16,
        shown: (head >> 32) as u16,
        position: f32::from_bits(position as u32),
        len_beats: word_beats(beats),
        frames,
        bpm: f64::from_bits(bpm),
        offset_beats: f64::from_bits(offset),
    };
    (view, head >> 9 & 1 == 1)
}

impl Board {
    /// Two empty loops.
    pub fn new() -> Board {
        let board = Board {
            count: AtomicU32::new(0),
            words: [const { AtomicU64::new(0) }; ALL],
        };
        board.write(&NOTHING);
        board
    }

    /// Takes a new view. Only one thread writes at a time. // RT
    pub fn write(&self, view: &LooperView) {
        let count = self.count.load(Ordering::Relaxed);
        self.count.store(count.wrapping_add(1), Ordering::Relaxed);
        fence(Ordering::Release);
        let [one, two] = &view.loops;
        let [late_one, late_two] = view.out_of_tempo;
        let words = pack(one, late_one).into_iter().chain(pack(two, late_two));
        let words = words.chain([beats_word(view.meet_beats)]);
        for (to, word) in self.words.iter().zip(words) {
            to.store(word, Ordering::Relaxed);
        }
        self.count.store(count.wrapping_add(2), Ordering::Release);
    }

    /// The last view, whole.
    pub fn read(&self) -> LooperView {
        let mut words = [0; ALL];
        for _ in 0..TRIES {
            let before = self.count.load(Ordering::Acquire);
            for (to, from) in words.iter_mut().zip(&self.words) {
                *to = from.load(Ordering::Relaxed);
            }
            fence(Ordering::Acquire);
            if before % 2 == 0 && self.count.load(Ordering::Relaxed) == before {
                break;
            }
            std::hint::spin_loop();
        }
        let [a, b, c, d, e, f, g, h, i, j, k, l, meet] = words;
        let (one, late_one) = unpack([a, b, c, d, e, f]);
        let (two, late_two) = unpack([g, h, i, j, k, l]);
        LooperView {
            loops: [one, two],
            meet_beats: word_beats(meet),
            out_of_tempo: [late_one, late_two],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_view_comes_back_as_it_was() {
        let board = Board::new();
        assert_eq!(board.read(), NOTHING);
        for state in STATES {
            let one = LoopView {
                state,
                on: true,
                position: 0.25,
                layers: 128,
                shown: 127,
                len_beats: Some(6),
                frames: 28_800_000,
                bpm: 119.5,
                offset_beats: -2.5,
            };
            let view = LooperView {
                loops: [one, NOTHING.loops[1]],
                meet_beats: Some(12),
                out_of_tempo: [false, true],
            };
            board.write(&view);
            assert_eq!(board.read(), view);
        }
    }
}
