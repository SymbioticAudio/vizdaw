//! The building blocks the units share: biquad filters, delay lines,
//! parameter ramps, denormal flushing, the true-peak interpolator and the
//! Saturator's oversampler.

mod biquad;
mod delay_line;
mod flush;
mod oversample;
mod ramp;
mod true_peak;

pub use biquad::{Biquad, Coeffs, FilterKind, butterworth_qs};
pub use delay_line::DelayLine;
pub use flush::{flush, sanitize_sample};
pub use oversample::{HALFBAND_TAPS, Oversampler, oversampling_latency};
pub use ramp::{LogRamp, Ramp};
pub use true_peak::{Interpolator, PolyphaseBank, TAPS_PER_PHASE, true_peak_factor};
