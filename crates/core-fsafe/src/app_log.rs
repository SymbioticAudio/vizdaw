//! VizDAW's log: one plain text file a run, which a tester can save a
//! copy of and send (Help › Save Log File…). It stays on this computer:
//! nothing sends it.
//!
//! A run's file is [`FILE_NAME`]; the [`KEPT`] runs before it are
//! `vizdaw.1.log` (the last) and up. A line is `{secs:>10.3} {text}`,
//! seconds since [`start`]. The home folder is written as `~`, so a path
//! does not name the user. Until [`start`] (tests, tools) lines go to
//! stderr only.
//!
//! [`write`] takes a lock and writes a file: never on the audio thread.

use std::ffi::OsStr;
use std::fmt::Write as _;
use std::fs::File;
use std::io::{self, Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError, TryLockError};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// This run's file.
pub const FILE_NAME: &str = "vizdaw.log";
/// How many earlier runs' files are kept.
pub const KEPT: usize = 3;
/// A run's file takes no more lines past this many bytes (a panic still
/// gets in, and [`write_always`]'s and the quit line).
pub const MOST: u64 = 1024 * 1024;
/// The last line of a run that ended well.
const QUIT: &str = "quit";

struct Log {
    file: File,
    folder: PathBuf,
    began: Instant,
    written: u64,
    full: bool,
    /// The last line's text: the same again is not written.
    last: String,
    /// The home folder, written as `~`.
    home: Option<String>,
}

static LOG: Mutex<Option<Log>> = Mutex::new(None);

impl Log {
    /// Writes `text`; `always` even in a full file.
    fn put(&mut self, text: &str, always: bool) {
        if (self.full || self.last == text) && !always {
            return;
        }
        text.clone_into(&mut self.last);
        let mut line = format!("{:>10.3} ", self.began.elapsed().as_secs_f64());
        line.push_str(&hide_home(text, self.home.as_deref()));
        line.push('\n');
        if !always && self.written.saturating_add(line.len() as u64) > MOST {
            self.full = true;
            line = "the log is full: later lines are left out\n".to_owned();
        }
        self.written = self.written.saturating_add(line.len() as u64);
        // A failed write loses the line, not the app.
        let _ = self.file.write_all(line.as_bytes());
        let _ = self.file.flush();
    }
}

/// `text` with the home folder as `~`, only where a whole folder name ends.
fn hide_home(text: &str, home: Option<&str>) -> String {
    let Some(home) = home else {
        return text.to_owned();
    };
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(home) {
        let (before, found) = rest.split_at(at);
        let (home, after) = found.split_at(home.len());
        out.push_str(before);
        let part = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '.');
        out.push_str(if after.starts_with(part) { home } else { "~" });
        rest = after;
    }
    out.push_str(rest);
    out
}

/// The folder of VizDAW's logs: `~/Library/Logs/VizDAW` on macOS;
/// `%LOCALAPPDATA%\VizDAW\Logs` on Windows (`home` only when the known
/// folder cannot be read: `AppData\Local` in it); elsewhere
/// `$XDG_STATE_HOME/VizDAW` (`xdg_state`), else `~/.local/state/VizDAW`.
pub fn folder(home: &Path, xdg_state: Option<&Path>) -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        let _ = xdg_state;
        home.join("Library/Logs/VizDAW")
    }
    #[cfg(windows)]
    {
        let _ = xdg_state;
        crate::local_app_data()
            .unwrap_or_else(|_| home.join("AppData").join("Local"))
            .join("VizDAW")
            .join("Logs")
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        xdg_state
            .map_or_else(|| home.join(".local/state"), Path::to_path_buf)
            .join("VizDAW")
    }
}

/// [`folder`] of this process: `HOME` (`USERPROFILE` on Windows) and
/// `XDG_STATE_HOME`. `None` with no home folder.
pub fn own_folder() -> Option<PathBuf> {
    // The XDG rule: an empty or relative value is ignored.
    let xdg = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute());
    Some(folder(&home()?, xdg.as_deref()))
}

fn home() -> Option<PathBuf> {
    let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(name)
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

fn file_of(folder: &Path, run: usize) -> PathBuf {
    match run {
        0 => folder.join(FILE_NAME),
        n => folder.join(format!("vizdaw.{n}.log")),
    }
}

/// Starts this run's log in `folder`, with `header` (the app's title and
/// version) at its top; the earlier runs' files move up one.
pub fn start(folder: &Path, header: &str) -> io::Result<()> {
    std::fs::create_dir_all(folder)?;
    let unfinished = file_of(folder, 0).exists() && !ended_well(&file_of(folder, 0));
    for run in (0..KEPT).rev() {
        let from = file_of(folder, run);
        if from.exists() {
            std::fs::rename(&from, file_of(folder, run + 1))?;
        }
    }
    let mut file = File::create_new(file_of(folder, 0))?;
    let mut head = format!(
        "# {header}\n# started {at}, {os} {arch}\n",
        at = utc_now(),
        os = system(),
        arch = std::env::consts::ARCH,
    );
    if unfinished {
        head.push_str(
            "# the run before this one did not quit: it crashed, was stopped or is still open\n",
        );
    }
    file.write_all(head.as_bytes())?;
    *LOG.lock().unwrap_or_else(PoisonError::into_inner) = Some(Log {
        file,
        folder: folder.to_owned(),
        began: Instant::now(),
        written: head.len() as u64,
        full: false,
        last: String::new(),
        home: home()
            .as_deref()
            .map(Path::as_os_str)
            .and_then(OsStr::to_str)
            .map(|h| h.trim_end_matches(['/', '\\']).to_owned())
            .filter(|h| !h.is_empty()),
    });
    Ok(())
}

/// Whether the log at `path` ends with the quit line.
fn ended_well(path: &Path) -> bool {
    let tail = || -> io::Result<Vec<u8>> {
        let mut f = File::open(path)?;
        let len = f.metadata()?.len();
        f.seek(SeekFrom::Start(len.saturating_sub(64)))?;
        let mut b = vec![];
        f.read_to_end(&mut b)?;
        Ok(b)
    };
    tail().is_ok_and(|b| {
        String::from_utf8_lossy(&b)
            .trim_end()
            .ends_with(&format!(" {QUIT}"))
    })
}

/// Writes one line to stderr and to the log. Never panics (stderr may be
/// gone), and never on the audio thread. Call it through
/// [`app_log!`](crate::app_log).
pub fn write(args: std::fmt::Arguments<'_>) {
    write_line(args, false);
}

/// As [`write`], even in a full log: for the few lines that say what a
/// run was about to do when it ended.
pub fn write_always(args: std::fmt::Arguments<'_>) {
    write_line(args, true);
}

fn write_line(args: std::fmt::Arguments<'_>, always: bool) {
    let text = args.to_string();
    let _ = writeln!(io::stderr(), "VizDAW: {text}");
    if let Some(log) = &mut *LOG.lock().unwrap_or_else(PoisonError::into_inner) {
        log.put(&text, always);
    }
}

/// Logs each panic, with where it was and how it got there, before the
/// hook there now runs.
pub fn log_panics() {
    let next = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let mut text = format!("panic on {}: {info}", thread.name().unwrap_or("a thread"));
        let _ = write!(text, "\n{}", std::backtrace::Backtrace::force_capture());
        // Never waits: the panic may be in a thread that holds the lock.
        let mut log = match LOG.try_lock() {
            Ok(l) => Some(l),
            Err(TryLockError::Poisoned(p)) => Some(p.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        };
        if let Some(l) = log.as_deref_mut().and_then(Option::as_mut) {
            l.put(&text, true);
        }
        next(info);
    }));
}

/// The run ends well: writes the quit line, the log's last.
pub fn finish() {
    let mut log = LOG.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(mut l) = log.take() {
        l.put(QUIT, true);
    }
}

/// The logs of the runs kept and of this one, oldest first, as one text.
pub fn collect() -> io::Result<String> {
    let folder = {
        let log = LOG.lock().unwrap_or_else(PoisonError::into_inner);
        log.as_ref().map(|l| l.folder.clone())
    };
    let Some(folder) = folder else {
        return Err(io::Error::other("this run has no log"));
    };
    let mut all = String::new();
    for run in (0..=KEPT).rev() {
        match std::fs::read(file_of(&folder, run)) {
            Ok(b) => {
                if !all.is_empty() {
                    all.push('\n');
                }
                all.push_str(&String::from_utf8_lossy(&b));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(all)
}

/// The system and its version, as it names itself; else its kind.
fn system() -> String {
    let read = |path: &str| std::fs::read_to_string(path).ok();
    let named = if cfg!(target_os = "macos") {
        read("/System/Library/CoreServices/SystemVersion.plist").and_then(|t| {
            let (_, after) = t.split_once("<key>ProductVersion</key>")?;
            let (_, after) = after.split_once("<string>")?;
            let (version, _) = after.split_once("</string>")?;
            Some(format!("macOS {version}"))
        })
    } else if cfg!(target_os = "linux") {
        read("/etc/os-release").and_then(|t| {
            let name = t.lines().find_map(|l| l.strip_prefix("PRETTY_NAME="))?;
            Some(name.trim_matches('"').to_owned())
        })
    } else {
        None
    };
    named.unwrap_or_else(|| std::env::consts::OS.to_owned())
}

/// Now, as `2026-12-26 14:03 UTC`.
fn utc_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    utc(secs)
}

/// Days to the civil calendar (proleptic Gregorian).
fn utc(secs: u64) -> String {
    let z = secs / 86_400 + 719_468;
    let (era, doe) = (z / 146_097, z % 146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + u64::from(m <= 2);
    let (h, min) = (secs / 3_600 % 24, secs / 60 % 60);
    format!("{y:04}-{m:02}-{d:02} {h:02}:{min:02} UTC")
}

/// Writes one line to VizDAW's log and to stderr, with `format!`
/// arguments ([`write`](crate::app_log::write)). Never on the audio thread.
#[macro_export]
macro_rules! app_log {
    ($($arg:tt)*) => {
        $crate::app_log::write(format_args!($($arg)*))
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_home_folder_is_a_tilde() {
        let h = |t: &str| hide_home(t, Some("/Users/ann"));
        assert_eq!(h("read /Users/ann/a.wav"), "read ~/a.wav");
        assert_eq!(h("/Users/anna/a, /Users/ann"), "/Users/anna/a, ~");
        assert_eq!(hide_home("/x", None), "/x");
    }

    #[test]
    fn times_are_utc() {
        assert_eq!(utc(0), "1970-01-01 00:00 UTC");
        assert_eq!(utc(951_825_600 + 3_660), "2000-02-29 13:01 UTC");
    }
}
