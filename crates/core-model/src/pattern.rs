//! Patterns: rows of steps that go round on their own lengths (step
//! sequencer design, "How you play and edit it"), and the hits one pass of
//! a region plays. All arithmetic is in whole ticks, and no value a song
//! file can hold overflows it or keeps it busy.

use crate::error::{ModelError, Result};
use crate::ids::{DestId, StepRowId};
use crate::time::{PPQ, Tick};
use serde::{Deserialize, Serialize};
use std::ops::ControlFlow;

/// The most rows a pattern holds.
pub const MAX_ROWS: usize = 32;
/// The most steps a row holds.
pub const MAX_STEPS: usize = 64;
/// The most hits one pass of a region plays, muted rows counted.
pub const MAX_HITS: u64 = 20_000;
/// The velocity of a new hit: 100 of 127.
pub const NEW_HIT: u16 = 100 << 9;

/// The most repeats a step holds.
pub const MAX_REPEATS: u8 = 8;
/// Straight time, and the most swing.
pub const STRAIGHT: u8 = 50;
const MAX_SWING: u8 = 75;
/// Swing works inside each 1/8 and moves its middle.
const EIGHTH: i64 = PPQ / 2;
const MIDDLE: i64 = EIGHTH / 2;

/// How long a step is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepSize {
    /// 1/4.
    Quarter,
    /// 1/4 triplet.
    QuarterT,
    /// 1/8.
    Eighth,
    /// 1/8 triplet.
    EighthT,
    /// 1/16.
    Sixteenth,
    /// 1/16 triplet.
    SixteenthT,
    /// 1/32.
    ThirtySecond,
    /// 1/32 triplet.
    ThirtySecondT,
}

impl StepSize {
    /// Every size, longest first.
    pub const ALL: [StepSize; 8] = [
        StepSize::Quarter,
        StepSize::QuarterT,
        StepSize::Eighth,
        StepSize::EighthT,
        StepSize::Sixteenth,
        StepSize::SixteenthT,
        StepSize::ThirtySecond,
        StepSize::ThirtySecondT,
    ];

    /// The step's length in ticks.
    pub fn ticks(self) -> i64 {
        match self {
            StepSize::Quarter => PPQ,
            StepSize::QuarterT => PPQ * 2 / 3,
            StepSize::Eighth => PPQ / 2,
            StepSize::EighthT => PPQ / 3,
            StepSize::Sixteenth => PPQ / 4,
            StepSize::SixteenthT => PPQ / 6,
            StepSize::ThirtySecond => PPQ / 8,
            StepSize::ThirtySecondT => PPQ / 12,
        }
    }

    /// Whether it is a triplet size, which does not swing.
    pub fn is_triplet(self) -> bool {
        matches!(
            self,
            StepSize::QuarterT | StepSize::EighthT | StepSize::SixteenthT | StepSize::ThirtySecondT
        )
    }

    /// The size as shown: "1/16", "1/16T".
    pub fn label(self) -> &'static str {
        match self {
            StepSize::Quarter => "1/4",
            StepSize::QuarterT => "1/4T",
            StepSize::Eighth => "1/8",
            StepSize::EighthT => "1/8T",
            StepSize::Sixteenth => "1/16",
            StepSize::SixteenthT => "1/16T",
            StepSize::ThirtySecond => "1/32",
            StepSize::ThirtySecondT => "1/32T",
        }
    }
}

/// One step of a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    /// 16-bit velocity; 0 is off.
    pub velocity: u16,
    /// Even hits inside the step, 1–8.
    pub repeats: u8,
}

/// One row: a note, and the steps that play it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StepRow {
    /// Row ID: unique in its pattern only. Copies of a pattern share their
    /// rows' IDs, so a row is named by its region and this together: never
    /// look one up, or key a selection, by this alone.
    pub id: StepRowId,
    /// Display name.
    pub name: String,
    /// Note number 0–127.
    pub note: u8,
    /// Where the row plays (None = the track's destination).
    pub dest: Option<DestId>,
    /// Row mute.
    pub mute: bool,
    /// How long each step is.
    pub size: StepSize,
    /// A hit's length in percent of its share of the step, 1–100.
    pub hit_len: u8,
    /// The steps, 1–64.
    pub steps: Vec<Step>,
}

/// Rows of steps that share the same time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StepPattern {
    /// The pattern's time at the region's start.
    pub phase: Tick,
    /// Swing: 50 (straight) to 75.
    pub swing: u8,
    /// The rows in display order, 1–32.
    pub rows: Vec<StepRow>,
}

/// One note a pattern plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hit {
    /// Index of its row.
    pub row: usize,
    /// Index of its step in the row.
    pub step: usize,
    /// Which of the step's repeats it is, from 0.
    pub repeat: u8,
    /// Its start, from the region's start.
    pub at: Tick,
    /// Its length, at least 1 tick.
    pub length: Tick,
    /// 16-bit velocity.
    pub velocity: u16,
}

impl StepPattern {
    /// Refuses values out of range, two rows with the same ID or the same
    /// note and destination, and more than [`MAX_HITS`] hits in a pass of
    /// `length`.
    pub fn check(&self, length: Tick) -> Result<()> {
        if !(1..=MAX_ROWS).contains(&self.rows.len()) {
            return Err(ModelError::range("pattern.rows", self.rows.len()));
        }
        if !(STRAIGHT..=MAX_SWING).contains(&self.swing) {
            return Err(ModelError::range("pattern.swing", self.swing));
        }
        for (i, row) in self.rows.iter().enumerate() {
            if row.note > 127 {
                return Err(ModelError::range("pattern.note", row.note));
            }
            if !(1..=100).contains(&row.hit_len) {
                return Err(ModelError::range("pattern.hit_length", row.hit_len));
            }
            if !(1..=MAX_STEPS).contains(&row.steps.len()) {
                return Err(ModelError::range("pattern.steps", row.steps.len()));
            }
            for step in &row.steps {
                if !(1..=MAX_REPEATS).contains(&step.repeats) {
                    return Err(ModelError::range("pattern.repeats", step.repeats));
                }
            }
            let before = || self.rows.iter().take(i);
            if before().any(|r| r.id == row.id) {
                return Err(ModelError::invalid(format!(
                    "two rows of a pattern have the ID {}",
                    row.id
                )));
            }
            if before().any(|r| r.note == row.note && r.dest == row.dest) {
                return Err(ModelError::invalid(
                    "a row for that note and destination exists",
                ));
            }
        }
        if self.hit_count(length) > MAX_HITS {
            return Err(ModelError::invalid(
                "This pattern would play more than 20,000 notes. \
                 Shorten the region or use fewer repeats.",
            ));
        }
        Ok(())
    }

    /// The hits of one pass of a region of `length`, muted rows too, `at`
    /// from the region's start, by (at, row). Call it only for a pattern and
    /// length that passed [`Self::check`], which bounds the work: of a pass
    /// it refuses, only the first [`MAX_HITS`] come, after a long wait.
    pub fn hits(&self, length: Tick) -> Vec<Hit> {
        let mut out = Vec::new();
        for row in 0..self.rows.len() {
            // A row's hits come in order, so its first ones are enough.
            let mut left = MAX_HITS;
            self.each_hit(row, length, |hit| {
                out.push(hit);
                left -= 1;
                if left == 0 {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                }
            });
        }
        out.sort_by_key(|h| (h.at, h.row));
        out.truncate(usize::try_from(MAX_HITS).unwrap_or(usize::MAX));
        out
    }

    /// How many hits one pass of a region of `length` has, muted rows
    /// counted. It does not allocate, and stops counting above
    /// [`MAX_HITS`].
    pub fn hit_count(&self, length: Tick) -> u64 {
        let mut n = 0;
        for row in 0..self.rows.len() {
            self.each_hit(row, length, |_| {
                n += 1;
                if n > MAX_HITS {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                }
            });
            if n > MAX_HITS {
                break;
            }
        }
        n
    }

    /// Ticks until all rows start together; None above `limit`, and for a
    /// pattern without steps. Swing delays straight rows and not triplet
    /// ones, so with both they meet on whole 1/8s only.
    pub fn meets_every(&self, limit: Tick) -> Option<Tick> {
        let triplets = self.rows.iter().filter(|r| r.size.is_triplet()).count();
        let mixed = (1..self.rows.len()).contains(&triplets);
        let mut all = if self.swing > STRAIGHT && mixed {
            EIGHTH
        } else {
            1
        };
        for row in &self.rows {
            all = lcm(all, row.ticks()?)?;
            if all > limit.0 {
                return None;
            }
        }
        (!self.rows.is_empty()).then_some(Tick(all))
    }

    /// Calls `f` with the hits of row `index` in a pass of `length`, in
    /// order, until it breaks. A hit is in the pass when its swung start
    /// is.
    fn each_hit(&self, index: usize, length: Tick, mut f: impl FnMut(Hit) -> ControlFlow<()>) {
        let Some(row) = self.rows.get(index) else {
            return;
        };
        // A row that never plays would be walked to the region's end.
        if length.0 <= 0 || !row.steps.iter().any(|s| s.velocity > 0 && s.repeats > 0) {
            return;
        }
        let size = row.size.ticks();
        // The row and its swing are the same again after this many ticks,
        // so a phase of any size becomes a small one.
        let Some(again) = row.ticks().and_then(|t| lcm(t, EIGHTH)) else {
            return;
        };
        let from = self.phase.0.rem_euclid(again);
        let to = from.saturating_add(length.0);
        let swing = if row.size.is_triplet() {
            STRAIGHT
        } else {
            self.swing
        };
        // Swing only delays, by less than an 1/8, so an earlier step may
        // still reach into the pass.
        let first = (from - EIGHTH).div_euclid(size);
        let steps = row.steps.iter().enumerate().cycle();
        let skip = usize::try_from(first.rem_euclid(row.steps.len() as i64)).unwrap_or(0);
        for (k, (step, s)) in (first..).zip(steps.skip(skip)) {
            let start = swung(k.saturating_mul(size), swing);
            if start >= to {
                return;
            }
            if s.velocity == 0 {
                continue;
            }
            let share = swung(k.saturating_add(1).saturating_mul(size), swing) - start;
            let n = i64::from(s.repeats);
            for repeat in 0..s.repeats {
                let r = i64::from(repeat);
                let at = start + share * r / n;
                if at < from {
                    continue;
                }
                if at >= to {
                    return;
                }
                let next = start + share * (r + 1) / n;
                let length = (next - at) * i64::from(row.hit_len) / 100;
                let hit = Hit {
                    row: index,
                    step,
                    repeat,
                    at: Tick(at - from),
                    length: Tick(length.max(1).min(to - at)),
                    velocity: s.velocity,
                };
                if f(hit).is_break() {
                    return;
                }
            }
        }
    }
}

impl StepRow {
    /// The row's length in ticks; None without steps.
    fn ticks(&self) -> Option<i64> {
        let n = i64::try_from(self.steps.len()).ok().filter(|n| *n > 0)?;
        n.checked_mul(self.size.ticks())
    }
}

/// The least common multiple of two positive numbers.
fn lcm(a: i64, b: i64) -> Option<i64> {
    let (mut x, mut y) = (a, b);
    while y != 0 {
        (x, y) = (y, x % y);
    }
    (a / x).checked_mul(b)
}

/// Where time `t` falls with `swing`: each 1/8 is stretched so that its
/// middle comes at `swing` percent of it. Rounded half up.
pub fn swung(t: i64, swing: u8) -> i64 {
    let s = i64::from(swing.clamp(STRAIGHT, MAX_SWING));
    let r = t.rem_euclid(EIGHTH);
    // In fiftieths of a tick.
    let fine = if r <= MIDDLE {
        r * s
    } else {
        EIGHTH * 50 - (EIGHTH - r) * (100 - s)
    };
    // Added as a delay, so that no `t` overflows on the way.
    t.saturating_add((fine + 25) / 50 - r)
}

/// `hits` hits spread over `steps` steps as evenly as possible, from the
/// first step.
pub fn spread(steps: usize, hits: usize) -> Vec<bool> {
    let (n, hits) = (steps as u128, hits.min(steps) as u128);
    (0..n).map(|i| i * hits % n < hits).collect()
}
