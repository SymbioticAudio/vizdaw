//! Beats, length rounding and meeting points (looper design, "Length").
//! Pure functions for the audio thread: nothing here allocates, locks or
//! panics.

/// What a loop's length is counted in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    /// Whole bars.
    Bars,
    /// Whole beats.
    Beats,
    /// The exact time between the two presses.
    Free,
}

/// A loop's length setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LengthSpec {
    /// What the length is counted in.
    pub unit: Unit,
    /// The set number of bars or beats; 0 is Auto. Ignored for
    /// [`Unit::Free`].
    pub count: u16,
}

/// The tempo and meter a loop is counted against.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grid {
    /// The tempo, in quarter notes per minute.
    pub bpm: f64,
    /// Frames per second.
    pub sample_rate: f64,
    /// The length of the meter's beat (its denominator) in quarter notes:
    /// 1 in 4/4, 0.5 in 6/8.
    pub quarters_per_beat: f64,
    /// The meter's numerator.
    pub beats_per_bar: u16,
}

impl Grid {
    /// The length of one beat in frames, not rounded. 0 if the tempo,
    /// sample rate or beat length gives no usable beat: one of them is not
    /// finite and above zero, or the result is not. // RT
    pub fn frames_per_beat(&self) -> f64 {
        let usable = |v: f64| v.is_finite() && v > 0.0;
        if !(usable(self.bpm) && usable(self.sample_rate) && usable(self.quarters_per_beat)) {
            return 0.0;
        }
        let frames = self.sample_rate * 60.0 / self.bpm * self.quarters_per_beat;
        if usable(frames) { frames } else { 0.0 }
    }
}

/// The length in beats of a recording of `elapsed` frames: the nearest
/// whole number of bars or beats, at least one, and no more than a set
/// count. None for [`Unit::Free`], and if `grid` has no usable beat (or,
/// for bars, no beats in a bar). // RT
pub fn rounded_beats(spec: LengthSpec, elapsed: u64, grid: &Grid) -> Option<u32> {
    let beats_per_unit = match spec.unit {
        Unit::Bars => u32::from(grid.beats_per_bar),
        Unit::Beats => 1,
        Unit::Free => return None,
    };
    let frames = grid.frames_per_beat() * f64::from(beats_per_unit);
    if frames <= 0.0 {
        return None;
    }
    // The cast saturates.
    let nearest = ((elapsed as f64 / frames).round() as u32).max(1);
    let units = match spec.count {
        0 => nearest,
        count => nearest.min(u32::from(count)),
    };
    Some(units.saturating_mul(beats_per_unit))
}

/// Start of round `k`, in frames from the loop's start, for a loop
/// `exact_len` frames long. Each start is rounded on its own, so reads stay
/// on whole samples with no drift and some rounds are one frame longer.
/// // RT
pub fn round_start(k: u64, exact_len: f64) -> u64 {
    // The cast saturates, and takes NaN to 0.
    (k as f64 * exact_len).round() as u64
}

/// Beats until two loops of `a` and `b` beats start together: their least
/// common multiple. Pass None for a loop that is free or out of tempo.
/// None also if either length is 0 or the answer does not fit. // RT
pub fn meet_beats(a: Option<u32>, b: Option<u32>) -> Option<u32> {
    let (a, b) = (a?, b?);
    if a == 0 || b == 0 {
        return None;
    }
    let (mut gcd, mut rest) = (a, b);
    while rest != 0 {
        (gcd, rest) = (rest, gcd % rest);
    }
    (a / gcd).checked_mul(b)
}
