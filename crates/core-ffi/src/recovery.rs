//! Crash recovery (spec §10): the crash marker a project keeps while it is
//! open, what the app checks before opening a project (a leftover marker,
//! a newer autosave), and the autosave interval.

use crate::error::VizError;
use crate::guard::{ffi_guard, lock};
use crate::snapshot::PluginRefRow;
use core_model::file;
use core_model::mixer::PluginRef;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// How often a project with unsaved changes is autosaved (spec §10).
pub const AUTOSAVE_INTERVAL: Duration = Duration::from_secs(120);

static SUPPORT: Mutex<Option<PathBuf>> = Mutex::new(None);
/// Projects open in this process (their markers are not crashes).
static OPEN: Mutex<BTreeMap<PathBuf, BTreeMap<u64, Vec<PluginRef>>>> = Mutex::new(BTreeMap::new());
static INTERVAL_MS: AtomicU64 = AtomicU64::new(120_000);
static LOOP_WAIT_MS: AtomicU64 = AtomicU64::new(600_000);

/// Where VizDAW keeps its own files: set by the app, else
/// [`default_support_dir`]. Test builds (`test-hooks`)
/// default to a per-process temporary folder, so tests never touch the
/// user's; it starts empty.
pub fn support_dir() -> PathBuf {
    if let Some(p) = lock(&SUPPORT).clone() {
        return p;
    }
    #[cfg(feature = "test-hooks")]
    {
        static TEST_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        TEST_DIR
            .get_or_init(|| {
                let p = std::env::temp_dir()
                    .join(format!("vizdaw-test-support-{}", std::process::id()));
                // A folder of this name is an earlier process's: process
                // IDs are reused and test runs leave theirs behind. Task 9:
                // a stale `surfaces.json.bad` in one failed a Kontrol test.
                let _ = std::fs::remove_dir_all(&p);
                p
            })
            .clone()
    }
    #[cfg(not(feature = "test-hooks"))]
    {
        default_support_dir()
    }
}

/// `~/Library/Application Support/VizDAW` (macOS),
/// `%LOCALAPPDATA%\VizDAW` (Windows), `~/.local/share/vizdaw` elsewhere.
///
/// On Windows the folder is looked up once per process; when it cannot be
/// found this panics with a message naming it (never a fallback to `HOME`
/// or the current folder), so the failure shows at the first call and not
/// part-way through a save.
pub fn default_support_dir() -> PathBuf {
    #[cfg(windows)]
    {
        // Local, not roaming: crash markers, recovered files and the
        // Co-Producer's stand-ins (copies of media, possibly large) are
        // this machine's, and so are the plug-in catalog (this machine's
        // plug-in files) and surfaces.json (its MIDI port names).
        static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        DIR.get_or_init(|| {
            known_folder("VizDAW's support folder", core_fsafe::local_app_data()).join("VizDAW")
        })
        .clone()
    }
    #[cfg(not(windows))]
    {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        if cfg!(target_os = "macos") {
            home.join("Library/Application Support/VizDAW")
        } else {
            home.join(".local/share/vizdaw")
        }
    }
}

/// The Windows known folder `found`, or a panic naming `what` and the
/// folder (coordinator ruling, Task 6b: the callers return a plain path,
/// and a fallback to `HOME` or the current folder is never right; at FFI
/// entry points `ffi_guard` turns the panic into an error).
#[cfg(windows)]
#[allow(clippy::panic)]
pub(crate) fn known_folder(what: &str, found: std::io::Result<PathBuf>) -> PathBuf {
    found.unwrap_or_else(|e| panic!("{what}: {e}"))
}

/// Makes `path` the folder for crash markers (and, in the app, the plugin
/// catalog's folder).
#[uniffi::export]
pub fn set_support_dir(path: String) -> Result<(), VizError> {
    ffi_guard(|| {
        *lock(&SUPPORT) = Some(PathBuf::from(path));
        Ok(())
    })
}

/// The autosave interval (tests shorten it).
pub fn autosave_interval() -> Duration {
    Duration::from_millis(INTERVAL_MS.load(Ordering::Relaxed))
}

/// Sets the autosave interval (test hook).
#[cfg(feature = "test-hooks")]
pub fn set_autosave_interval_ms(ms: u64) {
    INTERVAL_MS.store(ms, Ordering::Relaxed);
}

/// How long a due autosave waits at most for a loop that records or that is
/// not in the song yet (tests change it).
pub fn autosave_loop_wait() -> Duration {
    Duration::from_millis(LOOP_WAIT_MS.load(Ordering::Relaxed))
}

/// Sets how long a due autosave waits for a loop (test hook).
#[cfg(feature = "test-hooks")]
pub fn set_autosave_loop_wait_ms(ms: u64) {
    LOOP_WAIT_MS.store(ms, Ordering::Relaxed);
}

/// The identity of a project here: its canonical path (remembered by the
/// session, so a moved package still closes the marker it opened).
pub fn key(project: &Path) -> PathBuf {
    std::fs::canonicalize(project).unwrap_or_else(|_| project.to_path_buf())
}

/// `open-projects/<FNV-1a of the project key>.json`.
fn marker_path(key: &Path) -> PathBuf {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in key.to_string_lossy().as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    support_dir()
        .join("open-projects")
        .join(format!("{h:016x}.json"))
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Marker {
    project: String,
    /// The plugins being loaded when it was written.
    loading: Vec<PluginRef>,
}

/// Writes the one marker of `key`: the plugins every session open on it
/// is loading.
fn flush(key: &Path, sessions: &BTreeMap<u64, Vec<PluginRef>>) -> Result<(), String> {
    let path = marker_path(key);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let mut loading: Vec<PluginRef> = Vec::new();
    for r in sessions.values().flatten() {
        if !loading.contains(r) {
            loading.push(r.clone());
        }
    }
    let m = Marker {
        project: key.to_string_lossy().into_owned(),
        loading,
    };
    let text = serde_json::to_string(&m).map_err(|e| e.to_string())?;
    file::write_atomic(&path, text.as_bytes()).map_err(|e| e.to_string())
}

/// The marker as it is on disk (to put back if an open fails).
pub fn backup(key: &Path) -> Option<Vec<u8>> {
    std::fs::read(marker_path(key)).ok()
}

/// Puts a [`backup`] back when no session is open on `key`.
pub fn restore(key: &Path, saved: Option<Vec<u8>>) {
    if let Some(bytes) = saved
        && !lock(&OPEN).contains_key(key)
    {
        let path = marker_path(key);
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = file::write_atomic(&path, &bytes);
    }
}

/// Notes that session `sid` has `key` open and writes the marker.
pub fn opened(key: &Path, sid: u64, loading: &[PluginRef]) -> Result<(), String> {
    let mut open = lock(&OPEN);
    let sessions = open.entry(key.to_path_buf()).or_default();
    sessions.insert(sid, loading.to_vec());
    flush(key, sessions)
}

/// Rewrites `key`'s marker with session `sid`'s loading plugins (merged
/// with the other sessions open on it). Nothing for a closed session.
pub fn write_marker(key: &Path, sid: u64, loading: &[PluginRef]) -> Result<(), String> {
    let mut open = lock(&OPEN);
    match open.get_mut(key) {
        Some(sessions) if sessions.contains_key(&sid) => {
            sessions.insert(sid, loading.to_vec());
            flush(key, sessions)
        }
        _ => Ok(()),
    }
}

/// A clean close of session `sid`: the marker goes with the last one.
pub fn closed(key: &Path, sid: u64) {
    let mut open = lock(&OPEN);
    let Some(sessions) = open.get_mut(key) else {
        return;
    };
    if sessions.remove(&sid).is_none() {
        return;
    }
    if sessions.is_empty() {
        open.remove(key);
        let _ = std::fs::remove_file(marker_path(key));
    } else {
        let _ = flush(key, sessions);
    }
}

/// Forgets that `project` is open without removing its marker, as a crash
/// would (test hook).
#[cfg(feature = "test-hooks")]
pub fn forget_open(project: &Path) {
    lock(&OPEN).remove(&key(project));
}

/// Called right before a plugin host sync that may start loads, and before
/// a plug-in is given a preset (test hook: lets a test look at the marker
/// on disk at that moment).
#[cfg(feature = "test-hooks")]
static BEFORE_SYNC: Mutex<Option<fn()>> = Mutex::new(None);

/// Sets the [`BEFORE_SYNC`] hook (test hook).
#[cfg(feature = "test-hooks")]
pub fn set_before_sync_hook(f: Option<fn()>) {
    *lock(&BEFORE_SYNC) = f;
}

/// Runs the before-sync hook, if any.
pub fn before_sync() {
    #[cfg(feature = "test-hooks")]
    {
        let f = *lock(&BEFORE_SYNC);
        if let Some(f) = f {
            f();
        }
    }
}

/// What the app must ask before opening a project (spec §10).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RecoveryInfo {
    /// VizDAW quit unexpectedly while it was open (a marker is left and no
    /// window here has it open): offer "Open with Plugins Off".
    pub crashed: bool,
    /// The plugins it was loading then (offer to disable them).
    pub loading: Vec<PluginRefRow>,
    /// The newest autosave, when it is newer than `project.json`: offer
    /// "Restore autosave".
    pub autosave: Option<String>,
}

/// Checks `path` before it is opened.
#[uniffi::export]
pub fn recovery_check(path: String) -> Result<RecoveryInfo, VizError> {
    ffi_guard(|| {
        let p = PathBuf::from(&path);
        let k = key(&p);
        let marker = std::fs::read_to_string(marker_path(&k)).ok();
        let crashed = marker.is_some() && !lock(&OPEN).contains_key(&k);
        let loading = marker
            .filter(|_| crashed)
            .and_then(|t| serde_json::from_str::<Marker>(&t).ok())
            .map(|m| m.loading.iter().map(Into::into).collect())
            .unwrap_or_default();
        let mtime = |f: &Path| std::fs::metadata(f).and_then(|m| m.modified()).ok();
        let saved = mtime(&p.join(file::PROJECT_FILE));
        let autosave = file::list_autosaves(&p)
            .ok()
            .and_then(|v| v.into_iter().next())
            .filter(|a| match (mtime(a), saved) {
                (Some(a), Some(s)) => a > s,
                (Some(_), None) => true,
                _ => false,
            })
            .map(|a| a.to_string_lossy().into_owned());
        Ok(RecoveryInfo {
            crashed,
            loading,
            autosave,
        })
    })
}
