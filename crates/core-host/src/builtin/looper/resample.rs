//! A loop's layer at another sample rate.

use core_dsp::looper::LayerPcm;
use std::f64::consts::PI;

/// The zero crossings of the filter on each side of its middle.
const CROSSINGS: usize = 32;
/// The filter's stored values from one zero crossing to the next.
const STEPS: usize = 512;
/// How many frames are made between two questions whether to go on.
const PIECE: usize = 1_024;
/// The part of the band that is kept: the filter's slope needs the rest.
const BAND: f64 = 0.95;

/// How many frames a layer made at `speed` has in a loop of `frames_exact`
/// frames, as the loop engine counts it.
pub(super) fn layer_frames(frames_exact: f64, speed: f32) -> usize {
    // The cast saturates, and takes NaN to 0.
    (frames_exact * f64::from(speed)).round().max(1.0) as usize
}

/// `pcm`, a layer made at `speed`, at the rate `to`. `frames_exact` is its
/// loop's length with Half off, counted at `loop_rate`; the layer itself may
/// have another rate. A layer that ends before its loop does is silent from
/// there on.
///
/// The result has exactly as many frames as the engine reads at `to`: the
/// layer is stretched to them by a hair, not padded or cut. Its two ends
/// meet, so the filter reads round from one to the other and the join stays
/// whole. Allocates: not for the audio thread.
pub fn layer_at_rate(
    pcm: &LayerPcm,
    frames_exact: f64,
    loop_rate: f64,
    speed: f32,
    to: f64,
) -> LayerPcm {
    let pcm = convert(pcm, frames_exact, loop_rate, speed, to, &mut || true);
    // It is never told to stop.
    pcm.unwrap_or(LayerPcm {
        left: Vec::new(),
        right: Vec::new(),
        rate: to,
    })
}

/// [`layer_at_rate`], which asks `go_on` every few milliseconds: None once
/// that says no.
pub(super) fn convert(
    pcm: &LayerPcm,
    frames_exact: f64,
    loop_rate: f64,
    speed: f32,
    to: f64,
    go_on: &mut dyn FnMut() -> bool,
) -> Option<LayerPcm> {
    let at = |rate: f64| layer_frames(frames_exact * (rate / loop_rate), speed);
    let (had, wanted) = (at(pcm.rate), at(to));
    let written = |side: &[f32]| side.get(..side.len().min(had)).unwrap_or_default().to_vec();
    let (mut left, mut right) = (written(&pcm.left), written(&pcm.right));
    if had != wanted {
        (left, right) = stretch(&left, &right, had, wanted, go_on)?;
    }
    Some(LayerPcm {
        left,
        right,
        rate: to,
    })
}

/// Both sides, with silence up to `had` frames, as `wanted` frames.
fn stretch(
    left: &[f32],
    right: &[f32],
    had: usize,
    wanted: usize,
    go_on: &mut dyn FnMut() -> bool,
) -> Option<(Vec<f32>, Vec<f32>)> {
    let step = had as f64 / wanted as f64;
    // Going down in rate, the filter also takes away what no longer fits.
    let band = BAND * (1.0 / step).min(1.0);
    let filter = filter();
    let reach = (CROSSINGS as f64 / band).ceil() as usize;
    // Its end before it and its start after it.
    let at = |side: &[f32], i| side.get(i).copied().unwrap_or(0.0);
    let round: Vec<[f32; 2]> = (0..had + 2 * reach + 1)
        .map(|i| (i + had - reach % had) % had)
        .map(|i| [at(left, i), at(right, i)])
        .collect();
    let scale = band * STEPS as f64;
    (0..wanted)
        .map(|k| {
            if k % PIECE == 0 && !go_on() {
                return None;
            }
            let place = k as f64 * step;
            let whole = place.floor();
            let part = place - whole;
            let from = whole as usize;
            let taps = round.get(from..from + 2 * reach + 1).unwrap_or_default();
            let (mut l, mut r) = (0.0, 0.0);
            for (i, [a, b]) in taps.iter().enumerate() {
                let off = (i as f64 - reach as f64 - part).abs() * scale;
                let at = off as usize;
                if let Some([w, next]) = filter.get(at..at + 2) {
                    let w = w + (next - w) * (off - at as f64);
                    l += f64::from(*a) * w;
                    r += f64::from(*b) * w;
                }
            }
            Some(((l * band) as f32, (r * band) as f32))
        })
        .collect()
}

/// One side of a windowed sine cardinal, from its middle on.
fn filter() -> Vec<f64> {
    let last = CROSSINGS * STEPS;
    (0..=last)
        .map(|i| {
            let x = PI * i as f64 / STEPS as f64;
            let sinc = if i == 0 { 1.0 } else { x.sin() / x };
            let w = PI * i as f64 / last as f64;
            let window = 0.358_75
                + 0.488_29 * w.cos()
                + 0.141_28 * (2.0 * w).cos()
                + 0.011_68 * (3.0 * w).cos();
            sinc * window
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tone that goes round `turns` times in `frames` frames.
    fn tone(frames: usize, turns: f64) -> Vec<f32> {
        let w = 2.0 * PI * turns / frames as f64;
        (0..frames).map(|i| (w * i as f64).sin() as f32).collect()
    }

    #[test]
    fn a_layer_has_the_frames_the_engine_wants_and_no_hole_at_the_join() {
        // Lengths whose ratio is not that of the rates.
        for (exact, from, to) in [
            (24_000.4, 48_000.0, 44_100.0),
            (22_050.5, 44_100.0, 48_000.0),
            (12_345.6, 96_000.0, 44_100.0),
        ] {
            for speed in [1.0f32, 2.0] {
                let had = layer_frames(exact, speed);
                let pcm = LayerPcm {
                    left: tone(had, 200.0),
                    right: tone(had, 30.0),
                    rate: from,
                };
                let out = layer_at_rate(&pcm, exact, from, speed, to);
                let wanted = layer_frames(exact * (to / from), speed);
                assert_eq!((out.left.len(), out.right.len()), (wanted, wanted));
                for (side, turns) in [(&out.left, 200.0), (&out.right, 30.0)] {
                    let off = side
                        .iter()
                        .zip(tone(wanted, turns))
                        .map(|(a, b)| (a - b).abs());
                    let off = off.fold(0.0, f32::max);
                    assert!(off < 1e-4, "{from} to {to}, {turns} turns: {off}");
                }
            }
        }
    }

    #[test]
    fn a_layer_that_ends_early_is_silent_after_it() {
        let pcm = LayerPcm {
            left: vec![0.5; 1_000],
            right: vec![0.5; 1_000],
            rate: 48_000.0,
        };
        let out = layer_at_rate(&pcm, 48_000.0, 48_000.0, 1.0, 44_100.0);
        assert_eq!(out.left.len(), 44_100);
        assert!((out.left[400] - 0.5).abs() < 1e-3);
        assert!(out.left[1_000..44_000].iter().all(|s| s.abs() < 1e-4));
    }

    #[test]
    fn the_same_rate_gives_the_same_samples() {
        let pcm = LayerPcm {
            left: tone(4_800, 7.0),
            right: tone(4_800, 9.0),
            rate: 48_000.0,
        };
        assert_eq!(layer_at_rate(&pcm, 4_800.2, 48_000.0, 1.0, 48_000.0), pcm);
    }
}
