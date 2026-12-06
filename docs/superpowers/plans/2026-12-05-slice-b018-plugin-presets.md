# Slice b018: Plug-in Presets, Editor Focus and the Black Reopen (B-018, B-019) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** give the owner a plug-in trace to switch on, stop VizDAW writing stale values over a preset a plug-in loads itself, let a plug-in's editor keep the keyboard, and pin and fix the editor that reopens black.

**Architecture:**
- **Trace (Tasks 1–2).** `core_host::trace` is a process-wide, off-by-default log writer, switched on by `VIZDAW_TRACE_PLUGINS=1` at launch. The AU layer (`platform-macos`), the plug-in host (`core-host`) and the plug-in windows (`vizdaw-gpui`) write lines to it through one macro. When the trace is off, the macro costs one relaxed atomic load and evaluates no arguments.
- **Known defect (Tasks 3–4).** The fix is format-agnostic, in `core-host`:
  - On a plug-in's "values changed" notice, and before every re-activation, the host reads the plug-in's values. Any value that differs from what the host believes it holds becomes the plug-in's own, so nothing stale is re-sent.
  - Once the plug-in has been quiet for 500 ms, the session adopts its state as one undo step, "Change Plugin Settings": `SetPluginState` plus the automated parameters' static values, in one transaction.
  - The AU layer turns the property notices plug-ins post (PresentPreset, CurrentPreset, ClassInfo, ParameterList) into that notice. CLAP and VST3 already report it (`params_changed`).
- **Focus (Task 5).** The plug-in window gives the editor's `NativeView` GPUI focus when the editor opens, and makes the plug-in's own view first responder. GPUI then lets the plug-in take the keyboard whenever it asks, and stops moving it back. ⌘W is reserved on the `NativeView`. A vendored GPUI patch is a conditional step, done only if the owner's trace shows it is needed.
- **B-019 (Task 6).** Regression tests pin the reopen path. The trace records the view's health at open and 1 s later. The fix comes from a decision table keyed on the owner's trace. The docs are in the same task.

**Tech Stack:** Rust 2024. AudioToolbox through the existing `platform-macos` FFI, and objc2 0.6 for AppKit reads. GPUI is a git dependency pinned to zed `f4fe0be1f8c7974db07e01c5cd05bee0cf4eb8d9`. The test CLAP plug-in is built with clack. No new external dependency. `vizdaw-gpui` gains a path dependency on `core-host`, which is already in its graph.

**Spec:** the owner's reports B-018 and B-019 in `docs/testing/bugs.md`, with the owner's answers and what Claude read from the owner's screen recording. The read-only diagnosis was at `.superpowers/b018-diagnosis.md` in the worktree, which is not in git. The parts this plan relies on are copied below under "Evidence".

## Evidence (copied from the diagnosis; file:line at next 94605d41)

**What the owner saw (B-018):** there are two third-party effect AUs in insert slots on audio tracks, and their editors were opened from the slot.
- Plug-in A is a channel-strip suite. Neither its previous and next arrows nor its separate preset window loads a preset. In that window a double-click or Return loads nothing, though Tab and the arrow keys move through the list. The owner's recording shows the chosen preset's name in plug-in A's "modified" colour afterwards, which fits a stale write-back.
- Plug-in B is a compressor. Its arrows load presets. A pick from its three-level drop-down list closes the list with nothing loaded.
- Plug-in C is a compressor with a one-level drop-down. It works.
- Editing knobs works in all three. Play doesn't help, and neither does a second pick. Not tried in 26.x.

**B-019:** after the editor is closed with the window's close button and reopened from the slot, the window shows its Bypass and Learn bar, but the plug-in area is black. Seen once, with plug-in A, after the preset attempts.

**The known defect, confirmed with a probe.** A C probe registered an AU event listener the way `GestureListener` does: per parameter id, value plus begin plus end, on a dispatch queue, interval 0. It ran against the system's distortion unit and two of its reverb units:

| What happened | Parameters changed | Listener events |
|---|---|---|
| (1) preset set through `kAudioUnitProperty_PresentPreset`, the path a plug-in's view or its own preset code uses | 15 / 13 / 4 | **0** |
| (2) `AUParameterListenerNotify(kAUParameterListener_AnyParameter)` | n/a | one per parameter, with the real id and value |
| (3) host `AudioUnitSetParameter` | 1 | **0** |

**The chain:**
- The AU host listens only for per-parameter value and gesture events (`platform-macos/src/au/ffi.rs` `GestureListener::new`) and for latency (`Unit::watch_latency`).
- `AuInstance::idle` (`platform-macos/src/au/mod.rs`) reports only `latency_changed`.
- `Live.sent`, and the overlay in the document, keep the old preset's values. `PluginHost::activate` (`core-host/src/host.rs`, "Values the engine never saw must reach the new processor") queues every `live.sent` value to the new processor.
- That activation runs on every restart: a latency change, which a preset can cause (`service_instance` → `returned` → `activate`), a rate or block-size change, or `unpark`.
- `apply_want` pushes overlay values on undo or redo, and pushes `base` for removed overlay entries.
- A preset change never sets `state_dirty`, so the song isn't marked edited, and Close without saving loses it.
- `HostWrites::take_echo` drops a later notice of a value the host once wrote, but v2 `AudioUnitSetParameter` never echoes (probe 3).

**Focus suspicions (GPUI hosting, new in 27.1):**
- `vizdaw-gpui/src/plugin_windows/view.rs` `PluginWindowView::new` focuses the window's root: `window.focus(&focus, cx)`. Nothing ever focuses the editor's `NativeView`.
- In the GPUI checkout `~/.cargo/git/checkouts/zed-a70e2ad075855582/f4fe0be/crates/gpui_macos/src/window/native_views.rs`:
  - `may_take_input` (~568–596) lets a native view become first responder only during a press GPUI delivers (`clicked`), or while GPUI's focus is already on it. A plug-in that asks from mouseUp or a deferred call is refused.
  - `reconcile_first_responder` (~608–640) moves first responder to GPUI's view whenever GPUI's focus isn't the native view. It runs on every focus change and every layout change (`apply_layout` ~373–470).
- Plug-ins built with a common plug-in framework close their pop-up menu about 10 ms after none of their views holds keyboard focus, which fits plug-in B's nested list. Plug-in A's native menus send nil-targeted actions up the responder chain.
- Other leads, not fixed here: AU v2 instances are created on the loader thread; main-thread reads (60 Hz parameter reads, autosave `ClassInfo` reads) run while a plug-in menu is open. The trace records the reads (Task 1) so the owner's run can rule them in or out.

**B-019, what the code does on reopen (read for this plan):** VizDAW caches nothing.
- The close button calls `on_window_should_close` → `later(close)`. That closes the editor: `AuEditor::close` drops `ffi::View`, whose `Drop` calls `removeFromSuperview`. It then destroys the container (`EditorHost::destroy`) and removes the GPUI window.
- A reopen from the slot (`show_later` → `show`) makes a new GPUI window. Then `cx.defer(attach)` runs `EditorHost::create`: a new `NSView` container wrapped in a new `gpui::NativeView`.
- `open_now` follows. It calls `AuEditor::open` → `Unit::start_editor_view` → `cocoa_view`, which makes a new factory and a new view from `uiViewForAudioUnit:withSize:`. `View::attach` adds it at (0,0) in the container.
- The container is hidden until a frame paints the `NativeView` (`apply_layout`), so the plug-in's view joins a hidden hierarchy and is unhidden one frame later.
- Whether plug-in A returns a cached view, keeps a renderer tied to the old one, or stops drawing while hidden is inside the plug-in. Only the trace can tell.

## Global Constraints

- **CI stops at `cargo fmt --check`.** Run `cargo fmt --all -- --check` before every commit.
- **vizdaw-app integration tests need `--features test-support`:** `cargo test -p vizdaw-app --features test-support`.
- **Every cargo command on the Mac runs under the perl process-group alarm with `CARGO_BUILD_JOBS=4`,** with `export PATH="$HOME/.cargo/bin:$PATH"`. That includes `fmt` and `clippy`:
  ```
  CARGO_BUILD_JOBS=4 perl -e '$t=shift;$p=fork;if(!$p){setpgrp(0,0);exec @ARGV}$SIG{ALRM}=sub{kill 9,-$p;exit 142};alarm $t;waitpid($p,0);exit($?>>8)' 1500 cargo test -p core-host --test host
  ```
  - Use 1500 seconds for one test target or `cargo fmt`, and 3000 for a crate's full tests or the workspace clippy.
  - Exit 142 is a hang to diagnose, never a pass.
  - Run in the foreground, and never kill a process you did not start.
- **Before every commit:** `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and the tests the task names. No `#[allow(dead_code)]`, and no item left unused for a later task.
- **No vendor, DAW, plug-in or brand names in repo or UI text.** In code, comments, tests, docs and commits the owner's plug-ins are "plug-in A/B/C". Test plug-ins and the system's built-in units go by their existing constants (`DISTORTION`, `aufx/dely/appl`). Licence notices are exempt. The trace file is written on the owner's Mac and may contain the plug-in IDs found there. It is not repo text.
- **Subagents never launch the GUI, never run `auval`, and never use `git stash`.** No screen tools. Tests that touch AppKit use bare `NSView`s, as `platform-macos/tests/au_editor.rs` does, and never show a window.
- **Never read the owner's stems-script folder in `~/workspace`.**
- **Tests use temp homes** (`temp_home()`, `tempfile::tempdir()`). No test calls `trace::start_from_env` or sets `HOME`. Trace tests write to a temp path.
- **Review pace (owner):** review loops fix only crashes, data loss, wrong overwrites and wrong results. Everything else goes to the backlog (Task 6).
- **Linux:** this slice changes shared code (`core-host`, `core-ffi`, `test-plugins`). After Tasks 1, 3 and 4, the Linux box runs `cargo test -p core-host -p core-ffi -p test-plugins` under Xvfb, through the controller's `box.sh`, on `/mnt/ssd250` or `/mnt/hdd3tb`, never the main SSD. `vizdaw-gpui` changes are checked by Linux CI.
- **Never commit** `.DS_Store`, `.superpowers/`, `target/` or generated FFI files. Don't push.
- **Disk:** if `df -h .` shows under 20 GB free, run `cargo clean -p vizdaw-gpui -p vizdaw-app` first.
- **Commit trailers** go on every commit:
  ```
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01QPzFTS3DgR5v1Njo5p5jh7
  ```

## Rulings (this plan's)

1. **The trace switch is the environment variable `VIZDAW_TRACE_PLUGINS=1`, not a Settings switch.**
   - It needs no UI text, no settings schema and no theme work.
   - It can't be left on by mistake across launches.
   - It works the same on Linux.
   - The owner starts it with one Terminal line: `open -n --env VIZDAW_TRACE_PLUGINS=1 "$HOME/Applications/VizDAW Test.app"` (`man open` documents `--env`).
2. **Where the trace goes, and what happens to the last one.**
   - On macOS: `~/Library/Logs/VizDAW/plugin-trace.log`. On Linux: `$XDG_STATE_HOME/VizDAW/plugin-trace.log`, else `~/.local/state/VizDAW/plugin-trace.log`.
   - Each traced launch moves the previous file to `plugin-trace.1.log` and starts a new one.
   - The trace is never sent anywhere.
3. **The audio thread writes no trace lines.** Host writes are logged where the main thread queues them, with their cause. Values the engine sends from automation lanes are not traced, and the header says so.
4. **The plug-in's own change: what counts, and how it is detected.**
   - It is any value the plug-in holds that differs from what the host believes it holds:
     - the overlay value in `sent`, else the `base` value;
     - for a stepped parameter, the values are compared rounded; for any other, within 1e-4 of the parameter's range.
   - These parameters are never counted:
     - automated parameters (any lane of the document);
     - values queued and not yet delivered (`ParamSender::undelivered`);
     - `unsaved_params`.
   - The host checks only on the plug-in's notice (`InstanceEvents::params_changed`), and before every re-activation. It never checks by polling.
5. **Undo model.**
   - A plug-in's own change becomes one undo step, `"Change Plugin Settings"`, once the plug-in has been quiet for `OWN_CHANGE_QUIET` = 500 ms and no gesture of it is open.
   - The step is a transaction of `MixerCmd::SetPluginState { slot, bytes }` and, when automated parameters keep static values, `MixerCmd::SetPluginParams { slot, params: keep }`.
   - Undo restores the old state blob and overlay, so the old preset comes back whole; redo brings the new one back.
   - While an edit is open, the step waits like held gestures do.
   - A refused `SetPluginState` (over `MAX_STATE_BYTES`, or empty bytes) makes no step. It sets `plugin_dirty`, so Close still asks, and it adds one problem line.
6. **VizDAW's own preset buttons on the keyboard (`surface_preset`) keep Ruling 7: no undo step.** After the load, the host folds the new state into the document with `capture_with`, as a save does. That ends the same stale write-back there.
7. **The host's own state writes are never the plug-in's own change.**
   - `AuInstance::load_state` and `load_preset` clear the AU's state-notice flag after their call. Notices that arrive late, from bridged units, find no difference in the values and make no step.
8. **Focus.**
   - The plug-in window focuses the editor's `NativeView` handle after every successful editor open, and the root when the editor closes.
   - After focusing, it makes the plug-in's top view first responder.
   - `CloseWindow` is reserved on the `NativeView`, so ⌘W never reaches the plug-in.
   - GPUI is not vendored today: it is a git dependency at rev `f4fe0be`. The repo's only patched crate is `vendor/rustysynth`, through `[patch.crates-io]`. A GPUI patch would be `vendor/gpui_macos` through `[patch."https://github.com/zed-industries/zed"]`. It is done only if the owner's trace calls for it (Task 5, Step 7).
9. **The next free manual check is M58.** M56 is the highest in `docs/testing/manual-checks.md`, and the icons slice holds M57.
10. **The B-018 and B-019 status lines in `docs/testing/bugs.md` are the controller's,** written after the merge. No task edits `bugs.md`.

## Review Focus

1. **A plug-in that keeps changing its own values** (auto modes, learning, a randomiser). Expected: one undo step per burst, after it settles, never one per tick. Pinned in Task 3: `a_burst_of_own_changes_is_one_report_after_the_quiet`.
2. **Automation playing back a parameter the plug-in holds.** Expected: never taken for the plug-in's own change, and no step. Pinned in Task 3: `an_automated_parameter_is_never_the_plugins_own_change`.
3. **A notice while the user drags one of the plug-in's own knobs.** Expected: the drag stays its own step, and the check waits for the release. Pinned in Task 3: `a_notice_during_an_open_gesture_waits_for_its_end`.
4. **Undo or redo of a plug-in preset, or a state restore by the host, whose notices the plug-in posts late.** Expected: no new step, and the old values come back whole. Pinned in Task 3 (`undo_brings_the_old_values_back_and_makes_no_new_step`) and Task 4 (`a_preset_the_host_loads_is_not_the_units_own`).
5. **A parameter the plug-in quantises** (the host sent 2.3 to a stepped parameter, and it holds 2). Expected: not a change. Pinned in Task 3: `a_quantised_value_is_not_an_own_change`.

---

## Order, and the owner's trace run

| Task | Waits for | Changes after the owner's trace run? |
|---|---|---|
| 1 Trace: writer, AU and host | nothing | no |
| 2 Trace: plug-in windows | 1 | no |
| — **Owner trace run** | 2 merged into a test build (controller) | — |
| 3 Host: never write stale values | 1 | no |
| 4 AU notices and the undo step | 3 | **maybe**: Step 8 is done only if plug-in A posts none of the watched notices |
| 5 Editor focus | 2, 4 | **yes**: Step 7, the GPUI patch, is done only if the trace shows it is needed |
| 6 B-019 and docs | 5 | **yes**: Step 4 picks the fix from the trace |

- **The owner's trace run happens after Task 2.**
  - The controller builds `~/Applications/VizDAW Test.app` with `scripts/make-gpui-app.sh` from the branch after Task 2, and gives the owner the instructions at the end of Task 2.
  - Tasks 3 and 4 go on while the owner runs it.
  - If the trace is not back when Task 5 starts, Task 5 does Steps 1–6 only. Step 7 becomes a backlog row, and Task 6 takes row D of its decision table.

---

### Task 1: The plug-in trace: writer, AU notices and host writes

**Files:**
- Create: `crates/core-host/src/trace.rs`; `crates/core-host/tests/plugin_trace.rs`; `crates/platform-macos/tests/au_trace.rs`
- Modify: `crates/core-host/src/lib.rs` (`pub mod trace;`); `crates/core-host/src/instance.rs` (`PluginInstance::set_trace_slot`); `crates/core-host/src/host.rs` (trace lines at each write, restart, load and capture)
- Modify: `crates/platform-macos/src/au/ffi.rs` (`Notices`, `WATCHED`, `Unit::watch_properties` replacing `watch_latency`, the gesture callback); `crates/platform-macos/src/au/mod.rs` (`AuInstance` and `AuEditor` lines, read counts)
- Modify: `crates/vizdaw-gpui/Cargo.toml` (`core-host = { path = "../core-host" }`); `crates/vizdaw-gpui/src/lib.rs` (`run()` starts the trace)

**Interfaces:**
- Produces (`core_host::trace`):
  - `pub const ENV: &str = "VIZDAW_TRACE_PLUGINS";`
  - `pub fn enabled() -> bool`: one `Relaxed` load of a static `AtomicBool`.
  - `pub fn default_path(home: &Path, xdg_state: Option<&Path>) -> PathBuf`
  - `pub fn start(path: &Path, header: &str) -> std::io::Result<()>`: creates the folder, renames an existing file to `plugin-trace.1.log` beside it, writes the header and sets `enabled()`.
  - `pub fn start_from_env(header: &str) -> Option<PathBuf>`: starts only when `ENV` is `"1"`, reading `HOME` and `XDG_STATE_HOME`. On failure it prints one stderr line and returns `None`.
  - `pub fn write(area: &str, args: std::fmt::Arguments<'_>)`
  - `pub fn values(v: &[(ParamId, f64)]) -> String`: `[3=0.25,7=1]`, at most 32 entries, then ` +N more`.
  - `#[macro_export] macro_rules! plugin_trace { ($area:literal, $($arg:tt)*) => { if $crate::trace::enabled() { $crate::trace::write($area, format_args!($($arg)*)) } } }`
  - `PluginInstance::set_trace_slot(&mut self, slot: u64) {}`: the default does nothing. The host calls it right after `finish` makes the instance.
- Produces (`platform-macos`, crate-private): `pub(crate) struct Notices { slot: AtomicU64, latency: AtomicBool, counts: [AtomicU32; WATCHED.len()] }`; `pub(crate) const WATCHED: [(AudioUnitPropertyID, &str); 14]`; `Unit::watch_properties(&mut self, notices: Arc<Notices>) -> Result<(), String>`.

**The line format** is `{secs:>10.3} {thread} {area} {message}`, where `secs` counts from `start` and `thread` is the thread's name or `t<id>`. The header is four lines:
- `# VizDAW plug-in trace`
- `# {header}`, where the app passes `vizdaw_app::about::title()`
- `# started {unix secs} pid {pid} os {OS} arch {ARCH}`
- `# not traced: values the engine sends from automation lanes (audio thread)`

Each `write` locks a `Mutex<Option<File>>`, writes one line and flushes it.

**Messages** (the exact text, so the owner's trace reads the same everywhere):

| Area | Message | Where |
|---|---|---|
| `au` | `slot={s} notice property={Name} scope={n} element={n}` | the property listener, when on the main thread |
| `au` | `slot={s} notice property={Name} count={n} off-main` | `AuInstance::idle`, draining `counts` |
| `au` | `slot={s} notice param id={id} value={v} kind={value\|begin\|end}` | `GestureListener`'s callback, on its queue |
| `au` | `slot={s} param id={id} value={v} taken-as={echo\|user}` | `AuInstance::gestures` |
| `au` | `slot={s} write params={values}` | `AuInstance::set_params` |
| `au` | `slot={s} write ClassInfo bytes={n} result={ok\|err: …}` / `read ClassInfo bytes={n}` | `load_state` / `save_state` |
| `au` | `slot={s} write PresentPreset number={n} name={name}` | `load_preset` |
| `au` | `slot={s} reads params={n} presets={n} last-1s` | `idle`, once a second when non-zero (counts from `param_value` and `presets`) |
| `au` | `slot={s} editor open kind={cocoa\|controller\|generic} view=0x{addr} class={Class} frame={w}x{h} same-view-as-last={yes\|no}` / `editor close view=0x{addr}` | `AuEditor::attach` / `close` |
| `host` | `slot={s} load plugin={id} state={bytes\|none} overlay={values}` | `finish` |
| `host` | `slot={s} write cause={cause} params={values}` | every main-thread write. `cause` is one of: `restart-resend`, `restart-lost`, `overlay`, `overlay-removed`, `defaults`, `mixer`, `refresh`, `own-change` (Task 3) |
| `host` | `slot={s} write cause=state-restore bytes={n}` | `apply_want` loading a blob |
| `host` | `slot={s} restart reason={latency\|plug-in\|rate\|block\|unpark}` / `slot={s} reactivated` | `service_instance`, `reconfigure`, `unpark` / `returned` |
| `host` | `slot={s} capture bytes={n} keep={values}` | `capture_kept` |

`WATCHED` lists these properties, by AudioToolbox constant: ClassInfo, ParameterList, ParameterInfo, StreamFormat, ElementCount, Latency, SupportedNumChannels, ParameterValueStrings, TailTime, BypassEffect, LastRenderError, CurrentPreset, PresentPreset and OfflineRender.
- Latency is registered always, as now, and sets `latency`.
- The rest are registered only when `trace::enabled()` at load. When the trace is off, nothing is added.
- The listener is one `extern "C-unwind"` function with the `Arc<Notices>` as refcon, kept alive as `latency_flag` is today.
- It writes a line only when `pthread_main_np() != 0`. On any other thread it bumps the property's count, so an audio-thread notice such as LastRenderError stays real-time safe.

`GestureListener::new` and `AuEditor` get a clone of the same `Arc<Notices>` for `slot`.

- [ ] **Step 1: Write the failing tests**

`core-host/src/trace.rs`, a unit test. It runs in the lib test binary, where nothing starts the trace:
```rust
#[test]
fn off_by_default_and_arguments_are_not_evaluated() {
    let n = std::cell::Cell::new(0);
    let bump = || { n.set(n.get() + 1); 1 };
    assert!(!enabled());
    crate::plugin_trace!("host", "x={}", bump());
    assert_eq!(n.get(), 0);
}

#[test]
fn values_are_capped_at_32() {
    let v: Vec<(ParamId, f64)> = (0..40).map(|i| (ParamId(i), 0.5)).collect();
    let s = values(&v);
    assert!(s.starts_with("[0=0.5,1=0.5,") && s.ends_with("31=0.5] +8 more"), "{s}");
    assert_eq!(values(&[]), "[]");
}
```

`core-host/tests/plugin_trace.rs`, its own process:
```rust
#[test]
fn a_started_trace_writes_its_header_and_lines_and_keeps_the_last_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Logs/VizDAW/plugin-trace.log");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "old run\n").unwrap();
    core_host::trace::start(&path, "VizDAW test").unwrap();
    assert!(core_host::trace::enabled());
    core_host::plugin_trace!("host", "slot={} write cause={} params={}", 7, "restart-resend",
        core_host::trace::values(&[(ParamId(3), 0.25)]));
    let old = std::fs::read_to_string(path.with_file_name("plugin-trace.1.log")).unwrap();
    assert_eq!(old, "old run\n");
    let text = std::fs::read_to_string(&path).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "# VizDAW plug-in trace");
    assert_eq!(lines[1], "# VizDAW test");
    assert!(lines[3].starts_with("# not traced:"));
    let last = lines.last().unwrap();
    assert!(last.ends_with(" host slot=7 write cause=restart-resend params=[3=0.25]"), "{last}");
    assert!(last.trim_start().split(' ').next().unwrap().parse::<f64>().is_ok());
}

#[test]
fn the_default_path_is_the_platforms_log_folder() {
    let home = std::path::Path::new("/h");
    #[cfg(target_os = "macos")]
    assert_eq!(core_host::trace::default_path(home, None),
        std::path::Path::new("/h/Library/Logs/VizDAW/plugin-trace.log"));
    #[cfg(not(target_os = "macos"))]
    {
        assert_eq!(core_host::trace::default_path(home, None),
            std::path::Path::new("/h/.local/state/VizDAW/plugin-trace.log"));
        assert_eq!(core_host::trace::default_path(home, Some(std::path::Path::new("/x"))),
            std::path::Path::new("/x/VizDAW/plugin-trace.log"));
    }
}
```

`platform-macos/tests/au_trace.rs`, its own process, `#![cfg(target_os = "macos")]`. Test `the_au_layer_traces_writes_notices_and_the_editor`:
- start the trace in a temp dir;
- `au::load("aufx/dist/appl", 48_000.0, 512)`, then `set_trace_slot(7)`;
- `set_params(&[(ParamId(0), 0.3)])`; `save_state()`, then `load_state(&bytes)`; `load_preset(1)`; `simulate_ui_gesture(ParamId(0), 0.6)`;
- poll `gestures()` for up to 300 ms; call `idle()` once.

Assert that the file has lines ending in these (`contains`, not equality):
- `au slot=7 write params=[0=0.3]`
- `au slot=7 read ClassInfo bytes=`
- `au slot=7 write ClassInfo bytes=`, then ` result=ok`
- `au slot=7 write PresentPreset number=`
- `au slot=7 notice param id=0 value=0.6 kind=value`
- `au slot=7 param id=0 value=0.6 taken-as=user`

Don't assert property-notice lines here: whether the system's units post them is Task 4's check.

- [ ] **Step 2: Run the tests and see them fail**

Run, each under the alarm:
- `cargo test -p core-host --lib trace`
- `cargo test -p core-host --test plugin_trace`
- `cargo test -p platform-macos --test au_trace`

Expected: compile errors, because `trace` and `set_trace_slot` don't exist.

- [ ] **Step 3: Implement `core_host::trace`** with the interfaces and format above.

- [ ] **Step 4: Implement the AU lines.**
- `AuInstance::new` makes the `Arc<Notices>` and calls `watch_properties`.
- `set_trace_slot` stores the slot.
- Write the lines from the table at the places it names.
- `AuEditor` keeps the last view's address in `last_view: usize` for `same-view-as-last`.
- The read counts are two `Cell<u32>` fields plus the time of the last flush.

- [ ] **Step 5: Implement the host lines** in `host.rs` at the places the table names.
- `apply_want` gains an `id: PluginInstanceId` parameter for its lines.
- `finish` calls `inst.set_trace_slot(id.0)` before loading state.
- Build `values(…)` only inside the macro, so nothing is formatted while the trace is off.

- [ ] **Step 6: Start the trace in the app.** In `vizdaw_gpui::run()`, after the `--version` early return and before `platform_application()`, call `core_host::trace::start_from_env(&vizdaw_app::about::title())`.

- [ ] **Step 7: Run the tests and see them pass.**
- Under the alarm: the three commands from Step 2, then `cargo test -p core-host` and `cargo test -p platform-macos`. Expected: all pass.
- Run `cargo test -p core-host --test rt_alloc_plugins`. Expected: it passes, which shows no allocation was added on the audio thread.

- [ ] **Step 8: fmt, clippy, Linux, commit**
- `cargo fmt --all -- --check` and `cargo clippy --workspace --all-targets -- -D warnings`.
- The controller runs `cargo test -p core-host` on the Linux box under Xvfb.
- Commit:
```bash
git add crates/core-host crates/platform-macos crates/vizdaw-gpui/Cargo.toml crates/vizdaw-gpui/src/lib.rs Cargo.lock
git commit -m "feat(trace): VIZDAW_TRACE_PLUGINS writes AU notices, host writes and restarts to a log file (B-018)"
```

---

### Task 2: The plug-in trace: plug-in windows, focus, first responder, opens and closes

**Files:**
- Create: `crates/vizdaw-gpui/src/plugin_windows/trace.rs` (`FocusFacts`, `FocusLog`; cross-platform, pure); `crates/vizdaw-gpui/tests/plugin_window_trace.rs`
- Modify: `crates/vizdaw-gpui/src/plugin_windows/mod.rs` (lines at show, attach, open, close and retry; the tick's focus poll; `Entry.focus_log`, `Entry.describe_at`)
- Modify: `crates/vizdaw-gpui/src/plugin_windows/macos.rs` (`EditorHost::focus_facts`, `EditorHost::describe_view`, `watch_app_focus`); `linux.rs` and `other.rs` (the same functions answering `None`, or doing nothing)
- Modify: `crates/vizdaw-gpui/src/plugin_windows/view.rs` (GPUI focus-in and focus-out listeners while tracing; `pub(super) fn root_focus(&self) -> &FocusHandle`)

**Interfaces:**
- Consumes: `core_host::plugin_trace!` and `core_host::trace::enabled()` (Task 1).
- Produces:
  - `pub(crate) struct FocusFacts { key: bool, first_responder: String, children: usize, key_window: String, app_active: bool }`, where:
    - `first_responder` is one of `editor:<Class>`, `container`, `gpui`, `window`, `other:<Class>` or `none`;
    - `key_window` is one of `self`, `child:<Class>`, `other:<Class>` or `none`.
  - `pub(crate) struct FocusLog { last: Option<String> }` with `fn line(&mut self, gpui_focus: &str, facts: Option<&FocusFacts>) -> Option<String>`. It returns the message only when it differs from the last one.
  - `EditorHost::focus_facts(&self, window: &Window) -> Option<FocusFacts>`: macOS reads `isKeyWindow`, `firstResponder` classified against the container and GPUI's `NSView`, `childWindows.count`, `NSApp.keyWindow` and `NSApp.isActive`. Linux and the test platform answer `None`.
  - `EditorHost::describe_view(&self) -> Option<String>`, macOS only. For the container's first subview it gives:
    `view=0x{addr} class={Class} frame={w}x{h}@{x},{y} hidden={yes|no} hidden-ancestor={yes|no} in-window={yes|no} layer={Class|none} container={w}x{h} container-hidden={yes|no}`
  - `pub(crate) fn watch_app_focus()`, macOS only. It installs, once, `NSNotificationCenter` observers for `NSWindowDidBecomeKeyNotification`, `NSWindowDidResignKeyNotification`, `NSMenuDidBeginTrackingNotification` and `NSMenuDidEndTrackingNotification`, for any object. The pattern is `co_producer/menu_probe_macos.rs`.

**Messages (area `window`):**
- `slot={s} show window=new|front`
- `slot={s} container made|none reason={…}`
- `slot={s} editor opened size={w}x{h}` / `editor not opened problem={…}`
- `slot={s} close cause={button|cmd-w|slot-gone|document|quit|api}` then `slot={s} closed editor={done|busy-parked}`
- `slot={s} close retried editor={done|busy}`
- `slot={s} focus gpui={editor|root|none} key={yes|no} fr={…} keywin={…} children={n} active={yes|no}`: the tick, on change only. Off macOS it is `focus gpui={…}` alone.
- `slot={s} gpui-focus in={editor|root}` / `out={editor|root}`: from `cx.on_focus_in` and `cx.on_focus_out` on the root's handle and the `NativeView`'s handle, registered only while tracing.
- `slot={s} view at-open {describe}` and `slot={s} view at-1s {describe}`: the tick takes the second one when `describe_at` is 1 s old.
- `app key-window {Class} title={…} ours={plug-in slot s|document|no} parent={Class|none}` / `app resign-key {…}`
- `app menu begin title={…}` / `app menu end`

The tick reads the focus facts only while `trace::enabled()`. When it's off, the tick does no AppKit read and keeps no state.

- [ ] **Step 1: Write the failing tests**

`plugin_windows/trace.rs`, a unit test:
```rust
#[test]
fn a_focus_line_is_written_only_when_something_changed() {
    let mut log = FocusLog::default();
    let f = FocusFacts { key: true, first_responder: "gpui".into(), children: 0,
        key_window: "self".into(), app_active: true };
    assert_eq!(log.line("root", Some(&f)).as_deref(),
        Some("focus gpui=root key=yes fr=gpui keywin=self children=0 active=yes"));
    assert_eq!(log.line("root", Some(&f)), None);
    let g = FocusFacts { first_responder: "editor:SomeView".into(), children: 1, ..f };
    assert_eq!(log.line("editor", Some(&g)).as_deref(),
        Some("focus gpui=editor key=yes fr=editor:SomeView keywin=self children=1 active=yes"));
    assert_eq!(log.line("editor", None).as_deref(), Some("focus gpui=editor"));
}
```

`tests/plugin_window_trace.rs` uses the `mixer_support` setup and the fake from `tests/plugin_windows.rs`; copy the small helpers it needs. It starts the trace in a temp dir. The test is `the_window_trace_records_open_focus_and_close`:
- `show(10)`, then tick;
- `simulate_close` on the window, then `run_until_parked`;
- `show(10)` again, then tick.

Assert that the file has lines containing these, in this order:
- `window slot=10 show window=new`
- `window slot=10 editor opened size=300x200`
- `window slot=10 gpui-focus in=root`
- `window slot=10 close cause=button`
- `window slot=10 closed editor=done`
- `window slot=10 show window=new`

- [ ] **Step 2: Run the tests and see them fail.** Under the alarm: `cargo test -p vizdaw-gpui --lib plugin_windows::trace` and `cargo test -p vizdaw-gpui --test plugin_window_trace`. Expected: compile errors.

- [ ] **Step 3: Implement `trace.rs`, the platform functions and the lines in `mod.rs` and `view.rs`.**
- The close causes are passed as the callers know them:
  - the close button: `on_window_should_close`;
  - ⌘W: the root's `CloseWindow` action;
  - the tick's `step.close`: `slot-gone`;
  - `close_document`: `document`;
  - `on_app_quit`: `quit`;
  - `close_window`: `api`.
- Add `cause: &'static str` to the private `close(token, cx)` as a second parameter and update its callers.
- `install(cx)` calls `platform::watch_app_focus()` when `trace::enabled()`.

- [ ] **Step 4: Run the tests and see them pass.** Run the Step 2 commands, then `cargo test -p vizdaw-gpui --test plugin_windows --test plugin_window_view`. Expected: all pass.

- [ ] **Step 5: fmt, clippy, commit**
```bash
git add crates/vizdaw-gpui
git commit -m "feat(trace): plug-in windows trace opens, closes, GPUI focus, first responder and key windows (B-018, B-019)"
```

- [ ] **Step 6: The owner's trace run (the controller relays this; no code).** After this task the controller builds the test app and sends the owner these steps:
  1. Quit VizDAW Test.
  2. In Terminal: `open -n --env VIZDAW_TRACE_PLUGINS=1 "$HOME/Applications/VizDAW Test.app"`
  3. Open the song. In plug-in A, from its insert slot:
     - pick a preset in its preset window (double-click, then Return);
     - use its previous and next arrows;
     - close the window with its close button and reopen it from the slot.
  4. In plug-in B, use the arrows, then pick from the three-level list twice. In plug-in C, pick from its menu once.
  5. Note the clock time of each try, then quit VizDAW.
  6. Send `~/Library/Logs/VizDAW/plugin-trace.log`. It stays on the Mac until you send it, and it names the plug-ins installed there.

---

### Task 3: The host never writes stale values, and reports the plug-in's own changes

**Files:**
- Modify: `crates/core-host/src/host.rs`
  - `Want.automated`;
  - new fields on `Live`: `own_pending: bool` and `own_at: Option<Instant>`;
  - `note_own_values`, in `service_instance` and in `returned` before `refresh_values`;
  - `IdleReport.own_changes`; `OWN_CHANGE_QUIET`; `set_own_change_quiet`; `adopt_own_change`;
  - the keep and bookkeeping helpers extracted from `capture_kept`.
- Modify: `crates/core-host/src/lib.rs` (re-export `OWN_CHANGE_QUIET`, `OWN_CHANGE_LABEL`)
- Test: `crates/core-host/tests/host.rs` (the `Script` gains `own: AtomicBool` and `notice_on_write: AtomicBool`)

**Interfaces:**
- Consumes: `plugin_trace!` (Task 1).
- Produces:
  - `pub const OWN_CHANGE_QUIET: Duration = Duration::from_millis(500);`
  - `pub const OWN_CHANGE_LABEL: &str = "Change Plugin Settings";`
  - `IdleReport.own_changes: Vec<PluginInstanceId>`, doc: "Instances that changed their own values outside a gesture (a preset the plug-in loaded) and have been quiet for the quiet time: adopt them with `PluginHost::adopt_own_change`." `merge` extends it.
  - `PluginHost::set_own_change_quiet(&mut self, quiet: Duration)`, mirroring `set_gesture_timeout`.
  - `PluginHost::adopt_own_change(&mut self, history: &mut History, id: PluginInstanceId, riding: &BTreeSet<ParamId>, undo: bool) -> Result<bool, HostError>`. It returns `true` when the document changed.
    - With `undo`: `history.begin(OWN_CHANGE_LABEL)`, then `SetPluginState { slot: id, bytes }` from `save_state`, plus `SetPluginParams { slot: id, params: keep }` when `keep` is not empty, then `commit`.
    - Without `undo`: `capture_kept`, as a save does.
    - Both first run `note_own_values`, then leave `Live` as `capture_kept` does today: the new `applied_state` and `applied_bytes`, `base` re-read, `sent = keep`, `pending` cleared, and `want.state` and `want.params` updated. A later `sync` loads nothing and pushes nothing.
    - It returns `Err(HostError::StateRejected(_))`, with the transaction aborted, when the command is refused.
- Private: `fn note_own_values(id: PluginInstanceId, l: &mut Live, doc: &BTreeMap<ParamId, f64>, automated: &BTreeSet<ParamId>) -> bool`, true when it found a difference. It follows Ruling 4:
  - a differing overlay parameter becomes `sent[p] = held` and `pending[p] = Pending { value: held, doc: doc.get(&p) }`, and, while active, `push(l, p, held)`, so a stale value already queued is followed by the plug-in's own;
  - any other differing parameter becomes `base[p] = held`;
  - it writes one `host slot={s} own-change values=[p:old->new,…]` line.
- `service_instance`:
  - `ev.params_changed` sets `own_pending`;
  - while `l.open` is empty and `own_pending` is set, it clears the flag and runs `note_own_values`, which on a difference sets `own_at = Some(now)`;
  - once `own_at` is older than the quiet time and no gesture is open, it pushes `id` to `r.own_changes` and clears `own_at`;
  - this all runs **before** the restart handling in the same call.
- `returned` runs `note_own_values` before `refresh_values` and `activate`, with the same effect on `own_at`.
- `Want::of` takes the slot's automated set from one `automated_and(doc, &BTreeSet::new())` per `sync`, through `core_model::automation::slot_params`.

- [ ] **Step 1: Write the failing tests** in `core-host/tests/host.rs`, beside the scripted-plug-in tests.
- `FakeInstance::idle` returns `params_changed: script.own.swap(false, …)`.
- When `notice_on_write` is set, `set_params` and `load_state` also set `own`, as a plug-in would that posts notices for the host's writes.
- `with_fake` calls `h.set_own_change_quiet(Duration::from_millis(30))`.
- Define `fn own(s: &Script, p: ParamId, v: f64)`: it sets `held[p] = v` silently and sets `own`.

```rust
#[test]
fn a_preset_the_plugin_loads_itself_is_never_written_back_on_restart() {
    let (mut hist, song, id, mut host, script) = with_fake();
    let (mut engine, mut be) = engine(&host, 4096);
    run(&mut hist, MixerCmd::SetPluginParams { slot: id, params: vec![(GAIN, 0.5)] });
    host.sync(hist.doc());
    engine.load(hist.doc(), song).unwrap();
    for _ in 0..3 { tick(&mut host, &mut engine, &mut be, &hist, song); }
    assert_eq!(script.held(GAIN), 0.5);
    own(&script, GAIN, 0.8);
    script.received.lock().unwrap().clear();
    tick(&mut host, &mut engine, &mut be, &hist, song);
    script.restart.store(true, Ordering::Relaxed);
    for _ in 0..8 { tick(&mut host, &mut engine, &mut be, &hist, song); }
    assert!(!script.received.lock().unwrap().contains(&(GAIN, 0.5)), "stale value re-sent");
    assert_eq!(script.held(GAIN), 0.8);
}

#[test]
fn a_restart_before_the_notice_still_ends_at_the_plugins_value() {
    // A latency restart in one tick, the plug-in's own change and notice in the next:
    // the stale 0.5 may be queued, but the plug-in's 0.8 follows it.
    // Setup as above; set `restart`, tick once, then own(GAIN, 0.8), then tick 8 times.
    // assert_eq!(script.held(GAIN), 0.8);
}

#[test]
fn an_own_change_is_reported_once_after_the_quiet_and_adopted_as_one_undo_step() {
    // Overlay GAIN = 0.5; own(GAIN, 0.8); tick until a report's own_changes == vec![id]
    // (60 ms of real time at most).
    // adopt_own_change(&mut hist, id, &BTreeSet::new(), true) == Ok(true);
    // hist.undo_label() == Some(core_host::OWN_CHANGE_LABEL);
    // gain_params(&hist, id) is empty;
    // the slot's state blob text contains "0=0.8";
    // host.sync, then 3 ticks: script.held(GAIN) == 0.8 and no set_params call carried GAIN.
}

#[test]
fn undo_brings_the_old_values_back_and_makes_no_new_step() {
    // After the adoption above, set notice_on_write.
    // hist.undo(); sync; tick past the quiet time:
    //   script.held(GAIN) == 0.5, and no report has own_changes.
    // hist.redo(); sync; ticks: script.held(GAIN) == 0.8, and own_changes stays empty.
}

#[test]
fn a_spurious_notice_reports_nothing() {
    // `own` set with nothing changed; tick past the quiet time: own_changes empty,
    // undo_depth unchanged.
}

#[test]
fn a_burst_of_own_changes_is_one_report_after_the_quiet() {
    // own(GAIN, 0.1 * k) on each of 10 ticks 10 ms apart, then ticks past the quiet time:
    // exactly one own_changes == vec![id] over the whole run.
}

#[test]
fn an_automated_parameter_is_never_the_plugins_own_change() {
    // with_fake_automated(&[GAIN]); script.held[GAIN] changed silently, as automation
    // playback does, then `own` set and ticks past the quiet time: own_changes is empty.
    // own(OTHER, 7.0) then ticks: own_changes == vec![id].
}

#[test]
fn a_notice_during_an_open_gesture_waits_for_its_end() {
    // script.ui gets [Begin(GAIN), Value(GAIN, 0.3)]; own(OTHER, 4.0); ticks past the quiet
    // time: no own_changes.
    // script.ui gets [End(GAIN)]; ticks: the gesture is reported as before, then
    // own_changes == vec![id], once.
}

#[test]
fn a_quantised_value_is_not_an_own_change() {
    // fake_info with OTHER `stepped: true`. SetPluginParams OTHER = 2.3; sync.
    // script.held[OTHER] = 2.0 as the plug-in rounds it; `own` set; ticks: own_changes empty.
}

#[test]
fn a_refused_state_makes_no_step_and_changes_nothing() {
    // save_state answering empty bytes (a Script switch `empty_state`): adopt_own_change
    // returns Err(StateRejected(_)); undo_depth unchanged; not in a transaction.
}
```
Write the commented bodies as real code in the shape of the first test.

- [ ] **Step 2: Run the tests and see them fail.** Under the alarm: `cargo test -p core-host --test host`.
  - Expected: compile errors for `own_changes`, `set_own_change_quiet` and `adopt_own_change`.
  - After stubbing the signatures, `a_preset_the_plugin_loads_itself_is_never_written_back_on_restart` fails on "stale value re-sent". That is today's defect.

- [ ] **Step 3: Implement** the interfaces above in `host.rs`.
  - Extract from `capture_kept`:
    - `fn keep_for(live: &mut Live, overlay: Option<&BTreeMap<ParamId, f64>>, automated: &BTreeSet<ParamId>) -> BTreeMap<ParamId, f64>`, the `unsaved` and `keep` computation;
    - `fn adopt_blob(live: &mut Live, want: &mut Want, history: &History, blob: StateBlobId, keep: BTreeMap<ParamId, f64>)`, the bookkeeping after the blob.
  - `capture_kept` and `adopt_own_change` both use them.

- [ ] **Step 4: Run the tests and see them pass.** Under the alarm: `cargo test -p core-host` (3000 s). Expected: all pass, the existing capture, Multi-Q refresh and undo tests included.

- [ ] **Step 5: fmt, clippy, Linux, commit**
- The controller runs `cargo test -p core-host` on the Linux box under Xvfb.
- Commit:
```bash
git add crates/core-host
git commit -m "fix(host): a plug-in's own value changes are never written back, and are reported for one undo step (B-018)"
```

---

### Task 4: AU notices, the session's undo step, and VizDAW's own preset loads

**Files:**
- Modify: `crates/platform-macos/src/au/ffi.rs`
  - `Notices.state: AtomicBool`;
  - PresentPreset, CurrentPreset, ClassInfo and ParameterList registered always;
  - the listener sets `state` for those four.
- Modify: `crates/platform-macos/src/au/mod.rs`
  - `idle` reports `params_changed: notices.state.swap(false, AcqRel)`;
  - `load_state` and `load_preset` clear `state` after their call (Ruling 7);
  - `pub fn simulate_own_preset(&self, index: usize)`, which sets the factory preset through `set_present_preset` without clearing, as the plug-in's own view does.
- Modify: `crates/core-ffi/src/session.rs`
  - `pump` adopts `r.own_changes`, or holds them while an edit is open (`Inner.held_own: BTreeSet<PluginInstanceId>`), and `commit_held` adopts those;
  - `surface_preset` folds the state after a load.
- Modify: `crates/test-plugins/src/lib.rs` and `plugin.rs` (an unlisted switch, `PARAM_SELF_PRESET`)
- Test: `crates/platform-macos/tests/au.rs`; `crates/core-ffi/tests/plugins.rs`; `crates/core-ffi/tests/surfaces.rs` (Ruling 6)

**Interfaces:**
- Consumes:
  - `IdleReport.own_changes`, `PluginHost::adopt_own_change` and `OWN_CHANGE_LABEL` (Task 3);
  - `Inner::riding_params()`, filtered to the slot, as `capture_all` does.
- Produces:
  - `pub const PARAM_SELF_PRESET: u32 = 5;` in `test-plugins`. It is the gain kind's unlisted switch.
    - A write of value v makes the plug-in set its own Gain to v, outside any gesture, on its main thread, through `request_callback` when the write arrives on the audio thread.
    - It then calls the host's `params.rescan(VALUES)`.
    - Its `param_value` answers the last v written.
- Session behaviour, per own change:
  - one `adopt_own_change(…, undo: true)`, then `inner.version += 1`, `inner.reload_host(self.id)`, `news.doc_changed = true`, `news.params_changed.insert(slot)` and `autosave_soon = true`;
  - on `Err`, `plugin_dirty = true` and a problem line `"{slot name}: plug-in settings not recorded ({e})"`.
- `surface_preset`, after `plugins::load_preset` succeeds, calls `adopt_own_change(…, undo: false)` and keeps today's `plugin_dirty`, `doc_changed` and `params_changed` lines.

- [ ] **Step 1: Write the failing tests**

`platform-macos/tests/au.rs`:
```rust
/// B-018: a preset the unit loads itself (as its own view does) is reported, so the
/// host can read its values; probe (1) showed no parameter notice for it.
#[test]
fn a_preset_the_unit_loads_itself_is_reported() {
    let mut inst = load(DISTORTION);
    let _ = inst.idle();
    inst.simulate_own_preset(1);
    let until = Instant::now() + Duration::from_millis(300);
    let mut seen = false;
    while Instant::now() < until && !seen {
        seen = inst.idle().params_changed;
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(seen, "no state notice from the unit");
}

/// Ruling 7: the host's own preset load and state restore are not the unit's own change.
#[test]
fn a_preset_the_host_loads_is_not_the_units_own() {
    let mut inst = load(DISTORTION);
    let bytes = inst.save_state().unwrap();
    let _ = inst.idle();
    inst.load_preset(1).unwrap();
    inst.load_state(&bytes).unwrap();
    let until = Instant::now() + Duration::from_millis(300);
    while Instant::now() < until {
        assert!(!inst.idle().params_changed);
        std::thread::sleep(Duration::from_millis(5));
    }
}
```
**Stop condition:** if `a_preset_the_unit_loads_itself_is_reported` still fails once implemented, for DISTORTION, `REVERB` and `DYNAMICS` alike, then the system's units post no property notice for an outside PresentPreset set. Stop and report to the controller with the trace lines. Don't add polling. The controller decides with the owner's trace.

`core-ffi/tests/plugins.rs`:
```rust
/// B-018: a preset the plug-in loads itself is one undo step, marks the song edited,
/// survives a restart, and its undo brings the old value back.
#[test]
fn a_preset_the_plugin_loads_itself_is_one_undo_step_and_never_written_back() {
    let _g = serial();
    let (_dir, path, _song, slot_id) = project("vizdaw.test.gain");
    let s = open(&path);
    idle_until(&s, |s| slot(s, slot_id).status == SlotStatus::Live);
    // An earlier overlay value the plug-in's preset will replace.
    s.commit_params(slot_id, vec![ParamValue { id: 0, value: 0.5 }]).unwrap();
    s.save().unwrap();
    assert!(!s.has_unsaved_changes().unwrap());
    // No undo step and no document change: what the plug-in's own preset does.
    s.set_param(slot_id, u64::from(PARAM_SELF_PRESET), 1.5).unwrap();
    idle_until(&s, |s| s.snapshot().unwrap().undo_label.as_deref() == Some(OWN_CHANGE_LABEL));
    assert!(s.has_unsaved_changes().unwrap(), "Close must ask");
    let gain = |s: &Session| s.params(slot_id).unwrap().iter().find(|p| p.id == 0).unwrap().value;
    assert!((gain(&s) - 1.5).abs() < 1e-6);
    // A restart (latency) never sends 0.5 back.
    s.set_param(slot_id, 1, 64.0).unwrap();
    for _ in 0..50 { s.idle().unwrap(); std::thread::sleep(Duration::from_millis(2)); }
    assert!((gain(&s) - 1.5).abs() < 1e-6);
    s.undo().unwrap(); // the latency write was not a step: this undoes the preset
    idle_until(&s, |s| (gain(s) - 0.5).abs() < 1e-6);
    s.redo().unwrap();
    idle_until(&s, |s| (gain(s) - 1.5).abs() < 1e-6);
}
```
- Adapt the helper names to the file: `save`, `snapshot`, `ParamValue` and `SlotStatus` are the existing core-ffi types.
- If the session's `undo` refuses because the latency write left a pending value, commit the latency write with `commit_params` before the restart, and undo twice.

`core-ffi/tests/surfaces.rs`: next to the existing `Preset(dir)` tests, add `a_surface_preset_load_is_no_undo_step_and_keeps_the_new_values`, using the existing keyboard fixture and an AU with factory presets, as the Ruling 7 tests do:
- after the keyboard's Next, `undo_label` is unchanged and the song is edited;
- the slot's overlay is empty except automated parameters;
- after a forced restart, the plug-in's values are the preset's.

If the existing Ruling 7 tests run only on macOS, so does this one.

- [ ] **Step 2: Run the tests and see them fail.** Under the alarm:
  - `cargo test -p platform-macos --test au a_preset_`. Expected: `a_preset_the_unit_loads_itself_is_reported` fails with "no state notice from the unit".
  - `cargo test -p core-ffi --test plugins a_preset_the_plugin`. Expected: it times out waiting for `OWN_CHANGE_LABEL`, or fails to compile on `PARAM_SELF_PRESET`.

- [ ] **Step 3: Implement the AU side** in `ffi.rs` and `mod.rs`, as in Interfaces.

- [ ] **Step 4: Implement the test plug-in switch** in `test-plugins`. Document it in the crate's table row for `vizdaw.test.gain`.

- [ ] **Step 5: Implement the session side** in `session.rs`, as in Interfaces.

- [ ] **Step 6: Run the tests and see them pass.** Under the alarm:
  - the Step 2 commands, and `cargo test -p core-ffi --test surfaces`;
  - then `cargo test -p platform-macos`, `cargo test -p core-ffi` (3000 s) and `cargo test -p test-plugins`.
  - Expected: all pass.

- [ ] **Step 7: fmt, clippy, Linux, commit**
- The controller runs `cargo test -p core-host -p core-ffi -p test-plugins` on the Linux box under Xvfb. The CLAP test covers Linux.
- Commit:
```bash
git add crates/platform-macos crates/core-ffi crates/test-plugins
git commit -m "fix(au,session): a plug-in's own preset is noticed, becomes one undo step and marks the song edited (B-018)"
```

- [ ] **Step 8 (only if the owner's trace shows plug-in A posts none of PresentPreset, CurrentPreset, ClassInfo or ParameterList when its preset loads):** check when the plug-in window loses key status, and when it closes.
  - `DocSession` gains `fn check_plugin_values(&self, slot: u64) -> Result<(), VizError>`. In core-ffi it is `Session::check_plugin_values`: it sets the slot's `own_pending` through `PluginHost::check_own_values(id)`, and the next pump does the rest.
  - `FakeSession` records the calls.
  - The plug-in window calls it from the tick when the trace's `key` fact goes from yes to no. Read `isKeyWindow` there through `EditorHost::is_key(&self, window) -> Option<bool>`, which is not trace-only. It also calls it in `close` before the editor closes.
  - Test in `vizdaw-gpui/tests/plugin_windows.rs`: `closing_the_window_checks_the_plugins_values`, with `FakeSession` showing one call for slot 10.
  - Run it under `cargo test -p vizdaw-app --features test-support` and `-p vizdaw-gpui`.
  - Commit: `fix(window): check a plug-in's values when its window loses the keyboard or closes (B-018)`.
  - If the trace shows the notices arrive, skip this step and note "not needed (trace)" in the task report.

---

### Task 5: The plug-in's editor keeps the keyboard

**Files:**
- Modify: `crates/vizdaw-gpui/Cargo.toml`:
  - feature `test-support = []`;
  - dev-dependency `vizdaw-gpui = { path = ".", features = ["test-support"] }`, as `core-ffi` does for `test-hooks`.
- Modify: `crates/vizdaw-gpui/src/plugin_windows/macos.rs`:
  - `container: Option<Retained<NSView>>`;
  - the `test-support` stand-in;
  - `reserve_action::<CloseWindow>()` at create;
  - `give_keyboard`;
  - update the module doc's "No action is reserved" paragraph.
- Modify: `crates/vizdaw-gpui/src/plugin_windows/mod.rs` (`focus_editor` after each successful open; the root focused again when the editor area goes; `PluginWindows::editor_focused`)
- Modify: `crates/vizdaw-gpui/src/plugin_windows/linux.rs` and `other.rs` (`give_keyboard` does nothing)
- Test: `crates/vizdaw-gpui/tests/plugin_windows.rs` (the new tests are `#[cfg(target_os = "macos")]`)
- Conditional (Step 7): `vendor/gpui_macos/`, root `Cargo.toml`, `Cargo.lock`

**Interfaces:**
- Consumes: the trace's `gpui-focus` and `focus` lines (Task 2). They confirm the fix by hand in M58.
- Produces:
  - `EditorHost::create`, built with `feature = "test-support"`, returns a stand-in when GPUI's window has no AppKit handle: `container: None`, and a `NativeView` made from `NonNull::dangling()`. The test platform never reads the pointer, and says so in a SAFETY comment. `parent()` returns 0, so the scripted session takes the open as today.
  - `EditorHost::give_keyboard(&self, window: &Window)`: on macOS, `[nswindow makeFirstResponder: container.subviews.firstObject]` when there is one. A view that refuses first responder changes nothing.
  - `fn focus_editor(token: WindowToken, window: &mut Window, cx: &mut App)` in `mod.rs`:
    - it focuses `host.native_view().focus_handle(cx)`;
    - then, on the next turn (`later`), it calls `give_keyboard` with the window's handle.
  - `open_now` calls it when `open_editor` returned true. `apply_size`, when the editor area goes from `Some` to `None`, focuses the view's root handle (`PluginWindowView::root_focus`).
  - `pub fn editor_focused(&self, doc: DocId, slot: u64, window: &Window, cx: &App) -> Option<bool>` on `PluginWindows`: `None` without a host.

- [ ] **Step 1: Write the failing tests** in `vizdaw-gpui/tests/plugin_windows.rs`:
```rust
#[cfg(target_os = "macos")]
#[gpui::test]
fn the_editor_has_the_keyboard_once_it_opens(cx: &mut TestAppContext) {
    let mut s = setup(cx, fake());
    // An open that meets Busy gives the keyboard when the retry opens it.
    s.fake.fail_next("open_editor", busy());
    let h = show(&mut s, 10).unwrap();
    assert_eq!(editor_focused(&mut s, h, 10), Some(false));
    tick(&mut s);
    assert_eq!(editor_focused(&mut s, h, 10), Some(true));
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn secondary_w_closes_the_window_while_the_editor_has_the_keyboard(cx: &mut TestAppContext) {
    let mut s = setup(cx, fake());
    let h = show(&mut s, 10).unwrap();
    tick(&mut s);
    assert_eq!(editor_focused(&mut s, h, 10), Some(true));
    let mut pcx = VisualTestContext::from_window(h, &s.cx.cx);
    pcx.simulate_keystrokes("secondary-w");
    pcx.run_until_parked();
    assert_eq!(s.fake.closed_editors(), vec![10]);
    assert_eq!(kinds(&mut s, WindowKind::Plugin), 0);
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn the_keyboard_goes_back_to_the_window_when_the_editor_closes(cx: &mut TestAppContext) {
    // As `the_container_shows_only_while_an_editor_is_open`:
    // - placeholder → editor_focused == Some(false), and the root is focused;
    // - live again → Some(true).
}
```
`editor_focused(s, h, slot)` reads `PluginWindows::editor_focused` inside `h.update`.

- [ ] **Step 2: Run the tests and see them fail.** Under the alarm: `cargo test -p vizdaw-gpui --test plugin_windows keyboard`. Expected: compile errors for `editor_focused`. Once the stand-in exists, the asserts fail with `Some(false)` where `Some(true)` is expected.

- [ ] **Step 3: Implement the stand-in, `focus_editor`, `give_keyboard`, the root focus on close and the reserved `CloseWindow`.**

- [ ] **Step 4: Run the tests and see them pass.** Under the alarm: `cargo test -p vizdaw-gpui --test plugin_windows --test plugin_window_view --test plugin_window_trace`. Expected: all pass, including the existing `secondary-w` test with the root focused.

- [ ] **Step 5: fmt, clippy, commit**
```bash
git add crates/vizdaw-gpui
git commit -m "fix(window): a plug-in's editor gets the keyboard when it opens, and keeps it; Command-W stays the window's (B-018)"
```

- [ ] **Step 6: Note the manual part** for Task 6's M58. Real AppKit first responder, the plug-in's own `makeFirstResponder:` calls and its menus can't run in tests.

- [ ] **Step 7 (only if the owner's trace shows it):** patch GPUI. Do it only if the trace shows `fr=` leaving `editor:` while `gpui=editor`, with no `gpui-focus out=editor` line and no VizDAW focus change before it, or a plug-in's child window (`children=` dropping to 0) closing right after such a move.
  - Copy `~/.cargo/git/checkouts/zed-a70e2ad075855582/f4fe0be/crates/gpui_macos` to `vendor/gpui_macos`, with its licence file.
  - In its `Cargo.toml`, replace each `workspace = true`:
    - with the version or git source from that checkout's root `Cargo.toml` `[workspace.dependencies]`;
    - with `{ git = "https://github.com/zed-industries/zed", rev = "f4fe0be1f8c7974db07e01c5cd05bee0cf4eb8d9" }` for zed's own crates.
  - Add `[patch."https://github.com/zed-industries/zed"] gpui_macos = { path = "vendor/gpui_macos" }` to the root `Cargo.toml`, beside the rustysynth patch, with a comment naming this slice.
  - `Cargo.lock` must change only in `gpui_macos`'s source line. Check with `git diff Cargo.lock`.
  - In `native_views.rs`, mark each hunk `// VizDAW patch (B-018):`. The patch:
    1. Keeps `last_clicked: Option<NativeViewId>` beside `clicked`, set on each mouse-down delivered to a native view and cleared on one delivered to GPUI. `may_take_input` also accepts `InputHolder::NativeView(r)` when `last_clicked == Some(r)`. This covers late requests from mouseUp or deferred calls.
    2. Makes `reconcile_first_responder` leave first responder inside a shown native view while that native view's window has a child window. That is the plug-in's pop-up.
    3. Adds a unit test case to `views_take_keyboard_input_only_when_gpui_focus_a_click_or_voice_over_allows` for (1).
  - Run `cargo test -p gpui_macos`. If cargo refuses because it isn't a workspace member, record that; M58 and a new trace are the check.
  - Add a row to the backlog's H5-style vendored-crate notes: the patch exists, and offering it upstream is the owner's call.
  - Commit: `fix(gpui): keep a plug-in's view first responder for its late requests and open pop-ups (vendored gpui_macos, B-018)`.
  - If the trace doesn't call for it, skip this step, and Task 6 writes its backlog row.

---

### Task 6: B-019, the editor that reopens black; and the slice's docs

**Files:**
- Test: `crates/vizdaw-gpui/tests/plugin_windows.rs`; `crates/platform-macos/tests/au_editor.rs` (its `main`)
- Modify, as Step 4's decision table says: `crates/vizdaw-gpui/src/plugin_windows/mod.rs` and `macos.rs`, or `crates/platform-macos/src/au/ffi.rs`
- Modify: `docs/testing/manual-checks.md` (M58); `docs/feature-backlog.md` (the rows below)

**Interfaces:**
- Consumes: `EditorHost::describe_view` and the `view at-open` / `view at-1s` lines (Task 2); `editor_focused` and the stand-in (Task 5).
- Produces: nothing new unless Step 4 picks a row with a fix.

- [ ] **Step 1: Write the regression tests.** They pin what VizDAW does on reopen.

`vizdaw-gpui/tests/plugin_windows.rs`:
```rust
#[cfg(target_os = "macos")]
#[gpui::test]
fn a_reopened_window_opens_a_new_editor_with_the_keyboard(cx: &mut TestAppContext) {
    let mut s = setup(cx, fake());
    let doc = s.doc();
    let h1 = show(&mut s, 10).unwrap();
    tick(&mut s);
    let mut pcx = VisualTestContext::from_window(h1, &s.cx.cx);
    assert!(!pcx.simulate_close());
    pcx.run_until_parked();
    let h2 = show(&mut s, 10).unwrap();
    tick(&mut s);
    assert_ne!(h1.window_id(), h2.window_id());
    assert_eq!(s.fake.closed_editors(), vec![10]);
    assert_eq!(opened_slots(&s.fake).len(), 2);
    assert_eq!(s.app.read_with(&s.cx, |a, _| a.plugin_windows().container_shown(doc, 10)),
        Some((300.0, 200.0)));
    assert_eq!(editor_focused(&mut s, h2, 10), Some(true));
}
```

`platform-macos/tests/au_editor.rs` `main`, after the system delay unit's block. It works on a second bare `NSView` parent B, the same way:
- open the system delay unit's editor in the first parent, close it, then open it in parent B;
- assert:
  - `subviews(&parent) == 0` and `subviews(&parent_b) == 1`;
  - the view's `superview` is parent B (`msg_send![view, superview]` compared by pointer, reading the view as `parent_b.subviews[0]`);
  - `isHidden` is NO;
  - the size equals the first open's;
- `open` again without a close: still one subview in B;
- print `au_editor: reopen ok`.

- [ ] **Step 2: Run the tests.** Under the alarm: `cargo test -p vizdaw-gpui --test plugin_windows reopened` and `cargo test -p platform-macos --test au_editor`.
  - Expected: both pass today. They pin the reopen path; they don't reproduce B-019.
  - If either fails, that failure is B-019's cause on VizDAW's side. Fix it under row B or C below, test first.

- [ ] **Step 3: Commit the tests**
```bash
git add crates/vizdaw-gpui/tests/plugin_windows.rs crates/platform-macos/tests/au_editor.rs
git commit -m "test(window): a reopened plug-in window opens a new editor view in the new container (B-019)"
```

- [ ] **Step 4: Pick the fix from the owner's trace** (the `view at-open` and `view at-1s` lines of the reopen, and the `au … editor open` line).

| Row | The trace shows, at 1 s after the reopen | Fix | Test (write it first) |
|---|---|---|---|
| A | `container-hidden=yes` or `hidden-ancestor=yes` | The window didn't paint the `NativeView`. Make the tick's `step.resize` also true when `editor_area()` is `Some` and the last frame didn't paint the native view: `apply_size` refreshes the window. | GPUI: `a_reopened_editor_is_painted_in_the_first_frames`: after reopen and one `run_until_parked`, `container_shown == Some((300.0, 200.0))`. |
| B | `in-window=no`, `frame=0x0`, or an origin that puts the view outside the container | Our attach misplaced it. In `View::attach`, also call `setFrameSize:` to the view's own size when its frame is empty, and `setHidden:NO`. When the tick's `describe_view` differs from the open size, open again once. | `au_editor` main: a view whose frame is set to 0×0 before attach is shown at its size. |
| C | All healthy (`in-window=yes`, not hidden, right frame), `same-view-as-last=yes`, and the owner saw black | The plug-in hands back its cached view, and it doesn't restart drawing after it moved while hidden. Attach the view only after the container is shown: `open_now` waits for the frame after `attach` (`window.on_next_frame`), with the container painted at the window's area until the editor's size is known. | GPUI: `the_editor_opens_after_the_container_is_shown`, with the fake recording the open after a frame that painted the native view. |
| D | No trace yet, the owner couldn't reproduce it, or nothing above fits | No code change. B-019 stays open as "investigating". | — |

Do the row's fix with its test (fail, pass), then run `cargo test -p vizdaw-gpui` and `cargo test -p platform-macos`. Commit `fix(window): <row's fix> (B-019)`.

- [ ] **Step 5: The manual check, M58.** Add one row after M56 in the macOS table of `docs/testing/manual-checks.md`. Leave M57 to the icons slice. Use this text:

`| M58 | Plug-in presets and the editor's keyboard (B-018, B-019), in ~/Applications/VizDAW Test.app started with the trace: quit VizDAW Test, then in Terminal run open -n --env VIZDAW_TRACE_PLUGINS=1 "$HOME/Applications/VizDAW Test.app". On an audio track with plug-ins A, B and C (the ones in B-018) in insert slots, open each editor from its slot. In plug-in A, pick a preset in its preset window (double-click, then Return) and with its arrows; in plug-in B, with its arrows and twice from its three-level list; in plug-in C, from its menu. After each pick, play a few bars, then ⌘Z and ⇧⌘Z. Type in a text field of each plug-in, then press ⌘W. Close plug-in A's window with its close button and reopen it from its slot, three times. Close the song. Send ~/Library/Logs/VizDAW/plugin-trace.log | Every pick loads the preset and its name shows as loaded, not modified; playing and a restart keep it; ⌘Z brings the old preset's sound and controls back and ⇧⌘Z the new one, each one step named "Change Plugin Settings"; the title shows Edited after a pick, and Close asks to save; keys reach the plug-in and ⌘W closes its window; every reopen draws the plug-in, never a black area | open |`

- [ ] **Step 6: The backlog rows,** at the end of `docs/feature-backlog.md`'s table, one row each, with "Slice b018 (B-018)" or "(B-019)" in the notes:
  1. **A preset that posts a value notice per parameter makes one undo step per parameter.** Such a plug-in's values arrive as one-value gestures, each a "Change Plugin Parameter" step. Merge value-only notices that arrive with a state notice into the "Change Plugin Settings" step.
  2. **Echo traps for v2 Audio Units.** `HostWrites` remembers every host write, and `load_preset` notes the values it changed. v2 `AudioUnitSetParameter` never echoes (probe 3), so a later notice of the same value from the plug-in is dropped. Write with `AUParameterSet(listener, …)`, or skip the ring for v2 units.
  3. **A preset change that changes no parameter value** (only the name, or state that isn't a parameter) is not adopted until the next save. `plugin_dirty` isn't set either.
  4. **Automation values the engine sends are not in the trace** (Ruling 3).
  5. **GPUI's hit test answers "GPUI" while the app is borrowed** (`native_views.rs` `hit_test_native_view`), so a press over the editor in that instant goes to the window. Fall back to the last answer.
  6. **The diagnosis's other leads, untested:** AU v2 instances created on the loader thread (`au/mod.rs`, Plan Ruling 2); main-thread reads (60 Hz parameter reads, autosave `ClassInfo` reads, the keyboard's preset reads) while a plug-in's menu is open. The owner's trace shows the reads (`au … reads`).
  7. **Each "Change Plugin Settings" step keeps a full state blob in the undo history.** A plug-in that changes its own state often grows it.
  8. If Task 5 Step 7 was skipped: **the GPUI first-responder patch**, with the trace evidence that would call for it.
  9. If Task 6 Step 4 took row D: **B-019, the black reopen, not reproduced.** Rows A–C of this plan's Task 6 are the fixes ready for the trace.
  10. If Task 4 Step 8 was skipped: **checking a plug-in's values on key loss or close,** for a plug-in that posts no state notice.

- [ ] **Step 7: Leave `docs/testing/bugs.md` alone.** The controller writes the B-018 and B-019 status lines after the merge.

- [ ] **Step 8: fmt, clippy, the slice's full tests, commit.**
- Under the alarm: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test -p core-host -p platform-macos -p core-ffi -p test-plugins` (3000 s), `cargo test -p vizdaw-app --features test-support` and `cargo test -p vizdaw-gpui`.
- Commit:
```bash
git add docs/testing/manual-checks.md docs/feature-backlog.md
git commit -m "docs: M58 for plug-in presets, the editor's keyboard and reopen; slice b018 backlog rows"
```
