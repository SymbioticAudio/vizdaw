//! Where a loop is at a run frame, and which frame of a layer sounds
//! there. Pure arithmetic: nothing is counted from block to block, so
//! nothing can drift.
//!
//! Run frames are `i64` here: a loop placed against the song may have begun
//! before the engine did.

use super::clock::round_start;

/// The largest run frame or length used, so that sums cannot overflow and
/// stay exact in an `f64`.
pub(super) const FAR: i64 = 1 << 50;
/// A run frame before all others: for what has always been so. Unlike the
/// smallest `i64`, it can be counted with.
pub(super) const LONG_AGO: i64 = -FAR;

/// When a loop's rounds begin.
///
/// The loop is `exact` frames long with Half off. Rounds of that length are
/// counted from `start`; with Half on, a round that sounds is two of them,
/// counted from round `base`. So turning Half on and off never moves a
/// round's start and never adds up rounding.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Rounds {
    pub start: i64,
    pub exact: f64,
    pub base: i64,
    pub half: bool,
}

/// One round as it sounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Round {
    /// Its number, counted with Half off.
    pub index: i64,
    /// Its first run frame.
    pub start: i64,
    /// How many frames it lasts.
    pub len: i64,
}

impl Round {
    /// The first run frame after it. // RT
    pub fn end(&self) -> i64 {
        self.start + self.len
    }
}

impl Rounds {
    /// Rounds of a loop that is not there yet. // RT
    pub const fn none() -> Rounds {
        Rounds {
            start: 0,
            exact: 0.0,
            base: 0,
            half: false,
        }
    }

    /// How many plain rounds one that sounds takes. // RT
    fn width(&self) -> i64 {
        if self.half { 2 } else { 1 }
    }

    /// The first run frame of plain round `k`, which may be negative. // RT
    fn plain_start(&self, k: i64) -> i64 {
        let from = round_start(k.unsigned_abs(), self.exact);
        let from = i64::try_from(from).unwrap_or(FAR).min(FAR);
        self.start + if k < 0 { -from } else { from }
    }

    /// The round that sounds at run frame `at`. // RT
    pub fn round_at(&self, at: i64) -> Round {
        if self.exact < 1.0 {
            // No loop.
            return Round {
                index: 0,
                start: at,
                len: 1,
            };
        }
        let mut k = ((at - self.start) as f64 / self.exact).floor() as i64;
        // The division is out by one at most, from rounded starts.
        for _ in 0..2 {
            if self.plain_start(k) > at {
                k -= 1;
            } else if self.plain_start(k + 1) <= at {
                k += 1;
            }
        }
        let width = self.width();
        let index = self.base + (k - self.base).div_euclid(width) * width;
        let start = self.plain_start(index);
        Round {
            index,
            start,
            len: self.plain_start(index + width) - start,
        }
    }

    /// The first round start at or after `at`. // RT
    pub fn next_start(&self, at: i64) -> i64 {
        self.round_at(at - 1).end()
    }

    /// These rounds with Half on or off from the round at `at`, which keeps
    /// its start. // RT
    pub fn with_half(&self, half: bool, at: i64) -> Rounds {
        Rounds {
            base: self.round_at(at).index,
            half,
            ..*self
        }
    }

    /// The exact length as it sounds. // RT
    pub fn sounding(&self) -> f64 {
        self.exact * self.width() as f64
    }
}

/// How the frames of one layer are read through one round.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Reading {
    /// Layer frames per output frame.
    pub step: f64,
    /// The layer's length.
    pub frames: i64,
    /// Layer frames left over at the end of this round, for rounding: they
    /// are spread over the round's tail, where one skipped frame would be a
    /// step.
    pub left_over: f64,
    /// Where the tail starts.
    pub tail: i64,
    /// The tail's length.
    pub fade: i64,
    /// Whether it is read from its end.
    pub backward: bool,
}

impl Reading {
    /// A layer made at `speed`, in a round `len` long of `rounds`, with a
    /// tail of `fade` frames. // RT
    pub fn new(rounds: &Rounds, len: i64, speed: f64, backward: bool, fade: i64) -> Reading {
        let step = speed / rounds.width() as f64;
        let frames = layer_frames(rounds.exact, speed);
        Reading {
            step,
            frames,
            left_over: frames as f64 - len as f64 * step,
            tail: len - fade,
            fade,
            backward,
        }
    }

    /// How many of the `n` frames of the round from `k` on lie evenly on layer
    /// frames, or at half speed on every half of one: those before the tail,
    /// or all if nothing is left over. // RT
    pub fn even(&self, k: i64, n: usize) -> usize {
        if ![0.5, 1.0, 2.0].contains(&self.step) {
            0
        } else if self.left_over == 0.0 {
            n
        } else {
            usize::try_from(self.tail - k).map_or(0, |e| e.min(n))
        }
    }

    /// The place in the layer of frame `k` of the round. It may lie up to a
    /// few frames outside the layer: its two ends meet. // RT
    pub fn place(&self, k: i64) -> f64 {
        let into_tail = (k - self.tail).max(0) as f64 / self.fade as f64;
        let place = k as f64 * self.step + self.left_over * into_tail;
        if self.backward {
            (self.frames - 1) as f64 - place
        } else {
            place
        }
    }
}

/// The length of a layer made at `speed` in a loop of `exact` frames. // RT
pub(super) fn layer_frames(exact: f64, speed: f64) -> i64 {
    ((exact * speed).round() as i64).clamp(1, FAR)
}

/// An equal-power fade in over `fade` frames: 0 before frame 0, 1 from
/// frame `fade` on. // RT
pub(super) fn rise(frame: i64, fade: i64) -> f32 {
    if frame < 0 {
        0.0
    } else if frame >= fade {
        1.0
    } else {
        let part = (frame + 1) as f64 / (fade + 1) as f64;
        (part * std::f64::consts::FRAC_PI_2).sin() as f32
    }
}

/// The fade out that goes with [`rise`]: its mirror. A cosine would give
/// the same but for rounding, which may differ from one place in the code
/// to another where the compiler joins it with a sine. // RT
pub(super) fn fall(frame: i64, fade: i64) -> f32 {
    rise(fade - 1 - frame, fade)
}

/// A 4-point Hermite read `t` of the way from `b` to `c`. // RT
pub(super) fn hermite([a, b, c, d]: [f32; 4], t: f32) -> f32 {
    let one = 0.5 * (c - a);
    let two = a - 2.5 * b + 2.0 * c - 0.5 * d;
    let three = 0.5 * (d - a) + 1.5 * (b - c);
    ((three * t + two) * t + one) * t + b
}

#[cfg(test)]
mod tests {
    use super::*;

    const ODD: Rounds = Rounds {
        start: 1_000,
        exact: 333.4,
        base: 0,
        half: false,
    };

    #[test]
    fn rounds_follow_each_other_without_a_gap_or_a_drift() {
        for half in [false, true] {
            let rounds = Rounds { half, ..ODD };
            let mut at = rounds.round_at(-50_000).start;
            for _ in 0..1_000 {
                let round = rounds.round_at(at);
                assert_eq!(round.start, at);
                assert_eq!(rounds.round_at(at + round.len - 1), round);
                let exact = 1_000.0 + round.index as f64 * 333.4;
                assert!((at as f64 - exact).abs() <= 0.5);
                at = round.end();
                assert_eq!(rounds.next_start(at), at);
                assert_eq!(rounds.next_start(at + 1), rounds.round_at(at).end());
            }
        }
    }

    #[test]
    fn half_keeps_the_rounds_start() {
        let at = 1_000 + 7 * 333 + 100;
        let was = ODD.round_at(at);
        let half = ODD.with_half(true, at);
        let now = half.round_at(at);
        assert_eq!((now.index, now.start), (was.index, was.start));
        assert_eq!(now.len, ODD.round_at(was.end()).end() - was.start);
        // Off again in the second half of the long round.
        let late = was.end() + 50;
        assert_eq!(half.round_at(late), now);
        let off = half.with_half(false, late);
        assert_eq!(off.round_at(late), ODD.round_at(late));
    }

    #[test]
    fn a_reading_ends_where_the_next_round_begins() {
        for (half, speed) in [(false, 1.0), (true, 1.0), (true, 2.0), (false, 2.0)] {
            let rounds = Rounds { half, ..ODD };
            for index in 0..10 {
                let round = rounds.round_at(1_000 + index * 700);
                let r = Reading::new(&rounds, round.len, speed, false, 40);
                assert_eq!(r.place(0), 0.0);
                let end = r.place(round.len);
                assert!((end - r.frames as f64).abs() < 1e-9, "{end}");
                let mirror = Reading {
                    backward: true,
                    ..r
                };
                for k in 0..round.len {
                    let sum = r.place(k) + mirror.place(k);
                    assert!((sum - (r.frames - 1) as f64).abs() < 1e-9);
                }
            }
        }
    }

    #[test]
    fn fades_have_equal_power() {
        for i in -2..12 {
            let power = rise(i, 10).powi(2) + fall(i, 10).powi(2);
            assert!((power - 1.0).abs() < 1e-6);
        }
        assert_eq!((rise(-1, 10), rise(10, 10)), (0.0, 1.0));
        assert_eq!((fall(-1, 10), fall(10, 10)), (1.0, 0.0));
    }

    #[test]
    fn a_read_between_frames_meets_them() {
        assert_eq!(hermite([5.0, 1.0, 2.0, 9.0], 0.0), 1.0);
        assert_eq!(hermite([5.0, 1.0, 2.0, 9.0], 1.0), 2.0);
        assert_eq!(hermite([1.0, 2.0, 3.0, 4.0], 0.25), 2.25);
    }
}
