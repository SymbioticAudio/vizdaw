//! The Co-Producer platform seams (slice 10l Task 5): the approval store
//! the launch picks, the off marker, where `vizdaw-mcp` is, the Secret
//! Service item's names, and the platform's facts about real processes.
//! No test here loads or saves through the Keychain or the Secret Service.

use std::collections::HashMap;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::path::Path;

use vizdaw_app::co_producer::settings::{CoProducerSink, OFF_MARKER};
use vizdaw_gpui::co_producer::live::{LiveSink, approval_store, server_path};
use vizdaw_gpui::co_producer::secret;

fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

/// Review Focus 3: with test hooks the approvals stay in memory, so the
/// e2e never reaches the platform's store; without them the platform's
/// store is built (and here never loaded or saved).
#[test]
fn test_hooks_keep_approvals_in_memory() {
    let hooked = approval_store(&env(&[("VIZDAW_TEST_HOOKS", "1")]));
    assert_eq!(hooked.kind(), "memory");
    let other = approval_store(&env(&[("VIZDAW_TEST_HOOKS", "0")]));
    let plain = approval_store(&env(&[]));
    // Windows has no secure store yet: approvals stay in memory.
    let want = if cfg!(target_os = "macos") {
        "keychain"
    } else if cfg!(windows) {
        "memory"
    } else {
        "secret-service"
    };
    assert_eq!(other.kind(), want);
    assert_eq!(plain.kind(), want);
}

/// The empty marker is written only where nothing is: a link there is
/// left as it is, and so is its target (`S/VizDAWApp.swift:83-94`).
#[test]
fn the_off_marker_is_never_a_link() {
    let d = tempfile::tempdir().unwrap();
    let support = d.path().join("support");
    let marker = support.join(OFF_MARKER);
    let mut sink = LiveSink::new(support.clone());

    sink.mark_off(true);
    assert_eq!(std::fs::read(&marker).unwrap(), b"");
    sink.mark_off(false);
    assert!(std::fs::symlink_metadata(&marker).is_err());

    let target = d.path().join("elsewhere");
    std::fs::write(&target, b"keep").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &marker).unwrap();
    #[cfg(windows)]
    {
        // Without the privilege to make links (error 1314) the rest
        // cannot run: say why and stop.
        if let Err(e) = std::os::windows::fs::symlink_file(&target, &marker) {
            assert_eq!(e.raw_os_error(), Some(1314), "{e}");
            eprintln!("skipped: this account cannot make symbolic links");
            return;
        }
    }
    sink.mark_off(true);
    assert!(
        std::fs::symlink_metadata(&marker)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(std::fs::read(&target).unwrap(), b"keep");
    // Off is off: the link goes, its target stays.
    sink.mark_off(false);
    assert!(std::fs::symlink_metadata(&marker).is_err());
    assert_eq!(std::fs::read(&target).unwrap(), b"keep");
}

/// `vizdaw-mcp` sits beside the app's own executable
/// (`S/CoProducerSettingsView.swift:18-21`).
#[test]
fn the_server_path_is_beside_the_app() {
    let p = server_path();
    let want = format!("vizdaw-mcp{}", std::env::consts::EXE_SUFFIX);
    assert_eq!(p.file_name().unwrap(), want.as_str(), "{p:?}");
    let exe = std::env::current_exe().unwrap();
    assert_eq!(p.parent(), exe.parent());
}

#[test]
fn secret_attributes_are_vizdaws() {
    assert_eq!(
        secret::ATTRIBUTES,
        [("application", "vizdaw"), ("item", "co-producer-approvals")]
    );
    assert_eq!(secret::LABEL, "VizDAW Co-Producer approvals");
    assert_eq!(secret::CONTENT_TYPE, "application/json");
    assert_eq!(
        secret::save_error("org.freedesktop.DBus.Error.ServiceUnknown"),
        "The Co-Producer approvals could not be saved (org.freedesktop.DBus.Error.ServiceUnknown)."
    );
}

/// Review I-1: every Secret Service wait is bounded, so a stuck service
/// cannot freeze the UI thread. A call is cut off at a few seconds; the
/// unlock prompt waits longer for the composer, but not for ever.
#[test]
fn secret_service_waits_are_bounded() {
    use std::time::{Duration, Instant};
    assert!(secret::METHOD_TIMEOUT >= Duration::from_secs(1));
    assert!(secret::METHOD_TIMEOUT <= Duration::from_secs(10));
    assert!(secret::PROMPT_WAIT > secret::METHOD_TIMEOUT);
    assert!(secret::PROMPT_WAIT <= Duration::from_secs(300));

    assert_eq!(secret::within(Duration::from_secs(5), || 7), Some(7));
    // A call that never answers is given up on at the limit; its thread
    // ends when the call does (here, when the test lets it go).
    let (release, wait) = std::sync::mpsc::channel::<()>();
    let start = Instant::now();
    let r = secret::within(Duration::from_millis(200), move || wait.recv().is_ok());
    let took = start.elapsed();
    assert_eq!(r, None);
    assert!(took >= Duration::from_millis(200), "{took:?}");
    assert!(took < Duration::from_secs(5), "{took:?}");
    drop(release);
}

#[cfg(target_os = "macos")]
#[test]
fn darwin_facts_read_this_process() {
    use vizdaw_app::co_producer::ClientFacts;
    use vizdaw_gpui::co_producer::facts_macos::DarwinClientFacts;
    let me = std::process::id() as i32;
    let f = DarwinClientFacts.process(me).expect("this process");
    assert_eq!(f.pid, me);
    assert!(f.parent > 0, "{f:?}");
    assert!(f.started > 0, "{f:?}");
    assert!(!f.launch.is_empty(), "{f:?}");
    let exe = std::env::current_exe().unwrap();
    assert_eq!(
        f.path
            .as_deref()
            .and_then(|p| std::fs::canonicalize(Path::new(p)).ok()),
        std::fs::canonicalize(&exe).ok(),
    );
    // A test binary is no `.app`'s main executable.
    assert_eq!(f.app_bundle, None);
    assert_eq!(DarwinClientFacts.process(0), None);
}

#[cfg(target_os = "linux")]
#[test]
fn peer_token_reads_this_process() {
    use std::os::fd::AsRawFd;
    use vizdaw_gpui::co_producer::peer_linux::peer_token;
    let (a, _b) = std::os::unix::net::UnixStream::pair().unwrap();
    let t = peer_token(a.as_raw_fd()).expect("a connected socket");
    assert_eq!(t[5], std::process::id());
    // SAFETY: `getuid` and `getgid` have no preconditions.
    assert_eq!(t[1], unsafe { libc::getuid() });
    assert_eq!(t[2], unsafe { libc::getgid() });
    assert_eq!([t[0], t[3], t[4], t[6], t[7]], [0; 5]);
    assert_eq!(peer_token(-1), None);
}

/// Ruling 8: Linux has no code signature to check, so no caller is ever
/// known; this process is an unverified host keyed by its own path.
#[cfg(target_os = "linux")]
#[test]
fn linux_facts_never_know_a_caller() {
    use std::os::fd::AsRawFd;
    use vizdaw_app::co_producer::{ClientFacts, ClientIdentity};
    use vizdaw_ffi::control::PeerRow;
    use vizdaw_gpui::co_producer::facts_linux::LinuxClientFacts;
    use vizdaw_gpui::co_producer::peer_linux::peer_token;
    let me = std::process::id() as i32;
    let f = LinuxClientFacts.process(me).expect("this process");
    let exe = std::env::current_exe().unwrap();
    assert_eq!(f.path.as_deref().map(Path::new), Some(exe.as_path()));
    assert!(!f.valid);
    assert_eq!((f.team.clone(), f.cdhash.clone()), (None, None));
    assert!(f.parent > 0 && !f.launch.is_empty(), "{f:?}");
    assert_eq!(LinuxClientFacts.bundled_mcp_hash(), None);

    let (a, _b) = std::os::unix::net::UnixStream::pair().unwrap();
    let token = peer_token(a.as_raw_fd()).unwrap();
    let peer = PeerRow {
        conn: 1,
        audit_token: token.to_vec(),
    };
    let id = ClientIdentity::decide(Some(&peer), Some("label"), &LinuxClientFacts);
    assert_eq!(id.kind(), "unverified", "{id:?}");
    assert_eq!(id.path(), Some(exe.to_string_lossy().as_ref()));
}

/// Review Focus 3: with no Secret Service on the bus, the store reads
/// none and a save fails without a crash, so VizDAW keeps asking.
#[cfg(target_os = "linux")]
#[test]
fn a_missing_secret_service_is_no_approvals() {
    use vizdaw_app::co_producer::ApprovalStore;
    use vizdaw_gpui::co_producer::store_linux::SecretServiceApprovalStore;
    let d = tempfile::tempdir().unwrap();
    let address = format!("unix:path={}", d.path().join("no-bus").display());
    let store = SecretServiceApprovalStore::at(Some(address));
    assert!(store.load().is_empty());
    let e = store.save(&[]).unwrap_err();
    assert!(
        e.starts_with("The Co-Producer approvals could not be saved"),
        "{e}"
    );
}

/// Review I-1: a bus that takes the connection and never answers (here a
/// socket nobody reads) is given up on after `METHOD_TIMEOUT`: the store
/// reads none and the save fails, as with no service at all.
#[cfg(target_os = "linux")]
#[test]
fn a_silent_secret_service_is_bounded() {
    use std::time::Instant;
    use vizdaw_app::co_producer::ApprovalStore;
    use vizdaw_gpui::co_producer::store_linux::SecretServiceApprovalStore;
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("silent-bus");
    let _listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
    let store = SecretServiceApprovalStore::at(Some(format!("unix:path={}", path.display())));
    let bound = secret::METHOD_TIMEOUT * 3;

    let start = Instant::now();
    assert!(store.load().is_empty());
    assert!(start.elapsed() < bound, "{:?}", start.elapsed());

    let start = Instant::now();
    let e = store.save(&[]).unwrap_err();
    assert!(start.elapsed() < bound, "{:?}", start.elapsed());
    assert!(
        e.starts_with("The Co-Producer approvals could not be saved"),
        "{e}"
    );
}

#[test]
fn the_server_has_the_platforms_suffix() {
    let want = format!("vizdaw-mcp{}", std::env::consts::EXE_SUFFIX);
    assert_eq!(server_path().file_name().unwrap(), want.as_str());
}
