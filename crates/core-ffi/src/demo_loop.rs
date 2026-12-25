//! The audio of the demo with audio: the file its "Loop" track plays,
//! made here and written into the new song's package, so the demo opens
//! with sound and no missing file.

use std::path::Path;

use core_media::export::{Container, ExportFormat, PcmWriter};
use core_model::format::BitDepth;

use crate::error::VizError;

/// The file's rate, as the demo's media item says.
pub const RATE: u32 = 48_000;
/// Its channels.
pub const CHANNELS: u16 = 2;
/// Its length in frames.
pub const FRAMES: usize = 384_000;

/// Frames of an eighth note at the demo's 120 BPM.
const EIGHTH: usize = 12_000;

/// White noise from a fixed seed: the same loop every time.
struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f32 {
        // xorshift32
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
}

/// Four bars of a plain drum pattern, interleaved stereo: a kick on beats
/// 1 and 3, a snare on 2 and 4 and a hat on every eighth, a little to the
/// right. It has no pitch to clash with the demo's chords.
pub fn samples() -> Vec<f32> {
    let mut noise = Noise(0x5EED_1234);
    let mut out = Vec::with_capacity(FRAMES * usize::from(CHANNELS));
    let mut phase = 0.0f32;
    for n in 0..FRAMES {
        let (eighth, at) = (n / EIGHTH, n % EIGHTH);
        let t = at as f32 / RATE as f32;
        if at == 0 {
            phase = 0.0;
        }
        let white = noise.next();
        // Each hit has died away by the next eighth: the last one leaves
        // no click where the loop ends.
        let hat = white * (-t * 90.0).exp() * 0.10;
        let hit = match eighth % 4 {
            0 => {
                let hz = 48.0 + 110.0 * (-t * 35.0).exp();
                phase = (phase + hz / RATE as f32).fract();
                (phase * std::f32::consts::TAU).sin() * (-t * 18.0).exp() * 0.5
            }
            2 => {
                let body = (t * 190.0 * std::f32::consts::TAU).sin() * 0.12;
                (white * 0.22 + body) * (-t * 26.0).exp()
            }
            _ => 0.0,
        };
        out.push(hit + hat * 0.7);
        out.push(hit + hat);
    }
    out
}

/// Writes the loop to `path` (never over a file already there), with the
/// folders above it.
pub fn write(path: &Path) -> Result<(), VizError> {
    let failed = |e: String| VizError::Io {
        message: format!("{} could not be written ({e}).", path.display()),
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| failed(e.to_string()))?;
    }
    let format = ExportFormat {
        container: Container::Caf,
        depth: BitDepth::Int24,
        rate: RATE,
        dither: false,
        dither_stream: 0,
    };
    let mut w = PcmWriter::create(path, &format, CHANNELS).map_err(|e| failed(e.to_string()))?;
    let written = w.write(&samples()).and_then(|()| w.finish().map(|_| ()));
    written.map_err(|e| {
        // Ours: `create` made it.
        let _ = std::fs::remove_file(path);
        failed(e.to_string())
    })
}
