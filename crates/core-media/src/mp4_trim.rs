//! Where an M4A's audio starts and how long it is, from the file's own numbers
//! (host track H4, Task 5): the encoder's delay comes off the start, as the
//! system importer leaves it out.
//!
//! What the system importer does, measured (preflight F6 and this task):
//! - An edit list counts only when the track's sample table has a `roll`
//!   sample group whose every roll distance is negative (or which has none).
//!   Without one the edit list is read as nothing, for AAC and ALAC alike.
//! - Empty edits (media time −1) are left out. One real edit gives the start
//!   (media time × rate ÷ media time scale) and the length (segment duration
//!   × rate ÷ movie time scale, a duration of 0 being "to the end"), both
//!   rounded down. With two or more the system plays the first alone; here
//!   such a file is refused, not cut.
//! - Without an edit list that counts, the `iTunSMPB` tag in
//!   `moov/udta/meta/ilst/----` gives the start (hex field 2) and the length
//!   (field 4). Its padding (field 3) changes nothing; a length of 0 makes the
//!   tag count for nothing.
//! - Neither: [`read`] gives `None`, and the caller decides (an AAC loses its
//!   usual 2112 frames, an ALAC nothing).
//!
//! The walk is bounded whatever the file says: at most [`MAX_BOXES`] box
//! headers are read, it follows fixed paths at most six boxes deep (under
//! the limit of eight), every read is positioned and holds at most
//! [`MAX_HELD`] bytes, and the arithmetic is checked. A box whose size is
//! impossible ends the walk at its level with what was found before it.

use crate::MediaError;
use std::cell::Cell;
use std::fs::File;
use std::os::unix::fs::FileExt;

/// The most box headers read in one walk.
const MAX_BOXES: u32 = 4096;
/// The most bytes of one box held at a time.
const MAX_HELD: u64 = 64 * 1024;
/// What is said of an M4A with more than one real edit.
pub(crate) const EDITED: &str = "an edited M4A isn't read";

/// Frames at the file's own rate: `skip` left out at the start, then at most
/// `frames` given (`None`: to the end).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Trim {
    /// Frames left out at the start.
    pub skip: u64,
    /// The most frames given after them.
    pub frames: Option<u64>,
}

/// The trim `file` states for its first sound track at `rate` (the decoder's
/// rate), or `None` when it states none. `Unsupported` with [`EDITED`] for
/// more than one real edit; the caller puts the path in front.
pub(crate) fn read(file: &File, rate: u32) -> Result<Option<Trim>, MediaError> {
    let len = file.metadata()?.len();
    let walk = Walk {
        file,
        boxes: Cell::new(0),
    };
    let top = Boxed {
        kind: *b"file",
        body: 0,
        end: len,
    };
    let Some(moov) = walk.find(top, b"moov") else {
        return Ok(None);
    };
    if let Some(trak) = walk.sound_track(moov) {
        let edit = walk.edit(moov, trak)?;
        if let Some(trim) = edit.and_then(|e| e.at(rate)) {
            return Ok(Some(trim));
        }
    }
    Ok(walk.tag(moov))
}

/// A box: its four-letter kind, where its body starts and where it ends.
#[derive(Debug, Clone, Copy)]
struct Boxed {
    kind: [u8; 4],
    body: u64,
    end: u64,
}

/// One edit, in the file's time scales.
#[derive(Debug, Clone, Copy)]
struct Edit {
    media_time: u64,
    media_scale: u32,
    duration: u64,
    movie_scale: u32,
}

/// `n` × `rate` ÷ `scale`, rounded down; `None` for a scale of 0. A result
/// over `u64` (a hostile file) becomes `u64::MAX`.
fn scaled(n: u64, rate: u32, scale: u32) -> Option<u64> {
    let v = u128::from(n)
        .checked_mul(u128::from(rate))?
        .checked_div(u128::from(scale))?;
    Some(u64::try_from(v).unwrap_or(u64::MAX))
}

impl Edit {
    /// The trim at `rate`; `None` when the media time scale is 0. A movie
    /// time scale of 0 leaves the length open, as the system importer does.
    fn at(self, rate: u32) -> Option<Trim> {
        let skip = scaled(self.media_time, rate, self.media_scale)?;
        let frames = match self.duration {
            0 => None,
            d => scaled(d, rate, self.movie_scale),
        };
        Some(Trim { skip, frames })
    }
}

fn be16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn be64(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

/// The time scale of an `mvhd` or `mdhd` body (versions 0 and 1).
fn time_scale(body: &[u8]) -> Option<u32> {
    match body.first()? {
        0 => be32(body, 12),
        1 => be32(body, 20),
        _ => None,
    }
}

/// Whether an `sgpd` body is a `roll` group that lets the edit list count:
/// version 0 or 1, entries of two bytes (version 1: by its default length,
/// or each by its own length when that is 0), every distance negative.
fn rolls_back(body: &[u8]) -> bool {
    if body.get(4..8) != Some(b"roll".as_slice()) {
        return false;
    }
    let (default_length, count, mut at) = match body.first() {
        Some(0) => (2, be32(body, 8), 12),
        Some(1) => (be32(body, 8).unwrap_or(u32::MAX), be32(body, 12), 16),
        _ => return false,
    };
    let Some(count) = count else {
        return false;
    };
    for _ in 0..count {
        let length = match default_length {
            0 => {
                let l = be32(body, at);
                at += 4;
                l
            }
            l => Some(l),
        };
        if length != Some(2) {
            return false;
        }
        match be16(body, at) {
            Some(d) if (d as i16) < 0 => at += 2,
            _ => return false,
        }
    }
    true
}

/// The hex number in `field`, at most 16 digits.
fn hex(field: &str) -> Option<u64> {
    if field.is_empty() || field.len() > 16 {
        return None;
    }
    u64::from_str_radix(field, 16).ok()
}

/// The trim an `iTunSMPB` text states: field 2 is the start, field 4 the
/// length; a length of 0 states nothing.
fn smpb(text: &[u8]) -> Option<Trim> {
    let text = std::str::from_utf8(text).ok()?;
    let mut fields = text.split_ascii_whitespace();
    let skip = hex(fields.nth(1)?)?;
    let frames = hex(fields.nth(1)?)?;
    (frames > 0).then_some(Trim {
        skip,
        frames: Some(frames),
    })
}

/// A walk through one file's boxes.
struct Walk<'a> {
    file: &'a File,
    /// Box headers read so far.
    boxes: Cell<u32>,
}

impl Walk<'_> {
    /// Up to `max` bytes at `at`, fewer if the file ends; `None` if it can't
    /// be read.
    fn bytes(&self, at: u64, max: u64) -> Option<Vec<u8>> {
        let mut buf = vec![0; usize::try_from(max.min(MAX_HELD)).ok()?];
        let mut got = 0;
        while got < buf.len() {
            let pos = at.checked_add(got as u64)?;
            match self.file.read_at(buf.get_mut(got..)?, pos) {
                Ok(0) => break,
                Ok(n) => got += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => return None,
            }
        }
        buf.truncate(got);
        Some(buf)
    }

    /// The first `max` bytes of `b`'s body (at most [`MAX_HELD`]).
    fn body(&self, b: Boxed, max: u64) -> Option<Vec<u8>> {
        self.bytes(b.body, (b.end - b.body).min(max))
    }

    /// The box whose header is at `at`, inside a parent ending at `end`;
    /// `None` at the end, at the box limit, or for an impossible size.
    fn header(&self, at: u64, end: u64) -> Option<Boxed> {
        if end.checked_sub(at)? < 8 || self.boxes.get() >= MAX_BOXES {
            return None;
        }
        self.boxes.set(self.boxes.get() + 1);
        let head = self.bytes(at, 16)?;
        let kind: [u8; 4] = head.get(4..8)?.try_into().ok()?;
        let (size, header) = match be32(&head, 0)? {
            // To the end of the parent.
            0 => (end - at, 8),
            1 => (be64(&head, 8)?, 16),
            n => (u64::from(n), 8),
        };
        let box_end = at.checked_add(size)?;
        if size < header || box_end > end {
            return None;
        }
        Some(Boxed {
            kind,
            body: at + header,
            end: box_end,
        })
    }

    /// The children of `parent` whose body starts `skip` bytes in, in order.
    fn children(&self, parent: Boxed, skip: u64) -> impl Iterator<Item = Boxed> + '_ {
        let mut at = parent.body.checked_add(skip);
        std::iter::from_fn(move || {
            let b = self.header(at?, parent.end)?;
            at = Some(b.end);
            Some(b)
        })
    }

    /// The first child of `parent` of `kind`.
    fn find(&self, parent: Boxed, kind: &[u8; 4]) -> Option<Boxed> {
        self.children(parent, 0).find(|b| &b.kind == kind)
    }

    /// The box at `path` below `parent`, by first matches.
    fn path(&self, parent: Boxed, path: &[&[u8; 4]]) -> Option<Boxed> {
        path.iter().try_fold(parent, |b, kind| self.find(b, kind))
    }

    /// The first `trak` whose handler is `soun`.
    fn sound_track(&self, moov: Boxed) -> Option<Boxed> {
        self.children(moov, 0)
            .filter(|b| &b.kind == b"trak")
            .find(|trak| {
                self.path(*trak, &[b"mdia", b"hdlr"])
                    .and_then(|h| self.body(h, 12))
                    .is_some_and(|h| h.get(8..12) == Some(b"soun".as_slice()))
            })
    }

    /// The track's one real edit, if its edit list counts; an error for more
    /// than one.
    fn edit(&self, moov: Boxed, trak: Boxed) -> Result<Option<Edit>, MediaError> {
        let rolls = self
            .path(trak, &[b"mdia", b"minf", b"stbl"])
            .and_then(|stbl| {
                self.children(stbl, 0)
                    .filter(|b| &b.kind == b"sgpd")
                    .find_map(|b| {
                        let body = self.body(b, MAX_HELD)?;
                        (body.get(4..8) == Some(b"roll".as_slice())).then(|| rolls_back(&body))
                    })
            })
            .unwrap_or(false);
        if !rolls {
            return Ok(None);
        }
        let Some(elst) = self
            .path(trak, &[b"edts", b"elst"])
            .and_then(|b| self.body(b, MAX_HELD))
        else {
            return Ok(None);
        };
        let (size, version) = match elst.first() {
            Some(0) => (12, 0),
            Some(1) => (20, 1),
            _ => return Ok(None),
        };
        let count = be32(&elst, 4).unwrap_or(0);
        let mut real = None;
        // As many entries as the box holds, whatever its count says.
        for k in 0..u64::from(count) {
            let Some(at) = usize::try_from(8 + k * size).ok() else {
                break;
            };
            let (duration, media_time) = if version == 0 {
                match (be32(&elst, at), be32(&elst, at + 4)) {
                    (Some(d), Some(t)) => (u64::from(d), i64::from(t as i32)),
                    _ => break,
                }
            } else {
                match (be64(&elst, at), be64(&elst, at + 8)) {
                    (Some(d), Some(t)) => (d, t as i64),
                    _ => break,
                }
            };
            // An empty edit (−1), or any time before the media starts.
            let Ok(media_time) = u64::try_from(media_time) else {
                continue;
            };
            if real.is_some() {
                return Err(MediaError::Unsupported(EDITED.into()));
            }
            real = Some((duration, media_time));
        }
        let Some((duration, media_time)) = real else {
            return Ok(None);
        };
        let scale = |b: Option<Boxed>| {
            b.and_then(|b| self.body(b, 32))
                .and_then(|b| time_scale(&b))
        };
        let media_scale = scale(self.path(trak, &[b"mdia", b"mdhd"]));
        let movie_scale = scale(self.find(moov, b"mvhd"));
        Ok(media_scale.map(|media_scale| Edit {
            media_time,
            media_scale,
            duration,
            movie_scale: movie_scale.unwrap_or(0),
        }))
    }

    /// The trim the `iTunSMPB` tag states.
    fn tag(&self, moov: Boxed) -> Option<Trim> {
        let meta = self.path(moov, &[b"udta", b"meta"])?;
        // An ISO `meta` is a full box (four bytes of version and flags before
        // its children); an older form isn't, and starts with a box size.
        let first = self.body(meta, 4)?;
        let skip = if be32(&first, 0) == Some(0) { 4 } else { 0 };
        let ilst = self.children(meta, skip).find(|b| &b.kind == b"ilst")?;
        self.children(ilst, 0)
            .filter(|b| &b.kind == b"----")
            .find_map(|item| {
                let name = self.find(item, b"name")?;
                if self.body(name, 64)?.get(4..) != Some(b"iTunSMPB".as_slice()) {
                    return None;
                }
                let data = self.body(self.find(item, b"data")?, 1024)?;
                smpb(data.get(8..)?)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::time::{Duration, Instant};

    fn bx(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = (body.len() as u32 + 8).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        out
    }

    fn cat(parts: &[Vec<u8>]) -> Vec<u8> {
        parts.concat()
    }

    /// An `mvhd` or `mdhd` body of version 0 with this scale.
    fn header(scale: u32) -> Vec<u8> {
        let mut b = vec![0; 12];
        b.extend_from_slice(&scale.to_be_bytes());
        b.extend_from_slice(&[0; 8]);
        b
    }

    fn elst(entries: &[(u32, i32)]) -> Vec<u8> {
        let mut b = vec![0, 0, 0, 0];
        b.extend_from_slice(&(entries.len() as u32).to_be_bytes());
        for (d, t) in entries {
            b.extend_from_slice(&d.to_be_bytes());
            b.extend_from_slice(&t.to_be_bytes());
            b.extend_from_slice(&[0, 1, 0, 0]);
        }
        bx(b"edts", &bx(b"elst", &b))
    }

    fn roll(distances: &[i16]) -> Vec<u8> {
        let mut b = vec![1, 0, 0, 0];
        b.extend_from_slice(b"roll");
        b.extend_from_slice(&2u32.to_be_bytes());
        b.extend_from_slice(&(distances.len() as u32).to_be_bytes());
        for d in distances {
            b.extend_from_slice(&d.to_be_bytes());
        }
        bx(b"sgpd", &b)
    }

    fn tag(text: &str) -> Vec<u8> {
        let mut data = vec![0, 0, 0, 1, 0, 0, 0, 0];
        data.extend_from_slice(text.as_bytes());
        let item = cat(&[
            bx(b"name", &cat(&[vec![0; 4], b"iTunSMPB".to_vec()])),
            bx(b"data", &data),
        ]);
        let ilst = bx(b"ilst", &bx(b"----", &item));
        bx(b"udta", &bx(b"meta", &cat(&[vec![0; 4], ilst])))
    }

    /// A sound track of `stbl` and `edits`, at a media scale of 48 000.
    fn trak(handler: &[u8; 4], stbl: &[u8], edits: &[u8]) -> Vec<u8> {
        let mut hdlr = vec![0; 8];
        hdlr.extend_from_slice(handler);
        let minf = bx(b"minf", &bx(b"stbl", stbl));
        let mdia = bx(
            b"mdia",
            &cat(&[bx(b"mdhd", &header(48_000)), bx(b"hdlr", &hdlr), minf]),
        );
        bx(b"trak", &cat(&[edits.to_vec(), mdia]))
    }

    fn moov(parts: &[Vec<u8>]) -> Vec<u8> {
        bx(
            b"moov",
            &cat(&[vec![bx(b"mvhd", &header(1_000))], parts.to_vec()].concat()),
        )
    }

    fn read_bytes(bytes: &[u8], rate: u32) -> Result<Option<Trim>, MediaError> {
        let mut f = tempfile::tempfile().unwrap();
        f.write_all(bytes).unwrap();
        read(&f, rate)
    }

    fn trim(skip: u64, frames: Option<u64>) -> Option<Trim> {
        Some(Trim { skip, frames })
    }

    #[test]
    fn edits_count_only_with_a_roll_back() {
        let edits = elst(&[(100, -1), (500, 1_000)]);
        let file = |stbl: Vec<u8>| moov(&[trak(b"soun", &stbl, &edits)]);
        // 500 ms at 48 kHz: 24 000 frames, from 1000.
        let want = trim(1_000, Some(24_000));
        assert_eq!(read_bytes(&file(roll(&[-1])), 48_000), Ok(want));
        assert_eq!(read_bytes(&file(roll(&[-1, -2])), 48_000), Ok(want));
        assert_eq!(read_bytes(&file(roll(&[])), 48_000), Ok(want));
        for stbl in [vec![], roll(&[0]), roll(&[1]), roll(&[-1, 0])] {
            assert_eq!(read_bytes(&file(stbl), 48_000), Ok(None));
        }
        // A media scale of half the rate doubles the start.
        assert_eq!(
            read_bytes(&file(roll(&[-1])), 96_000),
            Ok(trim(2_000, Some(48_000)))
        );
        // Not a sound track: nothing.
        let other = moov(&[trak(b"vide", &roll(&[-1]), &edits)]);
        assert_eq!(read_bytes(&other, 48_000), Ok(None));
    }

    #[test]
    fn the_tag_is_read_without_an_edit_list() {
        let t = tag(" 00000000 00000840 00000040 000000000000BB80 00000000");
        let file = moov(&[trak(b"soun", &[], &[]), t]);
        assert_eq!(read_bytes(&file, 48_000), Ok(trim(2_112, Some(48_000))));
        for text in [
            " 00000000 00000840 00000040 0000000000000000",
            " 0 zz 0 10",
            "",
        ] {
            let file = moov(&[trak(b"soun", &[], &[]), tag(text)]);
            assert_eq!(read_bytes(&file, 48_000), Ok(None), "{text:?}");
        }
    }

    #[test]
    fn two_real_edits_are_refused() {
        let edits = elst(&[(500, 1_000), (500, 30_000)]);
        let file = moov(&[trak(b"soun", &roll(&[-1]), &edits)]);
        assert_eq!(
            read_bytes(&file, 48_000),
            Err(MediaError::Unsupported(EDITED.into()))
        );
    }

    /// What is found before a box with an impossible size stays found; the
    /// walk never loops on a size of 0 and never reads past the file.
    #[test]
    fn bad_sizes_end_the_walk_with_what_was_found() {
        let t = tag(" 00000000 00000064 00000000 00000000000003E8");
        let want = Ok(trim(100, Some(1_000)));
        let mut bad = vec![
            // Size 0: to the end of the parent.
            cat(&[0u32.to_be_bytes().to_vec(), b"free".to_vec()]),
            // Size 1, with a 64-bit size under its own header, and past the
            // file.
            cat(&[
                1u32.to_be_bytes().to_vec(),
                b"free".to_vec(),
                8u64.to_be_bytes().to_vec(),
            ]),
            cat(&[
                1u32.to_be_bytes().to_vec(),
                b"free".to_vec(),
                (u64::MAX - 4).to_be_bytes().to_vec(),
            ]),
            // Under a header.
            cat(&[7u32.to_be_bytes().to_vec(), b"free".to_vec()]),
        ];
        bad.push(vec![0, 0, 0]);
        for b in &bad {
            // After the tag in `moov`: found.
            let after = moov(&[trak(b"soun", &[], &[]), t.clone(), b.clone()]);
            assert_eq!(read_bytes(&after, 48_000), want, "{b:?}");
            // Before it: the walk ends there.
            let before = moov(&[trak(b"soun", &[], &[]), b.clone(), t.clone()]);
            let got = read_bytes(&before, 48_000).unwrap();
            // A size of 0 swallows the tag; the rest end the walk.
            assert_eq!(got, None, "{b:?}");
            // As a whole file.
            assert_eq!(read_bytes(b, 48_000), Ok(None));
        }
    }

    /// A `moov` in itself, deeper than the walk goes, and more boxes than it
    /// reads: quick, and nothing found.
    #[test]
    fn odd_trees_end_quickly() {
        let t = Instant::now();
        let mut nested = bx(b"moov", &[]);
        for _ in 0..1_000 {
            nested = bx(b"moov", &nested);
        }
        assert_eq!(read_bytes(&nested, 48_000), Ok(None));
        // 10 000 empty boxes before the tag: past the limit.
        let free = bx(b"free", &[]).repeat(10_000);
        let t2 = tag(" 00000000 00000064 00000000 00000000000003E8");
        let file = moov(&[trak(b"soun", &[], &[]), free, t2]);
        assert_eq!(read_bytes(&file, 48_000), Ok(None));
        // 10 000 tracks that aren't sound.
        let tracks = trak(b"vide", &roll(&[-1]), &[]).repeat(10_000);
        assert_eq!(read_bytes(&moov(&[tracks]), 48_000), Ok(None));
        assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
    }

    #[test]
    fn numbers_are_checked() {
        let e = Edit {
            media_time: u64::MAX,
            media_scale: 1,
            duration: u64::MAX,
            movie_scale: 0,
        };
        assert_eq!(e.at(768_000), trim(u64::MAX, None));
        let e = Edit {
            media_scale: 0,
            ..e
        };
        assert_eq!(e.at(48_000), None);
        // Rounded down, as the system importer does: 105 ms at 44.1 kHz.
        assert_eq!(scaled(105, 44_100, 1_000), Some(4_630));
        assert!(!rolls_back(&[
            1, 0, 0, 0, b'r', b'o', b'l', b'l', 0, 0, 0, 2, 0xFF, 0xFF, 0xFF, 0xFF
        ]));
    }

    /// A tree of the boxes the walk looks into, with any size fields, and
    /// bodies of the shapes it reads (handlers, roll groups, edit lists,
    /// tags) or of anything.
    fn tree() -> impl proptest::strategy::Strategy<Value = Vec<u8>> {
        use proptest::prelude::*;
        const KINDS: [&[u8; 4]; 15] = [
            b"moov", b"trak", b"mdia", b"minf", b"stbl", b"edts", b"elst", b"sgpd", b"udta",
            b"meta", b"ilst", b"----", b"name", b"data", b"hdlr",
        ];
        let size = prop_oneof![
            6 => Just(None),
            1 => (0u32..24).prop_map(Some),
            1 => any::<u32>().prop_map(Some),
        ];
        let body = prop_oneof![
            prop::collection::vec(any::<u8>(), 0..40),
            Just(header(48_000)),
            Just(b"\0\0\0\0\0\0\0\0soun".to_vec()),
            Just(roll(&[-1])[8..].to_vec()),
            Just(elst(&[(500, 1_000)])[16..].to_vec()),
            Just(tag(" 0 10 0 20")[..].to_vec()),
        ];
        let make = |k: usize, s: Option<u32>, body: Vec<u8>| {
            let mut b = bx(KINDS[k], &body);
            if let Some(s) = s {
                b[..4].copy_from_slice(&s.to_be_bytes());
            }
            b
        };
        let leaf = (0..KINDS.len(), size.clone(), body).prop_map(move |(k, s, b)| make(k, s, b));
        leaf.prop_recursive(8, 128, 5, move |inner| {
            (
                0..KINDS.len(),
                size.clone(),
                prop::collection::vec(inner, 1..5),
            )
                .prop_map(move |(k, s, c)| make(k, s, c.concat()))
        })
    }

    proptest::proptest! {
        #![proptest_config(proptest::test_runner::Config {
            failure_persistence: None,
            ..proptest::test_runner::Config::with_cases(512)
        })]

        /// Any tree: an answer or the one refusal, quickly.
        #[test]
        fn any_tree_ends(trees in proptest::collection::vec(tree(), 1..4)) {
            let t = Instant::now();
            let r = read_bytes(&trees.concat(), 48_000);
            proptest::prop_assert!(t.elapsed() < Duration::from_secs(1));
            if let Err(e) = r {
                proptest::prop_assert_eq!(e, MediaError::Unsupported(EDITED.into()));
            }
        }
    }
}
