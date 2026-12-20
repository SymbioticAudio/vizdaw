// Ported from MIT-licensed code; see scripts/licence-texts/dsp-port-b/SOURCE.
//! A polyphase FIR interpolator for true-peak estimation, in the style of
//! the broadcast loudness standard's true-peak meters. It only measures:
//! it never produces audio.
//!
//! The prototype (new code) is a Kaiser-windowed sinc low-pass of
//! `factor ×` [`TAPS_PER_PHASE`] taps (48 at 4×) with its cut-off at
//! [`CUTOFF`] of the original Nyquist, split into `factor` phases, each
//! normalised to unity DC gain. The history and the phase layout are
//! ported. The bank is built in `prepare`; pushing a sample never
//! allocates.

use std::f64::consts::PI;

/// Taps per polyphase branch.
pub const TAPS_PER_PHASE: usize = 12;

/// The prototype's cut-off, as a fraction of the original Nyquist.
pub const CUTOFF: f64 = 0.95;

/// The prototype's Kaiser window shape.
const BETA: f64 = 5.0;

/// The smallest oversampling factor that reaches at least 176.4 kHz: 4× at
/// 44.1 and 48 kHz, 2× at 88.2 and 96 kHz, 1× from 176.4 kHz. A rate that
/// is not finite and at least 1 kHz counts as 48 kHz, so the factor is at
/// most 177.
pub fn true_peak_factor(sample_rate: f64) -> usize {
    let rate = if sample_rate.is_finite() && sample_rate >= 1000.0 {
        sample_rate
    } else {
        48_000.0
    };
    ((176_400.0 / rate).ceil() as usize).max(1)
}

/// The modified Bessel function of the first kind, order 0 (for the
/// Kaiser window).
fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0;
    let mut term = 1.0;
    let q = x * x / 4.0;
    for k in 1..50u32 {
        term *= q / f64::from(k * k);
        sum += term;
        if term < sum * 1e-17 {
            break;
        }
    }
    sum
}

/// The Kaiser-windowed sinc prototype of `len` taps for interpolating by
/// `factor`, with its cut-off at `cutoff` of the original Nyquist and
/// window shape `beta`.
pub(crate) fn kaiser_sinc(len: usize, factor: usize, cutoff: f64, beta: f64) -> Vec<f64> {
    let center = len.saturating_sub(1) as f64 / 2.0;
    let i0b = bessel_i0(beta);
    (0..len)
        .map(|m| {
            let t = cutoff * (m as f64 - center) / factor.max(1) as f64;
            let sinc = if t.abs() < 1e-12 {
                1.0
            } else {
                (PI * t).sin() / (PI * t)
            };
            let r = (m as f64 - center) / (center + 1.0);
            let w = bessel_i0(beta * (1.0 - r * r).max(0.0).sqrt()) / i0b;
            sinc * w
        })
        .collect()
}

/// The phases' coefficients, shared by both channels.
#[derive(Debug, Clone)]
pub struct PolyphaseBank {
    factor: usize,
    /// Phase `p`'s taps; tap `j` multiplies `x[n − j]`.
    phases: Vec<[f32; TAPS_PER_PHASE]>,
}

impl PolyphaseBank {
    /// A bank for `factor`× (at least 1). Allocates; call from `prepare`.
    pub fn new(factor: usize) -> Self {
        let factor = factor.max(1);
        let proto = kaiser_sinc(factor * TAPS_PER_PHASE, factor, CUTOFF, BETA);
        let phases = (0..factor)
            .map(|p| {
                let tap = |j: usize| proto.get(p + factor * j).copied().unwrap_or(0.0);
                let sum: f64 = (0..TAPS_PER_PHASE).map(tap).sum();
                let mut c = [0.0f32; TAPS_PER_PHASE];
                for (j, v) in c.iter_mut().enumerate() {
                    *v = (tap(j) / sum) as f32;
                }
                c
            })
            .collect();
        Self { factor, phases }
    }

    /// The oversampling factor.
    pub fn factor(&self) -> usize {
        self.factor
    }

    /// The delay, in input frames, between a sample and the interpolated
    /// values around it: half the taps of a phase.
    pub fn delay(&self) -> usize {
        TAPS_PER_PHASE / 2
    }
}

/// One channel's history for a [`PolyphaseBank`].
#[derive(Debug, Clone, Copy)]
pub struct Interpolator {
    /// Written twice over, so the newest [`TAPS_PER_PHASE`] samples are
    /// always one contiguous window: `hist[pos + j] = x[n − j]`.
    hist: [f32; 2 * TAPS_PER_PHASE],
    pos: usize,
}

impl Default for Interpolator {
    fn default() -> Self {
        Self {
            hist: [0.0; 2 * TAPS_PER_PHASE],
            pos: 0,
        }
    }
}

impl Interpolator {
    /// Clears the history. Real-time.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Takes one input sample and returns the largest magnitude among the
    /// `factor` interpolated values it produces (at factor 1, `|x|`).
    /// Real-time.
    #[inline]
    pub fn push_peak(&mut self, bank: &PolyphaseBank, x: f32) -> f32 {
        if bank.factor == 1 {
            return x.abs();
        }
        self.pos = if self.pos == 0 {
            TAPS_PER_PHASE - 1
        } else {
            self.pos - 1
        };
        if let Some(s) = self.hist.get_mut(self.pos) {
            *s = x;
        }
        if let Some(s) = self.hist.get_mut(self.pos + TAPS_PER_PHASE) {
            *s = x;
        }
        let Some(win) = self.hist.get(self.pos..self.pos + TAPS_PER_PHASE) else {
            return x.abs();
        };
        bank.phases.iter().fold(0.0f32, |peak, c| {
            let y: f32 = c.iter().zip(win).map(|(a, b)| a * b).sum();
            peak.max(y.abs())
        })
    }
}
