//! Live loudness of the master (EBU R 128, ITU-R BS.1770). The audio thread
//! only copies master's samples into a ring ([`LoudnessTap`]); the
//! collector's thread measures them ([`LoudnessMeter`]) and leaves the
//! readings where [`LoudnessCells::read`] finds them.

use ebur128::{EbuR128, Mode};
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// The ring holds this many seconds, far more than the collector sleeps.
const RING_SECONDS: usize = 2;
/// Frames measured at a time.
const CHUNK: usize = 1024;
/// In the ring in place of a sample: a new measurement starts here. No
/// sample is NaN ([`LoudnessTap::push`]).
const START: f32 = f32::NAN;

/// Master's loudness now. Each is `None` while there is nothing to say:
/// too little was played yet, or it was silent.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LiveLoudness {
    /// The last 400 ms, in LUFS.
    pub momentary: Option<f64>,
    /// The last 3 s, in LUFS.
    pub short_term: Option<f64>,
    /// Since the measurement started, gated, in LUFS.
    pub integrated: Option<f64>,
    /// The highest true peak since it started, in dBTP.
    pub true_peak: Option<f64>,
}

/// The last readings (`f64` bits; NaN is `None`).
#[derive(Debug)]
pub(crate) struct LoudnessCells {
    values: [AtomicU64; 4],
    /// Start afresh, asked for by [`LoudnessCells::reset`].
    reset: AtomicBool,
}

impl LoudnessCells {
    fn new() -> LoudnessCells {
        LoudnessCells {
            values: std::array::from_fn(|_| AtomicU64::new(f64::NAN.to_bits())),
            reset: AtomicBool::new(false),
        }
    }

    /// The last readings; none while a reset has not been taken.
    pub fn read(&self) -> LiveLoudness {
        if self.reset.load(Ordering::Acquire) {
            return LiveLoudness::default();
        }
        let [momentary, short_term, integrated, true_peak] = self.values.each_ref().map(|v| {
            let v = f64::from_bits(v.load(Ordering::Relaxed));
            v.is_finite().then_some(v)
        });
        LiveLoudness {
            momentary,
            short_term,
            integrated,
            true_peak,
        }
    }

    /// Starts the measurement afresh.
    pub fn reset(&self) {
        self.reset.store(true, Ordering::Release);
    }

    fn write(&self, l: LiveLoudness) {
        let new = [l.momentary, l.short_term, l.integrated, l.true_peak];
        for (cell, v) in self.values.iter().zip(new) {
            cell.store(v.unwrap_or(f64::NAN).to_bits(), Ordering::Relaxed);
        }
    }
}

/// The audio thread's end.
pub(crate) struct LoudnessTap {
    ring: Producer<f32>,
    /// A start the full ring had no room for.
    starting: bool,
}

impl LoudnessTap {
    /// The transport rolls: the samples from here on are a new
    /// measurement. // RT
    pub fn start(&mut self) {
        self.starting = true;
    }

    /// Master's `left` and `right`, as long as each other. What a full ring
    /// has no room for is lost: the reading skips it. // RT
    pub fn push(&mut self, left: &[f32], right: &[f32]) {
        if self.starting {
            // Both slots of a frame, so the ring stays in step.
            if self.ring.slots() < 2 {
                return;
            }
            self.starting = false;
            let _ = self.ring.push(START);
            let _ = self.ring.push(START);
        }
        let want = left.len().min(right.len()).saturating_mul(2);
        let room = self.ring.slots() & !1;
        let Ok(chunk) = self.ring.write_chunk_uninit(want.min(room)) else {
            return;
        };
        let clean = |x: &f32| if x.is_finite() { *x } else { 0.0 };
        chunk.fill_from_iter(
            left.iter()
                .zip(right)
                .flat_map(|(l, r)| [clean(l), clean(r)]),
        );
    }
}

/// The collector's end.
pub(crate) struct LoudnessMeter {
    ring: Consumer<f32>,
    cells: Arc<LoudnessCells>,
    meter: EbuR128,
    /// Interleaved frames on their way to `meter`.
    buf: Vec<f32>,
}

impl LoudnessMeter {
    /// Measures what the ring holds. Not real-time safe.
    pub fn run(&mut self) {
        let mut fresh = false;
        // Before the ring's samples: they were played before the reset.
        if self.cells.reset.load(Ordering::Acquire) {
            while self.ring.pop().is_ok() {}
            self.meter.reset();
            self.cells.write(LiveLoudness::default());
            self.cells.reset.store(false, Ordering::Release);
        }
        loop {
            self.buf.clear();
            let mut start = false;
            while self.buf.len() < CHUNK * 2 {
                let Ok(l) = self.ring.pop() else { break };
                let r = self.ring.pop().unwrap_or(l);
                if l.is_nan() {
                    start = true;
                    break;
                }
                self.buf.extend([l, r]);
            }
            if self.buf.is_empty() && !start {
                break;
            }
            fresh = true;
            // Two channels, whole frames: never refused.
            let _ = self.meter.add_frames_f32(&self.buf);
            if start {
                self.meter.reset();
            }
        }
        if fresh {
            self.cells.write(self.now());
        }
    }

    fn now(&self) -> LiveLoudness {
        let lufs = |r: Result<f64, ebur128::Error>| r.ok().filter(|v| v.is_finite());
        let peak = (0..2)
            .filter_map(|c| self.meter.true_peak(c).ok())
            .fold(0f64, f64::max);
        LiveLoudness {
            momentary: lufs(self.meter.loudness_momentary()),
            short_term: lufs(self.meter.loudness_shortterm()),
            integrated: lufs(self.meter.loudness_global()),
            true_peak: (peak > 0.0).then(|| 20.0 * peak.log10()),
        }
    }
}

/// A tap, its meter and its readings at `sample_rate`; `None` for a rate
/// that can't be measured. Not real-time safe.
pub(crate) fn loudness(
    sample_rate: f64,
) -> Option<(LoudnessTap, LoudnessMeter, Arc<LoudnessCells>)> {
    let rate = sample_rate.round() as u32;
    let mode = Mode::M | Mode::S | Mode::I | Mode::TRUE_PEAK;
    let meter = EbuR128::new(2, rate, mode).ok()?;
    let slots = usize::try_from(rate).ok()?.checked_mul(2 * RING_SECONDS)?;
    let (tx, rx) = RingBuffer::new(slots);
    let cells = Arc::new(LoudnessCells::new());
    Some((
        LoudnessTap {
            ring: tx,
            starting: false,
        },
        LoudnessMeter {
            ring: rx,
            cells: Arc::clone(&cells),
            meter,
            buf: Vec::with_capacity(CHUNK * 2),
        },
        cells,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: usize = 48_000;

    fn sine(seconds: f64, level: f32) -> Vec<f32> {
        let step = std::f64::consts::TAU * 997.0 / RATE as f64;
        (0..(seconds * RATE as f64) as usize)
            .map(|i| level * (i as f64 * step).sin() as f32)
            .collect()
    }

    fn play(tap: &mut LoudnessTap, meter: &mut LoudnessMeter, x: &[f32]) {
        for block in x.chunks(512) {
            tap.push(block, block);
            meter.run();
        }
    }

    fn near(got: Option<f64>, want: f64) {
        let got = got.expect("a reading");
        assert!((got - want).abs() < 0.1, "{got}, not {want}");
    }

    /// A 997 Hz sine at -20 dBFS in both channels is -20 LUFS (R 128's own
    /// calibration tone, 3 dB down for its power, 3 dB up for two channels).
    #[test]
    fn a_calibration_tone_reads_its_level() {
        let (mut tap, mut meter, cells) = loudness(RATE as f64).unwrap();
        assert_eq!(cells.read(), LiveLoudness::default());
        tap.start();
        play(&mut tap, &mut meter, &sine(4.0, 0.1));
        let l = cells.read();
        near(l.momentary, -20.0);
        near(l.short_term, -20.0);
        near(l.integrated, -20.0);
        near(l.true_peak, -20.0);
    }

    #[test]
    fn a_new_start_forgets_what_was_played_before() {
        let (mut tap, mut meter, cells) = loudness(RATE as f64).unwrap();
        tap.start();
        play(&mut tap, &mut meter, &sine(4.0, 0.5));
        tap.start();
        play(&mut tap, &mut meter, &sine(4.0, 0.1));
        near(cells.read().integrated, -20.0);
        near(cells.read().true_peak, -20.0);
    }

    #[test]
    fn a_reset_clears_at_once_and_measures_on() {
        let (mut tap, mut meter, cells) = loudness(RATE as f64).unwrap();
        tap.start();
        play(&mut tap, &mut meter, &sine(4.0, 0.5));
        cells.reset();
        assert_eq!(cells.read(), LiveLoudness::default());
        play(&mut tap, &mut meter, &sine(4.0, 0.1));
        near(cells.read().integrated, -20.0);
    }

    /// A ring nobody empties loses samples, never its place: what comes
    /// after is still left and right, and a start is not lost.
    #[test]
    fn a_full_ring_keeps_its_place() {
        let (mut tap, mut meter, cells) = loudness(RATE as f64).unwrap();
        let loud = sine(3.0, 0.5);
        tap.push(&loud, &loud);
        tap.start();
        tap.push(&loud, &loud);
        meter.run();
        let (quiet, none) = (sine(4.0, 0.1), vec![0f32; 512]);
        for block in quiet.chunks(512) {
            tap.push(block, none.get(..block.len()).unwrap());
            meter.run();
        }
        near(cells.read().integrated, -23.0);
    }

    #[test]
    fn silence_and_broken_samples_read_nothing() {
        let (mut tap, mut meter, cells) = loudness(RATE as f64).unwrap();
        tap.start();
        play(&mut tap, &mut meter, &vec![0.0; RATE * 4]);
        play(&mut tap, &mut meter, &[f32::NAN, f32::INFINITY]);
        assert_eq!(cells.read(), LiveLoudness::default());
        assert!(loudness(0.0).is_none());
    }
}
