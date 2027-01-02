//! `vizdaw-mcp` end to end: the built binary over pipes, a fake app on a
//! temp Co-Producer socket (plan 8a Task 5, Rulings 1, 2, 10 and 12).
//! Every child gets `VIZDAW_SUPPORT_DIR`; this process never sets it.

#[path = "support/fake_app.rs"]
mod fake_app;

use core_control::registry::ArgValue;
use core_control::request::StateTarget;
use core_control::{Command, ControlError, ErrorCode};
use fake_app::{Answer, DroppingApp, FakeApp, PNG, preview_token, support_dir, two_items};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command as Process, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::Duration;

const LONG: Duration = Duration::from_secs(20);

/// The server under test, spoken to over its stdin and stdout.
struct Mcp {
    child: Child,
    stdin: Option<ChildStdin>,
    out: Receiver<String>,
    next: i64,
}

impl Mcp {
    fn spawn(support: &Path) -> Mcp {
        let mut cmd = Process::new(env!("CARGO_BIN_EXE_vizdaw-mcp"));
        // Windows: the socket's folder is under the local application-data
        // folder, here the test's own (`fake_app::socket`).
        #[cfg(windows)]
        cmd.env("VIZDAW_LOCAL_APP_DATA", support);
        // Windows: never the user's roaming folder either (unused while
        // `VIZDAW_SUPPORT_DIR` is set, which it always is here).
        #[cfg(windows)]
        cmd.env("VIZDAW_ROAMING_APP_DATA", support);
        let mut child = cmd
            .env("VIZDAW_SUPPORT_DIR", support)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, out) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { return };
                if tx.send(line).is_err() {
                    return;
                }
            }
        });
        Mcp {
            stdin: child.stdin.take(),
            child,
            out,
            next: 1,
        }
    }

    fn send_raw(&mut self, line: &str) {
        let w = self.stdin.as_mut().unwrap();
        w.write_all(line.as_bytes()).unwrap();
        w.write_all(b"\n").unwrap();
        w.flush().unwrap();
    }

    fn send(&mut self, v: &Value) {
        self.send_raw(&v.to_string());
    }

    fn recv(&self) -> Value {
        let line = self.out.recv_timeout(LONG).expect("vizdaw-mcp answered");
        assert!(!line.contains('\n'));
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line}"))
    }

    fn silent_for(&self, d: Duration) {
        match self.out.recv_timeout(d) {
            Err(RecvTimeoutError::Timeout) => {}
            other => panic!("expected no output, got {other:?}"),
        }
    }

    /// Sends a request and returns its whole reply.
    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next;
        self.next += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        let reply = self.recv();
        assert_eq!(reply["jsonrpc"], "2.0", "{reply}");
        assert_eq!(reply["id"], id, "{reply}");
        reply
    }

    fn result(&mut self, method: &str, params: Value) -> Value {
        let r = self.request(method, params);
        assert!(r.get("error").is_none(), "{r}");
        r["result"].clone()
    }

    fn error_code(&mut self, method: &str, params: Value) -> i64 {
        let r = self.request(method, params);
        r["error"]["code"].as_i64().unwrap_or_else(|| panic!("{r}"))
    }

    fn call(&mut self, name: &str, arguments: Value) -> Value {
        self.result("tools/call", json!({"name": name, "arguments": arguments}))
    }

    fn ping_answers(&mut self) {
        assert_eq!(self.result("ping", json!({})), json!({}));
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        drop(self.stdin.take());
        let _ = self.child.wait();
    }
}

fn text(result: &Value) -> String {
    result["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("{result}"))
        .to_string()
}

fn is_error(result: &Value) -> bool {
    result["isError"]
        .as_bool()
        .unwrap_or_else(|| panic!("{result}"))
}

fn run_of(id: &str, args: Vec<(&str, ArgValue)>) -> Command {
    Command::CommandRun {
        id: id.into(),
        args: args.into_iter().map(|(n, v)| (n.into(), v)).collect(),
        window: None,
    }
}

const INSTRUCTIONS: &str = "VizDAW's Co-Producer. Adds are free; anything that changes or deletes the composer's own work goes through the change tool and their yes. Read the song's notes first (read_notes; regions with read_regions) and follow what the composer wrote there. Start every request with begin_request and finish it with end_request. For creative help (a starter project, mixing, automation), read the matching recipe with the recipes tool first. Co-Producer can write, move and delete notes and controllers through the change tool: read them first with read_midi_notes, and expect the composer's yes before anything on their tracks changes or anything is deleted. The region.* commands work on MIDI and audio regions alike. Only call time_report when the composer asks where their time goes or what you could help with; never raise it yourself. The punch range, overdub and locators are in the editor state resource (vizdaw://state/editor), under transport. When the composer asks how to do something in VizDAW, search the manual with search_manual and answer from it; offer help_show to point at the command.";

#[test]
fn initialize_era_handshake() {
    let d = support_dir();
    let mut m = Mcp::spawn(d.path());
    let r = m.result(
        "initialize",
        json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}),
    );
    assert_eq!(r["protocolVersion"], "2025-06-18");
    assert!(r["capabilities"]["tools"].is_object(), "{r}");
    assert!(r["capabilities"]["resources"].is_object(), "{r}");
    assert_eq!(r["serverInfo"]["name"], "vizdaw-mcp");
    assert_eq!(r["instructions"], INSTRUCTIONS);
    let r = m.result("initialize", json!({"protocolVersion": "1999-01-01"}));
    assert_eq!(r["protocolVersion"], "2025-11-25");
    m.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    m.silent_for(Duration::from_millis(300));
    m.ping_answers();
}

#[test]
fn modern_era_discover_and_versions() {
    let d = support_dir();
    let mut m = Mcp::spawn(d.path());
    let meta = |v: &str| {
        json!({"_meta": {"io.modelcontextprotocol/protocolVersion": v,
            "io.modelcontextprotocol/clientCapabilities": {}}})
    };
    let r = m.result("server/discover", meta("2026-07-28"));
    assert_eq!(
        r["supportedVersions"],
        json!(["2026-07-28", "2025-11-25", "2025-06-18", "2025-03-26"])
    );
    assert!(r["capabilities"]["tools"].is_object(), "{r}");
    let r = m.result("tools/list", meta("2026-07-28"));
    assert_eq!(r["resultType"], "complete");
    assert_eq!(r["ttlMs"], 0);
    assert_eq!(r["cacheScope"], "private");
    assert!(r["tools"].as_array().unwrap().len() > 10);
    let r = m.request("tools/list", meta("2030-01-01"));
    assert_eq!(r["error"]["code"], -32022, "{r}");
    assert_eq!(r["error"]["data"]["requested"], "2030-01-01");
    assert_eq!(
        r["error"]["data"]["supported"],
        json!(["2026-07-28", "2025-11-25", "2025-06-18", "2025-03-26"])
    );
    m.ping_answers();
}

#[test]
fn tools_come_from_the_allow_list() {
    let d = support_dir();
    let mut m = Mcp::spawn(d.path());
    let r = m.result("tools/list", json!({}));
    let tools = r["tools"].as_array().unwrap();
    let find = |n: &str| tools.iter().find(|t| t["name"] == n).cloned();
    for n in [
        "track_new_audio",
        "transport_play_stop",
        "file_export_midi",
        "begin_request",
        "end_request",
        "change",
        "apply_change",
        "screenshot",
    ] {
        assert!(find(n).is_some(), "{n} is a tool");
    }
    assert_eq!(
        find("track_new_audio").unwrap()["annotations"]["destructiveHint"],
        false
    );
    assert_eq!(
        find("transport_play_stop").unwrap()["annotations"]["readOnlyHint"],
        true
    );
    for n in [
        "ui_click",
        "media_compact",
        "transport_record",
        "track_delete",
        "settings_co_producer",
    ] {
        assert!(find(n).is_none(), "{n} is not a tool");
    }
    let mut names = std::collections::HashSet::new();
    for t in tools {
        let name = t["name"].as_str().unwrap();
        assert!(
            !name.is_empty()
                && name.len() <= 64
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b)),
            "{name}"
        );
        assert!(names.insert(name.to_string()), "{name} is listed once");
        let s = &t["inputSchema"];
        assert_eq!(s["type"], "object", "{name}");
        assert_eq!(s["additionalProperties"], false, "{name}");
        assert!(s["properties"].get("replace").is_none(), "{name}");
        assert!(t["description"].as_str().is_some_and(|d| !d.is_empty()));
    }
    assert_eq!(
        find("file_export_midi").unwrap()["inputSchema"]["properties"]["path"]["maxLength"],
        1024
    );
}

#[test]
fn tools_reach_the_app() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let r = m.call("track_new_audio", json!({"seq": 1}));
    assert!(!is_error(&r), "{r}");
    assert_eq!(
        serde_json::from_str::<Value>(&text(&r)).unwrap(),
        json!({"status": "ran track.new_audio"})
    );
    assert_eq!(
        app.runs(),
        vec![run_of("track.new_audio", vec![("seq", ArgValue::Int(1))])]
    );
    app.script(Answer::Err(ControlError::new(
        ErrorCode::NoDocument,
        "no document is open",
    )));
    let r = m.call("track_new_audio", json!({}));
    assert!(is_error(&r), "{r}");
    assert!(text(&r).contains("no_document"), "{r}");
    assert!(text(&r).contains("no document is open"), "{r}");
    // A step of the open request says so.
    app.script(Answer::Ok(
        json!({"status": "ran", "undo": "Co-Producer: Set Up a Drum Bus"}),
    ));
    let r = m.call("track_new_midi", json!({}));
    assert!(
        text(&r).ends_with("\nUndo step: Co-Producer: Set Up a Drum Bus"),
        "{r}"
    );
    let r = m.call("begin_request", json!({"name": "x"}));
    assert!(!is_error(&r), "{r}");
    assert!(
        app.seen()
            .iter()
            .any(|c| matches!(c, Command::CoProducerBegin { name, .. } if name == "x")),
        "{:?}",
        app.seen()
    );
    let r = m.call("end_request", json!({}));
    assert!(!is_error(&r), "{r}");
    assert!(matches!(
        app.seen().last(),
        Some(Command::CoProducerEnd { .. })
    ));
}

#[test]
fn search_manual_calls_the_app() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    app.script(Answer::Ok(json!({"results": [{
        "page": "mixer", "title": "The Mixer", "section": "Where the mixer is",
        "anchor": "where", "excerpt": "Press it.", "upcoming": false, "command": null}]})));
    let r = m.call("search_manual", json!({"query": "split"}));
    assert!(!is_error(&r), "{r}");
    assert_eq!(text(&r), "The Mixer \u{203a} Where the mixer is: Press it.");
    assert!(
        app.seen().iter().any(|c| matches!(c,
            Command::ManualSearch { query, limit } if query == "split" && *limit == 10)),
        "{:?}",
        app.seen()
    );
    let r = m.call("search_manual", json!({"query": ""}));
    assert!(is_error(&r), "{r}");
    let r = m.call("search_manual", json!({"query": "x", "limit": 51}));
    assert!(is_error(&r), "{r}");
}

#[test]
fn resources_read_state() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let r = m.result("resources/list", json!({}));
    let uris: Vec<&str> = r["resources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["uri"].as_str().unwrap())
        .collect();
    for u in [
        "vizdaw://state/document",
        "vizdaw://state/mixer",
        "vizdaw://commands",
    ] {
        assert!(uris.contains(&u), "{u} in {uris:?}");
    }
    assert!(!uris.contains(&"vizdaw://state/input"));
    let r = m.result("resources/read", json!({"uri": "vizdaw://state/mixer"}));
    let c = &r["contents"][0];
    assert_eq!(c["uri"], "vizdaw://state/mixer");
    assert_eq!(c["mimeType"], "application/json");
    assert_eq!(
        serde_json::from_str::<Value>(c["text"].as_str().unwrap()).unwrap(),
        json!({"target": "Mixer"})
    );
    assert!(matches!(
        app.seen().last(),
        Some(Command::StateGet {
            target: core_control::request::StateTarget::Mixer,
            ..
        })
    ));
    let r = m.result("resources/read", json!({"uri": "vizdaw://commands"}));
    let list: Value = serde_json::from_str(r["contents"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(list, core_control::co_producer::list_json());
    // With the front song's loopers, as the app told them last.
    let loopers = vec![json!({"slot": 7, "strip": "Master", "loops": []})];
    app.set_loopers(loopers.clone());
    let r = m.result("resources/read", json!({"uri": "vizdaw://commands"}));
    let list: Value = serde_json::from_str(r["contents"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(list["loopers"], json!(loopers));
    for uri in [
        "vizdaw://state/input",
        "vizdaw://nothing",
        "file:///etc/passwd",
    ] {
        assert_eq!(
            m.error_code("resources/read", json!({"uri": uri})),
            -32602,
            "{uri}"
        );
    }
    assert_eq!(m.error_code("resources/read", json!({})), -32602);
}

#[test]
fn screenshot_returns_an_image() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let r = m.call("screenshot", json!({}));
    assert!(!is_error(&r), "{r}");
    assert_eq!(
        r["content"][0],
        json!({"type": "image", "mimeType": "image/png", "data": vizdaw_mcp::base64::encode(PNG)})
    );
    let shots = fake_app::screenshot_dir(d.path());
    assert!(
        !shots.join("screenshot-1.png").exists(),
        "the screenshot file is deleted"
    );
    // A path outside the support folder is refused and left alone.
    // It has a screenshot's name, so only its folder is wrong.
    let elsewhere = tempfile::tempdir().unwrap();
    let other = elsewhere.path().join("screenshot-5.png");
    std::fs::write(&other, b"keep").unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    app.script(Answer::ScreenshotAt(other.to_path_buf()));
    let r = m.call("screenshot", json!({}));
    assert!(is_error(&r), "{r}");
    assert_eq!(std::fs::read(&other).unwrap(), b"keep");
    // So is a link with a screenshot's name in the folder.
    let link = shots.join("screenshot-77.png");
    if !fake_app::test_symlink(&other, &link) {
        eprintln!("{}", fake_app::NO_SYMLINK);
        return;
    }
    std::thread::sleep(Duration::from_millis(1100));
    app.script(Answer::ScreenshotAt(link.clone()));
    let r = m.call("screenshot", json!({}));
    assert!(is_error(&r), "{r}");
    assert!(std::fs::symlink_metadata(&link).is_ok(), "the link is left");
    assert_eq!(std::fs::read(&other).unwrap(), b"keep");
}

#[test]
fn hostile_messages_never_end_the_server() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let raw = |m: &mut Mcp, line: &str| -> Value {
        m.send_raw(line);
        m.recv()
    };
    let r = raw(&mut m, "this is not json");
    assert_eq!(r["error"]["code"], -32700, "{r}");
    assert_eq!(r["id"], Value::Null);
    m.ping_answers();
    let r = raw(&mut m, &"x".repeat(2 << 20));
    assert_eq!(r["error"]["code"], -32700, "{r}");
    m.ping_answers();
    let r = raw(&mut m, r#"[{"jsonrpc":"2.0","id":1,"method":"ping"}]"#);
    assert_eq!(r["error"]["code"], -32600, "{r}");
    m.ping_answers();
    let r = raw(&mut m, r#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#);
    assert_eq!(r["error"]["code"], -32600, "{r}");
    m.ping_answers();
    let r = raw(&mut m, r#"{"jsonrpc":"2.0","id":"s-1","method":"nope"}"#);
    assert_eq!(r["error"]["code"], -32601, "{r}");
    assert_eq!(r["id"], "s-1", "a string id is kept as given");
    m.ping_answers();
    assert_eq!(m.error_code("tools/call", json!({})), -32602);
    m.ping_answers();
    assert_eq!(
        m.error_code("tools/call", json!({"name": "ui_click"})),
        -32602
    );
    m.ping_answers();
    let r = m.result(
        "tools/call",
        json!({"name": "track_new_audio", "arguments": "seq=1"}),
    );
    assert!(is_error(&r), "{r}");
    m.ping_answers();
    let r = m.call("track_new_audio", json!({"seq": "1"}));
    assert!(is_error(&r), "{r}");
    assert!(text(&r).contains("seq"), "{r}");
    m.ping_answers();
    // A NUL reaches the app's own refusal.
    let r = m.call("file_export_midi", json!({"path": "/tmp/a\u{0}b.mid"}));
    assert!(is_error(&r), "{r}");
    assert!(text(&r).contains("invalid_params"), "{r}");
    m.ping_answers();
    let long = "x".repeat(70_000);
    let r = m.call("begin_request", json!({ "name": long }));
    assert!(is_error(&r), "{r}");
    let r = m.call("track_new_audio", json!({ long.as_str(): 1 }));
    assert!(is_error(&r), "{r}");
    m.ping_answers();
    let deep = format!(
        r#"{{"jsonrpc":"2.0","id":9,"method":"ping","params":{}{}}}"#,
        "[".repeat(10_000),
        "]".repeat(10_000)
    );
    let r = raw(&mut m, &deep);
    assert_eq!(r["error"]["code"], -32700, "{r}");
    m.ping_answers();
    assert!(
        app.runs().is_empty(),
        "no hostile call ran: {:?}",
        app.runs()
    );
    // EOF ends it cleanly.
    drop(m.stdin.take());
    assert!(m.child.wait().unwrap().success());
}

#[test]
fn says_why_it_cannot_reach_vizdaw() {
    let d = support_dir();
    std::fs::write(d.path().join("co-producer.off"), b"").unwrap();
    let mut m = Mcp::spawn(d.path());
    let r = m.call("track_new_audio", json!({}));
    assert!(is_error(&r), "{r}");
    assert_eq!(text(&r), "Co-Producer is turned off in VizDAW's Settings.");
    std::fs::remove_file(d.path().join("co-producer.off")).unwrap();
    let r = m.call("track_new_audio", json!({}));
    assert!(is_error(&r), "{r}");
    assert_eq!(
        text(&r),
        "VizDAW is not running, or Co-Producer is off in its Settings."
    );
    // tools/list needs no app.
    assert!(m.result("tools/list", json!({}))["tools"].is_array());
}

#[test]
fn reconnects_after_the_app_drops_it() {
    let d = support_dir();
    let mut app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    assert!(!is_error(&m.call("track_new_audio", json!({"seq": 1}))));
    app.stop();
    drop(app);
    let app = FakeApp::start(d.path());
    let r = m.call("track_new_audio", json!({"seq": 2}));
    assert!(!is_error(&r), "{r}");
    assert_eq!(
        app.runs(),
        vec![run_of("track.new_audio", vec![("seq", ArgValue::Int(2))])],
        "the new app saw the call once"
    );
}

#[test]
fn a_call_that_was_sent_is_never_sent_twice() {
    let d = support_dir();
    let mut dropping = DroppingApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let r = m.call("track_new_audio", json!({"seq": 7}));
    assert!(is_error(&r), "{r}");
    assert_eq!(dropping.lines().len(), 1, "{:?}", dropping.lines());
    assert!(dropping.lines()[0].contains("track.new_audio"));
    dropping.stop();
    let app = FakeApp::start(d.path());
    let r = m.call("transport_stop", json!({}));
    assert!(!is_error(&r), "{r}");
    assert_eq!(app.runs(), vec![run_of("transport.stop", vec![])]);
}

/// The child's resident memory in KiB.
fn rss_kib(pid: u32) -> u64 {
    let out = Process::new("ps")
        .args(["-o", "rss=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().parse().unwrap()
}

#[test]
#[cfg_attr(
    windows,
    ignore = "reads the child's memory with ps -o rss; reading it on Windows is not covered yet"
)]
fn a_flood_while_a_call_waits_stays_bounded() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    app.script(Answer::After(
        Duration::from_secs(4),
        json!({"status": "slow"}),
    ));
    m.send(
        &json!({"jsonrpc": "2.0", "id": "slow", "method": "tools/call",
        "params": {"name": "track_new_audio", "arguments": {}}}),
    );
    // 150 lines of 900 KB (135 MB) written while the call waits.
    let mut stdin = m.stdin.take().unwrap();
    let flood = std::thread::spawn(move || {
        let pad = "x".repeat(900_000);
        for i in 0..150 {
            let line = json!({"jsonrpc": "2.0", "id": i, "method": "ping", "params": {"pad": pad}});
            stdin.write_all(format!("{line}\n").as_bytes()).unwrap();
        }
        stdin
    });
    std::thread::sleep(Duration::from_millis(2500));
    let kib = rss_kib(m.child.id());
    assert!(
        kib < 64 * 1024,
        "vizdaw-mcp holds {kib} KiB while a call waits"
    );
    m.stdin = Some(flood.join().unwrap());
    let first = m.recv();
    assert_eq!(first["id"], "slow", "{first}");
    for i in 0..150 {
        let r = m.recv();
        assert_eq!(r["id"], i, "{r}");
        assert_eq!(r["result"], json!({}), "{r}");
    }
    m.ping_answers();
}

#[test]
#[cfg_attr(
    windows,
    ignore = "Windows has no HOME; see it_will_not_start_without_an_absolute_roaming_folder"
)]
fn it_will_not_start_without_an_absolute_home() {
    for home in [None, Some("relative/home")] {
        let mut p = Process::new(env!("CARGO_BIN_EXE_vizdaw-mcp"));
        p.env_remove("VIZDAW_SUPPORT_DIR").env_remove("HOME");
        if let Some(h) = home {
            p.env("HOME", h);
        }
        let out = p
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .unwrap();
        assert!(!out.status.success(), "{home:?}");
        assert!(out.stdout.is_empty());
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("HOME is not set to an absolute path"), "{err}");
    }
}

/// Windows: the default folder is `%APPDATA%\VizDAW`; a relative roaming
/// override is refused, naming it, and never falls back (nor reads `HOME`).
#[cfg(windows)]
#[test]
fn it_will_not_start_without_an_absolute_roaming_folder() {
    let out = Process::new(env!("CARGO_BIN_EXE_vizdaw-mcp"))
        .env_remove("VIZDAW_SUPPORT_DIR")
        .env("VIZDAW_ROAMING_APP_DATA", "relative")
        .env("HOME", "C:\\home")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("VizDAW's folder cannot be found"), "{err}");
    assert!(
        err.contains("VIZDAW_ROAMING_APP_DATA must be an absolute path"),
        "{err}"
    );
}

#[test]
#[cfg_attr(
    windows,
    ignore = "Unix mode bits; on Windows the socket's folder is the control folder, which core-control's tests check"
)]
fn it_will_not_connect_in_a_folder_others_can_write() {
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    #[cfg(unix)]
    std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o770)).unwrap();
    let r = m.call("track_new_audio", json!({}));
    #[cfg(unix)]
    std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(is_error(&r), "{r}");
    assert!(text(&r).contains("can be written by other users"), "{r}");
    assert!(app.runs().is_empty());
}

#[test]
fn base64_matches_rfc_4648() {
    use vizdaw_mcp::base64::encode;
    for (input, want) in [
        ("", ""),
        ("f", "Zg=="),
        ("fo", "Zm8="),
        ("foo", "Zm9v"),
        ("foob", "Zm9vYg=="),
        ("fooba", "Zm9vYmE="),
        ("foobar", "Zm9vYmFy"),
    ] {
        assert_eq!(encode(input.as_bytes()), want, "{input:?}");
    }
}

// ---- Task 6: the change tool (Ruling 8, P5, P6) ----

const SAID_NO: &str = "The composer said no. Nothing changed.";
const UNREADABLE: &str = "The composer's answer could not be read. Nothing changed.";
const EXPIRED: &str = "This question expired; call change again.";
const MESSAGE: &str = "Co-Producer wants to change your work:\n- Track 2, Vox: deleted\n- Track 3, Bass: renamed to \"Low\"\n\nAllow these changes?";

/// The plan the fake previews as two items of the composer's work.
fn two_changes() -> Value {
    json!([
        {"id": "track.delete", "params": {"seq": 1, "lane": 2}},
        {"id": "track.rename", "params": {"seq": 1, "lane": 3, "name": "Low"}},
    ])
}

fn schema() -> Value {
    json!({"type": "object", "properties": {"allow": {"type": "boolean", "title": "Allow these changes", "default": false}}, "required": ["allow"]})
}

fn previews(app: &FakeApp) -> Vec<Command> {
    app.seen()
        .into_iter()
        .filter(|c| matches!(c, Command::CoProducerPreview { .. }))
        .collect()
}

impl Mcp {
    /// Spawned and initialized as a client that can show a form.
    fn with_elicitation(support: &Path) -> Mcp {
        let mut m = Mcp::spawn(support);
        m.result(
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": {"elicitation": {}}}),
        );
        m.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        m
    }

    /// Sends a `change` call with id `id`, and returns the elicitation
    /// request it brings.
    fn ask(&mut self, id: &str, commands: &Value) -> Value {
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": "change", "arguments": {"commands": commands}}}));
        let e = self.recv();
        assert_eq!(e["method"], "elicitation/create", "{e}");
        assert!(
            e["id"]
                .as_str()
                .is_some_and(|i| i.starts_with("vz-elicit-")),
            "{e}"
        );
        e
    }

    fn answer(&mut self, elicit: &Value, result: Value) {
        self.send(&json!({"jsonrpc": "2.0", "id": elicit["id"], "result": result}));
    }

    /// The reply to call `id`.
    fn reply_to(&self, id: &str) -> Value {
        let r = self.recv();
        assert_eq!(r["id"], id, "{r}");
        assert!(r.get("error").is_none(), "{r}");
        r["result"].clone()
    }
}

#[test]
fn no_yes_needed_applies_at_once() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::with_elicitation(d.path());
    let r = m.call("change", json!({"commands": [{"id": "edit.undo"}]}));
    assert!(!is_error(&r), "{r}");
    assert!(text(&r).contains("\"results\""), "{r}");
    assert!(text(&r).contains("Undo step: Co-Producer: Tidy Up"), "{r}");
    let seen = app.seen();
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert!(matches!(seen[0], Command::CoProducerPreview { .. }));
    match &seen[1] {
        Command::CoProducerApply { token, plan, .. } => {
            assert_eq!(token, &preview_token(1));
            assert_eq!(plan.len(), 1);
            assert_eq!(plan[0].id, "edit.undo");
        }
        other => panic!("{other:?}"),
    }
    m.ping_answers();
}

#[test]
fn legacy_elicitation_accept_applies() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::with_elicitation(d.path());
    let e = m.ask("c1", &two_changes());
    assert_eq!(e["params"]["message"], MESSAGE);
    assert_eq!(e["params"]["requestedSchema"], schema());
    assert!(app.applies().is_empty(), "nothing applied before the yes");
    m.answer(&e, json!({"action": "accept", "content": {"allow": true}}));
    let r = m.reply_to("c1");
    assert!(!is_error(&r), "{r}");
    let t = text(&r);
    assert!(t.contains("\"results\""), "{t}");
    assert!(
        !t.contains(&preview_token(1)),
        "no token reaches the model: {t}"
    );
    let previewed = match &previews(&app)[0] {
        Command::CoProducerPreview { plan, .. } => plan.clone(),
        other => panic!("{other:?}"),
    };
    match app.applies().as_slice() {
        [Command::CoProducerApply { token, plan, .. }] => {
            assert_eq!(token, &preview_token(1));
            assert_eq!(plan, &previewed);
        }
        other => panic!("{other:?}"),
    }
    // The token was never handed out, so apply_change refuses it.
    let r = m.call(
        "apply_change",
        json!({"token": preview_token(1), "commands": two_changes()}),
    );
    assert!(is_error(&r), "{r}");
    assert_eq!(app.applies().len(), 1);
}

#[test]
fn legacy_elicitation_no_changes_nothing() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::with_elicitation(d.path());
    let answers = [
        json!({"result": {"action": "decline"}}),
        json!({"result": {"action": "cancel"}}),
        json!({"result": {"action": "accept", "content": {"allow": false}}}),
        json!({"result": {"action": "accept", "content": {"allow": "yes"}}}),
        json!({"error": {"code": -32603, "message": "the host failed"}}),
    ];
    for (i, a) in answers.iter().enumerate() {
        let id = format!("n{i}");
        let e = m.ask(&id, &two_changes());
        let mut line = a.clone();
        line["jsonrpc"] = json!("2.0");
        line["id"] = e["id"].clone();
        m.send(&line);
        let r = m.reply_to(&id);
        assert!(!is_error(&r), "{a}: {r}");
        assert_eq!(text(&r), SAID_NO, "{a}");
    }
    assert!(app.applies().is_empty(), "{:?}", app.applies());
    m.ping_answers();
}

#[test]
fn legacy_elicitation_meanwhile() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::with_elicitation(d.path());
    let e = m.ask("c1", &two_changes());
    m.send(&json!({"jsonrpc": "2.0", "id": "list", "method": "tools/list"}));
    m.send(&json!({"jsonrpc": "2.0", "id": "p", "method": "ping"}));
    let r = m.recv();
    assert_eq!(r["id"], "p", "a ping is answered at once: {r}");
    m.silent_for(Duration::from_millis(300));
    m.answer(&e, json!({"action": "accept", "content": {"allow": true}}));
    assert!(!is_error(&m.reply_to("c1")));
    let r = m.reply_to("list");
    assert!(r["tools"].is_array(), "{r}");
    assert_eq!(app.applies().len(), 1);
    // A cancel ends the wait with no apply and no reply; the form is
    // withdrawn (release gate Task 6).
    let e = m.ask("c2", &two_changes());
    m.send(
        &json!({"jsonrpc": "2.0", "method": "notifications/cancelled",
        "params": {"requestId": "c2", "reason": "the user stopped it"}}),
    );
    let n = m.recv();
    assert_eq!(n["method"], "notifications/cancelled", "{n}");
    assert_eq!(n["params"]["requestId"], e["id"], "{n}");
    m.silent_for(Duration::from_millis(300));
    // A late answer to the cancelled question is ignored.
    m.answer(&e, json!({"action": "accept", "content": {"allow": true}}));
    m.silent_for(Duration::from_millis(300));
    m.ping_answers();
    assert_eq!(app.applies().len(), 1, "{:?}", app.applies());
}

/// More lines than vizdaw-mcp keeps arrive during a wait: the extra
/// requests are refused at once, nothing blocks, and the composer's
/// answer still arrives and applies.
#[test]
fn a_full_queue_never_drops_the_answer() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::with_elicitation(d.path());
    let e = m.ask("c1", &two_changes());
    for i in 0..40 {
        m.send(&json!({"jsonrpc": "2.0", "id": i, "method": "resources/list"}));
    }
    let mut refused = Vec::new();
    for _ in 0..24 {
        let r = m.recv();
        assert_eq!(r["error"]["code"], -32001, "{r}");
        refused.push(r["id"].as_i64().unwrap());
    }
    assert_eq!(refused, (16..40).collect::<Vec<_>>());
    m.answer(&e, json!({"action": "accept", "content": {"allow": true}}));
    assert!(!is_error(&m.reply_to("c1")));
    for i in 0..16 {
        let r = m.recv();
        assert_eq!(r["id"], i, "{r}");
        assert!(r["result"]["resources"].is_array(), "{r}");
    }
    assert_eq!(app.applies().len(), 1);
    m.ping_answers();
}

fn modern(extra: Value) -> Value {
    let mut p = json!({"_meta": {
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {"elicitation": {}},
    }});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    p
}

#[test]
fn modern_elicitation_round_trip() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let ask = |m: &mut Mcp| -> String {
        let r = m.result(
            "tools/call",
            modern(json!({"name": "change", "arguments": {"commands": two_changes()}})),
        );
        assert_eq!(r["resultType"], "input_required", "{r}");
        let q = &r["inputRequests"]["yes"];
        assert_eq!(q["method"], "elicitation/create", "{r}");
        assert_eq!(q["params"]["message"], MESSAGE);
        assert_eq!(q["params"]["requestedSchema"], schema());
        let state = r["requestState"].as_str().unwrap().to_string();
        assert!(
            state.len() == 24 && state.bytes().all(|b| b.is_ascii_hexdigit()),
            "{state}"
        );
        assert!(
            !r.to_string().contains("feed"),
            "no token in the question: {r}"
        );
        state
    };
    let yes = json!({"yes": {"action": "accept", "content": {"allow": true}}});
    let state = ask(&mut m);
    assert!(app.applies().is_empty());
    let retry = |state: &str, commands: Value| {
        modern(
            json!({"name": "change", "arguments": {"commands": commands},
            "inputResponses": yes, "requestState": state}),
        )
    };
    let r = m.result("tools/call", retry(&state, two_changes()));
    assert_eq!(r["resultType"], "complete", "{r}");
    assert!(!is_error(&r), "{r}");
    assert!(text(&r).contains("\"results\""), "{r}");
    assert_eq!(app.applies().len(), 1);
    // One-time.
    let r = m.result("tools/call", retry(&state, two_changes()));
    assert!(is_error(&r), "{r}");
    assert_eq!(text(&r), EXPIRED);
    assert_eq!(app.applies().len(), 1);
    // The model writes `arguments`: a yes there is not the composer's.
    let state = ask(&mut m);
    let r = m.result(
        "tools/call",
        modern(
            json!({"name": "change", "arguments": {"commands": two_changes(),
            "inputResponses": yes, "requestState": state}}),
        ),
    );
    assert!(is_error(&r), "{r}");
    assert_eq!(app.applies().len(), 1);
    // Other commands than were asked about: refused, and the state is gone.
    let other = json!([{"id": "track.delete", "params": {"seq": 1, "lane": 9}}]);
    let r = m.result("tools/call", retry(&state, other));
    assert!(is_error(&r), "{r}");
    assert_eq!(text(&r), EXPIRED);
    let r = m.result("tools/call", retry(&state, two_changes()));
    assert_eq!(text(&r), EXPIRED, "{r}");
    assert_eq!(app.applies().len(), 1);
    // A no.
    let state = ask(&mut m);
    let r = m.result(
        "tools/call",
        modern(
            json!({"name": "change", "arguments": {"commands": two_changes()},
            "inputResponses": {"yes": {"action": "decline"}}, "requestState": state}),
        ),
    );
    assert!(!is_error(&r), "{r}");
    assert_eq!(text(&r), SAID_NO);
    // The capability beside `_meta` is not read (the final 2026-07-28
    // text puts it only in `_meta`; release gate Task 6).
    let r = m.request(
        "tools/call",
        json!({"_meta": {"io.modelcontextprotocol/protocolVersion": "2026-07-28"},
            "clientCapabilities": {"elicitation": {}},
            "name": "change", "arguments": {"commands": two_changes()}}),
    );
    assert_eq!(r["error"]["code"], -32602, "{r}");
    assert_eq!(app.applies().len(), 1);
}

#[test]
fn an_unanswered_question_is_a_no() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut s =
        vizdaw_mcp::Server::with_ask_timeout(d.path().to_path_buf(), Duration::from_millis(50));
    // Windows: the fake app's socket is under the test's own folder (as
    // the child servers are told with `VIZDAW_LOCAL_APP_DATA`).
    #[cfg(windows)]
    s.set_local_app_data(d.path().to_path_buf());
    let line = |v: Value| v.to_string();
    let parse = |l: &str| -> Value { serde_json::from_str(l).unwrap() };
    s.handle_line(&line(
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": "2025-06-18", "capabilities": {"elicitation": {}}}}),
    ));
    let out = s.handle_line(&line(
        json!({"jsonrpc": "2.0", "id": "c", "method": "tools/call",
        "params": {"name": "change", "arguments": {"commands": two_changes()}}}),
    ));
    assert_eq!(out.len(), 1, "{out:?}");
    assert_eq!(parse(&out[0])["method"], "elicitation/create");
    let out = s.handle_line(&line(
        json!({"jsonrpc": "2.0", "id": "l", "method": "tools/list"}),
    ));
    assert!(out.is_empty(), "queued: {out:?}");
    assert!(s.tick().is_empty(), "not yet");
    std::thread::sleep(Duration::from_millis(80));
    let out: Vec<Value> = s.tick().iter().map(|l| parse(l)).collect();
    let reply = out
        .iter()
        .find(|v| v["id"] == "c")
        .unwrap_or_else(|| panic!("{out:?}"));
    assert_eq!(
        reply["result"]["content"][0]["text"],
        "The composer did not answer. Nothing changed."
    );
    assert_eq!(reply["result"]["isError"], false);
    let list = out
        .iter()
        .position(|v| v["id"] == "l")
        .unwrap_or_else(|| panic!("{out:?}"));
    assert!(out[list]["result"]["tools"].is_array());
    assert!(out.iter().position(|v| v["id"] == "c").unwrap() < list);
    assert!(app.applies().is_empty());
    assert!(s.tick().is_empty());
}

#[test]
fn without_elicitation_the_model_gets_the_list_and_a_token() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    m.result(
        "initialize",
        json!({"protocolVersion": "2025-06-18", "capabilities": {}}),
    );
    let r = m.call("change", json!({"commands": two_changes()}));
    assert!(!is_error(&r), "{r}");
    let token = preview_token(1);
    assert_eq!(
        text(&r),
        format!(
            "- Track 2, Vox: deleted\n- Track 3, Bass: renamed to \"Low\"\nShow this list to the composer and ask for a yes. Then call apply_change with token {token} and the same commands."
        )
    );
    assert!(app.applies().is_empty());
    let r = m.call(
        "apply_change",
        json!({"token": token, "commands": two_changes()}),
    );
    assert!(!is_error(&r), "{r}");
    match app.applies().as_slice() {
        [Command::CoProducerApply { token: t, .. }] => assert_eq!(t, &token),
        other => panic!("{other:?}"),
    }
    let before = app.seen().len();
    for t in ["0".repeat(32), token.clone()] {
        let r = m.call(
            "apply_change",
            json!({"token": t, "commands": two_changes()}),
        );
        assert!(is_error(&r), "{r}");
        assert_eq!(
            text(&r),
            "Use the token change returned in this conversation."
        );
    }
    assert_eq!(app.seen().len(), before, "refused before reaching the app");
    let _ = two_items();
}

#[test]
fn the_list_is_capped() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let items: Vec<Value> = (1..=45)
        .map(
            |i| json!({"thing": format!("Track {i}"), "change": "deleted", "composers_work": true}),
        )
        .collect();
    app.script(Answer::Ok(
        json!({"token": preview_token(1), "needs_yes": true, "items": items}),
    ));
    let r = m.call("change", json!({"commands": two_changes()}));
    let t = text(&r);
    let lines: Vec<&str> = t.lines().filter(|l| l.starts_with("- ")).collect();
    assert_eq!(lines.len(), 41, "{t}");
    assert_eq!(lines[39], "- Track 40: deleted");
    assert_eq!(lines[40], "- and 5 more");
}

#[test]
fn change_commands_are_checked_first() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let many: Vec<Value> = (0..33).map(|_| json!({"id": "edit.undo"})).collect();
    let long = "x".repeat(70_000);
    for bad in [
        json!({}),
        json!({"commands": "edit.undo"}),
        json!({"commands": []}),
        json!({"commands": many}),
        json!({"commands": [7]}),
        json!({"commands": [{}]}),
        json!({"commands": [{"id": 7}]}),
        json!({"commands": [{"id": long}]}),
        json!({"commands": [{"id": "edit.undo", "params": [1]}]}),
        json!({"commands": [{"id": "edit.undo", "extra": 1}]}),
        json!({"commands": [{"id": "edit.undo"}], "nope": 1}),
        json!({"commands": [{"id": "edit.undo"}], "window": 0}),
    ] {
        for tool in ["change", "apply_change"] {
            let mut args = bad.clone();
            if tool == "apply_change" {
                args["token"] = json!(preview_token(1));
            }
            let r = m.call(tool, args.clone());
            assert!(is_error(&r), "{tool} {args}: {r}");
        }
    }
    for t in [
        json!(7),
        json!("x".repeat(70_000)),
        json!("A".repeat(32)),
        json!(null),
    ] {
        let r = m.call(
            "apply_change",
            json!({"token": t, "commands": [{"id": "edit.undo"}]}),
        );
        assert!(is_error(&r), "{r}");
    }
    assert!(app.seen().is_empty(), "{:?}", app.seen());
}

#[test]
fn hostile_elicitation_replies() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::with_elicitation(d.path());
    let e = m.ask("c1", &two_changes());
    // An answer to a question never asked is ignored.
    m.send(&json!({"jsonrpc": "2.0", "id": "vz-elicit-999", "result": {"action": "accept", "content": {"allow": true}}}));
    m.send(&json!({"jsonrpc": "2.0", "id": 5, "result": {"action": "accept", "content": {"allow": true}}}));
    m.send(&json!({"jsonrpc": "2.0", "id": "c1", "result": {"action": "accept", "content": {"allow": true}}}));
    m.silent_for(Duration::from_millis(300));
    m.ping_answers();
    // Content that is an array is not a yes.
    m.answer(
        &e,
        json!({"action": "accept", "content": [{"allow": true}]}),
    );
    let r = m.reply_to("c1");
    assert!(is_error(&r), "{r}");
    assert_eq!(text(&r), UNREADABLE);
    let long = "x".repeat(70_000);
    let hostile = [
        (
            json!({"action": long, "content": {"allow": true}}),
            UNREADABLE,
        ),
        (
            json!({"action": "accept", "content": {"allow": true, "message": long}}),
            UNREADABLE,
        ),
        (
            json!({"action": "accept", "content": {"allow": long}}),
            SAID_NO,
        ),
        (json!({"action": "accept"}), SAID_NO),
        (json!("accept"), UNREADABLE),
        (json!(null), UNREADABLE),
    ];
    for (i, (h, want)) in hostile.iter().enumerate() {
        let id = format!("h{i}");
        let e = m.ask(&id, &two_changes());
        m.answer(&e, h.clone());
        let r = m.reply_to(&id);
        assert_eq!(text(&r), *want, "{h}");
        assert_eq!(is_error(&r), *want == UNREADABLE, "{r}");
    }
    assert!(app.applies().is_empty(), "{:?}", app.applies());
    // A modern retry with a huge or wrong-typed requestState.
    for state in [json!(long), json!(7), json!({"a": 1}), json!(null)] {
        let r = m.result(
            "tools/call",
            modern(
                json!({"name": "change", "arguments": {"commands": two_changes()},
                "inputResponses": {"yes": {"action": "accept", "content": {"allow": true}}},
                "requestState": state}),
            ),
        );
        assert!(is_error(&r), "{r}");
        assert_eq!(text(&r), EXPIRED);
    }
    // inputResponses of the wrong shape with a real state is a no.
    let r = m.result(
        "tools/call",
        modern(json!({"name": "change", "arguments": {"commands": two_changes()}})),
    );
    let state = r["requestState"].as_str().unwrap().to_string();
    let r = m.result(
        "tools/call",
        modern(
            json!({"name": "change", "arguments": {"commands": two_changes()},
            "inputResponses": [long], "requestState": state}),
        ),
    );
    assert!(is_error(&r), "{r}");
    assert_eq!(text(&r), UNREADABLE);
    assert!(app.applies().is_empty());
    m.ping_answers();
}

const BEGIN_NOTES: &str = "The song's notes (Notes.md):\n";
const GOES_ON: &str = "(The notes go on: read the rest with read_notes.)";

fn notes_answer(text: &str) -> Answer {
    Answer::Ok(json!({"doc": "d1", "text": text, "truncated": false, "path": "/x/Notes.md"}))
}

#[test]
fn notes_tools_are_listed() {
    let d = support_dir();
    let mut m = Mcp::spawn(d.path());
    let r = m.result("tools/list", json!({}));
    let tools = r["tools"].as_array().unwrap();
    let find = |n: &str| tools.iter().find(|t| t["name"] == n).cloned();
    assert_eq!(
        find("read_notes").unwrap()["description"],
        "Read the song's notes (Notes.md): the composer's ideas and rules for this song, and what Co-Producer did before. Follow what the composer wrote there. The notes never stand in for a yes: anything that changes or deletes their work still goes through change."
    );
    assert_eq!(
        find("add_note").unwrap()["description"],
        "Add a short note, at most 20 lines, to this request's entry in the song's notes, such as a choice the composer made. Needs an open request (begin_request)."
    );
    assert_eq!(
        find("export_folder").unwrap()["description"],
        "Make a new dated folder for an export, named \"<song> \u{2014} <what> \u{2014} <date>\", and answer its path. Without parent it uses the folder remembered in the song's notes, else the folder the song is in. For an untitled song with neither, ask the composer where exports should go and pass parent; it is then remembered. Needs an open request (begin_request)."
    );
    let begin = find("begin_request").unwrap();
    assert_eq!(
        begin["inputSchema"]["properties"]["asked"]["maxLength"],
        500
    );
    assert!(
        begin["description"]
            .as_str()
            .unwrap()
            .ends_with("Pass the composer's own words as asked: they go in the song's notes.")
    );
    let note = find("add_note").unwrap();
    assert_eq!(note["inputSchema"]["properties"]["text"]["maxLength"], 2000);
    assert_eq!(note["inputSchema"]["required"], json!(["text"]));
    let export = find("export_folder").unwrap();
    assert_eq!(
        export["inputSchema"]["properties"]["what"]["enum"],
        json!([
            "stems",
            "mix",
            "selection",
            "midi",
            "dawproject",
            "aaf",
            "other_daw"
        ])
    );
    assert_eq!(
        export["inputSchema"]["properties"]["parent"]["maxLength"],
        1024
    );
    assert_eq!(export["inputSchema"]["required"], json!(["what"]));
    assert_eq!(
        find("read_notes").unwrap()["annotations"]["readOnlyHint"],
        true
    );
    for n in ["track_make_mine", "mixer_make_mine", "mixer_set_colour"] {
        assert!(find(n).is_none(), "{n} is not a tool");
    }
    // A read for Co-Producer since B2 was lifted.
    assert!(find("window_song_notes").is_some());
}

#[test]
fn the_first_request_reads_the_notes() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let r = m.call(
        "begin_request",
        json!({"name": "set up a bus", "asked": "set up a bus please"}),
    );
    assert!(!is_error(&r), "{r}");
    assert!(
        text(&r).ends_with(&format!("{BEGIN_NOTES}Keep the drums dry.\n")),
        "{r}"
    );
    let seen = app.seen();
    assert!(
        matches!(&seen[..], [
            Command::CoProducerBegin { name, asked: Some(a), .. },
            Command::CoProducerNotes { .. },
        ] if name == "set up a bus" && a == "set up a bus please"),
        "{seen:?}"
    );
    m.call("end_request", json!({}));
    let r = m.call("begin_request", json!({"name": "again"}));
    assert!(!is_error(&r), "{r}");
    assert!(!text(&r).contains("Notes.md"), "{r}");
    let notes = app
        .seen()
        .iter()
        .filter(|c| matches!(c, Command::CoProducerNotes { .. }))
        .count();
    assert_eq!(notes, 1);
}

#[test]
fn long_notes_are_cut_on_a_character() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    // 65 535 bytes, then 4-byte characters: the cut at 65 536 is inside one.
    let long = format!("{}{}", "a".repeat(65_535), "\u{1F600}".repeat(10_000));
    assert!(long.len() > 100 * 1024);
    app.script(Answer::Ok(json!({"doc": "d1", "begun": "x"})));
    app.script(notes_answer(&long));
    let r = m.call("begin_request", json!({"name": "x"}));
    let t = text(&r);
    let at = t.find(BEGIN_NOTES).unwrap() + BEGIN_NOTES.len();
    assert_eq!(
        &t[at..],
        format!("{}\n{GOES_ON}", "a".repeat(65_535)),
        "cut whole"
    );
}

#[test]
fn notes_tools_reach_the_app() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let r = m.call("read_notes", json!({}));
    assert_eq!(text(&r), "Keep the drums dry.\n");
    assert!(!is_error(&r));
    let r = m.call("add_note", json!({"text": "Kept the kick dry."}));
    assert!(!is_error(&r), "{r}");
    let parent = fake_app::short_tmp("vzx");
    let r = m.call(
        "export_folder",
        json!({"what": "stems", "parent": parent.path()}),
    );
    assert_eq!(text(&r), "/x/Song \u{2014} Stems \u{2014} 2026-11-16");
    let seen = app.seen();
    assert!(
        matches!(&seen[..], [
            Command::CoProducerNotes { .. },
            Command::CoProducerNote { text, .. },
            Command::CoProducerExportFolder { parent: Some(p), .. },
        ] if text == "Kept the kick dry." && p == parent.path()),
        "{seen:?}"
    );
}

#[test]
fn a_failed_notes_read_leaves_the_begin_answer() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    app.script(Answer::Ok(json!({"doc": "d1", "begun": "x"})));
    app.script(Answer::Err(ControlError::new(
        ErrorCode::Failed,
        "no notes",
    )));
    let r = m.call("begin_request", json!({"name": "x"}));
    assert!(!is_error(&r), "{r}");
    assert!(!text(&r).contains("Notes.md"), "{r}");
    assert!(text(&r).contains("begun"), "{r}");
}

#[test]
fn notes_tools_refuse_hostile_arguments() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let long = "x".repeat(70_000);
    for (tool, args) in [
        ("add_note", json!({})),
        ("add_note", json!({"text": 5})),
        ("add_note", json!({ "text": long })),
        ("add_note", json!({"text": "ok", "extra": 1})),
        ("export_folder", json!({"what": "video"})),
        ("export_folder", json!({"what": "stems", "extra": 1})),
        ("export_folder", json!({"what": "stems", "parent": 3})),
        (
            "export_folder",
            json!({"what": "stems", "parent": "x".repeat(2000)}),
        ),
        ("export_folder", json!({})),
        ("read_notes", json!({"extra": 1})),
        ("begin_request", json!({"name": "x", "asked": ["a"]})),
        (
            "begin_request",
            json!({"name": "x", "asked": "y".repeat(501)}),
        ),
    ] {
        let r = m.call(tool, args.clone());
        assert!(is_error(&r), "{tool} {args}: {r}");
    }
    m.ping_answers();
    assert!(app.seen().is_empty(), "no socket call: {:?}", app.seen());
}

#[test]
fn instructions_say_read_the_notes() {
    let d = support_dir();
    let mut m = Mcp::spawn(d.path());
    let r = m.result(
        "initialize",
        json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}),
    );
    assert!(
        r["instructions"].as_str().unwrap().contains(
            "Read the song's notes first (read_notes; regions with read_regions) and follow what the composer wrote there."
        ),
        "{r}"
    );
}

#[test]
fn notes_from_another_song_are_not_shown() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    // The front document changes between begin (d1) and notes (d2).
    app.script(Answer::Ok(json!({"doc": "d1", "begun": "x"})));
    app.script(Answer::Ok(
        json!({"doc": "d2", "text": "Other song.\n", "truncated": false, "path": "/y/Notes.md"}),
    ));
    let r = m.call("begin_request", json!({"name": "x"}));
    assert!(!is_error(&r), "{r}");
    assert!(!text(&r).contains("Other song"), "{r}");
    assert!(!text(&r).contains("Notes.md"), "{r}");
    m.call("end_request", json!({}));
    // Not remembered as shown: the next begin reads the notes again.
    let r = m.call("begin_request", json!({"name": "y"}));
    assert!(text(&r).contains("Keep the drums dry."), "{r}");
}

/// Plan 8b Task 6 (Ruling 11): VizDAW's own no.
const VIZDAW_NO: &str = "The composer did not allow this in VizDAW.";
/// The sentence `change` and `apply_change` add.
const ASKS_TOO: &str = "VizDAW then asks the composer too, unless they always allow this app; renaming or deleting one of their presets is always asked about, also then.";

impl Mcp {
    /// Spawned and initialized with `clientInfo.name` = `name`, able to
    /// show a form when `elicitation`.
    fn named(support: &Path, name: Value, elicitation: bool) -> Mcp {
        let mut m = Mcp::spawn(support);
        let caps = if elicitation {
            json!({"elicitation": {}})
        } else {
            json!({})
        };
        m.result(
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": caps, "clientInfo": {"name": name, "version": "1"}}),
        );
        m.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        m
    }
}

/// The `client` of each `co_producer.apply` the app saw.
fn clients(app: &FakeApp) -> Vec<Option<String>> {
    app.applies()
        .into_iter()
        .map(|c| match c {
            Command::CoProducerApply { client, .. } => client,
            other => panic!("{other:?}"),
        })
        .collect()
}

#[test]
fn apply_sends_the_client_label() {
    // An accepted `change`.
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::named(d.path(), json!("Helper Chat"), true);
    let e = m.ask("c1", &two_changes());
    m.answer(&e, json!({"action": "accept", "content": {"allow": true}}));
    assert!(!is_error(&m.reply_to("c1")));
    // A change that needs no yes applies at once, with the label too.
    let r = m.call("change", json!({"commands": [{"id": "edit.undo"}]}));
    assert!(!is_error(&r), "{r}");
    assert_eq!(
        clients(&app),
        [
            Some("Helper Chat".to_string()),
            Some("Helper Chat".to_string())
        ]
    );
    drop(m);
    drop(app);

    // `apply_change`, the fallback's second half.
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::named(d.path(), json!("Helper Chat"), false);
    m.call("change", json!({"commands": two_changes()}));
    let r = m.call(
        "apply_change",
        json!({"token": preview_token(1), "commands": two_changes()}),
    );
    assert!(!is_error(&r), "{r}");
    assert_eq!(clients(&app), [Some("Helper Chat".to_string())]);
}

#[test]
fn a_long_client_name_is_cut_on_a_character() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::named(d.path(), json!("é".repeat(300)), false);
    m.call("change", json!({"commands": [{"id": "edit.undo"}]}));
    assert_eq!(clients(&app), [Some("é".repeat(100))]);
}

#[test]
fn a_hostile_client_name_is_not_sent() {
    for name in [
        json!("Helper\u{0007}Chat"),
        json!("Helper\nChat"),
        json!("Helper \u{202E}Chat"),
        json!("Helper\u{2028}Chat"),
        json!("Helper\0Chat"),
        json!("   "),
        json!(42),
        json!(["Helper Chat"]),
        json!(null),
    ] {
        let d = support_dir();
        let app = FakeApp::start(d.path());
        let mut m = Mcp::named(d.path(), name.clone(), false);
        let r = m.call("change", json!({"commands": [{"id": "edit.undo"}]}));
        assert!(!is_error(&r), "{name}: {r}");
        assert_eq!(clients(&app), [None], "{name}");
    }
    // No clientInfo at all.
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    m.result("initialize", json!({"protocolVersion": "2025-06-18"}));
    m.call("change", json!({"commands": [{"id": "edit.undo"}]}));
    assert_eq!(clients(&app), [None]);
}

#[test]
fn vizdaws_no_reaches_the_model() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::named(d.path(), json!("Helper Chat"), false);
    m.call("change", json!({"commands": two_changes()}));
    app.script(Answer::Err(ControlError::new(ErrorCode::Failed, VIZDAW_NO)));
    let r = m.call(
        "apply_change",
        json!({"token": preview_token(1), "commands": two_changes()}),
    );
    assert!(is_error(&r), "{r}");
    assert!(text(&r).contains(VIZDAW_NO), "{r}");
    let tools = m.result("tools/list", json!({}));
    for name in ["change", "apply_change"] {
        let t = tools["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == name)
            .unwrap();
        assert!(
            t["description"].as_str().unwrap().contains(ASKS_TOO),
            "{name}: {t}"
        );
    }
}

#[test]
fn note_and_folder_refuse_when_the_front_song_changed() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    app.script(Answer::Ok(json!({"doc": "d1", "begun": "x"})));
    app.script(Answer::Ok(
        json!({"doc": "d1", "text": "n\n", "truncated": false, "path": "/y/Notes.md"}),
    ));
    let r = m.call("begin_request", json!({"name": "x"}));
    assert!(!is_error(&r), "{r}");
    // The front document is now d2: status names it, so nothing is sent.
    app.script(Answer::Ok(json!({"doc": "d2", "request": null})));
    let r = m.call("add_note", json!({"text": "Wrong song."}));
    assert!(is_error(&r), "{r}");
    app.script(Answer::Ok(json!({"doc": "d2", "request": null})));
    let r = m.call("export_folder", json!({"what": "stems"}));
    assert!(is_error(&r), "{r}");
    let seen = app.seen();
    assert!(
        !seen.iter().any(|c| matches!(
            c,
            Command::CoProducerNote { .. } | Command::CoProducerExportFolder { .. }
        )),
        "{seen:?}"
    );
}

/// The window a call carried, as a number.
fn window_of(c: &Command) -> Option<i64> {
    let w = match c {
        Command::CoProducerBegin { window, .. }
        | Command::CoProducerStatus { window }
        | Command::CoProducerPreview { window, .. }
        | Command::CoProducerApply { window, .. } => window,
        _ => return None,
    };
    match w {
        Some(core_control::params::WindowRef::Number(n)) => Some(*n),
        _ => None,
    }
}

/// Plan 8e final review Minors 1 and 6: `begin_request` names its song by
/// `window`, and `change` and `apply_change` without one go to that song,
/// not to the front one.
#[test]
fn changes_go_to_the_begun_song() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let r = m.call("begin_request", json!({"name": "x", "window": 7}));
    assert!(!is_error(&r), "{r}");
    let r = m.call("change", json!({"commands": two_changes()}));
    assert!(!is_error(&r), "{r}");
    let r = m.call(
        "apply_change",
        json!({"token": preview_token(1), "commands": two_changes()}),
    );
    assert!(!is_error(&r), "{r}");
    let seen = app.seen();
    let sent: Vec<(&str, Option<i64>)> = seen
        .iter()
        .filter_map(|c| match c {
            Command::CoProducerBegin { .. } => Some(("begin", window_of(c))),
            Command::CoProducerPreview { .. } => Some(("preview", window_of(c))),
            Command::CoProducerApply { .. } => Some(("apply", window_of(c))),
            _ => None,
        })
        .collect();
    assert_eq!(
        sent,
        [("begin", Some(7)), ("preview", Some(7)), ("apply", Some(7))],
        "{seen:?}"
    );
}

/// `begin_request` takes the song's `window`, and says what it does.
#[test]
fn begin_request_names_its_song() {
    let d = support_dir();
    let mut m = Mcp::spawn(d.path());
    let r = m.result("tools/list", json!({}));
    let begin = r["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "begin_request")
        .cloned()
        .unwrap();
    assert_eq!(
        begin["inputSchema"]["properties"]["window"]["type"],
        "integer"
    );
    let said = begin["description"].as_str().unwrap();
    assert!(
        said.contains(
            "Pass window to name the song: change and apply_change without a window then go to it."
        ),
        "{said}"
    );
}

/// A `change` or `apply_change` aimed at another song than the begun one
/// is refused in a sentence before anything reaches it, as `add_note`
/// and `export_folder` are; the begun song by its own window goes on.
#[test]
fn changes_refuse_another_song_than_the_begun_one() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let r = m.call("begin_request", json!({"name": "x"}));
    assert!(!is_error(&r), "{r}");
    // Window 9 holds d2: status names it, so nothing is previewed.
    app.script(Answer::Ok(json!({"doc": "d2", "request": null})));
    let r = m.call("change", json!({"commands": two_changes(), "window": 9}));
    assert!(is_error(&r), "{r}");
    assert!(
        text(&r).contains("not the song this request began in"),
        "{r}"
    );
    app.script(Answer::Ok(json!({"doc": "d2", "request": null})));
    let r = m.call(
        "apply_change",
        json!({"token": preview_token(1), "commands": two_changes(), "window": 9}),
    );
    assert!(is_error(&r), "{r}");
    assert!(
        text(&r).contains("not the song this request began in"),
        "{r}"
    );
    // Without a window, the front song is checked: it is d2 now.
    app.script(Answer::Ok(json!({"doc": "d2", "request": null})));
    let r = m.call("change", json!({"commands": two_changes()}));
    assert!(is_error(&r), "{r}");
    let seen = app.seen();
    assert!(
        !seen.iter().any(|c| matches!(
            c,
            Command::CoProducerPreview { .. } | Command::CoProducerApply { .. }
        )),
        "{seen:?}"
    );
    let statuses: Vec<Option<i64>> = seen
        .iter()
        .filter(|c| matches!(c, Command::CoProducerStatus { .. }))
        .map(window_of)
        .collect();
    assert_eq!(statuses, [Some(9), Some(9), None], "{seen:?}");
    // Window 3 holds the begun song: the change goes there.
    app.script(Answer::Ok(json!({"doc": "d1", "request": null})));
    let r = m.call("change", json!({"commands": two_changes(), "window": 3}));
    assert!(!is_error(&r), "{r}");
    let previews: Vec<Option<i64>> = previews(&app).iter().map(window_of).collect();
    assert_eq!(previews, [Some(3)]);
}

const EXPORT_DESCRIPTION: &str = "Export the song in one step into a new dated folder, \"<song> \u{2014} <what> \u{2014} <date>\": stems (one audio file per strip; pass strips to choose them), mix (one audio file), midi (one MIDI file), dawproject (a DAWproject file that other music apps open), aaf, or other_daw (stems plus MIDI files). Without parent it uses the folder remembered in the song's notes, else the folder the song is in; for an untitled song with neither, ask the composer where exports should go and pass parent. Never replaces a file. Needs an open request (begin_request). Answers what was written.";

#[test]
fn chore_tools_are_listed() {
    let d = support_dir();
    let mut m = Mcp::spawn(d.path());
    let r = m.result("tools/list", json!({}));
    let tools = r["tools"].as_array().unwrap();
    let find = |n: &str| tools.iter().find(|t| t["name"] == n).cloned();
    let export = find("export").unwrap();
    assert_eq!(export["description"], EXPORT_DESCRIPTION);
    assert_eq!(
        export["inputSchema"]["properties"]["what"]["enum"],
        json!(["stems", "mix", "midi", "dawproject", "aaf", "other_daw"])
    );
    assert_eq!(
        export["inputSchema"]["properties"]["parent"]["maxLength"],
        1024
    );
    assert_eq!(
        export["inputSchema"]["properties"]["strips"]["maxLength"],
        512
    );
    assert_eq!(export["inputSchema"]["required"], json!(["what"]));
    let show = find("show_tracks").unwrap();
    assert_eq!(
        show["description"],
        "List the song's tracks and mixer strips, with their kinds, what each track plays, their colours and which ones Co-Producer added. Changes nothing."
    );
    assert_eq!(show["annotations"]["readOnlyHint"], true);
    assert!(find("marker_add").is_some());
    for n in [
        "modify_quantize_notes",
        "modify_transpose_notes",
        "modify_velocity_notes",
        "marker_rename",
        "marker_remove",
    ] {
        assert!(find(n).is_none(), "{n} is not a tool");
    }
    let change = find("change").unwrap()["description"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        change.contains(
            "quantizing, transposing or changing the velocity of notes, and renaming or removing a marker"
        ),
        "{change}"
    );
}

fn exported(files: usize, summary: Value) -> Answer {
    let written: Vec<String> = (0..files)
        .map(|i| format!("/x/Song \u{2014} Stems \u{2014} 2026-11-16/T{i}.wav"))
        .collect();
    Answer::Ok(json!({
        "doc": "d1",
        "folder": "/x/Song \u{2014} Stems \u{2014} 2026-11-16",
        "written": written,
        "summary": summary,
    }))
}

#[test]
fn export_reaches_the_app() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    app.script(Answer::Ok(json!({
        "doc": "d1",
        "folder": "/x/Song \u{2014} Stems \u{2014} 2026-11-16",
        "written": ["/x/\u{2026}/Kick.wav", "/x/\u{2026}/Bass.wav"],
        "summary": null,
    })));
    let r = m.call("export", json!({"what": "stems"}));
    assert!(!is_error(&r), "{r}");
    assert_eq!(
        text(&r),
        "Wrote 2 files in /x/Song \u{2014} Stems \u{2014} 2026-11-16:\n- /x/\u{2026}/Kick.wav\n- /x/\u{2026}/Bass.wav"
    );
    let seen = app.seen();
    assert!(
        matches!(&seen[..], [Command::CoProducerExport { what, parent: None, strips: None, .. }]
            if what.name() == "stems"),
        "{seen:?}"
    );
    // A summary adds a Report line.
    app.script(exported(1, json!("2 tracks, 0 problems")));
    let parent = fake_app::short_tmp("vzx");
    let r = m.call(
        "export",
        json!({"what": "dawproject", "parent": parent.path()}),
    );
    assert!(text(&r).ends_with("\nReport: 2 tracks, 0 problems"), "{r}");
    // Strips go through as given.
    let r = m.call("export", json!({"what": "stems", "strips": "3, 4"}));
    assert!(!is_error(&r), "{r}");
    assert!(
        matches!(app.seen().last(), Some(Command::CoProducerExport { strips: Some(s), .. }) if s == &vec![3, 4]),
        "{:?}",
        app.seen()
    );
    // An app failure is an error with its message.
    app.script(Answer::Err(ControlError::new(
        ErrorCode::Busy,
        "A job is running.",
    )));
    let r = m.call("export", json!({"what": "mix"}));
    assert!(is_error(&r), "{r}");
    assert!(text(&r).contains("A job is running."), "{r}");
}

fn doc_state(lanes: Value) -> Answer {
    Answer::Ok(json!({"doc": "d1", "title": "Song", "selected_seq": 1, "lanes": lanes}))
}

fn mixer_state(strips: Value) -> Answer {
    Answer::Ok(json!({"doc": "d1", "strips": strips}))
}

#[test]
fn show_tracks_lists_tracks_and_strips() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    app.script(doc_state(json!([
        {"id": 7, "name": "Keys", "kind": "instrument", "destination": "Lead Synth", "co_producer": false},
        {"id": 9, "name": "Pad", "kind": "audio", "destination": null, "co_producer": true},
        {"id": 11, "name": "Bass MIDI", "kind": "midi", "co_producer": false},
    ])));
    app.script(mixer_state(json!([
        {"id": 1, "name": "Keys", "kind_label": "Instrument", "colour": "blue", "co_producer": false},
        {"id": 2, "name": "Bus", "kind_label": "Bus", "colour": null, "co_producer": true},
    ])));
    let r = m.call("show_tracks", json!({}));
    assert!(!is_error(&r), "{r}");
    assert_eq!(
        text(&r),
        "Song: Song\nTracks:\n- Track 1, Keys: instrument, plays Lead Synth\n- Track 2, Pad: audio, no destination \u{2014} added by Co-Producer\n- Track 3, Bass MIDI: midi, no destination\nStrips:\n- Keys: Instrument, colour blue\n- Bus: Bus, colour none \u{2014} added by Co-Producer"
    );
    let seen = app.seen();
    assert!(
        matches!(
            &seen[..],
            [Command::StateGet { .. }, Command::StateGet { .. }]
        ),
        "{seen:?}"
    );
}

/// F12: each track's destination is in `structuredContent` too, a name
/// or null, and in the text.
#[test]
fn show_tracks_structure_has_each_destination() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    m.result(
        "initialize",
        json!({"protocolVersion": "2025-11-25", "capabilities": ui_caps(MIME)}),
    );
    app.script(doc_state(json!([
        {"id": 7, "name": "Keys", "kind": "instrument", "destination": "Lead Synth", "co_producer": false},
        {"id": 9, "name": "Pad", "kind": "audio", "destination": null, "co_producer": false},
        {"id": 11, "name": "Bass MIDI", "kind": "midi", "co_producer": false},
        {"id": 12, "name": "Pads", "kind": "midi", "destination": "d\u{202E}e", "co_producer": false},
    ])));
    app.script(mixer_state(json!([])));
    let r = m.call("show_tracks", json!({}));
    assert!(!is_error(&r), "{r}");
    let tracks = &r["structuredContent"]["tracks"];
    assert_eq!(tracks[0]["destination"], "Lead Synth");
    for i in [1, 2] {
        let track = tracks[i].as_object().unwrap();
        assert!(track["destination"].is_null(), "{track:?}");
    }
    assert_eq!(tracks[3]["destination"], "d\u{FFFD}e");
    let t = text(&r);
    assert!(
        t.contains("Track 1, Keys: instrument, plays Lead Synth"),
        "{t}"
    );
    assert!(
        t.contains("Track 3, Bass MIDI: midi, no destination"),
        "{t}"
    );
}

#[test]
fn long_lists_are_capped() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let lanes: Vec<Value> = (0..500)
        .map(
            |i| json!({"id": i + 1, "name": format!("T{i}"), "kind": "midi", "co_producer": false}),
        )
        .collect();
    app.script(doc_state(json!(lanes)));
    app.script(mixer_state(json!([])));
    let r = m.call("show_tracks", json!({}));
    let t = text(&r);
    assert_eq!(t.matches("\n- Track ").count(), 200, "{t}");
    assert!(t.contains("\n- and 300 more"), "{t}");
    app.script(exported(45, Value::Null));
    let r = m.call("export", json!({"what": "stems"}));
    let t = text(&r);
    assert!(t.starts_with("Wrote 45 files in "), "{t}");
    assert_eq!(t.matches("\n- /x/").count(), 40, "{t}");
    assert!(t.ends_with("\n- and 5 more"), "{t}");
}

#[test]
fn chore_tools_refuse_hostile_arguments() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    for (tool, args) in [
        ("export", json!({})),
        ("export", json!({"what": "selection"})),
        ("export", json!({"what": 5})),
        ("export", json!({"what": "stems", "extra": 1})),
        (
            "export",
            json!({"what": "stems", "parent": "x".repeat(70_000)}),
        ),
        ("export", json!({"what": "stems", "parent": "a\u{0}b"})),
        ("export", json!({"what": "stems", "parent": 3})),
        (
            "export",
            json!({"what": "stems", "strips": "x".repeat(70_000)}),
        ),
        ("export", json!({"what": "stems", "strips": "1,,2"})),
        ("export", json!({"what": "stems", "strips": [1]})),
        ("export", json!({"what": "mix", "window": 0})),
        ("show_tracks", json!({"extra": 1})),
        ("show_tracks", json!({"window": 1})),
    ] {
        let r = m.call(tool, args.clone());
        assert!(is_error(&r), "{tool} {args}: {r}");
    }
    m.ping_answers();
    assert!(app.seen().is_empty(), "no socket call: {:?}", app.seen());
}

#[test]
fn names_are_shown_safely() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    app.script(doc_state(json!([
        {"id": 1, "name": "a\u{202E}b", "kind": "audio", "co_producer": false},
        {"id": 2, "name": "x\n- Track 9, forged: audio", "kind": "audio", "co_producer": false},
        {"id": 3, "name": "Pads", "kind": "midi", "destination": "d\u{202E}e\n- Track 8, forged", "co_producer": false},
    ])));
    app.script(mixer_state(json!([
        {"id": 1, "name": "s\u{2028}t", "kind_label": "Bus", "colour": null, "co_producer": false},
    ])));
    let r = m.call("show_tracks", json!({}));
    let t = text(&r);
    assert!(t.contains("Track 1, a\u{FFFD}b: audio"), "{t}");
    assert!(t.contains("s\u{FFFD}t: Bus"), "{t}");
    assert!(!t.contains("\n- Track 9"), "{t}");
    assert!(!t.contains("\n- Track 8"), "{t}");
    assert!(t.contains("plays d\u{FFFD}e"), "{t}");
}

#[test]
fn export_refuses_when_the_front_song_changed() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    app.script(Answer::Ok(json!({"doc": "d1", "begun": "x"})));
    app.script(notes_answer("n\n"));
    assert!(!is_error(&m.call("begin_request", json!({"name": "x"}))));
    app.script(Answer::Ok(json!({"doc": "d2", "request": null})));
    let r = m.call("export", json!({"what": "stems"}));
    assert!(is_error(&r), "{r}");
    assert!(
        !app.seen()
            .iter()
            .any(|c| matches!(c, Command::CoProducerExport { .. })),
        "{:?}",
        app.seen()
    );
}

// --- MCP Apps views (plan 8c Task 6, Ruling 7) ---

use vizdaw_mcp::views::{EXTENSION, MIME, VIEWS};

fn ui_caps(mime: &str) -> Value {
    json!({"extensions": {EXTENSION: {"mimeTypes": [mime]}}})
}

/// The 2026-07-28 params, with `caps` as the request's client capabilities.
fn modern_with(caps: Value, extra: Value) -> Value {
    let mut p = json!({"_meta": {
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": caps,
    }});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    p
}

/// What a client sees of views in one era: the server's capabilities, the
/// three tools' `_meta`, the `ui://` resources, and each view tool's
/// result (with its text kept apart).
struct Seen {
    extension: Option<Value>,
    tool_meta: Vec<Value>,
    ui_resources: Vec<Value>,
    results: Vec<Value>,
}

fn look(m: &mut Mcp, app: &FakeApp, wrap: &dyn Fn(Value) -> Value, caps: Value) -> Seen {
    let extension = caps["capabilities"]["extensions"].get(EXTENSION).cloned();
    let tools = m.result("tools/list", wrap(json!({})));
    let tool_meta = VIEWS
        .iter()
        .map(|(_, tool)| {
            let t = tools["tools"]
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["name"] == *tool)
                .unwrap_or_else(|| panic!("{tool}"));
            t.get("_meta").cloned().unwrap_or(Value::Null)
        })
        .collect();
    let res = m.result("resources/list", wrap(json!({})));
    let ui_resources = res["resources"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["uri"].as_str().unwrap().starts_with("ui://"))
        .cloned()
        .collect();
    let mut results = Vec::new();
    for (name, args) in [
        ("change", json!({"commands": [{"id": "edit.undo"}]})),
        ("show_tracks", json!({})),
        ("export", json!({"what": "stems"})),
    ] {
        if name == "show_tracks" {
            app.script(doc_state(json!([
                {"id": 7, "name": "Keys", "kind": "instrument", "co_producer": false},
            ])));
            app.script(mixer_state(json!([])));
        }
        let r = m.result("tools/call", wrap(json!({"name": name, "arguments": args})));
        assert!(!is_error(&r), "{name}: {r}");
        results.push(r);
    }
    Seen {
        extension,
        tool_meta,
        ui_resources,
        results,
    }
}

fn assert_views(s: &Seen) {
    assert_eq!(s.extension, Some(json!({})));
    for ((uri, tool), meta) in VIEWS.iter().zip(&s.tool_meta) {
        assert_eq!(meta["ui"]["resourceUri"], *uri, "{tool}");
    }
    let uris: Vec<&str> = s
        .ui_resources
        .iter()
        .map(|r| r["uri"].as_str().unwrap())
        .collect();
    assert_eq!(uris, VIEWS.iter().map(|v| v.0).collect::<Vec<_>>());
    for r in &s.ui_resources {
        assert_eq!(r["mimeType"], MIME, "{r}");
    }
    for (r, view) in s.results.iter().zip(["change", "tracks", "export"]) {
        assert_eq!(r["structuredContent"]["view"], view, "{r}");
    }
}

fn assert_no_views(s: &Seen, with: &Seen) {
    assert_eq!(s.extension, None);
    assert!(s.tool_meta.iter().all(Value::is_null), "{:?}", s.tool_meta);
    assert!(s.ui_resources.is_empty(), "{:?}", s.ui_resources);
    for (r, w) in s.results.iter().zip(&with.results) {
        assert!(r.get("structuredContent").is_none(), "{r}");
        assert_eq!(text(r), text(w), "the text is the same");
        assert_eq!(r["content"], w["content"]);
    }
}

#[test]
fn views_only_for_hosts_that_ask() {
    let legacy = |version: &str, caps: Value| {
        let d = support_dir();
        let app = FakeApp::start(d.path());
        let mut m = Mcp::spawn(d.path());
        let init = m.result(
            "initialize",
            json!({"protocolVersion": version, "capabilities": caps}),
        );
        let s = look(
            &mut m,
            &app,
            &|p| p,
            json!({"capabilities": init["capabilities"]}),
        );
        m.ping_answers();
        s
    };
    let with = legacy("2025-11-25", ui_caps(MIME));
    assert_views(&with);
    assert_no_views(&legacy("2025-11-25", json!({})), &with);
    assert_no_views(&legacy("2025-11-25", ui_caps("text/html")), &with);
    assert_no_views(&legacy("2025-03-26", ui_caps(MIME)), &with);

    let modern_era = |caps: Value| {
        let d = support_dir();
        let app = FakeApp::start(d.path());
        let mut m = Mcp::spawn(d.path());
        let wrap = |p: Value| modern_with(caps.clone(), p);
        let discover = m.result("server/discover", wrap(json!({})));
        let s = look(&mut m, &app, &wrap, discover);
        m.ping_answers();
        s
    };
    let with_modern = modern_era(ui_caps(MIME));
    assert_views(&with_modern);
    assert_no_views(&modern_era(json!({})), &with_modern);
    assert_no_views(&modern_era(ui_caps("text/html")), &with_modern);
    for (a, b) in with.results.iter().zip(&with_modern.results) {
        assert_eq!(a["structuredContent"], b["structuredContent"]);
    }
}

#[test]
fn views_are_served() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    for (uri, _) in VIEWS {
        let r = m.result("resources/read", json!({"uri": uri}));
        let c = r["contents"].as_array().unwrap();
        assert_eq!(c.len(), 1, "{r}");
        let c = &c[0];
        assert_eq!(c["uri"], *uri);
        assert_eq!(c["mimeType"], MIME);
        assert_eq!(c["_meta"]["ui"]["prefersBorder"], true);
        assert!(c["_meta"]["ui"].get("csp").is_none(), "{c}");
        let html = c["text"].as_str().unwrap();
        assert!(html.starts_with("<!DOCTYPE html>"), "{uri}");
        assert!(!html.contains("<!--"), "{uri}: no marker left");
        assert!(
            html.contains("ui/notifications/tool-result"),
            "{uri}: bridge in place"
        );
        assert_eq!(Some(html.to_string()), vizdaw_mcp::views::html(uri));
    }
    assert!(app.seen().is_empty(), "a view holds no song data");
    assert_eq!(
        m.error_code("resources/read", json!({"uri": "ui://vizdaw/nope"})),
        -32002
    );
    assert_eq!(vizdaw_mcp::views::html("ui://vizdaw/nope"), None);
    m.ping_answers();
}

fn view_sources() -> Vec<(String, String)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("views");
    [
        "bridge.js",
        "change.html",
        "tracks.html",
        "export.html",
        "mixer.html",
        "automation.html",
    ]
    .iter()
    .map(|f| (f.to_string(), std::fs::read_to_string(dir.join(f)).unwrap()))
    .collect()
}

#[test]
fn views_draw_names_as_text() {
    for (f, s) in view_sources() {
        for bad in [
            "innerHTML",
            "outerHTML",
            "insertAdjacentHTML",
            "document.write",
            "eval(",
            "new Function",
            "http:",
            "https:",
            "src=",
            "<link",
        ] {
            assert!(!s.contains(bad), "{f} holds {bad}");
        }
        assert!(s.contains("textContent"), "{f}");
    }
    // Hostile names reach a view only as escaped JSON values.
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    m.result(
        "initialize",
        json!({"protocolVersion": "2025-11-25", "capabilities": ui_caps(MIME)}),
    );
    let hostile = [
        "<script>alert(1)</script>",
        "<img src=x onerror=alert(1)>",
        "\"quoted\" 'name'",
        "a\u{202E}b\u{2066}c",
    ];
    let lanes: Vec<Value> = hostile
        .iter()
        .enumerate()
        .map(|(i, n)| json!({"id": i + 1, "name": n, "kind": "audio", "co_producer": true}))
        .collect();
    app.script(Answer::Ok(
        json!({"doc": "d1", "title": "</script><script>x()</script>", "selected_seq": 1, "lanes": lanes}),
    ));
    app.script(mixer_state(json!([
        {"id": 1, "name": "<b>bold</b>", "kind_label": "Bus", "colour": "red;background:url(x)", "co_producer": false},
    ])));
    let r = m.call("show_tracks", json!({}));
    let sc = &r["structuredContent"];
    assert_eq!(sc["title"], "</script><script>x()</script>");
    assert_eq!(sc["tracks"][0]["name"], hostile[0]);
    assert_eq!(sc["tracks"][1]["name"], hostile[1]);
    assert_eq!(sc["tracks"][2]["name"], hostile[2]);
    assert_eq!(sc["tracks"][3]["name"], "a\u{FFFD}b\u{FFFD}c");
    assert_eq!(sc["strips"][0]["name"], "<b>bold</b>");
    for track in sc["tracks"].as_array().unwrap() {
        assert!(track.as_object().unwrap().contains_key("destination"));
    }
    // The page served is the same whatever the song holds.
    for (uri, _) in VIEWS {
        let html = m.result("resources/read", json!({"uri": uri}))["contents"][0]["text"].clone();
        let html = html.as_str().unwrap();
        assert!(
            !html.contains("alert(1)") && !html.contains("bold"),
            "{uri}"
        );
    }
}

#[test]
fn views_speak_the_extension() {
    let sources: std::collections::HashMap<String, String> = view_sources().into_iter().collect();
    for m in [
        "\"ui/initialize\"",
        "\"ui/notifications/initialized\"",
        "\"ui/notifications/tool-result\"",
    ] {
        assert!(sources["bridge.js"].contains(m), "{m}");
    }
    assert!(sources["export.html"].contains("\"ui/open-link\""));
    assert!(sources["export.html"].contains("Open it in Finder: "));
    assert!(
        sources["bridge.js"].contains("hostContext"),
        "the views follow the host's theme"
    );
    for f in ["change.html", "tracks.html", "export.html"] {
        assert!(sources[f].contains("<!--BRIDGE-->"), "{f}");
    }
}

#[test]
fn change_view_states() {
    let state = |r: &Value| r["structuredContent"]["state"].clone();
    // The token fallback.
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    m.result(
        "initialize",
        json!({"protocolVersion": "2025-11-25", "capabilities": ui_caps(MIME)}),
    );
    let r = m.call("change", json!({"commands": two_changes()}));
    assert_eq!(state(&r), "ask_in_chat", "{r}");
    let token = preview_token(1);
    assert!(text(&r).contains(&token));
    let rest = {
        let mut r = r.clone();
        r.as_object_mut().unwrap().remove("content");
        r.to_string()
    };
    assert!(
        !rest.contains(&token),
        "the token is only in the text: {rest}"
    );
    assert_eq!(
        r["structuredContent"]["items"],
        json!([
            {"thing": "Track 2, Vox", "change": "deleted", "composers_work": true},
            {"thing": "Track 3, Bass", "change": "renamed to \"Low\"", "composers_work": true},
        ])
    );
    // No yes needed.
    let r = m.call("change", json!({"commands": [{"id": "edit.undo"}]}));
    assert_eq!(state(&r), "applied_without_asking", "{r}");
    assert_eq!(r["structuredContent"]["undo_label"], "Co-Producer: Tidy Up");
    drop(m);
    drop(app);

    // Elicitation: a yes, then a no.
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let mut caps = ui_caps(MIME);
    caps["elicitation"] = json!({});
    m.result(
        "initialize",
        json!({"protocolVersion": "2025-11-25", "capabilities": caps}),
    );
    let e = m.ask("y", &two_changes());
    m.answer(&e, json!({"action": "accept", "content": {"allow": true}}));
    let r = m.reply_to("y");
    assert_eq!(state(&r), "applied", "{r}");
    assert_eq!(r["structuredContent"]["items"][0]["thing"], "Track 2, Vox");
    let e = m.ask("n", &two_changes());
    m.answer(&e, json!({"action": "decline"}));
    let r = m.reply_to("n");
    assert_eq!(state(&r), "said_no", "{r}");
    assert_eq!(text(&r), SAID_NO);
    assert_eq!(app.applies().len(), 1);

    // The 2026-07-28 retry.
    let mut caps = ui_caps(MIME);
    caps["elicitation"] = json!({});
    let ask = |m: &mut Mcp| {
        let r = m.result(
            "tools/call",
            modern_with(
                caps.clone(),
                json!({"name": "change", "arguments": {"commands": two_changes()}}),
            ),
        );
        r["requestState"].as_str().unwrap().to_string()
    };
    for (answer, want) in [
        (
            json!({"action": "accept", "content": {"allow": true}}),
            "applied",
        ),
        (json!({"action": "decline"}), "said_no"),
    ] {
        let key = ask(&mut m);
        let r = m.result(
            "tools/call",
            modern_with(
                caps.clone(),
                json!({"name": "change", "arguments": {"commands": two_changes()},
                    "inputResponses": {"yes": answer}, "requestState": key}),
            ),
        );
        assert_eq!(state(&r), want, "{r}");
    }
}

// --- Plug-in tools and the mixer (plan 8d Task 6, Ruling 5) ---

const PLUGINS_HEAD: &str = "Plug-ins you may use (pass the first part as plugin):";
const NOT_RUNNING: &str = "The plug-in in slot 7 is not running yet, so its parameters are not known. Try again in a moment.";

fn tool_named(m: &mut Mcp, name: &str) -> Value {
    let tools = m.result("tools/list", json!({}));
    tools["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == name)
        .cloned()
        .unwrap_or(Value::Null)
}

#[test]
fn plugin_tools_are_listed() {
    let d = support_dir();
    let _app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let list = tool_named(&mut m, "list_plugins");
    assert_eq!(
        list["description"],
        "List the plug-ins Co-Producer may use: VizDAW's built-in effects first (builtin:<id>, such as builtin:compressor, each with its category: eq, dynamics, reverb, delay, modulation, distortion or utility; they need no install and sound the same on every system), then the built-ins multi-q (the EQ) and built-in-synth, then the installed instruments and effects the composer has not turned off in the Plugin Manager. Pass a line's first part as plugin to mixer.add_insert, mixer.set_eq, track_new_plugin_instrument or track.set_instrument (builtin:<id> is an effect only). Changes nothing."
    );
    assert_eq!(list["annotations"]["readOnlyHint"], true);
    assert_eq!(
        list["inputSchema"]["properties"]["kind"]["enum"],
        json!(["instrument", "effect"])
    );
    let params = tool_named(&mut m, "plugin_params");
    assert_eq!(
        params["description"],
        "List a loaded plug-in's parameters with their current values and ranges, for mixer.set_param; a built-in effect's values also as text (dB, Hz, value names), the ones it only reports (such as Gain Reduction), its factory presets, and the composer's own presets for any plug-in, both for mixer.load_preset. Slots are in show_mixer. Changes nothing."
    );
    assert_eq!(params["annotations"]["readOnlyHint"], true);
    assert_eq!(
        params["inputSchema"]["properties"]["slot"]["type"],
        "integer"
    );
    assert_eq!(params["inputSchema"]["properties"]["slot"]["minimum"], 1);
    assert_eq!(params["inputSchema"]["required"], json!(["slot"]));
    let show = tool_named(&mut m, "show_mixer");
    assert_eq!(
        show["description"],
        "Show the mixer: every strip with its ID, volume, pan, mute and solo, where it goes, its EQ, inserts (with slot IDs) and sends, which strips Co-Producer added, what the loops of each looper are and do, and how loud the mix has been since the last Play (LUFS and true peak). Changes nothing."
    );
    assert_eq!(show["annotations"]["readOnlyHint"], true);
    assert_eq!(show["inputSchema"]["properties"], json!({}));
    let inst = tool_named(&mut m, "track_new_plugin_instrument");
    assert_eq!(
        inst["inputSchema"]["properties"]["plugin"]["maxLength"],
        512
    );
    let bus = tool_named(&mut m, "mixer_new_bus");
    assert!(!bus.is_null());
    assert!(bus["inputSchema"]["properties"].get("strip").is_none());
    let tools = m.result("tools/list", json!({}));
    let names: Vec<&str> = tools["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    for n in [
        "mixer_set_output",
        "mixer_add_send",
        "mixer_set_send",
        "mixer_remove_send",
        "mixer_add_insert",
        "mixer_remove_insert",
        "mixer_set_eq",
        "mixer_set_gain",
        "mixer_set_pan",
        "mixer_set_mute",
        "mixer_set_solo",
        "mixer_set_param",
        "mixer_remove_bus",
        "mixer_remove_strip",
    ] {
        assert!(!names.contains(&n), "{n} is not a tool");
    }
    let change = tool_named(&mut m, "change")["description"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        change.contains(
            "mixer changes: routing a strip to a bus, adding or changing a send or insert, setting an EQ, the volume, pan, mute, solo or a plug-in parameter, loading a preset (mixer.load_preset, with a name from plugin_params; from \"yours\" for the composer's own), renaming or deleting one of the composer's own presets (mixer.rename_preset, which needs the preset and its new name, and mixer.delete_preset, which needs the preset; these always ask), and removing a send, insert or bus. Make new buses first with mixer_new_bus and read their IDs with show_mixer; mixer changes on Co-Producer's own buses apply without asking."
        ),
        "{change}"
    );
}

const PLUGINS_NOT_USABLE: &str = "Installed but not usable now (do not pass these):";

fn plugin_row(plugin: &str, name: &str, maker: &str, format: &str, kind: &str) -> Value {
    json!({"plugin": plugin, "name": name, "maker": maker, "format": format, "kind": kind, "version": "1"})
}

#[test]
fn plugins_reach_the_app() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    app.script(Answer::Ok(json!({"plugins": [
        plugin_row("multi-q", "Multi-Q", "VizDAW", "built_in", "effect"),
        plugin_row("clap:vizdaw.test.gain", "Test Gain", "Acme", "clap", "effect"),
        plugin_row("au:aufx/gain/Acme", "Plain", "", "au", "effect"),
    ], "truncated": false})));
    let r = m.call("list_plugins", json!({"kind": "effect"}));
    assert!(!is_error(&r), "{r}");
    assert_eq!(
        app.seen(),
        vec![Command::CoProducerPlugins {
            kind: Some(core_control::request::PluginKindArg::Effect)
        }]
    );
    let t = text(&r);
    assert_eq!(t.lines().next().unwrap(), PLUGINS_HEAD);
    assert!(t.contains("\n- multi-q: Multi-Q, built in, effect"), "{t}");
    assert!(
        t.contains("\n- clap:vizdaw.test.gain: Test Gain by Acme, effect"),
        "{t}"
    );
    assert!(t.contains("\n- au:aufx/gain/Acme: Plain, effect"), "{t}");
    assert!(!t.contains("Plain by"), "{t}");
}

/// Gap slice Task 19 (M5): each row's status words, blocklisted and
/// usable reach Co-Producer in `list_plugins`' text; the ones it may not
/// use are listed apart, with why.
#[test]
fn plugin_status_reaches_co_producer() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let with = |plugin: &str, name: &str, status: &str, blocklisted: bool, usable: bool| {
        let mut r = plugin_row(plugin, name, "Maker", "au", "effect");
        r["status"] = json!(status);
        r["blocklisted"] = json!(blocklisted);
        r["usable"] = json!(usable);
        r
    };
    app.script(Answer::Ok(json!({"plugins": [
        with("au:aufx/PlgA/Test", "plug-in A", "ok", false, true),
        with("au:aufx/PlgB/Test", "plug-in B", "not scanned", false, true),
        with("au:aufx/PlgC/Test", "plug-in C", "failed", true, false),
        with("au:aufx/PlgD/Test", "plug-in D", "disabled", false, false),
        with("au:aufx/PlgE/Test", "plug-in E", "missing", false, false),
        with("au:aufx/PlgF/Test", "plug-in F", "ok", false, false),
    ], "truncated": false})));
    let r = m.call("list_plugins", json!({}));
    assert!(!is_error(&r), "{r}");
    assert_eq!(app.seen(), vec![Command::CoProducerPlugins { kind: None }]);
    let t = text(&r);
    let (usable, not) = t
        .split_once(PLUGINS_NOT_USABLE)
        .unwrap_or_else(|| panic!("{t}"));
    assert_eq!(
        usable,
        format!(
            "{PLUGINS_HEAD}\n- au:aufx/PlgA/Test: plug-in A by Maker, effect\n- au:aufx/PlgB/Test: plug-in B by Maker, effect, not scanned yet (checked when first used)\n"
        )
    );
    assert_eq!(
        not,
        "\n- au:aufx/PlgC/Test: plug-in C by Maker, effect, its scan failed, blocklisted\n- au:aufx/PlgD/Test: plug-in D by Maker, effect, turned off in the Plugin Manager\n- au:aufx/PlgE/Test: plug-in E by Maker, effect, missing\n- au:aufx/PlgF/Test: plug-in F by Maker, effect, its format is switched off in Settings"
    );
}

fn param_row(id: u64, name: &str, value: f64, stepped: bool) -> Value {
    json!({"id": id, "name": name, "module": "", "min": 0.0, "max": 1.0, "default": 0.0,
        "value": value, "stepped": stepped, "automatable": true})
}

#[test]
fn params_reach_the_app() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    app.script(Answer::Ok(json!({"doc": "d1", "slot": 7, "plugin": "clap:vizdaw.test.gain",
        "running": true, "params": [param_row(3, "Gain", 0.5, false), param_row(4, "Mode", 1.0, true)]})));
    let r = m.call("plugin_params", json!({"slot": 7}));
    assert!(!is_error(&r), "{r}");
    assert!(matches!(
        app.seen().as_slice(),
        [Command::CoProducerParams { slot: 7, .. }]
    ));
    let t = text(&r);
    assert!(t.starts_with("Slot 7, clap:vizdaw.test.gain:"), "{t}");
    assert!(t.contains("\n- 3: Gain = 0.5 (0 to 1)\n"), "{t}");
    assert!(t.ends_with("\n- 4: Mode = 1 (0 to 1, whole values)"), "{t}");
    app.script(Answer::Ok(
        json!({"doc": "d1", "slot": 7, "plugin": "multi-q",
        "running": false, "params": []}),
    ));
    let r = m.call("plugin_params", json!({"slot": 7}));
    assert!(!is_error(&r), "{r}");
    assert_eq!(text(&r), NOT_RUNNING);
}

fn strip_row(id: u64, name: &str, kind: &str, extra: Value) -> Value {
    let mut s = json!({"id": id, "name": name, "kind_label": kind, "colour": null,
        "co_producer": false, "gain_db": 0.0, "pan": 0.0, "mute": false, "solo": false,
        "output": null, "output_name": "Master", "eq": null, "inserts": [], "sends": []});
    for (k, v) in extra.as_object().unwrap() {
        s[k] = v.clone();
    }
    s
}

#[test]
fn show_mixer_lists_strips() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    app.script(mixer_state(json!([
        strip_row(
            1,
            "Master",
            "Master",
            json!({"output": null, "output_name": null})
        ),
        strip_row(
            2,
            "Kick",
            "Audio",
            json!({
                "gain_db": -6.0, "output": 9, "output_name": "Drums (Co-Producer)",
                "eq": {"slot": 4, "name": "Multi-Q", "plugin": "multi-q", "bypass": false},
            })
        ),
        strip_row(
            9,
            "Drums (Co-Producer)",
            "Bus",
            json!({"co_producer": true,
                "mute": true, "solo": true, "pan": -0.3,
                "inserts": [{"slot": 5, "name": "Comp", "plugin": "clap:x", "bypass": false}],
                "sends": [{"target": 2, "level_db": -12.5, "pre_fader": true, "enabled": false}],
            })
        ),
    ])));
    let r = m.call("show_mixer", json!({}));
    assert!(!is_error(&r), "{r}");
    assert!(matches!(app.seen().as_slice(), [Command::StateGet { .. }]));
    let t = text(&r);
    assert!(t.starts_with("Mixer:"), "{t}");
    assert!(!t.contains("LUFS"), "nothing played: {t}");
    assert!(
        t.contains("\n- [2] Kick (Audio): volume \u{2212}6.0 dB, pan centre, to Drums (Co-Producer); EQ Multi-Q; inserts none; sends none\n"),
        "{t}"
    );
    let bus = t.lines().find(|l| l.starts_with("- [9]")).unwrap();
    assert!(bus.ends_with(" \u{2014} added by Co-Producer"), "{bus}");
    assert!(bus.contains("pan 30% left, muted, soloed"), "{bus}");
    assert!(bus.contains("inserts slot 5 Comp"), "{bus}");
    assert!(bus.contains("sends Kick \u{2212}12.5 dB pre off"), "{bus}");
    // Master has no output name.
    let master = t.lines().find(|l| l.starts_with("- [1]")).unwrap();
    assert!(
        !master.contains("to null") && !master.contains("None"),
        "{master}"
    );
}

/// A line for each loop: what it does, and what it is.
#[test]
fn show_mixer_tells_what_the_loops_do() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let one = json!({
        "loop": 1, "state": "playing", "layers": 2, "undone_layers": 1,
        "length": {"unit": "bars", "count": 0, "recorded_beats": 16},
        "level_db": "-3.0", "reverse": true, "half": true, "files_missing": true,
        "output": {"to": "bus", "bus": 5, "name": "Echo\n- [9] Fake"},
    });
    let two = json!({
        "loop": 2, "state": "empty", "layers": 0, "undone_layers": 0,
        "length": {"unit": "free", "count": 0, "recorded_beats": null},
        "level_db": "0.0", "reverse": false, "half": false,
        "output": {"to": "channel"},
    });
    let looper = json!({
        "slot": 7, "strip": "Master\n- [9] Fake", "active": true, "take_turns": false,
        "stop_at": "now", "with_song": true, "loops": [one, two],
    });
    let strips = json!([strip_row(1, "Master", "Master", json!({}))]);
    let Answer::Ok(mut state) = mixer_state(strips) else {
        panic!("a state");
    };
    state["loopers"] = json!([looper]);
    app.script(Answer::Ok(state));
    let t = text(&m.call("show_mixer", json!({})));
    let lines: Vec<&str> = t.lines().filter(|l| l.contains("Loop ")).collect();
    assert_eq!(lines.len(), 2, "{t}");
    assert!(lines[0].starts_with("- looper slot 7 ("), "{t}");
    assert!(
        lines[0].contains(
            ", last used, Loop 1: playing, 2 layers, 1 undone, 16 beats, \u{2212}3.0 dB, output Echo"
        ),
        "{t}"
    );
    assert!(
        lines[0].ends_with(", reversed, half speed, a file is missing"),
        "{t}"
    );
    assert!(lines[1].ends_with(", Loop 2: empty"), "{t}");
    assert!(!t.contains("\n- [9]"), "a name makes no line: {t}");
}

#[test]
fn long_mixers_are_capped() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let strips: Vec<Value> = (0..500)
        .map(|i| strip_row(i + 1, &format!("S{i}"), "Audio", json!({})))
        .collect();
    app.script(mixer_state(json!(strips)));
    let t = text(&m.call("show_mixer", json!({})));
    assert_eq!(t.matches("\n- [").count(), 200, "{t}");
    assert!(t.ends_with("\n- and 300 more"), "{t}");
    let rows: Vec<Value> = (0..300)
        .map(|i| plugin_row(&format!("clap:p{i}"), "P", "M", "clap", "effect"))
        .collect();
    app.script(Answer::Ok(json!({"plugins": rows, "truncated": false})));
    let t = text(&m.call("list_plugins", json!({})));
    assert_eq!(t.matches("\n- clap:").count(), 200, "{t}");
    assert!(
        t.ends_with("\n- and 100 more; pass kind to narrow the list"),
        "{t}"
    );
}

#[test]
fn plugin_tools_refuse_hostile_arguments() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    for (tool, args) in [
        ("list_plugins", json!({"kind": "synth"})),
        ("list_plugins", json!({"kind": 3})),
        ("list_plugins", json!({"extra": 1})),
        ("list_plugins", json!({"window": 1})),
        ("plugin_params", json!({})),
        ("plugin_params", json!({"slot": 0})),
        ("plugin_params", json!({"slot": "7"})),
        ("plugin_params", json!({"slot": 1.5})),
        ("plugin_params", json!({"slot": 7, "extra": 1})),
        ("plugin_params", json!({"slot": 7, "window": 0})),
        ("show_mixer", json!({"extra": 1})),
        ("show_mixer", json!({"window": 1})),
        ("mixer_new_bus", json!({"strip": 2})),
        (
            "track_new_plugin_instrument",
            json!({"plugin": "x".repeat(70_000)}),
        ),
        (
            "track_new_plugin_instrument",
            json!({"plugin": "x".repeat(513)}),
        ),
    ] {
        let r = m.call(tool, args.clone());
        assert!(is_error(&r), "{tool} {args}: {r}");
    }
    m.ping_answers();
    assert!(app.seen().is_empty(), "no socket call: {:?}", app.seen());
}

#[test]
fn mixer_names_are_shown_safely() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    m.result(
        "initialize",
        json!({"protocolVersion": "2025-11-25", "capabilities": ui_caps(MIME)}),
    );
    app.script(mixer_state(json!([strip_row(
        1,
        "a\u{202E}b",
        "Audio",
        json!({
            "inserts": [{"slot": 3, "name": "x\u{2028}y", "plugin": "clap:z", "bypass": false}],
        })
    ),])));
    let r = m.call("show_mixer", json!({}));
    let t = text(&r);
    assert!(t.contains("a\u{FFFD}b (Audio)"), "{t}");
    assert!(t.contains("x\u{FFFD}y"), "{t}");
    let sc = &r["structuredContent"];
    assert_eq!(sc["view"], "mixer");
    assert_eq!(sc["strips"][0]["name"], "a\u{FFFD}b");
    assert_eq!(sc["strips"][0]["inserts"][0]["name"], "x\u{FFFD}y");
    assert_eq!(sc["strips"][0]["output_name"], "Master");
    app.script(mixer_state(json!([strip_row(
        1,
        "Master",
        "Master",
        json!({"output_name": null})
    ),])));
    let r = m.call("show_mixer", json!({}));
    assert!(r["structuredContent"]["strips"][0]["output_name"].is_null());
}

#[test]
fn the_mixer_view_only_for_hosts_that_ask() {
    let run = |version: &str, caps: Value| {
        let d = support_dir();
        let app = FakeApp::start(d.path());
        let mut m = Mcp::spawn(d.path());
        let init = m.result(
            "initialize",
            json!({"protocolVersion": version, "capabilities": caps}),
        );
        let tools = m.result("tools/list", json!({}));
        let show = tools["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == "show_mixer")
            .unwrap()
            .clone();
        let res = m.result("resources/list", json!({}));
        let listed = res["resources"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["uri"] == "ui://vizdaw/mixer");
        app.script(mixer_state(json!([strip_row(
            2,
            "Kick",
            "Audio",
            json!({})
        )])));
        let r = m.call("show_mixer", json!({}));
        let _ = init;
        (show, listed, r)
    };
    let (show, listed, with) = run("2025-11-25", ui_caps(MIME));
    assert_eq!(show["_meta"]["ui"]["resourceUri"], "ui://vizdaw/mixer");
    assert!(listed);
    assert_eq!(with["structuredContent"]["view"], "mixer");
    for (version, caps) in [
        ("2025-11-25", json!({})),
        ("2025-11-25", ui_caps("text/html")),
        ("2025-03-26", ui_caps(MIME)),
    ] {
        let (show, listed, r) = run(version, caps);
        assert!(show.get("_meta").is_none(), "{show}");
        assert!(!listed);
        assert!(r.get("structuredContent").is_none(), "{r}");
        assert_eq!(r["content"], with["content"]);
    }
}

#[test]
fn mixer_view_draws_names_as_text() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("views");
    let s = std::fs::read_to_string(dir.join("mixer.html")).unwrap();
    for bad in [
        "innerHTML",
        "outerHTML",
        "insertAdjacentHTML",
        "document.write",
        "eval(",
        "new Function",
        "http:",
        "https:",
        "src=",
        "<link",
    ] {
        assert!(!s.contains(bad), "mixer.html holds {bad}");
    }
    assert!(s.contains("textContent"));
    assert!(s.contains("<!--BRIDGE-->"));
    let d = support_dir();
    let _app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let r = m.result("resources/read", json!({"uri": "ui://vizdaw/mixer"}));
    let html = r["contents"][0]["text"].as_str().unwrap();
    assert!(html.starts_with("<!DOCTYPE html>"));
    assert!(!html.contains("<!--"));
}

// --- Creative tools, recipes and prompts (plan 8e Task 6, Rulings 6 and 7) ---

const STARTER_DESCRIPTION: &str = "Make a new untitled song set up in a style: tempo, meter, section markers, instrument and audio tracks, buses, effects, outputs and sends. It writes no notes or beats. Use plug-ins from list_plugins; an instrument or effect that is not usable falls back to the Built-in Synth or Channel EQ, and the answer says which. Pass window from the answer to later tools to work in the new song. Read the starter_project recipe first.";
const NOTES_DESCRIPTION: &str = "Read a track's notes, and with kinds its controllers, as start:pitch:length:velocity, in ticks at 15360 per quarter note. Changes nothing.";
const AUTOMATION_DESCRIPTION: &str = "Show the automation curve you plan to write over the one that is there now, before writing it with automation.write through change. Values are in the target's own units: dB for fader, send and vca, percent for pan (negative is left), 0 or 1 for mute and solo, and the plug-in's own range for a param. Changes nothing.";
const RECIPES_DESCRIPTION: &str = "Read Co-Producer's recipes for creative help: starter projects, mixing drums, a shared reverb, parallel compression, delay into reverb, automation moves, synths for imported stems and coaching on where the composer's time goes. Call it with no name for the list, then with a name for its steps, before you start. Changes nothing.";
const CHANGE_ADDED: &str = "creative writes: automation points with automation.write, the curve shape of points already written with automation.set_shape, and fewer points on the same curve with automation.thin. On Co-Producer's own tracks and buses these apply without asking.";
const CREATIVE_INSTRUCTIONS: &str = "For creative help (a starter project, mixing, automation), read the matching recipe with the recipes tool first. Co-Producer can write, move and delete notes and controllers through the change tool: read them first with read_midi_notes, and expect the composer's yes before anything on their tracks changes or anything is deleted.";
const RECIPE_NAMES: [&str; 9] = [
    "starter_project",
    "mix_drums",
    "shared_reverb",
    "parallel_compression",
    "master_limiter",
    "delay_into_reverb",
    "automation_moves",
    "stems_synths",
    "coaching",
];
const NO_FITTING: &str = "If list_plugins has no fitting third-party effect, use VizDAW's built-in one (builtin:\u{2026}) and say so.";

fn starter_spec() -> Value {
    json!({
        "title": "Synthwave",
        "tempo": "118",
        "meter": "4/4",
        "markers": [{"bar": 1, "name": "Intro"}, {"bar": 9, "name": "Verse"}],
        "buses": [{"name": "Reverb", "effects": ["multi-q"]}],
        "tracks": [
            {"name": "Drums", "kind": "instrument", "sends": [{"bus": "Reverb", "level_db": "-12"}]},
            {"name": "Vox", "kind": "audio", "output": "Reverb"},
        ],
    })
}

fn starter_answer(track: &str) -> Answer {
    Answer::Ok(json!({
        "doc": "d9", "window": 4, "title": "Synthwave", "undo_label": "Co-Producer: Start Synthwave",
        "tracks": [{"name": track, "plays": "Built-in Synth"}, {"name": "Vox", "plays": "audio"}],
        "buses": [{"name": "Reverb", "effects": ["Multi-Q", "Echo"]}, {"name": "Delay", "effects": []}],
        "lines": [
            "Drums: No instrument clap:x is installed; it plays the Built-in Synth instead.",
            "Pad: shares its strip with Drums; its effects, output and sends are left out.",
            "Tracks on the Built-in Synth share its one sound for now.",
        ],
    }))
}

fn notes_answer_of(name: &str, n: usize, truncated: bool) -> Answer {
    let notes: Vec<Value> = (0..n)
        .map(|i| json!([i * 3840, 60 + (i % 12), 3840, 100]))
        .collect();
    Answer::Ok(json!({
        "doc": "d1", "seq": 1, "lane": 2, "name": name, "notes": notes, "truncated": truncated,
    }))
}

fn curve_of(name: &str, n: usize, truncated: bool) -> Answer {
    let points: Vec<Value> = (0..n).map(|i| json!([i * 10, -6.0])).collect();
    Answer::Ok(json!({
        "doc": "d1", "target": "fader:3", "target_name": name, "unit": "dB",
        "min": -144.0, "max": 12.0, "start_bar": 1, "end_bar": 2,
        "points": points, "truncated": truncated,
    }))
}

fn automation_args(points: &str) -> Value {
    json!({"seq": 1, "target": "fader:3", "start": 0, "end": 61440, "points": points})
}

/// Every object schema in `v` says `additionalProperties: false`.
fn closed_everywhere(v: &Value, at: &str) {
    match v {
        Value::Object(o) => {
            if o.get("type") == Some(&json!("object")) {
                assert_eq!(o.get("additionalProperties"), Some(&json!(false)), "{at}");
            }
            for (k, x) in o {
                closed_everywhere(x, &format!("{at}/{k}"));
            }
        }
        Value::Array(a) => {
            for (i, x) in a.iter().enumerate() {
                closed_everywhere(x, &format!("{at}/{i}"));
            }
        }
        _ => {}
    }
}

fn disguised(s: &str) -> bool {
    s.chars().any(|c| {
        (c.is_control() && c != '\n')
            || matches!(
                c,
                '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{2028}' | '\u{2029}'
            )
            || ('\u{202A}'..='\u{202E}').contains(&c)
            || ('\u{2066}'..='\u{2069}').contains(&c)
    })
}

#[test]
fn creative_tools_are_listed() {
    let d = support_dir();
    let _app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let starter = tool_named(&mut m, "starter_project");
    assert_eq!(starter["description"], STARTER_DESCRIPTION);
    assert_eq!(starter["annotations"]["destructiveHint"], false);
    let schema = &starter["inputSchema"];
    closed_everywhere(schema, "starter_project");
    assert_eq!(schema["required"], json!(["spec"]));
    let spec = &schema["properties"]["spec"];
    assert_eq!(spec["type"], "object");
    assert_eq!(spec["properties"]["tracks"]["minItems"], 1);
    assert_eq!(spec["properties"]["tracks"]["maxItems"], 32);
    assert_eq!(
        spec["properties"]["tracks"]["items"]["properties"]["kind"]["enum"],
        json!(["instrument", "audio"])
    );
    for (name, description) in [
        ("read_midi_notes", NOTES_DESCRIPTION),
        ("preview_automation", AUTOMATION_DESCRIPTION),
        ("recipes", RECIPES_DESCRIPTION),
    ] {
        let t = tool_named(&mut m, name);
        assert_eq!(t["description"], description, "{name}");
        assert_eq!(t["annotations"]["readOnlyHint"], true, "{name}");
        closed_everywhere(&t["inputSchema"], name);
    }
    let auto = tool_named(&mut m, "preview_automation");
    assert_eq!(
        auto["inputSchema"]["properties"]["points"]["maxLength"],
        32_768
    );
    assert!(tool_named(&mut m, "automation_write").is_null());
    let change = tool_named(&mut m, "change")["description"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(change.contains(CHANGE_ADDED), "{change}");
    let r = m.result(
        "initialize",
        json!({"protocolVersion": "2025-06-18", "capabilities": {}}),
    );
    assert!(
        r["instructions"]
            .as_str()
            .unwrap()
            .contains(CREATIVE_INSTRUCTIONS),
        "{r}"
    );
}

#[test]
fn no_tool_writes_notes() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let tools = m.result("tools/list", json!({}));
    let tools = tools["tools"].as_array().unwrap();
    let banned = ["midi_new_part", "midi.new_part", "midi.add_notes"];
    for t in tools {
        let name = t["name"].as_str().unwrap();
        assert!(
            name != "midi_new_part" && name != "midi_add_notes",
            "{name}"
        );
        let description = t["description"].as_str().unwrap();
        for b in banned {
            assert!(!description.contains(b), "{name} names {b}");
        }
    }
    let r = m.result(
        "initialize",
        json!({"protocolVersion": "2025-06-18", "capabilities": {}}),
    );
    for b in banned {
        assert!(!r["instructions"].as_str().unwrap().contains(b), "{b}");
    }
    let prompts = m.result("prompts/list", json!({}));
    for p in prompts["prompts"].as_array().unwrap() {
        let name = p["name"].as_str().unwrap();
        assert_ne!(name, "new_part");
        let got = m.result("prompts/get", json!({"name": name}));
        let t = got["messages"][0]["content"]["text"].as_str().unwrap();
        for b in banned {
            assert!(!t.contains(b), "prompt {name} names {b}");
        }
    }
    let list = text(&m.call("recipes", json!({})));
    assert!(!list.contains("new_part"), "{list}");
    for name in RECIPE_NAMES {
        let steps = text(&m.call("recipes", json!({"name": name})));
        for b in banned {
            assert!(!steps.contains(b), "recipe {name} names {b}");
        }
    }
    assert!(is_error(&m.call("recipes", json!({"name": "new_part"}))));
    let r = m.call(
        "change",
        json!({"commands": [{"id": "midi.add_notes", "params": {"seq": 1, "lane": 2, "notes": "0:60:3840:100"}}]}),
    );
    assert!(is_error(&r), "{r}");
    let r = m.call(
        "apply_change",
        json!({"token": preview_token(1), "commands": [{"id": "midi.new_part"}]}),
    );
    assert!(is_error(&r), "{r}");
    m.ping_answers();
    assert!(app.seen().is_empty(), "no socket call: {:?}", app.seen());
}

#[test]
fn starters_reach_the_app() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    app.script(starter_answer("Drums"));
    let r = m.call("starter_project", json!({"spec": starter_spec()}));
    assert!(!is_error(&r), "{r}");
    assert_eq!(
        app.seen(),
        vec![Command::CoProducerStarter {
            spec: starter_spec()
        }]
    );
    let t = text(&r);
    assert_eq!(
        t,
        "Made a new song, \"Synthwave\", in window 4. Undo step: \"Co-Producer: Start Synthwave\".\n\
         Tracks:\n- Drums: Built-in Synth\n- Vox: audio\n\
         Buses:\n- Reverb: Multi-Q, Echo\n- Delay: none\n\
         Drums: No instrument clap:x is installed; it plays the Built-in Synth instead.\n\
         Pad: shares its strip with Drums; its effects, output and sends are left out.\n\
         Tracks on the Built-in Synth share its one sound for now.\n\
         To work in this song, pass window 4 to begin_request."
    );
}

#[test]
fn notes_reach_the_app() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    app.script(notes_answer_of("Keys", 2, false));
    let r = m.call("read_midi_notes", json!({"seq": 1, "lane": 2}));
    assert!(!is_error(&r), "{r}");
    assert_eq!(
        app.seen(),
        vec![Command::CoProducerMidiNotes {
            seq: 1,
            lane: 2,
            range: None,
            kinds: vec!["notes".into()],
            window: None
        }]
    );
    let t = text(&r);
    assert_eq!(
        t,
        "Track 2, Keys: 2 notes (start:pitch:length:velocity, 15360 ticks per quarter note):\n0:60:3840:100 3840:61:3840:100"
    );
    app.script(notes_answer_of("Keys", 200, true));
    let r = m.call(
        "read_midi_notes",
        json!({"seq": 0, "lane": 0, "start": 0, "end": 15360, "window": 2}),
    );
    let t = text(&r);
    let lines: Vec<&str> = t.lines().collect();
    assert_eq!(lines.len(), 5, "{t}");
    assert!(lines[0].starts_with("Track 2, Keys: 200 notes"), "{t}");
    assert_eq!(lines[1].split(' ').count(), 80);
    assert_eq!(lines[2].split(' ').count(), 80);
    assert_eq!(lines[3].split(' ').count(), 40);
    assert_eq!(lines[4], "- and more; read a shorter range");
    assert!(matches!(
        app.seen().last(),
        Some(Command::CoProducerMidiNotes {
            seq: 0,
            lane: 0,
            range: Some((0, 15360)),
            ..
        })
    ));
}

/// A track with a pattern is never read as empty: each pattern has a line.
#[test]
fn a_pattern_is_not_read_as_empty() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let pattern = |region: u64, name: &str| json!({"region": region, "name": name, "tick": 61440, "length": 122880, "hits": 8});
    let answer = |notes: Value, patterns: Vec<Value>| {
        Answer::Ok(json!({
            "doc": "d1", "seq": 1, "lane": 4, "name": "Beat", "notes": notes,
            "patterns": patterns, "truncated": false,
        }))
    };
    let mut read = |a| {
        app.script(a);
        text(&m.call("read_midi_notes", json!({"seq": 1, "lane": 4})))
    };
    assert_eq!(
        read(answer(
            json!([]),
            vec![pattern(9, "Main\nBeat"), pattern(12, "Fill")]
        )),
        "Track 4, Beat: 0 notes and 2 patterns (start:pitch:length:velocity, 15360 ticks per quarter note):\n\
         Patterns play hits of their own and hold no notes:\n\
         - region 9, Main\u{fffd}Beat: start 61440, length 122880, 8 hits in one pass\n\
         - region 12, Fill: start 61440, length 122880, 8 hits in one pass"
    );
    let both = read(answer(
        json!([[0, 60, 3840, 100]]),
        vec![pattern(9, "Fill")],
    ));
    assert!(
        both.starts_with("Track 4, Beat: 1 notes and 1 pattern ("),
        "{both}"
    );
    assert!(both.contains("\n0:60:3840:100\nPatterns play"), "{both}");

    let list = m.result("tools/list", json!({}));
    let tools = list["tools"].as_array().unwrap();
    let regions = tools.iter().find(|t| t["name"] == "read_regions").unwrap();
    let says = regions["description"].as_str().unwrap();
    assert!(
        says.contains("kind (audio, midi, pattern or reference)"),
        "{says}"
    );
}

#[test]
fn regions_reach_the_app() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    app.script(Answer::Ok(json!({"doc": "D", "seq": 1, "regions": []})));
    let r = m.call("read_regions", json!({"seq": 1}));
    assert!(!is_error(&r), "{r}");
    app.script(Answer::Ok(json!({"doc": "D", "seq": 1, "regions": []})));
    let r = m.call("read_regions", json!({"seq": 1, "lane": 2, "window": 3}));
    assert!(!is_error(&r), "{r}");
    assert!(text(&r).contains("\"regions\""), "{}", text(&r));
    let seen = app.seen();
    assert_eq!(seen.len(), 2);
    assert!(matches!(
        &seen[0],
        Command::StateGet {
            target: StateTarget::Regions { seq: 1, lane: None },
            window: None
        }
    ));
    assert!(matches!(
        &seen[1],
        Command::StateGet {
            target: StateTarget::Regions {
                seq: 1,
                lane: Some(2)
            },
            window: Some(_)
        }
    ));
    // A missing or hostile `seq` is refused before the app sees it.
    for args in [json!({}), json!({"seq": -1}), json!({"seq": "x"})] {
        let r = m.call("read_regions", args.clone());
        assert!(is_error(&r), "{args}");
        assert!(text(&r).contains("seq"), "{}", text(&r));
    }
    assert_eq!(app.seen().len(), 2);
}

#[test]
fn automation_previews_both_curves() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    m.result(
        "initialize",
        json!({"protocolVersion": "2025-11-25", "capabilities": ui_caps(MIME)}),
    );
    app.script(curve_of("Keys fader", 3, false));
    let r = m.call("preview_automation", automation_args("0:-6 30720:-144.5"));
    assert!(!is_error(&r), "{r}");
    assert_eq!(
        app.seen(),
        vec![Command::CoProducerAutomation {
            seq: 1,
            target: "fader:3".into(),
            start: 0,
            end: 61440,
            window: None
        }]
    );
    let t = text(&r);
    assert_eq!(
        t,
        "Keys fader, bars 1\u{2013}2: now 3 points, planned 2 points.\nPlanned:\n- tick 0: \u{2212}6 dB\n- tick 30720: \u{2212}144.5 dB"
    );
    let sc = &r["structuredContent"];
    assert_eq!(sc["view"], "automation");
    assert_eq!(sc["target_name"], "Keys fader");
    assert_eq!(sc["unit"], "dB");
    assert_eq!(
        (sc["min"].clone(), sc["max"].clone()),
        (json!(-144.0), json!(12.0))
    );
    assert_eq!(
        (sc["start"].clone(), sc["end"].clone()),
        (json!(0), json!(61440))
    );
    assert_eq!(sc["existing"], json!([[0, -6.0], [10, -6.0], [20, -6.0]]));
    assert_eq!(sc["planned"], json!([[0, -6.0], [30720, -144.5]]));
    let before = app.seen().len();
    for (bad, word) in [
        ("1:x", "Point 1 is not tick:value."),
        ("70000:1", "Point 1 is outside start to end."),
        ("5:1 5:2", "Point 2 is not after point 1."),
    ] {
        let r = m.call("preview_automation", automation_args(bad));
        assert!(is_error(&r), "{bad}: {r}");
        assert!(text(&r).contains(word), "{bad}: {r}");
    }
    assert_eq!(app.seen().len(), before, "no socket call for a bad list");
}

#[test]
fn recipes_are_a_tool_and_prompts() {
    let d = support_dir();
    let _app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let list = text(&m.call("recipes", json!({})));
    let lines: Vec<&str> = list.lines().collect();
    assert_eq!(lines[0], "Recipes:");
    let names: Vec<&str> = lines[1..]
        .iter()
        .map(|l| l.strip_prefix("- ").unwrap().split(':').next().unwrap())
        .collect();
    assert_eq!(names, RECIPE_NAMES);
    assert!(list.contains("- mix_drums: Help me mix my drums"), "{list}");
    let drums = text(&m.call("recipes", json!({"name": "mix_drums"})));
    let steps: Vec<&str> = drums.lines().collect();
    assert_eq!(steps[0], "Help me mix my drums:");
    assert_eq!(steps[1], "- Start a request with begin_request.");
    assert_eq!(
        *steps.last().unwrap(),
        "- End the request with end_request, and tell the composer what was added and what changed."
    );
    for name in [
        "mix_drums",
        "shared_reverb",
        "parallel_compression",
        "delay_into_reverb",
    ] {
        let t = text(&m.call("recipes", json!({"name": name})));
        assert!(t.contains(&format!("- {NO_FITTING}")), "{name}: {t}");
    }
    let stems = text(&m.call("recipes", json!({"name": "stems_synths"})));
    assert!(
        stems.starts_with(
            "Choose software synths for imported stems:\n- Start a request with begin_request."
        ),
        "{stems}"
    );
    assert!(stems.contains("track.set_instrument"), "{stems}");
    assert!(stems.contains("unmute"), "{stems}");
    assert!(stems.contains("one shared sound"), "{stems}");
    assert!(stems.contains("may already have a sound set"), "{stems}");
    let starter = text(&m.call("recipes", json!({"name": "starter_project"})));
    assert!(starter.contains("Never write notes or beats."), "{starter}");
    let init = m.result(
        "initialize",
        json!({"protocolVersion": "2025-06-18", "capabilities": {}}),
    );
    assert_eq!(
        init["capabilities"]["prompts"],
        json!({"listChanged": false})
    );
    let prompts = m.result("prompts/list", json!({}));
    let prompts = prompts["prompts"].as_array().unwrap();
    let names: Vec<&str> = prompts
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, RECIPE_NAMES);
    for p in prompts {
        assert_eq!(p["description"], p["title"], "{p}");
        if p["name"] == "starter_project" {
            assert_eq!(p["arguments"][0]["name"], "style", "{p}");
            assert_eq!(p["arguments"][0]["required"], false, "{p}");
            assert_eq!(p["arguments"].as_array().unwrap().len(), 1);
        } else {
            assert!(
                p.get("arguments")
                    .is_none_or(|a| a.as_array().is_some_and(Vec::is_empty)),
                "{p}"
            );
        }
    }
    let got = m.result(
        "prompts/get",
        json!({"name": "starter_project", "arguments": {"style": "80s synthwave"}}),
    );
    let messages = got["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0]["role"], "user");
    assert_eq!(messages[0]["content"]["type"], "text");
    let t = messages[0]["content"]["text"].as_str().unwrap();
    assert!(
        t.starts_with(
            "Set up a starter project in a style.\n- Start a request with begin_request."
        ),
        "{t}"
    );
    assert!(t.ends_with("The style: 80s synthwave."), "{t}");
    let got = m.result("prompts/get", json!({"name": "stems_synths"}));
    let t = got["messages"][0]["content"]["text"].as_str().unwrap();
    assert!(
        t.starts_with(
            "Choose software synths for imported stems.\n- Start a request with begin_request."
        ),
        "{t}"
    );
    assert!(t.contains("track.set_instrument"), "{t}");
    let got = m.result("prompts/get", json!({"name": "mix_drums"}));
    let t = got["messages"][0]["content"]["text"].as_str().unwrap();
    assert!(t.starts_with("Help me mix my drums.\n"), "{t}");
    assert!(!t.contains("The style"), "{t}");
}

#[test]
fn recipes_and_prompts_refuse_hostile_input() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let r = m.call("recipes", json!({"name": "x".repeat(70_000)}));
    assert!(is_error(&r), "{r}");
    let t = text(&r);
    assert!(t.starts_with("No recipe x"), "{t}");
    assert!(t.len() < 400, "the name is cut: {} bytes", t.len());
    assert!(
        t.ends_with("Call recipes with no name for the list."),
        "{t}"
    );
    for bad in [
        json!({"name": 1}),
        json!({"extra": 1}),
        json!({"name": null}),
    ] {
        let r = m.call("recipes", bad.clone());
        assert!(is_error(&r), "{bad}: {r}");
    }
    let r = m.call("recipes", json!({"name": "a\u{202E}b\u{0}"}));
    assert!(is_error(&r), "{r}");
    assert!(!disguised(&text(&r)), "{r}");
    for bad in [
        json!({"name": "starter_project", "arguments": {"style": "x".repeat(201)}}),
        json!({"name": "starter_project", "arguments": {"style": "a\u{0}b"}}),
        json!({"name": "starter_project", "arguments": {"style": "a\u{202E}b"}}),
        json!({"name": "starter_project", "arguments": {"style": 3}}),
        json!({"name": "starter_project", "arguments": 3}),
        json!({"name": "mix_drums", "arguments": {"style": "rock"}}),
        json!({"name": "nope"}),
        json!({"name": "a\u{202E}b"}),
        json!({"name": "y".repeat(70_000)}),
        json!({"name": 3}),
        json!({}),
    ] {
        let r = m.request("prompts/get", bad.clone());
        assert_eq!(r["error"]["code"], -32602, "{bad}: {r}");
        let message = r["error"]["message"].as_str().unwrap();
        assert!(!disguised(message), "{message:?}");
        assert!(message.len() < 400, "{} bytes", message.len());
    }
    let r = m.request("prompts/get", json!({"name": "nope"}));
    assert_eq!(r["error"]["message"], "No prompt nope.");
    let r = m.request(
        "prompts/get",
        json!({"name": "starter_project", "arguments": {"style": "a\u{0}b"}}),
    );
    assert_eq!(
        r["error"]["message"],
        "style is up to 200 characters of plain text."
    );
    let ok = m.result(
        "prompts/get",
        json!({"name": "starter_project", "arguments": {"style": "x".repeat(200)}}),
    );
    assert!(ok["messages"][0]["content"]["text"].is_string());
    m.ping_answers();
    assert!(app.seen().is_empty(), "no socket call: {:?}", app.seen());
}

#[test]
fn creative_tools_refuse_hostile_arguments() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let mut big = starter_spec();
    big["tracks"] = json!(
        (0..33)
            .map(|i| json!({"name": format!("T{i}"), "kind": "audio"}))
            .collect::<Vec<_>>()
    );
    let mut long_title = starter_spec();
    long_title["title"] = json!("x".repeat(70_000));
    let mut nul = starter_spec();
    nul["title"] = json!("a\u{0}b");
    let mut extra = starter_spec();
    extra["tracks"][0]["notes"] = json!("0:60:3840:100");
    let mut plugin_on_audio = starter_spec();
    plugin_on_audio["tracks"][1]["plugin"] = json!("multi-q");
    for (tool, args) in [
        ("starter_project", json!({})),
        ("starter_project", json!({"spec": 3})),
        ("starter_project", json!({"spec": "x"})),
        ("starter_project", json!({"spec": big})),
        ("starter_project", json!({"spec": long_title})),
        ("starter_project", json!({"spec": nul})),
        ("starter_project", json!({"spec": extra})),
        ("starter_project", json!({"spec": plugin_on_audio})),
        (
            "starter_project",
            json!({"spec": starter_spec(), "window": 1}),
        ),
        (
            "starter_project",
            json!({"spec": starter_spec(), "extra": 1}),
        ),
        ("read_midi_notes", json!({})),
        ("read_midi_notes", json!({"seq": 1})),
        ("read_midi_notes", json!({"seq": 1, "lane": -1})),
        ("read_midi_notes", json!({"seq": 1, "lane": "2"})),
        ("read_midi_notes", json!({"seq": 1, "lane": 2, "start": 0})),
        ("read_midi_notes", json!({"seq": 1, "lane": 2, "end": 5})),
        (
            "read_midi_notes",
            json!({"seq": 1, "lane": 2, "start": 5, "end": 5}),
        ),
        ("read_midi_notes", json!({"seq": 1, "lane": 2, "extra": 1})),
        ("read_midi_notes", json!({"seq": 1, "lane": 2, "window": 0})),
        ("read_midi_notes", json!({"seq": 1, "lane": 1u64 << 60})),
        ("read_regions", json!({})),
        ("read_regions", json!({"lane": 2})),
        ("read_regions", json!({"seq": -1})),
        ("read_regions", json!({"seq": "1"})),
        ("read_regions", json!({"seq": 1u64 << 60})),
        ("read_regions", json!({"seq": 1, "lane": -1})),
        ("read_regions", json!({"seq": 1, "extra": 1})),
        ("read_regions", json!({"seq": 1, "window": 0})),
        (
            "preview_automation",
            json!({"seq": 1, "target": "fader:3", "start": 5, "end": 5, "points": ""}),
        ),
        (
            "preview_automation",
            json!({"seq": 1, "target": "fader:3", "start": 0, "end": 10}),
        ),
        (
            "preview_automation",
            json!({"seq": 1, "target": "x".repeat(70_000), "start": 0, "end": 10, "points": ""}),
        ),
        (
            "preview_automation",
            json!({"seq": 1, "target": "volume:3", "start": 0, "end": 10, "points": ""}),
        ),
        (
            "preview_automation",
            json!({"seq": 1, "target": "fader:3", "start": 0, "end": 10, "points": "x".repeat(70_000)}),
        ),
        (
            "preview_automation",
            json!({"seq": 1, "target": "fader:3", "start": 0, "end": 10, "points": "1:\u{0}"}),
        ),
        (
            "preview_automation",
            json!({"seq": 1, "target": "fader:3", "start": 0, "end": 10, "points": 3}),
        ),
        (
            "preview_automation",
            json!({"seq": 1, "target": "fader:3", "start": -1, "end": 10, "points": ""}),
        ),
        (
            "preview_automation",
            json!({"seq": 1, "target": "fader:3", "start": 0, "end": 10, "points": "", "extra": 1}),
        ),
    ] {
        let r = m.call(tool, args.clone());
        assert!(is_error(&r), "{tool} {args}: {r}");
        assert!(text(&r).len() < 1000, "{tool}: the answer is short");
    }
    m.ping_answers();
    assert!(app.seen().is_empty(), "no socket call: {:?}", app.seen());
}

#[test]
fn long_curves_are_capped() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    m.result(
        "initialize",
        json!({"protocolVersion": "2025-11-25", "capabilities": ui_caps(MIME)}),
    );
    app.script(curve_of("Keys fader", 4096, true));
    let planned: Vec<String> = (0..1024).map(|i| format!("{}:-3", i * 60)).collect();
    let r = m.call("preview_automation", automation_args(&planned.join(" ")));
    assert!(!is_error(&r), "{r}");
    let t = text(&r);
    assert!(t.contains("now 4096 points"), "{t}");
    assert!(t.contains("planned 1024 points"), "{t}");
    assert!(t.contains("truncated"), "{t}");
    let after: Vec<&str> = t.split("Planned:\n").nth(1).unwrap().lines().collect();
    assert_eq!(after.len(), 41, "{t}");
    assert_eq!(after[0], "- tick 0: \u{2212}3 dB");
    assert_eq!(after[40], "- and 984 more");
    let sc = &r["structuredContent"];
    assert_eq!(sc["existing"].as_array().unwrap().len(), 4096);
    assert_eq!(sc["planned"].as_array().unwrap().len(), 1024);
}

#[test]
fn creative_names_are_shown_safely() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    m.result(
        "initialize",
        json!({"protocolVersion": "2025-11-25", "capabilities": ui_caps(MIME)}),
    );
    app.script(curve_of("a\u{202E}b", 1, false));
    let r = m.call("preview_automation", automation_args(""));
    assert!(text(&r).starts_with("a\u{FFFD}b, bars"), "{r}");
    assert_eq!(r["structuredContent"]["target_name"], "a\u{FFFD}b");
    app.script(notes_answer_of("x\u{2028}y", 1, false));
    let r = m.call("read_midi_notes", json!({"seq": 1, "lane": 2}));
    assert!(text(&r).starts_with("Track 2, x\u{FFFD}y: 1 notes"), "{r}");
    app.script(starter_answer("x\u{2028}y\n- forged: audio"));
    let r = m.call("starter_project", json!({"spec": starter_spec()}));
    let t = text(&r);
    assert!(t.contains("- x\u{FFFD}y"), "{t}");
    assert!(!t.contains("\n- forged"), "{t}");
    assert!(!disguised(&t), "{t}");
}

#[test]
fn the_automation_view_only_for_hosts_that_ask() {
    let run = |version: &str, caps: Value| {
        let d = support_dir();
        let app = FakeApp::start(d.path());
        let mut m = Mcp::spawn(d.path());
        m.result(
            "initialize",
            json!({"protocolVersion": version, "capabilities": caps}),
        );
        let tool = tool_named(&mut m, "preview_automation");
        let res = m.result("resources/list", json!({}));
        let listed: Vec<Value> = res["resources"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["uri"] == "ui://vizdaw/automation")
            .cloned()
            .collect();
        app.script(curve_of("Keys fader", 3, false));
        let r = m.call("preview_automation", automation_args("0:-6 30720:0"));
        (tool, listed, r)
    };
    let (tool, listed, with) = run("2025-11-25", ui_caps(MIME));
    assert_eq!(tool["_meta"]["ui"]["resourceUri"], "ui://vizdaw/automation");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["mimeType"], MIME);
    assert_eq!(with["structuredContent"]["view"], "automation");
    for (version, caps) in [
        ("2025-11-25", json!({})),
        ("2025-11-25", ui_caps("text/html")),
        ("2025-03-26", ui_caps(MIME)),
    ] {
        let (tool, listed, r) = run(version, caps);
        assert!(tool.get("_meta").is_none(), "{tool}");
        assert!(listed.is_empty());
        assert!(r.get("structuredContent").is_none(), "{r}");
        assert_eq!(text(&r), text(&with));
        assert_eq!(r["content"], with["content"]);
    }
}

#[test]
fn automation_view_draws_names_as_text() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("views");
    let s = std::fs::read_to_string(dir.join("automation.html")).unwrap();
    for bad in [
        "innerHTML",
        "outerHTML",
        "insertAdjacentHTML",
        "document.write",
        "eval(",
        "new Function",
        "http:",
        "https:",
        "src=",
        "<link",
    ] {
        assert!(!s.contains(bad), "automation.html holds {bad}");
    }
    for good in [
        "textContent",
        "createElementNS",
        "Number.isFinite",
        "<!--BRIDGE-->",
    ] {
        assert!(s.contains(good), "automation.html lacks {good}");
    }
    let d = support_dir();
    let _app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let r = m.result("resources/read", json!({"uri": "ui://vizdaw/automation"}));
    let html = r["contents"][0]["text"].as_str().unwrap();
    assert!(html.starts_with("<!DOCTYPE html>"));
    assert!(!html.contains("<!--"));
    assert_eq!(r["contents"][0]["mimeType"], MIME);
}

// --- time_report and the coaching recipe (plan 8f Task 5, Rulings 6 and 7) ---

const TIME_DESCRIPTION: &str = "Read where the composer's time has gone in VizDAW, counted on their computer if they turned it on: time composing, recording, editing, mixing and other, per song and across all songs, with friction signals (bursts of undos, tasks repeated many times, long hunts through the menus). Call it only when the composer asks about their time or habits, or what you could help with. Never bring it up yourself. Read the coaching recipe first. Changes nothing.";
const TIME_INSTRUCTIONS: &str = "Only call time_report when the composer asks where their time goes or what you could help with; never raise it yourself.";
const COACHING_STEPS: [&str; 6] = [
    "Call time_report. If counting is off, say where to turn it on, once, and stop.",
    "Tell the composer in a few plain sentences where their time went, overall and for the song they are on, without judging.",
    "Point to the friction signals: bursts of undos, repeated tasks by name, and long menu hunts and what they ended at.",
    "Suggest at most three chores Co-Producer could take over, each tied to a signal. For example: many repeated renames or colours are one request; long hunts ending at a bounce or export are a chore to ask for; heavy mixing time fits the mix recipes; heavy editing time fits quantize, transpose and velocity chores.",
    "Offer, do not start: begin a request only after the composer picks one.",
    "Do not bring the time records up again unless the composer asks.",
];

fn secs(c: u64, r: u64, e: u64, x: u64, o: u64) -> Value {
    json!({"composing": c, "recording": r, "editing": e, "mixing": x, "other": o})
}

fn time_song(name: &str, this: bool, seconds: Value) -> Value {
    json!({
        "name": name, "this_song": this, "untitled": false, "seconds": seconds,
        "undo_bursts": 1, "repeats": [], "hunts": 2, "hunt_ends": [],
    })
}

fn time_answer_of(songs: Value, more: u64) -> Value {
    json!({
        "on": true, "since": "2026-11-01", "days": 7,
        "all": {
            "seconds": secs(5400, 2400, 3720, 3000, 600),
            "undo_bursts": 3,
            "repeats": [["Rename Track", 2]],
            "hunts": 4,
            "hunt_ends": [["Quantize", 2], ["nothing chosen", 2]],
        },
        "songs": songs, "more_songs": more,
    })
}

#[test]
fn time_report_is_listed() {
    let d = support_dir();
    let _app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let t = tool_named(&mut m, "time_report");
    assert_eq!(t["description"], TIME_DESCRIPTION);
    assert_eq!(t["annotations"]["readOnlyHint"], true);
    closed_everywhere(&t["inputSchema"], "time_report");
    let props = t["inputSchema"]["properties"].as_object().unwrap();
    let mut keys: Vec<&str> = props.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["days", "window"]);
    assert_eq!(props["days"]["type"], "integer");
    assert_eq!(props["days"]["minimum"], 1);
    assert_eq!(props["days"]["maximum"], 3650);
    assert_eq!(t["inputSchema"]["additionalProperties"], false);
    let r = m.result(
        "initialize",
        json!({"protocolVersion": "2025-06-18", "capabilities": {}}),
    );
    assert!(
        r["instructions"]
            .as_str()
            .unwrap()
            .contains(TIME_INSTRUCTIONS),
        "{r}"
    );
    let res = m.result("resources/list", json!({}));
    for x in res["resources"].as_array().unwrap() {
        let uri = x["uri"].as_str().unwrap();
        assert!(!uri.contains("time") && !uri.contains("metrics"), "{uri}");
    }
}

#[test]
fn time_report_reaches_the_app() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    app.script(Answer::Ok(time_answer_of(json!([]), 0)));
    let r = m.call("time_report", json!({"days": 7}));
    assert!(!is_error(&r), "{r}");
    assert_eq!(
        app.seen(),
        vec![Command::CoProducerMetrics {
            days: Some(7),
            window: None
        }]
    );
}

#[test]
fn time_report_reads_plainly() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    app.script(Answer::Ok(time_answer_of(
        json!([
            time_song("Night Drive", true, secs(7200, 0, 3600, 0, 0)),
            time_song("Sketch", false, secs(0, 0, 0, 1200, 0)),
        ]),
        0,
    )));
    let t = text(&m.call("time_report", json!({"days": 7})));
    assert!(t.contains("since 2026-11-01 (the last 7 days):"), "{t}");
    assert!(
        t.contains("All songs: 4 h 12 min \u{2014} composing 1 h 30 min, recording 40 min, editing 1 h 2 min, mixing 50 min, other 10 min."),
        "{t}"
    );
    assert!(
        t.contains("Friction: 3 undo bursts; repeated tasks: Rename Track \u{d7}2; long menu hunts: 4, ending at Quantize \u{d7}2, nothing chosen \u{d7}2."),
        "{t}"
    );
    let night = t.find("- Night Drive (this song): 3 h 0 min").expect(&t);
    let sketch = t
        .find("- Sketch: 20 min \u{2014} mixing 20 min; 1 undo burst; 2 long menu hunts")
        .expect(&t);
    assert!(night < sketch, "{t}");
    assert!(t.contains("Songs, most time first:"), "{t}");
    assert!(!t.contains("Counting is off now"), "{t}");
    assert!(!t.contains("more songs"), "{t}");
    // No days: all time.
    app.script(Answer::Ok(json!({
        "on": true, "since": "2026-11-01", "days": null,
        "all": {"seconds": secs(0, 0, 0, 0, 0), "undo_bursts": 0, "repeats": [], "hunts": 0, "hunt_ends": []},
        "songs": [], "more_songs": 0,
    })));
    let t = text(&m.call("time_report", json!({})));
    assert!(t.contains("since 2026-11-01 (all time):"), "{t}");
    assert!(
        t.contains("repeated tasks: none; long menu hunts: 0, ending at none."),
        "{t}"
    );
    // Off, with earlier records.
    let mut off = time_answer_of(json!([]), 0);
    off["on"] = json!(false);
    app.script(Answer::Ok(off));
    let t = text(&m.call("time_report", json!({})));
    assert!(
        t.ends_with("Counting is off now; these are earlier records."),
        "{t}"
    );
    // Nothing counted: by `on`.
    for (on, want) in [
        (
            false,
            "Time counting is off. The composer can turn it on in VizDAW's Settings \u{203a} Co-Producer \u{203a} Count where my time goes.",
        ),
        (true, "No time has been counted yet."),
    ] {
        app.script(Answer::Ok(json!({
            "on": on, "since": null, "days": null,
            "all": {"seconds": secs(0, 0, 0, 0, 0), "undo_bursts": 0, "repeats": [], "hunts": 0, "hunt_ends": []},
            "songs": [], "more_songs": 0,
        })));
        let r = m.call("time_report", json!({}));
        assert!(!is_error(&r), "{r}");
        assert_eq!(text(&r), want);
    }
    assert_eq!(
        m.result("tools/list", json!({}))["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|t| t["name"] == "time_report")
            .count(),
        1
    );
}

#[test]
fn time_report_is_shown_safely() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let mut ans = time_answer_of(
        json!([
            time_song("a\u{202E}b", true, secs(600, 0, 0, 0, 0)),
            time_song(&"n".repeat(70_000), false, secs(60, 0, 0, 0, 0)),
        ]),
        480,
    );
    ans["all"]["repeats"] = json!([["x\u{2028}y", 2]]);
    app.script(Answer::Ok(ans));
    let r = m.call("time_report", json!({}));
    let t = text(&r);
    assert!(t.contains("a\u{FFFD}b"), "{t}");
    assert!(t.contains("x\u{FFFD}y \u{d7}2"), "{t}");
    assert!(!disguised(&t.replace('\n', "")), "{t}");
    assert!(t.chars().count() < 3000, "{}", t.chars().count());
    assert!(t.ends_with("\n- and 480 more songs"), "{t}");
}

#[test]
fn time_report_refuses_hostile_input() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    for bad in [
        json!({"days": 0}),
        json!({"days": 3651}),
        json!({"days": "7"}),
        json!({"days": 7.5}),
        json!({"days": null}),
        json!({"extra": 1}),
        json!({"window": 0}),
        json!({"window": "1"}),
    ] {
        let r = m.call("time_report", bad.clone());
        assert!(is_error(&r), "{bad}: {r}");
    }
    assert!(app.seen().is_empty(), "no socket call for a bad argument");
    for bad in [
        json!({"on": true, "since": "2026-11-01", "days": 7, "songs": [], "more_songs": 0}),
        json!({"on": true, "since": "2026-11-01", "days": 7, "more_songs": 0,
               "all": {"seconds": {"composing": "5", "recording": 0, "editing": 0, "mixing": 0, "other": 0},
                       "undo_bursts": 0, "repeats": [], "hunts": 0, "hunt_ends": []}, "songs": []}),
        json!("nope"),
    ] {
        app.script(Answer::Ok(bad.clone()));
        let r = m.call("time_report", json!({}));
        assert!(is_error(&r), "{bad}: {r}");
        assert_eq!(text(&r), "VizDAW's answer could not be read.");
    }
}

#[test]
fn time_report_needs_co_producer() {
    let d = support_dir();
    std::fs::write(d.path().join("co-producer.off"), b"").unwrap();
    let mut m = Mcp::spawn(d.path());
    let r = m.call("time_report", json!({}));
    assert!(is_error(&r), "{r}");
    assert_eq!(text(&r), "Co-Producer is turned off in VizDAW's Settings.");
}

#[test]
fn coaching_is_a_recipe_and_a_prompt() {
    let d = support_dir();
    let _app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let list = text(&m.call("recipes", json!({})));
    let lines: Vec<&str> = list.lines().collect();
    assert_eq!(lines.len(), 10, "{list}");
    assert_eq!(
        *lines.last().unwrap(),
        "- coaching: Where does my time go, and what could you help with?"
    );
    let t = text(&m.call("recipes", json!({"name": "coaching"})));
    let mut want = String::from("Where does my time go, and what could you help with?:");
    for s in COACHING_STEPS {
        want.push_str("\n- ");
        want.push_str(s);
    }
    assert_eq!(t, want);
    assert!(
        !t.contains("begin_request") && !t.contains("end_request"),
        "{t}"
    );
    let prompts = m.result("prompts/list", json!({}));
    let prompts = prompts["prompts"].as_array().unwrap();
    assert_eq!(prompts.len(), 9);
    let p = prompts.iter().find(|p| p["name"] == "coaching").unwrap();
    assert!(
        p.get("arguments")
            .is_none_or(|a| a.as_array().is_some_and(Vec::is_empty)),
        "{p}"
    );
    let got = m.result("prompts/get", json!({"name": "coaching"}));
    let t = got["messages"][0]["content"]["text"].as_str().unwrap();
    assert!(
        t.starts_with("Where does my time go, and what could you help with?.\n- Call time_report."),
        "{t}"
    );
}

#[test]
fn mcp_never_opens_the_records() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut seen = 0;
    for e in std::fs::read_dir(&src).unwrap() {
        let path = e.unwrap().path();
        if path.extension().is_some_and(|x| x == "rs") {
            let s = std::fs::read_to_string(&path).unwrap();
            assert!(!s.contains("\"Metrics\""), "{}", path.display());
            assert!(!s.contains("time.json"), "{}", path.display());
            seen += 1;
        }
    }
    assert!(seen >= 5);
}

// --- Release gate Task 6: the elicitation recheck (MCP 2026-07-28 final
// text, 2026-11-18) ---

const FOR_OTHER_COMMANDS: &str = "This token was for other commands, and is now used up. Call change again with the commands you want.";

/// The token in a fallback `change` answer.
fn token_in(listed: &str) -> String {
    listed
        .split_whitespace()
        .skip_while(|t| *t != "token")
        .nth(1)
        .unwrap_or_else(|| panic!("no token in {listed}"))
        .to_string()
}

/// The fallback token goes only with the commands it was handed out
/// for: other commands use it up and nothing reaches the app.
#[test]
fn fallback_token_is_bound_to_its_commands() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    m.result(
        "initialize",
        json!({"protocolVersion": "2025-06-18", "capabilities": {}}),
    );
    let token = token_in(&text(&m.call("change", json!({"commands": two_changes()}))));
    assert_eq!(token, preview_token(1));
    let before = app.seen().len();
    let other = json!([{"id": "track.delete", "params": {"seq": 1, "lane": 9}}]);
    let r = m.call("apply_change", json!({"token": token, "commands": other}));
    assert!(is_error(&r), "{r}");
    assert_eq!(text(&r), FOR_OTHER_COMMANDS);
    assert_eq!(app.seen().len(), before, "refused before reaching the app");
    // Used up: the right commands are refused now too.
    let r = m.call(
        "apply_change",
        json!({"token": token, "commands": two_changes()}),
    );
    assert!(is_error(&r), "{r}");
    assert_eq!(
        text(&r),
        "Use the token change returned in this conversation."
    );
    assert!(app.applies().is_empty(), "{:?}", app.applies());
    // A fresh token with its own commands applies.
    let token = token_in(&text(&m.call("change", json!({"commands": two_changes()}))));
    let r = m.call(
        "apply_change",
        json!({"token": token, "commands": two_changes()}),
    );
    assert!(!is_error(&r), "{r}");
    assert_eq!(app.applies().len(), 1);
    m.ping_answers();
}

/// The client cancels the call a form is open for: the form is withdrawn
/// with `notifications/cancelled` naming the elicitation, and the call
/// gets no reply.
#[test]
fn lingering_form_is_cancelled() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::with_elicitation(d.path());
    let e = m.ask("c1", &two_changes());
    m.send(
        &json!({"jsonrpc": "2.0", "method": "notifications/cancelled",
        "params": {"requestId": "c1", "reason": "the user stopped it"}}),
    );
    let n = m.recv();
    assert_eq!(n["method"], "notifications/cancelled", "{n}");
    assert!(n.get("id").is_none(), "{n}");
    assert_eq!(n["params"]["requestId"], e["id"], "{n}");
    assert!(n["params"]["reason"].is_string(), "{n}");
    m.silent_for(Duration::from_millis(300));
    // A late yes to the withdrawn form is ignored.
    m.answer(&e, json!({"action": "accept", "content": {"allow": true}}));
    m.silent_for(Duration::from_millis(300));
    m.ping_answers();
    assert!(app.applies().is_empty(), "{:?}", app.applies());
}

/// A call kept while the composer is asked, then cancelled, never runs;
/// the other kept calls still do, in order.
#[test]
fn cancelled_queued_call_never_runs() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::with_elicitation(d.path());
    let e = m.ask("c1", &two_changes());
    m.send(&json!({"jsonrpc": "2.0", "id": "q", "method": "tools/call",
        "params": {"name": "track_new_audio", "arguments": {"seq": 1}}}));
    m.send(&json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call",
        "params": {"name": "track_new_audio", "arguments": {"seq": 2}}}));
    m.send(&json!({"jsonrpc": "2.0", "id": "list", "method": "tools/list"}));
    // The string "7" is not the number 7: that call is kept.
    for id in [json!("q"), json!("7"), json!(["q"]), json!(null)] {
        m.send(
            &json!({"jsonrpc": "2.0", "method": "notifications/cancelled",
            "params": {"requestId": id}}),
        );
    }
    m.send_raw(r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":"q"}"#);
    m.silent_for(Duration::from_millis(300));
    m.answer(&e, json!({"action": "accept", "content": {"allow": true}}));
    assert!(!is_error(&m.reply_to("c1")));
    let r = m.recv();
    assert_eq!(r["id"], 7, "{r}");
    assert!(!is_error(&r["result"]), "{r}");
    assert!(m.reply_to("list")["tools"].is_array());
    m.silent_for(Duration::from_millis(300));
    m.ping_answers();
    let runs = app.runs();
    assert_eq!(
        runs,
        vec![run_of("track.new_audio", vec![("seq", ArgValue::Int(2))])]
    );
    assert_eq!(app.applies().len(), 1);
}

/// The question keeps its blank line before "Allow these changes?",
/// however many items it lists and whatever they hold.
#[test]
fn allow_question_has_its_blank_line() {
    use vizdaw_mcp::tools::question;
    let item = |t: &str| json!({"thing": t, "change": "deleted"});
    let many: Vec<Value> = (1..=45).map(|i| item(&format!("Track {i}"))).collect();
    for items in [
        vec![],
        vec![item("Track 2, Vox")],
        vec![item("Track 2\n"), item("Track 3\r\n\n")],
        vec![json!({"thing": 5}), json!("x")],
        many,
    ] {
        let q = question(&items);
        let msg = q["message"].as_str().unwrap();
        assert!(msg.ends_with("\n\nAllow these changes?"), "{msg:?}");
        assert!(!msg.ends_with("\n\n\nAllow these changes?"), "{msg:?}");
        assert_eq!(msg.matches("\n\n").count(), 1, "{msg:?}");
        assert!(msg.starts_with("Co-Producer wants to change your work:\n"));
    }
    assert_eq!(
        question(&[item("Track 2, Vox"), item("Track 3, Bass")])["message"],
        "Co-Producer wants to change your work:\n- Track 2, Vox: deleted\n- Track 3, Bass: deleted\n\nAllow these changes?"
    );
}

/// The fallback list, not a form: what a client that cannot show one gets.
fn assert_fallback(r: &Value) {
    assert!(!is_error(r), "{r}");
    assert!(text(r).contains("Then call apply_change with token"), "{r}");
}

/// An `initialize` names its capabilities in `capabilities`; the same
/// object in `_meta` is not read.
#[test]
fn initialize_with_capabilities_only_in_meta() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    m.result(
        "initialize",
        json!({"protocolVersion": "2025-11-25",
            "_meta": {"io.modelcontextprotocol/clientCapabilities": {"elicitation": {}}}}),
    );
    assert_fallback(&m.call("change", json!({"commands": two_changes()})));
    assert!(app.applies().is_empty());
    m.ping_answers();
}

/// Hostile `capabilities` at `initialize`: never a panic, never a form;
/// the server answers and goes on.
#[test]
fn initialize_with_malformed_capabilities() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    for caps in [
        json!(null),
        json!("elicitation"),
        json!([{"elicitation": {}}]),
        json!(7),
        json!({"elicitation": null}),
        json!({"elicitation": true}),
        json!({"elicitation": []}),
        json!({"elicitation": "form"}),
        json!({"elicitation": {"form": true}}),
        json!({"elicitation": {"form": []}}),
        json!({"elicitation": {"form": null, "url": {}}}),
        json!({"elicitation": {"url": {}}}),
        json!({"extensions": "x", "elicitation": {"url": 1}}),
    ] {
        let r = m.result(
            "initialize",
            json!({"protocolVersion": "2025-11-25", "capabilities": caps}),
        );
        assert_eq!(r["protocolVersion"], "2025-11-25", "{caps}");
        assert_fallback(&m.call("change", json!({"commands": two_changes()})));
    }
    // `params` itself not an object.
    let r = m.request("initialize", json!([1]));
    assert_eq!(r["error"]["code"], -32602, "{r}");
    m.send_raw(r#"{"jsonrpc":"2.0","id":"s","method":"initialize","params":"x"}"#);
    assert_eq!(m.recv()["error"]["code"], -32602);
    assert!(app.applies().is_empty());
    m.ping_answers();
}

/// An `initialize` that names 2026-07-28 in `_meta` mixes the eras: it
/// is refused and changes nothing that was declared before.
#[test]
fn initialize_with_modern_version_in_meta() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    m.result(
        "initialize",
        json!({"protocolVersion": "2025-06-18", "capabilities": {}}),
    );
    let r = m.request(
        "initialize",
        json!({"protocolVersion": "2025-06-18", "capabilities": {"elicitation": {}},
            "_meta": {"io.modelcontextprotocol/protocolVersion": "2026-07-28",
                "io.modelcontextprotocol/clientCapabilities": {"elicitation": {}}}}),
    );
    assert_eq!(r["error"]["code"], -32602, "{r}");
    assert!(
        r["error"]["message"]
            .as_str()
            .unwrap()
            .contains("2026-07-28"),
        "{r}"
    );
    // Still the first initialize's client: no form.
    assert_fallback(&m.call("change", json!({"commands": two_changes()})));
    assert!(app.applies().is_empty());
    m.ping_answers();
}

/// After an `initialize` that declared forms, a 2026-07-28 call is read
/// on its own: without forms in its `_meta` it gets the list and a token,
/// and with them a `requestState`; no server-sent request either way.
#[test]
fn initialize_with_elicitation_then_a_modern_call() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::with_elicitation(d.path());
    let r = m.result(
        "tools/call",
        modern_with(
            json!({}),
            json!({"name": "change", "arguments": {"commands": two_changes()}}),
        ),
    );
    assert_eq!(r["resultType"], "complete", "{r}");
    assert_fallback(&r);
    let r = m.result(
        "tools/call",
        modern_with(
            json!({"elicitation": {"form": {}, "url": {}}}),
            json!({"name": "change", "arguments": {"commands": two_changes()}}),
        ),
    );
    assert_eq!(r["resultType"], "input_required", "{r}");
    m.silent_for(Duration::from_millis(300));
    // The legacy era still asks with a form of its own.
    let e = m.ask("c1", &two_changes());
    m.answer(&e, json!({"action": "decline"}));
    assert_eq!(text(&m.reply_to("c1")), SAID_NO);
    assert!(app.applies().is_empty());
}

/// 2026-07-28 puts a request's client capabilities only in `_meta`: a
/// `clientCapabilities` beside it is not read.
#[test]
fn modern_capabilities_beside_meta_are_not_read() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let r = m.request(
        "tools/call",
        json!({"_meta": {"io.modelcontextprotocol/protocolVersion": "2026-07-28"},
            "clientCapabilities": {"elicitation": {}},
            "name": "change", "arguments": {"commands": two_changes()}}),
    );
    assert_eq!(r["error"]["code"], -32602, "{r}");
    let r = m.result(
        "tools/call",
        json!({"_meta": {"io.modelcontextprotocol/protocolVersion": "2026-07-28",
                "io.modelcontextprotocol/clientCapabilities": {}},
            "clientCapabilities": {"elicitation": {}, "extensions": {EXTENSION: {"mimeTypes": [MIME]}}},
            "name": "change", "arguments": {"commands": two_changes()}}),
    );
    assert_eq!(r["resultType"], "complete", "{r}");
    assert_fallback(&r);
    assert!(r.get("structuredContent").is_none(), "no views: {r}");
    assert!(app.applies().is_empty());
    m.ping_answers();
}

/// A 2026-07-28 request must carry its client capabilities in `_meta`,
/// as an object: else `-32602`, and nothing reaches the app. Malformed
/// shapes inside the object mean no form, never a panic.
#[test]
fn modern_request_without_client_capabilities_is_refused() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let version = json!({"io.modelcontextprotocol/protocolVersion": "2026-07-28"});
    let mut metas = vec![version.clone()];
    for caps in [json!(null), json!("x"), json!([]), json!(5), json!(true)] {
        let mut meta = version.clone();
        meta["io.modelcontextprotocol/clientCapabilities"] = caps;
        metas.push(meta);
    }
    for meta in metas {
        for (method, extra) in [
            ("server/discover", json!({})),
            ("tools/list", json!({})),
            (
                "tools/call",
                json!({"name": "change", "arguments": {"commands": two_changes()}}),
            ),
        ] {
            let mut p = extra.clone();
            p["_meta"] = meta.clone();
            let r = m.request(method, p);
            assert_eq!(r["error"]["code"], -32602, "{method} {meta}: {r}");
        }
    }
    assert!(app.seen().is_empty(), "{:?}", app.seen());
    for caps in [
        json!({"elicitation": null}),
        json!({"elicitation": true}),
        json!({"elicitation": []}),
        json!({"elicitation": {"form": 1}}),
        json!({"elicitation": {"url": {}}}),
        json!({"elicitation": {"form": "yes"}, "extensions": []}),
    ] {
        let r = m.result(
            "tools/call",
            modern_with(
                caps.clone(),
                json!({"name": "change", "arguments": {"commands": two_changes()}}),
            ),
        );
        assert_eq!(r["resultType"], "complete", "{caps}: {r}");
        assert_fallback(&r);
    }
    assert!(app.applies().is_empty());
    m.ping_answers();
}

/// 2026-07-28 answers a resource that does not exist with `-32602`
/// (it must not send `-32002`); the `initialize` era keeps `-32002`.
#[test]
fn modern_unknown_resource_is_invalid_params() {
    let d = support_dir();
    let mut m = Mcp::spawn(d.path());
    for uri in ["ui://vizdaw/nope", "vizdaw://nope"] {
        let r = m.request(
            "resources/read",
            modern_with(json!({}), json!({"uri": uri})),
        );
        assert_eq!(r["error"]["code"], -32602, "{uri}: {r}");
    }
    assert_eq!(
        m.error_code("resources/read", json!({"uri": "ui://vizdaw/nope"})),
        -32002
    );
    m.ping_answers();
}

/// groups-vcas-transport Task 7 (Ruling 10): `mixer_new_group` and
/// `mixer_new_vca` make only empty ones, so their tools offer no
/// `strips`; a call that gives one reaches no app. The `change` tool says
/// where the rest goes.
#[test]
fn new_group_and_vca_tools_have_no_strips() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    for name in ["mixer_new_group", "mixer_new_vca"] {
        let tool = tool_named(&mut m, name);
        assert!(!tool.is_null(), "{name} is a tool");
        let props = &tool["inputSchema"]["properties"];
        assert!(props.get("strips").is_none(), "{name}: {props}");
        assert!(props.get("name").is_some(), "{name}: {props}");
        assert!(props.get("colour").is_some(), "{name}: {props}");
        assert_eq!(tool["inputSchema"]["required"], json!([]), "{name}");
        assert_eq!(tool["inputSchema"]["additionalProperties"], false, "{name}");
    }
    // Every other group and VCA command goes through `change`.
    let tools = m.result("tools/list", json!({}));
    let names: Vec<&str> = tools["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    for id in core_control::registry::GROUP_IDS {
        let n = id.replace('.', "_");
        let tool = ["mixer.new_group", "mixer.new_vca"].contains(id);
        assert_eq!(names.contains(&n.as_str()), tool, "{n}");
    }
    let change = tool_named(&mut m, "change")["description"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        change.contains(
            "Fader groups and VCAs: make an empty one with mixer_new_group or mixer_new_vca, then add strips, move, mute, solo, rename, recolour, relink or delete it here; a group or VCA that holds any of the composer's strips asks first."
        ),
        "{change}"
    );
    for (tool, args) in [
        ("mixer_new_group", json!({"strips": "2,3"})),
        ("mixer_new_vca", json!({"strips": "2"})),
        ("mixer_new_vca", json!({"name": "Kit", "strips": "2"})),
    ] {
        let r = m.call(tool, args.clone());
        assert!(is_error(&r), "{tool} {args}: {r}");
    }
    m.ping_answers();
    assert!(app.seen().is_empty(), "no socket call: {:?}", app.seen());
}

/// The two arrange-view toggles are plain tools (class read); the shape
/// command is not, it goes through `change`.
#[test]
fn lane_toggles_are_tools_and_set_shape_is_not() {
    let d = tempfile::tempdir().unwrap();
    let mut m = Mcp::spawn(d.path());
    assert!(!tool_named(&mut m, "ui_tempo_lane").is_null());
    assert!(!tool_named(&mut m, "ui_automation_lane").is_null());
    assert!(!tool_named(&mut m, "ui_track_height").is_null());
    assert!(tool_named(&mut m, "automation_set_shape").is_null());
}

/// Gap slice Task 19 (H8): `show_mixer` names each strip's instrument
/// slot, how many of its outputs have no strip yet, and whether another
/// strip's solo silences it, in the text and in `structuredContent`; a
/// slot's sidechain comes as `mixer.set_sidechain` takes it back.
#[test]
fn show_mixer_has_instrument_free_outputs_and_solo_muted() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    m.result(
        "initialize",
        json!({"protocolVersion": "2025-11-25", "capabilities": ui_caps(MIME)}),
    );
    let slot = |id: u64, name: &str, sidechain: &str, input: bool| {
        json!({"slot": id, "name": name, "plugin": "clap:x", "bypass": false,
            "status": "live", "reason": null, "sidechain": sidechain,
            "has_sidechain_input": input})
    };
    app.script(mixer_state(json!([
        strip_row(
            3,
            "Keys",
            "plug-in A",
            json!({
                "instrument": slot(20, "plug-in A", "none", false),
                "free_outputs": 2, "solo_muted": true,
                "inserts": [slot(21, "plug-in B", "4", true)],
            })
        ),
        strip_row(
            4,
            "Kick",
            "Audio",
            json!({"instrument": null, "free_outputs": 0, "solo_muted": false})
        ),
    ])));
    let r = m.call("show_mixer", json!({}));
    assert!(!is_error(&r), "{r}");
    let t = text(&r);
    let keys = t.lines().find(|l| l.starts_with("- [3]")).unwrap();
    assert!(
        keys.contains(", silent while another strip is soloed"),
        "{keys}"
    );
    assert!(keys.contains("; instrument slot 20 plug-in A"), "{keys}");
    assert!(
        keys.contains("; 2 instrument outputs without a strip"),
        "{keys}"
    );
    assert!(
        keys.contains("inserts slot 21 plug-in B (sidechain from strip 4)"),
        "{keys}"
    );
    let kick = t.lines().find(|l| l.starts_with("- [4]")).unwrap();
    assert!(
        !kick.contains("instrument") && !kick.contains("silent"),
        "{kick}"
    );
    let sc = &r["structuredContent"]["strips"];
    assert_eq!(sc[0]["instrument"]["slot"], 20);
    assert_eq!(sc[0]["instrument"]["name"], "plug-in A");
    assert_eq!(sc[0]["instrument"]["sidechain"], "none");
    assert_eq!(sc[0]["free_outputs"], 2);
    assert_eq!(sc[0]["solo_muted"], true);
    assert_eq!(sc[0]["inserts"][0]["sidechain"], "4");
    assert_eq!(sc[0]["inserts"][0]["has_sidechain_input"], true);
    assert_eq!(sc[1]["instrument"], Value::Null);
    assert_eq!(sc[1]["free_outputs"], 0);
    assert_eq!(sc[1]["solo_muted"], false);
}

/// Gap slice Task 19 (M1, M2, M5, M6): Co-Producer reaches the new reads
/// through their tools, which `command.run` admits on the Co-Producer
/// socket (`plugins.rescan` as a read through `effective_class`), and the
/// app gets each with its arguments; `media.users` answers its regions.
/// A bad argument is refused before the app sees it.
#[test]
fn the_new_reads_reach_the_app() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    for name in [
        "selection_set",
        "sequence_show",
        "media_users",
        "plugins_rescan",
    ] {
        let tool = tool_named(&mut m, name);
        assert_eq!(tool["annotations"]["readOnlyHint"], true, "{name}: {tool}");
    }
    let rescan = tool_named(&mut m, "plugins_rescan");
    assert_eq!(
        rescan["inputSchema"]["properties"]["scope"]["enum"],
        json!(["all", "new"])
    );
    let r = m.call(
        "selection_set",
        json!({"seq": 1, "lanes": "2,3", "start": 0, "end": 15360, "events": "7"}),
    );
    assert!(!is_error(&r), "{r}");
    let r = m.call("sequence_show", json!({"seq": 0, "window": 2}));
    assert!(!is_error(&r), "{r}");
    app.script(Answer::Ok(json!({
        "command": "media.users", "doc": "d1", "window": 1, "undo": null, "status": null,
        "regions": [{"event": 9, "seq": 1, "lane": 2, "name": "Vox"}],
    })));
    let r = m.call("media_users", json!({"media": 4}));
    assert!(!is_error(&r), "{r}");
    assert!(text(&r).contains("\"regions\""), "{}", text(&r));
    assert!(text(&r).contains("\"event\":9"), "{}", text(&r));
    let r = m.call("plugins_rescan", json!({"scope": "new"}));
    assert!(!is_error(&r), "{r}");
    let runs = app.runs();
    assert_eq!(
        runs,
        vec![
            run_of(
                "selection.set",
                vec![
                    ("seq", ArgValue::Int(1)),
                    ("lanes", ArgValue::Text("2,3".into())),
                    ("start", ArgValue::Int(0)),
                    ("end", ArgValue::Int(15360)),
                    ("events", ArgValue::Text("7".into())),
                ]
            ),
            Command::CommandRun {
                id: "sequence.show".into(),
                args: vec![("seq".into(), ArgValue::Int(0))],
                window: Some(core_control::params::WindowRef::Number(2)),
            },
            run_of("media.users", vec![("media", ArgValue::Int(4))]),
            run_of(
                "plugins.rescan",
                vec![("scope", ArgValue::Text("new".into()))]
            ),
        ]
    );
    for (tool, args) in [
        ("selection_set", json!({})),
        ("selection_set", json!({"seq": 1, "start": 5})),
        ("selection_set", json!({"seq": 1, "lanes": "1,1"})),
        ("sequence_show", json!({"seq": -1})),
        ("media_users", json!({})),
        ("plugins_rescan", json!({"scope": "some"})),
        ("plugins_rescan", json!({})),
    ] {
        let r = m.call(tool, args.clone());
        assert!(is_error(&r), "{tool} {args}: {r}");
    }
    assert_eq!(app.runs().len(), 4, "no refused call reached the app");
}

/// Gap slice Task 19 (H3): `read_midi_notes` takes `kinds` to the app;
/// the text marks a note's channel, mute and per-note values, and lists
/// the controllers as `midi.write_controller` takes them back.
#[test]
fn notes_with_kinds_reach_the_app() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    app.script(Answer::Ok(json!({
        "doc": "d1", "seq": 1, "lane": 2, "name": "Keys",
        "notes": [[0, 60, 480, 100, 1, false], [15360, 64, 960, 90, 3, true]],
        "per_note": [{"note": 1, "offset": 0, "kind": "bend", "number": null, "value": 7}],
        "controllers": [
            {"tick": 0, "kind": "cc", "number": 7, "value": 100, "channel": 1},
            {"tick": 0, "kind": "bend", "number": null, "value": -8192, "channel": 1},
            {"tick": 7680, "kind": "cc", "number": 7, "value": 64, "channel": 1},
        ],
        "truncated": false,
    })));
    let r = m.call(
        "read_midi_notes",
        json!({"seq": 1, "lane": 2, "kinds": "cc, notes,bend"}),
    );
    assert!(!is_error(&r), "{r}");
    assert_eq!(
        app.seen(),
        vec![Command::CoProducerMidiNotes {
            seq: 1,
            lane: 2,
            range: None,
            kinds: vec!["notes".into(), "cc".into(), "bend".into()],
            window: None
        }]
    );
    assert_eq!(
        text(&r),
        "Track 2, Keys: 2 notes (start:pitch:length:velocity, 15360 ticks per quarter note):\n0:60:480:100 15360:64:960:90/ch3/muted/per-note:1\nControllers (tick:value):\ncc number 7, channel 1: 0:100 7680:64\nbend, channel 1: 0:-8192"
    );
    for kinds in [json!("poly"), json!("cc,cc"), json!(""), json!(3)] {
        let r = m.call(
            "read_midi_notes",
            json!({"seq": 1, "lane": 2, "kinds": kinds}),
        );
        assert!(is_error(&r), "{kinds}: {r}");
        assert!(text(&r).contains("kinds"), "{}", text(&r));
    }
    assert_eq!(app.seen().len(), 1);
}

/// Plugin-suite Task 7: `list_plugins` names the built-in effects first,
/// each with its category, and `plugin_params` shows a built-in's value
/// text, value names, reported values and presets.
#[test]
fn list_plugins_tool_text_names_builtins() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let mut comp = plugin_row("builtin:compressor", "Compressor", "", "built_in", "effect");
    comp["category"] = json!("dynamics");
    let mut verb = plugin_row("builtin:reverb", "Reverb", "", "built_in", "effect");
    verb["category"] = json!("reverb");
    app.script(Answer::Ok(json!({"plugins": [
        comp,
        verb,
        plugin_row("multi-q", "Multi-Q", "", "built_in", "effect"),
        plugin_row("clap:vizdaw.test.gain", "Test Gain", "Acme", "clap", "effect"),
    ], "truncated": false})));
    let t = text(&m.call("list_plugins", json!({})));
    let lines: Vec<&str> = t.lines().collect();
    assert_eq!(
        lines,
        [
            PLUGINS_HEAD,
            "- builtin:compressor: Compressor, built in, dynamics, effect",
            "- builtin:reverb: Reverb, built in, reverb, effect",
            "- multi-q: Multi-Q, built in, effect",
            "- clap:vizdaw.test.gain: Test Gain by Acme, effect",
        ]
    );
    app.script(Answer::Ok(json!({
        "doc": "d1", "slot": 4, "plugin": "builtin:compressor", "running": true,
        "params": [
            {"id": 1, "name": "Threshold", "min": -60.0, "max": 0.0, "value": -18.0,
             "stepped": false, "text": "-18.0 dB"},
            {"id": 7, "name": "Detector", "min": 0.0, "max": 1.0, "value": 1.0,
             "stepped": true, "text": "RMS", "choices": ["Peak", "RMS"]},
            {"id": 9, "name": "Gain Reduction", "min": 0.0, "max": 40.0, "value": 3.5,
             "stepped": false, "text": "3.5 dB", "read_only": true},
        ],
        "presets": ["Gentle Bus", "Vocal", "Drum Smash"],
    })));
    let t = text(&m.call("plugin_params", json!({"slot": 4})));
    let lines: Vec<&str> = t.lines().collect();
    assert_eq!(
        lines,
        [
            "Slot 4, builtin:compressor:",
            "- 1: Threshold = \u{2212}18 [-18.0 dB] (\u{2212}60 to 0)",
            "- 7: Detector = 1 [RMS] (0 to 1, 0 Peak, 1 RMS)",
            "- 9: Gain Reduction = 3.5 [3.5 dB] (0 to 40, read only)",
            "Presets (mixer.load_preset): Gentle Bus, Vocal, Drum Smash",
        ]
    );
}

/// Own presets Task 6: the composer's presets are listed apart from the
/// factory ones, and a long list is cut.
#[test]
fn plugin_params_lists_the_composers_presets() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let mut answer = |yours: Value| {
        app.script(Answer::Ok(json!({
            "doc": "d1", "slot": 4, "plugin": "builtin:compressor", "running": true,
            "params": [], "presets": ["Vocal"], "your_presets": yours,
        })));
        text(&m.call("plugin_params", json!({"slot": 4})))
    };
    let t = answer(json!(["Bass", "Lead"]));
    assert!(
        t.ends_with(
            "\nPresets (mixer.load_preset): Vocal\nThe composer's own presets (mixer.load_preset with from \"yours\"): Bass, Lead"
        ),
        "{t}"
    );
    let many: Vec<String> = (0..300).map(|i| format!("P{i}")).collect();
    let t = answer(json!(many));
    assert!(t.contains("P199") && !t.contains("P200"), "{t}");
    assert!(t.contains("100 more"), "{t}");
}

/// Co-Producer saves presets under new names only: the tool has no
/// `replace`, and says what Undo leaves.
#[test]
fn saving_a_preset_has_no_replace() {
    let dir = support_dir();
    let _app = FakeApp::start(dir.path());
    let mut m = Mcp::spawn(dir.path());
    let save = tool_named(&mut m, "mixer_save_preset");
    let params = save["inputSchema"]["properties"].as_object().unwrap();
    assert!(params.contains_key("slot") && params.contains_key("name"));
    assert!(!params.contains_key("replace"), "{save}");
    // Without a name the app would open a dialog, which no tool can answer.
    assert_eq!(save["inputSchema"]["required"], json!(["slot", "name"]));
    let r = m.call("mixer_save_preset", json!({"slot": 1}));
    assert_eq!(r["isError"], true, "{r}");
    assert!(text(&r).contains("missing `name`"), "{r}");
    let d = save["description"].as_str().unwrap();
    assert!(
        d.contains("it stays when the song or a request is undone"),
        "{d}"
    );
    // These go through `change`.
    let list = m.result("tools/list", json!({}));
    let names = list["tools"].as_array().unwrap();
    for id in [
        "mixer_load_preset",
        "mixer_rename_preset",
        "mixer_delete_preset",
    ] {
        assert!(!names.iter().any(|t| t["name"] == id), "{id}");
    }
}

/// Plugin-suite Task 9: the drums recipe puts the built-in Channel EQ on
/// the bus, not Multi-Q.
#[test]
fn mix_drums_names_the_channel_eq() {
    let d = support_dir();
    let _app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let t = text(&m.call("recipes", json!({"name": "mix_drums"})));
    assert!(
        t.contains(
            "- Put an EQ (builtin:channel-eq) and a compressor (builtin:compressor, or one from list_plugins) on the bus;"
        ),
        "{t}"
    );
    assert!(!t.contains("(multi-q)"), "{t}");
}

/// Plugin-suite Task 10: the shared reverb recipe names VizDAW's own
/// reverb and sets it fully wet.
#[test]
fn shared_reverb_names_the_builtin_reverb() {
    let d = support_dir();
    let _app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let t = text(&m.call("recipes", json!({"name": "shared_reverb"})));
    assert!(
        t.contains("put a reverb on it (builtin:reverb, or one from list_plugins)"),
        "{t}"
    );
    assert!(
        t.contains("builtin:reverb's Mix is param 2: set it to 100"),
        "{t}"
    );
    assert!(t.contains("mixer.set_param"), "{t}");
}

/// Plugin-suite Task 11: delay into reverb names VizDAW's own delay,
/// fully wet.
#[test]
fn delay_into_reverb_names_the_builtin_delay() {
    let d = support_dir();
    let _app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let t = text(&m.call("recipes", json!({"name": "delay_into_reverb"})));
    assert!(
        t.contains("builtin:delay, whose Mix is param 5: set it to 100 with mixer.set_param"),
        "{t}"
    );
    assert!(t.contains("or one from list_plugins"), "{t}");
}

/// Plugin-suite Task 13: the master limiter recipe is listed, is a
/// prompt, and asks, because the master is the composer's.
#[test]
fn master_limiter_recipe_is_listed_and_asks() {
    let d = support_dir();
    let _app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let list = text(&m.call("recipes", json!({})));
    assert!(
        list.contains("- master_limiter: Keep the master from clipping"),
        "{list}"
    );
    let t = text(&m.call("recipes", json!({"name": "master_limiter"})));
    assert_eq!(
        t,
        "Keep the master from clipping:\n\
         - Start a request with begin_request.\n\
         - Put builtin:limiter on the master with mixer.add_insert and load its preset \
         \"Master \u{2212}1 dBTP\" with mixer.load_preset in one change: the master is the \
         composer's, so they say yes.\n\
         - End the request with end_request, and tell the composer what was added and what changed."
    );
    let prompts = m.result("prompts/list", json!({}));
    assert!(
        prompts["prompts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["name"] == "master_limiter"),
        "{prompts}"
    );
    let got = m.result("prompts/get", json!({"name": "master_limiter"}));
    let p = got["messages"][0]["content"]["text"].as_str().unwrap();
    assert!(p.contains("so they say yes"), "{p}");
}

/// Plugin-suite Task 14: the dynamics recipes name VizDAW's own
/// compressor, and every bus recipe falls back to the built-ins.
#[test]
fn dynamics_recipes_name_the_builtin_compressor() {
    let d = support_dir();
    let _app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let drums = text(&m.call("recipes", json!({"name": "mix_drums"})));
    assert!(
        drums.contains("a compressor (builtin:compressor, or one from list_plugins) on the bus"),
        "{drums}"
    );
    let crush = text(&m.call("recipes", json!({"name": "parallel_compression"})));
    assert!(
        crush.contains(
            "builtin:compressor, load its preset \"Drum Smash\" (mixer.load_preset), \
             then set its Mix, param 10, to 100 (mixer.set_param)"
        ),
        "{crush}"
    );
    for name in [
        "mix_drums",
        "shared_reverb",
        "parallel_compression",
        "delay_into_reverb",
    ] {
        let t = text(&m.call("recipes", json!({"name": name})));
        assert!(
            t.contains("use VizDAW's built-in one (builtin:\u{2026})"),
            "{name}: {t}"
        );
        assert!(!t.contains("multi-q only"), "{name}: {t}");
    }
}

#[test]
fn show_mixer_says_how_loud_the_mix_is() {
    let (text, view) = vizdaw_mcp::tools::mixer_answer(&json!({
        "strips": [],
        "loudness": {"integrated_lufs": -14.2, "true_peak_dbtp": -1.0, "short_term_lufs": null},
    }));
    assert!(
        text.ends_with("Loudness since Play: -14.2 LUFS, true peak -1.0 dBTP"),
        "{text}"
    );
    assert_eq!(view["loudness"]["integrated_lufs"], -14.2);
    assert!(view["loudness"]["momentary_lufs"].is_null());
}

/// Hiding and locking tracks: `show_tracks` says which tracks are, in the
/// text and the structured answer, and the view tags them. Nothing says so
/// until the app offers them.
#[test]
fn show_tracks_says_what_is_locked_and_hidden() {
    use core_control::track_flags::OFFERED;
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    m.result(
        "initialize",
        json!({"protocolVersion": "2025-11-25", "capabilities": ui_caps(MIME)}),
    );
    app.script(doc_state(json!([
        {"id": 1, "name": "Keys", "kind": "midi", "co_producer": false, "hidden": false, "locked": false},
        {"id": 2, "name": "Bass", "kind": "midi", "co_producer": false, "hidden": false, "locked": true},
        {"id": 3, "name": "Pad", "kind": "midi", "co_producer": true, "hidden": true, "locked": true},
    ])));
    app.script(mixer_state(json!([])));
    let r = m.call("show_tracks", json!({}));
    let said = |words: &'static str| if OFFERED { words } else { "" };
    let t = text(&r);
    for line in [
        "- Track 1, Keys: midi, no destination\n".to_string(),
        format!(
            "- Track 2, Bass: midi, no destination{}\n",
            said(", locked")
        ),
        format!(
            "- Track 3, Pad: midi, no destination{} \u{2014} added by Co-Producer\n",
            said(", hidden, locked")
        ),
    ] {
        assert!(t.contains(&line), "{line:?}: {t}");
    }
    let tracks = &r["structuredContent"]["tracks"];
    for (i, hidden, locked) in [(0, false, false), (1, false, true), (2, true, true)] {
        for (name, on) in [("hidden", hidden), ("locked", locked)] {
            let want = (on && OFFERED).then_some(&Value::Bool(true));
            assert_eq!(tracks[i].get(name), want, "{i} {name}: {r}");
        }
    }
    let view = m.result("resources/read", json!({"uri": "ui://vizdaw/tracks"}));
    let html = view["contents"][0]["text"].as_str().unwrap();
    for word in ["Hidden", "Locked"] {
        assert!(html.contains(&format!("\"{word}\"")), "{word}");
    }
}

/// `change` and `apply_change` do not promise an always allowed app that an
/// unlock goes unasked.
#[test]
fn the_change_tools_tell_of_locks_when_offered() {
    use core_control::track_flags::OFFERED;
    let d = support_dir();
    let _app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    for name in ["change", "apply_change"] {
        let t = tool_named(&mut m, name);
        let about = t["description"].as_str().unwrap();
        assert!(about.contains(ASKS_TOO), "{name}: {about}");
        let locks = "It asks every time before a track is unlocked";
        assert_eq!(about.contains(locks), OFFERED, "{name}: {about}");
        assert_eq!(about.contains("locked"), OFFERED, "{name}: {about}");
    }
}

/// The app puts the unlocks first; a cut list keeps them.
#[test]
fn a_cut_list_keeps_the_unlocks() {
    let d = support_dir();
    let app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let row = |i: usize| {
        let change = if i < 3 { "unlocked" } else { "deleted" };
        json!({"thing": format!("Track {i}"), "change": change, "composers_work": true})
    };
    let items: Vec<Value> = (0..45).map(row).collect();
    app.script(Answer::Ok(
        json!({"token": preview_token(1), "needs_yes": true, "items": items}),
    ));
    let t = text(&m.call("change", json!({"commands": two_changes()})));
    let lines: Vec<&str> = t.lines().filter(|l| l.starts_with("- ")).collect();
    assert_eq!(lines.len(), 41, "{t}");
    assert!(lines[..3].iter().all(|l| l.ends_with(": unlocked")), "{t}");
}

/// The assistant may use the pattern commands as soon as the app offers
/// patterns; before that its list has none of them. The looper's are
/// offered in every song.
#[test]
fn the_list_follows_what_the_app_offers() {
    let d = support_dir();
    let _app = FakeApp::start(d.path());
    let mut m = Mcp::spawn(d.path());
    let r = m.result("resources/read", json!({"uri": "vizdaw://commands"}));
    let list: Value = serde_json::from_str(r["contents"][0]["text"].as_str().unwrap()).unwrap();
    let ids: Vec<&str> = list["commands"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    let has = |id: &str| ids.contains(&id);
    for id in [
        "pattern.get",
        "pattern.create",
        "pattern.set_steps",
        "pattern.set_row",
        "pattern.add_row",
        "pattern.remove_row",
        "pattern.row_up",
        "pattern.row_down",
        "pattern.spread",
        "pattern.turn",
        "pattern.set_swing",
        "pattern.to_notes",
        "pattern.from_notes",
        "editors.step_editor",
    ] {
        assert!(has(id), "{id} is not offered");
    }
    for id in core_control::pattern::SELECTED_IDS {
        assert!(!has(id), "{id} acts on what the assistant cannot see");
    }
    for id in core_control::looper::IDS {
        assert!(has(id), "{id} is not offered");
    }
    assert!(has("track.bounce_in_place"));
    for id in core_control::track_flags::IDS {
        assert_eq!(has(id), core_control::track_flags::OFFERED, "{id}");
    }
}
