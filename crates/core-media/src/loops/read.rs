//! Reading a layer back ([`read_layer`]), and bringing one to another rate
//! ([`resample_layer`]).

use crate::MediaError;
use crate::caf::CafReader;
use crate::export::scale_frames;
use crate::resample::{Resampler, gcd};
use core_dsp::looper::{CHUNK_FRAMES, LayerPcm};
use std::path::Path;

/// The longest layer that is written or read. A looper's memory holds 10
/// minutes; what is left out as silent, and Half, can make a layer longer.
const MOST_SECONDS: u64 = 40 * 60;
/// The most frames, whatever the rate: 3.7 GB in memory.
pub(super) const MOST_FRAMES: u64 = MOST_SECONDS * 192_000;
/// How far the converter's filter reaches at most, in input frames.
const REACH: u32 = 4096;

pub(super) fn too_long() -> MediaError {
    MediaError::Unsupported("a loop's layer of this length".into())
}

pub(super) fn check_length(frames: u64, rate: u32) -> Result<(), MediaError> {
    if frames > MOST_FRAMES || frames > MOST_SECONDS * u64::from(rate) {
        return Err(too_long());
    }
    Ok(())
}

/// A device's rate as a file holds it: a whole number of Hz. Below 8,000
/// there is no device, but a damaged file that would grow without bounds.
pub(super) fn whole_rate(rate: f64) -> Result<u32, MediaError> {
    let whole = rate.round();
    if (8_000.0..=768_000.0).contains(&whole) {
        Ok(whole as u32)
    } else {
        Err(MediaError::Unsupported(format!("a sample rate of {rate}")))
    }
}

/// How many frames `had` frames at `from` Hz are to be at `to` Hz: `want`,
/// if it can be meant.
fn wanted(had: u64, from: u32, to: u32, want: Option<u64>) -> Result<u32, MediaError> {
    check_length(had, from)?;
    let plain = scale_frames(had, from, to);
    let want = want.unwrap_or(plain);
    // The layer's exact length was rounded at each rate; that rounding grows
    // with the step up.
    let slack = 4 + u64::from(to / from);
    if want.abs_diff(plain) > slack || (want == 0 && plain > 0) {
        return Err(MediaError::Unsupported(format!(
            "{had} frames at {from} Hz can't become {want} at {to} Hz"
        )));
    }
    check_length(want, to)?;
    u32::try_from(want).map_err(|_| too_long())
}

/// Empty, with room for `frames` samples.
fn room(frames: u64) -> Result<Vec<f32>, MediaError> {
    let mut v = Vec::new();
    let frames = usize::try_from(frames).map_err(|_| too_long())?;
    v.try_reserve_exact(frames)
        .map_err(|e| MediaError::Io(format!("no memory for a loop's layer: {e}")))?;
    Ok(v)
}

/// Reads a layer's file, also one a crash left, for an engine at `to_rate`.
/// A file of one channel gives it on both sides.
///
/// At the file's own rate it is bit for bit what was written, and as long,
/// whatever `want` says. At another it is converted as [`resample_layer`]
/// does, with the same `want`. That takes long: 5 to 20 seconds for a layer
/// of 10 minutes, so call this off the main thread.
pub fn read_layer(path: &Path, to_rate: f64, want: Option<u64>) -> Result<LayerPcm, MediaError> {
    let to = whole_rate(to_rate)?;
    let reader = CafReader::open(path)?;
    let (from, frames) = (reader.info().sample_rate, reader.info().frames);
    let channels = usize::from(reader.info().channels);
    let from = whole_rate(f64::from(from))?;
    if from == to {
        check_length(frames, from)?;
    } else {
        // Before the memory is taken.
        wanted(frames, from, to, want)?;
    }
    let (mut left, mut right) = (room(frames)?, room(frames)?);
    let mut samples = vec![0.0; CHUNK_FRAMES * channels];
    let mut scratch = Vec::new();
    while (left.len() as u64) < frames {
        let got = reader.read(left.len() as u64, &mut samples, &mut scratch)?;
        if got == 0 {
            let what = format!("{}: it became shorter while it was read", path.display());
            return Err(MediaError::Io(what));
        }
        for frame in samples.chunks_exact(channels).take(got) {
            let sound = |s: Option<&f32>| s.copied().filter(|s| s.is_finite()).unwrap_or(0.0);
            left.push(sound(frame.first()));
            right.push(sound(frame.last()));
        }
    }
    let rate = f64::from(from);
    let pcm = LayerPcm { left, right, rate };
    if from == to {
        let rate = to_rate;
        return Ok(LayerPcm { rate, ..pcm });
    }
    resample_layer(&pcm, to_rate, want)
}

/// A layer for an engine at `to_rate`, exactly `want` frames long; without
/// `want`, as long as it is at that rate, rounded to the nearest frame. At
/// its own rate it is a copy, whatever `want` says. The layer's end is taken
/// to go on into its start, as it is played.
///
/// The engine wants a layer of a loop to be its exact length × speed,
/// rounded, which can be a few frames from what the layer's own rounded
/// length gives: that is what `want` is for. Work it out from this layer's
/// **own** recorded length, not from the loop's: a layer that ended early,
/// or whose file a crash cut short, must not be stretched to the loop. A
/// `want` more than a few frames off is refused.
pub fn resample_layer(
    pcm: &LayerPcm,
    to_rate: f64,
    want: Option<u64>,
) -> Result<LayerPcm, MediaError> {
    let (from, to) = (whole_rate(pcm.rate)?, whole_rate(to_rate)?);
    let had = pcm.left.len().min(pcm.right.len());
    let of = |side: &[f32]| side.iter().take(had).copied().collect::<Vec<f32>>();
    let (left, right) = if from == to {
        (of(&pcm.left), of(&pcm.right))
    } else {
        let want = wanted(had as u64, from, to, want)?;
        if want == 0 {
            // Shorter than half a frame at the new rate.
            (Vec::new(), Vec::new())
        } else if want as usize == had {
            (of(&pcm.left), of(&pcm.right))
        } else if had == 0 {
            (vec![0.0; want as usize], vec![0.0; want as usize])
        } else {
            convert(&pcm.left, &pcm.right, had, want)?
        }
    };
    Ok(LayerPcm {
        left,
        right,
        rate: to_rate,
    })
}

/// Converts the first `had` frames, 1 or more, to `want`. The filter finds
/// the layer's other end beyond each end: silence there would click.
fn convert(
    left: &[f32],
    right: &[f32],
    had: usize,
    want: u32,
) -> Result<(Vec<f32>, Vec<f32>), MediaError> {
    let from = u32::try_from(had).map_err(|_| too_long())?;
    let (mut resampler, half) = Resampler::between(from, want, 2)?;
    // With `lead` frames of the layer's end in front, output frame `k` is
    // read at the layer's frame (k + 1) · had / want − half − lead. The lead
    // that brings a whole `k` nearest to the layer's frame 0:
    let (h, w) = (u64::from(from), u64::from(want));
    let off = |lead: &u32| {
        let past = u64::from(half + lead) * w % h;
        past.min(h - past)
    };
    let mut lead = (REACH..2 * REACH).min_by_key(off).unwrap_or(REACH);
    if off(&lead) > h / 1000 {
        // Counts that are nearly the same: only some multiple of this step
        // will do, up to the whole layer once more.
        let step = from / gcd(from, want);
        lead = (REACH + half).div_ceil(step) * step - half;
    }
    let first = (u64::from(half + lead) * w + h / 2) / h;
    let mut skip = usize::try_from(first)
        .unwrap_or(usize::MAX)
        .saturating_sub(1);
    let (mut out_left, mut out_right) = (room(w)?, room(w)?);
    let mut take = |ready: &[f32]| {
        let now = skip.min(ready.len() / 2);
        skip -= now;
        let most = want as usize - out_left.len();
        for frame in ready.chunks_exact(2).skip(now).take(most) {
            if let [l, r] = frame {
                out_left.push(*l);
                out_right.push(*r);
            }
        }
        Ok(())
    };
    let start = (had - lead as usize % had) % had;
    let both = left.iter().zip(right).take(had).cycle().skip(start);
    let mut rest = both.take(lead as usize + had + REACH as usize);
    let mut block = Vec::with_capacity(2 * CHUNK_FRAMES);
    loop {
        block.clear();
        let now = rest.by_ref().take(CHUNK_FRAMES);
        block.extend(now.flat_map(|(l, r)| [*l, *r]));
        if block.is_empty() {
            break;
        }
        resampler.push(&block, &mut take)?;
    }
    resampler.finish(&mut take)?;
    Ok((out_left, out_right))
}
