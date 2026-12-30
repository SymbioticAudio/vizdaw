//! Which sounds are held across the loop's joint, and so get a long join.
//!
//! The level of the input is kept for each millisecond as it comes in, so a
//! layer is judged from a few hundred numbers. Milliseconds are counted from
//! run frame 0: they are the same at every block size and for a press that
//! comes late.

use super::memory::LayerAudio;

/// The milliseconds in a window, whose loudest frame is its level.
const WINDOW: usize = 5;
/// The windows before one that it is held against.
const EARLIER: usize = 4;
/// The milliseconds a judged piece is preceded by.
pub(super) const LEAD: usize = WINDOW * EARLIER;
/// The milliseconds of a long join.
pub(super) const JOIN: usize = 100;
/// The milliseconds after a loop's start that must have no attack.
pub(super) const START: usize = 20;
/// The most milliseconds judged at once, with room for those cut by the
/// ends.
const MOST: usize = LEAD + JOIN + START + 4;

/// A window under -50 dBFS is silence.
const SOUND: f32 = 0.003_162_28;
/// An attack is a window more than 8 dB above the loudest of the four before
/// it. A held low note swings by up to 7.6 dB from window to window.
const LOUDER: f32 = 2.511_886_4;
/// It is one too if its edge is more than 10 dB above the mean of theirs.
/// That finds a hit on a loud chord, which hardly raises the level.
const SHARPER: f32 = 3.162_277_7;

/// The input in one millisecond.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Level {
    /// Its loudest frame.
    peak: f32,
    /// The largest second difference between its frames: how sharply it
    /// bends. High tones and the edges of hits weigh most in it.
    edge: f32,
}

/// Measures frames that follow each other.
#[derive(Debug, Clone, Copy, Default)]
struct Meter {
    /// The last two frames, newest first.
    left: [f32; 2],
    right: [f32; 2],
}

impl Meter {
    /// Raises `level` by these frames. // RT
    fn measure(&mut self, l: &[f32], r: &[f32], level: &mut Level) {
        for (l, r) in l.iter().zip(r) {
            let bend = |x: f32, [a, b]: [f32; 2]| (x - 2.0 * a + b).abs();
            let edge = bend(*l, self.left).max(bend(*r, self.right));
            level.peak = level.peak.max(l.abs()).max(r.abs());
            level.edge = level.edge.max(edge);
            self.left = [*l, self.left[0]];
            self.right = [*r, self.right[0]];
        }
    }
}

/// The levels of the last 2 seconds of input.
pub(super) struct Levels {
    /// The frames in a millisecond.
    frames: u64,
    /// A ring: each millisecond's number, and its level.
    places: Box<[(u64, Level)]>,
    meter: Meter,
    /// One past the newest run frame.
    end: u64,
}

impl Levels {
    /// None yet, for input kept for `len` frames. Allocates.
    pub fn new(sample_rate: f64, len: usize) -> Levels {
        let frames = if sample_rate.is_finite() {
            (sample_rate / 1_000.0).round().clamp(1.0, 1e6) as usize
        } else {
            1
        };
        let none = (u64::MAX, Level::default());
        Levels {
            frames: frames as u64,
            places: vec![none; len / frames + 2].into_boxed_slice(),
            meter: Meter::default(),
            end: 0,
        }
    }

    /// Takes input whose first frame is at run frame `run`. // RT
    pub fn add(&mut self, run: u64, l: &[f32], r: &[f32]) {
        if run > self.end && self.end > 0 {
            // What was skipped is silence; the sound breaks off there.
            let gap = usize::try_from(run - self.end).map_or(2, |gap| gap.min(2));
            let silence = [0.0; 2];
            let silence = silence.get(..gap).unwrap_or_default();
            self.measure(self.end, silence, silence);
        } else if run != self.end {
            self.meter = Meter::default();
        }
        self.measure(run, l, r);
    }

    /// Measures frames that follow the last ones. // RT
    fn measure(&mut self, run: u64, l: &[f32], r: &[f32]) {
        let size = self.places.len() as u64;
        let n = l.len().min(r.len());
        let mut done = 0;
        while done < n {
            let at = run.saturating_add(done as u64);
            let number = at / self.frames;
            let left = self.frames - at % self.frames;
            let len = usize::try_from(left).map_or(n - done, |left| left.min(n - done));
            let place = usize::try_from(number % size).ok();
            let Some(place) = place.and_then(|p| self.places.get_mut(p)) else {
                return;
            };
            if place.0 != number || at < self.end {
                *place = (number, Level::default());
            }
            let l = l.get(done..done + len).unwrap_or_default();
            let r = r.get(done..done + len).unwrap_or_default();
            self.meter.measure(l, r, &mut place.1);
            done += len;
        }
        self.end = run.saturating_add(n as u64);
    }

    /// The frames in a millisecond. // RT
    pub fn frames(&self) -> i64 {
        self.frames as i64
    }

    /// The level of millisecond `number`; None if it is too long ago or not
    /// all in. // RT
    fn get(&self, number: u64) -> Option<Level> {
        let size = self.places.len() as u64;
        let newest = self.end.checked_sub(1)? / self.frames;
        if (number + 1) * self.frames > self.end || number + size <= newest {
            return None;
        }
        let place = self.places.get(usize::try_from(number % size).ok()?)?;
        // One that is not there was skipped.
        Some(if place.0 == number {
            place.1
        } else {
            Level::default()
        })
    }

    /// Whether a sound is held from millisecond `from` to before `to`: no
    /// silence before `sound_to`, and no attack at all. What is no longer
    /// here is read from `layer`, whose frame 0 came in at the run frame
    /// given with it. // RT
    pub fn held(
        &self,
        (from, sound_to, to): (i64, i64, i64),
        layer: Option<(&LayerAudio, i64)>,
    ) -> bool {
        let mut levels = [Level::default(); MOST];
        let first = from - LEAD as i64;
        let len = usize::try_from(to - first).unwrap_or(0);
        let Some(levels) = levels.get_mut(..len) else {
            return false;
        };
        for (i, level) in levels.iter_mut().enumerate() {
            let Ok(number) = u64::try_from(first + i as i64) else {
                return false;
            };
            let old = || layer.and_then(|(audio, run)| self.read(audio, run, number));
            let Some(found) = self.get(number).or_else(old) else {
                return false;
            };
            *level = found;
        }
        let sounding = usize::try_from(sound_to - first).unwrap_or(0);
        let mut windows = levels.windows(LEAD + WINDOW).enumerate();
        windows.all(|(i, levels)| {
            let (earlier, now) = levels.split_at(LEAD);
            let now = loudest(now);
            if i + LEAD + WINDOW <= sounding && now.peak < SOUND {
                return false;
            }
            let (mut peak, mut edge) = (0.0f32, 0.0);
            for level in earlier.chunks(WINDOW).map(loudest) {
                peak = peak.max(level.peak);
                edge += level.edge;
            }
            now.peak <= LOUDER * peak && now.edge <= SHARPER * edge / EARLIER as f32
        })
    }

    /// The level of a millisecond as `audio` has it. // RT
    fn read(&self, audio: &LayerAudio, run: i64, number: u64) -> Option<Level> {
        let first = i64::try_from(number * self.frames).ok()? - run;
        let mut at = u64::try_from(first - 2).ok()?;
        let end = at + 2 + self.frames;
        if end > audio.frames() {
            return None;
        }
        let mut meter = Meter::default();
        let mut level = Level::default();
        let (mut l, mut r) = ([0.0; 64], [0.0; 64]);
        // The two frames before it only lead in.
        let mut n = 2;
        while at < end {
            let (Some(l), Some(r)) = (l.get_mut(..n), r.get_mut(..n)) else {
                return None;
            };
            audio.read_run(at, l, r);
            meter.measure(l, r, &mut level);
            if n == 2 && at + 2 + self.frames == end {
                level = Level::default();
            }
            at += n as u64;
            n = usize::try_from(end - at).map_or(64, |left| left.min(64));
        }
        Some(level)
    }
}

/// The largest of each measure. // RT
fn loudest(levels: &[Level]) -> Level {
    levels.iter().fold(Level::default(), |most, level| Level {
        peak: most.peak.max(level.peak),
        edge: most.edge.max(level.edge),
    })
}
