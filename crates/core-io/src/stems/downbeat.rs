//! Guessing a song's first downbeat from its drum and bass notes (stems
//! import, Task 3).

use std::collections::BTreeMap;

/// How near a beat, in beats, a note must start to count.
const NEAR: f64 = 0.125;
/// The latest beat a note can count at; past it the answer would not fit.
const LAST_BEAT: f64 = 2_147_483_648.0;

/// One note: where it starts and how long it lasts, in beats.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Onset {
    /// Where the note starts, in beats from 0.
    pub beat: f64,
    /// Its MIDI note number.
    pub pitch: u8,
    /// How long it lasts, in beats.
    pub beats: f64,
}

/// The beat a note counts at: its nearest beat, if it starts within
/// [`NEAR`] of one and that beat is in range. NaN, infinite, negative and
/// huge beats count for nothing.
fn counted(beat: f64) -> Option<u64> {
    if !beat.is_finite() {
        return None;
    }
    let nearest = beat.round();
    if (beat - nearest).abs() > NEAR || !(0.0..=LAST_BEAT).contains(&nearest) {
        return None;
    }
    Some(nearest as u64)
}

/// The first downbeat, in beats from 0.
///
/// Only notes within 1/8 beat of a beat count, each for the phase
/// `beat mod beats_per_bar`. Drums, by General MIDI note: crash (49, 57) +2,
/// kick (35, 36) +1, snare (38, 40) -1. Bass: +1, plus `min(beats, 4) / 2`,
/// plus 1 when its pitch differs from the bass note before it. The highest
/// phase wins, the lowest on a tie; the answer is that phase's first beat at
/// or after the first note that counts. With none, 0. A `beats_per_bar` of 0
/// is read as 1, and an answer too big for `u32` is `u32::MAX`.
pub fn guess(drums: &[Onset], bass: &[Onset], beats_per_bar: u32) -> u32 {
    let bar = u64::from(beats_per_bar.max(1));
    let mut scores: BTreeMap<u64, f64> = BTreeMap::new();
    let mut first: Option<u64> = None;
    let mut note = |beat: u64, score: f64| {
        *scores.entry(beat % bar).or_insert(0.0) += score;
        first = Some(first.map_or(beat, |f| f.min(beat)));
    };
    for d in drums {
        let Some(beat) = counted(d.beat) else {
            continue;
        };
        note(
            beat,
            match d.pitch {
                49 | 57 => 2.0,
                35 | 36 => 1.0,
                38 | 40 => -1.0,
                _ => 0.0,
            },
        );
    }
    let mut ordered: Vec<&Onset> = bass.iter().collect();
    ordered.sort_by(|a, b| a.beat.total_cmp(&b.beat));
    let mut before: Option<u8> = None;
    for b in ordered {
        let changed = before.is_some_and(|p| p != b.pitch);
        before = Some(b.pitch);
        let Some(beat) = counted(b.beat) else {
            continue;
        };
        let long = if b.beats.is_finite() {
            b.beats.clamp(0.0, 4.0) / 2.0
        } else if b.beats > 0.0 {
            2.0
        } else {
            0.0
        };
        note(beat, 1.0 + long + if changed { 1.0 } else { 0.0 });
    }
    let (Some(first), Some(best)) = (
        first,
        scores
            .iter()
            .fold(None, |best: Option<(u64, f64)>, (&p, &s)| match best {
                Some((_, top)) if s <= top => best,
                _ => Some((p, s)),
            }),
    ) else {
        return 0;
    };
    let wait = (best.0 + bar - first % bar) % bar;
    u32::try_from(first + wait).unwrap_or(u32::MAX)
}
