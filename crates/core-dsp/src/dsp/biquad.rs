// Ported from MIT-licensed code; see scripts/licence-texts/dsp-port-a/SOURCE.
//! Second-order IIR filters designed from the RBJ "Audio EQ Cookbook"
//! formulas, run in transposed direct form II. Coefficients and state are
//! `f64` (spec §9.4).

use std::f64::consts::{FRAC_1_SQRT_2, PI};

use super::flush::flush;

/// Sample rate used when a host passes something unusable.
const FALLBACK_SR: f64 = 48_000.0;

/// A host sample rate made safe: 1 kHz ..= 1.536 MHz, else 48 kHz.
fn sane_sr(sr: f64) -> f64 {
    if sr.is_finite() && sr >= 1000.0 {
        sr.min(1_536_000.0)
    } else {
        FALLBACK_SR
    }
}

/// Filter response shapes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FilterKind {
    /// A bell around the frequency.
    Peak,
    /// A shelf below the frequency.
    LowShelf,
    /// A shelf above the frequency.
    HighShelf,
    /// A 12 dB/oct high-pass.
    HighPass,
    /// A 12 dB/oct low-pass.
    LowPass,
    /// A first-order (6 dB/oct) high-pass; `q` and `gain_db` are ignored.
    HighPass1,
    /// A first-order (6 dB/oct) low-pass; `q` and `gain_db` are ignored.
    LowPass1,
}

/// Normalised biquad coefficients (`a0 = 1`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Coeffs {
    /// Feed-forward, current input.
    pub b0: f64,
    /// Feed-forward, one sample back.
    pub b1: f64,
    /// Feed-forward, two samples back.
    pub b2: f64,
    /// Feedback, one sample back.
    pub a1: f64,
    /// Feedback, two samples back.
    pub a2: f64,
}

impl Default for Coeffs {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Coeffs {
    /// Passes the signal unchanged.
    pub const IDENTITY: Coeffs = Coeffs {
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
        a1: 0.0,
        a2: 0.0,
    };

    /// Designs a filter. Every input is sanitised: the frequency is clamped
    /// to 1 Hz … 0.49 × the rate, Q to 0.025 … 100 and the gain to ±48 dB.
    /// `gain_db` is ignored by the passes.
    pub fn design(kind: FilterKind, freq: f64, q: f64, gain_db: f64, sample_rate: f64) -> Coeffs {
        let sr = sane_sr(sample_rate);
        let f = if freq.is_finite() {
            freq.clamp(1.0, sr * 0.49)
        } else {
            1000.0
        };
        let q = if q.is_finite() {
            q.clamp(0.025, 100.0)
        } else {
            FRAC_1_SQRT_2
        };
        let g = if gain_db.is_finite() {
            gain_db.clamp(-48.0, 48.0)
        } else {
            0.0
        };
        let w0 = 2.0 * PI * f / sr;
        let (sw, cw) = w0.sin_cos();
        let alpha = sw / (2.0 * q);
        let a = 10f64.powf(g / 40.0);
        let (b0, b1, b2, a0, a1, a2) = match kind {
            FilterKind::LowPass => (
                (1.0 - cw) / 2.0,
                1.0 - cw,
                (1.0 - cw) / 2.0,
                1.0 + alpha,
                -2.0 * cw,
                1.0 - alpha,
            ),
            FilterKind::HighPass => (
                (1.0 + cw) / 2.0,
                -(1.0 + cw),
                (1.0 + cw) / 2.0,
                1.0 + alpha,
                -2.0 * cw,
                1.0 - alpha,
            ),
            FilterKind::Peak => (
                1.0 + alpha * a,
                -2.0 * cw,
                1.0 - alpha * a,
                1.0 + alpha / a,
                -2.0 * cw,
                1.0 - alpha / a,
            ),
            FilterKind::LowShelf => {
                let s = 2.0 * a.sqrt() * alpha;
                (
                    a * ((a + 1.0) - (a - 1.0) * cw + s),
                    2.0 * a * ((a - 1.0) - (a + 1.0) * cw),
                    a * ((a + 1.0) - (a - 1.0) * cw - s),
                    (a + 1.0) + (a - 1.0) * cw + s,
                    -2.0 * ((a - 1.0) + (a + 1.0) * cw),
                    (a + 1.0) + (a - 1.0) * cw - s,
                )
            }
            // First order: the bilinear transform of s/(s+1) or 1/(s+1),
            // prewarped so the corner is exactly −3 dB.
            FilterKind::HighPass1 => {
                let k = (w0 / 2.0).tan();
                (1.0, -1.0, 0.0, 1.0 + k, k - 1.0, 0.0)
            }
            FilterKind::LowPass1 => {
                let k = (w0 / 2.0).tan();
                (k, k, 0.0, 1.0 + k, k - 1.0, 0.0)
            }
            FilterKind::HighShelf => {
                let s = 2.0 * a.sqrt() * alpha;
                (
                    a * ((a + 1.0) + (a - 1.0) * cw + s),
                    -2.0 * a * ((a - 1.0) + (a + 1.0) * cw),
                    a * ((a + 1.0) + (a - 1.0) * cw - s),
                    (a + 1.0) - (a - 1.0) * cw + s,
                    2.0 * ((a - 1.0) - (a + 1.0) * cw),
                    (a + 1.0) - (a - 1.0) * cw - s,
                )
            }
        };
        let c = Coeffs {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
        };
        if [c.b0, c.b1, c.b2, c.a1, c.a2].iter().all(|v| v.is_finite()) {
            c
        } else {
            Coeffs::IDENTITY
        }
    }

    /// The magnitude response in dB at `freq` Hz.
    pub fn magnitude_db(&self, freq: f64, sample_rate: f64) -> f64 {
        let sr = sane_sr(sample_rate);
        let f = if freq.is_finite() {
            freq.clamp(0.0, sr * 0.5)
        } else {
            0.0
        };
        let w = 2.0 * PI * f / sr;
        let (s1, c1) = w.sin_cos();
        let (s2, c2) = (2.0 * w).sin_cos();
        let nr = self.b0 + self.b1 * c1 + self.b2 * c2;
        let ni = -(self.b1 * s1 + self.b2 * s2);
        let dr = 1.0 + self.a1 * c1 + self.a2 * c2;
        let di = -(self.a1 * s1 + self.a2 * s2);
        let num = nr * nr + ni * ni;
        let den = (dr * dr + di * di).max(1e-30);
        let db = 10.0 * (num / den).max(1e-30).log10();
        db.max(-300.0)
    }
}

/// A biquad section with its own state (transposed direct form II).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Biquad {
    /// The coefficients in use; replacing them keeps the state.
    pub coeffs: Coeffs,
    z1: f64,
    z2: f64,
}

impl Biquad {
    /// A filter with these coefficients and a clear state.
    pub fn new(coeffs: Coeffs) -> Self {
        Self {
            coeffs,
            z1: 0.0,
            z2: 0.0,
        }
    }

    /// Clears the state.
    pub fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }

    /// Filters one sample. The state is flushed every sample; a non-finite
    /// result clears the state and gives 0.
    #[inline]
    pub fn process_sample(&mut self, x: f64) -> f64 {
        let c = &self.coeffs;
        let y = c.b0 * x + self.z1;
        self.z1 = flush(c.b1 * x - c.a1 * y + self.z2);
        self.z2 = flush(c.b2 * x - c.a2 * y);
        if y.is_finite() {
            y
        } else {
            self.reset();
            0.0
        }
    }

    /// The magnitude response in dB at `freq` Hz.
    pub fn magnitude_db(&self, freq: f64, sample_rate: f64) -> f64 {
        self.coeffs.magnitude_db(freq, sample_rate)
    }
}

/// The Q of each second-order section of an `order`-th order Butterworth
/// filter, for orders 1 to 4 (6 to 24 dB/oct). An odd order also needs one
/// first-order section ([`FilterKind::HighPass1`] / [`FilterKind::LowPass1`]),
/// which the list does not include: order 1 gives no sections and order 3
/// one. Other orders give order 2's.
pub fn butterworth_qs(order: usize) -> &'static [f64] {
    match order {
        1 => &[],
        3 => &[1.0],
        4 => &[0.541_196_100_146_197, 1.306_562_964_876_376_5],
        _ => &[FRAC_1_SQRT_2],
    }
}
