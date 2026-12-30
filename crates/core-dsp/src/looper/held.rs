//! Which sounds are held across the loop's joint, and so get a long join.
//!
//! As the input comes in, each millisecond of it is marked if it is silent
//! or an attack, so a layer is judged by looking up marks. Milliseconds are
//! counted from run frame 0: they are the same at every block size and for a
//! press that comes late.
//!
//! The rule errs toward the short join. A held chord with a short join has a
//! small bump, but a riff with a long one loses its last note or gets a wrong
//! one.

use super::memory::ring;

/// The milliseconds in a window, whose loudest frame is its level.
const WINDOW: usize = 5;
/// The milliseconds before a window that it is held against: a whole wave of
/// the lowest note of a bass guitar, 41 Hz.
const EARLIER: usize = 25;
/// The milliseconds of a long join: in them, both sides must sound.
const JOIN: i64 = 100;
/// The milliseconds before the loop's start and before its end that must have
/// no attack.
const CALM: i64 = 500;
/// The milliseconds after a loop's start that must have no attack.
const START: i64 = 20;
/// The marks kept, a minute's worth: a loop that is rounded down to whole bars
/// ends up to half a bar before the press.
const MARKS: usize = 1 << 16;

/// A window under -50 dBFS is silence.
const SOUND: f32 = 0.003_162_28;
/// An attack is a window more than 6 dB above what came before it.
const LOUDER: f32 = 1.995_262_3;
/// It is one too if its edge is more than 5 dB above. That finds a hit on a
/// loud chord, which hardly raises the level.
const SHARPER: f32 = 1.778_279_4;

/// Marks a millisecond at which a silent window ends.
const SILENT: u8 = 1;
/// Marks a millisecond at which an attack's window ends.
const ATTACK: u8 = 2;

/// The input in one millisecond.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Level {
    /// Its loudest frame.
    peak: f32,
    /// The largest second difference between its frames: how sharply it
    /// bends. High tones and the edges of hits weigh most in it.
    edge: f32,
}

/// The marks of the last minute of input.
pub(super) struct Levels {
    /// The frames in a millisecond.
    frames: u64,
    /// A ring, by the millisecond's number.
    marks: Box<[u8]>,
    /// The last milliseconds that are all in, oldest first.
    recent: [Level; EARLIER + WINDOW],
    /// The one that is coming in.
    now: Level,
    /// The last two frames, newest first.
    left: [f32; 2],
    right: [f32; 2],
    /// The first millisecond since the input last started afresh.
    first: u64,
    /// One past the newest run frame; None before the first.
    end: Option<u64>,
}

impl Levels {
    /// None yet. Allocates.
    pub fn new(sample_rate: f64) -> Levels {
        let frames = if sample_rate.is_finite() {
            (sample_rate / 1_000.0).round().clamp(1.0, 1e6) as u64
        } else {
            1
        };
        Levels {
            frames,
            marks: vec![0; MARKS].into_boxed_slice(),
            recent: [Level::default(); EARLIER + WINDOW],
            now: Level::default(),
            left: [0.0; 2],
            right: [0.0; 2],
            first: 0,
            end: None,
        }
    }

    /// Takes input whose first frame is at run frame `run`. What was skipped
    /// is silence; a `run` before the end starts afresh. // RT
    pub fn add(&mut self, run: u64, l: &[f32], r: &[f32]) {
        match self.end {
            Some(end) if run >= end => self.skip(end, run),
            _ => {
                self.recent = [Level::default(); EARLIER + WINDOW];
                self.now = Level::default();
                (self.left, self.right) = ([0.0; 2], [0.0; 2]);
                self.first = run.div_ceil(self.frames);
            }
        }
        self.measure(run, l, r);
    }

    /// Takes silence from run frame `from` to before `to`. // RT
    fn skip(&mut self, from: u64, to: u64) {
        const SILENCE: [f32; 64] = [0.0; 64];
        // After this much nothing before it counts.
        let near = to.min(from.saturating_add((EARLIER + WINDOW + 2) as u64 * self.frames));
        let mut at = from;
        while at < near {
            let n = usize::try_from(near - at).map_or(64, |n| n.min(64));
            let silence = SILENCE.get(..n).unwrap_or_default();
            self.measure(at, silence, silence);
            at += n as u64;
        }
        let (at, to) = (at / self.frames, to / self.frames);
        let n = (to - at).min(MARKS as u64);
        let marks = ring(&mut self.marks, to - n).take(n as usize);
        marks.for_each(|mark| *mark = SILENT);
    }

    /// Takes frames that follow the last ones. // RT
    fn measure(&mut self, run: u64, l: &[f32], r: &[f32]) {
        let mut at = run;
        for (l, r) in l.iter().zip(r) {
            let bend = |x: f32, [a, b]: [f32; 2]| (x - 2.0 * a + b).abs();
            let edge = bend(*l, self.left).max(bend(*r, self.right));
            self.now.peak = self.now.peak.max(l.abs()).max(r.abs());
            self.now.edge = self.now.edge.max(edge);
            self.left = [*l, self.left[0]];
            self.right = [*r, self.right[0]];
            at = at.saturating_add(1);
            if at % self.frames == 0 {
                self.mark(at / self.frames - 1);
            }
        }
        self.end = Some(at);
    }

    /// Marks millisecond `number`, which is all in. // RT
    fn mark(&mut self, number: u64) {
        self.recent.rotate_left(1);
        if let Some(last) = self.recent.last_mut() {
            *last = std::mem::take(&mut self.now);
        }
        let (earlier, now) = self.recent.split_at(EARLIER);
        let (earlier, now) = (loudest(earlier), loudest(now));
        let mut mark = 0;
        if now.peak < SOUND {
            mark |= SILENT;
        }
        if now.peak > LOUDER * earlier.peak || now.edge > SHARPER * earlier.edge {
            mark |= ATTACK;
        }
        if let Some(place) = ring(&mut self.marks, number).next() {
            *place = mark;
        }
    }

    /// Whether a sound is held up to run frame `at`, where a loop starts or
    /// ends, and, for a `start`, a little after it. None if that is not all
    /// in yet. // RT
    pub fn held(&self, at: i64, start: bool) -> Option<bool> {
        let ms = self.frames as i64;
        // The one that a start is in counts to both sides.
        let to = if start {
            (at + START * ms).div_euclid(ms) + 1
        } else {
            at.div_euclid(ms)
        };
        let end = self.end.and_then(|end| i64::try_from(end).ok())?;
        if to * ms > end {
            return None;
        }
        let from = (at - CALM * ms).div_euclid(ms);
        let oldest = (end / ms - MARKS as i64).max(self.first as i64);
        if from < oldest {
            return Some(false);
        }
        // Whole windows between these two are in the join.
        let sounds = (at - JOIN * ms).div_euclid(ms) + WINDOW as i64 - 1;
        let sounds = sounds..at.div_euclid(ms);
        let marked = |number: i64, mark: u8| {
            let place = usize::try_from(number).unwrap_or(0) % MARKS;
            self.marks.get(place).is_none_or(|m| m & mark != 0)
        };
        let attack = (from..to).any(|number| marked(number, ATTACK));
        Some(!attack && !sounds.into_iter().any(|number| marked(number, SILENT)))
    }
}

/// The largest of each measure. // RT
fn loudest(levels: &[Level]) -> Level {
    levels.iter().fold(Level::default(), |most, level| Level {
        peak: most.peak.max(level.peak),
        edge: most.edge.max(level.edge),
    })
}
