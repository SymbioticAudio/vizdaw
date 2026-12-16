// Ported from MIT-licensed code; see scripts/licence-texts/dsp-port-a/SOURCE.
//! `modulation`: chorus, flanger and phaser in one unit with a Mode
//! switch (plug-in suite spec §11.7, §13).
//!
//! - **The LFO.** One sine, its phase running freely from `reset` (not
//!   locked to the song position). The left side reads it at its phase;
//!   the right side leads by Spread (0–180°). With Sync on, one cycle is
//!   the Division at the block's tempo, `60/bpm · quarters` seconds (the
//!   tempo is read once per block; a missing one reads as 120 bpm), held
//!   inside Rate's range. Rate (and a synced rate's changes) glide over
//!   20 ms evenly in their logarithm; the phase only ever advances by the
//!   rate of each frame, so it never jumps.
//! - **Chorus.** Each side reads its delay line at `Delay + Depth·6 ms ·
//!   (1 + sin)/2`.
//! - **Flanger.** Each side reads at `Delay · (1 − Depth·(1 − sin)/2)`: from
//!   `(1 − Depth)·Delay` up to Delay.
//! - Both reads are cubic Hermite (a whole delay reads exactly), and the
//!   read is fed back into the line, times Feedback (−95…95 %).
//! - **Phaser.** A cascade of first-order all-passes whose corner sweeps
//!   ±2 octaves round Centre at Depth 100, with the last output fed back
//!   into the cascade's input, times Feedback. Two all-passes put a notch
//!   exactly at the corner. Each all-pass is a normalised lattice (an
//!   orthogonal rotation of input and state), so it is lossless however
//!   fast its coefficient moves: with Feedback below 1 the loop can only
//!   lose energy, and the phaser is stable at every rate and depth.
//!   Twelve all-passes always run; Stages picks the tap.
//! - **Mix:** `dry·(1−m) + wet·m`; Mix 0 is the input bit for bit.
//!
//! The three engines always run, so the one a Mode change moves to is
//! already warm. Mode (and Stages) crossfade the wet signal over 10 ms. A
//! second change on the frame a crossfade starts decides afresh from what
//! was playing (a preset load that flips Mode and flips it back changes
//! nothing); a change during a crossfade waits for it to end.
//!
//! Smoothing (spec §10): Depth, Feedback, Spread and Mix glide linearly
//! over 20 ms; Rate and Centre over 20 ms evenly in their logarithm.
//! Delay glides at 0.5 ms per ms, as the Delay unit's time does: the read
//! runs at 0.5× to 1.5× speed and never jumps. Everything is computed per
//! frame from state that runs since `reset`, so any split of the same
//! input and events gives the same output.
//!
//! Tail: the fed-back values and the all-pass states are flushed to 0
//! below 1e-15 each frame, so after the input stops every engine reaches
//! exact zeros.

use std::f64::consts::{PI, TAU};

use crate::dsp::{DelayLine, LogRamp, Ramp, flush, sanitize_sample};
use crate::sanitize_param;
use crate::units::delay::DIVISION_NAMES;
use crate::{
    Category, DIVISIONS, Effect, ParamSpec, Preset, Taper, Transport, Unit, UnitDescriptor,
};

const MODE_NAMES: &[&str] = &["Chorus", "Flanger", "Phaser"];
const OFF_ON: &[&str] = &["Off", "On"];
const STAGE_NAMES: &[&str] = &["2", "4", "6", "8", "12"];
/// The all-passes each Stages choice taps after.
const STAGE_COUNTS: [usize; 5] = [2, 4, 6, 8, 12];
const MAX_STAGES: usize = 12;

const CHORUS: u8 = 0;
const FLANGER: u8 = 1;
const PHASER: u8 = 2;

/// The chorus's sweep above Delay at Depth 100.
const CHORUS_SWEEP_MS: f64 = 6.0;
/// The longest Delay.
const MAX_DELAY_MS: f64 = 30.0;
/// The phaser's sweep at Depth 100, in octaves each way.
const PHASER_OCTAVES: f64 = 2.0;
/// The tempo when the host gives none.
const DEFAULT_BPM: f64 = 120.0;
/// How fast Delay glides, in seconds per second.
const GLIDE_RATE: f64 = 0.5;
/// The shortest read, in frames (the sample written last).
const MIN_READ: f64 = 1.0;
/// Rate's range, which a synced rate is held inside.
const MIN_HZ: f64 = 0.02;
const MAX_HZ: f64 = 10.0;

/// The descriptor's `max_gain_db`. Each loop's gain is at most the
/// largest feedback, 0.95 (the delay read is an interpolated sample; the
/// all-passes are lossless), so a steady tone in line with the loop gains
/// at most 1 / (1 − 0.95): 26.0 dB. Rounded up, for the interpolator.
const MAX_GAIN_DB: f32 = 27.0;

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
        module: "Modulation",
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
    choices: &'static [&'static str],
    default: f64,
    automatable: bool,
) -> ParamSpec {
    ParamSpec {
        id,
        name,
        module: "Modulation",
        min: 0.0,
        max: (choices.len() - 1) as f64,
        default,
        taper: Taper::Linear,
        unit: Unit::None,
        choices,
        automatable,
        read_only: false,
        affects_latency: false,
    }
}

static PARAMS: [ParamSpec; 11] = [
    choice(1, "Mode", MODE_NAMES, 0.0, false),
    param(2, "Rate", (MIN_HZ, MAX_HZ, 0.8), Taper::Log, Unit::Hz),
    choice(3, "Sync", OFF_ON, 0.0, true),
    choice(4, "Division", DIVISION_NAMES, 13.0, true),
    param(5, "Depth", (0.0, 100.0, 50.0), Taper::Linear, Unit::Percent),
    param(
        6,
        "Delay",
        (0.1, MAX_DELAY_MS, 12.0),
        Taper::Linear,
        Unit::Ms,
    ),
    param(
        7,
        "Feedback",
        (-95.0, 95.0, 0.0),
        Taper::Linear,
        Unit::Percent,
    ),
    choice(8, "Stages", STAGE_NAMES, 2.0, true),
    param(9, "Centre", (100.0, 4000.0, 800.0), Taper::Log, Unit::Hz),
    param(
        10,
        "Spread",
        (0.0, 100.0, 100.0),
        Taper::Linear,
        Unit::Percent,
    ),
    param(11, "Mix", (0.0, 100.0, 50.0), Taper::Linear, Unit::Percent),
];

// Parameter indices (position in PARAMS, id − 1).
const MODE: usize = 0;
const RATE: usize = 1;
const SYNC: usize = 2;
const DIVISION: usize = 3;
const DEPTH: usize = 4;
const DELAY: usize = 5;
const FEEDBACK: usize = 6;
const STAGES: usize = 7;
const CENTRE: usize = 8;
const SPREAD: usize = 9;
const MIX: usize = 10;

static PRESETS: [Preset; 6] = [
    Preset {
        name: "Classic Chorus",
        values: &[(1, 0.0)],
    },
    Preset {
        name: "Wide Chorus",
        values: &[(1, 0.0), (10, 100.0), (5, 70.0)],
    },
    Preset {
        name: "Jet Flange",
        values: &[(1, 1.0), (6, 2.0), (7, 60.0), (2, 0.2)],
    },
    Preset {
        name: "Slow Phase",
        values: &[(1, 2.0), (2, 0.25), (8, 2.0)],
    },
    Preset {
        name: "Vibrato",
        values: &[(1, 0.0), (11, 100.0), (5, 30.0), (6, 5.0)],
    },
    Preset {
        name: "Synced Phase",
        values: &[(1, 2.0), (3, 1.0), (4, 11.0)],
    },
];

/// The unit's description.
pub(crate) static DESCRIPTOR: UnitDescriptor = UnitDescriptor {
    id: "modulation",
    name: "Modulation",
    category: Category::Modulation,
    params: &PARAMS,
    presets: &PRESETS,
    key_input: false,
    state_version: 1,
    // The loops' steady-state bound at 95 % feedback;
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

/// The tempo made usable: finite and positive, else 120 bpm.
fn sane_bpm(bpm: f64) -> f64 {
    if bpm.is_finite() && bpm > 0.0 {
        bpm
    } else {
        DEFAULT_BPM
    }
}

/// `secs` seconds in whole frames at `sr`, at least 1.
fn frames(secs: f64, sr: f64) -> u32 {
    (secs * sr).round().clamp(1.0, f64::from(u32::MAX)) as u32
}

/// A choice that crossfades over a fixed number of frames when it
/// changes. A second change on the frame a crossfade starts decides
/// afresh from the value that was playing (and back to it means no fade
/// at all); a change during a crossfade waits for it to end.
#[derive(Debug, Clone, Copy)]
struct Switch {
    /// The value fading out.
    old: u8,
    /// The value playing (or fading in).
    cur: u8,
    /// Frames of the crossfade still to run.
    left: u32,
    /// Frames in a crossfade.
    len: u32,
    /// A value asked for during a crossfade, taken when it ends.
    pending: Option<u8>,
}

impl Switch {
    fn new(v: u8, len: u32) -> Self {
        Self {
            old: v,
            cur: v,
            left: 0,
            len: len.max(1),
            pending: None,
        }
    }

    /// Lands on `v` at once.
    fn land(&mut self, v: u8) {
        *self = Self::new(v, self.len);
    }

    fn request(&mut self, want: u8) {
        if self.left > 0 && self.left < self.len {
            self.pending = (want != self.cur).then_some(want);
            return;
        }
        self.pending = None;
        if want == self.cur {
            return;
        }
        if self.left == self.len {
            // Not a frame of the fade has run: `old` still plays.
            self.cur = want;
            if self.cur == self.old {
                self.left = 0;
            }
        } else {
            self.old = self.cur;
            self.cur = want;
            self.left = self.len;
        }
    }

    /// Advances one frame: the value fading out, the one fading in, and
    /// the incoming one's share (1 when settled).
    #[inline]
    fn step(&mut self) -> (u8, u8, f64) {
        if self.left == 0 {
            return (self.cur, self.cur, 1.0);
        }
        self.left -= 1;
        let g = 1.0 - f64::from(self.left) / f64::from(self.len);
        let out = (self.old, self.cur, g);
        if self.left == 0 {
            self.old = self.cur;
            if let Some(p) = self.pending.take() {
                if p != self.cur {
                    self.cur = p;
                    self.left = self.len;
                }
            }
        }
        out
    }
}

/// A delay in frames gliding linearly, in `f64`, to a target; the
/// glide's last frame lands exactly on it.
#[derive(Debug, Clone, Copy)]
struct Glide {
    start: f64,
    target: f64,
    frames: u32,
    done: u32,
    current: f64,
}

impl Glide {
    fn new(v: f64) -> Self {
        Self {
            start: v,
            target: v,
            frames: 0,
            done: 0,
            current: v,
        }
    }

    /// Glides from where it is to `v` at [`GLIDE_RATE`] (whole frames,
    /// rounded up, so never faster). The target already set changes
    /// nothing.
    fn set_target(&mut self, v: f64) {
        if !v.is_finite() || v == self.target {
            return;
        }
        let len = ((v - self.current).abs() / GLIDE_RATE)
            .ceil()
            .clamp(1.0, f64::from(u32::MAX));
        self.target = v;
        self.start = self.current;
        self.frames = len as u32;
        self.done = 0;
    }

    #[inline]
    fn next(&mut self) -> f64 {
        if self.done < self.frames {
            self.done += 1;
            if self.done == self.frames {
                *self = Self::new(self.target);
            } else {
                self.current = self.start
                    + (self.target - self.start) * f64::from(self.done) / f64::from(self.frames);
            }
        }
        self.current
    }
}

/// One side's modulated delay (the chorus's or the flanger's).
#[derive(Debug, Clone, Default)]
struct ModDelay {
    line: DelayLine,
}

impl ModDelay {
    /// Reads `d` frames back, then writes `x` plus the read times `fb`.
    /// Returns the read.
    #[inline]
    fn run(&mut self, x: f64, d: f64, fb: f64) -> f64 {
        // Read before writing: delay d is the sample written d frames
        // ago, d − 1 writes back.
        let y = f64::from(self.line.read_frac_cubic(d.max(MIN_READ) - 1.0));
        self.line.write(flush(x + fb * y) as f32);
        y
    }
}

/// One side's phaser: twelve lattice all-passes and the fed-back output.
#[derive(Debug, Clone, Copy, Default)]
struct Phaser {
    state: [f64; MAX_STAGES],
    fed: f64,
}

impl Phaser {
    /// Runs `x` (plus the fed-back output times `fb`) through every
    /// all-pass with coefficient `k` (`c = √(1 − k²)`), and returns the
    /// outputs after `taps.0` and `taps.1` all-passes.
    #[inline]
    fn run(&mut self, x: f64, k: f64, c: f64, fb: f64, taps: (usize, usize)) -> (f64, f64) {
        let mut y = x + fb * self.fed;
        let (mut a, mut b) = (0.0, 0.0);
        for (i, s) in self.state.iter_mut().enumerate() {
            // An orthogonal rotation of (input, state): lossless for any
            // k, so a moving corner cannot pump energy in.
            let out = k * y + c * *s;
            *s = flush(c * y - k * *s);
            y = out;
            if i + 1 == taps.0 {
                a = y;
            }
            if i + 1 == taps.1 {
                b = y;
            }
        }
        (a, b)
    }

    fn clear(&mut self) {
        *self = Self::default();
    }
}

/// The `modulation` effect.
pub(crate) struct Modulation {
    values: [f64; 11],
    sr: f64,
    /// The tempo of the last block.
    bpm: f64,
    /// Frames in a 20 ms glide.
    ramp_frames: u32,
    /// The first block since `reset` lands on its rate at once.
    fresh: bool,
    mode: Switch,
    stages: Switch,
    /// The LFO's phase, 0..1.
    lfo: f64,
    rate: LogRamp,
    /// Depth, 0…1.
    depth: Ramp,
    /// Delay, in frames.
    delay: Glide,
    /// Feedback, −0.95…0.95.
    feedback: Ramp,
    centre: LogRamp,
    /// The right side's lead, in cycles (0…0.5).
    spread: Ramp,
    /// Mix, 0…1.
    mix: Ramp,
    chorus: [ModDelay; 2],
    flanger: [ModDelay; 2],
    phaser: [Phaser; 2],
}

impl Modulation {
    pub(crate) fn new() -> Self {
        let mut values = [0.0; 11];
        for (v, p) in values.iter_mut().zip(PARAMS.iter()) {
            *v = p.default;
        }
        let at = |i: usize| values.get(i).copied().unwrap_or(0.0);
        let sr = 48_000.0;
        let mut m = Self {
            values,
            sr,
            bpm: DEFAULT_BPM,
            ramp_frames: frames(0.02, sr),
            fresh: true,
            mode: Switch::new(0, frames(0.01, sr)),
            stages: Switch::new(0, frames(0.01, sr)),
            lfo: 0.0,
            rate: LogRamp::new(at(RATE)),
            depth: Ramp::new((at(DEPTH) / 100.0) as f32),
            delay: Glide::new(at(DELAY) * 0.001 * sr),
            feedback: Ramp::new((at(FEEDBACK) / 100.0) as f32),
            centre: LogRamp::new(at(CENTRE)),
            spread: Ramp::new((at(SPREAD) / 200.0) as f32),
            mix: Ramp::new((at(MIX) / 100.0) as f32),
            chorus: Default::default(),
            flanger: Default::default(),
            phaser: [Phaser::default(); 2],
        };
        m.land_switches();
        m
    }

    fn value(&self, index: usize) -> f64 {
        self.values.get(index).copied().unwrap_or(0.0)
    }

    fn choice(&self, index: usize) -> u8 {
        self.value(index).round().max(0.0) as u8
    }

    /// The LFO rate the settings and the tempo ask for, in Hz.
    fn wanted_rate(&self) -> f64 {
        if self.value(SYNC) >= 0.5 {
            let quarters = DIVISIONS
                .get(self.choice(DIVISION) as usize)
                .map_or(4.0, |d| d.1);
            (self.bpm / 60.0 / quarters).clamp(MIN_HZ, MAX_HZ)
        } else {
            self.value(RATE)
        }
    }

    fn land_switches(&mut self) {
        let (mode, stages) = (self.choice(MODE), self.choice(STAGES));
        self.mode.land(mode);
        self.stages.land(stages);
    }

    /// The delay the Delay parameter asks for, in frames.
    fn wanted_delay(&self) -> f64 {
        self.value(DELAY) * 0.001 * self.sr
    }
}

impl Effect for Modulation {
    fn descriptor(&self) -> &'static UnitDescriptor {
        &DESCRIPTOR
    }

    fn prepare(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr = sane_sr(sample_rate);
        self.sr = sr;
        self.ramp_frames = frames(0.02, sr);
        let fade = frames(0.01, sr);
        self.mode = Switch::new(0, fade);
        self.stages = Switch::new(0, fade);
        self.land_switches();
        let len = ((MAX_DELAY_MS + CHORUS_SWEEP_MS) * 0.001 * sr).ceil() as usize + 8;
        for d in self.chorus.iter_mut().chain(self.flanger.iter_mut()) {
            d.line = DelayLine::new(len);
        }
        self.delay = Glide::new(self.wanted_delay());
    }

    fn reset(&mut self) {
        self.fresh = true;
        self.lfo = 0.0;
        for d in self.chorus.iter_mut().chain(self.flanger.iter_mut()) {
            d.line.clear();
        }
        self.phaser.iter_mut().for_each(Phaser::clear);
        for r in [
            &mut self.depth,
            &mut self.feedback,
            &mut self.spread,
            &mut self.mix,
        ] {
            r.settle();
        }
        self.rate.settle();
        self.centre.settle();
        self.delay = Glide::new(self.wanted_delay());
        self.land_switches();
    }

    fn set_param(&mut self, index: usize, plain: f64) {
        let (Some(spec), Some(slot)) = (PARAMS.get(index), self.values.get_mut(index)) else {
            return;
        };
        let v = sanitize_param(spec, plain);
        *slot = v;
        let fast = self.ramp_frames;
        match index {
            MODE => {
                let m = self.choice(MODE);
                self.mode.request(m);
            }
            STAGES => {
                let s = self.choice(STAGES);
                self.stages.request(s);
            }
            RATE | SYNC | DIVISION => {
                let r = self.wanted_rate();
                self.rate.set_target(r, fast);
            }
            DEPTH => self.depth.set_target((v / 100.0) as f32, fast),
            DELAY => {
                let d = self.wanted_delay();
                self.delay.set_target(d);
            }
            FEEDBACK => self.feedback.set_target((v / 100.0) as f32, fast),
            CENTRE => self.centre.set_target(v, fast),
            SPREAD => self.spread.set_target((v / 200.0) as f32, fast),
            MIX => self.mix.set_target((v / 100.0) as f32, fast),
            _ => {}
        }
    }

    fn process(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        _key: Option<(&[f32], &[f32])>,
        transport: &Transport,
    ) {
        // The tempo, once per block.
        self.bpm = sane_bpm(transport.tempo_bpm);
        let want = self.wanted_rate();
        self.rate.set_target(want, self.ramp_frames);
        if self.fresh {
            self.fresh = false;
            self.rate.settle();
        }
        let sr = self.sr;
        let ms = sr * 0.001;
        let nyquist_ish = 0.45 * sr;
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            let x = [sanitize_sample(*l), sanitize_sample(*r)];
            // The LFO at this frame, then on by this frame's rate.
            let lead = f64::from(self.spread.next());
            let mut phase_r = self.lfo + lead;
            if phase_r >= 1.0 {
                phase_r -= 1.0;
            }
            let sines = [(self.lfo * TAU).sin(), (phase_r * TAU).sin()];
            self.lfo += self.rate.next() / sr;
            if self.lfo >= 1.0 {
                self.lfo -= 1.0;
            }
            let depth = f64::from(self.depth.next());
            let base = self.delay.next();
            let fb = f64::from(self.feedback.next());
            let centre = self.centre.next();
            let (old_mode, new_mode, gm) = self.mode.step();
            let (old_st, new_st, gs) = self.stages.step();
            let taps = (
                STAGE_COUNTS.get(usize::from(old_st)).copied().unwrap_or(6),
                STAGE_COUNTS.get(usize::from(new_st)).copied().unwrap_or(6),
            );
            let mut wet = [0.0f64; 2];
            for (side, w) in wet.iter_mut().enumerate() {
                let (Some(&s), Some(&xs), Some(ch), Some(fl), Some(ph)) = (
                    sines.get(side),
                    x.get(side),
                    self.chorus.get_mut(side),
                    self.flanger.get_mut(side),
                    self.phaser.get_mut(side),
                ) else {
                    continue;
                };
                let xs = f64::from(xs);
                let chorus = ch.run(
                    xs,
                    base + depth * CHORUS_SWEEP_MS * ms * 0.5 * (1.0 + s),
                    fb,
                );
                let flanger = fl.run(xs, base * (1.0 - depth * 0.5 * (1.0 - s)), fb);
                let f = (centre * (PHASER_OCTAVES * depth * s).exp2()).clamp(20.0, nyquist_ish);
                let t = (PI * f / sr).tan();
                let k = (t - 1.0) / (t + 1.0);
                let c = (1.0 - k * k).max(0.0).sqrt();
                let (a, b) = ph.run(xs, k, c, fb, taps);
                let phaser = if gs >= 1.0 { b } else { a + (b - a) * gs };
                ph.fed = flush(phaser);
                let pick = |m: u8| match m {
                    CHORUS => chorus,
                    FLANGER => flanger,
                    PHASER => phaser,
                    _ => chorus,
                };
                let y = pick(new_mode);
                *w = if gm >= 1.0 {
                    y
                } else {
                    let o = pick(old_mode);
                    o + (y - o) * gm
                };
            }
            let m = f64::from(self.mix.next());
            for ((s, dry), wet) in [l, r].into_iter().zip(x).zip(wet) {
                *s = if m == 0.0 {
                    // The dry path alone: a bit-exact null.
                    dry
                } else if m == 1.0 {
                    sanitize_sample(wet as f32)
                } else {
                    sanitize_sample((f64::from(dry) * (1.0 - m) + wet * m) as f32)
                };
            }
        }
    }

    fn latency(&self) -> u32 {
        0
    }
}
