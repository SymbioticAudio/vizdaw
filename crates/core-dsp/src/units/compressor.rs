// Ported from MIT-licensed code; see scripts/licence-texts/dsp-port-b/SOURCE.
//! `compressor`: a feed-forward compressor with a sidechain key input
//! (plug-in suite spec §11.6, §13, plan Task 14).
//!
//! The detector reads the louder side each frame (stereo-linked: one gain
//! for both sides) and turns its level into a reduction with a log-domain
//! soft-knee curve. One-pole ballistics on the reduction, in dB: Attack
//! when the reduction deepens, Release when it recovers. Makeup (and Auto
//! Makeup, `−0.5 · threshold · (1 − 1/ratio)` dB) is added after, and Mix
//! blends the result with the dry input.
//!
//! The key drives the detector only while one is passed (the host passes
//! it only while a sidechain is routed, `ProcessCtx.sidechain_routed`); no
//! key means the input drives it, never a silent key.
//!
//! **Structural switches crossfade over 10 ms.** Four detector paths run
//! all the time: {input, key} × {peak, RMS}. Each has its own envelope, so
//! the path switched to is already settled. Detector (Peak/RMS) and the
//! key arriving or leaving glide the applied gain linearly between the
//! paths' gains over 10 ms. With no key the key paths are fed silence;
//! after `reset` the first block takes its key state at once (there is
//! nothing to fade from). SC High-Pass also filters both detector inputs;
//! at exactly 20 Hz it is bypassed, and turning it on or off crossfades
//! the detector input between the raw and the filtered signal over 10 ms
//! while its frequency glides evenly in octaves over 20 ms (coefficients
//! redesigned every 16 frames). A second switch on the same frame cancels
//! the first (the playing path stays, bit for bit); one during a fade
//! turns it round from where it is.
//!
//! Smoothing (spec §10): Makeup (with Auto Makeup) and Mix glide linearly
//! over 20 ms. Threshold, Ratio, Knee, Attack and Release act at once;
//! the ballistics smooth the gain they produce.
//!
//! Everything runs per frame from a counter since `reset`, so any block
//! split gives the same output. With no reduction and no makeup the gain
//! is exactly 1; at Mix 0 the output is the dry input, bit for bit.

use std::f64::consts::FRAC_1_SQRT_2;

use crate::dsp::{Biquad, Coeffs, FilterKind, LogRamp, Ramp, flush, sanitize_sample};
use crate::sanitize_param;
use crate::{Category, Effect, ParamSpec, Preset, Taper, Transport, Unit, UnitDescriptor};

/// The descriptor's `max_gain_db`: Makeup at +40 dB plus Auto Makeup at
/// its largest (threshold −60, ratio 30: +29 dB), on a signal under the
/// knee. The compressor itself only ever reduces.
const MAX_GAIN_DB: f32 = 69.0;

/// The RMS detector's averaging time, in ms.
const RMS_MS: f64 = 10.0;

/// Frames between coefficient redesigns while the SC High-Pass glides
/// (counted since `reset`).
const UPDATE_EVERY: u64 = 16;

/// SC High-Pass at exactly this frequency is bypassed.
const HPF_OFF_HZ: f64 = 20.0;

const OFF_ON: &[&str] = &["Off", "On"];
const PEAK_RMS: &[&str] = &["Peak", "RMS"];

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
        module: "Compressor",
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

const fn choice(id: u32, name: &'static str, choices: &'static [&'static str]) -> ParamSpec {
    ParamSpec {
        id,
        name,
        module: "Compressor",
        min: 0.0,
        max: 1.0,
        default: 0.0,
        taper: Taper::Linear,
        unit: Unit::None,
        choices,
        automatable: true,
        read_only: false,
        affects_latency: false,
    }
}

static PARAMS: [ParamSpec; 11] = [
    param(1, "Threshold", (-60.0, 0.0, -20.0), Taper::Linear, Unit::Db),
    param(2, "Ratio", (1.0, 30.0, 4.0), Taper::Log, Unit::Ratio),
    param(3, "Knee", (0.0, 24.0, 6.0), Taper::Linear, Unit::Db),
    param(4, "Attack", (0.01, 300.0, 10.0), Taper::Log, Unit::Ms),
    param(5, "Release", (1.0, 3000.0, 100.0), Taper::Log, Unit::Ms),
    param(6, "Makeup", (-40.0, 40.0, 0.0), Taper::Linear, Unit::Db),
    choice(7, "Auto Makeup", OFF_ON),
    choice(8, "Detector", PEAK_RMS),
    param(9, "SC High-Pass", (20.0, 500.0, 20.0), Taper::Log, Unit::Hz),
    param(10, "Mix", (0.0, 100.0, 100.0), Taper::Linear, Unit::Percent),
    ParamSpec {
        id: 11,
        name: "Gain Reduction",
        module: "Compressor",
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
        name: "Gentle Bus",
        values: &[(1, -18.0), (2, 2.0), (4, 30.0), (5, 200.0), (7, 1.0)],
    },
    Preset {
        name: "Vocal",
        values: &[(1, -24.0), (2, 3.0), (4, 5.0), (5, 100.0)],
    },
    Preset {
        name: "Drum Smash",
        values: &[(1, -30.0), (2, 10.0), (4, 1.0), (5, 60.0), (10, 50.0)],
    },
    Preset {
        name: "Bass Glue",
        values: &[(1, -20.0), (2, 4.0), (4, 20.0), (5, 150.0)],
    },
    // Needs a key routed to pump.
    Preset {
        name: "Sidechain Pump",
        values: &[(1, -30.0), (2, 8.0), (4, 1.0), (5, 150.0)],
    },
];

/// The unit's description.
pub(crate) static DESCRIPTOR: UnitDescriptor = UnitDescriptor {
    id: "compressor",
    name: "Compressor",
    category: Category::Dynamics,
    params: &PARAMS,
    presets: &PRESETS,
    key_input: true,
    state_version: 1,
    // Makeup +40 and Auto Makeup +29; `max_gain_bounds_the_measured_response`
    // checks it.
    max_gain_db: MAX_GAIN_DB,
};

// Parameter indices (position in PARAMS, id − 1).
const THRESHOLD: usize = 0;
const RATIO: usize = 1;
const KNEE: usize = 2;
const ATTACK: usize = 3;
const RELEASE: usize = 4;
const MAKEUP: usize = 5;
const AUTO_MAKEUP: usize = 6;
const DETECTOR: usize = 7;
const SC_HPF: usize = 8;
const MIX: usize = 9;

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

/// A reduction in dB as a gain; exactly 1 for none.
#[inline]
fn reduction_gain(db: f64) -> f64 {
    if db == 0.0 {
        1.0
    } else {
        10f64.powf(db / 20.0)
    }
}

/// The one-pole coefficient for a time constant of `ms` at `sr`.
fn coef(ms: f64, sr: f64) -> f64 {
    if ms <= 0.0 {
        0.0
    } else {
        (-1.0 / (ms * 0.001 * sr)).exp()
    }
}

/// `a` to `b` by `m`, with the ends exact.
#[inline]
fn blend(a: f64, b: f64, m: f32) -> f64 {
    if m == 0.0 {
        a
    } else if m == 1.0 {
        b
    } else {
        a + (b - a) * f64::from(m)
    }
}

/// The reduction in dB (≤ 0) `d` dB over the threshold: none below the
/// knee, a parabola inside it, `slope · d` above (`slope` = 1/ratio − 1).
#[inline]
pub(crate) fn reduction_db(d: f64, slope: f64, knee: f64) -> f64 {
    if knee > 0.0 && 2.0 * d.abs() <= knee {
        let e = d + 0.5 * knee;
        slope * e * e / (2.0 * knee)
    } else if d > 0.0 {
        slope * d
    } else {
        0.0
    }
}

/// Makeup plus, when `auto`, half the reduction a 0 dB level gets, in dB.
pub(crate) fn makeup_db(makeup: f64, auto: bool, threshold: f64, ratio: f64) -> f64 {
    let mut db = makeup;
    if auto {
        db += -0.5 * threshold * (1.0 - 1.0 / ratio);
    }
    db
}

/// The gain computer's settings.
#[derive(Debug, Clone, Copy)]
struct Curve {
    threshold: f64,
    /// `1/ratio − 1` (≤ 0).
    slope: f64,
    knee: f64,
    attack: f64,
    release: f64,
    rms: f64,
}

impl Curve {
    /// The reduction in dB (≤ 0) for a detector level of `x` dB: none
    /// below the knee, `slope · (d + k/2)² / 2k` inside it, `slope · d`
    /// above it (`d` = level − threshold).
    #[inline]
    fn reduction(&self, x: f64) -> f64 {
        reduction_db(x - self.threshold, self.slope, self.knee)
    }

    /// One frame of ballistics toward `target`.
    #[inline]
    fn follow(&self, env: f64, target: f64) -> f64 {
        let c = if target < env {
            self.attack
        } else {
            self.release
        };
        flush(c * env + (1.0 - c) * target)
    }
}

/// One detector input (the processed signal or the key): its high-pass,
/// RMS average and the peak and RMS envelopes (reductions in dB, ≤ 0).
#[derive(Debug, Clone, Copy, Default)]
struct Detector {
    hp: [Biquad; 2],
    ms: f64,
    peak_env: f64,
    rms_env: f64,
}

impl Detector {
    fn clear(&mut self) {
        self.hp.iter_mut().for_each(Biquad::reset);
        self.ms = 0.0;
        self.peak_env = 0.0;
        self.rms_env = 0.0;
    }

    fn set_coeffs(&mut self, c: Coeffs) {
        for b in &mut self.hp {
            b.coeffs = c;
        }
    }

    /// Runs one frame of `(a, b)` through the detector, the high-pass
    /// blended in by `hp_mix`.
    #[inline]
    fn step(&mut self, a: f64, b: f64, hp_mix: f32, curve: &Curve) {
        let [ha, hb] = &mut self.hp;
        let fa = ha.process_sample(a);
        let fb = hb.process_sample(b);
        let a = blend(a, fa, hp_mix);
        let b = blend(b, fb, hp_mix);
        let peak = a.abs().max(b.abs());
        let sq = (a * a).max(b * b);
        self.ms = flush(curve.rms * self.ms + (1.0 - curve.rms) * sq);
        let peak_target = if peak > 0.0 {
            curve.reduction(20.0 * peak.log10())
        } else {
            0.0
        };
        let rms_target = if self.ms > 0.0 {
            curve.reduction(10.0 * self.ms.log10())
        } else {
            0.0
        };
        self.peak_env = curve.follow(self.peak_env, peak_target);
        self.rms_env = curve.follow(self.rms_env, rms_target);
    }

    /// The gain this detector asks for, `rms_mix` of the way from its peak
    /// path to its RMS path.
    #[inline]
    fn gain(&self, rms_mix: f32) -> f64 {
        if rms_mix == 0.0 {
            reduction_gain(self.peak_env)
        } else if rms_mix == 1.0 {
            reduction_gain(self.rms_env)
        } else {
            blend(
                reduction_gain(self.peak_env),
                reduction_gain(self.rms_env),
                rms_mix,
            )
        }
    }
}

/// The `compressor` effect.
pub(crate) struct Compressor {
    values: [f64; 11],
    sr: f64,
    /// Frames in a 20 ms glide.
    ramp_frames: u32,
    /// Frames in a 10 ms crossfade.
    fade_len: u32,
    curve: Curve,
    /// Makeup and Auto Makeup, as a gain.
    makeup: Ramp,
    /// The wet share, 0–1.
    mix: Ramp,
    /// The RMS paths' share of the gain (Detector), 0 or 1 when settled.
    rms_mix: Ramp,
    /// The key paths' share of the gain, 1 while a key is passed.
    key_mix: Ramp,
    /// The filtered detector input's share (SC High-Pass on).
    hp_mix: Ramp,
    hp_freq: LogRamp,
    /// The high-pass glided since its last design.
    hp_pending: bool,
    input: Detector,
    key: Detector,
    /// No block since `reset`: the first takes its key state at once.
    fresh: bool,
    /// Frames since `reset`.
    clock: u64,
    /// The deepest reduction in the last `process` call, in dB (≤ 0).
    gr_db: f32,
}

impl Compressor {
    pub(crate) fn new() -> Self {
        let mut values = [0.0; 11];
        for (v, p) in values.iter_mut().zip(PARAMS.iter()) {
            *v = p.default;
        }
        let mut c = Self {
            values,
            sr: 48_000.0,
            ramp_frames: 960,
            fade_len: 480,
            curve: Curve {
                threshold: -20.0,
                slope: -0.75,
                knee: 6.0,
                attack: 0.0,
                release: 0.0,
                rms: 0.0,
            },
            makeup: Ramp::new(1.0),
            mix: Ramp::new(1.0),
            rms_mix: Ramp::new(0.0),
            key_mix: Ramp::new(0.0),
            hp_mix: Ramp::new(0.0),
            hp_freq: LogRamp::new(HPF_OFF_HZ),
            hp_pending: false,
            input: Detector::default(),
            key: Detector::default(),
            fresh: true,
            clock: 0,
            gr_db: 0.0,
        };
        c.prepare(48_000.0, 0);
        c
    }

    fn value(&self, index: usize) -> f64 {
        self.values.get(index).copied().unwrap_or(0.0)
    }

    fn on(&self, index: usize) -> f32 {
        if self.value(index) >= 0.5 { 1.0 } else { 0.0 }
    }

    fn hp_target(&self) -> f32 {
        if self.value(SC_HPF) == HPF_OFF_HZ {
            0.0
        } else {
            1.0
        }
    }

    /// Makeup plus Auto Makeup, as a gain.
    fn makeup_target(&self) -> f32 {
        db_to_gain(makeup_db(
            self.value(MAKEUP),
            self.on(AUTO_MAKEUP) == 1.0,
            self.value(THRESHOLD),
            self.value(RATIO),
        ))
    }

    fn update_curve(&mut self) {
        self.curve = Curve {
            threshold: self.value(THRESHOLD),
            slope: 1.0 / self.value(RATIO) - 1.0,
            knee: self.value(KNEE),
            attack: coef(self.value(ATTACK), self.sr),
            release: coef(self.value(RELEASE), self.sr),
            rms: coef(RMS_MS, self.sr),
        };
    }

    fn design_hp(&mut self) {
        let c = Coeffs::design(
            FilterKind::HighPass,
            self.hp_freq.value(),
            FRAC_1_SQRT_2,
            0.0,
            self.sr,
        );
        self.input.set_coeffs(c);
        self.key.set_coeffs(c);
        self.hp_pending = false;
    }

    /// Lands every glide on the current settings.
    fn land(&mut self) {
        self.update_curve();
        self.makeup.jump(self.makeup_target());
        self.mix.jump((self.value(MIX) / 100.0) as f32);
        self.rms_mix.jump(self.on(DETECTOR));
        self.hp_mix.jump(self.hp_target());
        self.hp_freq.set_target(self.value(SC_HPF), 0);
        self.hp_freq.settle();
        self.design_hp();
    }
}

impl Effect for Compressor {
    fn descriptor(&self) -> &'static UnitDescriptor {
        &DESCRIPTOR
    }

    fn prepare(&mut self, sample_rate: f64, _max_frames: usize) {
        self.sr = sane_sr(sample_rate);
        self.ramp_frames = frames(0.02, self.sr);
        self.fade_len = frames(0.01, self.sr);
        self.reset();
    }

    fn reset(&mut self) {
        self.land();
        self.key_mix.jump(0.0);
        self.input.clear();
        self.key.clear();
        self.fresh = true;
        self.clock = 0;
        self.gr_db = 0.0;
    }

    fn set_param(&mut self, index: usize, plain: f64) {
        let Some(spec) = PARAMS.get(index) else {
            return;
        };
        if spec.read_only {
            return;
        }
        let v = sanitize_param(spec, plain);
        if let Some(slot) = self.values.get_mut(index) {
            *slot = v;
        }
        match index {
            // Auto Makeup follows the threshold and the ratio.
            THRESHOLD | RATIO => {
                self.update_curve();
                self.makeup
                    .set_target(self.makeup_target(), self.ramp_frames);
            }
            KNEE | ATTACK | RELEASE => self.update_curve(),
            MAKEUP | AUTO_MAKEUP => self
                .makeup
                .set_target(self.makeup_target(), self.ramp_frames),
            // From wherever the fade is: a same-frame switch back leaves it
            // where it was, one during the fade turns it round.
            DETECTOR => self.rms_mix.set_target(self.on(DETECTOR), self.fade_len),
            SC_HPF => {
                // A move back to where the filter is (a same-frame switch
                // back) lands there: no glide from f to f, whose exp/ln
                // round trip is an ulp off, and no redesign.
                let frames = if v == self.hp_freq.value() {
                    0
                } else {
                    self.ramp_frames
                };
                self.hp_freq.set_target(v, frames);
                self.hp_mix.set_target(self.hp_target(), self.fade_len);
            }
            MIX => self.mix.set_target((v / 100.0) as f32, self.ramp_frames),
            _ => {}
        }
    }

    fn process(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        key: Option<(&[f32], &[f32])>,
        _transport: &Transport,
    ) {
        let key_target = if key.is_some() { 1.0 } else { 0.0 };
        if self.fresh {
            self.key_mix.jump(key_target);
            self.fresh = false;
        } else {
            self.key_mix.set_target(key_target, self.fade_len);
        }
        let (mut kl, mut kr) = match key {
            Some((a, b)) => (a.iter(), b.iter()),
            None => ([].iter(), [].iter()),
        };
        let curve = self.curve;
        let mut deepest: Option<f64> = None;
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            if !self.hp_freq.is_settled() {
                self.hp_freq.next();
                self.hp_pending = true;
            }
            if self.hp_pending && self.clock % UPDATE_EVERY == 0 {
                self.design_hp();
            }
            self.clock = self.clock.wrapping_add(1);
            let hp = self.hp_mix.next();
            let rms = self.rms_mix.next();
            let km = self.key_mix.next();
            let makeup = f64::from(self.makeup.next());
            let mix = self.mix.next();
            let xl = sanitize_sample(*l);
            let xr = sanitize_sample(*r);
            let ka = f64::from(sanitize_sample(kl.next().copied().unwrap_or(0.0)));
            let kb = f64::from(sanitize_sample(kr.next().copied().unwrap_or(0.0)));
            self.input.step(f64::from(xl), f64::from(xr), hp, &curve);
            self.key.step(ka, kb, hp, &curve);
            let g = if km == 0.0 {
                self.input.gain(rms)
            } else if km == 1.0 {
                self.key.gain(rms)
            } else {
                blend(self.input.gain(rms), self.key.gain(rms), km)
            };
            deepest = Some(deepest.map_or(g, |d: f64| d.min(g)));
            let wet = g * makeup;
            for (s, x) in [(l, xl), (r, xr)] {
                let y = if mix == 0.0 {
                    x
                } else {
                    let w = f64::from(x) * wet;
                    if mix == 1.0 {
                        w as f32
                    } else {
                        blend(f64::from(x), w, mix) as f32
                    }
                };
                *s = sanitize_sample(y);
            }
        }
        if let Some(g) = deepest {
            self.gr_db = if g >= 1.0 {
                0.0
            } else {
                (20.0 * g.log10()).clamp(-40.0, 0.0) as f32
            };
        }
    }

    fn latency(&self) -> u32 {
        0
    }

    fn gain_reduction_db(&self) -> f32 {
        self.gr_db
    }
}
