//! WAV files, read only (the writer is in [`crate::export`]): PCM at 16, 24
//! and 32 bits and 32-bit float, 1–64 channels, plain or
//! `WAVE_FORMAT_EXTENSIBLE`. The files come from anywhere, so no size in the
//! header is trusted: the chunk walk is bounded, nothing is allocated from a
//! declared size, and the frames are those the file really holds. Reads are
//! positioned, as [`crate::caf`]'s are.

use crate::MediaError;
use crate::caf::{INT16_SCALE, INT24_SCALE, read_full};
use std::fs::{File, OpenOptions};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

/// The most channels read.
pub const MAX_CHANNELS: u16 = 64;
/// Chunks looked at before the audio; more is refused (a file of empty
/// chunks would take minutes).
pub const MAX_CHUNKS: u32 = 1024;

/// The highest sample rate read, [`crate::caf::CafReader`]'s limit.
const MAX_RATE: u32 = 768_000;
/// Full scale of a 32-bit integer sample.
const INT32_SCALE: f32 = 2_147_483_648.0;
const TAG_PCM: u16 = 1;
const TAG_FLOAT: u16 = 3;
const TAG_EXTENSIBLE: u16 = 0xFFFE;
/// An fmt body without an extension.
const FMT_PLAIN: usize = 16;
/// An fmt body with the `WAVE_FORMAT_EXTENSIBLE` extension.
const FMT_EXTENSIBLE: usize = 40;
/// The subformat after its first two bytes, which are a format tag.
const SUBFORMAT_TAIL: [u8; 14] = [
    0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71,
];

/// How a WAV file stores a sample (little-endian).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WavEncoding {
    /// 16-bit integer.
    Int16,
    /// 24-bit integer, packed in 3 bytes.
    Int24,
    /// 32-bit integer.
    Int32,
    /// 32-bit float.
    Float32,
}

impl WavEncoding {
    /// Bytes per sample.
    pub fn bytes(self) -> usize {
        match self {
            WavEncoding::Int16 => 2,
            WavEncoding::Int24 => 3,
            WavEncoding::Int32 | WavEncoding::Float32 => 4,
        }
    }
}

/// What a WAV file holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WavInfo {
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// 1 to [`MAX_CHANNELS`].
    pub channels: u16,
    /// Sample format.
    pub encoding: WavEncoding,
    /// Whole frames present (the declared size, cut to the file).
    pub frames: u64,
    /// File offset of the first sample byte.
    pub data_offset: u64,
}

impl WavInfo {
    fn frame_bytes(&self) -> usize {
        self.encoding.bytes() * usize::from(self.channels)
    }
}

/// Reads a WAV file.
#[derive(Debug)]
pub struct WavReader {
    file: File,
    info: WavInfo,
}

fn le_u16(b: &[u8], at: usize) -> u16 {
    match b.get(at..at + 2) {
        Some([a, b]) => u16::from_le_bytes([*a, *b]),
        _ => 0,
    }
}

fn le_u32(b: &[u8], at: usize) -> u32 {
    u32::from(le_u16(b, at)) | u32::from(le_u16(b, at + 2)) << 16
}

/// Rate, channels and encoding of an fmt body (its first 40 bytes at most),
/// or why it isn't read.
fn parse_fmt(fmt: &[u8]) -> Result<(u32, u16, WavEncoding), String> {
    let mut tag = le_u16(fmt, 0);
    let channels = le_u16(fmt, 2);
    let rate = le_u32(fmt, 4);
    let align = le_u16(fmt, 12);
    let bits = le_u16(fmt, 14);
    let extensible = tag == TAG_EXTENSIBLE;
    if fmt.len() < FMT_PLAIN || (extensible && fmt.len() < FMT_EXTENSIBLE) {
        return Err("damaged fmt chunk".into());
    }
    if extensible {
        if fmt.get(26..FMT_EXTENSIBLE) != Some(SUBFORMAT_TAIL.as_slice()) {
            return Err("a WAV with an unknown subformat isn't read".into());
        }
        tag = le_u16(fmt, 24);
    }
    let encoding = match (tag, bits) {
        (TAG_PCM, 16) => WavEncoding::Int16,
        (TAG_PCM, 24) => WavEncoding::Int24,
        (TAG_PCM, 32) => WavEncoding::Int32,
        (TAG_FLOAT, 32) => WavEncoding::Float32,
        (TAG_PCM | TAG_FLOAT, n) => {
            return Err(format!(
                "{n}-bit WAV isn't read; use 16, 24 or 32-bit PCM or 32-bit float"
            ));
        }
        (tag, _) => return Err(format!("a compressed WAV (format {tag}) isn't read")),
    };
    // Valid bits are left-justified, so the samples read at the container
    // size whatever the count; 0 (a writer that left it unset) means all.
    let valid = le_u16(fmt, 18);
    if extensible && valid > bits {
        return Err(format!("{valid} valid bits in a {bits}-bit sample"));
    }
    if !(1..=MAX_CHANNELS).contains(&channels) {
        return Err(format!(
            "{channels} channels (1 to {MAX_CHANNELS} are read)"
        ));
    }
    if !(1..=MAX_RATE).contains(&rate) {
        return Err(format!("a sample rate of {rate}"));
    }
    if usize::from(align) != encoding.bytes() * usize::from(channels) {
        return Err(format!(
            "a block align of {align} for {channels} channels of {bits} bits"
        ));
    }
    Ok((rate, channels, encoding))
}

impl WavReader {
    /// Opens and checks `path`. Anything but a regular file is refused, and
    /// a FIFO never blocks.
    pub fn open(path: &Path) -> Result<WavReader, MediaError> {
        let refuse = |why: &str| MediaError::Unsupported(format!("{}: {why}", path.display()));
        let not_regular = || refuse("not a regular file");
        // Before opening, as opening a device can act on it; and again on
        // the open file, which may have been swapped in between (hence
        // `O_NONBLOCK`: it means nothing for a regular file).
        if !std::fs::metadata(path)?.is_file() {
            return Err(not_regular());
        }
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)?;
        let meta = file.metadata()?;
        if !meta.is_file() {
            return Err(not_regular());
        }

        let mut head = [0u8; 12];
        let got = read_full(&file, &mut head, 0)?;
        match (head.get(..4), head.get(8..)) {
            (Some(b"RIFF"), Some(b"WAVE")) if got == head.len() => {}
            (Some(b"RF64" | b"BW64"), _) => {
                return Err(refuse("WAV files over 4 GB (RF64) aren't read yet"));
            }
            _ => return Err(refuse("not a WAV file")),
        }

        // At most `MAX_CHUNKS` steps of under 2^33 bytes: `pos` can't
        // overflow.
        let mut pos = head.len() as u64;
        let mut fmt: Option<([u8; FMT_EXTENSIBLE], usize)> = None;
        let mut looked = 0u32;
        let declared = loop {
            let mut ch = [0u8; 8];
            if read_full(&file, &mut ch, pos)? < ch.len() {
                return Err(refuse("no data chunk"));
            }
            let size = le_u32(&ch, 4);
            pos += ch.len() as u64;
            if ch.starts_with(b"data") {
                break size;
            }
            looked += 1;
            if looked > MAX_CHUNKS {
                return Err(refuse("too many chunks"));
            }
            if ch.starts_with(b"fmt ") && fmt.is_none() {
                let mut body = [0u8; FMT_EXTENSIBLE];
                let want = body.len().min(size as usize);
                let got = read_full(&file, body.get_mut(..want).unwrap_or(&mut []), pos)?;
                if got < FMT_PLAIN {
                    return Err(refuse("damaged fmt chunk"));
                }
                fmt = Some((body, got));
            }
            pos += u64::from(size) + u64::from(size % 2);
        };
        let (body, len) = fmt.ok_or_else(|| refuse("no fmt chunk before the audio"))?;
        let (sample_rate, channels, encoding) =
            parse_fmt(body.get(..len).unwrap_or(&[])).map_err(|why| refuse(&why))?;
        let mut info = WavInfo {
            sample_rate,
            channels,
            encoding,
            frames: 0,
            data_offset: pos,
        };
        let present = meta.len().saturating_sub(pos);
        info.frames = u64::from(declared).min(present) / info.frame_bytes() as u64;
        Ok(WavReader { file, info })
    }

    /// What the file holds.
    pub fn info(&self) -> &WavInfo {
        &self.info
    }

    /// Reads frames from `start` into `out` (interleaved float, as many
    /// whole frames as fit); returns the frames read, fewer at the end or
    /// when the file is shorter than it was. `scratch` is reused. Float
    /// samples are handed on as they are, non-finite ones too.
    pub fn read(
        &self,
        start: u64,
        out: &mut [f32],
        scratch: &mut Vec<u8>,
    ) -> Result<usize, MediaError> {
        let i = &self.info;
        let ch = usize::from(i.channels);
        let want = (out.len() / ch) as u64;
        let n = want.min(i.frames.saturating_sub(start)) as usize;
        if n == 0 {
            return Ok(0);
        }
        let fb = i.frame_bytes();
        scratch.resize(n * fb, 0);
        let at = i.data_offset + start * fb as u64;
        let got = read_full(&self.file, scratch, at)? / fb;
        let samples = scratch.chunks_exact(i.encoding.bytes());
        for (o, b) in out.iter_mut().zip(samples).take(got * ch) {
            *o = match (i.encoding, b) {
                (WavEncoding::Int16, [a, b]) => {
                    f32::from(i16::from_le_bytes([*a, *b])) / INT16_SCALE
                }
                (WavEncoding::Int24, [a, b, c]) => {
                    // Sign-extend via the top byte.
                    (i32::from_le_bytes([0, *a, *b, *c]) >> 8) as f32 / INT24_SCALE
                }
                (WavEncoding::Int32, [a, b, c, d]) => {
                    i32::from_le_bytes([*a, *b, *c, *d]) as f32 / INT32_SCALE
                }
                (WavEncoding::Float32, [a, b, c, d]) => f32::from_le_bytes([*a, *b, *c, *d]),
                _ => 0.0,
            };
        }
        Ok(got)
    }
}
