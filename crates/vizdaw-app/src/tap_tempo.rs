//! Tap tempo: counting one run of taps. It knows nothing of the song; the
//! times are nanoseconds on any one clock that never runs back.

use std::collections::VecDeque;

/// Fewer taps than this change nothing, so a stray click is harmless.
pub const TAPS_NEEDED: usize = 4;
/// Only this many of the newest taps are averaged.
pub const TAPS_AVERAGED: usize = 8;

/// Taps closer together than this are one tap.
const BOUNCE_NS: u64 = 40_000_000;
/// The longest a run waits for its next tap.
const LONGEST_WAIT_NS: u64 = 2_000_000_000;
/// How much longer [`TapRun::over`] waits, for a tap still on its way.
const LATE_NS: u64 = 50_000_000;

/// What became of one tap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tapped {
    /// It is in the run.
    Counted,
    /// A bounce, or timed before the last tap.
    Ignored,
    /// It came after the run's end and is not in the run.
    RunOver,
}

/// One run of taps, from its first.
#[derive(Debug, Clone)]
pub struct TapRun {
    /// The times of the newest taps, oldest first; never empty.
    recent: VecDeque<u64>,
    count: usize,
    quarters_per_beat: f64,
}

impl TapRun {
    /// `quarters_per_beat`: `Meter::beat_ticks() / PPQ` at the run's place.
    pub fn start(at_ns: u64, quarters_per_beat: f64) -> TapRun {
        TapRun {
            recent: VecDeque::from([at_ns]),
            count: 1,
            quarters_per_beat,
        }
    }

    pub fn tap(&mut self, at_ns: u64) -> Tapped {
        let gap = match at_ns.checked_sub(self.last()) {
            Some(gap) if gap >= BOUNCE_NS => gap,
            _ => return Tapped::Ignored,
        };
        if !self.in_time(gap) {
            return Tapped::RunOver;
        }
        if self.recent.len() == TAPS_AVERAGED {
            self.recent.pop_front();
        }
        self.recent.push_back(at_ns);
        self.count += 1;
        Tapped::Counted
    }

    /// Every tap of the run, not only those averaged.
    pub fn count(&self) -> usize {
        self.count
    }

    /// Quarter notes a minute to 0.1, from the second tap on.
    pub fn bpm(&self) -> Option<f64> {
        let (span, beats) = self.span();
        if beats == 0 {
            return None;
        }
        let bpm = 60e9 * beats as f64 * self.quarters_per_beat / span as f64;
        Some((bpm * 10.0).round() / 10.0)
    }

    /// True once a tap can no longer join, allowing for one delivered late.
    pub fn over(&self, now_ns: u64) -> bool {
        !self.in_time(now_ns.saturating_sub(self.last()).saturating_sub(LATE_NS))
    }

    /// The tempo the run asks for: none under [`TAPS_NEEDED`] taps.
    pub fn result(&self) -> Option<f64> {
        self.bpm().filter(|_| self.count >= TAPS_NEEDED)
    }

    fn last(&self) -> u64 {
        self.recent.back().copied().unwrap_or_default()
    }

    /// The time the averaged taps cover, and how many beats that is.
    fn span(&self) -> (u64, u64) {
        let first = self.recent.front().copied().unwrap_or_default();
        (self.last() - first, self.recent.len() as u64 - 1)
    }

    /// Whether a tap `gap_ns` after the last is still of this run: at most two
    /// beats, and never more than [`LONGEST_WAIT_NS`].
    fn in_time(&self, gap_ns: u64) -> bool {
        let (span, beats) = self.span();
        // Multiplied out, so that exactly two beats is exact.
        gap_ns <= LONGEST_WAIT_NS && (beats == 0 || gap_ns * beats <= 2 * span)
    }
}
