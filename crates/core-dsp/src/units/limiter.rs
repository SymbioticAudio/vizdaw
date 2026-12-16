// Ported from MIT-licensed code; see scripts/licence-texts/dsp-port-b/SOURCE.
//! `limiter`: a look-ahead brick-wall limiter with optional true-peak
//! detection (plug-in suite spec §11.5, plan Task 13).
//!
//! The input (after Input Gain) goes into a delay line of
//! `look + 8` frames, `look = round(0.005·sr)`. Each frame, the detector
//! reads the sample 8 frames back; the true-peak interpolator (48 taps
//! at 4×, fed from 2 frames back) estimates the peaks around that same
//! sample. The detector asks
//! for the gain `ceiling / peak` when the peak is over the ceiling. That
//! request is held for `look + 1` frames by a sliding minimum, released by
//! a one-pole (Release), and smoothed by a moving average exactly
//! `look + 1` frames long. So the gain has reached each request by the
//! time its sample leaves the delay line, and the output is never over
//! the ceiling; a final clamp at the ceiling catches rounding only.
//!
//! Two gain paths run all the time: one fed by the sample peak, one by
//! the true peak (the larger of the sample peak and the interpolator's
//! estimate; 4× at 44.1/48 kHz). True Peak picks the path; switching
//! crossfades the applied gain linearly between them over 10 ms. Neither
//! path is ever cold, the audio path is untouched and the latency never
//! changes, so a switch has no gap and no click. A second switch on the
//! same frame cancels the first (the playing path stays); one during the
//! fade turns it round from where it is.
//!
//! Smoothing (spec §10): Input Gain and Ceiling glide linearly over
//! 20 ms. The ceiling the final clamp uses is the one the detector used
//! for the outgoing sample (delayed `look` frames with it), so a ceiling
//! move never clips. Release changes take effect at once (they set how
//! fast the gain moves, not the gain).
//!
//! Everything runs per frame from a counter since `reset`, so any block
//! split gives the same output. Below the ceiling the gain is exactly 1
//! and the unit is a pure delay.

use crate::dsp::{Interpolator, PolyphaseBank, Ramp, flush, sanitize_sample, true_peak_factor};
use crate::sanitize_param;
use crate::{Category, Effect, ParamSpec, Preset, Taper, Transport, Unit, UnitDescriptor};

/// The look-ahead, in seconds.
const LOOKAHEAD_S: f64 = 0.005;

/// The descriptor's `max_gain_db`: Input Gain at +24 dB on a signal under
/// the ceiling. The limiter itself only ever reduces.
const MAX_GAIN_DB: f32 = 24.0;

/// The largest magnitude the delay line holds after Input Gain; hostile
/// input past it is clamped so the detector's sums stay finite.
const MAX_SAMPLE: f64 = 1.0e30;

/// The true-peak detector's smallest oversampling factor. The phases of
/// a factor-`f` bank sit at odd multiples of `1/(2f)` of a frame, so at 2×
/// a peak half-way between samples can read up to 0.69 dB low (a quarter-
/// rate tone); at 4× the worst case is 0.17 dB. So 4× at every rate, not
/// only at 44.1/48 kHz, and the 0.6 dB true-peak bound holds at 96 kHz.
const MIN_TP_FACTOR: usize = 4;

/// How far back, in frames, the detector reads the sample it checks (and
/// so the latency beyond the look-ahead). The true-peak interpolator is
/// fed from the delay line `DETECT_DELAY − bank.delay()` frames back, so
/// its estimates fall around the same sample.
const DETECT_DELAY: usize = 8;

/// Frames between re-sums of a moving average's running total, to cancel
/// drift (counted since `reset`).
const RESUM_EVERY: u64 = 1 << 16;

const OFF_ON: &[&str] = &["Off", "On"];

const fn param(
    id: u32,
    name: &'static str,
    range: (f64, f64, f64),
    taper: Taper,
    unit: Unit,
) -> ParamSpec {
    ParamSpec {
        id,
        name,
        module: "Limiter",
        min: range.0,
        max: range.1,
        default: range.2,
        taper,
        unit,
        choices: &[],
        automatable: true,
        read_only: false,
        affects_latency: false,
    }
}

static PARAMS: [ParamSpec; 5] = [
    param(1, "Input Gain", (0.0, 24.0, 0.0), Taper::Linear, Unit::Db),
    param(2, "Ceiling", (-24.0, 0.0, -1.0), Taper::Linear, Unit::Db),
    param(3, "Release", (1.0, 1000.0, 60.0), Taper::Log, Unit::Ms),
    ParamSpec {
        id: 4,
        name: "True Peak",
        module: "Limiter",
        min: 0.0,
        max: 1.0,
        default: 1.0,
        taper: Taper::Linear,
        unit: Unit::None,
        choices: OFF_ON,
        automatable: true,
        read_only: false,
        affects_latency: false,
    },
    ParamSpec {
        id: 5,
        name: "Gain Reduction",
        module: "Limiter",
        min: -40.0,
        max: 0.0,
        default: 0.0,
        taper: Taper::Linear,
        unit: Unit::Db,
        choices: &[],
        automatable: false,
        read_only: true,
        affects_latency: false,
    },
];

static PRESETS: [Preset; 5] = [
    Preset {
        name: "Master \u{2212}1 dBTP",
        values: &[(4, 1.0), (2, -1.0)],
    },
    Preset {
        name: "Master \u{2212}0.3 dB",
        values: &[(4, 0.0), (2, -0.3)],
    },
    Preset {
        name: "Loud",
        values: &[(1, 6.0), (2, -0.5), (3, 30.0)],
    },
    Preset {
        name: "Safety",
        values: &[(2, -0.1), (3, 200.0)],
    },
    Preset {
        name: "Gentle",
        values: &[(3, 300.0)],
    },
];

/// The unit's description.
pub(crate) static DESCRIPTOR: UnitDescriptor = UnitDescriptor {
    id: "limiter",
    name: "Limiter",
    category: Category::Dynamics,
    params: &PARAMS,
    presets: &PRESETS,
    key_input: false,
    state_version: 1,
    // Input Gain's +24 dB; `max_gain_bounds_the_measured_response` checks it.
    max_gain_db: MAX_GAIN_DB,
};

// Parameter indices (position in PARAMS, id − 1).
const INPUT_GAIN: usize = 0;
const CEILING: usize = 1;
const RELEASE: usize = 2;
const TRUE_PEAK: usize = 3;

fn sane_sr(sample_rate: f64) -> f64 {
    if sample_rate.is_finite() && sample_rate >= 1000.0 {
        sample_rate.min(1_536_000.0)
    } else {
        48_000.0
    }
}

/// `secs` seconds in whole frames at `sr`, at least 1.
fn frames(secs: f64, sr: f64) -> u32 {
    (secs * sr).round().clamp(1.0, f64::from(u32::MAX)) as u32
}

fn db_to_gain(db: f64) -> f32 {
    10f64.powf(db / 20.0) as f32
}

/// The one-pole release coefficient for `ms` at `sr`.
fn release_coef(ms: f64, sr: f64) -> f64 {
    if ms <= 0.0 {
        0.0
    } else {
        (-1.0 / (ms * 0.001 * sr)).exp()
    }
}

/// A fixed-capacity monotonic queue for a sliding minimum: `(frame,
/// gain)` pairs with gains rising from front to back. Replaces the
/// upstream `VecDeque`; it never allocates after `new`.
#[derive(Debug, Clone, Default)]
struct MinQueue {
    buf: Vec<(u64, f64)>,
    head: usize,
    len: usize,
}

impl MinQueue {
    fn new(capacity: usize) -> Self {
        Self {
            buf: vec![(0, 1.0); capacity.max(1)],
            head: 0,
            len: 0,
        }
    }

    fn clear(&mut self) {
        self.head = 0;
        self.len = 0;
    }

    fn slot(&self, i: usize) -> usize {
        (self.head + i) % self.buf.len()
    }

    fn back(&self) -> Option<(u64, f64)> {
        let i = self.len.checked_sub(1)?;
        self.buf.get(self.slot(i)).copied()
    }

    fn front(&self) -> Option<(u64, f64)> {
        if self.len == 0 {
            return None;
        }
        self.buf.get(self.head).copied()
    }

    fn pop_front(&mut self) {
        if self.len > 0 {
            self.head = (self.head + 1) % self.buf.len();
            self.len -= 1;
        }
    }

    /// Adds `(t, g)` after dropping every entry it outranks; then drops
    /// the entries older than `window` frames. Returns the minimum.
    fn push(&mut self, t: u64, g: f64, window: u64) -> f64 {
        while let Some((_, v)) = self.back() {
            if v >= g {
                self.len -= 1;
            } else {
                break;
            }
        }
        if self.len == self.buf.len() {
            // Cannot happen with the capacity `new` is given; keep the
            // newest rather than overrun.
            self.pop_front();
        }
        let at = self.slot(self.len);
        if let Some(s) = self.buf.get_mut(at) {
            *s = (t, g);
        }
        self.len += 1;
        while let Some((i, _)) = self.front() {
            if i + window <= t {
                self.pop_front();
            } else {
                break;
            }
        }
        self.front().map_or(1.0, |(_, v)| v)
    }
}

/// One gain path: requested gains in, applied gain out (hold, release,
/// moving average).
#[derive(Debug, Clone, Default)]
struct GainPath {
    min: MinQueue,
    /// The released gain.
    released: f64,
    /// The moving average's ring and running total.
    ring: Vec<f64>,
    pos: usize,
    sum: f64,
}

impl GainPath {
    /// A path whose hold and average span `window` frames.
    fn new(window: usize) -> Self {
        let window = window.max(1);
        let mut p = Self {
            min: MinQueue::new(window + 1),
            released: 1.0,
            ring: vec![1.0; window],
            pos: 0,
            sum: 0.0,
        };
        p.clear();
        p
    }

    fn clear(&mut self) {
        self.min.clear();
        self.released = 1.0;
        self.ring.iter_mut().for_each(|v| *v = 1.0);
        self.pos = 0;
        self.sum = self.ring.len() as f64;
    }

    /// The gain for frame `t` (counted since `reset`), given this frame's
    /// request and the release coefficient.
    #[inline]
    fn next(&mut self, t: u64, request: f64, rel: f64) -> f64 {
        let window = self.ring.len() as u64;
        let m = self.min.push(t, request, window);
        self.released = if m < self.released {
            m
        } else {
            flush(self.released + (m - self.released) * (1.0 - rel))
        };
        if let Some(slot) = self.ring.get_mut(self.pos) {
            self.sum += self.released - *slot;
            *slot = self.released;
        }
        self.pos = (self.pos + 1) % self.ring.len();
        if (t + 1) % RESUM_EVERY == 0 {
            self.sum = self.ring.iter().sum();
        }
        self.sum / self.ring.len() as f64
    }
}

/// The `limiter` effect.
pub(crate) struct Limiter {
    values: [f64; 5],
    sr: f64,
    /// Look-ahead frames, `round(0.005·sr)` (at least 1).
    look: usize,
    /// Frames in a 20 ms glide.
    ramp_frames: u32,
    /// Frames in the 10 ms detector crossfade.
    fade_len: u32,
    input_gain: Ramp,
    /// The ceiling as a gain.
    ceiling: Ramp,
    /// The release coefficient.
    rel: f64,
    /// The true-peak path's share of the applied gain: 0 or 1, gliding
    /// over 10 ms when True Peak is switched.
    tp_mix: Ramp,
    bank: PolyphaseBank,
    interp: [Interpolator; 2],
    /// Per side, `look + 8 + 1` frames of gained input.
    delay: [Vec<f32>; 2],
    wpos: usize,
    /// The ceiling each frame was detected against, `look` frames long,
    /// so the clamp uses the outgoing sample's ceiling.
    ceilings: Vec<f32>,
    sample_path: GainPath,
    true_path: GainPath,
    /// Frames since `reset`.
    t: u64,
    /// The deepest reduction in the last `process` call, in dB (≤ 0).
    gr_db: f32,
}

impl Limiter {
    pub(crate) fn new() -> Self {
        let mut values = [0.0; 5];
        for (v, p) in values.iter_mut().zip(PARAMS.iter()) {
            *v = p.default;
        }
        let mut l = Self {
            values,
            sr: 48_000.0,
            look: 1,
            ramp_frames: 960,
            fade_len: 480,
            input_gain: Ramp::new(1.0),
            ceiling: Ramp::new(1.0),
            rel: 0.0,
            tp_mix: Ramp::new(1.0),
            bank: PolyphaseBank::new(1),
            interp: [Interpolator::default(); 2],
            delay: [Vec::new(), Vec::new()],
            wpos: 0,
            ceilings: Vec::new(),
            sample_path: GainPath::default(),
            true_path: GainPath::default(),
            t: 0,
            gr_db: 0.0,
        };
        l.prepare(48_000.0, 0);
        l
    }

    fn value(&self, index: usize) -> f64 {
        self.values.get(index).copied().unwrap_or(0.0)
    }

    fn tp_target(&self) -> f32 {
        if self.value(TRUE_PEAK) >= 0.5 {
            1.0
        } else {
            0.0
        }
    }

    /// Lands every glide on the current settings.
    fn land(&mut self) {
        self.input_gain.jump(db_to_gain(self.value(INPUT_GAIN)));
        self.ceiling.jump(db_to_gain(self.value(CEILING)));
        self.tp_mix.jump(self.tp_target());
        self.rel = release_coef(self.value(RELEASE), self.sr);
    }
}

impl Effect for Limiter {
    fn descriptor(&self) -> &'static UnitDescriptor {
        &DESCRIPTOR
    }

    fn prepare(&mut self, sample_rate: f64, _max_frames: usize) {
        self.sr = sane_sr(sample_rate);
        self.look = ((LOOKAHEAD_S * self.sr).round() as usize).max(1);
        self.ramp_frames = frames(0.02, self.sr);
        self.fade_len = frames(0.01, self.sr);
        self.bank = PolyphaseBank::new(true_peak_factor(self.sr).max(MIN_TP_FACTOR));
        let dlen = self.look + DETECT_DELAY + 1;
        self.delay = [vec![0.0; dlen], vec![0.0; dlen]];
        self.ceilings = vec![1.0; self.look];
        self.sample_path = GainPath::new(self.look + 1);
        self.true_path = GainPath::new(self.look + 1);
        self.reset();
    }

    fn reset(&mut self) {
        self.land();
        self.interp.iter_mut().for_each(Interpolator::reset);
        for d in &mut self.delay {
            d.iter_mut().for_each(|v| *v = 0.0);
        }
        self.wpos = 0;
        let c = self.ceiling.value();
        self.ceilings.iter_mut().for_each(|v| *v = c);
        self.sample_path.clear();
        self.true_path.clear();
        self.t = 0;
        self.gr_db = 0.0;
    }

    fn set_param(&mut self, index: usize, plain: f64) {
        let Some(spec) = PARAMS.get(index) else {
            return;
        };
        let v = sanitize_param(spec, plain);
        if let Some(slot) = self.values.get_mut(index) {
            *slot = v;
        }
        match index {
            INPUT_GAIN => self.input_gain.set_target(db_to_gain(v), self.ramp_frames),
            CEILING => self.ceiling.set_target(db_to_gain(v), self.ramp_frames),
            RELEASE => self.rel = release_coef(v, self.sr),
            // From wherever the mix is: a same-frame switch back leaves it
            // where it was, one during the fade turns it round.
            TRUE_PEAK => self.tp_mix.set_target(self.tp_target(), self.fade_len),
            _ => {}
        }
    }

    fn process(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        _key: Option<(&[f32], &[f32])>,
        _transport: &Transport,
    ) {
        let dlen = self.delay[0].len().max(1);
        let tp_lag = DETECT_DELAY.saturating_sub(self.bank.delay()) % dlen;
        let mut deepest: Option<f64> = None;
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            let g_in = f64::from(self.input_gain.next());
            let c = self.ceiling.next();
            let mix = self.tp_mix.next();
            let det_pos = (self.wpos + dlen - DETECT_DELAY % dlen) % dlen;
            let tp_pos = (self.wpos + dlen - tp_lag) % dlen;
            let out_pos = (self.wpos + 1) % dlen;
            let mut sample_peak = 0.0f32;
            let mut true_peak = 0.0f32;
            for (side, s) in [&mut *l, &mut *r].into_iter().enumerate() {
                let x =
                    (f64::from(sanitize_sample(*s)) * g_in).clamp(-MAX_SAMPLE, MAX_SAMPLE) as f32;
                let (Some(line), Some(ip)) = (self.delay.get_mut(side), self.interp.get_mut(side))
                else {
                    continue;
                };
                if let Some(slot) = line.get_mut(self.wpos) {
                    *slot = x;
                }
                let aligned = line.get(det_pos).copied().unwrap_or(0.0).abs();
                let tp = ip.push_peak(&self.bank, line.get(tp_pos).copied().unwrap_or(0.0));
                sample_peak = sample_peak.max(aligned);
                true_peak = true_peak.max(aligned).max(tp);
            }
            let request = |peak: f32| {
                if peak > c {
                    f64::from(c) / f64::from(peak)
                } else {
                    1.0
                }
            };
            let g_sp = self
                .sample_path
                .next(self.t, request(sample_peak), self.rel);
            let g_tp = self.true_path.next(self.t, request(true_peak), self.rel);
            let g = if mix == 0.0 {
                g_sp
            } else if mix == 1.0 {
                g_tp
            } else {
                g_sp + (g_tp - g_sp) * f64::from(mix)
            };
            // The ceiling the outgoing sample was detected against.
            let ci = (self.t % self.ceilings.len().max(1) as u64) as usize;
            let c_out = match self.ceilings.get_mut(ci) {
                Some(slot) => std::mem::replace(slot, c),
                None => c,
            };
            for (side, s) in [&mut *l, &mut *r].into_iter().enumerate() {
                let x = self
                    .delay
                    .get(side)
                    .and_then(|line| line.get(out_pos))
                    .copied()
                    .unwrap_or(0.0);
                let y = if g == 1.0 {
                    x
                } else {
                    (f64::from(x) * g) as f32
                };
                *s = y.clamp(-c_out, c_out);
            }
            self.wpos = (self.wpos + 1) % dlen;
            self.t += 1;
            deepest = Some(deepest.map_or(g, |d: f64| d.min(g)));
        }
        if let Some(g) = deepest {
            self.gr_db = (20.0 * g.log10()).clamp(-40.0, 0.0) as f32;
        }
    }

    fn latency(&self) -> u32 {
        (self.look + DETECT_DELAY) as u32
    }

    fn gain_reduction_db(&self) -> f32 {
        self.gr_db
    }
}
