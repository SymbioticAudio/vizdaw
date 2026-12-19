// Ported from MIT-licensed code; see scripts/licence-texts/dsp-port-a/SOURCE.
//! `utility`: gain, balance, width, mono, polarity, swap, mid/side
//! selection and a DC filter (plug-in suite spec §11.4, plan Task 12).
//!
//! The stages run in this order, and a stage at its neutral value is
//! skipped, so the defaults are a bit-exact null:
//!
//! 1. Swap. 2. Invert. 3. Channel Mode (Mid Only `L = R = (L+R)/2`; Side
//!    Only `L = (L−R)/2`, `R = −L`). 4. Width (`S ·= w/100`). 5. Mono.
//! 6. Balance (unity at centre: with `θ = (b/100+1)·π/4`, `L·min(1, √2·cos θ)`
//!    and `R·min(1, √2·sin θ)`; not the mixer's constant-power pan).
//! 7. Gain. 8. DC filter (a one-pole high-pass at 5 Hz).
//!
//! Smoothing (spec §10): Gain, Balance and Width glide linearly over 20 ms.
//! The structural switches (Swap, both Inverts, Channel Mode and Mono)
//! crossfade over 10 ms between the old and the new arrangement of stages
//! 1–5, so none of them clicks. A second change on the frame a crossfade
//! starts decides afresh from the arrangement that was playing (a preset
//! load that flips a switch and flips it back changes nothing), and a
//! change during a crossfade waits for it to end. The DC filter always
//! runs, so its state is warm; switching it crossfades the output between
//! the input and the filtered signal over 10 ms.

use std::f64::consts::{FRAC_PI_4, SQRT_2, TAU};

use crate::dsp::{Ramp, flush, sanitize_sample};
use crate::sanitize_param;
use crate::{Category, Effect, ParamSpec, Preset, Taper, Transport, Unit, UnitDescriptor};

const OFF_ON: &[&str] = &["Off", "On"];
const MODES: &[&str] = &["Stereo", "Mid Only", "Side Only"];

/// The DC filter's corner, in Hz.
const DC_HZ: f64 = 5.0;

/// The descriptor's `max_gain_db`: Gain +24 dB, Width 200 % (`L = 1.5·L −
/// 0.5·R`, up to ×2: +6 dB) and the DC filter (a one-pole high-pass whose
/// impulse response sums to 2 in magnitude: +6 dB on a full step). Balance
/// never boosts. 24 + 6 + 6.
const MAX_GAIN_DB: f32 = 36.0;

const fn param(id: u32, name: &'static str, range: (f64, f64, f64), unit: Unit) -> ParamSpec {
    ParamSpec {
        id,
        name,
        module: "Utility",
        min: range.0,
        max: range.1,
        default: range.2,
        taper: Taper::Linear,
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
        module: "Utility",
        min: 0.0,
        max: (choices.len() - 1) as f64,
        default: 0.0,
        taper: Taper::Linear,
        unit: Unit::None,
        choices,
        automatable: true,
        read_only: false,
        affects_latency: false,
    }
}

static PARAMS: [ParamSpec; 9] = [
    param(1, "Gain", (-60.0, 24.0, 0.0), Unit::Db),
    param(2, "Balance", (-100.0, 100.0, 0.0), Unit::Percent),
    param(3, "Width", (0.0, 200.0, 100.0), Unit::Percent),
    choice(4, "Mono", OFF_ON),
    choice(5, "Invert Left", OFF_ON),
    choice(6, "Invert Right", OFF_ON),
    choice(7, "Swap", OFF_ON),
    choice(8, "Channel Mode", MODES),
    choice(9, "DC Filter", OFF_ON),
];

// Parameter indices (position in PARAMS, id − 1).
const GAIN: usize = 0;
const BALANCE: usize = 1;
const WIDTH: usize = 2;
const MONO: usize = 3;
const INVERT_L: usize = 4;
const INVERT_R: usize = 5;
const SWAP: usize = 6;
const MODE: usize = 7;
const DC: usize = 8;

const ON: f64 = 1.0;

static PRESETS: [Preset; 7] = [
    Preset {
        name: "Mono",
        values: &[(4, ON)],
    },
    Preset {
        name: "Swap L/R",
        values: &[(7, ON)],
    },
    Preset {
        name: "Flip Polarity",
        values: &[(5, ON), (6, ON)],
    },
    Preset {
        name: "\u{2212}6 dB Pad",
        values: &[(1, -6.0)],
    },
    Preset {
        name: "Mid Only",
        values: &[(8, 1.0)],
    },
    Preset {
        name: "Side Only",
        values: &[(8, 2.0)],
    },
    Preset {
        name: "Wide",
        values: &[(3, 150.0)],
    },
];

/// The unit's description.
pub(crate) static DESCRIPTOR: UnitDescriptor = UnitDescriptor {
    id: "utility",
    name: "Utility",
    category: Category::Utility,
    params: &PARAMS,
    presets: &PRESETS,
    key_input: false,
    state_version: 1,
    // Gain + Width + the DC filter's step; `max_gain_bounds_the_measured_response`
    // checks it.
    max_gain_db: MAX_GAIN_DB,
};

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

/// The structural switches: how stages 1 to 3 and 5 arrange the signal.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Arrangement {
    swap: bool,
    invert_l: bool,
    invert_r: bool,
    /// 0 Stereo, 1 Mid Only, 2 Side Only.
    mode: u8,
    mono: bool,
}

impl Arrangement {
    /// Stages 1 to 5 for one frame; `w` is Width as a factor.
    #[inline]
    fn apply(&self, x: [f64; 2], w: f64) -> [f64; 2] {
        let [mut l, mut r] = x;
        if self.swap {
            std::mem::swap(&mut l, &mut r);
        }
        if self.invert_l {
            l = -l;
        }
        if self.invert_r {
            r = -r;
        }
        match self.mode {
            1 => {
                let m = (l + r) * 0.5;
                l = m;
                r = m;
            }
            2 => {
                let s = (l - r) * 0.5;
                l = s;
                r = -s;
            }
            _ => {}
        }
        if w != 1.0 {
            let m = (l + r) * 0.5;
            let s = (l - r) * 0.5 * w;
            l = m + s;
            r = m - s;
        }
        if self.mono {
            let m = (l + r) * 0.5;
            l = m;
            r = m;
        }
        [l, r]
    }
}

/// Balance's two gains for `b` percent.
fn balance_gains(b: f64) -> [f64; 2] {
    if b == 0.0 {
        return [1.0, 1.0];
    }
    let theta = (b / 100.0 + 1.0) * FRAC_PI_4;
    [
        (SQRT_2 * theta.cos()).min(1.0),
        (SQRT_2 * theta.sin()).min(1.0),
    ]
}

/// The `utility` effect.
pub(crate) struct Utility {
    values: [f64; 9],
    sr: f64,
    /// Frames in a 20 ms glide.
    ramp_frames: u32,
    /// Frames in a 10 ms crossfade.
    fade_len: u32,
    /// The arrangement fading out.
    old: Arrangement,
    /// The arrangement playing (or fading in).
    cur: Arrangement,
    /// Frames of the arrangement crossfade still to run.
    fade_left: u32,
    /// An arrangement asked for during a crossfade, taken when it ends.
    pending: Option<Arrangement>,
    gain: Ramp,
    /// Balance, in percent.
    balance: Ramp,
    balance_gains: [f64; 2],
    /// Width as a factor, 0…2.
    width: Ramp,
    /// The DC filter's share of the output, 0 or 1 gliding over 10 ms.
    dc_mix: Ramp,
    /// The DC filter's pole.
    dc_pole: f64,
    /// Per side: the last input and the last output.
    dc_state: [[f64; 2]; 2],
}

impl Utility {
    pub(crate) fn new() -> Self {
        let mut values = [0.0; 9];
        for (v, p) in values.iter_mut().zip(PARAMS.iter()) {
            *v = p.default;
        }
        let mut u = Self {
            values,
            sr: 48_000.0,
            ramp_frames: 960,
            fade_len: 480,
            old: Arrangement {
                swap: false,
                invert_l: false,
                invert_r: false,
                mode: 0,
                mono: false,
            },
            cur: Arrangement {
                swap: false,
                invert_l: false,
                invert_r: false,
                mode: 0,
                mono: false,
            },
            fade_left: 0,
            pending: None,
            gain: Ramp::new(1.0),
            balance: Ramp::new(0.0),
            balance_gains: [1.0, 1.0],
            width: Ramp::new(1.0),
            dc_mix: Ramp::new(0.0),
            dc_pole: 0.0,
            dc_state: [[0.0; 2]; 2],
        };
        u.cur = u.wanted();
        u.old = u.cur;
        u.design();
        u
    }

    fn value(&self, index: usize) -> f64 {
        self.values.get(index).copied().unwrap_or(0.0)
    }

    /// The arrangement the settings ask for.
    fn wanted(&self) -> Arrangement {
        Arrangement {
            swap: self.value(SWAP) >= 0.5,
            invert_l: self.value(INVERT_L) >= 0.5,
            invert_r: self.value(INVERT_R) >= 0.5,
            mode: self.value(MODE).round().clamp(0.0, 2.0) as u8,
            mono: self.value(MONO) >= 0.5,
        }
    }

    fn design(&mut self) {
        self.dc_pole = (-TAU * DC_HZ / self.sr).exp();
    }

    /// Moves to the arrangement the settings ask for. A second change on
    /// the frame a crossfade starts decides afresh from the arrangement
    /// that was playing (and back to it means no fade at all); a change
    /// during a crossfade waits for it to end.
    fn rearrange(&mut self) {
        let want = self.wanted();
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

    fn land_arrangement(&mut self) {
        self.cur = self.wanted();
        self.old = self.cur;
        self.fade_left = 0;
        self.pending = None;
    }
}

impl Effect for Utility {
    fn descriptor(&self) -> &'static UnitDescriptor {
        &DESCRIPTOR
    }

    fn prepare(&mut self, sample_rate: f64, _max_frames: usize) {
        self.sr = sane_sr(sample_rate);
        self.ramp_frames = frames(0.02, self.sr);
        self.fade_len = frames(0.01, self.sr);
        self.design();
        self.land_arrangement();
    }

    fn reset(&mut self) {
        self.gain.settle();
        self.balance.settle();
        self.width.settle();
        self.dc_mix.settle();
        self.balance_gains = balance_gains(f64::from(self.balance.value()));
        self.dc_state = [[0.0; 2]; 2];
        self.land_arrangement();
    }

    fn set_param(&mut self, index: usize, plain: f64) {
        let (Some(spec), Some(slot)) = (PARAMS.get(index), self.values.get_mut(index)) else {
            return;
        };
        let v = sanitize_param(spec, plain);
        *slot = v;
        let fast = self.ramp_frames;
        match index {
            GAIN => self.gain.set_target(db_to_gain(v), fast),
            BALANCE => self.balance.set_target(v as f32, fast),
            WIDTH => self.width.set_target((v / 100.0) as f32, fast),
            MONO | INVERT_L | INVERT_R | SWAP | MODE => self.rearrange(),
            DC => self
                .dc_mix
                .set_target(if v >= 0.5 { 1.0 } else { 0.0 }, self.fade_len),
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
            let x = [
                f64::from(sanitize_sample(*l)),
                f64::from(sanitize_sample(*r)),
            ];
            let w = f64::from(self.width.next());
            let mut y = self.cur.apply(x, w);
            if self.fade_left > 0 {
                self.fade_left -= 1;
                let g = 1.0 - f64::from(self.fade_left) / f64::from(self.fade_len.max(1));
                let o = self.old.apply(x, w);
                y = [o[0] + (y[0] - o[0]) * g, o[1] + (y[1] - o[1]) * g];
                if self.fade_left == 0 {
                    self.old = self.cur;
                    if let Some(p) = self.pending.take() {
                        if p != self.cur {
                            self.cur = p;
                            self.fade_left = self.fade_len;
                        }
                    }
                }
            }
            if !self.balance.is_settled() {
                self.balance_gains = balance_gains(f64::from(self.balance.next()));
            }
            if self.balance.value() != 0.0 || !self.balance.is_settled() {
                y = [y[0] * self.balance_gains[0], y[1] * self.balance_gains[1]];
            }
            let g = f64::from(self.gain.next());
            if g != 1.0 {
                y = [y[0] * g, y[1] * g];
            }
            // The filter runs whatever the switch says, so its state is
            // warm when it is switched on.
            let m = f64::from(self.dc_mix.next());
            let pole = self.dc_pole;
            for (side, v) in y.iter_mut().enumerate() {
                let Some([x1, y1]) = self.dc_state.get_mut(side) else {
                    continue;
                };
                let filtered = flush(*v - *x1 + pole * *y1);
                *x1 = *v;
                *y1 = filtered;
                if m == 1.0 {
                    *v = filtered;
                } else if m != 0.0 {
                    *v += (filtered - *v) * m;
                }
            }
            *l = sanitize_sample(y[0] as f32);
            *r = sanitize_sample(y[1] as f32);
        }
    }

    fn latency(&self) -> u32 {
        0
    }
}
