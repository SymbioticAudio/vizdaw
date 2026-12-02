//! The scanner in its own process: listing, scanning, crashes, hangs and
//! the catalog cache.

use core_host::catalog::{Catalog, PluginStatus, Source};
use core_host::scan::{ScanOutcome, ScanReply, ScanRequest, run, scan_all};
use core_model::mixer::PluginFormat;
use std::path::Path;
use std::time::Duration;
use test_plugins::{Crash, set_crash};

fn exe() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_vizdaw-scan"))
}

fn req(id: Option<&str>, timeout: Duration) -> ScanRequest {
    ScanRequest {
        format: PluginFormat::Clap,
        path: test_plugins::bundle(),
        id: id.map(String::from),
        timeout,
    }
}

#[test]
fn lists_and_scans_a_plugin() {
    let ScanOutcome::Done(ScanReply::Listed(list)) =
        run(exe(), &req(None, Duration::from_secs(10)))
    else {
        panic!("no list");
    };
    assert_eq!(list.len(), 9);
    let ScanOutcome::Done(ScanReply::Scanned(info)) = run(
        exe(),
        &req(Some("vizdaw.test.ducker"), Duration::from_secs(10)),
    ) else {
        panic!("no scan");
    };
    assert_eq!(info.plugin.name, "Test Ducker");
    assert_eq!(info.sidechain_input(), Some(1));
}

#[test]
fn crashes_hangs_and_errors_have_reasons() {
    let crash = run(
        exe(),
        &req(Some("vizdaw.test.crasher"), Duration::from_secs(10)),
    );
    assert_eq!(
        crash.reason().as_deref(),
        Some("crashed (signal 11)"),
        "{crash:?}"
    );
    let hang = run(
        exe(),
        &req(Some("vizdaw.test.hanger"), Duration::from_millis(1500)),
    );
    assert_eq!(hang, ScanOutcome::TimedOut);
    assert_eq!(hang.reason().as_deref(), Some("timed out"));
    let nope = run(
        exe(),
        &req(Some("vizdaw.test.nope"), Duration::from_secs(10)),
    );
    let why = nope.reason().unwrap();
    assert!(
        why.starts_with("failed: ") && why.contains("not found"),
        "{why}"
    );
}

/// A copy of the bundle whose crasher a test may tell how to go down. One
/// per test, used again for each way: macOS checks every new library, which
/// is slow enough to trip the other tests' time limits.
fn crash_copy() -> (tempfile::TempDir, std::path::PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let copy = d.path().join("Copy.clap");
    test_plugins::copy_bundle(&copy);
    (d, copy)
}

/// Scans the crasher of `copy`, which goes down as `how`.
fn crash(copy: &Path, how: Crash) -> ScanOutcome {
    set_crash(copy, how);
    run(
        exe(),
        &ScanRequest {
            path: copy.to_path_buf(),
            ..req(Some("vizdaw.test.crasher"), Duration::from_secs(20))
        },
    )
}

/// The ways a plug-in goes down: each is still a crash with its signal.
#[test]
fn every_kind_of_crash_gives_its_signal() {
    let (_d, copy) = crash_copy();
    for (how, signals) in [
        (Crash::Write, &[11][..]),
        (Crash::Abort, &[6]),
        // A guard page: which of the two depends on the system.
        (Crash::Overflow, &[11, 10, 7]),
        (Crash::Thread, &[11]),
        (Crash::Quiet, &[11]),
        // A plug-in with a handler of its own that hands over to the one
        // it replaced.
        (Crash::Chained, &[11]),
    ] {
        let got = crash(&copy, how);
        let ScanOutcome::Crashed(Some(s)) = got else {
            panic!("{how:?}: {got:?}");
        };
        assert!(signals.contains(&s), "{how:?}: {got:?}");
        assert_eq!(got.reason(), Some(format!("crashed (signal {s})")));
    }
    // A plug-in that calls `exit` with the very status the handler uses for
    // SIGSEGV is a failure, as before, not a crash.
    assert_eq!(
        crash(&copy, Crash::Exit),
        ScanOutcome::Failed("exit status exit status: 211".into())
    );
}

/// The scanner's process ends by itself on a crash: the system never sees
/// a process die from a signal, so it makes no report, no core file and no
/// "quit unexpectedly" window.
///
/// The scanner runs as a copy under a name of its own: macOS stops writing
/// reports for a program that crashed often that day (by its name), and
/// other builds' scanners must not count.
#[cfg(unix)]
#[test]
fn a_crash_is_not_a_death_by_signal_for_the_system() {
    use std::os::unix::process::ExitStatusExt;
    let name = format!("vizdaw-scan-test-{}", std::process::id());
    let scanners = tempfile::tempdir().unwrap();
    let scanner = scanners.path().join(&name);
    std::fs::copy(exe(), &scanner).unwrap();
    let (_d, copy) = crash_copy();
    let mut deaths = Vec::new();
    for how in [
        Crash::Write,
        Crash::Abort,
        Crash::Overflow,
        Crash::Thread,
        Crash::Chained,
    ] {
        set_crash(&copy, how);
        let status = std::process::Command::new(&scanner)
            .args(["--format", "clap", "--id", "vizdaw.test.crasher", "--path"])
            .arg(&copy)
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        if status.signal().is_some() {
            deaths.push((how, status));
        }
    }
    // Both at once, so a failure shows what the deaths cost.
    assert_eq!((new_report(&name), deaths), (None, vec![]));
}

/// The system's crash report of program `name` (macOS), if one appears
/// within a few seconds.
#[cfg(target_os = "macos")]
fn new_report(name: &str) -> Option<String> {
    let home = std::env::var_os("HOME")?;
    let dir = Path::new(&home).join("Library/Logs/DiagnosticReports");
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_secs(4) {
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(e) => {
                eprintln!("skipped the report check: {} ({e})", dir.display());
                return None;
            }
        };
        for e in entries.flatten() {
            let file = e.file_name().to_string_lossy().into_owned();
            if file.starts_with(name) && file.ends_with(".ips") {
                return Some(file);
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    None
}

#[cfg(all(unix, not(target_os = "macos")))]
fn new_report(_: &str) -> Option<String> {
    None
}

#[test]
fn a_full_scan_fills_the_catalog_and_the_cache_follows_the_mtime() {
    // Work on a copy so touching it never disturbs other tests.
    let dir = std::env::temp_dir().join(format!("vizdaw-scan-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let copy = dir.join("Copy.clap");
    test_plugins::copy_bundle(&copy);
    let src = Source::clap_bundle(&copy);
    let mut cat = Catalog::new();
    let todo = cat.mark_found(std::slice::from_ref(&src));
    assert_eq!(todo, vec![src.clone()]);
    let n = scan_all(&mut cat, exe(), &todo, |_| Duration::from_millis(3000));
    assert_eq!(n, 1);
    let status = |id: &str| cat.status(PluginFormat::Clap, id).unwrap();
    for id in ["gain", "ducker", "synth4", "nan"] {
        assert_eq!(
            status(&format!("vizdaw.test.{id}")),
            PluginStatus::Ok,
            "{id}"
        );
    }
    assert_eq!(
        status("vizdaw.test.crasher"),
        PluginStatus::Blocklisted("crashed (signal 11)".into())
    );
    assert_eq!(
        status("vizdaw.test.hanger"),
        PluginStatus::Blocklisted("timed out".into())
    );
    assert!(
        cat.get(PluginFormat::Clap, "vizdaw.test.gain")
            .unwrap()
            .info
            .is_some()
    );
    // Unchanged: nothing to scan. Modified: scan again.
    assert!(cat.mark_found(&[Source::clap_bundle(&copy)]).is_empty());
    let exe_file = copy.join("Contents/MacOS/VizDAW Test");
    let target = if exe_file.exists() {
        exe_file
    } else {
        copy.clone()
    };
    let f = std::fs::File::options().write(true).open(&target).unwrap();
    f.set_modified(std::time::SystemTime::now() + Duration::from_secs(120))
        .unwrap();
    let again = Source::clap_bundle(&copy);
    assert_ne!(again.mtime, src.mtime);
    assert_eq!(cat.mark_found(std::slice::from_ref(&again)), vec![again]);
    assert!(
        cat.get(PluginFormat::Clap, "vizdaw.test.gain").is_none(),
        "the old scan is dropped"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn audio_units_are_listed_and_scanned() {
    use core_host::scan::scan_source;
    let src = Source {
        format: PluginFormat::Au,
        path: "au:aufx/dely/appl".into(),
        version: String::new(),
        mtime: 0,
    };
    let entries = scan_source(exe(), &src, Duration::from_secs(10));
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].plugin.name, "AUDelay");
    assert_eq!(entries[0].status, core_host::catalog::ScanStatus::Ok);
    let info = entries[0].info.as_ref().unwrap();
    assert!(info.params.iter().any(|p| p.name == "Delay Time"));
    let missing = run(
        exe(),
        &ScanRequest {
            format: PluginFormat::Au,
            path: "au:aufx/none/appl".into(),
            id: None,
            timeout: Duration::from_secs(10),
        },
    );
    assert!(missing.reason().unwrap().contains("not found"));
}
