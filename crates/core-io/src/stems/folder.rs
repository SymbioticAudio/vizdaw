//! Walking a folder of stems and grouping what is found by name.
//!
//! The folder's contents are untrusted: nothing here follows a link, opens
//! a file, or works without a bound.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use super::{FoundFiles, NO_STEMS, Role, StemGroup, StemsFolder, TOO_MANY};
use crate::IoError;

/// Most directory entries looked at in one folder, skipped ones included.
const MAX_ENTRIES: usize = 10_000;
/// Most audio files, and most MIDI files.
const MAX_FILES: usize = 256;
/// Deepest folder read; the folder itself is 0.
const MAX_DEPTH: usize = 8;
/// Audio that is not read; named in `skipped`.
const OTHER_AUDIO: [&str; 11] = [
    "aif", "aiff", "aifc", "caf", "flac", "m4a", "mp3", "aac", "ogg", "opus", "wma",
];
/// Folders that hold what was made from the stems, not stems.
const OUTPUT_DIRS: [&str; 6] = ["output", "outputs", "out", "export", "exports", "rendered"];
/// What a track is called when its name is all bad characters.
const FALLBACK_NAME: &str = "Track";
/// The group of the whole song.
const FULL_MIX: &str = "Full Mix";
/// The group key of the whole song; no instrument key holds a NUL.
const FULL_MIX_KEY: &str = "\0full mix";

/// Finds the stems under `root`: WAV files at the top, MIDI files to eight
/// folders deep. Links, hidden things, output folders and packages are
/// passed over and named. Fails with `TOO_MANY` past 10 000 entries or 256
/// files of one kind, and with `Cancelled` when `cancel` is set.
pub fn list(root: &Path, cancel: &AtomicBool) -> Result<FoundFiles, IoError> {
    let mut found = FoundFiles::default();
    let mut seen = 0usize;
    walk(root, "", 0, cancel, &mut seen, &mut found)?;
    let key = |p: &PathBuf| (file_name_of(p).to_lowercase(), p.clone());
    found.audio.sort_by_key(key);
    found.midi.sort_by_key(key);
    Ok(found)
}

fn file_name_of(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn refused(s: &str) -> IoError {
    IoError::Refused(s.to_string())
}

/// Folders named like a file with an extension are packages: the extension
/// has two or more characters, starts with a letter and has no space.
fn is_package(name: &str) -> bool {
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => {
            ext.chars().count() >= 2
                && ext.chars().next().is_some_and(char::is_alphabetic)
                && !ext.contains(' ')
        }
        _ => false,
    }
}

fn walk(
    dir: &Path,
    rel: &str,
    depth: usize,
    cancel: &AtomicBool,
    seen: &mut usize,
    found: &mut FoundFiles,
) -> Result<(), IoError> {
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if depth == 0 => return Err(crate::io_err(dir, "read", &e)),
        Err(_) => {
            found.skipped.push(rel.to_string());
            return Ok(());
        }
    };
    let mut entries = Vec::new();
    for entry in rd {
        if cancel.load(Ordering::Relaxed) {
            return Err(IoError::Cancelled);
        }
        let Ok(entry) = entry else { continue };
        *seen = seen.saturating_add(1);
        if *seen > MAX_ENTRIES {
            return Err(refused(TOO_MANY));
        }
        entries.push((entry.file_name().to_string_lossy().into_owned(), entry));
    }
    entries.sort_by_cached_key(|(name, _)| name.to_lowercase());
    for (name, entry) in entries {
        if cancel.load(Ordering::Relaxed) {
            return Err(IoError::Cancelled);
        }
        let shown = if rel.is_empty() {
            name.clone()
        } else {
            format!("{rel}/{name}")
        };
        let Ok(kind) = entry.file_type() else {
            found.skipped.push(shown);
            continue;
        };
        if name.starts_with('.') || kind.is_symlink() {
            found.skipped.push(shown);
        } else if kind.is_dir() {
            let lower = name.to_lowercase();
            if OUTPUT_DIRS.contains(&lower.as_str())
                || is_package(&name)
                || depth.saturating_add(1) > MAX_DEPTH
            {
                found.skipped.push(shown);
            } else {
                walk(
                    &entry.path(),
                    &shown,
                    depth.saturating_add(1),
                    cancel,
                    seen,
                    found,
                )?;
            }
        } else if kind.is_file() {
            let ext = Path::new(&name)
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            match ext.as_str() {
                "wav" if depth == 0 => found.audio.push(entry.path()),
                "wav" => found.skipped.push(shown),
                "mid" | "midi" => found.midi.push(entry.path()),
                e if OTHER_AUDIO.contains(&e) => found.skipped.push(shown),
                _ => {}
            }
            if found.audio.len() > MAX_FILES || found.midi.len() > MAX_FILES {
                return Err(refused(TOO_MANY));
            }
        }
    }
    Ok(())
}

/// Reads and groups the folder `root`; fails with `NO_STEMS` when it holds
/// no stems.
pub fn read(root: &Path, cancel: &AtomicBool) -> Result<StemsFolder, IoError> {
    let files = list(root, cancel)?;
    let name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .or_else(|| {
            root.canonicalize()
                .ok()
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        })
        .unwrap_or_default();
    let folder = group(&name, files);
    if folder.groups.is_empty() {
        return Err(refused(NO_STEMS));
    }
    Ok(folder)
}

/// A name with the characters a track name may not hold (control and
/// zero-width ones, as `core_model::lane::valid_name` has it) turned to
/// spaces, and trimmed.
fn clean(s: &str) -> String {
    let bad =
        |c: char| c.is_control() || matches!(c, '\u{200B}'..='\u{200D}' | '\u{2060}' | '\u{FEFF}');
    let mapped: String = s.chars().map(|c| if bad(c) { ' ' } else { c }).collect();
    mapped.trim().to_string()
}

/// A name as a pairing key: lower case, `_`, `-` and runs of spaces as one
/// space.
fn norm(s: &str) -> String {
    let spaced: String = s
        .chars()
        .map(|c| if c == '_' || c == '-' { ' ' } else { c })
        .collect();
    spaced
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// The last bracketed part of `stem` and the text before it.
fn bracketed(stem: &str) -> Option<(&str, &str)> {
    let inner = stem.trim_end().strip_suffix(')')?;
    let mut depth = 1usize;
    for (i, c) in inner.char_indices().rev() {
        match c {
            ')' => depth = depth.saturating_add(1),
            '(' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some((inner.get(..i)?, inner.get(i.saturating_add(1)..)?));
                }
            }
            _ => {}
        }
    }
    None
}

/// `N Instrument`: whether N is zero, and the text after the separators.
fn numbered(stem: &str) -> Option<(bool, &str)> {
    let end = stem.find(|c: char| !c.is_ascii_digit())?;
    if end == 0 {
        return None;
    }
    let digits = stem.get(..end)?;
    let after = stem.get(end..)?;
    let rest = after.trim_start_matches([' ', '.', '-', '_']);
    if rest.len() == after.len() {
        return None;
    }
    Some((digits.bytes().all(|b| b == b'0'), rest))
}

/// What a file's name says.
struct Parsed {
    /// The bracketed song, cleaned and not empty.
    song: Option<String>,
    /// The label after a zero, cleaned and not empty.
    zero_label: Option<String>,
    /// The instrument, cleaned and not empty.
    instrument: String,
    /// Numbered zero: the full mix.
    zero: bool,
}

fn parse(path: &Path) -> Parsed {
    let name = file_name_of(path);
    let stem = Path::new(&name)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let whole = clean(&stem);
    let whole_or_fallback = || {
        if whole.is_empty() {
            FALLBACK_NAME.to_string()
        } else {
            whole.clone()
        }
    };
    if let Some((song, inner)) = bracketed(&stem) {
        let inner = clean(inner);
        if !inner.is_empty() {
            let song = clean(song);
            return Parsed {
                song: (!song.is_empty()).then_some(song),
                zero_label: None,
                instrument: inner,
                zero: false,
            };
        }
    }
    if let Some((zero, rest)) = numbered(&stem) {
        let rest = clean(rest);
        if !rest.is_empty() {
            return Parsed {
                song: None,
                zero_label: zero.then(|| rest.clone()),
                instrument: rest,
                zero,
            };
        }
    }
    Parsed {
        song: None,
        zero_label: None,
        instrument: whole_or_fallback(),
        zero: false,
    }
}

/// The song: the commonest bracketed song (the first on a tie), else the
/// zero file's label unless it is generic, else the folder's name.
fn song_of(parsed: &[Parsed], folder_name: &str) -> String {
    let mut counts: Vec<(String, &str, usize)> = Vec::new();
    for s in parsed.iter().filter_map(|p| p.song.as_deref()) {
        let key = norm(s);
        match counts.iter_mut().find(|c| c.0 == key) {
            Some(c) => c.2 = c.2.saturating_add(1),
            None => counts.push((key, s, 1)),
        }
    }
    let mut best: Option<&(String, &str, usize)> = None;
    for c in &counts {
        if best.is_none_or(|b| c.2 > b.2) {
            best = Some(c);
        }
    }
    if let Some(b) = best {
        return b.1.to_string();
    }
    let label = parsed
        .iter()
        .filter_map(|p| p.zero_label.as_deref())
        .find(|l| !matches!(norm(l).as_str(), "full mix" | "mix" | "master"));
    match label {
        Some(l) => l.to_string(),
        None => clean(folder_name),
    }
}

/// One track being collected: every file of one instrument, in order.
struct Acc {
    key: String,
    name: String,
    role: Role,
    audio: Vec<PathBuf>,
    midi: Vec<PathBuf>,
}

/// Groups `files` into tracks. Pure: it looks only at the names.
pub fn group(folder_name: &str, files: FoundFiles) -> StemsFolder {
    let FoundFiles {
        audio,
        midi,
        skipped,
    } = files;
    let all: Vec<(PathBuf, bool)> = audio
        .into_iter()
        .map(|p| (p, true))
        .chain(midi.into_iter().map(|p| (p, false)))
        .collect();
    let parsed: Vec<Parsed> = all.iter().map(|(p, _)| parse(p)).collect();
    let song = song_of(&parsed, folder_name);
    let song_key = norm(&song);

    let mut accs: Vec<Acc> = Vec::new();
    for ((path, is_audio), p) in all.into_iter().zip(&parsed) {
        let key = norm(&p.instrument);
        let full = p.zero || (!song_key.is_empty() && key == song_key);
        let (key, name, role) = if full {
            (
                FULL_MIX_KEY.to_string(),
                FULL_MIX.to_string(),
                Role::FullMix,
            )
        } else {
            let role = role_of(&p.instrument);
            (key, p.instrument.clone(), role)
        };
        let at = match accs.iter().position(|a| a.key == key) {
            Some(at) => at,
            None => {
                accs.push(Acc {
                    key,
                    name,
                    role,
                    audio: Vec::new(),
                    midi: Vec::new(),
                });
                accs.len().saturating_sub(1)
            }
        };
        if let Some(a) = accs.get_mut(at) {
            if is_audio {
                a.audio.push(path);
            } else {
                a.midi.push(path);
            }
        }
    }

    // Repeats pair in order: the second audio file with the second MIDI file.
    let mut groups: Vec<StemGroup> = Vec::new();
    for a in accs {
        let n = a.audio.len().max(a.midi.len());
        let mut audio = a.audio.into_iter();
        let mut midi = a.midi.into_iter();
        for _ in 0..n {
            groups.push(StemGroup {
                name: a.name.clone(),
                role: a.role,
                audio: audio.next(),
                midi: midi.next(),
            });
        }
    }
    groups.sort_by_cached_key(|g| {
        let first = g.audio.as_ref().or(g.midi.as_ref());
        let name = first.map(|p| file_name_of(p).to_lowercase());
        (g.role, name.unwrap_or_default())
    });

    // Names are unique ignoring case: a repeat is "Synth 2", then "Synth 3".
    let mut used: HashSet<String> = HashSet::new();
    for g in &mut groups {
        let base = g.name.clone();
        let mut n = 1usize;
        let mut name = base.clone();
        while used.contains(&name.to_lowercase()) {
            n = n.saturating_add(1);
            name = format!("{base} {n}");
        }
        used.insert(name.to_lowercase());
        g.name = name;
    }
    StemsFolder {
        song,
        groups,
        skipped,
    }
}

/// The role of an instrument name, by the starts of its words.
pub fn role_of(instrument: &str) -> Role {
    const TABLE: [(&[&str], Role); 12] = [
        (
            &["backing", "background", "harmony", "choir"],
            Role::BackingVocals,
        ),
        (&["vocal", "vox", "voice"], Role::Vocals),
        (&["perc"], Role::Percussion),
        (&["drum", "kick", "snare", "cymbal", "hat"], Role::Drums),
        (&["bass"], Role::Bass),
        (&["guitar", "gtr"], Role::Guitar),
        (&["key", "piano", "organ"], Role::Keyboards),
        (&["synth", "pad", "arp", "lead"], Role::Synths),
        (&["string", "violin", "viola", "cello"], Role::Strings),
        (
            &["brass", "horn", "trumpet", "trombone", "sax"],
            Role::Brass,
        ),
        (&["fx", "sfx", "effect"], Role::Fx),
        (&[], Role::Other),
    ];
    let lower = instrument.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    TABLE
        .iter()
        .find(|(starts, _)| {
            words
                .iter()
                .any(|w| starts.iter().any(|s| w.starts_with(s)))
        })
        .map_or(Role::Other, |(_, role)| *role)
}
