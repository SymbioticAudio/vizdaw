//! Loudness (EBU R 128, ITU-R BS.1770): what a rendered file measures, and
//! the gain that brings it to a target.

use crate::MediaError;
use crate::caf::CafReader;
use ebur128::{EbuR128, Mode};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// Frames measured at a time.
const CHUNK_FRAMES: usize = 8192;

/// What a file measures.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Loudness {
    /// Integrated loudness in LUFS; `None` when the file is silent or
    /// shorter than one 400 ms block.
    pub lufs: Option<f64>,
    /// The highest true peak of any channel in dBTP; `None` for silence.
    pub true_peak: Option<f64>,
}

/// The gain [`normalize`] found.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Normalized {
    /// The gain in dB.
    pub gain_db: f64,
    /// The peak ceiling kept the level below the target.
    pub limited: bool,
}

fn failed(e: ebur128::Error) -> MediaError {
    MediaError::Unsupported(format!("its loudness can't be measured: {e}"))
}

/// Measures the first `frames` frames of the VizDAW CAF `source` (all of it
/// when `None`).
pub fn measure(
    source: &Path,
    frames: Option<u64>,
    progress: &mut dyn FnMut(f32),
    cancel: &AtomicBool,
) -> Result<Loudness, MediaError> {
    let r = CafReader::open(source)?;
    let (rate, channels, have) = (r.info().sample_rate, r.info().channels, r.info().frames);
    let end = frames.map_or(have, |f| f.min(have));
    let mut meter =
        EbuR128::new(u32::from(channels), rate, Mode::I | Mode::TRUE_PEAK).map_err(failed)?;
    let ch = usize::from(channels);
    let mut buf = vec![0f32; CHUNK_FRAMES * ch];
    let mut scratch = Vec::new();
    let mut at = 0u64;
    while at < end {
        if cancel.load(Ordering::Relaxed) {
            return Err(MediaError::Cancelled);
        }
        let got = r.read(at, &mut buf, &mut scratch)? as u64;
        let n = got.min(end - at);
        if n == 0 {
            break;
        }
        let samples = usize::try_from(n).unwrap_or(0).saturating_mul(ch);
        meter
            .add_frames_f32(buf.get(..samples).unwrap_or(&buf))
            .map_err(failed)?;
        at += n;
        progress((at as f64 / end as f64) as f32);
    }
    let lufs = meter.loudness_global().map_err(failed)?;
    let mut peak = 0f64;
    for c in 0..u32::from(channels) {
        peak = peak.max(meter.true_peak(c).map_err(failed)?);
    }
    Ok(Loudness {
        lufs: lufs.is_finite().then_some(lufs),
        true_peak: (peak > 0.0).then(|| 20.0 * peak.log10()),
    })
}

/// The gain that brings `l` to `target` LUFS, as far as its true peak stays
/// at or below `ceiling` dBTP. Only a gain: nothing is compressed. A file
/// with no loudness is left as it is.
pub fn normalize(l: &Loudness, target: f64, ceiling: f64) -> Normalized {
    let Some(lufs) = l.lufs else {
        return Normalized {
            gain_db: 0.0,
            limited: false,
        };
    };
    let want = target - lufs;
    let most = l.true_peak.map_or(f64::INFINITY, |p| ceiling - p);
    Normalized {
        gain_db: want.min(most),
        limited: most < want,
    }
}
