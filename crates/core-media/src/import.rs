//! Importing audio (sub-project 5 spec §5.1; plan 5a Rulings 7, 8): a
//! platform [`MediaImporter`] decodes a file to float at the project rate;
//! this module writes VizDAW CAF files in the project's depth into
//! `Media/.incoming/` and links them into `Media/` under free names (never
//! a name the caller reserves, plan 5b Ruling 12), with each file's
//! waveform overview. A file wider than two channels becomes one mono
//! file per channel. An error or a cancel removes everything this import
//! wrote.

use crate::MediaError;
use crate::aiff::AiffReader;
use crate::caf::{CafReader, CafWriter, WriteMode, Written};
use crate::overview::{Overview, Stamp};
use crate::resample::Resampler;
use crate::wav::WavReader;
use core_model::format::AudioFormat;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// The media folder inside a package.
pub const MEDIA_DIR: &str = "Media";
/// Where conversions are written before they get their names.
pub const INCOMING_DIR: &str = "Media/.incoming";
/// Frames per chunk the CAF importer hands on.
const CHUNK_FRAMES: usize = 8192;

/// What a source file holds.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceInfo {
    /// Format name ("WAVE", "AIFF", "FLAC", "CAF", …).
    pub format_name: String,
    /// Sample rate in Hz.
    pub sample_rate: f64,
    /// Bits per sample (0 for compressed formats).
    pub bits: u32,
    /// Channels.
    pub channels: u16,
    /// Frames at the source rate.
    pub frames: u64,
}

/// Decodes audio files (macOS: `platform_macos::media::ExtAudioImporter`).
pub trait MediaImporter: Send + Sync {
    /// What `path` holds.
    fn probe(&self, path: &Path) -> Result<SourceInfo, MediaError>;
    /// Decodes `path` to interleaved float at `rate` (all of its
    /// channels), handing chunks of whole frames to `sink`; stops with
    /// `Cancelled` once `cancel` is set. Returns the frames delivered.
    fn decode(
        &self,
        path: &Path,
        rate: u32,
        sink: &mut dyn FnMut(&[f32]) -> Result<(), MediaError>,
        cancel: &AtomicBool,
    ) -> Result<u64, MediaError>;
}

/// One media file an import made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Imported {
    /// Package-relative path (`Media/<name>.caf`).
    pub path: String,
    /// Display name (the file stem).
    pub name: String,
    /// The source file's name.
    pub original_name: String,
    /// 1 or 2.
    pub channels: u16,
    /// The project rate it was written at.
    pub sample_rate: u32,
    /// Frames.
    pub length_frames: u64,
    /// BLAKE3 hex of the samples.
    pub content_hash: String,
    /// Samples clipped at full scale.
    pub clipped: u64,
}

/// Reads VizDAW CAF files at the project rate only (Ruling 8): tests and
/// depth-only conversions.
#[derive(Debug, Clone, Copy, Default)]
pub struct CafImporter;

impl MediaImporter for CafImporter {
    fn probe(&self, path: &Path) -> Result<SourceInfo, MediaError> {
        let r = CafReader::open(path)?;
        let i = r.info();
        Ok(SourceInfo {
            format_name: "CAF".into(),
            sample_rate: f64::from(i.sample_rate),
            bits: i.depth.bits(),
            channels: i.channels,
            frames: i.frames,
        })
    }

    fn decode(
        &self,
        path: &Path,
        rate: u32,
        sink: &mut dyn FnMut(&[f32]) -> Result<(), MediaError>,
        cancel: &AtomicBool,
    ) -> Result<u64, MediaError> {
        let r = CafReader::open(path)?;
        let (src, ch) = (r.info().sample_rate, usize::from(r.info().channels));
        if src != rate {
            return Err(MediaError::Unsupported(format!(
                "{src} Hz to {rate} Hz: resampling needs the system importer"
            )));
        }
        deliver(
            ch,
            |at, buf, scratch| r.read(at, buf, scratch),
            sink,
            cancel,
        )
    }
}

/// Hands the frames `read` gives (from a frame, into a buffer, with a
/// scratch) to `sink` in chunks of at most [`CHUNK_FRAMES`], checking
/// `cancel` before each; returns the frames delivered.
fn deliver(
    ch: usize,
    mut read: impl FnMut(u64, &mut [f32], &mut Vec<u8>) -> Result<usize, MediaError>,
    sink: &mut dyn FnMut(&[f32]) -> Result<(), MediaError>,
    cancel: &AtomicBool,
) -> Result<u64, MediaError> {
    let mut buf = vec![0.0f32; CHUNK_FRAMES * ch];
    let mut scratch = Vec::new();
    let mut at = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(MediaError::Cancelled);
        }
        let n = read(at, &mut buf, &mut scratch)?;
        if n == 0 {
            return Ok(at);
        }
        sink(buf.get(..n * ch).unwrap_or(&[]))?;
        at += n as u64;
    }
}

/// Reads WAV, VizDAW CAF, AIFF, FLAC, MP3 and M4A (AAC-LC or ALAC) files, by
/// content, not by name, and converts them to the project rate: platforms
/// without a system importer.
#[derive(Debug, Clone, Copy, Default)]
pub struct FileImporter;

/// What [`FileImporter`] says of a file it doesn't read.
pub(crate) const KIND_MESSAGE: &str = "this kind of audio file isn't read on this system; WAV, \
                                       AIFF, FLAC, MP3 and M4A (AAC or ALAC) are";
/// What it says of a CAF file VizDAW didn't write.
const CAF_MESSAGE: &str = "only VizDAW's own CAF files are read on this system";

/// What a file is, from its first 12 bytes.
enum Kind {
    Wav,
    Caf,
    /// AIFF or AIFF-C, at the start or after leading ID3v2 tags.
    Aiff,
    /// FLAC, MP3 or M4A: Symphonia's (`decode`).
    Decoded,
}

/// The most ID3v2 tags skipped at the start of a file.
const MAX_ID3_TAGS: u32 = 64;

/// Up to `N` bytes of `file` at `at`; fewer at its end.
pub(crate) fn head<const N: usize>(
    file: &std::fs::File,
    at: u64,
) -> std::io::Result<([u8; N], usize)> {
    let mut buf = [0; N];
    let mut got = 0;
    while let Some(rest) = buf.get_mut(got..)
        && !rest.is_empty()
    {
        match crate::pread::read_at(file, rest, at + got as u64) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok((buf, got))
}

/// Where the audio starts: past the ID3v2 tags at the start of `file` (each
/// 10 bytes, its syncsafe size, and 10 more with a footer), which are never
/// parsed (Task 4 review C1). `None` for a tag that runs past the end, or
/// more than [`MAX_ID3_TAGS`] of them.
pub(crate) fn past_id3(file: &std::fs::File, len: u64) -> std::io::Result<Option<u64>> {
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

/// Opens `path` for reading if it is a regular file: checked before opening
/// it, as opening a device can act on it, and again on the open file, which
/// may have been swapped in between (hence `O_NONBLOCK` on Unix: a FIFO
/// never blocks, and a regular file doesn't mind). A link to a regular
/// file is followed, unlike `core_fsafe::open_regular`: a library of
/// linked audio files imports as it always has.
pub(crate) fn open_regular(path: &Path) -> Result<std::fs::File, MediaError> {
    let not_regular = || MediaError::Unsupported(format!("{}: not a regular file", path.display()));
    if !std::fs::metadata(path)?.is_file() {
        return Err(not_regular());
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(not_regular());
    }
    Ok(file)
}

/// Refuses anything but a regular file, then tells the kinds apart by
/// content. An AIFF is one whose `FORM` is at the start, or right after
/// leading ID3v2 tags; one found after anything else is not. An MPEG sync
/// with layer bits 00 is raw AAC (ADTS), which never says whether it is
/// HE-AAC: another kind (F4).
fn sniff(path: &Path) -> Result<Kind, MediaError> {
    let file = open_regular(path)?;
    let (h, got) = head::<12>(&file, 0)?;
    let start = h.get(..got).unwrap_or_default();
    let at = |range: std::ops::Range<usize>| start.get(range).unwrap_or_default();
    let aiff = |b: &[u8]| {
        b.get(..4) == Some(b"FORM".as_slice()) && matches!(b.get(8..12), Some(b"AIFF" | b"AIFC"))
    };
    if at(0..3) == b"ID3"
        && let Some(base) = past_id3(&file, file.metadata()?.len())?
    {
        let (after, got) = head::<12>(&file, base)?;
        if aiff(after.get(..got).unwrap_or_default()) {
            return Ok(Kind::Aiff);
        }
    }
    let mpeg = matches!(start, [0xFF, b, ..] if b & 0xE0 == 0xE0 && b & 0x06 != 0);
    match at(0..4) {
        b"RIFF" | b"RF64" | b"BW64" => Ok(Kind::Wav),
        b"caff" => Ok(Kind::Caf),
        _ if aiff(start) => Ok(Kind::Aiff),
        b"fLaC" => Ok(Kind::Decoded),
        _ if at(0..3) == b"ID3" || mpeg || at(4..8) == b"ftyp" => Ok(Kind::Decoded),
        _ => Err(MediaError::Unsupported(format!(
            "{}: {KIND_MESSAGE}",
            path.display()
        ))),
    }
}

/// A CAF file VizDAW didn't write is refused with [`CAF_MESSAGE`].
fn foreign_caf(path: &Path) -> impl Fn(MediaError) -> MediaError + '_ {
    move |e| match e {
        MediaError::NotCaf(_) | MediaError::Unsupported(_) => {
            MediaError::Unsupported(format!("{}: {CAF_MESSAGE}", path.display()))
        }
        e => e,
    }
}

/// Where decoded frames go: chunks of whole interleaved frames.
type Sink<'a> = dyn FnMut(&[f32]) -> Result<(), MediaError> + 'a;

/// Runs `decode`, which gives the frames of `path` at `from` Hz, and hands
/// them to `sink` at `to` Hz; returns the frames delivered. At the same rate
/// they pass straight through. An error of `sink` comes back as it is (a
/// caller may stop a decode that way and mean no failure), and so does one
/// of `decode`.
fn converted(
    path: &Path,
    from: u32,
    to: u32,
    channels: u16,
    decode: impl FnOnce(&mut Sink<'_>) -> Result<u64, MediaError>,
    sink: &mut Sink<'_>,
) -> Result<u64, MediaError> {
    if from == to {
        return decode(sink);
    }
    let mut resampler = Resampler::new(from, to, channels).map_err(|e| match e {
        MediaError::Unsupported(why) => {
            MediaError::Unsupported(format!("{}: {why}", path.display()))
        }
        e => e,
    })?;
    decode(&mut |chunk| resampler.push(chunk, sink))?;
    resampler.finish(sink)
}

impl MediaImporter for FileImporter {
    fn probe(&self, path: &Path) -> Result<SourceInfo, MediaError> {
        match sniff(path)? {
            Kind::Caf => CafImporter.probe(path).map_err(foreign_caf(path)),
            Kind::Decoded => crate::decode::probe(path),
            Kind::Aiff => {
                let r = AiffReader::open(path)?;
                let i = r.info();
                Ok(SourceInfo {
                    format_name: "AIFF".into(),
                    sample_rate: f64::from(i.sample_rate),
                    bits: i.encoding.bytes() as u32 * 8,
                    channels: i.channels,
                    frames: i.frames,
                })
            }
            Kind::Wav => {
                let r = WavReader::open(path)?;
                let i = r.info();
                Ok(SourceInfo {
                    format_name: "WAVE".into(),
                    sample_rate: f64::from(i.sample_rate),
                    bits: i.encoding.bytes() as u32 * 8,
                    channels: i.channels,
                    frames: i.frames,
                })
            }
        }
    }

    fn decode(
        &self,
        path: &Path,
        rate: u32,
        sink: &mut dyn FnMut(&[f32]) -> Result<(), MediaError>,
        cancel: &AtomicBool,
    ) -> Result<u64, MediaError> {
        match sniff(path)? {
            Kind::Caf => {
                let r = CafReader::open(path).map_err(foreign_caf(path))?;
                let (from, channels) = (r.info().sample_rate, r.info().channels);
                let read = |at, buf: &mut [f32], scratch: &mut Vec<u8>| r.read(at, buf, scratch);
                let decode =
                    |sink: &mut Sink<'_>| deliver(usize::from(channels), read, sink, cancel);
                converted(path, from, rate, channels, decode, sink)
            }
            Kind::Wav => {
                let r = WavReader::open(path)?;
                let (from, channels) = (r.info().sample_rate, r.info().channels);
                let read = |at, buf: &mut [f32], scratch: &mut Vec<u8>| r.read(at, buf, scratch);
                let decode =
                    |sink: &mut Sink<'_>| deliver(usize::from(channels), read, sink, cancel);
                converted(path, from, rate, channels, decode, sink)
            }
            Kind::Aiff => {
                let r = AiffReader::open(path)?;
                let (from, channels) = (r.info().sample_rate, r.info().channels);
                let read = |at, buf: &mut [f32], scratch: &mut Vec<u8>| r.read(at, buf, scratch);
                let decode =
                    |sink: &mut Sink<'_>| deliver(usize::from(channels), read, sink, cancel);
                converted(path, from, rate, channels, decode, sink)
            }
            Kind::Decoded => {
                let (from, channels) = crate::decode::rate_and_channels(path)?;
                let decode = |sink: &mut Sink<'_>| crate::decode::decode(path, sink, cancel);
                converted(path, from, rate, channels, decode, sink)
            }
        }
    }
}

/// A fresh name for an incoming file (no `uuid` crate: process, time and
/// a counter make it unique).
fn incoming_name() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!(
        "{:x}-{:x}-{:x}.caf",
        std::process::id(),
        nanos,
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

/// Removes `paths`, ignoring errors (cleanup after a failure).
fn remove_all(paths: &[PathBuf]) {
    for p in paths {
        let _ = std::fs::remove_file(p);
    }
}

/// [`import_as`] named after the source file's stem.
pub fn import_file(
    importer: &dyn MediaImporter,
    source: &Path,
    package: &Path,
    format: AudioFormat,
    progress: &mut dyn FnMut(f32),
    cancel: &AtomicBool,
) -> Result<Vec<Imported>, MediaError> {
    let stem = source
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    import_as(importer, source, package, format, &stem, progress, cancel)
}

/// Characters a file name may not hold: path separators and NUL become
/// "-"; leading dots are dropped, with the spaces between them, until
/// neither starts the stem (no hidden files; final review M5).
fn clean_stem(stem: &str) -> String {
    let s: String = stem
        .chars()
        .map(|c| {
            // Windows also refuses `< > " | ? *` in a name.
            if matches!(c, '/' | '\\' | ':' | '\0')
                || (cfg!(windows) && matches!(c, '\\' | '<' | '>' | '"' | '|' | '?' | '*'))
            {
                '-'
            } else {
                c
            }
        })
        .collect();
    let s = s
        .trim_start_matches(|c: char| c == '.' || c.is_whitespace())
        .trim_end()
        .to_string();
    if s.is_empty() {
        "Audio".into()
    } else if cfg!(windows) {
        // `NUL` would be a device, and `Kick.` would lose its dot.
        core_fsafe::windows_safe_name(&s).into_owned()
    } else {
        s
    }
}

/// Whether `e` means the volume cannot hard-link (exFAT, SMB, …) or the
/// link crosses volumes, so a rename into place is the way (Ruling F7).
fn no_hard_links(e: &std::io::Error) -> bool {
    #[cfg(unix)]
    if let Some(c) = e.raw_os_error() {
        return c == libc::EXDEV || c == libc::ENOTSUP || c == libc::EPERM;
    }
    #[cfg(not(unix))]
    let _ = e;
    false
}

/// Moves the file `from` onto `to`, replacing a file there, for a save or
/// export that writes a synced temp file and then moves it into place:
/// `std::fs::rename`; the caller syncs the folder.
#[cfg(not(windows))]
pub fn rename_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::rename(from, to)
}

/// Moves the file `from` onto `to`, replacing a file there, for a save or
/// export that writes a synced temp file and then moves it into place.
/// Windows: `core_fsafe::rename_replace`, a write-through move, since a
/// folder cannot be synced there.
#[cfg(windows)]
pub fn rename_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    core_fsafe::rename_replace(from, to)
}

/// Moves `from` to `to`, failing with `AlreadyExists` (and changing
/// nothing) if `to` exists. macOS: `renamex_np(RENAME_EXCL)`.
#[cfg(target_os = "macos")]
pub fn rename_excl(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let c = |p: &Path| {
        std::ffi::CString::new(p.as_os_str().as_bytes())
            .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))
    };
    let (f, t) = (c(from)?, c(to)?);
    // SAFETY: both pointers are valid NUL-terminated strings for the call.
    let r = unsafe { libc::renamex_np(f.as_ptr(), t.as_ptr(), libc::RENAME_EXCL) };
    if r == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// Moves `from` (a file or a folder) to `to`, failing with
/// `AlreadyExists` (and changing nothing) if `to` exists. Windows:
/// `core_fsafe::rename_noreplace` (`MoveFileExW` without replacing),
/// atomic on one volume.
#[cfg(windows)]
pub fn rename_excl(from: &Path, to: &Path) -> std::io::Result<()> {
    core_fsafe::rename_noreplace(from, to)
}

/// Moves `from` to `to`, failing with `AlreadyExists` (and changing
/// nothing) if `to` exists. Linux (glibc): `renameat2(RENAME_NOREPLACE)`,
/// atomic. Where that is unavailable: a hard link, then the source is
/// removed (also atomic). Only on a volume without hard links: a synced
/// copy into a new file, then the source is removed (not atomic: a crash
/// mid-copy can leave a short file under `to`). Once `to` holds the whole
/// file the move has succeeded, even if the source cannot be removed.
#[cfg(not(any(target_os = "macos", windows)))]
pub fn rename_excl(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        use std::os::unix::ffi::OsStrExt;
        let c = |p: &Path| {
            std::ffi::CString::new(p.as_os_str().as_bytes())
                .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))
        };
        let (f, t) = (c(from)?, c(to)?);
        // SAFETY: both pointers are valid NUL-terminated strings for the call.
        let r = unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                f.as_ptr(),
                libc::AT_FDCWD,
                t.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        };
        if r == 0 {
            return Ok(());
        }
        let e = std::io::Error::last_os_error();
        // Older kernels and some file systems lack the flag: fall back.
        if !matches!(
            e.raw_os_error(),
            Some(libc::EINVAL | libc::ENOSYS | libc::ENOTSUP)
        ) {
            return Err(e);
        }
    }
    match std::fs::hard_link(from, to) {
        Ok(()) => {
            let _ = std::fs::remove_file(from);
            return Ok(());
        }
        Err(e) if !no_hard_links(&e) => return Err(e),
        Err(_) => {}
    }
    let mut src = std::fs::File::open(from)?;
    let mut dst = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(to)?;
    // The copy reaches the disk before the source goes.
    if let Err(e) = std::io::copy(&mut src, &mut dst).and_then(|_| dst.sync_all()) {
        let _ = std::fs::remove_file(to);
        return Err(e);
    }
    drop(dst);
    let _ = std::fs::remove_file(from);
    Ok(())
}

/// Links `from` into `media` as `<stem>.caf`, `<stem> 2.caf`, … (the
/// first free name that `reserved` does not hold as `Media/<name>`;
/// neither `link` nor the exclusive rename replaces a file); returns the
/// name. Where hard links are unavailable the file is renamed into place
/// instead (the source is then gone).
fn link_free(
    from: &Path,
    media: &Path,
    stem: &str,
    reserved: &BTreeSet<String>,
) -> Result<String, MediaError> {
    link_free_with(from, media, stem, reserved, false)
}

/// [`link_free`]; `force_fallback` skips the hard link (tests).
fn link_free_with(
    from: &Path,
    media: &Path,
    stem: &str,
    reserved: &BTreeSet<String>,
    force_fallback: bool,
) -> Result<String, MediaError> {
    // Volumes resolve names case-insensitively on macOS, so compare so.
    let reserved: BTreeSet<String> = reserved.iter().map(|r| r.to_lowercase()).collect();
    for n in 1..=10_000u32 {
        let name = if n == 1 {
            format!("{stem}.caf")
        } else {
            format!("{stem} {n}.caf")
        };
        if reserved.contains(&format!("{MEDIA_DIR}/{name}").to_lowercase()) {
            continue;
        }
        let to = media.join(&name);
        let linked = if force_fallback {
            Err(std::io::Error::from(std::io::ErrorKind::Unsupported))
        } else {
            std::fs::hard_link(from, &to)
        };
        let done = match linked {
            Err(e) if force_fallback || no_hard_links(&e) => rename_excl(from, &to),
            other => other,
        };
        match done {
            Ok(()) => return Ok(name),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
    }
    Err(MediaError::Io(format!("no free name for {stem}")))
}

/// Converts `source` into `package`'s `Media/` in `format`, naming the
/// result after `stem`. One file for mono or stereo; one mono file per
/// channel (`<stem> ch1`, …) for wider sources. `progress` gets 0–1.
pub fn import_as(
    importer: &dyn MediaImporter,
    source: &Path,
    package: &Path,
    format: AudioFormat,
    stem: &str,
    progress: &mut dyn FnMut(f32),
    cancel: &AtomicBool,
) -> Result<Vec<Imported>, MediaError> {
    import_reserved(
        importer,
        source,
        package,
        format,
        stem,
        &BTreeSet::new(),
        progress,
        cancel,
    )
}

/// [`import_as`] that never names a file `Media/<name>` while that
/// package-relative path is in `reserved`: paths a project's undo history
/// references, even when their files are missing (plan 5b Ruling 12).
/// Each new file's overview is written to `Media/.overviews/`.
#[allow(clippy::too_many_arguments)]
pub fn import_reserved(
    importer: &dyn MediaImporter,
    source: &Path,
    package: &Path,
    format: AudioFormat,
    stem: &str,
    reserved: &BTreeSet<String>,
    progress: &mut dyn FnMut(f32),
    cancel: &AtomicBool,
) -> Result<Vec<Imported>, MediaError> {
    import_within(
        importer, source, package, format, stem, reserved, None, progress, cancel,
    )
}

/// A check that a conversion may reach a number of frames at the project
/// rate ([`import_checked`]): with a known length, once, with its
/// [`frame_budget`], before anything is written; with none, before and
/// then each second ahead of the decoder.
pub type ProbeCheck<'a> = dyn FnMut(&SourceInfo, u64) -> Result<(), MediaError> + 'a;

/// The refusal ([`MediaError::Refused`]) when a decoder delivers more
/// than [`frame_budget`] frames.
pub const LONGER_THAN_PROBED: &str = "the file holds more audio than it says";

/// The most frames a conversion of `info` to `rate` may deliver: the
/// probe's frames at `rate`, plus 1 % or one second, whichever is more (a
/// resampler's rounding). A rate that is not positive counts no frames.
/// `None` when the probe gives no length (0 frames, as a FLAC whose header
/// leaves it out): the caller's check then bounds it as it goes.
pub fn frame_budget(info: &SourceInfo, rate: u32) -> Option<u64> {
    if info.frames == 0 {
        return None;
    }
    let rate64 = u64::from(rate);
    let at_rate = if info.sample_rate.is_finite() && info.sample_rate > 0.0 {
        let f = (info.frames as f64 * f64::from(rate) / info.sample_rate).ceil();
        // `as` saturates a float past the range.
        f as u64
    } else {
        0
    };
    Some(at_rate.saturating_add((at_rate / 100).max(rate64)))
}

/// [`import_reserved`] for a source that is not trusted (plan 6d final
/// review I1): `check` gets the probe and its [`frame_budget`] before
/// anything is written, and may refuse; a decoder that delivers more than
/// the budget is stopped with [`LONGER_THAN_PROBED`]. A probe with no
/// length has no budget: `check` is asked before anything is written for
/// one second, then again each time the decoder is about to pass the
/// frames last allowed, for one second more, and its refusal stops the
/// conversion. Either way nothing this import wrote is left.
#[allow(clippy::too_many_arguments)]
pub fn import_checked(
    importer: &dyn MediaImporter,
    source: &Path,
    package: &Path,
    format: AudioFormat,
    stem: &str,
    reserved: &BTreeSet<String>,
    check: &mut ProbeCheck<'_>,
    progress: &mut dyn FnMut(f32),
    cancel: &AtomicBool,
) -> Result<Vec<Imported>, MediaError> {
    import_within(
        importer,
        source,
        package,
        format,
        stem,
        reserved,
        Some(check),
        progress,
        cancel,
    )
}

/// What an import says of a source replaced while it was read.
pub const CHANGED: &str = "the file changed while it was being imported; import it again";

/// Tells one file from another put in its place: its stamp, and its inode
/// where there is one. `None` when it can't be read.
fn identity(path: &Path) -> Option<(Stamp, u64)> {
    #[cfg(unix)]
    let inode = {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(path).ok()?.ino()
    };
    #[cfg(not(unix))]
    let inode = 0;
    Some((Stamp::of(path).ok()?, inode))
}

/// The conversion both share; `check`, when given, also sets the budget.
#[allow(clippy::too_many_arguments)]
fn import_within(
    importer: &dyn MediaImporter,
    source: &Path,
    package: &Path,
    format: AudioFormat,
    stem: &str,
    reserved: &BTreeSet<String>,
    check: Option<&mut ProbeCheck<'_>>,
    progress: &mut dyn FnMut(f32),
    cancel: &AtomicBool,
) -> Result<Vec<Imported>, MediaError> {
    let probed = identity(source);
    let info = importer.probe(source)?;
    if info.channels == 0 {
        return Err(MediaError::Unsupported("a file with no channels".into()));
    }
    // `budget`: a hard cap; `ahead`: the check asked as the decoder goes,
    // with the frames allowed so far.
    let step = u64::from(format.sample_rate).max(1);
    let (budget, mut ahead) = match check {
        Some(check) => match frame_budget(&info, format.sample_rate) {
            Some(b) => {
                check(&info, b)?;
                (Some(b), None)
            }
            None => {
                check(&info, step)?;
                (None, Some((check, step)))
            }
        },
        None => (None, None),
    };
    let incoming = package.join(INCOMING_DIR);
    std::fs::create_dir_all(&incoming)?;
    let media = package.join(MEDIA_DIR);
    let split = info.channels > 2;
    let files = if split { usize::from(info.channels) } else { 1 };
    let per_file = if split { 1 } else { info.channels };
    let paths: Vec<PathBuf> = (0..files).map(|_| incoming.join(incoming_name())).collect();
    let result = (|| {
        let mut writers = paths
            .iter()
            .map(|p| {
                CafWriter::create(
                    p,
                    format.sample_rate,
                    per_file,
                    format.depth,
                    WriteMode::Normal,
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        let ch = usize::from(info.channels);
        let expected = if info.sample_rate > 0.0 {
            info.frames as f64 * f64::from(format.sample_rate) / info.sample_rate
        } else {
            0.0
        };
        let mut done = 0u64;
        let mut lanes: Vec<Vec<f32>> = vec![Vec::new(); if split { files } else { 0 }];
        let mut sink = |chunk: &[f32]| -> Result<(), MediaError> {
            if cancel.load(Ordering::Relaxed) {
                return Err(MediaError::Cancelled);
            }
            let frames = (chunk.len() / ch) as u64;
            let reach = done.saturating_add(frames);
            if budget.is_some_and(|b| reach > b) {
                return Err(MediaError::Refused(LONGER_THAN_PROBED.into()));
            }
            if let Some((check, allowed)) = ahead.as_mut()
                && reach > *allowed
            {
                *allowed = reach.saturating_add(step);
                check(&info, *allowed)?;
            }
            if split {
                for (k, lane) in lanes.iter_mut().enumerate() {
                    lane.clear();
                    lane.extend(chunk.iter().skip(k).step_by(ch).copied());
                }
                for (w, lane) in writers.iter_mut().zip(&lanes) {
                    w.write(lane)?;
                }
            } else if let Some(w) = writers.first_mut() {
                w.write(chunk)?;
            }
            done += frames;
            if expected > 0.0 {
                progress((done as f64 / expected).min(1.0) as f32);
            }
            Ok(())
        };
        let frames = importer.decode(source, format.sample_rate, &mut sink, cancel)?;
        // `decode` opens the file again. One of another shape put in its
        // place since the probe would be written with the wrong channels or
        // at the wrong speed. A file only touched or grown is fine.
        if identity(source) != probed {
            let now = importer.probe(source)?;
            if (now.channels, now.sample_rate) != (info.channels, info.sample_rate) {
                return Err(MediaError::Refused(CHANGED.into()));
            }
        }
        if frames == 0 {
            return Err(MediaError::Unsupported("the file holds no audio".into()));
        }
        let written: Vec<Written> = writers
            .into_iter()
            .map(CafWriter::finish)
            .collect::<Result<_, _>>()?;
        // Each file's overview, built from its incoming copy before it is
        // linked (the link keeps the inode and mtime, so the stamp holds
        // for the linked file). A failed build is not fatal; a cancel is.
        let mut overviews: Vec<Option<Overview>> = Vec::with_capacity(paths.len());
        for (p, w) in paths.iter().zip(&written) {
            overviews.push(match crate::overview::build(p, cancel) {
                Ok(o) if o.hash == w.content_hash => Stamp::of(p).ok().map(|s| o.with_stamp(s)),
                Err(MediaError::Cancelled) => return Err(MediaError::Cancelled),
                _ => None,
            });
        }
        std::fs::create_dir_all(&media)?;
        let base = clean_stem(stem);
        let original_name = source
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut out = Vec::with_capacity(files);
        let mut linked: Vec<PathBuf> = Vec::new();
        for (k, ((p, w), ov)) in paths.iter().zip(written).zip(overviews).enumerate() {
            let s = if split {
                format!("{base} ch{}", k + 1)
            } else {
                base.clone()
            };
            let name = match link_free(p, &media, &s, reserved) {
                Ok(n) => n,
                Err(e) => {
                    remove_all(&linked);
                    return Err(e);
                }
            };
            linked.push(media.join(&name));
            if let Some(o) = ov {
                if let Some(at) = Overview::path(package, &o.hash) {
                    // A cache: a failed write is rebuilt later.
                    let _ = o.write(&at);
                }
            }
            let display = name.trim_end_matches(".caf").to_string();
            out.push(Imported {
                path: format!("{MEDIA_DIR}/{name}"),
                name: display,
                original_name: original_name.clone(),
                channels: per_file,
                sample_rate: format.sample_rate,
                length_frames: w.frames,
                content_hash: w.content_hash,
                clipped: w.clipped,
            });
        }
        progress(1.0);
        Ok(out)
    })();
    // The incoming files go either way: linked names keep the data.
    remove_all(&paths);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::caf::hash_file;
    use core_model::format::BitDepth;

    /// Decodes nothing real: `channels` channels of `frames` frames where
    /// channel k of frame f is `(k + 1) * 0.01 + f * 1e-6`, delivered in
    /// chunks of 1000 frames; `cancel_after` sets the flag after that
    /// many chunks.
    struct Fake {
        channels: u16,
        frames: u64,
        cancel_after: Option<usize>,
    }

    impl MediaImporter for Fake {
        fn probe(&self, _: &Path) -> Result<SourceInfo, MediaError> {
            Ok(SourceInfo {
                format_name: "Fake".into(),
                sample_rate: 48_000.0,
                bits: 24,
                channels: self.channels,
                frames: self.frames,
            })
        }

        fn decode(
            &self,
            _: &Path,
            _: u32,
            sink: &mut dyn FnMut(&[f32]) -> Result<(), MediaError>,
            cancel: &AtomicBool,
        ) -> Result<u64, MediaError> {
            let ch = usize::from(self.channels);
            let mut f = 0u64;
            let mut chunks = 0usize;
            while f < self.frames {
                if self.cancel_after == Some(chunks) {
                    cancel.store(true, Ordering::Relaxed);
                }
                let n = (self.frames - f).min(1000);
                let buf: Vec<f32> = (0..n as usize * ch)
                    .map(|i| {
                        let (fr, k) = (f + (i / ch) as u64, i % ch);
                        (k + 1) as f32 * 0.01 + fr as f32 * 1e-6
                    })
                    .collect();
                sink(&buf)?;
                f += n;
                chunks += 1;
            }
            Ok(f)
        }
    }

    fn package() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    fn fmt(depth: BitDepth) -> AudioFormat {
        AudioFormat {
            sample_rate: 48_000,
            depth,
        }
    }

    fn import(
        imp: &dyn MediaImporter,
        src: &Path,
        pkg: &Path,
        depth: BitDepth,
    ) -> Result<Vec<Imported>, MediaError> {
        import_file(
            imp,
            src,
            pkg,
            fmt(depth),
            &mut |_| {},
            &AtomicBool::new(false),
        )
    }

    /// Files in `Media/` (not `.incoming`) and in `.incoming`.
    fn listing(pkg: &Path) -> (Vec<String>, Vec<String>) {
        let names = |d: PathBuf| -> Vec<String> {
            let mut v: Vec<String> = std::fs::read_dir(d)
                .map(|r| {
                    r.filter_map(|e| e.ok())
                        .filter(|e| e.path().is_file())
                        .map(|e| e.file_name().to_string_lossy().into_owned())
                        .collect()
                })
                .unwrap_or_default();
            v.sort();
            v
        };
        (names(pkg.join(MEDIA_DIR)), names(pkg.join(INCOMING_DIR)))
    }

    /// Final review M5: no leading dot is left, however dots and spaces
    /// are mixed.
    #[test]
    fn clean_stems_never_start_with_a_dot() {
        assert_eq!(clean_stem(". .Kick"), "Kick");
        assert_eq!(clean_stem(" . .a/b"), "a-b");
        assert_eq!(clean_stem(". . "), "Audio");
        assert_eq!(clean_stem("..Kick"), "Kick");
    }

    #[test]
    fn stereo_imports_into_one_file_in_the_project_depth() {
        let pkg = package();
        let fake = Fake {
            channels: 2,
            frames: 2500,
            cancel_after: None,
        };
        let mut last = 0.0;
        let got = import_file(
            &fake,
            Path::new("/somewhere/Kick Loop.aiff"),
            pkg.path(),
            fmt(BitDepth::Int16),
            &mut |p| last = p,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(last, 1.0);
        assert_eq!(got.len(), 1);
        let i = &got[0];
        assert_eq!(
            (
                i.path.as_str(),
                i.name.as_str(),
                i.original_name.as_str(),
                i.channels,
                i.length_frames
            ),
            (
                "Media/Kick Loop.caf",
                "Kick Loop",
                "Kick Loop.aiff",
                2,
                2500
            )
        );
        let p = pkg.path().join(&i.path);
        let r = CafReader::open(&p).unwrap();
        assert_eq!((r.info().depth, r.info().frames), (BitDepth::Int16, 2500));
        assert_eq!(hash_file(&p).unwrap(), i.content_hash);
        assert_eq!(
            listing(pkg.path()),
            (vec!["Kick Loop.caf".to_string()], vec![])
        );
    }

    #[test]
    fn six_channels_split_into_six_mono_items() {
        let pkg = package();
        let fake = Fake {
            channels: 6,
            frames: 1500,
            cancel_after: None,
        };
        let got = import(
            &fake,
            Path::new("/x/surround.wav"),
            pkg.path(),
            BitDepth::Float32,
        )
        .unwrap();
        let names: Vec<&str> = got.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "surround ch1",
                "surround ch2",
                "surround ch3",
                "surround ch4",
                "surround ch5",
                "surround ch6"
            ]
        );
        for (k, i) in got.iter().enumerate() {
            assert_eq!((i.channels, i.length_frames), (1, 1500));
            let r = CafReader::open(&pkg.path().join(&i.path)).unwrap();
            let mut out = vec![0.0; 1500];
            r.read(0, &mut out, &mut Vec::new()).unwrap();
            assert_eq!(out[10], (k + 1) as f32 * 0.01 + 10.0 * 1e-6);
        }
    }

    #[test]
    fn names_never_collide() {
        let pkg = package();
        let fake = Fake {
            channels: 1,
            frames: 10,
            cancel_after: None,
        };
        let a = import(&fake, Path::new("/x/a.wav"), pkg.path(), BitDepth::Int24).unwrap();
        let b = import(&fake, Path::new("/y/a.mp3"), pkg.path(), BitDepth::Int24).unwrap();
        let c = import(&fake, Path::new("/y/.hidden"), pkg.path(), BitDepth::Int24).unwrap();
        assert_eq!(a[0].path, "Media/a.caf");
        assert_eq!(b[0].path, "Media/a 2.caf");
        assert_eq!(c[0].path, "Media/hidden.caf");
    }

    #[test]
    fn cancel_leaves_nothing_in_media() {
        let pkg = package();
        let fake = Fake {
            channels: 2,
            frames: 10_000,
            cancel_after: Some(3),
        };
        let r = import(&fake, Path::new("/x/a.wav"), pkg.path(), BitDepth::Int24);
        assert_eq!(r, Err(MediaError::Cancelled));
        assert_eq!(listing(pkg.path()), (vec![], vec![]));
    }

    #[test]
    fn garbage_and_empty_files_fail_alone() {
        let pkg = package();
        let src = package();
        let text = src.path().join("notes.wav");
        std::fs::write(&text, "not audio at all").unwrap();
        assert!(matches!(
            import(&CafImporter, &text, pkg.path(), BitDepth::Int24),
            Err(MediaError::NotCaf(_))
        ));
        let empty = Fake {
            channels: 2,
            frames: 0,
            cancel_after: None,
        };
        assert!(matches!(
            import(&empty, Path::new("/x/e.wav"), pkg.path(), BitDepth::Int24),
            Err(MediaError::Unsupported(_))
        ));
        assert_eq!(listing(pkg.path()), (vec![], vec![]));
        // The next import still works.
        let ok = Fake {
            channels: 1,
            frames: 5,
            cancel_after: None,
        };
        assert!(import(&ok, Path::new("/x/ok.wav"), pkg.path(), BitDepth::Int24).is_ok());
    }

    #[test]
    fn the_caf_importer_converts_depth_but_not_rate() {
        let pkg = package();
        let src = package();
        let p = src.path().join("f.caf");
        let mut w = CafWriter::create(&p, 48_000, 1, BitDepth::Float32, WriteMode::Normal).unwrap();
        w.write(&[0.5; 20_000]).unwrap();
        w.finish().unwrap();
        let got = import(&CafImporter, &p, pkg.path(), BitDepth::Int24).unwrap();
        assert_eq!(got[0].length_frames, 20_000);
        let r = CafReader::open(&pkg.path().join(&got[0].path)).unwrap();
        assert_eq!(r.info().depth, BitDepth::Int24);
        let at_44k = import_file(
            &CafImporter,
            &p,
            pkg.path(),
            AudioFormat {
                sample_rate: 44_100,
                depth: BitDepth::Int24,
            },
            &mut |_| {},
            &AtomicBool::new(false),
        );
        assert!(matches!(at_44k, Err(MediaError::Unsupported(_))));
    }

    /// A decoder whose probe says `says` frames, whatever it decodes.
    struct Liar {
        inner: Fake,
        says: u64,
    }

    impl MediaImporter for Liar {
        fn probe(&self, p: &Path) -> Result<SourceInfo, MediaError> {
            let mut i = self.inner.probe(p)?;
            i.frames = self.says;
            Ok(i)
        }

        fn decode(
            &self,
            p: &Path,
            rate: u32,
            sink: &mut dyn FnMut(&[f32]) -> Result<(), MediaError>,
            cancel: &AtomicBool,
        ) -> Result<u64, MediaError> {
            self.inner.decode(p, rate, sink, cancel)
        }
    }

    fn checked(
        imp: &dyn MediaImporter,
        pkg: &Path,
        check: &mut dyn FnMut(&SourceInfo, u64) -> Result<(), MediaError>,
    ) -> Result<Vec<Imported>, MediaError> {
        import_checked(
            imp,
            Path::new("/x/a.flac"),
            pkg,
            fmt(BitDepth::Int24),
            "a",
            &BTreeSet::new(),
            check,
            &mut |_| {},
            &AtomicBool::new(false),
        )
    }

    /// Final review I1: the budget is the probe's frames at the project
    /// rate, plus 1 % or a second, whichever is more.
    #[test]
    fn the_frame_budget_is_the_probe_at_the_project_rate() {
        let info = |rate: f64, frames: u64| SourceInfo {
            format_name: "x".into(),
            sample_rate: rate,
            bits: 16,
            channels: 1,
            frames,
        };
        assert_eq!(frame_budget(&info(48_000.0, 1000), 48_000), Some(49_000));
        assert_eq!(frame_budget(&info(8_000.0, 8_000), 48_000), Some(96_000));
        assert_eq!(
            frame_budget(&info(48_000.0, 48_000_000), 48_000),
            Some(48_480_000)
        );
        assert_eq!(frame_budget(&info(0.0, 1000), 48_000), Some(48_000));
        assert_eq!(frame_budget(&info(48_000.0, 0), 48_000), None);
        assert_eq!(frame_budget(&info(f64::NAN, 1000), 48_000), Some(48_000));
        assert_eq!(frame_budget(&info(1.0, u64::MAX), 48_000), Some(u64::MAX));
    }

    /// Final review I1: a decoder that delivers more than its probe said
    /// stops at the budget, and nothing it wrote is left.
    #[test]
    fn a_decoder_past_its_probe_stops_and_leaves_nothing() {
        let pkg = package();
        let liar = Liar {
            inner: Fake {
                channels: 3,
                frames: 200_000,
                cancel_after: None,
            },
            says: 1000,
        };
        let mut seen = None;
        let r = checked(&liar, pkg.path(), &mut |i, budget| {
            seen = Some((i.frames, budget));
            Ok(())
        });
        assert_eq!(r, Err(MediaError::Refused(LONGER_THAN_PROBED.into())));
        assert_eq!(seen, Some((1000, 49_000)));
        assert_eq!(listing(pkg.path()), (vec![], vec![]));
        // Within the slack, it imports.
        let near = Liar {
            inner: Fake {
                channels: 1,
                frames: 100_500,
                cancel_after: None,
            },
            says: 100_000,
        };
        let got = checked(&near, pkg.path(), &mut |_, _| Ok(())).unwrap();
        assert_eq!(got[0].length_frames, 100_500);
    }

    /// Final review follow-up: a probe with no length has no frame cap;
    /// the check is asked a second ahead as the decoder goes, and its
    /// refusal stops the conversion with nothing left.
    #[test]
    fn a_probe_with_no_length_is_checked_as_it_goes() {
        let pkg = package();
        let unknown = Liar {
            inner: Fake {
                channels: 2,
                frames: 200_000,
                cancel_after: None,
            },
            says: 0,
        };
        let mut asked = Vec::new();
        let got = checked(&unknown, pkg.path(), &mut |_, reach| {
            asked.push(reach);
            Ok(())
        })
        .unwrap();
        assert_eq!(got[0].length_frames, 200_000);
        assert_eq!(asked[0], 48_000);
        assert!(asked.windows(2).all(|w| w[1] > w[0]), "{asked:?}");
        assert!(*asked.last().unwrap() >= 200_000, "{asked:?}");
        assert_eq!(listing(pkg.path()).1, Vec::<String>::new());
        // Refused past 100 000 frames: stopped, nothing left.
        let pkg = package();
        let r = checked(&unknown, pkg.path(), &mut |_, reach| {
            if reach > 100_000 {
                Err(MediaError::Refused("no room".into()))
            } else {
                Ok(())
            }
        });
        assert_eq!(r, Err(MediaError::Refused("no room".into())));
        assert_eq!(listing(pkg.path()), (vec![], vec![]));
    }

    /// Final review I1: the check sees the probe before anything is
    /// written, and its refusal is the import's.
    #[test]
    fn the_check_refuses_before_anything_is_written() {
        let pkg = package();
        let fake = Fake {
            channels: 2,
            frames: 5000,
            cancel_after: None,
        };
        let r = checked(&fake, pkg.path(), &mut |_, _| {
            Err(MediaError::Refused("no room".into()))
        });
        assert_eq!(r, Err(MediaError::Refused("no room".into())));
        assert!(!pkg.path().join(INCOMING_DIR).exists());
        assert_eq!(listing(pkg.path()), (vec![], vec![]));
    }

    #[test]
    fn rename_excl_moves_into_a_free_name() {
        let d = package();
        let (a, b) = (d.path().join("a"), d.path().join("b"));
        std::fs::write(&a, "x").unwrap();
        rename_excl(&a, &b).unwrap();
        assert!(!a.exists());
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "x");
    }

    #[test]
    fn rename_excl_never_replaces() {
        let d = package();
        let (a, b) = (d.path().join("a"), d.path().join("b"));
        std::fs::write(&a, "new").unwrap();
        std::fs::write(&b, "old").unwrap();
        let e = rename_excl(&a, &b).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "old");
    }

    #[test]
    fn imports_build_their_overviews() {
        let d = package();
        let fake = Fake {
            channels: 2,
            frames: 3000,
            cancel_after: None,
        };
        let got = import(&fake, Path::new("tone.wav"), d.path(), BitDepth::Int24).unwrap();
        let i = &got[0];
        let at = crate::overview::Overview::path(d.path(), &i.content_hash).unwrap();
        let o = crate::overview::Overview::read(&at).unwrap();
        assert_eq!(
            (o.hash.as_str(), o.frames, o.channels),
            (i.content_hash.as_str(), 3000, 2)
        );
        let file = d.path().join(&i.path);
        let stamp = crate::overview::Stamp::of(&file).unwrap();
        assert!(o.has_stamp(&stamp), "the stamp holds for the linked file");
        // A wide file gets one overview per mono file.
        let six = Fake {
            channels: 6,
            frames: 700,
            cancel_after: None,
        };
        for i in import(&six, Path::new("surround.wav"), d.path(), BitDepth::Int16).unwrap() {
            let at = crate::overview::Overview::path(d.path(), &i.content_hash).unwrap();
            assert_eq!(crate::overview::Overview::read(&at).unwrap().channels, 1);
        }
    }

    #[test]
    fn reserved_names_are_never_taken() {
        let d = package();
        let fake = Fake {
            channels: 1,
            frames: 500,
            cancel_after: None,
        };
        // Neither file exists, but a project's history names both.
        let reserved: BTreeSet<String> =
            ["Media/tone.caf".to_string(), "Media/tone 2.caf".to_string()].into();
        let got = import_reserved(
            &fake,
            Path::new("tone.wav"),
            d.path(),
            fmt(BitDepth::Int16),
            "tone",
            &reserved,
            &mut |_| {},
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(got[0].path, "Media/tone 3.caf");
        // Without reservations the first free name is taken.
        let got = import_as(
            &fake,
            Path::new("tone.wav"),
            d.path(),
            fmt(BitDepth::Int16),
            "tone",
            &mut |_| {},
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(got[0].path, "Media/tone.caf");
    }

    #[test]
    fn reserved_names_compare_case_insensitively() {
        let d = package();
        let fake = Fake {
            channels: 1,
            frames: 500,
            cancel_after: None,
        };
        let reserved: BTreeSet<String> = ["Media/Kick.caf".to_string()].into();
        let got = import_reserved(
            &fake,
            Path::new("kick.wav"),
            d.path(),
            fmt(BitDepth::Int16),
            "kick",
            &reserved,
            &mut |_| {},
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(got[0].path, "Media/kick 2.caf");
    }

    #[test]
    fn a_cancel_while_the_overview_builds_leaves_nothing() {
        let d = package();
        let fake = Fake {
            channels: 2,
            frames: 20_000,
            cancel_after: None,
        };
        let cancel = AtomicBool::new(false);
        // The last decoded chunk reports 1.0: cancelling then lets the
        // decode finish and stops the overview build.
        let r = import_as(
            &fake,
            Path::new("t.wav"),
            d.path(),
            fmt(BitDepth::Float32),
            "t",
            &mut |f| {
                if f >= 1.0 {
                    cancel.store(true, Ordering::Relaxed);
                }
            },
            &cancel,
        );
        assert_eq!(r.unwrap_err(), MediaError::Cancelled);
        let (media, incoming) = listing(d.path());
        assert!(
            media.is_empty() && incoming.is_empty(),
            "{media:?} {incoming:?}"
        );
        assert!(!d.path().join(crate::overview::DIR).exists());
    }

    #[test]
    fn the_fallback_walks_the_free_name_loop() {
        let d = package();
        let media = d.path().join("m");
        std::fs::create_dir_all(&media).unwrap();
        std::fs::write(media.join("s.caf"), "old").unwrap();
        let from = d.path().join("in.caf");
        std::fs::write(&from, "new").unwrap();
        let name = link_free_with(&from, &media, "s", &BTreeSet::new(), true).unwrap();
        assert_eq!(name, "s 2.caf");
        assert!(!from.exists());
        assert_eq!(std::fs::read_to_string(media.join("s.caf")).unwrap(), "old");
        assert_eq!(
            std::fs::read_to_string(media.join("s 2.caf")).unwrap(),
            "new"
        );
    }
}
