//! Test helpers (feature `testing`): signal generators, meters and a
//! renderer that splits blocks at parameter events (spec §18). Not
//! real-time code; it allocates freely and panics on misuse.

use crate::{Effect, Transport, make};
use std::f64::consts::PI;

/// `len` zeros with a 1.0 at frame `at`.
pub fn impulse(len: usize, at: usize) -> Vec<f32> {
    let mut v = vec![0.0; len];
    if let Some(s) = v.get_mut(at) {
        *s = 1.0;
    }
    v
}

/// A sine of `freq` Hz at `sr`, `len` frames, with its peak at `peak_db`
/// dBFS, starting at phase 0.
pub fn sine(freq: f64, sr: f64, len: usize, peak_db: f64) -> Vec<f32> {
    let a = 10f64.powf(peak_db / 20.0);
    (0..len)
        .map(|n| (a * (2.0 * PI * freq * n as f64 / sr).sin()) as f32)
        .collect()
}

/// `len` frames of white noise in ±0.5 from a xorshift generator; the same
/// seed gives the same noise.
pub fn noise(seed: u64, len: usize) -> Vec<f32> {
    let mut x = seed ^ 0x9E37_79B9_7F4A_7C15;
    if x == 0 {
        x = 0x9E37_79B9_7F4A_7C15;
    }
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            // 24 bits of the state, to ±0.5.
            ((x >> 40) as f64 / 16_777_216.0 - 0.5) as f32
        })
        .collect()
}

/// The level of the `freq` Hz component of `buf`, in dB relative to a sine
/// of peak 1.0 (a full-scale sine at `freq` reads 0 dB). Measure whole
/// cycles for an exact reading.
pub fn goertzel_db(buf: &[f32], freq: f64, sr: f64) -> f64 {
    let w = 2.0 * PI * freq / sr;
    let coeff = 2.0 * w.cos();
    let (mut s1, mut s2) = (0.0f64, 0.0f64);
    for &x in buf {
        let s0 = f64::from(x) + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    let power = s1 * s1 + s2 * s2 - coeff * s1 * s2;
    let amplitude = 2.0 * power.max(0.0).sqrt() / buf.len().max(1) as f64;
    20.0 * amplitude.log10()
}

/// The sample peak of `buf` in dBFS (−∞ for silence).
pub fn peak_db(buf: &[f32]) -> f64 {
    let peak = buf.iter().fold(0.0f64, |m, &x| m.max(f64::from(x).abs()));
    20.0 * peak.log10()
}

/// The RMS level of `buf` in dBFS (−∞ for silence; a full-scale sine reads
/// about −3 dB).
pub fn rms_db(buf: &[f32]) -> f64 {
    let sum: f64 = buf.iter().map(|&x| f64::from(x) * f64::from(x)).sum();
    10.0 * (sum / buf.len().max(1) as f64).log10()
}

/// The unit `id`, made, prepared for `sr` and 4096-frame blocks, and reset.
/// Panics when the id is unknown.
pub fn prepared(id: &str, sr: f64) -> Box<dyn Effect> {
    let mut fx = make(id).unwrap_or_else(|| panic!("no unit {id}"));
    fx.prepare(sr, 4096);
    fx.reset();
    fx
}

/// A parameter change at a frame of a render.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Event {
    /// The frame it applies at, before that frame is processed.
    pub frame: usize,
    /// The parameter's index in the descriptor.
    pub index: usize,
    /// The plain value.
    pub value: f64,
}

/// Runs `l` and `r` (and the key, when given) through `fx` in blocks of
/// `block` frames, ending a block early at each event's frame and applying
/// the event there, as the host adapter does. Events are applied in frame
/// order; ones past the end are dropped. Returns the output.
pub fn render(
    fx: &mut dyn Effect,
    l: &[f32],
    r: &[f32],
    key: Option<(&[f32], &[f32])>,
    block: usize,
    events: &[Event],
    t: &Transport,
) -> (Vec<f32>, Vec<f32>) {
    assert!(block > 0, "block size 0");
    let n = l.len().min(r.len());
    let (mut out_l, mut out_r) = (l[..n].to_vec(), r[..n].to_vec());
    let mut ev = events.to_vec();
    ev.sort_by_key(|e| e.frame);
    let mut next = 0;
    let mut pos = 0;
    while pos < n {
        while let Some(e) = ev.get(next).filter(|e| e.frame <= pos) {
            fx.set_param(e.index, e.value);
            next += 1;
        }
        let mut end = (pos + block).min(n);
        if let Some(e) = ev.get(next) {
            end = end.min(e.frame);
        }
        let k = key.map(|(kl, kr)| (window(kl, pos, end), window(kr, pos, end)));
        fx.process(&mut out_l[pos..end], &mut out_r[pos..end], k, t);
        pos = end;
    }
    (out_l, out_r)
}

/// `s[from..to]`, cut short where `s` ends.
fn window(s: &[f32], from: usize, to: usize) -> &[f32] {
    &s[from.min(s.len())..to.min(s.len())]
}

/// Whether `x` is 0 or a normal number (not subnormal, not NaN or ∞).
pub fn normal_or_zero(x: f32) -> bool {
    x == 0.0 || x.is_normal()
}
