//! The beats the looper counts by: the song's while it plays, and a clock
//! of its own while it is stopped.
//!
//! The clock is a list of sections, each with a steady tempo and meter. It
//! goes back far enough to place a press that comes late.

use super::clock::Grid;
use super::port::BlockFacts;

/// How near to half a beat off counts as that, in beats.
const TIE: f64 = 1e-3;
/// How many sections are kept.
const SECTIONS: usize = 256;
/// The frames in a quarter note that are taken for a tempo.
const QUARTERS: std::ops::RangeInclusive<f64> = 8.0..=1e9;
/// The quarter notes in a beat that are taken for a meter.
const BEATS: std::ops::RangeInclusive<f64> = 1.0 / 64.0..=64.0;
/// The largest song position taken, in quarter notes.
const MOST_BEATS: f64 = 1e9;

/// A stretch of run frames with steady beats.
#[derive(Debug, Clone, Copy)]
pub(super) struct Section {
    /// Its first run frame.
    run: i64,
    /// The position there, in quarter notes.
    beats: f64,
    /// A bar line at or before `beats`.
    bar: f64,
    /// The frames in a quarter note; 0 if there is no usable tempo.
    quarter: f64,
    /// The tempo and meter as the host gave them.
    pub grid: Grid,
    /// Whether the song was playing.
    pub playing: bool,
}

impl Section {
    /// The section before there is any.
    const NONE: Section = Section {
        run: 0,
        beats: 0.0,
        bar: 0.0,
        quarter: 0.0,
        grid: Grid {
            bpm: 0.0,
            sample_rate: 0.0,
            quarters_per_beat: 1.0,
            beats_per_bar: 4,
        },
        playing: false,
    };

    /// What a block says, with nothing in it that cannot be used. // RT
    pub fn from_facts(facts: &BlockFacts, run: i64) -> Section {
        let grid = facts.grid;
        let quarter = grid.frames_per_beat() / grid.quarters_per_beat;
        let meter = grid.beats_per_bar > 0 && BEATS.contains(&grid.quarters_per_beat);
        let quarter = if QUARTERS.contains(&quarter) && meter {
            quarter
        } else {
            0.0
        };
        let usable = |b: f64| b.is_finite() && b.abs() <= MOST_BEATS;
        let beats = if usable(facts.beats) {
            facts.beats
        } else {
            0.0
        };
        let bar = facts.bar_start_beats;
        Section {
            run,
            beats,
            bar: if usable(bar) && bar <= beats {
                bar
            } else {
                beats
            },
            quarter,
            grid,
            playing: facts.playing,
        }
    }

    /// Has it all come by `by` frames later. // RT
    pub fn put_off(&mut self, by: i64) {
        self.run += by;
    }

    /// The same run frame, if the song comes by `frames` later. Its bar line
    /// may then lie some bars before. // RT
    pub fn delayed(&self, frames: i64) -> Section {
        if frames == 0 {
            return *self;
        }
        let beats = self.beats - self.quarters(frames as f64);
        Section {
            beats,
            bar: self.bar_before(beats),
            ..*self
        }
    }

    /// The frames in one beat of the meter; 0 without a tempo. // RT
    pub fn beat(&self) -> f64 {
        if self.quarter > 0.0 {
            self.quarter * self.grid.quarters_per_beat
        } else {
            0.0
        }
    }

    /// `frames` as quarter notes; 0 without a tempo. // RT
    pub fn quarters(&self, frames: f64) -> f64 {
        if self.quarter > 0.0 {
            frames / self.quarter
        } else {
            0.0
        }
    }

    /// The position at run frame `run`. // RT
    pub fn beats_at(&self, run: f64) -> f64 {
        self.beats + self.quarters(run - self.run as f64)
    }

    /// The run frame, not rounded, at position `beats`. // RT
    pub fn run_at(&self, beats: f64) -> f64 {
        self.run as f64 + (beats - self.beats) * self.quarter
    }

    /// The length of a bar in quarter notes. // RT
    fn bar_len(&self) -> f64 {
        self.grid.quarters_per_beat * f64::from(self.grid.beats_per_bar)
    }

    /// The bar line at or before position `beats`. // RT
    pub fn bar_before(&self, beats: f64) -> f64 {
        if self.quarter <= 0.0 {
            return beats;
        }
        let len = self.bar_len();
        self.bar + ((beats - self.bar) / len + 1e-6).floor() * len
    }

    /// The position of the beat nearest to run frame `run`. // RT
    pub fn nearest_beat(&self, run: i64) -> f64 {
        if self.quarter <= 0.0 {
            return self.beats;
        }
        let beat = self.grid.quarters_per_beat;
        let count = (self.beats_at(run as f64) - self.bar) / beat;
        self.bar + count.round() * beat
    }

    /// How far to move something that is on a line of a grid of `beat`
    /// frames at run frame `line`, so that it is on one here: at most half
    /// a beat, seen from run frame `now`. // RT
    pub fn off_the_beat(&self, line: f64, beat: f64, now: i64) -> f64 {
        if self.quarter <= 0.0 || beat <= 0.0 {
            return 0.0;
        }
        let here = (self.beats_at(now as f64) - self.bar) * self.quarter / beat;
        let there = (now as f64 - line) / beat;
        let off = there - here;
        // Half a beat off is a tie, but for the rounding to whole frames:
        // all loops go the same way.
        (off - (off - 0.5 + TIE).ceil()) * beat
    }

    /// Whether `next`, later, is where this section leads. // RT
    fn leads_to(&self, next: &Section) -> bool {
        if self.playing != next.playing || self.grid != next.grid {
            return false;
        }
        if self.quarter <= 0.0 {
            return true;
        }
        let off = (self.beats_at(next.run as f64) - next.beats).abs();
        let bars = (next.bar - self.bar) / self.bar_len();
        off * self.quarter < 0.5 && (bars - bars.round()).abs() < 1e-6
    }
}

/// The sections, newest last.
pub(super) struct SongClock {
    /// A ring.
    sections: Box<[Section]>,
    /// How many were ever added.
    count: usize,
}

impl SongClock {
    /// A clock that has seen nothing. Allocates.
    pub fn new() -> SongClock {
        SongClock {
            sections: vec![Section::NONE; SECTIONS].into_boxed_slice(),
            count: 0,
        }
    }

    /// The newest section. // RT
    pub fn now(&self) -> Section {
        self.back(0)
    }

    /// The `i`th section from the newest. // RT
    fn back(&self, i: usize) -> Section {
        let place = self.count.wrapping_sub(i + 1) % SECTIONS;
        let found = if i < self.count.min(SECTIONS) {
            self.sections.get(place)
        } else {
            None
        };
        found.copied().unwrap_or(Section::NONE)
    }

    /// The section run frame `run` is in; the oldest kept if it was
    /// before. // RT
    pub fn at(&self, run: i64) -> Section {
        let kept = self.count.min(SECTIONS);
        (0..kept)
            .map(|i| self.back(i))
            .find(|s| s.run <= run)
            .unwrap_or_else(|| self.back(kept.saturating_sub(1)))
    }

    /// Whether the song has played since run frame `run`. // RT
    pub fn played_since(&self, run: i64) -> bool {
        let kept = (0..self.count.min(SECTIONS)).map(|i| self.back(i));
        kept.take_while(|s| s.run > run).any(|s| s.playing)
    }

    /// Adds a section. // RT
    fn begin(&mut self, section: Section) {
        if let Some(place) = self.sections.get_mut(self.count % SECTIONS) {
            *place = section;
            self.count += 1;
        }
    }

    /// Takes a block's facts at run frame `run`, for a song that comes by
    /// `arrival` frames later. While it is stopped the beats run on from where
    /// they were. // RT
    pub fn follow(&mut self, facts: &BlockFacts, run: i64, arrival: i64) {
        let mut next = Section::from_facts(facts, run).delayed(arrival);
        let last = self.now();
        if !next.playing && self.count > 0 {
            next.beats = last.beats_at(run as f64);
            next.bar = last.bar_before(next.beats);
        }
        if self.count == 0 || !last.leads_to(&next) {
            self.begin(next);
        }
    }

    /// Sets the looper's own clock: run frame `from` is beat 0 of a bar.
    /// Seen from `now`. // RT
    pub fn restart(&mut self, from: i64, now: i64) {
        let last = self.now();
        self.begin(Section {
            run: now,
            beats: last.quarters((now - from) as f64),
            bar: 0.0,
            ..last
        });
    }
}
