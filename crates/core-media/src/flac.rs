//! A FLAC writer (RFC 9639): 16 or 24 bits, mono or stereo, at any rate
//! an export takes. It works one block at a time, so a file of any length
//! takes the same memory.
//!
//! The file is `fLaC`, one STREAMINFO block and the frames. A channel of a
//! block is a constant, a fixed predictor of order 0 to 4 with Rice-coded
//! residuals, or the samples themselves, whichever is shortest; a stereo
//! block may code the channels' difference or their mean for one of them.
//! There are no linear predictors, which would save a few per cent more.
//!
//! STREAMINFO is written empty first and patched by [`FlacWriter::finish`]
//! with the frame count, the frame sizes and the MD5 of the samples, which
//! a decoder checks its own output against.

use crate::MediaError;
use md5::{Digest as _, Md5};
use std::fs::File;
use std::io::{Seek, SeekFrom, Write};

/// Samples a channel in a block (the last may be shorter).
const BLOCK: usize = 4096;
/// Where STREAMINFO's 34 bytes start: after `fLaC` and the block's header.
const INFO_AT: u64 = 8;
const INFO_LEN: usize = 34;
/// The most samples a channel STREAMINFO can count (36 bits).
const MAX_FRAMES: u64 = (1 << 36) - 1;
/// The highest fixed predictor.
const MAX_ORDER: usize = 4;
/// The most Rice partitions tried: 2^6.
const MAX_PARTITION_ORDER: u32 = 6;
/// The highest Rice parameter of the 4-bit and the 5-bit method.
const MAX_RICE_4: u32 = 14;
const MAX_RICE_5: u32 = 30;

/// Bits, most significant first.
#[derive(Debug, Default)]
struct Bits {
    bytes: Vec<u8>,
    /// The bits not yet in `bytes`: the low `held` ones.
    hold: u64,
    held: u32,
}

impl Bits {
    /// Appends the low `n` (at most 32) bits of `v`.
    fn put(&mut self, v: u64, n: u32) {
        self.hold = self.hold << n | v & ((1 << n) - 1);
        self.held += n;
        while self.held >= 8 {
            self.held -= 8;
            self.bytes.push((self.hold >> self.held) as u8);
        }
    }

    /// Appends `zeros` 0 bits and a 1.
    fn unary(&mut self, mut zeros: u64) {
        while zeros >= 32 {
            self.put(0, 32);
            zeros -= 32;
        }
        self.put(1, zeros as u32 + 1);
    }

    /// Fills the last byte with 0 bits.
    fn align(&mut self) {
        if self.held > 0 {
            self.put(0, 8 - self.held);
        }
    }
}

/// CRC-8 with polynomial 0x07, of a frame's header.
fn crc8(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0, |crc, b| {
        (0..8).fold(crc ^ b, |c, _| {
            c << 1 ^ if c & 0x80 != 0 { 0x07 } else { 0 }
        })
    })
}

/// CRC-16 with polynomial 0x8005 of one byte after `crc`.
const fn crc16_byte(crc: u16, byte: u8) -> u16 {
    let mut c = crc ^ (byte as u16) << 8;
    let mut i = 0;
    while i < 8 {
        c = c << 1 ^ if c & 0x8000 != 0 { 0x8005 } else { 0 };
        i += 1;
    }
    c
}

/// The CRC-16 of each byte, for a whole frame's.
const CRC16: [u16; 256] = {
    let mut t = [0; 256];
    let mut i = 0;
    while i < 256 {
        #[allow(clippy::indexing_slicing)]
        {
            t[i] = crc16_byte(0, i as u8);
        }
        i += 1;
    }
    t
};

fn crc16(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0, |crc: u16, b| {
        let at = usize::from((crc >> 8) as u8 ^ b);
        crc << 8 ^ CRC16.get(at).copied().unwrap_or(0)
    })
}

/// `n` as UTF-8 codes a character, up to 36 bits.
fn put_number(out: &mut Bits, n: u64) {
    if n < 0x80 {
        out.put(n, 8);
        return;
    }
    // `more` bytes of 6 bits after a first of 6 less `more`.
    let more = (1..=6).find(|m| n < 1 << (6 * m + 6 - m)).unwrap_or(6);
    let lead = (0xFF00_u64 >> (more + 1)) & 0xFF;
    out.put(lead | n >> (6 * more), 8);
    for i in (0..more).rev() {
        out.put(0x80 | n >> (6 * i) & 0x3F, 8);
    }
}

/// How a channel of a block is written.
#[derive(Debug)]
enum Plan {
    Constant,
    /// The samples as they are.
    Verbatim,
    Fixed {
        order: usize,
        /// 2^this partitions, each with its Rice parameter.
        partition_order: u32,
        rice: Vec<u32>,
        /// The residuals after the first `order` samples, folded to
        /// 0, -1, 1, -2… as 0, 1, 2, 3….
        folded: Vec<u32>,
    },
}

/// A channel's samples with how to write them.
#[derive(Debug)]
struct Channel {
    samples: Vec<i32>,
    /// Bits a sample: the file's, and one more for a difference.
    bits: u32,
    plan: Plan,
    /// The bits it takes.
    cost: u64,
}

/// The Rice parameter for `part` and the bits its residuals take.
fn best_rice(part: &[u32]) -> (u32, u64) {
    let n = part.len() as u64;
    let sum: u64 = part.iter().map(|&v| u64::from(v)).sum();
    let cost = |k: u32| {
        let unary: u64 = part.iter().map(|&v| u64::from(v >> k)).sum();
        unary + n * u64::from(k + 1)
    };
    // The best is by the mean's magnitude: look on both sides of it.
    let near = (sum / n.max(1)).checked_ilog2().unwrap_or(0);
    (near.saturating_sub(1)..=(near + 1).min(MAX_RICE_5))
        .map(|k| (k, cost(k)))
        .min_by_key(|(_, c)| *c)
        .unwrap_or((0, cost(0)))
}

/// The partitions of the residuals of a block of `n` samples: the
/// partition order, each one's parameter, and the bits in all.
fn partition(folded: &[u32], n: usize, order: usize) -> (u32, Vec<u32>, u64) {
    let mut best: Option<(u32, Vec<u32>, u64)> = None;
    for p in 0..=MAX_PARTITION_ORDER {
        let size = n >> p;
        if size << p != n || size <= order {
            break;
        }
        let (first, rest) = folded.split_at((size - order).min(folded.len()));
        let mut rice = Vec::with_capacity(1 << p);
        let mut cost = 0;
        for part in std::iter::once(first).chain(rest.chunks(size)) {
            let (k, c) = best_rice(part);
            rice.push(k);
            cost += c;
        }
        cost += (rice.len() as u64) * u64::from(parameter_bits(&rice));
        if best.as_ref().is_none_or(|(_, _, c)| cost < *c) {
            best = Some((p, rice, cost));
        }
    }
    best.unwrap_or((0, vec![0], u64::MAX))
}

/// The width of a partition's parameter: 4 bits when every one fits.
fn parameter_bits(rice: &[u32]) -> u32 {
    if rice.iter().all(|&k| k <= MAX_RICE_4) {
        4
    } else {
        5
    }
}

impl Channel {
    fn plan(samples: Vec<i32>, bits: u32) -> Channel {
        let n = samples.len();
        // The header's 8 bits and the samples.
        let verbatim = 8 + n as u64 * u64::from(bits);
        let first = samples.first();
        if samples.iter().all(|s| Some(s) == first) {
            return Channel {
                samples,
                bits,
                plan: Plan::Constant,
                cost: 8 + u64::from(bits),
            };
        }
        // Each order's residuals are the differences of the last one's;
        // the order with the smallest is taken. 25 bits and 4 orders fit.
        let mut residual = samples.clone();
        let mut best = (0, u64::MAX, vec![]);
        for order in 0..=MAX_ORDER.min(n.saturating_sub(1)) {
            if order > 0 {
                residual = residual
                    .iter()
                    .zip(residual.iter().skip(1))
                    .map(|(a, b)| b - a)
                    .collect();
            }
            let size: u64 = residual.iter().map(|r| u64::from(r.unsigned_abs())).sum();
            if size < best.1 {
                best = (order, size, residual.clone());
            }
        }
        let (order, _, residual) = best;
        let folded: Vec<u32> = residual
            .iter()
            .map(|&r| (r << 1 ^ r >> 31) as u32)
            .collect();
        let (partition_order, rice, coded) = partition(&folded, n, order);
        // Its header, the first samples, the method and partition order.
        let cost = coded.saturating_add(8 + order as u64 * u64::from(bits) + 6);
        let (plan, cost) = if cost < verbatim {
            let plan = Plan::Fixed {
                order,
                partition_order,
                rice,
                folded,
            };
            (plan, cost)
        } else {
            (Plan::Verbatim, verbatim)
        };
        Channel {
            samples,
            bits,
            plan,
            cost,
        }
    }

    fn write(&self, out: &mut Bits) {
        let sample = |out: &mut Bits, s: i32| out.put(s as u32 as u64, self.bits);
        match &self.plan {
            Plan::Constant => {
                out.put(0, 8);
                sample(out, self.samples.first().copied().unwrap_or(0));
            }
            Plan::Verbatim => {
                out.put(1 << 1, 8);
                for &s in &self.samples {
                    sample(out, s);
                }
            }
            Plan::Fixed {
                order,
                partition_order,
                rice,
                folded,
            } => {
                out.put((8 | *order as u64) << 1, 8);
                for &s in self.samples.iter().take(*order) {
                    sample(out, s);
                }
                let width = parameter_bits(rice);
                out.put(u64::from(width == 5), 2);
                out.put(u64::from(*partition_order), 4);
                let size = self.samples.len() >> partition_order;
                let (first, rest) = folded.split_at((size - order).min(folded.len()));
                for (part, &k) in std::iter::once(first).chain(rest.chunks(size)).zip(rice) {
                    out.put(u64::from(k), width);
                    for &v in part {
                        out.unary(u64::from(v >> k));
                        out.put(u64::from(v), k);
                    }
                }
            }
        }
    }
}

/// A block's channels as they are written, and the header's code for them.
fn assign(mut channels: Vec<Vec<i32>>, bits: u32) -> (u64, Vec<Channel>) {
    let right = if channels.len() == 2 {
        channels.pop()
    } else {
        None
    };
    let left = channels.pop().unwrap_or_default();
    let Some(right) = right else {
        return (0, vec![Channel::plan(left, bits)]);
    };
    let pairs = || left.iter().zip(&right);
    let side: Vec<i32> = pairs().map(|(l, r)| l - r).collect();
    let mid: Vec<i32> = pairs().map(|(l, r)| (l + r) >> 1).collect();
    let side = Channel::plan(side, bits + 1);
    let mid = Channel::plan(mid, bits);
    let left = Channel::plan(left, bits);
    let right = Channel::plan(right, bits);
    let (l, r, m, s) = (left.cost, right.cost, mid.cost, side.cost);
    let ways = [(1, l + r), (8, l + s), (9, s + r), (10, m + s)];
    match ways.iter().min_by_key(|(_, c)| *c).map(|(code, _)| *code) {
        Some(8) => (8, vec![left, side]),
        Some(9) => (9, vec![side, right]),
        Some(10) => (10, vec![mid, side]),
        _ => (1, vec![left, right]),
    }
}

/// A frame header's code for `rate`: in Hz (13) or tens of Hz (14) after
/// the header's other fields when no code names it. 0 leaves it to
/// STREAMINFO, which Apple's decoder does not read back: only rates above
/// 65,535 Hz that are no multiple of 10, which no header can say.
fn rate_code(rate: u32) -> u64 {
    match rate {
        88_200 => 1,
        176_400 => 2,
        192_000 => 3,
        8_000 => 4,
        16_000 => 5,
        22_050 => 6,
        24_000 => 7,
        32_000 => 8,
        44_100 => 9,
        48_000 => 10,
        96_000 => 11,
        r if r <= 65_535 => 13,
        r if r % 10 == 0 && r <= 655_350 => 14,
        _ => 0,
    }
}

/// Writes one FLAC file's bytes to an open file.
#[derive(Debug)]
pub(crate) struct FlacWriter {
    file: File,
    channels: usize,
    bits: u32,
    rate: u32,
    md5: Md5,
    /// Interleaved samples waiting for a whole block.
    waiting: Vec<i32>,
    blocks: u64,
    frames: u64,
    /// The shortest and longest frame in bytes.
    sizes: Option<(u32, u32)>,
}

impl FlacWriter {
    /// Starts a file: `file` is empty, `channels` is 1 or 2, `bits` 16 or 24.
    pub(crate) fn new(
        mut file: File,
        rate: u32,
        channels: u16,
        bits: u32,
    ) -> Result<FlacWriter, MediaError> {
        file.write_all(b"fLaC")?;
        // The last metadata block, of kind 0 (STREAMINFO).
        file.write_all(&[0x80, 0, 0, INFO_LEN as u8])?;
        file.write_all(&[0; INFO_LEN])?;
        let channels = usize::from(channels);
        Ok(FlacWriter {
            file,
            channels,
            bits,
            rate,
            md5: Md5::new(),
            waiting: Vec::with_capacity(BLOCK * channels),
            blocks: 0,
            frames: 0,
            sizes: None,
        })
    }

    /// Appends interleaved samples (whole frames, within the bits).
    pub(crate) fn write(&mut self, mut samples: &[i32]) -> Result<(), MediaError> {
        let whole = BLOCK * self.channels;
        while !samples.is_empty() {
            let room = whole.saturating_sub(self.waiting.len()).min(samples.len());
            let (now, later) = samples.split_at(room);
            self.waiting.extend_from_slice(now);
            samples = later;
            if self.waiting.len() == whole {
                self.encode()?;
            }
        }
        Ok(())
    }

    /// Writes what waits as one frame.
    fn encode(&mut self) -> Result<(), MediaError> {
        let n = self.waiting.len() / self.channels;
        if self.frames.saturating_add(n as u64) > MAX_FRAMES {
            return Err(MediaError::Unsupported(
                "the audio is too long for a FLAC file".into(),
            ));
        }
        let bytes = self.bits as usize / 8;
        let raw: Vec<u8> = self
            .waiting
            .iter()
            .flat_map(|s| s.to_le_bytes().into_iter().take(bytes))
            .collect();
        self.md5.update(&raw);
        let channels = (0..self.channels)
            .map(|c| {
                let one = self.waiting.iter().skip(c).step_by(self.channels);
                one.copied().collect()
            })
            .collect();
        let (code, channels) = assign(channels, self.bits);
        let mut out = Bits::default();
        // Sync, and blocks of one size.
        out.put(0xFFF8, 16);
        out.put(if n == BLOCK { 12 } else { 7 }, 4);
        let rate = rate_code(self.rate);
        out.put(rate, 4);
        out.put(code, 4);
        out.put(if self.bits == 16 { 4 } else { 6 }, 3);
        out.put(0, 1);
        put_number(&mut out, self.blocks);
        if n != BLOCK {
            out.put(n as u64 - 1, 16);
        }
        match rate {
            13 => out.put(self.rate.into(), 16),
            14 => out.put(u64::from(self.rate / 10), 16),
            _ => {}
        }
        out.put(crc8(&out.bytes).into(), 8);
        for c in &channels {
            c.write(&mut out);
        }
        out.align();
        out.put(crc16(&out.bytes).into(), 16);
        self.file.write_all(&out.bytes)?;
        let size = out.bytes.len() as u32;
        self.sizes = Some(match self.sizes {
            Some((lo, hi)) => (lo.min(size), hi.max(size)),
            None => (size, size),
        });
        self.blocks += 1;
        self.frames += n as u64;
        self.waiting.clear();
        Ok(())
    }

    /// Writes the rest, patches STREAMINFO and syncs the file.
    pub(crate) fn finish(mut self) -> Result<(), MediaError> {
        if !self.waiting.is_empty() {
            self.encode()?;
        }
        // Data first, so a crash cannot persist a header beyond the data.
        self.file.sync_data()?;
        self.file.seek(SeekFrom::Start(INFO_AT))?;
        let info = self.stream_info();
        self.file.write_all(&info)?;
        self.file.sync_all()?;
        Ok(())
    }

    /// STREAMINFO's 34 bytes.
    fn stream_info(&self) -> Vec<u8> {
        let (shortest, longest) = self.sizes.unwrap_or((0, 0));
        let mut b = Vec::with_capacity(INFO_LEN);
        b.extend_from_slice(&(BLOCK as u16).to_be_bytes());
        b.extend_from_slice(&(BLOCK as u16).to_be_bytes());
        for size in [shortest, longest] {
            b.extend(size.to_be_bytes().into_iter().skip(1));
        }
        // 20 bits of rate, 3 of channels less one, 5 of bits less one, 36
        // of frames.
        let packed = u64::from(self.rate) << 44
            | (self.channels as u64).saturating_sub(1) << 41
            | u64::from(self.bits).saturating_sub(1) << 36
            | self.frames;
        b.extend_from_slice(&packed.to_be_bytes());
        b.extend_from_slice(&self.md5.clone().finalize());
        b
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_checks_are_the_formats() {
        let coded = |n: u64| {
            let mut b = Bits::default();
            put_number(&mut b, n);
            b.bytes
        };
        for c in ['a', 'é', '€', '𝄞'] {
            assert_eq!(coded(c.into()), c.to_string().as_bytes());
        }
        assert_eq!(coded(0x7FFF_FFFF), [0xFD, 0xBF, 0xBF, 0xBF, 0xBF, 0xBF]);
        assert_eq!(coded(1 << 31), [0xFE, 0x82, 0x80, 0x80, 0x80, 0x80, 0x80]);
        assert_eq!((crc8(b"123456789"), crc16(b"123456789")), (0xF4, 0xFEE8));
    }
}
