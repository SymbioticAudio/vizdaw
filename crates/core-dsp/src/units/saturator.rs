// Ported from MIT-licensed code; see scripts/licence-texts/dsp-port-a/SOURCE.
//! `saturator`: a waveshaper with four curves, asymmetry, a tone filter
//! and 2×/4× oversampling (plug-in suite spec §11.9, plan Task 17).
//!
//! **The shaper.** With `u = g·x + b`, `g = 10^(drive/20)` and
//! `b = 0.5·asymmetry/100`, the wet signal is `f(u) − f(b)`:
//!
//! - Soft `tanh u`;
//! - Tape `(2/π)·atan(π/2·u)`;
//! - Tube `tanh u` for `u ≥ 0`, `tanh(0.7u)/0.7` below;
//! - Hard `clamp(u, −1, 1)`.
//!
//! It runs at the oversampled rate ([`Oversampler`]). The wet path then
//! goes through a 5 Hz DC blocker (asymmetric shaping makes DC) and the
//! Tone low-pass (one pole), at the base rate. Tone at exactly 20 kHz is
//! bypassed. The dry path is delayed by the latency, so Mix 0 is the input
//! delayed by it, bit for bit. Output scales both.
//!
//! **Latency.** Off 0 frames, 2× 15, 4× 23. Oversampling is not
//! automatable: a change sets the wanted latency, which [`Effect::latency`]
//! reports at once, and the host restarts the instance (spec §11.9).
//! The audio keeps the factor it was prepared with until the next
//! `prepare`, so its latency never moves under the host's delay
//! compensation.
//!
//! **Smoothing** (spec §10): Drive (as a gain), Asymmetry, Mix and Output
//! glide linearly over 20 ms; Tone glides evenly in octaves over 20 ms,
//! and its bypass crossfades over 10 ms (the filter always runs, so it is
//! warm). A Curve change crossfades the shaper's output between the old
//! and the new curve over 10 ms. A second change on the frame a crossfade
//! starts decides afresh from the curve that was playing (back to it means
//! no fade at all); a change during a crossfade waits for it to end.
//!
//! Every glide and fade counts frames, so any block split gives the same
//! output.

use std::f64::consts::{FRAC_2_PI, FRAC_PI_2, TAU};

use crate::dsp::{LogRamp, Oversampler, Ramp, flush, oversampling_latency, sanitize_sample};
use crate::sanitize_param;
use crate::{Category, Effect, ParamSpec, Preset, Taper, Transport, Unit, UnitDescriptor};

const CURVES: &[&str] = &["Soft", "Tape", "Tube", "Hard"];
const FACTORS: &[&str] = &["Off", "2\u{d7}", "4\u{d7}"];

/// The DC blocker's corner, in Hz.
const DC_HZ: f64 = 5.0;

/// Tone at or above this is bypassed.
const TONE_OPEN: f64 = 20_000.0;

/// The descriptor's `max_gain_db`: Drive +36 dB (every curve's slope is at
/// most 1), Output +12 dB, and the wet path's linear filters: the absolute
/// sum of their impulse response, +6 dB for the DC blocker alone and
/// +7.5 dB with the oversampling round trip (measured), rounded up.
const MAX_GAIN_DB: f32 = 56.0;

/// The dry delay's ring: more than the largest latency.
const DRY_LEN: usize = 24;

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
        module: "Saturator",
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

static PARAMS: [ParamSpec; 7] = [
    param(1, "Drive", (0.0, 36.0, 6.0), Taper::Linear, Unit::Db),
    ParamSpec {
        id: 2,
        name: "Curve",
        module: "Saturator",
        min: 0.0,
        max: 3.0,
        default: 0.0,
        taper: Taper::Linear,
        unit: Unit::None,
        choices: CURVES,
        automatable: true,
        read_only: false,
        affects_latency: false,
    },
    param(
        3,
        "Asymmetry",
        (0.0, 100.0, 0.0),
        Taper::Linear,
        Unit::Percent,
    ),
    param(
        4,
        "Tone",
        (1000.0, 20_000.0, 20_000.0),
        Taper::Log,
        Unit::Hz,
    ),
    param(5, "Mix", (0.0, 100.0, 100.0), Taper::Linear, Unit::Percent),
    param(6, "Output", (-24.0, 12.0, 0.0), Taper::Linear, Unit::Db),
    ParamSpec {
        id: 7,
        name: "Oversampling",
        module: "Saturator",
        min: 0.0,
        max: 2.0,
        default: 1.0,
        taper: Taper::Linear,
        unit: Unit::None,
        choices: FACTORS,
        automatable: false,
        read_only: false,
        affects_latency: true,
    },
];

// Choice values.
const SOFT: f64 = 0.0;
const TAPE: f64 = 1.0;
const TUBE: f64 = 2.0;
const HARD: f64 = 3.0;

static PRESETS: [Preset; 5] = [
    Preset {
        name: "Warm",
        values: &[(2, SOFT), (1, 6.0)],
    },
    Preset {
        name: "Tape-ish",
        values: &[(2, TAPE), (1, 9.0), (4, 12_000.0)],
    },
    Preset {
        name: "Crunch",
        values: &[(2, HARD), (1, 18.0), (5, 70.0)],
    },
    Preset {
        name: "Bass Grit",
        values: &[(2, TUBE), (1, 12.0), (3, 30.0)],
    },
    Preset {
        name: "Lo-Fi-ish",
        values: &[(2, HARD), (1, 24.0), (4, 4000.0), (7, 0.0)],
    },
];

/// The unit's description.
pub(crate) static DESCRIPTOR: UnitDescriptor = UnitDescriptor {
    id: "saturator",
    name: "Saturator",
    category: Category::Distortion,
    params: &PARAMS,
    presets: &PRESETS,
    key_input: false,
    state_version: 1,
    // Drive + Output + the wet path's filters;
    // `max_gain_bounds_the_measured_response` checks it.
    max_gain_db: MAX_GAIN_DB,
};

// Parameter indices (position in PARAMS, id − 1).
const DRIVE: usize = 0;
const CURVE: usize = 1;
const ASYMMETRY: usize = 2;
const TONE: usize = 3;
const MIX: usize = 4;
const OUTPUT: usize = 5;
const OVERSAMPLING: usize = 6;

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

fn db_to_gain(db: f64) -> f32 {
    10f64.powf(db / 20.0) as f32
}

/// The oversampling factor of an Oversampling value.
fn factor_of(v: f64) -> usize {
    if v >= 1.5 {
        4
    } else if v >= 0.5 {
        2
    } else {
        1
    }
}

/// A shaping curve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Curve {
    Soft,
    Tape,
    Tube,
    Hard,
}

impl Curve {
    fn of(v: f64) -> Self {
        match v.round() as i64 {
            1 => Self::Tape,
            2 => Self::Tube,
            3 => Self::Hard,
            _ => Self::Soft,
        }
    }

    /// `f(u)`.
    #[inline]
    fn f(self, u: f64) -> f64 {
        match self {
            Self::Soft => u.tanh(),
            Self::Tape => FRAC_2_PI * (FRAC_PI_2 * u).atan(),
            Self::Tube => {
                if u >= 0.0 {
                    u.tanh()
                } else {
                    (0.7 * u).tanh() / 0.7
                }
            }
            Self::Hard => u.clamp(-1.0, 1.0),
        }
    }
}

/// The shaper's wet output for `x`: `f(g·x + b) − f(b)` (module docs), with
/// Curve, Drive in dB and Asymmetry in percent as plain values.
pub(crate) fn shape(curve: f64, drive_db: f64, asymmetry: f64, x: f64) -> f64 {
    let c = Curve::of(curve);
    let b = 0.5 * asymmetry / 100.0;
    c.f(10f64.powf(drive_db / 20.0) * x + b) - c.f(b)
}

/// The `saturator` effect.
pub(crate) struct Saturator {
    values: [f64; 7],
    sr: f64,
    /// Frames in a 20 ms glide.
    ramp_frames: u32,
    /// Frames in a 10 ms crossfade.
    fade_len: u32,
    /// The oversampling of the running audio, set at `prepare`.
    os: [Oversampler; 2],
    /// Per side, the dry input of the last [`DRY_LEN`] frames.
    dry: [[f32; DRY_LEN]; 2],
    dry_pos: usize,
    /// The dry delay, in frames: the running latency.
    dry_delay: usize,
    /// Drive as a gain.
    drive: Ramp,
    /// The shaper's bias `b`.
    bias: Ramp,
    /// Mix, 0…1.
    mix: Ramp,
    /// Output as a gain.
    out: Ramp,
    /// Tone, in Hz.
    tone: LogRamp,
    /// The Tone filter's share of the wet path: 0 (bypassed) or 1, gliding
    /// over 10 ms.
    tone_mix: Ramp,
    tone_pole: f64,
    /// The curve fading out.
    old: Curve,
    /// The curve playing (or fading in).
    cur: Curve,
    /// Frames of the curve crossfade still to run.
    fade_left: u32,
    /// A curve asked for during a crossfade, taken when it ends.
    pending: Option<Curve>,
    dc_pole: f64,
    /// Per side, the DC blocker's last input and output.
    dc: [[f64; 2]; 2],
    /// Per side, the Tone filter's state.
    lp: [f64; 2],
}

impl Saturator {
    pub(crate) fn new() -> Self {
        let mut values = [0.0; 7];
        for (v, p) in values.iter_mut().zip(PARAMS.iter()) {
            *v = p.default;
        }
        let mut s = Self {
            values,
            sr: 48_000.0,
            ramp_frames: 960,
            fade_len: 480,
            os: [Oversampler::new(1), Oversampler::new(1)],
            dry: [[0.0; DRY_LEN]; 2],
            dry_pos: 0,
            dry_delay: 0,
            drive: Ramp::new(1.0),
            bias: Ramp::new(0.0),
            mix: Ramp::new(1.0),
            out: Ramp::new(1.0),
            tone: LogRamp::new(TONE_OPEN),
            tone_mix: Ramp::new(0.0),
            tone_pole: 0.0,
            old: Curve::Soft,
            cur: Curve::Soft,
            fade_left: 0,
            pending: None,
            dc_pole: 0.0,
            dc: [[0.0; 2]; 2],
            lp: [0.0; 2],
        };
        s.prepare(48_000.0, 0);
        s
    }

    fn value(&self, index: usize) -> f64 {
        self.values.get(index).copied().unwrap_or(0.0)
    }

    fn tone_mix_target(&self) -> f32 {
        if self.value(TONE) >= TONE_OPEN {
            0.0
        } else {
            1.0
        }
    }

    fn design_tone(&mut self) {
        self.tone_pole = (-TAU * self.tone.value() / self.sr).exp();
    }

    /// Lands every glide and the curve on the current settings.
    fn land(&mut self) {
        self.drive.jump(db_to_gain(self.value(DRIVE)));
        self.bias.jump((0.5 * self.value(ASYMMETRY) / 100.0) as f32);
        self.mix.jump((self.value(MIX) / 100.0) as f32);
        self.out.jump(db_to_gain(self.value(OUTPUT)));
        self.tone.set_target(self.value(TONE), 0);
        self.tone.settle();
        self.tone_mix.jump(self.tone_mix_target());
        self.design_tone();
        self.cur = Curve::of(self.value(CURVE));
        self.old = self.cur;
        self.fade_left = 0;
        self.pending = None;
    }

    /// Moves to the curve the settings ask for. A second change on the
    /// frame a crossfade starts decides afresh from the curve that was
    /// playing (and back to it means no fade at all); a change during a
    /// crossfade waits for it to end.
    fn recurve(&mut self) {
        let want = Curve::of(self.value(CURVE));
        if self.fade_left > 0 && self.fade_left < self.fade_len {
            self.pending = (want != self.cur).then_some(want);
            return;
        }
        self.pending = None;
        if want == self.cur {
            return;
        }
        if self.fade_left == self.fade_len {
            // Not a frame of the fade has run: `old` still plays.
            self.cur = want;
            if self.cur == self.old {
                self.fade_left = 0;
            }
        } else {
            self.old = self.cur;
            self.cur = want;
            self.fade_left = self.fade_len;
        }
    }

    /// The curves and the new curve's share for this frame; advances the
    /// crossfade.
    fn curve_step(&mut self) -> (Curve, Curve, f64) {
        let (old, cur) = (self.old, self.cur);
        if self.fade_left == 0 {
            return (old, cur, 1.0);
        }
        self.fade_left -= 1;
        let g = 1.0 - f64::from(self.fade_left) / f64::from(self.fade_len.max(1));
        if self.fade_left == 0 {
            self.old = self.cur;
            if let Some(p) = self.pending.take() {
                if p != self.cur {
                    self.cur = p;
                    self.fade_left = self.fade_len;
                }
            }
        }
        (old, cur, g)
    }
}

impl Effect for Saturator {
    fn descriptor(&self) -> &'static UnitDescriptor {
        &DESCRIPTOR
    }

    fn prepare(&mut self, sample_rate: f64, _max_frames: usize) {
        self.sr = sane_sr(sample_rate);
        self.ramp_frames = frames(0.02, self.sr);
        self.fade_len = frames(0.01, self.sr);
        let factor = factor_of(self.value(OVERSAMPLING));
        self.os = [Oversampler::new(factor), Oversampler::new(factor)];
        self.dry_delay = (self.os[0].latency() as usize).min(DRY_LEN - 1);
        self.dc_pole = (-TAU * DC_HZ / self.sr).exp();
        self.reset();
    }

    fn reset(&mut self) {
        self.land();
        self.os.iter_mut().for_each(Oversampler::reset);
        self.dry = [[0.0; DRY_LEN]; 2];
        self.dry_pos = 0;
        self.dc = [[0.0; 2]; 2];
        self.lp = [0.0; 2];
    }

    fn set_param(&mut self, index: usize, plain: f64) {
        let (Some(spec), Some(slot)) = (PARAMS.get(index), self.values.get_mut(index)) else {
            return;
        };
        let v = sanitize_param(spec, plain);
        *slot = v;
        let fast = self.ramp_frames;
        match index {
            DRIVE => self.drive.set_target(db_to_gain(v), fast),
            CURVE => self.recurve(),
            ASYMMETRY => self.bias.set_target((0.5 * v / 100.0) as f32, fast),
            TONE => {
                self.tone.set_target(v, fast);
                let t = self.tone_mix_target();
                self.tone_mix.set_target(t, self.fade_len);
            }
            MIX => self.mix.set_target((v / 100.0) as f32, fast),
            OUTPUT => self.out.set_target(db_to_gain(v), fast),
            // Takes effect at the next `prepare` (the host's restart);
            // `latency()` reports the wanted latency meanwhile.
            OVERSAMPLING => {}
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
        let dc_pole = self.dc_pole;
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            let g = f64::from(self.drive.next());
            let b = f64::from(self.bias.next());
            let m = f64::from(self.mix.next());
            let o = f64::from(self.out.next());
            if !self.tone.is_settled() {
                self.tone.next();
                self.design_tone();
            }
            let tm = f64::from(self.tone_mix.next());
            let tone_pole = self.tone_pole;
            let (old, cur, share) = self.curve_step();
            let fb_cur = cur.f(b);
            let fb_old = old.f(b);
            let shape = move |v: f64| {
                let u = g * v + b;
                let y = cur.f(u) - fb_cur;
                if share < 1.0 {
                    let yo = old.f(u) - fb_old;
                    yo + (y - yo) * share
                } else {
                    y
                }
            };
            let read = (self.dry_pos + DRY_LEN - self.dry_delay) % DRY_LEN;
            for (side, s) in [&mut *l, &mut *r].into_iter().enumerate() {
                let x = sanitize_sample(*s);
                let (Some(ring), Some(os), Some([x1, y1]), Some(lp)) = (
                    self.dry.get_mut(side),
                    self.os.get_mut(side),
                    self.dc.get_mut(side),
                    self.lp.get_mut(side),
                ) else {
                    continue;
                };
                if let Some(slot) = ring.get_mut(self.dry_pos) {
                    *slot = x;
                }
                let dry = ring.get(read).copied().unwrap_or(0.0);
                let shaped = os.process(f64::from(x), shape);
                let blocked = flush(shaped - *x1 + dc_pole * *y1);
                *x1 = shaped;
                *y1 = blocked;
                *lp = flush(blocked + (*lp - blocked) * tone_pole);
                let wet = if tm == 0.0 {
                    blocked
                } else if tm == 1.0 {
                    *lp
                } else {
                    blocked + (*lp - blocked) * tm
                };
                let mut y = if m == 0.0 {
                    f64::from(dry)
                } else if m == 1.0 {
                    wet
                } else {
                    f64::from(dry) + (wet - f64::from(dry)) * m
                };
                if o != 1.0 {
                    y *= o;
                }
                *s = sanitize_sample(y as f32);
            }
            self.dry_pos = (self.dry_pos + 1) % DRY_LEN;
        }
    }

    fn latency(&self) -> u32 {
        // The wanted latency: the host restarts on a change (spec §11.9).
        oversampling_latency(factor_of(self.value(OVERSAMPLING)))
    }
}
