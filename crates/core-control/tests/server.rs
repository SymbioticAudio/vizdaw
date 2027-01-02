//! The control socket: private directory, stale sockets, calls, limits,
//! timeouts and shutdown (spec §4.2, §8). Success paths wait generously
//! (slow CI); only deliberate timeouts are short.

use core_control::client::{CallError, Client};
use core_control::protocol::MAX_LINE;
use core_control::server::{Config, Server};
use core_control::transport::{Listener, Stream};
use core_control::{Command, ErrorCode};
use serde_json::{Value, json};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

const LONG: Duration = Duration::from_secs(20);

/// A short private directory (socket paths are limited to 103 bytes).
#[cfg(unix)]
fn private_dir() -> tempfile::TempDir {
    let d = tempfile::Builder::new()
        .prefix("vzc")
        .tempdir_in("/tmp")
        .unwrap();
    std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    d
}

/// A short private directory (socket paths are limited to 103 bytes)
/// under the temporary folder: the counterpart of `chmod 700`.
#[cfg(windows)]
fn private_dir() -> tempfile::TempDir {
    let d = tempfile::Builder::new().prefix("vzc").tempdir().unwrap();
    core_fsafe::make_private_dir(d.path()).unwrap();
    d
}

/// Makes `dir` (and its parents) a private directory.
#[cfg(unix)]
fn make_private(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).unwrap();
}

/// Makes `dir` (and its parents) a private directory.
#[cfg(windows)]
fn make_private(dir: &Path) {
    core_fsafe::create_private_dir(dir).unwrap();
}

/// Makes `dir`, a directory other users can use.
#[cfg(unix)]
fn make_open(dir: &Path) {
    std::fs::create_dir(dir).unwrap();
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Makes `dir`, a directory other users can use: a plain new folder's
/// access list is inherited, not protected, which
/// `core_fsafe::verify_private_dir` refuses.
#[cfg(windows)]
fn make_open(dir: &Path) {
    std::fs::create_dir(dir).unwrap();
}

fn sock(d: &tempfile::TempDir) -> PathBuf {
    d.path().join("ctl").join("s.sock")
}

/// Answers every call with `answer(command)` until `stop` is set.
fn fake_app(
    server: Arc<std::sync::Mutex<Server>>,
    stop: Arc<AtomicBool>,
    answer: impl Fn(&Command) -> Option<Value> + Send + 'static,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        while !stop.load(Ordering::SeqCst) {
            let call = server.lock().unwrap().next_call();
            match call {
                Some(c) => {
                    if let Some(v) = answer(&c.command) {
                        server.lock().unwrap().reply(c.token, Ok(v));
                    }
                }
                None => thread::sleep(Duration::from_millis(1)),
            }
        }
    })
}

#[cfg(unix)]
fn mode(p: &Path) -> u32 {
    std::fs::metadata(p).unwrap().permissions().mode() & 0o777
}

/// Mode bits are Unix's (the test that reads them is skipped on Windows).
#[cfg(windows)]
fn mode(_: &Path) -> u32 {
    unreachable!("no mode bits on Windows")
}

#[test]
#[cfg_attr(
    windows,
    ignore = "reads Unix mode bits; the_control_folder_admits_only_this_user checks Windows"
)]
fn it_listens_in_a_private_directory_and_cleans_up() {
    let d = private_dir();
    let path = sock(&d);
    let mut s = Server::start(&path, Config::default()).unwrap();
    assert_eq!(
        mode(path.parent().unwrap()),
        0o700,
        "the directory it made is private"
    );
    assert_eq!(mode(&path), 0o600, "the socket is the user's only");
    assert_eq!(s.dir(), path.parent().unwrap());
    assert!(s.screenshot_path().starts_with(path.parent().unwrap()));
    s.stop();
    assert!(!path.exists(), "the socket file goes on stop");
}

#[test]
fn unsafe_places_are_refused() {
    let d = private_dir();
    let open = d.path().join("open");
    make_open(&open);
    let e = Server::start(&open.join("s.sock"), Config::default())
        .err()
        .unwrap();
    assert!(e.0.contains("open to other users"), "{e}");
    assert!(Server::start(Path::new("rel/s.sock"), Config::default()).is_err());
    let long = d.path().join("x".repeat(120)).join("s.sock");
    assert!(
        Server::start(&long, Config::default())
            .err()
            .unwrap()
            .0
            .contains("at most 103")
    );
    let file = d.path().join("f.sock");
    std::fs::write(&file, b"").unwrap();
    let e = Server::start(&file, Config::default()).err().unwrap();
    assert!(e.0.contains("not a socket"), "{e}");
    assert!(file.exists(), "a file that is not a socket is left alone");
}

#[test]
fn a_stale_socket_is_replaced_but_a_live_one_is_not() {
    let d = private_dir();
    let path = sock(&d);
    make_private(path.parent().unwrap());
    drop(Listener::bind(&path).unwrap()); // leaves a dead socket file
    let live = Server::start(&path, Config::default()).unwrap();
    let e = Server::start(&path, Config::default()).err().unwrap();
    assert!(e.0.contains("another VizDAW"), "{e}");
    drop(live);
}

#[test]
fn calls_reach_the_app_and_local_commands_do_not() {
    let d = private_dir();
    let server = Arc::new(std::sync::Mutex::new(
        Server::start(&sock(&d), Config::default()).unwrap(),
    ));
    let stop = Arc::new(AtomicBool::new(false));
    let app = fake_app(Arc::clone(&server), Arc::clone(&stop), |c| match c {
        Command::StateGet { .. } => Some(json!({"playing": false})),
        other => panic!("the app got {other:?}"),
    });
    let mut c = Client::connect(&sock(&d)).unwrap();
    assert_eq!(
        c.call("state.get", json!({"target": "transport"}), LONG)
            .unwrap(),
        json!({"playing": false})
    );
    let list = c.call("commands.list", json!({}), LONG).unwrap();
    assert!(list["commands"].as_array().unwrap().len() >= 38);
    assert_eq!(
        c.call("ping", json!({}), LONG).unwrap(),
        json!({"pong": true})
    );
    match c.call("state.get", json!({"target": "nope"}), LONG) {
        Err(CallError::Reply(e)) => assert_eq!(e.code, ErrorCode::InvalidParams),
        other => panic!("{other:?}"),
    }
    stop.store(true, Ordering::SeqCst);
    app.join().unwrap();
}

#[test]
fn garbage_and_overlong_lines_get_errors_and_the_connection_survives() {
    let d = private_dir();
    let _s = Server::start(&sock(&d), Config::default()).unwrap();
    let mut c = Client::connect(&sock(&d)).unwrap();
    c.send_line("this is not json").unwrap();
    let v: Value = serde_json::from_str(&c.read_line().unwrap()).unwrap();
    assert_eq!(v["error"]["code"], "parse_error");
    assert_eq!(v["id"], Value::Null);
    c.send_line(&"x".repeat(MAX_LINE + 10)).unwrap();
    let v: Value = serde_json::from_str(&c.read_line().unwrap()).unwrap();
    assert_eq!(v["error"]["code"], "parse_error");
    c.send_line("").unwrap(); // blank lines are skipped
    assert_eq!(
        c.call("ping", json!({}), LONG).unwrap(),
        json!({"pong": true})
    );
}

#[test]
fn a_call_the_app_never_answers_times_out_and_the_late_answer_is_dropped() {
    let d = private_dir();
    let config = Config {
        app_timeout: Duration::from_millis(200),
        wait_grace: Duration::from_millis(100),
        ..Config::default()
    };
    let s = Server::start(&sock(&d), config).unwrap();
    let mut c = Client::connect(&sock(&d)).unwrap();
    let t0 = Instant::now();
    match c.call("app.quit", json!({}), LONG) {
        Err(CallError::Reply(e)) => assert_eq!(e.code, ErrorCode::Timeout),
        other => panic!("{other:?}"),
    }
    assert!(t0.elapsed() < Duration::from_secs(10));
    // The app takes the call late: nobody waits for it any more.
    assert!(
        s.next_call().is_none(),
        "a call nobody waits for is skipped"
    );
    // A wait gets its own timeout plus the grace.
    let t0 = Instant::now();
    match c.call(
        "wait",
        json!({"condition": "playing", "timeout_ms": 300}),
        LONG,
    ) {
        Err(CallError::Reply(e)) => assert_eq!(e.code, ErrorCode::Timeout),
        other => panic!("{other:?}"),
    }
    assert!(
        t0.elapsed() >= Duration::from_millis(400),
        "{:?}",
        t0.elapsed()
    );
}

#[test]
fn too_many_connections_are_turned_away() {
    let d = private_dir();
    let config = Config {
        max_connections: 2,
        ..Config::default()
    };
    let _s = Server::start(&sock(&d), config).unwrap();
    let mut a = Client::connect(&sock(&d)).unwrap();
    let mut b = Client::connect(&sock(&d)).unwrap();
    // Both are served (each answers a ping), so both count.
    a.call("ping", json!({}), LONG).unwrap();
    b.call("ping", json!({}), LONG).unwrap();
    let mut c = Client::connect(&sock(&d)).unwrap();
    let v: Value = serde_json::from_str(&c.read_line().unwrap()).unwrap();
    assert_eq!(v["error"]["code"], "unavailable");
    drop(a);
    // Once a connection closes another is served (its thread ends first).
    let deadline = Instant::now() + LONG;
    loop {
        let mut d2 = Client::connect(&sock(&d)).unwrap();
        if d2.call("ping", json!({}), Duration::from_secs(5)).is_ok() {
            break;
        }
        assert!(Instant::now() < deadline, "a freed slot was never reused");
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn stopping_answers_pending_calls() {
    let d = private_dir();
    let mut s = Server::start(&sock(&d), Config::default()).unwrap();
    let path = sock(&d);
    let caller = thread::spawn(move || {
        let mut c = Client::connect(&path).unwrap();
        c.call("app.quit", json!({}), LONG)
    });
    let deadline = Instant::now() + LONG;
    let call = loop {
        if let Some(c) = s.next_call() {
            break c;
        }
        assert!(Instant::now() < deadline, "the call never arrived");
        thread::sleep(Duration::from_millis(1));
    };
    assert_eq!(call.command, Command::AppQuit { discard: false });
    s.stop();
    match caller.join().unwrap() {
        Err(CallError::Reply(e)) => assert_eq!(e.code, ErrorCode::ShuttingDown),
        other => panic!("{other:?}"),
    }
    assert!(!s.reply(call.token, Ok(json!({}))), "too late");
}

#[test]
fn parallel_clients_get_their_own_replies() {
    let d = private_dir();
    let server = Arc::new(std::sync::Mutex::new(
        Server::start(&sock(&d), Config::default()).unwrap(),
    ));
    let stop = Arc::new(AtomicBool::new(false));
    let app = fake_app(Arc::clone(&server), Arc::clone(&stop), |c| match c {
        Command::Wait { timeout_ms, .. } => Some(json!({"elapsed_ms": timeout_ms})),
        _ => None,
    });
    let handles: Vec<_> = (1..=3u64)
        .map(|k| {
            let path = sock(&d);
            thread::spawn(move || {
                let mut c = Client::connect(&path).unwrap();
                for _ in 0..20 {
                    let v = c
                        .call(
                            "wait",
                            json!({"condition": "playing", "timeout_ms": k}),
                            LONG,
                        )
                        .unwrap();
                    assert_eq!(v["elapsed_ms"], k);
                }
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    stop.store(true, Ordering::SeqCst);
    app.join().unwrap();
}

#[test]
fn stop_returns_even_when_the_socket_directory_is_gone() {
    let d = private_dir();
    let path = sock(&d);
    let mut s = Server::start(&path, Config::default()).unwrap();
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        s.stop();
        let _ = tx.send(());
    });
    assert!(
        rx.recv_timeout(Duration::from_secs(2)).is_ok(),
        "stop() hung after its directory was removed"
    );
}

#[test]
fn the_co_producer_socket_gates_and_the_developer_socket_refuses_co_producer_calls() {
    use core_control::server::Role;
    let d = private_dir();
    let config = Config {
        role: Role::CoProducer,
        ..Config::default()
    };
    let server = Arc::new(std::sync::Mutex::new(
        Server::start(&sock(&d), config).unwrap(),
    ));
    let mut c = Client::connect(&sock(&d)).unwrap();
    match c.call("ui.click", json!({"point": {"x": 1, "y": 2}}), LONG) {
        Err(CallError::Reply(e)) => assert_eq!(e.code, ErrorCode::NotAllowed, "{e}"),
        other => panic!("{other:?}"),
    }
    match c.call("command.run", json!({"id": "media.compact"}), LONG) {
        Err(CallError::Reply(e)) => assert_eq!(e.code, ErrorCode::NotAllowed, "{e}"),
        other => panic!("{other:?}"),
    }
    assert!(
        server.lock().unwrap().next_call().is_none(),
        "a refused call never reaches the app"
    );
    let list = c.call("commands.list", json!({}), LONG).unwrap();
    let commands = list["commands"].as_array().unwrap();
    assert!(commands.iter().all(|c| c["id"] != "ui.theme"), "{list}");
    assert!(commands.iter().all(|c| c["class"] != "refused"), "{list}");
    assert!(commands.iter().any(|c| c["id"] == "track.new_audio"));
    assert!(list.get("loopers").is_none(), "{list}");
    // The front song has a looper: its commands show, and where it is.
    let looper = json!({"slot": 7, "strip": "Guitar"});
    server.lock().unwrap().set_loopers(vec![looper.clone()]);
    let list = c.call("commands.list", json!({}), LONG).unwrap();
    let commands = list["commands"].as_array().unwrap();
    assert!(commands.iter().any(|c| c["id"] == "looper.loop_1"));
    assert_eq!(list["loopers"], json!([looper]));
    // The pattern commands show from the start where the app offers
    // patterns, else once a song has one.
    let listed = commands.iter().any(|c| c["id"] == "pattern.get");
    assert_eq!(listed, core_control::pattern::OFFERED);
    server.lock().unwrap().set_has_pattern(true);
    let list = c.call("commands.list", json!({}), LONG).unwrap();
    let commands = list["commands"].as_array().unwrap();
    assert!(commands.iter().any(|c| c["id"] == "pattern.get"));
    // One screenshot a second.
    let stop = Arc::new(AtomicBool::new(false));
    let app = fake_app(Arc::clone(&server), Arc::clone(&stop), |c| match c {
        Command::UiScreenshot { path: None, .. } => Some(json!({"path": "/x.png"})),
        Command::CoProducerBegin { name, .. } => Some(json!({"begun": name})),
        Command::CoProducerPreview { .. } => Some(json!({})),
        other => panic!("the app got {other:?}"),
    });
    assert_eq!(
        c.call("ui.screenshot", json!({}), LONG).unwrap(),
        json!({"path": "/x.png"})
    );
    match c.call("ui.screenshot", json!({}), LONG) {
        Err(CallError::Reply(e)) => {
            assert_eq!(e.code, ErrorCode::Busy, "{e}");
            assert!(e.message.contains("one screenshot a second"), "{e}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        c.call("co_producer.begin", json!({"name": "x"}), LONG)
            .unwrap(),
        json!({"begun": "x"})
    );
    // Hiding and locking tracks reach the app once it offers them.
    let lock = json!({"id": "track.set_flags", "params": {"seq": 1, "lane": 2, "locked": true}});
    let r = c.call("co_producer.preview", json!({"commands": [lock]}), LONG);
    let refused = matches!(&r, Err(CallError::Reply(e)) if e.code == ErrorCode::InvalidParams);
    assert_eq!(refused, !core_control::track_flags::OFFERED, "{r:?}");
    stop.store(true, Ordering::SeqCst);
    app.join().unwrap();

    // The developer socket answers no co_producer call, and the app never
    // sees one.
    let d2 = private_dir();
    let dev = Server::start(&sock(&d2), Config::default()).unwrap();
    let mut c = Client::connect(&sock(&d2)).unwrap();
    for (cmd, params) in [
        ("co_producer.begin", json!({"name": "x"})),
        ("co_producer.end", json!({})),
        ("co_producer.status", json!({})),
        (
            "co_producer.preview",
            json!({"commands": [{"id": "edit.undo"}]}),
        ),
        (
            "co_producer.apply",
            json!({"token": "0123456789abcdef0123456789abcdef", "commands": [{"id": "edit.undo"}]}),
        ),
    ] {
        match c.call(cmd, params, LONG) {
            Err(CallError::Reply(e)) => {
                assert_eq!(e.code, ErrorCode::NotAllowed, "{cmd}: {e}");
                assert!(e.message.contains("only on the Co-Producer socket"), "{e}");
            }
            other => panic!("{cmd}: {other:?}"),
        }
    }
    assert!(dev.next_call().is_none());
    // The developer list keeps every command, with its class.
    let list = c.call("commands.list", json!({}), LONG).unwrap();
    assert!(
        list["commands"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["id"] == "ui.theme" && c["class"] == "refused")
    );
}

/// A last line with no newline at the end of input is never run: the
/// client may have been cut off partway through it (release gate Task 5).
#[test]
fn unterminated_last_line_is_not_run() {
    use std::io::{Read, Write};
    let d = private_dir();
    let server = Server::start(&sock(&d), Config::default()).unwrap();
    let mut raw = Stream::connect(sock(&d)).unwrap();
    raw.write_all(br#"{"id":1,"cmd":"state.get","params":{"target":"transport"}}"#)
        .unwrap();
    raw.shutdown(std::net::Shutdown::Write).unwrap();
    raw.set_read_timeout(Some(LONG)).unwrap();
    let mut text = String::new();
    raw.read_to_string(&mut text).unwrap();
    assert!(text.contains("parse_error"), "{text}");
    assert!(text.contains("newline"), "{text}");
    thread::sleep(Duration::from_millis(100));
    assert!(
        server.next_call().is_none(),
        "the cut-off line reached the app"
    );
    // A whole line just before the end still runs.
    let mut raw = Stream::connect(sock(&d)).unwrap();
    raw.write_all(b"{\"id\":2,\"cmd\":\"state.get\",\"params\":{\"target\":\"transport\"}}\n")
        .unwrap();
    raw.shutdown(std::net::Shutdown::Write).unwrap();
    let deadline = Instant::now() + LONG;
    while server.next_call().is_none() {
        assert!(Instant::now() < deadline, "the whole line never arrived");
        thread::sleep(Duration::from_millis(1));
    }
}

/// A reply over the server's request cap is read whole: replies such as
/// `state.get document` for a big song are larger than any request
/// (release gate Task 5, the coordinator's ruling).
#[test]
fn client_accepts_a_reply_over_the_request_cap() {
    let d = private_dir();
    let server = Arc::new(std::sync::Mutex::new(
        Server::start(&sock(&d), Config::default()).unwrap(),
    ));
    let stop = Arc::new(AtomicBool::new(false));
    let big = "x".repeat(2 * MAX_LINE);
    let app = {
        let big = big.clone();
        fake_app(Arc::clone(&server), Arc::clone(&stop), move |_| {
            Some(json!({ "text": big }))
        })
    };
    let mut c = Client::connect(&sock(&d)).unwrap();
    let v = c
        .call("state.get", json!({"target": "document"}), LONG)
        .unwrap();
    assert_eq!(v["text"].as_str().map(str::len), Some(big.len()));
    stop.store(true, Ordering::SeqCst);
    app.join().unwrap();
}

/// A screenshot the app could not take gives its slot back: the next one
/// may go at once (release gate Task 5).
#[test]
fn failed_screenshot_keeps_the_slot() {
    use core_control::ControlError;
    use core_control::server::Role;
    let d = private_dir();
    let config = Config {
        role: Role::CoProducer,
        ..Config::default()
    };
    let server = Arc::new(std::sync::Mutex::new(
        Server::start(&sock(&d), config).unwrap(),
    ));
    let stop = Arc::new(AtomicBool::new(false));
    let app = {
        let (server, stop) = (Arc::clone(&server), Arc::clone(&stop));
        let failed = Arc::new(AtomicBool::new(false));
        thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                let call = server.lock().unwrap().next_call();
                let Some(c) = call else {
                    thread::sleep(Duration::from_millis(1));
                    continue;
                };
                // The first screenshot fails, the rest work.
                let outcome = if failed.swap(true, Ordering::SeqCst) {
                    Ok(json!({"path": "/x.png"}))
                } else {
                    Err(ControlError::new(ErrorCode::Failed, "no window to take"))
                };
                server.lock().unwrap().reply(c.token, outcome);
            }
        })
    };
    let mut c = Client::connect(&sock(&d)).unwrap();
    match c.call("ui.screenshot", json!({}), LONG) {
        Err(CallError::Reply(e)) => assert_eq!(e.code, ErrorCode::Failed, "{e}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        c.call("ui.screenshot", json!({}), LONG).unwrap(),
        json!({"path": "/x.png"}),
        "the failed screenshot used up the slot"
    );
    // A screenshot that worked keeps it.
    match c.call("ui.screenshot", json!({}), LONG) {
        Err(CallError::Reply(e)) => assert_eq!(e.code, ErrorCode::Busy, "{e}"),
        other => panic!("{other:?}"),
    }
    stop.store(true, Ordering::SeqCst);
    app.join().unwrap();
}

/// Only the user who started the server can reach it (spec §8; Windows
/// step 1): its directory passes `core_fsafe::verify_private_dir`, and on
/// Windows the socket file's access list has one entry, this user's
/// (connecting needs write access to that file). No second account is
/// needed to check it.
#[test]
fn the_control_folder_admits_only_this_user() {
    let d = private_dir();
    let path = sock(&d);
    let s = Server::start(&path, Config::default()).unwrap();
    core_fsafe::verify_private_dir(s.dir()).unwrap();
    assert!(core_fsafe::is_af_unix_socket(&path).unwrap(), "a socket");
    #[cfg(windows)]
    {
        let me = core_fsafe::current_user().unwrap().0;
        assert_eq!(acl::entries(&path), vec![me]);
    }
    let mut c = Client::connect(&path).unwrap();
    let pong = c.call("ping", json!({}), LONG).unwrap();
    assert_eq!(pong, json!({"pong": true}));
}

/// On Unix the Co-Producer socket is `co-producer.sock` in the support
/// folder, as always.
#[cfg(unix)]
#[test]
fn the_co_producer_socket_lives_in_the_support_folder() {
    let support = Path::new("/somewhere/VizDAW");
    assert_eq!(
        core_control::co_producer_socket_path(support).unwrap(),
        support.join("co-producer.sock")
    );
}

/// On Windows the Co-Producer socket is in a private folder under
/// `%LOCALAPPDATA%`, whatever the (perhaps roaming) support folder is.
/// `VIZDAW_LOCAL_APP_DATA` points it at a temporary folder, so the
/// user's profile is not touched.
#[cfg(windows)]
#[test]
fn the_co_producer_socket_lives_in_a_private_local_folder() {
    let local = private_dir();
    // SAFETY: no other test in this file reads or writes the environment
    // (std serialises its own environment access on Windows).
    unsafe { std::env::set_var(core_fsafe::LOCAL_APP_DATA_VAR, local.path()) };
    let support = private_dir();
    let path = core_control::co_producer_socket_path(support.path()).unwrap();
    assert!(
        path.ends_with(Path::new("VizDAW").join("control").join("co-producer.sock")),
        "{}",
        path.display()
    );
    assert!(path.starts_with(local.path()), "{}", path.display());
    assert_eq!(core_fsafe::local_app_data().unwrap(), local.path());
    core_fsafe::verify_private_dir(path.parent().unwrap()).unwrap();
}

/// Reads a file's access list (Windows).
#[cfg(windows)]
mod acl {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use std::path::Path;
    use std::ptr;

    use windows_sys::Win32::Foundation::{ERROR_SUCCESS, LocalFree};
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, GetSecurityInfo, SE_FILE_OBJECT,
    };
    use windows_sys::Win32::Security::{
        ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, ACL_SIZE_INFORMATION, AclSizeInformation,
        DACL_SECURITY_INFORMATION, GetAce, GetAclInformation, PSECURITY_DESCRIPTOR,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, READ_CONTROL,
    };

    /// The SID string of each entry of `path`'s access list, in order,
    /// read from `path` itself (an AF_UNIX socket file is a reparse point
    /// and is not followed). Each must be a plain allow entry.
    pub fn entries(path: &Path) -> Vec<String> {
        let f = std::fs::OpenOptions::new()
            .access_mode(READ_CONTROL)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .unwrap();
        let mut dacl: *mut ACL = ptr::null_mut();
        let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
        let mut info = ACL_SIZE_INFORMATION::default();
        let mut out = Vec::new();
        // SAFETY: the handle is open with `READ_CONTROL`; `dacl` points
        // into `sd`, freed at the end; each SID string is freed after it
        // is copied.
        unsafe {
            assert_eq!(
                GetSecurityInfo(
                    f.as_raw_handle(),
                    SE_FILE_OBJECT,
                    DACL_SECURITY_INFORMATION,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    &mut dacl,
                    ptr::null_mut(),
                    &mut sd,
                ),
                ERROR_SUCCESS
            );
            assert!(!dacl.is_null(), "a missing list lets everyone in");
            assert_ne!(
                GetAclInformation(
                    dacl,
                    (&mut info as *mut ACL_SIZE_INFORMATION).cast(),
                    size_of::<ACL_SIZE_INFORMATION>() as u32,
                    AclSizeInformation,
                ),
                0
            );
            for i in 0..info.AceCount {
                let mut ace = ptr::null_mut();
                assert_ne!(GetAce(dacl, i, &mut ace), 0);
                assert_eq!((*ace.cast::<ACE_HEADER>()).AceType, 0, "an allow entry");
                let sid = ptr::addr_of_mut!((*ace.cast::<ACCESS_ALLOWED_ACE>()).SidStart);
                let mut s = ptr::null_mut();
                assert_ne!(ConvertSidToStringSidW(sid.cast(), &mut s), 0);
                let len = (0..).take_while(|&i| *s.add(i) != 0).count();
                out.push(String::from_utf16_lossy(std::slice::from_raw_parts(s, len)));
                LocalFree(s.cast());
            }
            LocalFree(sd);
        }
        out
    }
}

/// After `stop`, a client that kept its connection reads its end (EOF or
/// an error), never a "quitting" answer to a new request: so it can tell
/// to connect again.
#[test]
fn a_kept_connection_ends_when_the_server_stops() {
    use std::io::{BufRead, BufReader, Write};
    let d = private_dir();
    let mut s = Server::start(&sock(&d), Config::default()).unwrap();
    let mut c = Stream::connect(sock(&d)).unwrap();
    // Set while the connection is open (macOS refuses it on an ended one).
    c.set_read_timeout(Some(LONG)).unwrap();
    // Connected and served once.
    let path = sock(&d);
    let first = thread::spawn(move || {
        Client::connect(&path)
            .unwrap()
            .call("app.quit", json!({}), LONG)
    });
    let deadline = Instant::now() + LONG;
    while s.next_call().is_none() {
        assert!(Instant::now() < deadline, "the call never arrived");
        thread::sleep(Duration::from_millis(1));
    }
    s.stop();
    let _ = first.join();
    let _ = c.write_all(b"{\"id\":1,\"cmd\":\"state.get\",\"params\":{\"target\":\"app\"}}\n");
    let mut line = String::new();
    match BufReader::new(c).read_line(&mut line) {
        Ok(0) | Err(_) => {}
        Ok(_) => panic!("answered after stop: {line}"),
    }
}
