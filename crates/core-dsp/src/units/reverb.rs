// Ported from MIT-licensed code; see scripts/licence-texts/dsp-port-a/SOURCE.
//! `reverb`: an algorithmic reverb with three models, Room, Hall and Plate
//! (plug-in suite spec §11.2). Each side runs a pre-delay and four allpass
//! diffusers into an 8-line feedback delay network: Hadamard mixing,
//! per-line gains for the decay time (RT60), a one-pole high-frequency
//! damping filter in the loop, and slow modulation of the line lengths.
//! The wet signal then passes a low cut and a mid/side width stage, and is
//! mixed with the dry: `dry·(1−m) + wet·m`.
//!
//! Smoothing (spec §10): Mix, Width and Diffusion glide linearly over
//! 20 ms; Decay, HF Damping and Low Cut glide over 20 ms evenly in their
//! logarithm; Pre-Delay and Size are delay times and glide over 100 ms.
//! The feedback gains, the damping coefficient and the low cut are
//! redesigned every 16 frames of a sample counter that runs since `reset`,
//! so any split of the same input and events gives the same output.
//!
//! A Model change fades the wet output and the reverb's input out over
//! 10 ms. On the silent frame it switches the tuning (line and diffuser
//! lengths, modulation) and clears the diffusers, lines and filters, since
//! a tail read at new lengths would carry a jump around the loop and click
//! later at full level; then both fade back in over 10 ms. The fade
//! follows the model last asked for: a second change on the same frame
//! only retargets it, and a change back to the model that is playing turns
//! the fade around where it stands, keeping the tail.
//!
//! Tail: every recursive state (diffusers, lines, damping, low cut) is
//! flushed to 0 below 1e-15 each sample, so silence in gives exact 0.0 out
//! about five decay times after the input stops: no denormals, no limit
//! cycle. At Mix 0 the output is the input bit for bit.

use std::f64::consts::{FRAC_1_SQRT_2, TAU};

use crate::dsp::{Biquad, Coeffs, DelayLine, FilterKind, LogRamp, Ramp, flush, sanitize_sample};
use crate::sanitize_param;
use crate::{Category, Effect, ParamSpec, Preset, Taper, Transport, Unit, UnitDescriptor};

const LINES: usize = 8;
const DIFFUSERS: usize = 4;
const MODELS: usize = 3;
const MAX_PREDELAY_MS: f64 = 250.0;
/// The line-length factor at Size 0 and Size 100.
const SIZE_MIN: f64 = 0.35;
const SIZE_MAX: f64 = 1.6;
/// The right side's diffusers are this much longer than the left's.
const RIGHT_SPREAD: f64 = 1.071;
/// The allpass gain at Diffusion 100.
const DIFFUSION_MAX: f64 = 0.7;
/// The highest feedback gain of a line.
const MAX_LINE_GAIN: f64 = 0.9999;

/// Frames between coefficient updates while a parameter glides.
const UPDATE_EVERY: u64 = 16;

/// The descriptor's `max_gain_db`. The loop's gain is at most the largest
/// line gain g (Hadamard mixing is orthonormal; damping and linear reads
/// never boost), so a steady sine gains at most 0.8·√2 / (1 − g): both
/// inputs feed eight lines at 0.5, and each output sums four lines at 0.4.
/// g is largest for Plate's shortest line at Size 0 and Decay 20 s
/// (0.998 34), giving 56.7 dB; rounded up.
const MAX_GAIN_DB: f32 = 60.0;

/// One model's tuning.
struct Tuning {
    delays_ms: [f64; LINES],
    diffusers_ms: [f64; DIFFUSERS],
    mod_ms: f64,
    mod_hz: f64,
}

/// Room: the reference tuning.
static ROOM_TUNING: Tuning = Tuning {
    delays_ms: [23.13, 27.71, 31.87, 36.29, 41.33, 45.67, 51.09, 56.93],
    diffusers_ms: [4.71, 3.59, 12.73, 9.31],
    mod_ms: 0.25,
    mod_hz: 0.7,
};

/// Hall: new tuning (spec §11.2).
static HALL_TUNING: Tuning = Tuning {
    delays_ms: [43.73, 51.37, 59.71, 67.29, 75.83, 83.11, 91.67, 101.39],
    diffusers_ms: [7.13, 5.29, 17.41, 13.07],
    mod_ms: 0.5,
    mod_hz: 0.4,
};

/// Plate: the reference tuning.
static PLATE_TUNING: Tuning = Tuning {
    delays_ms: [13.71, 17.93, 21.07, 24.73, 28.31, 32.89, 36.13, 40.31],
    diffusers_ms: [3.13, 4.27, 7.93, 11.29],
    mod_ms: 0.4,
    mod_hz: 1.1,
};

/// The models in the order of the Model parameter's choices.
static TUNINGS: [&Tuning; MODELS] = [&ROOM_TUNING, &HALL_TUNING, &PLATE_TUNING];

const MODEL_NAMES: &[&str] = &["Room", "Hall", "Plate"];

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
        module: "Reverb",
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

const fn percent(id: u32, name: &'static str, default: f64) -> ParamSpec {
    param(
        id,
        name,
        (0.0, 100.0, default),
        Taper::Linear,
        Unit::Percent,
    )
}

static PARAMS: [ParamSpec; 9] = [
    ParamSpec {
        id: 1,
        name: "Model",
        module: "Reverb",
        min: 0.0,
        max: 2.0,
        default: 0.0,
        taper: Taper::Linear,
        unit: Unit::None,
        choices: MODEL_NAMES,
        automatable: false,
        read_only: false,
        affects_latency: false,
    },
    percent(2, "Mix", 30.0),
    param(
        3,
        "Pre-Delay",
        (0.0, MAX_PREDELAY_MS, 10.0),
        Taper::Linear,
        Unit::Ms,
    ),
    param(4, "Decay", (0.1, 20.0, 1.5), Taper::Log, Unit::Seconds),
    percent(5, "Size", 50.0),
    param(
        6,
        "HF Damping",
        (1000.0, 20_000.0, 6000.0),
        Taper::Log,
        Unit::Hz,
    ),
    percent(7, "Diffusion", 70.0),
    percent(8, "Width", 100.0),
    param(9, "Low Cut", (20.0, 1000.0, 20.0), Taper::Log, Unit::Hz),
];

// Parameter indices (position in PARAMS, id − 1).
const MODEL: usize = 0;
const MIX: usize = 1;
const PRE_DELAY: usize = 2;
const DECAY: usize = 3;
const SIZE: usize = 4;
const DAMPING: usize = 5;
const DIFFUSION: usize = 6;
const WIDTH: usize = 7;
const LOW_CUT: usize = 8;

const ROOM: f64 = 0.0;
const HALL: f64 = 1.0;
const PLATE: f64 = 2.0;

static PRESETS: [Preset; 7] = [
    Preset {
        name: "Small Room",
        values: &[(1, ROOM), (4, 0.6), (5, 30.0)],
    },
    Preset {
        name: "Big Room",
        values: &[(1, ROOM), (4, 1.4), (5, 80.0)],
    },
    Preset {
        name: "Hall",
        values: &[(1, HALL), (4, 2.2)],
    },
    Preset {
        name: "Long Hall",
        values: &[(1, HALL), (3, 30.0), (4, 4.5)],
    },
    Preset {
        name: "Bright Plate",
        values: &[(1, PLATE), (4, 1.8), (6, 12_000.0)],
    },
    Preset {
        name: "Dark Plate",
        values: &[(1, PLATE), (4, 2.5), (6, 3500.0)],
    },
    Preset {
        name: "Short Ambience",
        values: &[(1, ROOM), (2, 20.0), (4, 0.3), (7, 90.0)],
    },
];

/// The unit's description.
pub(crate) static DESCRIPTOR: UnitDescriptor = UnitDescriptor {
    id: "reverb",
    name: "Reverb",
    category: Category::Reverb,
    params: &PARAMS,
    presets: &PRESETS,
    key_input: false,
    state_version: 1,
    // The steady-state bound of the delay network at its longest decay;
    // `max_gain_bounds_the_measured_response` checks it.
    max_gain_db: MAX_GAIN_DB,
};

/// The rate made usable: finite and at least 1 kHz, else 48 kHz.
fn sane_sr(sample_rate: f64) -> f64 {
    if sample_rate.is_finite() && sample_rate >= 1000.0 {
        sample_rate
    } else {
        48_000.0
    }
}

/// `secs` seconds in whole frames at `sr`, at least 1.
fn frames(secs: f64, sr: f64) -> u32 {
    (secs * sr).round().clamp(1.0, f64::from(u32::MAX)) as u32
}

/// The line-length factor of a Size in percent.
fn size_factor(percent: f64) -> f64 {
    SIZE_MIN + (SIZE_MAX - SIZE_MIN) * percent / 100.0
}

/// The seconds the tail takes to fall 60 dB at `freq` Hz: every pass of a
/// line costs its feedback gain and the damping filter's loss there; the
/// lines share their energy (Hadamard mixing), so the losses are averaged
/// over the lines' lengths.
pub(crate) fn decay_at(
    model: f64,
    decay: f64,
    size: f64,
    damping_hz: f64,
    freq: f64,
    sample_rate: f64,
) -> f64 {
    let rt60 = decay.max(0.05);
    let a = (-TAU * damping_hz / sample_rate).exp();
    // |(1 − a) / (1 − a·z⁻¹)| at `freq`, in dB (≤ 0).
    let w = TAU * freq / sample_rate;
    let loss = 10.0 * ((1.0 - a).powi(2) / (1.0 - 2.0 * a * w.cos() + a * a)).log10();
    let (mut lost, mut secs) = (0.0, 0.0);
    for ms in tuning(model.round().max(0.0) as usize).delays_ms {
        let s = ms * size_factor(size) * 0.001;
        lost += 60.0 * s / rt60 - loss;
        secs += s;
    }
    60.0 * secs / lost.max(1e-9)
}

/// The tuning of model `m` (a bad index reads as Room).
fn tuning(m: usize) -> &'static Tuning {
    TUNINGS.get(m).copied().unwrap_or(&ROOM_TUNING)
}

/// The normalised 8-point Walsh–Hadamard transform (an orthonormal mix).
#[inline]
fn hadamard8(v: [f64; LINES]) -> [f64; LINES] {
    let [a0, a1, a2, a3, a4, a5, a6, a7] = v;
    let (b0, b1, b2, b3) = (a0 + a1, a0 - a1, a2 + a3, a2 - a3);
    let (b4, b5, b6, b7) = (a4 + a5, a4 - a5, a6 + a7, a6 - a7);
    let (c0, c1, c2, c3) = (b0 + b2, b1 + b3, b0 - b2, b1 - b3);
    let (c4, c5, c6, c7) = (b4 + b6, b5 + b7, b4 - b6, b5 - b7);
    let s = 1.0 / (LINES as f64).sqrt();
    [
        (c0 + c4) * s,
        (c1 + c5) * s,
        (c2 + c6) * s,
        (c3 + c7) * s,
        (c0 - c4) * s,
        (c1 - c5) * s,
        (c2 - c6) * s,
        (c3 - c7) * s,
    ]
}

/// A Schroeder allpass whose length can change (with the model).
#[derive(Default)]
struct Allpass {
    line: DelayLine,
    /// The delay in frames, at least 1.
    len: usize,
}

impl Allpass {
    #[inline]
    fn process(&mut self, x: f64, g: f64) -> f64 {
        let d = f64::from(
            self.line
                .read_frac_linear(self.len.saturating_sub(1) as f64),
        );
        let v = flush(x + g * d);
        self.line.write(v as f32);
        d - g * v
    }
}

/// The `reverb` effect.
pub(crate) struct Reverb {
    values: [f64; 9],
    sr: f64,
    /// Frames in a 20 ms glide (gains, filters).
    ramp_frames: u32,
    /// Frames in a 100 ms glide (delay times).
    glide_frames: u32,
    /// Frames in each half of a model switch (10 ms).
    fade_len: u32,
    /// Frames since `reset`; coefficient updates fall on its multiples of
    /// [`UPDATE_EVERY`].
    clock: u64,
    /// The model whose tuning is running.
    playing: usize,
    /// The model last asked for.
    wanted: usize,
    /// The wet level of the model switch, in frames of `fade_len`.
    fade_pos: u32,
    /// Diffuser lengths in frames, `[model][side][diffuser]`.
    diff_len: [[[usize; DIFFUSERS]; 2]; MODELS],
    pre: [DelayLine; 2],
    diff: [[Allpass; DIFFUSERS]; 2],
    lines: [DelayLine; LINES],
    /// The damping filter's state per line.
    lp: [f64; LINES],
    /// The feedback gain per line.
    gains: [f64; LINES],
    /// The damping filter's pole.
    damp: f64,
    low_cut: [Biquad; 2],
    /// The modulation's phase, 0..1.
    lfo: f64,
    mix: Ramp,
    width: Ramp,
    /// Diffusion in percent.
    diffusion: Ramp,
    /// Pre-delay in ms.
    pre_ms: Ramp,
    /// The line-length factor.
    size: Ramp,
    decay: LogRamp,
    damping: LogRamp,
    low_cut_hz: LogRamp,
    /// A glide moved the line gains, the damping or the low cut since
    /// their last design.
    gains_pending: bool,
    damp_pending: bool,
    low_cut_pending: bool,
}

impl Reverb {
    pub(crate) fn new() -> Self {
        let mut values = [0.0; 9];
        for (v, p) in values.iter_mut().zip(PARAMS.iter()) {
            *v = p.default;
        }
        let at = |i: usize| values.get(i).copied().unwrap_or(0.0);
        let mut r = Self {
            values,
            sr: 48_000.0,
            ramp_frames: 960,
            glide_frames: 4800,
            fade_len: 480,
            clock: 0,
            playing: 0,
            wanted: 0,
            fade_pos: 480,
            diff_len: [[[1; DIFFUSERS]; 2]; MODELS],
            pre: Default::default(),
            diff: Default::default(),
            lines: Default::default(),
            lp: [0.0; LINES],
            gains: [0.0; LINES],
            damp: 0.0,
            low_cut: [Biquad::default(); 2],
            lfo: 0.0,
            mix: Ramp::new((at(MIX) / 100.0) as f32),
            width: Ramp::new((at(WIDTH) / 100.0) as f32),
            diffusion: Ramp::new(at(DIFFUSION) as f32),
            pre_ms: Ramp::new(at(PRE_DELAY) as f32),
            size: Ramp::new(size_factor(at(SIZE)) as f32),
            decay: LogRamp::new(at(DECAY)),
            damping: LogRamp::new(at(DAMPING)),
            low_cut_hz: LogRamp::new(at(LOW_CUT)),
            gains_pending: false,
            damp_pending: false,
            low_cut_pending: false,
        };
        r.design_all();
        r
    }

    /// Each line's feedback gain for the decay time at the current size,
    /// in the playing model's tuning.
    fn design_gains(&mut self) {
        let rt60 = self.decay.value().max(0.05);
        let size = f64::from(self.size.value());
        for (g, ms) in self.gains.iter_mut().zip(tuning(self.playing).delays_ms) {
            let secs = ms * size * 0.001;
            *g = 10f64.powf(-3.0 * secs / rt60).min(MAX_LINE_GAIN);
        }
        self.gains_pending = false;
    }

    fn design_damp(&mut self) {
        self.damp = (-TAU * self.damping.value() / self.sr).exp();
        self.damp_pending = false;
    }

    fn design_low_cut(&mut self) {
        let c = Coeffs::design(
            FilterKind::HighPass,
            self.low_cut_hz.value(),
            FRAC_1_SQRT_2,
            0.0,
            self.sr,
        );
        for b in &mut self.low_cut {
            b.coeffs = c;
        }
        self.low_cut_pending = false;
    }

    fn design_all(&mut self) {
        self.design_gains();
        self.design_damp();
        self.design_low_cut();
    }

    /// Sets the diffusers to the playing model's lengths.
    fn tune_diffusers(&mut self) {
        let Some(lens) = self.diff_len.get(self.playing) else {
            return;
        };
        for (aps, side) in self.diff.iter_mut().zip(lens) {
            for (ap, &len) in aps.iter_mut().zip(side) {
                ap.len = len;
            }
        }
    }

    /// Clears every state after the pre-delay: diffusers, lines, damping
    /// and low cut. Real-time (no allocation).
    fn clear_tank(&mut self) {
        for aps in &mut self.diff {
            aps.iter_mut().for_each(|ap| ap.line.clear());
        }
        self.lines.iter_mut().for_each(DelayLine::clear);
        self.lp = [0.0; LINES];
        self.low_cut.iter_mut().for_each(Biquad::reset);
    }

    /// Advances the model switch one frame and returns the level of the
    /// reverb's input and of its wet output.
    #[inline]
    fn fade_step(&mut self) -> f64 {
        if self.wanted != self.playing {
            self.fade_pos = self.fade_pos.saturating_sub(1);
            if self.fade_pos == 0 {
                // Silent: switch the tuning and start the new one clear.
                self.playing = self.wanted;
                self.tune_diffusers();
                self.design_gains();
                self.clear_tank();
            }
        } else if self.fade_pos < self.fade_len {
            self.fade_pos += 1;
        }
        f64::from(self.fade_pos) / f64::from(self.fade_len.max(1))
    }

    /// Advances the glides one frame, and redesigns on update frames.
    #[inline]
    fn tick(&mut self) {
        if !self.decay.is_settled() {
            self.decay.next();
            self.gains_pending = true;
        }
        if !self.size.is_settled() {
            self.size.next();
            self.gains_pending = true;
        }
        if !self.damping.is_settled() {
            self.damping.next();
            self.damp_pending = true;
        }
        if !self.low_cut_hz.is_settled() {
            self.low_cut_hz.next();
            self.low_cut_pending = true;
        }
        if self.clock % UPDATE_EVERY == 0 {
            if self.gains_pending {
                self.design_gains();
            }
            if self.damp_pending {
                self.design_damp();
            }
            if self.low_cut_pending {
                self.design_low_cut();
            }
        }
        self.clock = self.clock.wrapping_add(1);
    }

    /// One frame of the wet signal for the dry pair `(xl, xr)`, with the
    /// reverb's input at `level`.
    #[inline]
    fn wet(&mut self, xl: f32, xr: f32, level: f64) -> (f64, f64) {
        let sr = self.sr;
        let pre = f64::from(self.pre_ms.next()) * sr * 0.001;
        let g_diff = DIFFUSION_MAX * f64::from(self.diffusion.next()) / 100.0;
        let mut ins = [0.0f64; 2];
        for (((inp, x), pre_line), aps) in ins
            .iter_mut()
            .zip([xl, xr])
            .zip(&mut self.pre)
            .zip(&mut self.diff)
        {
            pre_line.write(x);
            let mut v = f64::from(pre_line.read_frac_linear(pre)) * level;
            for ap in aps.iter_mut() {
                v = ap.process(v, g_diff);
            }
            *inp = v;
        }
        let t = tuning(self.playing);
        self.lfo += t.mod_hz / sr;
        if self.lfo >= 1.0 {
            self.lfo -= 1.0;
        }
        let (s, c) = (self.lfo * TAU).sin_cos();
        let mods = [0.0, s, 0.0, c, 0.0, -s, 0.0, -c];
        let depth = t.mod_ms * sr * 0.001;
        let size = f64::from(self.size.value()) * sr * 0.001;
        let mut out = [0.0f64; LINES];
        let mut fb = [0.0f64; LINES];
        for (((((o, f), line), lp), (&ms, m)), &g) in out
            .iter_mut()
            .zip(fb.iter_mut())
            .zip(&self.lines)
            .zip(self.lp.iter_mut())
            .zip(t.delays_ms.iter().zip(mods))
            .zip(&self.gains)
        {
            let raw = f64::from(line.read_frac_linear(ms * size + depth * (1.0 + m)));
            *lp = flush(raw + (*lp - raw) * self.damp);
            *o = raw;
            *f = *lp * g;
        }
        let [inl, inr] = ins;
        for (i, (line, f)) in self.lines.iter_mut().zip(hadamard8(fb)).enumerate() {
            let inj = if i % 2 == 0 { inl } else { inr };
            line.write(flush(f + inj * 0.5) as f32);
        }
        let [o0, o1, o2, o3, o4, o5, o6, o7] = out;
        let [lc_l, lc_r] = &mut self.low_cut;
        let wl = lc_l.process_sample(0.4 * (o0 - o2 + o4 - o6));
        let wr = lc_r.process_sample(0.4 * (o1 - o3 + o5 - o7));
        let w = f64::from(self.width.next());
        let mid = 0.5 * (wl + wr);
        let side = 0.5 * (wl - wr) * w;
        (mid + side, mid - side)
    }
}

impl Effect for Reverb {
    fn descriptor(&self) -> &'static UnitDescriptor {
        &DESCRIPTOR
    }

    fn prepare(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr = sane_sr(sample_rate);
        self.sr = sr;
        self.ramp_frames = frames(0.02, sr);
        self.glide_frames = frames(0.1, sr);
        self.fade_len = frames(0.01, sr);
        self.fade_pos = self.fade_len;
        let ms = |ms: f64| ms * sr * 0.001;
        let pre_max = ms(MAX_PREDELAY_MS).ceil() as usize + 4;
        self.pre = [DelayLine::new(pre_max), DelayLine::new(pre_max)];
        for (m, t) in TUNINGS.iter().enumerate() {
            if let Some(lens) = self.diff_len.get_mut(m) {
                for (side, row) in lens.iter_mut().enumerate() {
                    let spread = if side == 0 { 1.0 } else { RIGHT_SPREAD };
                    for (len, d) in row.iter_mut().zip(t.diffusers_ms) {
                        *len = (ms(d * spread) as usize).max(1);
                    }
                }
            }
        }
        let longest_diffuser = self.diff_len.iter().flatten().flatten().copied().max();
        let diff_max = longest_diffuser.unwrap_or(1) + 4;
        for aps in &mut self.diff {
            for ap in aps.iter_mut() {
                ap.line = DelayLine::new(diff_max);
            }
        }
        for (i, line) in self.lines.iter_mut().enumerate() {
            let longest = TUNINGS
                .iter()
                .map(|t| ms(t.delays_ms.get(i).copied().unwrap_or(0.0) * SIZE_MAX + 2.0 * t.mod_ms))
                .fold(0.0, f64::max);
            *line = DelayLine::new(longest.ceil() as usize + 4);
        }
        self.tune_diffusers();
        self.design_all();
    }

    fn reset(&mut self) {
        self.clock = 0;
        self.lfo = 0.0;
        self.playing = self.wanted;
        self.fade_pos = self.fade_len;
        self.pre.iter_mut().for_each(DelayLine::clear);
        self.clear_tank();
        for r in [
            &mut self.mix,
            &mut self.width,
            &mut self.diffusion,
            &mut self.pre_ms,
            &mut self.size,
        ] {
            r.settle();
        }
        self.decay.settle();
        self.damping.settle();
        self.low_cut_hz.settle();
        self.tune_diffusers();
        self.design_all();
    }

    fn set_param(&mut self, index: usize, plain: f64) {
        let (Some(spec), Some(slot)) = (PARAMS.get(index), self.values.get_mut(index)) else {
            return;
        };
        let v = sanitize_param(spec, plain);
        *slot = v;
        let (fast, slow) = (self.ramp_frames, self.glide_frames);
        match index {
            MODEL => self.wanted = (v as usize).min(MODELS - 1),
            MIX => self.mix.set_target((v / 100.0) as f32, fast),
            PRE_DELAY => self.pre_ms.set_target(v as f32, slow),
            DECAY => self.decay.set_target(v, fast),
            SIZE => self.size.set_target(size_factor(v) as f32, slow),
            DAMPING => self.damping.set_target(v, fast),
            DIFFUSION => self.diffusion.set_target(v as f32, fast),
            WIDTH => self.width.set_target((v / 100.0) as f32, fast),
            LOW_CUT => self.low_cut_hz.set_target(v, fast),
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
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            let (xl, xr) = (sanitize_sample(*l), sanitize_sample(*r));
            self.tick();
            let level = self.fade_step();
            let (wl, wr) = self.wet(xl, xr, level);
            let m = f64::from(self.mix.next());
            for (s, x, w) in [(l, xl, wl), (r, xr, wr)] {
                *s = if m == 0.0 {
                    // The dry path alone: a bit-exact null.
                    x
                } else if m == 1.0 {
                    sanitize_sample((w * level) as f32)
                } else {
                    sanitize_sample((f64::from(x) * (1.0 - m) + w * level * m) as f32)
                };
            }
        }
    }

    fn latency(&self) -> u32 {
        0
    }
}
