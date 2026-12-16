// Ported from MIT-licensed code; see scripts/licence-texts/dsp-port-a/SOURCE.
//! Denormal and non-finite guards (spec §9.3–9.4). VizDAW sets no
//! flush-to-zero mode, so the units flush their own state.

/// A recursive state value made safe: 0 when it is non-finite or smaller
/// than 1e-15 in magnitude, else unchanged. Call once per sample on every
/// filter, feedback, envelope and LFO state.
#[inline]
pub fn flush(x: f64) -> f64 {
    let a = x.abs();
    if (1.0e-15..f64::INFINITY).contains(&a) {
        x
    } else {
        0.0
    }
}

/// An input or key sample made safe: a non-finite or subnormal sample
/// becomes 0; zero and normal samples pass unchanged, bit for bit.
#[inline]
pub fn sanitize_sample(x: f32) -> f32 {
    if x.is_normal() || x == 0.0 { x } else { 0.0 }
}
