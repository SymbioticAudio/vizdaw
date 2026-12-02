//! Helpers shared by the WAV tests: WAV files built by hand, so a test can
//! lie about any field.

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
