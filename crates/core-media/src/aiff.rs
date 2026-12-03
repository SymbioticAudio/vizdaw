//! AIFF and AIFF-C files, read only (the writer is in [`crate::export`]):
//! big-endian PCM of 1 to 32 bits (read at its container size, 1 to 4 bytes),
//! and in AIFF-C also `NONE` and `twos` (the same), `sowt` (little-endian
//! PCM), `fl32` and `fl64` (big-endian float) and `raw ` (8-bit unsigned).
//! 1–64 channels. Only `COMM` and `SSND` are read; every other chunk is
//! stepped over by its declared length, so no tag in a file is ever parsed
//! (host track H4, Task 4 review C1: the library's AIFF reader handed its
//! `ID3 ` chunks to an ID3v2 parser that nests without a limit).
//!
//! The files come from anywhere, so no size in the header is trusted: the
//! chunk walk is bounded, nothing is allocated from a declared size, and the
//! frames are those the file really holds (a cut file reads what is there,
//! as the system importer does). Reads are positioned, as
//! [`crate::wav`]'s are. Leading ID3v2 tags are skipped, as for the other
//! kinds.

use crate::MediaError;
use crate::caf::{INT16_SCALE, INT24_SCALE, read_full};
use crate::import::{open_regular, past_id3};
use std::fs::File;
use std::path::Path;

/// The most channels read.
pub const MAX_CHANNELS: u16 = 64;
/// Chunks looked at; more is refused (a file of empty chunks would take
/// minutes).
pub const MAX_CHUNKS: u32 = 1024;
/// The highest sample rate read, [`crate::caf::CafReader`]'s limit.
const MAX_RATE: u32 = 768_000;
/// Full scale of an 8-bit and a 32-bit integer sample.
const INT8_SCALE: f32 = 128.0;
const INT32_SCALE: f32 = 2_147_483_648.0;
/// `COMM` in an AIFF: channels, frames, bits, the 80-bit rate.
const COMM_AIFF: usize = 18;
/// `COMM` in an AIFF-C: then the compression type (its name isn't read).
const COMM_AIFC: usize = 22;

/// How an AIFF file stores a sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiffEncoding {
    /// Signed integer of 1 to 4 bytes, big-endian, or little-endian
    /// (`sowt`). Fewer bits than the container are left-justified, so the
    /// container's scale is right for them.
    Int {
        /// Bytes per sample.
        bytes: u8,
        /// Little-endian.
        little: bool,
    },
    /// 8-bit unsigned (`raw `), 128 is silence.
    UInt8,
    /// 32-bit float, big-endian.
    Float32,
    /// 64-bit float, big-endian.
    Float64,
}

impl AiffEncoding {
    /// Bytes per sample.
    pub fn bytes(self) -> usize {
        match self {
            AiffEncoding::Int { bytes, .. } => usize::from(bytes),
            AiffEncoding::UInt8 => 1,
            AiffEncoding::Float32 => 4,
            AiffEncoding::Float64 => 8,
        }
    }
}

/// What an AIFF file holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiffInfo {
    /// Sample rate in Hz (the file's 80-bit rate, rounded to the nearest).
    pub sample_rate: u32,
    /// 1 to [`MAX_CHANNELS`].
    pub channels: u16,
    /// Sample format.
    pub encoding: AiffEncoding,
    /// Whole frames present (`COMM`'s count, cut to what the file holds).
    pub frames: u64,
    /// File offset of the first sample byte.
    pub data_offset: u64,
}

impl AiffInfo {
    fn frame_bytes(&self) -> usize {
        self.encoding.bytes() * usize::from(self.channels)
    }
}

/// Reads an AIFF or AIFF-C file.
#[derive(Debug)]
pub struct AiffReader {
    file: File,
    info: AiffInfo,
}

fn be_u16(b: &[u8], at: usize) -> u16 {
    match b.get(at..at + 2) {
        Some([a, b]) => u16::from_be_bytes([*a, *b]),
        _ => 0,
    }
}

fn be_u32(b: &[u8], at: usize) -> u32 {
    u32::from(be_u16(b, at)) << 16 | u32::from(be_u16(b, at + 2))
}

/// An 80-bit IEEE extended (sign, 15-bit exponent, 64-bit mantissa with its
/// integer bit), as `COMM` holds the rate.
fn extended(b: &[u8]) -> f64 {
    let exp = i32::from(be_u16(b, 0) & 0x7FFF);
    let mantissa = u64::from(be_u32(b, 2)) << 32 | u64::from(be_u32(b, 6));
    let v = mantissa as f64 * 2f64.powi(exp - 16_383 - 63);
    if be_u16(b, 0) & 0x8000 != 0 { -v } else { v }
}

/// Rate, channels and encoding of a `COMM` body (its first 22 bytes at
/// most), or why it isn't read.
fn parse_comm(comm: &[u8], aifc: bool) -> Result<(u32, u16, AiffEncoding, u64), String> {
    if comm.len() < if aifc { COMM_AIFC } else { COMM_AIFF } {
        return Err("damaged COMM chunk".into());
    }
    let channels = be_u16(comm, 0);
    let frames = u64::from(be_u32(comm, 2));
    let bits = be_u16(comm, 6);
    let rate = extended(comm.get(8..18).unwrap_or_default());
    let code: [u8; 4] = match comm.get(18..22) {
        Some(c) if aifc => c.try_into().unwrap_or(*b"NONE"),
        _ => *b"NONE",
    };
    let int = |little: bool| match bits {
        1..=32 => Ok(AiffEncoding::Int {
            bytes: bits.div_ceil(8) as u8,
            little,
        }),
        n => Err(format!(
            "{n}-bit AIFF isn't read; use 1 to 32-bit PCM or 32 or 64-bit float"
        )),
    };
    let encoding = match &code {
        b"NONE" | b"twos" => int(false)?,
        b"sowt" => int(true)?,
        b"fl32" | b"FL32" => AiffEncoding::Float32,
        b"fl64" | b"FL64" => AiffEncoding::Float64,
        b"raw " if bits == 8 => AiffEncoding::UInt8,
        _ => {
            let shown: String = code
                .iter()
                .map(|b| {
                    if b.is_ascii_graphic() || *b == b' ' {
                        char::from(*b)
                    } else {
                        '?'
                    }
                })
                .collect();
            return Err(format!("an AIFF-C compressed as '{shown}' isn't read"));
        }
    };
    if !(1..=MAX_CHANNELS).contains(&channels) {
        return Err(format!(
            "{channels} channels (1 to {MAX_CHANNELS} are read)"
        ));
    }
    let rounded = rate.round();
    if !(1.0..=f64::from(MAX_RATE)).contains(&rounded) {
        return Err(format!("a sample rate of {rate}"));
    }
    Ok((rounded as u32, channels, encoding, frames))
}

impl AiffReader {
    /// Opens and checks `path`, an AIFF or AIFF-C after any leading ID3v2
    /// tags. Anything but a regular file is refused, and a FIFO never
    /// blocks.
    pub fn open(path: &Path) -> Result<AiffReader, MediaError> {
        let refuse = |why: &str| MediaError::Unsupported(format!("{}: {why}", path.display()));
        let file = open_regular(path)?;
        let len = file.metadata()?.len();
        let base = past_id3(&file, len)?.ok_or_else(|| refuse("damaged 0.0 s in"))?;
        let mut head = [0u8; 12];
        let got = read_full(&file, &mut head, base)?;
        let aifc = match (head.get(..4), head.get(8..)) {
            (Some(b"FORM"), Some(b"AIFF")) if got == head.len() => false,
            (Some(b"FORM"), Some(b"AIFC")) if got == head.len() => true,
            _ => return Err(refuse("not an AIFF file")),
        };
        // Chunks in any order, by their declared lengths, to the end of the
        // file (the FORM size isn't trusted either). At most `MAX_CHUNKS`
        // steps of under 2^33 bytes: `pos` can't overflow.
        let mut pos = base + head.len() as u64;
        let mut comm: Option<([u8; COMM_AIFC], usize)> = None;
        // Where the samples start, and where the SSND chunk says they end.
        let mut ssnd: Option<(u64, u64)> = None;
        let mut looked = 0u32;
        while comm.is_none() || ssnd.is_none() {
            let mut ch = [0u8; 8];
            if read_full(&file, &mut ch, pos)? < ch.len() {
                break;
            }
            looked += 1;
            if looked > MAX_CHUNKS {
                return Err(refuse("too many chunks"));
            }
            let size = u64::from(be_u32(&ch, 4));
            let body = pos + ch.len() as u64;
            if ch.starts_with(b"COMM") && comm.is_none() {
                let mut b = [0u8; COMM_AIFC];
                let want = b.len().min(size as usize);
                let got = read_full(&file, b.get_mut(..want).unwrap_or(&mut []), body)?;
                // Short of its fields: refused at once, never stepped past.
                if got < if aifc { COMM_AIFC } else { COMM_AIFF } {
                    return Err(refuse("damaged COMM chunk"));
                }
                comm = Some((b, got));
            } else if ch.starts_with(b"SSND") && ssnd.is_none() {
                let mut b = [0u8; 8];
                if size < 8 || read_full(&file, &mut b, body)? < b.len() {
                    return Err(refuse("damaged SSND chunk"));
                }
                let offset = u64::from(be_u32(&b, 0));
                ssnd = Some((body + 8 + offset, body + size));
            }
            pos = body + size + size % 2;
        }
        let (body, got) = comm.ok_or_else(|| refuse("no COMM chunk"))?;
        let (sample_rate, channels, encoding, declared) =
            parse_comm(body.get(..got).unwrap_or(&[]), aifc).map_err(|why| refuse(&why))?;
        let (data_offset, data_end) = ssnd.unwrap_or((pos, pos));
        let mut info = AiffInfo {
            sample_rate,
            channels,
            encoding,
            frames: 0,
            data_offset,
        };
        let present = data_end.min(len).saturating_sub(data_offset);
        info.frames = declared.min(present / info.frame_bytes() as u64);
        Ok(AiffReader { file, info })
    }

    /// What the file holds.
    pub fn info(&self) -> &AiffInfo {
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
            *o = match i.encoding {
                AiffEncoding::Int { bytes, little } => {
                    // Into the top of an i32, most significant byte first.
                    let mut v = [0u8; 4];
                    if little {
                        v.iter_mut().zip(b.iter().rev()).for_each(|(d, s)| *d = *s);
                    } else {
                        v.iter_mut().zip(b).for_each(|(d, s)| *d = *s);
                    }
                    let full = i32::from_be_bytes(v);
                    match bytes {
                        1 => (full >> 24) as f32 / INT8_SCALE,
                        2 => (full >> 16) as f32 / INT16_SCALE,
                        3 => (full >> 8) as f32 / INT24_SCALE,
                        _ => full as f32 / INT32_SCALE,
                    }
                }
                AiffEncoding::UInt8 => {
                    (f32::from(b.first().copied().unwrap_or(128)) - 128.0) / INT8_SCALE
                }
                AiffEncoding::Float32 => match b {
                    [a, b, c, d] => f32::from_be_bytes([*a, *b, *c, *d]),
                    _ => 0.0,
                },
                AiffEncoding::Float64 => match b {
                    [a, b, c, d, e, f, g, h] => {
                        f64::from_be_bytes([*a, *b, *c, *d, *e, *f, *g, *h]) as f32
                    }
                    _ => 0.0,
                },
            };
        }
        Ok(got)
    }
}
