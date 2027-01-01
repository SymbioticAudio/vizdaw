//! End to end for the GPUI app: launches it with the control channel in a
//! throwaway home, plays the demo, saves, quits, relaunches and reopens.
//! Ignored by default: it needs a window server and a built app. Run it
//! with
//!
//! ```text
//! scripts/make-gpui-app.sh   # macOS: target/VizDAW-GPUI.app
//! VIZDAW_E2E_APP=target/VizDAW-GPUI.app cargo test -p vizctl --test e2e_gpui -- --ignored --nocapture
//! # Linux: cargo build -p vizdaw-gpui -p vizdaw-scan --features vizdaw-gpui/screenshot, then
//! # VIZDAW_E2E_APP=target/debug/vizdaw-gpui (under xvfb-run -a, WAYLAND_DISPLAY unset)
//! ```
//!
//! The launch helper is copied from `e2e.rs` (only what is needed), not
//! shared. Playing is audible for a moment.

use core_control::client::{CallError, Client};
use serde_json::{Value, json};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use vizctl::launch::{LaunchOptions, Launched, launch, log_tail};

const WAIT_MS: u64 = 60_000;

struct App {
    launched: Launched,
    client: Client,
}

/// Whether `app` (a `.app`, or a binary in `X.app/Contents/MacOS/`) bundles
/// Multi-Q in `Contents/PlugIns`.
#[cfg(feature = "multiq-install")]
fn multiq_in_app(app: &std::path::Path) -> bool {
    let contents = if app.extension().is_some_and(|e| e == "app") {
        app.join("Contents")
    } else {
        match app.parent().and_then(|p| p.parent()) {
            Some(c) if c.file_name().is_some_and(|n| n == "Contents") => c.to_path_buf(),
            _ => return false,
        }
    };
    contents.join("PlugIns/Multi-Q.component").exists()
}

fn app_path() -> PathBuf {
    let app =
        std::env::var("VIZDAW_E2E_APP").expect("set VIZDAW_E2E_APP to the GPUI .app or its binary");
    let p = PathBuf::from(app);
    if p.is_absolute() {
        p
    } else {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(p)
    }
}

impl App {
    fn start(home: &std::path::Path, demo: bool) -> App {
        App::start_with(home, demo, &[])
    }

    /// As [`App::start`], with `extra` in the app's environment too.
    fn start_with(home: &std::path::Path, demo: bool, extra: &[(&str, &str)]) -> App {
        let mut env = vec![("VIZDAW_AUDIO".to_string(), "offline".to_string())];
        env.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        let launched = launch(&LaunchOptions {
            app: app_path(),
            home: Some(home.to_path_buf()),
            demo,
            timeout: Duration::from_secs(180),
            env,
        })
        .unwrap_or_else(|e| panic!("launch: {e}"));
        let client = Client::connect(&launched.socket).unwrap();
        App { launched, client }
    }

    fn call(&mut self, cmd: &str, params: Value) -> Value {
        let timeout = Duration::from_millis(WAIT_MS);
        self.client
            .call(cmd, params.clone(), timeout)
            .unwrap_or_else(|e| {
                panic!(
                    "{cmd} {params}: {e}\nlog:\n{}",
                    log_tail(&self.launched.log, 40)
                )
            })
    }

    fn call_err(&mut self, cmd: &str, params: Value) -> core_control::ControlError {
        match self
            .client
            .call(cmd, params, Duration::from_millis(WAIT_MS))
        {
            Err(CallError::Reply(e)) => e,
            other => panic!("{cmd}: expected an error, got {other:?}"),
        }
    }

    fn wait(&mut self, window: &Value, condition: Value) -> Value {
        let mut p = condition;
        p["timeout_ms"] = json!(WAIT_MS);
        p["window"] = window.clone();
        self.call("wait", p)
    }

    fn command(&mut self, id: &str, params: Value) -> Value {
        self.call("command.run", json!({"id": id, "params": params}))
    }

    fn quit(mut self) {
        assert_eq!(
            self.call("app.quit", json!({"discard": true}))["quitting"],
            true
        );
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            if let Ok(Some(status)) = self.launched.child.try_wait() {
                assert!(status.success(), "the app exited with {status}");
                return;
            }
            if Instant::now() > deadline {
                let _ = self.launched.child.kill();
                panic!(
                    "the app did not quit; log:\n{}",
                    log_tail(&self.launched.log, 40)
                );
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

#[cfg(unix)]
fn temp_home() -> tempfile::TempDir {
    let home = tempfile::Builder::new()
        .prefix("vzg")
        .tempdir_in("/tmp")
        .unwrap();
    // The temp dir takes the process umask (0775 under Ubuntu's 002);
    // launch wants a home nobody else can write to.
    std::fs::set_permissions(home.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    home
}

/// A private throwaway home under the temporary folder (Windows).
#[cfg(windows)]
fn temp_home() -> tempfile::TempDir {
    let home = tempfile::Builder::new().prefix("vzg").tempdir().unwrap();
    core_fsafe::make_private_dir(home.path()).unwrap();
    home
}

/// The first node (depth first) whose label is exactly `label`.
fn find_node(nodes: &Value, label: &str) -> Option<Value> {
    nodes.as_array().into_iter().flatten().find_map(|n| {
        if n["label"].as_str() == Some(label) {
            Some(n.clone())
        } else {
            find_node(&n["children"], label)
        }
    })
}

/// The first node whose label starts with `prefix`: its id and label.
fn labelled_like(nodes: &Value, prefix: &str) -> Option<(Value, String)> {
    nodes.as_array().into_iter().flatten().find_map(|n| {
        let l = n["label"].as_str().unwrap_or("");
        if l.starts_with(prefix) {
            Some((n["id"].clone(), l.to_string()))
        } else {
            labelled_like(&n["children"], prefix)
        }
    })
}

/// Polls the window's tree until `find` returns something.
fn wait_in_tree<T>(
    app: &mut App,
    window: &Value,
    what: &str,
    find: impl Fn(&Value) -> Option<T>,
) -> T {
    let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
    loop {
        let tree = app.call("ui.tree", json!({"window": window}));
        if let Some(found) = find(&tree["nodes"]) {
            return found;
        }
        assert!(
            Instant::now() < deadline,
            "no {what} within {WAIT_MS} ms in {tree}"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Polls `state.get target` until `ok` holds.
fn wait_for_state(
    app: &mut App,
    window: &Value,
    target: &str,
    ok: impl Fn(&Value) -> bool,
) -> Value {
    let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
    loop {
        let r = app.call("state.get", json!({"target": target, "window": window}));
        if ok(&r) {
            return r;
        }
        assert!(
            Instant::now() < deadline,
            "{target} state within {WAIT_MS} ms: {r}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The tracks of `state.get document`, as (kind, name).
fn track_list(app: &mut App, window: &Value) -> Vec<(String, String)> {
    let doc = app.call("state.get", json!({"target": "document", "window": window}));
    doc["lanes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            (
                l["kind"].as_str().unwrap_or("?").to_string(),
                l["name"].as_str().unwrap_or("?").to_string(),
            )
        })
        .collect()
}

/// The windows' numbers and kinds.
fn window_numbers(app: &mut App) -> Vec<(Value, Value)> {
    let w = app.call("state.get", json!({"target": "windows"}));
    w["windows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| (x["number"].clone(), x["kind"].clone()))
        .collect()
}

#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_demo_plays_saves_and_reopens() {
    let home = temp_home();
    let saved = home.path().join("t.vizdaw");

    let mut app = App::start(home.path(), true);
    app.command("transport.play_stop", json!({}));
    let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
    loop {
        let t = app.call("state.get", json!({"target": "transport"}));
        if t["playing"] == true {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "never started playing: {t}\nlog:\n{}",
            log_tail(&app.launched.log, 40)
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    // Stopped at once: the speakers are on.
    app.command("transport.play_stop", json!({}));
    let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
    while app.call("state.get", json!({"target": "transport"}))["playing"] != false {
        assert!(Instant::now() < deadline, "never stopped playing");
        std::thread::sleep(Duration::from_millis(100));
    }

    app.command("file.save_as", json!({"path": saved}));
    assert!(saved.exists(), "{} was not written", saved.display());
    app.quit();

    let mut app = App::start(home.path(), false);
    app.call("app.open", json!({"path": saved}));
    let windows = app.call("state.get", json!({"target": "windows"}));
    assert!(
        windows["windows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["title"] == "t"),
        "no window named t in {windows}"
    );
    app.quit();
}

/// Ported from `new_project_tracks_over_the_channel`: a new song opens with
/// "Sequence 1" and no tracks; the Add Track channel click only sets the
/// status; the three New Track commands, Undo, Duplicate, hostile parameters.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_new_project_tracks_over_the_channel() {
    use core_control::ErrorCode;
    let home = temp_home();
    let mut app = App::start(home.path(), false);
    let made = app.command("file.new", json!({}));
    let window = made["window"].clone();
    wait_in_tree(&mut app, &window, "Track Headers", |n| {
        find_node(n, "Track Headers")
    });

    // The start state: Sequence 1, selected, no tracks, and the add row.
    let doc = app.call("state.get", json!({"target": "document", "window": window}));
    let seqs = doc["sequences"].as_array().unwrap();
    assert_eq!(seqs.len(), 1, "{doc}");
    assert_eq!(seqs[0]["name"], "Sequence 1", "{doc}");
    assert_eq!(doc["selected_seq"], seqs[0]["id"], "{doc}");
    assert!(track_list(&mut app, &window).is_empty(), "{doc}");
    let add = wait_in_tree(&mut app, &window, "Add Track", |n| {
        find_node(n, "Add Track")
    });
    // A channel click on Add Track opens no menu: the status says what to
    // run instead, and the app answers at once.
    app.call("ui.click", json!({"window": window, "element": add["id"]}));
    let editor = wait_for_state(&mut app, &window, "editor", |e| {
        e["status"]
            .as_str()
            .is_some_and(|s| s.starts_with("Add Track opens a menu"))
    });
    assert_eq!(
        editor["status"],
        "Add Track opens a menu: use track.new_audio, track.new_instrument or track.new_midi over the control channel."
    );
    let t = Instant::now();
    app.call("state.get", json!({"target": "document", "window": window}));
    assert!(
        t.elapsed() < Duration::from_secs(2),
        "no modal menu holds the main thread"
    );
    // Dropped: the header column / Add Track row pixel checks (no ui.screenshot in GPUI yet).

    // The three kinds, below one another.
    for id in ["track.new_audio", "track.new_instrument", "track.new_midi"] {
        app.call("command.run", json!({"id": id, "window": window}));
    }
    let tracks = track_list(&mut app, &window);
    let kinds: Vec<&str> = tracks.iter().map(|t| t.0.as_str()).collect();
    assert_eq!(kinds, ["audio", "instrument", "midi"], "{tracks:?}");
    for prefix in [
        "Audio track, Audio 1",
        "Instrument track, Inst 1",
        "MIDI track, MIDI 1",
    ] {
        wait_in_tree(&mut app, &window, prefix, |n| labelled_like(n, prefix));
    }
    // Dropped: the first row's separator-line pixel check (no ui.screenshot in GPUI yet).

    // Undo removes the last one; Duplicate copies the first.
    app.call("command.run", json!({"id": "edit.undo", "window": window}));
    let tracks = track_list(&mut app, &window);
    assert_eq!(tracks.len(), 2, "{tracks:?}");
    let doc = app.call("state.get", json!({"target": "document", "window": window}));
    let first = doc["lanes"][0]["id"].clone();
    app.call(
        "command.run",
        json!({"id": "track.duplicate", "params": {"lane": first}, "window": window}),
    );
    let tracks = track_list(&mut app, &window);
    assert_eq!(tracks.len(), 3, "{tracks:?}");
    assert_eq!(tracks[1].1, "Audio 1 copy", "{tracks:?}");

    // Hostile parameters change nothing.
    let before = track_list(&mut app, &window);
    let e = app.call_err(
        "command.run",
        json!({"id": "track.new_audio", "params": {"seq": -1}, "window": window}),
    );
    assert_eq!(e.code, ErrorCode::InvalidParams, "{e}");
    assert_eq!(track_list(&mut app, &window), before);
    let e = app.call_err(
        "command.run",
        json!({"id": "track.new_audio", "params": {"seq": 999_999}, "window": window}),
    );
    assert_eq!(e.code, ErrorCode::Failed, "{e}");
    assert_eq!(track_list(&mut app, &window), before);
    let e = app.call_err(
        "command.run",
        json!({"id": "track.rename", "window": window}),
    );
    assert_eq!(e.code, ErrorCode::DialogRequired, "{e}");
    assert_eq!(track_list(&mut app, &window), before);
    let e = app.call_err(
        "command.run",
        json!({"id": "track.rename", "params": {"name": "   "}, "window": window}),
    );
    assert_eq!(e.code, ErrorCode::Failed, "{e}");
    assert_eq!(track_list(&mut app, &window), before);
    // Dropped: the ui.screenshot `live: "yes"` invalid-params check (no ui.screenshot in GPUI yet).
    app.quit();
}

/// Ported from `control_close_of_a_dirty_song_does_not_prompt`: `file.close`
/// over the channel closes a song with unsaved changes, untitled or saved,
/// at once.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_control_close_of_a_dirty_song_does_not_prompt() {
    use core_control::ErrorCode;
    let home = temp_home();
    let mut app = App::start(home.path(), false);
    let saved = home.path().join("Dirty.vizdaw");
    for save in [false, true] {
        let w = app.command("file.new", json!({}))["window"].clone();
        if save {
            app.call(
                "command.run",
                json!({"id": "file.save", "params": {"path": saved.display().to_string()}, "window": w}),
            );
        }
        // An edit: the song now has unsaved changes.
        app.call("command.run", json!({"id": "track.new_midi", "window": w}));
        let d = app.call("state.get", json!({"target": "document", "window": w}));
        assert_eq!(d["dirty"], true, "{d}");
        let before = window_numbers(&mut app);
        assert!(before.iter().any(|(n, _)| *n == w), "{before:?}");

        // The call returns within the normal timeout: no prompt waits.
        let started = Instant::now();
        let r = app.client.call(
            "command.run",
            json!({"id": "file.close", "window": w}),
            Duration::from_millis(WAIT_MS),
        );
        assert!(
            r.is_ok(),
            "file.close (saved: {save}): {r:?}\nlog:\n{}",
            log_tail(&app.launched.log, 40)
        );
        assert!(
            started.elapsed() < Duration::from_millis(WAIT_MS),
            "{:?}",
            started.elapsed()
        );

        // The window goes (a condition with a timeout, not a sleep).
        let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
        loop {
            let now = window_numbers(&mut app);
            if now.len() < before.len() && now.iter().all(|(n, _)| *n != w) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the window stayed (saved: {save}): {now:?}"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
        let e = app.call_err("state.get", json!({"target": "document", "window": w}));
        assert_eq!(e.code, ErrorCode::NoWindow, "{e}");
    }
    // Quitting meets no prompt either.
    app.quit();
}

/// Ported from `app_quit_refuses_while_a_song_is_unsaved`: `app.quit` without
/// `discard` replies `unsaved_changes` naming the song and the app keeps
/// running; with `discard: true` it quits.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_app_quit_refuses_while_a_song_is_unsaved() {
    use core_control::ErrorCode;
    let home = temp_home();
    let mut app = App::start(home.path(), false);
    let w = app.command("file.new", json!({}))["window"].clone();
    app.call("command.run", json!({"id": "track.new_midi", "window": w}));
    let d = app.call("state.get", json!({"target": "document", "window": w}));
    assert_eq!(d["dirty"], true, "{d}");
    let title = d["title"].as_str().unwrap().to_string();
    for params in [json!({}), json!({"discard": false})] {
        let e = app.call_err("app.quit", params);
        assert_eq!(e.code, ErrorCode::UnsavedChanges, "{e}");
        assert!(e.message.contains(&title), "names {title:?}: {e}");
    }
    // Still running, the song still open.
    app.call("ping", json!({}));
    let d = app.call("state.get", json!({"target": "document", "window": w}));
    assert_eq!(d["dirty"], true, "{d}");
    // `discard: true` quits (App::quit sends it).
    app.quit();
}

/// Opens the demo the way the Swift tests do and waits for its document.
fn start_demo(home: &std::path::Path) -> (App, Value) {
    let mut app = App::start(home, false);
    let opened = app.call("app.new_demo", json!({}));
    let window = opened["window"].clone();
    assert!(window.as_i64().is_some_and(|w| w > 0), "{opened}");
    app.wait(
        &window,
        json!({"condition": "documents_at_least", "count": 1}),
    );
    (app, window)
}

/// Polls the tree until the node labelled exactly `label` exists; returns
/// it (its `id`, `value` and `focused`).
fn wait_for_node(app: &mut App, window: &Value, label: &str) -> Value {
    wait_in_tree(app, window, label, |nodes| find_node(nodes, label))
}

/// Polls the tree until the node labelled `label` has the value `value`.
fn wait_for_value(app: &mut App, window: &Value, label: &str, value: &str) {
    let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
    loop {
        let n = wait_for_node(app, window, label);
        if n["value"].as_str() == Some(value) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{label} is not {value:?} within {WAIT_MS} ms: {n}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Polls `state.get editor` until `ok` holds; returns it.
fn wait_for_editor(
    app: &mut App,
    window: &Value,
    what: &str,
    ok: impl Fn(&Value) -> bool,
) -> Value {
    // `wait_for_state` names the target in its failure; `what` adds context.
    let _ = what;
    wait_for_state(app, window, "editor", ok)
}

/// The transport's tick, read until it is `tick`.
fn wait_for_tick(app: &mut App, window: &Value, tick: i64) {
    wait_for_state(app, window, "transport", |t| {
        t["tick"].as_i64() == Some(tick)
    });
}

/// The ID of the tree's button labelled (or titled) exactly "Play". GPUI's
/// role is `button` where the Swift app's was `AXButton`.
fn play_button(nodes: &Value) -> Option<Value> {
    nodes.as_array().into_iter().flatten().find_map(|n| {
        let exact = |k: &str| n[k].as_str() == Some("Play");
        if n["role"] == "button" && (exact("label") || exact("title")) {
            Some(n["id"].clone())
        } else {
            play_button(&n["children"])
        }
    })
}

/// Ported from `demo_play_screenshot_stop`, with its last step: List
/// (`editors.list`) opens the detail pane on the shown sequence, and
/// `wait detail_kind list` sees it.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_demo_play_screenshot_stop() {
    let home = temp_home();
    let (mut app, window) = start_demo(home.path());

    let doc = app.call("state.get", json!({"target": "document", "window": window}));
    let song = doc["sequences"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "Song")
        .unwrap_or_else(|| panic!("no Song in {doc}"))["id"]
        .clone();
    assert_eq!(doc["selected_seq"], song, "Song is selected");

    // A window number that names no window is `no_window` for every
    // command (spec 5.3).
    for (cmd, p) in [
        (
            "state.get",
            json!({"target": "document", "window": 999_999_999}),
        ),
        (
            "command.run",
            json!({"id": "transport.play_stop", "window": 999_999_999}),
        ),
        ("ui.tree", json!({"window": 999_999_999})),
    ] {
        let e = app.call_err(cmd, p);
        assert_eq!(e.code, core_control::ErrorCode::NoWindow, "{cmd}: {e}");
    }

    // A command that would open a dialog fails instead, naming it.
    let e = app.call_err("command.run", json!({"id": "file.save", "window": window}));
    assert_eq!(e.dialog.as_deref(), Some("Save"), "{e}");

    app.call(
        "command.run",
        json!({"id": "transport.play_stop", "window": window}),
    );
    app.wait(&window, json!({"condition": "playing"}));
    let t0 = app.call(
        "state.get",
        json!({"target": "transport", "window": window}),
    )["tick"]
        .as_i64()
        .unwrap();
    app.wait(
        &window,
        json!({"condition": "tick_at_least", "tick": t0 + 1}),
    );

    let shot = app.launched.home.join("playing.png");
    let r = app.call("ui.screenshot", json!({"window": window, "path": shot}));
    let png = std::fs::read(&shot).unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "a PNG");
    assert!(r["width"].as_u64().unwrap() >= 400, "{r}");
    // The screenshot shows text: the Bar readout's box holds bright glyph
    // pixels. Without GPUI's `font-kit` feature the macOS build drew no
    // text at all while every tree-based check still passed.
    let ws = app.call("state.get", json!({"target": "windows"}));
    let frame_w = ws["windows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["number"] == window)
        .unwrap_or_else(|| panic!("no window {window} in {ws}"))["frame"]["width"]
        .as_f64()
        .unwrap();
    let img = image::open(&shot).unwrap().to_rgb8();
    let scale = f64::from(img.width()) / frame_w;
    let bar = wait_for_node(&mut app, &window, "Bar Readout");
    let f = &bar["frame"];
    let (x0, y0) = (f["x"].as_f64().unwrap(), f["y"].as_f64().unwrap());
    let (w, h) = (f["width"].as_f64().unwrap(), f["height"].as_f64().unwrap());
    let mut bright = 0;
    for y in (y0 * scale) as u32..((y0 + h) * scale) as u32 {
        for x in (x0 * scale) as u32..((x0 + w) * scale) as u32 {
            if x < img.width()
                && y < img.height()
                && img.get_pixel(x, y).0.iter().all(|&c| c > 0xb0)
            {
                bright += 1;
            }
        }
    }
    assert!(
        bright >= 20,
        "no text drawn in the Bar readout ({bright} bright pixels) in {}",
        shot.display()
    );

    app.call(
        "command.run",
        json!({"id": "transport.play_stop", "window": window}),
    );
    app.wait(&window, json!({"condition": "stopped"}));

    let tree = app.call("ui.tree", json!({"window": window}));
    let found = vizctl::cli::find_in_tree(&tree, "Arrangement");
    assert!(
        !found["matches"].as_array().unwrap().is_empty(),
        "no Arrangement in the tree"
    );

    app.call(
        "command.run",
        json!({"id": "editors.list", "window": window}),
    );
    app.wait(&window, json!({"condition": "detail_kind", "kind": "list"}));
    app.quit();
}

/// Events into the app's own window: a click on the toolbar's Play button
/// plays, Space (the Transport menu's key) stops.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_click_play_and_press_space() {
    let home = temp_home();
    let (mut app, window) = start_demo(home.path());
    // The toolbar may come up after the window (slow runners): poll the
    // tree for the button labelled exactly "Play".
    let id = wait_in_tree(&mut app, &window, "Play button", play_button);
    app.call("ui.click", json!({"window": window, "element": id}));
    app.wait(&window, json!({"condition": "playing"}));
    app.call("ui.key", json!({"window": window, "key": "space"}));
    app.wait(&window, json!({"condition": "stopped"}));
    app.quit();
}

/// With Loop on, playing past the end of the sequence wraps to bar 1
/// instead of stopping.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_loop_wraps_at_the_end() {
    let home = temp_home();
    let (mut app, window) = start_demo(home.path());
    let run = |app: &mut App, id: &str, params: Value| {
        app.call(
            "command.run",
            json!({"id": id, "window": window, "params": params}),
        )
    };
    let button = wait_for_node(&mut app, &window, "Loop")["id"].clone();
    app.call("ui.click", json!({"window": window, "element": button}));
    for _ in 0..11 {
        run(&mut app, "transport.fast_forward", json!({}));
    }
    run(&mut app, "transport.play", json!({}));
    app.wait(&window, json!({"condition": "playing"}));
    std::thread::sleep(Duration::from_millis(5000));
    let t = app.call(
        "state.get",
        json!({"target": "transport", "window": window}),
    );
    assert_eq!(t["playing"], true, "the loop ended at the end: {t}");
    app.quit();
}

/// Ported from `transport_jumps_readouts_and_fields_over_the_channel`,
/// steps 0-7 (step 7, a typed Punch In refuses Record, from slice 8b).
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_transport_jumps_readouts_and_fields_over_the_channel() {
    use core_control::ErrorCode;
    const BAR: i64 = 61_440;
    let home = temp_home();
    // The demo's shown sequence: 4/4 at 120 BPM over its first ten bars.
    let (mut app, w) = start_demo(home.path());
    let tick = |app: &mut App| {
        app.call("state.get", json!({"target": "transport", "window": w}))["tick"]
            .as_i64()
            .unwrap()
    };
    let click = |app: &mut App, label: &str, mods: Value| {
        let n = wait_for_node(app, &w, label);
        app.call(
            "ui.click",
            json!({"window": w, "element": n["id"], "modifiers": mods}),
        );
    };
    // One click in a field selects all its text, so what is typed
    // replaces it.
    let select_field = |app: &mut App, label: &str| click(app, label, json!([]));
    let no_alert = |app: &mut App| {
        let ws = app.call("state.get", json!({"target": "windows"}));
        assert_eq!(ws["alerts"].as_array().unwrap().len(), 0, "{ws}");
        let doc = app.call("state.get", json!({"target": "document", "window": w}));
        assert!(doc["alert"].is_null(), "no dialog: {doc}");
    };

    // A bar of just what this test reads, so nothing folds into the
    // overflow button in a small window.
    app.call(
        "command.run",
        json!({"id": "ui.set_transport_bar",
            "params": {"items": "cluster,bar,time,tempo,signature,position_field"}}),
    );

    // 1. The readouts at the start.
    wait_for_tick(&mut app, &w, 0);
    let t0 = app.call("state.get", json!({"target": "transport", "window": w}));
    let bbu0 = t0["position"].as_str().unwrap().to_string();
    assert_eq!(bbu0, "1.1.0", "{t0}");
    wait_for_value(&mut app, &w, "Bar Readout", &bbu0);
    wait_for_value(&mut app, &w, "Time Readout", "0:00.000");
    wait_for_value(&mut app, &w, "Tempo Readout", "120.00");
    wait_for_value(&mut app, &w, "Signature Readout", "4/4");

    // 2. A click on Fast Forward goes one bar; the command another;
    // Rewind one back; Return to Start to 0; Rewind at 0 stays there.
    click(&mut app, "Fast Forward", json!([]));
    wait_for_tick(&mut app, &w, BAR);
    wait_for_value(&mut app, &w, "Time Readout", "0:02.000");
    app.call(
        "command.run",
        json!({"id": "transport.fast_forward", "window": w}),
    );
    wait_for_tick(&mut app, &w, 2 * BAR);
    click(&mut app, "Rewind", json!([]));
    wait_for_tick(&mut app, &w, BAR);
    click(&mut app, "Return to Start", json!([]));
    wait_for_tick(&mut app, &w, 0);
    wait_for_value(&mut app, &w, "Bar Readout", &bbu0);
    click(&mut app, "Rewind", json!([]));
    assert_eq!(tick(&mut app), 0, "Rewind stops at bar 1");
    no_alert(&mut app);

    // 3. A shift-click with no marker: the status line says so, nothing moves.
    click(&mut app, "Fast Forward", json!(["shift"]));
    let e = wait_for_editor(&mut app, &w, "no marker", |e| {
        e["status"] == "No marker after the position."
    });
    assert_eq!(tick(&mut app), 0, "{e}");
    no_alert(&mut app);

    // 4. Shift-. one bar on, the keypad's minus one bar back.
    app.call(
        "ui.key",
        json!({"window": w, "key": ".", "modifiers": ["shift"]}),
    );
    wait_for_tick(&mut app, &w, BAR);
    app.call("ui.key", json!({"window": w, "key": "keypad_minus"}));
    wait_for_tick(&mut app, &w, 0);

    // 5. Hostile parameters are refused and move nothing.
    for (id, params) in [
        ("transport.rewind", json!({"bars": 2})),
        ("transport.fast_forward", json!("x")),
    ] {
        let e = app.call_err(
            "command.run",
            json!({"id": id, "params": params, "window": w}),
        );
        assert_eq!(e.code, ErrorCode::InvalidParams, "{id} {params}: {e}");
        assert_eq!(tick(&mut app), 0, "{id} {params}");
    }
    no_alert(&mut app);

    // 6. A typed position is cancelled by a click on a view that never
    // takes the keyboard, and by one on the arrangement (which does);
    // Return commits (the click selects all, so no stale digit is left).
    let old = wait_for_node(&mut app, &w, "Position")["value"].clone();
    for away in ["Bar Readout", "Arrangement"] {
        click(&mut app, "Position", json!([]));
        app.call("ui.key", json!({"window": w, "text": "5"}));
        // The typed text replaced the old one before the click away, so
        // the wait below sees the cancel and not a click that never began
        // an edit.
        wait_for_value(&mut app, &w, "Position", "5");
        click(&mut app, away, json!([]));
        let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
        loop {
            let n = wait_for_node(&mut app, &w, "Position");
            if n["value"] == old {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "a click on {away} leaves Position showing {old}: {n}"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(tick(&mut app), 0, "a click on {away} commits nothing");
    }
    select_field(&mut app, "Position");
    app.call("ui.key", json!({"window": w, "text": "5\n"}));
    wait_for_tick(&mut app, &w, 4 * BAR);

    // 7. A typed bar Punch In refuses Record: a real click on the bar's
    // Record keeps the draft and the keyboard, and Return then sets the
    // punch. The bar's Punch In shares its label with the record
    // popover's, so it is looked up outside the "Record Options" group.
    const DRAFT: &str = "Press Return to set the punch, or Esc to discard it.";
    let recording = |app: &mut App| {
        app.call("state.get", json!({"target": "record", "window": w}))["recording"].clone()
    };
    let punch_in = |e: &Value| e["transport"]["punch_in"].clone();
    let bar_punch_in = |app: &mut App| {
        wait_in_tree(app, &w, "the bar's Punch In", |n| {
            find_node_outside(n, "Punch In", "Record Options")
        })
    };
    // The default bar has no Punch fields: a short bar with them, so they
    // show in this window before anything folds.
    app.call(
        "command.run",
        json!({"id": "ui.set_transport_bar",
            "params": {"items": "cluster,edit_fields,punch_fields"}}),
    );
    let before = punch_in(&app.call("state.get", json!({"target": "editor", "window": w})));
    let n = bar_punch_in(&mut app);
    app.call("ui.click", json!({"window": w, "element": n["id"]}));
    app.call("ui.key", json!({"window": w, "text": "3"}));
    click(&mut app, "Record", json!([]));
    wait_for_editor(&mut app, &w, "Record refused", |e| e["status"] == DRAFT);
    assert_eq!(recording(&mut app), false, "nothing records");
    let e = app.call("state.get", json!({"target": "editor", "window": w}));
    assert_eq!(punch_in(&e), before, "the punch is not set yet: {e}");
    let n = bar_punch_in(&mut app);
    assert_eq!(n["focused"], true, "Punch In keeps the keyboard: {n}");
    app.call("ui.key", json!({"window": w, "key": "return"}));
    wait_for_editor(&mut app, &w, "the punch set", |e| {
        e["transport"]["punch_in"] == 2 * BAR
    });
    // The channel's (and a surface's) transport.record refuses the same way.
    let n = bar_punch_in(&mut app);
    app.call("ui.click", json!({"window": w, "element": n["id"]}));
    app.call("ui.key", json!({"window": w, "text": "4"}));
    let e = app.call_err(
        "command.run",
        json!({"id": "transport.record", "window": w}),
    );
    assert_eq!(e.code, ErrorCode::Failed, "{e}");
    assert_eq!(e.message, DRAFT, "{e}");
    assert_eq!(recording(&mut app), false, "nothing records");
    app.call("ui.key", json!({"window": w, "key": "escape"}));
    let n = bar_punch_in(&mut app);
    let e = app.call("state.get", json!({"target": "editor", "window": w}));
    assert_eq!(
        e["transport"]["punch_in"],
        2 * BAR,
        "Esc sets nothing: {e} {n}"
    );
    assert_eq!(tick(&mut app), 4 * BAR);
    no_alert(&mut app);
    app.quit();
}

/// The label of the demo's Chords regions, up to their bar: "MIDI region
/// Chords on Chords, bar 1". Since slice midi-regions the demo's notes sit
/// in MIDI regions, one a bar on Chords (the builder inserts each chord
/// where no region is yet), so the first match is bar 1's.
const CHORDS_REGION: &str = "MIDI region Chords on Chords, ";

/// The ID of the first box node on track `track`: a MIDI region ("MIDI
/// region … on <track>, …"), a block of loose events ("Block on <track>,
/// …") or a reference ("Reference to … on <track>, …").
fn block_on(nodes: &Value, track: &str) -> Option<Value> {
    let on = format!(" on {track}, ");
    nodes.as_array().into_iter().flatten().find_map(|n| {
        let l = n["label"].as_str().unwrap_or("");
        let boxed = ["MIDI region ", "Block on ", "Reference to "]
            .iter()
            .any(|p| l.starts_with(p));
        if boxed && l.contains(&on) {
            Some(n["id"].clone())
        } else {
            block_on(&n["children"], track)
        }
    })
}

/// `state.get selection` of window `w`.
fn selection(app: &mut App, w: &Value) -> Value {
    app.call("state.get", json!({"target": "selection", "window": w}))
}

/// Polls `state.get document` until its undo label is `label`.
fn wait_for_undo(app: &mut App, w: &Value, label: &str) {
    wait_for_state(app, w, "document", |d| d["undo"].as_str() == Some(label));
}

/// A double-click on the Tempo and Sig readouts edits them in place: a bad
/// value stays open with the reason, Return sets the tempo and the meter
/// at the playhead, one undo step each, and the List shows them at once.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_edits_the_tempo_and_signature_on_the_bar() {
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());
    let edit = |app: &mut App, label: &str, typed: &str| {
        let field = wait_in_tree(app, &w, label, |n| find_role(n, "textfield", label));
        app.call(
            "ui.click",
            json!({"window": w, "element": field["id"], "count": 2}),
        );
        wait_in_tree(app, &w, "the open field", |n| {
            find_role(n, "textfield", label).filter(|f| f["focused"] == true)
        });
        app.call("ui.key", json!({"window": w, "text": typed}));
        app.call("ui.key", json!({"window": w, "key": "return"}));
    };
    // The whole song's tempo: the demo has one point.
    edit(&mut app, "Tempo Readout", "3");
    wait_for_editor(&mut app, &w, "the refusal", |e| {
        e["status"] == "Tempo must be 5 to 999 BPM."
    });
    let open = wait_for_node(&mut app, &w, "Tempo Readout");
    assert_eq!(open["focused"], true, "{open}");
    app.call("ui.key", json!({"window": w, "key": "escape"}));
    wait_for_value(&mut app, &w, "Tempo Readout", "120.00");
    edit(&mut app, "Tempo Readout", "98,5");
    wait_for_value(&mut app, &w, "Tempo Readout", "98.50");
    wait_for_undo(&mut app, &w, "Set Tempo");
    edit(&mut app, "Signature Readout", "2/2");
    wait_for_value(&mut app, &w, "Signature Readout", "2/2");
    wait_for_undo(&mut app, &w, "Set Meter");
    for (label, value) in [("Signature Readout", "4/4"), ("Tempo Readout", "120.00")] {
        app.call("command.run", json!({"id": "edit.undo", "window": w}));
        wait_for_value(&mut app, &w, label, value);
    }
    app.quit();
}

/// Blocks select by element (⇧ adds a second track), a click on empty
/// canvas by point clears the selection, a double-click opens the block in
/// the last-used editor (the Piano Roll at first), and List (⌘2) shows the
/// same block in the List.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_blocks_select_and_open_in_the_list() {
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());
    let (chords, _) = wait_in_tree(&mut app, &w, "the Chords block", |n| {
        labelled_like(n, CHORDS_REGION)
    });
    // Groove's block is a reference ("Reference to … on Groove, …").
    let groove = wait_in_tree(&mut app, &w, "the Groove block", |n| block_on(n, "Groove"));
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    let seq = doc["selected_seq"].clone();
    let chords_lane = doc["lanes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["name"] == "Chords")
        .map(|l| l["id"].clone())
        .expect("a Chords track");

    app.call("ui.click", json!({"window": w, "element": chords}));
    let s = selection(&mut app, &w);
    assert!(!s["events"].as_array().unwrap().is_empty(), "{s}");
    assert_eq!(
        s["lanes"],
        json!([{"seq": seq, "lane": chords_lane}]),
        "{s}"
    );
    assert!(s["time_range"].is_object(), "{s}");

    app.call(
        "ui.click",
        json!({"window": w, "element": groove, "modifiers": ["shift"]}),
    );
    let s = selection(&mut app, &w);
    assert_eq!(s["lanes"].as_array().unwrap().len(), 2, "{s}");

    // Below the two tracks the canvas is empty.
    let canvas = wait_for_node(&mut app, &w, "Arrangement");
    let f = &canvas["frame"];
    let x = f["x"].as_f64().unwrap() + 30.;
    let y = f["y"].as_f64().unwrap() + f["height"].as_f64().unwrap() - 10.;
    app.call("ui.click", json!({"window": w, "point": {"x": x, "y": y}}));
    let s = selection(&mut app, &w);
    assert!(s["lanes"].as_array().unwrap().is_empty(), "{s}");
    assert!(s["events"].as_array().unwrap().is_empty(), "{s}");
    assert!(s["time_range"].is_null(), "{s}");

    app.call(
        "ui.click",
        json!({"window": w, "element": chords, "count": 2}),
    );
    app.wait(
        &w,
        json!({"condition": "detail_kind", "kind": "piano_roll"}),
    );
    let e = app.call("state.get", json!({"target": "editor", "window": w}));
    let d = &e["detail"];
    assert_eq!(d["kind"], "piano_roll", "{e}");
    assert_eq!(d["seq"], seq, "{e}");
    assert_eq!(d["lane"], chords_lane, "{e}");
    assert!(
        d["start"].is_i64() && d["end"].is_i64(),
        "a block target: {e}"
    );
    let block = d.clone();

    app.call("command.run", json!({"id": "editors.list", "window": w}));
    app.wait(&w, json!({"condition": "detail_kind", "kind": "list"}));
    let e = app.call("state.get", json!({"target": "editor", "window": w}));
    let d = &e["detail"];
    assert_eq!(d["kind"], "list", "{e}");
    for k in ["seq", "lane", "start", "end"] {
        assert_eq!(d[k], block[k], "{k}: {e}");
    }
    app.quit();
}

/// A node's tree path: its id before the `:` (`ui.tree` is flat; a
/// child's path extends its container's, "4.3.2" → "4.3.2.0").
fn path_of(n: &Value) -> Option<&str> {
    n["id"].as_str()?.split(':').next()
}

/// Whether node `n` lies inside the container at `path`.
fn under(n: &Value, path: &str) -> bool {
    path_of(n).is_some_and(|p| p.starts_with(&format!("{path}.")))
}

/// The nodes inside the first node labelled exactly `label` (a group),
/// as a flat list.
fn children_of(nodes: &Value, label: &str) -> Option<Value> {
    let group = find_node(nodes, label)?;
    let path = path_of(&group)?.to_owned();
    let inside = nodes.as_array()?.iter().filter(|n| under(n, &path));
    Some(Value::Array(inside.cloned().collect()))
}

/// The first node of role `group` labelled exactly `label` (the bottom
/// pane, not the transport bar's toggle of the same name).
fn find_group(nodes: &Value, label: &str) -> Option<Value> {
    nodes
        .as_array()?
        .iter()
        .find(|n| n["role"] == "group" && n["label"].as_str() == Some(label))
        .cloned()
}

/// The first node labelled exactly `label` outside the group labelled
/// `outside` (the arrangement's tool bar, not the roll's).
fn find_node_outside(nodes: &Value, label: &str, outside: &str) -> Option<Value> {
    let excluded = find_group(nodes, outside).and_then(|g| path_of(&g).map(str::to_owned));
    nodes.as_array()?.iter().find_map(|n| {
        let inside = excluded.as_deref().is_some_and(|p| under(n, p));
        (!inside && n["label"].as_str() == Some(label)).then(|| n.clone())
    })
}

/// A note of the Piano Roll's canvas (List rows are also "Note …", so
/// only the "Piano Roll" group is searched): its id and label.
fn roll_note(nodes: &Value) -> Option<(Value, String)> {
    labelled_like(&children_of(nodes, "Piano Roll")?, "Note ")
}

/// The Piano Roll (⌘1) on the demo: its notes are in the tree, a note
/// clicked is the selection (with its track), Delete deletes it, Undo
/// brings it back.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_the_piano_roll_draws_selects_and_deletes() {
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());
    app.call(
        "command.run",
        json!({"id": "editors.piano_roll", "window": w}),
    );
    app.wait(
        &w,
        json!({"condition": "detail_kind", "kind": "piano_roll"}),
    );
    wait_for_node(&mut app, &w, "Piano Roll");
    let (note, label) = wait_in_tree(&mut app, &w, "a roll note", roll_note);
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    let seq = doc["selected_seq"].clone();
    let lanes: Vec<Value> = doc["lanes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["id"].clone())
        .collect();

    app.call("ui.click", json!({"window": w, "element": note}));
    let s = selection(&mut app, &w);
    assert_eq!(s["events"].as_array().unwrap().len(), 1, "{label}: {s}");
    let sel_lanes = s["lanes"].as_array().unwrap();
    assert_eq!(sel_lanes.len(), 1, "{label}: {s}");
    assert_eq!(sel_lanes[0]["seq"], seq, "{s}");
    assert!(lanes.contains(&sel_lanes[0]["lane"]), "{s} in {doc}");
    assert!(s["time_range"].is_null(), "{s}");
    let selected = wait_in_tree(&mut app, &w, "the clicked note", |n| {
        children_of(n, "Piano Roll").and_then(|c| find_node(&c, &label))
    });
    assert_eq!(selected["selected"], true, "{selected}");

    // The canvas has the keyboard: Delete deletes the selected note.
    app.call("ui.key", json!({"window": w, "key": "delete"}));
    wait_for_undo(&mut app, &w, "Delete Events");

    app.call("command.run", json!({"id": "edit.undo", "window": w}));
    wait_for_state(&mut app, &w, "document", |d| {
        d["undo"].as_str() != Some("Delete Events")
    });
    wait_in_tree(&mut app, &w, "the note back", |n| {
        children_of(n, "Piano Roll").and_then(|c| find_node(&c, &label))
    });
    app.quit();
}

/// The arrangement's Delete and Select All (B-017): a clicked block, Delete
/// deletes it as one "Delete Events" step and Undo brings it back; Select
/// All selects every event of the sequence and Delete deletes them all.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_the_arrangement_deletes_and_selects_all() {
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());
    let (chords, label) = wait_in_tree(&mut app, &w, "the Chords block", |n| {
        labelled_like(n, CHORDS_REGION)
    });
    app.call("ui.click", json!({"window": w, "element": chords}));
    let one = selection(&mut app, &w)["events"].as_array().unwrap().len();
    assert!(one > 0, "the block's events are selected");

    app.call("ui.key", json!({"window": w, "key": "delete"}));
    wait_for_undo(&mut app, &w, "Delete Events");
    app.call("command.run", json!({"id": "edit.undo", "window": w}));
    wait_for_state(&mut app, &w, "document", |d| {
        d["undo"].as_str() != Some("Delete Events")
    });
    wait_in_tree(&mut app, &w, "the block back", |n| find_node(n, &label));

    // Select All, then Delete: every event of the sequence, one step.
    app.call(
        "ui.key",
        json!({"window": w, "key": "a", "modifiers": [SECONDARY]}),
    );
    let all = selection(&mut app, &w)["events"].as_array().unwrap().len();
    assert!(all > one, "{all} events selected, one block had {one}");
    app.call("ui.key", json!({"window": w, "key": "forward_delete"}));
    wait_for_undo(&mut app, &w, "Delete Events");
    app.call("command.run", json!({"id": "edit.undo", "window": w}));
    wait_for_state(&mut app, &w, "document", |d| {
        d["undo"].as_str() != Some("Delete Events")
    });
    wait_in_tree(&mut app, &w, "the block back", |n| find_node(n, &label));
    app.quit();
}

/// The Pencil chosen in the arrangement's tool bar, a click on a Chords
/// region opens the Piano Roll on that region with its notes; the Pencil
/// stays on.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_the_pencil_opens_the_roll() {
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());
    let pencil = wait_in_tree(&mut app, &w, "the arrangement's Pencil", |n| {
        find_node_outside(n, "Pencil", "Bottom Pane")
    });
    app.call("ui.click", json!({"window": w, "element": pencil["id"]}));
    wait_for_editor(&mut app, &w, "the pencil", |e| e["tool"] == "pencil");

    // Just inside the first Chords region's start: bar 1.
    let (_, chords) = wait_in_tree(&mut app, &w, "the Chords block", |n| {
        labelled_like(n, CHORDS_REGION)
    });
    let block = wait_for_node(&mut app, &w, &chords);
    let f = &block["frame"];
    let x = f["x"].as_f64().unwrap() + 4.;
    let y = f["y"].as_f64().unwrap() + f["height"].as_f64().unwrap() / 2.;
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    let seq = doc["selected_seq"].clone();
    let chords_lane = doc["lanes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["name"] == "Chords")
        .map(|l| l["id"].clone())
        .expect("a Chords track");

    app.call("ui.click", json!({"window": w, "point": {"x": x, "y": y}}));
    app.wait(
        &w,
        json!({"condition": "detail_kind", "kind": "piano_roll"}),
    );
    let e = app.call("state.get", json!({"target": "editor", "window": w}));
    let d = &e["detail"];
    assert_eq!(d["kind"], "piano_roll", "{e}");
    assert_eq!(d["seq"], seq, "{e}");
    assert_eq!(d["lane"], chords_lane, "{e}");
    // Slice midi-regions Task 14: the Pencil on a region opens the roll
    // on that region (bar 1's Chords region), not on the whole track.
    assert_eq!(d["start"], 0, "a region target: {e}");
    assert_eq!(d["end"], 61_440, "a region target, one bar: {e}");
    assert_eq!(e["tool"], "pencil", "{e}");
    let s = selection(&mut app, &w);
    assert_eq!(
        s["lanes"],
        json!([{"seq": seq, "lane": chords_lane}]),
        "{s}"
    );
    wait_in_tree(&mut app, &w, "the roll's notes", roll_note);
    app.quit();
}

/// The List over the channel: a note row's Position typed (Return edits
/// it, Return commits), Insert Event, Delete from the table, Undo, and
/// Close Detail Editor.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_the_list_edits_inserts_and_deletes() {
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());
    app.call("command.run", json!({"id": "editors.list", "window": w}));
    app.wait(&w, json!({"condition": "detail_kind", "kind": "list"}));
    wait_for_node(&mut app, &w, "Event List");
    let (row, label) = wait_in_tree(&mut app, &w, "a note row", |n| labelled_like(n, "Note "));
    app.call("ui.click", json!({"window": w, "element": row}));
    let s = selection(&mut app, &w);
    assert_eq!(s["events"].as_array().unwrap().len(), 1, "{label}: {s}");

    // Return edits the row's Position; Return commits it.
    app.call("ui.key", json!({"window": w, "key": "return"}));
    app.call("ui.key", json!({"window": w, "text": "5"}));
    app.call("ui.key", json!({"window": w, "key": "return"}));
    wait_for_undo(&mut app, &w, "Move Events");

    app.call(
        "command.run",
        json!({"id": "editors.insert_event", "window": w}),
    );
    wait_for_undo(&mut app, &w, "Insert Events");

    // The table keeps the keyboard: Delete deletes the inserted row.
    app.call("ui.key", json!({"window": w, "key": "delete"}));
    wait_for_undo(&mut app, &w, "Delete Events");

    app.call("command.run", json!({"id": "edit.undo", "window": w}));
    wait_for_undo(&mut app, &w, "Insert Events");

    app.call(
        "command.run",
        json!({"id": "editors.close_detail", "window": w}),
    );
    app.wait(&w, json!({"condition": "detail_kind", "kind": "none"}));
    app.quit();
}

/// Ported from the G-snap step of `keys_drive_step_entry_locators_and_bindings`:
/// the grid starts on quarters, and G turns it off.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_g_toggles_snap() {
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());
    let e = wait_for_editor(&mut app, &w, "snap on", |e| e["snap"]["enabled"] == true);
    assert_eq!(e["snap"]["division"], "quarter");
    app.call("ui.key", json!({"window": w, "key": "g"}));
    wait_for_editor(&mut app, &w, "snap off", |e| e["snap"]["enabled"] == false);
    app.quit();
}

// Slice 6a: the mixer over the channel. Slice 6b's groups, VCAs, sends,
// MIDI strips and the left pane's strip follow these.

/// The pane `pane` of main view `main` in a `state.get layout` answer.
fn layout_pane(layout: &Value, main: &str, pane: &str) -> Value {
    layout["views"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["main"] == main)
        .and_then(|v| {
            v["panes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|p| p["pane"] == pane)
        })
        .unwrap_or_else(|| panic!("no {main} {pane} in {layout}"))
        .clone()
}

/// The windows of kind `mixer`.
fn mixer_windows(app: &mut App) -> Vec<Value> {
    window_numbers(app)
        .into_iter()
        .filter(|(_, k)| k == "mixer")
        .map(|(n, _)| n)
        .collect()
}

/// Polls until a Mixer window is listed; its number.
fn wait_for_mixer_window(app: &mut App) -> Value {
    let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
    loop {
        if let Some(n) = mixer_windows(app).into_iter().next() {
            return n;
        }
        assert!(Instant::now() < deadline, "no mixer window opened");
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Ported from `touch_writes_a_fader_over_the_channel`: the synth's fader
/// in Touch, touched, moved and released over the channel while playing,
/// lands at Stop as one "Write Automation" step in a lane "Built-in Synth
/// Fader"; hostile gestures are refused before anything changes.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_touch_writes_a_fader_over_the_channel() {
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());
    let state = app.call("state.get", json!({"target": "automation", "window": w}));
    assert_eq!(state["suspended"], false, "{state}");
    let synth = state["modes"][0]["strip"]
        .as_u64()
        .expect("the synth strip first");
    let run = |app: &mut App, id: &str, params: Value| {
        app.call(
            "command.run",
            json!({"id": id, "params": params, "window": w}),
        )
    };
    run(
        &mut app,
        "automation.set_mode",
        json!({"strips": synth.to_string(), "mode": "touch"}),
    );
    let state = app.call("state.get", json!({"target": "automation", "window": w}));
    assert_eq!(state["modes"][0]["mode"], "touch", "{state}");
    for (params, code) in [
        (
            json!({"target": "fader:999999", "phase": "touch"}),
            core_control::ErrorCode::Failed,
        ),
        (
            json!({"target": format!("fader:{synth}"), "phase": "value", "value": "nan"}),
            core_control::ErrorCode::InvalidParams,
        ),
        (
            json!({"target": "fader", "phase": "touch"}),
            core_control::ErrorCode::InvalidParams,
        ),
    ] {
        let e = app.call_err(
            "command.run",
            json!({"id": "automation.gesture", "params": params, "window": w}),
        );
        assert_eq!(e.code, code, "{e}");
    }
    run(&mut app, "transport.play_stop", json!({}));
    app.wait(&w, json!({"condition": "playing"}));
    let state = app.call("state.get", json!({"target": "automation", "window": w}));
    assert_eq!(state["writing"], true, "{state}");
    let target = format!("fader:{synth}");
    run(
        &mut app,
        "automation.gesture",
        json!({"target": target, "phase": "touch", "value": "0.5"}),
    );
    for v in ["0.55", "0.6", "0.65", "0.7"] {
        std::thread::sleep(Duration::from_millis(30));
        run(
            &mut app,
            "automation.gesture",
            json!({"target": target, "phase": "value", "value": v}),
        );
    }
    let state = app.call("state.get", json!({"target": "automation", "window": w}));
    assert_eq!(state["touched"][0], target, "{state}");
    assert_eq!(state["writing"], true, "{state}");
    run(
        &mut app,
        "automation.gesture",
        json!({"target": target, "phase": "release"}),
    );
    std::thread::sleep(Duration::from_millis(600));
    run(&mut app, "transport.play_stop", json!({}));
    app.wait(&w, json!({"condition": "stopped"}));
    let doc = wait_for_state(&mut app, &w, "document", |d| {
        d["undo"] == "Write Automation"
    });
    assert!(
        doc["lanes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["name"] == "Built-in Synth Fader"),
        "{doc}"
    );
    let state = app.call("state.get", json!({"target": "automation", "window": w}));
    assert_eq!(state["touched"], json!([]), "{state}");
    app.quit();
}

/// Ported from `window_views_and_panes_over_the_channel`: the defaults,
/// hostile `ui.pane` calls that change nothing and open no dialog, the
/// main-view keys, a pane set for the other view, the Markers view (its
/// note, a marker added and clicked), the mixer in the bottom
/// pane and in its own window (with no transport bar: the main window's
/// is always open; Space there still plays), and the
/// layout saved per document. Dropped: the bar's Record and Record
/// Options (the recording slice draws them); the Swift wait on the Mix
/// view's "Instruments" menu (6b) waits on its "Add Bus" instead.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_window_views_and_panes_over_the_channel() {
    use core_control::ErrorCode;
    let home = temp_home();
    let (mut app, window) = start_demo(home.path());
    // 1. The defaults.
    let layout =
        |app: &mut App| app.call("state.get", json!({"target": "layout", "window": window}));
    let l0 = layout(&mut app);
    assert_eq!(l0["main"], "arrange", "{l0}");
    let left = layout_pane(&l0, "arrange", "left");
    assert_eq!(
        (left["shown"].clone(), left["view"].clone()),
        (json!(true), json!("strip")),
        "{l0}"
    );
    assert_eq!(layout_pane(&l0, "arrange", "bottom")["shown"], true, "{l0}");
    assert_eq!(layout_pane(&l0, "arrange", "right")["shown"], false, "{l0}");
    for side in ["left", "bottom", "right"] {
        assert_eq!(
            layout_pane(&l0, "mix", side)["shown"],
            false,
            "mix {side}: {l0}"
        );
    }
    app.call(
        "command.run",
        json!({"id": "ui.set_transport_bar", "params": {"items": "cluster,loop,record_options,panes"},
            "window": window}),
    );
    for label in ["Loop", "Left Pane", "Bottom Pane", "Right Pane"] {
        wait_for_node(&mut app, &window, label);
    }

    // 2. Hostile calls change nothing and open no dialog.
    let w0 = window_numbers(&mut app);
    for (params, mentions) in [
        (json!({}), None),
        (json!({"pane": "left", "view": "mixer"}), None),
        (
            json!({"pane": "bottom", "view": "mixer", "main": "mix"}),
            None,
        ),
        (json!({"pane": "left", "size": "wide"}), None),
        (json!({"pane": "left"}), None),
        (
            json!({"pane": "right", "view": "piano_roll"}),
            Some("piano_roll"),
        ),
    ] {
        let e = app.call_err(
            "command.run",
            json!({"id": "ui.pane", "params": params, "window": window}),
        );
        assert_eq!(e.code, ErrorCode::InvalidParams, "{params}: {e}");
        if let Some(word) = mentions {
            assert!(e.to_string().contains(word), "{params}: {e}");
        }
    }
    let e = app.call_err("state.get", json!({"target": "panes", "window": window}));
    assert_eq!(e.code, ErrorCode::InvalidParams, "{e}");
    assert_eq!(layout(&mut app), l0, "no layout change");
    assert_eq!(window_numbers(&mut app), w0, "no window opened");
    let w1 = app.call("state.get", json!({"target": "windows"}));
    assert_eq!(w1["alerts"].as_array().unwrap().len(), 0, "{w1}");
    let doc = app.call("state.get", json!({"target": "document", "window": window}));
    assert!(doc["alert"].is_null(), "no dialog: {doc}");

    // 3. ⌃2 and ⌃1 on macOS. Off macOS ⌃2 is ⌘2's (the List, as the
    // keyboard has it: `menus::owner`), so the views are switched with
    // their commands there.
    let mac = cfg!(target_os = "macos");
    if mac {
        app.call(
            "ui.key",
            json!({"window": window, "key": "2", "modifiers": ["control"]}),
        );
    } else {
        app.call(
            "ui.key",
            json!({"window": window, "key": "2", "modifiers": ["control"]}),
        );
        app.wait(&window, json!({"condition": "detail_kind", "kind": "list"}));
        assert_eq!(layout(&mut app)["main"], "arrange", "⌃2 opened the List");
        app.call(
            "command.run",
            json!({"id": "ui.view_mix", "window": window}),
        );
    }
    wait_for_state(&mut app, &window, "layout", |l| l["main"] == "mix");
    // Only the mixer has Add Bus: once it is in the tree the view has
    // switched, so the absent Arrangement means something.
    wait_for_node(&mut app, &window, "Add Bus");
    let tree = app.call("ui.tree", json!({"window": window}));
    assert!(
        find_node(&tree["nodes"], "Arrangement").is_none(),
        "the Mix view has no arrangement"
    );
    if mac {
        app.call(
            "ui.key",
            json!({"window": window, "key": "1", "modifiers": ["control"]}),
        );
    } else {
        app.call(
            "command.run",
            json!({"id": "ui.view_arrange", "window": window}),
        );
    }
    wait_for_state(&mut app, &window, "layout", |l| l["main"] == "arrange");
    wait_for_node(&mut app, &window, "Arrangement");
    app.call(
        "command.run",
        json!({"id": "ui.toggle_right", "window": window}),
    );
    let l = wait_for_state(&mut app, &window, "layout", |l| {
        layout_pane(l, "arrange", "right")["shown"] == true
    });
    assert_eq!(l["main"], "arrange", "{l}");

    // 4. A pane of the other view; the main view stays.
    let r = app.call(
        "command.run",
        json!({"id": "ui.pane", "params": {"pane": "right", "view": "markers", "size": 300, "shown": true, "main": "mix"}, "window": window}),
    );
    assert_eq!(r["status"], "right markers 300 shown", "{r}");
    let l = layout(&mut app);
    assert_eq!(l["main"], "arrange", "{l}");
    let right = layout_pane(&l, "mix", "right");
    assert_eq!(
        (
            right["shown"].clone(),
            right["view"].clone(),
            right["size"].clone()
        ),
        (json!(true), json!("markers"), json!(300.0)),
        "{l}"
    );
    // The Markers view (slice 8c): the note, then a marker added at bar
    // 3; a click on it moves the transport there.
    app.call(
        "command.run",
        json!({"id": "ui.pane", "params": {"pane": "right", "view": "markers"}, "window": window}),
    );
    wait_for_node(&mut app, &window, "No markers or locators.");
    let doc = app.call("state.get", json!({"target": "document", "window": window}));
    let seq = doc["selected_seq"].clone();
    let bar3 = 2 * 61_440;
    app.call(
        "command.run",
        json!({"id": "marker.add", "params": {"seq": seq, "tick": bar3, "name": "Verse"}, "window": window}),
    );
    let verse = wait_for_node(&mut app, &window, "Verse");
    assert_eq!(verse["value"], "3.1.0", "{verse}");
    app.call(
        "ui.click",
        json!({"window": window, "element": verse["id"]}),
    );
    wait_for_tick(&mut app, &window, bar3);

    // 5. The mixer in arrange's bottom pane.
    app.call(
        "command.run",
        json!({"id": "ui.pane", "params": {"pane": "bottom", "view": "mixer"}, "window": window}),
    );
    let l = layout(&mut app);
    assert_eq!(layout_pane(&l, "arrange", "bottom")["view"], "mixer", "{l}");
    wait_for_node(&mut app, &window, "Add Bus");

    // 6. The Mixer window has no transport bar of its own (the main
    // window's is always open), but Space there still plays.
    app.call(
        "command.run",
        json!({"id": "window.mixer", "window": window}),
    );
    let mixer = wait_for_mixer_window(&mut app);
    wait_for_node(&mut app, &mixer, "Add Bus");
    let tree = app.call("ui.tree", json!({"window": mixer}));
    assert!(
        play_button(&tree["nodes"]).is_none(),
        "the Mixer window drew a transport bar: {tree}"
    );
    app.call("ui.key", json!({"window": mixer, "key": "space"}));
    app.wait(&window, json!({"condition": "playing"}));
    app.call(
        "command.run",
        json!({"id": "transport.play_stop", "window": window}),
    );
    app.wait(&window, json!({"condition": "stopped"}));

    // 7. Saved per document; closing the document closes its Mixer
    // window.
    let path = home.path().join("views.vizdaw");
    app.call(
        "command.run",
        json!({"id": "file.save_as", "params": {"path": path}, "window": window}),
    );
    app.call("command.run", json!({"id": "file.close", "window": window}));
    let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
    while !mixer_windows(&mut app).is_empty() {
        assert!(Instant::now() < deadline, "the Mixer window stayed open");
        std::thread::sleep(Duration::from_millis(200));
    }
    let w2 = app.call("app.open", json!({"path": path}))["window"].clone();
    app.wait(&w2, json!({"condition": "documents_at_least", "count": 1}));
    let l = app.call("state.get", json!({"target": "layout", "window": w2}));
    let right = layout_pane(&l, "mix", "right");
    assert_eq!(
        (
            right["shown"].clone(),
            right["view"].clone(),
            right["size"].clone()
        ),
        (json!(true), json!("markers"), json!(300.0)),
        "{l}"
    );
    assert_eq!(layout_pane(&l, "arrange", "bottom")["view"], "mixer", "{l}");
    app.quit();
}

/// Ported from the strip and window parts of
/// `groups_vcas_and_transport_bar_over_the_channel`: a new audio track
/// gives the mixer a third strip, and ⌥⌘M opens one Mixer window (pressed
/// again, it is brought to the front) whose tree has a fader for every
/// strip. Dropped: groups and VCAs (6b), the bar's `command:` button (the
/// GPUI bar does not draw command items yet) and the click (the
/// recording slice).
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_new_track_strips_and_the_mixer_window_over_the_channel() {
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());
    app.call("command.run", json!({"id": "track.new_audio", "window": w}));
    let m = wait_for_state(&mut app, &w, "mixer", |m| {
        m["strips"].as_array().unwrap().len() >= 3
    });
    let names: Vec<String> = m["strips"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap().to_string())
        .collect();
    assert!(mixer_windows(&mut app).is_empty());
    for _ in 0..2 {
        app.call(
            "ui.key",
            json!({"window": w, "key": "m", "modifiers": ["option", "command"]}),
        );
    }
    let mixer = wait_for_mixer_window(&mut app);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        mixer_windows(&mut app),
        std::slice::from_ref(&mixer),
        "one Mixer window"
    );
    for name in &names {
        wait_for_node(&mut app, &mixer, &format!("Fader of {name}"));
    }
    let ws = app.call("state.get", json!({"target": "windows"}));
    let row = ws["windows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["number"] == mixer)
        .unwrap()
        .clone();
    assert!(
        row["title"]
            .as_str()
            .unwrap()
            .starts_with("Mixer \u{2014} "),
        "{row}"
    );
    app.quit();
}

// Slice 6b: mixer routing, groups, VCAs, MIDI strips and the left pane's
// strip over the channel, on the real core (its undo names included).

/// The strip of `state.get mixer` whose ID is `id`.
/// A level as a strip's fader reads it ("−6.0 dB", "0.0 dB", "+2.0 dB";
/// within the throw).
fn level_text(db: f64) -> String {
    let v = (db * 10.0).round() / 10.0;
    if v == 0.0 {
        return "0.0 dB".into();
    }
    let sign = if v < 0.0 { '\u{2212}' } else { '+' };
    format!("{sign}{:.1} dB", v.abs())
}

fn strip_by_id(m: &Value, id: u64) -> Value {
    m["strips"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"].as_u64() == Some(id))
        .unwrap_or_else(|| panic!("no strip {id} in {m}"))
        .clone()
}

/// The strip of `state.get mixer` named `name`.
fn strip_named(m: &Value, name: &str) -> Value {
    m["strips"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == name)
        .unwrap_or_else(|| panic!("no strip {name:?} in {m}"))
        .clone()
}

/// Strip `id`'s fader in dB.
fn gain_of(m: &Value, id: u64) -> f64 {
    strip_by_id(m, id)["gain_db"].as_f64().unwrap()
}

/// `state.get mixer` of window `w`.
fn mixer_state(app: &mut App, w: &Value) -> Value {
    app.call("state.get", json!({"target": "mixer", "window": w}))
}

/// `command.run id params` in window `w`; the answer (`undo`, `status`).
fn run_in(app: &mut App, w: &Value, id: &str, params: Value) -> Value {
    app.call(
        "command.run",
        json!({"id": id, "params": params, "window": w}),
    )
}

/// A list of IDs, sorted (members may come in any order).
fn sorted_ids(v: &Value) -> Vec<u64> {
    let mut ids: Vec<u64> = v
        .as_array()
        .unwrap_or_else(|| panic!("not a list: {v}"))
        .iter()
        .filter_map(Value::as_u64)
        .collect();
    ids.sort_unstable();
    ids
}

fn close_to(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-3
}

/// Ported from the groups and VCA parts of
/// `groups_vcas_and_transport_bar_over_the_channel`, with the undo names
/// the real core gives each step: a group's members move by one dB as one
/// step ("Move Group ‹name›", undone and redone whole), `alone` moves one
/// member only, a renamed group names its moves; a VCA's offset leaves
/// the faders alone and its fader shows the level in the Mix view.
/// The Swift test's transport bar steps (the `command:` item and the click
/// settings) are in `gpui_transport_bar_click_and_command_buttons`.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_groups_and_vcas_over_the_channel() {
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());
    // The demo has one strip besides Master; a second track gives two.
    app.call("command.run", json!({"id": "track.new_audio", "window": w}));
    let m = wait_for_state(&mut app, &w, "mixer", |m| {
        m["strips"].as_array().unwrap().len() >= 3
    });
    let two: Vec<(u64, f64)> = m["strips"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["kind_colour"] != "master")
        .take(2)
        .map(|s| (s["id"].as_u64().unwrap(), s["gain_db"].as_f64().unwrap()))
        .collect();
    assert_eq!(two.len(), 2, "{m}");
    let (a, b) = (two[0].0, two[1].0);
    let ids = format!("{a},{b}");

    // A group of both strips: "New Group" (not the menu's "Group").
    let r = run_in(&mut app, &w, "mixer.new_group", json!({"strips": ids}));
    assert_eq!(r["undo"], "New Group", "{r}");
    let m = mixer_state(&mut app, &w);
    let groups = m["groups"].as_array().unwrap();
    assert_eq!(groups.len(), 1, "{m}");
    let group = groups[0]["id"].clone();
    assert_eq!(groups[0]["name"], "Group 1", "{m}");
    assert_eq!(
        sorted_ids(&groups[0]["members"]),
        sorted_ids(&json!([a, b])),
        "{m}"
    );
    for id in [a, b] {
        assert_eq!(strip_by_id(&m, id)["group"], group, "{m}");
    }

    // One move moves both by the same dB, one step.
    let r = run_in(
        &mut app,
        &w,
        "mixer.set_strip",
        json!({"strip": a, "gain_db": "-3"}),
    );
    assert_eq!(r["undo"], "Move Group Group 1", "{r}");
    let m = mixer_state(&mut app, &w);
    let d0 = gain_of(&m, a) - two[0].1;
    let d1 = gain_of(&m, b) - two[1].1;
    assert!(close_to(gain_of(&m, a), -3.0), "{m}");
    assert!(close_to(d0, d1), "both moved by {d0} / {d1}: {m}");
    wait_for_undo(&mut app, &w, "Move Group Group 1");
    let moved = (gain_of(&m, a), gain_of(&m, b));

    // Undo takes both back at once; Redo moves both again.
    app.call("command.run", json!({"id": "edit.undo", "window": w}));
    wait_for_undo(&mut app, &w, "New Group");
    let m = mixer_state(&mut app, &w);
    assert!(close_to(gain_of(&m, a), two[0].1), "{m}");
    assert!(close_to(gain_of(&m, b), two[1].1), "{m}");
    app.call("command.run", json!({"id": "edit.redo", "window": w}));
    wait_for_undo(&mut app, &w, "Move Group Group 1");
    let m = mixer_state(&mut app, &w);
    assert!(close_to(gain_of(&m, a), moved.0), "{m}");
    assert!(close_to(gain_of(&m, b), moved.1), "{m}");

    // `alone`: the group does not follow; the step is the command's.
    let r = run_in(
        &mut app,
        &w,
        "mixer.set_strip",
        json!({"strip": b, "gain_db": "-10", "alone": true}),
    );
    assert_eq!(r["undo"], "Set Strip", "{r}");
    let m = mixer_state(&mut app, &w);
    assert!(close_to(gain_of(&m, b), -10.0), "{m}");
    assert!(close_to(gain_of(&m, a), moved.0), "a stayed: {m}");

    // A renamed group names its moves.
    let r = run_in(
        &mut app,
        &w,
        "mixer.rename_group",
        json!({"group": group, "name": "Keys"}),
    );
    assert_eq!(r["undo"], "Rename Group", "{r}");
    let before = mixer_state(&mut app, &w);
    let r = run_in(
        &mut app,
        &w,
        "mixer.set_strip",
        json!({"strip": a, "gain_db": "-6"}),
    );
    assert_eq!(r["undo"], "Move Group Keys", "{r}");
    let m = mixer_state(&mut app, &w);
    let d0 = gain_of(&m, a) - gain_of(&before, a);
    let d1 = gain_of(&m, b) - gain_of(&before, b);
    assert!(close_to(d0, -3.0) && close_to(d0, d1), "{d0} / {d1}: {m}");

    // A VCA: the offset shows, the faders stay.
    let r = run_in(&mut app, &w, "mixer.new_vca", json!({"strips": ids}));
    assert_eq!(r["undo"], "New VCA", "{r}");
    let m = mixer_state(&mut app, &w);
    let vcas = m["vcas"].as_array().unwrap();
    assert_eq!(vcas.len(), 1, "{m}");
    let vca = vcas[0]["id"].clone();
    assert_eq!(
        sorted_ids(&vcas[0]["members"]),
        sorted_ids(&json!([a, b])),
        "{m}"
    );
    let r = run_in(
        &mut app,
        &w,
        "mixer.set_vca",
        json!({"vca": vca, "gain_db": "-6"}),
    );
    assert_eq!(r["undo"], "Set VCA", "{r}");
    let after = mixer_state(&mut app, &w);
    assert!(
        close_to(after["vcas"][0]["gain_db"].as_f64().unwrap(), -6.0),
        "{after}"
    );
    for id in [a, b] {
        let s = strip_by_id(&after, id);
        assert!(close_to(s["vca_offset_db"].as_f64().unwrap(), -6.0), "{s}");
        assert_eq!(s["vcas"], json!([vca]), "{s}");
        assert!(
            (gain_of(&after, id) - gain_of(&m, id)).abs() < 1e-6,
            "{after}"
        );
    }
    let r = run_in(
        &mut app,
        &w,
        "mixer.rename_vca",
        json!({"vca": vca, "name": "Drums"}),
    );
    assert_eq!(r["undo"], "Rename VCA", "{r}");

    // The Mix view draws the VCA's fader at its level.
    app.call("command.run", json!({"id": "ui.view_mix", "window": w}));
    wait_for_value(&mut app, &w, "Fader of VCA Drums", "\u{2212}6.0 dB");
    // A member shows its offset under its level box; its fader is still
    // its own level, not the heard one.
    wait_for_node(&mut app, &w, "VCA offset VCA \u{2212}6.0");
    let member = strip_by_id(&after, a);
    let name = member["name"].as_str().unwrap();
    wait_for_value(
        &mut app,
        &w,
        &format!("Fader of {name}"),
        &level_text(gain_of(&after, a)),
    );
    app.call("command.run", json!({"id": "edit.undo", "window": w}));
    wait_for_undo(&mut app, &w, "Set VCA");
    wait_for_node(&mut app, &w, "Fader of VCA 1");
    app.quit();
}

/// Ported from the New Bus part of `default_eq_and_new_bus_over_the_channel`,
/// then the send edits on the real core: New Bus from a strip is one step
/// that takes the bus and its send together (undo and redo), a bus alone
/// is "Add Bus", the master is refused; `mixer.set_send {index: 1}` edits
/// the first send (1-based on the channel, 0-based in the FFI), and Add,
/// Set and Remove Send are each one named step; the default-EQ command
/// answers and refuses first.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_new_bus_and_sends_over_the_channel() {
    use core_control::ErrorCode;
    let home = temp_home();
    let mut app = App::start(home.path(), false);

    // The picker's command: Multi-Q answers, an unknown plug-in is refused.
    let r = app.command("plugins.default_eq", json!({"plugin": "multi-q"}));
    assert_eq!(r["status"], "default EQ Multi-Q", "{r}");
    let e = app.call_err(
        "command.run",
        json!({"id": "plugins.default_eq", "params": {"plugin": "clap:vizdaw.e2e.none"}}),
    );
    assert_eq!(e.code, ErrorCode::UnknownId, "{e:?}");

    let w = app.command("file.new", json!({}))["window"].clone();
    wait_for_node(&mut app, &w, "Track Headers");
    app.call("command.run", json!({"id": "track.new_audio", "window": w}));
    let m = wait_for_state(&mut app, &w, "mixer", |m| {
        m["strips"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["kind_colour"] == "channel")
    });
    let strips = m["strips"].as_array().unwrap();
    let audio = strips
        .iter()
        .find(|s| s["kind_colour"] == "channel")
        .unwrap()
        .clone();
    let master = strips
        .iter()
        .find(|s| s["kind_colour"] == "master")
        .unwrap_or_else(|| panic!("no master in {m}"))
        .clone();
    let buses = |m: &Value| {
        m["strips"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| s["kind_colour"] == "bus")
            .count()
    };
    let buses_before = buses(&m);
    let audio_id = audio["id"].as_u64().unwrap();
    let audio_name = audio["name"].as_str().unwrap().to_string();
    let sends = |m: &Value| strip_by_id(m, audio_id)["sends"].clone();

    // New Bus from the strip: "Bus 1", one step, a send to it.
    let r = run_in(&mut app, &w, "mixer.new_bus", json!({"strip": audio_id}));
    assert_eq!(r["status"], "Bus 1", "{r}");
    assert_eq!(r["undo"], "New Bus", "{r}");
    let m = mixer_state(&mut app, &w);
    let bus1 = strip_named(&m, "Bus 1")["id"].clone();
    assert_eq!(sends(&m).as_array().unwrap().len(), 1, "{m}");
    assert_eq!(sends(&m)[0]["target"], bus1, "{m}");
    assert_eq!(sends(&m)[0]["pre_fader"], false, "{m}");

    // One Undo removes the bus and the send; Redo brings both back.
    app.call("command.run", json!({"id": "edit.undo", "window": w}));
    let m = mixer_state(&mut app, &w);
    assert_eq!(buses(&m), buses_before, "the bus is gone: {m}");
    assert_eq!(sends(&m), json!([]), "the send is gone: {m}");
    app.call("command.run", json!({"id": "edit.redo", "window": w}));
    wait_for_undo(&mut app, &w, "New Bus");
    let m = mixer_state(&mut app, &w);
    let bus1 = strip_named(&m, "Bus 1")["id"].clone();
    assert_eq!(sends(&m)[0]["target"], bus1, "the send is back: {m}");

    // Without a strip: a bus with no send, "Bus 2". The master is refused.
    let r = run_in(&mut app, &w, "mixer.new_bus", json!({}));
    assert_eq!(r["status"], "Bus 2", "{r}");
    assert_eq!(r["undo"], "Add Bus", "{r}");
    let e = app.call_err(
        "command.run",
        json!({"id": "mixer.new_bus", "params": {"strip": master["id"]}, "window": w}),
    );
    assert_eq!(e.code, ErrorCode::InvalidParams, "{e:?}");
    let m = mixer_state(&mut app, &w);
    let bus2 = strip_named(&m, "Bus 2")["id"].clone();
    assert_eq!(sends(&m).as_array().unwrap().len(), 1, "{m}");

    // A second send, to Bus 2.
    let r = run_in(
        &mut app,
        &w,
        "mixer.add_send",
        json!({"strip": audio_id, "bus": bus2, "level_db": "-3"}),
    );
    assert_eq!(r["undo"], "Add Send", "{r}");
    let m = mixer_state(&mut app, &w);
    let s = sends(&m);
    assert_eq!(s.as_array().unwrap().len(), 2, "{m}");
    assert_eq!((&s[0]["target"], &s[1]["target"]), (&bus1, &bus2), "{m}");
    assert!(close_to(s[1]["level_db"].as_f64().unwrap(), -3.0), "{m}");

    // `index: 1` is the first send (to Bus 1); the second stays.
    let r = run_in(
        &mut app,
        &w,
        "mixer.set_send",
        json!({"strip": audio_id, "index": 1, "level_db": "-6"}),
    );
    assert_eq!(r["undo"], "Set Send", "{r}");
    let m = mixer_state(&mut app, &w);
    let s = sends(&m);
    assert_eq!(s[0]["target"], bus1, "{m}");
    assert!(close_to(s[0]["level_db"].as_f64().unwrap(), -6.0), "{m}");
    assert!(close_to(s[1]["level_db"].as_f64().unwrap(), -3.0), "{m}");
    run_in(
        &mut app,
        &w,
        "mixer.set_send",
        json!({"strip": audio_id, "index": 2, "pre_fader": true}),
    );
    let m = mixer_state(&mut app, &w);
    let s = sends(&m);
    assert_eq!(
        (&s[0]["pre_fader"], &s[1]["pre_fader"]),
        (&json!(false), &json!(true)),
        "{m}"
    );

    // Index 0 is the core's InvalidParams (sends count from 1 through
    // `run_mixer`); a send the strip lacks is refused too. Neither changes
    // anything.
    let e = app.call_err(
        "command.run",
        json!({"id": "mixer.set_send", "params": {"strip": audio_id, "index": 0, "level_db": "-1"}, "window": w}),
    );
    assert_eq!(e.code, ErrorCode::InvalidParams, "{e:?}");
    app.call_err(
        "command.run",
        json!({"id": "mixer.set_send", "params": {"strip": audio_id, "index": 3, "level_db": "-1"}, "window": w}),
    );
    assert_eq!(sends(&mixer_state(&mut app, &w)), s, "nothing changed");

    // The Mix view shows both sends' boxes.
    app.call("command.run", json!({"id": "ui.view_mix", "window": w}));
    wait_for_node(&mut app, &w, &format!("Send 1 of {audio_name}"));
    wait_for_node(&mut app, &w, &format!("Send 2 of {audio_name}"));

    // Remove Send 1: Bus 2's send is left; Undo puts Bus 1's back first.
    let r = run_in(
        &mut app,
        &w,
        "mixer.remove_send",
        json!({"strip": audio_id, "index": 1}),
    );
    assert_eq!(r["undo"], "Remove Send", "{r}");
    let m = mixer_state(&mut app, &w);
    let left = sends(&m);
    assert_eq!(left.as_array().unwrap().len(), 1, "{m}");
    assert_eq!(left[0]["target"], bus2, "{m}");
    app.call("command.run", json!({"id": "edit.undo", "window": w}));
    let m = mixer_state(&mut app, &w);
    assert_eq!(sends(&m), s, "the send is back where it was: {m}");
    app.quit();
}

/// Ported from `multiq_install_and_switch_over_the_channel`: the switch
/// answers both ways, Multi-Q installs into the throwaway home's Components
/// folder, a second install asks to Replace and `replace` answers it. Needs
/// Multi-Q in the app (`scripts/make-gpui-app.sh`) or `target/multiq/out` (macOS,
/// `scripts/build-multiq.sh`), named to the app by `VIZDAW_BUNDLED_PLUGINS`;
/// without either the install is `unavailable`.
#[test]
#[cfg(feature = "multiq-install")]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_multiq_install_and_switch_over_the_channel() {
    use core_control::ErrorCode;
    let home = temp_home();
    let bundled = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/multiq/out");
    // Available when the app under test carries Multi-Q itself (a .app from
    // scripts/make-gpui-app.sh, or a binary inside one), else through the
    // built bundles on macOS, else not at all.
    let in_app = multiq_in_app(&app_path());
    let env_route = cfg!(target_os = "macos")
        && bundled.join("Multi-Q.component").is_dir()
        && bundled.join("Multi-Q.clap").is_dir();
    if !in_app && !env_route {
        // No Multi-Q to install (Linux, or scripts/build-multiq.sh has not
        // run): the build says so.
        eprintln!(
            "no Multi-Q in the app or at {} (macOS only, built by scripts/build-multiq.sh): checking that the install is unavailable",
            bundled.display()
        );
        let mut app = App::start(home.path(), false);
        let e = app.call_err(
            "command.run",
            json!({"id": "plugins.install_multiq", "params": {}}),
        );
        assert_eq!(e.code, ErrorCode::Unavailable, "{e:?}");
        assert_eq!(
            e.message, "Multi-Q is not in this build of VizDAW.",
            "{e:?}"
        );
        app.quit();
        return;
    }
    let mut app = if in_app {
        App::start(home.path(), false)
    } else {
        let bundled = bundled.canonicalize().unwrap();
        App::start_with(
            home.path(),
            false,
            &[("VIZDAW_BUNDLED_PLUGINS", bundled.to_str().unwrap())],
        )
    };

    // The switch answers its status both ways.
    for (on, status) in [(false, "new-channel EQ off"), (true, "new-channel EQ on")] {
        let r = app.command("plugins.new_channel_eq", json!({"on": on}));
        assert_eq!(r["status"], status, "{r}");
    }

    // Install into the throwaway home.
    let components = home.path().join("Library/Audio/Plug-Ins/Components");
    let target = components.join("Multi-Q.component");
    let r = app.command("plugins.install_multiq", json!({}));
    assert_eq!(r["status"], target.display().to_string(), "{r}");
    assert!(
        components.is_dir(),
        "the folder exists in the throwaway home"
    );
    assert!(target.exists(), "{}", target.display());

    // A second install asks; replace answers it.
    let e = app.call_err(
        "command.run",
        json!({"id": "plugins.install_multiq", "params": {}}),
    );
    assert_eq!(e.code, ErrorCode::DialogRequired, "{e:?}");
    assert!(e.message.contains("Replace"), "{e:?}");
    let r = app.command("plugins.install_multiq", json!({"replace": true}));
    assert_eq!(r["status"], target.display().to_string(), "{r}");
    assert!(target.exists());
    app.quit();
}

/// Ported from `midi_mix_reaches_state_get`: `destination.set_midi_mix`
/// over the channel; the mix shows in `state.get document`'s
/// destinations, an absent key keeps its value and a null volume or pan
/// unsets it; one step "Set MIDI Mix"; hostile values change nothing; the
/// Mix view has the destination's MIDI strip. The Swift test adds the
/// destination with `destination.add_midi`, which the GPUI channel does
/// not run yet: the song is written with the destination already in it
/// (as `records_mpe_as_per_note_expression` writes its own). Offline:
/// nothing is sent.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_midi_mix_reaches_state_get() {
    use core_control::ErrorCode;
    use core_engine::fixtures::Builder;
    let home = temp_home();
    let mut app = App::start_with(home.path(), false, &[("VIZDAW_FAKE_SYNTH", "25")]);
    let mut b = Builder::new();
    let rack = b.dest("Rack", "Fake Synth", 3).unwrap();
    b.sequence("Song", "Keys", Some(rack)).unwrap();
    let path = home.path().join("Rack.vizdaw");
    core_model::file::save(&b.finish(), &path).unwrap();
    let w = app.call("app.open", json!({"path": path}))["window"].clone();
    app.wait(&w, json!({"condition": "documents_at_least", "count": 1}));

    let dest = |app: &mut App| -> Value {
        let doc = app.call("state.get", json!({"target": "document", "window": w}));
        doc["destinations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["name"] == "Rack")
            .cloned()
            .unwrap_or_else(|| panic!("no Rack destination: {doc}"))
    };
    let d = dest(&mut app);
    let id = d["id"].clone();
    assert_eq!(id.as_u64(), Some(rack.0), "{d}");
    assert_eq!(d["external"], true, "{d}");
    assert_eq!(
        (&d["midi_volume"], &d["midi_pan"], &d["midi_mute"]),
        (&Value::Null, &Value::Null, &json!(false)),
        "{d}"
    );
    let set = |app: &mut App, params: Value| -> Value {
        let mut p = params;
        p["dest"] = id.clone();
        app.call(
            "command.run",
            json!({"id": "destination.set_midi_mix", "params": p, "window": w}),
        )
    };
    let r = set(&mut app, json!({"volume": 90, "mute": true}));
    assert_eq!(r["undo"], "Set MIDI Mix", "{r}");
    let d = dest(&mut app);
    assert_eq!(
        (&d["midi_volume"], &d["midi_pan"], &d["midi_mute"]),
        (&json!(90), &Value::Null, &json!(true)),
        "{d}"
    );
    // Absent keeps volume and mute; null unsets.
    set(&mut app, json!({"pan": 20}));
    let d = dest(&mut app);
    assert_eq!(
        (&d["midi_volume"], &d["midi_pan"], &d["midi_mute"]),
        (&json!(90), &json!(20), &json!(true)),
        "{d}"
    );
    set(&mut app, json!({"volume": null, "mute": false}));
    let d = dest(&mut app);
    assert_eq!(
        (&d["midi_volume"], &d["midi_pan"], &d["midi_mute"]),
        (&Value::Null, &json!(20), &json!(false)),
        "{d}"
    );
    // Hostile values are refused and change nothing.
    for params in [
        json!({"dest": id, "volume": 128}),
        json!({"dest": id, "pan": "20"}),
        json!({"dest": id}),
        json!({"dest": 1_000_000, "volume": 1}),
    ] {
        let e = app.call_err(
            "command.run",
            json!({"id": "destination.set_midi_mix", "params": params, "window": w}),
        );
        assert_eq!(e.code, ErrorCode::InvalidParams, "{params}");
    }
    assert_eq!(dest(&mut app)["midi_pan"], 20);

    // The Mix view has Rack's MIDI strip.
    app.call("command.run", json!({"id": "ui.view_mix", "window": w}));
    wait_for_node(&mut app, &w, "Fader of Rack");
    app.quit();
}

/// The nodes inside the pane group `pane` ("Left Pane": the group, not
/// the transport bar's toggle of that name), as a flat list.
fn in_pane(nodes: &Value, pane: &str) -> Option<Value> {
    let group = find_group(nodes, pane)?;
    let path = path_of(&group)?.to_owned();
    let inside = nodes.as_array()?.iter().filter(|n| under(n, &path));
    Some(Value::Array(inside.cloned().collect()))
}

/// The labels inside pane `pane` that start with `prefix`.
fn pane_labels(nodes: &Value, pane: &str, prefix: &str) -> Vec<String> {
    in_pane(nodes, pane)
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|n| n["label"].as_str())
        .filter(|l| l.starts_with(prefix))
        .map(str::to_owned)
        .collect()
}

/// The left-pane steps (Swift `window_views_and_panes_over_the_channel`'s
/// defaults and `themes_and_the_strip_over_the_channel` 3b): the arrange
/// view's left pane shows the Channel Strip view; with nothing focused it
/// says so and draws no strip; a block clicked over the channel selects
/// it and its track, and the pane draws that track's strip (the Built-in
/// Synth's for Chords), one fader; a click on empty canvas clears the
/// selection and the note is back. The track is focused through its
/// block because a channel click on a track header row toggles its mute
/// (Swift accessibility-press parity; real mouse clicks select).
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_the_left_pane_strip_follows_the_focused_track() {
    const NOTE: &str = "Select a track to see its channel strip.";
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());
    let l = app.call("state.get", json!({"target": "layout", "window": w}));
    let left = layout_pane(&l, "arrange", "left");
    assert_eq!(
        (left["shown"].clone(), left["view"].clone()),
        (json!(true), json!("strip")),
        "{l}"
    );
    let m = mixer_state(&mut app, &w);
    let synth = m["strips"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["kind_colour"] == "instrument")
        .and_then(|s| s["name"].as_str())
        .unwrap_or_else(|| panic!("no instrument strip in {m}"))
        .to_string();

    // Nothing focused: the note, no strip.
    wait_in_tree(&mut app, &w, "the left pane's note", |n| {
        in_pane(n, "Left Pane").and_then(|p| find_node(&p, NOTE))
    });
    let tree = app.call("ui.tree", json!({"window": w}));
    assert!(
        pane_labels(&tree["nodes"], "Left Pane", "Fader of ").is_empty()
            && pane_labels(&tree["nodes"], "Left Pane", "Level of ").is_empty(),
        "no strip in the left pane: {tree}"
    );

    // The Chords block: its track is focused, the pane draws its strip.
    let (chords, _) = wait_in_tree(&mut app, &w, "the Chords block", |n| {
        labelled_like(n, CHORDS_REGION)
    });
    app.call("ui.click", json!({"window": w, "element": chords}));
    let s = selection(&mut app, &w);
    assert_eq!(s["lanes"].as_array().unwrap().len(), 1, "{s}");
    let fader = format!("Fader of {synth}");
    wait_in_tree(&mut app, &w, "the left pane's strip", |n| {
        in_pane(n, "Left Pane").and_then(|p| find_node(&p, &fader))
    });
    let tree = app.call("ui.tree", json!({"window": w}));
    assert_eq!(
        pane_labels(&tree["nodes"], "Left Pane", "Fader of "),
        std::slice::from_ref(&fader),
        "one strip: {tree}"
    );
    assert!(
        find_node(&in_pane(&tree["nodes"], "Left Pane").unwrap(), NOTE).is_none(),
        "no note beside the strip: {tree}"
    );

    // Empty canvas below the tracks: nothing selected, the note again.
    let canvas = wait_for_node(&mut app, &w, "Arrangement");
    let f = &canvas["frame"];
    let x = f["x"].as_f64().unwrap() + 30.;
    let y = f["y"].as_f64().unwrap() + f["height"].as_f64().unwrap() - 10.;
    app.call("ui.click", json!({"window": w, "point": {"x": x, "y": y}}));
    let s = selection(&mut app, &w);
    assert!(s["lanes"].as_array().unwrap().is_empty(), "{s}");
    wait_in_tree(&mut app, &w, "the note back", |n| {
        let p = in_pane(n, "Left Pane")?;
        let gone = pane_labels(n, "Left Pane", "Fader of ").is_empty();
        find_node(&p, NOTE).filter(|_| gone)
    });
    app.quit();
}

// ---------------------------------------------------------------------
// Files over the channel (slice 7a): ported from `e2e.rs`. Every step
// runs but the audio editor one, which waits for its slice.

/// A 48 kHz stereo float CAF of `frames` frames of a 0.25 constant (the
/// app's importer reads CAF like any other format).
fn audio_file(path: &std::path::Path, frames: usize) {
    let mut w = core_media::caf::CafWriter::create(
        path,
        48_000,
        2,
        core_model::format::BitDepth::Float32,
        core_media::caf::WriteMode::Normal,
    )
    .unwrap();
    w.write(&vec![0.25f32; 2 * frames]).unwrap();
    w.finish().unwrap();
}

/// `(rate, channels, bits, frames, 16-bit samples)` of a 16-bit PCM WAV.
fn read_wav16(path: &std::path::Path) -> (u32, u16, u16, u64, Vec<i16>) {
    let b = std::fs::read(path).unwrap();
    assert_eq!((&b[0..4], &b[8..12]), (&b"RIFF"[..], &b"WAVE"[..]));
    let mut at = 12;
    let (mut rate, mut ch, mut bits, mut data) = (0, 0, 0, Vec::new());
    while at + 8 <= b.len() {
        let n = u32::from_le_bytes(b[at + 4..at + 8].try_into().unwrap()) as usize;
        let body = &b[at + 8..at + 8 + n];
        match &b[at..at + 4] {
            b"fmt " => {
                ch = u16::from_le_bytes(body[2..4].try_into().unwrap());
                rate = u32::from_le_bytes(body[4..8].try_into().unwrap());
                bits = u16::from_le_bytes(body[14..16].try_into().unwrap());
            }
            b"data" => {
                data = body
                    .chunks(2)
                    .map(|c| i16::from_le_bytes([c[0], c[1]]))
                    .collect();
            }
            _ => {}
        }
        at += 8 + n + (n & 1);
    }
    let frames = (data.len() / usize::from(ch.max(1))) as u64;
    (rate, ch, bits, frames, data)
}

/// The `MTrk` chunks of a Standard MIDI File (after its `MThd`), walked by
/// their lengths.
fn mtrk_chunks(bytes: &[u8]) -> usize {
    let mut at = 0usize;
    let mut n = 0;
    while let Some(head) = bytes.get(at..at + 8) {
        let len = u32::from_be_bytes([head[4], head[5], head[6], head[7]]) as usize;
        if &head[..4] == b"MTrk" {
            n += 1;
        }
        at += 8 + len;
    }
    n
}

/// The `.wav` files in `dir`.
fn wavs_in(dir: &std::path::Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "wav"))
        .collect();
    out.sort();
    out
}

/// Every path under `dir`, files and folders.
fn walk(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        out.push(p.clone());
        if p.is_dir() {
            walk(&p, out);
        }
    }
}

/// Ported from `audio_import_plays_and_reports_media` (README steps
/// 109–116 through the channel, plan 5a): a 44.1 kHz/16-bit
/// project stores an imported 48 kHz file in its own format; the demo
/// imports into a new lane, plays the region without disk faults, and
/// changes its format with the media converted.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_audio_import_plays_and_reports_media() {
    let tmp = temp_home();
    let mut app = App::start(tmp.path(), false);
    let src = app.launched.home.join("tone.caf");
    audio_file(&src, 96_000);

    // A new project in a chosen format.
    let made = app.call(
        "command.run",
        json!({"id": "file.new", "params": {"rate": "44100", "depth": "16"}}),
    );
    let window = made["window"].clone();
    let p = app.call("state.get", json!({"target": "project", "window": window}));
    assert_eq!(
        (p["rate"].clone(), p["depth"].clone()),
        (json!(44_100), json!("16")),
        "{p}"
    );
    let import = json!({"id": "media.import", "params": {"path": src}, "window": window});
    let r = app.call("command.run", import);
    assert_eq!(r["undo"], "Import Audio", "{r}");
    let m = app.call("state.get", json!({"target": "media", "window": window}));
    let item = &m["items"][0];
    assert_eq!(item["name"], "tone", "{m}");
    assert_eq!(item["rate"], 44_100);
    assert_eq!(item["offline"], false);
    assert!(
        item["frames"].as_u64().unwrap().abs_diff(88_200) <= 1,
        "converted to 44.1 kHz: {item}"
    );

    // The demo: import into a new lane at bar 1 and play it.
    let demo = app.call("command.run", json!({"id": "file.create_demo"}));
    let w2 = demo["window"].clone();
    let doc = app.call("state.get", json!({"target": "document", "window": w2}));
    let seq = doc["selected_seq"].as_u64().unwrap();
    let lanes_before = doc["lanes"].as_array().unwrap().len();
    let r = app.call(
        "command.run",
        json!({"id": "media.import", "params": {"path": src, "seq": seq, "tick": 0}, "window": w2}),
    );
    assert_eq!(r["undo"], "Import Audio", "{r}");
    let doc = app.call("state.get", json!({"target": "document", "window": w2}));
    let lanes = doc["lanes"].as_array().unwrap();
    assert_eq!(lanes.len(), lanes_before + 1, "{doc}");
    assert_eq!(lanes.last().unwrap()["regions"], 1, "{doc}");
    app.call(
        "command.run",
        json!({"id": "transport.play_stop", "window": w2}),
    );
    app.wait(&w2, json!({"condition": "playing"}));
    app.wait(
        &w2,
        json!({"condition": "tick_at_least", "tick": 2 * 15_360}),
    );
    let t = app.call("state.get", json!({"target": "transport", "window": w2}));
    let faults: Vec<String> = t["faults"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f.as_str().unwrap_or("").to_string())
        .collect();
    assert!(
        !faults.iter().any(|f| f == "stream-underrun"),
        "the region streamed in time: {t}"
    );
    assert_eq!(t["rate_mismatch"], false, "{t}");
    app.call(
        "command.run",
        json!({"id": "transport.play_stop", "window": w2}),
    );
    app.wait(&w2, json!({"condition": "stopped"}));

    // The audio editor: the region is selected by its element, then
    // `editors.audio_editor` shows the pane, and every control Swift lists
    // lies inside the pane and the window (Swift `e2e.rs:707-750`). Each
    // is found inside the pane's group, never by a bare label. The GPUI
    // labels are 10f's and equal Swift's.
    select_region_by_element(&mut app, &w2, "tone", "gain 0.0 dB");
    app.call(
        "command.run",
        json!({"id": "editors.audio_editor", "window": w2}),
    );
    in_audio_editor(&mut app, &w2, "Audio Editor");
    let windows = app.call("state.get", json!({"target": "windows"}));
    let win = windows["windows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["number"] == w2)
        .unwrap()
        .clone();
    let width = win["frame"]["width"].as_f64().unwrap();
    let tree = app.call("ui.tree", json!({"window": w2}));
    let pane = find_group(&tree["nodes"], "Audio Editor Pane").expect("the pane");
    let (px, pw) = (
        pane["frame"]["x"].as_f64().unwrap(),
        pane["frame"]["width"].as_f64().unwrap(),
    );
    assert!(px > 0.0, "the left pane is shown: {pane}");
    for label in [
        "Audio Editor",
        "Region Gain",
        "Fade In Length",
        "Fade Out Length",
        "Region Start",
        "Region Length",
        "Normalize Peak",
        "Normalize",
        "Zoom Out",
        "Zoom In",
        "Fit Region",
        "Shorter Waveform",
        "Taller Waveform",
    ] {
        let n = in_audio_editor(&mut app, &w2, label);
        let (x, wd) = (
            n["frame"]["x"].as_f64().unwrap(),
            n["frame"]["width"].as_f64().unwrap(),
        );
        assert!(
            x >= px - 0.5 && x + wd <= px + pw + 0.5 && x + wd <= width + 0.5,
            "{label:?} at {x}+{wd} is outside the pane {px}+{pw} or the window {width}"
        );
    }

    // Project Settings: 24-bit to float, every file converted.
    let r = app.call(
        "command.run",
        json!({"id": "file.project_settings", "params": {"depth": "32f"}, "window": w2}),
    );
    assert_eq!(r["undo"], "Change Project Format", "{r}");
    let p = app.call("state.get", json!({"target": "project", "window": w2}));
    assert_eq!(
        (p["depth"].clone(), p["mismatched"].clone()),
        (json!("32f"), json!(0)),
        "{p}"
    );
    let m = app.call("state.get", json!({"target": "media", "window": w2}));
    let tone = m["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["name"] == "tone")
        .unwrap()
        .clone();
    assert_eq!(tone["offline"], false, "{m}");
    app.quit();
}

/// Ported from `regions_normalize_relink_and_trash` — its import, save and
/// relink part: Save As carries the media and the overview cache; an
/// undone import keeps its file for the redo history until another edit
/// drops it, when Save moves the orphan to the trash folder; a moved file
/// is relinked over the channel (no path names the Relink dialog, an
/// unknown item is refused) and copied back under a free name. The
/// fixtures are VizDAW CAF files, which import at the project's rate on
/// every platform.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_relinks_imported_media() {
    let tmp = temp_home();
    let trash = tmp.path().join("Trash");
    let trash_env = trash.to_string_lossy().into_owned();
    let mut app = App::start_with(tmp.path(), false, &[("VIZDAW_TRASH_DIR", &trash_env)]);
    let home = app.launched.home.clone();
    // 2 s of stereo at 0.25 (−12.04 dBFS), and a short extra file.
    let tone = home.join("tone.caf");
    audio_file(&tone, 96_000);
    let extra = home.join("extra.caf");
    audio_file(&extra, 4_800);

    // The demo, with the tone in a new track at bar 1.
    let demo = app.call("command.run", json!({"id": "file.create_demo"}));
    let w = demo["window"].clone();
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    let seq = doc["selected_seq"].as_u64().unwrap();
    let r = app.call(
        "command.run",
        json!({"id": "media.import", "params": {"path": tone, "seq": seq, "tick": 0}, "window": w}),
    );
    assert_eq!(r["undo"], "Import Audio", "{r}");
    let m = app.call("state.get", json!({"target": "media", "window": w}));
    let item = m["items"][0].clone();
    assert_eq!(
        (item["name"].clone(), item["used_percent"].clone()),
        (json!("tone"), json!(100.0)),
        "{m}"
    );
    let media = item["id"].as_u64().unwrap();

    // Skipped: selecting the region by its element and `region.normalize`
    // (its dialog, refusals and the region's gain label) wait for the
    // Region slice.

    // Save As carries the media and the overview cache (the worker writes
    // the overview after the import, so it may land a moment later).
    let pkg = home.join("Regions.vizdaw");
    app.call(
        "command.run",
        json!({"id": "file.save_as", "params": {"path": pkg}, "window": w}),
    );
    assert!(pkg.join("Media/tone.caf").is_file());
    let caches = || {
        std::fs::read_dir(pkg.join("Media/.overviews"))
            .map(|d| {
                d.flatten()
                    .filter(|e| e.path().extension().is_some_and(|x| x == "vzov"))
                    .count()
            })
            .unwrap_or(0)
    };
    let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
    while caches() == 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(caches(), 1, "the overview came along");

    // An import, undone: redo can bring it back, so Save keeps its file.
    let r = app.call(
        "command.run",
        json!({"id": "media.import", "params": {"path": extra}, "window": w}),
    );
    assert_eq!(r["undo"], "Import Audio", "{r}");
    assert!(pkg.join("Media/extra.caf").is_file());
    app.call("command.run", json!({"id": "edit.undo", "window": w}));
    app.call("command.run", json!({"id": "file.save", "window": w}));
    assert!(
        pkg.join("Media/extra.caf").is_file(),
        "the redo history needs it"
    );
    // Another edit drops the redo history; Save moves the orphan to the
    // trash folder. (An autosave written meanwhile would rightly keep it,
    // so none is left lying around.)
    let r = app.call(
        "command.run",
        json!({"id": "media.rename", "params": {"media": media, "name": "Tone"}, "window": w}),
    );
    assert_eq!(r["undo"], "Rename Media", "{r}");
    let _ = std::fs::remove_dir_all(pkg.join("Autosave"));
    app.call("command.run", json!({"id": "file.save", "window": w}));
    assert!(
        !pkg.join("Media/extra.caf").exists(),
        "nothing references it"
    );
    assert!(trash.join("extra.caf").is_file(), "moved, never unlinked");

    // Relink: the tone moves out; without a path the dialog is named; the
    // relink copies it back under a free name (`tone.caf` is still the
    // undo history's).
    let moved = home.join("moved/tone.caf");
    std::fs::create_dir_all(moved.parent().unwrap()).unwrap();
    std::fs::rename(pkg.join("Media/tone.caf"), &moved).unwrap();
    let e = app.call_err(
        "command.run",
        json!({"id": "media.relink", "params": {"media": media}, "window": w}),
    );
    assert_eq!(e.dialog.as_deref(), Some("Relink"), "{e}");
    let e = app.call_err(
        "command.run",
        json!({"id": "media.relink", "params": {"media": 999_999, "path": moved}, "window": w}),
    );
    assert_eq!(e.code, core_control::ErrorCode::InvalidParams, "{e}");
    let r = app.call(
        "command.run",
        json!({"id": "media.relink", "params": {"media": media, "path": moved}, "window": w}),
    );
    assert_eq!(r["undo"], "Relink Media", "{r}");
    let m = app.call("state.get", json!({"target": "media", "window": w}));
    let item = &m["items"][0];
    assert_eq!(
        (
            item["name"].clone(),
            item["path"].clone(),
            item["offline"].clone()
        ),
        (json!("Tone"), json!("Media/tone 2.caf"), json!(false)),
        "{m}"
    );
    // Under the channel the Relink sheet never showed.
    let tree = app.call("ui.tree", json!({"window": w}));
    assert!(
        !tree["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["role"] == "sheet"),
        "no sheet under the channel"
    );

    // The media pool window, by ID.
    app.call(
        "command.run",
        json!({"id": "window.media_pool", "window": w}),
    );
    wait_for_window_row(&mut app, "media pool", |x| x["kind"] == "media_pool");
    app.quit();
}

/// Ported from `bounces_the_demo_and_checks_the_file`:
/// README steps 180–184 through the channel (plan 5f-2; spec §12.3 "bounce
/// and check the file"): a bounce of four bars to a 16-bit WAV, refused
/// over the same file without `replace`, then Add to project; hostile
/// calls refused.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_bounces_the_demo_and_checks_the_file() {
    let tmp = temp_home();
    let mut app = App::start(tmp.path(), false);
    let home = app.launched.home.clone();
    let src = home.join("tone.caf");
    audio_file(&src, 96_000);
    let demo = app.call("command.run", json!({"id": "file.create_demo_audio"}));
    let w = demo["window"].clone();
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    let seq = doc["selected_seq"].as_u64().unwrap();
    let r = app.call(
        "command.run",
        json!({"id": "media.import", "params": {"path": src, "seq": seq, "tick": 0}, "window": w}),
    );
    assert_eq!(r["undo"], "Import Audio", "{r}");

    // Four bars from tick 0 at 120 BPM: 16 × 15 360 ticks, 16 × 24 000 frames.
    let (end, range) = (16 * 15_360, 384_000u64);
    let mix = home.join("mix.wav");
    let params = json!({"path": mix, "bits": "16", "rate": 48_000, "range": "selection", "start": 0, "end": end});
    let r = app.call(
        "command.run",
        json!({"id": "file.bounce", "params": params.clone(), "window": w}),
    );
    let status = r["status"].as_str().unwrap_or("").to_string();
    assert!(
        status.starts_with("wrote ") && status.contains(&mix.display().to_string()),
        "{r}"
    );
    let (rate, ch, bits, frames, samples) = read_wav16(&mix);
    assert_eq!((rate, ch, bits), (48_000, 2, 16), "{status}");
    assert!(
        (range..=range + 480_000).contains(&frames),
        "{frames} frames: the range plus at most the 10 s tail (pre-flight M11)"
    );
    assert!(
        samples[..2 * 96_000].iter().any(|s| *s != 0),
        "the imported 0.25 tone sounds in the first bar"
    );
    let before = std::fs::read(&mix).unwrap();

    // The same path without `replace`: refused, the file unchanged.
    let e = app.call_err(
        "command.run",
        json!({"id": "file.bounce", "params": params, "window": w}),
    );
    assert_eq!(e.code, core_control::ErrorCode::Failed, "{e:?}");
    assert!(e.message.contains("exists"), "{e:?}");
    assert_eq!(std::fs::read(&mix).unwrap(), before);

    // Add to project: one undo step, a lane "Mix", a Bounced item.
    let r = app.call(
        "command.run",
        json!({"id": "file.bounce", "params": {"add_to_project": true, "range": "selection", "start": 0, "end": end}, "window": w}),
    );
    assert_eq!(r["undo"], "Bounce", "{r}");
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    assert_eq!(
        doc["lanes"].as_array().unwrap().last().unwrap()["name"],
        "Mix",
        "{doc}"
    );
    let m = app.call("state.get", json!({"target": "media", "window": w}));
    assert!(
        m["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["origin"] == "bounced"),
        "{m}"
    );

    // Hostile calls.
    let e = app.call_err(
        "command.run",
        json!({"id": "file.bounce", "params": {"format": "mp3", "path": mix}, "window": w}),
    );
    assert_eq!(e.code, core_control::ErrorCode::InvalidParams, "{e:?}");
    let e = app.call_err(
        "command.run",
        json!({"id": "file.bounce", "params": {}, "window": w}),
    );
    assert_eq!(e.code, core_control::ErrorCode::DialogRequired, "{e:?}");
    let e = app.call_err(
        "command.run",
        json!({"id": "file.bounce", "params": {"add_to_project": false}, "window": w}),
    );
    assert_eq!(
        e.code,
        core_control::ErrorCode::DialogRequired,
        "the app's check (pre-flight M6): {e:?}"
    );
    app.quit();
}

/// Ported from `midi_files_round_trip_over_the_channel`:
/// README 257–266 through the channel (plan 6a Task 10): export the demo
/// as a MIDI file and a MIDI Clip File, import them back into the demo and
/// into a new project, and the refusals. No call opens a sheet or a panel;
/// only the new project's window appears.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_midi_files_round_trip_over_the_channel() {
    use core_control::ErrorCode;
    let tmp = temp_home();
    let mut app = App::start(tmp.path(), false);
    let home = app.launched.home.clone();
    let demo = app.call("command.run", json!({"id": "file.create_demo"}));
    let w = demo["window"].clone();
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    let lanes = doc["lanes"].as_array().unwrap().clone();
    let tracks_before = lanes.len();
    // What plays is written (a reference's events too), and only tracks
    // with events make tracks again; the conductor makes none (F11).
    let midi_tracks = lanes
        .iter()
        .filter(|l| l["events"].as_u64().unwrap_or(0) + l["references"].as_u64().unwrap_or(0) > 0)
        .count();
    assert!(midi_tracks > 0, "{doc}");
    let windows = window_numbers(&mut app);

    // A dry run: a report, no file.
    let smf = home.join("demo.mid");
    let r = app.call(
        "command.run",
        json!({"id": "file.export_midi", "params": {"dry_run": true}, "window": w}),
    );
    assert!(r["report"]["summary"].is_string(), "{r}");
    assert_eq!(r["written"], json!([]), "{r}");
    assert!(!smf.exists());

    // The file, and what it wrote.
    let r = app.call(
        "command.run",
        json!({"id": "file.export_midi", "params": {"path": smf}, "window": w}),
    );
    assert_eq!(r["written"], json!([smf.display().to_string()]), "{r}");
    assert!(r["report"]["summary"].is_string(), "{r}");
    let bytes = std::fs::read(&smf).unwrap();
    assert_eq!(&bytes[..4], b"MThd");

    // One track as a MIDI Clip File.
    let clip = home.join("one.midi2");
    let lane = lanes
        .iter()
        .find(|l| l["events"].as_u64().unwrap_or(0) > 0)
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let r = app.call(
        "command.run",
        json!({"id": "file.export_midi_clip", "params": {"path": clip, "lanes": lane.to_string()}, "window": w}),
    );
    assert_eq!(r["written"], json!([clip.display().to_string()]), "{r}");
    assert_eq!(&std::fs::read(&clip).unwrap()[..8], b"SMF2CLIP");

    // Back into the demo at bar 9 (the demo is in 4/4): one undo step.
    let r = app.call(
        "command.run",
        json!({"id": "file.import_midi", "params": {"path": smf, "tick": 8 * 4 * 15_360}, "window": w}),
    );
    assert_eq!(r["undo"], "Import MIDI File", "{r}");
    let imported = r["report"].clone();
    assert!(imported["summary"].is_string(), "{r}");
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    assert_eq!(
        doc["lanes"].as_array().unwrap().len(),
        tracks_before + midi_tracks,
        "{doc}"
    );
    let r = app.call(
        "command.run",
        json!({"id": "file.interchange_report", "window": w}),
    );
    assert_eq!(r["report"], imported, "{r}");
    assert_eq!(
        window_numbers(&mut app),
        windows,
        "no call opened a sheet or a panel"
    );

    // As a new project: a second document, whose window is shown.
    let r = app.call(
        "command.run",
        json!({"id": "file.import_midi", "params": {"path": clip, "new_project": true}, "window": w}),
    );
    assert!(r["doc"].is_string() && r["doc"] != demo["doc"], "{r}");
    assert!(r["window"].is_i64(), "the new project's window: {r}");
    let after = window_numbers(&mut app);
    assert_eq!(after.len(), windows.len() + 1, "{after:?}");
    assert!(
        after
            .iter()
            .any(|(n, k)| *n == r["window"] && k == "document"),
        "{after:?}"
    );
    let made = app.call(
        "state.get",
        json!({"target": "document", "window": r["window"]}),
    );
    assert_eq!(made["lanes"].as_array().unwrap().len(), 1, "{made}");

    // Refusals: inside the demo's package, and no path.
    let pkg = home.join("Demo.vizdaw");
    app.call(
        "command.run",
        json!({"id": "file.save_as", "params": {"path": pkg}, "window": w}),
    );
    assert!(pkg.is_dir());
    let inside = pkg.join("inside.mid");
    let e = app.call_err(
        "command.run",
        json!({"id": "file.export_midi", "params": {"path": inside}, "window": w}),
    );
    assert_eq!(e.code, ErrorCode::Failed, "{e:?}");
    assert!(!inside.exists());
    let e = app.call_err(
        "command.run",
        json!({"id": "file.export_midi", "params": {}, "window": w}),
    );
    assert_eq!(e.code, ErrorCode::DialogRequired, "{e:?}");
    assert!(e.message.contains("Save"), "{e:?}");
    assert_eq!(window_numbers(&mut app).len(), windows.len() + 1);
    app.quit();
}

/// Ported from `exports_for_another_daw_over_the_channel`:
/// README 267–273 through the channel (plan 6b Task 5): export the demo for
/// another DAW, re-import its MIDI and stems, export again with "Add the
/// stems to this project", and the refusals. The reply comes once the
/// `.exportProject` job ends; no call opens a sheet or a panel.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_exports_for_another_daw_over_the_channel() {
    use core_control::ErrorCode;
    let tmp = temp_home();
    let mut app = App::start(tmp.path(), false);
    let home = app.launched.home.clone();
    let demo = app.call("command.run", json!({"id": "file.create_demo"}));
    let w = demo["window"].clone();
    let windows = window_numbers(&mut app);
    let tmp = home.join("Exports");
    std::fs::create_dir(&tmp).unwrap();
    let lanes = |app: &mut App| {
        let doc = app.call("state.get", json!({"target": "document", "window": w}));
        doc["lanes"].as_array().unwrap().len()
    };

    // A dry run: a report, nothing written.
    let r = app.call(
        "command.run",
        json!({"id": "file.export_for_daw", "params": {"dry_run": true, "path": tmp}, "window": w}),
    );
    assert!(r["report"]["summary"].is_string(), "{r}");
    assert_eq!(r["written"], json!([]), "{r}");
    assert_eq!(
        std::fs::read_dir(&tmp).unwrap().count(),
        0,
        "tmp stays empty"
    );

    // The folder and its files.
    let r = app.call(
        "command.run",
        json!({"id": "file.export_for_daw", "params": {"path": tmp}, "window": w}),
    );
    assert!(r["report"]["summary"].is_string(), "{r}");
    let written = r["written"].as_array().unwrap();
    assert_eq!(written.len(), 1, "{r}");
    let folder = PathBuf::from(written[0].as_str().unwrap());
    assert_eq!(folder.parent(), Some(tmp.as_path()), "{r}");
    let name = folder.file_name().unwrap().to_str().unwrap().to_string();
    assert!(name.ends_with(" for another DAW"), "{name}");
    for f in [
        "Tempo map.mid",
        "About these files.txt",
        "MIDI/All MIDI.mid",
    ] {
        assert!(folder.join(f).is_file(), "{f} in {folder:?}");
    }
    let stems = wavs_in(&folder.join("Audio"));
    assert!(!stems.is_empty(), "at least one stem");
    let mut all = Vec::new();
    walk(&tmp, &mut all);
    assert!(
        !all.iter()
            .any(|p| p.to_string_lossy().ends_with(".partial")),
        "no partial is left: {all:?}"
    );
    assert_eq!(
        window_numbers(&mut app),
        windows,
        "no call opened a sheet or a panel"
    );

    // The MIDI back in at the start: one track per MIDI track after the
    // conductor (F17).
    let all_midi = folder.join("MIDI/All MIDI.mid");
    let bytes = std::fs::read(&all_midi).unwrap();
    assert_eq!(&bytes[..4], b"MThd");
    let tracks = mtrk_chunks(&bytes)
        .checked_sub(1)
        .expect("a conductor track");
    assert!(tracks > 0, "{tracks}");
    let before = lanes(&mut app);
    let r = app.call(
        "command.run",
        json!({"id": "file.import_midi", "params": {"path": all_midi, "tick": 0}, "window": w}),
    );
    assert_eq!(r["undo"], "Import MIDI File", "{r}");
    assert_eq!(lanes(&mut app), before + tracks);

    // And the stems: one track each.
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    let seq = doc["selected_seq"].as_u64().unwrap();
    for (k, stem) in stems.iter().enumerate() {
        let before = lanes(&mut app);
        let r = app.call(
        "command.run",
        json!({"id": "media.import", "params": {"path": stem, "seq": seq, "tick": 0}, "window": w}),
    );
        assert_eq!(r["undo"], "Import Audio", "stem {k}: {r}");
        assert_eq!(lanes(&mut app), before + 1, "stem {k}");
    }

    // Again without adding: "… 2", and the undo label stays that of the
    // last edit.
    let r = app.call(
        "command.run",
        json!({"id": "file.export_for_daw", "params": {"path": tmp}, "window": w}),
    );
    assert_eq!(r["undo"], "Import Audio", "no edit without Add: {r}");
    assert_eq!(
        PathBuf::from(r["written"][0].as_str().unwrap()),
        tmp.join(format!("{name} 2")),
        "{r}"
    );

    // Again, adding the stems: "… 3", the first folder untouched, one
    // track per stem in one undo step.
    let first: Vec<PathBuf> = {
        let mut v = Vec::new();
        walk(&folder, &mut v);
        v.sort();
        v
    };
    let before = lanes(&mut app);
    let r = app.call(
    "command.run",
    json!({"id": "file.export_for_daw", "params": {"path": tmp, "add_to_project": true}, "window": w}),
);
    assert_eq!(r["undo"], "Add Stems", "{r}");
    let second = PathBuf::from(r["written"][0].as_str().unwrap());
    assert_eq!(second, tmp.join(format!("{name} 3")), "{r}");
    let added = wavs_in(&second.join("Audio")).len();
    assert!(added > 0, "{r}");
    assert_eq!(lanes(&mut app), before + added);
    app.call("command.run", json!({"id": "edit.undo", "window": w}));
    assert_eq!(
        lanes(&mut app),
        before,
        "one Undo removes every added track"
    );
    let mut again = Vec::new();
    walk(&folder, &mut again);
    again.sort();
    assert_eq!(again, first, "the first folder is untouched");
    let exported = r["report"].clone();
    let r = app.call(
        "command.run",
        json!({"id": "file.interchange_report", "window": w}),
    );
    assert_eq!(r["report"], exported, "{r}");

    // Refusals: inside the demo's package, and no path.
    let pkg = home.join("Demo.vizdaw");
    app.call(
        "command.run",
        json!({"id": "file.save_as", "params": {"path": pkg}, "window": w}),
    );
    assert!(pkg.is_dir());
    let e = app.call_err(
        "command.run",
        json!({"id": "file.export_for_daw", "params": {"path": pkg}, "window": w}),
    );
    assert_eq!(e.code, ErrorCode::Failed, "{e:?}");
    assert!(
        e.message.contains(&pkg.display().to_string()),
        "names the path: {e:?}"
    );
    let e = app.call_err(
        "command.run",
        json!({"id": "file.export_for_daw", "params": {}, "window": w}),
    );
    assert_eq!(e.code, ErrorCode::DialogRequired, "{e:?}");
    assert!(e.message.contains("Save"), "{e:?}");
    assert_eq!(window_numbers(&mut app), windows);
    app.quit();
}

/// Ported from `dawproject_round_trip_over_the_channel`:
/// README 282–290 through the channel (plan 6d Task 13): hostile calls to
/// both DAWproject commands change nothing and open nothing; a dry run
/// writes nothing; the export writes a ZIP and refuses to replace it
/// without `replace`; the import makes a new project with the demo's
/// tracks and the VizDAW-origin note, and its report is the one
/// `file.interchange_report` gives. Only the new project's window appears.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_dawproject_round_trip_over_the_channel() {
    use core_control::ErrorCode;
    let tmp = temp_home();
    let mut app = App::start(tmp.path(), false);
    let home = app.launched.home.clone();
    let demo = app.call("command.run", json!({"id": "file.create_demo"}));
    let w = demo["window"].clone();
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    let tracks = doc["lanes"].as_array().unwrap().len();
    assert!(tracks > 0, "{doc}");
    let windows = window_numbers(&mut app);
    let file = home.join("demo.dawproject");
    // Everything under the throwaway home, to show the dry run adds nothing.
    // The app keeps writing its own files there, so a folder that goes away
    // mid-walk is skipped.
    fn walk_quiet(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for p in rd.flatten().map(|e| e.path()) {
            out.push(p.clone());
            // lstat: a link is listed, never followed.
            if std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir()) {
                walk_quiet(&p, out);
            }
        }
    }
    let listing = || {
        let mut v = Vec::new();
        walk_quiet(&home, &mut v);
        v.sort();
        v
    };

    // Hostile calls: each refused, none opens anything.
    let e = app.call_err(
        "command.run",
        json!({"id": "file.export_dawproject", "params": {"path": file, "region_gain": "half"}, "window": w}),
    );
    assert_eq!(e.code, ErrorCode::InvalidParams, "{e:?}");
    let e = app.call_err(
        "command.run",
        json!({"id": "file.export_dawproject", "params": {"path": "demo.dawproject"}, "window": w}),
    );
    assert_eq!(e.code, ErrorCode::InvalidParams, "a relative path: {e:?}");
    let e = app.call_err(
        "command.run",
        json!({"id": "file.export_dawproject", "params": {}, "window": w}),
    );
    assert_eq!(e.code, ErrorCode::DialogRequired, "{e:?}");
    assert!(e.message.contains("Save"), "{e:?}");
    let e = app.call_err(
        "command.run",
        json!({"id": "file.import_dawproject", "params": {"path": file, "mode": "fuse"}, "window": w}),
    );
    assert_eq!(e.code, ErrorCode::InvalidParams, "{e:?}");
    assert!(!file.exists());
    assert_eq!(
        window_numbers(&mut app),
        windows,
        "no hostile call opened a sheet, a panel or a window"
    );

    // A dry run: a report, nothing written anywhere under the home.
    let before = listing();
    let r = app.call(
        "command.run",
        json!({"id": "file.export_dawproject", "params": {"dry_run": true}, "window": w}),
    );
    assert!(r["report"]["summary"].is_string(), "{r}");
    assert_eq!(r["written"], json!([]), "{r}");
    let new: Vec<_> = listing()
        .into_iter()
        .filter(|p| !before.contains(p))
        .filter(|p| {
            p.extension()
                .is_some_and(|e| e == "dawproject" || e == "partial")
        })
        .collect();
    assert!(new.is_empty(), "the dry run wrote {new:?}");
    assert!(!file.exists());

    // The file: a ZIP.
    let r = app.call(
        "command.run",
        json!({"id": "file.export_dawproject", "params": {"path": file}, "window": w}),
    );
    let summary = r["report"]["summary"].as_str().unwrap_or_default();
    assert!(summary.starts_with("Exported"), "{r}");
    let bytes = std::fs::read(&file).unwrap();
    assert_eq!(&bytes[..4], b"PK\x03\x04");
    assert_eq!(
        window_numbers(&mut app),
        windows,
        "the export opened nothing"
    );

    // Again without `replace`: refused, naming the file, which is kept.
    let e = app.call_err(
        "command.run",
        json!({"id": "file.export_dawproject", "params": {"path": file}, "window": w}),
    );
    assert_eq!(e.code, ErrorCode::Failed, "{e:?}");
    assert!(
        e.message.contains("demo.dawproject"),
        "names the file: {e:?}"
    );
    assert_eq!(std::fs::read(&file).unwrap(), bytes, "the old file is kept");

    // Back in as a new project: its window, the demo's tracks and the note.
    let r = app.call(
        "command.run",
        json!({"id": "file.import_dawproject", "params": {"path": file, "mode": "new"}, "window": w}),
    );
    assert!(r["doc"].is_string() && r["doc"] != demo["doc"], "{r}");
    assert!(r["window"].is_i64(), "the new project's window: {r}");
    let imported = r["report"].clone();
    assert!(
        imported
            .to_string()
            .contains("This file came from a VizDAW project"),
        "{imported}"
    );
    let after = window_numbers(&mut app);
    assert_eq!(after.len(), windows.len() + 1, "{after:?}");
    assert!(
        after
            .iter()
            .any(|(n, k)| *n == r["window"] && k == "document"),
        "{after:?}"
    );
    let made = app.call(
        "state.get",
        json!({"target": "document", "window": r["window"]}),
    );
    assert_eq!(made["lanes"].as_array().unwrap().len(), tracks, "{made}");

    // The new window's report is the import's.
    let again = app.call(
        "command.run",
        json!({"id": "file.interchange_report", "window": r["window"]}),
    );
    assert_eq!(again["report"], imported, "{again}");
    app.quit();
}

/// Ported from `aaf_round_trip_over_the_channel`:
/// README 300–309 through the channel (plan 6f Task 9): hostile calls to
/// both AAF commands are refused and open nothing; the export writes the
/// "<song> AAF" folder; the import makes a new project with the demo's
/// audio tracks and the note that the file came from VizDAW, with no
/// internal error. Only the new project's window appears.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_aaf_round_trip_over_the_channel() {
    use core_control::ErrorCode;
    let tmp = temp_home();
    let mut app = App::start(tmp.path(), false);
    let home = app.launched.home.clone();
    let demo = app.call("command.run", json!({"id": "file.create_demo_audio"}));
    let w = demo["window"].clone();
    let audio = |d: &Value| {
        d["lanes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|l| l["kind"] == "audio")
            .count()
    };
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    let tracks = audio(&doc);
    assert!(tracks > 0, "the demo has an audio track: {doc}");
    let windows = window_numbers(&mut app);
    let out = home.join("aaf-out");
    std::fs::create_dir(&out).unwrap();

    // Hostile calls: no `path` needs the Save dialog; a relative one is
    // refused; neither opens anything.
    let e = app.call_err(
        "command.run",
        json!({"id": "file.export_aaf", "params": {}, "window": w}),
    );
    assert_eq!(e.code, ErrorCode::DialogRequired, "{e:?}");
    assert!(e.message.contains("Save"), "{e:?}");
    let e = app.call_err(
        "command.run",
        json!({"id": "file.export_aaf", "params": {"path": "aaf-out"}, "window": w}),
    );
    assert_eq!(e.code, ErrorCode::InvalidParams, "a relative path: {e:?}");
    assert_eq!(
        window_numbers(&mut app),
        windows,
        "no hostile call opened a sheet, a panel or a window"
    );

    // The export: a folder with the AAF.
    let r = app.call(
        "command.run",
        json!({"id": "file.export_aaf", "params": {"path": out}, "window": w}),
    );
    assert!(r["report"]["summary"].is_string(), "{r}");
    let folder = PathBuf::from(r["written"][0].as_str().unwrap());
    let aaf = std::fs::read_dir(&folder)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|e| e == "aaf"))
        .unwrap_or_else(|| panic!("no .aaf in {folder:?}: {r}"));
    assert!(aaf.is_file(), "{aaf:?}");
    assert_eq!(
        window_numbers(&mut app),
        windows,
        "the export opened nothing"
    );

    // Back in as a new project: its window, no internal error, the note.
    let r = app.call(
        "command.run",
        json!({"id": "file.import_aaf", "params": {"path": aaf, "new_project": true}, "window": w}),
    );
    assert!(r["doc"].is_string() && r["doc"] != demo["doc"], "{r}");
    assert!(r["window"].is_i64(), "the new project's window: {r}");
    let report = r["report"].to_string();
    assert!(
        report.contains("This file came from VizDAW; AAF files open as new projects"),
        "{report}"
    );
    assert!(!report.contains("internal"), "{report}");
    let after = window_numbers(&mut app);
    assert_eq!(after.len(), windows.len() + 1, "{after:?}");
    let made = app.call(
        "state.get",
        json!({"target": "document", "window": r["window"]}),
    );
    assert_eq!(audio(&made), tracks, "{made}");
    app.quit();
}

/// Ported from `dawproject_merge_over_the_channel`:
/// README 291–299 through the channel (plan 6e Task 11): a file from
/// VizDAW without `mode` is `dialog_required` "Return"; hostile merge calls
/// are refused and open nothing; a preview and a merge of the project's own
/// unchanged export find nothing to merge, add no undo step and open no
/// window; `file.interchange_report` gives the merge's report; and 6d's
/// path (`mode: "new"`) still makes a new project.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_dawproject_merge_over_the_channel() {
    use core_control::ErrorCode;
    const NOTHING: &str = "Nothing to merge: the file matches the project.";
    let tmp = temp_home();
    let mut app = App::start(tmp.path(), false);
    let home = app.launched.home.clone();
    let demo = app.call("command.run", json!({"id": "file.create_demo"}));
    let w = demo["window"].clone();
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    let tracks = doc["lanes"].as_array().unwrap().len();
    assert!(tracks > 0, "{doc}");
    let project = home.join("demo.vizdaw");
    app.call(
        "command.run",
        json!({"id": "file.save_as", "params": {"path": project}, "window": w}),
    );
    assert!(project.join("project.json").is_file());
    let file = home.join("demo.dawproject");
    let r = app.call(
        "command.run",
        json!({"id": "file.export_dawproject", "params": {"path": file}, "window": w}),
    );
    let summary = r["report"]["summary"].as_str().unwrap_or_default();
    assert!(summary.starts_with("Exported"), "{r}");
    let windows = window_numbers(&mut app);

    // A file from VizDAW needs `mode`; hostile merge calls are refused.
    let e = app.call_err(
        "command.run",
        json!({"id": "file.import_dawproject", "params": {"path": file}, "window": w}),
    );
    assert_eq!(e.code, ErrorCode::DialogRequired, "{e:?}");
    assert!(e.message.contains("Return"), "{e:?}");
    let e = app.call_err(
        "command.run",
        json!({"id": "file.import_dawproject",
               "params": {"path": file, "mode": "merge", "snapshot": "x"}, "window": w}),
    );
    assert_eq!(e.code, ErrorCode::InvalidParams, "{e:?}");
    assert!(e.message.contains("snapshot"), "names `snapshot`: {e:?}");
    let e = app.call_err(
        "command.run",
        json!({"id": "file.import_dawproject",
               "params": {"path": file, "mode": "merge", "project": project}, "window": w}),
    );
    assert_eq!(e.code, ErrorCode::InvalidParams, "already open: {e:?}");
    assert_eq!(
        window_numbers(&mut app),
        windows,
        "no refused call opened a sheet, a panel or a window"
    );

    // A preview: the file matches the project; nothing changes.
    let before = app.call("state.get", json!({"target": "document", "window": w}));
    let r = app.call(
        "command.run",
        json!({"id": "file.import_dawproject",
               "params": {"path": file, "mode": "merge", "preview": true}, "window": w}),
    );
    assert_eq!(r["report"]["summary"], NOTHING, "{r}");
    let after = app.call("state.get", json!({"target": "document", "window": w}));
    assert_eq!(after["undo"], before["undo"], "the preview added no step");

    // The merge: the same summary, no undo step, no window.
    let r = app.call(
        "command.run",
        json!({"id": "file.import_dawproject",
               "params": {"path": file, "mode": "merge"}, "window": w}),
    );
    assert_eq!(r["report"]["summary"], NOTHING, "{r}");
    let merged = r["report"].clone();
    let after = app.call("state.get", json!({"target": "document", "window": w}));
    assert_eq!(
        after["undo"], before["undo"],
        "nothing to merge adds no step"
    );
    assert_eq!(
        window_numbers(&mut app),
        windows,
        "the merge opened nothing"
    );

    // Its report is the window's last.
    let again = app.call(
        "command.run",
        json!({"id": "file.interchange_report", "window": w}),
    );
    assert_eq!(again["report"], merged, "{again}");

    // 6d's path still works: a new project with the demo's tracks.
    let r = app.call(
        "command.run",
        json!({"id": "file.import_dawproject", "params": {"path": file, "mode": "new"}, "window": w}),
    );
    assert!(r["window"].is_i64(), "the new project's window: {r}");
    let now = window_numbers(&mut app);
    assert_eq!(now.len(), windows.len() + 1, "{now:?}");
    let made = app.call(
        "state.get",
        json!({"target": "document", "window": r["window"]}),
    );
    assert_eq!(made["lanes"].as_array().unwrap().len(), tracks, "{made}");
    app.quit();
}

// Slice 8a: recording and step entry over the channel. The offline
// device's fake input and `midi.inject`: no hardware, so they run on
// Linux CI too.

/// Polls `state.get record` until `ok` holds; returns it (copied from
/// `e2e.rs`).
fn wait_for_record(app: &mut App, window: &Value, ok: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
    loop {
        let r = app.call("state.get", json!({"target": "record", "window": window}));
        if ok(&r) {
            return r;
        }
        assert!(
            Instant::now() < deadline,
            "record state within {WAIT_MS} ms: {r}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The track named `name` in `state.get document` (copied from `e2e.rs`).
fn lane_named(app: &mut App, window: &Value, name: &str) -> Value {
    let doc = app.call("state.get", json!({"target": "document", "window": window}));
    doc["lanes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["name"] == name)
        .unwrap_or_else(|| panic!("no track {name} in {doc}"))
        .clone()
}

/// A project of one sequence "Take" at 120 BPM, `bars` bars long: "Keys"
/// (MIDI from source "Keys" on the built-in synth) and "Mic" (fake input
/// 1, heard never). Saved at `path`.
fn record_fixture(path: &std::path::Path, bars: i64) {
    use core_engine::fixtures::{Builder, Q};
    use core_model::command::{Command, LaneCmd, RoutingCmd, SequenceCmd};
    use core_model::ids::AnyId;
    use core_model::lane::{InputChannels, LaneInput, MonitorMode};
    use core_model::sequence::SeqLength;
    use core_model::tempo::{Bpm, TempoMap, TempoPoint};
    use core_model::time::Tick;
    let mut b = Builder::new();
    let synth = b.dest("Synth", "builtin:synth", 0).unwrap();
    let (seq, keys) = b.sequence("Take", "Keys", Some(synth)).unwrap();
    let mic = b.lane(seq, "Mic", None).unwrap();
    let r = b
        .run(Command::Routing(RoutingCmd::AddOutput {
            name: "Audio 1".into(),
            reference: "audio:1-2".into(),
        }))
        .unwrap();
    let out = r
        .created
        .iter()
        .find_map(|id| match id {
            AnyId::Output(o) => Some(*o),
            _ => None,
        })
        .unwrap();
    for c in [
        LaneCmd::SetOutput {
            seq,
            lane: mic,
            output: Some(out),
        },
        LaneCmd::SetInput {
            seq,
            lane: keys,
            input: Some(LaneInput::Midi {
                port: Some("Keys".into()),
                channel: None,
            }),
        },
        LaneCmd::SetInput {
            seq,
            lane: mic,
            input: Some(LaneInput::Audio {
                channels: InputChannels::Mono(0),
                return_of: None,
            }),
        },
        LaneCmd::SetMonitor {
            seq,
            lane: mic,
            monitor: MonitorMode::Off,
        },
    ] {
        b.run(Command::Lane(c)).unwrap();
    }
    b.run(Command::Sequence(SequenceCmd::SetTempo {
        seq,
        tempo: TempoMap::new(vec![TempoPoint::hold(Tick(0), Bpm::whole(120))]).unwrap(),
    }))
    .unwrap();
    b.run(Command::Sequence(SequenceCmd::SetLength {
        seq,
        length: SeqLength::Locked(Tick(bars * 4 * Q)),
    }))
    .unwrap();
    core_model::file::save(&b.finish(), path).unwrap();
}

/// Ported from `records_audio_loop_takes_and_midi` (README steps 130, 134
/// and 137): the offline device's fake input records onto an armed track
/// as one undo step "Record" with a recorded media item; loop recording
/// with a keep after pass 1 and a discard after pass 2 leaves two new
/// takes; MIDI injected into an armed track while recording lands as a
/// note. No audio device is opened and no microphone permission is
/// asked.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_records_audio_loop_takes_and_midi() {
    let home = temp_home();
    let mut app = App::start_with(home.path(), false, &[("VIZDAW_AUDIO_INPUT", "fake")]);
    // Four bars at 120 BPM: eight seconds a pass, so a keep or discard
    // lands in the pass it means even on a loaded machine.
    let path = home.path().join("Rec.vizdaw");
    record_fixture(&path, 4);
    let w = app.call("app.open", json!({"path": path}))["window"].clone();
    app.wait(&w, json!({"condition": "documents_at_least", "count": 1}));

    // Audio: arm Mic (none armed: the last track), record to the end.
    app.command("transport.arm_previous", json!({}));
    assert_eq!(lane_named(&mut app, &w, "Mic")["arm"], true);
    app.command(
        "record.set",
        json!({"replace": true, "loop": false, "pre_roll": 0}),
    );
    app.command("transport.record", json!({}));
    wait_for_record(&mut app, &w, |r| r["recording"] == true);
    // The sequence ends after eight seconds: the pass ends by itself.
    wait_for_record(&mut app, &w, |r| r["recording"] == false);
    wait_for_undo(&mut app, &w, "Record");
    let m = app.call("state.get", json!({"target": "media", "window": w}));
    let item = m["items"][0].clone();
    assert_eq!(item["origin"], "recorded", "{m}");
    assert!(
        item["path"]
            .as_str()
            .unwrap()
            .starts_with("Media/Recorded/Mic "),
        "{item}"
    );
    assert_eq!(
        (item["offline"].clone(), item["rate"].clone()),
        (json!(false), json!(48_000))
    );
    assert_eq!(lane_named(&mut app, &w, "Mic")["regions"], 1);
    let input = app.call("state.get", json!({"target": "input", "window": w}));
    assert_eq!(input["channels"], 3, "{input}");

    // Loop: keep after pass 1, discard after pass 2, stop in pass 3.
    app.command("record.set", json!({"loop": true, "passes_as_takes": true}));
    app.command("transport.record", json!({}));
    wait_for_record(&mut app, &w, |r| r["pass"].as_u64() >= Some(2));
    app.command("record.keep_pass", json!({}));
    wait_for_record(&mut app, &w, |r| r["pass"].as_u64() >= Some(3));
    app.command("record.discard_pass", json!({}));
    // Only the total: which pass each press lands on is timing.
    let r = app.call("state.get", json!({"target": "record", "window": w}));
    assert_eq!(
        r["kept"].as_u64().unwrap() + r["discarded"].as_u64().unwrap(),
        2,
        "{r}"
    );
    // Half a second into pass 3, counted from the pass's start.
    assert_eq!(r["pass"], 3, "{r}");
    let at = r["pass_start_file_frame"].as_u64().unwrap();
    wait_for_record(&mut app, &w, |r| r["frames"].as_u64() >= Some(at + 24_000));
    app.command("transport.record", json!({}));
    wait_for_record(&mut app, &w, |r| r["recording"] == false);
    wait_for_undo(&mut app, &w, "Record");
    let lane = lane_named(&mut app, &w, "Mic");
    assert_eq!(
        (lane["takes"].clone(), lane["active_take"].clone()),
        (json!(3), json!("Take 3")),
        "{lane}"
    );

    // MIDI: arm Keys instead, record from the start, play a note in.
    app.command("record.set", json!({"loop": false}));
    app.command("transport.arm_previous", json!({}));
    assert_eq!(lane_named(&mut app, &w, "Keys")["arm"], true);
    app.command("transport.return_to_start", json!({}));
    wait_for_tick(&mut app, &w, 0);
    app.command("transport.record", json!({}));
    wait_for_record(&mut app, &w, |r| {
        r["recording"] == true && r["frames"].as_u64() >= Some(2_400)
    });
    app.command("midi.inject", json!({"port": "Keys", "bytes": "90 3c 64"}));
    wait_for_record(&mut app, &w, |r| r["frames"].as_u64() >= Some(9_600));
    app.command("midi.inject", json!({"port": "Keys", "bytes": "80 3c 00"}));
    wait_for_record(&mut app, &w, |r| r["recording"] == false);
    wait_for_undo(&mut app, &w, "Record");
    let keys = lane_named(&mut app, &w, "Keys");
    assert_eq!(
        (&keys["events"], &keys["midi_regions"]),
        (&json!(1), &json!(1))
    );
    app.quit();
}

/// The first node whose label starts with `prefix` and holds `part`.
fn node_like(nodes: &Value, prefix: &str, part: &str) -> Option<Value> {
    nodes.as_array().into_iter().flatten().find_map(|n| {
        let l = n["label"].as_str().unwrap_or("");
        if l.starts_with(prefix) && l.contains(part) {
            Some(n.clone())
        } else {
            node_like(&n["children"], prefix, part)
        }
    })
}

/// Whether node `n`'s frame lies inside the rows of node `row` (its top
/// and bottom edges).
fn within_rows(n: &Value, row: &Value) -> bool {
    let (f, r) = (&n["frame"], &row["frame"]);
    let (y, h) = (f["y"].as_f64().unwrap(), f["height"].as_f64().unwrap());
    let (ry, rh) = (r["y"].as_f64().unwrap(), r["height"].as_f64().unwrap());
    y >= ry - 0.5 && y + h <= ry + rh + 0.5
}

/// Ported from `arms_meters_counts_in_and_draws_the_take` (plan 5d-1,
/// README 5d-2 steps): arming before any Play claims the engine and meters
/// the fake input, and the header shows the meter; a count-in plays before
/// the roll with the timeline standing still; the take's peak grows while
/// it records and the take draws on its track; its overview peaks at the
/// fake sine's −12 dBFS after Stop (5c final review M8), and the placed
/// region draws its waveform. The offline device: no hardware, no
/// permission prompt, nothing saved.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_arms_meters_counts_in_and_draws_the_take() {
    use core_engine::fixtures::{Builder, Q};
    use core_model::command::{Command, LaneCmd, RoutingCmd, SequenceCmd};
    use core_model::ids::AnyId;
    use core_model::lane::{InputChannels, LaneInput, MonitorMode};
    use core_model::sequence::SeqLength;
    use core_model::time::Tick;
    let home = temp_home();
    let mut app = App::start_with(home.path(), false, &[("VIZDAW_AUDIO_INPUT", "fake")]);
    // Eight bars at 120 BPM; track "Mic" records fake input 1, heard never.
    let mut b = Builder::new();
    let (seq, mic) = b.sequence("Take", "Mic", None).unwrap();
    let r = b
        .run(Command::Routing(RoutingCmd::AddOutput {
            name: "Audio 1".into(),
            reference: "audio:1-2".into(),
        }))
        .unwrap();
    let out = r
        .created
        .iter()
        .find_map(|id| match id {
            AnyId::Output(o) => Some(*o),
            _ => None,
        })
        .unwrap();
    for c in [
        LaneCmd::SetOutput {
            seq,
            lane: mic,
            output: Some(out),
        },
        LaneCmd::SetInput {
            seq,
            lane: mic,
            input: Some(LaneInput::Audio {
                channels: InputChannels::Mono(0),
                return_of: None,
            }),
        },
        LaneCmd::SetMonitor {
            seq,
            lane: mic,
            monitor: MonitorMode::Off,
        },
    ] {
        b.run(Command::Lane(c)).unwrap();
    }
    b.run(Command::Sequence(SequenceCmd::SetLength {
        seq,
        length: SeqLength::Locked(Tick(32 * Q)),
    }))
    .unwrap();
    let path = home.path().join("Arm.vizdaw");
    core_model::file::save(&b.finish(), &path).unwrap();
    let w = app.call("app.open", json!({"path": path}))["window"].clone();
    app.wait(&w, json!({"condition": "documents_at_least", "count": 1}));

    // Armed before any Play: the engine is claimed and the input metered.
    app.call(
        "command.run",
        json!({"id": "transport.arm_previous", "window": w}),
    );
    let input = wait_for_state(&mut app, &w, "input", |i| {
        i["levels"][0].as_f64().is_some_and(|l| l > 0.2)
    });
    assert_eq!(input["channels"], 3, "{input}");
    assert_eq!(
        input["levels"].as_array().map(Vec::len),
        Some(3),
        "a level per device channel: {input}"
    );
    assert_eq!(input["opening"], false, "{input}");
    let t = app.call("state.get", json!({"target": "transport", "window": w}));
    assert_eq!(t["playing"], false, "nothing played: {t}");
    // The header shows the input meter, and says what the track hears.
    wait_in_tree(&mut app, &w, "Mic's input meter", |nodes| {
        find_node(nodes, "Input level of Mic")?;
        node_like(nodes, "Audio track, Mic, ", "input In 1, monitoring off")
    });

    // The buffer size: one of six, as asked (the offline device keeps its
    // 512-frame blocks).
    app.call(
        "command.run",
        json!({"id": "audio.set", "params": {"buffer_frames": 256}, "window": w}),
    );
    let input = app.call("state.get", json!({"target": "input", "window": w}));
    assert_eq!(
        (
            input["buffer_frames"].clone(),
            input["device_buffer_frames"].clone()
        ),
        (json!(256), json!(512)),
        "{input}"
    );
    let e = app.call_err(
        "command.run",
        json!({"id": "audio.set", "params": {"buffer_frames": 100}, "window": w}),
    );
    assert_eq!(e.code, core_control::ErrorCode::InvalidParams, "{e}");
    let e = app.call_err(
        "command.run",
        json!({"id": "audio.set", "params": {"junk": 1}, "window": w}),
    );
    assert_eq!(e.code, core_control::ErrorCode::InvalidParams, "{e}");

    // One bar of count-in: the timeline stands still, nothing records.
    app.call(
        "command.run",
        json!({"id": "record.set", "params": {"count_in": 1, "loop": false, "replace": true}, "window": w}),
    );
    app.call(
        "command.run",
        json!({"id": "transport.record", "window": w}),
    );
    let t = wait_for_state(&mut app, &w, "transport", |t| t["counting_in"] == true);
    assert_eq!(t["playing"], false, "{t}");
    assert_eq!(t["tick"], json!(0), "the timeline stands at the start: {t}");
    let r = app.call("state.get", json!({"target": "record", "window": w}));
    assert_eq!(
        (r["recording"].clone(), r["frames"].clone()),
        (json!(true), json!(0)),
        "{r}"
    );
    // Then it rolls; the take's peak grows to the sine's.
    let r = wait_for_record(&mut app, &w, |r| {
        r["frames"].as_u64() >= Some(48_000) && r["lanes"][0]["peak"].as_f64() > Some(0.2)
    });
    assert!(
        (r["lanes"][0]["peak"].as_f64().unwrap() - 0.251).abs() < 0.01,
        "{r}"
    );
    assert_eq!(r["pass_start_tick"], json!(0), "{r}");
    // The buffer size stays while recording: busy, and nothing changes.
    let e = app.call_err(
        "command.run",
        json!({"id": "audio.set", "params": {"buffer_frames": 512}, "window": w}),
    );
    assert_eq!(e.code, core_control::ErrorCode::Busy, "{e}");
    let input = app.call("state.get", json!({"target": "input", "window": w}));
    assert_eq!(input["buffer_frames"], json!(256), "{input}");
    // The take draws on Mic while it records.
    wait_in_tree(&mut app, &w, "the recording take on Mic", |nodes| {
        let take = find_node(nodes, "Recording take")?;
        let row = node_like(nodes, "Audio track, Mic, ", "")?;
        within_rows(&take, &row).then_some(())
    });
    app.call(
        "command.run",
        json!({"id": "transport.record", "window": w}),
    );
    wait_for_record(&mut app, &w, |r| r["recording"] == false);
    wait_for_undo(&mut app, &w, "Record");
    let m = wait_for_state(&mut app, &w, "media", |m| !m["items"][0]["peak"].is_null());
    assert!(
        (m["items"][0]["peak"].as_f64().unwrap() - 0.251).abs() < 0.01,
        "{m}"
    );
    // The take is placed: no take drawn, and the region draws its waveform.
    wait_in_tree(&mut app, &w, "Mic's region drawn", |nodes| {
        let region = node_like(nodes, "Region ", " on Mic, ")?;
        (find_node(nodes, "Recording take").is_none() && region["value"] == "ready").then_some(())
    });
    app.quit();
}

/// Owner report 2026-12-02: a new song, a new instrument track, armed,
/// Record with one bar of count-in: the pass goes on past the bar an empty
/// song is long, and MIDI played in after it lands where it was played.
/// Everything as the app makes it: the track's own input (any port) and a
/// derived length.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_records_midi_into_a_new_song_past_its_first_bar() {
    use core_model::event::EventBody;
    const Q: i64 = 15_360;
    let home = temp_home();
    let mut app = App::start(home.path(), false);
    let w = app.command("file.new", json!({}))["window"].clone();
    app.wait(&w, json!({"condition": "documents_at_least", "count": 1}));
    let run = |app: &mut App, id: &str, params: Value| {
        app.call(
            "command.run",
            json!({"id": id, "params": params, "window": w}),
        )
    };
    run(&mut app, "track.new_instrument", json!({}));
    run(&mut app, "transport.arm_previous", json!({}));
    let lane = lane_named(&mut app, &w, "Inst 1");
    assert_eq!(lane["arm"], true, "{lane}");
    assert_eq!(
        (lane["input"]["kind"].clone(), lane["input"]["port"].clone()),
        (json!("midi"), Value::Null),
        "it hears every port: {lane}"
    );
    run(&mut app, "record.set", json!({"count_in": 1}));
    run(&mut app, "transport.record", json!({}));
    wait_for_state(&mut app, &w, "transport", |t| t["counting_in"] == true);
    // Two bars and a half past the roll (120 BPM, 24 000 frames a beat).
    let r = wait_for_record(&mut app, &w, |r| {
        r["recording"] == false || r["frames"].as_u64() >= Some(10 * 24_000)
    });
    assert_eq!(r["recording"], true, "the pass ended by itself: {r}");
    let inject = |app: &mut App, bytes: &str| {
        app.call(
            "command.run",
            json!({"id": "midi.inject", "params": {"port": "Keys", "bytes": bytes}, "window": w}),
        )
    };
    inject(&mut app, "90 3c 64");
    let at = r["frames"].as_u64().unwrap();
    wait_for_record(&mut app, &w, |r| r["frames"].as_u64() >= Some(at + 24_000));
    inject(&mut app, "80 3c 00");
    let r = wait_for_record(&mut app, &w, |r| {
        r["frames"].as_u64() >= Some(at + 2 * 24_000)
    });
    assert_eq!(r["recording"], true, "{r}");
    run(&mut app, "transport.record", json!({}));
    wait_for_record(&mut app, &w, |r| r["recording"] == false);
    wait_for_undo(&mut app, &w, "Record");
    let d = app.call("state.get", json!({"target": "document", "window": w}));
    // The note, and the new region it records into.
    assert_eq!(d["lanes"][0]["events"], 1, "{d}");
    assert_eq!(d["lanes"][0]["midi_regions"], 1, "{d}");
    assert!(d["sequences"][0]["length"].as_i64() >= Some(12 * Q), "{d}");
    let path = home.path().join("New.vizdaw");
    run(&mut app, "file.save_as", json!({"path": path}));
    let doc = core_model::file::load(&path).unwrap();
    let notes: Vec<(i64, u8)> = doc
        .sequences()
        .values()
        .flat_map(|s| s.lanes.iter())
        .filter_map(|l| l.active())
        .flat_map(|t| t.events.values())
        .filter_map(|e| match &e.body {
            EventBody::Note { pitch, .. } => Some((e.tick.0, *pitch)),
            _ => None,
        })
        .collect();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].0 >= 10 * Q && notes[0].1 == 60, "{notes:?}");
    app.quit();
}

/// Ported from `arpeggiates_an_injected_chord_while_recording` (spec
/// §12.3; README 239): a C major chord held for a bar into "Keys" with an
/// Up arpeggiator at 1/16 records as C, E, G repeating, each on a
/// sixteenth and half a sixteenth long. Offline device, no MIDI port.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_arpeggiates_an_injected_chord_while_recording() {
    use core_engine::fixtures::{Builder, Q};
    use core_model::command::{Command, LaneCmd, SequenceCmd};
    use core_model::event::EventBody;
    use core_model::input_fx::{Arp, InputFx, InputFxKind};
    use core_model::lane::LaneInput;
    use core_model::sequence::SeqLength;
    use core_model::time::Tick;
    let home = temp_home();
    let mut app = App::start(home.path(), false);
    let mut b = Builder::new();
    let synth = b.dest("Synth", "builtin:synth", 0).unwrap();
    let (seq, keys) = b.sequence("Arp", "Keys", Some(synth)).unwrap();
    for c in [
        LaneCmd::SetInput {
            seq,
            lane: keys,
            input: Some(LaneInput::Midi {
                port: Some("Keys".into()),
                channel: None,
            }),
        },
        LaneCmd::SetInputFx {
            seq,
            lane: keys,
            chain: vec![InputFx::new(InputFxKind::Arpeggiator(Arp::default()))],
        },
        LaneCmd::SetFlags {
            seq,
            lane: keys,
            mute: None,
            solo: None,
            arm: Some(true),
        },
    ] {
        b.run(Command::Lane(c)).unwrap();
    }
    b.run(Command::Sequence(SequenceCmd::SetLength {
        seq,
        length: SeqLength::Locked(Tick(8 * Q)),
    }))
    .unwrap();
    let path = home.path().join("Arp.vizdaw");
    core_model::file::save(&b.finish(), &path).unwrap();
    let w = app.call("app.open", json!({"path": path}))["window"].clone();
    app.wait(&w, json!({"condition": "documents_at_least", "count": 1}));
    let lane = lane_named(&mut app, &w, "Keys");
    assert_eq!(
        lane["input_fx"][0]["kind"]["arpeggiator"]["rate"]["division"], 16,
        "{lane}"
    );
    assert_eq!(lane["arm"], true, "{lane}");
    app.command(
        "record.set",
        json!({"replace": true, "loop": false, "pre_roll": 0, "count_in": 0}),
    );
    app.command("transport.record", json!({}));
    wait_for_record(&mut app, &w, |r| {
        r["recording"] == true && r["frames"].as_u64() >= Some(24_000)
    });
    app.command(
        "midi.inject",
        json!({"port": "Keys", "bytes": "90 3c 64 90 40 64 90 43 64"}),
    );
    wait_for_record(&mut app, &w, |r| r["frames"].as_u64() >= Some(24_000 * 5));
    app.command(
        "midi.inject",
        json!({"port": "Keys", "bytes": "80 3c 00 80 40 00 80 43 00"}),
    );
    wait_for_record(&mut app, &w, |r| r["recording"] == false);
    wait_for_undo(&mut app, &w, "Record");
    let input = app.call("state.get", json!({"target": "input", "window": w}));
    assert_eq!(input["midi_fx_dropped"], 0, "{input}");
    app.command("file.save", json!({}));
    let doc = core_model::file::load(&path).unwrap();
    let l = doc
        .sequence(seq)
        .unwrap()
        .lanes
        .iter()
        .find(|l| l.id == keys)
        .unwrap();
    let notes: Vec<(i64, u8, i64)> = l
        .active()
        .unwrap()
        .events
        .values()
        .filter_map(|e| match &e.body {
            EventBody::Note {
                pitch, duration, ..
            } => Some((e.tick.0, *pitch, duration.0)),
            _ => None,
        })
        .collect();
    assert!(notes.len() >= 12, "about a bar of sixteenths: {notes:?}");
    let first = [60u8, 64, 67]
        .iter()
        .position(|p| *p == notes[0].1)
        .expect("a chord note");
    for (k, (tick, pitch, duration)) in notes.iter().enumerate() {
        assert_eq!(*pitch, [60, 64, 67][(first + k) % 3], "{notes:?}");
        let off = tick % (Q / 4);
        assert!(
            off.min(Q / 4 - off) <= 2,
            "{tick} is off the sixteenths: {notes:?}"
        );
        assert!(
            (duration - Q / 8).abs() <= 2,
            "{duration} is not half a sixteenth: {notes:?}"
        );
    }
    app.quit();
}

/// Ported from `keys_drive_step_entry_locators_and_bindings` (README
/// steps 99–104), the step entry and locator half (G is
/// `gpui_g_toggles_snap`): T on, 4 an
/// eighth, a typed chord, 0 a rest, Delete takes steps back; P gives the
/// Position field the keyboard and a typed bar moves there, ⌥2 sets a
/// locator there, Return goes to the start and 2 jumps to the locator; a
/// bindings file moves Go to Locator 2 to X, and Reset puts it back.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_keys_drive_step_entry_and_locators() {
    use core_engine::fixtures::Builder;
    const Q: i64 = 15_360;
    let home = temp_home();
    let mut app = App::start(home.path(), false);
    let mut b = Builder::new();
    let synth = b.dest("Synth", "builtin:synth", 0).unwrap();
    b.sequence("Tune", "Keys", Some(synth)).unwrap();
    let path = home.path().join("Tune.vizdaw");
    core_model::file::save(&b.finish(), &path).unwrap();
    let window = app.call("app.open", json!({"path": path}))["window"].clone();
    app.wait(
        &window,
        json!({"condition": "documents_at_least", "count": 1}),
    );
    let key = |app: &mut App, k: &str, mods: Value| {
        app.call(
            "ui.key",
            json!({"window": window, "key": k, "modifiers": mods}),
        );
    };

    // Step entry: T, then 4 for eighths.
    key(&mut app, "t", json!([]));
    wait_for_editor(&mut app, &window, "step entry on", |e| {
        e["step"]["value"] == "quarter"
    });
    key(&mut app, "4", json!([]));
    wait_for_editor(&mut app, &window, "eighths", |e| {
        e["step"]["value"] == "eighth"
    });
    // A chord (MIDI input's stand-in), then a rest: the position moves on.
    app.call(
        "command.run",
        json!({"id": "step.notes", "params": {"pitches": "C4 E4 G4"}, "window": window}),
    );
    wait_for_undo(&mut app, &window, "Step Entry");
    let sel = app.call(
        "state.get",
        json!({"target": "selection", "window": window}),
    );
    assert_eq!(
        sel["events"].as_array().unwrap().len(),
        3,
        "the chord is selected: {sel}"
    );
    wait_for_tick(&mut app, &window, Q / 2);
    key(&mut app, "0", json!([]));
    wait_for_editor(&mut app, &window, "a rest", |e| e["step"]["tick"] == Q);
    // Delete takes the rest back, then the chord.
    key(&mut app, "delete", json!([]));
    wait_for_editor(&mut app, &window, "the rest back", |e| {
        e["step"]["tick"] == Q / 2
    });
    key(&mut app, "delete", json!([]));
    wait_for_undo(&mut app, &window, "Delete Last Step");
    wait_for_tick(&mut app, &window, 0);
    key(&mut app, "t", json!([]));
    wait_for_editor(&mut app, &window, "step entry off", |e| e["step"].is_null());

    // P gives the Position field the keyboard, a typed bar and Return
    // move there; ⌥2 sets locator 2 there. A short bar keeps Position on
    // it (the default bar can fold it into » on a small screen).
    app.call(
        "command.run",
        json!({"id": "ui.set_transport_bar", "params": {"items": "cluster,position_field"}}),
    );
    wait_for_node(&mut app, &window, "Position");
    key(&mut app, "p", json!([]));
    app.call("ui.key", json!({"window": window, "text": "3\n"}));
    wait_for_tick(&mut app, &window, 8 * Q);
    key(&mut app, "2", json!(["option"]));
    wait_for_editor(&mut app, &window, "locator 2", |e| {
        e["transport"]["locators"][2] == 8 * Q
    });
    key(&mut app, "return", json!([]));
    wait_for_tick(&mut app, &window, 0);
    key(&mut app, "2", json!([]));
    wait_for_tick(&mut app, &window, 8 * Q);

    // A bindings file moves Go to Locator 2 to X.
    let keys = app.launched.home.join("mine.vizkeys");
    std::fs::write(
        &keys,
        r#"{"vizdaw_keys": 1, "bindings": {"locator.go_2": ["X"]}}"#,
    )
    .unwrap();
    app.call(
        "command.run",
        json!({"id": "keys.load", "params": {"path": keys}}),
    );
    key(&mut app, "return", json!([]));
    wait_for_tick(&mut app, &window, 0);
    key(&mut app, "2", json!([]));
    let t = app.call(
        "state.get",
        json!({"target": "transport", "window": window}),
    );
    assert_eq!(t["tick"], 0, "2 no longer goes to the locator");
    key(&mut app, "x", json!([]));
    wait_for_tick(&mut app, &window, 8 * Q);
    app.call("command.run", json!({"id": "keys.reset"}));
    key(&mut app, "return", json!([]));
    wait_for_tick(&mut app, &window, 0);
    key(&mut app, "2", json!([]));
    wait_for_tick(&mut app, &window, 8 * Q);
    app.quit();
}

/// `record.recover` over the channel (slice 8a; Linux since slice 10r): a
/// take left in the project's `Media/Recorded` that no region uses is
/// offered at the next open, without the Recovered Recordings alert while
/// the channel is on. Trash moves it to the trash folder (the e2e's own,
/// never the desktop's Trash).
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_record_recover_trash_over_the_channel() {
    let home = temp_home();
    let trash = home.path().join("Trash");
    let trash_env = trash.to_string_lossy().into_owned();
    // Never the desktop's Trash: a folder of the throwaway home.
    let env = [
        ("VIZDAW_AUDIO_INPUT", "fake"),
        ("VIZDAW_TRASH_DIR", trash_env.as_str()),
    ];
    let mut app = App::start_with(home.path(), false, &env);
    let path = home.path().join("Left.vizdaw");
    record_fixture(&path, 1);
    let w = app.call("app.open", json!({"path": path}))["window"].clone();
    app.wait(&w, json!({"condition": "documents_at_least", "count": 1}));
    let err = app.call_err(
        "command.run",
        json!({"id": "record.recover", "params": {"action": "trash"}, "window": w}),
    );
    assert_eq!(
        (err.code, err.message.as_str()),
        (
            core_control::ErrorCode::Unavailable,
            "There are no recovered recordings."
        )
    );
    // One pass to the end (two seconds), saved.
    app.command("transport.arm_previous", json!({}));
    app.command(
        "record.set",
        json!({"replace": true, "loop": false, "pre_roll": 0, "count_in": 0}),
    );
    app.command("transport.record", json!({}));
    wait_for_record(&mut app, &w, |r| r["recording"] == true);
    wait_for_record(&mut app, &w, |r| r["recording"] == false);
    wait_for_undo(&mut app, &w, "Record");
    app.command("file.save", json!({}));
    // Quit (closing moves unused media to the trash, and has finished
    // once the app is gone), leave a second copy of the take that nothing
    // names, then open the project in a new app.
    app.quit();
    let recorded = path.join("Media/Recorded");
    let take = std::fs::read_dir(&recorded)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|x| x == "caf"))
        .unwrap_or_else(|| panic!("no take in {}", recorded.display()));
    let left = recorded.join("Left Behind.caf");
    std::fs::copy(&take, &left).unwrap();
    let mut app = App::start_with(home.path(), false, &env);
    let w = app.call("app.open", json!({"path": path}))["window"].clone();
    app.wait(&w, json!({"condition": "documents_at_least", "count": 1}));
    let r = app.call("state.get", json!({"target": "record", "window": w}));
    assert_eq!(
        r["recovered"],
        json!(["Media/Recorded/Left Behind.caf"]),
        "{r}"
    );
    let shown = app.call("state.get", json!({"target": "windows"}));
    assert_eq!(
        shown["alerts"],
        json!([]),
        "no alert under the channel: {shown}"
    );
    let d = app.call("state.get", json!({"target": "document", "window": w}));
    assert_eq!(d["alert"], Value::Null, "{d}");

    let answer = app.client.call(
        "command.run",
        json!({"id": "record.recover", "params": {"action": "trash"}, "window": w}),
        Duration::from_millis(WAIT_MS),
    );
    answer.unwrap_or_else(|e| panic!("record.recover: {e:?}"));
    assert!(!left.exists(), "moved out of the project");
    assert!(
        trash.join("Left Behind.caf").is_file(),
        "into the trash folder"
    );
    let shown = app.call("state.get", json!({"target": "windows"}));
    assert_eq!(shown["alerts"], json!([]), "{shown}");
    app.quit();
}

/// The bar part of `groups_vcas_and_transport_bar_over_the_channel`
/// (slice 8b Task 5): a `command:window.mixer` button's click opens a
/// Mixer window; Reset puts the default bar back with Click on it; the
/// click's settings show in `state.get transport` and on the bar; Click's
/// menu refuses the channel; a hostile level is refused.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_transport_bar_click_and_command_buttons() {
    use core_control::ErrorCode;
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());
    let before = mixer_windows(&mut app).len();
    run_in(
        &mut app,
        &w,
        "ui.set_transport_bar",
        json!({"items": "cluster,command:window.mixer"}),
    );
    // The menu bar has a "Mixer" menu too: look for the bar's button.
    let button = wait_in_tree(&mut app, &w, "the Mixer button", |nodes| {
        nodes
            .as_array()?
            .iter()
            .find(|n| n["role"] == "button" && n["label"] == "Mixer")
            .cloned()
    });
    assert_eq!(button["enabled"], true, "{button}");
    app.call("ui.click", json!({"window": w, "element": button["id"]}));
    let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
    while mixer_windows(&mut app).len() <= before {
        assert!(Instant::now() < deadline, "no mixer window opened");
        std::thread::sleep(Duration::from_millis(200));
    }
    run_in(&mut app, &w, "ui.reset_transport_bar", json!({}));
    // The default bar has Click; unknown or off, it reads off.
    wait_for_node(&mut app, &w, "Click Options");

    // The click: its settings show in the transport state and on the bar.
    run_in(&mut app, &w, "transport.click", json!({"on": true}));
    run_in(
        &mut app,
        &w,
        "transport.set_click_level",
        json!({"level_db": "-12"}),
    );
    run_in(
        &mut app,
        &w,
        "transport.set_click_mode",
        json!({"mode": "record_only"}),
    );
    let t = app.call("state.get", json!({"target": "transport", "window": w}));
    assert_eq!(t["click"]["on"], true, "{t}");
    assert!(
        (t["click"]["level_db"].as_f64().unwrap() + 12.0).abs() < 1e-3,
        "{t}"
    );
    assert_eq!(t["click"]["mode"], "record_only", "{t}");
    wait_in_tree(&mut app, &w, "Click on", |nodes| {
        find_node(nodes, "Click").filter(|n| n["role"] == "button" && n["value"] == "on")
    });
    // Click's menu would track modally: the channel gets the commands.
    let options = wait_for_node(&mut app, &w, "Click Options");
    app.call("ui.click", json!({"window": w, "element": options["id"]}));
    wait_for_editor(&mut app, &w, "the channel note", |e| {
        e["status"]
            == "Click's menu does not open for the control channel; use \
                transport.set_click_level or transport.set_click_mode."
    });
    let e = app.call_err(
        "command.run",
        json!({"id": "transport.set_click_level", "params": {"level_db": "6"}, "window": w}),
    );
    assert_eq!(e.code, ErrorCode::InvalidParams, "{e}");
    app.quit();
}

// Host track H2: plug-in editor windows, on the real core and the test
// plug-ins (`test-plugins`). The app opens its catalog at launch (no scan),
// so the throwaway home's catalog is seeded with the test bundles and a
// copy of the demo gets an insert by hand.

/// The support folder the GPUI app reads under `home` (its `HOME`).
fn support_in(home: &std::path::Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support/VizDAW")
    } else {
        home.join(".local/share/vizdaw")
    }
}

/// Seeds `home`'s catalog with every plug-in of the CLAP bundles `clap`
/// and the VST3 bundles `vst3`, as a scan would record them; answers
/// their references.
fn seed_catalog(
    home: &std::path::Path,
    clap: &[PathBuf],
    vst3: &[PathBuf],
) -> Vec<core_model::mixer::PluginRef> {
    use core_host::catalog::{Catalog, CatalogEntry, ScanStatus, Source};
    let mut catalog = Catalog::new();
    let mut refs = Vec::new();
    let bundles = clap
        .iter()
        .map(|p| (Source::clap_bundle(p), core_host::clap::list_bundle(p)))
        .chain(
            vst3.iter()
                .map(|p| (Source::vst3_bundle(p), core_host::vst3::list_bundle(p))),
        );
    for (src, listed) in bundles {
        let listed = listed.unwrap_or_else(|e| panic!("{}: {e}", src.path.display()));
        let entries = listed
            .into_iter()
            .map(|(plugin, kind)| {
                refs.push(plugin.clone());
                CatalogEntry {
                    source: src.clone(),
                    plugin,
                    kind: Some(kind),
                    info: None,
                    status: ScanStatus::Ok,
                }
            })
            .collect();
        catalog.record(&src, entries);
    }
    let support = support_in(home);
    std::fs::create_dir_all(&support).unwrap();
    catalog
        .save(&support.join("plugins.json"))
        .expect("the seeded catalog");
    refs
}

/// The reference `id` among `refs`.
fn plugin_ref(refs: &[core_model::mixer::PluginRef], id: &str) -> core_model::mixer::PluginRef {
    refs.iter()
        .find(|r| r.id == id)
        .unwrap_or_else(|| panic!("no plug-in {id} in {refs:?}"))
        .clone()
}

/// Saves the open demo (`w`) as `Demo.vizdaw` in `home`, copies it to
/// `name`.vizdaw with `plugin` as the Built-in Synth strip's insert, and
/// opens the copy: its window and the insert's slot ID.
fn open_with_insert(
    app: &mut App,
    home: &std::path::Path,
    w: &Value,
    plugin: &core_model::mixer::PluginRef,
    name: &str,
) -> (Value, u64, PathBuf) {
    let demo = home.join("Demo.vizdaw");
    app.call(
        "command.run",
        json!({"id": "file.save_as", "params": {"path": demo}, "window": w}),
    );
    let song = home.join(format!("{name}.vizdaw"));
    copy_dir(&demo, &song);
    let file = song.join("project.json");
    let mut project: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let doc = &mut project["document"];
    let id = doc["counters"]["plugin"].as_u64().unwrap();
    doc["counters"]["plugin"] = json!(id + 1);
    let slot =
        core_model::mixer::PluginSlot::new(core_model::ids::PluginInstanceId(id), plugin.clone());
    let strip = doc["mixer"]["strips"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|s| s["name"] == "Built-in Synth")
        .expect("the demo's Built-in Synth strip");
    strip["inserts"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::to_value(&slot).unwrap());
    std::fs::write(&file, serde_json::to_vec_pretty(&project).unwrap()).unwrap();
    let opened = app.call("app.open", json!({"path": song}));
    let window = opened["window"].clone();
    assert!(window.as_i64().is_some(), "{opened}");
    (window, id, song)
}

/// What gives another copy of the app the user's folders of the one under
/// `home` (macOS and Linux, as [`support_in`]).
fn second_copy_env(home: &std::path::Path) -> Vec<(&'static str, String)> {
    let at = |p: PathBuf| p.to_str().unwrap().to_string();
    vec![
        ("HOME", at(home.to_path_buf())),
        ("CFFIXED_USER_HOME", at(home.to_path_buf())),
        ("XDG_DATA_HOME", at(home.join(".local/share"))),
    ]
}

fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let p = e.path();
        let dest = to.join(e.file_name());
        if p.is_dir() {
            copy_dir(&p, &dest);
        } else {
            std::fs::copy(&p, &dest).unwrap();
        }
    }
}

/// Insert `slot` of `state.get mixer`, if it is there.
fn insert_of(m: &Value, slot: u64) -> Option<Value> {
    m["strips"]
        .as_array()?
        .iter()
        .flat_map(|s| s["inserts"].as_array().cloned().unwrap_or_default())
        .find(|i| i["slot"] == slot)
}

/// The node with role `role` labelled `label`.
fn find_role(nodes: &Value, role: &str, label: &str) -> Option<Value> {
    nodes.as_array().into_iter().flatten().find_map(|n| {
        if n["role"] == role && n["label"].as_str() == Some(label) {
            Some(n.clone())
        } else {
            find_role(&n["children"], role, label)
        }
    })
}

/// The `state.get windows` rows of kind `plugin`.
fn plugin_windows(app: &mut App) -> Vec<Value> {
    let w = app.call("state.get", json!({"target": "windows"}));
    w["windows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["kind"] == "plugin")
        .cloned()
        .collect()
}

/// Polls until a plug-in window titled `title` whose content is `size`
/// (points) is listed; its row.
fn wait_for_plugin_window(app: &mut App, title: &str, size: Option<(f64, f64)>) -> Value {
    let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
    loop {
        let rows = plugin_windows(app);
        if let Some(row) = rows.iter().find(|r| {
            r["title"] == title
                && size.is_none_or(|(w, h)| {
                    r["content"]["width"].as_f64() == Some(w)
                        && r["content"]["height"].as_f64() == Some(h)
                })
        }) {
            return row.clone();
        }
        assert!(
            Instant::now() < deadline,
            "no plug-in window {title:?} of {size:?} within {WAIT_MS} ms: {rows:?}\nlog:\n{}",
            log_tail(&app.launched.log, 40)
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Polls until no plug-in window is listed.
fn wait_for_no_plugin_window(app: &mut App) {
    let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
    loop {
        let rows = plugin_windows(app);
        if rows.is_empty() {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "plug-in windows stay open: {rows:?}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Opens the document's Mixer window and double-clicks the insert slot
/// named `name` there (`slot`; a window opened while it loads opens its
/// editor once it has); the Mixer window's number.
fn double_click_slot(app: &mut App, w: &Value, slot: u64, name: &str) -> Value {
    wait_for_state(app, w, "mixer", |m| insert_of(m, slot).is_some());
    app.call("command.run", json!({"id": "window.mixer", "window": w}));
    let mixer = wait_for_mixer_window(app);
    let button = wait_in_tree(app, &mixer, name, |n| find_role(n, "button", name));
    app.call(
        "ui.click",
        json!({"window": mixer, "element": button["id"], "count": 2}),
    );
    mixer
}

/// README 11, 12 and 18 on the CLAP `timer` kind (a headless embedded
/// editor, 300×200): a double-click on its slot opens "‹strip› — ‹plug-in›"
/// with the editor under the 37-pt header, 240 high, the least there is; the header's Bypass toggles the
/// slot; ⌘W closes the window and leaves the plug-in; saved with the
/// window open, closed and reopened, the window is back; removing the slot
/// closes it.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_plugin_window_opens_bypasses_and_reopens_with_the_project() {
    let home = temp_home();
    let refs = seed_catalog(home.path(), &[test_plugins::bundle()], &[]);
    let timer = plugin_ref(&refs, "vizdaw.test.timer");
    let (mut app, demo) = start_demo(home.path());
    let (w, slot, song) = open_with_insert(&mut app, home.path(), &demo, &timer, "Timer");
    let title = "Built-in Synth \u{2014} Test Timer";

    // 11: the double-click opens the window, the editor under the header.
    let mixer = double_click_slot(&mut app, &w, slot, "Test Timer");
    let row = wait_for_plugin_window(&mut app, title, Some((300.0, 240.0)));
    assert_eq!(
        row["doc"],
        app.call("state.get", json!({"target": "windows"}))["windows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["number"] == w)
            .unwrap()["doc"]
    );
    let pw = row["number"].clone();
    // A second double-click brings the same window forward.
    let button = wait_in_tree(&mut app, &mixer, "slot", |n| {
        find_role(n, "button", "Test Timer")
    });
    app.call(
        "ui.click",
        json!({"window": mixer, "element": button["id"], "count": 2}),
    );
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(plugin_windows(&mut app).len(), 1, "one window per slot");

    // 12: Bypass from the header, both ways.
    for on in [true, false] {
        let bypass = wait_in_tree(&mut app, &pw, "Bypass", |n| {
            find_role(n, "checkbox", "Bypass")
        });
        app.call("ui.click", json!({"window": pw, "element": bypass["id"]}));
        wait_for_state(&mut app, &w, "mixer", |m| {
            insert_of(m, slot).is_some_and(|i| i["bypass"] == on)
        });
        wait_in_tree(&mut app, &pw, "Bypass", |n| {
            find_role(n, "checkbox", "Bypass").filter(|b| (b["selected"] == true) == on)
        });
    }

    // 11: closing the window keeps the plug-in.
    app.call(
        "ui.key",
        json!({"window": pw, "key": "w", "modifiers": ["command"]}),
    );
    wait_for_no_plugin_window(&mut app);
    let m = app.call("state.get", json!({"target": "mixer", "window": w}));
    assert!(insert_of(&m, slot).is_some(), "the plug-in stays: {m}");

    // 18: saved with the window open, closed and reopened: it is back.
    double_click_slot(&mut app, &w, slot, "Test Timer");
    wait_for_plugin_window(&mut app, title, Some((300.0, 240.0)));
    app.call("command.run", json!({"id": "file.save", "window": w}));
    app.call("command.run", json!({"id": "file.close", "window": w}));
    wait_for_no_plugin_window(&mut app);
    let opened = app.call("app.open", json!({"path": song}));
    let w = opened["window"].clone();
    let row = wait_for_plugin_window(&mut app, title, Some((300.0, 240.0)));

    // Removing the slot closes its window.
    let mixer = {
        app.call("command.run", json!({"id": "window.mixer", "window": w}));
        let rows = app.call("state.get", json!({"target": "windows"}));
        rows["windows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["kind"] == "mixer" && x["doc"] == row["doc"])
            .map(|x| x["number"].clone())
            .unwrap_or_else(|| wait_for_mixer_window(&mut app))
    };
    let button = wait_in_tree(&mut app, &mixer, "slot", |n| {
        find_role(n, "button", "Test Timer")
    });
    app.call(
        "ui.click",
        json!({"window": mixer, "element": button["id"], "button": "right"}),
    );
    let remove = wait_in_tree(&mut app, &mixer, "Remove", |n| {
        find_role(n, "menuitem", "Remove")
    });
    app.call(
        "ui.click",
        json!({"window": mixer, "element": remove["id"]}),
    );
    wait_for_state(&mut app, &w, "mixer", |m| insert_of(m, slot).is_none());
    wait_for_no_plugin_window(&mut app);
    app.quit();
}

/// The CLAP `gain` kind has no editor: its window lists the parameters
/// (Swift `ParameterList`) under the header, 400 wide, with the reason
/// the editor did not open.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_plugin_window_without_an_editor_lists_parameters() {
    let home = temp_home();
    let refs = seed_catalog(home.path(), &[test_plugins::bundle()], &[]);
    let gain = plugin_ref(&refs, "vizdaw.test.gain");
    let (mut app, demo) = start_demo(home.path());
    let (w, slot, _) = open_with_insert(&mut app, home.path(), &demo, &gain, "Gain");
    double_click_slot(&mut app, &w, slot, "Test Gain");
    // The list's size: 400 wide; its 3 parameters and the header need
    // less than the least height, 240.
    let row = wait_for_plugin_window(
        &mut app,
        "Built-in Synth \u{2014} Test Gain",
        Some((400.0, 240.0)),
    );
    let pw = row["number"].clone();
    for name in ["Gain", "Latency", "Wiggle"] {
        let slider = wait_in_tree(&mut app, &pw, name, |n| find_role(n, "slider", name));
        assert_eq!(slider["enabled"], true, "{slider}");
    }
    let tree = app.call("ui.tree", json!({"window": pw}));
    assert!(
        find_role(&tree["nodes"], "checkbox", "Bypass").is_some(),
        "the header: {tree}"
    );
    // Linux (final review I1): no editor container is mapped over the
    // list (an X child would hide it and take its clicks).
    #[cfg(target_os = "linux")]
    if let Some(conn) = x_display() {
        let title = "Built-in Synth \u{2014} Test Gain";
        let window = x_wait("the plug-in window's X window", || {
            x_top_level(&conn, title)
        });
        let mapped: Vec<u32> = x_children(&conn, window)
            .into_iter()
            .filter(|&c| x_mapped(&conn, c))
            .collect();
        assert!(mapped.is_empty(), "mapped over the list: {mapped:?}");
    }
    app.quit();
}

// Slice 10a: plug-ins in the GPUI app (browser, inserts, EQ, the Plugin
// Manager and a real scan).

/// The inserts of strip `name` in `state.get mixer` `m`.
fn inserts_on(m: &Value, name: &str) -> Vec<Value> {
    strip_named(m, name)["inserts"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

/// Polls until slot `slot` of window `w`'s mixer satisfies `ok`; the
/// insert.
fn wait_for_insert(app: &mut App, w: &Value, slot: u64, ok: impl Fn(&Value) -> bool) -> Value {
    let m = wait_for_state(app, w, "mixer", |m| {
        insert_of(m, slot).is_some_and(|i| ok(&i))
    });
    insert_of(&m, slot).unwrap()
}

/// Runs `id` with `params` in `w` until the plug-in it names is running
/// (the core answers "… is not running yet …" while it loads).
fn run_when_running(app: &mut App, w: &Value, id: &str, params: Value) -> Value {
    let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
    loop {
        match app.client.call(
            "command.run",
            json!({"id": id, "params": params, "window": w}),
            Duration::from_millis(WAIT_MS),
        ) {
            Ok(r) => return r,
            Err(CallError::Reply(e)) if e.message.contains("is not running yet") => {
                assert!(Instant::now() < deadline, "{id}: {e:?}");
                std::thread::sleep(Duration::from_millis(200));
            }
            Err(e) => panic!(
                "{id} {params}: {e}\nlog:\n{}",
                log_tail(&app.launched.log, 40)
            ),
        }
    }
}

/// README "Plugins": the strip's "+" opens the plug-in browser and a pick
/// adds the insert; then over the channel the insert verbs, the EQ, the
/// core's refusal of an unknown plug-in and a new plug-in instrument
/// track. The EQ is Multi-Q where it is built (`scripts/build-multiq.sh`;
/// a bundle on macOS, one file on Linux), else the test plug-in.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_plugin_inserts_and_eq_over_the_channel() {
    use core_control::ErrorCode;
    let home = temp_home();
    let multiq =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/multiq/out/Multi-Q.clap");
    let with_multiq = multiq.exists();
    let mut clap = vec![test_plugins::bundle()];
    if with_multiq {
        clap.push(multiq.canonicalize().unwrap());
    }
    let refs = seed_catalog(home.path(), &clap, &[]);
    plugin_ref(&refs, "vizdaw.test.gain");
    let (mut app, w) = start_demo(home.path());
    let strip = "Built-in Synth";
    let strip_id = strip_named(&mixer_state(&mut app, &w), strip)["id"].clone();
    let before = inserts_on(&mixer_state(&mut app, &w), strip).len();

    // The "+" opens the browser; its "Test Gain" row adds the insert.
    app.call("command.run", json!({"id": "window.mixer", "window": w}));
    let mixer = wait_for_mixer_window(&mut app);
    let add = format!("Add an effect to {strip}");
    let plus = wait_in_tree(&mut app, &mixer, &add, |n| find_role(n, "button", &add));
    app.call("ui.click", json!({"window": mixer, "element": plus["id"]}));
    let pick = wait_in_tree(&mut app, &mixer, "the browser's Test Gain row", |n| {
        let rows = children_of(n, "Plugin Browser")?;
        find_role(&rows, "button", "Test Gain")
    });
    app.call("ui.click", json!({"window": mixer, "element": pick["id"]}));
    let m = wait_for_state(&mut app, &w, "mixer", |m| {
        inserts_on(m, strip).len() == before + 1
    });
    let gain = inserts_on(&m, strip).last().unwrap().clone();
    assert_eq!(gain["plugin"], "clap:vizdaw.test.gain", "{m}");
    assert_eq!(gain["name"], "Test Gain", "{m}");
    let gain_slot = gain["slot"].as_u64().unwrap();
    wait_for_undo(&mut app, &w, "Add Plugin");

    // Bypass, both ways.
    for on in [true, false] {
        let r = run_in(
            &mut app,
            &w,
            "mixer.set_bypass",
            json!({"slot": gain_slot, "bypass": on}),
        );
        assert_eq!(r["status"], "Bypass Insert", "{r}");
        wait_for_insert(&mut app, &w, gain_slot, |i| i["bypass"] == on);
    }

    // A second insert, moved before the first.
    let r = run_in(
        &mut app,
        &w,
        "mixer.add_insert",
        json!({"strip": strip_id, "plugin": "clap:vizdaw.test.bank"}),
    );
    assert_eq!(r["status"], "Add Insert", "{r}");
    let m = mixer_state(&mut app, &w);
    let bank = inserts_on(&m, strip).last().unwrap().clone();
    assert_eq!(bank["plugin"], "clap:vizdaw.test.bank", "{m}");
    let bank_slot = bank["slot"].as_u64().unwrap();
    let r = run_in(
        &mut app,
        &w,
        "mixer.move_insert",
        json!({"slot": bank_slot, "index": before + 1}),
    );
    assert_eq!(r["status"], "Move Insert", "{r}");
    let m = mixer_state(&mut app, &w);
    let order: Vec<Value> = inserts_on(&m, strip)
        .iter()
        .skip(before)
        .map(|i| i["slot"].clone())
        .collect();
    assert_eq!(order, vec![json!(bank_slot), json!(gain_slot)], "{m}");

    // A parameter of the running plug-in: Gain (0 … 2) to 0.5.
    wait_for_insert(&mut app, &w, gain_slot, |i| i["status"] == "live");
    let r = run_when_running(
        &mut app,
        &w,
        "mixer.set_param",
        json!({"slot": gain_slot, "param": test_plugins::PARAM_GAIN, "value": "0.5"}),
    );
    assert_eq!(r["status"], "Set Plug-in Parameter", "{r}");
    let e = app.call_err(
        "command.run",
        json!({"id": "mixer.set_param", "window": w,
            "params": {"slot": gain_slot, "param": test_plugins::PARAM_GAIN, "value": "9"}}),
    );
    assert_eq!(e.code, ErrorCode::Failed, "{e:?}");
    assert_eq!(e.message, "Gain is 0 to 2.", "{e:?}");

    // Remove the second insert.
    let r = run_in(
        &mut app,
        &w,
        "mixer.remove_insert",
        json!({"slot": bank_slot}),
    );
    assert_eq!(r["status"], "Remove Insert", "{r}");
    let m = mixer_state(&mut app, &w);
    assert!(insert_of(&m, bank_slot).is_none(), "{m}");
    assert!(insert_of(&m, gain_slot).is_some(), "{m}");

    // The strip's EQ.
    let (eq, eq_ref) = if with_multiq {
        ("multi-q", "multi-q")
    } else {
        eprintln!(
            "no Multi-Q CLAP at {} (built by scripts/build-multiq.sh): mixer.set_eq uses the test plug-in",
            multiq.display()
        );
        ("clap:vizdaw.test.gain", "clap:vizdaw.test.gain")
    };
    let r = run_in(
        &mut app,
        &w,
        "mixer.set_eq",
        json!({"strip": strip_id, "plugin": eq}),
    );
    assert_eq!(r["status"], "Set EQ", "{r}");
    let m = mixer_state(&mut app, &w);
    assert_eq!(strip_named(&m, strip)["eq"]["plugin"], eq_ref, "{m}");

    // An unknown plug-in is the core's refusal, word for word.
    let e = app.call_err(
        "command.run",
        json!({"id": "mixer.add_insert", "window": w,
            "params": {"strip": strip_id, "plugin": "clap:vizdaw.e2e.none"}}),
    );
    assert_eq!(e.code, ErrorCode::Failed, "{e:?}");
    assert_eq!(
        e.message, "No installed plug-in is clap:vizdaw.e2e.none.",
        "{e:?}"
    );

    // A new Built-in Synth track: the status names it.
    let tracks_before = track_list(&mut app, &w);
    let r = run_in(
        &mut app,
        &w,
        "track.new_plugin_instrument",
        json!({"plugin": "built-in-synth"}),
    );
    let name = r["status"].as_str().unwrap_or_else(|| panic!("{r}"));
    let tracks = track_list(&mut app, &w);
    assert_eq!(tracks.len(), tracks_before.len() + 1, "{tracks:?}");
    assert!(
        tracks.iter().any(|(_, n)| n == name) && !tracks_before.iter().any(|(_, n)| n == name),
        "{name:?} in {tracks:?}"
    );
    app.quit();
}

/// Imports `tone` at the start of the demo in `w` and puts the test gain on
/// the audio tracks' strip: the insert's slot ID, once it runs.
fn tone_through_gain(app: &mut App, w: &Value, tone: &std::path::Path) -> u64 {
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    run_in(
        app,
        w,
        "media.import",
        json!({"path": tone, "seq": doc["selected_seq"], "tick": 0}),
    );
    let strip = strip_named(&mixer_state(app, w), "Audio 1")["id"].clone();
    run_in(
        app,
        w,
        "mixer.add_insert",
        json!({"strip": strip, "plugin": "clap:vizdaw.test.gain"}),
    );
    let m = mixer_state(app, w);
    let gain = inserts_on(&m, "Audio 1").last().unwrap().clone();
    assert_eq!(gain["plugin"], "clap:vizdaw.test.gain", "{m}");
    let slot = gain["slot"].as_u64().unwrap();
    wait_for_insert(app, w, slot, |i| i["status"] == "live");
    slot
}

/// The first two bars of the song in `w` as 32-bit float samples, from a
/// bounce to `to`.
fn bounced_samples(app: &mut App, w: &Value, to: &std::path::Path) -> Vec<f32> {
    let params = json!({
        "path": to, "bits": "32f", "rate": 48_000, "range": "selection", "start": 0,
        "end": 8 * 15_360,
    });
    run_in(app, w, "file.bounce", params);
    let (rate, ch, bits, _, halves) = read_wav16(to);
    assert_eq!((rate, ch, bits), (48_000, 2, 32));
    let pairs = halves.chunks_exact(2);
    pairs
        .map(|p| f32::from_bits(u32::from(p[0] as u16) | u32::from(p[1] as u16) << 16))
        .collect()
}

/// The preset files under `dir`.
fn preset_files(dir: &std::path::Path) -> Vec<PathBuf> {
    let Ok(all) = std::fs::read_dir(dir) else {
        return vec![];
    };
    all.flatten()
        .flat_map(|e| match e.path() {
            p if p.is_dir() => preset_files(&p),
            p if p.extension().is_some_and(|x| x == "vizpreset") => vec![p],
            _ => vec![],
        })
        .collect()
}

/// A preset of the user's own saved in one song sounds the same in another,
/// sample by sample. A second running copy lists it, and is refused when it
/// saves the same name.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn a_preset_is_saved_and_used_in_another_song() {
    use core_control::ErrorCode;
    let home = temp_home();
    seed_catalog(home.path(), &[test_plugins::bundle()], &[]);
    let (mut app, first) = start_demo(home.path());
    let tone = home.path().join("tone.caf");
    audio_file(&tone, 96_000);

    let slot = tone_through_gain(&mut app, &first, &tone);
    run_when_running(
        &mut app,
        &first,
        "mixer.set_param",
        json!({"slot": slot, "param": test_plugins::PARAM_GAIN, "value": "0.5"}),
    );
    run_in(
        &mut app,
        &first,
        "mixer.save_preset",
        json!({"slot": slot, "name": "Half"}),
    );
    let saved = bounced_samples(&mut app, &first, &home.path().join("first.wav"));

    // A new song: the plug-in starts with its own sound, not the preset's.
    let second = app.call("app.new_demo", json!({}))["window"].clone();
    assert_ne!(second, first);
    let slot = tone_through_gain(&mut app, &second, &tone);
    let plain = bounced_samples(&mut app, &second, &home.path().join("plain.wav"));
    let r = run_in(
        &mut app,
        &second,
        "mixer.load_preset",
        json!({"slot": slot, "preset": "Half"}),
    );
    assert_eq!(r["undo"], "Load Preset", "{r}");
    let loaded = bounced_samples(&mut app, &second, &home.path().join("second.wav"));
    assert!(saved.iter().any(|v| v.abs() > 0.01), "it sounds");
    assert_ne!(saved, plain, "the preset is heard");
    assert_eq!(saved.len(), loaded.len());
    let differs = saved
        .iter()
        .zip(&loaded)
        .position(|(a, b)| a.to_bits() != b.to_bits());
    assert_eq!(differs, None, "the first sample that differs");

    // A second copy: a channel of its own, the same user's folders.
    let files = preset_files(&support_in(home.path()));
    assert_eq!(files.len(), 1, "{files:?}");
    let bytes = std::fs::read(&files[0]).unwrap();
    let own = temp_home();
    let folders = second_copy_env(home.path());
    let folders: Vec<(&str, &str)> = folders.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let mut other = App::start_with(own.path(), false, &folders);
    let w = other.call("app.new_demo", json!({}))["window"].clone();
    let slot = tone_through_gain(&mut other, &w, &tone);
    double_click_slot(&mut other, &w, slot, "Test Gain");
    let title = "Audio 1 \u{2014} Test Gain";
    let window = wait_for_plugin_window(&mut other, title, None)["number"].clone();
    let menu = wait_in_tree(&mut other, &window, "Preset", |n| {
        find_role(n, "button", "Preset")
    });
    other.call("ui.click", json!({"window": window, "element": menu["id"]}));
    wait_in_tree(&mut other, &window, "the preset in the menu", |n| {
        find_role(n, "menuitem", "Half")
    });
    let e = other.call_err(
        "command.run",
        json!({"id": "mixer.save_preset", "params": {"slot": slot, "name": "Half"}, "window": w}),
    );
    assert_eq!(e.code, ErrorCode::Failed, "{e:?}");
    assert_eq!(
        e.message, "You already have a Test Gain preset named \"Half\".",
        "{e:?}"
    );
    assert_eq!(std::fs::read(&files[0]).unwrap(), bytes);
    assert_eq!(preset_files(&support_in(home.path())), files);
    other.quit();
    app.quit();
}

/// Clicks the open menu's item `title` in `window`.
fn click_item(app: &mut App, window: &Value, title: &str) {
    let item = wait_in_tree(app, window, title, |n| find_role(n, "menuitem", title));
    app.call("ui.click", json!({"window": window, "element": item["id"]}));
}

/// The instrument menu and the effect browser keep the formats apart: the
/// test bundles as CLAP and VST3 (both have a "Test Gain"), each in its
/// format's folder; the picked instrument is checked there.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_plugins_are_picked_from_their_formats_folders() {
    let home = temp_home();
    seed_catalog(
        home.path(),
        &[test_plugins::bundle()],
        &[test_plugins::vst3_bundle()],
    );
    let (mut app, w) = start_demo(home.path());
    app.call("command.run", json!({"id": "window.mixer", "window": w}));
    let mixer = wait_for_mixer_window(&mut app);
    let slot = "Built-in Synth, instrument";
    let synth = wait_in_tree(&mut app, &mixer, slot, |n| find_role(n, "button", slot));
    app.call("ui.click", json!({"window": mixer, "element": synth["id"]}));
    let open = wait_in_tree(&mut app, &mixer, "the instrument menu", |n| {
        find_role(n, "menuitem", "Open Editor").map(|_| n.clone())
    });
    for folder in ["CLAP Plug-ins", "VST3 Plug-ins"] {
        assert!(find_role(&open, "menuitem", folder).is_some(), "{open}");
    }
    assert!(find_role(&open, "menuitem", "AU Plug-ins").is_none());
    for item in ["VST3 Plug-ins", "VizDAW"] {
        click_item(&mut app, &mixer, item);
    }
    wait_in_tree(&mut app, &mixer, "Test Synth", |n| {
        find_role(n, "menuitem", "Test Synth")
    });
    for item in ["CLAP Plug-ins", "VizDAW", "Test Synth 4-Out"] {
        click_item(&mut app, &mixer, item);
    }
    let slot = "Test Synth 4-Out, instrument";
    let loaded = wait_in_tree(&mut app, &mixer, slot, |n| find_role(n, "button", slot));
    assert_eq!(loaded["value"], "Test Synth 4-Out (CLAP)", "{loaded}");
    app.call(
        "ui.click",
        json!({"window": mixer, "element": loaded["id"]}),
    );
    for item in ["CLAP Plug-ins", "VizDAW"] {
        click_item(&mut app, &mixer, item);
    }
    wait_in_tree(&mut app, &mixer, "the loaded plug-in checked", |n| {
        find_role(n, "menuitem", "Test Synth 4-Out").filter(|i| i["selected"] == true)
    });
    app.call("ui.key", json!({"window": mixer, "key": "escape"}));

    // The effect browser: "Test Gain" once in each format's folder; a
    // closed folder is closed the next time too.
    let gains = |n: &Value| -> Option<Vec<String>> {
        let rows = children_of(n, "Plugin Browser")?;
        let gains = rows.as_array()?.iter();
        let gains = gains.filter(|r| r["label"] == "Test Gain");
        Some(
            gains
                .filter_map(|r| Some(r["value"].as_str()?.into()))
                .collect(),
        )
    };
    let add = |app: &mut App, label: &str| {
        let plus = wait_in_tree(app, &mixer, label, |n| find_role(n, "button", label));
        app.call("ui.click", json!({"window": mixer, "element": plus["id"]}));
    };
    let label = "Add an effect to Master";
    add(&mut app, label);
    let shown = wait_in_tree(&mut app, &mixer, "the browser", gains);
    assert_eq!(shown, ["CLAP", "VST3"]);
    let clap = wait_in_tree(&mut app, &mixer, "the CLAP folder", |n| {
        find_role(n, "disclosure", "CLAP Plug-ins")
    });
    app.call("ui.click", json!({"window": mixer, "element": clap["id"]}));
    let only_vst3 = |n: &Value| gains(n).filter(|g| *g == ["VST3"]);
    wait_in_tree(&mut app, &mixer, "the closed folder", only_vst3);
    app.call("ui.key", json!({"window": mixer, "key": "escape"}));
    wait_in_tree(&mut app, &mixer, "no browser", |n| {
        find_group(n, "Plugin Browser").is_none().then_some(())
    });
    add(&mut app, label);
    wait_in_tree(&mut app, &mixer, "the closed folder again", only_vst3);
    app.quit();
}

/// The preferences under `home` (a new one's), as the app reads them.
fn write_prefs(home: &std::path::Path, prefs: &Value) {
    let dir = home.join(if cfg!(target_os = "macos") {
        "Library/Preferences/VizDAW"
    } else {
        ".config/vizdaw"
    });
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("preferences.json"), prefs.to_string()).unwrap();
}

/// Settings › Plug-ins with every format off (the preference, as a relaunch
/// finds it): a song that uses a CLAP loads it and it runs; nothing of a
/// format is offered or scanned, and the Plugin Manager says why.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_a_format_switched_off_is_not_offered_or_scanned_but_still_loads() {
    let home = temp_home();
    // A known bundle and, beside it, a new one, in the home's CLAP folder.
    let clap = if cfg!(target_os = "macos") {
        home.path().join("Library/Audio/Plug-Ins/CLAP")
    } else {
        home.path().join(".clap")
    };
    std::fs::create_dir_all(&clap).unwrap();
    let known = clap.join("Known.clap");
    test_plugins::copy_bundle(&known);
    let refs = seed_catalog(home.path(), &[known], &[]);
    test_plugins::copy_bundle(&clap.join("New.clap"));
    write_prefs(
        home.path(),
        &json!({"pluginFormatsOff": ["au", "clap", "vst3"]}),
    );
    let (mut app, w) = start_demo(home.path());
    let gain = plugin_ref(&refs, "vizdaw.test.gain");
    let (w, slot, _) = open_with_insert(&mut app, home.path(), &w, &gain, "Gain");
    wait_for_insert(&mut app, &w, slot, |i| i["status"] == "live");

    // Not offered: the browser, and by name over the channel.
    app.call("command.run", json!({"id": "window.mixer", "window": w}));
    let mixer = wait_for_mixer_window(&mut app);
    let label = "Add an effect to Master";
    let plus = wait_in_tree(&mut app, &mixer, label, |n| find_role(n, "button", label));
    app.call("ui.click", json!({"window": mixer, "element": plus["id"]}));
    // plugin-suite: built-ins are never format-switched, so the browser
    // lists the Built-in folder alone instead of "No plugins found".
    let rows = wait_in_tree(&mut app, &mixer, "the Built-in folder", |n| {
        find_role(n, "disclosure", "Built-in")?;
        let rows = children_of(n, "Plugin Browser")?;
        find_role(&rows, "button", "Channel EQ")?;
        Some(rows)
    });
    let offered: Vec<&Value> = rows
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["role"] == "button" && n["value"] != "Built-in")
        .collect();
    assert!(
        offered.is_empty(),
        "only built-ins are offered: {offered:?}"
    );
    app.call("ui.key", json!({"window": mixer, "key": "escape"}));
    let strip = strip_named(&mixer_state(&mut app, &w), "Built-in Synth")["id"].clone();
    let e = app.call_err(
        "command.run",
        json!({"id": "mixer.add_insert", "window": w,
            "params": {"strip": strip, "plugin": "clap:vizdaw.test.gain"}}),
    );
    assert_eq!(
        e.message,
        "Test Gain cannot be used: its format is switched off in Settings \u{203a} Plug-ins."
    );

    // Not scanned: "Rescan All" skips the new bundle, and the Plugin
    // Manager says why.
    app.command("window.plugin_manager", json!({}));
    let pm = wait_for_manager_window(&mut app);
    let gains = |n: &Value| -> usize {
        let rows = n.as_array().into_iter().flatten();
        rows.filter(|r| r["role"] == "row" && r["label"] == "Test Gain")
            .count()
    };
    let nodes = wait_in_tree(&mut app, &pm, "Test Gain's status", |n| {
        (manager_status(n, "Test Gain")? == "Off in Settings").then(|| n.clone())
    });
    assert_eq!(gains(&nodes), 1);
    assert!(
        nodes
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|n| n["label"].as_str())
            .any(|l| l.contains("plug-ins are switched off in Settings")),
        "{nodes}"
    );
    let rescan = find_role(&nodes, "button", "Rescan All").unwrap();
    app.call("ui.click", json!({"window": pm, "element": rescan["id"]}));
    let nodes = wait_in_tree(&mut app, &pm, "the end of the scan", |n| {
        find_role(n, "button", "Rescan All").filter(|b| b["enabled"] == true)?;
        Some(n.clone())
    });
    assert_eq!(gains(&nodes), 1, "the new bundle was not scanned: {nodes}");
    assert_eq!(
        manager_status(&nodes, "Test Gain").as_deref(),
        Some("Off in Settings")
    );
    wait_for_insert(&mut app, &w, slot, |i| i["status"] == "live");
    app.quit();
}

/// The status text of the Plugin Manager row named `name`, if listed.
fn manager_status(nodes: &Value, name: &str) -> Option<String> {
    let row = find_role(nodes, "row", name)?;
    let path = path_of(&row)?;
    let container = path.rsplit_once('.')?.0;
    nodes.as_array()?.iter().find_map(|n| {
        (n["role"] == "text" && under(n, container))
            .then(|| n["label"].as_str().unwrap_or("").to_string())
    })
}

/// The Plugin Manager window's number, once listed.
fn wait_for_manager_window(app: &mut App) -> Value {
    let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
    loop {
        let rows = app.call("state.get", json!({"target": "windows"}));
        if let Some(r) = rows["windows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["kind"] == "plugin_manager")
        {
            assert_eq!(r["doc"], Value::Null, "{r}");
            return r["number"].clone();
        }
        assert!(Instant::now() < deadline, "no Plugin Manager: {rows}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// A real scan: the test bundle in the throwaway home's CLAP folder, the
/// app launched without a scan, "Rescan All" in the Plugin Manager lists
/// it as OK (through `vizdaw-scan` next to the app). Its "On" toggle
/// turns a plug-in in use into the "Disabled in Plugin Manager"
/// placeholder at once, and back on it loads again.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_plugin_manager_lists_toggles_and_rescans() {
    let home = temp_home();
    let clap = if cfg!(target_os = "macos") {
        home.path().join("Library/Audio/Plug-Ins/CLAP")
    } else {
        home.path().join(".clap")
    };
    std::fs::create_dir_all(&clap).unwrap();
    let bundle = test_plugins::bundle();
    test_plugins::copy_bundle(&clap.join(bundle.file_name().unwrap()));
    let (mut app, w) = start_demo(home.path());
    // Launched with --no-scan: the catalog has no test plug-in yet.
    let strip = strip_named(&mixer_state(&mut app, &w), "Built-in Synth")["id"].clone();
    let e = app.call_err(
        "command.run",
        json!({"id": "mixer.add_insert", "window": w,
            "params": {"strip": strip, "plugin": "clap:vizdaw.test.gain"}}),
    );
    assert_eq!(
        e.message, "No installed plug-in is clap:vizdaw.test.gain.",
        "{e:?}"
    );

    let r = app.command("window.plugin_manager", json!({}));
    assert_eq!(r["doc"], Value::Null, "{r}");
    let pm = wait_for_manager_window(&mut app);
    let rescan = wait_in_tree(&mut app, &pm, "Rescan All", |n| {
        find_role(n, "button", "Rescan All").filter(|b| b["enabled"] == true)
    });
    app.call("ui.click", json!({"window": pm, "element": rescan["id"]}));
    // The scan covers the machine's own plug-ins too: allow it longer.
    let deadline = Instant::now() + Duration::from_secs(300);
    loop {
        let tree = app.call("ui.tree", json!({"window": pm}));
        if manager_status(&tree["nodes"], "Test Gain").as_deref() == Some("OK") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "Test Gain is not OK in the Plugin Manager: {:?}\nlog:\n{}",
            manager_status(&tree["nodes"], "Test Gain"),
            log_tail(&app.launched.log, 40)
        );
        std::thread::sleep(Duration::from_millis(250));
    }

    // The scan may still be on the machine's other plug-ins, and an element's
    // ID holds its place in the window: wait until the scan is over.
    wait_in_tree(&mut app, &pm, "the end of the scan", |n| {
        find_role(n, "button", "Rescan All").filter(|b| b["enabled"] == true)
    });

    // The machine's own plug-ins may push the row out of view: search.
    let search = wait_in_tree(&mut app, &pm, "the Search field", |n| {
        find_role(n, "textfield", "Search")
    });
    app.call(
        "ui.key",
        json!({"window": pm, "element": search["id"], "text": "Test Gain"}),
    );
    wait_in_tree(&mut app, &pm, "the search", |n| {
        find_role(n, "textfield", "Search").filter(|f| f["value"] == "Test Gain")
    });

    // In use on a strip.
    run_in(
        &mut app,
        &w,
        "mixer.add_insert",
        json!({"strip": strip, "plugin": "clap:vizdaw.test.gain"}),
    );
    let m = mixer_state(&mut app, &w);
    let slot = inserts_on(&m, "Built-in Synth").last().unwrap()["slot"]
        .as_u64()
        .unwrap();
    wait_for_insert(&mut app, &w, slot, |i| i["status"] == "live");

    // Off: the slot is the placeholder at the next read.
    for on in [false, true] {
        let toggle = wait_in_tree(&mut app, &pm, "Test Gain's On", |n| {
            find_role(n, "checkbox", "Test Gain")
        });
        assert_eq!(toggle["value"], if on { "off" } else { "on" }, "{toggle}");
        app.call("ui.click", json!({"window": pm, "element": toggle["id"]}));
        if on {
            wait_for_insert(&mut app, &w, slot, |i| i["status"] == "live");
        } else {
            let i = mixer_state(&mut app, &w);
            let i = insert_of(&i, slot).unwrap();
            assert_eq!(i["status"], "placeholder", "{i}");
            assert_eq!(i["reason"], "Disabled in Plugin Manager", "{i}");
        }
        wait_in_tree(&mut app, &pm, "Test Gain's status", |n| {
            let s = manager_status(n, "Test Gain")?;
            (s == if on { "OK" } else { "Disabled" }).then_some(())
        });
    }
    app.quit();
}

/// The Built-in Synth slot's double-click opens the "Built-in Synth"
/// window (kind `other`, 300×200): its "Sound" radio group picks a sound
/// as one undo step, and a second double-click brings the same window
/// forward.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_builtin_synth_window_picks_a_sound() {
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());
    app.call("command.run", json!({"id": "window.mixer", "window": w}));
    let mixer = wait_for_mixer_window(&mut app);
    let synths = |app: &mut App| -> Vec<Value> {
        let rows = app.call("state.get", json!({"target": "windows"}));
        rows["windows"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|x| x["kind"] == "other")
            .cloned()
            .collect()
    };
    let label = "Built-in Synth, instrument";
    for _ in 0..2 {
        let slot = wait_in_tree(&mut app, &mixer, label, |n| find_role(n, "button", label));
        app.call(
            "ui.click",
            json!({"window": mixer, "element": slot["id"], "count": 2}),
        );
    }
    let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
    let row = loop {
        let rows = synths(&mut app);
        if let Some(r) = rows.first() {
            break r.clone();
        }
        assert!(Instant::now() < deadline, "no Built-in Synth window");
        std::thread::sleep(Duration::from_millis(100));
    };
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(synths(&mut app).len(), 1, "one window per destination");
    assert_eq!(row["title"], "Built-in Synth", "{row}");
    assert_eq!(
        (
            row["content"]["width"].clone(),
            row["content"]["height"].clone()
        ),
        (json!(300.0), json!(200.0)),
        "{row}"
    );
    let sw = row["number"].clone();
    let tree = app.call("ui.tree", json!({"window": sw}));
    assert!(
        find_role(&tree["nodes"], "radiogroup", "Sound").is_some(),
        "{tree}"
    );
    let bass = find_role(&tree["nodes"], "radio", "Bass").expect("Bass");
    assert_ne!(bass["selected"], true, "{bass}");
    app.call("ui.click", json!({"window": sw, "element": bass["id"]}));
    wait_for_undo(&mut app, &w, "Set Built-in Synth Sound");
    wait_in_tree(&mut app, &sw, "Bass selected", |n| {
        find_role(n, "radio", "Bass").filter(|b| b["selected"] == true)
    });
    app.quit();
}

// Linux only: the editors embed under the plug-in window on X11 (CI runs
// these under Xvfb with VIZDAW_REQUIRE_DISPLAY=1; without DISPLAY each
// says so and passes, unless that is set).

/// The test's own X connection, or `None` (skipped) without a display.
#[cfg(target_os = "linux")]
fn x_display() -> Option<x11rb::rust_connection::RustConnection> {
    if std::env::var_os("DISPLAY").is_none() {
        let required = std::env::var("VIZDAW_REQUIRE_DISPLAY").is_ok_and(|v| v == "1");
        assert!(!required, "VIZDAW_REQUIRE_DISPLAY=1 but DISPLAY is not set");
        eprintln!("skipped: no DISPLAY (run under an X server, e.g. xvfb-run)");
        return None;
    }
    let (conn, _) = x11rb::rust_connection::RustConnection::connect(None)
        .expect("DISPLAY is set but X is unreachable");
    Some(conn)
}

#[cfg(target_os = "linux")]
fn x_children(conn: &impl x11rb::connection::Connection, w: u32) -> Vec<u32> {
    use x11rb::protocol::xproto::ConnectionExt as _;
    conn.query_tree(w)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|t| t.children)
        .unwrap_or_default()
}

/// Whether X window `w` still exists.
#[cfg(target_os = "linux")]
fn x_exists(conn: &impl x11rb::connection::Connection, w: u32) -> bool {
    use x11rb::protocol::xproto::ConnectionExt as _;
    conn.get_window_attributes(w)
        .ok()
        .is_some_and(|c| c.reply().is_ok())
}

/// Whether X window `w` is mapped.
#[cfg(target_os = "linux")]
fn x_mapped(conn: &impl x11rb::connection::Connection, w: u32) -> bool {
    use x11rb::protocol::xproto::{ConnectionExt as _, MapState};
    conn.get_window_attributes(w)
        .ok()
        .and_then(|c| c.reply().ok())
        .is_some_and(|a| a.map_state != MapState::UNMAPPED)
}

/// Window `w`'s `_NET_WM_NAME`, else its `WM_NAME`.
#[cfg(target_os = "linux")]
fn x_name(conn: &impl x11rb::connection::Connection, w: u32) -> Option<String> {
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _};
    let net = conn
        .intern_atom(false, b"_NET_WM_NAME")
        .ok()?
        .reply()
        .ok()?
        .atom;
    for atom in [net, AtomEnum::WM_NAME.into()] {
        let value = conn
            .get_property(false, w, atom, AtomEnum::ANY, 0, 1024)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| r.value)
            .unwrap_or_default();
        if !value.is_empty() {
            return Some(String::from_utf8_lossy(&value).into_owned());
        }
    }
    None
}

/// The top-level X window titled `title`.
#[cfg(target_os = "linux")]
fn x_top_level(conn: &impl x11rb::connection::Connection, title: &str) -> Option<u32> {
    let root = conn.setup().roots[0].root;
    x_children(conn, root)
        .into_iter()
        .find(|&w| x_name(conn, w).as_deref() == Some(title))
}

/// Window `w`'s `WM_TRANSIENT_FOR`.
#[cfg(target_os = "linux")]
fn x_transient_for(conn: &impl x11rb::connection::Connection, w: u32) -> Option<u32> {
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _};
    let r = conn
        .get_property(false, w, AtomEnum::WM_TRANSIENT_FOR, AtomEnum::WINDOW, 0, 1)
        .ok()?
        .reply()
        .ok()?;
    r.value32()?.next()
}

/// Polls `f` until it answers something, for up to [`WAIT_MS`].
#[cfg(target_os = "linux")]
fn x_wait<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < deadline, "{what} within {WAIT_MS} ms");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Opens plug-in `id` (from the CLAP bundles `clap` or the VST3 bundles
/// `vst3`, the app launched with `env`) as the Built-in Synth strip's
/// insert and its window, then checks the X tree: the GPUI window holds
/// our container, which holds the plug-in's own child window; the GPUI
/// window is `WM_TRANSIENT_FOR` the document window; the content is
/// `size` (points, the editor under the 37-pt header) once the editor
/// has settled, when given; ⌘W (Ctrl-W) closes it and leaves no window of
/// it, ours or the plug-in's.
#[cfg(target_os = "linux")]
fn x11_editor_embeds(
    clap: &[PathBuf],
    vst3: &[PathBuf],
    id: &str,
    env: &[(&str, &str)],
    size: Option<(f64, f64)>,
) {
    let Some(conn) = x_display() else {
        return;
    };
    let home = temp_home();
    let refs = seed_catalog(home.path(), clap, vst3);
    let plugin = plugin_ref(&refs, id);
    let mut app = App::start_with(home.path(), false, env);
    let demo = app.call("app.new_demo", json!({}))["window"].clone();
    let (w, slot, _) = open_with_insert(&mut app, home.path(), &demo, &plugin, "Embed");
    double_click_slot(&mut app, &w, slot, &plugin.name);
    let title = format!("Built-in Synth \u{2014} {}", plugin.name);
    let row = wait_for_plugin_window(&mut app, &title, None);
    let pw = row["number"].clone();

    let window = x_wait("the plug-in window's X window", || {
        x_top_level(&conn, &title)
    });
    let (container, child) = x_wait("a plug-in child window inside our container", || {
        x_children(&conn, window)
            .into_iter()
            .find_map(|c| x_children(&conn, c).first().map(|&p| (c, p)))
    });
    let windows = app.call("state.get", json!({"target": "windows"}));
    let doc_title = windows["windows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["number"] == w)
        .and_then(|x| x["title"].as_str())
        .unwrap()
        .to_string();
    let document = x_top_level(&conn, &doc_title)
        .unwrap_or_else(|| panic!("no X window titled {doc_title:?}"));
    assert_eq!(
        x_transient_for(&conn, window),
        Some(document),
        "WM_TRANSIENT_FOR is the document window"
    );
    if let Some(size) = size {
        wait_for_plugin_window(&mut app, &title, Some(size));
    }

    app.call(
        "ui.key",
        json!({"window": pw, "key": "w", "modifiers": ["command"]}),
    );
    wait_for_no_plugin_window(&mut app);
    x_wait(
        "the plug-in window, its container and the plug-in's window gone",
        || {
            (!x_exists(&conn, window) && !x_exists(&conn, container) && !x_exists(&conn, child))
                .then_some(())
        },
    );
    assert!(x_top_level(&conn, &title).is_none());
    app.quit();
}

/// The CLAP `gui` kind: a real X11 editor that asks to grow by
/// [`test_plugins::GUI_GROW`] points after its first timer tick; the
/// window follows.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_x11_editor_embeds_under_the_plugin_window() {
    let (w, h) = test_plugins::BASE_SIZE;
    let (gw, gh) = test_plugins::GUI_GROW;
    x11_editor_embeds(
        &[test_plugins::bundle()],
        &[],
        "vizdaw.test.gui",
        &[],
        Some((f64::from(w + gw), f64::from(h + gh) + 37.0)),
    );
}

/// Clicks the number box `label` until it is editing (its node is
/// `focused`), at most three times; callers then type with no element.
fn focus_number_box(app: &mut App, window: &Value, label: &str) {
    for _ in 0..3 {
        let el = wait_for_node(app, window, label)["id"].clone();
        app.call("ui.click", json!({"window": window, "element": el}));
        let deadline = Instant::now() + Duration::from_millis(1500);
        while Instant::now() < deadline {
            let tree = app.call("ui.tree", json!({"window": window}));
            if find_node(&tree["nodes"], label).is_some_and(|n| n["focused"] == true) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    panic!("{label} never started editing");
}

/// Ported from `themes_and_the_strip_over_the_channel` (README steps
/// 207-216): hostile `ui.theme` and `state.get` calls that change nothing
/// and open no dialog, a theme chosen live, the mixer state's kind
/// colours and EQ slot, the typed level and pan on the real number boxes
/// (Return commits, a refusal and Esc change nothing, a 300-digit entry is
/// refused, not cut), the mixer window's strips, and the values saved
/// with the project while the theme stays a preference.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_themes_and_the_strip_over_the_channel() {
    use core_control::ErrorCode;
    let home = temp_home();
    let (mut app, window) = start_demo(home.path());
    // 1. The default theme; the windows as they are.
    let w0 = app.call("state.get", json!({"target": "windows"}));
    assert_eq!(w0["theme"], "classic-light", "{w0}");
    let n0 = window_numbers(&mut app);

    // 2. Hostile calls change nothing and open no dialog.
    for params in [
        json!({}),
        json!({"theme": "svp-light"}),
        json!({"theme": "console", "extra": 1}),
    ] {
        let e = app.call_err(
            "command.run",
            json!({"id": "ui.theme", "params": params, "window": window}),
        );
        assert_eq!(e.code, ErrorCode::InvalidParams, "{params}: {e}");
    }
    let e = app.call_err("state.get", json!({"target": "mixers", "window": window}));
    assert_eq!(e.code, ErrorCode::InvalidParams, "{e}");
    let w1 = app.call("state.get", json!({"target": "windows"}));
    assert_eq!(w1["theme"], "classic-light", "{w1}");
    assert_eq!(window_numbers(&mut app), n0, "no window opened or closed");
    assert_eq!(w1["alerts"].as_array().unwrap().len(), 0, "{w1}");
    let doc = app.call("state.get", json!({"target": "document", "window": window}));
    assert!(doc["alert"].is_null(), "no dialog: {doc}");

    // 3. Console, live; no window opens or closes.
    let r = run_in(&mut app, &window, "ui.theme", json!({"theme": "console"}));
    assert_eq!(r["status"], "theme console", "{r}");
    let w2 = app.call("state.get", json!({"target": "windows"}));
    assert_eq!(w2["theme"], "console", "{w2}");
    assert_eq!(window_numbers(&mut app), n0, "no window opened or closed");

    // 3b. Nothing is selected: the left pane says so and shows no strip.
    wait_for_node(
        &mut app,
        &window,
        "Select a track to see its channel strip.",
    );
    let tree = app.call("ui.tree", json!({"window": window}));
    assert!(
        labelled_like(&tree["nodes"], "Level of ").is_none(),
        "no strip in the left pane: {tree}"
    );
    app.call(
        "command.run",
        json!({"id": "ui.view_mix", "window": window}),
    );
    wait_for_state(&mut app, &window, "layout", |l| l["main"] == "mix");

    // 4. The mixer state: kind colours, no strip colours, no EQ.
    let m = mixer_state(&mut app, &window);
    for s in m["strips"].as_array().unwrap() {
        assert!(
            s["kind_colour"].as_str().is_some_and(|k| !k.is_empty()),
            "{s}"
        );
        assert_eq!(
            s.get("colour"),
            Some(&Value::Null),
            "no strip colour yet: {s}"
        );
        assert!(s["eq"].is_null(), "no EQ yet: {s}");
    }
    let synth = m["strips"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["kind_colour"] == "instrument")
        .and_then(|s| s["name"].as_str())
        .unwrap_or_else(|| panic!("no instrument strip in {m}"))
        .to_string();
    assert_eq!(strip_named(&m, "Master")["kind_colour"], "master", "{m}");
    let eq = wait_for_node(&mut app, &window, &format!("EQ of {synth}"));
    assert_eq!(eq["value"], "empty", "{eq}");

    // 5. The level box: a click, then the typed level.
    let level_label = format!("Level of {synth}");
    focus_number_box(&mut app, &window, &level_label);
    app.call("ui.key", json!({"window": window, "text": "-4.2\n"}));
    wait_for_state(&mut app, &window, "mixer", |m| {
        (strip_named(m, &synth)["gain_db"].as_f64().unwrap() + 4.2).abs() < 1e-6
    });
    wait_for_undo(&mut app, &window, "Set Fader");
    let version = |app: &mut App| {
        app.call("state.get", json!({"target": "document", "window": window}))["version"].clone()
    };
    let v0 = version(&mut app);

    // 5b. Esc while typing changes nothing.
    focus_number_box(&mut app, &window, &level_label);
    app.call("ui.key", json!({"window": window, "text": "-9"}));
    let editing = wait_for_node(&mut app, &window, &level_label);
    assert_eq!(editing["focused"], true, "the box is editing -9: {editing}");
    app.call("ui.key", json!({"window": window, "key": "escape"}));
    let after = wait_for_node(&mut app, &window, &level_label);
    assert!(after["focused"].is_null(), "Esc ended the edit: {after}");
    // Had Esc not ended the edit, this Return would commit -9.
    app.call("ui.key", json!({"window": window, "key": "return"}));
    let m = mixer_state(&mut app, &window);
    assert!(
        (strip_named(&m, &synth)["gain_db"].as_f64().unwrap() + 4.2).abs() < 1e-6,
        "Esc cancelled the typed -9: {m}"
    );
    assert_eq!(version(&mut app), v0, "Esc added no undo step");

    // 5c. A 300-digit entry is refused, not cut (`ui.key` holds at most
    // 256 characters: two calls into the one field).
    focus_number_box(&mut app, &window, &level_label);
    let half = "9".repeat(150);
    app.call("ui.key", json!({"window": window, "text": half}));
    app.call(
        "ui.key",
        json!({"window": window, "text": format!("{half}\n")}),
    );
    wait_for_state(&mut app, &window, "editor", |e| {
        e["status"] == "Type a level in dB, like \u{2212}4.2 or \u{2212}inf."
    });
    let m = mixer_state(&mut app, &window);
    assert!(
        (strip_named(&m, &synth)["gain_db"].as_f64().unwrap() + 4.2).abs() < 1e-6,
        "the refusal changed nothing: {m}"
    );
    assert_eq!(version(&mut app), v0, "no undo step was added");

    // 6. The pan box: a refused pan, then L 24.
    let pan_label = format!("Pan of {synth}");
    focus_number_box(&mut app, &window, &pan_label);
    app.call("ui.key", json!({"window": window, "text": "LR\n"}));
    wait_for_state(&mut app, &window, "editor", |e| {
        e["status"] == "Type a pan like L 24, C or R 10."
    });
    let m = mixer_state(&mut app, &window);
    assert_eq!(strip_named(&m, &synth)["pan"].as_f64(), Some(0.0), "{m}");
    focus_number_box(&mut app, &window, &pan_label);
    app.call("ui.key", json!({"window": window, "text": "L 24\n"}));
    wait_for_state(&mut app, &window, "mixer", |m| {
        (strip_named(m, &synth)["pan"].as_f64().unwrap() + 0.24).abs() < 1e-6
    });
    let m = mixer_state(&mut app, &window);
    assert!(
        (strip_named(&m, &synth)["gain_db"].as_f64().unwrap() + 4.2).abs() < 1e-6,
        "{m}"
    );

    // 7. The mixer window shows the same strips.
    run_in(&mut app, &window, "window.mixer", json!({}));
    let mixer = wait_for_mixer_window(&mut app);
    wait_for_node(&mut app, &mixer, &format!("Fader of {synth}"));

    // 8. The values are saved; the theme is a preference.
    let path = home.path().join("strip.vizdaw");
    run_in(&mut app, &window, "file.save_as", json!({"path": path}));
    app.call("command.run", json!({"id": "file.close", "window": window}));
    let w3 = app.call("app.open", json!({"path": path}))["window"].clone();
    app.wait(&w3, json!({"condition": "documents_at_least", "count": 1}));
    let m = mixer_state(&mut app, &w3);
    let s = strip_named(&m, &synth);
    assert!((s["gain_db"].as_f64().unwrap() + 4.2).abs() < 1e-6, "{m}");
    assert!((s["pan"].as_f64().unwrap() + 0.24).abs() < 1e-6, "{m}");
    let w4 = app.call("state.get", json!({"target": "windows"}));
    assert_eq!(w4["theme"], "console", "{w4}");
    app.quit();
}

/// The core's `surfaces.json` under the launch home (`vizctl` sets
/// `HOME`; `core-ffi/src/recovery.rs:53-63`).
fn surfaces_file(home: &std::path::Path) -> PathBuf {
    let support = if cfg!(target_os = "macos") {
        home.join("Library/Application Support/VizDAW")
    } else {
        home.join(".local/share/vizdaw")
    };
    support.join("surfaces.json")
}

/// Review Focus 3: a damaged `surfaces.json` is kept aside at launch as
/// `surfaces.json.bad`, the app starts with no surfaces and says why, and
/// the next add saves a fresh file, which the next launch reads.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_a_damaged_surfaces_file_is_kept_aside() {
    let home = temp_home();
    let file = surfaces_file(home.path());
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "{").unwrap();
    let mut app = App::start(home.path(), false);
    let st = app.call("state.get", json!({"target": "surfaces"}));
    assert_eq!(st["surfaces"], json!([]), "{st}");
    let problems = st["problems"].as_array().unwrap();
    assert_eq!(problems.len(), 1, "{st}");
    assert!(
        problems[0].as_str().is_some_and(|p| p.starts_with(
            "surfaces.json could not be read and was kept aside as surfaces.json.bad"
        )),
        "{st}"
    );
    assert!(
        file.with_extension("json.bad").is_file(),
        "the damaged file is kept"
    );
    assert!(!file.exists(), "and moved aside");
    let r = app.command(
        "surface.add",
        json!({"type": "mcu", "input": "E2E In", "output": "E2E Out"}),
    );
    assert_eq!(r["status"], "surface 0", "{r}");
    assert_eq!(
        (&r["doc"], &r["window"]),
        (&Value::Null, &Value::Null),
        "{r}"
    );
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap())
        .expect("a fresh surfaces.json");
    assert!(saved.is_object(), "{saved}");
    app.quit();
    // The next launch reads the saved MCU, with nothing to say.
    let mut app = App::start(home.path(), false);
    let st = app.call("state.get", json!({"target": "surfaces"}));
    assert_eq!(st["surfaces"][0]["type"], "mcu", "{st}");
    assert_eq!(st["problems"], json!([]), "{st}");
    app.quit();
}

/// `surface.learn` and `surface.unlearn` over the channel, in the demo:
/// the arguments are checked, the core refuses what it cannot learn, and
/// a learn waits for its control (`state.get surfaces` `learning`).
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_midi_learn_over_the_channel() {
    use core_control::ErrorCode;
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());
    let learn = |app: &mut App, params: Value| {
        app.client.call(
            "command.run",
            json!({"id": "surface.learn", "params": params, "window": w}),
            Duration::from_millis(WAIT_MS),
        )
    };
    let code = |r: Result<Value, CallError>| match r {
        Err(CallError::Reply(e)) => e.code,
        other => panic!("expected a refusal, got {other:?}"),
    };
    assert_eq!(code(learn(&mut app, json!({}))), ErrorCode::InvalidParams);
    assert_eq!(
        code(learn(&mut app, json!({"command": "file.open"}))),
        ErrorCode::Failed,
        "the core refuses a command that asks for a dialog"
    );
    let r = learn(&mut app, json!({"command": "edit.undo"})).unwrap();
    assert_eq!(r["command"], "surface.learn", "{r}");
    let st = app.call("state.get", json!({"target": "surfaces", "window": w}));
    assert_eq!(st["learning"], "edit.undo", "{st}");
    let m = mixer_state(&mut app, &w);
    let synth = m["strips"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["kind_colour"] == "instrument")
        .and_then(|s| s["id"].as_u64())
        .unwrap_or_else(|| panic!("no instrument strip in {m}"));
    learn(&mut app, json!({"target": format!("fader:{synth}")})).unwrap();
    let st = app.call("state.get", json!({"target": "surfaces", "window": w}));
    assert!(
        st["learning"].is_string() && st["learning"] != "edit.undo",
        "{st}"
    );
    let e = app.call_err(
        "command.run",
        json!({"id": "surface.unlearn", "params": {"command": "edit.undo"}, "window": w}),
    );
    assert_eq!(e.code, ErrorCode::Failed, "nothing was learned: {e}");
    app.quit();
}

/// Plan 5f-1 Task 11 (spec §12.3), ported from Swift `e2e.rs:1653-1795`:
/// an MCU-compatible unit added and fed through the channel
/// (`surface.inject`, no CoreMIDI port: the offline app uses the fake
/// port transport) touches, moves and releases fader 1 as one "Set Fader"
/// step, mutes strip 1, gets the ride's value back once after the release
/// and the mute LED, ignores and counts a cut message.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_drives_a_fader_and_a_button_from_an_mcu() {
    let home = temp_home();
    let mut app = App::start(home.path(), false);
    // Mac only: on Linux GPUI quits when the last window closes
    // (`QuitMode::LastWindowClosed`), so closing the launch document
    // there would quit the app. The no-document check runs on macOS.
    if cfg!(target_os = "macos") {
        // The launch window holds an empty document: close it first, so the
        // call below has no document to answer for.
        let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
        loop {
            let ws = app.call("state.get", json!({"target": "windows"}));
            if let Some(d) = ws["windows"]
                .as_array()
                .unwrap()
                .iter()
                .find(|x| x["kind"] == "document")
            {
                let n = d["number"].clone();
                app.call("command.run", json!({"id": "file.close", "window": n}));
                break;
            }
            assert!(
                Instant::now() < deadline,
                "no launch document window in {ws}"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
        // Pre-flight M29: surfaces are app-wide, so `state.get surfaces`
        // answers without a document.
        let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
        let st = loop {
            let st = app.call("state.get", json!({"target": "surfaces"}));
            if st["doc"].is_null() {
                break st;
            }
            assert!(
                Instant::now() < deadline,
                "the launch document closes: {st}"
            );
            std::thread::sleep(Duration::from_millis(100));
        };
        assert!(
            st["feedback"].as_array().is_some_and(|f| f.is_empty()),
            "{st}"
        );
    } else {
        eprintln!("skipped on Linux: closing the last window quits the app there");
    }
    let w = app.call("app.new_demo", json!({}))["window"].clone();
    app.wait(&w, json!({"condition": "documents_at_least", "count": 1}));
    let run = |app: &mut App, id: &str, params: Value| {
        app.call(
            "command.run",
            json!({"id": id, "params": params, "window": w}),
        )
    };
    for (params, code) in [
        (
            json!({"type": "mcu", "input": "", "output": "E2E Out"}),
            core_control::ErrorCode::Failed,
        ),
        (
            json!({"type": "nope", "input": "a", "output": "b"}),
            core_control::ErrorCode::InvalidParams,
        ),
    ] {
        let e = app.call_err(
            "command.run",
            json!({"id": "surface.add", "params": params, "window": w}),
        );
        assert_eq!(e.code, code, "{e}");
    }
    run(
        &mut app,
        "surface.add",
        json!({"type": "mcu", "input": "E2E In", "output": "E2E Out"}),
    );
    let st = app.call("state.get", json!({"target": "surfaces", "window": w}));
    assert_eq!(st["surfaces"][0]["connected"], true, "{st}");
    let id = st["surfaces"][0]["id"].as_u64().unwrap();
    let auto = app.call("state.get", json!({"target": "automation", "window": w}));
    let synth = auto["modes"][0]["strip"].as_u64().unwrap();
    // The synth is the demo's first strip: fader 1, mute 1.
    run(
        &mut app,
        "surface.inject",
        json!({"surface": id, "bytes": "90 68 7f e0 00 20"}),
    );
    let auto = app.call("state.get", json!({"target": "automation", "window": w}));
    assert_eq!(auto["touched"][0], format!("fader:{synth}"), "{auto}");
    run(
        &mut app,
        "surface.inject",
        json!({"surface": id, "bytes": "90 68 00"}),
    );
    wait_for_state(&mut app, &w, "document", |d| d["undo"] == "Set Fader");
    run(
        &mut app,
        "surface.inject",
        json!({"surface": id, "bytes": "90 10 7f"}),
    );
    let st = wait_for_state(&mut app, &w, "surfaces", |s| {
        s["feedback"][0]["messages"]
            .as_array()
            .is_some_and(|m| m.iter().any(|x| x == "90 10 7f"))
    });
    let messages = st["feedback"][0]["messages"].as_array().unwrap();
    assert_eq!(
        messages.iter().filter(|x| *x == "e0 00 20").count(),
        1,
        "the fader got the ride's value (0.25) once, after the release: {st}"
    );
    assert!(
        messages
            .iter()
            .all(|x| x.as_str().is_some_and(|t| !t.starts_with("d0 "))),
        "meters are counted, not listed"
    );
    let ignored = st["surfaces"][0]["ignored"].as_u64().unwrap();
    run(
        &mut app,
        "surface.inject",
        json!({"surface": id, "bytes": "90 68"}),
    );
    let st = app.call("state.get", json!({"target": "surfaces", "window": w}));
    assert_eq!(
        st["surfaces"][0]["ignored"].as_u64(),
        Some(ignored + 1),
        "a cut message is ignored and counted: {st}"
    );
    let e = app.call_err(
        "command.run",
        json!({"id": "surface.inject", "params": {"surface": id, "bytes": "zz"}, "window": w}),
    );
    assert_eq!(e.code, core_control::ErrorCode::InvalidParams);
    run(&mut app, "surface.remove", json!({"surface": id}));
    app.quit();
}

/// Plan 5f-4 Task 8 (spec §8.4), ported from Swift `e2e.rs:1797-1900`: a
/// host-integration keyboard (DAW mode) added and fed through the channel
/// (offline: the fake port transport) answers the handshake and gets its
/// display, rides fader 1 from knob 1 as one "Set Fader" step, starts and
/// stops the transport through the relay, sets the tempo as one "Set
/// Tempo" step (owner, 2026-11-03), and counts a cut SysEx. (`messages`
/// keeps the last 64 sent, so the identity at the head of the first
/// refresh may have scrolled out: the test waits for any of the
/// keyboard's SysEx; `core-ffi/tests/kontrol.rs` pins the identity.)
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_drives_the_mixer_from_a_kontrol_mk3() {
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());
    let run = |app: &mut App, id: &str, params: Value| {
        app.call(
            "command.run",
            json!({"id": id, "params": params, "window": w}),
        )
    };
    let port = "KONTROL S88 MK3 DAW";
    run(
        &mut app,
        "surface.add",
        json!({"type": "kontrol_mk3", "input": port, "output": port}),
    );
    let st = app.call("state.get", json!({"target": "surfaces", "window": w}));
    assert_eq!(st["surfaces"][0]["type"], "kontrol_mk3", "{st}");
    assert_eq!(st["surfaces"][0]["online"], false, "{st}");
    let id = st["surfaces"][0]["id"].as_u64().unwrap();
    run(
        &mut app,
        "surface.inject",
        json!({"surface": id, "bytes": "bf 01 04"}),
    );
    let identity = "f0 00 21 09 00 00 44 43 01 00";
    let st = wait_for_state(&mut app, &w, "surfaces", |s| {
        s["feedback"][0]["messages"].as_array().is_some_and(|m| {
            m.iter()
                .any(|x| x.as_str().is_some_and(|t| t.starts_with(identity)))
        })
    });
    assert_eq!(st["surfaces"][0]["online"], true, "{st}");
    let auto = app.call("state.get", json!({"target": "automation", "window": w}));
    let synth = auto["modes"][0]["strip"].as_u64().unwrap();
    run(
        &mut app,
        "surface.inject",
        json!({"surface": id, "bytes": "bf 50 05"}),
    );
    wait_for_state(&mut app, &w, "automation", |a| {
        a["touched"][0] == format!("fader:{synth}")
    });
    wait_for_state(&mut app, &w, "document", |d| d["undo"] == "Set Fader");
    // The ride ends 500 ms after the last turn; the tempo is refused while
    // its edit is open.
    wait_for_state(&mut app, &w, "automation", |a| {
        a["touched"].as_array().is_some_and(|t| t.is_empty())
    });
    // Play and Stop are events the relay runs in the document's window.
    run(
        &mut app,
        "surface.inject",
        json!({"surface": id, "bytes": "bf 10 01"}),
    );
    app.wait(&w, json!({"condition": "playing"}));
    run(
        &mut app,
        "surface.inject",
        json!({"surface": id, "bytes": "bf 14 01"}),
    );
    app.wait(&w, json!({"condition": "stopped"}));
    // The keyboard's tempo control: 100 BPM is 60 000 000 × 10 ns, sent as
    // 00 0e 4e 1c 00 (Ruling 5).
    run(
        &mut app,
        "surface.inject",
        json!({"surface": id, "bytes": "f0 00 21 09 00 00 44 43 01 00 19 00 00 00 0e 4e 1c 00 f7"}),
    );
    wait_for_state(&mut app, &w, "document", |d| d["undo"] == "Set Tempo");
    // VizDAW plays 100 BPM: no state target carries the tempo, but the
    // keyboard is sent VizDAW's own tempo after its turn (final review T8
    // M1), so the last tempo in its log is 100's.
    let tempo = format!("{identity} 19 ");
    wait_for_state(&mut app, &w, "surfaces", |s| {
        s["feedback"][0]["messages"].as_array().is_some_and(|m| {
            m.iter()
                .rev()
                .filter_map(|x| x.as_str())
                .find(|t| t.starts_with(&tempo))
                == Some("f0 00 21 09 00 00 44 43 01 00 19 00 00 00 0e 4e 1c 00 f7")
        })
    });
    let st = app.call("state.get", json!({"target": "surfaces", "window": w}));
    let ignored = st["surfaces"][0]["ignored"].as_u64().unwrap();
    run(
        &mut app,
        "surface.inject",
        json!({"surface": id, "bytes": "f0 00 21 09 00 00 44 43 01 00 48"}),
    );
    let st = app.call("state.get", json!({"target": "surfaces", "window": w}));
    assert_eq!(
        st["surfaces"][0]["ignored"].as_u64(),
        Some(ignored + 1),
        "a cut SysEx is ignored and counted: {st}"
    );
    run(&mut app, "surface.remove", json!({"surface": id}));
    app.quit();
}

/// The test VST3's `view` kind, drawing its X11 child (view flag `X11`).
#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_x11_vst3_view_embeds_under_the_plugin_window() {
    let (w, h) = test_plugins::BASE_SIZE;
    let flags = test_plugins::vst3_view_flags::X11.to_string();
    x11_editor_embeds(
        &[],
        &[test_plugins::vst3_bundle()],
        test_plugins::VST3_VIEW_ID,
        &[("VIZDAW_TEST_VST3_VIEW_FLAGS", &flags)],
        // No window is lower than 240.
        Some((f64::from(w), (f64::from(h) + 37.0).max(240.0))),
    );
}

/// The VST3 SDK's `again` sample (a VSTGUI editor). Skipped when the
/// samples are not built (`scripts/build-vst3-samples.sh`), unless
/// `VIZDAW_REQUIRE_VST3_SAMPLES=1`.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_x11_sdk_again_embeds_under_the_plugin_window() {
    let dir = std::env::var_os("VIZDAW_VST3_SAMPLES")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/vst3sdk/out")
        });
    let again = dir.join("again.vst3");
    if !again.is_dir() {
        let required = std::env::var("VIZDAW_REQUIRE_VST3_SAMPLES").is_ok_and(|v| v == "1");
        assert!(
            !required,
            "the VST3 SDK sample {} is missing (run scripts/build-vst3-samples.sh)",
            again.display()
        );
        eprintln!("skipped: {} is not built", again.display());
        return;
    }
    x11_editor_embeds(&[], &[again], "84E8DE5F92554F5396FAE4133C935A18", &[], None);
}

// ---- Slice 10b: Select and Modify, templates, Modify Again, Exact Mode
// and the nudges. Exact Mode's drags are left to the GPUI tests and M27.

/// Polls `state.get windows` until a "modify_panel" window is listed; its
/// row.
fn wait_for_modify_panel(app: &mut App) -> Value {
    let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
    loop {
        let w = app.call("state.get", json!({"target": "windows"}));
        if let Some(row) = w["windows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["kind"] == "modify_panel")
        {
            return row.clone();
        }
        assert!(Instant::now() < deadline, "no Modify panel opened: {w}");
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// The platform's command modifier (the key bindings' `secondary-`).
const SECONDARY: &str = if cfg!(target_os = "macos") {
    "command"
} else {
    "control"
};

/// Replaces the text of the panel's textfield `label` with `text`: a
/// select-all on the field, then the text.
fn type_into_field(app: &mut App, panel: &Value, label: &str, text: &str) {
    let field = wait_in_tree(app, panel, label, |n| find_role(n, "textfield", label));
    app.call(
        "ui.key",
        json!({"window": panel, "element": field["id"], "key": "a", "modifiers": [SECONDARY]}),
    );
    app.call("ui.key", json!({"window": panel, "text": text}));
}

/// Clicks the panel's button `label`.
fn click_button(app: &mut App, panel: &Value, label: &str) {
    let b = wait_in_tree(app, panel, label, |n| find_role(n, "button", label));
    app.call("ui.click", json!({"window": panel, "element": b["id"]}));
}

/// Selects the demo's Chords block in document window `w`.
fn select_chords(app: &mut App, w: &Value) {
    let (chords, _) = wait_in_tree(app, w, "the Chords block", |n| {
        labelled_like(n, CHORDS_REGION)
    });
    app.call("ui.click", json!({"window": w, "element": chords}));
    let s = selection(app, w);
    assert!(!s["events"].as_array().unwrap().is_empty(), "{s}");
}

/// The Modify panel over the demo: Transpose +12 applies as one
/// "Transpose" step, is saved as the template "Octave Up", which runs by
/// name (an unknown name is refused), Modify Again repeats it, the
/// template survives Save As and reopen, and bad text in a field is
/// refused at Apply.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_modify_panel_transposes_saves_a_template_and_repeats() {
    use core_control::ErrorCode;
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());
    select_chords(&mut app, &w);

    // 2. The panel opens over its document, titled after it.
    run_in(&mut app, &w, "modify.transpose", json!({}));
    let row = wait_for_modify_panel(&mut app);
    let panel = row["number"].clone();
    let windows = app.call("state.get", json!({"target": "windows"}));
    let doc_title = windows["windows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["number"] == w)
        .and_then(|x| x["title"].as_str())
        .unwrap_or_else(|| panic!("no document window in {windows}"))
        .to_string();
    assert_eq!(
        row["title"].as_str(),
        Some(format!("Select and Modify \u{2014} {doc_title}").as_str()),
        "{row}"
    );

    // 3. +12 semitones, applied.
    type_into_field(&mut app, &panel, "semitones", "12");
    click_button(&mut app, &panel, "Apply");
    wait_for_undo(&mut app, &w, "Transpose");

    // 4. Saved as a template.
    type_into_field(&mut app, &panel, "Template name", "Octave Up");
    click_button(&mut app, &panel, "Save as Template");

    // 5. The template runs by name; an unknown one is refused by name.
    let template =
        |name: &str| json!({"id": "modify.template", "params": {"name": name}, "window": w});
    let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
    loop {
        match app.client.call(
            "command.run",
            template("Octave Up"),
            Duration::from_millis(WAIT_MS),
        ) {
            Ok(_) => break,
            Err(e) => assert!(Instant::now() < deadline, "the template never ran: {e:?}"),
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let e = app.call_err("command.run", template("Nope"));
    assert_eq!(e.code, ErrorCode::InvalidParams, "{e}");
    assert!(e.message.contains("Nope"), "{e}");

    // 6. Modify Again repeats the Transpose: a new step, the same label.
    let version = |app: &mut App, w: &Value| {
        app.call("state.get", json!({"target": "document", "window": w}))["version"].clone()
    };
    let v0 = version(&mut app, &w);
    run_in(&mut app, &w, "modify.again", json!({}));
    wait_for_state(&mut app, &w, "document", |d| {
        d["version"] != v0 && d["undo"] == "Transpose"
    });

    // 7. The template survives Save As and reopen.
    let path = home.path().join("modify.vizdaw");
    run_in(&mut app, &w, "file.save_as", json!({"path": path}));
    app.call("command.run", json!({"id": "file.close", "window": w}));
    let w2 = app.call("app.open", json!({"path": path}))["window"].clone();
    app.wait(&w2, json!({"condition": "documents_at_least", "count": 1}));
    select_chords(&mut app, &w2);
    let v0 = version(&mut app, &w2);
    app.call(
        "command.run",
        json!({"id": "modify.template", "params": {"name": "Octave Up"}, "window": w2}),
    );
    wait_for_state(&mut app, &w2, "document", |d| {
        d["version"] != v0 && d["undo"] == "Transpose"
    });

    // 8. Bad text in a field is refused at Apply.
    run_in(&mut app, &w2, "modify.transpose", json!({}));
    let panel = wait_for_modify_panel(&mut app)["number"].clone();
    type_into_field(&mut app, &panel, "semitones", "abc");
    click_button(&mut app, &panel, "Apply");
    wait_for_editor(&mut app, &w2, "the red-field refusal", |e| {
        e["status"] == "Fix the fields marked in red first."
    });
    app.quit();
}

/// Exact Mode's toggle reads back through `state.get editor`, Modify
/// Again says why it cannot run in a fresh demo, and the panel's Move
/// applies one "Move" step.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_modify_exact_mode_toggles_and_move_applies() {
    use core_control::ErrorCode;
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());

    // 1. Nothing to repeat yet.
    let e = app.call_err("command.run", json!({"id": "modify.again", "window": w}));
    assert_eq!(e.code, ErrorCode::Unavailable, "{e}");
    assert_eq!(e.message, "There is no modification to repeat.", "{e}");

    // 2-3. Exact Mode on, then toggled off.
    run_in(&mut app, &w, "modify.exact_mode", json!({"on": true}));
    wait_for_editor(&mut app, &w, "exact mode on", |e| e["exact_mode"] == true);
    run_in(&mut app, &w, "modify.exact_mode", json!({}));
    wait_for_editor(&mut app, &w, "exact mode off", |e| e["exact_mode"] == false);

    // 4. Move opens the panel on its task.
    select_chords(&mut app, &w);
    run_in(&mut app, &w, "modify.move", json!({}));
    let panel = wait_for_modify_panel(&mut app)["number"].clone();
    wait_for_value(&mut app, &panel, "Task", "Move");

    // 5. Moved by one beat.
    type_into_field(&mut app, &panel, "by", "1.0");
    click_button(&mut app, &panel, "Apply");
    wait_for_undo(&mut app, &w, "Move");
    app.quit();
}

/// A nudge with events selected is one "Nudge Events" step; with nothing
/// selected it says why not.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_nudge_moves_the_selection_and_says_why_not() {
    use core_control::ErrorCode;
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());
    select_chords(&mut app, &w);
    run_in(&mut app, &w, "editors.nudge_later", json!({}));
    wait_for_undo(&mut app, &w, "Nudge Events");

    // A click on the empty canvas below the tracks clears the selection.
    let canvas = wait_for_node(&mut app, &w, "Arrangement");
    let f = &canvas["frame"];
    let x = f["x"].as_f64().unwrap() + 30.;
    let y = f["y"].as_f64().unwrap() + f["height"].as_f64().unwrap() - 10.;
    app.call("ui.click", json!({"window": w, "point": {"x": x, "y": y}}));
    let s = selection(&mut app, &w);
    assert!(s["events"].as_array().unwrap().is_empty(), "{s}");
    let e = app.call_err(
        "command.run",
        json!({"id": "editors.nudge_later", "window": w}),
    );
    assert_eq!(e.code, ErrorCode::Unavailable, "{e}");
    assert_eq!(
        e.message, "Nudge needs selected events and no text being edited.",
        "{e}"
    );
    app.quit();
}

// ---- Slice 10c: the Strip Chart and the panel's Strip Chart Line. The
// strokes are left to the GPUI tests and M28.

/// The labels of the buttons inside the `group` "Strip Chart" whose
/// label starts with `prefix` (the chart's values; the tree is flat, so
/// "inside" is by path).
fn chart_values(nodes: &Value, prefix: &str) -> Option<Vec<String>> {
    let chart = find_group(nodes, "Strip Chart")?;
    let path = path_of(&chart)?.to_owned();
    Some(
        nodes
            .as_array()?
            .iter()
            .filter(|n| under(n, &path) && n["role"] == "button")
            .filter_map(|n| n["label"].as_str())
            .filter(|l| l.starts_with(prefix))
            .map(str::to_owned)
            .collect(),
    )
}

/// Clicks the node with role `role` labelled `label` in window `w`.
fn click_role(app: &mut App, w: &Value, role: &str, label: &str) {
    let n = wait_in_tree(app, w, label, |t| find_role(t, role, label));
    app.call("ui.click", json!({"window": w, "element": n["id"]}));
}

/// Polls the tree until the node with role `role` labelled `label` has
/// the value `value`.
fn wait_for_role_value(app: &mut App, w: &Value, role: &str, label: &str, value: &str) {
    wait_in_tree(app, w, &format!("{role} {label} = {value:?}"), |t| {
        find_role_value(t, role, label, value)
    });
}

/// The first node with this role, label and value. Off macOS the window
/// draws its own menu bar, whose "View" and "Track" menus share a
/// label with an editor bar's pickers, so the value is part of the match.
fn find_role_value(nodes: &Value, role: &str, label: &str, value: &str) -> Option<Value> {
    nodes.as_array().into_iter().flatten().find_map(|n| {
        if n["role"] == role
            && n["label"].as_str() == Some(label)
            && n["value"].as_str() == Some(value)
        {
            Some(n.clone())
        } else {
            find_role_value(&n["children"], role, label, value)
        }
    })
}

/// Editors › Strip Chart over the demo's Chords block: the chart draws a
/// velocity row with a button per value, Rows + adds a Volume row, its
/// menu turns it into Pitch Bend, the bar's Mode goes to Modify, and all
/// three survive Save As and reopen.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_strip_chart_opens_draws_rows_and_saves_them() {
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());

    // 1. The chart opens on the Chords block.
    select_chords(&mut app, &w);
    run_in(&mut app, &w, "editors.strip_chart", json!({}));
    wait_for_editor(&mut app, &w, "the Strip Chart", |e| {
        e["detail"]["kind"] == "strip_chart"
    });

    // 2. Its group, a value per event and one row.
    wait_in_tree(&mut app, &w, "the Strip Chart's values", |t| {
        let values = chart_values(t, "Velocity ")?;
        (!values.is_empty()).then_some(())?;
        find_role(t, "text", "Rows: 1")
    });

    // 3. Rows +: a second row, on Volume.
    click_role(&mut app, &w, "button", "Increase Rows");
    wait_in_tree(&mut app, &w, "Rows: 2", |t| find_role(t, "text", "Rows: 2"));
    wait_for_role_value(&mut app, &w, "menu", "Row 2", "Controller 7 (Volume)");

    // 4. Row 2's menu › Pitch Bend.
    click_role(&mut app, &w, "menu", "Row 2");
    click_role(&mut app, &w, "menuitem", "Pitch Bend");
    wait_for_role_value(&mut app, &w, "menu", "Row 2", "Pitch Bend");

    // 5. Mode › Modify shows the Operation picker.
    click_role(&mut app, &w, "button", "Modify");
    wait_in_tree(&mut app, &w, "the Operation picker", |t| {
        find_role(t, "menu", "Operation")
    });

    // 6. Saved with the project.
    let path = home.path().join("strip-chart.vizdaw");
    run_in(&mut app, &w, "file.save_as", json!({"path": path}));
    app.call("command.run", json!({"id": "file.close", "window": w}));
    let w2 = app.call("app.open", json!({"path": path}))["window"].clone();
    app.wait(&w2, json!({"condition": "documents_at_least", "count": 1}));
    wait_for_editor(&mut app, &w2, "the reopened Strip Chart", |e| {
        e["detail"]["kind"] == "strip_chart"
    });
    wait_in_tree(&mut app, &w2, "the reopened chart's rows", |t| {
        find_role(t, "text", "Rows: 2")
    });
    wait_for_role_value(&mut app, &w2, "menu", "Row 2", "Pitch Bend");
    wait_in_tree(&mut app, &w2, "Modify selected", |t| {
        find_role(t, "button", "Modify").filter(|n| n["selected"] == true)
    });
    app.quit();
}

/// The panel's Strip Chart Line sets the Chords block's velocities in
/// bar 1 to 100 as one "Change Velocity" step, which the Strip Chart
/// reads back; Modify Again repeats it; and Add Condition offers the
/// Automation Target condition.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_modify_strip_chart_line_sets_velocities() {
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());

    // 1. Change on the Chords block.
    select_chords(&mut app, &w);
    run_in(&mut app, &w, "modify.change", json!({}));
    let panel = wait_for_modify_panel(&mut app)["number"].clone();

    // 2. Operation › Strip Chart Line, on Velocity.
    click_role(&mut app, &panel, "menu", "Operation");
    click_role(&mut app, &panel, "menuitem", "Strip Chart Line");
    wait_for_role_value(&mut app, &panel, "menu", "Line Target", "Velocity");

    // 3. A flat line at 100, applied.
    type_into_field(&mut app, &panel, "start", "100");
    type_into_field(&mut app, &panel, "end", "100");
    click_button(&mut app, &panel, "Apply");
    wait_for_undo(&mut app, &w, "Change Velocity");

    // 4. The chart reads 100 for every value in bar 1 (the default line
    // runs 0 to 4q).
    run_in(&mut app, &w, "editors.strip_chart", json!({}));
    wait_in_tree(&mut app, &w, "bar 1 at velocity 100", |t| {
        let values = chart_values(t, "Velocity ")?;
        let bar1: Vec<&String> = values.iter().filter(|l| l.contains(", bar 1 ")).collect();
        (!bar1.is_empty() && bar1.iter().all(|l| l.starts_with("Velocity 100, bar 1 ")))
            .then_some(())
    });

    // 5. Modify Again repeats it.
    let v0 = app.call("state.get", json!({"target": "document", "window": w}))["version"].clone();
    run_in(&mut app, &w, "modify.again", json!({}));
    wait_for_state(&mut app, &w, "document", |d| {
        d["version"] != v0 && d["undo"] == "Change Velocity"
    });

    // 6. With the Select half on, Add Condition › Automation Target adds
    // its picker.
    click_role(&mut app, &panel, "checkbox", "Select");
    click_role(&mut app, &panel, "menu", "Add Condition");
    click_role(&mut app, &panel, "menuitem", "Automation Target");
    wait_in_tree(&mut app, &panel, "the Automation Target picker", |t| {
        find_role(t, "menu", "Automation Target")
    });
    app.quit();
}

/// README steps 87-88 in the docked pane (10d Ruling 8): Beat's drum
/// track opens in Editors › Drum Grid; its cells are elements; a click on
/// an empty cell paints a hit and a click on it again erases it; Drum ›
/// Add Drum Row and Timeline View run by ID; and the Timeline survives
/// Save As and reopen.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_drum_grid_paints_and_erases_by_element() {
    use core_control::ErrorCode;
    use core_engine::fixtures::{Builder, Q};
    let home = temp_home();
    let mut app = App::start(home.path(), false);
    let mut b = Builder::new();
    let kit = b.dest("Kit", "builtin:synth", 9).unwrap();
    let (seq, drums) = b.sequence("Beat", "Drums", Some(kit)).unwrap();
    b.drum_rows(seq, drums, &[("Kick", 36), ("Snare", 38)])
        .unwrap();
    b.notes(seq, drums, &[(0, 36, 0x8000, Q / 4)]).unwrap();
    let path = home.path().join("Beat.vizdaw");
    core_model::file::save(&b.finish(), &path).unwrap();
    let w = app.call("app.open", json!({"path": path}))["window"].clone();
    app.wait(&w, json!({"condition": "documents_at_least", "count": 1}));

    // 1. No grid yet: the Drum menu's row commands are unavailable.
    let e = app.call_err("command.run", json!({"id": "drum.split_row", "window": w}));
    assert_eq!(e.code, ErrorCode::Unavailable, "{e:?}");

    // 2. The Drums block in the Drum Grid, in the bottom pane.
    let block = wait_in_tree(&mut app, &w, "the Drums block", |n| block_on(n, "Drums"));
    app.call("ui.click", json!({"window": w, "element": block}));
    run_in(&mut app, &w, "editors.drum_grid", json!({}));
    wait_for_editor(&mut app, &w, "the Drum Grid", |e| {
        e["detail"]["kind"] == "drum_grid"
    });

    // 3. The Kick's hit at bar 1 is on; a click on the Snare's first cell
    // paints it, and a click on the hit erases it.
    wait_for_node(&mut app, &w, "Kick, bar 1 beat 1, on, velocity 64");
    let cell = wait_for_node(&mut app, &w, "Snare, bar 1 beat 1, off");
    app.call("ui.click", json!({"window": w, "element": cell["id"]}));
    wait_for_undo(&mut app, &w, "Paint Drum Hits");
    let hit = wait_for_node(&mut app, &w, "Snare, bar 1 beat 1, on, velocity 100");
    app.call("ui.click", json!({"window": w, "element": hit["id"]}));
    wait_for_undo(&mut app, &w, "Erase Drum Hits");

    // 4. The Drum menu by ID: a row for the next kit note (the core's undo
    // name is "Add Drum Row" too), then the timeline.
    run_in(&mut app, &w, "drum.add_row", json!({}));
    wait_for_undo(&mut app, &w, "Add Drum Row");
    wait_for_node(&mut app, &w, "Closed Hat, bar 1 beat 1, off");
    run_in(&mut app, &w, "drum.timeline", json!({"on": true}));
    wait_for_role_value(&mut app, &w, "menu", "View", "Timeline");
    wait_in_tree(&mut app, &w, "the timeline's hits only", |t| {
        let kick = find_node(t, "Kick, bar 1 beat 1, on, velocity 64");
        let hat = find_node(t, "Closed Hat, bar 1 beat 1, off");
        (kick.is_some() && hat.is_none()).then_some(())
    });

    // 5. The Timeline is saved with the project.
    let saved = home.path().join("Beat 2.vizdaw");
    run_in(&mut app, &w, "file.save_as", json!({"path": saved}));
    app.call("command.run", json!({"id": "file.close", "window": w}));
    let w2 = app.call("app.open", json!({"path": saved}))["window"].clone();
    app.wait(&w2, json!({"condition": "documents_at_least", "count": 1}));
    wait_for_editor(&mut app, &w2, "the reopened Drum Grid", |e| {
        e["detail"]["kind"] == "drum_grid"
    });
    wait_for_role_value(&mut app, &w2, "menu", "View", "Timeline");
    app.quit();
}

/// The first `state.get windows` row that `ok` accepts, polled until
/// `WAIT_MS`.
fn wait_for_window_row(app: &mut App, what: &str, ok: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
    loop {
        let w = app.call("state.get", json!({"target": "windows"}));
        if let Some(row) = w["windows"].as_array().unwrap().iter().find(|x| ok(x)) {
            return row.clone();
        }
        assert!(
            Instant::now() < deadline,
            "no {what} within {WAIT_MS} ms: {w}"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Polls `state.get windows` until a torn-off editor window is listed;
/// returns its row.
fn wait_for_editor_window(app: &mut App) -> Value {
    wait_for_window_row(app, "editor window", |x| x["kind"] == "editor")
}

/// Swift's `drum_grid_paints_and_erases_by_element`, in a torn-off window
/// as Swift ran it (`crates/vizctl/tests/e2e.rs:340-408`), plus the
/// reopen: Beat's Drums block opens in Editors › Open Drum Grid in Window;
/// its cells paint and erase by element in that window, which is never
/// made key (Ruling 11); the Drum menu aimed at it adds a row and turns
/// the Timeline on; and the window, with its Timeline, comes back with
/// the project.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_drum_grid_paints_in_a_torn_window() {
    use core_engine::fixtures::{Builder, Q};
    let home = temp_home();
    let mut app = App::start(home.path(), false);
    let mut b = Builder::new();
    let kit = b.dest("Kit", "builtin:synth", 9).unwrap();
    let (seq, drums) = b.sequence("Beat", "Drums", Some(kit)).unwrap();
    b.drum_rows(seq, drums, &[("Kick", 36), ("Snare", 38)])
        .unwrap();
    b.notes(seq, drums, &[(0, 36, 0x8000, Q / 4)]).unwrap();
    let path = home.path().join("Beat.vizdaw");
    core_model::file::save(&b.finish(), &path).unwrap();
    let w = app.call("app.open", json!({"path": path}))["window"].clone();
    app.wait(&w, json!({"condition": "documents_at_least", "count": 1}));

    // 1. The Drums block, in a Drum Grid window of its own.
    let block = wait_in_tree(&mut app, &w, "the Drums block", |n| block_on(n, "Drums"));
    app.call("ui.click", json!({"window": w, "element": block}));
    run_in(&mut app, &w, "editors.drum_grid_window", json!({}));
    let torn = wait_for_editor_window(&mut app);
    // "‹editor› — ‹project›" (`S/EditorWindows.swift:90`).
    assert_eq!(torn["title"], "Drum Grid \u{2014} Beat", "{torn}");
    let t = torn["number"].clone();

    // 2. Read without making the window key: the Kick's hit is on; a
    // click on the Snare's first cell paints it, and a click on the hit
    // erases it.
    wait_for_node(&mut app, &t, "Kick, bar 1 beat 1, on, velocity 64");
    let cell = wait_for_node(&mut app, &t, "Snare, bar 1 beat 1, off");
    app.call("ui.click", json!({"window": t, "element": cell["id"]}));
    wait_for_undo(&mut app, &w, "Paint Drum Hits");
    let hit = wait_for_node(&mut app, &t, "Snare, bar 1 beat 1, on, velocity 100");
    app.call("ui.click", json!({"window": t, "element": hit["id"]}));
    wait_for_undo(&mut app, &w, "Erase Drum Hits");

    // 3. The Drum menu aimed at the window: a row for the next kit note,
    // then the Timeline. Off macOS the window's own menu bar has a "View"
    // too, so the picker is found by its value.
    run_in(&mut app, &t, "drum.add_row", json!({}));
    wait_for_undo(&mut app, &w, "Add Drum Row");
    wait_for_node(&mut app, &t, "Closed Hat, bar 1 beat 1, off");
    run_in(&mut app, &t, "drum.timeline", json!({"on": true}));
    wait_for_role_value(&mut app, &t, "menu", "View", "Timeline");

    // 4. Saved with the project: the window comes back, on the Timeline.
    let saved = home.path().join("Beat 2.vizdaw");
    run_in(&mut app, &w, "file.save_as", json!({"path": saved}));
    app.call("command.run", json!({"id": "file.close", "window": w}));
    let w2 = app.call("app.open", json!({"path": saved}))["window"].clone();
    app.wait(&w2, json!({"condition": "documents_at_least", "count": 1}));
    let back = wait_for_window_row(&mut app, "the reopened Drum Grid window", |x| {
        x["kind"] == "editor" && x["title"] == "Drum Grid \u{2014} Beat 2"
    });
    wait_for_role_value(&mut app, &back["number"], "menu", "View", "Timeline");
    let e = wait_for_editor(&mut app, &w2, "the reopened window", |e| {
        e["windows"].as_array().is_some_and(|w| w.len() == 1)
    });
    assert_eq!(e["windows"][0]["detail"]["kind"], "drum_grid", "{e}");
    app.quit();
}

/// The last edit is one undo step named `label` (Swift `e2e.rs:2685`):
/// one Undo gives `undone` and the undo label `prev`, one Redo gives
/// `redone` and `label` again.
fn one_undo_step(
    app: &mut App,
    w: &Value,
    label: &str,
    prev: &str,
    undone: impl Fn(&Value) -> bool,
    redone: impl Fn(&Value) -> bool,
) {
    wait_for_undo(app, w, label);
    app.call("command.run", json!({"id": "edit.undo", "window": w}));
    wait_for_state(app, w, "audio_editor", undone);
    wait_for_undo(app, w, prev);
    app.call("command.run", json!({"id": "edit.redo", "window": w}));
    wait_for_state(app, w, "audio_editor", redone);
    wait_for_undo(app, w, label);
}

/// The nodes inside the "Audio Editor Pane" group, as a flat list.
fn audio_editor_nodes(nodes: &Value) -> Option<Vec<Value>> {
    let pane = find_group(nodes, "Audio Editor Pane")?;
    let path = path_of(&pane)?.to_owned();
    Some(
        nodes
            .as_array()?
            .iter()
            .filter(|n| under(n, &path))
            .cloned()
            .collect(),
    )
}

/// Polls the tree until a node labelled `label` exists inside the "Audio
/// Editor Pane" group; returns it (Swift's `in_editor`, `e2e.rs:2702`).
/// Never the menu bar's or the arrangement's node of the same label.
fn in_audio_editor(app: &mut App, window: &Value, label: &str) -> Value {
    wait_in_tree(
        app,
        window,
        &format!("{label:?} in the Audio Editor Pane"),
        |t| {
            audio_editor_nodes(t)?
                .into_iter()
                .find(|n| n["label"].as_str() == Some(label))
        },
    )
}

/// Clicks the Audio Editor's box labelled `label` until it is editing,
/// then types `text` into it (`focus_number_box`, inside the pane).
fn type_in_audio_editor(app: &mut App, window: &Value, label: &str, text: &str) {
    let editing = |app: &mut App| {
        let tree = app.call("ui.tree", json!({"window": window}));
        audio_editor_nodes(&tree["nodes"])
            .unwrap_or_default()
            .iter()
            .any(|n| n["label"].as_str() == Some(label) && n["focused"] == true)
    };
    'focus: {
        for _ in 0..3 {
            let el = in_audio_editor(app, window, label)["id"].clone();
            app.call("ui.click", json!({"window": window, "element": el}));
            let deadline = Instant::now() + Duration::from_millis(1500);
            while Instant::now() < deadline {
                if editing(app) {
                    break 'focus;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        panic!("{label} never started editing");
    }
    app.call("ui.key", json!({"window": window, "text": text}));
}

/// Clicks Normalize until the gain satisfies `ok`. Normalize answers Busy
/// while the overview is still being built (README 222), so it is clicked
/// again only while the status says so.
fn normalize_until(app: &mut App, w: &Value, ok: impl Fn(f64) -> bool) -> f64 {
    let gain = |s: &Value| s["region"]["gain_db"].as_f64().unwrap_or(f64::NAN);
    let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
    loop {
        let id = in_audio_editor(app, w, "Normalize")["id"].clone();
        app.call("ui.click", json!({"window": w, "element": id}));
        loop {
            let s = app.call("state.get", json!({"target": "audio_editor", "window": w}));
            if ok(gain(&s)) {
                return gain(&s);
            }
            let e = app.call("state.get", json!({"target": "editor", "window": w}));
            let busy = e["status"]
                .as_str()
                .is_some_and(|m| m.contains("still being built"));
            assert!(
                Instant::now() < deadline,
                "Normalize within {WAIT_MS} ms: {s}\n{e}"
            );
            std::thread::sleep(Duration::from_millis(100));
            if busy {
                break;
            }
        }
    }
}

/// Swift's `edits_a_region_in_the_audio_editor` (README steps 217-224,
/// `e2e.rs:2727-2985`): hostile calls that change nothing, ⌘5 on the
/// selected region, no pan in the editor, the typed gain, fade, length
/// and start, the dragged gain, Normalize and its undo, a zoom, and the
/// edits and the bottom view saved.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_edits_a_region_in_the_audio_editor() {
    use core_control::ErrorCode;
    let home = temp_home();
    let mut app = App::start(home.path(), false);

    // 1. 2 s of stereo at 0.25 (−12.04 dBFS) at bar 1 of the demo, its
    // region selected by its element.
    let tone = app.launched.home.join("tone.caf");
    audio_file(&tone, 96_000);
    let demo = app.call("command.run", json!({"id": "file.create_demo"}));
    let w = demo["window"].clone();
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    let seq = doc["selected_seq"].as_u64().unwrap();
    let r = app.call(
        "command.run",
        json!({"id": "media.import", "params": {"path": tone, "seq": seq, "tick": 0}, "window": w}),
    );
    assert_eq!(r["undo"], "Import Audio", "{r}");
    let region = wait_in_tree(&mut app, &w, "the tone region", |n| {
        node_like(n, "Region tone on ", "gain 0.0 dB")
    });
    app.call("ui.click", json!({"window": w, "element": region["id"]}));
    let sel = selection(&mut app, &w);
    assert_eq!(
        sel["events"].as_array().unwrap().len(),
        1,
        "{region}: {sel}"
    );
    let event = sel["events"][0].clone();

    // 2. Hostile calls change nothing and open no dialog.
    let layout =
        |app: &mut App, w: &Value| app.call("state.get", json!({"target": "layout", "window": w}));
    let l0 = layout(&mut app, &w);
    let e = app.call_err("state.get", json!({"target": "audio-editor", "window": w}));
    assert_eq!(e.code, ErrorCode::InvalidParams, "{e}");
    let e = app.call_err(
        "command.run",
        json!({"id": "ui.pane", "params": {"pane": "left", "view": "audio_editor"}, "window": w}),
    );
    assert_eq!(e.code, ErrorCode::InvalidParams, "{e}");
    assert_eq!(
        e.message, "audio_editor is not on the left pane's list in the arrange view.",
        "{e}"
    );
    let e = app.call_err(
        "command.run",
        json!({"id": "ui.pane", "params": {"pane": "bottom", "view": "audio"}, "window": w}),
    );
    assert_eq!(e.code, ErrorCode::InvalidParams, "{e}");
    assert_eq!(layout(&mut app, &w), l0, "no layout change");
    let ws = app.call("state.get", json!({"target": "windows"}));
    assert_eq!(ws["alerts"].as_array().unwrap().len(), 0, "{ws}");
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    assert!(doc["alert"].is_null(), "no dialog: {doc}");

    // 3. ⌘5: the bottom pane shows the editor on the region.
    app.call(
        "command.run",
        json!({"id": "editors.audio_editor", "window": w}),
    );
    wait_for_state(&mut app, &w, "layout", |l| {
        let b = layout_pane(l, "arrange", "bottom");
        b["view"] == "audio_editor" && b["shown"] == true
    });
    let s = wait_for_state(&mut app, &w, "audio_editor", |s| {
        s["shown"] == true && s["region"]["event"] == event
    });
    assert_eq!(
        (
            s["boxes"]["gain"].clone(),
            s["boxes"]["start"].clone(),
            s["boxes"]["length"].clone()
        ),
        (json!("0.0 dB"), json!("0:00.000"), json!("0:02.000")),
        "{s}"
    );
    // No pan anywhere in the editor (Ruling 11): "Bottom Pane" and the
    // left strip's "Pan of …" lie outside its group.
    in_audio_editor(&mut app, &w, "Audio Editor");
    let tree = app.call("ui.tree", json!({"window": w}));
    let pans: Vec<String> = audio_editor_nodes(&tree["nodes"])
        .expect("the pane")
        .iter()
        .filter_map(|n| n["label"].as_str())
        .filter(|l| {
            l.split(|c: char| !c.is_alphanumeric())
                .any(|word| word == "Pan")
        })
        .map(str::to_owned)
        .collect();
    assert!(pans.is_empty(), "pan in the audio editor: {pans:?}");

    let region_of = |s: &Value| s["region"].clone();
    let gain = |s: &Value| s["region"]["gain_db"].as_f64().unwrap_or(f64::NAN);
    let state = |app: &mut App, w: &Value| {
        app.call("state.get", json!({"target": "audio_editor", "window": w}))
    };

    // 4. The typed gain; a refused one changes nothing.
    type_in_audio_editor(&mut app, &w, "Region Gain", "-4.2\n");
    wait_for_state(&mut app, &w, "audio_editor", |s| {
        (gain(s) + 4.2).abs() < 1e-6
    });
    wait_for_undo(&mut app, &w, "Set Region Gain");
    type_in_audio_editor(&mut app, &w, "Region Gain", "abc\n");
    wait_for_state(&mut app, &w, "editor", |e| {
        e["status"] == "Type a gain in dB, like \u{2212}4.2 or +6."
    });
    let s = state(&mut app, &w);
    assert!((gain(&s) + 4.2).abs() < 1e-6, "{s}");
    wait_for_undo(&mut app, &w, "Set Region Gain");

    // 5. The fade in, in ms: 250 ms at 48 kHz.
    type_in_audio_editor(&mut app, &w, "Fade In Length", "250\n");
    wait_for_state(&mut app, &w, "audio_editor", |s| {
        region_of(s)["fade_in"]["frames"] == 12_000
    });
    one_undo_step(
        &mut app,
        &w,
        "Set Region Fades",
        "Set Region Gain",
        |s| region_of(s)["fade_in"]["frames"] == 0,
        |s| region_of(s)["fade_in"]["frames"] == 12_000,
    );

    // 6. The length, then the start: the end stays.
    type_in_audio_editor(&mut app, &w, "Region Length", "1.5\n");
    wait_for_state(&mut app, &w, "audio_editor", |s| {
        region_of(s)["length"] == 72_000
    });
    one_undo_step(
        &mut app,
        &w,
        "Trim Region",
        "Set Region Fades",
        |s| region_of(s)["length"] == 96_000,
        |s| region_of(s)["length"] == 72_000,
    );
    type_in_audio_editor(&mut app, &w, "Region Start", "0.5\n");
    wait_for_state(&mut app, &w, "audio_editor", |s| {
        region_of(s)["source_offset"] == 24_000 && region_of(s)["length"] == 48_000
    });
    // One step: a start sent as two edits would undo to a third state.
    one_undo_step(
        &mut app,
        &w,
        "Trim Region",
        "Trim Region",
        |s| region_of(s)["source_offset"] == 0 && region_of(s)["length"] == 72_000,
        |s| region_of(s)["source_offset"] == 24_000 && region_of(s)["length"] == 48_000,
    );

    // 7. Drag the gain band 20 points up: +5 dB at 0.25 dB a point.
    let handle = in_audio_editor(&mut app, &w, "Gain Handle");
    let (cx, cy) = centre(&handle);
    app.call(
        "ui.drag",
        json!({"window": w, "from": handle["id"], "to": {"x": cx, "y": cy - 20.0}, "steps": 8}),
    );
    let s = wait_for_state(&mut app, &w, "audio_editor", |s| {
        (gain(s) - 0.8).abs() < 0.3
    });
    wait_for_undo(&mut app, &w, "Region Gain");
    let dragged = gain(&s);

    // 8. Normalize to −1 dBFS: −1 − (−12.04) = +11.04 dB; undo brings the
    // dragged gain back.
    type_in_audio_editor(&mut app, &w, "Normalize Peak", "-1\n");
    normalize_until(&mut app, &w, |g| (g - 11.04).abs() < 0.05);
    wait_for_undo(&mut app, &w, "Normalize");
    app.call("command.run", json!({"id": "edit.undo", "window": w}));
    wait_for_state(&mut app, &w, "audio_editor", |s| {
        (gain(s) - dragged).abs() < 1e-6
    });
    // A bare Return on a negative gain that is not a tenth sends nothing
    // (final review I1): Normalize to −13 dBFS gives −0.96 dB, shown as
    // "−1.0 dB"; then undo it.
    type_in_audio_editor(&mut app, &w, "Normalize Peak", "-13\n");
    let normalized = normalize_until(&mut app, &w, |g| (g + 0.96).abs() < 0.05);
    wait_for_undo(&mut app, &w, "Normalize");
    type_in_audio_editor(&mut app, &w, "Region Gain", "\n");
    let s = state(&mut app, &w);
    assert_eq!(gain(&s), normalized, "{s}");
    wait_for_undo(&mut app, &w, "Normalize");
    app.call("command.run", json!({"id": "edit.undo", "window": w}));
    wait_for_state(&mut app, &w, "audio_editor", |s| {
        (gain(s) - dragged).abs() < 1e-6
    });

    // 9. Zoom In halves the frames per point.
    let fpp = state(&mut app, &w)["frames_per_point"].as_f64().unwrap();
    let id = in_audio_editor(&mut app, &w, "Zoom In")["id"].clone();
    app.call("ui.click", json!({"window": w, "element": id}));
    wait_for_state(&mut app, &w, "audio_editor", |s| {
        (s["frames_per_point"].as_f64().unwrap_or(f64::NAN) - fpp / 2.0).abs() <= 1.0
    });

    // 10. Saved and opened again: the edits and the bottom view.
    let path = home.path().join("edited.vizdaw");
    run_in(&mut app, &w, "file.save_as", json!({"path": path}));
    app.call("command.run", json!({"id": "file.close", "window": w}));
    let w3 = app.call("app.open", json!({"path": path}))["window"].clone();
    app.wait(&w3, json!({"condition": "documents_at_least", "count": 1}));
    let region = wait_in_tree(&mut app, &w3, "the reopened tone region", |n| {
        node_like(n, "Region tone on ", "")
    });
    app.call("ui.click", json!({"window": w3, "element": region["id"]}));
    let s = wait_for_state(&mut app, &w3, "audio_editor", |s| !s["region"].is_null());
    let r = region_of(&s);
    assert!((gain(&s) - dragged).abs() < 1e-6, "{s}");
    assert_eq!(
        (
            r["fade_in"]["frames"].clone(),
            r["source_offset"].clone(),
            r["length"].clone()
        ),
        (json!(12_000), json!(24_000), json!(48_000)),
        "{s}"
    );
    let l = layout(&mut app, &w3);
    assert_eq!(
        layout_pane(&l, "arrange", "bottom")["view"],
        "audio_editor",
        "{l}"
    );
    app.quit();
}

// ---------------------------------------------------------------------
// The Region menu over the channel (slice 10g): crossfades, the stub
// external editor, Normalize and the fades to the cursor.

/// A 48 kHz float CAF of `frames` frames of `channels` channels, every
/// sample at `level` (Swift `e2e.rs:599`: [`audio_file`] with a level).
fn audio_file_level(path: &std::path::Path, frames: usize, level: f32, channels: u16) {
    let mut w = core_media::caf::CafWriter::create(
        path,
        48_000,
        channels,
        core_model::format::BitDepth::Float32,
        core_media::caf::WriteMode::Normal,
    )
    .unwrap();
    w.write(&vec![level; usize::from(channels) * frames])
        .unwrap();
    w.finish().unwrap();
}

/// A 48 kHz mono 16-bit WAV of `frames` frames at `level`: a sample
/// editor's save (Swift `e2e.rs:2031`).
fn wav(path: &std::path::Path, frames: usize, level: f32) {
    let fmt = core_media::export::ExportFormat {
        container: core_media::export::Container::Wav,
        depth: core_model::format::BitDepth::Int16,
        rate: 48_000,
        dither: false,
        dither_stream: 0,
    };
    let mut w = core_media::export::PcmWriter::create(path, &fmt, 1).unwrap();
    w.write(&vec![level; frames]).unwrap();
    w.finish().unwrap();
}

/// Polls the tree until a node's label starts with `prefix` and holds
/// `part`; returns it (Swift's `wait_for_label_like`, `e2e.rs:784`, with
/// the whole node so its frame comes along).
fn wait_for_label_like(app: &mut App, window: &Value, prefix: &str, part: &str) -> Value {
    wait_in_tree(app, window, &format!("{prefix:?}…{part:?}"), |n| {
        node_like(n, prefix, part)
    })
}

/// Selects the region labelled "Region `name` on …" by element; one
/// event is selected after.
fn select_region_by_element(app: &mut App, w: &Value, name: &str, part: &str) -> Value {
    let region = wait_for_label_like(app, w, &format!("Region {name} on "), part);
    app.call("ui.click", json!({"window": w, "element": region["id"]}));
    let sel = selection(app, w);
    assert_eq!(
        sel["events"].as_array().unwrap().len(),
        1,
        "{region}: {sel}"
    );
    sel["events"][0].clone()
}

/// Swift's `crossfades_over_the_channel` (`e2e.rs:4149-4337`, README
/// 277): two overlapping mono regions on one track; hostile calls change
/// nothing and open nothing; a 100 ms Linear crossfade is heard halfway
/// at its middle; Remove Crossfade then the default 10 ms Equal Power is
/// heard at 0.7071 of each side; two undos bring Linear back; Remove
/// Fades on the later region drops the crossfade and says so.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_crossfades_over_the_channel() {
    use core_control::ErrorCode;
    let tmp = temp_home();
    let mut app = App::start(tmp.path(), false);
    let home = app.launched.home.clone();
    // 1. Mono files make one track each (F20): 2 s at 0.25 and at 0.5.
    let (a_file, b_file) = (home.join("a.caf"), home.join("b.caf"));
    audio_file_level(&a_file, 96_000, 0.25, 1);
    audio_file_level(&b_file, 96_000, 0.5, 1);
    let made = app.call("command.run", json!({"id": "file.new"}));
    let w = made["window"].clone();
    wait_in_tree(&mut app, &w, "Track Headers", |n| {
        find_node(n, "Track Headers")
    });
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    let seq = doc["selected_seq"].as_u64().unwrap();
    let r = app.call(
        "command.run",
        json!({"id": "media.import", "params": {"path": a_file, "seq": seq, "tick": 0}, "window": w}),
    );
    assert_eq!(r["undo"], "Import Audio", "{r}");
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    let lanes = doc["lanes"].as_array().unwrap();
    assert_eq!(lanes.len(), 1, "one track for a mono file: {doc}");
    let lane = lanes[0]["id"].as_u64().unwrap();
    // 0.5 s in at 120 BPM: the overlap is 1.5 s.
    let r = app.call(
        "command.run",
        json!({"id": "media.import", "params": {"path": b_file, "seq": seq, "lane": lane, "tick": 15_360}, "window": w}),
    );
    assert_eq!(r["undo"], "Import Audio", "{r}");
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    assert_eq!(doc["lanes"].as_array().unwrap().len(), 1, "{doc}");
    assert_eq!(doc["lanes"][0]["regions"], 2, "{doc}");

    // 2. Each region by its element's frame; `b` ends selected. The click
    // lands on the region's gain band (its top edge, the later region on
    // top), at `at` of its width, as Swift's `select` did: the band
    // selects that region alone (README 277), not the block of both.
    let select = |app: &mut App, name: &str, at: f64| -> (Value, Value) {
        let n = wait_for_label_like(app, &w, &format!("Region {name} on "), "");
        let f = n["frame"].clone();
        let num = |k: &str| f[k].as_f64().unwrap();
        let (x, y) = (num("x") + at * num("width"), num("y") + 2.0);
        app.call("ui.click", json!({"window": w, "point": {"x": x, "y": y}}));
        let sel = selection(app, &w);
        assert_eq!(sel["events"].as_array().unwrap().len(), 1, "{n}: {sel}");
        (sel["events"][0].clone(), sel["lanes"][0]["lane"].clone())
    };
    // `a` 0.2 s in, before `b` starts; `b` 0.2 s before its end, after
    // `a` ends.
    let (a, a_lane) = select(&mut app, "a", 0.1);
    let (b, b_lane) = select(&mut app, "b", 0.9);
    assert_ne!(a, b);
    assert_eq!((a_lane, b_lane.clone()), (json!(lane), json!(lane)));
    let lane = b_lane;

    // 3. Hostile calls change nothing and open nothing.
    let undo = |app: &mut App| {
        app.call("state.get", json!({"target": "document", "window": w}))["undo"].clone()
    };
    let undo0 = undo(&mut app);
    let windows = window_numbers(&mut app);
    for params in [
        json!({"seq": seq, "lane": lane, "event": b, "length_ms": "0"}),
        json!({"seq": seq, "lane": lane, "event": b, "shape": "cubic"}),
        json!({"seq": seq}),
    ] {
        let e = app.call_err(
            "command.run",
            json!({"id": "region.crossfade", "params": params.clone(), "window": w}),
        );
        assert_eq!(e.code, ErrorCode::InvalidParams, "{params}: {e:?}");
    }
    let e = app.call_err(
        "command.run",
        json!({"id": "region.crossfade", "params": {"seq": seq, "lane": lane, "event": a}, "window": w}),
    );
    assert_eq!(e.code, ErrorCode::Failed, "a starts inside nothing: {e:?}");
    // Longer than the 1.5 s overlap: refused, nothing changes.
    let e = app.call_err(
        "command.run",
        json!({"id": "region.crossfade", "params": {"seq": seq, "lane": lane, "event": b, "length_ms": "2000"}, "window": w}),
    );
    assert_eq!(e.code, ErrorCode::Failed, "past the overlap: {e:?}");
    assert_eq!(undo(&mut app), undo0);
    assert_eq!(window_numbers(&mut app), windows, "no sheet or panel");

    // 4. 100 ms, Linear: 4800 frames at 48 kHz, crossing `a`.
    let r = app.call(
        "command.run",
        json!({"id": "region.crossfade", "params": {"seq": seq, "lane": lane, "event": b, "length_ms": "100", "shape": "linear"}, "window": w}),
    );
    assert_eq!(r["undo"], "Crossfade", "{r}");
    app.call(
        "command.run",
        json!({"id": "editors.audio_editor", "window": w}),
    );
    let crossfade = |frames: u64, shape: &str| json!({"frames": frames, "shape": shape, "with": a});
    let s = wait_for_state(&mut app, &w, "audio_editor", |s| {
        s["region"]["event"] == b && s["region"]["crossfade"] == crossfade(4800, "linear")
    });
    assert_eq!(s["boxes"]["crossfade"], "100 ms", "{s}");

    // 5. The bounce, dither off (F18): ratios, not levels, so the strip's
    // gain does not matter.
    let bounce = |app: &mut App, name: &str| -> Vec<i32> {
        let path = home.join(name);
        let r = app.call(
            "command.run",
            json!({"id": "file.bounce", "params": {"path": path, "bits": "16", "rate": 48_000, "dither": false, "range": "selection", "start": 0, "end": 46_080}, "window": w}),
        );
        assert!(
            r["status"].as_str().unwrap_or("").starts_with("wrote "),
            "{r}"
        );
        let (rate, ch, bits, frames, samples) = read_wav16(&path);
        assert_eq!((rate, bits), (48_000, 16), "{r}");
        assert!(frames >= 72_000, "{frames}");
        let ch = usize::from(ch);
        samples.iter().step_by(ch).map(|s| i32::from(*s)).collect()
    };
    let left = bounce(&mut app, "x.wav");
    let s = |f: usize| left[f];
    let (before, mid, after) = (s(12_000), s(26_400), s(40_000));
    assert!(after > before, "b is louder: {before} {after}");
    assert!(
        (2 * mid - (before + after)).abs() <= 6,
        "Linear's midpoint {mid} is halfway between {before} and {after}"
    );

    // 6. Remove Crossfade on the selection, then the default: 10 ms
    // (480 frames), Equal Power, heard at 0.7071 of each side at its middle.
    let r = app.call(
        "command.run",
        json!({"id": "region.remove_crossfade", "window": w}),
    );
    assert_eq!(r["undo"], "Remove Crossfade", "{r}");
    let r = app.call(
        "command.run",
        json!({"id": "region.crossfade", "window": w}),
    );
    assert_eq!(r["undo"], "Crossfade", "{r}");
    wait_for_state(&mut app, &w, "audio_editor", |s| {
        s["region"]["crossfade"] == crossfade(480, "equal_power")
    });
    let left = bounce(&mut app, "y.wav");
    let ep = left[24_240];
    let want = std::f64::consts::FRAC_1_SQRT_2 * f64::from(before + after);
    assert!(
        (f64::from(ep) - want).abs() <= 3.0,
        "Equal Power's midpoint {ep} is 0.7071 × ({before} + {after}) = {want}"
    );
    app.call("command.run", json!({"id": "edit.undo", "window": w}));
    app.call("command.run", json!({"id": "edit.undo", "window": w}));
    wait_for_undo(&mut app, &w, "Crossfade");
    wait_for_state(&mut app, &w, "audio_editor", |s| {
        s["region"]["crossfade"] == crossfade(4800, "linear")
    });

    // 7. Remove Fades on `b` takes its fade in to 0: settle drops the
    // crossfade, and the status says so (F1).
    let (again, _) = select(&mut app, "b", 0.9);
    assert_eq!(again, b);
    let r = app.call(
        "command.run",
        json!({"id": "region.remove_fades", "window": w}),
    );
    let status = r["status"].as_str().unwrap_or("");
    assert!(status.contains("Crossfade removed"), "{r}");
    let s = wait_for_state(&mut app, &w, "audio_editor", |s| {
        s["region"]["event"] == b && s["region"]["crossfade"].is_null()
    });
    assert_eq!(s["region"]["fade_in"]["frames"], 0, "{s}");
    assert_eq!(window_numbers(&mut app), windows, "no sheet or panel");
    app.quit();
}

/// Swift's `edits_a_region_through_the_stub_editor` (`e2e.rs:2054-2178`,
/// README 185-188): with `VIZDAW_EXTERNAL_EDITOR=stub`, which launches
/// nothing, the tone's region opens in the "editor"; the test saves the
/// copy as a sample editor that replaces its file would, and the region
/// plays the edit as one "External Edit" step; a second save in place, on
/// the file the rename put there, lands too; Reload with nothing changed
/// is "unchanged"; hostile calls are refused. The saves are 48 kHz WAV
/// files, which import on every platform.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_edits_a_region_through_the_stub_editor() {
    use core_control::ErrorCode;
    let tmp = temp_home();
    let mut app = App::start_with(tmp.path(), false, &[("VIZDAW_EXTERNAL_EDITOR", "stub")]);
    let home = app.launched.home.clone();
    let tone = home.join("tone.caf");
    audio_file(&tone, 96_000);
    let demo = app.call("command.run", json!({"id": "file.create_demo"}));
    let w = demo["window"].clone();

    // 1. Nothing selected: refused; a relative `app`: refused by type.
    let e = app.call_err(
        "command.run",
        json!({"id": "region.open_external", "window": w}),
    );
    assert_eq!(e.code, ErrorCode::Unavailable, "{e}");
    let e = app.call_err(
        "command.run",
        json!({"id": "region.open_external", "params": {"app": "relative.app"}, "window": w}),
    );
    assert_eq!(e.code, ErrorCode::InvalidParams, "{e}");

    // 2. The tone at bar 1 (the demo's own audio is offline), its region
    // selected by its element.
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    let seq = doc["selected_seq"].as_u64().unwrap();
    let r = app.call(
        "command.run",
        json!({"id": "media.import", "params": {"path": tone, "seq": seq, "tick": 0}, "window": w}),
    );
    assert_eq!(r["undo"], "Import Audio", "{r}");
    select_region_by_element(&mut app, &w, "tone", "gain 0.0 dB");

    // 3. Open: the copy's path, in the scratch package in the home.
    let r = app.call(
        "command.run",
        json!({"id": "region.open_external", "window": w}),
    );
    let status = r["status"].as_str().unwrap_or("").to_string();
    let copy = PathBuf::from(
        status
            .strip_prefix("editing ")
            .unwrap_or_else(|| panic!("{r}")),
    );
    assert!(
        copy.starts_with(&home) && copy.ends_with("Media/Edits/tone edit 1.wav"),
        "{r}"
    );
    assert!(copy.is_file(), "{}", copy.display());
    let r = app.call(
        "command.run",
        json!({"id": "region.reload_external", "window": w}),
    );
    assert_eq!(r["status"], "unchanged", "right after Open: {r}");

    // 4. The editor saves by replacing the file.
    let tmp_copy = copy.with_file_name(".tone edit 1.tmp.wav");
    wav(&tmp_copy, 24_000, 0.5);
    std::fs::rename(&tmp_copy, &copy).unwrap();
    wait_for_undo(&mut app, &w, "External Edit");
    let edited = |m: &Value, frames: u64| {
        m["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["origin"] == "external_edit" && i["frames"] == frames)
    };
    wait_for_state(&mut app, &w, "media", |m| edited(m, 24_000));

    // 5. A second save, in place on the file the rename put there: it
    // lands only if the watch followed the rename.
    let bytes = {
        let t = home.join("short.wav");
        wav(&t, 12_000, 0.25);
        std::fs::read(&t).unwrap()
    };
    {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(&copy)
            .unwrap();
        f.write_all(&bytes).unwrap();
        f.sync_all().unwrap();
    }
    let m = wait_for_state(&mut app, &w, "media", |m| edited(m, 12_000));
    let edits = m["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["origin"] == "external_edit")
        .count();
    assert_eq!(edits, 2, "one import per save: {m}");
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    assert_eq!(doc["undo"], "External Edit", "{doc}");

    // 6. Reload with nothing changed since; an `app` that is no application.
    let r = app.call(
        "command.run",
        json!({"id": "region.reload_external", "window": w}),
    );
    assert_eq!(r["status"], "unchanged", "{r}");
    let e = app.call_err(
        "command.run",
        json!({"id": "region.open_external", "params": {"app": "/Applications/Nope-VizDAW-e2e.app"}, "window": w}),
    );
    assert_eq!(e.code, ErrorCode::Failed, "{e}");
    app.quit();
}

/// The Normalize half of Swift's `regions_normalize_relink_and_trash`
/// (`e2e.rs:812-860`, README 121; Ruling 10), then README 121's fades: a
/// region selected by its element is normalized through the channel (no
/// level names the dialog, nonsense is refused, −1 dBFS gives +11.0 dB);
/// with the playhead 1 s in, Fade In to Cursor, Fade Out from Cursor and
/// Remove Fades each make one step; with the playhead past the region a
/// fade to the cursor is refused.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_regions_normalize_and_fade_to_cursor() {
    use core_control::ErrorCode;
    let tmp = temp_home();
    let mut app = App::start(tmp.path(), false);
    let home = app.launched.home.clone();
    // 1. 2 s of stereo at 0.25 (−12.04 dBFS) at tick 0 of the demo, its
    // region selected by its element.
    let tone = home.join("tone.caf");
    audio_file(&tone, 96_000);
    let demo = app.call("command.run", json!({"id": "file.create_demo"}));
    let w = demo["window"].clone();
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    let seq = doc["selected_seq"].as_u64().unwrap();
    let r = app.call(
        "command.run",
        json!({"id": "media.import", "params": {"path": tone, "seq": seq, "tick": 0}, "window": w}),
    );
    assert_eq!(r["undo"], "Import Audio", "{r}");
    select_region_by_element(&mut app, &w, "tone", "gain 0.0 dB");

    // 2. Normalize: no level names the dialog; nonsense is refused.
    let e = app.call_err(
        "command.run",
        json!({"id": "region.normalize", "window": w}),
    );
    assert_eq!(e.dialog.as_deref(), Some("Normalize"), "{e}");
    for bad in [json!("loud"), json!("nan"), json!("1"), json!(-1)] {
        let e = app.call_err(
            "command.run",
            json!({"id": "region.normalize", "params": {"peak_db": bad}, "window": w}),
        );
        assert_eq!(e.code, ErrorCode::InvalidParams, "{bad}: {e}");
    }

    // 3. −1 dBFS: the answer comes when measuring starts (Ruling 2), so
    // the step is waited for. −1 − (−12.04) = +11.04 dB.
    app.call(
        "command.run",
        json!({"id": "region.normalize", "params": {"peak_db": "-1"}, "window": w}),
    );
    wait_for_undo(&mut app, &w, "Normalize");
    wait_for_label_like(&mut app, &w, "Region tone on ", "gain +11.0 dB");

    // 4. The playhead 1 s in (beat 3 of bar 1 at 120 BPM), typed into
    // the Position field. A bar of just that field, so nothing folds
    // into the overflow button in a small window.
    app.call(
        "command.run",
        json!({"id": "ui.set_transport_bar",
            "params": {"items": "cluster,bar,position_field"}}),
    );
    let type_position = |app: &mut App, from: &str, text: &str| {
        let field = wait_in_tree(app, &w, "the Position field", |t| {
            find_role_value(t, "textfield", "Position", from)
        });
        app.call("ui.click", json!({"window": w, "element": field["id"]}));
        app.call("ui.key", json!({"window": w, "text": text}));
    };
    wait_for_tick(&mut app, &w, 0);
    type_position(&mut app, "1.1.0", "1.3.0\n");
    wait_for_tick(&mut app, &w, 30_720);
    app.call(
        "command.run",
        json!({"id": "editors.audio_editor", "window": w}),
    );
    let fades = |s: &Value| {
        (
            s["region"]["fade_in"]["frames"].as_u64(),
            s["region"]["fade_out"]["frames"].as_u64(),
        )
    };
    wait_for_state(&mut app, &w, "audio_editor", |s| {
        fades(s) == (Some(0), Some(0))
    });
    let run = |app: &mut App, id: &str| {
        app.call("command.run", json!({"id": id, "window": w}));
    };
    run(&mut app, "region.fade_in_to_cursor");
    wait_for_undo(&mut app, &w, "Fade In to Cursor");
    wait_for_state(&mut app, &w, "audio_editor", |s| {
        fades(s) == (Some(48_000), Some(0))
    });
    run(&mut app, "region.fade_out_from_cursor");
    wait_for_undo(&mut app, &w, "Fade Out from Cursor");
    wait_for_state(&mut app, &w, "audio_editor", |s| {
        fades(s) == (Some(48_000), Some(48_000))
    });
    run(&mut app, "region.remove_fades");
    wait_for_undo(&mut app, &w, "Remove Fades");
    wait_for_state(&mut app, &w, "audio_editor", |s| {
        fades(s) == (Some(0), Some(0))
    });

    // 5. The playhead at bar 3, past the 2 s region: refused, nothing
    // changes.
    type_position(&mut app, "1.3.0", "3\n");
    wait_for_tick(&mut app, &w, 2 * 61_440);
    let e = app.call_err(
        "command.run",
        json!({"id": "region.fade_out_from_cursor", "window": w}),
    );
    assert!(
        e.message
            .contains("the cursor is not inside a selected audio region"),
        "{e:?}"
    );
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    assert_eq!(doc["undo"], "Remove Fades", "{doc}");
    app.quit();
}

// ---- Slice 10h: takes, the track's routing and Make Mine. The header
// menu and the routing pickers are found inside the "Track Headers"
// group by role: "Takes", "Make Mine" and take names also name other
// controls (the Linux menu bar's Track menu, the header's own label).

/// The ID of the tree's button labelled exactly `label` (Swift's
/// `button_labelled`, `e2e.rs:4866`; GPUI's role is `button`).
fn button_labelled(nodes: &Value, label: &str) -> Option<Value> {
    find_role(nodes, "button", label).map(|n| n["id"].clone())
}

/// The `menuitem` labelled `label` inside the "Track Headers" group: the
/// open header menu's rows and its pickers' lists are drawn there.
fn header_menu_item(nodes: &Value, label: &str) -> Option<Value> {
    let group = find_node(nodes, "Track Headers")?;
    let path = path_of(&group)?.to_owned();
    let inside: Vec<Value> = nodes
        .as_array()?
        .iter()
        .filter(|n| under(n, &path))
        .cloned()
        .collect();
    find_role(&Value::Array(inside), "menuitem", label)
}

/// Clicks the header menu's (or open picker's) item `label` in window `w`.
fn click_header_item(app: &mut App, w: &Value, label: &str) {
    let item = wait_in_tree(app, w, label, |n| header_menu_item(n, label));
    app.call("ui.click", json!({"window": w, "element": item["id"]}));
}

/// Right-clicks the header row whose label starts with `prefix`, then
/// waits for its menu ("Takes" is its first row).
fn open_header_menu(app: &mut App, w: &Value, prefix: &str) {
    let (row, _) = wait_in_tree(app, w, prefix, |n| labelled_like(n, prefix));
    app.call(
        "ui.click",
        json!({"window": w, "element": row, "button": "right"}),
    );
    wait_in_tree(app, w, "the header menu", |n| header_menu_item(n, "Takes"));
}

/// Swift's `takes_and_layered_midi_loop_over_the_channel`
/// (`e2e.rs:4888-5083`, README 326–331) step for step: a new file records
/// in Overdub; a MIDI loop run layers its passes onto the one take and
/// one Undo removes them; with MIDI passes as takes on, the passes make
/// takes, which `track.choose_take`, `track.rename_take` and
/// `track.delete_take` choose, rename and delete, each one undo step.
/// Then the header menu: Takes › Take 3 plays it, and Takes › Rename…
/// shows no sheet under the channel (Ruling 3), so the rename is the
/// channel's. The offline device: no audio hardware, no permission
/// prompt.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_takes_and_layered_midi_loop_over_the_channel() {
    use core_engine::fixtures::{Builder, Q};
    use core_model::command::{Command, LaneCmd, SequenceCmd};
    use core_model::lane::LaneInput;
    use core_model::sequence::SeqLength;
    use core_model::tempo::{Bpm, TempoMap, TempoPoint};
    use core_model::time::Tick;
    let home = temp_home();
    let mut app = App::start(home.path(), false);
    // Four bars at 120 BPM (eight seconds a pass): "Keys" takes MIDI from
    // port "Keys" on the built-in synth, with two notes in Take 1.
    let mut b = Builder::new();
    let synth = b.dest("Synth", "builtin:synth", 0).unwrap();
    let (seq, keys) = b.sequence("Take", "Keys", Some(synth)).unwrap();
    b.notes(
        seq,
        keys,
        &[(0, 60, 0x8000, Q / 2), (8 * Q, 64, 0x8000, Q / 2)],
    )
    .unwrap();
    b.run(Command::Lane(LaneCmd::SetInput {
        seq,
        lane: keys,
        input: Some(LaneInput::Midi {
            port: Some("Keys".into()),
            channel: None,
        }),
    }))
    .unwrap();
    b.run(Command::Sequence(SequenceCmd::SetTempo {
        seq,
        tempo: TempoMap::new(vec![TempoPoint::hold(Tick(0), Bpm::whole(120))]).unwrap(),
    }))
    .unwrap();
    b.run(Command::Sequence(SequenceCmd::SetLength {
        seq,
        length: SeqLength::Locked(Tick(16 * Q)),
    }))
    .unwrap();
    let path = home.path().join("Takes.vizdaw");
    core_model::file::save(&b.finish(), &path).unwrap();
    let w = app.call("app.open", json!({"path": path}))["window"].clone();
    app.wait(&w, json!({"condition": "documents_at_least", "count": 1}));
    let lane = lane_named(&mut app, &w, "Keys");
    // Two notes, each in a whole-bar region.
    assert_eq!(
        (&lane["takes"], &lane["events"], &lane["midi_regions"]),
        (&json!(1), &json!(2), &json!(2))
    );
    let keys_id = lane["id"].clone();
    let windows = window_numbers(&mut app);

    // The bar's switch reads Overdub in a new file, and a click flips it
    // (the record spec exists only while recording, so the label is what
    // shows the idle mode).
    let wait_button = |app: &mut App, label: &str| -> Value {
        wait_in_tree(app, &w, label, |n| button_labelled(n, label))
    };
    let mode = wait_button(&mut app, "Record mode: Overdub");
    app.call("ui.click", json!({"window": w, "element": mode}));
    let back = wait_button(&mut app, "Record mode: Replace");
    app.call("ui.click", json!({"window": w, "element": back}));
    wait_button(&mut app, "Record mode: Overdub");
    let record = |app: &mut App| app.call("state.get", json!({"target": "record", "window": w}));

    // One note in pass `n` (counted from 1): a note-on a little way in,
    // a note-off a little later, both inside that pass.
    let note = |app: &mut App, n: u64, pitch: &str| {
        wait_for_record(app, &w, |r| r["pass"].as_u64() >= Some(n));
        let r = record(app);
        let at = r["pass_start_file_frame"].as_u64().unwrap();
        wait_for_record(app, &w, |r| r["frames"].as_u64() >= Some(at + 2_400));
        app.call(
            "command.run",
            json!({"id": "midi.inject", "params": {"port": "Keys", "bytes": format!("90 {pitch} 64")}, "window": w}),
        );
        wait_for_record(app, &w, |r| r["frames"].as_u64() >= Some(at + 9_600));
        app.call(
            "command.run",
            json!({"id": "midi.inject", "params": {"port": "Keys", "bytes": format!("80 {pitch} 00")}, "window": w}),
        );
        // Half a second in: a pass cut short before it is heard makes no take.
        wait_for_record(app, &w, |r| r["frames"].as_u64() >= Some(at + 30_000));
    };
    let loop_run = |app: &mut App, as_takes: bool| {
        app.call(
            "command.run",
            json!({"id": "transport.return_to_start", "window": w}),
        );
        wait_for_tick(app, &w, 0);
        app.call(
            "command.run",
            json!({"id": "transport.record", "window": w}),
        );
        // The defaults: Overdub, and MIDI passes layered unless asked.
        let r = wait_for_record(app, &w, |r| r["spec"].is_object());
        assert_eq!(
            (
                r["spec"]["replace"].clone(),
                r["spec"]["passes_as_takes"].clone()
            ),
            (json!(false), json!(as_takes)),
            "{r}"
        );
        note(app, 1, "3e");
        note(app, 2, "40");
        app.call(
            "command.run",
            json!({"id": "transport.record", "window": w}),
        );
        wait_for_record(app, &w, |r| r["recording"] == false);
        wait_for_undo(app, &w, "Record");
    };

    // Layering: two passes, one note each, on the one take; one Undo.
    app.call(
        "command.run",
        json!({"id": "transport.arm_previous", "window": w}),
    );
    assert_eq!(lane_named(&mut app, &w, "Keys")["arm"], true);
    app.call(
        "command.run",
        json!({"id": "record.set", "params": {"loop": true, "pre_roll": 0}, "window": w}),
    );
    loop_run(&mut app, false);
    let lane = lane_named(&mut app, &w, "Keys");
    // Four notes in the two regions (the merge grows one).
    assert_eq!(
        (&lane["takes"], &lane["events"], &lane["midi_regions"]),
        (&json!(1), &json!(4), &json!(2)),
        "{lane}"
    );
    app.call("command.run", json!({"id": "edit.undo", "window": w}));
    assert_eq!(lane_named(&mut app, &w, "Keys")["events"], 2);

    // Takes: with MIDI passes as takes on, two passes make Take 2 and 3.
    app.call(
        "command.run",
        json!({"id": "record.set", "params": {"passes_as_takes": true}, "window": w}),
    );
    loop_run(&mut app, true);
    let lane = lane_named(&mut app, &w, "Keys");
    assert_eq!(
        (lane["takes"].clone(), lane["active_take"].clone()),
        (json!(3), json!("Take 3")),
        "{lane}"
    );
    let take = |lane: &Value, name: &str| -> Value {
        lane["take_list"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == name)
            .unwrap_or_else(|| panic!("no take {name} in {lane}"))["id"]
            .clone()
    };
    let (t1, t3) = (take(&lane, "Take 1"), take(&lane, "Take 3"));
    let r = app.call(
        "command.run",
        json!({"id": "track.choose_take", "params": {"lane": keys_id, "take": t1}, "window": w}),
    );
    assert_eq!(r["status"], "Take 1", "{r}");
    assert_eq!(r["undo"], "Set Active Take", "{r}");
    // Take 1's two notes.
    assert_eq!(lane_named(&mut app, &w, "Keys")["events"], 2);
    let r = app.call(
        "command.run",
        json!({"id": "track.rename_take", "params": {"lane": keys_id, "take": t1, "name": "Verse"}, "window": w}),
    );
    assert_eq!(r["status"], "Verse", "{r}");
    app.call(
        "command.run",
        json!({"id": "track.delete_take", "params": {"lane": keys_id, "take": t3}, "window": w}),
    );
    assert_eq!(lane_named(&mut app, &w, "Keys")["takes"], 2);
    app.call("command.run", json!({"id": "edit.undo", "window": w}));
    assert_eq!(lane_named(&mut app, &w, "Keys")["takes"], 3);
    let e = app.call_err(
        "command.run",
        json!({"id": "track.delete_take", "params": {"lane": keys_id, "take": 999_999}, "window": w}),
    );
    assert_eq!(e.code, core_control::ErrorCode::UnknownId, "{e:?}");

    // The header menu: Takes › Take 3 plays it, one undo step.
    open_header_menu(&mut app, &w, "Instrument track, Keys");
    click_header_item(&mut app, &w, "Takes");
    click_header_item(&mut app, &w, "Take 3");
    wait_for_state(&mut app, &w, "document", |d| {
        d["lanes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["name"] == "Keys" && l["active_take"] == "Take 3")
    });
    wait_for_undo(&mut app, &w, "Set Active Take");

    // Takes › Rename “Take 3”…: under the channel no sheet shows and
    // nothing is renamed (Ruling 3; `rename_take::show`); the channel's
    // `track.rename_take` takes the name instead.
    open_header_menu(&mut app, &w, "Instrument track, Keys");
    click_header_item(&mut app, &w, "Takes");
    click_header_item(&mut app, &w, "Rename \u{201C}Take 3\u{201D}\u{2026}");
    wait_in_tree(&mut app, &w, "the closed header menu", |n| {
        header_menu_item(n, "Takes").is_none().then_some(())
    });
    let tree = app.call("ui.tree", json!({"window": w}));
    assert!(
        find_role_value(&tree["nodes"], "textfield", "Take name", "Take 3").is_none()
            && !tree["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|n| n["role"] == "sheet"),
        "no Rename Take sheet under the channel: {tree}"
    );
    let lane = lane_named(&mut app, &w, "Keys");
    let t3 = take(&lane, "Take 3");
    let r = app.call(
        "command.run",
        json!({"id": "track.rename_take", "params": {"lane": keys_id, "take": t3, "name": "Chorus"}, "window": w}),
    );
    assert_eq!(r["status"], "Chorus", "{r}");
    wait_for_undo(&mut app, &w, "Rename Take");
    let lane = lane_named(&mut app, &w, "Keys");
    assert_eq!(take(&lane, "Chorus"), t3, "{lane}");
    assert_eq!(lane["active_take"], "Chorus", "{lane}");

    // No leftover sheet or menu window.
    assert_eq!(window_numbers(&mut app), windows);
    app.quit();
}

/// The track's routing and Make Mine over the channel and the header
/// (Ruling 13: new; Swift spread these over `tracks_the_fake_synth`,
/// `release_fixes_over_the_channel` and the Co-Producer tests): an audio
/// track's output by command and by its picker; a MIDI track's MPE by
/// command and by its input picker, and a destination's MPE; input
/// effects; Track Synth (README 140); Make Mine on a track marked in the
/// saved file (README 350), by command, Undo and the header menu.
/// `mixer.make_mine` on a marked strip is left to the app and GPUI tests:
/// a strip cannot be marked through the saved `Document`.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_track_routing_and_make_mine_over_the_channel() {
    use core_control::ErrorCode;
    use core_engine::fixtures::Builder;
    use core_model::command::{Command, LaneCmd, RoutingCmd, SequenceCmd};
    use core_model::document::{Document, DocumentRepr};
    use core_model::ids::AnyId;
    use core_model::lane::{InputChannels, LaneInput, MonitorMode};
    use core_model::tempo::{Bpm, TempoMap, TempoPoint};
    use core_model::time::Tick;
    let home = temp_home();
    let mut app = App::start_with(home.path(), false, &[("VIZDAW_FAKE_SYNTH", "25")]);
    // One sequence at 120 BPM with outputs "Audio 1" and "Audio 2": "Mic"
    // (audio, on Audio 1), "Keys" (the built-in synth, MIDI from port
    // "Keys"), "Part" (armed, on the external "Fake Synth") and "Pad
    // (Co-Producer)" (the built-in synth, marked).
    let mut b = Builder::new();
    let synth = b.dest("Synth", "builtin:synth", 0).unwrap();
    let fake = b.dest("Fake Synth", "Fake Synth", 0).unwrap();
    let (seq, mic) = b.sequence("Track", "Mic", None).unwrap();
    let keys = b.lane(seq, "Keys", Some(synth)).unwrap();
    let part = b.lane(seq, "Part", Some(fake)).unwrap();
    let pad = b.lane(seq, "Pad (Co-Producer)", Some(synth)).unwrap();
    let mut outputs = Vec::new();
    for (name, reference) in [("Audio 1", "audio:1-2"), ("Audio 2", "audio:3-4")] {
        let r = b
            .run(Command::Routing(RoutingCmd::AddOutput {
                name: name.into(),
                reference: reference.into(),
            }))
            .unwrap();
        outputs.push(
            r.created
                .iter()
                .find_map(|id| match id {
                    AnyId::Output(o) => Some(*o),
                    _ => None,
                })
                .unwrap(),
        );
    }
    for c in [
        LaneCmd::SetOutput {
            seq,
            lane: mic,
            output: Some(outputs[0]),
        },
        // An audio input keeps Mic an audio track with no output
        // (`track_kind`); heard never.
        LaneCmd::SetInput {
            seq,
            lane: mic,
            input: Some(LaneInput::Audio {
                channels: InputChannels::Mono(0),
                return_of: None,
            }),
        },
        LaneCmd::SetMonitor {
            seq,
            lane: mic,
            monitor: MonitorMode::Off,
        },
        LaneCmd::SetInput {
            seq,
            lane: keys,
            input: Some(LaneInput::Midi {
                port: Some("Keys".into()),
                channel: None,
            }),
        },
        // Armed, so Track Synth disarming it is seen.
        LaneCmd::SetFlags {
            seq,
            lane: part,
            mute: None,
            solo: None,
            arm: Some(true),
        },
    ] {
        b.run(Command::Lane(c)).unwrap();
    }
    b.run(Command::Sequence(SequenceCmd::SetTempo {
        seq,
        tempo: TempoMap::new(vec![TempoPoint::hold(Tick(0), Bpm::whole(120))]).unwrap(),
    }))
    .unwrap();
    // Co-Producer's mark, as its socket (not ported) would leave it.
    let mut repr = DocumentRepr::from(b.finish());
    for s in repr.sequences.iter_mut() {
        for l in s.lanes.iter_mut() {
            if l.id == pad {
                l.co_producer = true;
            }
        }
    }
    let path = home.path().join("Routing.vizdaw");
    core_model::file::save(&Document::from_parts(repr).unwrap(), &path).unwrap();
    let w = app.call("app.open", json!({"path": path}))["window"].clone();
    app.wait(&w, json!({"condition": "documents_at_least", "count": 1}));
    wait_in_tree(&mut app, &w, "Track Headers", |n| {
        find_node(n, "Track Headers")
    });
    let windows = window_numbers(&mut app);
    let (seq, mic, keys, part, pad, fake) = (seq.0, mic.0, keys.0, part.0, pad.0, fake.0);
    let (out1, out2) = (outputs[0].0, outputs[1].0);
    let run = |app: &mut App, id: &str, params: Value| run_in(app, &w, id, params);
    let fail = |app: &mut App, id: &str, params: Value| {
        app.call_err(
            "command.run",
            json!({"id": id, "params": params, "window": w}),
        )
    };
    assert_eq!(lane_named(&mut app, &w, "Mic")["audio_out"], out1);

    // 1. Output: Audio 2, none, an unknown path, a MIDI track; then the
    // picker.
    let r = run(
        &mut app,
        "lane.set_output",
        json!({"seq": seq, "lane": mic, "output": out2}),
    );
    assert_eq!(
        (r["status"].clone(), r["undo"].clone()),
        (json!("Audio 2"), json!("Set Track Output")),
        "{r}"
    );
    assert_eq!(lane_named(&mut app, &w, "Mic")["audio_out"], out2);
    let r = run(
        &mut app,
        "lane.set_output",
        json!({"seq": seq, "lane": mic, "output": null}),
    );
    assert_eq!(r["status"], "No Output", "{r}");
    assert_eq!(lane_named(&mut app, &w, "Mic")["audio_out"], Value::Null);
    let e = fail(
        &mut app,
        "lane.set_output",
        json!({"seq": seq, "lane": mic, "output": 999_999}),
    );
    assert_eq!(e.code, ErrorCode::UnknownId, "{e:?}");
    let e = fail(
        &mut app,
        "lane.set_output",
        json!({"seq": seq, "lane": keys, "output": out1}),
    );
    assert_eq!(
        (e.code, e.message.as_str()),
        (ErrorCode::Failed, "Only an audio track has an output."),
        "{e:?}"
    );
    let picker = wait_in_tree(&mut app, &w, "Output of Mic", |n| {
        find_role(n, "menu", "Output of Mic")
    });
    app.call("ui.click", json!({"window": w, "element": picker["id"]}));
    click_header_item(&mut app, &w, "Audio 1");
    wait_for_state(&mut app, &w, "document", |d| {
        d["lanes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["name"] == "Mic" && l["audio_out"] == out1)
    });

    // 2. MPE: Keys' lower zone, a member count out of range, the input
    // picker's Upper Zone, and the destination's.
    let r = run(
        &mut app,
        "lane.set_mpe",
        json!({"seq": seq, "lane": keys, "zone": "lower"}),
    );
    assert_eq!(r["undo"], "Set Track MPE", "{r}");
    assert_eq!(lane_named(&mut app, &w, "Keys")["mpe"]["zone"], "lower");
    let e = fail(
        &mut app,
        "lane.set_mpe",
        json!({"seq": seq, "lane": keys, "zone": "lower", "members": 16}),
    );
    assert_eq!(e.code, ErrorCode::InvalidParams, "{e:?}");
    let input = wait_in_tree(&mut app, &w, "Input of Keys", |n| {
        find_role(n, "menu", "Input of Keys")
    });
    app.call("ui.click", json!({"window": w, "element": input["id"]}));
    click_header_item(&mut app, &w, "Upper Zone");
    wait_for_state(&mut app, &w, "document", |d| {
        d["lanes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["name"] == "Keys" && l["mpe"]["zone"] == "upper")
    });
    run(
        &mut app,
        "destination.set_mpe",
        json!({"dest": fake, "zone": "lower"}),
    );
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    let dest = doc["destinations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["id"] == fake)
        .unwrap_or_else(|| panic!("no Fake Synth in {doc}"))
        .clone();
    assert_eq!(dest["mpe"]["zone"], "lower", "{dest}");

    // 3. Input effects: one Transpose, text that is no chain, then none.
    let r = run(
        &mut app,
        "lane.set_input_fx",
        json!({"seq": seq, "lane": keys, "chain": "[{\"kind\": {\"transpose\": {\"semitones\": 12}}}]"}),
    );
    assert_eq!(r["undo"], "Set Input Effects", "{r}");
    assert_eq!(
        lane_named(&mut app, &w, "Keys")["input_fx"],
        json!([{"kind": {"transpose": {"semitones": 12}}}])
    );
    let e = fail(
        &mut app,
        "lane.set_input_fx",
        json!({"seq": seq, "lane": keys, "chain": "["}),
    );
    assert_eq!(e.code, ErrorCode::InvalidParams, "{e:?}");
    run(
        &mut app,
        "lane.set_input_fx",
        json!({"seq": seq, "lane": keys, "chain": "[]"}),
    );
    assert_eq!(lane_named(&mut app, &w, "Keys")["input_fx"], json!([]));

    // 4. Track Synth (README 140): Part's synth on input 3.
    let r = run(
        &mut app,
        "lane.track_synth",
        json!({"seq": seq, "lane": part, "channel": 3}),
    );
    assert_eq!(r["undo"], "Track Synth", "{r}");
    let rec = lane_named(&mut app, &w, "Fake Synth audio");
    assert_eq!(
        rec["input"],
        json!({"kind": "audio", "channel": 3, "stereo": false, "return_of": fake}),
        "{rec}"
    );
    assert_eq!(lane_named(&mut app, &w, "Part")["arm"], false);
    let e = fail(
        &mut app,
        "lane.track_synth",
        json!({"seq": seq, "lane": part, "channel": 257}),
    );
    assert_eq!(e.code, ErrorCode::InvalidParams, "{e:?}");

    // 5. Make Mine (README 350): by command, undone, a strip that is
    // text, then the header menu.
    let r = run(&mut app, "track.make_mine", json!({"lane": pad}));
    assert_eq!(r["undo"], "Make Mine", "{r}");
    let mine = lane_named(&mut app, &w, "Pad");
    assert_eq!(mine["co_producer"], false, "{mine}");
    run(&mut app, "edit.undo", json!({}));
    let theirs = lane_named(&mut app, &w, "Pad (Co-Producer)");
    assert_eq!(theirs["co_producer"], true, "{theirs}");
    let e = fail(&mut app, "mixer.make_mine", json!({"strip": "x"}));
    assert_eq!(e.code, ErrorCode::InvalidParams, "{e:?}");
    open_header_menu(&mut app, &w, "Instrument track, Pad (Co-Producer)");
    click_header_item(&mut app, &w, "Make Mine");
    wait_for_undo(&mut app, &w, "Make Mine");
    let mine = lane_named(&mut app, &w, "Pad");
    assert_eq!(mine["co_producer"], false, "{mine}");

    // 6. No leftover sheet, menu or picker window.
    assert_eq!(window_numbers(&mut app), windows);
    app.quit();
}

/// Swift's `tracks_the_fake_synth` (`e2e.rs:1207-1352`, README 140-142)
/// step for step: Track Synth sets up the return track in one undo step,
/// Measure finds the Fake Synth's 25 ms with the transport stopped, and one
/// Replace pass lands its clicks within 48 frames of the notes that played
/// them in the saved CAF. The offline device: no hardware.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_tracks_the_fake_synth() {
    use core_engine::fixtures::{Builder, Q};
    use core_model::command::{Command, LaneCmd, RoutingCmd, SequenceCmd};
    use core_model::event::EventBody;
    use core_model::sequence::SeqLength;
    use core_model::time::Tick;
    let home = temp_home();
    let mut app = App::start_with(home.path(), false, &[("VIZDAW_FAKE_SYNTH", "25")]);
    // Two bars at 120 BPM: "Part" plays "Fake Synth" at beats 1, 2 and 3.
    let mut b = Builder::new();
    let synth = b.dest("Fake Synth", "Fake Synth", 0).unwrap();
    let (seq, part) = b.sequence("Track", "Part", Some(synth)).unwrap();
    b.notes(
        seq,
        part,
        &[
            (Q, 60, 0x8000, Q / 2),
            (2 * Q, 62, 0x8000, Q / 2),
            (3 * Q, 64, 0x8000, Q / 2),
        ],
    )
    .unwrap();
    // Armed, so Track Synth disarming it is seen (pre-flight M13).
    b.run(Command::Lane(LaneCmd::SetFlags {
        seq,
        lane: part,
        mute: None,
        solo: None,
        arm: Some(true),
    }))
    .unwrap();
    b.run(Command::Routing(RoutingCmd::AddOutput {
        name: "Audio 1".into(),
        reference: "audio:1-2".into(),
    }))
    .unwrap();
    b.run(Command::Sequence(SequenceCmd::SetLength {
        seq,
        length: SeqLength::Locked(Tick(8 * Q)),
    }))
    .unwrap();
    let path = home.path().join("Synth.vizdaw");
    core_model::file::save(&b.finish(), &path).unwrap();
    let w = app.call("app.open", json!({"path": path}))["window"].clone();
    app.wait(&w, json!({"condition": "documents_at_least", "count": 1}));
    let windows = window_numbers(&mut app);
    assert_eq!(lane_named(&mut app, &w, "Part")["arm"], true);

    // Step 140: Track Synth on input 3.
    let r = app.call(
        "command.run",
        json!({"id": "lane.track_synth", "params": {"seq": seq.0, "lane": part.0, "channel": 3}, "window": w}),
    );
    assert_eq!(r["undo"], "Track Synth", "{r}");
    let rec = lane_named(&mut app, &w, "Fake Synth audio");
    assert_eq!(rec["arm"], true, "{rec}");
    assert_eq!(
        rec["input"],
        json!({"kind": "audio", "channel": 3, "stereo": false, "return_of": synth.0})
    );
    assert_eq!(lane_named(&mut app, &w, "Part")["arm"], false);

    // Step 141: Measure. The offline measurement is exact (1200 frames),
    // so 0.25 ms leaves the alignment check below to catch its own error.
    let m = app.call(
        "command.run",
        json!({"id": "destination.measure_return", "params": {"dest": synth.0}, "window": w}),
    );
    let ms = m["return_latency_ms"].as_f64().unwrap();
    assert!((ms - 25.0).abs() <= 0.25, "{m}");
    assert_eq!(m["onsets"], 5, "{m}");
    // A destination the document lacks is not external.
    let e = app.call_err(
        "command.run",
        json!({"id": "destination.measure_return", "params": {"dest": 999_999}, "window": w}),
    );
    assert_eq!(e.code, core_control::ErrorCode::InvalidParams, "{e}");

    // Step 142: one pass to the end of the sequence.
    app.call(
        "command.run",
        json!({"id": "record.set", "params": {"replace": true, "loop": false, "pre_roll": 0}, "window": w}),
    );
    app.call(
        "command.run",
        json!({"id": "transport.record", "window": w}),
    );
    wait_for_record(&mut app, &w, |r| r["recording"] == true);
    wait_for_record(&mut app, &w, |r| r["recording"] == false);
    wait_for_undo(&mut app, &w, "Record");
    app.call("command.run", json!({"id": "file.save", "window": w}));

    // Where each click landed against the note that played it: a sample
    // above 0.3 after at least 5 ms at or below it, at 24 000 frames a beat.
    let doc = core_model::file::load(&path).unwrap();
    let s = doc.sequence(seq).unwrap();
    let lane = s
        .lanes
        .iter()
        .find(|l| l.name == "Fake Synth audio")
        .unwrap();
    let (tick, media, offset) = lane
        .active()
        .unwrap()
        .events
        .values()
        .find_map(|e| match e.body {
            EventBody::AudioRegion {
                media,
                source_offset,
                ..
            } => Some((e.tick.0, media, source_offset)),
            _ => None,
        })
        .expect("a recorded region");
    let item = doc.media().get(&media).unwrap();
    let reader = core_media::caf::CafReader::open(&path.join(&item.path)).unwrap();
    let info = reader.info().clone();
    assert_eq!(info.channels, 1);
    assert_eq!(info.sample_rate, 48_000);
    let mut data = vec![0.0f32; info.frames as usize];
    reader.read(0, &mut data, &mut Vec::new()).unwrap();
    let clicks: Vec<i64> = core_engine::fixtures::clicks(&data, offset as usize, 0.3, 240)
        .into_iter()
        .map(|k| tick * 24_000 / Q + k as i64)
        .collect();
    assert_eq!(clicks.len(), 3, "{clicks:?}");
    for (at, note) in clicks.iter().zip([24_000i64, 48_000, 72_000]) {
        assert!(
            (at - note).abs() <= 48,
            "a click landed at frame {at}, its note at {note}"
        );
    }
    assert_eq!(window_numbers(&mut app), windows);
    app.quit();
}

/// The Destination commands and the header's sheet items over the channel
/// (Ruling 15: new; Swift spread these over its model tests): add and edit
/// a MIDI destination, its return latency, its sound, the header menu's
/// Track Synth… and New MIDI Destination… under the channel (README 157),
/// and Measure with no track recording the return.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_destinations_over_the_channel() {
    use core_control::ErrorCode;
    use core_engine::fixtures::Builder;
    let home = temp_home();
    let mut app = App::start_with(home.path(), false, &[("VIZDAW_FAKE_SYNTH", "25")]);
    // "Keys" on the built-in "Synth", "Part" on the external "Fake Synth".
    let mut b = Builder::new();
    let synth = b.dest("Synth", "builtin:synth", 0).unwrap();
    let fake = b.dest("Fake Synth", "Fake Synth", 0).unwrap();
    let (seq, _keys) = b.sequence("Track", "Keys", Some(synth)).unwrap();
    b.lane(seq, "Part", Some(fake)).unwrap();
    let path = home.path().join("Destinations.vizdaw");
    core_model::file::save(&b.finish(), &path).unwrap();
    let w = app.call("app.open", json!({"path": path}))["window"].clone();
    app.wait(&w, json!({"condition": "documents_at_least", "count": 1}));
    wait_in_tree(&mut app, &w, "Track Headers", |n| {
        find_node(n, "Track Headers")
    });
    let windows = window_numbers(&mut app);
    let (synth, fake) = (synth.0, fake.0);
    let run = |app: &mut App, id: &str, params: Value| run_in(app, &w, id, params);
    let fail = |app: &mut App, id: &str, params: Value| {
        app.call_err(
            "command.run",
            json!({"id": id, "params": params, "window": w}),
        )
    };
    let dest_named = |app: &mut App, name: &str| -> Option<Value> {
        let doc = app.call("state.get", json!({"target": "document", "window": w}));
        doc["destinations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["name"] == name)
            .cloned()
    };

    // 1. Add and edit.
    let r = run(
        &mut app,
        "destination.add_midi",
        json!({"name": " Second ", "port": "Fake Synth", "channel": 2}),
    );
    assert_eq!(r["undo"], "Add Destination", "{r}");
    let second = dest_named(&mut app, "Second").expect("a destination named Second");
    let e = fail(
        &mut app,
        "destination.add_midi",
        json!({"name": "Lost", "port": "Nowhere", "channel": 1}),
    );
    assert_eq!(e.code, ErrorCode::Failed, "{e:?}");
    let r = run(
        &mut app,
        "destination.edit_midi",
        json!({"dest": second["id"], "name": "Third", "port": "Fake Synth", "channel": 3}),
    );
    assert_eq!(r["undo"], "Edit Destination", "{r}");
    assert!(dest_named(&mut app, "Third").is_some());
    assert!(dest_named(&mut app, "Second").is_none());
    let e = fail(
        &mut app,
        "destination.edit_midi",
        json!({"dest": second["id"], "name": "Third", "port": "Fake Synth", "channel": 17}),
    );
    assert_eq!(e.code, ErrorCode::InvalidParams, "{e:?}");

    // 2. Latency.
    let r = run(
        &mut app,
        "destination.set_return_latency",
        json!({"dest": fake, "ms": "6.5"}),
    );
    assert_eq!(r["undo"], "Set Return Latency", "{r}");
    let d = dest_named(&mut app, "Fake Synth").unwrap();
    assert_eq!(d["return_latency_ms"].as_f64(), Some(6.5), "{r} {d}");
    for params in [
        json!({"dest": fake, "ms": "501"}),
        json!({"dest": synth, "ms": "6.5"}),
    ] {
        let e = fail(&mut app, "destination.set_return_latency", params);
        assert_eq!(e.code, ErrorCode::InvalidParams, "{e:?}");
    }

    // 3. Sound.
    let r = run(
        &mut app,
        "destination.set_sound",
        json!({"dest": synth, "sound": "drums"}),
    );
    assert_eq!(r["status"], "Drums", "{r}");
    let d = dest_named(&mut app, "Synth").unwrap();
    assert_eq!(d["sound"], "drums", "{d}");
    let e = fail(
        &mut app,
        "destination.set_sound",
        json!({"dest": fake, "sound": "drums"}),
    );
    assert_eq!(
        (e.code, e.message.as_str()),
        (ErrorCode::Failed, "Only a Built-in Synth has these sounds."),
        "{e:?}"
    );

    // 4. The header under the channel: no sheet, a status.
    for (item, status) in [
        (
            "Track Synth…",
            "Track Synth opens a sheet: use lane.track_synth over the control channel.",
        ),
        (
            "New MIDI Destination…",
            "New MIDI Destination opens a sheet: use destination.add_midi over the control channel.",
        ),
    ] {
        open_header_menu(&mut app, &w, "MIDI track, Part");
        click_header_item(&mut app, &w, item);
        wait_for_editor(&mut app, &w, item, |e| e["status"] == status);
        assert_eq!(window_numbers(&mut app), windows, "{item} opened a window");
    }

    // 5. Measure with no track recording its return.
    let e = fail(
        &mut app,
        "destination.measure_return",
        json!({"dest": fake}),
    );
    assert_eq!(e.code, ErrorCode::Failed, "{e:?}");
    assert!(e.message.contains("Track Synth first"), "{e:?}");

    assert_eq!(window_numbers(&mut app), windows);
    app.quit();
}

/// The item named `name` in `state.get media`, if any.
fn media_item(app: &mut App, w: &Value, name: &str) -> Option<Value> {
    let m = app.call("state.get", json!({"target": "media", "window": w}));
    m["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["name"] == name)
        .cloned()
}

/// The Media Pool and Song Notes over the channel (slice 10j, Ruling 11):
/// the pool's items and uses, `media.rename`'s refusals, the pool window
/// opened once, its Select Unused and Compact buttons, `media.compact`
/// with the trash on Save, `window.song_notes` answering the notes path
/// without a window, and the pool closing with its document.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_media_pool_and_song_notes_over_the_channel() {
    use core_control::ErrorCode;
    let tmp = temp_home();
    let trash = tmp.path().join("Trash");
    let trash_env = trash.to_string_lossy().into_owned();
    let mut app = App::start_with(tmp.path(), false, &[("VIZDAW_TRASH_DIR", &trash_env)]);
    let home = app.launched.home.clone();

    // 1. The pool: the tone is placed, the extra file goes into the pool
    // only.
    let tone = home.join("tone.caf");
    audio_file(&tone, 96_000);
    let extra = home.join("extra.caf");
    audio_file(&extra, 4_800);
    let demo = app.call("command.run", json!({"id": "file.create_demo"}));
    let w = demo["window"].clone();
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    let title = doc["title"].as_str().unwrap().to_string();
    let seq = doc["selected_seq"].as_u64().unwrap();
    let r = app.call(
        "command.run",
        json!({"id": "media.import", "params": {"path": tone, "seq": seq, "tick": 0}, "window": w}),
    );
    assert_eq!(r["undo"], "Import Audio", "{r}");
    let r = app.call(
        "command.run",
        json!({"id": "media.import", "params": {"path": extra}, "window": w}),
    );
    assert_eq!(r["undo"], "Import Audio", "{r}");
    let item = media_item(&mut app, &w, "tone").expect("tone");
    let media = item["id"].as_u64().unwrap();
    let spare = media_item(&mut app, &w, "extra").expect("extra");
    assert_eq!(spare["uses"], 0, "{spare}");
    assert_eq!(item["frames"], 96_000, "{item}");

    // 2. Rename: the dialog, the refusals, then the edit (trimmed).
    let e = app.call_err(
        "command.run",
        json!({"id": "media.rename", "params": {"media": media}, "window": w}),
    );
    assert_eq!(e.dialog.as_deref(), Some("Rename Media"), "{e}");
    let e = app.call_err(
        "command.run",
        json!({"id": "media.rename", "params": {"media": 999_999, "name": "x"}, "window": w}),
    );
    assert_eq!(e.code, ErrorCode::InvalidParams, "{e}");
    let e = app.call_err(
        "command.run",
        json!({"id": "media.rename", "params": {"media": media, "name": "  "}, "window": w}),
    );
    assert_eq!(e.code, ErrorCode::InvalidParams, "{e}");
    assert_eq!(e.message, "media.rename: the name is empty", "{e}");
    let e = app.call_err(
        "command.run",
        json!({"id": "media.rename", "params": {"media": media, "name": "a\u{0}b"}, "window": w}),
    );
    assert_eq!(e.code, ErrorCode::InvalidParams, "{e}");
    let r = app.call(
        "command.run",
        json!({"id": "media.rename", "params": {"media": media, "name": " Tone "}, "window": w}),
    );
    assert_eq!(r["undo"], "Rename Media", "{r}");
    assert!(media_item(&mut app, &w, "Tone").is_some());
    assert!(media_item(&mut app, &w, "tone").is_none());

    // 3. The window: one, however many calls; its rows and buttons.
    let pool_rows = |app: &mut App| {
        let ws = app.call("state.get", json!({"target": "windows"}));
        ws["windows"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|x| x["kind"] == "media_pool")
            .cloned()
            .collect::<Vec<_>>()
    };
    app.call(
        "command.run",
        json!({"id": "window.media_pool", "window": w}),
    );
    let pool = wait_for_window_row(&mut app, "media pool", |x| x["kind"] == "media_pool");
    assert_eq!(
        pool["title"].as_str().unwrap(),
        format!("Media Pool \u{2014} {title}"),
        "{pool}"
    );
    app.call(
        "command.run",
        json!({"id": "window.media_pool", "window": w}),
    );
    assert_eq!(pool_rows(&mut app).len(), 1, "a second call adds none");
    let pw = pool["number"].clone();
    wait_in_tree(&mut app, &pw, "the extra row", |n| {
        find_role(n, "row", "extra")
    });
    let unused = wait_in_tree(&mut app, &pw, "Select Unused", |n| {
        find_role(n, "button", "Select Unused")
    });
    app.call("ui.click", json!({"window": pw, "element": unused["id"]}));
    let compact = wait_in_tree(&mut app, &pw, "Compact", |n| {
        find_role(n, "button", "Compact")
    });
    app.call("ui.click", json!({"window": pw, "element": compact["id"]}));
    wait_for_undo(&mut app, &w, "Compact Media");
    assert!(media_item(&mut app, &w, "extra").is_none());
    let tree = app.call("ui.tree", json!({"window": pw}));
    assert!(
        !tree["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["role"] == "sheet"),
        "no offer under the channel: {tree}"
    );

    // 4. Compact over the channel, and its files in the trash on Save.
    app.call("command.run", json!({"id": "edit.undo", "window": w}));
    assert!(media_item(&mut app, &w, "extra").is_some(), "undo");
    let r = app.call("command.run", json!({"id": "media.compact", "window": w}));
    assert_eq!(r["undo"], "Compact Media", "{r}");
    assert!(media_item(&mut app, &w, "extra").is_none());
    let e = app.call_err(
        "command.run",
        json!({"id": "media.compact", "params": {"x": 1}, "window": w}),
    );
    assert_eq!(e.code, ErrorCode::InvalidParams, "{e}");
    let pkg = home.join("Pool.vizdaw");
    app.call(
        "command.run",
        json!({"id": "file.save_as", "params": {"path": pkg}, "window": w}),
    );
    assert!(pkg.join("Media/tone.caf").is_file());
    let r = app.call(
        "command.run",
        json!({"id": "media.rename", "params": {"media": media, "name": "tone"}, "window": w}),
    );
    assert_eq!(r["undo"], "Rename Media", "{r}");
    let _ = std::fs::remove_dir_all(pkg.join("Autosave"));
    app.call("command.run", json!({"id": "file.save", "window": w}));
    // The undo history still names it (Compact is undoable), so Save keeps
    // the file (`core-ffi/tests/retention.rs`, "Compacting A keeps its
    // file"); closing the document ends the history and moves it.
    assert!(
        pkg.join("Media/extra.caf").is_file(),
        "Compact's undo needs it"
    );

    // 5. Song Notes: the path comes back as the status; nothing opens.
    let windows = window_numbers(&mut app);
    let r = app.call(
        "command.run",
        json!({"id": "window.song_notes", "window": w}),
    );
    let path = std::path::PathBuf::from(r["status"].as_str().expect("a status path"));
    assert!(path.ends_with("Notes.md"), "{r}");
    assert!(path.starts_with(&pkg), "inside the package: {r}");
    let notes = std::fs::read_to_string(&path).unwrap();
    assert!(notes.starts_with("# "), "{notes:?}");
    // No window was added: the pool and the documents are all there is.
    assert_eq!(window_numbers(&mut app), windows);
    assert!(
        windows.iter().any(|(_, k)| k == "media_pool"),
        "{windows:?}"
    );

    // 6. The pool closes with its document (`file.close` takes no
    // `discard`; the document is saved, so nothing is asked).
    app.call("command.run", json!({"id": "file.close", "window": w}));
    wait_for_state_windows(&mut app, "the pool gone", |ws| {
        !ws.iter().any(|x| x["kind"] == "media_pool")
    });
    // A fresh session has no history: one more edit, then Save, moves the
    // file to the trash folder, never unlinks it. (No autosave is left
    // lying around to name it.)
    let w2 = app.call("app.open", json!({"path": pkg}))["window"].clone();
    app.wait(&w2, json!({"condition": "documents_at_least", "count": 1}));
    let item = media_item(&mut app, &w2, "tone").expect("tone");
    let r = app.call(
        "command.run",
        json!({"id": "media.rename", "params": {"media": item["id"], "name": "Tone"}, "window": w2}),
    );
    assert_eq!(r["undo"], "Rename Media", "{r}");
    let _ = std::fs::remove_dir_all(pkg.join("Autosave"));
    app.call("command.run", json!({"id": "file.save", "window": w2}));
    assert!(!pkg.join("Media/extra.caf").exists(), "compacted away");
    assert!(trash.join("extra.caf").is_file(), "moved, never unlinked");
    app.quit();
}

/// Polls `state.get windows` until `ok` holds for its rows.
fn wait_for_state_windows(app: &mut App, what: &str, ok: impl Fn(&[Value]) -> bool) {
    let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
    loop {
        let ws = app.call("state.get", json!({"target": "windows"}));
        if ok(ws["windows"].as_array().unwrap()) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "no {what} within {WAIT_MS} ms: {ws}"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// The app in `tmp` for the Co-Producer tests: the test hooks on (the
/// approval store stays in memory, so no Keychain or Secret Service is
/// touched on either platform) and the trash inside the temp home.
fn co_app(tmp: &tempfile::TempDir, extra: &[(&str, &str)]) -> App {
    let trash = tmp.path().join("Trash").to_string_lossy().into_owned();
    let mut env = vec![("VIZDAW_TEST_HOOKS", "1"), ("VIZDAW_TRASH_DIR", &trash)];
    env.extend_from_slice(extra);
    App::start_with(tmp.path(), false, &env)
}

/// `vizdaw-mcp` beside the app, spoken to over its pipes (plan 8a).
struct McpProc {
    child: std::process::Child,
    stdin: Option<std::process::ChildStdin>,
    out: std::sync::mpsc::Receiver<String>,
    next: i64,
}

impl McpProc {
    /// Spawns it with the launch's support folder and home, and sends
    /// `initialize` with `capabilities`, then `initialized`.
    fn start(app: &App, capabilities: Value) -> McpProc {
        McpProc::start_named(app, capabilities, "e2e")
    }

    /// [`McpProc::start`] with the `clientInfo` name the host calls itself.
    fn start_named(app: &App, capabilities: Value, client: &str) -> McpProc {
        use std::io::{BufRead, BufReader};
        use std::process::{Command, Stdio};
        // `vizdaw-mcp` sits beside the app: in `Contents/MacOS` of a
        // bundle, else in the binary's own folder (`target/debug`).
        let exe = app_path();
        let mcp = if exe.extension().is_some_and(|e| e == "app") {
            exe.join("Contents/MacOS/vizdaw-mcp")
        } else {
            exe.parent().expect("the app's folder").join("vizdaw-mcp")
        };
        assert!(mcp.exists(), "{} is beside the app", mcp.display());
        let mut child = Command::new(mcp)
            .env("HOME", &app.launched.home)
            .env("VIZDAW_SUPPORT_DIR", app.launched.home.join("support"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, out) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { return };
                if tx.send(line).is_err() {
                    return;
                }
            }
        });
        let mut m = McpProc {
            stdin: child.stdin.take(),
            child,
            out,
            next: 1,
        };
        let r = m.request(
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": capabilities,
                "clientInfo": {"name": client, "version": "1"}}),
        );
        assert!(r.get("error").is_none(), "{r}");
        m.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        m
    }

    fn send(&mut self, v: &Value) {
        use std::io::Write;
        let w = self.stdin.as_mut().unwrap();
        writeln!(w, "{v}").unwrap();
        w.flush().unwrap();
    }

    fn recv(&self) -> Value {
        let line = self
            .out
            .recv_timeout(Duration::from_millis(WAIT_MS))
            .expect("vizdaw-mcp answered");
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line}"))
    }

    /// Sends a request and returns its reply.
    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next;
        self.next += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        let r = self.recv();
        assert_eq!(r["id"], id, "{r}");
        r
    }

    /// A tool call: its result (`content`, `isError`).
    fn tool(&mut self, name: &str, arguments: Value) -> Value {
        let r = self.request("tools/call", json!({"name": name, "arguments": arguments}));
        assert!(r.get("error").is_none(), "{name}: {r}");
        r["result"].clone()
    }

    /// A tool call that must answer without an error.
    fn ok(&mut self, name: &str, arguments: Value) -> String {
        let r = self.tool(name, arguments);
        assert_eq!(r["isError"], false, "{name}: {r}");
        mcp_text(&r)
    }
}

impl Drop for McpProc {
    fn drop(&mut self) {
        drop(self.stdin.take());
        let _ = self.child.wait();
    }
}

fn mcp_text(result: &Value) -> String {
    result["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("{result}"))
        .to_string()
}

/// Waits (a condition, not a sleep) until `path` exists.
fn wait_for_path(path: &std::path::Path, present: bool) {
    let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
    while path.exists() != present {
        assert!(
            Instant::now() < deadline,
            "{} did not {} within {WAIT_MS} ms",
            path.display(),
            if present { "appear" } else { "go" }
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// What `settings.co_producer_answer` says when no sheet is open.
const NO_SHEET: &str = "No Co-Producer approval is waiting.";

/// One try at the test-only hook (plan 8b Ruling 11) over the developer
/// channel: the sheet's answer, or the app's refusal.
fn try_answer(app: &mut App, params: Value) -> Result<Value, core_control::ControlError> {
    match app.client.call(
        "command.run",
        json!({"id": "settings.co_producer_answer", "params": params}),
        Duration::from_secs(30),
    ) {
        Ok(v) => Ok(v),
        Err(CallError::Reply(e)) => Err(e),
        Err(e) => panic!("settings.co_producer_answer: {e:?}"),
    }
}

/// Answers VizDAW's approval sheet through the hook, never a GUI. The
/// sheet opens a moment after the apply was sent, so a "no sheet" answer
/// is retried every 100 ms for up to 10 s.
fn answer_sheet_with(app: &mut App, params: Value) -> Result<Value, core_control::ControlError> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match try_answer(app, params.clone()) {
            Err(e) if e.message == NO_SHEET && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(100));
            }
            other => return other,
        }
    }
}

/// [`answer_sheet_with`] for a plain Allow or Don't Allow; panics on a refusal.
fn answer_sheet(app: &mut App, allow: bool) -> Value {
    answer_sheet_with(app, json!({"allow": allow}))
        .unwrap_or_else(|e| panic!("answering the sheet: {e:?}"))
}

/// No sheet is open: the hook says so at once.
fn assert_no_sheet(app: &mut App) {
    let e = try_answer(app, json!({"allow": false})).expect_err("a sheet is open");
    assert_eq!(e.code, core_control::ErrorCode::Failed, "{e:?}");
    assert_eq!(e.message, NO_SHEET, "{e:?}");
}

impl McpProc {
    /// Sends a tool call without waiting, and returns the request's ID.
    fn send_tool(&mut self, name: &str, arguments: Value) -> i64 {
        let id = self.next;
        self.next += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": name, "arguments": arguments}}));
        id
    }

    /// The reply to `id`, as a tool result.
    fn reply(&self, id: i64) -> Value {
        let r = self.recv();
        assert_eq!(r["id"], id, "{r}");
        assert!(r.get("error").is_none(), "{r}");
        r["result"].clone()
    }
}

/// The lane named `name`'s ID, or the first lane with `co_producer` set to
/// `mark`.
fn lane_marked(app: &mut App, window: &Value, mark: bool) -> Value {
    let doc = app.call("state.get", json!({"target": "document", "window": window}));
    doc["lanes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["co_producer"] == mark)
        .unwrap_or_else(|| panic!("no lane marked {mark} in {doc}"))
        .clone()
}

/// Plan 8a README steps 334-344 through `vizdaw-mcp`: off by default, the
/// socket and its modes, one undo step and one copy per request, the
/// token flow, the socket's refusals, elicitation, Undo from VizDAW, and
/// off again. Everything stays in the throwaway home.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_co_producer_over_mcp() {
    use core_control::ErrorCode;
    const OFF: &str = "Co-Producer is turned off in VizDAW's Settings.";
    let tmp = temp_home();
    let mut app = co_app(&tmp, &[]);
    let home = app.launched.home.clone();
    let support = home.join("support");
    let sock = support.join("co-producer.sock");
    let mut mcp = McpProc::start(&app, json!({}));

    // Off on a fresh install: a tool call says so (step 334).
    let r = mcp.tool("begin_request", json!({"name": "add two tracks"}));
    assert_eq!(mcp_text(&r), OFF, "{r}");
    assert!(!sock.exists());

    // On: the socket exists at 0600 in a 0700 folder.
    let r = app.call(
        "command.run",
        json!({"id": "settings.co_producer", "params": {"on": true}}),
    );
    assert!(r.is_object(), "{r}");
    wait_for_path(&sock, true);
    // Unix modes (Windows: private access lists).
    #[cfg(unix)]
    {
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&sock), 0o600);
        assert_eq!(mode(&support), 0o700);
    }

    // The song, saved so its copies have a package.
    let made = app.call("command.run", json!({"id": "file.new"}));
    let w = made["window"].clone();
    let song = home.join("Song.vizdaw");
    app.call(
        "command.run",
        json!({"id": "file.save", "params": {"path": song.display().to_string()}, "window": w}),
    );
    let doc = |app: &mut App| app.call("state.get", json!({"target": "document", "window": w}));
    let lanes = |app: &mut App| -> Vec<Value> { doc(app)["lanes"].as_array().unwrap().clone() };

    // A request in the initialize era, no elicitation (step 335).
    mcp.ok("begin_request", json!({"name": "add two tracks"}));
    mcp.ok("track_new_audio", json!({"window": w}));
    mcp.ok("track_new_audio", json!({"window": w}));
    mcp.ok("end_request", json!({}));
    wait_for_undo(&mut app, &w, "Co-Producer: Add Two Tracks");
    assert_eq!(lanes(&mut app).len(), 2);
    let copies = song.join("Co-Producer/Copies");
    let count = |p: &std::path::Path| std::fs::read_dir(p).map(|d| d.count()).unwrap_or(0);
    assert_eq!(count(&copies), 1, "one copy per request");

    // The two tracks your assistant added are marked and named "(Co-Producer)"
    // (plan 8b Ruling 2); renaming those needs no yes. The track the
    // composer makes over the developer channel is theirs, so changing
    // it still needs one.
    assert!(lanes(&mut app).iter().all(
        |l| l["co_producer"] == true && l["name"].as_str().unwrap().ends_with(" (Co-Producer)")
    ));
    app.call("command.run", json!({"id": "track.new_audio", "window": w}));
    let d = doc(&mut app);
    let seq = d["selected_seq"].clone();
    let first = lanes(&mut app)
        .iter()
        .find(|l| l["co_producer"] == false)
        .expect("the composer's own track")["id"]
        .clone();
    assert_eq!(lanes(&mut app).len(), 3);
    let rename =
        json!([{"id": "track.rename", "params": {"seq": seq, "lane": first, "name": "Kick"}}]);
    mcp.ok("begin_request", json!({"name": "rename the first track"}));
    let listed = mcp.ok("change", json!({"commands": rename, "window": w}));
    let token = listed
        .split_whitespace()
        .skip_while(|t| *t != "token")
        .nth(1)
        .unwrap_or_else(|| panic!("no token in {listed}"))
        .trim_end_matches(['.', ','])
        .to_string();
    assert_eq!(token.len(), 32, "{listed}");
    assert!(lanes(&mut app).iter().all(|l| l["name"] != "Kick"));
    // A bad token is refused at once, with no sheet (Ruling 11).
    let r = mcp.tool(
        "apply_change",
        json!({"token": "0".repeat(32), "commands": rename, "window": w}),
    );
    assert_eq!(r["isError"], true, "{r}");
    assert_no_sheet(&mut app);
    assert!(lanes(&mut app).iter().all(|l| l["name"] != "Kick"));
    // The composer's track needs VizDAW's yes: the sheet is answered
    // through the test hook.
    let id = mcp.send_tool(
        "apply_change",
        json!({"token": token, "commands": rename, "window": w}),
    );
    answer_sheet(&mut app, true);
    let r = mcp.reply(id);
    assert_eq!(r["isError"], false, "{r}");
    assert!(lanes(&mut app).iter().any(|l| l["name"] == "Kick"));
    let r = mcp.tool(
        "apply_change",
        json!({"token": token, "commands": rename, "window": w}),
    );
    assert_eq!(r["isError"], true, "the token is used up: {r}");
    assert_no_sheet(&mut app);
    mcp.ok("end_request", json!({}));
    wait_for_undo(&mut app, &w, "Co-Producer: Rename the First Track");

    // The socket's own gate (steps 339 and 340).
    let mut raw = Client::connect(&sock).expect("the Co-Producer socket");
    let exists = home.join("exists.mid");
    std::fs::write(&exists, b"keep").unwrap();
    let t = Duration::from_secs(30);
    for (cmd, params) in [
        (
            "ui.click",
            json!({"window": w, "element": {"x": 1, "y": 1}}),
        ),
        ("command.run", json!({"id": "media.compact", "window": w})),
        (
            "command.run",
            json!({"id": "track.delete", "params": {"seq": seq, "lane": first}, "window": w}),
        ),
        (
            "command.run",
            json!({"id": "file.export_midi", "params": {"path": exists.display().to_string()}, "window": w}),
        ),
    ] {
        match raw.call(cmd, params.clone(), t) {
            Err(CallError::Reply(e)) => {
                assert_eq!(e.code, ErrorCode::NotAllowed, "{cmd} {params}: {e:?}")
            }
            other => panic!("{cmd} {params}: expected not_allowed, got {other:?}"),
        }
    }
    assert_eq!(std::fs::read(&exists).unwrap(), b"keep");
    drop(raw);

    // A second process that can ask the composer (step 337).
    let mut ask = McpProc::start(&app, json!({"elicitation": {}}));
    let kick = first.clone();
    let delete = json!([{"id": "track.delete", "params": {"seq": seq, "lane": kick}}]);
    ask.ok("begin_request", json!({"name": "delete the kick"}));
    let answer = |ask: &mut McpProc, app: &mut App, id: i64, result: Value| -> Value {
        ask.send(
            &json!({"jsonrpc": "2.0", "id": 1000 + id, "method": "tools/call",
            "params": {"name": "change", "arguments": {"commands": delete, "window": w}}}),
        );
        let e = ask.recv();
        assert_eq!(e["method"], "elicitation/create", "{e}");
        let accepted = result["action"] == "accept";
        ask.send(&json!({"jsonrpc": "2.0", "id": e["id"], "result": result}));
        if accepted {
            // The composer said yes to your assistant's question; VizDAW asks too.
            answer_sheet(app, true);
        }
        let r = ask.recv();
        assert_eq!(r["id"], 1000 + id, "{r}");
        r["result"].clone()
    };
    answer(&mut ask, &mut app, 1, json!({"action": "decline"}));
    assert_eq!(lanes(&mut app).len(), 3, "declined: the track stays");
    assert_no_sheet(&mut app);
    let r = answer(
        &mut ask,
        &mut app,
        2,
        json!({"action": "accept", "content": {"allow": true}}),
    );
    assert_eq!(r["isError"], false, "{r}");
    assert_eq!(lanes(&mut app).len(), 2, "one step deletes it");
    ask.ok("end_request", json!({}));
    wait_for_undo(&mut app, &w, "Co-Producer: Delete the Kick");
    drop(ask);

    // Undo from VizDAW brings the track back.
    app.call("command.run", json!({"id": "edit.undo", "window": w}));
    let back = lanes(&mut app);
    assert_eq!(back.len(), 3, "{back:?}");
    assert!(back.iter().any(|l| l["name"] == "Kick"), "{back:?}");

    // Off again: the next call says so, and the socket file goes.
    app.call(
        "command.run",
        json!({"id": "settings.co_producer", "params": {"on": false}}),
    );
    wait_for_path(&sock, false);
    let r = mcp.tool("begin_request", json!({"name": "one more"}));
    assert_eq!(mcp_text(&r), OFF, "{r}");
    drop(mcp);
    app.quit();
}

/// The approval sheet of Co-Producer's socket, answered through the test
/// hook, and the approvals it keeps in memory.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_co_producer_approval_over_mcp() {
    const DENIED: &str = "The composer did not allow this in VizDAW.";
    const WARNING: &str = "can't check which program";
    let tmp = temp_home();
    let mut app = co_app(&tmp, &[("VIZDAW_APPROVAL_WAIT_MS", "2000")]);
    let home = app.launched.home.clone();
    let sock = home.join("support").join("co-producer.sock");
    app.call(
        "command.run",
        json!({"id": "settings.co_producer", "params": {"on": true}}),
    );
    wait_for_path(&sock, true);
    let made = app.call("command.run", json!({"id": "file.new"}));
    let w = made["window"].clone();
    app.call(
        "command.run",
        json!({"id": "file.save", "params": {"path": home.join("Song.vizdaw").display().to_string()}, "window": w}),
    );
    // The composer's own track, made over the developer channel.
    app.call("command.run", json!({"id": "track.new_audio", "window": w}));
    let seq =
        app.call("state.get", json!({"target": "document", "window": w}))["selected_seq"].clone();
    let mine = lane_marked(&mut app, &w, false);
    let lane = mine["id"].clone();
    let name_of = |app: &mut App| -> String {
        let d = app.call("state.get", json!({"target": "document", "window": w}));
        d["lanes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|l| l["id"] == lane)
            .unwrap()["name"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let original = name_of(&mut app);
    let rename = |name: &str| json!([{"id": "track.rename", "params": {"seq": seq, "lane": lane, "name": name}}]);
    let t = Duration::from_secs(60);
    let me = std::env::current_exe().unwrap();

    // A raw client on the Co-Producer socket, no click: Don't Allow.
    let raw_apply = |app: &mut App, name: &str, allow: bool| -> Value {
        let mut raw = Client::connect(&sock).expect("the Co-Producer socket");
        raw.call(
            "co_producer.begin",
            json!({"name": "rename", "window": w}),
            t,
        )
        .unwrap();
        let pre = raw
            .call(
                "co_producer.preview",
                json!({"commands": rename(name), "window": w}),
                t,
            )
            .unwrap();
        assert_eq!(pre["needs_yes"], true, "{pre}");
        let token = pre["token"].as_str().unwrap().to_string();
        let commands = rename(name);
        let window = w.clone();
        let used = token.clone();
        let worker = std::thread::spawn(move || {
            let r = raw.call(
                "co_producer.apply",
                json!({"token": token, "commands": commands, "window": window}),
                Duration::from_secs(90),
            );
            (raw, r)
        });
        let asked = answer_sheet(app, allow);
        let (mut raw, r) = worker.join().unwrap();
        if allow {
            r.unwrap();
        } else {
            match r {
                Err(CallError::Reply(e)) => assert_eq!(e.message, DENIED, "{e:?}"),
                other => panic!("expected the no, got {other:?}"),
            }
            // The used token is refused at once, with no sheet.
            let again = raw.call(
                "co_producer.apply",
                json!({"token": used, "commands": rename(name), "window": w}),
                t,
            );
            assert!(matches!(again, Err(CallError::Reply(_))), "{again:?}");
            assert_no_sheet(app);
        }
        raw.call("co_producer.end", json!({"window": w}), t)
            .unwrap();
        asked
    };
    let asked = raw_apply(&mut app, "Raw", false);
    assert_eq!(asked["kind"], "unverified", "{asked}");
    assert_eq!(
        std::path::Path::new(asked["path"].as_str().unwrap()).file_name(),
        me.file_name(),
        "the test binary's path: {asked}"
    );
    assert!(
        asked["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["change"].as_str().unwrap_or("").contains("Raw")),
        "the rename is listed: {asked}"
    );
    assert_eq!(name_of(&mut app), original, "the track keeps its name");

    // A forged label asks for the same rename; always allow needs the
    // warning confirmed.
    let mut helper = McpProc::start_named(&app, json!({}), "Helper Chat");
    let ask = |p: &mut McpProc, name: &str| -> i64 {
        p.ok("begin_request", json!({"name": "rename", "window": w}));
        let listed = p.ok("change", json!({"commands": rename(name), "window": w}));
        let token = listed
            .split_whitespace()
            .skip_while(|t| *t != "token")
            .nth(1)
            .unwrap_or_else(|| panic!("no token in {listed}"))
            .trim_end_matches(['.', ','])
            .to_string();
        p.send_tool(
            "apply_change",
            json!({"token": token, "commands": rename(name), "window": w}),
        )
    };
    let id = ask(&mut helper, "Snare");
    let e = answer_sheet_with(&mut app, json!({"allow": true, "always": true}))
        .expect_err("the warning comes first");
    assert_eq!(e.code, core_control::ErrorCode::NotAllowed, "{e:?}");
    assert!(e.message.contains(WARNING), "{e:?}");
    assert_eq!(
        name_of(&mut app),
        original,
        "nothing applied; the sheet stays"
    );
    let asked = answer_sheet_with(
        &mut app,
        json!({"allow": true, "always": true, "confirm": true}),
    )
    .expect("confirmed");
    assert_eq!(asked["kind"], "unverified", "{asked}");
    assert_eq!(asked["label"], "Helper Chat", "{asked}");
    assert_eq!(helper.reply(id)["isError"], false);
    assert_eq!(name_of(&mut app), "Snare");
    helper.ok("end_request", json!({}));

    // That unverified approval is used, and contained to its own key.
    let id = ask(&mut helper, "Tom");
    assert_eq!(helper.reply(id)["isError"], false, "applies with no sheet");
    assert_no_sheet(&mut app);
    assert_eq!(name_of(&mut app), "Tom");
    helper.ok("end_request", json!({}));
    let mut other = McpProc::start_named(&app, json!({}), "Other Chat");
    let id = ask(&mut other, "Floor");
    let asked = answer_sheet(&mut app, false);
    assert_eq!(asked["label"], "Other Chat", "{asked}");
    assert_eq!(other.reply(id)["isError"], true);
    other.ok("end_request", json!({}));
    let asked = raw_apply(&mut app, "Raw2", false);
    assert_eq!(asked["kind"], "unverified", "{asked}");
    assert_eq!(name_of(&mut app), "Tom");

    // No yes needed, no sheet: your assistant renames a track it added.
    other.ok("begin_request", json!({"name": "pad", "window": w}));
    other.ok("track_new_audio", json!({"window": w}));
    let added = lane_marked(&mut app, &w, true);
    let r = other.ok(
        "change",
        json!({"commands": [{"id": "track.rename",
            "params": {"seq": seq, "lane": added["id"], "name": "Pad"}}], "window": w}),
    );
    assert!(!r.contains("token"), "applied at once: {r}");
    assert_no_sheet(&mut app);
    assert!(
        lane_marked(&mut app, &w, true)["name"]
            .as_str()
            .unwrap()
            .starts_with("Pad")
    );
    other.ok("end_request", json!({}));

    // Unanswered: the shortened wait is a no, and nothing changes.
    let id = ask(&mut other, "Never");
    let begun = Instant::now();
    let r = other.reply(id);
    let waited = begun.elapsed();
    assert_eq!(r["isError"], true, "{r}");
    assert!(mcp_text(&r).contains(DENIED), "{r}");
    assert!(
        waited >= Duration::from_millis(1500) && waited < Duration::from_secs(30),
        "about 2 s: {waited:?}"
    );
    assert_eq!(name_of(&mut app), "Tom");
    other.ok("end_request", json!({}));

    // Only this test's own children are checked (another run may have
    // its own `vizdaw-mcp` going).
    let pids = [helper.child.id(), other.child.id()];
    drop(helper);
    drop(other);
    for pid in pids {
        let left = std::process::Command::new("ps")
            .args(["-p", &pid.to_string(), "-o", "comm="])
            .output()
            .unwrap();
        assert!(
            String::from_utf8_lossy(&left.stdout).trim().is_empty(),
            "vizdaw-mcp {pid} is still running: {}",
            String::from_utf8_lossy(&left.stdout)
        );
    }
    app.quit();
}

/// Time counting through `vizdaw-mcp`: off
/// until the composer turns it on, counts transport time and friction with
/// Co-Producer off from reading it, keeps a private file with nothing of
/// the song's inside, stops sampling when the switch goes off, is read only
/// on the Co-Producer socket, and Delete All removes it.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_co_producer_time_over_mcp() {
    use core_control::ErrorCode;
    let tmp = temp_home();
    let mut app = co_app(&tmp, &[("VIZDAW_METRICS_FAST", "1")]);
    let home = app.launched.home.clone();
    let support = home.join("support");
    let metrics = support.join("Metrics");
    let time_json = metrics.join("time.json");
    let sock = support.join("co-producer.sock");
    let mut mcp = McpProc::start(
        &app,
        json!({"elicitation": {},
            "extensions": {"io.modelcontextprotocol/ui": {"mimeTypes": ["text/html;profile=mcp-app"]}}}),
    );
    app.call(
        "command.run",
        json!({"id": "settings.co_producer", "params": {"on": true}}),
    );
    wait_for_path(&sock, true);
    let demo = app.call("command.run", json!({"id": "file.create_demo"}));
    let w = demo["window"].clone();
    let song = home.join("Song.vizdaw");
    app.call(
        "command.run",
        json!({"id": "file.save", "params": {"path": song.display().to_string()}, "window": w}),
    );
    let run = |app: &mut App, id: &str, params: Value| {
        app.call(
            "command.run",
            json!({"id": id, "params": params, "window": w}),
        )
    };
    let play_for = |app: &mut App, secs: u64| {
        run(app, "transport.play", json!({}));
        std::thread::sleep(Duration::from_secs(secs));
        run(app, "transport.stop", json!({}));
    };
    let counting = |app: &mut App, on: bool| {
        app.call(
            "command.run",
            json!({"id": "settings.co_producer_metrics", "params": {"on": on}}),
        )
    };
    let t = Duration::from_secs(30);

    // Off by default: nothing is written and nothing is counted.
    play_for(&mut app, 3);
    assert!(!metrics.exists(), "no Metrics folder while counting is off");
    let off_text = mcp.ok("time_report", json!({}));
    assert!(off_text.starts_with("Time counting is off."), "{off_text}");

    // Counting: three fast blocks of play, then six of one task and undos.
    counting(&mut app, true);
    play_for(&mut app, 6);
    for _ in 0..6 {
        run(&mut app, "track.new_audio", json!({}));
    }
    for _ in 0..5 {
        run(&mut app, "edit.undo", json!({}));
    }
    // A host that asks for MCP Apps gets the text and the data of the
    // "time" view although no ui:// resource exists for it.
    let shown = mcp.tool("time_report", json!({}));
    let text = mcp_text(&shown);
    assert_eq!(shown["isError"], false, "{shown}");
    assert_eq!(shown["structuredContent"]["view"], "time", "{shown}");
    assert!(shown["_meta"]["ui"].is_null(), "{shown}");
    assert!(text.contains("- Song: "), "{text}");
    let bursts = text
        .split_once("undo burst")
        .and_then(|(head, _)| head.trim_end().rsplit(' ').next())
        .and_then(|n| n.parse::<u64>().ok())
        .unwrap_or_else(|| panic!("an undo burst count in {text}"));
    assert!(bursts >= 1, "{text}");
    assert!(
        text.contains("repeated tasks: ") && !text.contains("repeated tasks: none"),
        "{text}"
    );
    let ui = mcp.request("resources/read", json!({"uri": "ui://vizdaw/time"}));
    assert!(ui.get("error").is_some(), "no time view resource: {ui}");
    // The developer channel cannot read the records: that is Co-Producer's.
    let e = app.call_err("co_producer.metrics", json!({}));
    assert_eq!(e.code, ErrorCode::NotAllowed, "{e:?}");

    // Private: modes, and nothing of the song's in the file.
    // Unix modes (Windows: private access lists).
    #[cfg(unix)]
    {
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&support), 0o700);
        assert_eq!(mode(&metrics), 0o700);
        assert_eq!(mode(&time_json), 0o600);
    }
    let bytes = std::fs::read(&time_json).unwrap();
    let body = String::from_utf8(bytes.clone()).expect("UTF-8");
    assert!(!body.contains('/'), "no path in {body}");
    assert!(!body.contains(".vizdaw"), "no file name in {body}");
    let demo_doc = app.call("state.get", json!({"target": "document", "window": w}));
    for lane in demo_doc["lanes"].as_array().unwrap() {
        let name = lane["name"].as_str().unwrap_or_default();
        if name.len() > 2 {
            assert!(!body.contains(name), "track name {name} in {body}");
        }
    }
    let store: Value = serde_json::from_str(&body).unwrap();
    let mut keys: Vec<&str> = store
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["since", "songs", "untitled", "version"], "{body}");
    assert_eq!(store["version"], 1, "{body}");
    assert_eq!(store["songs"].as_object().unwrap().len(), 1, "{body}");

    // Only the composer: the Co-Producer socket cannot change the settings.
    let mut raw = Client::connect(&sock).expect("the Co-Producer socket");
    for (id, params) in [
        ("settings.delete_time_records", json!({})),
        ("settings.co_producer_metrics", json!({"on": false})),
    ] {
        match raw.call("command.run", json!({"id": id, "params": params}), t) {
            Err(CallError::Reply(e)) => assert_eq!(e.code, ErrorCode::NotAllowed, "{id}: {e:?}"),
            other => panic!("{id}: expected not_allowed, got {other:?}"),
        }
    }
    assert!(time_json.exists(), "the refusals deleted nothing");
    drop(raw);

    // Switching off stops the sampling: the file does not move while play
    // goes on, and the earlier records still read.
    counting(&mut app, false);
    let frozen = std::fs::read(&time_json).unwrap();
    let frozen_at = std::fs::metadata(&time_json).unwrap().modified().unwrap();
    play_for(&mut app, 4);
    assert_eq!(
        std::fs::read(&time_json).unwrap(),
        frozen,
        "sampling stopped"
    );
    assert_eq!(
        std::fs::metadata(&time_json).unwrap().modified().unwrap(),
        frozen_at
    );
    let earlier = mcp.ok("time_report", json!({}));
    assert!(earlier.contains("Counting is off now"), "{earlier}");

    // Delete all, over the developer channel.
    counting(&mut app, true);
    app.call(
        "command.run",
        json!({"id": "settings.delete_time_records", "params": {}}),
    );
    wait_for_path(&metrics, false);
    assert_eq!(
        mcp.ok("time_report", json!({})),
        "No time has been counted yet."
    );

    // Off again: nothing is written.
    counting(&mut app, false);
    play_for(&mut app, 3);
    assert!(!metrics.exists(), "no Metrics folder after switching off");
    drop(mcp);
    app.quit();
}

/// How many nodes (at any depth) are labelled starting with `prefix`.
fn count_like(nodes: &Value, prefix: &str) -> usize {
    nodes.as_array().into_iter().flatten().fold(0, |n, node| {
        let own = node["label"]
            .as_str()
            .is_some_and(|l| l.starts_with(prefix)) as usize;
        n + own + count_like(&node["children"], prefix)
    })
}

/// The arrangement bar's Light menu goes to "On" and survives Save As and
/// reopen. The Blocks menu stays hidden: since slice midi-regions the
/// demo's notes all sit in MIDI regions (twelve on Chords, one a bar), and
/// the block rule only shows while a song has loose notes. The rule's own
/// cuts ("1 Bar", "Whole Track") are covered by vizdaw-gpui's
/// `arrangement_bar_menus` tests, whose fixture has loose notes; no song a
/// user can open has any.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_arrangement_blocks_and_light_menus() {
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());

    // 1. Zoom out so the demo's bars all show.
    for _ in 0..4 {
        click_role(&mut app, &w, "button", "Zoom Out");
    }

    // 2. Twelve Chords regions and no Blocks menu.
    let twelve_and_no_rule = |t: &Value| {
        (count_like(t, CHORDS_REGION) == 12 && find_role(t, "menu", "Blocks").is_none())
            .then_some(())
    };
    wait_in_tree(
        &mut app,
        &w,
        "twelve Chords regions and no Blocks menu",
        twelve_and_no_rule,
    );

    // 3. Light: Automatic, then On.
    wait_for_role_value(&mut app, &w, "menu", "Light", "Automatic");
    click_role(&mut app, &w, "menu", "Light");
    click_role(&mut app, &w, "menuitem", "On");
    wait_for_role_value(&mut app, &w, "menu", "Light", "On");
    wait_in_tree(&mut app, &w, "the Chords regions", twelve_and_no_rule);

    // 4. Saved with the project.
    let path = home.path().join("bar-menus.vizdaw");
    run_in(&mut app, &w, "file.save_as", json!({"path": path}));
    app.call("command.run", json!({"id": "file.close", "window": w}));
    let w2 = app.call("app.open", json!({"path": path}))["window"].clone();
    app.wait(&w2, json!({"condition": "documents_at_least", "count": 1}));
    wait_for_role_value(&mut app, &w2, "menu", "Light", "On");
    // The zoom is not saved: zoom out again so all twelve bars show.
    for _ in 0..4 {
        click_role(&mut app, &w2, "button", "Zoom Out");
    }
    wait_in_tree(
        &mut app,
        &w2,
        "the reopened Chords regions",
        twelve_and_no_rule,
    );
    app.quit();
}

/// The Inspector (README 204, 232, 266): a region's gain and fade rows,
/// and the Region name field, which a click opens, Return commits as one
/// "Rename Region" step, and Undo puts back.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_the_inspector_renames_a_region() {
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());
    let src = home.path().join("tone.caf");
    audio_file(&src, 96_000);

    // 1. The tone, imported at bar 1 and selected by element.
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    let seq = doc["selected_seq"].as_u64().unwrap();
    run_in(
        &mut app,
        &w,
        "media.import",
        json!({"path": src, "seq": seq, "tick": 0}),
    );
    select_region_by_element(&mut app, &w, "tone", "gain 0.0 dB");

    // 2. The Inspector in the left pane.
    run_in(
        &mut app,
        &w,
        "ui.pane",
        json!({"pane": "left", "view": "inspector", "shown": true}),
    );
    wait_in_tree(&mut app, &w, "Gain 0.0 dB", |n| {
        find_role_value(n, "text", "Gain", "0.0 dB")
    });
    wait_for_role_value(&mut app, &w, "text", "Fade In", "0 ms");
    wait_for_role_value(&mut app, &w, "textfield", "Region name", "tone");

    // 3. A click opens the field; Return commits the new name.
    click_role(&mut app, &w, "textfield", "Region name");
    app.call("ui.key", json!({"window": w, "text": "Lead\n"}));
    wait_for_undo(&mut app, &w, "Rename Region");
    wait_for_role_value(&mut app, &w, "textfield", "Region name", "Lead");
    wait_in_tree(&mut app, &w, "the renamed region", |n| {
        labelled_like(n, "Region Lead on ")
    });

    // 4. Undo gives the own name back.
    run_in(&mut app, &w, "edit.undo", json!({}));
    wait_for_role_value(&mut app, &w, "textfield", "Region name", "tone");
    app.quit();
}

/// The MIDI FX section and the Inspector's destination rows (README 203,
/// 245): the section's group says on or off, "+" and a slot open nothing
/// under the channel and say so, `lane.set_input_fx` fills the chain, and
/// the bypass dot is one "Set Input Effects" step.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_the_midi_fx_section_and_the_inspector_name_the_destination() {
    use core_engine::fixtures::Builder;
    let home = temp_home();
    let mut app = App::start_with(home.path(), false, &[("VIZDAW_FAKE_SYNTH", "25")]);
    let mut b = Builder::new();
    let rack = b.dest("Rack", "Fake Synth", 3).unwrap();
    let (seq, keys) = b.sequence("Song", "Keys", Some(rack)).unwrap();
    b.notes(seq, keys, &[(0, 60, 0x8000, core_engine::fixtures::Q)])
        .unwrap();
    let path = home.path().join("Rack.vizdaw");
    core_model::file::save(&b.finish(), &path).unwrap();
    let w = app.call("app.open", json!({"path": path}))["window"].clone();
    app.wait(&w, json!({"condition": "documents_at_least", "count": 1}));

    // 1. The Keys block focuses the track: its strip's MIDI FX group is off.
    // A header clicked over the channel toggles its mute (parity with the
    // Swift app), so the track is focused through its block.
    let block = wait_in_tree(&mut app, &w, "the Keys block", |n| block_on(n, "Keys"));
    app.call("ui.click", json!({"window": w, "element": block}));
    wait_in_tree(&mut app, &w, "MIDI FX of Keys off", |n| {
        let p = in_pane(n, "Left Pane")?;
        find_role_value(&p, "group", "MIDI FX of Keys", "off")
    });

    // 2. "+" under the channel opens no menu and says why.
    click_role(&mut app, &w, "button", "Add a MIDI effect to Keys");
    wait_for_editor(&mut app, &w, "the status", |e| {
        e["status"]
            == "MIDI FX opens a menu or a popover: use lane.set_input_fx over the control channel."
    });
    std::thread::sleep(Duration::from_millis(500));
    let tree = app.call("ui.tree", json!({"window": w}));
    assert!(
        find_role(&tree["nodes"], "menuitem", "Transpose").is_none(),
        "no menu under the channel: {tree}"
    );

    // 3. The channel sets the chain: the slot shows, the group is on.
    let chain = json!([{"kind": {"transpose": {"semitones": 12}}}]).to_string();
    run_in(
        &mut app,
        &w,
        "lane.set_input_fx",
        json!({"seq": seq.0, "lane": keys.0, "chain": chain}),
    );
    wait_for_role_value(&mut app, &w, "group", "MIDI FX of Keys", "on");
    wait_for_node(&mut app, &w, "Transpose, +12");

    // 4. The bypass dot is one undo step.
    click_role(&mut app, &w, "button", "Bypass Transpose");
    wait_for_undo(&mut app, &w, "Set Input Effects");
    wait_for_role_value(&mut app, &w, "button", "Transpose, +12", "bypassed");

    // 5. The Inspector names the destination and the track.
    run_in(
        &mut app,
        &w,
        "ui.pane",
        json!({"pane": "left", "view": "inspector"}),
    );
    wait_for_role_value(&mut app, &w, "text", "Plays", "Rack");
    wait_for_role_value(&mut app, &w, "text", "Name", "Keys");
    app.quit();
}

/// References (README 29-31): a double-click opens the referenced
/// sequence, Back returns (and refuses at the top), Make Reference needs a
/// selection, and the block menu makes one from a block and flattens it.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_references_open_back_make_and_flatten() {
    use core_control::ErrorCode;
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    let song = doc["selected_seq"].clone();
    let groove_seq = doc["sequences"]
        .as_array()
        .unwrap()
        .iter()
        .find(|q| q["name"] == "Groove")
        .map(|q| q["id"].clone())
        .expect("a Groove sequence");
    let sequences = doc["sequences"].as_array().unwrap().len();

    // 1. Make Reference with nothing selected.
    let e = app.call_err(
        "command.run",
        json!({"id": "sequence.make_reference", "window": w}),
    );
    assert_eq!(e.code, ErrorCode::Failed, "{e:?}");
    assert_eq!(
        e.message,
        "Select a time range in the ruler (or a block) first."
    );

    // 2. A double-click on Groove's reference selects it and opens Groove.
    let groove = wait_in_tree(&mut app, &w, "the Groove block", |n| block_on(n, "Groove"));
    app.call(
        "ui.click",
        json!({"window": w, "element": groove, "count": 2}),
    );
    wait_for_state(&mut app, &w, "document", |d| {
        d["selected_seq"] == groove_seq
    });

    // 3. Back is Song; a second Back has no parent.
    run_in(&mut app, &w, "sequence.back", json!({}));
    wait_for_state(&mut app, &w, "document", |d| d["selected_seq"] == song);
    let e = app.call_err("command.run", json!({"id": "sequence.back", "window": w}));
    assert_eq!(e.code, ErrorCode::Unavailable, "{e:?}");
    assert_eq!(e.message, "There is no parent sequence to go back to.");

    // 4. The block menu makes a reference of Chords' block.
    let chords = wait_in_tree(&mut app, &w, "the Chords block", |n| block_on(n, "Chords"));
    app.call(
        "ui.click",
        json!({"window": w, "element": chords, "button": "right"}),
    );
    click_role(&mut app, &w, "menuitem", "Make Reference");
    wait_for_undo(&mut app, &w, "Make Reference from Selection");
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    assert_eq!(
        doc["sequences"].as_array().unwrap().len(),
        sequences + 1,
        "{doc}"
    );
    let made = wait_in_tree(&mut app, &w, "Chords' reference", |n| {
        node_like(n, "Reference to ", " on Chords, ")
    });

    // 5. Flatten turns it back into a block.
    app.call(
        "ui.click",
        json!({"window": w, "element": made["id"], "button": "right"}),
    );
    click_role(&mut app, &w, "menuitem", "Flatten");
    wait_for_undo(&mut app, &w, "Flatten Reference");
    wait_in_tree(&mut app, &w, "Chords' block again", |n| {
        labelled_like(n, CHORDS_REGION)
    });
    app.quit();
}

/// The Write half of the held fast-forward key (README 226): the key's
/// down steps a bar, and its up, with the transport still playing, lands
/// the Write pass; the After Write default leaves the strip in Latch.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_a_held_fast_forward_key_lands_one_write_pass() {
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());
    let state = app.call("state.get", json!({"target": "automation", "window": w}));
    let synth = state["modes"][0]["strip"]
        .as_u64()
        .expect("the synth strip first");
    run_in(
        &mut app,
        &w,
        "automation.set_mode",
        json!({"strips": synth.to_string(), "mode": "write"}),
    );

    run_in(&mut app, &w, "transport.play_stop", json!({}));
    app.wait(&w, json!({"condition": "playing"}));
    wait_for_state(&mut app, &w, "automation", |a| a["writing"] == true);
    std::thread::sleep(Duration::from_millis(300));
    app.call(
        "ui.key",
        json!({"window": w, "key": ".", "modifiers": ["shift"]}),
    );

    wait_for_undo(&mut app, &w, "Write Automation");
    let t = app.call("state.get", json!({"target": "transport", "window": w}));
    assert_eq!(t["playing"], true, "{t}");
    let state = app.call("state.get", json!({"target": "automation", "window": w}));
    assert_eq!(state["modes"][0]["mode"], "latch", "{state}");
    run_in(&mut app, &w, "transport.play_stop", json!({}));
    app.wait(&w, json!({"condition": "stopped"}));
    app.quit();
}

/// Close Detail Editor, run from a torn-off editor window, closes that
/// window and leaves the document window's detail alone (owner ruling
/// 2026-12-01).
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_close_detail_closes_an_editor_window() {
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());
    let chords = wait_in_tree(&mut app, &w, "the Chords block", |n| block_on(n, "Chords"));
    app.call("ui.click", json!({"window": w, "element": chords}));
    run_in(&mut app, &w, "editors.list", json!({}));
    app.wait(&w, json!({"condition": "detail_kind", "kind": "list"}));

    run_in(&mut app, &w, "editors.piano_roll_window", json!({}));
    let torn = wait_for_editor_window(&mut app);
    run_in(&mut app, &torn["number"], "editors.close_detail", json!({}));
    wait_for_state_windows(&mut app, "no editor window", |ws| {
        ws.iter().all(|x| x["kind"] != "editor")
    });
    let e = app.call("state.get", json!({"target": "editor", "window": w}));
    assert_eq!(e["detail"]["kind"], "list", "{e}");
    app.quit();
}

/// The ID of the sequence named `name` in `state.get document`.
fn seq_id_named(app: &mut App, w: &Value, name: &str) -> Value {
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    doc["sequences"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == name)
        .unwrap_or_else(|| panic!("no sequence {name} in {doc}"))["id"]
        .clone()
}

/// Right-clicks the Sequences pane's row `row`, then its menu item `item`.
fn row_menu(app: &mut App, w: &Value, row: &str, item: &str) {
    let r = wait_in_tree(app, w, row, |n| find_role(n, "row", row));
    app.call(
        "ui.click",
        json!({"window": w, "element": r["id"], "button": "right"}),
    );
    click_role(app, w, "menuitem", item);
}

/// The Sequences pane makes a sequence from a template, duplicates, renames
/// and deletes it; Comment opens no sheet under the channel (README 28, 30,
/// 204).
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_the_sequences_pane_makes_renames_and_deletes() {
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());
    run_in(
        &mut app,
        &w,
        "ui.pane",
        json!({"pane": "left", "view": "sequences", "shown": true}),
    );

    // 1. The two sections, Song selected, Groove used twice.
    wait_for_node(&mut app, &w, "Top-level");
    wait_for_node(&mut app, &w, "Used as reference");
    let song = seq_id_named(&mut app, &w, "Song");
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    assert_eq!(doc["selected_seq"], song, "{doc}");
    let groove_row = wait_in_tree(&mut app, &w, "row Groove", |n| {
        find_role(n, "row", "Groove")
    });
    assert_eq!(
        groove_row["value"], "Used by 2 reference(s)",
        "{groove_row}"
    );

    // 2. New from Template, Drum Kit.
    click_role(&mut app, &w, "button", "New Sequence");
    click_role(&mut app, &w, "menuitem", "New from Template");
    click_role(&mut app, &w, "menuitem", "Drum Kit");
    wait_for_undo(&mut app, &w, "New Sequence from Template");
    let kit = seq_id_named(&mut app, &w, "Sequence 1");
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    assert_eq!(doc["selected_seq"], kit, "{doc}");
    assert!(
        doc["lanes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["name"] == "Drums"),
        "the template's Drums track: {doc}"
    );

    // 3. Duplicate.
    row_menu(&mut app, &w, "Sequence 1", "Duplicate");
    wait_for_undo(&mut app, &w, "Duplicate Sequence");
    wait_in_tree(&mut app, &w, "row Sequence 1 copy", |n| {
        find_role(n, "row", "Sequence 1 copy")
    });

    // 4. Delete the unused copy: no prompt.
    row_menu(&mut app, &w, "Sequence 1 copy", "Delete\u{2026}");
    wait_for_undo(&mut app, &w, "Delete Sequence");
    wait_in_tree(&mut app, &w, "no row Sequence 1 copy", |n| {
        find_role(n, "row", "Sequence 1 copy")
            .is_none()
            .then_some(())
    });

    // 5. Rename Beat to Kit; undo brings Beat back.
    let beat = wait_in_tree(&mut app, &w, "row Beat", |n| find_role(n, "row", "Beat"));
    app.call(
        "ui.click",
        json!({"window": w, "element": beat["id"], "count": 2}),
    );
    app.call("ui.key", json!({"window": w, "text": "Kit\n"}));
    wait_for_undo(&mut app, &w, "Rename Sequence");
    wait_in_tree(&mut app, &w, "row Kit", |n| find_role(n, "row", "Kit"));
    run_in(&mut app, &w, "edit.undo", json!({}));
    wait_in_tree(&mut app, &w, "row Beat", |n| find_role(n, "row", "Beat"));

    // 6. A click on Groove shows it.
    let groove = seq_id_named(&mut app, &w, "Groove");
    click_role(&mut app, &w, "row", "Groove");
    wait_for_state(&mut app, &w, "document", |d| d["selected_seq"] == groove);

    // 7. Comment opens no sheet under the channel; the status says so.
    // The bar's own fields (Position, Edit In, Edit Out) are textfields.
    let fields = |app: &mut App| {
        let tree = app.call("ui.tree", json!({"window": w}));
        count_role(&tree["nodes"], "textfield")
    };
    let before = fields(&mut app);
    row_menu(&mut app, &w, "Groove", "Comment\u{2026}");
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(fields(&mut app), before, "no sheet opened");
    wait_for_editor(&mut app, &w, "the Comment status", |e| {
        e["status"] == "Comment opens a sheet: use the sequence menu by hand."
    });
    app.quit();
}

/// A keyboard slot plays a sequence, and enters a reference while step
/// entry is on (README 106).
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_keyboard_slots_play_and_enter_references() {
    use core_engine::fixtures::Builder;
    use core_model::command::{Command, SequenceCmd};
    use core_model::sequence::KeySlot;
    const Q: i64 = 15_360;
    let home = temp_home();
    let mut app = App::start(home.path(), false);
    let mut b = Builder::new();
    let synth = b.dest("Synth", "builtin:synth", 0).unwrap();
    b.sequence("Tune", "Keys", Some(synth)).unwrap();
    let (riff, lead) = b.sequence("Riff", "Lead", Some(synth)).unwrap();
    b.notes(riff, lead, &[(0, 60, 0x8000, Q / 4)]).unwrap();
    b.run(Command::Sequence(SequenceCmd::SetKeyboardSlot {
        seq: riff,
        slot: Some(KeySlot {
            key: "g".into(),
            modifiers: 4,
        }),
    }))
    .unwrap();
    b.run(Command::Sequence(SequenceCmd::SetComment {
        seq: riff,
        comment: "verse idea".into(),
    }))
    .unwrap();
    let path = home.path().join("Slots.vizdaw");
    core_model::file::save(&b.finish(), &path).unwrap();
    let w = app.call("app.open", json!({"path": path}))["window"].clone();
    app.wait(&w, json!({"condition": "documents_at_least", "count": 1}));
    run_in(
        &mut app,
        &w,
        "ui.pane",
        json!({"pane": "left", "view": "sequences", "shown": true}),
    );
    let riff_row = wait_in_tree(&mut app, &w, "row Riff", |n| find_role(n, "row", "Riff"));
    assert_eq!(riff_row["value"], "verse idea, \u{2325}G", "{riff_row}");
    let riff_id = seq_id_named(&mut app, &w, "Riff");
    let tune_id = seq_id_named(&mut app, &w, "Tune");

    // 3. The slot shows Riff and plays it.
    let key = |app: &mut App, k: &str, mods: Value| {
        app.call("ui.key", json!({"window": w, "key": k, "modifiers": mods}));
    };
    key(&mut app, "g", json!(["option"]));
    wait_for_state(&mut app, &w, "document", |d| d["selected_seq"] == riff_id);
    wait_for_state(&mut app, &w, "transport", |t| t["playing"] == true);
    run_in(&mut app, &w, "transport.play_stop", json!({}));
    app.wait(&w, json!({"condition": "stopped"}));

    // 4. Step entry on Tune.
    click_role(&mut app, &w, "row", "Tune");
    wait_for_state(&mut app, &w, "document", |d| d["selected_seq"] == tune_id);
    key(&mut app, "t", json!([]));
    wait_for_editor(&mut app, &w, "step entry on", |e| !e["step"].is_null());

    // 5. The slot enters a reference to Riff and stays on Tune.
    key(&mut app, "g", json!(["option"]));
    wait_for_undo(&mut app, &w, "Step Entry");
    let doc = wait_for_state(&mut app, &w, "document", |d| {
        d["lanes"].as_array().is_some_and(|ls| {
            ls.iter()
                .any(|l| l["name"] == "Keys" && l["references"] == 1)
        })
    });
    assert_eq!(doc["selected_seq"], tune_id, "{doc}");

    // 6. T turns step entry off.
    key(&mut app, "t", json!([]));
    wait_for_editor(&mut app, &w, "step entry off", |e| e["step"].is_null());
    app.quit();
}

/// How many nodes (at any depth) have this role.
fn count_role(nodes: &Value, role: &str) -> usize {
    nodes.as_array().into_iter().flatten().fold(0, |n, node| {
        n + usize::from(node["role"] == role) + count_role(&node["children"], role)
    })
}

// ---- Slice 10o: the Piano Roll's audio region strip. The gain drag is in
// `gpui_drags_over_the_channel`. The roll's bar may be clipped at the Linux
// CI width, so the Audio toggle is left to the GPUI tests and M40/L46, as
// is the region move.

/// The nodes of the strip's group whose label starts with `prefix`.
fn strip_nodes(nodes: &Value, prefix: &str) -> Option<Vec<Value>> {
    let kids = children_of(nodes, "Audio Regions")?;
    Some(
        kids.as_array()?
            .iter()
            .filter(|n| n["label"].as_str().is_some_and(|l| l.starts_with(prefix)))
            .cloned()
            .collect(),
    )
}

/// Side `k` ("x", "y", "width" or "height") of node `n`'s frame.
fn side(n: &Value, k: &str) -> f64 {
    n["frame"][k].as_f64().unwrap_or_else(|| panic!("{k}: {n}"))
}

/// The middle of node `n`'s frame.
fn centre(n: &Value) -> (f64, f64) {
    (
        side(n, "x") + side(n, "width") / 2.0,
        side(n, "y") + side(n, "height") / 2.0,
    )
}

/// Clicks the middle of node `n` by point (the strip's nodes have no
/// press actions).
fn click_middle(app: &mut App, w: &Value, n: &Value) {
    let (x, y) = centre(n);
    app.call("ui.click", json!({"window": w, "point": {"x": x, "y": y}}));
}

/// README 44: the roll on the audio demo shows the strip "Audio 1-2" with
/// Loop's regions on screen (the roll's view holds the region at bar 1;
/// the one at bar 5 is out of view); M and S set that mixer strip's mute and solo (Undo
/// reverts the mute); a region click selects it with its track.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_the_region_strip_mutes_solos_and_selects() {
    let home = temp_home();
    let mut app = App::start(home.path(), false);
    let opened = app.call("app.new_demo", json!({"audio": true}));
    let w = opened["window"].clone();
    app.wait(&w, json!({"condition": "documents_at_least", "count": 1}));
    app.call(
        "command.run",
        json!({"id": "editors.piano_roll", "window": w}),
    );
    app.wait(
        &w,
        json!({"condition": "detail_kind", "kind": "piano_roll"}),
    );
    // The default bottom pane is too short for the notes, the Expression
    // pane and the strip: the strip gives way first (as Swift's container
    // did), so the Expression pane is turned off here.
    let toggle = wait_in_tree(&mut app, &w, "the Expression toggle", |n| {
        find_node(n, "Expression").filter(|b| b["role"] == "button")
    });
    click_middle(&mut app, &w, &toggle);
    let regions = wait_in_tree(&mut app, &w, "a strip region", |n| {
        strip_nodes(n, "Region ").filter(|r| !r.is_empty())
    });
    assert!(
        regions
            .iter()
            .all(|r| r["label"].as_str().unwrap().contains(" on Loop, "))
    );

    let mute = wait_in_tree(&mut app, &w, "Mute Audio 1-2", |n| {
        strip_nodes(n, "Mute Audio 1-2")?.pop()
    });
    click_middle(&mut app, &w, &mute);
    wait_for_state(&mut app, &w, "mixer", |m| {
        strip_named(m, "Audio 1-2")["mute"] == true
    });
    app.call("command.run", json!({"id": "edit.undo", "window": w}));
    wait_for_state(&mut app, &w, "mixer", |m| {
        strip_named(m, "Audio 1-2")["mute"] == false
    });

    let solo = wait_in_tree(&mut app, &w, "Solo Audio 1-2", |n| {
        strip_nodes(n, "Solo Audio 1-2")?.pop()
    });
    click_middle(&mut app, &w, &solo);
    wait_for_state(&mut app, &w, "mixer", |m| {
        strip_named(m, "Audio 1-2")["solo"] == true
    });
    let solo = wait_in_tree(&mut app, &w, "Solo lit", |n| {
        strip_nodes(n, "Solo Audio 1-2")?
            .pop()
            .filter(|s| s["value"] == "on")
    });
    click_middle(&mut app, &w, &solo);
    wait_for_state(&mut app, &w, "mixer", |m| {
        strip_named(m, "Audio 1-2")["solo"] == false
    });

    click_middle(&mut app, &w, &regions[0]);
    let s = selection(&mut app, &w);
    assert_eq!(s["events"].as_array().unwrap().len(), 1, "{s}");
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    let loop_id = doc["lanes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["name"] == "Loop")
        .map(|l| l["id"].clone())
        .expect("Loop");
    assert_eq!(s["lanes"][0]["lane"], loop_id, "{s}");
    app.quit();
}

// ---- Slice 10p: the Piano Roll's expression pane. Here a tap draws one
// point; a stroke is in `gpui_drags_over_the_channel`. The eraser is left
// to the GPUI tests and M41/L47, as is the Expression toggle (the roll's
// bar may be clipped at the Linux CI width).

/// README 45: ⌘1 on the demo shows the pane "Expression: Per-Note Pitch
/// Bend" under the notes; a note clicked, a tap over it in the pane is one
/// "Draw Expression" step (Undo reverts it); "Bend ▾" › Registered 74
/// (Timbre) shows that kind.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_the_expression_pane_draws_and_changes_kind() {
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());
    app.call(
        "command.run",
        json!({"id": "editors.piano_roll", "window": w}),
    );
    app.wait(
        &w,
        json!({"condition": "detail_kind", "kind": "piano_roll"}),
    );
    let pane = wait_in_tree(&mut app, &w, "the expression pane", |n| {
        find_node(n, "Expression: Per-Note Pitch Bend")
    });
    let note = wait_in_tree(&mut app, &w, "a roll note", |n| {
        children_of(n, "Piano Roll")?
            .as_array()?
            .iter()
            .find(|e| e["label"].as_str().is_some_and(|l| l.starts_with("Note ")))
            .cloned()
    });
    // The note is the selection and its track the edit track.
    click_middle(&mut app, &w, &note);
    let s = selection(&mut app, &w);
    assert_eq!(s["events"].as_array().unwrap().len(), 1, "{s}");

    let num = |v: &Value, k: &str| v["frame"][k].as_f64().unwrap();
    let x = num(&note, "x") + (num(&note, "width") / 2.0).min(4.0);
    let y = num(&pane, "y") + 10.0;
    app.call("ui.click", json!({"window": w, "point": {"x": x, "y": y}}));
    wait_for_undo(&mut app, &w, "Draw Expression");
    app.call("command.run", json!({"id": "edit.undo", "window": w}));
    wait_for_state(&mut app, &w, "document", |d| {
        d["undo"].as_str() != Some("Draw Expression")
    });

    let side = wait_in_tree(&mut app, &w, "Bend", |n| find_node(n, "Bend"));
    click_middle(&mut app, &w, &side);
    let timbre = wait_in_tree(&mut app, &w, "Registered 74 (Timbre)", |n| {
        find_node(n, "Registered 74 (Timbre)")
    });
    click_middle(&mut app, &w, &timbre);
    wait_in_tree(&mut app, &w, "the Timbre pane", |n| {
        find_node(n, "Expression: Registered 74 (Timbre)")
    });
    app.quit();
}

/// Plan 5g-2 (spec §13 5g-2, README 252): MPE injected into an armed MPE
/// track while recording lands as notes with per-note bend and timbre and
/// poly pressure; the lane and destination settings show in
/// `state.get document`; nothing was dropped. Offline device, no port.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_records_mpe_as_per_note_expression() {
    use core_engine::fixtures::{Builder, Q};
    use core_model::command::{Command, LaneCmd, SequenceCmd};
    use core_model::event::{EventBody, PerNoteKind};
    use core_model::lane::LaneInput;
    use core_model::sequence::SeqLength;
    use core_model::time::Tick;
    let home = temp_home();
    let mut app = App::start(home.path(), false);
    let mut b = Builder::new();
    let synth = b.dest("Synth", "builtin:synth", 0).unwrap();
    let (seq, keys) = b.sequence("MPE", "Keys", Some(synth)).unwrap();
    b.run(Command::Lane(LaneCmd::SetInput {
        seq,
        lane: keys,
        input: Some(LaneInput::Midi {
            port: Some("MPE Keys".into()),
            channel: None,
        }),
    }))
    .unwrap();
    b.run(Command::Sequence(SequenceCmd::SetLength {
        seq,
        length: SeqLength::Locked(Tick(8 * Q)),
    }))
    .unwrap();
    let path = home.path().join("Mpe.vizdaw");
    core_model::file::save(&b.finish(), &path).unwrap();
    let w = app.call("app.open", json!({"path": path}))["window"].clone();
    app.wait(&w, json!({"condition": "documents_at_least", "count": 1}));
    app.call("command.run", json!({"id": "lane.set_mpe", "params": {"seq": seq.0, "lane": keys.0, "zone": "lower"}, "window": w}));
    app.call("command.run", json!({"id": "destination.set_mpe", "params": {"dest": synth.0, "zone": "lower"}, "window": w}));
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    assert_eq!(
        lane_named(&mut app, &w, "Keys")["mpe"],
        json!({"zone": "lower", "members": 15, "bend_range": 48})
    );
    let dest = doc["destinations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["name"] == "Synth")
        .cloned();
    assert_eq!(
        dest.clone().map(|d| d["mpe"]["zone"].clone()),
        Some(json!("lower")),
        "{doc}"
    );
    assert!(
        dest.is_some_and(|d| d.get("midi_volume").is_some()),
        "5g-1b's keys stay: {doc}"
    );
    app.call(
        "command.run",
        json!({"id": "transport.arm_previous", "window": w}),
    );
    app.call("command.run", json!({"id": "record.set", "params": {"replace": true, "loop": false, "pre_roll": 0, "count_in": 0}, "window": w}));
    app.call(
        "command.run",
        json!({"id": "transport.record", "window": w}),
    );
    wait_for_record(&mut app, &w, |r| {
        r["recording"] == true && r["frames"].as_u64() >= Some(24_000)
    });
    let inject = |app: &mut App, hex: &str| {
        app.call(
            "command.run",
            json!({"id": "midi.inject", "params": {"port": "MPE Keys", "bytes": hex}, "window": w}),
        );
    };
    inject(&mut app, "e1 00 50 b1 4a 30 d1 20 91 3c 64");
    wait_for_record(&mut app, &w, |r| r["frames"].as_u64() >= Some(48_000));
    inject(&mut app, "e1 10 60 d1 40 b1 4a 7f");
    wait_for_record(&mut app, &w, |r| r["frames"].as_u64() >= Some(72_000));
    inject(&mut app, "81 3c 00");
    wait_for_record(&mut app, &w, |r| r["recording"] == false);
    wait_for_undo(&mut app, &w, "Record");
    let input = app.call("state.get", json!({"target": "input", "window": w}));
    assert_eq!(
        (
            input["per_note_dropped"].clone(),
            input["mpe_stolen"].clone()
        ),
        (json!(0), json!(0)),
        "{input}"
    );
    app.call("command.run", json!({"id": "file.save", "window": w}));
    let doc = core_model::file::load(&path).unwrap();
    let l = doc
        .sequence(seq)
        .unwrap()
        .lanes
        .iter()
        .find(|l| l.id == keys)
        .unwrap();
    let events: Vec<_> = l.active().unwrap().events.values().cloned().collect();
    let n = events
        .iter()
        .find(|e| matches!(e.body, EventBody::Note { pitch: 60, .. }))
        .expect("the note");
    let EventBody::Note { per_note, .. } = &n.body else {
        unreachable!()
    };
    let kinds: Vec<PerNoteKind> = per_note.iter().map(|p| p.kind).collect();
    assert!(
        kinds.contains(&PerNoteKind::PitchBend) && kinds.contains(&PerNoteKind::Registered(74)),
        "{per_note:?}"
    );
    assert!(
        per_note
            .iter()
            .any(|p| p.kind == PerNoteKind::PitchBend && p.offset.0 == 0),
        "the start bend"
    );
    assert!(
        per_note
            .iter()
            .any(|p| p.kind == PerNoteKind::PitchBend && p.offset.0 > 0),
        "the later bend"
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e.body, EventBody::PolyPressure { pitch: 60, .. })),
        "pressure"
    );
    assert_eq!(l.mpe.map(|m| m.members), Some(15));
    app.quit();
}

// ---- Slice 10q: drags over the channel.

/// Drags from window point `from` by `by` points through `ui.drag`.
fn drag_by(app: &mut App, w: &Value, from: (f64, f64), by: (f64, f64)) {
    let to = (from.0 + by.0, from.1 + by.1);
    let r = app.call(
        "ui.drag",
        json!({
            "window": w,
            "from": {"x": from.0, "y": from.1},
            "to": {"x": to.0, "y": to.1},
            "steps": 8,
        }),
    );
    assert_eq!(r["events"], 10, "{r}");
}

/// The document's undo label now (null when there is nothing to undo).
fn undo_label(app: &mut App, w: &Value) -> Value {
    app.call("state.get", json!({"target": "document", "window": w}))["undo"].clone()
}

/// The last edit is one step named `label`: Undo leaves `before`.
fn undo_one_step(app: &mut App, w: &Value, label: &str, before: &Value) {
    wait_for_undo(app, w, label);
    app.call("command.run", json!({"id": "edit.undo", "window": w}));
    wait_for_state(app, w, "document", |d| d["undo"] == *before);
}

/// Real drags through `ui.drag` on the real core: the arrangement's ruler
/// selects a time range (README 85), a block moves, a stroke over a note
/// in the Expression pane draws (README 45), and an imported tone's region
/// takes its gain and fade in from its handles (README 119-120) in the
/// arrangement, and its gain in the Piano Roll's strip. Each is one undo
/// step; the arrangement's handle edits are in the saved song.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_drags_over_the_channel() {
    use core_model::event::EventBody;
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());

    // README 85: 40 to 200 points at the default 384 ticks a point.
    let canvas = wait_in_tree(&mut app, &w, "the arrangement", |n| {
        find_group(n, "Arrangement")
    });
    let at = (side(&canvas, "x") + 40.0, side(&canvas, "y") + 10.0);
    drag_by(&mut app, &w, at, (160.0, 0.0));
    let s = wait_for_state(&mut app, &w, "selection", |s| s["time_range"].is_object());
    assert_eq!(s["time_range"], json!({"start": 15_360, "end": 76_800}));

    // A MIDI region's body: 160 points are 61 440 ticks, one bar. Bar 1's
    // Chords region moves onto bar 2 (overlapping regions are allowed), so
    // no region is left at bar 1 until the undo.
    let before = undo_label(&mut app, &w);
    let bar_1 = format!("{CHORDS_REGION}bar 1");
    let region = wait_for_node(&mut app, &w, &bar_1);
    let x = side(&region, "x");
    let at = (x + 20.0, centre(&region).1);
    drag_by(&mut app, &w, at, (160.0, 0.0));
    wait_in_tree(&mut app, &w, "the moved region", |n| {
        find_node(n, &bar_1).is_none().then_some(())
    });
    undo_one_step(&mut app, &w, "Move Region", &before);
    wait_in_tree(&mut app, &w, "the region back", |n| {
        find_node(n, &bar_1).filter(|b| (side(b, "x") - x).abs() < 1.0)
    });

    // README 45: a stroke over the clicked note in the Expression pane,
    // which is on by default.
    select_chords(&mut app, &w);
    app.call(
        "command.run",
        json!({"id": "editors.piano_roll", "window": w}),
    );
    app.wait(
        &w,
        json!({"condition": "detail_kind", "kind": "piano_roll"}),
    );
    // One clear of the Expression pane, which can cover part of the lowest.
    let note = wait_in_tree(&mut app, &w, "a roll note 50 points wide", |n| {
        let pane = side(&find_node(n, "Expression: Per-Note Pitch Bend")?, "y");
        children_of(n, "Piano Roll")?
            .as_array()?
            .iter()
            .find(|e| {
                e["label"].as_str().is_some_and(|l| l.starts_with("Note "))
                    && side(e, "width") >= 50.0
                    && side(e, "y") + side(e, "height") <= pane
            })
            .cloned()
    });
    click_middle(&mut app, &w, &note);
    let s = selection(&mut app, &w);
    assert_eq!(s["events"].as_array().unwrap().len(), 1, "{note}: {s}");
    let pane = wait_for_node(&mut app, &w, "Expression: Per-Note Pitch Bend");
    let at = (side(&note, "x") + 4.0, side(&pane, "y") + 10.0);
    drag_by(&mut app, &w, at, (40.0, 0.0));
    undo_one_step(&mut app, &w, "Draw Expression", &before);
    // Closed: the strip's step opens the roll on the sequence.
    run_in(&mut app, &w, "editors.close_detail", json!({}));

    // README 119-120: 2 s of tone at bar 1 of a new track. The bottom pane
    // is hidden, so the new track is on screen in a small window too.
    let tone = home.path().join("tone.caf");
    audio_file(&tone, 96_000);
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    let seq = doc["selected_seq"].as_u64().unwrap();
    let r = app.call(
        "command.run",
        json!({"id": "media.import", "params": {"path": tone, "seq": seq, "tick": 0}, "window": w}),
    );
    assert_eq!(r["undo"], "Import Audio", "{r}");
    run_in(
        &mut app,
        &w,
        "ui.pane",
        json!({"pane": "bottom", "shown": false}),
    );
    wait_for_state(&mut app, &w, "layout", |l| {
        layout_pane(l, "arrange", "bottom")["shown"] == false
    });
    // The top edge's middle, 20 points up: +5 dB at 0.25 dB a point.
    let region = wait_for_label_like(&mut app, &w, "Region tone on ", "gain 0.0 dB");
    let at = (centre(&region).0, side(&region, "y") + 1.0);
    drag_by(&mut app, &w, at, (0.0, -20.0));
    let region = wait_for_label_like(&mut app, &w, "Region tone on ", "gain +5.0 dB");
    wait_for_undo(&mut app, &w, "Region Gain");
    // The top left corner, 40 points right.
    let at = (side(&region, "x") + 1.0, side(&region, "y") + 2.0);
    drag_by(&mut app, &w, at, (40.0, 0.0));
    wait_for_undo(&mut app, &w, "Fade In");
    wait_for_label_like(&mut app, &w, "Region tone on ", "gain +5.0 dB, fades");

    let path = home.path().join("dragged.vizdaw");
    run_in(&mut app, &w, "file.save_as", json!({"path": path}));
    let saved = core_model::file::load(&path).unwrap();
    let regions: Vec<(f32, u64)> = saved
        .sequences()
        .values()
        .flat_map(|s| &s.lanes)
        .filter_map(|l| l.active())
        .flat_map(|t| t.events.values())
        .filter_map(|e| match &e.body {
            EventBody::AudioRegion {
                gain_db, fade_in, ..
            } => Some((*gain_db, fade_in.length_frames)),
            _ => None,
        })
        .collect();
    let [(gain, fade)] = regions[..] else {
        panic!("one region: {regions:?}");
    };
    assert!((gain - 5.0).abs() < 1e-3, "{gain}");
    assert!(fade > 0, "{fade}");

    // The Piano Roll's strip. A click below the tracks clears the
    // selection, so the roll opens on the sequence. The Expression pane
    // goes off: it leaves the strip no room in the default bottom pane.
    let canvas = wait_in_tree(&mut app, &w, "the arrangement", |n| {
        find_group(n, "Arrangement")
    });
    let (x, y) = (
        side(&canvas, "x") + 30.0,
        side(&canvas, "y") + side(&canvas, "height") - 10.0,
    );
    app.call("ui.click", json!({"window": w, "point": {"x": x, "y": y}}));
    wait_for_state(&mut app, &w, "selection", |s| s["lanes"] == json!([]));
    app.call(
        "command.run",
        json!({"id": "editors.piano_roll", "window": w}),
    );
    wait_for_editor(&mut app, &w, "the roll on the sequence", |e| {
        e["detail"]["kind"] == "piano_roll"
            && e["detail"]["seq"] == seq
            && e["detail"]["lane"].is_null()
    });
    let toggle = wait_in_tree(&mut app, &w, "the Expression toggle", |n| {
        find_node(n, "Expression").filter(|b| b["role"] == "button")
    });
    click_middle(&mut app, &w, &toggle);
    let in_strip = |n: &Value, gain: &str| {
        strip_nodes(n, "Region tone on ")?
            .into_iter()
            .find(|r| r["label"].as_str().is_some_and(|l| l.contains(gain)))
    };
    let region = wait_in_tree(&mut app, &w, "the strip's region", |n| {
        in_strip(n, "gain +5.0 dB").filter(|r| side(r, "height") >= 7.0)
    });
    let at = (centre(&region).0, side(&region, "y") + 1.0);
    drag_by(&mut app, &w, at, (0.0, -12.0));
    wait_in_tree(&mut app, &w, "the strip's region at +8 dB", |n| {
        in_strip(n, "gain +8.0 dB")
    });
    undo_one_step(&mut app, &w, "Region Gain", &json!("Fade In"));
    wait_in_tree(&mut app, &w, "the strip's region back", |n| {
        in_strip(n, "gain +5.0 dB")
    });
    // The arrangement's two drags were one step each.
    undo_one_step(&mut app, &w, "Fade In", &json!("Region Gain"));
    undo_one_step(&mut app, &w, "Region Gain", &json!("Import Audio"));
    app.quit();
}

// ---- Stems import: a folder of stems over the channel.

/// Makes the folder "Test Song" in `parent`: Vocals, Drums and Bass, each a
/// 16-bit 48 kHz WAV of 32 beats and a MIDI file of the same beats, and
/// `mix.ogg`, which is no audio. The drums' groove and the bass say that beat
/// 1 (from 0) is the first downbeat. With `tempo`, each MIDI file gives every
/// beat a tempo of its own, the first far from the rest; else none has any.
fn stems_folder(parent: &std::path::Path, tempo: bool) -> PathBuf {
    use core_engine::midi1::Midi1Msg;
    use core_io::smf::{Division, SmfEvent, SmfFile, SmfTrack, write};
    const BEATS: u32 = 32;
    const TPQ: u64 = 480;
    let dir = parent.join("Test Song");
    std::fs::create_dir_all(&dir).unwrap();
    // Microseconds a beat: 151.3 BPM, then 133.0 to 134.3.
    let micros: Vec<u32> = (0..BEATS)
        .map(|b| match b {
            0 => 151.3,
            _ => 133.0 + f64::from(b) / 32.0 + f64::from(b % 2) * 0.4,
        })
        .map(|bpm| (60_000_000.0 / bpm).round() as u32)
        .collect();
    let length: u64 = micros.iter().map(|m| u64::from(*m)).sum();
    let frames = usize::try_from(length * 48 / 1000).unwrap();
    let meta = |kind: u8, data: &[u8]| SmfEvent::Meta {
        kind,
        data: data.to_vec(),
    };
    for name in ["Vocals", "Drums", "Bass"] {
        wav(&dir.join(format!("Test Song ({name}).wav")), frames, 0.1);
        let mut events = Vec::new();
        for (b, us) in (0..BEATS).zip(&micros) {
            let at = u64::from(b) * TPQ;
            if tempo {
                events.push((at, meta(0x51, &us.to_be_bytes()[1..])));
            }
            let Some(beat) = b.checked_sub(1) else {
                continue;
            };
            // Kick and snare on the beats; else a new note on each downbeat.
            let pitch = match (name, beat % 4) {
                ("Drums", 0 | 2) => 36,
                ("Drums", _) => 38,
                (_, 0) => 33 + u8::try_from(beat / 4).unwrap(),
                _ => continue,
            };
            let channel = if name == "Drums" { 9 } else { 0 };
            let on = Midi1Msg::three(0x90 | channel, pitch, 100);
            let off = Midi1Msg::three(0x80 | channel, pitch, 0);
            events.push((at, SmfEvent::Channel(on)));
            events.push((at + TPQ - 20, SmfEvent::Channel(off)));
        }
        events.push((u64::from(BEATS) * TPQ, meta(0x2F, &[])));
        let file = SmfFile {
            format: 1,
            division: Division::Ppq(u16::try_from(TPQ).unwrap()),
            tracks: vec![SmfTrack { events }],
        };
        let path = dir.join(format!("Test Song ({name}).mid"));
        std::fs::write(path, write(&file).unwrap()).unwrap();
    }
    std::fs::write(dir.join("mix.ogg"), b"not audio").unwrap();
    dir
}

/// Every path under `dir` with its file's content (`None`: a folder).
fn folder_contents(dir: &std::path::Path) -> Vec<(PathBuf, Option<Vec<u8>>)> {
    let mut paths = Vec::new();
    walk(dir, &mut paths);
    paths.sort();
    paths
        .into_iter()
        .map(|p| {
            let content = (!p.is_dir()).then(|| std::fs::read(&p).unwrap());
            (p, content)
        })
        .collect()
}

/// `dir` holds what it held at `before`: the same names, sizes and bytes.
fn assert_same_folder(dir: &std::path::Path, before: &[(PathBuf, Option<Vec<u8>>)]) {
    let after = folder_contents(dir);
    let sizes = |c: &[(PathBuf, Option<Vec<u8>>)]| -> Vec<(PathBuf, Option<usize>)> {
        c.iter()
            .map(|(p, b)| (p.clone(), b.as_ref().map(Vec::len)))
            .collect()
    };
    assert_eq!(sizes(&after), sizes(before), "the folder's files changed");
    for ((path, now), (_, then)) in after.iter().zip(before) {
        assert!(now == then, "{} has other bytes", path.display());
    }
}

/// File > Import Stems Folder… over the channel, on the real core. No `path`
/// needs the Open dialog. With one, the folder is a new project: each stem
/// with its MIDI track below it, the stems on and the MIDI muted with no
/// destination, the first downbeat on a bar line and nothing to undo.
/// `track.set_instrument` gives the bass's MIDI track a synth, changes no
/// mute, and is one undo step. The song plays and stops with no alert, and
/// the user's folder is as it was.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_imports_a_stems_folder() {
    use core_control::ErrorCode;
    let home = temp_home();
    let dir = stems_folder(home.path(), true);
    let before = folder_contents(&dir);
    assert_eq!(before.len(), 7, "three pairs and mix.ogg");
    let (mut app, w) = start_demo(home.path());
    let windows = window_numbers(&mut app);

    let e = app.call_err(
        "command.run",
        json!({"id": "file.import_stems", "params": {}, "window": w}),
    );
    assert_eq!(e.code, ErrorCode::DialogRequired, "{e:?}");
    assert!(e.message.contains("Open"), "{e:?}");
    assert_eq!(window_numbers(&mut app), windows, "the refusal opened one");

    // The import: a new project in a window of its own.
    let demo = app.call("state.get", json!({"target": "document", "window": w}));
    let r = run_in(&mut app, &w, "file.import_stems", json!({"path": dir}));
    assert!(r["doc"].is_string() && r["doc"] != demo["doc"], "{r}");
    let song = r["window"].clone();
    assert!(song.is_i64() && song != w, "{r}");
    let now = window_numbers(&mut app);
    assert_eq!(now.len(), windows.len() + 1, "{now:?}");
    assert!(now.iter().any(|(number, _)| *number == song), "{now:?}");
    let report = r["report"].to_string();
    assert!(report.contains("mix.ogg"), "{report}");
    assert!(
        report.contains("Moved later by 3 beats so the first downbeat is on a bar line"),
        "{report}"
    );

    // Its tracks.
    let doc = app.call("state.get", json!({"target": "document", "window": song}));
    assert_eq!(doc["doc"], r["doc"], "{doc}");
    assert_eq!(doc["undo"], Value::Null, "{doc}");
    let lanes = doc["lanes"].as_array().unwrap().clone();
    let names: Vec<&str> = lanes.iter().filter_map(|l| l["name"].as_str()).collect();
    assert_eq!(
        names,
        [
            "Vocals",
            "Vocals MIDI",
            "Drums",
            "Drums MIDI",
            "Bass",
            "Bass MIDI"
        ]
    );
    for pair in lanes.chunks(2) {
        let (audio, midi) = (&pair[0], &pair[1]);
        assert_eq!(audio["kind"], "audio", "{audio}");
        assert_eq!(audio["mute"], false, "{audio}");
        assert_eq!(audio["regions"], 1, "{audio}");
        assert_eq!(midi["kind"], "midi", "{midi}");
        assert_eq!(midi["mute"], true, "{midi}");
        assert_eq!(midi["destination"], Value::Null, "{midi}");
        assert!(midi["events"].as_u64().unwrap() > 0, "{midi}");
    }

    // A synth on Bass MIDI: one step, and no mute changes.
    let mutes = |d: &Value| -> Vec<Value> {
        let lanes = d["lanes"].as_array().unwrap();
        lanes.iter().map(|l| l["mute"].clone()).collect()
    };
    let r = run_in(
        &mut app,
        &song,
        "track.set_instrument",
        json!({"seq": doc["selected_seq"], "lane": lanes[5]["id"], "plugin": "built-in-synth"}),
    );
    assert_eq!(r["undo"], "Set Track Instrument", "{r}");
    let with = app.call("state.get", json!({"target": "document", "window": song}));
    assert_eq!(with["undo"], "Set Track Instrument", "{with}");
    assert_eq!(with["lanes"][5]["destination"], "Built-in Synth", "{with}");
    assert_eq!(mutes(&with), mutes(&doc), "{with}");
    run_in(&mut app, &song, "edit.undo", json!({}));
    let undone = wait_for_state(&mut app, &song, "document", |d| d["undo"].is_null());
    assert_eq!(undone["lanes"][5]["destination"], Value::Null, "{undone}");
    assert_eq!(mutes(&undone), mutes(&doc), "{undone}");

    // Played into the stems, which start at beat 4 of bar 1, and stopped there.
    run_in(&mut app, &song, "transport.play_stop", json!({}));
    app.wait(
        &song,
        json!({"condition": "tick_at_least", "tick": 4 * 15_360}),
    );
    run_in(&mut app, &song, "transport.play_stop", json!({}));
    app.wait(&song, json!({"condition": "stopped"}));
    let t = app.call("state.get", json!({"target": "transport", "window": song}));
    assert!(
        t["tick"].as_i64().unwrap() < 32 * 15_360,
        "it stopped by itself, at the end: {t}"
    );
    let ws = app.call("state.get", json!({"target": "windows"}));
    assert_eq!(ws["alerts"], json!([]), "{ws}");
    let doc = app.call("state.get", json!({"target": "document", "window": song}));
    assert_eq!(doc["alert"], Value::Null, "{doc}");

    app.quit();
    assert_same_folder(&dir, &before);
}

/// What a stems folder itself rules out is refused before a project is made:
/// MIDI with no tempo and none given, a name that is no track, and a stem with
/// no audio. The first imports with a `tempo`, the last with that track left
/// out.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_refuses_a_stems_folder_it_cannot_import() {
    use core_control::ErrorCode;
    let home = temp_home();
    let dir = stems_folder(home.path(), true);
    let no_tempo = stems_folder(&home.path().join("no tempo"), false);
    let (mut app, w) = start_demo(home.path());
    let windows = window_numbers(&mut app);
    let refused = |app: &mut App, params: Value, code: ErrorCode, message: &str| {
        let e = app.call_err(
            "command.run",
            json!({"id": "file.import_stems", "params": params, "window": w}),
        );
        assert_eq!((e.code, e.message.as_str()), (code, message), "{params}");
        assert_eq!(window_numbers(app), windows, "{message}: a window opened");
    };

    refused(
        &mut app,
        json!({"path": no_tempo}),
        ErrorCode::InvalidParams,
        "file.import_stems: the MIDI gives no tempo: give `tempo`, from 5 to 999 BPM",
    );
    refused(
        &mut app,
        json!({"path": dir, "leave_out": "Flute"}),
        ErrorCode::InvalidParams,
        "file.import_stems: `leave_out`: there is no track named Flute in this folder",
    );
    // The drums' WAV is a header alone.
    let drums = dir.join("Test Song (Drums).wav");
    std::fs::remove_file(&drums).unwrap();
    wav(&drums, 0, 0.0);
    refused(
        &mut app,
        json!({"path": dir}),
        ErrorCode::Failed,
        "Import Failed: Test Song (Drums).wav holds no audio.",
    );

    // The same folders, with what was wrong put right.
    let mut imported = |params: Value| -> Vec<String> {
        let r = run_in(&mut app, &w, "file.import_stems", params);
        let tracks = track_list(&mut app, &r["window"]);
        tracks.into_iter().map(|(_, name)| name).collect()
    };
    assert_eq!(
        imported(json!({"path": dir, "leave_out": "Drums"})),
        ["Vocals", "Vocals MIDI", "Bass", "Bass MIDI"]
    );
    assert_eq!(
        imported(json!({"path": no_tempo, "tempo": "120"})).len(),
        6,
        "every track"
    );
    app.quit();
}

/// The role of the icon drawn in the node labelled `label` (outside the
/// bottom pane, whose toggle shares a name with the pane): the entry of
/// `tree["icons"]` whose centre is in the node's frame. None when there is
/// none; the node must hold at most one.
fn icon_at(tree: &Value, label: &str) -> Option<String> {
    let node = find_node_outside(&tree["nodes"], label, "Bottom Pane")?;
    let f = &node["frame"];
    let (x, y) = (f["x"].as_f64()?, f["y"].as_f64()?);
    let (w, h) = (f["width"].as_f64()?, f["height"].as_f64()?);
    let inside: Vec<String> = tree["icons"]
        .as_array()?
        .iter()
        .filter(|i| {
            let g = &i["frame"];
            let cx = g["x"].as_f64().unwrap() + g["width"].as_f64().unwrap() / 2.;
            let cy = g["y"].as_f64().unwrap() + g["height"].as_f64().unwrap() / 2.;
            (x..=x + w).contains(&cx) && (y..=y + h).contains(&cy)
        })
        .map(|i| i["icon"].as_str().unwrap().to_owned())
        .collect();
    assert!(inside.len() <= 1, "{label} holds {inside:?}");
    inside.into_iter().next()
}

/// The icon of the Arrow, Pencil and Eraser, and of the transport bar's
/// buttons, as a list of (label, icon role).
const TOOL_AND_BAR_ICONS: [(&str, &str); 9] = [
    ("Arrow", "tool.arrow"),
    ("Pencil", "tool.pencil"),
    ("Eraser", "tool.eraser"),
    ("Return to Start", "transport.return-to-zero"),
    ("Rewind", "transport.rewind"),
    ("Fast Forward", "transport.fast-forward"),
    ("Play", "transport.play"),
    ("Record", "transport.record"),
    ("Loop", "mode.loop"),
];

/// Polls the tree until every label of [`TOOL_AND_BAR_ICONS`] shows its
/// icon; on the deadline the last answer is in the failure.
fn wait_for_icons(app: &mut App, window: &Value, when: &str) -> Value {
    let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
    loop {
        let tree = app.call("ui.tree", json!({"window": window}));
        let seen: Vec<_> = TOOL_AND_BAR_ICONS
            .iter()
            .map(|(label, _)| icon_at(&tree, label))
            .collect();
        let want: Vec<_> = TOOL_AND_BAR_ICONS
            .iter()
            .map(|(_, icon)| Some((*icon).to_owned()))
            .collect();
        if seen == want {
            return tree;
        }
        assert!(
            Instant::now() < deadline,
            "{when}: after {WAIT_MS} ms the icons are {seen:?}, not {want:?}"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// The tools and the transport buttons are icons: the tree's `icons` has
/// each in its button's frame, a click on Pencil selects it and keeps its
/// icon, and the six themes change no name and no icon.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_draws_the_icons_over_the_channel() {
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());
    // The cluster and the loop button, with nothing to fold into ».
    run_in(
        &mut app,
        &w,
        "ui.set_transport_bar",
        json!({"items": "cluster,loop,replace_overdub,record_options,panes"}),
    );
    // 1. The tools and the buttons, each with its icon.
    wait_in_tree(&mut app, &w, "the Pencil", |n| {
        find_node_outside(n, "Pencil", "Bottom Pane")
    });
    wait_for_icons(&mut app, &w, "at the start");

    // 2. Pencil by its ID: it is selected, Arrow is not, the icon stays.
    let pencil = wait_in_tree(&mut app, &w, "the arrangement's Pencil", |n| {
        find_node_outside(n, "Pencil", "Bottom Pane")
    });
    app.call("ui.click", json!({"window": w, "element": pencil["id"]}));
    wait_for_editor(&mut app, &w, "the pencil", |e| e["tool"] == "pencil");
    let tree = wait_for_icons(&mut app, &w, "after the click");
    let selected = |label: &str| {
        find_node_outside(&tree["nodes"], label, "Bottom Pane").map(|n| n["selected"] == true)
    };
    assert_eq!(selected("Pencil"), Some(true), "{tree}");
    assert_eq!(selected("Arrow"), Some(false), "{tree}");
    assert_eq!(icon_at(&tree, "Pencil").as_deref(), Some("tool.pencil"));

    // 3. Each theme: the same names, the same icons.
    for theme in [
        "classic-light",
        "studio-dark",
        "flat",
        "console",
        "symbiotic",
        "eg13",
    ] {
        let r = run_in(&mut app, &w, "ui.theme", json!({"theme": theme}));
        assert_eq!(r["status"], format!("theme {theme}"), "{r}");
        let tree = wait_for_icons(&mut app, &w, theme);
        for (label, _) in TOOL_AND_BAR_ICONS {
            assert!(
                find_node_outside(&tree["nodes"], label, "Bottom Pane").is_some(),
                "{theme}: no {label}"
            );
        }
        let pencil = find_node_outside(&tree["nodes"], "Pencil", "Bottom Pane").unwrap();
        assert_eq!(pencil["selected"], true, "{theme}: {pencil}");
    }

    // 4. Record mode and Follow: their own drawings; the command flips the
    // mode and its label and icon follow.
    let wait_icon = |app: &mut App, label: &str, role: &str| {
        let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
        loop {
            let tree = app.call("ui.tree", json!({"window": w}));
            let seen = icon_at(&tree, label);
            if seen.as_deref() == Some(role) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "{label}: after {WAIT_MS} ms the icon is {seen:?}, not {role}"
            );
            std::thread::sleep(Duration::from_millis(200));
        }
    };
    wait_icon(&mut app, "Record mode: Overdub", "record.overdub");
    wait_icon(&mut app, "Follow", "view.follow");
    run_in(&mut app, &w, "transport.overdub", json!({}));
    wait_icon(&mut app, "Record mode: Replace", "record.replace");
    app.quit();
}

/// Slice s88 Task 4: the keyboard is refused on its Main port (the message
/// names its "DAW" port); added on its DAW port, a track picked in the
/// arrangement lights its strip's select button (`0x42` with value 1 at the
/// strip's slot: its place in the mixer's order, master left out).
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_the_keyboard_follows_the_arrangement_and_refuses_its_main_port() {
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());
    let main = "KONTROL S88 MK3 Main";
    let e = app.call_err(
        "command.run",
        json!({"id": "surface.add", "window": w,
               "params": {"type": "kontrol_mk3", "input": main, "output": main}}),
    );
    assert!(
        e.message.contains(main) && e.message.contains("“DAW” port"),
        "{e}"
    );
    let st = app.call("state.get", json!({"target": "surfaces", "window": w}));
    assert!(
        st["surfaces"].as_array().is_some_and(|s| s.is_empty()),
        "nothing was added: {st}"
    );

    let port = "KONTROL S88 MK3 DAW";
    app.call(
        "command.run",
        json!({"id": "surface.add", "window": w,
               "params": {"type": "kontrol_mk3", "input": port, "output": port}}),
    );
    let st = app.call("state.get", json!({"target": "surfaces", "window": w}));
    let id = st["surfaces"][0]["id"].as_u64().unwrap();
    app.call(
        "command.run",
        json!({"id": "surface.inject", "window": w,
               "params": {"surface": id, "bytes": "bf 01 04"}}),
    );
    let header = "f0 00 21 09 00 00 44 43 01 00";
    // The first refresh ends with the last slot's lines (its select off
    // among them): only then is the log free of the refresh's own lines
    // (`messages` keeps the last 64).
    let last_slot = format!("{header} 42 00 07 f7");
    let st = wait_for_state(&mut app, &w, "surfaces", |s| {
        s["surfaces"][0]["online"] == true
            && s["feedback"][0]["messages"]
                .as_array()
                .is_some_and(|m| m.iter().any(|x| x.as_str() == Some(last_slot.as_str())))
    });
    let select_on = format!("{header} 42 01 ");
    assert!(
        !st["feedback"][0]["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m.as_str().is_some_and(|t| t.starts_with(&select_on))),
        "no strip is selected yet: {st}"
    );

    select_chords(&mut app, &w);
    let l = app.call("state.get", json!({"target": "layout", "window": w}));
    let strip = l["left_strip"].as_u64().unwrap_or_else(|| panic!("{l}"));
    let m = mixer_state(&mut app, &w);
    let slot = m["strips"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["kind_colour"] != "master")
        .position(|s| s["id"].as_u64() == Some(strip))
        .unwrap_or_else(|| panic!("no strip {strip} in {m}"));
    assert!(slot < 8, "Chords' strip is in the first bank: {m}");
    // `kontrol::sysex(0x42, 1, slot, &[])` as hex.
    let lit = format!("{header} 42 01 {slot:02x} f7");
    wait_for_state(&mut app, &w, "surfaces", |s| {
        s["feedback"][0]["messages"]
            .as_array()
            .is_some_and(|m| m.iter().any(|x| x.as_str() == Some(lit.as_str())))
    });
    app.call(
        "command.run",
        json!({"id": "surface.remove", "window": w, "params": {"surface": id}}),
    );
    app.quit();
}

/// Every value of key `key` anywhere in `v`.
fn values_of<'a>(v: &'a Value, key: &str, out: &mut Vec<&'a Value>) {
    match v {
        Value::Object(o) => {
            for (k, x) in o {
                if k == key {
                    out.push(x);
                }
                values_of(x, key, out);
            }
        }
        Value::Array(a) => a.iter().for_each(|x| values_of(x, key, out)),
        _ => {}
    }
}

/// Slice s88 Task 10: a loop range set over the channel is one undo step,
/// Loop plays it (the real core, offline audio), a save keeps it in
/// the current format, and Undo clears it.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_loops_a_set_range_over_the_channel() {
    const START: i64 = 61_440;
    const END: i64 = 122_880;
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());
    let range = json!({"start": START, "end": END});
    let r = run_in(&mut app, &w, "transport.set_loop_range", range.clone());
    assert_eq!(r["undo"], "Set Loop Range", "{r}");
    let d = app.call("state.get", json!({"target": "document", "window": w}));
    assert_eq!(d["loop_range"], range, "{d}");
    assert_eq!(d["undo"], "Set Loop Range", "{d}");

    // Locate to 110000 (2.4.155 in the demo's 4/4) in the Position field.
    app.call(
        "command.run",
        json!({"id": "ui.set_transport_bar", "window": w,
               "params": {"items": "cluster,position_field"}}),
    );
    let n = wait_for_node(&mut app, &w, "Position");
    app.call("ui.click", json!({"window": w, "element": n["id"]}));
    app.call("ui.key", json!({"window": w, "text": "2.4.155\n"}));
    wait_for_tick(&mut app, &w, 110_000);

    run_in(&mut app, &w, "transport.loop", json!({"on": true}));
    run_in(&mut app, &w, "transport.play", json!({}));
    app.wait(&w, json!({"condition": "playing"}));
    // Poll until the playhead wraps (a tick below 70000 after one above
    // 110000), then until it wraps once more: every tick after the first
    // wrap is inside the range.
    let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
    let mut seen: Vec<i64> = Vec::new();
    let mut wraps = 0;
    while wraps < 2 {
        let t = app.call("state.get", json!({"target": "transport", "window": w}));
        assert_eq!(t["playing"], true, "{t} after {seen:?}");
        let tick = t["tick"].as_i64().unwrap();
        if let Some(&last) = seen.last() {
            let wrapped = if wraps == 0 {
                last > 110_000 && tick < 70_000
            } else {
                tick < last
            };
            if wrapped {
                wraps += 1;
            }
        }
        if wraps > 0 {
            assert!(
                (START..END).contains(&tick),
                "tick {tick} left the range after the wrap: {seen:?}"
            );
        }
        seen.push(tick);
        assert!(
            Instant::now() < deadline,
            "no two wraps within {WAIT_MS} ms: {seen:?}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    run_in(&mut app, &w, "transport.stop", json!({}));
    app.wait(&w, json!({"condition": "stopped"}));

    let path = home.path().join("Loop.vizdaw");
    run_in(&mut app, &w, "file.save_as", json!({"path": path}));
    let project: Value =
        serde_json::from_slice(&std::fs::read(path.join("project.json")).unwrap()).unwrap();
    // Song format v20: tracks may be hidden and locked.
    assert_eq!(project["version"], 20);
    let mut ranges = Vec::new();
    values_of(&project, "loop_range", &mut ranges);
    assert_eq!(ranges, [&range], "the shown sequence's range alone");

    run_in(&mut app, &w, "edit.undo", json!({}));
    let d = app.call("state.get", json!({"target": "document", "window": w}));
    assert!(
        d.as_object().unwrap().contains_key("loop_range") && d["loop_range"].is_null(),
        "{d}"
    );
    app.quit();
}

/// Slice s88 Task 10b: Insert Tempo Change and Insert Meter Change at the
/// playhead over the channel (the real core, offline audio). With no value
/// the List shows the whole sequence; a given value changes the readouts
/// at once; a barline that has a meter change refuses another; each
/// insert is one undo step.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_inserts_tempo_and_meter_changes_at_the_playhead() {
    use core_control::ErrorCode;
    const BAR: i64 = 61_440;
    let home = temp_home();
    // The demo's Song: 4/4 at 120 BPM over its first ten bars.
    let (mut app, w) = start_demo(home.path());
    let song =
        app.call("state.get", json!({"target": "document", "window": w}))["selected_seq"].clone();
    app.call(
        "command.run",
        json!({"id": "ui.set_transport_bar", "window": w,
               "params": {"items": "cluster,bar,time,tempo,signature"}}),
    );
    wait_for_value(&mut app, &w, "Tempo Readout", "120.00");
    wait_for_value(&mut app, &w, "Signature Readout", "4/4");
    for n in 1..=2 {
        run_in(&mut app, &w, "transport.fast_forward", json!({}));
        wait_for_tick(&mut app, &w, n * BAR);
    }

    // No value: one step, and the List on the whole Song.
    let r = run_in(&mut app, &w, "transport.insert_tempo", json!({}));
    assert_eq!(r["undo"], "Insert Tempo Change", "{r}");
    let e = wait_for_editor(&mut app, &w, "the List", |e| e["detail"]["kind"] == "list");
    let d = &e["detail"];
    assert_eq!(d["seq"], song, "{e}");
    for k in ["lane", "start", "end"] {
        assert!(d[k].is_null(), "the whole sequence ({k}): {e}");
    }

    // A given BPM on that point: the readout follows at once, and the
    // third bar takes four seconds.
    let r = run_in(
        &mut app,
        &w,
        "transport.insert_tempo",
        json!({"tick": 2 * BAR, "bpm": "60"}),
    );
    assert_eq!(r["undo"], "Insert Tempo Change", "{r}");
    wait_for_value(&mut app, &w, "Tempo Readout", "60.00");
    run_in(&mut app, &w, "transport.fast_forward", json!({}));
    wait_for_tick(&mut app, &w, 3 * BAR);
    wait_for_value(&mut app, &w, "Time Readout", "0:08.000");

    // A meter inside bar 3 goes on bar 4's barline, where the playhead is.
    let meter = json!({"tick": 2 * BAR + 100, "meter": "3/4"});
    let r = run_in(&mut app, &w, "transport.insert_meter", meter.clone());
    assert_eq!(r["undo"], "Insert Meter Change", "{r}");
    wait_for_value(&mut app, &w, "Signature Readout", "3/4");
    let e = app.call_err(
        "command.run",
        json!({"id": "transport.insert_meter", "window": w, "params": meter}),
    );
    assert_eq!(e.code, ErrorCode::Failed, "{e}");
    assert_eq!(
        e.message,
        "There is already a meter change at the next barline."
    );

    // Three steps back: the Song as it was.
    for _ in 0..3 {
        run_in(&mut app, &w, "edit.undo", json!({}));
    }
    wait_for_value(&mut app, &w, "Tempo Readout", "120.00");
    wait_for_value(&mut app, &w, "Signature Readout", "4/4");
    app.quit();
}

// ---- Slice s88 Task 14a (owner bug B-002): a region goes only on a track
// of its kind.

/// Real drags through `ui.drag` on the real core: the demo's first Chords
/// MIDI region dragged onto an imported tone's audio track, plain and with
/// ⌥, stays where it was, and the tone's region dragged onto Chords stays
/// too. No step is added; the status says why each time.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_a_region_goes_only_on_a_track_of_its_kind() {
    const MIDI_ON_AUDIO: &str = "A MIDI region goes only on a MIDI or instrument track.";
    const AUDIO_ON_MIDI: &str = "An audio region goes only on an audio track.";
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());
    // A tone on a new track; the bottom pane is hidden so that track is on
    // screen in a small window too.
    let tone = home.path().join("tone.caf");
    audio_file(&tone, 96_000);
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    let seq = doc["selected_seq"].as_u64().unwrap();
    let r = app.call(
        "command.run",
        json!({"id": "media.import", "params": {"path": tone, "seq": seq, "tick": 0}, "window": w}),
    );
    assert_eq!(r["undo"], "Import Audio", "{r}");
    run_in(
        &mut app,
        &w,
        "ui.pane",
        json!({"pane": "bottom", "shown": false}),
    );
    wait_for_state(&mut app, &w, "layout", |l| {
        layout_pane(l, "arrange", "bottom")["shown"] == false
    });
    let region = wait_for_label_like(&mut app, &w, "Region tone on ", "");
    let block = wait_for_label_like(&mut app, &w, CHORDS_REGION, "");
    let before = undo_label(&mut app, &w);
    let in_place = |app: &mut App, prefix: &str, was: &Value| {
        let x = side(was, "x");
        let y = side(was, "y");
        wait_in_tree(app, &w, &format!("{prefix} in place"), |n| {
            node_like(n, prefix, "")
                .filter(|b| (side(b, "x") - x).abs() < 1.0 && (side(b, "y") - y).abs() < 1.0)
        });
    };
    // Straight down or up, at the middle of where the two overlap in time:
    // a Chords box may run past a small window's right edge (1152 points
    // under a 1280x800 screen), so its own middle may be off screen.
    let drag = |app: &mut App, from: &Value, onto: &Value, modifiers: Value| {
        let left = side(from, "x").max(side(onto, "x"));
        let right =
            (side(from, "x") + side(from, "width")).min(side(onto, "x") + side(onto, "width"));
        assert!(left < right, "{from} and {onto} share no time");
        let (x, y) = ((left + right) / 2.0, centre(from).1);
        let r = app.call(
            "ui.drag",
            json!({
                "window": w,
                "from": {"x": x, "y": y},
                "to": {"x": x, "y": centre(onto).1},
                "steps": 8,
                "modifiers": modifiers,
            }),
        );
        assert_eq!(r["events"], 10, "{r}");
    };

    drag(&mut app, &block, &region, json!([]));
    wait_for_editor(&mut app, &w, "the MIDI refusal", |e| {
        e["status"] == MIDI_ON_AUDIO
    });
    in_place(&mut app, CHORDS_REGION, &block);

    drag(&mut app, &region, &block, json!([]));
    wait_for_editor(&mut app, &w, "the audio refusal", |e| {
        e["status"] == AUDIO_ON_MIDI
    });
    in_place(&mut app, "Region tone on ", &region);

    drag(&mut app, &block, &region, json!(["option"]));
    wait_for_editor(&mut app, &w, "the copy's refusal", |e| {
        e["status"] == MIDI_ON_AUDIO
    });
    in_place(&mut app, CHORDS_REGION, &block);
    assert_eq!(undo_label(&mut app, &w), before);
    app.quit();
}

// Host track H3 Task 12: live audio on Linux, end to end, against a private
// PipeWire daemon (`platform_linux::testing::Daemon`: null devices only, in a
// folder of its own), never the user's session. Skipped without
// `VIZDAW_LIVE_PIPEWIRE=1`; with it, a missing daemon is a failure. The app
// gets the daemon's socket as `PIPEWIRE_REMOTE` (a whole path: no fallback to
// another daemon) and no `VIZDAW_AUDIO`, in a throwaway home.
//
// The ALSA sequencer is not private: a live app subscribes to every real
// MIDI source on the machine. That only reads them. "Midi Through" would
// loop back whatever a track played to it, so no track here has a MIDI
// destination on the sequencer, and none may be added.

/// Whether the live tests run; says why not when they don't.
#[cfg(target_os = "linux")]
fn live_pipewire() -> bool {
    if std::env::var("VIZDAW_LIVE_PIPEWIRE").as_deref() != Ok("1") {
        println!("skipped: VIZDAW_LIVE_PIPEWIRE=1 runs it against a private PipeWire daemon");
        return false;
    }
    true
}

#[cfg(target_os = "linux")]
impl App {
    /// The app on the private daemon `daemon`: live audio, no
    /// `VIZDAW_AUDIO`.
    fn start_live(home: &std::path::Path, daemon: &platform_linux::testing::Daemon) -> App {
        App::start_on_pipewire(home, daemon.dir(), &daemon.socket())
    }

    /// The app with `dir` as its PipeWire runtime folder and `socket` as
    /// its only remote. Fails when this process has a variable that would
    /// turn live audio off or send the app elsewhere: `VIZDAW_AUDIO`, or a
    /// desktop's audio settings (`PIPEWIRE_*`, `PULSE_*`, `JACK_*`, which
    /// `Daemon::command` strips; the launcher can only add variables).
    fn start_on_pipewire(
        home: &std::path::Path,
        dir: &std::path::Path,
        socket: &std::path::Path,
    ) -> App {
        for (name, _) in std::env::vars_os() {
            let name = name.to_string_lossy();
            assert!(
                !(name.starts_with("PIPEWIRE_") && name != "PIPEWIRE_RUNTIME_DIR")
                    && !name.starts_with("PULSE_")
                    && !name.starts_with("JACK_")
                    && name != "VIZDAW_AUDIO"
                    && name != "VIZDAW_AUDIO_INPUT",
                "{name} is set: the live tests won't run with it"
            );
        }
        let dir = dir.to_string_lossy().into_owned();
        let env = vec![
            (
                "PIPEWIRE_REMOTE".to_string(),
                socket.to_string_lossy().into_owned(),
            ),
            ("PIPEWIRE_RUNTIME_DIR".to_string(), dir.clone()),
            ("XDG_RUNTIME_DIR".to_string(), dir.clone()),
            // No session bus: nothing of the user's session is reached.
            (
                "DBUS_SESSION_BUS_ADDRESS".to_string(),
                format!("unix:path={dir}/no-session-bus"),
            ),
        ];
        let launched = launch(&LaunchOptions {
            app: app_path(),
            home: Some(home.to_path_buf()),
            demo: false,
            timeout: Duration::from_secs(180),
            env,
        })
        .unwrap_or_else(|e| panic!("launch: {e}"));
        let client = Client::connect(&launched.socket).unwrap();
        App { launched, client }
    }
}

/// The audio regions of the song at `path`: (start tick, length in frames).
#[cfg(target_os = "linux")]
fn audio_regions(path: &std::path::Path) -> Vec<(i64, u64)> {
    use core_model::event::EventBody;
    let doc = core_model::file::load(path).unwrap();
    doc.sequences()
        .values()
        .flat_map(|s| s.lanes.iter())
        .filter_map(|l| l.active())
        .flat_map(|t| t.events.values())
        .filter_map(|e| match &e.body {
            EventBody::AudioRegion { length, .. } => Some((e.tick.0, *length)),
            _ => None,
        })
        .collect()
}

/// How many events the song at `path` has on its tracks' active takes.
#[cfg(target_os = "linux")]
fn event_count(path: &std::path::Path) -> usize {
    let doc = core_model::file::load(path).unwrap();
    doc.sequences()
        .values()
        .flat_map(|s| s.lanes.iter())
        .filter_map(|l| l.active())
        .map(|t| t.events.len())
        .sum()
}

/// Arms "Mic" (the last track of `record_fixture`, In 1, monitor off: the
/// Duplex device hears what it plays, so monitoring would feed back), turns
/// the click on and records from the start.
#[cfg(target_os = "linux")]
fn record_the_click(app: &mut App, w: &Value) {
    app.command("transport.arm_previous", json!({}));
    assert_eq!(lane_named(app, w, "Mic")["arm"], true);
    // Armed, the device's input opens: its two channels.
    let input = wait_for_state(app, w, "input", |i| i["channels"] != 0);
    assert_eq!(input["channels"], 2, "{input}");
    assert_eq!(input["names"], json!(["FL", "FR"]), "{input}");
    run_in(app, w, "transport.click", json!({"on": true}));
    app.command(
        "record.set",
        json!({"replace": true, "loop": false, "pre_roll": 0, "count_in": 0}),
    );
    app.command("transport.return_to_start", json!({}));
    wait_for_tick(app, w, 0);
    app.command("transport.record", json!({}));
    wait_for_record(app, w, |r| r["recording"] == true);
}

/// The device's two channels; Play plays on "VizDAW Test Duplex"; 2 s of the
/// click recorded through the Duplex device's loopback on In 1 is one region
/// as long as the pass (the transport's own start and end, not the wall
/// clock: CI has no real-time rights), and not silent; saved and reopened,
/// it is there.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs a window server, VIZDAW_E2E_APP and VIZDAW_LIVE_PIPEWIRE=1"]
fn gpui_live_plays_records_and_lists_devices() {
    use core_engine::fixtures::Q;
    if !live_pipewire() {
        return;
    }
    let daemon = platform_linux::testing::Daemon::start();
    let home = temp_home();
    // One bar at 120 BPM: a pass of two seconds.
    let path = home.path().join("Live.vizdaw");
    record_fixture(&path, 1);
    let mut app = App::start_live(home.path(), &daemon);
    let w = app.call("app.open", json!({"path": path}))["window"].clone();
    app.wait(&w, json!({"condition": "documents_at_least", "count": 1}));

    // Play: the position moves, on the private daemon's Duplex device.
    app.command("transport.play_stop", json!({}));
    app.wait(&w, json!({"condition": "playing"}));
    let t = wait_for_state(&mut app, &w, "transport", |t| {
        t["seconds"].as_f64().is_some_and(|s| s > 0.5) || t["playing"] == false
    });
    assert_eq!(t["device"], "VizDAW Test Duplex", "{t}");
    assert_eq!(
        (t["sample_rate"].clone(), t["rate_mismatch"].clone()),
        (json!(48_000.0), json!(false)),
        "{t}"
    );
    assert!(t["seconds"].as_f64() > Some(0.5), "the position moves: {t}");
    app.command("transport.play_stop", json!({}));
    app.wait(&w, json!({"condition": "stopped"}));

    // Two seconds of the click, recorded through the loopback.
    record_the_click(&mut app, &w);
    wait_for_record(&mut app, &w, |r| r["recording"] == false);
    wait_for_undo(&mut app, &w, "Record");
    assert_eq!(lane_named(&mut app, &w, "Mic")["regions"], 1);
    let m = wait_for_state(&mut app, &w, "media", |m| !m["items"][0]["peak"].is_null());
    let item = m["items"][0].clone();
    // The pass: from tick 0 to the end of the bar, 4 beats at 24 000 frames.
    let pass = 4 * 24_000_u64;
    // The recording is as long as the pass: a capture that lost frames is
    // shorter (within 50 ms, as the region below).
    let recorded = item["frames"].as_u64().unwrap_or(0);
    println!("the recording: {recorded} frames");
    assert!(
        recorded.abs_diff(pass) <= 2_400,
        "the recording has {recorded} frames, not within 50 ms of the pass's {pass}: {m}"
    );
    assert_eq!(
        (item["origin"].clone(), item["rate"].clone()),
        (json!("recorded"), json!(48_000)),
        "{m}"
    );
    assert!(
        item["peak"].as_f64() > Some(0.01),
        "the click was heard: {m}"
    );
    app.command("file.save", json!({}));
    let regions = audio_regions(&path);
    assert_eq!(regions.len(), 1, "{regions:?}");
    let (tick, frames) = regions[0];
    println!("the region: tick {tick}, {frames} frames");
    assert_eq!(tick, 0, "the region starts where the pass did");
    assert!(
        frames.abs_diff(pass) <= 2_400,
        "{frames} frames, not within 50 ms of the pass's {pass} (4 × {Q} ticks)"
    );
    app.quit();

    // Reopened: the region and its recording are there.
    let mut app = App::start_live(home.path(), &daemon);
    let w = app.call("app.open", json!({"path": path}))["window"].clone();
    app.wait(&w, json!({"condition": "documents_at_least", "count": 1}));
    assert_eq!(lane_named(&mut app, &w, "Mic")["regions"], 1);
    let m = app.call("state.get", json!({"target": "media", "window": w}));
    assert_eq!(m["items"][0]["offline"], false, "{m}");
    app.quit();
}

/// The daemon killed while recording: the app answers at once, the take
/// recorded until then is kept (placed, or offered by `record.recover`),
/// and Play says PipeWire is not running. With the daemon back, Play plays.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs a window server, VIZDAW_E2E_APP and VIZDAW_LIVE_PIPEWIRE=1"]
fn gpui_live_survives_the_daemon_going() {
    use platform_linux::pipewire::client::NOT_RUNNING;
    if !live_pipewire() {
        return;
    }
    let mut daemon = platform_linux::testing::Daemon::start();
    let home = temp_home();
    // Sixteen bars: the pass is still going when the daemon goes.
    let path = home.path().join("Gone.vizdaw");
    record_fixture(&path, 16);
    let mut app = App::start_live(home.path(), &daemon);
    let w = app.call("app.open", json!({"path": path}))["window"].clone();
    app.wait(&w, json!({"condition": "documents_at_least", "count": 1}));
    record_the_click(&mut app, &w);
    wait_for_record(&mut app, &w, |r| r["frames"].as_u64() >= Some(48_000));

    daemon.kill();
    // Every call answers within 5 s while the app finds out and stops the
    // pass: the transport (it reads the host) and the recording.
    let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
    let r = loop {
        let mut ask = |target: &str| {
            let start = Instant::now();
            let answer = app.client.call(
                "state.get",
                json!({"target": target, "window": w}),
                Duration::from_secs(5),
            );
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "{target}: no answer within 5 s of the daemon going: {answer:?}\nlog:\n{}",
                log_tail(&app.launched.log, 40)
            );
            answer.unwrap_or_else(|e| panic!("{target}: {e:?}"))
        };
        ask("transport");
        let r = ask("record");
        if r["recording"] == false {
            break r;
        }
        assert!(Instant::now() < deadline, "still recording: {r}");
        std::thread::sleep(Duration::from_millis(50));
    };

    // Play (Space, as the user would): the answer says why. The rebuild
    // after the loss runs off the UI thread, so until it has given up a
    // press may be answered Busy: pressed again for up to 5 s.
    let why = format!("Play Failed: No audio output: {NOT_RUNNING}");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let answer = app.client.call(
            "ui.key",
            json!({"window": w, "key": "space"}),
            Duration::from_millis(WAIT_MS),
        );
        if matches!(&answer, Err(CallError::Reply(e)) if e.message == why) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "Play never answered {why:?}; the last answer: {answer:?}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    let t = app.call("state.get", json!({"target": "transport", "window": w}));
    assert_eq!(t["playing"], false, "{t}");

    // The daemon back: Play plays.
    daemon.restart();
    app.command("transport.play_stop", json!({}));
    app.wait(&w, json!({"condition": "playing"}));
    let t = app.call("state.get", json!({"target": "transport", "window": w}));
    assert_eq!(t["device"], "VizDAW Test Duplex", "{t}");
    app.command("transport.play_stop", json!({}));
    app.wait(&w, json!({"condition": "stopped"}));

    // The take up to then: a region on Mic, or a recording that the song
    // offers to recover when it is opened again.
    let placed = lane_named(&mut app, &w, "Mic")["regions"] == 1;
    let offered = |r: &Value| r["recovered"].as_array().is_some_and(|a| !a.is_empty());
    println!("the take: placed {placed}, offered {}", offered(&r));
    app.quit();
    if !placed && !offered(&r) {
        let mut app = App::start_live(home.path(), &daemon);
        let w = app.call("app.open", json!({"path": path}))["window"].clone();
        app.wait(&w, json!({"condition": "documents_at_least", "count": 1}));
        let r = app.call("state.get", json!({"target": "record", "window": w}));
        assert!(
            offered(&r),
            "the take is neither placed nor recoverable: {r}"
        );
        app.quit();
    }
}

/// No PipeWire (its runtime folder empty, and its only remote a socket
/// that isn't there): the app opens a window, a note is added and saved,
/// and Play answers why it can't.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs a window server, VIZDAW_E2E_APP and VIZDAW_LIVE_PIPEWIRE=1"]
fn gpui_starts_without_pipewire() {
    use core_control::ErrorCode;
    use platform_linux::pipewire::client::NOT_RUNNING;
    if !live_pipewire() {
        return;
    }
    let empty = tempfile::Builder::new()
        .prefix("vzpw")
        .tempdir_in("/tmp")
        .unwrap();
    std::fs::set_permissions(empty.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let home = temp_home();
    let mut app =
        App::start_on_pipewire(home.path(), empty.path(), &empty.path().join("pipewire-0"));
    let opened = app.call("app.new_demo", json!({}));
    let w = opened["window"].clone();
    assert!(w.as_i64().is_some_and(|w| w > 0), "{opened}");
    app.wait(&w, json!({"condition": "documents_at_least", "count": 1}));

    let path = home.path().join("Quiet.vizdaw");
    run_in(&mut app, &w, "file.save_as", json!({"path": path}));
    let before = event_count(&path);
    app.call("command.run", json!({"id": "editors.list", "window": w}));
    app.wait(&w, json!({"condition": "detail_kind", "kind": "list"}));
    wait_for_node(&mut app, &w, "Event List");
    app.call(
        "command.run",
        json!({"id": "editors.insert_event", "window": w}),
    );
    wait_for_undo(&mut app, &w, "Insert Events");
    run_in(&mut app, &w, "file.save", json!({}));
    // MIDI regions: the note lands on an empty track, so a new region holds it.
    assert_eq!(event_count(&path), before + 2, "the new note is saved");

    let e = app.call_err(
        "command.run",
        json!({"id": "transport.play_stop", "window": w}),
    );
    assert!(e.message.contains(NOT_RUNNING), "{e}");
    assert_ne!(e.code, ErrorCode::Busy, "{e}");
    let t = app.call("state.get", json!({"target": "transport", "window": w}));
    assert_eq!(t["playing"], false, "{t}");
    app.quit();
}

/// Slice 10r Task 2, autosave-untitled: the app is killed while a song
/// never saved, but autosaved, records. The next launch makes it a song
/// with the take in it, tells it once (an alert, under the channel) and
/// trashes nothing; the opened song offers the take, which can be
/// imported. The launch after that has nothing to tell. (A song with no
/// autosave: core-ffi's `orphaned_untitled` tests.)
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_rescues_an_untitled_recording_after_a_crash() {
    let home = temp_home();
    let trash = home.path().join("Trash");
    let trash_env = trash.to_string_lossy().into_owned();
    let env = [
        ("VIZDAW_AUDIO_INPUT", "fake"),
        ("VIZDAW_TRASH_DIR", trash_env.as_str()),
    ];
    let recovered = home
        .path()
        .join(if cfg!(target_os = "macos") {
            "Library/Application Support/VizDAW"
        } else {
            ".local/share/vizdaw"
        })
        .join("Recovered Recordings");
    let files_in = |dir: &std::path::Path| -> Vec<PathBuf> {
        let mut v = vec![];
        if dir.is_dir() {
            walk(dir, &mut v);
        }
        v.retain(|p| p.is_file());
        v
    };

    // A second of a recording in a song never saved, and the app dies.
    let mut app = App::start_with(home.path(), false, &env);
    let w = app.command("file.new", json!({}))["window"].clone();
    run_in(&mut app, &w, "track.new_audio", json!({}));
    run_in(&mut app, &w, "transport.arm_previous", json!({}));
    run_in(
        &mut app,
        &w,
        "record.set",
        json!({"replace": true, "loop": false, "pre_roll": 0, "count_in": 0}),
    );
    run_in(&mut app, &w, "transport.record", json!({}));
    let r = wait_for_record(&mut app, &w, |r| r["frames"].as_u64() >= Some(48_000));
    assert_eq!(r["recording"], true, "{r}");
    // The track's EQ loaded, so the song autosaved at once.
    let scratch = home.path().join("scratch");
    let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
    while !files_in(&scratch)
        .iter()
        .any(|p| p.parent().is_some_and(|d| d.ends_with("Autosave")))
    {
        assert!(Instant::now() < deadline, "{:?}", files_in(&scratch));
        std::thread::sleep(Duration::from_millis(50));
    }
    // This test's own child.
    app.launched.child.kill().unwrap();
    app.launched.child.wait().unwrap();
    // Before the next app has its socket: the drop asks it to quit.
    drop(app);

    let mut app = App::start_with(home.path(), false, &env);
    let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
    let told = loop {
        let s = app.call("state.get", json!({"target": "windows"}));
        if s["alerts"][0]["title"] == "Recovered Song" {
            break s;
        }
        assert!(
            Instant::now() < deadline,
            "nothing told within {WAIT_MS} ms: {s}\nlog:\n{}",
            log_tail(&app.launched.log, 40)
        );
        std::thread::sleep(Duration::from_millis(100));
    };
    // What was recovered and where, in full, and the same on stderr.
    let song = scratch.join("Recovered Song.vizdaw");
    let line = format!(
        "1 song that was never saved was recovered: \u{201C}{}\u{201D}.",
        song.display()
    );
    assert_eq!(
        told["alerts"],
        json!([{"title": "Recovered Song", "message": line}])
    );
    let log = std::fs::read_to_string(&app.launched.log).unwrap();
    assert!(log.contains(&format!("VizDAW: {line}\n")), "{log}");
    // The take is in the song and nowhere else.
    let takes: Vec<PathBuf> = files_in(home.path())
        .into_iter()
        .filter(|p| p.extension() == Some("caf".as_ref()))
        .collect();
    assert_eq!(takes.len(), 1, "{takes:?}");
    let take = takes[0].clone();
    assert_eq!(take.parent(), Some(song.join("Media/Recorded").as_path()));
    assert!(!recovered.exists());
    assert_eq!(files_in(&trash), Vec::<PathBuf>::new());
    let frames = core_media::caf::CafReader::open(&take)
        .unwrap()
        .info()
        .frames;
    assert!(frames >= 24_000, "{frames} frames");

    // The song opens as it was, and offers the take the crash cut off.
    let w = app.call("app.open", json!({"path": song}))["window"].clone();
    app.wait(&w, json!({"condition": "documents_at_least", "count": 1}));
    let r = app.call("state.get", json!({"target": "record", "window": w}));
    let name = take.file_name().unwrap().to_str().unwrap();
    assert_eq!(
        r["recovered"],
        json!([format!("Media/Recorded/{name}")]),
        "{r}"
    );
    let r = run_in(&mut app, &w, "record.recover", json!({"action": "import"}));
    assert_eq!(r["undo"], "Recover Recordings", "{r}");
    let m = app.call("state.get", json!({"target": "media", "window": w}));
    assert_eq!(m["items"].as_array().unwrap().len(), 1, "{m}");
    assert_eq!(m["items"][0]["offline"], false, "{m}");
    assert_eq!(m["items"][0]["frames"], frames, "{m}");
    run_in(&mut app, &w, "file.save", json!({}));
    app.quit();

    // The third launch finds nothing. The rescue runs beside the launch,
    // so this may look too soon: core-ffi's `orphaned_untitled` tests have
    // the claim, this is a plain check.
    let mut app = App::start_with(home.path(), false, &env);
    app.call(
        "wait",
        json!({"condition": "documents_at_least", "count": 1, "timeout_ms": WAIT_MS}),
    );
    let s = app.call("state.get", json!({"target": "windows"}));
    assert_eq!(s["alerts"], json!([]), "{s}");
    assert!(take.is_file(), "still in its song");
    let songs: Vec<_> = std::fs::read_dir(&scratch)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(songs, ["Recovered Song.vizdaw"], "one song, no second");
    app.quit();
}

// ---- Slice 10t: the themes' drawing styles.

/// Every node of the tree, depth first, as (role, label, value, frame).
fn tree_rows(nodes: &Value, out: &mut Vec<(Value, Value, Value, Value)>) {
    for n in nodes.as_array().into_iter().flatten() {
        out.push((
            n["role"].clone(),
            n["label"].clone(),
            n["value"].clone(),
            n["frame"].clone(),
        ));
        tree_rows(&n["children"], out);
    }
}

/// The mixer's own nodes of a tree, from the toolbar's Add Bus on: the
/// transport bar before it folds items into » by the window's width and
/// the theme's readouts (Flat's are wider), a product behaviour this test
/// doesn't judge.
fn mixer_rows(nodes: &Value) -> Vec<(Value, Value, Value, Value)> {
    let mut rows = vec![];
    tree_rows(nodes, &mut rows);
    let from = rows
        .iter()
        .position(|r| r.1 == "Add Bus")
        .expect("the mixer's Add Bus button");
    rows.split_off(from)
}

/// The Mix view's tree as rows.
fn mix_rows(app: &mut App, w: &Value) -> Vec<(Value, Value, Value, Value)> {
    mixer_rows(&app.call("ui.tree", json!({"window": w}))["nodes"])
}

/// The rows without their frames: what a screen reader is told.
fn spoken(rows: &[(Value, Value, Value, Value)]) -> Vec<(Value, Value, Value)> {
    rows.iter()
        .map(|(r, l, v, _)| (r.clone(), l.clone(), v.clone()))
        .collect()
}

/// A theme changes how the Mix view is drawn, never what it says: in each
/// of the six themes the tree has the same roles, labels and values as at
/// first, Console's Master fader still drags (and undoes), and back in
/// Classic Light the frames are the first ones.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_every_theme_keeps_the_mixers_names() {
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());
    run_in(&mut app, &w, "ui.view_mix", json!({}));
    wait_for_state(&mut app, &w, "layout", |l| l["main"] == "mix");
    wait_for_node(&mut app, &w, "Fader of Master");
    // The tree as it settles: two snapshots a moment apart agree.
    let first = {
        let mut a = mix_rows(&mut app, &w);
        let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
        loop {
            std::thread::sleep(Duration::from_millis(300));
            let b = mix_rows(&mut app, &w);
            if a == b {
                break a;
            }
            assert!(Instant::now() < deadline, "the Mix view never settled");
            a = b;
        }
    };
    assert!(first.len() > 20, "the Mix view has strips: {}", first.len());

    for theme in [
        "classic-light",
        "studio-dark",
        "flat",
        "console",
        "symbiotic",
        "eg13",
    ] {
        let r = run_in(&mut app, &w, "ui.theme", json!({"theme": theme}));
        assert_eq!(r["status"], format!("theme {theme}"), "{r}");
        wait_for_state(&mut app, &w, "windows", |s| s["theme"] == theme);
        let now = wait_in_tree(&mut app, &w, theme, |n| {
            let rows = mixer_rows(n);
            (spoken(&rows) == spoken(&first)).then_some(rows)
        });
        assert_eq!(spoken(&now), spoken(&first), "{theme}");

        if theme == "console" {
            let fader = wait_for_node(&mut app, &w, "Fader of Master");
            let value = fader["value"].clone();
            let before = undo_label(&mut app, &w);
            let from = centre(&fader);
            assert!(
                from.1 + 40.0 < 700.0,
                "the drag stays in the window: {fader}"
            );
            drag_by(&mut app, &w, from, (0.0, 40.0));
            wait_in_tree(&mut app, &w, "the dragged fader", |n| {
                find_node(n, "Fader of Master").filter(|f| f["value"] != value)
            });
            undo_one_step(&mut app, &w, "Set Fader", &before);
            wait_for_value(
                &mut app,
                &w,
                "Fader of Master",
                value.as_str().expect("the fader's value is text"),
            );
        }
    }
    // Back where it began: after the six, Classic Light is chosen again
    // and the very frames of the first look return (none of Console's or
    // EG13's stays).
    let r = run_in(&mut app, &w, "ui.theme", json!({"theme": "classic-light"}));
    assert_eq!(r["status"], "theme classic-light", "{r}");
    wait_for_state(&mut app, &w, "windows", |s| s["theme"] == "classic-light");
    wait_in_tree(&mut app, &w, "the first frames", |n| {
        (mixer_rows(n) == first).then_some(())
    });
    app.quit();
}

// ---- Slice 10r Task 10: dragging a MIDI effect's slot.

/// A MIDI effect's slot dragged onto another's place (Swift `MidiFxSlot`'s
/// drag and drop): the chain Transpose, Chord becomes Chord, Transpose in
/// one "Set Input Effects" step, the saved project keeps it, and Undo puts
/// it back.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_reorders_midi_effects_by_a_drag() {
    use core_engine::fixtures::Builder;
    use core_model::input_fx::InputFxKind;
    let home = temp_home();
    let mut app = App::start_with(home.path(), false, &[("VIZDAW_FAKE_SYNTH", "25")]);
    let mut b = Builder::new();
    let rack = b.dest("Rack", "Fake Synth", 3).unwrap();
    let (seq, keys) = b.sequence("Song", "Keys", Some(rack)).unwrap();
    b.notes(seq, keys, &[(0, 60, 0x8000, core_engine::fixtures::Q)])
        .unwrap();
    let path = home.path().join("Rack.vizdaw");
    core_model::file::save(&b.finish(), &path).unwrap();
    let w = app.call("app.open", json!({"path": path}))["window"].clone();
    app.wait(&w, json!({"condition": "documents_at_least", "count": 1}));

    // 1. The Keys block focuses the track: its strip is in the left pane.
    let block = wait_in_tree(&mut app, &w, "the Keys block", |n| block_on(n, "Keys"));
    app.call("ui.click", json!({"window": w, "element": block}));
    wait_in_tree(&mut app, &w, "MIDI FX of Keys", |n| {
        let p = in_pane(n, "Left Pane")?;
        find_role(&p, "group", "MIDI FX of Keys")
    });

    // 2. The channel sets Transpose, Chord.
    let chain = json!([
        {"kind": {"transpose": {"semitones": 12}}},
        {"kind": {"chord": {"intervals": [4, 7]}}},
    ])
    .to_string();
    run_in(
        &mut app,
        &w,
        "lane.set_input_fx",
        json!({"seq": seq.0, "lane": keys.0, "chain": chain}),
    );
    let kinds = |app: &mut App, w: &Value| -> Vec<String> {
        lane_named(app, w, "Keys")["input_fx"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|r| r["kind"].as_object()?.keys().next().cloned())
            .collect()
    };
    let (transpose, chord) = wait_in_tree(&mut app, &w, "the two slots", |n| {
        let p = in_pane(n, "Left Pane")?;
        Some((
            find_role(&p, "button", "Transpose, +12")?,
            find_role(&p, "button", "Chord, +4 +7")?,
        ))
    });
    assert_eq!(kinds(&mut app, &w), ["transpose", "chord"]);

    // 3. Chord dragged onto Transpose's place: one step.
    let to = centre(&transpose);
    let r = app.call(
        "ui.drag",
        json!({"window": w, "from": chord["id"], "to": {"x": to.0, "y": to.1}, "steps": 8}),
    );
    assert_eq!(r["events"], 10, "{r}");
    wait_for_state(&mut app, &w, "document", |d| {
        d["lanes"].as_array().is_some_and(|ls| {
            ls.iter()
                .any(|l| l["name"] == "Keys" && l["input_fx"][0]["kind"].get("chord").is_some())
        })
    });
    assert_eq!(kinds(&mut app, &w), ["chord", "transpose"]);
    wait_for_undo(&mut app, &w, "Set Input Effects");

    // 4. The saved project's chain is Chord, Transpose.
    app.call("command.run", json!({"id": "file.save", "window": w}));
    let doc = core_model::file::load(&path).unwrap();
    let l = doc
        .sequence(seq)
        .unwrap()
        .lanes
        .iter()
        .find(|l| l.id == keys)
        .unwrap();
    let saved: Vec<&InputFxKind> = l.input_fx.iter().map(|f| &f.kind).collect();
    assert!(
        matches!(
            saved.as_slice(),
            [
                InputFxKind::Chord { .. },
                InputFxKind::Transpose { semitones: 12 }
            ]
        ),
        "{saved:?}"
    );

    // 5. Undo puts it back.
    app.call("command.run", json!({"id": "edit.undo", "window": w}));
    wait_for_state(&mut app, &w, "document", |d| {
        d["lanes"].as_array().is_some_and(|ls| {
            ls.iter()
                .any(|l| l["name"] == "Keys" && l["input_fx"][0]["kind"].get("transpose").is_some())
        })
    });
    assert_eq!(kinds(&mut app, &w), ["transpose", "chord"]);
    app.quit();
}

/// The left strip's name is the focused track's destination menu: a click
/// opens it, the second destination's item sets it as one undo step, and
/// the strip's name and the Inspector's "Plays" follow.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_the_left_strip_sets_the_destination() {
    use core_engine::fixtures::Builder;
    let home = temp_home();
    let mut app = App::start_with(home.path(), false, &[("VIZDAW_FAKE_SYNTH", "25")]);
    let mut b = Builder::new();
    let rack = b.dest("Rack", "Fake Synth", 3).unwrap();
    b.dest("Stack", "Fake Synth", 4).unwrap();
    let (seq, keys) = b.sequence("Song", "Keys", Some(rack)).unwrap();
    b.notes(seq, keys, &[(0, 60, 0x8000, core_engine::fixtures::Q)])
        .unwrap();
    let path = home.path().join("Rack.vizdaw");
    core_model::file::save(&b.finish(), &path).unwrap();
    let w = app.call("app.open", json!({"path": path}))["window"].clone();
    app.wait(&w, json!({"condition": "documents_at_least", "count": 1}));
    let destination = |app: &mut App, w: &Value| lane_named(app, w, "Keys")["destination"].clone();

    // 1. The Keys block focuses the track: the Left Pane's name is the
    // menu (the track header has one of the same name, outside the pane).
    let block = wait_in_tree(&mut app, &w, "the Keys block", |n| block_on(n, "Keys"));
    app.call("ui.click", json!({"window": w, "element": block}));
    let menu = |n: &Value| {
        let p = in_pane(n, "Left Pane")?;
        find_role_value(&p, "menu", "Destination of Keys", "Rack")
    };
    let strip = wait_in_tree(&mut app, &w, "the strip's destination menu", menu);
    assert_eq!(destination(&mut app, &w), "Rack");

    // 2. A click opens it, under the channel too; Stack is its item.
    app.call("ui.click", json!({"window": w, "element": strip["id"]}));
    click_role(&mut app, &w, "menuitem", "Stack");
    wait_for_state(&mut app, &w, "document", |d| {
        d["lanes"]
            .as_array()
            .is_some_and(|ls| ls.iter().any(|l| l["destination"] == "Stack"))
    });
    wait_in_tree(&mut app, &w, "the strip's name follows", |n| {
        let p = in_pane(n, "Left Pane")?;
        find_role_value(&p, "menu", "Destination of Keys", "Stack")
    });

    // 3. The Inspector's "Plays" follows.
    run_in(
        &mut app,
        &w,
        "ui.pane",
        json!({"pane": "left", "view": "inspector"}),
    );
    wait_for_role_value(&mut app, &w, "text", "Plays", "Stack");

    // 4. One undo step puts it back.
    run_in(&mut app, &w, "edit.undo", json!({}));
    wait_for_role_value(&mut app, &w, "text", "Plays", "Rack");
    assert_eq!(destination(&mut app, &w), "Rack");
    app.quit();
}

/// Slice s88 Task 12: a drag in the ruler's loop band sets the loop range
/// as one undo step and turns Loop on (README 85's numbers).
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_the_loop_brace_drags_on_the_ruler() {
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());
    let canvas = wait_in_tree(&mut app, &w, "the arrangement", |n| {
        find_group(n, "Arrangement")
    });
    wait_for_role_value(&mut app, &w, "button", "Loop", "off");
    // 40 to 200 points at the default 384 ticks a point, in the band.
    let at = (side(&canvas, "x") + 40.0, side(&canvas, "y") + 18.0);
    drag_by(&mut app, &w, at, (160.0, 0.0));
    let d = wait_for_state(&mut app, &w, "document", |d| d["loop_range"].is_object());
    assert_eq!(
        d["loop_range"],
        json!({"start": 15_360, "end": 76_800}),
        "{d}"
    );
    assert_eq!(d["undo"], "Set Loop Range", "{d}");
    wait_for_role_value(&mut app, &w, "button", "Loop", "on");
    app.quit();
}

// ---- Help slice, Task 13: the Manual and Shortcuts windows ----

/// The `state.get windows` rows of kind `kind`.
fn windows_of_kind(app: &mut App, kind: &str) -> Vec<Value> {
    let w = app.call("state.get", json!({"target": "windows"}));
    w["windows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["kind"] == kind)
        .cloned()
        .collect()
}

/// Waits for the one window of kind `kind`; returns its row.
fn wait_for_window_kind(app: &mut App, kind: &str) -> Value {
    let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
    loop {
        let rows = windows_of_kind(app, kind);
        if let Some(row) = rows.first() {
            return row.clone();
        }
        assert!(
            Instant::now() < deadline,
            "no {kind} window within {WAIT_MS} ms"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Help slice: `help.manual`, `help.search` and `help.shortcuts` open the
/// Manual and the Shortcuts window, with their titles.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_help_windows_open_from_their_commands() {
    let home = temp_home();
    let (mut app, _w) = start_demo(home.path());
    app.command("help.manual", json!({}));
    app.command("help.search", json!({}));
    app.command("help.shortcuts", json!({}));
    let manual = wait_for_window_kind(&mut app, "manual");
    let shortcuts = wait_for_window_kind(&mut app, "shortcuts");
    assert_eq!(manual["title"], "VizDAW Manual", "{manual}");
    assert_eq!(shortcuts["title"], "Keyboard Shortcuts", "{shortcuts}");
    // help.search reused the one Manual window.
    assert_eq!(windows_of_kind(&mut app, "manual").len(), 1);
    assert_eq!(windows_of_kind(&mut app, "shortcuts").len(), 1);
    app.quit();
}

/// Help › Save Log File…: this run and the one before it, which was
/// killed, with the home folder left out; never over a file already there.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_saves_a_log_of_this_run_and_the_last() {
    let home = temp_home();
    let (mut app, _w) = start_demo(home.path());
    // This test's own child.
    app.launched.child.kill().unwrap();
    app.launched.child.wait().unwrap();
    drop(app);

    let (mut app, _w) = start_demo(home.path());
    let to = home.path().join("log.txt");
    app.command("help.save_log", json!({"path": to}));
    let text = std::fs::read_to_string(&to).unwrap();
    assert_eq!(text.matches("# VizDAW ").count(), 2, "{text}");
    assert_eq!(text.matches("did not quit").count(), 1, "{text}");
    assert!(text.contains(" opened \u{201C}"), "{text}");
    assert!(!text.contains(home.path().to_str().unwrap()), "{text}");
    let e = app.call_err(
        "command.run",
        json!({"id": "help.save_log", "params": {"path": to}}),
    );
    assert!(e.message.contains("Could not write"), "{e:?}");
    assert_eq!(std::fs::read_to_string(&to).unwrap(), text);
    app.quit();
}

/// Typing in the search field lists "The Mixer › Sends"; Return opens it.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_help_search_types_and_opens_a_section() {
    let home = temp_home();
    let (mut app, _w) = start_demo(home.path());
    app.command("help.search", json!({}));
    let manual = wait_for_window_kind(&mut app, "manual");
    let mw = manual["number"].clone();
    app.call("ui.key", json!({"window": mw, "text": "sends"}));
    wait_in_tree(&mut app, &mw, "the Sends result", |n| {
        find_node(n, "The Mixer \u{203a} Sends")
    });
    app.call("ui.key", json!({"window": mw, "key": "return"}));
    wait_in_tree(&mut app, &mw, "the Sends heading", |n| {
        find_role(n, "heading", "Sends")
    });
    app.quit();
}

/// A result's Show › points at the Mixer menu item: the Manual window's
/// own menu copy on macOS, the document window's menu elsewhere.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_help_show_points_at_the_mixer_item() {
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());
    app.command("help.search", json!({"query": "mixer window"}));
    let manual = wait_for_window_kind(&mut app, "manual");
    let mw = manual["number"].clone();
    // The Show › button on the result that carries the Mixer command: it
    // lies in the same row as the "Mixer" key chip.
    let show = wait_in_tree(&mut app, &mw, "Show › on the Mixer result", |nodes| {
        let all = nodes.as_array()?;
        let chip = all
            .iter()
            .find(|n| n["role"] == "key" && n["label"] == "Mixer")?;
        let row_path = {
            let p = path_of(chip)?;
            p.rsplit_once('.')?.0.to_owned()
        };
        all.iter()
            .find(|n| n["role"] == "button" && n["label"] == "Show \u{203a}" && under(n, &row_path))
            .cloned()
    });
    app.call("ui.click", json!({"window": mw, "element": show["id"]}));
    if cfg!(target_os = "macos") {
        wait_in_tree(&mut app, &mw, "the copy's selected Mixer item", |n| {
            find_role(n, "menuitem", "Mixer").filter(|i| i["selected"] == true)
        });
    } else {
        wait_in_tree(&mut app, &w, "the Window menu open", |n| {
            find_role(n, "menu", "Window").filter(|m| m["selected"] == true)
        });
        wait_in_tree(&mut app, &w, "the selected Mixer item", |n| {
            find_role(n, "menuitem", "Mixer").filter(|i| i["selected"] == true)
        });
    }
    app.quit();
}

/// The Shortcuts window filters as you type; Edit in Settings › opens
/// Settings at the selected command.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_shortcuts_filter_and_edit_in_settings() {
    let home = temp_home();
    let (mut app, _w) = start_demo(home.path());
    app.command("help.shortcuts", json!({}));
    let sw = wait_for_window_kind(&mut app, "shortcuts")["number"].clone();
    app.call("ui.key", json!({"window": sw, "text": "mixer"}));
    let row = wait_in_tree(&mut app, &sw, "the Mixer row", |n| {
        find_role(n, "row", "Window \u{203a} Mixer")
    });
    // Every row left holds "Mixer".
    let tree = app.call("ui.tree", json!({"window": sw}));
    let mut rows = Vec::new();
    collect_role(&tree["nodes"], "row", &mut rows);
    assert!(!rows.is_empty(), "{tree}");
    for r in &rows {
        let label = r["label"].as_str().unwrap_or("");
        assert!(label.to_lowercase().contains("mixer"), "{label}");
    }
    app.call("ui.click", json!({"window": sw, "element": row["id"]}));
    let edit = wait_in_tree(&mut app, &sw, "Edit in Settings", |n| {
        find_role(n, "button", "Edit in Settings \u{203a}")
    });
    // Settings is kept out of `state.get windows` (it is not a
    // WindowKind), so the click must answer without an error and the app keep answering;
    // that Keys opens at the row is pinned by vizdaw-gpui's settings_keys.
    app.call("ui.click", json!({"window": sw, "element": edit["id"]}));
    assert!(
        window_numbers(&mut app)
            .iter()
            .any(|(_, k)| k == "shortcuts"),
        "the Shortcuts window stays open"
    );
    app.quit();
}

/// Every node of role `role`, flat or nested.
fn collect_role(nodes: &Value, role: &str, out: &mut Vec<Value>) {
    for n in nodes.as_array().into_iter().flatten() {
        if n["role"] == role {
            out.push(n.clone());
        }
        collect_role(&n["children"], role, out);
    }
}

/// `manual.search` answers over the channel with pages and excerpts.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_manual_search_over_the_channel() {
    let home = temp_home();
    let mut app = App::start(home.path(), false);
    let r = app.call("manual.search", json!({"query": "split"}));
    let results = r["results"].as_array().unwrap_or_else(|| panic!("{r}"));
    assert!(!results.is_empty(), "{r}");
    for hit in results {
        assert!(hit["page"].as_str().is_some_and(|p| !p.is_empty()), "{hit}");
        assert!(hit["excerpt"].is_string(), "{hit}");
    }
    app.quit();
}

/// Ticks in a bar of four beats.
const BAR: i64 = 4 * 15_360;

/// A new song that plays four bars of a tone into a looper.
struct Looped {
    app: App,
    w: Value,
    mixer: Value,
    /// The looper's own window.
    panel: Value,
    slot: Value,
}

/// Waits until the looper's window says that Loop 1 is `state`.
fn loop_1_is(app: &mut App, panel: &Value, state: &str) {
    wait_in_tree(app, panel, &format!("Loop 1 {state}"), |n| {
        let button = find_role(n, "button", "Loop 1")?;
        let now = button["value"].as_str()?;
        now.starts_with(state).then_some(())
    });
}

/// Picks a looper in the plug-in browser for "Audio 1" and records a beat of
/// its tone into Loop 1. The song and the loop play on.
fn song_with_a_loop(home: &std::path::Path) -> Looped {
    let mut app = App::start(home, false);
    let src = home.join("tone.caf");
    // Four bars at 120 BPM.
    audio_file(&src, 4 * 96_000);
    let w = app.command("file.new", json!({}))["window"].clone();
    app.wait(&w, json!({"condition": "documents_at_least", "count": 1}));
    let d = app.call("state.get", json!({"target": "document", "window": w}));
    let seq = d["selected_seq"].as_u64().unwrap();
    let params = json!({"path": src, "seq": seq, "tick": 0});
    let r = run_in(&mut app, &w, "media.import", params);
    assert_eq!(r["undo"], "Import Audio", "{r}");

    app.call("command.run", json!({"id": "window.mixer", "window": w}));
    let mixer = wait_for_mixer_window(&mut app);
    let add = "Add an effect to Audio 1";
    let plus = wait_in_tree(&mut app, &mixer, add, |n| find_role(n, "button", add));
    app.call("ui.click", json!({"window": mixer, "element": plus["id"]}));
    let pick = wait_in_tree(&mut app, &mixer, "the browser's Looper row", |n| {
        find_role(&children_of(n, "Plugin Browser")?, "button", "Looper")
    });
    app.call("ui.click", json!({"window": mixer, "element": pick["id"]}));
    let m = wait_for_state(&mut app, &w, "mixer", |m| {
        inserts_on(m, "Audio 1").len() == 1
    });
    let insert = inserts_on(&m, "Audio 1").remove(0);
    assert_eq!(insert["plugin"], "builtin:looper", "{m}");
    let slot = insert["slot"].clone();
    wait_for_insert(&mut app, &w, slot.as_u64().unwrap(), |i| {
        i["status"] == "live"
    });

    // The picked looper's own window shows what its loops do.
    let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
    let panel = loop {
        if let Some(row) = plugin_windows(&mut app).first() {
            break row["number"].clone();
        }
        assert!(Instant::now() < deadline, "no window for the looper");
        std::thread::sleep(Duration::from_millis(100));
    };
    loop_1_is(&mut app, &panel, "Empty");
    let params = json!({"slot": slot, "loop": 1, "unit": "beats"});
    run_in(&mut app, &w, "looper.set_length", params);
    // The song would stop at the tone's end.
    let range = json!({"start": 0, "end": 4 * BAR});
    run_in(&mut app, &w, "transport.set_loop_range", range);
    run_in(&mut app, &w, "transport.loop", json!({"on": true}));
    run_in(&mut app, &w, "transport.play_stop", json!({}));
    // Past the tone's own fade in.
    app.wait(&w, json!({"condition": "tick_at_least", "tick": BAR / 2}));
    run_in(&mut app, &w, "looper.loop_1", json!({"slot": slot}));
    loop_1_is(&mut app, &panel, "Recording");
    let t = app.call("state.get", json!({"target": "transport", "window": w}));
    let beat_on = t["tick"].as_i64().unwrap() + BAR / 4;
    app.wait(&w, json!({"condition": "tick_at_least", "tick": beat_on}));
    run_in(&mut app, &w, "looper.loop_1", json!({"slot": slot}));
    loop_1_is(&mut app, &panel, "Playing");
    wait_for_undo(&mut app, &w, "Record Loop");
    Looped {
        app,
        w,
        mixer,
        panel,
        slot,
    }
}

/// The looper (looper plan Task 15): picked in the plug-in browser, its
/// Loop 1 button recorded and closed over the channel, saved, opened by a new
/// app, put on a track and bounced. The bounce holds only that track: its
/// range lies after the imported tone, and the looper is gone by then.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn a_loop_is_recorded_saved_and_sent_to_a_track() {
    let home = temp_home();
    let Looped {
        mut app, w, slot, ..
    } = song_with_a_loop(home.path());
    run_in(&mut app, &w, "transport.stop", json!({}));
    app.wait(&w, json!({"condition": "stopped"}));
    let saved = home.path().join("Looped.vizdaw");
    run_in(&mut app, &w, "file.save_as", json!({"path": saved}));
    app.quit();

    let mut app = App::start(home.path(), false);
    let w = app.call("app.open", json!({"path": saved}))["window"].clone();
    // One bar long after the tone, which To Track fills.
    let range = json!({"start": 8 * BAR, "end": 9 * BAR});
    run_in(&mut app, &w, "transport.set_loop_range", range.clone());
    run_in(&mut app, &w, "transport.loop", json!({"on": true}));
    let r = run_in(
        &mut app,
        &w,
        "looper.to_track",
        json!({"slot": slot, "loop": 1}),
    );
    let said = r["status"].as_str().unwrap_or_default();
    assert!(said.starts_with("Loop 1 is on a new track"), "{r}");
    let tracks = track_list(&mut app, &w);
    assert!(
        tracks.iter().any(|(_, name)| name == "Loop 1"),
        "{tracks:?}"
    );
    run_in(&mut app, &w, "mixer.remove_insert", json!({"slot": slot}));

    let mix = home.path().join("loop.wav");
    let mut params = range;
    params["path"] = json!(mix);
    params["bits"] = json!("16");
    params["rate"] = json!(48_000);
    params["range"] = json!("selection");
    run_in(&mut app, &w, "file.bounce", params);
    let (_, _, _, frames, samples) = read_wav16(&mix);
    assert!(frames >= 96_000, "{frames} frames of a bar's 96,000");
    // The loop is a steady tone; its joins are inside it, so only the bar's
    // own ends may be faded.
    let quiet = |s: &&i16| s.unsigned_abs() < 1_000;
    let inside = &samples[2 * 480..2 * 95_500];
    assert_eq!(inside.iter().filter(quiet).count(), 0, "the loop is heard");
    app.quit();
}

/// The meter of channel `name` in the Mixer window, as drawn: 14 points wide,
/// 4 to the right of the fader.
fn meter_drawn(app: &mut App, mixer: &Value, name: &str) -> Vec<[u8; 3]> {
    let fader = wait_for_node(app, mixer, &format!("Fader of {name}"));
    let windows = app.call("state.get", json!({"target": "windows"}));
    let rows = windows["windows"].as_array().unwrap();
    let row = rows.iter().find(|r| r["number"] == *mixer).unwrap();
    let shot = app.launched.home.join("meter.png");
    app.call("ui.screenshot", json!({"window": mixer, "path": shot}));
    let image = image::open(&shot).unwrap().to_rgb8();
    let scale = f64::from(image.width()) / row["content"]["width"].as_f64().unwrap();
    let at = |key: &str| fader["frame"][key].as_f64().unwrap();
    let px = |points: f64| (points * scale).round() as u32;
    let x = at("x") + at("width") + 4.0;
    let (left, right) = (px(x), px(x + 14.0));
    let (top, bottom) = (px(at("y")), px(at("y") + at("height")));
    // A window on a small screen can hide its lower end.
    let bottom = bottom.min(image.height());
    assert!(
        right <= image.width() && bottom > top + px(100.0),
        "the meter of {name} in a picture of {:?}: {fader}",
        image.dimensions()
    );
    let rows = (top..bottom).flat_map(|y| (left..right).map(move |x| (x, y)));
    rows.map(|(x, y)| image.get_pixel(x, y).0).collect()
}

/// An output for Loop 1 (loop outputs Task 9): sent to a new bus, whose meter
/// shows it while the channel's falls silent; undone and done again; back on
/// its channel when the bus goes, which the status line says; and kept in the
/// file.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn a_loop_gets_its_own_output() {
    let home = temp_home();
    let Looped {
        mut app,
        w,
        mixer,
        panel,
        slot,
    } = song_with_a_loop(home.path());
    let goes_to = |app: &mut App, to: &str| {
        wait_in_tree(app, &panel, &format!("Loop 1 output {to}"), |n| {
            let output = find_role(n, "button", "Loop 1 output")?;
            (output["value"] == to).then_some(())
        });
    };
    let r = run_in(&mut app, &w, "mixer.new_bus", json!({}));
    assert_eq!(r["status"], "Bus 1", "{r}");
    goes_to(&mut app, "This channel");
    // Only the loop plays on.
    let d = app.call("state.get", json!({"target": "document", "window": w}));
    let (seq, track) = (&d["selected_seq"], &d["lanes"][0]);
    assert_eq!(track["name"], "Audio 1", "{d}");
    let params = json!({"seq": seq, "lane": track["id"], "mute": true});
    run_in(&mut app, &w, "track.set_flags", params);
    let silent = meter_drawn(&mut app, &mixer, "Bus 1");
    // Waits until the loop is on the meter of `on` and not on that of `off`.
    let heard = |app: &mut App, on: &str, off: &str| {
        let deadline = Instant::now() + Duration::from_millis(WAIT_MS);
        loop {
            let lit = meter_drawn(app, &mixer, on) != silent;
            if lit && meter_drawn(app, &mixer, off) == silent {
                return;
            }
            assert!(Instant::now() < deadline, "the loop is not on {on} alone");
            std::thread::sleep(Duration::from_millis(100));
        }
    };
    heard(&mut app, "Audio 1", "Bus 1");

    let bus = strip_named(&mixer_state(&mut app, &w), "Bus 1")["id"].clone();
    let params = json!({"slot": slot, "loop": 1, "to": "bus", "bus": bus});
    let r = run_in(&mut app, &w, "looper.set_output", params);
    assert_eq!(r["undo"], "Change Looper", "{r}");
    goes_to(&mut app, "Bus 1");
    heard(&mut app, "Bus 1", "Audio 1");
    run_in(&mut app, &w, "edit.undo", json!({}));
    goes_to(&mut app, "This channel");
    heard(&mut app, "Audio 1", "Bus 1");
    run_in(&mut app, &w, "edit.redo", json!({}));
    goes_to(&mut app, "Bus 1");
    heard(&mut app, "Bus 1", "Audio 1");

    let r = run_in(&mut app, &w, "mixer.remove_bus", json!({"strip": bus}));
    let said = "Loop 1 on Audio 1 is back on its channel: Bus 1 was deleted.";
    assert_eq!(r["status"], said, "{r}");
    goes_to(&mut app, "This channel");
    run_in(&mut app, &w, "edit.undo", json!({}));
    goes_to(&mut app, "Bus 1");
    heard(&mut app, "Bus 1", "Audio 1");

    run_in(&mut app, &w, "transport.stop", json!({}));
    app.wait(&w, json!({"condition": "stopped"}));
    let saved = home.path().join("Routed.vizdaw");
    run_in(&mut app, &w, "file.save_as", json!({"path": saved}));
    app.quit();
    let project = |path: &std::path::Path| -> Value {
        serde_json::from_slice(&std::fs::read(path.join("project.json")).unwrap()).unwrap()
    };

    let mut app = App::start(home.path(), false);
    let w = app.call("app.open", json!({"path": saved}))["window"].clone();
    wait_for_insert(&mut app, &w, slot.as_u64().unwrap(), |i| {
        i["status"] == "live"
    });
    let again = home.path().join("Again.vizdaw");
    run_in(&mut app, &w, "file.save_as", json!({"path": again}));
    let (was, now) = (project(&saved), project(&again));
    assert_eq!(now["mixer"], was["mixer"]);
    let (mut before, mut loops) = (Vec::new(), Vec::new());
    values_of(&was, "loops", &mut before);
    values_of(&now, "loops", &mut loops);
    assert_eq!(loops, before, "the loops are as they were saved");
    assert_eq!(loops.len(), 1, "one looper: {loops:?}");
    assert_eq!(loops[0][0]["output"], json!({"bus": bus}), "{loops:?}");
    assert!(loops[0][1].get("output").is_none(), "{loops:?}");
    app.quit();
}

/// The tracks of the shown sequence as (name, muted), from the top.
fn mutes(app: &mut App, w: &Value) -> Vec<(String, bool)> {
    let d = app.call("state.get", json!({"target": "document", "window": w}));
    let lanes = d["lanes"].as_array().unwrap().iter();
    lanes
        .map(|l| {
            let name = l["name"].as_str().unwrap().to_owned();
            (name, l["mute"].as_bool().unwrap())
        })
        .collect()
}

/// Bounce in Place: a track of the demo song bounced, taken back, done again,
/// saved and opened by a new app. An app that runs offline never makes the
/// built-in synth, so its tracks make no sound here, and the bounce says so.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn bounce_in_place_and_back() {
    const ID: &str = "track.bounce_in_place";
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());
    let d = app.call("state.get", json!({"target": "document", "window": w}));
    let seq = d["selected_seq"].as_u64().unwrap();
    let lane = |d: &Value, name: &str| {
        let mut lanes = d["lanes"].as_array().unwrap().iter();
        lanes.find(|l| l["name"] == name).unwrap()["id"].clone()
    };
    let before = mutes(&mut app, &w);
    let params = json!({"id": ID, "window": w, "params": {"seq": seq, "lane": lane(&d, "Chords")}});
    let e = app.call_err("command.run", params);
    let silent = "Chords made no sound, so nothing was added.";
    assert!(e.message.contains(silent), "{e}");
    assert_eq!(mutes(&mut app, &w), before);

    let src = home.path().join("Tone.caf");
    audio_file(&src, 96_000);
    let params = json!({"path": src, "seq": seq, "tick": 0});
    run_in(&mut app, &w, "media.import", params);
    let before = mutes(&mut app, &w);
    let d = app.call("state.get", json!({"target": "document", "window": w}));
    let (name, _) = before.last().unwrap().clone();
    let id = lane(&d, &name);
    let r = run_in(&mut app, &w, ID, json!({"seq": seq, "lane": id}));
    assert_eq!(r["undo"], "Bounce in Place", "{r}");
    let mut after = before.clone();
    after.last_mut().unwrap().1 = true;
    after.push((format!("{name} (bounced)"), false));
    assert_eq!(
        mutes(&mut app, &w),
        after,
        "below its source, which is muted"
    );
    run_in(&mut app, &w, "edit.undo", json!({}));
    assert_eq!(mutes(&mut app, &w), before);
    run_in(&mut app, &w, "edit.redo", json!({}));
    assert_eq!(mutes(&mut app, &w), after);
    let saved = home.path().join("Bounced.vizdaw");
    run_in(&mut app, &w, "file.save_as", json!({"path": saved}));
    app.quit();

    let mut app = App::start(home.path(), false);
    let w = app.call("app.open", json!({"path": saved}))["window"].clone();
    app.wait(&w, json!({"condition": "documents_at_least", "count": 1}));
    assert_eq!(mutes(&mut app, &w), after);
    let m = app.call("state.get", json!({"target": "media", "window": w}));
    let media = m["items"].as_array().unwrap_or_else(|| panic!("{m}"));
    assert_eq!(media.len(), 2, "{m}");
    assert!(media.iter().all(|m| m["offline"] == false), "{m}");
    assert!(media.iter().any(|m| m["origin"] == "bounced"), "{m}");
    app.quit();
}

/// A beat from nothing over the channel: a pattern with 6 steps against 4,
/// split, saved, opened again, bounced and exported, then made notes and
/// back.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn a_beat_is_made_split_exported_and_reopened() {
    const BAR: i64 = 4 * 15_360;
    let tmp = temp_home();
    let mut app = App::start(tmp.path(), false);
    let home = app.launched.home.clone();
    let w = app.command("file.new", json!({}))["window"].clone();
    app.wait(&w, json!({"condition": "documents_at_least", "count": 1}));
    run_in(&mut app, &w, "track.new_instrument", json!({}));
    // The Step Editor offers a pattern of four bars on the selected track.
    run_in(&mut app, &w, "editors.step_editor", json!({}));
    let create = wait_in_tree(&mut app, &w, "Create Pattern", |n| {
        find_role(n, "button", "Create Pattern")
    });
    let click = json!({"window": w, "element": create["id"]});
    app.call("ui.click", click);
    wait_in_tree(&mut app, &w, "the pattern", |n| {
        labelled_like(n, "Rows meet")
    });
    let patterns = |app: &mut App, w: &Value| -> Vec<Value> {
        let doc = app.call("state.get", json!({"target": "document", "window": w}));
        let seq = doc["selected_seq"].clone();
        let params = json!({"target": "regions", "seq": seq, "window": w});
        let r = app.call("state.get", params);
        let all = r["regions"].as_array().unwrap_or_else(|| panic!("{r}"));
        let mut all: Vec<Value> = all
            .iter()
            .filter(|r| r["kind"] == "pattern")
            .cloned()
            .collect();
        all.sort_by_key(|r| r["tick"].as_i64());
        all
    };
    let region = patterns(&mut app, &w)[0]["event"].clone();
    let get = |app: &mut App, w: &Value, region: &Value| {
        run_in(app, w, "pattern.get", json!({"region": region}))["pattern"].clone()
    };

    // 6 against 4, in quarters.
    let rows = get(&mut app, &w, &region)["rows"].clone();
    for (i, steps) in [(0, "110 . 90 ."), (1, "100 . . 100x2 . .")] {
        let row = rows[i]["row"].clone();
        let n = steps.split(' ').count();
        let size = json!({"region": region, "row": row, "steps": n, "size": "1/4"});
        run_in(&mut app, &w, "pattern.set_row", size);
        let set = json!({"region": region, "row": row, "steps": steps});
        run_in(&mut app, &w, "pattern.set_steps", set);
    }
    let beat = get(&mut app, &w, &region);
    assert_eq!(beat["rows_meet_every"], 12.0, "three bars: {beat}");
    wait_for_node(&mut app, &w, "Rows meet every 3 bars");

    // Split inside the six's second pass: the second piece goes on there.
    let split = json!({"event": region, "tick": 2 * BAR});
    run_in(&mut app, &w, "region.split", split);
    let pieces = patterns(&mut app, &w);
    assert_eq!(pieces.len(), 2, "{pieces:?}");

    let saved = home.join("beat.vizdaw");
    run_in(&mut app, &w, "file.save_as", json!({"path": saved}));
    let before: Vec<Value> = pieces
        .iter()
        .map(|p| get(&mut app, &w, &p["event"]))
        .collect();
    app.quit();

    let mut app = App::start(tmp.path(), false);
    let w = app.call("app.open", json!({"path": saved}))["window"].clone();
    let pieces = patterns(&mut app, &w);
    let after: Vec<Value> = pieces
        .iter()
        .map(|p| get(&mut app, &w, &p["event"]))
        .collect();
    assert_eq!(after, before);

    let wav = home.join("beat.wav");
    let bounce = json!({"path": wav, "bits": "16", "rate": 48_000});
    run_in(&mut app, &w, "file.bounce", bounce);
    let (rate, _, _, frames, samples) = read_wav16(&wav);
    assert!(rate == 48_000 && frames >= 4 * 96_000, "{frames} frames");
    for bar in 0..4 {
        let from = bar * 2 * 96_000;
        let heard = samples[from..from + 96_000].iter().any(|s| *s != 0);
        assert!(heard, "bar {} is silent", bar + 1);
    }

    let smf = home.join("beat.mid");
    let r = run_in(&mut app, &w, "file.export_midi", json!({"path": smf}));
    assert!(r.to_string().contains("Patterns became notes"), "{r}");
    assert_eq!(&std::fs::read(&smf).unwrap()[..4], b"MThd");

    let first = pieces[0]["event"].clone();
    run_in(&mut app, &w, "pattern.to_notes", json!({"region": first}));
    assert_eq!(patterns(&mut app, &w).len(), 1);
    run_in(&mut app, &w, "edit.undo", json!({}));
    assert_eq!(patterns(&mut app, &w).len(), 2);
    assert_eq!(get(&mut app, &w, &first), before[0]);
    app.quit();
}
