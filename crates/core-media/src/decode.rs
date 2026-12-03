//! AIFF, FLAC, MP3 and M4A (AAC-LC or ALAC) without a system importer (host
//! track H4, Task 4), behind two functions: the decoders are Symphonia's.
//!
//! What is ours: the file is opened as a regular file only, through a source
//! that stops reading once the import is cancelled and that Symphonia's ID3v2
//! reader never sees (its frames nest without a limit, which ends the
//! process: Task 4 review C1); both functions catch a
//! decoder's panic as a refusal of the file; the channels are checked before a
//! decoder is made; a packet that fails, or a FLAC frame that is missing, is
//! damage (Ruling 8); and an MP3 or M4A starts and ends where the system
//! importer puts it (preflight F1, F6; an M4A's own numbers: `mp4_trim`).

use crate::MediaError;
use crate::import::{KIND_MESSAGE, SourceInfo, open_regular};
use std::cell::Cell;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::FileExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::well_known::{
    CODEC_ID_AAC, CODEC_ID_ALAC, CODEC_ID_FLAC, CODEC_ID_MP3, CODEC_ID_PCM_ALAW,
    CODEC_ID_PCM_F32BE, CODEC_ID_PCM_F64BE, CODEC_ID_PCM_MULAW,
};
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::common::Limit;
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::{Hint, Probe};
use symphonia::core::formats::well_known::{
    FORMAT_ID_AIFF, FORMAT_ID_FLAC, FORMAT_ID_ISOMP4, FORMAT_ID_MP3,
};
use symphonia::core::formats::{FormatOptions, FormatReader, Track, TrackType};
use symphonia::core::io::{MediaSource, MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::packet::Packet;

/// The most channels read, as for WAV.
const MAX_CHANNELS: usize = 64;
/// The most frames one packet may stand for (2²⁰).
const MAX_PACKET_FRAMES: u64 = 1 << 20;
/// The longest run of failed packets left out at the end of a file (a tag
/// that looks like frames, F7): at most this many packets, or fewer bytes
/// than [`TAIL_BYTES`]. A longer run is damage (Task 4 review I1: a second
/// file joined on, at another rate, would be cut without a word).
const TAIL_PACKETS: u32 = 2;
const TAIL_BYTES: u64 = 4096;
/// Frames of silence handed on at a time.
const SILENCE_FRAMES: usize = 8192;
/// What the system importer leaves out at the start of an MP3 that has no
/// encoder's delay in it: the decoder's own delay (F6, measured).
const MP3_DECODER_DELAY: u64 = 529;
/// What it leaves out at the start of an AAC M4A that says nothing of its
/// delay (F6, measured); an ALAC that says nothing loses nothing.
const AAC_PRIMING: u64 = 2112;
/// The most bytes of a tag, and of a picture, held while a file is read
/// (F14). Symphonia 0.6.1's readers take the option but don't use it yet.
const TAG_BYTES: usize = 64 * 1024;
const PICTURE_BYTES: usize = 0;

/// The most ID3v2 tags skipped at the start of a file.
const MAX_ID3_TAGS: u32 = 64;
/// The most chunks of an AIFF looked through for `ID3 ` chunks.
const MAX_AIFF_CHUNKS: u32 = 4096;

/// What the file holds, from its format and codec.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Aiff,
    Flac,
    Mp3,
    Aac,
    Alac,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Aiff => "AIFF",
            Kind::Flac => "FLAC",
            Kind::Mp3 => "MP3",
            Kind::Aac => "AAC",
            Kind::Alac => "ALAC",
        }
    }

    fn is_m4a(self) -> bool {
        matches!(self, Kind::Aac | Kind::Alac)
    }
}

/// The file as Symphonia reads it: from `base` (past any leading ID3v2 tags)
/// to the end, with each AIFF chunk ID at `hidden` reading as `JUNK`, so its
/// ID3v2 reader is never given a tag. Its `read` fails once `cancel` is set,
/// so a demuxer that looks through a long stretch inside one call stops too
/// (F9). The error isn't `Interrupted`, which would be tried again.
struct Source<'a> {
    file: File,
    base: u64,
    len: u64,
    /// Where the next read starts, from `base`.
    pos: u64,
    hidden: Vec<u64>,
    cancel: &'a AtomicBool,
}

impl Read for Source<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(std::io::Error::other("cancelled"));
        }
        let at = self.base.saturating_add(self.pos);
        let left = usize::try_from(self.len.saturating_sub(at)).unwrap_or(usize::MAX);
        let n = buf.len().min(left);
        let Some(buf) = buf.get_mut(..n) else {
            return Ok(0);
        };
        let n = self.file.read_at(buf, at)?;
        for &id in &self.hidden {
            for (i, b) in (id..id + 4).zip(b"JUNK") {
                if let Some(x) = i.checked_sub(at).and_then(|k| buf.get_mut(k as usize))
                    && i < at + n as u64
                {
                    *x = *b;
                }
            }
        }
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for Source<'_> {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        let end = self.len.saturating_sub(self.base);
        let to = match pos {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::Current(d) => self.pos.checked_add_signed(d),
            SeekFrom::End(d) => end.checked_add_signed(d),
        };
        self.pos = to.ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
        Ok(self.pos)
    }
}

impl MediaSource for Source<'_> {
    fn is_seekable(&self) -> bool {
        true
    }

    fn byte_len(&self) -> Option<u64> {
        Some(self.len.saturating_sub(self.base))
    }
}

/// Up to `N` bytes of `file` at `at`; fewer at its end.
fn head<const N: usize>(file: &File, at: u64) -> std::io::Result<([u8; N], usize)> {
    let mut buf = [0; N];
    let mut got = 0;
    while let Some(rest) = buf.get_mut(got..)
        && !rest.is_empty()
    {
        match file.read_at(rest, at + got as u64) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok((buf, got))
}

/// Where the audio starts: past the ID3v2 tags at the start of `file` (each
/// 10 bytes, its syncsafe size, and 10 more with a footer). `None` for a tag
/// that runs past the end, or more than [`MAX_ID3_TAGS`] of them.
fn past_id3(file: &File, len: u64) -> std::io::Result<Option<u64>> {
    let mut at = 0u64;
    for _ in 0..=MAX_ID3_TAGS {
        let (h, got) = head::<10>(file, at)?;
        if got < 10 || h.get(..3) != Some(b"ID3".as_slice()) {
            return Ok(Some(at));
        }
        let size = h
            .get(6..10)
            .unwrap_or_default()
            .iter()
            .fold(0u64, |s, b| (s << 7) | u64::from(b & 0x7F));
        let footer = if h.get(5).is_some_and(|f| f & 0x10 != 0) {
            10
        } else {
            0
        };
        at = at + 10 + size + footer;
        if at > len {
            return Ok(None);
        }
    }
    Ok(None)
}

/// Where the `ID3 ` chunk IDs of an AIFF at `base` are, chunk by chunk as
/// Symphonia's reader walks them (its reader of those chunks is the same
/// ID3v2 reader). Not an AIFF: none. `None` past [`MAX_AIFF_CHUNKS`].
fn aiff_id3_chunks(file: &File, base: u64) -> std::io::Result<Option<Vec<u64>>> {
    let (h, got) = head::<12>(file, base)?;
    let form = h.get(8..12);
    if got < 12
        || h.get(..4) != Some(b"FORM".as_slice())
        || !matches!(form, Some(b"AIFF" | b"AIFC"))
    {
        return Ok(Some(Vec::new()));
    }
    let size = h
        .get(4..8)
        .and_then(|b| b.try_into().ok())
        .map_or(0, u32::from_be_bytes);
    let limit = u64::from(size).saturating_sub(4);
    let start = base + 12;
    let mut found = Vec::new();
    let mut used = 0u64;
    for _ in 0..MAX_AIFF_CHUNKS {
        used += used & 1;
        if used + 8 > limit {
            return Ok(Some(found));
        }
        let (c, got) = head::<8>(file, start + used)?;
        if got < 8 {
            return Ok(Some(found));
        }
        let length = c
            .get(4..8)
            .and_then(|b| b.try_into().ok())
            .map_or(0, u32::from_be_bytes);
        if c.get(..4) == Some(b"ID3 ".as_slice()) {
            found.push(start + used);
        }
        used += 8;
        // Where Symphonia's reader refuses the file.
        if limit - used < u64::from(length) {
            return Ok(Some(found));
        }
        used += u64::from(length);
    }
    Ok(None)
}

/// Symphonia's probe for the kinds decoded here, without its ID3v2 reader.
fn probe_formats() -> Probe {
    use symphonia::default::{formats, meta};
    let mut p = Probe::new();
    p.register_format::<formats::AdtsReader<'_>>();
    p.register_format::<formats::FlacReader<'_>>();
    p.register_format::<formats::IsoMp4Reader<'_>>();
    p.register_format::<formats::MpaReader<'_>>();
    p.register_format::<formats::AiffReader<'_>>();
    p.register_metadata::<meta::Id3v1Reader<'_>>();
    p
}

/// An open file, ready to decode.
struct Opened<'a> {
    reader: Box<dyn FormatReader + 'a>,
    decoder: Box<dyn AudioDecoder>,
    track: u32,
    kind: Kind,
    rate: u32,
    channels: usize,
    bits: u32,
    /// An MP3 with an encoder's delay: the library trims its delay and
    /// padding, and each packet counts its trimmed frames.
    trimmed: bool,
    /// Frames left out at the start.
    skip: u64,
    /// The most frames given after them (an M4A's stated length).
    end: Option<u64>,
    /// The end is filled with zeros up to the packets' length (an MP3 with
    /// no delay in it, as the system importer does).
    fill: bool,
    /// The length the file states, `skip` left out; `None` when the packets
    /// are to be counted (F1).
    stated: Option<u64>,
}

fn damaged(path: &Path, seconds: f64) -> MediaError {
    MediaError::Unsupported(format!("{}: damaged {seconds:.1} s in", path.display()))
}

fn refused(path: &Path, why: &str) -> MediaError {
    MediaError::Unsupported(format!("{}: {why}", path.display()))
}

/// Symphonia's own error: a cancel when the flag is set (the source said
/// so), else damage.
fn failed(path: &Path, cancel: &AtomicBool, seconds: f64) -> MediaError {
    if cancel.load(Ordering::Relaxed) {
        MediaError::Cancelled
    } else {
        damaged(path, seconds)
    }
}

/// Runs `f`; a panic in it is "damaged", at the seconds in `reached`.
fn guarded<T>(
    path: &Path,
    reached: &Cell<f64>,
    f: impl FnOnce() -> Result<T, MediaError>,
) -> Result<T, MediaError> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| Err(damaged(path, reached.get())))
}

/// Channels 1 to 64; an M4A mono or stereo (F8: wider ones would come in
/// another order here).
fn check_channels(path: &Path, kind: Kind, n: usize) -> Result<(), MediaError> {
    if !(1..=MAX_CHANNELS).contains(&n) {
        return Err(refused(
            path,
            &format!("{n} channels (1 to {MAX_CHANNELS} are read)"),
        ));
    }
    if kind.is_m4a() && n > 2 {
        return Err(refused(
            path,
            &format!("an M4A with {n} channels isn't read on this system; mono and stereo are"),
        ));
    }
    Ok(())
}

/// Bits of a byte string, most significant first.
struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn left(&self) -> usize {
        (self.data.len() * 8).saturating_sub(self.at)
    }

    fn take(&mut self, n: usize) -> Option<u32> {
        if n > 32 || self.left() < n {
            return None;
        }
        let mut v = 0u32;
        for _ in 0..n {
            let byte = self.data.get(self.at / 8)?;
            v = (v << 1) | u32::from((byte >> (7 - self.at % 8)) & 1);
            self.at += 1;
        }
        Some(v)
    }

    fn object_type(&mut self) -> Option<u32> {
        match self.take(5)? {
            31 => Some(32 + self.take(6)?),
            t => Some(t),
        }
    }
}

/// Whether an AAC decoder configuration (an `AudioSpecificConfig`) is plain
/// AAC-LC (F4). HE-AAC is object type 5 or 29, or type 2 (LC) with an SBR
/// extension after it (syncword 0x2B7, then type 5 or 29 with its flag set),
/// which Symphonia would read as LC and so give half of. Implicit signalling
/// (nothing in the configuration) can't be told.
fn is_aac_lc(config: &[u8]) -> bool {
    let mut b = Bits {
        data: config,
        at: 0,
    };
    if b.object_type() != Some(2) {
        return false;
    }
    // The rate, as an index or itself, then the channel configuration; what
    // is cut short after the type is the decoder's to refuse.
    if b.take(4) == Some(15) {
        b.take(24);
    }
    let channels = b.take(4);
    // GASpecificConfig: frame length, a core coder (and its delay), the
    // extension flag (for LC, only a last flag after it).
    b.take(1);
    if b.take(1) == Some(1) {
        b.take(14);
    }
    let extension = b.take(1);
    if channels == Some(0) {
        // A program configuration element follows, which the decoder
        // refuses anyway.
        return true;
    }
    if extension == Some(1) {
        b.take(1);
    }
    if b.left() >= 16 && b.take(11) == Some(0x2B7) {
        let extension = b.object_type();
        if matches!(extension, Some(5 | 29)) && b.take(1) == Some(1) {
            return false;
        }
    }
    true
}

/// The bit depth an ALAC magic cookie gives (an `frma` and an `alac` atom
/// header may come before it), or 0.
fn alac_bits(cookie: &[u8]) -> u32 {
    let mut c = cookie;
    for atom in [b"frma", b"alac"] {
        if c.get(4..8) == Some(atom.as_slice()) {
            c = c.get(12..).unwrap_or_default();
        }
    }
    c.get(5).map_or(0, |b| u32::from(*b))
}

/// The track's length in frames at `rate`: its frame count, else its
/// duration in its time base.
fn track_frames(track: &Track, rate: u32) -> Option<u64> {
    if let Some(n) = track.num_frames {
        return Some(n);
    }
    let tb = track.time_base?;
    let ticks = u128::from(track.duration?.get());
    let (numer, denom) = (u128::from(tb.numer.get()), u128::from(tb.denom.get()));
    let frames = (ticks * numer * u128::from(rate) + denom / 2) / denom;
    u64::try_from(frames).ok()
}

/// Opens `path`, finds its first audio track and makes its decoder. What
/// isn't AIFF, FLAC, MP3 or M4A with AAC or ALAC is another kind of file; what
/// can't be opened is damaged at its start.
fn open<'a>(path: &Path, cancel: &'a AtomicBool) -> Result<Opened<'a>, MediaError> {
    let file = open_regular(path)?;
    let len = file.metadata()?.len();
    let base = past_id3(&file, len)?.ok_or_else(|| damaged(path, 0.0))?;
    let hidden = aiff_id3_chunks(&file, base)?.ok_or_else(|| damaged(path, 0.0))?;
    // The same open file, for the M4A boxes Symphonia doesn't act on.
    let boxes = file.try_clone()?;
    let source = Source {
        file,
        base,
        len,
        pos: 0,
        hidden,
        cancel,
    };
    let stream = MediaSourceStream::new(Box::new(source), MediaSourceStreamOptions::default());
    let meta = MetadataOptions::default()
        .limit_tag_bytes(Limit::Maximum(TAG_BYTES))
        .limit_visual_bytes(Limit::Maximum(PICTURE_BYTES));
    let reader = probe_formats()
        .probe(&Hint::new(), stream, FormatOptions::default(), meta)
        .map_err(|_| failed(path, cancel, 0.0))?;
    let format = reader.format_info().format;
    let other_kind = || refused(path, KIND_MESSAGE);
    let track = reader
        .first_track(TrackType::Audio)
        .ok_or_else(other_kind)?
        .clone();
    let Some(CodecParameters::Audio(params)) = &track.codec_params else {
        return Err(other_kind());
    };
    let kind = match (format, params.codec) {
        (FORMAT_ID_AIFF, _) => Kind::Aiff,
        (FORMAT_ID_FLAC, CODEC_ID_FLAC) => Kind::Flac,
        (FORMAT_ID_MP3, CODEC_ID_MP3) => Kind::Mp3,
        (FORMAT_ID_ISOMP4, CODEC_ID_AAC) => Kind::Aac,
        (FORMAT_ID_ISOMP4, CODEC_ID_ALAC) => Kind::Alac,
        _ => return Err(other_kind()),
    };
    // Before a decoder allocates for them (F14).
    if let Some(channels) = &params.channels {
        check_channels(path, kind, channels.count())?;
    }
    if kind == Kind::Aac {
        let config = params
            .extra_data
            .as_deref()
            .ok_or_else(|| damaged(path, 0.0))?;
        if !is_aac_lc(config) {
            return Err(refused(path, "only AAC-LC is read"));
        }
    }
    // An MP3 whose encoder says its delay: the library's trimming, and its
    // count. Without that delay its guessed length can't be trusted (F1).
    let trimmed = kind == Kind::Mp3 && track.delay.is_some_and(|d| d > 0);
    let options = AudioDecoderOptions::default().gapless(trimmed);
    let decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &options)
        .map_err(|_| failed(path, cancel, 0.0))?;
    // The rate and channels as the decoder has them (F5: an M4A's sample
    // entry can't hold a rate over 65 535 Hz).
    let dp = decoder.codec_params();
    let rate = dp
        .sample_rate
        .filter(|r| *r > 0)
        .ok_or_else(|| damaged(path, 0.0))?;
    let channels = dp
        .channels
        .as_ref()
        .map(|c| c.count())
        .ok_or_else(|| damaged(path, 0.0))?;
    check_channels(path, kind, channels)?;
    let bits = match kind {
        Kind::Aiff | Kind::Flac => {
            dp.bits_per_sample
                .or(params.bits_per_sample)
                .unwrap_or(match params.codec {
                    CODEC_ID_PCM_F32BE => 32,
                    CODEC_ID_PCM_F64BE => 64,
                    CODEC_ID_PCM_ALAW | CODEC_ID_PCM_MULAW => 8,
                    _ => 0,
                })
        }
        Kind::Alac => params.extra_data.as_deref().map_or(0, alac_bits),
        Kind::Mp3 | Kind::Aac => 0,
    };
    // An M4A's edit list or tag (Task 5), at the decoder's rate.
    let trim = if kind.is_m4a() {
        crate::mp4_trim::read(&boxes, rate).map_err(|e| match e {
            MediaError::Unsupported(why) => refused(path, &why),
            e => e,
        })?
    } else {
        None
    };
    drop(boxes);
    let (skip, fill) = match (kind, trim) {
        (Kind::Mp3, _) if !trimmed => (MP3_DECODER_DELAY, true),
        (Kind::Aac | Kind::Alac, Some(t)) => (t.skip, false),
        (Kind::Aac, None) => (AAC_PRIMING, false),
        _ => (0, false),
    };
    // The track's length, then the trim's, if shorter: the system importer
    // gives no more than either (the file may hold less).
    let length = match (track_frames(&track, rate), trim.and_then(|t| t.frames)) {
        (Some(n), Some(f)) => Some(n.saturating_sub(skip).min(f)),
        (Some(n), None) => Some(n.saturating_sub(skip)),
        (None, f) => f,
    };
    let stated = if kind == Kind::Mp3 && !trimmed {
        None
    } else {
        Some(length.unwrap_or(0))
    };
    let end = if kind.is_m4a() { length } else { None };
    Ok(Opened {
        reader,
        decoder,
        track: track.id,
        kind,
        rate,
        channels,
        bits,
        trimmed,
        skip,
        end,
        fill,
        stated,
    })
}

/// The frames an MPEG audio frame holds, from its header: 1152 for MPEG-1
/// Layer III, 576 for MPEG-2 and 2.5.
fn mpeg_frames(packet: &[u8]) -> u64 {
    match packet.get(1) {
        Some(b) if (b >> 3) & 3 == 3 => 1152,
        _ => 576,
    }
}

/// The frames `packet` stands for. An MP3 packet's are its header's, less what
/// the library trims: past a guessed end its `block_dur` grows by the trim
/// (Symphonia 0.6.1, `trimmed_dur`), so it can't be counted on.
fn frames_of(o: &Opened<'_>, packet: &Packet) -> u64 {
    match o.kind {
        Kind::Mp3 if o.trimmed => mpeg_frames(&packet.data)
            .saturating_sub(packet.trim_start.get())
            .saturating_sub(packet.trim_end.get()),
        Kind::Mp3 => mpeg_frames(&packet.data),
        _ => packet.dur.get(),
    }
}

/// What `path` holds. The decoder is made, so what it refuses is refused
/// here too. An MP3 with no encoder's delay is counted packet by packet.
pub(crate) fn probe(path: &Path) -> Result<SourceInfo, MediaError> {
    let never = AtomicBool::new(false);
    guarded(path, &Cell::new(0.0), || {
        let mut o = open(path, &never)?;
        let frames = match o.stated {
            Some(n) => n,
            None => {
                let mut n = 0u64;
                while let Ok(Some(p)) = o.reader.next_packet() {
                    if p.track_id == o.track {
                        n = n.saturating_add(frames_of(&o, &p));
                    }
                }
                n
            }
        };
        Ok(SourceInfo {
            format_name: o.kind.name().into(),
            sample_rate: f64::from(o.rate),
            bits: o.bits,
            channels: o.channels as u16,
            frames,
        })
    })
}

/// The rate and channels of `path`, without counting its frames.
pub(crate) fn rate_and_channels(path: &Path) -> Result<(u32, u16), MediaError> {
    let never = AtomicBool::new(false);
    guarded(path, &Cell::new(0.0), || {
        let o = open(path, &never)?;
        Ok((o.rate, o.channels as u16))
    })
}

/// Interleaved float at the file's own rate, in chunks of whole frames; the
/// frames given. An error of `sink` comes back as it is; Symphonia's own
/// become "damaged", with the seconds given so far.
pub(crate) fn decode(
    path: &Path,
    sink: &mut dyn FnMut(&[f32]) -> Result<(), MediaError>,
    cancel: &AtomicBool,
) -> Result<u64, MediaError> {
    let reached = Cell::new(0.0);
    guarded(path, &reached, || {
        let o = open(path, cancel)?;
        run(path, o, sink, cancel, &reached)
    })
}

/// Hands frames on, leaving out the first `skip` and stopping after `end`.
struct Out {
    channels: usize,
    skip: u64,
    end: Option<u64>,
    given: u64,
    zeros: Vec<f32>,
}

impl Out {
    fn give(
        &mut self,
        samples: &[f32],
        sink: &mut dyn FnMut(&[f32]) -> Result<(), MediaError>,
    ) -> Result<(), MediaError> {
        let frames = (samples.len() / self.channels) as u64;
        let drop = self.skip.min(frames);
        self.skip -= drop;
        let left = self.end.map_or(frames, |e| e.saturating_sub(self.given));
        let keep = (frames - drop).min(left) as usize;
        let rest = samples
            .get(drop as usize * self.channels..)
            .and_then(|r| r.get(..keep * self.channels))
            .unwrap_or_default();
        if !rest.is_empty() {
            sink(rest)?;
            self.given += (rest.len() / self.channels) as u64;
        }
        Ok(())
    }

    /// Whether every frame wanted has been given.
    fn done(&self) -> bool {
        self.end.is_some_and(|e| self.given >= e)
    }

    fn silence(
        &mut self,
        mut frames: u64,
        sink: &mut dyn FnMut(&[f32]) -> Result<(), MediaError>,
    ) -> Result<(), MediaError> {
        let mut zeros = std::mem::take(&mut self.zeros);
        while frames > 0 && !self.done() {
            let n = frames.min(SILENCE_FRAMES as u64) as usize;
            zeros.resize(n * self.channels, 0.0);
            let result = self.give(&zeros, sink);
            if result.is_err() {
                self.zeros = zeros;
                return result;
            }
            frames -= n as u64;
        }
        self.zeros = zeros;
        Ok(())
    }
}

/// Decodes the packets of `o`'s track (Ruling 8, F2, F7). A packet that fails
/// before the first good one is silence of its length; one that fails after
/// it refuses the file once a good packet follows, and is left out at the
/// end if the run is short (a tag, F7), else refuses the file. A FLAC frame
/// must start where the last one ended.
fn run(
    path: &Path,
    mut o: Opened<'_>,
    sink: &mut dyn FnMut(&[f32]) -> Result<(), MediaError>,
    cancel: &AtomicBool,
    reached: &Cell<f64>,
) -> Result<u64, MediaError> {
    let rate = f64::from(o.rate);
    let mut out = Out {
        channels: o.channels,
        skip: o.skip,
        end: o.end,
        given: 0,
        zeros: Vec::new(),
    };
    let damaged_at = |given: u64| damaged(path, given as f64 / rate);
    // Frames of the stream so far (decoded or silent), before the skip.
    let mut at = 0u64;
    let mut good = false;
    // The frames given when a packet after a good one failed.
    let mut bad: Option<u64> = None;
    // The run of failed packets since then: packets and bytes.
    let (mut bad_packets, mut bad_bytes) = (0u32, 0u64);
    let mut samples: Vec<f32> = Vec::new();
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(MediaError::Cancelled);
        }
        let packet = match o.reader.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            Err(_) if cancel.load(Ordering::Relaxed) => return Err(MediaError::Cancelled),
            // A file that states its length and is cut short ends so (F7).
            Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(_) => return Err(damaged_at(out.given)),
        };
        if packet.track_id != o.track {
            continue;
        }
        let length = frames_of(&o, &packet);
        if length > MAX_PACKET_FRAMES {
            return Err(damaged_at(out.given));
        }
        // The parser drops a frame whose CRC fails without a word (F2).
        if o.kind == Kind::Flac && u64::try_from(packet.pts.get()).ok() != Some(at) {
            return Err(damaged_at(out.given));
        }
        match o.decoder.decode(&packet) {
            Ok(buf) => {
                if let Some(given) = bad {
                    return Err(damaged_at(given));
                }
                let frames = buf.frames();
                if buf.spec().rate() != o.rate
                    || buf.spec().channels().count() != o.channels
                    || frames as u64 > MAX_PACKET_FRAMES
                {
                    return Err(damaged_at(out.given));
                }
                samples.resize(frames * o.channels, 0.0);
                buf.copy_to_slice_interleaved(&mut samples[..]);
                good = true;
                at += frames as u64;
                out.give(&samples, sink)?;
            }
            Err(_) if !good => {
                at += length;
                out.silence(length, sink)?;
            }
            Err(_) => {
                let given = *bad.get_or_insert(out.given);
                bad_packets = bad_packets.saturating_add(1);
                bad_bytes = bad_bytes.saturating_add(packet.data.len() as u64);
                // Too long for a tag: damage, whether a good packet follows
                // or the file ends.
                if bad_packets > TAIL_PACKETS && bad_bytes >= TAIL_BYTES {
                    return Err(damaged_at(given));
                }
            }
        }
        reached.set(out.given as f64 / rate);
        if out.done() {
            break;
        }
    }
    if o.fill {
        out.silence(at.saturating_sub(out.given), sink)?;
    }
    Ok(out.given)
}

#[cfg(test)]
mod tests {
    use super::*;
    use symphonia::core::codecs::audio::AudioCodecParameters;
    use symphonia::core::packet::Packet;
    use symphonia::core::units::{Duration, Timestamp};

    #[test]
    fn he_aac_is_told_from_its_configuration() {
        // An LC encoder's, with "no SBR" after the LC part: read.
        assert!(is_aac_lc(&[0x11, 0x88, 0x56, 0xE5, 0x00]));
        // LC alone, mono and 5.1.
        assert!(is_aac_lc(&[0x11, 0x88]));
        assert!(is_aac_lc(&[0x11, 0xB0]));
        // The system encoder's HE-AAC: LC at 24 kHz, then SBR present.
        assert!(!is_aac_lc(&[0x13, 0x08, 0x56, 0xE5, 0x98, 0x80]));
        // SBR (5) and PS (29) as the object type; Main (1), LTP (4).
        assert!(!is_aac_lc(&[0x2B, 0x09, 0x88]));
        assert!(!is_aac_lc(&[0xEB, 0x09, 0x88]));
        assert!(!is_aac_lc(&[0x0B, 0x88]));
        assert!(!is_aac_lc(&[0x21, 0x88]));
        assert!(!is_aac_lc(&[]));
        // An explicit rate (index 15) before the extension: SBR present,
        // then absent.
        assert!(!is_aac_lc(&[
            0x17, 0x80, 0x5D, 0xC0, 0x08, 0x56, 0xE5, 0x98
        ]));
        assert!(is_aac_lc(&[0x17, 0x80, 0x5D, 0xC0, 0x08, 0x56, 0xE5, 0x00]));
    }

    #[test]
    fn an_alac_cookie_gives_its_depth() {
        let mut cookie = vec![0, 0, 16, 0, 0, 24, 40, 10, 14, 2];
        assert_eq!(alac_bits(&cookie), 24);
        let mut wrapped = vec![0, 0, 0, 12];
        wrapped.extend_from_slice(b"frma");
        wrapped.extend_from_slice(b"alac");
        wrapped.extend_from_slice(&[0, 0, 0, 36]);
        wrapped.extend_from_slice(b"alac");
        wrapped.extend_from_slice(&[0; 4]);
        wrapped.append(&mut cookie);
        assert_eq!(alac_bits(&wrapped), 24);
        assert_eq!(alac_bits(&[1, 2]), 0);
    }

    /// The silent AAC packet the tests build their M4A files from decodes as
    /// itself, not as a failed packet made silent.
    #[test]
    fn the_test_aac_packet_decodes() {
        let mut params = AudioCodecParameters::new();
        params
            .for_codec(CODEC_ID_AAC)
            .with_extra_data(Box::new([0x11, 0x88]));
        let mut d = symphonia::default::get_codecs()
            .make_audio_decoder(&params, &AudioDecoderOptions::default())
            .unwrap();
        let p = Packet::new(0, Timestamp::new(0), Duration::new(1024), vec![0, 0, 0, 7]);
        let buf = d.decode(&p).unwrap();
        assert_eq!(buf.frames(), 1024);
    }
}
