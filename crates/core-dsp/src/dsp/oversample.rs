//! A 2×/4× up/down oversampler for the Saturator (plug-in suite spec
//! §11.9). New code: the reference projects have no up/down oversampler.
//!
//! Each stage is a linear-phase 31-tap halfband FIR: a Kaiser-windowed
//! sinc (β 8.0) with its cut-off at a quarter of the stage's high rate,
//! from the true-peak prototype's design function. A halfband's taps at
//! even distances from the centre are zero, and its centre is ½, so each
//! stage runs as two polyphase branches:
//!
//! - **up:** the even output is `2·Σ h[2k]·x[n−k]` (16 taps), the odd one
//!   the input 7 frames back, exactly;
//! - **down:** each pair of high-rate samples gives `Σ h[2k]·v[2n−2k] +
//!   ½·v[2n−15]`.
//!
//! Each stage's even branch is scaled so its taps sum to ½, which gives
//! every branch, and the round trip, unity DC gain.
//!
//! 2× is one stage each way: 15 high-rate samples up plus 15 down, 15
//! frames. 4× is two: 15 at 2× and 15 at 4× each way, 22.5 frames, so
//! the 4× path is padded by 2 high-rate samples to 23 whole frames.
//!
//! Everything streams one frame at a time from fixed arrays: nothing
//! allocates after [`Oversampler::new`], and any block split gives the
//! same output.

use super::true_peak::kaiser_sinc;

/// Taps in each halfband stage.
pub const HALFBAND_TAPS: usize = 31;

/// The Kaiser window's shape.
const BETA: f64 = 8.0;

/// Non-zero taps off the centre: those at odd distances from it.
const SIDE: usize = HALFBAND_TAPS.div_ceil(2);

/// Half the taps of a stage: its delay in high-rate samples.
const HALF: usize = (HALFBAND_TAPS - 1) / 2;

/// The up branch's odd output is the input this many frames back.
const ODD_TAP: usize = HALF / 2;

/// The down stage's history: a power of two over the 31 taps.
const DOWN_LEN: usize = 32;

/// High-rate samples of padding in the 4× path.
const PAD_4X: usize = 2;

/// The latency, in frames, of the round trip at `factor` (1, 2 or 4;
/// others count as the nearest of those below them): 0, 15 or 23.
pub fn oversampling_latency(factor: usize) -> u32 {
    match sane_factor(factor) {
        1 => 0,
        // 15 high-rate samples each way at 2×.
        2 => (2 * HALF / 2) as u32,
        // 15 each way at 2× (15 frames) and at 4× (7.5), padded by 2 at 4×.
        _ => ((2 * HALF * 2 + 2 * HALF + PAD_4X) / 4) as u32,
    }
}

fn sane_factor(factor: usize) -> usize {
    match factor {
        0 | 1 => 1,
        2 | 3 => 2,
        _ => 4,
    }
}

/// One stage's taps at odd distances from the centre: `taps[k]` is
/// `h[2k]` (the centre is `h[15] = ½`).
#[derive(Debug, Clone, Copy)]
struct Halfband {
    taps: [f64; SIDE],
}

impl Halfband {
    /// Allocates (the prototype); call from `prepare`.
    fn new() -> Self {
        let proto = kaiser_sinc(HALFBAND_TAPS, 2, 1.0, BETA);
        let mut taps = [0.0; SIDE];
        for (k, t) in taps.iter_mut().enumerate() {
            *t = proto.get(2 * k).copied().unwrap_or(0.0);
        }
        let sum: f64 = taps.iter().sum();
        if sum != 0.0 {
            taps.iter_mut().for_each(|t| *t *= 0.5 / sum);
        }
        Self { taps }
    }
}

/// An up stage's input history, written twice so the newest [`SIDE`]
/// samples are one window: `hist[pos + j] = x[n − j]`.
#[derive(Debug, Clone, Copy)]
struct Up {
    hist: [f64; 2 * SIDE],
    pos: usize,
}

impl Up {
    const fn new() -> Self {
        Self {
            hist: [0.0; 2 * SIDE],
            pos: 0,
        }
    }

    /// One input sample in, two high-rate samples out.
    #[inline]
    fn feed(&mut self, hb: &Halfband, x: f64) -> [f64; 2] {
        self.pos = if self.pos == 0 {
            SIDE - 1
        } else {
            self.pos - 1
        };
        if let Some(s) = self.hist.get_mut(self.pos) {
            *s = x;
        }
        if let Some(s) = self.hist.get_mut(self.pos + SIDE) {
            *s = x;
        }
        let Some(win) = self.hist.get(self.pos..self.pos + SIDE) else {
            return [x, x];
        };
        let even: f64 = hb.taps.iter().zip(win).map(|(h, v)| h * v).sum();
        [2.0 * even, win.get(ODD_TAP).copied().unwrap_or(0.0)]
    }
}

/// A down stage's high-rate history, written twice:
/// `hist[pos + j] = v[m − j]`.
#[derive(Debug, Clone, Copy)]
struct Down {
    hist: [f64; 2 * DOWN_LEN],
    pos: usize,
}

impl Down {
    const fn new() -> Self {
        Self {
            hist: [0.0; 2 * DOWN_LEN],
            pos: 0,
        }
    }

    #[inline]
    fn write(&mut self, v: f64) {
        self.pos = if self.pos == 0 {
            DOWN_LEN - 1
        } else {
            self.pos - 1
        };
        if let Some(s) = self.hist.get_mut(self.pos) {
            *s = v;
        }
        if let Some(s) = self.hist.get_mut(self.pos + DOWN_LEN) {
            *s = v;
        }
    }

    /// Two high-rate samples in (`a` first), one out: the filter at `a`.
    #[inline]
    fn feed(&mut self, hb: &Halfband, a: f64, b: f64) -> f64 {
        self.write(a);
        let y = match self.hist.get(self.pos..self.pos + DOWN_LEN) {
            Some(win) => {
                let side: f64 = hb
                    .taps
                    .iter()
                    .zip(win.iter().step_by(2))
                    .map(|(h, v)| h * v)
                    .sum();
                side + 0.5 * win.get(HALF).copied().unwrap_or(0.0)
            }
            None => a,
        };
        self.write(b);
        y
    }
}

/// One channel's oversampler: up-samples each frame, runs a shaper on
/// every high-rate sample, and down-samples back.
#[derive(Debug, Clone, Copy)]
pub struct Oversampler {
    factor: usize,
    hb: Halfband,
    up1: Up,
    up2: Up,
    down1: Down,
    down2: Down,
    /// The 4× path's padding: the last frame's last two shaped samples.
    pad: [f64; PAD_4X],
}

impl Oversampler {
    /// An oversampler for `factor`× (1, 2 or 4; others count as the
    /// nearest of those below them). Allocates; call from `prepare`.
    pub fn new(factor: usize) -> Self {
        Self {
            factor: sane_factor(factor),
            hb: Halfband::new(),
            up1: Up::new(),
            up2: Up::new(),
            down1: Down::new(),
            down2: Down::new(),
            pad: [0.0; PAD_4X],
        }
    }

    /// The oversampling factor.
    pub fn factor(&self) -> usize {
        self.factor
    }

    /// The round trip's latency in frames ([`oversampling_latency`]).
    pub fn latency(&self) -> u32 {
        oversampling_latency(self.factor)
    }

    /// Clears the filters' histories. Real-time.
    pub fn reset(&mut self) {
        self.up1 = Up::new();
        self.up2 = Up::new();
        self.down1 = Down::new();
        self.down2 = Down::new();
        self.pad = [0.0; PAD_4X];
    }

    /// Takes one frame, runs `shape` on each of its `factor` high-rate
    /// samples in time order, and returns the frame the round trip gives
    /// back, [`Oversampler::latency`] frames late. Real-time.
    #[inline]
    pub fn process(&mut self, x: f64, mut shape: impl FnMut(f64) -> f64) -> f64 {
        let hb = &self.hb;
        match self.factor {
            1 => shape(x),
            2 => {
                let [a, b] = self.up1.feed(hb, x);
                let (a, b) = (shape(a), shape(b));
                self.down1.feed(hb, a, b)
            }
            _ => {
                let [a, b] = self.up1.feed(hb, x);
                let [q0, q1] = self.up2.feed(hb, a);
                let [q2, q3] = self.up2.feed(hb, b);
                let s = [shape(q0), shape(q1), shape(q2), shape(q3)];
                let [p0, p1] = self.pad;
                self.pad = [s[2], s[3]];
                let c0 = self.down2.feed(hb, p0, p1);
                let c1 = self.down2.feed(hb, s[0], s[1]);
                self.down1.feed(hb, c0, c1)
            }
        }
    }
}
