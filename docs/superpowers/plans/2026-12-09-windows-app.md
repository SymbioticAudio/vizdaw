# Windows step 2: the app on Windows, with live audio and MIDI — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `vizdaw-gpui` builds, passes clippy and its tests on `windows-latest`, opens and plays on Windows with live audio (WASAPI shared mode), live MIDI (WinMM) and plug-in editors, and CI keeps the built program as a download for the lab PC.

**Architecture:**
- `platform-windows` gains `clock`, `hal`, `midi`, `permission`, `rt` and `sinks` with the names and functions `platform-linux` has, so `core-ffi/src/platform.rs` and `vizdaw-play/src/platform.rs` alias it the same way, and core-ffi's `cfg(any(macos, linux))` arms widen to Windows.
- Each OS-facing module is split in two: a **model** in plain Rust that builds and is tested on every system (device lists, stream plan, the period render, WinMM names, the MIDI out lanes, the microphone rule), and a thin `#[cfg(windows)]` **wiring** file that calls COM or WinMM. The Mac runs the model tests; CI's Windows job runs everything.
- The renderer seam (`Render`) moves from `platform-linux` to `core-engine`, so the WASAPI loop renders through the same trait. The WASAPI render thread is ours, so it owns the renderer and hands it back on stop (no lock-free slot is needed, unlike PipeWire's).
- Plug-in editors embed in a Win32 child window (`HWND` for VST3, `win32` for CLAP); the existing timer run loop (`run_loop_pump`, already driven by the app) serves Windows.

**Tech Stack:** Rust 2024 (MSRV 1.86), `windows` 0.62 (COM, WASAPI, WinMM, MMCSS, registry, windowing), `windows-sys` 0.61 (already in `platform-windows`), `rtrb`, GPUI at `f4fe0be1`, `x86_64-pc-windows-msvc`, GitHub Actions `windows-latest`.

**Spec:** `docs/superpowers/specs/2026-12-09-windows-app-design.md` (approved 2026-12-09, approach B). Also read `docs/windows-gaps.md` (every row named below) and the step 1 plan `docs/superpowers/plans/2026-12-07-windows-shared-code.md` for the conventions this plan keeps.

**Branch:** `win-step2`, from `next-27.2`. The slice PR targets `next-27.2`, never `main`. Pushing `win-step2` for PR CI is part of the approved slice (never force-push); a draft PR into `next-27.2` keeps CI running on every push. Merging it needs the owner's OK.

## Global Constraints

- **Names:** no vendor, DAW or brand names in repo or UI text (licence notices exempt). Devices and plug-ins in tests and docs are "a USB MIDI keyboard", "plug-in A", "the controller keyboard's DAW port". Device names that Windows reports at run time are not repo text.
- **Crates:** `windows` 0.62 (already in `Cargo.lock` through GPUI) for WASAPI and WinMM; no new audio or MIDI crate family. `windows-implement` 0.60 and `embed-resource` 3.0.12 are already in the lock and may be used. No other new crate.
- **Real time:** no allocation, locking or system call that can block on the render thread, except the WASAPI buffer calls and the one wait per period. Every `// RT` function keeps that. The `rt-check` tests run on Windows (core-engine's already do; this plan adds `platform-windows/tests/period_rt.rs` and `midi_send_rt.rs`).
- **Mac and Linux behaviour is unchanged.** Their CI jobs stay green with unchanged steps. A Windows change in a shared file is a new `cfg(windows)` arm, or a shared function whose non-Windows path is byte-for-byte today's. No existing Mac or Linux test's assertions change; a test may only have its `cfg` widened to include Windows.
- **No silent stubs** (as step 1): a Windows path works and is tested, or answers `"<what> is not available on Windows yet"`, with a row in `docs/windows-gaps.md`.
- **Skipping tests:** `#[cfg_attr(windows, ignore = "<reason>")]`, never a whole-file gate, except files that test only a Unix facility (step 1 rule). A test that needs real audio or MIDI hardware is ignored on Windows with the reason `"needs <device>; the lab PC runs it with --ignored"` and is listed in the runbook.
- **Windows-only tests** are `#[cfg(windows)]` and run in CI's `windows` job (and by hand on the lab PC). Hosted CI has no sound card and no MIDI port: those tests must pass both with no device and with one.
- **Audio:** WASAPI **shared mode only**, event-driven, 32-bit float stereo out. A stream opened at a rate other than the device's asks Windows to convert (`AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY`); VizDAW never changes the device's rate, and the song keeps its own. No ASIO, no exclusive mode.
- **MIDI:** WinMM. Virtual ports ("VizDAW Out") and live MIDI 2.0 answer `"virtual MIDI ports are not available on Windows yet"` / are absent, as on step 1. WinMM names are at most 31 UTF-16 units, and a second identical device is listed as `"2- <name>"`.
- **Built-in Synth:** `core-synth` with `FluidR3_GM.sf2`, found through `VIZDAW_SOUNDFONT`, then (Windows) `<folder of the exe>\sounds\FluidR3_GM.sf2`. The CI download carries it there with its licence notice in `licences\`.
- **Reserved names** (`CON`, `PRN`, `AUX`, `NUL`, `COM0`–`COM9`, `LPT0`–`LPT9`, the superscript-digit forms, `CONIN$`, `CONOUT$`; trailing dots and spaces) are mapped on Windows only, in the shared file-name cleaners.
- **Lab PC:** never change its audio or MIDI settings (devices, defaults, rates, drivers, privacy switches); never make it a CI runner. `docs/testing/windows-lab-pc.md` has no IP address and no user name.
- **Unsafe:** only in `platform-windows`, `core-host`'s editor files and `test-plugins`, one `// SAFETY:` comment per block. `platform-windows` keeps `#![deny(missing_docs)]` and denies `unwrap_used`, `expect_used`, `indexing_slicing`, `panic` outside tests, as `platform-linux` does.
- **Compiling Windows code before CI.** The Mac has the `x86_64-pc-windows-msvc` standard library installed (checked 2026-12-09: `rustup target list --installed`) and no `cargo-xwin`.
  - Every touched crate except `vizdaw-gpui` is checked on the Mac before each push: `cargo clippy --target x86_64-pc-windows-msvc --all-targets -p <crate> -- -D warnings`. `platform-windows` was checked this way on 2026-12-09.
  - If a crate's build script needs the MSVC tools (a C compiler or `rc.exe`), that crate's Windows check is CI's. Today that means `vizdaw-gpui`, whose GPUI dependency compiles a Windows resource.
  - For `vizdaw-gpui`, **CI is the Windows compiler**: gather the Windows-only edits of a task into one push and read the `windows` job's log. Don't push to probe single lines.
- **Formatting and lints:** `cargo fmt --check` before every commit. `cargo clippy --all-targets -p <touched crates> -- -D warnings` on the Mac for the host OS. Windows correctness is what the `windows-latest` job proves.
- **Gaps doc:** each task updates the `docs/windows-gaps.md` rows it names. Every row tagged *Approach B*, *Audio/MIDI* or *Editors* ends **Done** (with its test) or moved to a named later step with a reason. The *Installer* and *Tests (with approach B)* rows are out of scope unless a task touches the same test.
- **Repo rules:** no `git stash`. Commits end with the session's `Co-Authored-By` and `Claude-Session` lines. Before Mac builds, run `df -h ~`; clear `target/debug` between slices.

## Review Focus

1. **The default output changes while playing.** For example, headphones go into the onboard jack and Windows makes them the default.
   - A song following the default keeps playing on the new device after the host reopens it.
   - The device it left is reported once, and the renderer comes back intact.
   - Tests: Task 5, `a_default_change_while_following_reopens_once`; runbook check W1.
2. **A song at 44.1 kHz on a 48 kHz device** (or the reverse).
   - It plays at the right pitch and speed, with the stream at the song's rate and Windows converting.
   - The device's rate is never changed.
   - Tests: Task 5, `conversion_when_the_rates_differ` and `the_stream_flags_ask_windows_to_convert`; runbook check W3.
3. **A MIDI device unplugged mid-use.**
   - While playing to it: sends are dropped, the out lane keeps draining, and nothing waits.
   - While recording from it: its key is kept if it comes back, under its name or under a `"2- "` name.
   - Tests: Task 8, `a_destination_that_fails_drops_and_the_lane_moves_on` and `a_returning_source_keeps_its_key`; runbook check W6.
4. **Microphone access turned off for desktop apps.** Record refuses with the message saying where to turn it on, and never records silence as if it worked.
   - Tests: Task 6, `any_deny_is_denied`; Task 10, `a_refused_microphone_is_why_record_refuses` running on Windows.
5. **Names at WinMM's limit.** A device name cut at 31 UTF-16 units inside a surrogate pair, a non-ASCII name, and a saved port name longer than 31 characters from a Mac project.
   - No panic, a valid string, and the saved port still found.
   - Tests: Task 8, `a_name_cut_inside_a_surrogate_pair_stays_valid`; Task 8, `a_long_saved_name_finds_its_winmm_port`.

---

### Task 1: CI builds, clippies and tests `vizdaw-gpui` and `vizdaw-scan` on Windows

**Files:**
- Modify: `.github/workflows/ci.yml:235-265` (the `windows` job).
- Modify: `crates/vizdaw-gpui/Cargo.toml`: a `[target.'cfg(windows)'.dependencies]` block with `platform-windows = { path = "../platform-windows" }`.
- Modify: `crates/vizdaw-gpui/src/co_producer/live.rs:206` (`server_path`) and `crates/vizdaw-app/src/session.rs:1842` (the scan helper's path). Both name a helper without `.exe`.
- Modify: `crates/vizdaw-gpui/src/screenshot.rs:121-127` (the text only).
- Modify: whatever the first Windows build of `vizdaw-gpui` and `vizdaw-scan` refuses. Expect `std::os::unix` uses and `libc` calls outside `cfg(unix)`.
- Test: `crates/vizdaw-app/tests/session_helpers.rs` (new), `crates/vizdaw-gpui/tests/co_producer_seams.rs`.

**Interfaces:**
- Produces: the `windows` job tests and clippies `vizdaw-gpui` and `vizdaw-scan` with the other in-scope crates. `uniffi-bindgen`, `platform-macos` and `platform-linux` stay excluded.

- [ ] **Step 1: Write the failing tests.**
  ```rust
  // vizdaw-app/tests/session_helpers.rs
  #[test]
  fn the_scan_helper_has_the_platforms_suffix() {
      let p = vizdaw_app::session::scan_helper_path().unwrap();
      let want = format!("vizdaw-scan{}", std::env::consts::EXE_SUFFIX);
      assert_eq!(p.file_name().unwrap(), want.as_str());
  }
  // vizdaw-gpui/tests/co_producer_seams.rs
  #[test]
  fn the_server_has_the_platforms_suffix() {
      let want = format!("vizdaw-mcp{}", std::env::consts::EXE_SUFFIX);
      assert_eq!(vizdaw_gpui::co_producer::live::server_path().file_name().unwrap(), want.as_str());
  }
  ```
  `scan_helper_path() -> Option<PathBuf>` is the expression at `session.rs:1842`, lifted into a `pub fn` so it can be tested. Both tests pass on the Mac today, where the suffix is empty; on Windows they fail until Step 3.
- [ ] **Step 2: Change the `windows` job.**
  - Drop `--exclude vizdaw-gpui --exclude vizdaw-scan` from the test step.
  - Add `vizdaw-gpui vizdaw-scan` to the clippy loop.
  - Push. Expected: the job fails, listing the compile errors in both crates.
- [ ] **Step 3: Make them build.**
  - Join the helpers' names with `std::env::consts::EXE_SUFFIX`.
  - The screenshot text becomes `"Screenshots are not available on Windows yet."` on Windows. Other non-Mac, non-Linux systems keep today's text.
  - Fix each compile error with a `cfg(windows)` arm or a `cfg(unix)` gate. A gated feature needs a "not available on Windows yet" answer and a gaps row.
  - `vizdaw-scan`'s `crash` module stays `cfg(unix)`. On Windows the parent reads the exit NTSTATUS (`core-host/src/scan.rs:119-153`).
- [ ] **Step 4: Run the tests on Windows.** Push, and read the job's test log for `vizdaw-gpui` and `vizdaw-scan`.
  - Fix each failure at its cause.
  - A failure that needs work outside this step gets `cfg_attr(windows, ignore = "…")` and a gaps row.
- [ ] **Step 5: Verify.**
  - On the Mac: `cargo test -p vizdaw-app --test session_helpers` and `cargo test -p vizdaw-gpui --test co_producer_seams` pass, and `cargo clippy --all-targets -p vizdaw-gpui -p vizdaw-app -p vizdaw-scan -- -D warnings` is clean.
  - CI: `windows-latest` is green, and the macOS and Linux jobs are green and unchanged.
- [ ] **Step 6: Gaps doc.** Add rows for the screenshot ("Not available on Windows yet"; fixed by a later Windows UI slice, which needs a capture of the DirectX swap chain) and for every new ignore.
- [ ] **Step 7: Commit** with the message `ci: build, lint and test vizdaw-gpui and vizdaw-scan on Windows; helper paths carry .exe`.

### Task 2: Starting on Windows: main-thread mark, Known Folders check, no console, fonts, icon

**Files:**
- Modify: `crates/vizdaw-gpui/src/lib.rs:440` (`run`) and `crates/vizdaw-gpui/src/main.rs`.
- Create: `crates/core-ffi/src/startup.rs`. Modify: `crates/core-ffi/src/lib.rs` (`pub mod startup`).
- Create: `crates/platform-windows/src/window.rs`, with the message box only here; Task 12 adds the containers.
- Create: `crates/vizdaw-gpui/src/fonts.rs`. Modify: `drum_grid/headers.rs:72-75`, `plugin_windows/view.rs:48-51` and `legend.rs:20-29` to use it.
- Create: `crates/vizdaw-gpui/build.rs`. Modify: `crates/vizdaw-gpui/Cargo.toml` (`[build-dependencies] embed-resource = "3.0.12"`).
- Test: `crates/core-ffi/tests/startup.rs`, and `crates/vizdaw-gpui/src/fonts.rs` (unit tests).

**Interfaces:**
- Produces:
  - `vizdaw_ffi::startup::folders_problem(found: Vec<(&'static str, std::io::Result<PathBuf>)>) -> Option<String>`. The first failure gives `"VizDAW cannot start: Windows gives no {what} folder for this user ({e})."`; all `Ok` gives `None`.
  - `vizdaw_ffi::startup::known_folders_problem() -> Option<String>`. On Windows it checks `("local application data", local_app_data())`, `("roaming application data", roaming_app_data())` and `("Music", music_folder())`; elsewhere it is always `None`.
  - `platform_windows::window::show_error(title: &str, text: &str)`: `MessageBoxW` with `MB_OK | MB_ICONERROR`.
  - `vizdaw_gpui::fonts::{MONO, TECHNICAL, CONDENSED}`:
    - **macOS:** `"Menlo"`, and today's lists.
    - **Linux:** `"DejaVu Sans Mono"`, and today's lists.
    - **Windows:** `"Consolas"`, `&["Bahnschrift"]` and `&["Bahnschrift Condensed", "Arial Narrow"]`.
    - The interface face stays GPUI's system face, which is Segoe UI on Windows.

- [ ] **Step 1: Write the failing tests.**
  ```rust
  // core-ffi/tests/startup.rs (every system)
  #[test]
  fn a_missing_known_folder_is_named_not_panicked() {
      use std::io::{Error, ErrorKind};
      let ok = || Ok(std::path::PathBuf::from("C:/x"));
      assert_eq!(vizdaw_ffi::startup::folders_problem(vec![("Music", ok())]), None);
      let why = vizdaw_ffi::startup::folders_problem(vec![
          ("local application data", ok()),
          ("Music", Err(Error::new(ErrorKind::NotFound, "gone"))),
      ]).unwrap();
      assert_eq!(why, "VizDAW cannot start: Windows gives no Music folder for this user (gone).");
  }
  #[cfg(not(windows))]
  #[test]
  fn other_systems_have_no_known_folders_to_check() {
      assert_eq!(vizdaw_ffi::startup::known_folders_problem(), None);
  }
  // vizdaw-gpui/src/fonts.rs
  #[test]
  fn the_faces_are_the_platforms() {
      #[cfg(windows)] assert_eq!((MONO, TECHNICAL, CONDENSED), ("Consolas", &["Bahnschrift"][..], &["Bahnschrift Condensed", "Arial Narrow"][..]));
      #[cfg(target_os = "macos")] assert_eq!(MONO, "Menlo");
      #[cfg(target_os = "linux")] assert_eq!(MONO, "DejaVu Sans Mono");
      #[cfg(not(windows))] assert_eq!(TECHNICAL, &["DIN Alternate", "D-DIN", "Barlow"][..]);
  }
  ```
- [ ] **Step 2:** Run `cargo test -p core-ffi --test startup` and `cargo test -p vizdaw-gpui --lib fonts`. Expected: they fail to compile.
- [ ] **Step 3: Implement.**
  - `run()` starts, before the `--version` check, with `vizdaw_ffi::editor::mark_main_thread()`. It is a no-op off Windows.
  - After the `--version` line, `known_folders_problem()` decides. On `Some(why)`, print `why` to stderr, call `platform_windows::window::show_error("VizDAW", &why)` on Windows, and `std::process::exit(2)`.
  - `main.rs` gets `#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]`. A release build opens no console; output redirected by `vizctl launch` still arrives.
  - `build.rs` embeds an icon only when the target OS is Windows and `VIZDAW_WINDOWS_ICON` names an `.ico` file. It writes `1 ICON "<path>"` to `OUT_DIR/icon.rc` and calls `embed_resource::compile`.
    - The icon is the owner's brand, which is never in the repo. Without it, Windows shows its default icon.
    - The manifest is GPUI's own (`windows-manifest`, a default feature: PerMonitorV2, common controls 6, asInvoker). Add no second manifest.
  - The three font sites use `crate::fonts`.
- [ ] **Step 4: Verify.**
  - The Step 1 tests pass on the Mac.
  - `cargo clippy -p platform-windows --target x86_64-pc-windows-msvc -- -D warnings` is clean.
  - The `windows` job is green.
- [ ] **Step 5: Gaps doc.**
  - Mark Done:
    - `support_dir` and `scratch_parent` panic (test `a_missing_known_folder_is_named_not_panicked`);
    - `live.rs` falls back to the local folder: the app no longer starts without the roaming folder, so the two can't disagree;
    - the main-thread mark part of "Plug-in editor windows".
- [ ] **Step 6: Commit** with the message `feat(vizdaw-gpui): start on Windows (main-thread mark, Known Folders check, no console in release, Windows faces, optional icon)`.

### Task 3: Approach B leftovers: `vizctl launch`, the external editor and song notes on Windows

**Files:**
- Modify: `crates/vizctl/tests/cli.rs:221,341,372,428,463` and `crates/vizctl/tests/support/` (add `sleeper`, copied from `core-ffi/tests/common/mod.rs:181`).
- Modify: `crates/vizdaw-app/tests/external_commands.rs:163,494,586,654`.
- Create: `crates/platform-windows/src/open.rs`. Modify: the song-notes opener (`crates/core-ffi/src/notes.rs`, its Windows `explorer.exe` arm).
- Modify: `docs/windows-gaps.md`.

**Interfaces:**
- Produces: `platform_windows::open::open_with_default(path: &Path) -> std::io::Result<()>`. It calls `ShellExecuteExW` with the verb `open` and `SEE_MASK_FLAG_NO_UI`. A missing file is `NotFound`, and a file with no app is `Unsupported` with `"no app opens this kind of file"`.

- [ ] **Step 1: Give the nine ignored tests Windows bodies.** Each keeps its Unix body, and gains a `#[cfg(windows)]` body with the same assertions.
  - Folders come from `std::env::temp_dir()`, made with `core_fsafe::create_private_dir`.
  - Unix mode bits become `core_fsafe::verify_private_dir` checks.
  - `/bin/sleep` becomes `support::sleeper(60)`.
  - `/usr/bin/true` becomes `C:\Windows\System32\where.exe`, which exits at once with status 2.
  - `kill -0` becomes `vizctl::launch::process_exists`.
  - The external-editor tests use a `.cmd` script written into the temp folder. It records its arguments into a file, as the `/bin/sh` script does. `editor_app_refuses_what_is_not_an_application` refuses a `.txt` and accepts `.exe`, `.bat` and `.cmd`.
  - Then remove the `cfg_attr(windows, ignore)` from all nine.
- [ ] **Step 2: Write the notes test** (Windows).
  ```rust
  #[cfg(windows)]
  #[test]
  fn opening_a_missing_note_says_not_found() {
      let e = platform_windows::open::open_with_default(std::path::Path::new(r"C:\no\such\note.txt")).unwrap_err();
      assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
  }
  ```
- [ ] **Step 3: Implement** `open_with_default`, and use it in the notes opener's Windows arm in place of `explorer.exe`.
- [ ] **Step 4: Verify.**
  - On the Mac: `cargo test -p vizctl --test cli` and `cargo test -p vizdaw-app --test external_commands` pass (the Unix bodies are unchanged).
  - `cargo clippy --target x86_64-pc-windows-msvc --all-targets -p vizctl -p vizdaw-app -p platform-windows -p core-ffi -- -D warnings` is clean.
  - The `windows` job runs the nine tests, and does not list them as ignored.
- [ ] **Step 5: Gaps doc.**
  - **Done:** the nine *Approach B* skipped-test rows, and "Song notes open through `explorer.exe`" (test `opening_a_missing_note_says_not_found`).
  - **Moved to "Installer (release hardening)",** each with its reason:
    - `install_refuses_symlinks` and `install_leaves_no_half_bundle`: the Windows plug-in install folder belongs to the installer (spec call);
    - vizdaw-mcp makes the control folder twice: harmless, and a cleanup;
    - vizctl's fresh-home race: negligible, since the names carry the pid and nanoseconds;
    - a Windows stop may cut a late reply: the client sees a closed connection, as after a crash.
  - **Moved to "Tests (with approach B)":** "vizctl's end-to-end checks of folder modes are Unix-only". It is test-only work, and the unit twins cover the ACLs.
- [ ] **Step 6: Commit** with the message `test: vizctl launch and the external editor on Windows; song notes open through ShellExecuteExW`.

### Task 4: Windows-safe file names in the shared cleaners

**Files:**
- Create: `crates/core-fsafe/src/names.rs`. Modify: `crates/core-fsafe/src/lib.rs` (`pub use names::windows_safe_name`).
- Modify: every cleaner that makes a final file or folder name from user text:
  - `core-ffi/src/bounce.rs:205` (`safe_name`, applied to the name with its extension);
  - `core-ffi/src/record.rs:968`;
  - `core-ffi/src/notes.rs:374`;
  - `core-ffi/src/external.rs:74`;
  - `core-ffi/src/metrics/store.rs:315`;
  - `core-ffi/src/interchange.rs:494` (only its track part: the `NN ` prefix already makes the stem safe; the trailing-dot rule still applies);
  - `core-media/src/import.rs:436`.
  - Confirm none is missed with `grep -rn "matches!(c, '/'" crates --include='*.rs'`, and `grep -rln 'File::create\|create_new' crates/core-ffi/src crates/core-media/src crates/core-io/src`. A name that comes from user text there goes through the cleaner.
- Add `core-fsafe` to `core-io` only if a `core-io` site needs it.
- Test: `crates/core-fsafe/tests/names.rs`, `crates/core-ffi/tests/bounce.rs`, `crates/core-ffi/tests/media_offline.rs` (new).

**Interfaces:**
- Produces: `core_fsafe::windows_safe_name(name: &str) -> std::borrow::Cow<'_, str>`. It is compiled and tested on every system, and called only under `if cfg!(windows)`. The rules:
  - Each trailing `.` or space becomes `-`.
  - The stem is the part before the first `.`, without trailing spaces. When it is a reserved name (case-insensitively), a `-` goes right after it.
  - Everything else is unchanged, and the function is idempotent.

- [ ] **Step 1: Write the failing tests.**
  ```rust
  // core-fsafe/tests/names.rs
  #[test]
  fn reserved_names_and_trailing_dots_are_mapped() {
      use core_fsafe::windows_safe_name as w;
      for (i, o) in [("NUL.wav", "NUL-.wav"), ("con", "con-"), ("Com1.tar.gz", "Com1-.tar.gz"),
                     ("LPT¹.mid", "LPT¹-.mid"), ("CONIN$.txt", "CONIN$-.txt"), ("aux .wav", "aux- .wav"),
                     ("Take 1.", "Take 1-"), ("Mix  ", "Mix--"), ("CONSOLE.wav", "CONSOLE.wav"),
                     ("NULL.wav", "NULL.wav"), ("Keys.midi2", "Keys.midi2")] {
          assert_eq!(w(i), o, "{i}");
          assert_eq!(w(o), o, "idempotent: {o}");
      }
  }
  // core-ffi/tests/bounce.rs
  #[cfg(windows)]
  #[test]
  fn a_song_named_nul_bounces_to_a_real_file() { /* bounce the demo song renamed "NUL"; the folder holds one
      file whose name starts with "NUL-", ends in ".wav", and is longer than 44 bytes */ }
  #[cfg(not(windows))]
  #[test]
  fn a_song_named_nul_keeps_its_name_off_windows() { /* the same bounce writes "NUL.wav" */ }
  // core-ffi/tests/media_offline.rs
  #[cfg(windows)]
  #[test]
  fn a_project_that_refers_to_nul_wav_opens_with_that_media_offline() { /* a project made on another system with
      the clip media "Audio/NUL.wav" opens Ok; that clip's media is offline; no file named NUL- exists */ }
  ```
- [ ] **Step 2:** Run `cargo test -p core-fsafe --test names`. Expected: it fails to compile.
- [ ] **Step 3: Implement** `windows_safe_name`, and call it at each site above, last, on the final name.
- [ ] **Step 4: Verify.**
  - On the Mac: `cargo test -p core-fsafe -p core-ffi -p core-media` passes.
  - Windows clippy of the three crates is clean.
  - The `windows` job runs the two `cfg(windows)` tests.
- [ ] **Step 5: Gaps doc.** Mark "The cleaners don't handle reserved names…" Done, naming the three tests.
- [ ] **Step 6: Commit** with the message `fix: map Windows reserved names and trailing dots and spaces in every file name VizDAW makes (Windows only)`.

### Task 5: The render seam, and the WASAPI model (plain Rust, every system)

**Files:**
- Create: `crates/core-engine/src/seam.rs`. It holds the `Render` trait and `impl Render for Renderer`, moved unchanged from `crates/platform-linux/src/cycle.rs:28-64`. Modify `core-engine/src/lib.rs` (`pub mod seam`).
- Modify: `crates/platform-linux/src/cycle.rs`. Replace the moved code with `pub use core_engine::seam::Render;`.
- Modify: `crates/platform-windows/Cargo.toml`.
  - Add `core-engine` and `rtrb = "0.4"`.
  - Add `windows = { version = "0.62", features = [...] }` under `cfg(windows)`, with the features `Win32_Foundation`, `Win32_Media`, `Win32_Media_Audio`, `Win32_Media_Multimedia`, `Win32_System_Com`, `Win32_System_Com_StructuredStorage`, `Win32_System_Variant`, `Win32_System_Threading`, `Win32_System_Performance`, `Win32_System_Registry`, `Win32_System_SystemInformation`, `Win32_Devices_FunctionDiscovery`, `Win32_UI_Shell_PropertiesSystem`, `Win32_UI_WindowsAndMessaging` and `Win32_Graphics_Gdi`. Each name was checked in `windows-0.62.2/Cargo.toml`. `#[implement]` needs no feature: it is `windows::core::implement`, from `windows-core` 0.62.
  - Dev-dependencies: `core-engine` with `fixtures`, and `tempfile`.
- Create: `crates/platform-windows/src/wasapi/{mod.rs, model.rs, plan.rs, period.rs}`.
- Test: unit tests in those files, plus `crates/platform-windows/tests/period_rt.rs`.

**Interfaces:**
- Produces, in `core_engine::seam`: `pub trait Render: Send { fn sample_rate(&self) -> f64; fn max_frames(&self) -> u32; fn raise(&self, f: Faults); fn render(&mut self, out: &mut [&mut [f32]], frames: u32, time: BlockTime, input: InputBlock<'_>); }`.
- Produces, in `platform_windows::wasapi::model`:
  - `enum Flow { Render, Capture }`.
  - `struct Endpoint { pub id: String, pub name: String, pub flow: Flow, pub channels: u32, pub channel_mask: u32, pub active: bool }`.
  - `struct Devices { pub endpoints: Vec<Endpoint>, pub default_render: Option<String>, pub default_capture: Option<String> }`, with these methods:
    - `fn outputs(&self) -> Vec<InputDevice>` and `fn inputs(&self) -> Vec<InputDevice>`: active endpoints only, as `InputDevice { name: <shown name>, uid: <endpoint id> }`.
    - `fn pick_output(&self, key: Option<&str>) -> Result<&Endpoint, BackendError>`: `None` is the default render endpoint; a key matches by id, then by a unique shown name. No match is `BackendError::NoDevice`.
    - `fn pick_input(&self, key: Option<&str>) -> Result<Option<&Endpoint>, BackendError>`: `None` is the default capture endpoint, or `Ok(None)` when there is none. A key that names no device is `NoDevice`.
    - `fn channels_of(&self, key: Option<&str>) -> Option<(u32, Vec<String>)>`: what `hal::input_channels_of` answers. `None` is the default capture endpoint. An output-only key gives `Some((0, vec![]))`, and an unknown key `None`.
  - `fn shown_names(names: &[&str]) -> Vec<String>`: a repeated name gets `" (2)"`, `" (3)"`, … in endpoint order.
  - `fn channel_names(mask: u32, channels: u32) -> Vec<String>`: the mask's speakers in bit order as `FL FR FC LFE BL BR FLC FRC BC SL SR TC TFL TFC TFR TBL TBC TBR`, then `AUX<n>` for channels beyond the mask (counting from 0), at most `MAX_INPUT_CHANNELS`.
  - `enum Notice { DefaultChanged(Flow), StateChanged { id: String, active: bool }, Removed(String) }`.
  - `struct Following { pub output_id: String, pub input_id: Option<String>, pub follows_default: bool }`.
  - `fn event_for(n: &Notice, f: &Following) -> Option<BackendEvent>`. The rules:
    - `DefaultChanged(Render)` with `follows_default` is `DefaultDeviceChanged`.
    - An inactive state or a removal of the open output's or input's id is `DeviceLost`.
    - Anything else is `None`.
- Produces, in `platform_windows::wasapi::plan`:
  - `struct Periods { pub default_frames: u32, pub fundamental_frames: u32, pub min_frames: u32, pub max_frames: u32 }`. These are the frames at the mix rate, from `IAudioClient3::GetSharedModeEnginePeriod`.
  - `enum Client { LowLatency { period_frames: u32 }, Converting { buffer_hns: i64 } }`.
  - `fn asked_rate(cfg: &AudioConfig, mix_rate: u32) -> u32`: `cfg.sample_rate` rounded when it is 1 or more, else `mix_rate`.
  - `fn stream_plan(asked: u32, mix_rate: u32, requested: Option<u32>, periods: Periods, has_client3: bool) -> Client`. The rules:
    - When `asked == mix_rate` and `has_client3`: `LowLatency`. The period is `requested.unwrap_or(default)`, rounded up to a multiple of `fundamental` and clamped to `min..=max`.
    - Otherwise: `Converting`. The buffer is `max(requested frames at the asked rate in 100 ns units, rounded up; 2 × default_frames at mix_rate)`.
  - `fn stream_flags(client: &Client) -> u32`: `EVENTCALLBACK`, plus `AUTOCONVERTPCM | SRC_DEFAULT_QUALITY` for `Converting`. The values are the Win32 constants as plain `u32`s, so they compile everywhere: `0x0004_0000`, `0x8000_0000` and `0x0800_0000`.
- Produces, in `platform_windows::wasapi::period`:
  - `struct Period { pub qpc_ns: u64, pub frames: u32, pub rate: u32, pub playback_latency: u32, pub capture_latency: u32, pub discontinuity: bool }`.
  - `struct InputFifo`:
    - `fn new(channels: usize, capacity_frames: usize) -> InputFifo`.
    - `fn push_interleaved(&mut self, samples: &[f32], silent: bool) -> bool`. It returns `false` when it overflowed, after dropping the oldest frames.
    - `fn pop_planar(&mut self, dest: &mut [&mut [f32]], frames: usize) -> usize`. It returns the frames it had; the rest are zeros.
    - `fn channels(&self) -> usize`.
  - `struct PeriodContext<R: Render>`, with `fn new(renderer: R, inputs: usize) -> PeriodContext<R>` and `fn into_renderer(self) -> R`.
  - `fn render_period<R: Render>(ctx: &mut PeriodContext<R>, p: &Period, out: &mut [f32], input: &mut InputFifo)`, marked `// RT`. It works like this:
    - `out` is interleaved stereo, `p.frames * 2` samples. It is rendered in pieces of at most `max_frames`, and deinterleaved through the context's own buffers.
    - `host_time_ns` is `audible_ns(p.qpc_ns, playback_latency + done, rate)`, and `delay_frames` is `playback_latency + capture_latency`.
    - `p.discontinuity` raises `Faults::XRUN`, and so does an input overflow seen since the last period.
    - A panic poisons the context: it stays silent for good and raises `Faults::PANIC`, as `platform-linux` does.

- [ ] **Step 1: Move `Render`.**
  - Run `cargo test -p platform-linux` and `cargo test -p core-engine` on the Mac. Expected: they pass, as before the move.
  - Run `cargo clippy -p platform-linux --all-targets -- -D warnings`. Expected: clean.
- [ ] **Step 2: Write the failing model tests.** Their names, with the assertions in short:
  - `picking_follows_the_default_then_id_then_unique_name`:
    - `pick_output(None)` is the default.
    - A key matching an id beats a key matching a name.
    - Two endpoints shown as "Speakers" make `"Speakers"` match none, and `"Speakers (2)"` the second.
  - `an_inactive_endpoint_is_neither_listed_nor_picked`.
  - `channel_names_follow_the_mask`: `channel_names(0x3, 2) == ["FL","FR"]`; `channel_names(0x3, 4) == ["FL","FR","AUX2","AUX3"]`; `channel_names(0, 1) == ["AUX0"]`.
  - `a_default_change_while_following_reopens_once`:
    - `event_for(&DefaultChanged(Render), &following_default) == Some(DefaultDeviceChanged)`;
    - with `follows_default: false` it is `None`;
    - `DefaultChanged(Capture)` is `None`.
  - `unplugging_the_open_device_is_lost`:
    - a `StateChanged` to inactive on the output's id is `Some(DeviceLost)`, and so is `Removed` of the input's id;
    - another id is `None`.
  - `low_latency_when_the_rates_match`, with `Periods { default_frames: 480, fundamental_frames: 48, min_frames: 144, max_frames: 480 }`:
    - `Some(128)` gives `LowLatency { period_frames: 144 }`, `Some(256)` gives `288`, and `Some(1024)` and `None` give `480`;
    - with `has_client3 = false` the plan is `Converting`.
  - `conversion_when_the_rates_differ`: `stream_plan(44_100, 48_000, Some(256), p, true) == Converting { buffer_hns: 200_000 }`, and `Some(1024)` gives `232_200`.
  - `the_stream_flags_ask_windows_to_convert`: `stream_flags(&Converting{..}) == 0x8804_0000`, and `stream_flags(&LowLatency{..}) == 0x0004_0000`.
  - `asked_rate_wins_over_the_mix_rate`: `asked_rate(&cfg_at(44_100.0), 48_000) == 44_100`; a `None` rate gives `48_000`; `0.4` gives `48_000`.
  - `the_fifo_keeps_the_newest_and_pads_with_silence`: push 3 frames of 2 channels into a 4-frame fifo, then 3 more; the second push returns `false`, and a pop of 6 frames gives the last 4 frames, then zeros, and returns `4`.
  - `a_period_is_rendered_in_pieces_and_deinterleaved`: a fake `Render` writes `L = frame index`, `R = -frame index`. `render_period` of 700 frames with `max_frames = 256` calls it 3 times (256, 256, 188); `out[2k] == k` and `out[2k+1] == -k`; the `host_time_ns` values step by 256 frames.
  - `a_discontinuity_is_an_xrun` and `a_panic_is_silence_for_good`.
- [ ] **Step 3: Write `tests/period_rt.rs`**, modelled on `platform-linux/tests/cycle_rt.rs`.
  - Arm the counting allocator around 100 calls of `render_period` and `push_interleaved`, with a loaded demo engine and 8 inputs, at periods of 480 and 1800 frames and with a discontinuity.
  - Expected: `rt_check::count()` doesn't move.
- [ ] **Step 4:** Run `cargo test -p platform-windows`. Expected: it fails to compile.
- [ ] **Step 5: Implement** the three model files. They have no `unsafe` and no `windows` crate.
- [ ] **Step 6: Verify.**
  - On the Mac: `cargo test -p platform-windows -p platform-linux -p core-engine` passes.
  - `cargo clippy --all-targets -p platform-windows -- -D warnings` is clean, and so is the same with `--target x86_64-pc-windows-msvc`.
  - Add `period_rt` to the `windows` job's rt-check step: `cargo test -p platform-windows --test period_rt`.
- [ ] **Step 7: Commit** with the message `feat(platform-windows): the WASAPI model (devices, stream plan, period render) behind core-engine's Render seam`.

### Task 6: Clock, real-time threads and the microphone setting

**Files:**
- Create: `crates/platform-windows/src/{clock.rs, rt.rs, permission.rs}`.
- Test: unit tests in each file.

**Interfaces:**
- Produces, in `platform_windows::clock`:
  - `fn qpc_ns(ticks: u64, freq: u64) -> u64`, through `u128`, saturating.
  - `fn hns_to_ns(hns: u64) -> u64`, saturating.
  - Windows only: `fn now_ns() -> u64`, from `QueryPerformanceCounter` and `QueryPerformanceFrequency`. This is the clock WASAPI's `IAudioClock::GetPosition` reports in, in 100 ns units.
- Produces, in `platform_windows::rt`:
  - `struct CpuSet { pub group: u16, pub core: u8, pub efficiency_class: u8 }`.
  - `fn performance_cores_from(sets: &[CpuSet]) -> Option<usize>`: the distinct `(group, core)` pairs at the highest efficiency class; `None` for an empty list.
  - `fn workers_for(cores: Option<usize>, parallelism: usize) -> usize`, the same formula as `platform_linux::rt::workers_for`.
  - Windows only:
    - `struct WindowsRtPlatform`, an `RtPlatform` whose waker is `StdPlatform`'s;
    - `fn promote_current_thread(period_ns: u64) -> Result<(), String>`: `AvSetMmThreadCharacteristicsW("Pro Audio")` once per thread (a thread-local handle), then `AvSetMmThreadPriority(AVRT_PRIORITY_HIGH)`;
    - `fn default_workers() -> usize`: `GetSystemCpuSetInformation`, then `workers_for`.
- Produces, in `platform_windows::permission`:
  - `enum MicAccess { Granted, Denied, Undetermined }` (Linux's).
  - `fn access_from(values: &[Option<&str>]) -> MicAccess`: any `"Deny"` is `Denied`; otherwise `Granted`. Desktop apps are never prompted, so there is no `Undetermined`.
  - `const DENIED_MESSAGE: &str = "VizDAW may not use audio input. Turn on microphone access for desktop apps in Windows Settings › Privacy & security › Microphone.";`
  - Windows only:
    - `fn microphone() -> MicAccess`. It reads the string `Value` of `HKCU\Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone`, of that key's `NonPackaged` subkey, and of the same `microphone` key under `HKLM`.
    - `fn request_microphone(_limit: Duration) -> MicAccess`, which is `microphone()`.

- [ ] **Step 1: Write the failing tests.**
  ```rust
  #[test] fn qpc_converts_without_overflow() {
      assert_eq!(qpc_ns(10_000_000, 10_000_000), 1_000_000_000);
      assert_eq!(qpc_ns(3, 3), 1_000_000_000);
      assert!(qpc_ns(u64::MAX / 2, 10_000_000) > 0);
      assert_eq!(hns_to_ns(12), 1_200);
  }
  #[test] fn hybrid_cpus_count_their_fast_cores() {
      let p = |core| CpuSet { group: 0, core, efficiency_class: 1 };
      let e = |core| CpuSet { group: 0, core, efficiency_class: 0 };
      let mut sets: Vec<_> = (0..8).flat_map(|c| [p(c), p(c)]).collect();   // 8 cores, 2 threads each
      sets.extend((8..16).map(e));
      assert_eq!(performance_cores_from(&sets), Some(8));
      assert_eq!(performance_cores_from(&(0..4).map(e).collect::<Vec<_>>()), Some(4));
      assert_eq!(performance_cores_from(&[]), None);
      assert_eq!(workers_for(Some(8), 24), 7);
      assert_eq!(workers_for(None, 4), 3);
  }
  #[test] fn any_deny_is_denied() {
      assert_eq!(access_from(&[None, None, None]), MicAccess::Granted);
      assert_eq!(access_from(&[Some("Allow"), Some("Deny"), None]), MicAccess::Denied);
      assert_eq!(access_from(&[Some("Allow"), Some("Allow"), Some("Deny")]), MicAccess::Denied);
      assert!(DENIED_MESSAGE.starts_with("VizDAW may not use audio input."));
  }
  #[cfg(windows)] #[test] fn now_is_the_qpc_clock() { /* now_ns() lies between two QueryPerformanceCounter
      reads converted by qpc_ns, twice */ }
  #[cfg(windows)] #[test] fn a_promoted_thread_stays_promoted() { /* promote_current_thread(2_666_667) is Ok twice
      on one thread; hosted runners have MMCSS. On Err the message names the call */ }
  ```
- [ ] **Step 2:** Run `cargo test -p platform-windows`. Expected: it fails to compile.
- [ ] **Step 3: Implement.** Read the registry with `RegGetValueW(RRF_RT_REG_SZ)`; a missing value is `None`.
- [ ] **Step 4: Verify.**
  - On the Mac: `cargo test -p platform-windows` passes.
  - `cargo clippy --target x86_64-pc-windows-msvc --all-targets -p platform-windows -- -D warnings` is clean.
  - The `windows` job is green.
- [ ] **Step 5: Commit** with the message `feat(platform-windows): QPC clock, MMCSS workers, the microphone privacy setting`.

### Task 7: WASAPI devices, the stream and its events

**Files:**
- Create: `crates/platform-windows/src/wasapi/com.rs`, `crates/platform-windows/src/wasapi/backend.rs` and `crates/platform-windows/src/hal.rs`, all `#[cfg(windows)]`.
- Test: `crates/platform-windows/tests/wasapi_hosted.rs` (`#![cfg(windows)]`) and `crates/platform-windows/tests/wasapi_live.rs` (`#![cfg(windows)]`; it runs only with `VIZDAW_LIVE_WASAPI=1`, otherwise it returns early with `eprintln!`, as `pipewire_live` does).

**Interfaces:**
- Consumes: Task 5's model, and Task 6's `clock::now_ns`, `clock::hns_to_ns` and `rt::promote_current_thread`.
- Produces, in `platform_windows::hal`. These are the names `platform_linux::hal` has:
  - `fn output_devices() -> Vec<String>`
  - `fn input_devices() -> Vec<String>`
  - `fn input_device_list() -> Vec<InputDevice>`
  - `fn input_channels_of(key: Option<&str>) -> Option<(u32, Vec<String>)>`
  - `fn unavailable() -> Option<String>`
  - `const NO_OUTPUT: &str = "Windows reports no audio output device";`
  - `const SERVICE_STOPPED: &str = "the Windows audio service is not running";`
  - `pub use crate::wasapi::backend::WasapiBackend;`
- Produces, in `platform_windows::wasapi::backend`: `struct WasapiBackend<R: Render = Renderer>`. Its methods are those of `PipeWireBackend`:
  - `fn new() -> Self`
  - `fn info(&self) -> Option<&StreamInfo>`
  - `fn workgroup(&self) -> Option<Arc<dyn RtWorkgroup>>`, which is `None`
  - `fn close(&mut self) -> Option<R>`
  - `fn open_stream(&mut self, cfg: &AudioConfig) -> Result<StreamInfo, BackendError>`
  - `fn start_render(&mut self, renderer: R) -> Result<(), BackendError>`
  - `fn stop_render(&mut self) -> Result<R, BackendError>`
  - `fn poll_events(&mut self) -> Vec<BackendEvent>`
  - It also has `impl AudioBackend for WasapiBackend<Renderer>`, and `Send`.

- [ ] **Step 1: Write the failing tests.**
  ```rust
  // wasapi_hosted.rs: holds with or without a sound device (hosted runners have none)
  #[test] fn the_lists_and_unavailable_agree() {
      let outs = platform_windows::hal::output_devices();
      match platform_windows::hal::unavailable() {
          None => assert!(!outs.is_empty()),
          Some(why) => { assert!(outs.is_empty());
                         assert!(why == platform_windows::hal::NO_OUTPUT || why == platform_windows::hal::SERVICE_STOPPED, "{why}"); }
      }
      assert_eq!(platform_windows::hal::input_channels_of(Some("no such device")), None);
  }
  #[test] fn opening_with_no_device_says_no_device() {
      if platform_windows::hal::unavailable().is_none() { return eprintln!("skip: this machine has audio"); }
      let mut b = platform_windows::hal::WasapiBackend::<core_engine::render::Renderer>::new();
      assert!(matches!(b.open_stream(&Default::default()), Err(BackendError::NoDevice | BackendError::Unavailable(_))));
  }
  // wasapi_live.rs (lab PC: VIZDAW_LIVE_WASAPI=1; shared mode on the default device, nothing in Windows changed)
  #[test] fn the_default_device_plays_and_gives_the_renderer_back() { /* open_stream(default cfg):
      sample_rate > 0, buffer_frames > 0, channels == 2; start_render(counting fake Render); after 1 s
      the fake saw > 10 calls with frames > 0 and non-decreasing host_time_ns; stop_render returns it;
      poll_events() is empty */ }
  #[test] fn a_44100_stream_on_any_device_converts() { /* sample_rate Some(44_100.0): info.sample_rate == 44_100.0;
      1 s of calls sums to 44_100 frames ± 5 % */ }
  ```
- [ ] **Step 2:** Push. Expected: the Windows job fails to compile the tests.
- [ ] **Step 3: Implement.**
  - **`com.rs`:**
    - `CoInitializeEx(COINIT_MULTITHREADED)` on each thread that uses COM, paired with `CoUninitialize` on exit.
    - `read_devices() -> Result<Devices, BackendError>`, through `IMMDeviceEnumerator`:
      - the id is `GetId`, and the name is `PKEY_Device_FriendlyName`;
      - the channels come from `IAudioClient::GetMixFormat`, with `WAVEFORMATEXTENSIBLE.dwChannelMask` as the mask;
      - the defaults come from `GetDefaultAudioEndpoint(eRender|eCapture, eConsole)`;
      - `E_NOTFOUND` means no default, and `AUDCLNT_E_SERVICE_NOT_RUNNING` (or a failed enumerator) is `Unavailable(SERVICE_STOPPED)`.
    - A notification client: `#[implement(IMMNotificationClient)]`. Its callbacks push `Notice`s into an `rtrb` ring that `poll_events` drains through `event_for`. They never call back into COM.
  - **`backend.rs`:**
    - `open_stream`:
      - uses `pick_output` and `pick_input`, `asked_rate`, the `Periods` from `IAudioClient3` (when its `QueryInterface` fails, `has_client3 = false`), `stream_plan` and `stream_flags`;
      - `LowLatency` is `InitializeSharedAudioStream`; `Converting` is `Initialize(AUDCLNT_SHAREMODE_SHARED, flags, buffer_hns, 0, &fmt)`;
      - the format is `WAVE_FORMAT_EXTENSIBLE` float at the asked rate: 2 channels out, and the endpoint's channels in (at most `MAX_INPUT_CHANNELS`);
      - `StreamInfo`: `device_name` is the shown name; `buffer_frames` is the low-latency period, or `GetBufferSize`; the latencies come from `GetStreamLatency` plus the buffer.
    - `start_render` spawns `"vizdaw-wasapi"`. That thread:
      1. initializes COM and calls `promote_current_thread`;
      2. waits on the render event and a stop event (`WaitForMultipleObjects`, with a timeout of four periods);
      3. on each wake, drains the capture packets into the `InputFifo` (`AUDCLNT_BUFFERFLAGS_SILENT` is pushed as silence);
      4. takes `GetCurrentPadding` and `GetBuffer`, then `render_period` with `IAudioClock::GetPosition`'s QPC time (`hns_to_ns`) and `discontinuity` from `AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY`, then `ReleaseBuffer`.
      - `AUDCLNT_E_DEVICE_INVALIDATED` sets a lost flag, which `poll_events` reports once as `DeviceLost`; the thread then idles until it is stopped.
      - On exit the thread sends the renderer back through a `sync_channel(1)` it was given at start.
    - `stop_render` sets the stop event and waits up to 1 s (`STOP_LIMIT`, as Linux). On a timeout it leaves the thread detached, says so in the error, and keeps nothing.
- [ ] **Step 4: Verify.**
  - `cargo clippy --target x86_64-pc-windows-msvc --all-targets -p platform-windows -- -D warnings` on the Mac is clean.
  - The `windows` job runs `wasapi_hosted`.
  - `wasapi_live` is in the runbook (Task 13), not in CI.
- [ ] **Step 5: Gaps doc.** The "Live audio" row: "platform-windows has it; core-ffi uses it in Task 10".
- [ ] **Step 6: Commit** with the message `feat(platform-windows): WASAPI shared-mode output and input, device lists and device events`.

### Task 8: MIDI through WinMM

**Files:**
- Create: `crates/platform-windows/src/winmm/{mod.rs, names.rs, outbox.rs, inbox.rs}`, which build on every system.
- Create: `crates/platform-windows/src/winmm/api.rs` and `crates/platform-windows/src/midi.rs`, both `#[cfg(windows)]`.
- Modify: `crates/core-engine/src/ports.rs:67` (`match_port`).
- Test: unit tests in those files; `crates/platform-windows/tests/midi_send_rt.rs`; `crates/platform-windows/tests/winmm_hosted.rs` (`#![cfg(windows)]`); and `crates/core-engine/tests/ports.rs`, or the existing port tests.

**Interfaces:**
- Produces, in `core_engine::ports`:
  - `fn winmm_name(saved: &str) -> &str`: the longest prefix of at most 31 UTF-16 units that ends at a char boundary.
  - `fn match_port_on(saved: &str, ports: &[MidiPortInfo], winmm: bool) -> PortMatch`. It works like this:
    - It does the full-name match, then the short-name match, as today.
    - With `winmm`, it then tries each port whose `short` equals `winmm_name(saved)`, or whose `name` is exactly 31 UTF-16 units long (cut by WinMM) and whose `short` is a prefix of `saved`. The number prefix counts inside WinMM's 31 units. A single hit is `Short(i)`, and several are `Several`.
  - `match_port(saved, ports)` becomes `match_port_on(saved, ports, cfg!(windows))`. Mac and Linux take the `false` path, which is today's code.
- Produces, in `platform_windows::winmm::names`:
  - `fn strip_number(name: &str) -> &str`: `"2- Keys"` gives `"Keys"`, and `"12- X"` gives `"X"`; `"2-Keys"` and `"Keys"` are unchanged.
  - `fn port_info(name: &str) -> MidiPortInfo`, which is `{ name, short: strip_number(name), unique_id: None }`.
  - `fn from_wide(units: &[u16]) -> String`. It stops at the first NUL and drops an unpaired trailing surrogate. Any other bad unit becomes U+FFFD.
- Produces, in `platform_windows::winmm::outbox`:
  - `fn lane(capacity: usize) -> (LaneIn, LaneOut)`.
  - `impl MidiOut for LaneIn`: wait-free. A SysEx is pushed as 6-byte pieces, all or none; a full ring returns `false`.
  - `trait Wire { fn short(&mut self, msg: u32) -> bool; fn long(&mut self, bytes: &[u8]) -> bool; }`.
  - `impl LaneOut`:
    - `fn drain(&mut self, now_ns: u64, wire: &mut dyn Wire) -> usize`. It sends, in order, every message due by `now_ns`; a refused send is dropped and counted, and draining goes on.
    - `fn silence(&mut self, wire: &mut dyn Wire)`: CC 123 and CC 64 = 0 on all 16 channels.
    - `fn dropped(&self) -> u64`.
  - `fn pack_short(bytes: &[u8]) -> Option<u32>`.
  - `const MIDI_RING_CAPACITY: usize = 4096;`
- Produces, in `platform_windows::winmm::inbox`:
  - `fn unpack_short(dw: u32) -> Option<([u8; 3], usize)>`, with the length by status. A data byte in the status position gives `None`.
  - `fn stamp_ns(start_ns: u64, ms: u32, now_ns: u64) -> u64`, which is `min(start_ns + ms × 1 000 000, now_ns)`.
  - `struct SysexBuf`, with `fn push(&mut self, chunk: &[u8]) -> Option<&[u8]>` (the whole message, once it ends with `F7`) and `fn dropped(&self) -> u64`. It is allocated once, at `MAX_SOURCE_SYSEX`, and a longer message is dropped and counted.
  - `const MAX_SOURCE_SYSEX: usize = 64 * 1024;`
- Produces, in `platform_windows::midi` (Windows only). These are the names core-ffi uses from `platform_linux::midi`:
  - `pub use crate::clock::now_ns;`
  - `type SourceSink = Box<dyn Fn(SourceKey, u64, &[u8]) + Send + Sync>;`
  - `fn list_destination_refs() -> Vec<(u32, MidiPortInfo)>`, with the ref `port_key(&info.name)`; `fn list_destinations() -> Vec<MidiPortInfo>`; and `fn list_sources() -> Vec<MidiPortInfo>`. Unnamed ports are skipped.
  - `struct MidiSystem`:
    - `fn new(name: &str) -> Result<MidiSystem, BackendError>`;
    - `impl MidiBackend`, where `open_virtual_source` is `Err(BackendError::Unavailable(VIRTUAL_NOT_ON_WINDOWS.into()))`;
    - its `"vizdaw-midi-out"` thread drains every lane each millisecond, inside `timeBeginPeriod(1)`;
    - on drop it waits up to 500 ms for what is due, then silences every output and closes it (Linux's order).
  - `struct SourceListener`:
    - `fn connect_all(name: &str, sink: SourceSink) -> Result<SourceListener, BackendError>`;
    - `fn connect_own_only(..)`, which is `Err(Unavailable(VIRTUAL_NOT_ON_WINDOWS))`;
    - `fn reconnect(&mut self) -> usize`, `fn reconnect_keeping(&mut self, keep: bool) -> Rematch`, `fn sources(&self) -> &[MidiPortInfo]`, `fn keys(&self) -> Vec<SourceKey>` and `fn dropped(&self) -> u64`;
    - inputs open with `CALLBACK_THREAD` to its `"vizdaw-midi-in"` thread, whose message loop handles `MM_MIM_DATA` / `MM_MIM_LONGDATA` and adds buffers back;
    - keys come from `core_engine::input::source_keys`, by name, because WinMM device numbers shift on unplug.
  - `const VIRTUAL_NOT_ON_WINDOWS: &str = "virtual MIDI ports are not available on Windows yet";`

- [ ] **Step 1: Write the failing tests.**
  ```rust
  #[test] fn numbered_duplicates_keep_their_own_name_and_share_the_short() {
      assert_eq!(port_info("2- Keys"), MidiPortInfo { name: "2- Keys".into(), short: "Keys".into(), unique_id: None });
      assert_eq!(strip_number("2-Keys"), "2-Keys");
  }
  #[test] fn a_name_cut_inside_a_surrogate_pair_stays_valid() {
      let mut u: Vec<u16> = "ab🎹".encode_utf16().collect(); u.pop(); u.push(0);
      assert_eq!(from_wide(&u), "ab");
  }
  #[test] fn a_long_saved_name_finds_its_winmm_port() {            // core-engine
      let saved = "Controller Keyboard 88 DAW Port Main";              // 36 chars, saved on a Mac
      assert_eq!(winmm_name(saved), "Controller Keyboard 88 DAW Port"); // 31
      let one = [p("Controller Keyboard 88 DAW Port", "Controller Keyboard 88 DAW Port")]; // (name, short)
      let two = [p("2- Controller Keyboard 88 DAW P", "Controller Keyboard 88 DAW P")];    // 31 with the number
      assert_eq!(match_port_on(saved, &one, false), PortMatch::Missing);  // Mac and Linux: unchanged
      assert_eq!(match_port_on(saved, &one, true), PortMatch::Short(0));
      assert_eq!(match_port_on(saved, &two, true), PortMatch::Short(0));
      assert_eq!(match_port_on("Controller Keyboard 61", &two, true), PortMatch::Missing);
  }
  #[test] fn due_messages_leave_in_order_and_later_ones_wait() { /* push at 10, 20, 30 ns; drain(20, fake)
      sends 2 in order; drain(30) sends the third */ }
  #[test] fn a_sysex_is_all_or_none() { /* a ring with room for 2 pieces refuses a 20-byte SysEx, then takes a
      note; drain sends only the note */ }
  #[test] fn a_destination_that_fails_drops_and_the_lane_moves_on() { /* fake wire refuses everything:
      drain returns 0, dropped() == 3, the ring is empty, the next push succeeds */ }
  #[test] fn short_messages_unpack_by_status() {
      assert_eq!(unpack_short(0x0040_3C90), Some(([0x90, 0x3C, 0x40], 3)));
      assert_eq!(unpack_short(0x0000_05C0).map(|m| m.1), Some(2));
      assert_eq!(unpack_short(0x0000_00F8).map(|m| m.1), Some(1));
      assert_eq!(unpack_short(0x0000_0040), None);
      assert_eq!(stamp_ns(1_000, 2, 10_000_000), 2_001_000);
      assert_eq!(stamp_ns(1_000, 50, 10_000_000), 10_000_000);
  }
  #[test] fn sysex_longer_than_the_limit_is_dropped_and_counted() { /* … */ }
  // winmm_hosted.rs (no ports on hosted runners; with ports on the lab PC)
  #[test] fn the_lists_answer_and_the_virtual_source_says_why() { /* list_sources() and list_destinations()
      return; MidiSystem::new("VizDAW test")?.open_virtual_source("x") is Err(Unavailable(VIRTUAL_NOT_ON_WINDOWS)) */ }
  #[test] fn a_listener_starts_and_stops_with_no_ports() { /* connect_all, reconnect() == 0 when none, drop joins */ }
  #[test] fn a_returning_source_keeps_its_key() { /* with a fake port list in `source_keys` order: the source
      named "Keys" gone and back as "2- Keys" next to a new "Keys" keeps its old key under keep = true */ }
  ```
  `midi_send_rt.rs` arms the counting allocator around 1 000 `LaneIn::send` calls, some of them SysEx. Expected: no allocation.
- [ ] **Step 2:** Run `cargo test -p platform-windows -p core-engine`. Expected: it fails to compile.
- [ ] **Step 3: Implement** the files above.
  - **Output:** `midiOutOpen(CALLBACK_NULL)`. A short message goes through `midiOutShortMsg`; a SysEx through `midiOutPrepareHeader` and `midiOutLongMsg`, then `MHDR_DONE` is polled before the header is unprepared, all on the sender thread.
  - **Input:** `midiInOpen(CALLBACK_THREAD)`, four prepared 64 KB buffers each, then `midiInStart`. The start time for `stamp_ns` is `now_ns()` right after the start.
- [ ] **Step 4: Verify.**
  - On the Mac: `cargo test -p platform-windows -p core-engine` passes.
  - Windows clippy of both is clean.
  - The `windows` job runs `winmm_hosted`, and the rt-check step gains `cargo test -p platform-windows --test midi_send_rt`.
- [ ] **Step 5: Commit** with the message `feat(platform-windows): MIDI in and out through WinMM; WinMM port names in port matching`.

### Task 9: Sinks, and the SoundFont beside the program

**Files:**
- Create: `crates/platform-windows/src/sinks.rs` (`#[cfg(windows)]`). Modify: `crates/platform-windows/Cargo.toml` (add `core-synth`).
- Modify: `crates/core-synth/src/font.rs:36` (`font_path_from`).
- Modify: `.github/workflows/ci.yml`. The `windows` job gets a "SoundFont tests" step: `bash scripts/fetch-soundfont.sh`, then `cargo test -p core-synth --test gm_font` and `cargo test -p platform-windows --lib sinks`, with `VIZDAW_SOUNDFONT` and `VIZDAW_REQUIRE_SOUNDFONT=1` as in the Linux step.
- Modify: `scripts/fetch-soundfont.sh`, only if Git Bash on `windows-latest` lacks a tool it uses. Its header then says "macOS, Linux and Git Bash on Windows".
- Test: `crates/core-synth/src/font.rs` (its tests), and `crates/platform-windows/src/sinks.rs`.

**Interfaces:**
- Produces:
  - `platform_windows::sinks::WindowsSinks`: `new()`, `impl SinkFactory`, and the shape of `LinuxSinks`. `MidiVirtualSource` is `Err(BackendError::Unavailable(VIRTUAL_NOT_ON_WINDOWS.into()))`.
  - `core_synth::font::font_path_from(env, exe)`, unchanged for a `bin/` layout. On Windows only, it also accepts `<exe folder>\sounds\FluidR3_GM.sf2`, after the variable and before giving up.
  - `const SOUNDS_DIR: &str = "sounds";`

- [ ] **Step 1: Write the failing tests.**
  ```rust
  #[test] fn the_font_beside_a_windows_exe_is_found_on_windows_only() {
      let dir = tempfile::tempdir().unwrap();
      let font = dir.path().join("sounds").join(FONT_FILE);
      std::fs::create_dir_all(font.parent().unwrap()).unwrap(); std::fs::write(&font, b"x").unwrap();
      let exe = dir.path().join("VizDAW.exe");
      let found = font_path_from(None, Some(&exe));
      if cfg!(windows) { assert_eq!(found, Some(font)); } else { assert_eq!(found, None); }
  }
  // platform-windows/src/sinks.rs: the Linux test `the_builtin_synth_is_the_soundfont_player`, with WindowsSinks, plus
  #[test] fn the_virtual_source_is_not_available_on_windows() { /* make(.., &TargetKind::MidiVirtualSource, ..)
      is Err(Unavailable(VIRTUAL_NOT_ON_WINDOWS)) */ }
  ```
- [ ] **Step 2:** Run `cargo test -p core-synth`. Expected: on the Mac it passes (the `None` branch); on Windows it fails until Step 3.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Verify.**
  - On the Mac: `cargo test -p core-synth -p platform-windows` passes.
  - The `windows` job's SoundFont step passes with the font required.
- [ ] **Step 5: Commit** with the message `feat: Windows sinks; the Built-in Synth's font beside the program on Windows`.

### Task 10: core-ffi and vizdaw-play use the Windows platform

**Files:**
- Modify: `crates/core-ffi/src/platform.rs`. Add Windows arms: `pub use platform_windows::{hal, midi, permission, rt, sinks};`, `LiveBackend = hal::WasapiBackend`, `LivePlatform = platform_windows::rt::WindowsRtPlatform`, and `LiveSinks = platform_windows::sinks::WindowsSinks`.
- Modify: `crates/core-ffi/src/{host.rs, input.rs, clock.rs, surfaces.rs, surfaces/ports.rs}`.
  - Every `any(target_os = "macos", target_os = "linux")` becomes `any(target_os = "macos", target_os = "linux", windows)`.
  - Every `all(target_os = "linux", not(feature = "test-hooks"))` gains a Windows twin.
  - Delete the Windows arms that answer `AUDIO_NOT_ON_WINDOWS` or `MIDI_NOT_ON_WINDOWS`, and the two constants (`host.rs:1446-1461`, `:510`, `:2232`; `input.rs:118`).
  - The `not(any(macos, linux, windows))` arms keep today's "not available on this platform" text.
- Modify: `crates/core-ffi/tests/{input_thread.rs, synth_sinks.rs, plugins.rs:259, record.rs:712}`, `crates/core-ffi/src/host.rs:4359` (`mod tests`) and `crates/core-ffi/src/clock.rs:47`. Widen each `cfg` to include Windows.
- Modify: `crates/vizdaw-app/src/lane_inputs.rs:85,995-1004` and `crates/vizdaw-app/src/session.rs:1617`.
- Modify: `crates/vizdaw-play/{Cargo.toml, src/platform.rs, src/main.rs, src/signal.rs}`, plus `crates/platform-windows/src/console.rs`.
- Modify: the `windows` CI job's "SoundFont tests" step, adding `cargo test -p core-ffi --test synth_sinks`.

**Interfaces:**
- Consumes: Tasks 6–9's modules, under the names `platform.rs` aliases.
- Produces:
  - `platform_windows::console::install_ctrl_c(flag: &'static AtomicBool)`: `SetConsoleCtrlHandler`, setting `flag` on Ctrl+C or Ctrl+Break.
  - `vizdaw-play --list` prints `MIDI sources:` after the destinations, on every system. The runbook reads the real port names this way.

- [ ] **Step 1: Write the failing tests.**
  ```rust
  // core-ffi/src/clock.rs: the Windows twin of the_clock_is_the_audio_clock
  #[cfg(windows)] #[test] fn the_clock_is_the_qpc_clock() { /* super::now_ns() lies between two
      platform_windows::clock::now_ns() reads, also on the first call */ }
  // core-ffi/src/host.rs, replacing the AUDIO_NOT_ON_WINDOWS test at :4555
  #[cfg(windows)] #[test] fn a_windows_live_host_without_a_device_says_why() { /* when hal::unavailable() is Some(why),
      the live host's message contains why and "VIZDAW_AUDIO=offline"; when None, it opens */ }
  // vizdaw-app/src/lane_inputs.rs: the_empty_midi_list_keeps_its_words_where_there_is_midi runs on Windows;
  // the_empty_midi_list_says_midi_is_not_available_on_windows is deleted.
  ```
  `the_live_engine_uses_the_default_worker_count` gets `cfg_attr(windows, ignore = "needs an audio output device; the lab PC runs it with --ignored")`. So does each `host.rs` `mod tests` test that opens a device.
- [ ] **Step 2: Widen the arms,** and delete the "not available on Windows" arms.
  - Push. Expected: the Windows job's core-ffi build finds no missing name.
  - If one is missing, add it to `platform-windows` with the Linux signature.
- [ ] **Step 3: vizdaw-play.**
  - `platform.rs` and `main.rs` get the same Windows arms.
  - `--list` prints `MIDI sources:` (from `platform::midi::list_sources()`) after the destinations, on every system.
  - `signal.rs` installs `install_ctrl_c` on Windows.
  - The `not(any(...))` arm keeps its text.
- [ ] **Step 4: Verify.**
  - On the Mac: `cargo test -p core-ffi -p vizdaw-app -p vizdaw-play` passes, with no test newly skipped (compare the ignored counts before and after).
  - `cargo clippy --target x86_64-pc-windows-msvc --all-targets -p core-ffi -p vizdaw-app -p vizdaw-play -p platform-windows -- -D warnings` is clean.
  - The `windows` job runs `input_thread`, `synth_sinks`, the `record` microphone test and `host::tests`.
  - Linux CI is green, with its steps unchanged.
- [ ] **Step 5: Gaps doc.**
  - **Done:**
    - `input_thread.rs`, `synth_sinks.rs`, `a_refused_microphone_is_why_record_refuses`, `host.rs mod tests`, and `the_clock_is_the_audio_clock` (twin: `the_clock_is_the_qpc_clock`);
    - `the_empty_midi_list_keeps_its_words_where_there_is_midi`;
    - the "Live audio" and "MIDI in and out" rows;
    - "vizdaw-play live playback…": it now plays on Windows.
  - **Rewritten:** `the_live_engine_uses_the_default_worker_count` becomes "Skipped on hosted CI (no device); lab PC runs it". The same goes for any host test ignored in Step 1.
  - **Added:** "Virtual MIDI ports and live MIDI 2.0: not available on Windows yet". These are fixed by Windows MIDI Services, with the MIDI-CI work.
- [ ] **Step 6: Commit** with the message `feat(core-ffi): live audio and MIDI on Windows through platform-windows; vizdaw-play plays on Windows`.

### Task 11: Plug-in editors in core-host: HWND views and Win32 CLAP GUIs

**Files:**
- Modify: `crates/core-host/src/vst3/editor.rs:68-78`. `platform_type()` gives `kPlatformTypeHWND` on Windows. Set the content scale before `attached` on Windows as on Linux, with sizes in pixels.
- Modify: `crates/core-host/src/clap/ffi.rs:110-118`. Add a Windows arm: `Window::from_win32_hwnd(parent)`.
- Modify: `crates/core-host/src/clap/instance.rs:462` (`editor_api` answers `WIN32` on Windows; the scale goes before the parent, as on X11) and `crates/core-host/src/instance.rs:82-84` (the `ParentView::new` safety text gains "an `HWND` on Windows").
- Modify: `crates/test-plugins/src/editor.rs:75` (`supported` also accepts `WIN32`), and `crates/test-plugins/src/vst3_view.rs:67-72,417-423` (`native_type` is HWND on Windows; `vst3_platform::HWND: u64 = 4`).
- Modify: `crates/core-host/tests/clap_editor.rs` (the 9 ignored tests) and `crates/core-host/tests/vst3_editor.rs` (the 15 ignored tests; widen `the_editor_opens_at_its_size_in_points_with_the_scale_before_attached_on_linux_only` to Linux and Windows, and rename it `…_on_linux_and_windows`).
- Test: also `crates/core-host/tests/clap_host.rs` (its posix-fd assertion) and `crates/core-host/tests/run_loop_timers.rs` (new).

**Interfaces:**
- Produces: `core_host::editor_platform() -> &'static str`, which is `"cocoa"`, `"x11"`, `"win32"`, or `""` elsewhere. Task 12's trace line and tests use it.
- Unit rule: `PluginEditor` sizes stay in points everywhere. On Windows, as on Linux, the plug-in works in physical pixels at the window's scale.

- [ ] **Step 1: Remove the `cfg_attr(windows, ignore)`** from the 24 editor tests. Make the tests' `api_scale`/`px` helpers treat Windows as X11.
  - The headless test editor never touches its parent, so the tests run on hosted CI.
- [ ] **Step 2: Write the new tests.**
  ```rust
  // clap_host.rs: replaces the vacuous Windows assertion
  #[cfg(windows)] #[test] fn windows_hosts_offer_no_posix_fd_extension() { /* the timer kind asks for
      clap.posix-fd-support and gets null; clap.timer-support is non-null */ }
  // run_loop_timers.rs (every system)
  #[test] fn a_clap_timer_fires_from_run_loop_pump() { /* the timer test plug-in registers 10 ms; after 50 ms of
      run_loop_pump() every 5 ms its readout counts >= 3 ticks; unregister stops them */ }
  ```
- [ ] **Step 3:** Push. Expected: on Windows, the editor tests fail with "the editor does not embed in this platform's windows".
- [ ] **Step 4: Implement** the arms above.
- [ ] **Step 5: Verify.**
  - On the Mac: `cargo test -p core-host -p test-plugins` passes. The Mac and Linux editor tests are unchanged except the one widened `cfg`.
  - `cargo clippy --target x86_64-pc-windows-msvc --all-targets -p core-host -p test-plugins -- -D warnings` is clean.
  - The `windows` job runs all 24 tests and the 2 new ones.
- [ ] **Step 6: Gaps doc.**
  - **Done:** rows 70–93 (`clap_editor.rs`, `vst3_editor.rs`), and "`clap_host`'s no POSIX fd assertion is vacuous" (test `windows_hosts_offer_no_posix_fd_extension`).
  - **"None: the Unix fd run loop; Windows has timers only, tested by `a_clap_timer_fires_from_run_loop_pump`":** `core-ffi/src/editor.rs mod tests`, `core-host/tests/run_loop.rs`, `run_loop.rs:561,585,602`, and `vst3/editor.rs mod run_loop_side` (`IRunLoop` is a Linux-only VST3 interface).
- [ ] **Step 7: Commit** with the message `feat(core-host): VST3 HWND views and CLAP win32 GUIs; the editor tests run on Windows`.

### Task 12: The editor container in the app, and the test plug-in's real Win32 editor

**Files:**
- Modify: `crates/platform-windows/src/window.rs`, adding the container functions below.
- Create: `crates/vizdaw-gpui/src/plugin_windows/windows.rs`. Modify: `plugin_windows/mod.rs:60-76`, so that `windows` is the platform module on Windows and `other` stays for the rest.
- Create: `crates/test-plugins/src/gui_win32.rs`. Modify: `crates/test-plugins/src/{lib.rs, editor.rs, vst3_view.rs}` (the GUI kind's Windows arms, and `vst3_view_flags::WIN32: u32 = 32`) and `crates/test-plugins/Cargo.toml` (`windows-sys` 0.61 under `cfg(windows)`, with `Win32_Foundation`, `Win32_UI_WindowsAndMessaging`, `Win32_Graphics_Gdi` and `Win32_System_LibraryLoader`).
- Modify: `crates/core-ffi/tests/editors.rs:79` and `crates/core-ffi/tests/editors_main.rs:21` (remove the Windows ignores).
- Test: `crates/platform-windows/tests/window.rs` (`#![cfg(windows)]`) and `crates/core-host/tests/gui_windows.rs` (`#![cfg(windows)]`).

**Interfaces:**
- Produces, in `platform_windows::window`. An `HWND` is passed as `isize`.
  - `fn create_container(parent: isize, x: i32, y: i32, w: i32, h: i32) -> io::Result<isize>`. The container is hidden, `WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS`, of a class registered once (`"VizDAWEditorHost"`).
  - `fn show_container(hwnd: isize, x: i32, y: i32, w: i32, h: i32) -> io::Result<()>`
  - `fn hide_container(hwnd: isize) -> io::Result<()>`
  - `fn park_container(hwnd: isize) -> io::Result<()>`: hidden, reparented to `HWND_MESSAGE`.
  - `fn destroy_container(hwnd: isize) -> io::Result<()>`
  - `fn set_resizable(top: isize, resizable: bool) -> io::Result<()>`: toggles `WS_THICKFRAME | WS_MAXIMIZEBOX`.
  - `fn set_owner(top: isize, owner: isize) -> io::Result<()>`: `GWLP_HWNDPARENT`.
  - `fn child_count(parent: isize) -> usize`: direct children, for tests.
- Produces: `vizdaw_gpui::plugin_windows::windows::EditorHost` with the method set of `linux.rs`'s `EditorHost`:
  - `create`, `parent`, `native_view` (`None`), `focus_facts`, `describe_view`, `show`, `hide`, `park`, `destroy` and `give_keyboard`, plus `Parked::destroy`;
  - the free functions `set_resizable`, `window_id`, `set_transient_for`, `watch_app_focus`, `note_window` and `forget_window`.
  - The GPUI window's `HWND` comes from `raw_window_handle::RawWindowHandle::Win32(h).hwnd`. Sizes are device pixels, as on Linux (`px(points, scale)`).
- Produces, in `test-plugins`: `pub fn win32_test_parent() -> isize` (a hidden top-level window), under `cfg(windows)`, for host tests.

- [ ] **Step 1: Write the failing tests.**
  ```rust
  // platform-windows/tests/window.rs
  #[test] fn a_container_lives_under_its_parent_and_goes() { /* parent = hidden top-level window;
      c = create_container(parent, 0, 40, 300, 200)?; child_count(parent) == 1; IsWindowVisible(c) false;
      show_container → visible at (0, 40) client coords; hide → not visible; park_container → child_count(parent) == 0;
      destroy_container(c) is Ok and IsWindow(c) false */ }
  // core-host/tests/gui_windows.rs
  #[test] fn the_clap_gui_kind_draws_a_child_window_under_the_parent() { /* open the GUI kind's editor on
      win32_test_parent(): child_count(parent) == 1 after open, after 100 ms of run_loop_pump its paint count > 0
      (it animates on a WM_TIMER), 0 children after close */ }
  #[test] fn the_vst3_gui_view_draws_a_child_window_under_the_parent() { /* the same with vst3_view_flags::WIN32 */ }
  ```
- [ ] **Step 2:** Push. Expected: on Windows they fail to compile.
- [ ] **Step 3: Implement.**
  - **`gui_win32.rs`:** a child window that fills itself with a colour whose hue turns on a 30 ms `WM_TIMER`, and inverts on `WM_LBUTTONDOWN`. It counts paints and clicks into the plug-in's readouts. It is destroyed in the editor's `destroy`.
  - **`windows.rs` (the app):** each method calls the `window` function of the same name. `give_keyboard` calls `SetFocus` on the container's first child and returns `true`.
- [ ] **Step 4: Verify.**
  - `cargo clippy --target x86_64-pc-windows-msvc --all-targets -p platform-windows -p test-plugins -p core-host -p core-ffi -- -D warnings` on the Mac is clean.
  - The `windows` job runs the three new tests, `editors.rs`'s `a_clap_editor_opens_only_on_the_main_thread` and `editors_main`.
  - Mac and Linux CI are green; `plugin_windows::x11` and the macOS host are untouched.
- [ ] **Step 5: Gaps doc.** Mark Done: rows 62–63 (`editors.rs`, `editors_main`), and "Plug-in editor windows" (its tests are named in this task and Task 11).
- [ ] **Step 6: Commit** with the message `feat(vizdaw-gpui): plug-in editors embed in a Win32 container; the test plug-in draws a real Win32 editor`.

### Task 13: The download, the runbook, the manual checks and the gaps doc

**Files:**
- Modify: `.github/workflows/ci.yml` (the `windows` job's build and upload steps).
- Create: `scripts/windows-dist.sh`.
- Modify: `docs/testing/windows-lab-pc.md`, `docs/testing/manual-checks.md`, `docs/windows-gaps.md` and `docs/feature-backlog.md`.

**Interfaces:**
- Produces:
  - The artifact `vizdaw-windows-x64` (14 days). It is one folder `VizDAW\` holding:
    - `VizDAW.exe`, renamed from `vizdaw-gpui.exe`;
    - `vizdaw-scan.exe`, `vizdaw-mcp.exe`, `vizctl.exe` and `vizdaw-play.exe`;
    - `sounds\FluidR3_GM.sf2`;
    - `licences\FluidR3_GM-COPYING.txt` and `licences\FluidR3_GM-SOURCE.txt`, both from `fetch-soundfont.sh`;
    - `README.txt`, saying how to run the app, and that settings live in `%APPDATA%\VizDAW` and caches in `%LOCALAPPDATA%\VizDAW`.
  - `scripts/windows-dist.sh <out-folder>`. It builds nothing: it copies from `target/release` and `target/soundfont/out`, and fails naming any file that is missing.

- [ ] **Step 1: CI.** After the tests, in the `windows` job:
  - `cargo build --release -p vizdaw-gpui -p vizdaw-scan -p vizdaw-mcp -p vizctl -p vizdaw-play`;
  - `bash scripts/windows-dist.sh dist/VizDAW`;
  - a smoke check, `[[ "$(dist/VizDAW/VizDAW.exe --version)" == VizDAW* ]]`;
  - `dist/VizDAW/vizdaw-play.exe --offline` on the demo fixture, as the Linux job's play check does. That run proves the Built-in Synth finds `sounds\` beside the program with no variable set.
  - Upload with `actions/upload-artifact@v4` (`if-no-files-found: error`).
  - Run this on pull requests and pushes alike.
- [ ] **Step 2: The runbook.** Add a section, "Step 2: the app".
  - **Getting the download:** `gh run download <run> -n vizdaw-windows-x64` on the Mac, then `scp -r` into the build folder. Run it from there, never from a synced folder.
  - **The lab-only tests:**
    - `VIZDAW_LIVE_WASAPI=1 cargo test -p platform-windows --test wasapi_live -- --nocapture`;
    - every test ignored with "the lab PC runs it with --ignored", by name.
    - Both open the default device in shared mode and change no setting.
  - **Real port names:** `VizDAW\vizdaw-play.exe --list <any song>`. Paste its MIDI lines into the runbook's port table, so the matching can be fixed if a name differs.
  - **A hardware table:** for each W check and each copied check, what it needs plugged in, generically ("a USB MIDI keyboard", "the controller keyboard with a DAW port", "headphones in the onboard jack", "a USB audio interface"). The owner picks what to move to the lab PC.
  - **Rules:**
    - Never change the PC's audio or MIDI settings or its privacy switches. A check that would need that is the owner's to run, or is skipped.
    - No IP address and no user name in this file.
- [ ] **Step 3: The manual checks.**
  - Add a section "## Windows (lab PC)", with the columns `| # | What to do | What should happen | Status |`. Below its title, one line on getting the build (the download, per the runbook).
  - Copy, as rows `Wn` whose text starts "As Ln:" / "As Mn:", every macOS or Linux check that applies on Windows. That means L1–L8, L9–L17 (plug-in editors; L9 reads "in the Windows session"), M17, M58, M59, and the others that need sound or MIDI.
  - Add the Windows-only checks:
    - **W1:** headphones into the onboard jack while playing on the default device. Playback moves to them and goes on.
    - **W2:** a USB audio device unplugged and plugged back in. A message, then it plays again after reopening.
    - **W3:** a 44.1 kHz song on the lab PC's device. It plays at the right pitch, and Windows' sound settings are unchanged.
    - **W4:** record a take with the microphone setting as it is. It records, or it refuses with the privacy message.
    - **W5:** record from a USB MIDI keyboard.
    - **W6:** plug a MIDI device in while the app is open. It appears in the input and destination lists without a restart.
    - **W7:** the controller surface on its real ports.
    - **W8:** the Built-in Synth sounds as on Linux.
    - **W9:** an external MIDI destination plays.
    - **W10:** bounce a song named `CON`. The file is `CON-….wav`, and it plays.
  - Under the section's title, add one line: "Checks not listed here don't apply on Windows yet: virtual MIDI ports, live MIDI 2.0, the installer."
- [ ] **Step 4: The gaps doc.**
  - Retitle it "Windows gaps (after Windows step 2)", and point it at this plan.
  - Re-run the listing commands at its top, and reconcile: every row tagged *Approach B*, *Audio/MIDI* or *Editors* reads **Done** (with its test) or names its later step and reason.
  - The moved ones:
    - the `install_multiq` rows → Installer;
    - screenshots → a later Windows UI slice;
    - virtual ports and MIDI 2.0 → MIDI Services / MIDI-CI;
    - the vizctl e2e folder modes → Tests (with approach B).
  - Add one row per known limit found in Tasks 1–12.
- [ ] **Step 5: The feature backlog.** One row each:
  - Windows screenshots;
  - virtual MIDI ports and live MIDI 2.0 on Windows (Windows MIDI Services);
  - low-latency WASAPI when converting (`IAudioClient3` needs the mix rate);
  - a brand `.ico` in the release build.
- [ ] **Step 6: Verify.**
  - The slice PR into `next-27.2` shows `windows-latest`, `macos-26`, `ubuntu-latest` and `app (macOS)` green.
  - The artifact downloads and holds every file above.
  - `git diff next-27.2 -- '.github/workflows/ci.yml'` touches only the `windows` job.
  - `grep -rn 'not available on Windows yet' crates` matches the gaps table.
- [ ] **Step 7: Commit** with the message `ci: the Windows download (app, helpers, SoundFont); docs: lab PC step 2, Windows manual checks, gaps after step 2`.

---

## Self-review notes (kept for the reviewer)

- **Spec coverage:**

  | Spec item | Task |
  |---|---|
  | `vizdaw-gpui` builds, clippies and tests on CI | 1 |
  | The download | 13 |
  | Opens, edits, saves, imports, exports and bounces | 1 (tests), 4 (names), 13 (W/L checks) |
  | WASAPI: lists, follow the default, loss, buffer, input channels, recording | 5, 7, 10 |
  | WinMM: lists, hot-plug, surfaces, Built-in Synth, external destinations | 8, 9, 10 |
  | Editors for both formats | 11, 12 |
  | Reserved names | 4 |
  | Gaps rows | every task; 13 |
  | Windows column | 13 |
  | Clock | 6 |
  | MMCSS | 6 |
  | Microphone | 6 |
  | Main-thread mark, Known Folders, fonts, icon and manifest, GPUI dialogs | 2 (the dialogs are already the non-macOS arm, `file_panels/mod.rs:468`) |
  | CI also tests `vizdaw-scan` | 1 |
  | `install_multiq` moved | 3 |
  | Surfaces' port matching | 8 |
  | Never change the lab PC | constraints, 13 |
- **Types used across tasks:**
  - `Render` (5 → 7);
  - `Devices`, `Notice`, `Following`, `event_for`, `stream_plan`, `stream_flags`, `Periods`, `Client`, `render_period`, `InputFifo`, `Period` (5 → 7);
  - `now_ns`, `hns_to_ns`, `promote_current_thread` (6 → 7, 8, 10);
  - `VIRTUAL_NOT_ON_WINDOWS` (8 → 9, 10);
  - `WasapiBackend`, `WindowsRtPlatform`, `WindowsSinks` (7, 6, 9 → 10);
  - `window::{show_error, create_container, …}` (2, 12);
  - `win32_test_parent` (12).
