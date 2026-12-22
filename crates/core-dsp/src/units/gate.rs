// Ported from MIT-licensed code; see scripts/licence-texts/dsp-port-b/SOURCE.
//! `gate`: a noise gate and downward expander with a sidechain key input
//! (plug-in suite spec §11.8, §13, plan Task 16).
//!
//! The detector reads the louder side each frame (stereo-linked: one gain
//! for both sides). The gate opens when that level reaches Threshold. It
//! closes once the level has stayed below `Threshold − Hysteresis` for Hold
//! ms: every frame at or above that refreshes the hold. So Hold bridges a
//! waveform's own zero crossings and Hysteresis keeps a signal hovering
//! about the threshold from chattering. Open, the target gain is unity;
//! closed, it is the expander curve `(level − threshold) · (ratio − 1)` dB,
//! never deeper than Range (Ratio 100 is a hard gate, Ratio 2 a gentle
//! expander).
//!
//! **Times are whole swings, not time constants.** Attack raises the gain
//! in a straight line, from the range's floor to unity in Attack ms.
//! Release lowers it evenly in dB, from unity to the floor in Release ms.
//! Between those the gain follows its target at the same rates. A new or
//! reset gate starts closed, so playback never starts with a burst of
//! noise.
//!
//! The key opens the gate only while one is passed (the host passes it
//! only while a sidechain is routed, `ProcessCtx.sidechain_routed`); no key
//! means the input drives the detector, never a silent key.
//!
//! **Structural switches crossfade over 10 ms.** Two gates run all the
//! time, one on the input and one on the key (fed silence when there is no
//! key), each with its own state, so the one switched to is already
//! settled. The key arriving or leaving glides the applied gain linearly
//! between them over 10 ms; after `reset` the first block takes its key
//! state at once. SC High-Pass and SC Low-Pass filter both detector
//! inputs; at exactly 20 Hz and 20 000 Hz each is bypassed, and turning one
//! on or off crossfades the detector input between the raw and the
//! filtered signal over 10 ms while its frequency glides evenly in octaves
//! over 20 ms (coefficients redesigned every 16 frames). Both are
//! 12 dB/oct Butterworth biquads. A second switch on
//! the same frame cancels the first (the playing path stays, bit for bit);
//! one during a fade turns it round from where it is.
//!
//! Threshold, Hysteresis, Ratio, Range, Attack, Hold and Release act at
//! once; the gain's own movement smooths what they change.
//!
//! Everything runs per frame from a counter since `reset`, so any block
//! split gives the same output. The gain never exceeds 1; open, the output
//! is the input, bit for bit.

use std::f64::consts::FRAC_1_SQRT_2;

use crate::dsp::{Biquad, Coeffs, FilterKind, LogRamp, Ramp, flush, sanitize_sample};
use crate::sanitize_param;
use crate::{Category, Effect, ParamSpec, Preset, Taper, Transport, Unit, UnitDescriptor};

/// Frames between coefficient redesigns while a side-chain filter glides
/// (counted since `reset`).
const UPDATE_EVERY: u64 = 16;

/// SC High-Pass at exactly this frequency is bypassed.
const HPF_OFF_HZ: f64 = 20.0;
/// SC Low-Pass at exactly this frequency is bypassed.
const LPF_OFF_HZ: f64 = 20_000.0;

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
        module: "Gate",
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

static PARAMS: [ParamSpec; 10] = [
    param(1, "Threshold", (-90.0, 0.0, -40.0), Taper::Linear, Unit::Db),
    param(2, "Hysteresis", (0.0, 12.0, 3.0), Taper::Linear, Unit::Db),
    param(3, "Ratio", (1.0, 100.0, 10.0), Taper::Log, Unit::Ratio),
    param(4, "Range", (0.0, 90.0, 60.0), Taper::Linear, Unit::Db),
    param(5, "Attack", (0.01, 100.0, 1.0), Taper::Log, Unit::Ms),
    param(6, "Hold", (0.0, 2000.0, 50.0), Taper::Linear, Unit::Ms),
    param(7, "Release", (1.0, 3000.0, 150.0), Taper::Log, Unit::Ms),
    param(
        8,
        "SC High-Pass",
        (20.0, 2000.0, 20.0),
        Taper::Log,
        Unit::Hz,
    ),
    param(
        9,
        "SC Low-Pass",
        (1000.0, 20_000.0, 20_000.0),
        Taper::Log,
        Unit::Hz,
    ),
    ParamSpec {
        id: 10,
        name: "Gain Reduction",
        module: "Gate",
        min: -90.0,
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

static PRESETS: [Preset; 4] = [
    Preset {
        name: "Drum Gate",
        values: &[(1, -30.0), (6, 20.0), (7, 80.0)],
    },
    Preset {
        name: "Noise Gate",
        values: &[(1, -50.0), (4, 40.0)],
    },
    Preset {
        name: "Gentle Expander",
        values: &[(3, 2.0), (4, 15.0)],
    },
    // Needs a key routed to chop.
    Preset {
        name: "Keyed Trance Gate",
        values: &[(1, -30.0), (5, 0.1), (6, 0.0), (7, 30.0)],
    },
];

/// The unit's description.
pub(crate) static DESCRIPTOR: UnitDescriptor = UnitDescriptor {
    id: "gate",
    name: "Gate",
    category: Category::Dynamics,
    params: &PARAMS,
    presets: &PRESETS,
    key_input: true,
    state_version: 1,
    // The gain is 1 at most; `the_gate_never_boosts` checks it.
    max_gain_db: 0.0,
};

// Parameter indices (position in PARAMS, id − 1).
const THRESHOLD: usize = 0;
const HYSTERESIS: usize = 1;
const RATIO: usize = 2;
const RANGE: usize = 3;
const ATTACK: usize = 4;
const HOLD: usize = 5;
const RELEASE: usize = 6;
const SC_HPF: usize = 7;
const SC_LPF: usize = 8;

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

fn lin(db: f64) -> f64 {
    10f64.powf(db / 20.0)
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

/// The gate's settings, worked out for the per-frame loop.
#[derive(Debug, Clone, Copy)]
struct Law {
    /// The level (linear) at which a closed gate opens.
    open_at: f64,
    /// The level (linear) under which an open gate closes.
    close_below: f64,
    threshold_db: f64,
    /// `ratio − 1` (≥ 0).
    ratio_m1: f64,
    range_db: f64,
    /// The deepest gain, `−range` dB.
    floor: f64,
    /// The attack's rise a frame, as a gain.
    attack_step: f64,
    /// The release's fall a frame, as a gain factor.
    release_mul: f64,
    /// Hold, in frames.
    hold: u32,
}

/// A closed gate's settled gain in dB, `under` dB (≤ 0) from its
/// threshold: the expander curve, floored at `range`.
pub(crate) fn closed_db(under: f64, ratio_m1: f64, range: f64) -> f64 {
    (under * ratio_m1).clamp(-range.max(0.0), 0.0)
}

impl Law {
    /// The target gain of a closed gate at `level` (linear): the expander
    /// curve, floored at the range. Exactly 1 at Ratio 1 or Range 0.
    #[inline]
    fn closed_target(&self, level: f64) -> f64 {
        if self.ratio_m1 == 0.0 || self.range_db == 0.0 {
            return 1.0;
        }
        if level <= 0.0 {
            return self.floor;
        }
        let t = (20.0 * level.log10() - self.threshold_db) * self.ratio_m1;
        if t <= -self.range_db {
            self.floor
        } else if t >= 0.0 {
            1.0
        } else {
            lin(t)
        }
    }
}

/// One gate: its open state, the hold count and the gain (linear, in
/// `floor..=1`).
#[derive(Debug, Clone, Copy)]
struct Gate1 {
    open: bool,
    hold_left: u32,
    gain: f64,
}

impl Gate1 {
    /// Closed, at the gain silence gives.
    fn closed(law: &Law) -> Self {
        Self {
            open: false,
            hold_left: 0,
            gain: law.closed_target(0.0),
        }
    }

    /// One frame at detector `level` (linear).
    #[inline]
    fn step(&mut self, level: f64, law: &Law) {
        if self.open {
            if level >= law.close_below {
                self.hold_left = law.hold;
            } else if self.hold_left > 0 {
                self.hold_left -= 1;
            } else {
                self.open = false;
            }
        } else if level >= law.open_at {
            self.open = true;
            self.hold_left = law.hold;
        }
        let target = if self.open {
            1.0
        } else {
            law.closed_target(level)
        };
        if target >= self.gain {
            self.gain = (self.gain + law.attack_step).min(target);
        } else {
            self.gain = flush((self.gain * law.release_mul).max(target));
        }
    }
}

/// One detector input (the processed signal or the key): its two filters
/// per side.
#[derive(Debug, Clone, Copy, Default)]
struct Detector {
    hp: [Biquad; 2],
    lp: [Biquad; 2],
}

impl Detector {
    fn clear(&mut self) {
        self.hp.iter_mut().for_each(Biquad::reset);
        self.lp.iter_mut().for_each(Biquad::reset);
    }

    fn set_coeffs(&mut self, hp: Coeffs, lp: Coeffs) {
        for b in &mut self.hp {
            b.coeffs = hp;
        }
        for b in &mut self.lp {
            b.coeffs = lp;
        }
    }

    /// The level of one frame of `(a, b)`: the louder side after the
    /// high-pass (blended in by its mix) and the low-pass (likewise).
    #[inline]
    fn level(&mut self, a: f64, b: f64, hpf: &Filter, lpf: &Filter) -> f64 {
        let (hm, lm) = (hpf.mix.value(), lpf.mix.value());
        let [ha, hb] = &mut self.hp;
        let a = blend(a, ha.process_sample(a), hm);
        let b = blend(b, hb.process_sample(b), hm);
        let [la, lb] = &mut self.lp;
        let a = blend(a, la.process_sample(a), lm);
        let b = blend(b, lb.process_sample(b), lm);
        a.abs().max(b.abs())
    }
}

/// A side-chain filter: its frequency glide, its coefficients and its
/// bypass crossfade.
#[derive(Debug, Clone, Copy)]
struct Filter {
    kind: FilterKind,
    off_hz: f64,
    freq: LogRamp,
    coeffs: Coeffs,
    /// The filtered signal's share (on).
    mix: Ramp,
    /// The frequency glided since the last design.
    pending: bool,
}

impl Filter {
    fn new(kind: FilterKind, off_hz: f64) -> Self {
        Self {
            kind,
            off_hz,
            freq: LogRamp::new(off_hz),
            coeffs: Coeffs::IDENTITY,
            mix: Ramp::new(0.0),
            pending: false,
        }
    }

    fn mix_target(&self, hz: f64) -> f32 {
        if hz == self.off_hz { 0.0 } else { 1.0 }
    }

    fn design(&mut self, sr: f64) {
        self.coeffs = Coeffs::design(self.kind, self.freq.value(), FRAC_1_SQRT_2, 0.0, sr);
        self.pending = false;
    }

    /// Lands on `hz` at once.
    fn land(&mut self, hz: f64, sr: f64) {
        self.mix.jump(self.mix_target(hz));
        self.freq.set_target(hz, 0);
        self.freq.settle();
        self.design(sr);
    }

    /// Heads for `hz`: the frequency over `glide` frames, the bypass over
    /// `fade`.
    fn set(&mut self, hz: f64, glide: u32, fade: u32) {
        // A move back to where the filter is (a same-frame switch back)
        // lands there: no glide from f to f, whose exp/ln round trip is an
        // ulp off, and no redesign.
        let frames = if hz == self.freq.value() { 0 } else { glide };
        self.freq.set_target(hz, frames);
        self.mix.set_target(self.mix_target(hz), fade);
    }

    /// Advances the glide and the bypass fade a frame, redesigning on the
    /// 16-frame grid while the frequency moves; whether it redesigned.
    #[inline]
    fn tick(&mut self, clock: u64, sr: f64) -> bool {
        if !self.freq.is_settled() {
            self.freq.next();
            self.pending = true;
        }
        let due = self.pending && clock % UPDATE_EVERY == 0;
        if due {
            self.design(sr);
        }
        self.mix.next();
        due
    }
}

/// The `gate` effect.
pub(crate) struct Gate {
    values: [f64; 10],
    sr: f64,
    /// Frames in a 20 ms glide.
    ramp_frames: u32,
    /// Frames in a 10 ms crossfade.
    fade_len: u32,
    law: Law,
    /// The key gate's share of the gain, 1 while a key is passed.
    key_mix: Ramp,
    hpf: Filter,
    lpf: Filter,
    input: Detector,
    key: Detector,
    input_gate: Gate1,
    key_gate: Gate1,
    /// No block since `reset`: the first takes its key state at once.
    fresh: bool,
    /// Frames since `reset`.
    clock: u64,
    /// The deepest gain in the last `process` call, in dB (≤ 0).
    gr_db: f32,
}

impl Gate {
    pub(crate) fn new() -> Self {
        let mut values = [0.0; 10];
        for (v, p) in values.iter_mut().zip(PARAMS.iter()) {
            *v = p.default;
        }
        let law = Law {
            open_at: 0.01,
            close_below: 0.01,
            threshold_db: -40.0,
            ratio_m1: 9.0,
            range_db: 60.0,
            floor: 0.001,
            attack_step: 1.0,
            release_mul: 0.0,
            hold: 0,
        };
        let mut g = Self {
            values,
            sr: 48_000.0,
            ramp_frames: 960,
            fade_len: 480,
            law,
            key_mix: Ramp::new(0.0),
            hpf: Filter::new(FilterKind::HighPass, HPF_OFF_HZ),
            lpf: Filter::new(FilterKind::LowPass, LPF_OFF_HZ),
            input: Detector::default(),
            key: Detector::default(),
            input_gate: Gate1::closed(&law),
            key_gate: Gate1::closed(&law),
            fresh: true,
            clock: 0,
            gr_db: 0.0,
        };
        g.prepare(48_000.0, 0);
        g
    }

    fn value(&self, index: usize) -> f64 {
        self.values.get(index).copied().unwrap_or(0.0)
    }

    fn update_law(&mut self) {
        let threshold = self.value(THRESHOLD);
        let range = self.value(RANGE);
        let floor = lin(-range);
        let attack = f64::from(frames(self.value(ATTACK) * 0.001, self.sr));
        let release = f64::from(frames(self.value(RELEASE) * 0.001, self.sr));
        // The full swing, floor to unity; with no range there is nothing
        // to swing, so a step from 0.
        let span = if floor < 1.0 { 1.0 - floor } else { 1.0 };
        let hold = (self.value(HOLD) * 0.001 * self.sr)
            .round()
            .clamp(0.0, f64::from(u32::MAX)) as u32;
        self.law = Law {
            open_at: lin(threshold),
            close_below: lin(threshold - self.value(HYSTERESIS)),
            threshold_db: threshold,
            ratio_m1: self.value(RATIO) - 1.0,
            range_db: range,
            floor,
            attack_step: span / attack,
            release_mul: lin(-range / release),
            hold,
        };
    }

    /// Gives both detectors the filters' current coefficients.
    fn push_coeffs(&mut self) {
        let (hp, lp) = (self.hpf.coeffs, self.lpf.coeffs);
        self.input.set_coeffs(hp, lp);
        self.key.set_coeffs(hp, lp);
    }
}

impl Effect for Gate {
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
        self.update_law();
        self.hpf.land(self.value(SC_HPF), self.sr);
        self.lpf.land(self.value(SC_LPF), self.sr);
        self.push_coeffs();
        self.key_mix.jump(0.0);
        self.input.clear();
        self.key.clear();
        self.input_gate = Gate1::closed(&self.law);
        self.key_gate = Gate1::closed(&self.law);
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
            THRESHOLD | HYSTERESIS | RATIO | RANGE | ATTACK | HOLD | RELEASE => self.update_law(),
            SC_HPF => self.hpf.set(v, self.ramp_frames, self.fade_len),
            SC_LPF => self.lpf.set(v, self.ramp_frames, self.fade_len),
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
        let law = self.law;
        let mut deepest: Option<f64> = None;
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            let hp_new = self.hpf.tick(self.clock, self.sr);
            let lp_new = self.lpf.tick(self.clock, self.sr);
            if hp_new || lp_new {
                self.push_coeffs();
            }
            self.clock = self.clock.wrapping_add(1);
            let km = self.key_mix.next();
            let xl = sanitize_sample(*l);
            let xr = sanitize_sample(*r);
            let ka = f64::from(sanitize_sample(kl.next().copied().unwrap_or(0.0)));
            let kb = f64::from(sanitize_sample(kr.next().copied().unwrap_or(0.0)));
            let level = self
                .input
                .level(f64::from(xl), f64::from(xr), &self.hpf, &self.lpf);
            self.input_gate.step(level, &law);
            let level = self.key.level(ka, kb, &self.hpf, &self.lpf);
            self.key_gate.step(level, &law);
            let g = blend(self.input_gate.gain, self.key_gate.gain, km);
            deepest = Some(deepest.map_or(g, |d: f64| d.min(g)));
            for (s, x) in [(l, xl), (r, xr)] {
                *s = if g == 1.0 {
                    x
                } else {
                    sanitize_sample((f64::from(x) * g) as f32)
                };
            }
        }
        if let Some(g) = deepest {
            self.gr_db = if g >= 1.0 {
                0.0
            } else {
                (20.0 * g.log10()).clamp(-90.0, 0.0) as f32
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
