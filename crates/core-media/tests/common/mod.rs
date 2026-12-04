//! Helpers shared by the media tests: WAV, AIFF, FLAC, MP3 and M4A files
//! built by hand, so a test can lie about any field, sines and what is left of
//! them after a conversion, a per-thread counting allocator and the fuzz case
//! count. `core-ffi`'s DAWproject tests take this file in too (`flac`).

#![allow(dead_code)]

fn chunk(out: &mut Vec<u8>, id: &[u8; 4], body: &[u8]) {
    out.extend_from_slice(id);
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(body);
    if body.len() % 2 == 1 {
        out.push(0);
    }
}

/// A WAV of these parts. `fmt` is the whole fmt body; `before` are chunks
/// between it and the data; every chunk is padded to an even length.
pub fn wav(fmt: &[u8], before: &[(&[u8; 4], &[u8])], data: &[u8]) -> Vec<u8> {
    let mut out = b"RIFF\0\0\0\0WAVE".to_vec();
    chunk(&mut out, b"fmt ", fmt);
    for (id, body) in before {
        chunk(&mut out, id, body);
    }
    chunk(&mut out, b"data", data);
    let size = out.len() as u32 - 8;
    out[4..8].copy_from_slice(&size.to_le_bytes());
    out
}

/// A 16-byte fmt body.
pub fn plain(tag: u16, channels: u16, rate: u32, bits: u16) -> Vec<u8> {
    let align = channels.wrapping_mul(bits / 8);
    let mut f = Vec::with_capacity(40);
    f.extend_from_slice(&tag.to_le_bytes());
    f.extend_from_slice(&channels.to_le_bytes());
    f.extend_from_slice(&rate.to_le_bytes());
    f.extend_from_slice(&rate.wrapping_mul(u32::from(align)).to_le_bytes());
    f.extend_from_slice(&align.to_le_bytes());
    f.extend_from_slice(&bits.to_le_bytes());
    f
}

/// A 40-byte 0xFFFE fmt body; `code` is the subformat's first two bytes.
pub fn extensible(code: u16, channels: u16, rate: u32, bits: u16, valid: u16) -> Vec<u8> {
    let mut f = plain(0xFFFE, channels, rate, bits);
    f.extend_from_slice(&22u16.to_le_bytes());
    f.extend_from_slice(&valid.to_le_bytes());
    // Channel mask: none given.
    f.extend_from_slice(&0u32.to_le_bytes());
    f.extend_from_slice(&code.to_le_bytes());
    f.extend_from_slice(&[0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71]);
    f
}

fn crc8(b: &[u8]) -> u8 {
    b.iter().fold(0u8, |mut c, x| {
        c ^= x;
        for _ in 0..8 {
            c = if c & 0x80 != 0 {
                (c << 1) ^ 0x07
            } else {
                c << 1
            };
        }
        c
    })
}

fn crc16(b: &[u8]) -> u16 {
    b.iter().fold(0u16, |mut c, x| {
        c ^= u16::from(*x) << 8;
        for _ in 0..8 {
            c = if c & 0x8000 != 0 {
                (c << 1) ^ 0x8005
            } else {
                c << 1
            };
        }
        c
    })
}

/// A FLAC frame number, UTF-8 coded.
fn utf8(n: usize) -> Vec<u8> {
    match n {
        0..0x80 => vec![n as u8],
        0x80..0x800 => vec![0xC0 | (n >> 6) as u8, 0x80 | (n & 0x3F) as u8],
        _ => {
            assert!(n < 0x10000, "{n} FLAC frames");
            vec![
                0xE0 | (n >> 12) as u8,
                0x80 | ((n >> 6) & 0x3F) as u8,
                0x80 | (n & 0x3F) as u8,
            ]
        }
    }
}

/// A mono 16-bit FLAC at `rate` of `samples`, in blocks of 4096 frames (the
/// last one shorter) with verbatim subframes, whose header says `total`
/// samples (0: the length isn't given), with no MD5.
pub fn flac_at(rate: u32, samples: &[i16], total: u64) -> Vec<u8> {
    let mut out = b"fLaC".to_vec();
    // STREAMINFO, the last metadata block: blocks of 4096, frame sizes
    // unknown, then the rate (20 bits), mono (3), 16 bits (5) and the total
    // (36), and no MD5.
    out.extend_from_slice(&[0x80, 0, 0, 34]);
    out.extend_from_slice(&[0x10, 0x00, 0x10, 0x00, 0, 0, 0, 0, 0, 0]);
    let packed: u64 = (u64::from(rate) << 44) | (15u64 << 36) | total;
    out.extend_from_slice(&packed.to_be_bytes());
    out.extend_from_slice(&[0; 16]);
    for (k, block) in samples.chunks(4096).enumerate() {
        // Sync and fixed blocks; 4096 frames, or the count at the end of the
        // header; 48 or 44.1 kHz, else the rate of STREAMINFO; mono, 16 bits;
        // the frame number.
        let short = block.len() < 4096;
        let rate_code = match rate {
            48_000 => 0xA,
            44_100 => 0x9,
            _ => 0,
        };
        let size_code = if short { 0x70 } else { 0xC0 };
        let mut frame = vec![0xFF, 0xF8, size_code | rate_code, 0x08];
        frame.extend(utf8(k));
        if short {
            frame.extend_from_slice(&(block.len() as u16 - 1).to_be_bytes());
        }
        frame.push(crc8(&frame));
        frame.push(0x02); // a verbatim subframe
        for s in block {
            frame.extend_from_slice(&s.to_be_bytes());
        }
        let c = crc16(&frame);
        frame.extend_from_slice(&c.to_be_bytes());
        out.extend_from_slice(&frame);
    }
    out
}

/// [`flac_at`] 48 kHz.
pub fn flac(samples: &[i16], total: u64) -> Vec<u8> {
    flac_at(48_000, samples, total)
}

/// `rate` as an 80-bit IEEE extended, big-endian (an AIFF `COMM` rate).
pub fn ext80(rate: u32) -> [u8; 10] {
    let mut out = [0u8; 10];
    if rate > 0 {
        let msb = 31 - rate.leading_zeros();
        out[..2].copy_from_slice(&((16_383 + msb) as u16).to_be_bytes());
        out[2..].copy_from_slice(&((u64::from(rate)) << (63 - msb)).to_be_bytes());
    }
    out
}

/// A `COMM` body: an AIFF's, or with `code` an AIFF-C's (and an empty name).
pub fn comm(channels: u16, frames: u32, bits: u16, rate: u32, code: Option<&[u8; 4]>) -> Vec<u8> {
    let mut b = channels.to_be_bytes().to_vec();
    b.extend_from_slice(&frames.to_be_bytes());
    b.extend_from_slice(&bits.to_be_bytes());
    b.extend_from_slice(&ext80(rate));
    if let Some(code) = code {
        b.extend_from_slice(code);
        b.extend_from_slice(&[0, 0]);
    }
    b
}

/// An `SSND` body: offset 0, block size 0, then `data`.
pub fn ssnd(data: &[u8]) -> Vec<u8> {
    [&[0u8; 8][..], data].concat()
}

/// A `FORM` file of `form` (`AIFF` or `AIFC`) holding these chunks, each
/// padded to an even length.
pub fn form(form: &[u8; 4], chunks: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut body = form.to_vec();
    for (id, b) in chunks {
        body.extend_from_slice(*id);
        body.extend_from_slice(&(b.len() as u32).to_be_bytes());
        body.extend_from_slice(b);
        if b.len() % 2 == 1 {
            body.push(0);
        }
    }
    [
        b"FORM".to_vec(),
        (body.len() as u32).to_be_bytes().to_vec(),
        body,
    ]
    .concat()
}

/// An AIFF by hand: `channels` of 16-bit samples at 48 kHz, `frames` of
/// them stated, `data` as it is.
pub fn aiff16(channels: u16, frames: u32, data: &[u8]) -> Vec<u8> {
    let mut comm = Vec::new();
    comm.extend_from_slice(&channels.to_be_bytes());
    comm.extend_from_slice(&frames.to_be_bytes());
    comm.extend_from_slice(&16u16.to_be_bytes());
    // 48 000 as an 80-bit extended.
    comm.extend_from_slice(&[0x40, 0x0E, 0xBB, 0x80, 0, 0, 0, 0, 0, 0]);
    let mut body = b"AIFF".to_vec();
    body.extend_from_slice(b"COMM");
    body.extend_from_slice(&(comm.len() as u32).to_be_bytes());
    body.extend(comm);
    body.extend_from_slice(b"SSND");
    body.extend_from_slice(&(data.len() as u32 + 8).to_be_bytes());
    body.extend_from_slice(&[0; 8]);
    body.extend_from_slice(data);
    let mut out = b"FORM".to_vec();
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    out.extend(body);
    out
}

/// An ID3v2.3 tag of `levels` CHAP frames, each inside the last (27 bytes a
/// level, no end but the size), as a hostile file nests them.
pub fn nested_chaps(levels: usize) -> Vec<u8> {
    let total = 27 * levels;
    let mut out = b"ID3\x03\x00\x00".to_vec();
    let size = total as u32;
    out.extend((0..4).rev().map(|k| ((size >> (7 * k)) & 0x7F) as u8));
    for k in 0..levels {
        out.extend_from_slice(b"CHAP");
        out.extend_from_slice(&((27 * (levels - k) - 10) as u32).to_be_bytes());
        out.extend_from_slice(&[0; 2 + 1 + 16]);
    }
    out
}

/// One silent MPEG-1 Layer III frame, 44.1 kHz stereo, no CRC, of the
/// bit rate with this index (1: 32 kbit/s, 9: 128, 14: 320): a header,
/// then zeros (side info and body).
pub fn mp3_frame(bit_rate_index: u8) -> Vec<u8> {
    mp3_frame_at(44_100, bit_rate_index)
}

/// [`mp3_frame`] at 44 100, 48 000 or 32 000 Hz.
pub fn mp3_frame_at(rate: usize, bit_rate_index: u8) -> Vec<u8> {
    let kbps = [
        0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
    ];
    let code = match rate {
        44_100 => 0,
        48_000 => 1,
        _ => 2,
    };
    let size = 144_000 * kbps[usize::from(bit_rate_index)] / rate;
    let mut f = vec![0u8; size];
    f[..4].copy_from_slice(&[0xFF, 0xFB, bit_rate_index << 4 | code << 2, 0x00]);
    f
}

/// An ISO box.
pub fn iso_box(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = (body.len() as u32 + 8).to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(body);
    out
}

/// A full box: version 0, no flags but `flags`.
fn full_box(kind: &[u8; 4], flags: u32, body: &[u8]) -> Vec<u8> {
    let mut b = flags.to_be_bytes().to_vec();
    b.extend_from_slice(body);
    iso_box(kind, &b)
}

/// An MPEG-4 descriptor (a length under 128).
fn descriptor(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![tag, body.len() as u8];
    out.extend_from_slice(body);
    out
}

/// The audio of an M4A built by [`mp4`].
#[derive(Debug, Clone, Copy)]
pub enum Codec<'a> {
    /// AAC with this decoder configuration.
    Aac(&'a [u8]),
    /// 16-bit ALAC with frames of 4096 (packets from [`alac_packet`]).
    Alac,
}

/// What an M4A built by [`mp4`] says besides its audio.
#[derive(Debug, Clone, Default)]
pub struct Said {
    /// An edit list in the track: its version and its (segment duration in
    /// the movie's time scale, media time) entries.
    pub edits: Option<(u8, Vec<(u64, i64)>)>,
    /// The roll distances of a `roll` sample group in the sample table
    /// (`sgpd` version 1, two bytes each).
    pub roll: Option<Vec<i16>>,
    /// An `iTunSMPB` tag's text, in `moov/udta/meta/ilst`.
    pub tag: Option<String>,
    /// The movie's time scale; the rate if `None`.
    pub movie_scale: Option<u32>,
    /// `moov` after `mdat`, as a writer that doesn't move it to the front
    /// leaves it.
    pub moov_last: bool,
    /// Bytes put as they are at the end of `moov`, and of `stbl`.
    pub in_moov: Vec<u8>,
    pub in_stbl: Vec<u8>,
}

/// An `iTunSMPB` text of these numbers, as the system encoder writes it.
pub fn smpb(skip: u32, padding: u32, frames: u64) -> String {
    format!(" 00000000 {skip:08X} {padding:08X} {frames:016X} 00000000 00000000 00000000")
}

/// A small M4A: one track of `codec` with `channels` at `rate` (also its
/// media time scale; its sample entry says half a rate over 65 535 Hz),
/// holding `packets` of the frames given with each, saying `said`.
pub fn mp4(
    codec: Codec<'_>,
    channels: u16,
    rate: u32,
    packets: &[(Vec<u8>, u32)],
    said: &Said,
) -> Vec<u8> {
    let n = packets.len() as u32;
    let duration: u32 = packets.iter().map(|p| p.1).sum();
    let movie_scale = said.movie_scale.unwrap_or(rate);
    let movie_duration = (u64::from(duration) * u64::from(movie_scale) / u64::from(rate)) as u32;
    let u32s = |v: &[u32]| -> Vec<u8> { v.iter().flat_map(|x| x.to_be_bytes()).collect() };
    let matrix = u32s(&[0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x4000_0000]);
    let moov = |offset: u32| {
        let mut mvhd = u32s(&[0, 0, movie_scale, movie_duration, 0x10000]);
        mvhd.extend_from_slice(&[1, 0]);
        mvhd.extend_from_slice(&[0; 10]);
        mvhd.extend_from_slice(&matrix);
        mvhd.extend_from_slice(&[0; 24]);
        mvhd.extend_from_slice(&2u32.to_be_bytes());
        let mut tkhd = u32s(&[0, 0, 1, 0, movie_duration, 0, 0]);
        tkhd.extend_from_slice(&[0, 0, 0, 0, 1, 0, 0, 0]);
        tkhd.extend_from_slice(&matrix);
        tkhd.extend_from_slice(&[0; 8]);
        let mut mdhd = u32s(&[0, 0, rate, duration]);
        mdhd.extend_from_slice(&[0x55, 0xC4, 0, 0]);
        let mut hdlr = vec![0; 4];
        hdlr.extend_from_slice(b"soun");
        hdlr.extend_from_slice(&[0; 13]);
        let dref = full_box(
            b"dref",
            0,
            &[&1u32.to_be_bytes()[..], &full_box(b"url ", 1, &[])].concat(),
        );
        let mut entry = vec![0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0];
        entry.extend_from_slice(&channels.to_be_bytes());
        entry.extend_from_slice(&[0, 16, 0, 0, 0, 0]);
        // A rate over 65 535 Hz doesn't fit: half of it, as one encoder writes.
        let in_entry = if rate > 65_535 { rate / 2 } else { rate };
        entry.extend_from_slice(&(in_entry << 16).to_be_bytes());
        let entry = match codec {
            Codec::Aac(config) => {
                let mut dcd = vec![0x40, 0x15, 0, 0, 0];
                dcd.extend_from_slice(&[0; 8]);
                dcd.extend(descriptor(0x05, config));
                let mut es = vec![0, 0, 0];
                es.extend(descriptor(0x04, &dcd));
                es.extend(descriptor(0x06, &[0x02]));
                entry.extend(full_box(b"esds", 0, &descriptor(0x03, &es)));
                iso_box(b"mp4a", &entry)
            }
            Codec::Alac => {
                let mut cookie = u32s(&[4096]);
                cookie.extend_from_slice(&[0, 16, 40, 10, 14]);
                cookie.push(channels as u8);
                cookie.extend_from_slice(&[0, 255]);
                cookie.extend(u32s(&[0, 0, rate]));
                entry.extend(full_box(b"alac", 0, &cookie));
                iso_box(b"alac", &entry)
            }
        };
        let stsd = full_box(b"stsd", 0, &[&1u32.to_be_bytes()[..], &entry].concat());
        // Runs of equal durations.
        let mut runs: Vec<(u32, u32)> = Vec::new();
        for p in packets {
            match runs.last_mut() {
                Some((count, d)) if *d == p.1 => *count += 1,
                _ => runs.push((1, p.1)),
            }
        }
        let mut stts = u32s(&[runs.len() as u32]);
        for (count, d) in &runs {
            stts.extend(u32s(&[*count, *d]));
        }
        let stts = full_box(b"stts", 0, &stts);
        let stsc = full_box(b"stsc", 0, &u32s(&[1, 1, n, 1]));
        let sizes: Vec<u32> = packets.iter().map(|p| p.0.len() as u32).collect();
        let stsz = full_box(b"stsz", 0, &[u32s(&[0, n]), u32s(&sizes)].concat());
        let stco = full_box(b"stco", 0, &u32s(&[1, offset]));
        let mut stbl = [stsd, stts, stsc, stsz, stco].concat();
        if let Some(roll) = &said.roll {
            let mut sgpd = vec![1, 0, 0, 0];
            sgpd.extend_from_slice(b"roll");
            sgpd.extend(u32s(&[2, roll.len() as u32]));
            for r in roll {
                sgpd.extend_from_slice(&r.to_be_bytes());
            }
            stbl.extend(iso_box(b"sgpd", &sgpd));
        }
        stbl.extend_from_slice(&said.in_stbl);
        let stbl = iso_box(b"stbl", &stbl);
        let minf = iso_box(
            b"minf",
            &[full_box(b"smhd", 0, &[0; 4]), iso_box(b"dinf", &dref), stbl].concat(),
        );
        let mdia = iso_box(
            b"mdia",
            &[
                full_box(b"mdhd", 0, &mdhd),
                full_box(b"hdlr", 0, &hdlr),
                minf,
            ]
            .concat(),
        );
        let mut trak = full_box(b"tkhd", 7, &tkhd);
        if let Some((version, entries)) = &said.edits {
            let mut elst = vec![*version, 0, 0, 0];
            elst.extend_from_slice(&(entries.len() as u32).to_be_bytes());
            for (d, t) in entries {
                if *version == 0 {
                    elst.extend_from_slice(&(*d as u32).to_be_bytes());
                    elst.extend_from_slice(&(*t as i32).to_be_bytes());
                } else {
                    elst.extend_from_slice(&d.to_be_bytes());
                    elst.extend_from_slice(&t.to_be_bytes());
                }
                elst.extend_from_slice(&[0, 1, 0, 0]);
            }
            trak.extend(iso_box(b"edts", &iso_box(b"elst", &elst)));
        }
        trak.extend(mdia);
        let mut moov = [full_box(b"mvhd", 0, &mvhd), iso_box(b"trak", &trak)].concat();
        if let Some(tag) = &said.tag {
            let mut data = vec![0, 0, 0, 1, 0, 0, 0, 0];
            data.extend_from_slice(tag.as_bytes());
            let item = [
                full_box(b"mean", 0, b"com.apple.iTunes"),
                full_box(b"name", 0, b"iTunSMPB"),
                iso_box(b"data", &data),
            ]
            .concat();
            let mut hdlr = vec![0; 4];
            hdlr.extend_from_slice(b"mdirappl");
            hdlr.extend_from_slice(&[0; 9]);
            let ilst = iso_box(b"ilst", &iso_box(b"----", &item));
            let meta = full_box(b"meta", 0, &[full_box(b"hdlr", 0, &hdlr), ilst].concat());
            moov.extend(iso_box(b"udta", &meta));
        }
        moov.extend_from_slice(&said.in_moov);
        iso_box(b"moov", &moov)
    };
    let ftyp = iso_box(b"ftyp", b"M4A \0\0\0\0M4A isom");
    let data: Vec<u8> = packets.iter().flat_map(|p| p.0.iter().copied()).collect();
    let mut out = ftyp.clone();
    if said.moov_last {
        out.extend(iso_box(b"mdat", &data));
        out.extend(moov((ftyp.len() + 8) as u32));
    } else {
        out.extend(moov((ftyp.len() + moov(0).len() + 8) as u32));
        out.extend(iso_box(b"mdat", &data));
    }
    out
}

/// A small AAC M4A: `packets` of 1024 frames each, with no edit list and no
/// tag (see [`mp4`]).
pub fn m4a(config: &[u8], channels: u16, rate: u32, packets: &[Vec<u8>]) -> Vec<u8> {
    let packets: Vec<(Vec<u8>, u32)> = packets.iter().map(|p| (p.clone(), 1024)).collect();
    mp4(
        Codec::Aac(config),
        channels,
        rate,
        &packets,
        &Said::default(),
    )
}

/// One mono ALAC packet that holds `samples` as they are (the format's
/// escape: no compression), 4096 of them or, for a last packet, fewer.
pub fn alac_packet(samples: &[i16]) -> Vec<u8> {
    let mut bits: Vec<bool> = Vec::new();
    let mut put = |v: u64, n: u32| {
        for i in (0..n).rev() {
            bits.push((v >> i) & 1 == 1);
        }
    };
    let partial = samples.len() != 4096;
    // A single channel element, tag 0, 12 unused bits, then "partial",
    // no shift, and "not compressed".
    put(0, 3 + 4 + 12);
    put(u64::from(partial), 1);
    put(0, 2);
    put(1, 1);
    if partial {
        put(samples.len() as u64, 32);
    }
    for s in samples {
        put(u64::from(*s as u16), 16);
    }
    bits.chunks(8)
        .map(|b| {
            b.iter()
                .enumerate()
                .fold(0u8, |a, (i, x)| a | (u8::from(*x) << (7 - i)))
        })
        .collect()
}

/// A mono 16-bit ALAC M4A of `samples` at `rate`, saying `said`.
pub fn alac_m4a(samples: &[i16], rate: u32, said: &Said) -> Vec<u8> {
    let packets: Vec<(Vec<u8>, u32)> = samples
        .chunks(4096)
        .map(|c| (alac_packet(c), c.len() as u32))
        .collect();
    mp4(Codec::Alac, 1, rate, &packets, said)
}

/// One silent AAC-LC packet, mono: a single channel element with no bands,
/// then the end.
pub const SILENT_AAC: [u8; 4] = [0x00, 0x00, 0x00, 0x07];

/// `n` frames at `from` Hz in frames at `to` Hz, rounded to the nearest.
pub fn scaled(n: u64, from: u32, to: u32) -> u64 {
    let (from, to) = (u64::from(from), u64::from(to));
    (n * to + from / 2) / from
}

/// Frames [`fit`] leaves out at each end: a sine that starts and stops hard
/// rings there.
pub const EDGE: usize = 600;

/// A sine, at phase 0 on frame 0.
pub fn sine(amplitude: f64, hz: f64, rate: u32, frames: usize) -> Vec<f32> {
    let w = std::f64::consts::TAU * hz / f64::from(rate);
    (0..frames)
        .map(|i| (amplitude * (w * i as f64).sin()) as f32)
        .collect()
}

/// What [`fit`] found.
#[derive(Debug, Clone, Copy)]
pub struct Fit {
    pub amplitude: f64,
    /// How many frames early the sine is, against phase 0 on frame 0.
    pub early: f64,
    /// The RMS of what isn't the sine.
    pub rest_rms: f64,
}

/// The least-squares sine of `hz` in `samples` (one channel).
pub fn fit(samples: &[f32], hz: f64, rate: u32) -> Fit {
    let w = std::f64::consts::TAU * hz / f64::from(rate);
    let inner = || {
        (EDGE..samples.len() - EDGE).map(|i| {
            let (s, c) = (w * i as f64).sin_cos();
            (s, c, f64::from(samples[i]))
        })
    };
    let (mut ss, mut sc, mut cc, mut sv, mut cv) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for (s, c, v) in inner() {
        ss += s * s;
        sc += s * c;
        cc += c * c;
        sv += s * v;
        cv += c * v;
    }
    let det = ss * cc - sc * sc;
    let (a, b) = ((sv * cc - cv * sc) / det, (cv * ss - sv * sc) / det);
    let rest: f64 = inner().map(|(s, c, v)| (v - a * s - b * c).powi(2)).sum();
    Fit {
        amplitude: a.hypot(b),
        early: b.atan2(a) / w,
        rest_rms: (rest / (samples.len() - 2 * EDGE) as f64).sqrt(),
    }
}

/// Channel `k` of `samples` (`channels` interleaved, at `rate`) is a 441 Hz
/// sine of `amplitude` that starts at phase 0 on frame 0, and nothing else:
/// within 0.01 dB and 0.05 frame, the rest at least 85 dB under full scale.
#[track_caller]
pub fn is_tone(samples: &[f32], channels: usize, k: usize, rate: u32, amplitude: f64) {
    let one: Vec<f32> = samples.iter().skip(k).step_by(channels).copied().collect();
    let f = fit(&one, 441.0, rate);
    let level = 20.0 * (f.amplitude / amplitude).log10();
    assert!(level.abs() < 0.01, "channel {k}: level {level} dB");
    assert!(f.early.abs() <= 0.05, "channel {k}: {} early", f.early);
    let rest = 20.0 * f.rest_rms.log10();
    assert!(rest < -85.0, "channel {k}: the rest is at {rest} dBFS");
}

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

/// Cases per property: `VIZDAW_FUZZ_CASES` (a long local run), else `n`.
pub fn cases(n: u32) -> u32 {
    std::env::var("VIZDAW_FUZZ_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(n)
}

thread_local! {
    static ARMED: Cell<bool> = const { Cell::new(false) };
    static LIVE: Cell<usize> = const { Cell::new(0) };
    static PEAK: Cell<usize> = const { Cell::new(0) };
    static TOTAL: Cell<usize> = const { Cell::new(0) };
}

/// Forwards to the system allocator and, on an armed thread, counts the
/// bytes allocated (in total and at the peak above the arming point). Other
/// threads' allocations are never counted (S8).
pub struct CountingAlloc;

fn grew(n: usize) {
    if ARMED.try_with(Cell::get).unwrap_or(false) {
        let _ = TOTAL.try_with(|t| t.set(t.get().saturating_add(n)));
        let _ = LIVE.try_with(|l| {
            let now = l.get().saturating_add(n);
            l.set(now);
            let _ = PEAK.try_with(|p| p.set(p.get().max(now)));
        });
    }
}

fn shrank(n: usize) {
    if ARMED.try_with(Cell::get).unwrap_or(false) {
        let _ = LIVE.try_with(|l| l.set(l.get().saturating_sub(n)));
    }
}

// SAFETY: every method forwards to `System` with the caller's arguments.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        grew(layout.size());
        // SAFETY: forwarded contract.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        shrank(layout.size());
        // SAFETY: forwarded contract.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        grew(layout.size());
        // SAFETY: forwarded contract.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // Counted as an allocation then a free: while it moves, both exist.
        grew(new_size);
        shrank(layout.size());
        // SAFETY: forwarded contract.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

/// What `measure` saw on its thread.
#[derive(Debug, Clone, Copy)]
pub struct Allocated {
    /// Every byte allocated, freed or not.
    pub total: usize,
    /// The most bytes held at once (counting only what `f` allocated).
    pub peak: usize,
}

/// Runs `f` with this thread's counting armed.
pub fn measure<T>(f: impl FnOnce() -> T) -> (T, Allocated) {
    LIVE.with(|l| l.set(0));
    PEAK.with(|p| p.set(0));
    TOTAL.with(|t| t.set(0));
    ARMED.with(|a| a.set(true));
    let out = f();
    ARMED.with(|a| a.set(false));
    let seen = Allocated {
        total: TOTAL.with(Cell::get),
        peak: PEAK.with(Cell::get),
    };
    (out, seen)
}
