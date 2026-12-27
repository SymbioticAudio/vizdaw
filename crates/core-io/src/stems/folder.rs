//! Walking a folder of stems and grouping what is found by name.
//!
//! The folder's contents are untrusted: nothing here follows a link, opens
//! a file, or works without a bound.

use std::collections::{HashMap, HashSet};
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
/// The audio a stem may be, the best first: a stem that is there in several
/// formats is read from the earliest of these.
const AUDIO: [&str; 9] = [
    "wav", "wave", "aif", "aiff", "aifc", "caf", "flac", "m4a", "mp3",
];
/// Audio that is not read; named in `skipped`.
const OTHER_AUDIO: [&str; 4] = ["aac", "ogg", "opus", "wma"];
/// Folders that hold what was made from the stems, not stems.
const OUTPUT_DIRS: [&str; 6] = ["output", "outputs", "out", "export", "exports", "rendered"];
/// What a track is called when its name is all bad characters.
const FALLBACK_NAME: &str = "Track";
/// The group of the whole song.
const FULL_MIX: &str = "Full Mix";
/// The group key of the whole song; no instrument key holds a NUL.
const FULL_MIX_KEY: &str = "\0full mix";

/// Finds the stems under `root`: audio files at the top, MIDI files to eight
/// folders deep. Links, hidden things, output folders, packages and second
/// copies of a stem in a lesser format are passed over and named. Fails with `TOO_MANY` past 10 000 entries or 256
/// files of one kind, and with `Cancelled` when `cancel` is set.
pub fn list(root: &Path, cancel: &AtomicBool) -> Result<FoundFiles, IoError> {
    let mut found = FoundFiles::default();
    let mut seen = 0usize;
    walk(root, "", 0, cancel, &mut seen, &mut found)?;
    keep_best(&mut found);
    if found.audio.len() > MAX_FILES {
        return Err(refused(TOO_MANY));
    }
    let key = |p: &PathBuf| (file_name_of(p).to_lowercase(), p.clone());
    found.audio.sort_by_key(key);
    found.midi.sort_by_key(key);
    Ok(found)
}

/// A file name's extension in lower case, or nothing.
fn extension_of(name: &str) -> String {
    Path::new(name)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// Leaves one format of each stem: a file whose name, but for the extension
/// and case, is also there in a better one goes to `skipped`.
fn keep_best(found: &mut FoundFiles) {
    let read = |p: &Path| {
        let name = file_name_of(p);
        let ext = extension_of(&name);
        let rank = AUDIO.iter().position(|a| *a == ext).unwrap_or(AUDIO.len());
        let stem = Path::new(&name)
            .file_stem()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        (stem, rank)
    };
    let mut best: HashMap<String, usize> = HashMap::new();
    for p in &found.audio {
        let (stem, rank) = read(p);
        let b = best.entry(stem).or_insert(rank);
        *b = rank.min(*b);
    }
    let (kept, copies) = std::mem::take(&mut found.audio).into_iter().partition(|p| {
        let (stem, rank) = read(p);
        best.get(&stem) == Some(&rank)
    });
    let copies: Vec<PathBuf> = copies;
    found.audio = kept;
    found.skipped.extend(copies.iter().map(|p| file_name_of(p)));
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
            match extension_of(&name).as_str() {
                e if AUDIO.contains(&e) && depth == 0 => found.audio.push(entry.path()),
                e if AUDIO.contains(&e) => found.skipped.push(shown),
                "mid" | "midi" => found.midi.push(entry.path()),
                e if OTHER_AUDIO.contains(&e) => found.skipped.push(shown),
                _ => {}
            }
            // The audio is counted once second copies are out.
            if found.midi.len() > MAX_FILES {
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
    /// The whole stem, cleaned and not empty.
    whole: String,
}

/// The ways a name can be read; `parse` picks one.
struct Readings {
    bracket: Option<Parsed>,
    numbered: Option<Parsed>,
    plain: Parsed,
}

fn readings(path: &Path) -> Readings {
    let name = file_name_of(path);
    let stem = Path::new(&name)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let cleaned = clean(&stem);
    let whole = if cleaned.is_empty() {
        FALLBACK_NAME.to_string()
    } else {
        cleaned
    };
    let bracket = bracketed(&stem).and_then(|(song, inner)| {
        let inner = clean(inner);
        let song = clean(song);
        (!inner.is_empty()).then(|| Parsed {
            song: (!song.is_empty()).then_some(song),
            zero_label: None,
            instrument: inner,
            zero: false,
            whole: whole.clone(),
        })
    });
    let numbered = numbered(&stem).and_then(|(zero, rest)| {
        let rest = clean(rest);
        (!rest.is_empty()).then(|| Parsed {
            song: None,
            zero_label: zero.then(|| rest.clone()),
            instrument: rest,
            zero,
            whole: whole.clone(),
        })
    });
    Readings {
        bracket,
        numbered,
        plain: Parsed {
            song: None,
            zero_label: None,
            instrument: whole.clone(),
            zero: false,
            whole,
        },
    }
}

/// Reads every name. A name that is both numbered and bracketed
/// (`0 Song (Live)`) is numbered, unless its bracketed song is shared by
/// two or more different instruments in the folder (`99 Days (Bass)` beside
/// `99 Days (Drums)`): then the folder uses the `Song (Instrument)` form.
fn parse_all(paths: &[&Path]) -> Vec<Parsed> {
    let all: Vec<Readings> = paths.iter().map(|p| readings(p)).collect();
    // (song key, instrument key) of every bracketed reading, deduplicated.
    let mut seen: Vec<(String, String)> = Vec::new();
    for b in all.iter().filter_map(|r| r.bracket.as_ref()) {
        if let Some(song) = &b.song {
            let pair = (norm(song), norm(&b.instrument));
            if !seen.contains(&pair) {
                seen.push(pair);
            }
        }
    }
    let shared = |b: &Parsed| {
        let song = b.song.as_deref().map(norm);
        song.is_some_and(|s| seen.iter().filter(|(k, _)| *k == s).count() >= 2)
    };
    all.into_iter()
        .map(|r| match (r.bracket, r.numbered) {
            (Some(b), Some(n)) => {
                if shared(&b) {
                    b
                } else {
                    n
                }
            }
            (Some(b), None) => b,
            (None, Some(n)) => n,
            (None, None) => r.plain,
        })
        .collect()
}

/// The song: the commonest bracketed song (the first on a tie; a name that
/// is another file's song does not vote), else the
/// zero file's label unless it is generic, else the folder's name.
fn song_of(parsed: &[Parsed], folder_name: &str) -> String {
    let mut counts: Vec<(String, &str, usize)> = Vec::new();
    let songs: Vec<String> = parsed
        .iter()
        .filter_map(|p| p.song.as_deref().map(norm))
        .collect();
    for p in parsed {
        let Some(s) = p.song.as_deref() else { continue };
        // `Song (Remastered).wav` is the full mix of "Song (Remastered)",
        // not a vote for "Song".
        if songs.contains(&norm(&p.whole)) {
            continue;
        }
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
    /// Each file with the key of its bracketed song (empty when it has none).
    audio: Vec<(PathBuf, String)>,
    midi: Vec<(PathBuf, String)>,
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
    let paths: Vec<&Path> = all.iter().map(|(p, _)| p.as_path()).collect();
    let parsed = parse_all(&paths);
    let song = song_of(&parsed, folder_name);
    let song_key = norm(&song);

    let mut accs: Vec<Acc> = Vec::new();
    for ((path, is_audio), p) in all.into_iter().zip(&parsed) {
        let key = norm(&p.instrument);
        let full =
            p.zero || (!song_key.is_empty() && (key == song_key || norm(&p.whole) == song_key));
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
            let song = p.song.as_deref().map(norm).unwrap_or_default();
            if is_audio {
                a.audio.push((path, song));
            } else {
                a.midi.push((path, song));
            }
        }
    }

    // A MIDI file pairs first with the audio file of the same song; what is
    // left over pairs in order (repeats: the second audio with the second
    // MIDI file).
    let mut groups: Vec<StemGroup> = Vec::new();
    for a in accs {
        let mut midi: Vec<Option<(PathBuf, String)>> = a.midi.into_iter().map(Some).collect();
        let mut audio: Vec<(PathBuf, Option<PathBuf>)> = Vec::new();
        let mut open: Vec<usize> = Vec::new();
        for (path, song) in a.audio {
            let own = midi
                .iter_mut()
                .find(|m| {
                    m.as_ref()
                        .is_some_and(|(_, s)| *s == song && !song.is_empty())
                })
                .and_then(Option::take);
            if own.is_none() {
                open.push(audio.len());
            }
            audio.push((path, own.map(|(p, _)| p)));
        }
        let mut rest = midi.into_iter().flatten().map(|(p, _)| p);
        for at in open {
            if let Some(slot) = audio.get_mut(at) {
                slot.1 = rest.next();
            }
        }
        for (path, mid) in audio {
            groups.push(StemGroup {
                name: a.name.clone(),
                role: a.role,
                audio: Some(path),
                midi: mid,
            });
        }
        for mid in rest {
            groups.push(StemGroup {
                name: a.name.clone(),
                role: a.role,
                audio: None,
                midi: Some(mid),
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
