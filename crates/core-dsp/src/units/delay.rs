// Ported from MIT-licensed code; see scripts/licence-texts/dsp-port-a/SOURCE.
//! `delay`: a feedback delay with tempo sync, ping-pong, cuts in the loop
//! and modulation (plug-in suite spec §11.3, §13). Each side has its own
//! line, 4.0 s long (plus the modulation's 5 ms), sized in `prepare`.
//!
//! - **Time.** With Sync on, the time is `60/bpm · quarters` of the
//!   Division, clamped to 4.0 s; the tempo comes with each block
//!   ([`Transport::tempo_bpm`]), and a missing one reads as 120 bpm. With
//!   Sync off it is the Time parameter. A change of the time (tempo,
//!   Division, Time or Sync) of up to 0.25 s glides, like tape: the time
//!   moves at 0.5 s per second, so the read head runs at 0.5× to 1.5×
//!   speed, never backwards, and the glide takes |change| / 0.5 (at most
//!   500 ms). A larger change crossfades over 30 ms from the old read
//!   position to the new one. The first block after `reset` lands on its
//!   time at once.
//! - **The loop.** Each echo is the line's read (cubic Hermite, so a whole
//!   delay is exact). The feedback path runs it through the Low Cut
//!   (12 dB/oct Butterworth) and High Cut (one-pole) before it is written
//!   back: the first echo is the input itself, and each repeat is thinner
//!   and darker. Neither cut ever boosts, so the loop's gain is at most the
//!   feedback (95 %), and the loop is stable at every setting.
//! - **Ping-pong.** The input, summed to mono, goes into the left line; the
//!   left's feedback goes into the right line and the right's into the
//!   left. Turning it on or off crossfades the lines' inputs over 10 ms (the
//!   lines keep their contents); a second switch on the same frame keeps
//!   the routing that was playing, and one during the fade turns it
//!   around where it stands.
//! - **Modulation.** A sine LFO adds 0…5 ms to the time (Mod Depth), the
//!   right side a quarter cycle after the left.
//! - **Mix:** `dry·(1−m) + wet·m`; Mix 0 is the input bit for bit.
//!
//! Smoothing (spec §10): Feedback, Mix and Mod Depth glide linearly over
//! 20 ms; the cuts and Mod Rate glide over 20 ms evenly in their logarithm,
//! the cuts redesigned every 16 frames of a sample counter that runs since
//! `reset`, so any split of the same input and events gives the same
//! output.
//!
//! Tail: the fed-back value and the filters' states are flushed to 0 below
//! 1e-15 each sample, so after the input stops the lines fill with exact
//! zeros: no denormals, and the output reaches 0.0.

use std::f64::consts::{FRAC_1_SQRT_2, TAU};

use crate::dsp::{Biquad, Coeffs, DelayLine, FilterKind, LogRamp, Ramp, flush, sanitize_sample};
use crate::sanitize_param;
use crate::{Category, Effect, ParamSpec, Preset, Taper, Transport, Unit, UnitDescriptor};

/// The divisions of Sync's time, with their length in quarter notes
/// (spec §11.3). The texts are the Division parameter's choices.
pub const DIVISIONS: [(&str, f64); 14] = [
    ("1/32", 0.125),
    ("1/16 triplet", 1.0 / 6.0),
    ("1/16", 0.25),
    ("1/16 dotted", 0.375),
    ("1/8 triplet", 1.0 / 3.0),
    ("1/8", 0.5),
    ("1/8 dotted", 0.75),
    ("1/4 triplet", 2.0 / 3.0),
    ("1/4", 1.0),
    ("1/4 dotted", 1.5),
    ("1/2 triplet", 4.0 / 3.0),
    ("1/2", 2.0),
    ("1/2 dotted", 3.0),
    ("1/1", 4.0),
];

/// The Division parameter's choices: the texts of [`DIVISIONS`] (the
/// Modulation unit's Division shares them).
pub(crate) const DIVISION_NAMES: &[&str] = &[
    "1/32",
    "1/16 triplet",
    "1/16",
    "1/16 dotted",
    "1/8 triplet",
    "1/8",
    "1/8 dotted",
    "1/4 triplet",
    "1/4",
    "1/4 dotted",
    "1/2 triplet",
    "1/2",
    "1/2 dotted",
    "1/1",
];

const OFF_ON: &[&str] = &["Off", "On"];

/// The longest delay time, the memory's length.
const MAX_SECS: f64 = 4.0;
/// The shortest delay time (the Time parameter's minimum).
const MIN_SECS: f64 = 0.001;
/// The time the modulation adds at Mod Depth 100.
const MOD_DEPTH_MS: f64 = 5.0;
/// The tempo when the host gives none.
const DEFAULT_BPM: f64 = 120.0;
/// How fast a glide moves the time, in seconds per second: the read head
/// runs at 1 ± this speed.
const GLIDE_RATE: f64 = 0.5;
/// The largest time change that glides, in seconds (a 500 ms glide); a
/// larger one crossfades between the two read positions.
const MAX_GLIDE_SECS: f64 = 0.25;
/// The right side's LFO phase lead, in cycles.
const RIGHT_PHASE: f64 = 0.25;

/// Frames between coefficient updates while a cut glides.
const UPDATE_EVERY: u64 = 16;

/// The descriptor's `max_gain_db`. The loop's gain is at most the largest
/// feedback, 0.95 (the cuts never boost), so a steady sine whose repeats
/// line up gains at most 1 / (1 − 0.95): 26.0 dB. Ping-pong's two-line
/// loop gains less (1 / (1 − 0.95²)). Rounded up.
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
        module: "Delay",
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
) -> ParamSpec {
    ParamSpec {
        id,
        name,
        module: "Delay",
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

static PARAMS: [ParamSpec; 10] = [
    choice(1, "Sync", OFF_ON, 1.0),
    choice(2, "Division", DIVISION_NAMES, 8.0),
    param(3, "Time", (1.0, 4000.0, 375.0), Taper::Log, Unit::Ms),
    param(
        4,
        "Feedback",
        (0.0, 95.0, 35.0),
        Taper::Linear,
        Unit::Percent,
    ),
    param(5, "Mix", (0.0, 100.0, 25.0), Taper::Linear, Unit::Percent),
    choice(6, "Ping-Pong", OFF_ON, 0.0),
    param(7, "Low Cut", (20.0, 2000.0, 80.0), Taper::Log, Unit::Hz),
    param(
        8,
        "High Cut",
        (1000.0, 20_000.0, 8000.0),
        Taper::Log,
        Unit::Hz,
    ),
    param(9, "Mod Rate", (0.05, 5.0, 0.5), Taper::Log, Unit::Hz),
    param(
        10,
        "Mod Depth",
        (0.0, 100.0, 0.0),
        Taper::Linear,
        Unit::Percent,
    ),
];

// Parameter indices (position in PARAMS, id − 1).
const SYNC: usize = 0;
const DIVISION: usize = 1;
const TIME: usize = 2;
const FEEDBACK: usize = 3;
const MIX: usize = 4;
const PING_PONG: usize = 5;
const LOW_CUT: usize = 6;
const HIGH_CUT: usize = 7;
const MOD_RATE: usize = 8;
const MOD_DEPTH: usize = 9;

const OFF: f64 = 0.0;
const ON: f64 = 1.0;

static PRESETS: [Preset; 6] = [
    Preset {
        name: "Slapback",
        values: &[(1, OFF), (3, 110.0), (4, 10.0), (5, 25.0)],
    },
    Preset {
        name: "Quarter",
        values: &[(1, ON), (2, 8.0), (4, 35.0)],
    },
    Preset {
        name: "Dotted Eighth",
        values: &[(1, ON), (2, 6.0), (4, 40.0)],
    },
    Preset {
        name: "Ping-Pong Eighths",
        values: &[(1, ON), (2, 5.0), (6, ON)],
    },
    Preset {
        name: "Tape Echo",
        values: &[
            (1, OFF),
            (3, 320.0),
            (4, 50.0),
            (7, 150.0),
            (8, 3500.0),
            (9, 0.4),
            (10, 30.0),
        ],
    },
    Preset {
        name: "Long Throw",
        values: &[(1, ON), (2, 11.0), (4, 55.0), (5, 20.0)],
    },
];

/// The unit's description.
pub(crate) static DESCRIPTOR: UnitDescriptor = UnitDescriptor {
    id: "delay",
    name: "Delay",
    category: Category::Delay,
    params: &PARAMS,
    presets: &PRESETS,
    key_input: false,
    state_version: 1,
    // The loop's steady-state bound at 95 % feedback;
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

/// A delay time in frames gliding linearly, in `f64`, to a target; the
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

    /// Glides from where it is to `v` over `frames` frames. The target
    /// already set changes nothing.
    fn set_target(&mut self, v: f64, frames: u32) {
        if !v.is_finite() || v == self.target {
            return;
        }
        self.target = v;
        self.start = self.current;
        self.frames = frames.max(1);
        self.done = 0;
    }

    /// Lands on `v` at once.
    fn jump(&mut self, v: f64) {
        if v.is_finite() {
            *self = Self::new(v);
        }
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

/// One side's feedback filters: the Low Cut, then the High Cut.
#[derive(Debug, Clone, Copy, Default)]
struct Cuts {
    low: Biquad,
    /// The High Cut's one-pole state.
    high: f64,
}

impl Cuts {
    #[inline]
    fn run(&mut self, x: f64, pole: f64) -> f64 {
        let v = self.low.process_sample(x);
        self.high = flush(v + (self.high - v) * pole);
        self.high
    }

    fn clear(&mut self) {
        self.low.reset();
        self.high = 0.0;
    }
}

/// What each line is fed, for one routing.
#[inline]
fn route(ping_pong: bool, x: [f64; 2], fb: [f64; 2]) -> [f64; 2] {
    let [xl, xr] = x;
    let [fl, fr] = fb;
    if ping_pong {
        [0.5 * (xl + xr) + fr, fl]
    } else {
        [xl + fl, xr + fr]
    }
}

/// The `delay` effect.
pub(crate) struct Delay {
    values: [f64; 10],
    sr: f64,
    /// The tempo of the last block.
    bpm: f64,
    /// Frames in a 20 ms glide (gains, filters).
    ramp_frames: u32,
    /// Frames in a time crossfade (30 ms).
    jump_len: u32,
    /// Frames of the time crossfade still to run.
    jump_left: u32,
    /// The read position fading out in a time crossfade, in frames.
    old_time: f64,
    /// The time as it was when the crossfade started (a second change on
    /// that frame starts over from it).
    before: Glide,
    /// A time asked for during a crossfade, taken when it ends.
    pending: Option<f64>,
    /// Frames since `reset`; cut redesigns fall on its multiples of
    /// [`UPDATE_EVERY`].
    clock: u64,
    /// The first block since `reset` lands on its time at once.
    fresh: bool,
    lines: [DelayLine; 2],
    cuts: [Cuts; 2],
    /// The High Cut's pole.
    pole: f64,
    /// The routing that was playing before a switch (the one fading out).
    old_pp: bool,
    /// The routing asked for (playing, or fading in).
    pp: bool,
    /// Frames of the routing crossfade still to run.
    fade_left: u32,
    /// Frames in a crossfade (10 ms).
    fade_len: u32,
    /// The LFO's phase, 0..1.
    lfo: f64,
    /// The base delay time, in frames (the read position fading in
    /// during a time crossfade).
    time: Glide,
    /// Feedback, 0…0.95.
    feedback: Ramp,
    /// Mix, 0…1.
    mix: Ramp,
    /// The modulation's reach, in ms.
    depth: Ramp,
    rate: LogRamp,
    low_cut: LogRamp,
    high_cut: LogRamp,
    cuts_pending: bool,
}

impl Delay {
    pub(crate) fn new() -> Self {
        let mut values = [0.0; 10];
        for (v, p) in values.iter_mut().zip(PARAMS.iter()) {
            *v = p.default;
        }
        let at = |i: usize| values.get(i).copied().unwrap_or(0.0);
        let mut d = Self {
            values,
            sr: 48_000.0,
            bpm: DEFAULT_BPM,
            ramp_frames: 960,
            jump_len: 1440,
            jump_left: 0,
            old_time: 0.0,
            before: Glide::new(0.0),
            pending: None,
            clock: 0,
            fresh: true,
            lines: Default::default(),
            cuts: [Cuts::default(); 2],
            pole: 0.0,
            old_pp: at(PING_PONG) >= 0.5,
            pp: at(PING_PONG) >= 0.5,
            fade_left: 0,
            fade_len: 480,
            lfo: 0.0,
            time: Glide::new(0.0),
            feedback: Ramp::new((at(FEEDBACK) / 100.0) as f32),
            mix: Ramp::new((at(MIX) / 100.0) as f32),
            depth: Ramp::new((at(MOD_DEPTH) / 100.0 * MOD_DEPTH_MS) as f32),
            rate: LogRamp::new(at(MOD_RATE)),
            low_cut: LogRamp::new(at(LOW_CUT)),
            high_cut: LogRamp::new(at(HIGH_CUT)),
            cuts_pending: false,
        };
        d.time = Glide::new(d.wanted_frames());
        d.design_cuts();
        d
    }

    fn value(&self, index: usize) -> f64 {
        self.values.get(index).copied().unwrap_or(0.0)
    }

    /// The delay time the settings and the tempo ask for, in frames.
    fn wanted_frames(&self) -> f64 {
        let secs = if self.value(SYNC) >= 0.5 {
            let quarters = DIVISIONS
                .get(self.value(DIVISION) as usize)
                .map_or(1.0, |d| d.1);
            60.0 / self.bpm * quarters
        } else {
            self.value(TIME) * 0.001
        };
        secs.clamp(MIN_SECS, MAX_SECS) * self.sr
    }

    /// Moves the time to what the settings and the tempo ask for.
    fn retime(&mut self) {
        let want = self.wanted_frames();
        self.move_time(want);
    }

    /// Moves the time to `want` frames. Up to [`MAX_GLIDE_SECS`] from
    /// where the read is, it glides at [`GLIDE_RATE`] (a tempo change, a
    /// tweak): the pitch bends between 0.5× and 1.5×, never backwards.
    /// Further, the glide would drag on, so the output crossfades over
    /// 30 ms from the old read position to the new one instead. A second
    /// change on the frame a crossfade starts decides afresh from the
    /// position that was playing; a change during a crossfade waits for it
    /// to end.
    fn move_time(&mut self, want: f64) {
        if !want.is_finite() {
            return;
        }
        if self.jump_left > 0 {
            if self.jump_left < self.jump_len {
                self.pending = (want != self.time.target).then_some(want);
                return;
            }
            // Not a frame of the crossfade has run: the old position still
            // plays, so decide again as if the first change never came.
            self.jump_left = 0;
            self.time = self.before;
        }
        if want == self.time.target {
            return;
        }
        let at = self.time.current;
        let change = (want - at).abs();
        if change <= MAX_GLIDE_SECS * self.sr {
            // Whole frames, rounded up: never faster than the rate.
            let len = (change / GLIDE_RATE).ceil().clamp(1.0, f64::from(u32::MAX));
            self.time.set_target(want, len as u32);
        } else {
            self.before = self.time;
            self.old_time = at;
            self.time = Glide::new(want);
            self.jump_left = self.jump_len;
        }
    }

    /// Lands the time on what is asked for at once, ending any crossfade.
    fn land_time(&mut self) {
        self.jump_left = 0;
        self.pending = None;
        self.time.jump(self.wanted_frames());
    }

    fn design_cuts(&mut self) {
        let c = Coeffs::design(
            FilterKind::HighPass,
            self.low_cut.value(),
            FRAC_1_SQRT_2,
            0.0,
            self.sr,
        );
        for cut in &mut self.cuts {
            cut.low.coeffs = c;
        }
        let fc = self.high_cut.value().min(0.49 * self.sr);
        self.pole = (-TAU * fc / self.sr).exp();
        self.cuts_pending = false;
    }

    /// Turns ping-pong on or off at this frame. A second switch on the
    /// same frame keeps the routing that was playing (and back to it means
    /// no fade at all); a switch during a fade turns the fade around where
    /// it stands.
    fn switch(&mut self, on: bool) {
        if on == self.pp {
            return;
        }
        if self.fade_left == self.fade_len {
            // Not a frame of the fade has run: the old routing still plays.
            self.pp = on;
            if on == self.old_pp {
                self.fade_left = 0;
            }
        } else if self.fade_left > 0 {
            // Mid-fade: back to the routing fading out, from where it is.
            self.old_pp = self.pp;
            self.pp = on;
            self.fade_left = self.fade_len - self.fade_left;
        } else {
            self.old_pp = self.pp;
            self.pp = on;
            self.fade_left = self.fade_len;
        }
    }

    /// Advances the glides one frame, and redesigns on update frames.
    #[inline]
    fn tick(&mut self) {
        if !self.low_cut.is_settled() {
            self.low_cut.next();
            self.cuts_pending = true;
        }
        if !self.high_cut.is_settled() {
            self.high_cut.next();
            self.cuts_pending = true;
        }
        if self.clock % UPDATE_EVERY == 0 && self.cuts_pending {
            self.design_cuts();
        }
        self.clock = self.clock.wrapping_add(1);
    }

    /// What the lines are fed this frame, through any routing crossfade.
    #[inline]
    fn feed(&mut self, x: [f64; 2], fb: [f64; 2]) -> [f64; 2] {
        let new = route(self.pp, x, fb);
        if self.fade_left == 0 {
            return new;
        }
        self.fade_left -= 1;
        let g = 1.0 - f64::from(self.fade_left) / f64::from(self.fade_len.max(1));
        let old = route(self.old_pp, x, fb);
        let [ol, or] = old;
        let [nl, nr] = new;
        [ol + (nl - ol) * g, or + (nr - or) * g]
    }
}

impl Effect for Delay {
    fn descriptor(&self) -> &'static UnitDescriptor {
        &DESCRIPTOR
    }

    fn prepare(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr = sane_sr(sample_rate);
        self.sr = sr;
        self.ramp_frames = frames(0.02, sr);
        self.jump_len = frames(0.03, sr);
        self.fade_len = frames(0.01, sr);
        self.fade_left = 0;
        let len = (MAX_SECS * sr + MOD_DEPTH_MS * 0.001 * sr).ceil() as usize + 4;
        self.lines = [DelayLine::new(len), DelayLine::new(len)];
        self.land_time();
        self.design_cuts();
    }

    fn reset(&mut self) {
        self.clock = 0;
        self.lfo = 0.0;
        self.fresh = true;
        self.lines.iter_mut().for_each(DelayLine::clear);
        self.cuts.iter_mut().for_each(Cuts::clear);
        self.old_pp = self.pp;
        self.fade_left = 0;
        for r in [&mut self.feedback, &mut self.mix, &mut self.depth] {
            r.settle();
        }
        self.rate.settle();
        self.low_cut.settle();
        self.high_cut.settle();
        self.land_time();
        self.design_cuts();
    }

    fn set_param(&mut self, index: usize, plain: f64) {
        let (Some(spec), Some(slot)) = (PARAMS.get(index), self.values.get_mut(index)) else {
            return;
        };
        let v = sanitize_param(spec, plain);
        *slot = v;
        let fast = self.ramp_frames;
        match index {
            SYNC | DIVISION | TIME => self.retime(),
            FEEDBACK => self.feedback.set_target((v / 100.0) as f32, fast),
            MIX => self.mix.set_target((v / 100.0) as f32, fast),
            PING_PONG => self.switch(v >= 0.5),
            LOW_CUT => self.low_cut.set_target(v, fast),
            HIGH_CUT => self.high_cut.set_target(v, fast),
            MOD_RATE => self.rate.set_target(v, fast),
            MOD_DEPTH => self
                .depth
                .set_target((v / 100.0 * MOD_DEPTH_MS) as f32, fast),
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
        self.bpm = sane_bpm(transport.tempo_bpm);
        if self.fresh {
            self.fresh = false;
            self.land_time();
        } else {
            self.retime();
        }
        let ms = self.sr * 0.001;
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            let x = [sanitize_sample(*l), sanitize_sample(*r)];
            self.tick();
            let base = self.time.next();
            let depth = f64::from(self.depth.next()) * ms;
            self.lfo += self.rate.next() / self.sr;
            if self.lfo >= 1.0 {
                self.lfo -= 1.0;
            }
            // Read before writing: delay d is the sample written d frames
            // ago, d − 1 writes back.
            // During a time crossfade, the old position's share.
            let old = if self.jump_left > 0 {
                self.jump_left -= 1;
                Some(f64::from(self.jump_left) / f64::from(self.jump_len.max(1)))
            } else {
                None
            };
            let mut y = [0.0f64; 2];
            for (side, (out, line)) in y.iter_mut().zip(&self.lines).enumerate() {
                let m = if depth == 0.0 {
                    0.0
                } else {
                    let phase = self.lfo + if side == 1 { RIGHT_PHASE } else { 0.0 };
                    depth * 0.5 * (1.0 + (phase * TAU).sin())
                };
                let new = f64::from(line.read_frac_cubic(base + m - 1.0));
                *out = match old {
                    Some(k) => {
                        let was = f64::from(line.read_frac_cubic(self.old_time + m - 1.0));
                        new + (was - new) * k
                    }
                    None => new,
                };
            }
            if old.is_some() && self.jump_left == 0 {
                if let Some(p) = self.pending.take() {
                    self.move_time(p);
                }
            }
            let g = f64::from(self.feedback.next());
            let pole = self.pole;
            let mut fb = [0.0f64; 2];
            for ((f, cut), &v) in fb.iter_mut().zip(&mut self.cuts).zip(&y) {
                *f = flush(g * cut.run(v, pole));
            }
            let w = self.feed([f64::from(x[0]), f64::from(x[1])], fb);
            for (line, v) in self.lines.iter_mut().zip(w) {
                line.write(v as f32);
            }
            let m = f64::from(self.mix.next());
            for ((s, dry), wet) in [l, r].into_iter().zip(x).zip(y) {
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
