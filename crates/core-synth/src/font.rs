//! Where the Built-in Synth's SoundFont is, and the one copy of it a
//! process loads (plan H5, Rulings 3, 4 and 7; preflight F11).

use std::ffi::OsString;
use std::fmt::Display;
use std::fs::File;
use std::io::BufReader;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use core_engine::BackendError;
use core_engine::backend::InstrumentNode;
use rustysynth::SoundFont;

use crate::GmSynth;

/// The variable naming the font file, which wins over the installed one.
pub const FONT_ENV: &str = "VIZDAW_SOUNDFONT";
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
/// (Ruling 7). `None` for a cargo build without the variable.
pub fn font_path_from(env: Option<OsString>, exe: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = env.filter(|v| !v.is_empty()).map(PathBuf::from)
        && p.is_file()
    {
        return Some(p);
    }
    let bin = exe?.parent()?;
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

/// The process's font, or why there is none: found and loaded once, by
/// the first caller; the others wait for it (preflight F11 keeps a
/// failure too, so a broken file isn't read again on every edit).
fn font() -> Result<Arc<SoundFont>, String> {
    static FONT: OnceLock<Result<Arc<SoundFont>, String>> = OnceLock::new();
    FONT.get_or_init(|| {
        let exe = std::env::current_exe().ok();
        match font_path_from(std::env::var_os(FONT_ENV), exe.as_deref()) {
            Some(path) => load(&path),
            None => Err(NO_FONT.to_string()),
        }
    })
    .clone()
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
