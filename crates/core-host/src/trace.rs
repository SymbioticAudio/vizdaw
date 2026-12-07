//! VizDAW's plug-in trace (plan b018 Rulings 1 to 3): what a plug-in tells
//! VizDAW and what VizDAW writes back, one line per event, to a log file
//! the owner switches on with `VIZDAW_TRACE_PLUGINS=1` at launch.
//!
//! Off by default. Off, [`plugin_trace!`](crate::plugin_trace) costs one
//! relaxed atomic load and evaluates none of its arguments. On, each line
//! takes a lock and a file write, so it is written from the main thread
//! and from plug-in callback queues only, never from the audio thread
//! (Ruling 3): values the engine sends from automation lanes are not
//! traced, and the header says so.
//!
//! A line is `{secs:>10.3} {thread} {area} {message}`: seconds since
//! [`start`], the thread's name (or `t<id>`), the area (`au`, `host`,
//! `window`) and the message.

use core_model::mixer::ParamId;
use std::fmt::Write as _;
use std::fs::File;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// The environment variable that switches the trace on at launch (`"1"`).
pub const ENV: &str = "VIZDAW_TRACE_PLUGINS";

/// The file's name in its folder; the last run's is [`LAST_FILE`].
const FILE_NAME: &str = "plugin-trace.log";
/// What the last run's file is renamed to when a new trace starts.
const LAST_FILE: &str = "plugin-trace.1.log";
/// Most values [`values`] lists.
const MAX_VALUES: usize = 32;

/// Whether a trace is running: the one thing a call site reads when off.
static ON: AtomicBool = AtomicBool::new(false);
/// The open file and the time the trace started.
static OUT: Mutex<Option<(File, Instant)>> = Mutex::new(None);

/// Whether the trace is on: one relaxed atomic load. Real-time safe.
#[inline]
pub fn enabled() -> bool {
    ON.load(Ordering::Relaxed)
}

/// Where the trace goes (Ruling 2): `~/Library/Logs/VizDAW` on macOS;
/// `%LOCALAPPDATA%\VizDAW\Logs` on Windows (`home` only when the known
/// folder cannot be read: `AppData\Local` in it); elsewhere
/// `$XDG_STATE_HOME/VizDAW` (`xdg_state`), else `~/.local/state/VizDAW`.
pub fn default_path(home: &Path, xdg_state: Option<&Path>) -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        let _ = xdg_state;
        home.join("Library/Logs/VizDAW").join(FILE_NAME)
    }
    #[cfg(windows)]
    {
        let _ = xdg_state;
        windows_path().unwrap_or_else(|_| {
            home.join("AppData")
                .join("Local")
                .join("VizDAW")
                .join("Logs")
                .join(FILE_NAME)
        })
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        xdg_state
            .map_or_else(|| home.join(".local/state"), Path::to_path_buf)
            .join("VizDAW")
            .join(FILE_NAME)
    }
}

/// Starts the trace at `path`: makes its folder, renames a file already
/// there to `plugin-trace.1.log` beside it (the last run's, replacing an
/// older one), writes the header, with `header` as its second line (the
/// app's title and version), and switches the trace on.
pub fn start(path: &Path, header: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if path.exists() {
        std::fs::rename(path, path.with_file_name(LAST_FILE))?;
    }
    let mut file = File::create(path)?;
    let unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let head = format!(
        "# VizDAW plug-in trace\n# {header}\n# started {unix} pid {pid} os {os} arch {arch}\n\
         # not traced: values the engine sends from automation lanes (audio thread)\n",
        pid = std::process::id(),
        os = std::env::consts::OS,
        arch = std::env::consts::ARCH,
    );
    file.write_all(head.as_bytes())?;
    file.flush()?;
    *OUT.lock().unwrap_or_else(PoisonError::into_inner) = Some((file, Instant::now()));
    ON.store(true, Ordering::Relaxed);
    Ok(())
}

/// `%LOCALAPPDATA%\VizDAW\Logs\plugin-trace.log`.
#[cfg(windows)]
fn windows_path() -> std::io::Result<PathBuf> {
    Ok(core_fsafe::local_app_data()?
        .join("VizDAW")
        .join("Logs")
        .join(FILE_NAME))
}

/// Starts the trace at [`default_path`] when [`ENV`] is `"1"`, reading
/// `HOME` and `XDG_STATE_HOME` (on Windows the local app-data folder);
/// returns where it goes. A trace that cannot start prints one line to
/// stderr, and the app runs without it.
pub fn start_from_env(header: &str) -> Option<PathBuf> {
    if std::env::var_os(ENV).is_none_or(|v| v != "1") {
        return None;
    }
    #[cfg(windows)]
    let path = match windows_path() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{ENV}: no local app-data folder ({e}), so no plug-in trace");
            return None;
        }
    };
    #[cfg(not(windows))]
    let path = {
        let Some(home) = std::env::var_os("HOME").filter(|h| !h.is_empty()) else {
            eprintln!("{ENV}: no HOME, so no plug-in trace");
            return None;
        };
        // The XDG rule: an empty or relative value is ignored.
        let xdg = std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute());
        default_path(Path::new(&home), xdg.as_deref())
    };
    match start(&path, header) {
        Ok(()) => Some(path),
        Err(e) => {
            eprintln!(
                "{ENV}: cannot write the plug-in trace to {}: {e}",
                path.display()
            );
            None
        }
    }
}

/// Writes one line in `area`. Call it through
/// [`plugin_trace!`](crate::plugin_trace), which skips it, arguments and
/// all, while the trace is off. Takes a lock and writes a file: never on
/// the audio thread.
pub fn write(area: &str, args: std::fmt::Arguments<'_>) {
    let thread = thread_name();
    let mut out = OUT.lock().unwrap_or_else(PoisonError::into_inner);
    let Some((file, t0)) = out.as_mut() else {
        return;
    };
    let secs = t0.elapsed().as_secs_f64();
    let line = format!("{secs:>10.3} {thread} {area} {args}\n");
    // A failed write loses the line, not the app.
    let _ = file.write_all(line.as_bytes());
    let _ = file.flush();
}

/// The calling thread's name, else `t<id>`; spaces become `_` so the
/// line's columns stay apart.
fn thread_name() -> String {
    let t = std::thread::current();
    match t.name() {
        Some(n) => n.replace(' ', "_"),
        None => {
            let id = format!("{:?}", t.id());
            let digits: String = id.chars().filter(char::is_ascii_digit).collect();
            format!("t{digits}")
        }
    }
}

/// Parameter values as `[3=0.25,7=1]`: at most 32, then ` +N more`.
pub fn values(v: &[(ParamId, f64)]) -> String {
    let mut s = String::from("[");
    for (i, (id, x)) in v.iter().take(MAX_VALUES).enumerate() {
        if i > 0 {
            s.push(',');
        }
        let _ = write!(s, "{}={x}", id.0);
    }
    s.push(']');
    if v.len() > MAX_VALUES {
        let _ = write!(s, " +{} more", v.len() - MAX_VALUES);
    }
    s
}

/// Writes one trace line in `$area` (a string literal) with `format!`
/// arguments, only while the trace is on: off, it is one relaxed atomic
/// load, and no argument is evaluated. Never use it on the audio thread.
#[macro_export]
macro_rules! plugin_trace {
    ($area:literal, $($arg:tt)*) => {
        if $crate::trace::enabled() {
            $crate::trace::write($area, format_args!($($arg)*))
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_by_default_and_arguments_are_not_evaluated() {
        let n = std::cell::Cell::new(0);
        let bump = || {
            n.set(n.get() + 1);
            1
        };
        assert!(!enabled());
        crate::plugin_trace!("host", "x={}", bump());
        assert_eq!(n.get(), 0);
    }

    #[test]
    fn values_are_capped_at_32() {
        let v: Vec<(ParamId, f64)> = (0..40).map(|i| (ParamId(i), 0.5)).collect();
        let s = values(&v);
        assert!(
            s.starts_with("[0=0.5,1=0.5,") && s.ends_with("31=0.5] +8 more"),
            "{s}"
        );
        assert_eq!(values(&[]), "[]");
    }
}
