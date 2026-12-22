// Ported from MIT-licensed code; see scripts/licence-texts/dsp-port-a/SOURCE.
//! `channel-eq`: the 7-band Channel EQ (plug-in suite spec §11.1). A
//! high-pass, a low shelf, three peaks, a high shelf and a low-pass, in
//! that order, then the input and output gains as one ramped gain. Every
//! stage is an `f64` biquad (TDF-II); the passes use Butterworth sections
//! for 6, 12, 18 and 24 dB/oct.
//!
//! Smoothing (spec §10): the gains glide linearly over 20 ms; a band's
//! gain and Q glide linearly at the same rate and every frequency glides
//! over 20 ms evenly in octaves; coefficients are redesigned every 16
//! frames of a sample counter that runs since `reset`, so any split of the
//! same input and events gives the same output. Switching a pass on or off
//! or changing its slope applies at its event's frame and crossfades the
//! old and new filter outputs over 10 ms, so it does not click.
//!
//! Skipped stages: a band whose current and target gains are both exactly
//! 0 dB, a pass that is off, and the gain when it rests at exactly 0 dB.
//! So the defaults are a bit-exact null.

use std::f64::consts::FRAC_1_SQRT_2;

use crate::dsp::{Biquad, Coeffs, FilterKind, LogRamp, Ramp, butterworth_qs, sanitize_sample};
use crate::sanitize_param;
use crate::{Category, Effect, ParamSpec, Preset, Taper, Transport, Unit, UnitDescriptor};

const SLOPES: &[&str] = &["6 dB/oct", "12 dB/oct", "18 dB/oct", "24 dB/oct"];
const OFF_ON: &[&str] = &["Off", "On"];

/// Frames between coefficient updates while a filter parameter glides.
const UPDATE_EVERY: u64 = 16;

/// The descriptor's `max_gain_db`: 48 dB of Input and Output, five stacked
/// +24 dB bands, and the overshoot of the two shelves at Q 2 (179.75 dB
/// stacked, measured at 44.1 kHz), rounded up with headroom.
const MAX_GAIN_DB: f32 = 184.0;

const fn param(
    id: u32,
    name: &'static str,
    module: &'static str,
    range: (f64, f64, f64),
    taper: Taper,
    unit: Unit,
) -> ParamSpec {
    ParamSpec {
        id,
        name,
        module,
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

const fn choice(
    id: u32,
    name: &'static str,
    module: &'static str,
    choices: &'static [&'static str],
    default: f64,
) -> ParamSpec {
    ParamSpec {
        id,
        name,
        module,
        min: 0.0,
        max: (choices.len() - 1) as f64,
        default,
        taper: Taper::Linear,
        unit: Unit::None,
        choices,
        automatable: true,
        read_only: false,
        affects_latency: false,
    }
}

const fn db(id: u32, name: &'static str, module: &'static str) -> ParamSpec {
    param(
        id,
        name,
        module,
        (-24.0, 24.0, 0.0),
        Taper::Linear,
        Unit::Db,
    )
}

const fn hz(id: u32, name: &'static str, module: &'static str, r: (f64, f64, f64)) -> ParamSpec {
    param(id, name, module, r, Taper::Log, Unit::Hz)
}

const fn q(id: u32, name: &'static str, module: &'static str, r: (f64, f64, f64)) -> ParamSpec {
    param(id, name, module, r, Taper::Log, Unit::None)
}

const SHELF_Q: (f64, f64, f64) = (0.3, 2.0, 0.707);
const PEAK_Q: (f64, f64, f64) = (0.1, 10.0, 1.0);

static PARAMS: [ParamSpec; 23] = [
    db(1, "Input", "Input"),
    choice(2, "HPF", "High-Pass", OFF_ON, 0.0),
    hz(3, "HPF Freq", "High-Pass", (10.0, 2000.0, 80.0)),
    choice(4, "HPF Slope", "High-Pass", SLOPES, 1.0),
    hz(5, "LF Freq", "Low Shelf", (20.0, 1000.0, 100.0)),
    db(6, "LF Gain", "Low Shelf"),
    q(7, "LF Q", "Low Shelf", SHELF_Q),
    hz(8, "LMF Freq", "Low Mid", (20.0, 2000.0, 250.0)),
    db(9, "LMF Gain", "Low Mid"),
    q(10, "LMF Q", "Low Mid", PEAK_Q),
    hz(11, "MF Freq", "Mid", (100.0, 8000.0, 1000.0)),
    db(12, "MF Gain", "Mid"),
    q(13, "MF Q", "Mid", PEAK_Q),
    hz(14, "HMF Freq", "High Mid", (500.0, 20_000.0, 4000.0)),
    db(15, "HMF Gain", "High Mid"),
    q(16, "HMF Q", "High Mid", PEAK_Q),
    hz(17, "HF Freq", "High Shelf", (1000.0, 20_000.0, 8000.0)),
    db(18, "HF Gain", "High Shelf"),
    q(19, "HF Q", "High Shelf", SHELF_Q),
    choice(20, "LPF", "Low-Pass", OFF_ON, 0.0),
    hz(21, "LPF Freq", "Low-Pass", (1000.0, 20_000.0, 18_000.0)),
    choice(22, "LPF Slope", "Low-Pass", SLOPES, 1.0),
    db(23, "Output", "Output"),
];

// Parameter indices (position in PARAMS, id − 1).
const INPUT: usize = 0;
const HPF_ON: usize = 1;
const HPF_FREQ: usize = 2;
const HPF_SLOPE: usize = 3;
/// The first index of the five bands; each is (freq, gain, Q).
const BANDS_FROM: usize = 4;
const LPF_ON: usize = 19;
const LPF_FREQ: usize = 20;
const LPF_SLOPE: usize = 21;
const OUTPUT: usize = 22;

static PRESETS: [Preset; 7] = [
    Preset {
        name: "Flat",
        values: &[],
    },
    Preset {
        name: "Low Cut",
        values: &[(2, 1.0), (3, 80.0), (4, 1.0)],
    },
    Preset {
        name: "Vocal Presence",
        values: &[
            (2, 1.0),
            (3, 100.0),
            (14, 3000.0),
            (15, 3.0),
            (16, 1.0),
            (17, 10_000.0),
            (18, 2.0),
        ],
    },
    Preset {
        name: "Kick Punch",
        values: &[
            (5, 60.0),
            (6, 4.0),
            (8, 350.0),
            (9, -4.0),
            (10, 1.5),
            (14, 4000.0),
            (15, 3.0),
        ],
    },
    Preset {
        name: "Bass Clarity",
        values: &[
            (2, 1.0),
            (3, 30.0),
            (8, 250.0),
            (9, -3.0),
            (11, 800.0),
            (12, 2.0),
        ],
    },
    Preset {
        name: "Bright Air",
        values: &[(17, 12_000.0), (18, 4.0)],
    },
    Preset {
        name: "Telephone",
        values: &[
            (2, 1.0),
            (3, 400.0),
            (4, 3.0),
            (20, 1.0),
            (21, 3000.0),
            (22, 3.0),
            (11, 1500.0),
            (12, 4.0),
        ],
    },
];

/// A pass's sections at `freq` and slope index `slope` (6 to 24 dB/oct), and
/// how many of them run.
fn pass_sections(high: bool, freq: f64, slope: usize, sr: f64) -> ([Coeffs; 2], usize) {
    let (k1, k2) = if high {
        (FilterKind::HighPass1, FilterKind::HighPass)
    } else {
        (FilterKind::LowPass1, FilterKind::LowPass)
    };
    let second = |q: f64| Coeffs::design(k2, freq, q, 0.0, sr);
    let first = || Coeffs::design(k1, freq, FRAC_1_SQRT_2, 0.0, sr);
    let qs = butterworth_qs(slope + 1);
    let q_at = |i: usize| qs.get(i).copied().unwrap_or(FRAC_1_SQRT_2);
    match slope {
        0 => ([first(), Coeffs::IDENTITY], 1),
        2 => ([first(), second(q_at(0))], 2),
        3 => ([second(q_at(0)), second(q_at(1))], 2),
        _ => ([second(q_at(0)), Coeffs::IDENTITY], 1),
    }
}

/// The kinds of the five bands.
const BAND_KINDS: [FilterKind; 5] = [
    FilterKind::LowShelf,
    FilterKind::Peak,
    FilterKind::Peak,
    FilterKind::Peak,
    FilterKind::HighShelf,
];

/// The bands, the passes' sections (identity when off) and Input plus
/// Output in dB, at the settings `value` gives by parameter ID.
pub(crate) fn response(value: &dyn Fn(u32) -> f64, sr: f64) -> ([Coeffs; 5], [Coeffs; 4], f64) {
    let mut first = BANDS_FROM as u32 + 1;
    let bands = BAND_KINDS.map(|kind| {
        let id = first;
        first += 3;
        Coeffs::design(kind, value(id), value(id + 2), value(id + 1), sr)
    });
    let pass = |high: bool, on: u32| {
        if value(on) < 0.5 {
            return [Coeffs::IDENTITY; 2];
        }
        pass_sections(high, value(on + 1), value(on + 2).round() as usize, sr).0
    };
    let ([a, b], [c, d]) = (pass(true, 2), pass(false, 20));
    (bands, [a, b, c, d], value(1) + value(23))
}

/// The unit's description.
pub(crate) static DESCRIPTOR: UnitDescriptor = UnitDescriptor {
    id: "channel-eq",
    name: "Channel EQ",
    category: Category::Eq,
    params: &PARAMS,
    presets: &PRESETS,
    key_input: false,
    state_version: 1,
    // Input and Output at +24 dB each (48), plus all five bands at +24 dB
    // stacked at one frequency (120), plus the overshoot of a shelf at its
    // highest Q. `max_gain_bounds_every_static_response` checks it.
    max_gain_db: MAX_GAIN_DB,
};

fn db_to_gain(db: f64) -> f32 {
    10f64.powf(db / 20.0) as f32
}

/// The rate made usable: finite and at least 1 kHz, else 48 kHz.
fn sane_sr(sample_rate: f64) -> f64 {
    if sample_rate.is_finite() && sample_rate >= 1000.0 {
        sample_rate
    } else {
        48_000.0
    }
}

/// One shelf or peak band: gliding frequency, gain and Q, and a biquad per
/// side.
struct Band {
    kind: FilterKind,
    freq: LogRamp,
    gain: Ramp,
    q: Ramp,
    filt: [Biquad; 2],
    /// A glide moved since the last design.
    pending: bool,
}

impl Band {
    fn new(kind: FilterKind, freq: f64, q: f64) -> Self {
        Self {
            kind,
            freq: LogRamp::new(freq),
            gain: Ramp::new(0.0),
            q: Ramp::new(q as f32),
            filt: [Biquad::default(); 2],
            pending: false,
        }
    }

    /// Whether the band is skipped: its gain is and stays exactly 0 dB.
    fn idle(&self) -> bool {
        self.gain.value() == 0.0 && self.gain.target() == 0.0
    }

    fn design(&mut self, sr: f64) {
        let c = Coeffs::design(
            self.kind,
            self.freq.value(),
            f64::from(self.q.value()),
            f64::from(self.gain.value()),
            sr,
        );
        for b in &mut self.filt {
            b.coeffs = c;
        }
        self.pending = false;
    }

    /// Advances the glides one frame.
    #[inline]
    fn tick(&mut self) {
        if !self.freq.is_settled() {
            self.freq.next();
            self.pending = true;
        }
        for r in [&mut self.gain, &mut self.q] {
            if !r.is_settled() {
                r.next();
                self.pending = true;
            }
        }
    }
}

/// One setting of a pass: on or off, and its sections per side.
#[derive(Clone, Copy)]
struct PassPath {
    on: bool,
    /// Sections in use (1 or 2).
    sections: usize,
    /// `[side][section]`.
    filt: [[Biquad; 2]; 2],
}

impl PassPath {
    #[inline]
    fn run(&mut self, side: usize, mut x: f64) -> f64 {
        if !self.on {
            return x;
        }
        if let Some(secs) = self.filt.get_mut(side) {
            for b in secs.iter_mut().take(self.sections) {
                x = b.process_sample(x);
            }
        }
        x
    }

    fn clear(&mut self) {
        self.filt.iter_mut().flatten().for_each(Biquad::reset);
    }
}

/// The high-pass or the low-pass. A switch (on/off or slope) keeps the old
/// path running and crossfades from it to the new one.
struct Pass {
    high: bool,
    /// 0..=3: 6, 12, 18 or 24 dB/oct.
    slope: usize,
    freq: LogRamp,
    /// The path in use (or fading in).
    cur: PassPath,
    /// The path fading out.
    old: PassPath,
    /// Frames of the crossfade still to run.
    fade_left: u32,
    /// Frames in a crossfade.
    fade_len: u32,
    /// The new path's share of this frame's output: 1 when not fading.
    mix: f64,
    pending: bool,
}

impl Pass {
    fn new(high: bool, freq: f64) -> Self {
        let path = PassPath {
            on: false,
            sections: 1,
            filt: [[Biquad::default(); 2]; 2],
        };
        Self {
            high,
            slope: 1,
            freq: LogRamp::new(freq),
            cur: path,
            old: path,
            fade_left: 0,
            fade_len: 480,
            mix: 1.0,
            pending: false,
        }
    }

    /// Designs the path in use at the current frequency and slope.
    fn design(&mut self, sr: f64) {
        let (cs, n) = pass_sections(self.high, self.freq.value(), self.slope, sr);
        for side in &mut self.cur.filt {
            for (b, c) in side.iter_mut().zip(cs) {
                b.coeffs = c;
            }
        }
        self.cur.sections = n;
        self.pending = false;
    }

    /// Switches on/off or the slope at this frame. The old path keeps its
    /// state and fades out; the new one starts clear and fades in. A second
    /// switch on the same frame (a preset load sets On, then Slope) keeps
    /// the path that was playing as the old one. A switch during a fade
    /// that has advanced starts a new fade from the path that was fading in.
    fn switch(&mut self, sr: f64, on: bool, slope: usize) {
        if on == self.cur.on && slope == self.slope {
            return;
        }
        if self.fade_left != self.fade_len {
            self.old = self.cur;
        }
        self.cur.on = on;
        self.slope = slope;
        self.cur.clear();
        self.design(sr);
        self.fade_left = self.fade_len;
    }

    /// Clears both paths and ends any fade.
    fn clear(&mut self) {
        self.cur.clear();
        self.old.clear();
        self.fade_left = 0;
        self.mix = 1.0;
    }

    /// Whether the pass does anything: on, or fading.
    #[inline]
    fn active(&self) -> bool {
        self.cur.on || self.mix < 1.0
    }

    /// Advances the glide and the crossfade one frame.
    #[inline]
    fn tick(&mut self) {
        if !self.freq.is_settled() {
            self.freq.next();
            self.pending = true;
        }
        if self.fade_left > 0 {
            self.fade_left -= 1;
            self.mix = 1.0 - f64::from(self.fade_left) / f64::from(self.fade_len.max(1));
        } else {
            self.mix = 1.0;
        }
    }

    #[inline]
    fn run(&mut self, side: usize, x: f64) -> f64 {
        let y = self.cur.run(side, x);
        if self.mix < 1.0 {
            let o = self.old.run(side, x);
            o + (y - o) * self.mix
        } else {
            y
        }
    }
}

/// The `channel-eq` effect.
pub(crate) struct ChannelEq {
    values: [f64; 23],
    sr: f64,
    /// Frames in a 20 ms glide at the current rate.
    ramp_frames: u32,
    /// Frames since `reset`; coefficient updates fall on its multiples of
    /// [`UPDATE_EVERY`].
    clock: u64,
    hpf: Pass,
    bands: [Band; 5],
    lpf: Pass,
    /// Input + Output, as a linear gain.
    gain: Ramp,
}

impl ChannelEq {
    pub(crate) fn new() -> Self {
        let mut values = [0.0; 23];
        for (v, p) in values.iter_mut().zip(PARAMS.iter()) {
            *v = p.default;
        }
        let band = |i: usize, kind| {
            let at = |k: usize| values.get(BANDS_FROM + 3 * i + k).copied().unwrap_or(1.0);
            Band::new(kind, at(0), at(2))
        };
        let bands = [
            band(0, FilterKind::LowShelf),
            band(1, FilterKind::Peak),
            band(2, FilterKind::Peak),
            band(3, FilterKind::Peak),
            band(4, FilterKind::HighShelf),
        ];
        let mut eq = Self {
            values,
            sr: 48_000.0,
            ramp_frames: 960,
            clock: 0,
            hpf: Pass::new(true, 80.0),
            bands,
            lpf: Pass::new(false, 18_000.0),
            gain: Ramp::new(1.0),
        };
        eq.design_all();
        eq
    }

    fn design_all(&mut self) {
        let sr = self.sr;
        self.hpf.design(sr);
        self.lpf.design(sr);
        self.bands.iter_mut().for_each(|b| b.design(sr));
    }

    fn total_gain(&self) -> f32 {
        let at = |i: usize| self.values.get(i).copied().unwrap_or(0.0);
        db_to_gain(at(INPUT) + at(OUTPUT))
    }

    /// Runs one sample of one side through every stage that is not skipped.
    #[inline]
    fn filter(&mut self, side: usize, x: f32) -> f64 {
        let mut y = f64::from(x);
        if self.hpf.active() {
            y = self.hpf.run(side, y);
        }
        for band in &mut self.bands {
            if !band.idle()
                && let Some(b) = band.filt.get_mut(side)
            {
                y = b.process_sample(y);
            }
        }
        if self.lpf.active() {
            y = self.lpf.run(side, y);
        }
        y
    }
}

impl Effect for ChannelEq {
    fn descriptor(&self) -> &'static UnitDescriptor {
        &DESCRIPTOR
    }

    fn prepare(&mut self, sample_rate: f64, _max_frames: usize) {
        self.sr = sane_sr(sample_rate);
        self.ramp_frames = (0.02 * self.sr).round().clamp(1.0, f64::from(u32::MAX)) as u32;
        let fade = (0.01 * self.sr).round().clamp(1.0, f64::from(u32::MAX)) as u32;
        self.hpf.fade_len = fade;
        self.lpf.fade_len = fade;
        self.design_all();
    }

    fn reset(&mut self) {
        self.clock = 0;
        self.gain.settle();
        self.hpf.freq.settle();
        self.lpf.freq.settle();
        self.hpf.clear();
        self.lpf.clear();
        for band in &mut self.bands {
            band.freq.settle();
            band.gain.settle();
            band.q.settle();
            band.filt.iter_mut().for_each(Biquad::reset);
        }
        self.design_all();
    }

    fn set_param(&mut self, index: usize, plain: f64) {
        let (Some(spec), Some(slot)) = (PARAMS.get(index), self.values.get_mut(index)) else {
            return;
        };
        let v = sanitize_param(spec, plain);
        *slot = v;
        let (sr, frames) = (self.sr, self.ramp_frames);
        let as_on = |v: f64| v >= 0.5;
        let as_slope = |v: f64| v.clamp(0.0, 3.0) as usize;
        match index {
            INPUT | OUTPUT => {
                let g = self.total_gain();
                self.gain.set_target(g, frames);
            }
            HPF_ON => self.hpf.switch(sr, as_on(v), self.hpf.slope),
            HPF_SLOPE => self.hpf.switch(sr, self.hpf.cur.on, as_slope(v)),
            HPF_FREQ => self.hpf.freq.set_target(v, frames),
            LPF_ON => self.lpf.switch(sr, as_on(v), self.lpf.slope),
            LPF_SLOPE => self.lpf.switch(sr, self.lpf.cur.on, as_slope(v)),
            LPF_FREQ => self.lpf.freq.set_target(v, frames),
            _ => {
                let Some(k) = index.checked_sub(BANDS_FROM) else {
                    return;
                };
                let Some(band) = self.bands.get_mut(k / 3) else {
                    return;
                };
                match k % 3 {
                    0 => band.freq.set_target(v, frames),
                    1 => {
                        if band.idle() && v != 0.0 {
                            // The band comes in: clear its state and design
                            // it at its current settings before it glides.
                            band.filt.iter_mut().for_each(Biquad::reset);
                            band.design(sr);
                        }
                        band.gain.set_target(v as f32, frames);
                    }
                    _ => band.q.set_target(v as f32, frames),
                }
            }
        }
    }

    fn process(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        _key: Option<(&[f32], &[f32])>,
        _transport: &Transport,
    ) {
        let sr = self.sr;
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            self.hpf.tick();
            self.lpf.tick();
            self.bands.iter_mut().for_each(Band::tick);
            if self.clock % UPDATE_EVERY == 0 {
                if self.hpf.pending {
                    self.hpf.design(sr);
                }
                if self.lpf.pending {
                    self.lpf.design(sr);
                }
                for band in &mut self.bands {
                    if band.pending {
                        band.design(sr);
                    }
                }
            }
            self.clock = self.clock.wrapping_add(1);
            let g = self.gain.next();
            let unity = g == 1.0 && self.gain.is_settled();
            for (side, s) in [(0, l), (1, r)] {
                let mut y = self.filter(side, sanitize_sample(*s));
                if !unity {
                    y *= f64::from(g);
                }
                *s = sanitize_sample(y as f32);
            }
        }
    }

    fn latency(&self) -> u32 {
        0
    }
}
