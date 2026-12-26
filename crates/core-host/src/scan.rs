//! The scanner protocol (spec §8): one `vizdaw-scan` process per plugin,
//! so a crash or a hang costs only that process; its outcome becomes a
//! catalog entry (a crash, non-zero exit or timeout blocklists the plugin).

use crate::catalog::{Catalog, CatalogEntry, ScanStatus, Source};
use crate::info::{PluginInfo, PluginKind};
use core_model::mixer::{PluginFormat, PluginRef};
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Time a CLAP, VST3 or AU v2 scan may take (spec §8).
pub const TIMEOUT: Duration = Duration::from_secs(10);
/// Time an AU v3 scan may take.
pub const TIMEOUT_AU_V3: Duration = Duration::from_secs(30);
/// Scans run at once.
pub const PARALLEL: usize = 4;

/// `vizdaw-scan`'s exit status for a crash is this plus the signal (204 for
/// SIGILL, 4 … 211 for SIGSEGV, 11): the scanner catches the fatal signals
/// and ends by itself, so the system makes no crash report. It is far from
/// 2 (a failure message) and from a shell's 128 plus the signal. A plug-in
/// could still call `exit` with it, so it counts only with the signal's
/// [`crash_line`] on stderr; without the line it is a failure like any
/// other status.
pub const CRASH_STATUS: i32 = 200;

/// The line the scanner's signal handler writes to stderr before it ends
/// (it starts with a line break: a plug-in may have left a line open).
pub fn crash_line(signal: i32) -> String {
    format!("\nvizdaw-scan: the plug-in crashed (signal {signal})\n")
}

/// What `vizdaw-scan` prints on success (one JSON line on stdout).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScanReply {
    /// `--list`: the plugins of a source.
    Listed(Vec<(PluginRef, PluginKind)>),
    /// `--id`: the plugin loaded, activated at 48 kHz / 512, processed one
    /// silent block and deactivated.
    Scanned(PluginInfo),
    /// It cannot be checked outside the app (AU v3), and why.
    NotValidated(String),
}

/// How one scan ended.
#[derive(Debug, Clone, PartialEq)]
pub enum ScanOutcome {
    /// The scanner answered.
    Done(ScanReply),
    /// A signal ended the scanner (`None`: unknown), caught by its handler
    /// ([`CRASH_STATUS`]) or not.
    Crashed(Option<i32>),
    /// It took longer than allowed and was killed.
    TimedOut,
    /// It exited with an error message.
    Failed(String),
}

impl ScanOutcome {
    /// The blocklist reason (spec §8), when this blocklists the plugin.
    pub fn reason(&self) -> Option<String> {
        match self {
            ScanOutcome::Done(_) => None,
            ScanOutcome::Crashed(Some(sig)) => Some(format!("crashed (signal {sig})")),
            ScanOutcome::Crashed(None) => Some("crashed".to_string()),
            ScanOutcome::TimedOut => Some("timed out".to_string()),
            ScanOutcome::Failed(m) => Some(format!("failed: {m}")),
        }
    }
}

/// One scan to run.
#[derive(Debug, Clone, PartialEq)]
pub struct ScanRequest {
    /// Format.
    pub format: PluginFormat,
    /// Source path (CLAP or VST3 bundle; ignored for AU).
    pub path: PathBuf,
    /// The plugin to scan, or `None` to list the source.
    pub id: Option<String>,
    /// Time allowed.
    pub timeout: Duration,
}

impl ScanRequest {
    /// The command-line arguments of `vizdaw-scan` for this request.
    pub fn args(&self) -> Vec<String> {
        let mut a = vec![
            "--format".to_string(),
            match self.format {
                PluginFormat::Clap => "clap".to_string(),
                PluginFormat::Au => "au".to_string(),
                PluginFormat::Vst3 => "vst3".to_string(),
                // Built-ins are never scanned; the text is for completeness.
                PluginFormat::Builtin => "builtin".to_string(),
            },
            "--path".to_string(),
            self.path.to_string_lossy().into_owned(),
        ];
        match &self.id {
            Some(id) => {
                a.push("--id".into());
                a.push(id.clone());
            }
            None => a.push("--list".into()),
        }
        a
    }
}

fn signal_of(status: &std::process::ExitStatus) -> Option<i32> {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        status.signal()
    }
    #[cfg(windows)]
    {
        status
            .code()
            .and_then(|c| windows_signal(u32::from_ne_bytes(c.to_ne_bytes())))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = status;
        None
    }
}

/// Windows: a process an exception ended exits with the exception's code
/// (an error NTSTATUS, `0xC…`). The ones the C runtime raises as a signal
/// are named by that signal's number, as on Unix: an access violation or
/// a stack overflow is SIGSEGV (11), an illegal or privileged instruction
/// SIGILL (4), a division by zero or a float fault (the multiple-fault
/// codes included) SIGFPE (8), and a fast-fail (an abort, as Rust's
/// `abort` ends a process) SIGABRT, named 6 as on Unix. An array-bounds
/// fault is no signal: a plain crash.
#[cfg(windows)]
fn windows_signal(code: u32) -> Option<i32> {
    match code {
        0xC000_0005 | 0xC000_00FD => Some(11),
        0xC000_001D | 0xC000_0096 => Some(4),
        0xC000_008D..=0xC000_0095 | 0xC000_02B4 | 0xC000_02B5 => Some(8),
        0xC000_0409 => Some(6),
        _ => None,
    }
}

/// Windows: whether the exit code is an error NTSTATUS (an exception the
/// process did not survive) that [`windows_signal`] does not name.
#[cfg(windows)]
fn other_exception(status: &std::process::ExitStatus) -> bool {
    status
        .code()
        .is_some_and(|c| u32::from_ne_bytes(c.to_ne_bytes()) >= 0xC000_0000)
}

/// The signal the scanner's handler caught, from its exit status and what
/// is known of its stderr (`None`: the whole of it couldn't be read, so a
/// missing line says nothing).
fn caught_signal(status: &std::process::ExitStatus, stderr: Option<&str>) -> Option<i32> {
    let sig = status.code()? - CRASH_STATUS;
    let said = stderr.is_none_or(|e| e.contains(&crash_line(sig)));
    ((1..32).contains(&sig) && said).then_some(sig)
}

/// Most output kept from each pipe.
const MAX_OUTPUT: u64 = 1 << 20;
/// How long to wait for the pipes to close once the scanner is gone.
const DRAIN_WAIT: Duration = Duration::from_secs(2);

/// Runs `exe` (the `vizdaw-scan` binary) for `req` and waits for it, at
/// most `req.timeout`.
pub fn run(exe: &Path, req: &ScanRequest) -> ScanOutcome {
    let mut cmd = Command::new(exe);
    cmd.args(req.args());
    run_command(cmd, req.timeout)
}

/// Kills the child, and on unix its whole process group (a plugin may have
/// forked helpers that hold the pipes), then reaps it.
fn kill_tree(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        let group = format!("-{}", child.id());
        let killed = Command::new("kill")
            .args(["-KILL", "--", &group])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !killed {
            let _ = child.kill();
        }
    }
    #[cfg(not(unix))]
    {
        let _ = child.kill();
    }
    let _ = child.wait();
}

fn run_command(mut cmd: Command, timeout: Duration) -> ScanOutcome {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return ScanOutcome::Failed(format!("cannot start the scanner: {e}")),
    };
    // Drain both pipes on their own threads: a large reply must never
    // block the child (which would look like a hang). Each thread keeps
    // draining past the cap so the child never blocks.
    let drain = |p: Option<Box<dyn Read + Send>>| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let mut rest = 0;
            if let Some(mut p) = p {
                let _ = (&mut p).take(MAX_OUTPUT).read_to_end(&mut buf);
                rest = std::io::copy(&mut p, &mut std::io::sink()).unwrap_or(1);
            }
            // The text, and whether it is all there was.
            let _ = tx.send((String::from_utf8_lossy(&buf).into_owned(), rest == 0));
        });
        rx
    };
    let out = drain(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let err = drain(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if start.elapsed() >= timeout => {
                kill_tree(&mut child);
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(e) => {
                kill_tree(&mut child);
                return ScanOutcome::Failed(e.to_string());
            }
        }
    };
    // A helper that outlives the scanner may still hold the pipes: wait a
    // little, then go on with what we have (the threads detach).
    let (stdout, _) = out.recv_timeout(DRAIN_WAIT).unwrap_or_default();
    let (stderr, whole) = err.recv_timeout(DRAIN_WAIT).unwrap_or_default();
    let Some(status) = status else {
        return ScanOutcome::TimedOut;
    };
    let caught = || caught_signal(&status, whole.then_some(stderr.as_str()));
    if let Some(sig) = signal_of(&status).or_else(caught) {
        return ScanOutcome::Crashed(Some(sig));
    }
    #[cfg(windows)]
    if other_exception(&status) {
        return ScanOutcome::Crashed(None);
    }
    if !status.success() {
        let msg = stderr.trim();
        return ScanOutcome::Failed(if msg.is_empty() {
            // It says "exit status" itself ("exit code" on Windows).
            status.to_string()
        } else {
            msg.lines().last().unwrap_or(msg).to_string()
        });
    }
    match stdout
        .lines()
        .rev()
        .filter(|l| !l.trim().is_empty())
        .find_map(|l| serde_json::from_str::<ScanReply>(l).ok())
    {
        Some(r) => ScanOutcome::Done(r),
        None => ScanOutcome::Failed("no reply".to_string()),
    }
}

/// Scans every plugin of `source`: lists it, then scans each plugin on its
/// own. A source that cannot be listed gives one blocklisted entry with an
/// empty id.
pub fn scan_source(exe: &Path, source: &Source, timeout: Duration) -> Vec<CatalogEntry> {
    let list = run(
        exe,
        &ScanRequest {
            format: source.format,
            path: source.path.clone(),
            id: None,
            timeout,
        },
    );
    let plugins = match list {
        ScanOutcome::Done(ScanReply::Listed(p)) => p,
        other => {
            let reason = other
                .reason()
                .unwrap_or_else(|| "failed: unexpected reply".to_string());
            return vec![CatalogEntry {
                source: source.clone(),
                plugin: PluginRef {
                    format: source.format,
                    id: String::new(),
                    name: source
                        .path
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    vendor: String::new(),
                    version: source.version.clone(),
                },
                kind: None,
                info: None,
                status: ScanStatus::Blocklisted { reason },
            }];
        }
    };
    plugins
        .into_iter()
        .map(|(plugin, kind)| {
            let outcome = run(
                exe,
                &ScanRequest {
                    format: source.format,
                    path: source.path.clone(),
                    id: Some(plugin.id.clone()),
                    timeout,
                },
            );
            let (info, status) = match outcome {
                ScanOutcome::Done(ScanReply::Scanned(info)) => (Some(info), ScanStatus::Ok),
                ScanOutcome::Done(ScanReply::NotValidated(_)) => (None, ScanStatus::NotValidated),
                ScanOutcome::Done(ScanReply::Listed(_)) => (
                    None,
                    ScanStatus::Blocklisted {
                        reason: "failed: unexpected reply".into(),
                    },
                ),
                other => (
                    None,
                    ScanStatus::Blocklisted {
                        reason: other.reason().unwrap_or_default(),
                    },
                ),
            };
            CatalogEntry {
                source: source.clone(),
                kind: info.as_ref().map(|i| i.kind).or(Some(kind)),
                plugin: info.as_ref().map_or(plugin, |i| i.plugin.clone()),
                info,
                status,
            }
        })
        .collect()
}

/// Scans `sources` with up to [`PARALLEL`] scanner processes at a time and
/// records the results in `catalog`. Returns the sources scanned.
pub fn scan_all(
    catalog: &mut Catalog,
    exe: &Path,
    sources: &[Source],
    timeout: impl Fn(&Source) -> Duration + Sync,
) -> usize {
    let results: Vec<(Source, Vec<CatalogEntry>)> = std::thread::scope(|s| {
        let mut out = Vec::new();
        for chunk in sources.chunks(PARALLEL.max(1)) {
            let handles: Vec<_> = chunk
                .iter()
                .map(|src| {
                    let t = &timeout;
                    s.spawn(move || (src.clone(), scan_source(exe, src, t(src))))
                })
                .collect();
            for h in handles {
                if let Ok(r) = h.join() {
                    out.push(r);
                }
            }
        }
        out
    });
    let n = results.len();
    for (src, entries) in results {
        catalog.record(&src, entries);
    }
    n
}

/// The standard folders of plug-ins in `format`, in search order (the
/// app's bundled folder, which comes first, is not among them):
/// - macOS: `~/Library/Audio/Plug-Ins/<VST3|CLAP>`, then
///   `/Library/Audio/Plug-Ins/<VST3|CLAP>`;
/// - Linux: `~/.vst3`, `/usr/lib/vst3`, `/usr/local/lib/vst3` (VST3) and
///   `~/.clap`, `/usr/lib/clap` (CLAP);
/// - Windows: `%COMMONPROGRAMFILES%\VST3` (VST3); each entry of `CLAP_PATH`
///   (split on `;`), `%COMMONPROGRAMFILES%\CLAP` and
///   `%LOCALAPPDATA%\Programs\Common\CLAP` (CLAP). The two folders come
///   from `FOLDERID_ProgramFilesCommon` and `FOLDERID_LocalAppData`; one
///   that cannot be read is left out.
///
/// AU has no folder list (the system finds AUs): it is always empty.
pub fn default_plugin_folders(format: PluginFormat) -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        windows_plugin_folders(
            format,
            std::env::var_os("CLAP_PATH"),
            core_fsafe::program_files_common().ok(),
            core_fsafe::local_app_data().ok(),
        )
    }
    #[cfg(not(windows))]
    {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let mut v = Vec::new();
        match format {
            PluginFormat::Vst3 => {
                if cfg!(target_os = "macos") {
                    v.extend(home.map(|h| h.join("Library/Audio/Plug-Ins/VST3")));
                    v.push(PathBuf::from("/Library/Audio/Plug-Ins/VST3"));
                } else {
                    v.extend(home.map(|h| h.join(".vst3")));
                    v.push(PathBuf::from("/usr/lib/vst3"));
                    v.push(PathBuf::from("/usr/local/lib/vst3"));
                }
            }
            PluginFormat::Clap => {
                if cfg!(target_os = "macos") {
                    v.extend(home.map(|h| h.join("Library/Audio/Plug-Ins/CLAP")));
                    v.push(PathBuf::from("/Library/Audio/Plug-Ins/CLAP"));
                } else {
                    v.extend(home.map(|h| h.join(".clap")));
                    v.push(PathBuf::from("/usr/lib/clap"));
                }
            }
            // Audio Units come from the system; built-ins have no files.
            PluginFormat::Au | PluginFormat::Builtin => {}
        }
        v
    }
}

/// [`default_plugin_folders`] on Windows, from explicit inputs: the
/// `CLAP_PATH` value, `%COMMONPROGRAMFILES%` and `%LOCALAPPDATA%` (`None`:
/// unknown, so its folder is left out). Empty `CLAP_PATH` entries are
/// skipped; the others are kept as they are (not trimmed).
#[cfg(windows)]
fn windows_plugin_folders(
    format: PluginFormat,
    clap_path: Option<std::ffi::OsString>,
    common: Option<PathBuf>,
    local: Option<PathBuf>,
) -> Vec<PathBuf> {
    let mut v = Vec::new();
    match format {
        PluginFormat::Vst3 => v.extend(common.map(|c| c.join("VST3"))),
        PluginFormat::Clap => {
            if let Some(list) = clap_path {
                use std::os::windows::ffi::{OsStrExt, OsStringExt};
                let wide: Vec<u16> = list.encode_wide().collect();
                v.extend(
                    wide.split(|&c| c == u16::from(b';'))
                        .filter(|e| !e.is_empty())
                        .map(|e| PathBuf::from(std::ffi::OsString::from_wide(e))),
                );
            }
            v.extend(common.map(|c| c.join("CLAP")));
            v.extend(local.map(|l| l.join("Programs").join("Common").join("CLAP")));
        }
        PluginFormat::Au | PluginFormat::Builtin => {}
    }
    v
}

/// Every CLAP bundle in the standard folders, as sources.
pub fn discover_clap() -> Vec<Source> {
    crate::clap::find_bundles(&crate::clap::search_paths())
        .iter()
        .map(|p| Source::clap_bundle(p))
        .collect()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_helper_holding_the_pipes_cannot_defeat_the_timeout() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "sleep 30 & sleep 30"]);
        let start = Instant::now();
        let out = run_command(cmd, Duration::from_millis(300));
        assert_eq!(out, ScanOutcome::TimedOut);
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    fn sh(script: &str) -> ScanOutcome {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", script]);
        run_command(cmd, Duration::from_secs(20))
    }

    /// The scanner's own way to report a crash: the status and its line. A
    /// death by signal still counts as one.
    #[test]
    fn a_caught_signal_and_a_death_by_signal_are_crashes() {
        let line = "printf 'open line\\nvizdaw-scan: the plug-in crashed (signal 11)\\n' >&2";
        assert_eq!(
            sh(&format!("{line}; exit 211")),
            ScanOutcome::Crashed(Some(11))
        );
        // SIGKILL, as the system makes no crash report (and shows no
        // window) for it; which signal it was comes from the status.
        assert_eq!(sh("kill -KILL $$"), ScanOutcome::Crashed(Some(9)));
        use std::os::unix::process::ExitStatusExt;
        for sig in [6, 11] {
            let status = std::process::ExitStatus::from_raw(sig);
            assert_eq!(signal_of(&status), Some(sig));
        }
        // The line can be lost past the output cap, or behind a helper
        // that holds the pipe: the status alone has to do.
        assert_eq!(
            sh(&format!("head -c 1100000 /dev/zero >&2; {line}; exit 211")),
            ScanOutcome::Crashed(Some(11))
        );
        assert_eq!(
            sh(&format!("sleep 5 & {line}; exit 211")),
            ScanOutcome::Crashed(Some(11))
        );
    }

    /// The status without the line (or with another signal's) is a
    /// plug-in's own `exit`, and the line without the status is nothing.
    #[test]
    fn a_status_without_its_line_is_a_failure() {
        assert_eq!(
            sh("exit 211"),
            ScanOutcome::Failed("exit status: 211".into())
        );
        let line = "printf '\\nvizdaw-scan: the plug-in crashed (signal 6)\\n' >&2";
        for code in [2, 200, 211, 255] {
            let got = sh(&format!("{line}; exit {code}"));
            assert!(matches!(got, ScanOutcome::Failed(_)), "{code}: {got:?}");
        }
    }

    #[test]
    fn invalid_utf8_and_trailing_noise_still_give_the_reply() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", r#"printf '{"not_validated":"x"}\n\377\376 log\n'"#]);
        assert_eq!(
            run_command(cmd, Duration::from_secs(5)),
            ScanOutcome::Done(ScanReply::NotValidated("x".into()))
        );
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;

    /// Exception codes the C runtime raises as signals are named by the
    /// signal; other exceptions are crashes without one.
    #[test]
    fn windows_exceptions_are_crashes() {
        assert_eq!(windows_signal(0xC000_0005), Some(11));
        assert_eq!(windows_signal(0xC000_001D), Some(4));
        assert_eq!(windows_signal(0xC000_0094), Some(8));
        assert_eq!(windows_signal(0xC000_0409), Some(6));
        assert_eq!(windows_signal(0xC000_02B4), Some(8));
        assert_eq!(windows_signal(0xC000_02B5), Some(8));
        // Array bounds exceeded: a crash without a signal.
        assert_eq!(windows_signal(0xC000_008C), None);
        assert_eq!(windows_signal(0xC000_0135), None);
        assert_eq!(windows_signal(1), None);
    }

    #[test]
    fn empty_clap_path_entries_and_unknown_folders_are_left_out() {
        let got = windows_plugin_folders(
            PluginFormat::Clap,
            Some(r"C:\a;;C:\b;".into()),
            None,
            Some(r"C:\Local".into()),
        );
        assert_eq!(
            got,
            vec![
                PathBuf::from(r"C:\a"),
                PathBuf::from(r"C:\b"),
                PathBuf::from(r"C:\Local\Programs\Common\CLAP"),
            ]
        );
        assert!(windows_plugin_folders(PluginFormat::Vst3, None, None, None).is_empty());
        assert!(
            windows_plugin_folders(PluginFormat::Au, None, Some(r"C:\C".into()), None).is_empty()
        );
    }
}
