//! Measurement helpers shared by the synth tests.
#![allow(dead_code)]

use core_engine::backend::{InstrumentNode, StereoBuf};

/// Renders `frames` frames in one call.
pub fn render(s: &mut dyn InstrumentNode, frames: u32) -> StereoBuf {
    let mut out = StereoBuf::new(frames);
    s.render(frames, &mut out);
    out
}

/// Renders `frames` frames in calls of at most `block` frames, joined.
pub fn render_long(s: &mut dyn InstrumentNode, frames: usize, block: u32) -> Vec<f32> {
    let mut out = Vec::with_capacity(frames);
    let mut buf = StereoBuf::new(block);
    while out.len() < frames {
        let n = block.min((frames - out.len()) as u32);
        s.render(n, &mut buf);
        out.extend_from_slice(&buf.left[..n as usize]);
    }
    out
}

/// Root mean square of `x` (0 for an empty slice).
pub fn rms(x: &[f32]) -> f64 {
    if x.is_empty() {
        return 0.0;
    }
    (x.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
}

/// The pitch of a steady tone in Hz, from its upward zero crossings
/// (0 when there are fewer than two).
pub fn pitch(x: &[f32], rate: f64) -> f64 {
    let mut first = None;
    let mut last = 0.0;
    let mut count = 0u32;
    for (i, w) in x.windows(2).enumerate() {
        let (a, b) = (f64::from(w[0]), f64::from(w[1]));
        if a < 0.0 && b >= 0.0 {
            let t = i as f64 + a / (a - b);
            first.get_or_insert(t);
            last = t;
            count += 1;
        }
    }
    match first {
        Some(f) if count > 1 && last > f => f64::from(count - 1) * rate / (last - f),
        _ => 0.0,
    }
}

/// `measured` is within 1 % of `expected`.
pub fn assert_pitch(measured: f64, expected: f64, what: &str) {
    assert!(
        (measured / expected - 1.0).abs() < 0.01,
        "{what}: measured {measured:.1} Hz, expected {expected:.1} Hz"
    );
}
