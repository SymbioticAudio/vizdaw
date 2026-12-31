//! The `.vizpreset` file.
//!
//! The 8 bytes `VIZPRST1`; the header's length as a little-endian `u32`;
//! the header as JSON; the plug-in's state; the BLAKE3 of all of it, 32
//! bytes. A file is foreign data: every length it claims is checked
//! against the file's own before anything is reserved for it.

use super::names::PresetName;
use core_model::mixer::{ParamId, PluginRef};
use core_model::state::MAX_STATE_BYTES;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;

const MAGIC: &[u8; 8] = b"VIZPRST1";
const VERSION: u64 = 1;
/// The longest header, in bytes.
const MAX_HEADER_BYTES: u64 = 1024 * 1024;
/// The longest name, vendor and version of a plug-in, in bytes: a list
/// keeps them for every file.
const MAX_PLUGIN_TEXT: usize = 1024;
/// The magic and the header's length.
const START_BYTES: u64 = 12;
const SUM_BYTES: u64 = 32;

/// One preset: all of a plug-in's settings under a name.
#[derive(Debug, Clone, PartialEq)]
pub struct PresetFile {
    /// The name shown, whatever the file is called.
    pub name: PresetName,
    /// The plug-in it belongs to.
    pub plugin: PluginRef,
    /// The plug-in's state.
    pub state: Arc<[u8]>,
    /// Parameter values that go over the state.
    pub params: BTreeMap<ParamId, f64>,
}

/// What a list needs of a preset, read without its state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetHeader {
    /// The name shown, whatever the file is called.
    pub name: PresetName,
    /// The plug-in it belongs to.
    pub plugin: PluginRef,
    /// Which contents these say they are: the file's last 32 bytes, not
    /// compared with the rest, so it is the same when the state is damaged.
    pub mark: FileMark,
}

/// The checksum that ends the file: another mark means another preset than
/// the one that was seen. The same mark means the same contents only from
/// [`read`], which checks it; [`read_header`] takes the file's word for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileMark([u8; 32]);

impl FileMark {
    pub(crate) fn bytes(self) -> [u8; 32] {
        self.0
    }

    /// The mark with these bytes.
    pub(crate) fn from_bytes(bytes: [u8; 32]) -> FileMark {
        FileMark(bytes)
    }

    /// Its 64 hexadecimal digits.
    pub fn to_hex(self) -> String {
        blake3::Hash::from_bytes(self.0).to_hex().to_string()
    }

    /// The mark with these 64 hexadecimal digits.
    pub fn from_hex(digits: &str) -> Option<FileMark> {
        let hash = blake3::Hash::from_hex(digits).ok()?;
        Some(FileMark(*hash.as_bytes()))
    }
}

/// Why a preset file cannot be written or read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileError {
    /// It does not begin like a preset.
    NotAPreset,
    /// A newer VizDAW wrote it.
    Newer,
    /// Its parts do not fit together, a value is not a finite number, or
    /// the plug-in's name, vendor or version is over 1 KiB.
    Damaged,
    /// It belongs to another plug-in, or to another format of this one.
    OtherPlugin,
    /// The state is over 64 MiB, or the header over 1 MiB.
    TooLarge,
    /// There is no such file.
    Missing,
    /// The system's answer. A link, a folder or a pipe is not opened.
    Io(String),
}

/// The part of the header every version has.
#[derive(Deserialize)]
struct Version {
    version: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    version: u64,
    name: String,
    plugin: PluginRef,
    params: BTreeMap<ParamId, f64>,
    state_len: u64,
}

/// The bytes of `p`'s file.
pub fn encode(p: &PresetFile) -> Result<Vec<u8>, FileError> {
    if p.params.values().any(|v| !v.is_finite()) || !texts_fit(&p.plugin) {
        return Err(FileError::Damaged);
    }
    let state_len = p.state.len() as u64;
    if state_len > MAX_STATE_BYTES {
        return Err(FileError::TooLarge);
    }
    let header = serde_json::to_vec(&Header {
        version: VERSION,
        name: p.name.as_str().to_owned(),
        plugin: p.plugin.clone(),
        params: p.params.clone(),
        state_len,
    })
    .map_err(|e| FileError::Io(e.to_string()))?;
    let header_len = u32::try_from(header.len())
        .ok()
        .filter(|n| u64::from(*n) <= MAX_HEADER_BYTES)
        .ok_or(FileError::TooLarge)?;
    let mut out = [
        MAGIC.as_slice(),
        &header_len.to_le_bytes(),
        &header,
        &p.state,
    ]
    .concat();
    let sum = blake3::hash(&out);
    out.extend_from_slice(sum.as_bytes());
    Ok(out)
}

/// The preset at `path`, whole and with a right checksum, when it belongs
/// to `slot`'s plug-in (by format and ID only).
pub fn read(path: &Path, slot: &PluginRef) -> Result<(PresetFile, FileMark), FileError> {
    let mut opened = open(path, slot, &mut 0)?;
    let state = take(&mut opened.file, opened.state_len)?;
    opened.hasher.update(&state);
    let mark = read_mark(&mut opened.file)?;
    if opened.hasher.finalize().as_bytes() != &mark.0 {
        return Err(FileError::Damaged);
    }
    let preset = PresetFile {
        name: opened.name,
        plugin: opened.plugin,
        state: state.into(),
        params: opened.params,
    };
    Ok((preset, mark))
}

/// The name, plug-in and mark of the preset at `path`, as [`read`], but
/// without reading the state, so a wrong checksum is not noticed.
pub fn read_header(path: &Path, slot: &PluginRef) -> Result<PresetHeader, FileError> {
    read_header_counted(path, slot, &mut 0)
}

/// [`read_header`], adding the header's length to `bytes` when it is read,
/// also when it is then refused.
pub(super) fn read_header_counted(
    path: &Path,
    slot: &PluginRef,
    bytes: &mut u64,
) -> Result<PresetHeader, FileError> {
    let mut opened = open(path, slot, bytes)?;
    // From here and not from the end, which may have moved since the
    // lengths were checked.
    let state_len = i64::try_from(opened.state_len).map_err(|_| FileError::TooLarge)?;
    opened.file.seek(SeekFrom::Current(state_len)).map_err(io)?;
    Ok(PresetHeader {
        name: opened.name,
        plugin: opened.plugin,
        mark: read_mark(&mut opened.file)?,
    })
}

/// A file whose header is read and fits it, at the start of its state.
struct Opened {
    file: File,
    /// Of everything read so far.
    hasher: blake3::Hasher,
    name: PresetName,
    plugin: PluginRef,
    params: BTreeMap<ParamId, f64>,
    state_len: u64,
}

fn open(path: &Path, slot: &PluginRef, bytes_read: &mut u64) -> Result<Opened, FileError> {
    let mut file = core_fsafe::open_regular(path).map_err(io)?;
    let file_len = file.metadata().map_err(io)?.len();
    let mut magic = [0; 8];
    match file.read_exact(&mut magic) {
        Ok(()) if &magic == MAGIC => {}
        Err(e) if e.kind() != ErrorKind::UnexpectedEof => return Err(io(e)),
        _ => return Err(FileError::NotAPreset),
    }
    let mut len = [0; 4];
    file.read_exact(&mut len).map_err(io)?;

    // What is left for the header and the state.
    let room = file_len
        .checked_sub(START_BYTES + SUM_BYTES)
        .ok_or(FileError::Damaged)?;
    let header_len = u64::from(u32::from_le_bytes(len));
    let state_room = room.checked_sub(header_len).ok_or(FileError::Damaged)?;
    if header_len > MAX_HEADER_BYTES {
        return Err(FileError::TooLarge);
    }
    let bytes = take(&mut file, header_len)?;
    *bytes_read += header_len;
    let mut hasher = blake3::Hasher::new();
    hasher.update(&magic).update(&len).update(&bytes);

    // The version first: a newer header may hold anything else.
    let Version { version } = parse(&bytes)?;
    if version > VERSION {
        return Err(FileError::Newer);
    }
    let header: Header = parse(&bytes)?;
    if version != VERSION || header.state_len != state_room {
        return Err(FileError::Damaged);
    }
    if header.state_len > MAX_STATE_BYTES {
        return Err(FileError::TooLarge);
    }
    if header.params.values().any(|v| !v.is_finite()) || !texts_fit(&header.plugin) {
        return Err(FileError::Damaged);
    }
    let name = PresetName::new(&header.name).map_err(|_| FileError::Damaged)?;
    if (header.plugin.format, &header.plugin.id) != (slot.format, &slot.id) {
        return Err(FileError::OtherPlugin);
    }
    Ok(Opened {
        file,
        hasher,
        name,
        plugin: header.plugin,
        params: header.params,
        state_len: header.state_len,
    })
}

/// Whether `plugin`'s texts are within [`MAX_PLUGIN_TEXT`].
fn texts_fit(plugin: &PluginRef) -> bool {
    [&plugin.name, &plugin.vendor, &plugin.version]
        .iter()
        .all(|t| t.len() <= MAX_PLUGIN_TEXT)
}

fn parse<'a, T: Deserialize<'a>>(bytes: &'a [u8]) -> Result<T, FileError> {
    serde_json::from_slice(bytes).map_err(|_| FileError::Damaged)
}

/// The next `len` bytes; the caller has checked `len` against the file's
/// length and a limit.
fn take(file: &mut File, len: u64) -> Result<Vec<u8>, FileError> {
    let len = usize::try_from(len).map_err(|_| FileError::TooLarge)?;
    let mut bytes = vec![0; len];
    file.read_exact(&mut bytes).map_err(io)?;
    Ok(bytes)
}

fn read_mark(file: &mut File) -> Result<FileMark, FileError> {
    let mut sum = [0; SUM_BYTES as usize];
    file.read_exact(&mut sum).map_err(io)?;
    Ok(FileMark(sum))
}

/// A file that ends too soon is damaged; the rest is the system's answer.
fn io(e: std::io::Error) -> FileError {
    match e.kind() {
        ErrorKind::UnexpectedEof => FileError::Damaged,
        ErrorKind::NotFound => FileError::Missing,
        _ => FileError::Io(e.to_string()),
    }
}
