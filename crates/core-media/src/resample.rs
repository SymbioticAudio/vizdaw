//! The streaming sample-rate converter (host track H4): what an importer
//! without a system converter uses. A windowed-sinc filter over fixed input
//! blocks, so neither the memory nor a single bit of the result depends on
//! the length of the file or on the chunks it comes in.

use crate::MediaError;
use crate::export::scale_frames;
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{
    Async, FixedAsync, Resampler as _, SincInterpolationParameters, SincInterpolationType,
    WindowFunction,
};

/// The rates that convert. A small file that says 1 Hz would otherwise become
/// hundreds of gigabytes.
const RATES: std::ops::RangeInclusive<u32> = 1_000..=768_000;
/// The widest step between two rates, either way.
const MAX_FACTOR: u64 = 256;
const MAX_CHANNELS: u16 = 64;
/// Input frames a block, unless that gives more than `MAX_BLOCK_OUT` frames.
const BLOCK: usize = 1024;
const MAX_BLOCK_OUT: u64 = 65_536;
/// The filter's length when the rate goes up. Going down it is this times the
/// step, so that the slope keeps its width in output frames.
const FILTER: usize = 256;
const MAX_FILTER: usize = 4096;
/// The most zeros put in front to make the place exact.
const MAX_LEAD: u32 = 4096;

/// Converts interleaved float between two rates. Streaming: the memory
/// doesn't grow with the file.
pub struct Resampler {
    inner: Async<f32>,
    from: u32,
    to: u32,
    channels: usize,
    /// One block, interleaved; the first `filled` samples are waiting.
    input: Vec<f32>,
    filled: usize,
    /// Room for what one block gives, interleaved.
    output: Vec<f32>,
    /// Output frames still to drop: they come before the first input frame.
    skip: usize,
    /// Samples (not frames) pushed.
    pushed: u64,
    /// Frames given to the sink.
    given: u64,
}

impl Resampler {
    /// A converter from `from` Hz to `to` Hz, which differ. `Unsupported`
    /// outside 1 000 to 768 000 Hz, for a factor over 256, or for 0 or over
    /// 64 channels.
    pub fn new(from: u32, to: u32, channels: u16) -> Result<Resampler, MediaError> {
        let (low, high) = (u64::from(from.min(to)), u64::from(from.max(to)));
        if !RATES.contains(&from) || !RATES.contains(&to) || high > low * MAX_FACTOR {
            return Err(MediaError::Unsupported(format!(
                "{from} Hz can't be converted to {to} Hz"
            )));
        }
        if channels == 0 || channels > MAX_CHANNELS {
            return Err(MediaError::Unsupported(format!(
                "{channels} channels can't be converted to another rate"
            )));
        }
        let (mut resampler, half) = Resampler::between(from, to, channels)?;

        // Output frame k is read at input frame (k + 1) · from / to − filter / 2
        // (the library steps before it reads). With `lead` zeros in front, the
        // frame that falls on input frame 0 is a whole number whenever
        // (filter / 2 + lead) · to is divisible by from. Between odd rates that
        // would take too many zeros: there it is rounded, half a frame at most.
        let step = from / gcd(from, to);
        let lead = if step <= MAX_LEAD {
            (step - half % step) % step
        } else {
            0
        };
        let first = scale_frames(u64::from(half + lead), from, to);

        resampler.skip = (first as usize).saturating_sub(1);
        // All that these give is skipped, so the sink is never called.
        let zeros = vec![0.0; lead as usize * usize::from(channels)];
        resampler.push(&zeros, &mut |_| Ok(()))?;
        resampler.pushed = 0;
        Ok(resampler)
    }

    /// A bare converter that makes `to` frames of every `from`, whatever
    /// their rates, and half its filter's length. Nothing is skipped: output
    /// frame k is read at input frame (k + 1) · from / to − that half.
    pub(crate) fn between(
        from: u32,
        to: u32,
        channels: u16,
    ) -> Result<(Resampler, u32), MediaError> {
        let channels = usize::from(channels);
        let mut block = BLOCK;
        while block as u64 * u64::from(to) > MAX_BLOCK_OUT * u64::from(from) {
            block /= 2;
        }
        // A multiple of 8, so the filter that is built has this very length.
        let filter = (FILTER * from.div_ceil(to) as usize).min(MAX_FILTER);
        let parameters = SincInterpolationParameters {
            sinc_len: filter,
            f_cutoff: None,
            oversampling_factor: 256,
            interpolation: SincInterpolationType::Cubic,
            window: WindowFunction::BlackmanHarris2,
        };
        let inner = Async::new_sinc(
            f64::from(to) / f64::from(from),
            1.0,
            &parameters,
            block,
            channels,
            FixedAsync::Input,
        )
        .map_err(failed)?;

        let resampler = Resampler {
            from,
            to,
            channels,
            input: vec![0.0; block * channels],
            filled: 0,
            output: vec![0.0; inner.output_frames_max() * channels],
            skip: 0,
            pushed: 0,
            given: 0,
            inner,
        };
        Ok((resampler, (filter / 2) as u32))
    }

    /// Takes the next frames: whole frames, any number. Non-finite samples
    /// count as 0. What is ready goes to `sink`; its error comes back as it is.
    pub fn push(
        &mut self,
        frames: &[f32],
        sink: &mut dyn FnMut(&[f32]) -> Result<(), MediaError>,
    ) -> Result<(), MediaError> {
        let mut rest = frames;
        while !rest.is_empty() {
            let room = self.input.get_mut(self.filled..).unwrap_or_default();
            let (now, later) = rest.split_at(room.len().min(rest.len()));
            for (to, from) in room.iter_mut().zip(now) {
                *to = if from.is_finite() { *from } else { 0.0 };
            }
            self.filled += now.len();
            self.pushed += now.len() as u64;
            rest = later;
            if self.filled == self.input.len() {
                self.convert_block(u64::MAX, sink)?;
            }
        }
        Ok(())
    }

    /// Flushes the tail. Returns the frames given in all: exactly what the
    /// pushed frames are at the new rate, rounded to the nearest.
    pub fn finish(
        mut self,
        sink: &mut dyn FnMut(&[f32]) -> Result<(), MediaError>,
    ) -> Result<u64, MediaError> {
        let total = scale_frames(self.pushed / self.channels as u64, self.from, self.to);
        // The filter reads past a frame before it gives it, so `given` is
        // below `total` here, and zeros bring the rest out.
        while self.given < total {
            self.input
                .get_mut(self.filled..)
                .unwrap_or_default()
                .fill(0.0);
            self.convert_block(total - self.given, sink)?;
        }
        Ok(self.given)
    }

    /// Converts the full `input` and gives `most` frames of it at most.
    fn convert_block(
        &mut self,
        most: u64,
        sink: &mut dyn FnMut(&[f32]) -> Result<(), MediaError>,
    ) -> Result<(), MediaError> {
        let channels = self.channels;
        let (frames_in, frames_out) = (self.input.len() / channels, self.output.len() / channels);
        let input = InterleavedSlice::new(&self.input[..], channels, frames_in).map_err(failed)?;
        let mut output = InterleavedSlice::new_mut(&mut self.output[..], channels, frames_out)
            .map_err(failed)?;
        let (_, made) = self
            .inner
            .process_into_buffer(&input, &mut output, None)
            .map_err(failed)?;
        self.filled = 0;
        let start = self.skip.min(made);
        self.skip -= start;
        let frames = ((made - start) as u64).min(most);
        let end = start + frames as usize;
        if let Some(ready) = self.output.get(start * channels..end * channels)
            && !ready.is_empty()
        {
            self.given += frames;
            sink(ready)?;
        }
        Ok(())
    }
}

/// The library's own errors are about buffer sizes, which fit here.
fn failed(e: impl std::fmt::Display) -> MediaError {
    MediaError::Unsupported(format!("sample-rate conversion failed: {e}"))
}

pub(crate) fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd(b, a % b) }
}
