//! Reading a layer back ([`read_layer`]).

use crate::MediaError;
use crate::caf::CafReader;
use core_dsp::looper::{CHUNK_FRAMES, LayerPcm};
use core_model::looper::LONGEST_LOOP_SECONDS;
use std::path::Path;

/// The longest layer that is written or read: as long as the song takes one.
const MOST_SECONDS: u64 = LONGEST_LOOP_SECONDS as u64;
/// The most frames, whatever the rate: 3.7 GB in memory.
pub(super) const MOST_FRAMES: u64 = MOST_SECONDS * 192_000;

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

/// Empty, with room for `frames` samples.
fn room(frames: u64) -> Result<Vec<f32>, MediaError> {
    let mut v = Vec::new();
    let frames = usize::try_from(frames).map_err(|_| too_long())?;
    v.try_reserve_exact(frames)
        .map_err(|e| MediaError::Io(format!("no memory for a loop's layer: {e}")))?;
    Ok(v)
}

/// Reads a layer's file, also one a crash left: bit for bit what was written,
/// at the file's own rate. The looper brings it to its engine's. A file of
/// one channel gives it on both sides. Not on the main thread: a layer may be
/// as long as [`LONGEST_LOOP_SECONDS`].
pub fn read_layer(path: &Path) -> Result<LayerPcm, MediaError> {
    let reader = CafReader::open(path)?;
    let frames = reader.info().frames;
    let channels = usize::from(reader.info().channels);
    let rate = whole_rate(f64::from(reader.info().sample_rate))?;
    check_length(frames, rate)?;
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
    let rate = f64::from(rate);
    Ok(LayerPcm { left, right, rate })
}
