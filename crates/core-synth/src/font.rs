//! Where the Built-in Synth's SoundFont is, and the one copy of it a
//! process loads (plan H5, Rulings 3, 4 and 7; preflight F11).

use std::ffi::OsString;
use std::fmt::Display;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use core_engine::BackendError;
use core_engine::backend::InstrumentNode;
use rustysynth::SoundFont;

use crate::GmSynth;

/// The variable naming the font file, which wins over the installed one.
pub const FONT_ENV: &str = "VIZDAW_SOUNDFONT";
/// The folder beside the program where a Windows build keeps the font.
pub const SOUNDS_DIR: &str = "sounds";
/// The font's file name where an install keeps it (Ruling 7).
pub const FONT_FILE: &str = "FluidR3_GM.sf2";
/// Ruling 4's sentence: no font was found.
pub const NO_FONT: &str =
    "The Built-in Synth's sounds are not in this build. Run scripts/fetch-soundfont.sh.";
/// The largest font `load` reads.
const MAX_BYTES: u64 = 1 << 30;
/// The sample rates `load` accepts in a font's samples, in Hz. The player
/// never checks them, and a rate of 0 or below sends a looped voice's read
/// position below its sample (re-review of Task 1, Minor 1).
const SAMPLE_RATES: std::ops::RangeInclusive<i32> = 1..=1_000_000;

/// The font file: `env` (the value of [`FONT_ENV`]) when it names a file,
/// else, for an executable at `<prefix>/bin/`, the installed
/// `<prefix>/share/vizdaw/sounds/FluidR3_GM.sf2` when it is there
/// (Ruling 7). On Windows only, also `<folder of the exe>\sounds\FluidR3_GM.sf2`
/// when it is there. `None` for a cargo build without the variable.
pub fn font_path_from(env: Option<OsString>, exe: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = env.filter(|v| !v.is_empty()).map(PathBuf::from)
        && p.is_file()
    {
        return Some(p);
    }
    let bin = exe?.parent()?;
    if cfg!(windows) {
        let beside = bin.join(SOUNDS_DIR).join(FONT_FILE);
        if beside.is_file() {
            return Some(beside);
        }
    }
    if bin.file_name()? != "bin" {
        return None;
    }
    let p = bin.parent()?.join("share/vizdaw/sounds").join(FONT_FILE);
    p.is_file().then_some(p)
}

/// Reads the font at `path`. A file that isn't a font the player can play
/// (cut short, another kind of file, over 1 GB, a sample at a rate below 1
/// Hz or above 1 MHz) is refused in a sentence, never a panic.
pub fn load(path: &Path) -> Result<Arc<SoundFont>, String> {
    let refused = |why: &dyn Display| {
        format!(
            "The Built-in Synth's sounds in {} can't be played: {why}.",
            path.display()
        )
    };
    let file = File::open(path).map_err(|e| refused(&e))?;
    let bytes = file.metadata().map_err(|e| refused(&e))?.len();
    if bytes > MAX_BYTES {
        return Err(refused(&"the file is over 1 GB"));
    }
    let mut reader = BufReader::new(file);
    check_chunks(&mut reader, bytes).map_err(|why| refused(&why))?;
    let font = match catch_unwind(AssertUnwindSafe(|| SoundFont::new(&mut reader))) {
        Ok(Ok(font)) => font,
        Ok(Err(e)) => return Err(refused(&e)),
        Err(_) => return Err(refused(&"the file is damaged")),
    };
    if let Some(s) = font
        .get_sample_headers()
        .iter()
        .find(|s| !SAMPLE_RATES.contains(&s.get_sample_rate()))
    {
        return Err(refused(&format_args!(
            "sample {:?} is at {} Hz",
            s.get_name(),
            s.get_sample_rate()
        )));
    }
    Ok(Arc::new(font))
}

/// Every size the player allocates for fits in the rest of the file
/// (review Minor 5): it makes a buffer of the size a chunk claims before it
/// reads, so a corrupt 4 GB size in an INFO string, `sm24`, `pmod`, `imod`
/// or `smpl` would allocate past the file, and a refused allocation aborts,
/// which `catch_unwind` can't catch. Leaves `r` at the start.
///
/// The walk reads the file as the player does, so the sizes it checks are
/// the ones the player will use (re-review N1, N2): it ignores the RIFF
/// size, reads the INFO, sdta and pdta lists in that order and nothing
/// after them, never descends into a list inside a list, adds no pad byte
/// after an odd chunk, and steps 4 bytes over `ifil` and `iver` whatever
/// they claim. Where the player would stop with an error of its own, the
/// walk stops and leaves the refusal to it.
fn check_chunks<R: Read + Seek>(r: &mut R, file_len: u64) -> Result<(), String> {
    let checked = walk_as_the_player(r, file_len);
    r.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    checked
}

/// How the player reads a chunk of a list.
enum Step {
    /// `ifil` and `iver`: 4 bytes, whatever the size says.
    Fixed4,
    /// Read or discarded whole: a buffer of the claimed size.
    Sized,
    /// Records of this many bytes; another size is the player's error.
    Records(u64),
    /// The samples: an even size, once; another is the player's error.
    Samples,
}

/// The step the player takes for chunk `id` of list `list`, or `None` for
/// an id it refuses.
fn step(list: &[u8; 4], id: &[u8; 4]) -> Option<Step> {
    Some(match (list, id) {
        (b"INFO", b"ifil" | b"iver") => Step::Fixed4,
        (
            b"INFO",
            b"isng" | b"INAM" | b"irom" | b"ICRD" | b"IENG" | b"IPRD" | b"ICOP" | b"ICMT" | b"ISFT",
        ) => Step::Sized,
        (b"sdta", b"smpl") => Step::Samples,
        (b"sdta", b"sm24") | (b"pdta", b"pmod" | b"imod") => Step::Sized,
        (b"pdta", b"phdr") => Step::Records(38),
        (b"pdta", b"inst") => Step::Records(22),
        (b"pdta", b"shdr") => Step::Records(46),
        (b"pdta", b"pbag" | b"pgen" | b"ibag" | b"igen") => Step::Records(4),
        _ => return None,
    })
}

/// Reads 8 bytes at `pos` as an id and a size, or `None` past the end.
fn header<R: Read + Seek>(r: &mut R, pos: u64) -> Result<Option<([u8; 4], u64)>, String> {
    r.seek(SeekFrom::Start(pos)).map_err(|e| e.to_string())?;
    let mut head = [0u8; 8];
    match r.read_exact(&mut head) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e.to_string()),
    }
    let [a, b, c, d, s0, s1, s2, s3] = head;
    Ok(Some((
        [a, b, c, d],
        u64::from(u32::from_le_bytes([s0, s1, s2, s3])),
    )))
}

/// [`check_chunks`]' walk. `Ok` also where the player stops on its own.
fn walk_as_the_player<R: Read + Seek>(r: &mut R, file_len: u64) -> Result<(), String> {
    // "RIFF", its size (ignored), "sfbk".
    let mut pos = 12;
    let mut samples = false;
    // Where the player's last pbag, pgen, ibag and igen are: (start, size).
    let mut zones: [Option<(u64, u64)>; 4] = [None; 4];
    for list in [b"INFO", b"sdta", b"pdta"] {
        // "LIST", the list's size, its type: the player counts from the type.
        let Some((id, end)) = header(r, pos)? else {
            return Ok(());
        };
        if id != *b"LIST" {
            return Ok(());
        }
        let Some((kind, _)) = header(r, pos + 8)? else {
            return Ok(());
        };
        if kind != *list {
            return Ok(());
        }
        pos += 12;
        let mut read = 4;
        while read < end {
            let Some((id, size)) = header(r, pos)? else {
                return Ok(());
            };
            pos += 8;
            let Some(step) = step(list, &id) else {
                return Ok(());
            };
            let size = match step {
                Step::Fixed4 => 4,
                Step::Records(n) if size == 0 || size % n != 0 => return Ok(()),
                Step::Samples if samples || size % 2 != 0 => return Ok(()),
                Step::Samples => {
                    samples = true;
                    size
                }
                Step::Sized | Step::Records(_) => size,
            };
            if size > file_len.saturating_sub(pos) {
                return Err(format!(
                    "the {} chunk claims {size} bytes, past the end of the file",
                    String::from_utf8_lossy(&id)
                ));
            }
            if let Some(i) = ZONE_LISTS.iter().position(|z| *z == id)
                && let Some(slot) = zones.get_mut(i)
            {
                *slot = Some((pos, size));
            }
            pos += size;
            read += 8 + size;
        }
    }
    // The player reads every list without an error of its own, then copies
    // each zone's generators (final review I-2).
    let [pbag, pgen, ibag, igen] = zones;
    for (name, bags, gens) in [("pbag", pbag, pgen), ("ibag", ibag, igen)] {
        if let (Some(bags), Some((_, gen_bytes))) = (bags, gens) {
            // The player keeps every generator record but the last.
            let kept = (gen_bytes / 4).saturating_sub(1);
            let copied = generators_copied(r, bags)?;
            if copied > kept {
                return Err(format!(
                    "the {name} chunk's zones copy {copied} generators, more than the {kept} there are"
                ));
            }
        }
    }
    Ok(())
}

/// The bag and generator lists, in [`walk_as_the_player`]'s order.
const ZONE_LISTS: [[u8; 4]; 4] = [*b"pbag", *b"pgen", *b"ibag", *b"igen"];

/// How many generators the player copies for the bag list at `(start,
/// size)`: each zone takes the next bag's generator index minus its own,
/// when that is positive. In a conforming font the indices only rise, so
/// the sum is the generator count; indices that go up and down make the
/// player copy a whole list again and again (a 2 MB file, 64 GB).
fn generators_copied<R: Read + Seek>(r: &mut R, (start, size): (u64, u64)) -> Result<u64, String> {
    r.seek(SeekFrom::Start(start)).map_err(|e| e.to_string())?;
    let mut copied = 0u64;
    let mut last: Option<u16> = None;
    for _ in 0..size / 4 {
        let mut bag = [0u8; 4];
        r.read_exact(&mut bag).map_err(|e| e.to_string())?;
        let [g0, g1, _, _] = bag;
        let index = u16::from_le_bytes([g0, g1]);
        if let Some(prev) = last {
            copied += u64::from(index.saturating_sub(prev));
        }
        last = Some(index);
    }
    Ok(copied)
}

/// The process's font, or why there is none (preflight F11 keeps a
/// failure too, so a broken file isn't read again on every edit).
static FONT: OnceLock<Result<Arc<SoundFont>, String>> = OnceLock::new();

/// The process's font, or why there is none: found and loaded once, by
/// the first caller; the others wait for it.
fn font() -> Result<Arc<SoundFont>, String> {
    FONT.get_or_init(|| {
        let exe = std::env::current_exe().ok();
        match font_path_from(std::env::var_os(FONT_ENV), exe.as_deref()) {
            Some(path) => load(&path),
            None => Err(NO_FONT.to_string()),
        }
    })
    .clone()
}

/// Why the Built-in Synth can't play: the sentence `instrument` gave, once
/// the font was looked for and not found or refused; `None` before that,
/// or when it loaded.
pub fn font_problem() -> Option<String> {
    FONT.get()?.as_ref().err().cloned()
}

/// Loads the font once on a thread of its own, so the first Play doesn't
/// wait.
pub fn preload() {
    // A thread that can't start leaves the load to the first instrument.
    let _ = std::thread::Builder::new()
        .name("soundfont-load".into())
        .spawn(|| {
            let _ = font();
        });
}

/// A Built-in Synth. Control thread only. Loads the font if `preload`
/// hasn't (or waits for it); without one, [`BackendError::Sounds`] with
/// Ruling 4's sentence.
pub fn instrument(
    sample_rate: f64,
    max_frames: u32,
) -> Result<Box<dyn InstrumentNode>, BackendError> {
    let font = font().map_err(BackendError::Sounds)?;
    let synth = GmSynth::new(&font, sample_rate, max_frames).map_err(BackendError::Sounds)?;
    Ok(Box::new(synth))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `<root>/<rel>`, made with its folders, holding a few bytes.
    fn file(root: &Path, rel: &str) -> PathBuf {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, b"sf").unwrap();
        p
    }

    #[test]
    fn the_font_beside_a_windows_exe_is_found_on_windows_only() {
        let dir = tempfile::tempdir().unwrap();
        let font = file(dir.path(), &format!("{SOUNDS_DIR}/{FONT_FILE}"));
        let exe = dir.path().join("VizDAW.exe");
        let found = font_path_from(None, Some(&exe));
        if cfg!(windows) {
            assert_eq!(found, Some(font));
        } else {
            assert_eq!(found, None);
        }
    }

    #[test]
    fn the_env_file_wins() {
        let dir = tempfile::tempdir().unwrap();
        let env = file(dir.path(), "mine.sf2");
        let installed = file(dir.path(), "usr/share/vizdaw/sounds/FluidR3_GM.sf2");
        let exe = dir.path().join("usr/bin/vizdaw");
        assert_eq!(
            font_path_from(Some(env.clone().into_os_string()), Some(&exe)),
            Some(env)
        );
        assert_eq!(font_path_from(None, Some(&exe)), Some(installed));
    }

    #[test]
    fn an_empty_or_missing_env_file_does_not_count() {
        let dir = tempfile::tempdir().unwrap();
        let installed = file(dir.path(), "usr/share/vizdaw/sounds/FluidR3_GM.sf2");
        let exe = dir.path().join("usr/bin/vizdaw");
        let missing = dir.path().join("nothing.sf2").into_os_string();
        for env in [OsString::new(), missing] {
            assert_eq!(
                font_path_from(Some(env.clone()), Some(&exe)),
                Some(installed.clone()),
                "{env:?}"
            );
            assert_eq!(font_path_from(Some(env), None), None);
        }
    }

    #[test]
    fn an_installed_app_finds_the_font_under_its_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("opt/vizdaw/bin/vizdaw");
        assert_eq!(font_path_from(None, Some(&exe)), None, "not installed yet");
        let installed = file(dir.path(), "opt/vizdaw/share/vizdaw/sounds/FluidR3_GM.sf2");
        assert_eq!(font_path_from(None, Some(&exe)), Some(installed));
    }

    #[test]
    fn a_cargo_build_finds_nothing() {
        let dir = tempfile::tempdir().unwrap();
        // Even with a font where an install would keep it.
        file(dir.path(), "target/share/vizdaw/sounds/FluidR3_GM.sf2");
        file(dir.path(), "share/vizdaw/sounds/FluidR3_GM.sf2");
        let exe = dir.path().join("target/debug/vizdaw");
        assert_eq!(font_path_from(None, Some(&exe)), None);
        assert_eq!(font_path_from(None, None), None);
    }
}
