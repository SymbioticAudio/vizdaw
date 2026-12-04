# 27.1.0 Slice 10r: Untitled Recordings and the Last Parity Leftovers Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A recording made in an untitled project survives a crash and the user is told where it is, and the last Swift behaviours without a slice come back.

**Architecture:**
- **Recordings (Tasks 1–2).** The core call that moved them to the Trash is replaced by one that moves them to `<support folder>/Recovered Recordings/Untitled[ n]/`. `vizdaw-gpui` calls it once at launch, off the UI thread, through `CoreCalls`.
- **Surfaces (Task 3)** is core only. **Block drags (Task 4)** copy the handle drags' rule: touch only the gesture you opened.
- **MIDI FX (Tasks 6, 9, 10).** The model (drafts, updates, reorder) and the settings' numbers are in `vizdaw-app`. A new `midi_fx/settings.rs` in `vizdaw-gpui` draws the popover.
- **The left strip's destination menu (Task 11)** uses the track header's rows and pick (`track_routing`).

**Tech Stack:** Rust 2024; GPUI at the slice 1 pin. `libc` is already in `core-ffi`. No new dependency; `Cargo.lock` doesn't change.

**Spec:** the Swift app at tag `swift-parity-baseline`. Read it with `git show "swift-parity-baseline:<path>"`, quoted (zsh reads `:a` as a modifier). `S/` = `app/Sources/VizDAW/`, `M/` = `app/Sources/VizDAWAppModel/`, `E/` = `app/Sources/VizDAWEditors/`, `T/` = `app/Tests/VizDAWAppModelTests/`.
- Untitled recordings: `M/DocumentStore.swift:614-628`, `S/VizDAWApp.swift:306, 516-523`, `T/RecordModelTests.swift:159-174`.
- MIDI FX: `S/InputFxSettings.swift` (all), `M/InputFxModel.swift`, `S/StripMidiFx.swift:90-150`, `T/InputFxModelTests.swift`, `T/MidiFxSectionTests.swift:120-150`.
- The left strip's menu: `S/MidiStripCells.swift:65-122`, `M/MidiStrip.swift:234-239`, `T/MidiStripTests.swift:325-345`.
- Sequences: `M/ViewCommands.swift:180-188` (`endPaneEdits`), `S/SequenceSidebar.swift:15`; List: `E/ListEditorView.swift:443-460`, `M/ListEditorModel.swift:276-284`.
- README steps: `app/README.md` at the tag, 238–246 (MIDI FX, MIDI strips), 28–32 (sequences), 135 (crash recovery).
- Backlog rows (`docs/feature-backlog.md`, by name): "Recordings an untitled project lost in a crash", "The MIDI FX per-effect settings in GPUI", "The Sequences pane: Not in this slice", "GPUI slice 10n: review leftovers", "GPUI slice 10q: review leftovers" (the held Escape), "Learned commands with no surface may get no MIDI after a launch".

## What was checked in the code

1. **The core call was never safe enough to just wire up.** `trash_orphaned_untitled` (`core-ffi/src/record.rs:1193`) moves recordings of dead untitled projects to the Trash:
   - **Who is dead:** packages are `<pid>-<n>.vizdaw`. Its own pid and every live pid (`kill(pid, 0)`, `core-media/src/record.rs:830`) are skipped, so a project open here or in a second VizDAW is never touched. A pid reused by another program only delays the rescue. This rule stays.
   - **Finished takes count too:** the recording mark stays in a finished file (`caf.rs:202, 433`), so all takes of the lost song are found, not just the one being written.
   - **macOS:** the Trash can be emptied, also by the system after 30 days. The alert showed once. **Swift's behaviour could lose a recording.**
   - **Linux:** there is no Trash (`retention.rs:269-272`). Every move fails, the files stay in the temp folder, and Swift's title "Recordings Moved to the Trash" would be false at each launch.
   - **The backlog's "Nothing is lost: the files stay on disk" is wrong in time.** The files are in `$TMPDIR` (`/tmp` on Linux). macOS cleans old temp files, and `/tmp` is often memory or cleaned at boot.
   - **Two VizDAWs launched together** would both move the same files. `move_to` (`retention.rs:224`) checks `exists()` and then renames, which can replace a file.
   - **On Linux, a clean close without saving leaves its recordings** in the temp folder (`session.rs:4297-4326`, "left in …"), because the Trash refuses. A launch rescue must not bring back what the user chose to discard.
   - **Shared `/tmp`:** another user's `VizDAW-untitled` packages can be there.
   - **Tests and e2e:** unit tests use `vizdaw-test-scratch-<pid>` (`media.rs:150`), GPUI tests `FakeCore`, and `vizctl launch` sets `VIZDAW_SCRATCH_DIR` and `HOME` inside the temp home (`vizctl/src/launch.rs:307-319`). The core's `support_dir()` goes by `HOME` in the GPUI app (nothing calls `set_support_dir`), so the e2e's rescue stays in its home.
2. **Held Escape:** the canvases and `DocumentWindow::key_down` ignore `KeyDownEvent::is_held`. GPUI reports repeats on macOS and native Wayland only: its X11 client always says `is_held: false` (`gpui_linux/src/linux/x11/client.rs:1205`). Linux runs under XWayland. So Task 4's guard is what removes the harm on Linux.
3. **Block drags have no serial** (`vizdaw-app/src/document/block_drag.rs`): Move, End and Cancel act on whatever gesture is open. `DocumentModel::select` (`document.rs:694`) does not end a drag either, so after a sequence switch the target row is looked up in the other sequence's tracks.
4. **Learned commands:** confirmed by reading. `load_from` refreshes only with units (`surfaces.rs:1025`) and `service` returns with none (`:1240`). Only `CoreMidiPorts` feeds the queue (`surfaces/ports.rs:240`), so with no surface nothing listens until a learn starts. The same holds for learned controls. On Linux the transport is `NoPorts` until H3: nothing to fix there.
5. **Escape and the strips' menus:** confirmed. `MixerView::escape` (`mixer_view.rs:745`) closes only the input, instrument and bar menus and the browser. The MIDI FX popover stays too.
6. **The Mixer window already takes keyboard slots:** it shares `DocumentWindow::root` (`shell.rs:2353, 2515`). The backlog row is wrong there. Only plug-in windows don't, and they take no document key at all.
7. **Swift's sidebar had a single selection** (`S/SequenceSidebar.swift:15`), so "moving several rows in one drag" was never possible.

## Global Constraints

- **The Swift app is retired:** match its behaviour, keep no compatibility. Its sources in `app/` aren't built. Use its exact strings. The UI says "track", never "lane". GPUI tests press `secondary-` keys.
- **No vendor, DAW or plug-in brand names** in code, UI text, docs, commits or reports. The list is in slice 10q's plan, Global Constraints. Licence notices are exempt.
- **Everything works on Linux** (X11 and XWayland). Linux CI runs the GPUI tests and the e2e offline in a 1152×720 window.
- **Every cargo command runs under a process-group alarm**, with `export PATH="$HOME/.cargo/bin:$PATH"` (macOS has no `timeout`), `fmt` and `clippy` too:
  ```
  CARGO_BUILD_JOBS=4 perl -e '$t=shift;$p=fork;if(!$p){setpgrp(0,0);exec @ARGV}$SIG{ALRM}=sub{kill 9,-$p;exit 142};alarm $t;waitpid($p,0);exit($?>>8)' 3000 cargo test -p vizdaw-app
  ```
  1500 seconds for one test target or `cargo fmt`; 3000 for a crate's full tests, the workspace clippy, and the e2e. Exit 142 is a hang to diagnose, never a pass. Leave nothing running, and never kill a process you did not start. Run every suite in the foreground.
- **Write the failing test first** and see it fail for the stated reason.
- **Before every commit**, under the alarm: `cargo fmt --all -- --check` (CI stops there); `cargo clippy --workspace --all-targets -- -D warnings`; the tests the task names. No `#[allow(dead_code)]` and no unused item waiting for a later task.
- **e2e on the Mac:** `cargo build -p vizdaw-gpui -p vizdaw-scan`, then `VIZDAW_E2E_APP=target/debug/vizdaw-gpui VIZDAW_AUDIO=offline cargo test -p vizctl --test e2e_gpui -- --ignored --exact <name>`. New e2e go at the end of `crates/vizctl/tests/e2e_gpui.rs`. Wait on conditions, never sleep.
- **Safety:** tests use `temp_home()` and never the real home, Trash or `$TMPDIR/VizDAW-untitled`. No GUI or screen tools. Never commit `.DS_Store`, `.superpowers/`, generated FFI files, `target/` or brand assets. Don't push.
- **Never unlink a recording** that has not been saved and synced somewhere else first.
- **No per-frame writes or session reads.** Render reads cached rows only.
- **Theme tokens only:** `no_source_file_keeps_a_colour_literal` stays green.
- **Disk:** under 20 GB free (`df -h .`), `cargo clean -p vizdaw-gpui -p vizdaw-app` first.
- **Review pace (owner):** review loops fix only crashes, data loss and wrong overwrites or results. The rest goes to the backlog.
- **Commit trailers:**
  ```
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01QPzFTS3DgR5v1Njo5p5jh7
  ```

## Order, and the files other slices own

10s (icons) and then 10t (theme styles) are on branch slice-icons. Find places by name, not by line, after a merge.

| Task | Waits for | Files shared with 10s / 10t |
|---|---|---|
| 1 Core rescue | nothing | none |
| 2 Launch rescue | 1 | `lib.rs` (one `mod` line; 10s adds another), `sheets/report.rs` (one function split off) |
| 3 Learned commands | nothing | none |
| 4 Block drag guard | nothing | `arrangement.rs`: only the drag functions, which neither slice touches |
| 5 Held Escape | 4 | `shell.rs`: one listener in `root` |
| 6 MIDI FX model | nothing | none |
| 7 Sequences leftovers | **10s merged into `next`, and `next` into slice-10r** | `sequences_pane.rs`, `shell.rs` (10s) |
| 8 Escape in the strips | the same | `mixer_view.rs` `escape` (10s and 10t touch other parts) |
| 9 MIDI FX settings | 6, 8, and the 10s merge (it uses `icons::icon`) | `midi_fx.rs` `popover` (10s); a new file for the rest |
| 10 MIDI FX reorder | 6, 9, and **the 10t merge** | `midi_fx.rs` `slot`, `mixer_view.rs` (10t Tasks 5–6) |
| 11 Destination menu | 8 and **the 10t merge** | `midi_strip.rs` `header`, `mixer_view.rs` (10t Tasks 5–6) |
| 13 Linux Trash (owner, 2026-12-03) | 2; before 12 | none |
| 14 Played keyboard into Step Entry | 3; before 12 | `vizdaw-gpui`: the timer and the Step Entry pane only |
| 12 Docs | all | the checklist, backlog and manual checks (10s and 10t write there too) |

Tasks 1–6 can be built now, in order. If 10t slips and 10r must land, Tasks 10 and 11 go first and 10t rebases: the controller decides.

**`tests/icon_names.txt` (10s) pins the names of every scene in `icon_support`.** No 10r task should change it: no pinned scene opens a menu or popover, or shows a MIDI track's strip in the left pane. From Task 7 on, each task runs `cargo test -p vizdaw-gpui --test icon_names` and expects PASS. If Task 11 changes it, the only allowed difference is `text | <name>` becoming `menu | Destination of <track> | <name>`. The implementer stops and reports the diff; **the controller reads it and blesses** (`VIZDAW_BLESS=1`). Implementers never bless.

## Review Focus

1. **Two VizDAWs launched at once after a crash, or a name already in the folder (data loss):** each recording ends in exactly one new place and nothing is replaced. Tests: `a_package_taken_by_another_vizdaw_is_skipped`, `a_second_rescue_never_replaces_the_first` (Task 1).
2. **A full disk or an unwritable support folder during the rescue (data loss):** the original stays, the line names its path, and no half file looks like a recording. Test: `a_rescue_that_fails_leaves_the_originals` (Task 1).
3. **A slider draft over a chain that changed (wrong overwrite):** an Undo or the Co-Producer changes or moves the effect while the slider is held. The release must not write over another effect. Test: `a_draft_never_lands_on_a_changed_row` (Task 6).
4. **Another sequence shown during a block drag (wrong result):** the release edits nothing. Test: `a_block_drag_ends_when_another_sequence_is_shown` (Task 4).
5. **A destination menu left open while the focus moves:** the pick applies to the track it was opened on, or to none. Test: `the_strips_destination_pick_stays_with_its_track` (Task 11).

## File map

| File | Responsibility |
|---|---|
| `crates/core-ffi/src/rescue.rs` (new) | the untitled rescue: which packages, the claim, the move |
| `crates/vizdaw-gpui/src/launch_recovery.rs` (new) | runs it after launch and tells the user |
| `crates/vizdaw-app/src/input_fx/settings.rs` (new) | the settings' sliders, choices and interval steps, with no UI |
| `crates/vizdaw-gpui/src/midi_fx/settings.rs` (new) | the per-effect controls in the popover |

---

### Task 1: The core moves lost untitled recordings to a safe folder

**Files:**
- Create: `crates/core-ffi/src/rescue.rs`; `lib.rs` gets `pub mod rescue;`.
- Modify: `crates/core-ffi/src/record.rs` (remove `trash_orphaned_untitled` and `recover_untitled_recordings`); `media.rs` (`CLOSED`, `mark_closed`); `session.rs` (the two `left != 0` branches, in `save_as` about :2530 and `close` about :4318).
- Test: `crates/core-ffi/tests/orphaned_untitled.rs` (rewrite), `crates/core-ffi/tests/record.rs` (append)

**Interfaces:**
- Consumes: `media::{UNTITLED_DIR, scratch_parent}`, `recovery::support_dir`, `core_media::record::process_exists`, `CafReader`.
- Produces:

```rust
// core-ffi/src/rescue.rs
/// The folder under the support folder.
pub const RECOVERED_DIR: &str = "Recovered Recordings";
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RescuedRecordingsRow {
    /// What to tell the user: what was moved and where, and what was not.
    pub line: String,
    /// The new folder of the first package, when something was moved.
    pub folder: Option<String>,
}
pub fn rescue_untitled(parent: &Path, into: &Path) -> Option<RescuedRecordingsRow>;
/// For the app to call once at launch, off the UI thread.
#[uniffi::export]
pub fn recover_untitled_recordings() -> Result<Option<RescuedRecordingsRow>, VizError>;
// core-ffi/src/media.rs
/// The file that says a session closed this package itself: what it left was discarded.
pub const CLOSED: &str = "closed";
pub(crate) fn mark_closed(package: &Path);
```

- [ ] **Step 1: Write the failing tests.** In `orphaned_untitled.rs`, keep the fixture (a dead pid, a live child, pid 1, this process) and its "one test per binary" rule for the process-wide scratch override. Cases that take `parent` and `into` as arguments may be tests of their own.

  | Test | Asserts |
  |---|---|
  | `recordings_a_dead_untitled_project_left_are_moved_to_the_folder` | x.caf and y.caf are in `into/Untitled/`, byte for byte; gone from the package; `plain.caf` and `empty.caf` stay; the live child's, pid 1's and this process's packages are untouched; `folder` is `into/Untitled`; a second call answers `None` |
  | `a_second_rescue_never_replaces_the_first` | a second dead package with its own x.caf (other length) goes to `into/Untitled 2/`; the first x.caf is unchanged |
  | `a_rescue_that_fails_leaves_the_originals` | `into` is a file: `folder` is `None`, both recordings are still under `parent`, and `line` names a path that exists |
  | `a_package_taken_by_another_vizdaw_is_skipped` | a unit test in `rescue.rs` of `fn claim(package: &Path) -> io::Result<Option<PathBuf>>`: a package renamed away first gives `Ok(None)`, and a claimed one is named `<this pid>-r1.vizdaw`, then `-r2` |
  | `a_claimed_package_is_rescued_when_its_vizdaw_died` | `<dead pid>-r1.vizdaw` is treated as any other |
  | `a_package_its_session_closed_is_left` | a dead package with the file `closed`: `None`, files untouched |
  | `a_copy_is_whole_or_not_there` | a unit test in `rescue.rs` of `fn place_by_copy(from: &Path, to: &Path) -> io::Result<()>`, the cross-device path: the same bytes and modified time, the source removed; with `to`'s folder missing: an error, the source kept, no file left |

  The exact line for the first: `2 recordings from an untitled project that was not closed were moved to “<into>”: Untitled/x.caf, Untitled/y.caf.` One: `1 recording from … was moved to …`. Failures follow as a second sentence: `1 recording could not be moved and is still in place: <path> (<why>).`

  In `tests/record.rs`, `an_untitled_close_the_trash_refused_marks_its_package`: an untitled session without `debug_set_trash_dir` (the test build's platform Trash refuses) records a pass and closes. The take is still in its scratch package and `closed` is beside `Media`. Remove the package at the end.
- [ ] **Step 2: Run** `cargo test -p core-ffi --test orphaned_untitled --test record` (use the package's name in `Cargo.toml`). Expected: FAIL to compile.
- [ ] **Step 3: Implement `rescue_untitled`:**
  1. **Candidates:** real folders (no links) in `<parent>/VizDAW-untitled` named `<pid>-….vizdaw`, where pid is not ours and `process_exists` is false, with no `closed` file, and on unix owned by `geteuid()`.
  2. **Recordings:** every regular file directly in `Media/Recorded`, dot-named too, that `CafReader` opens with `recording && frames > 0`. None: leave the package as it is.
  3. **Claim:** `rename` the package to `<our pid>-r<k>.vizdaw`, the first free `k`. `NotFound` means another VizDAW took it: skip it silently. If this process dies here, its pid is dead at the next launch and the package is found again.
  4. **Folder:** `create_dir_all(into)`, then `create_dir` of `Untitled`, `Untitled 2`, … until one is new. `create_dir` is exclusive, so nothing inside can be replaced.
  5. **Move** each file by `rename`. On `CrossesDevices` (the usual case on Linux): copy into `.<name>.partial` opened with `create_new`, set the modified time, `sync_all`, compare the lengths, rename to the name, sync the folder, and only then remove the source. Any error removes the partial, keeps the source and is reported.
  6. An empty new folder is removed with `remove_dir`.

  Nothing else in the package is touched. `recover_untitled_recordings` is `ffi_guard` around `rescue_untitled(&scratch_parent(), &support_dir().join(RECOVERED_DIR))`. `mark_closed` writes the empty file; a failure goes to stderr.
- [ ] **Step 4: Run** the crate's full tests. Expected: PASS.
- [ ] **Step 5: Commit** `core: recordings a lost untitled project left go to a folder, not the Trash`.

### Task 2: The app rescues at launch and says where

**Files:**
- Create: `crates/vizdaw-gpui/src/launch_recovery.rs`
- Modify: `crates/vizdaw-app/src/session.rs` (`CoreCalls`, `LiveCore`); `store.rs` (`Makers`: `Ok(None)`); `testing.rs` (`FakeCore`); `crates/vizdaw-gpui/tests/control_files.rs` (`PanickyCore`); `crates/vizdaw-gpui/src/lib.rs` (`launch`); `sheets/report.rs` (split `pub(crate) fn reveal(path: &Path, cx: &mut App)` off `show_files`)
- Test: `crates/vizdaw-gpui/tests/launch_recovery.rs` (new), `crates/vizctl/tests/e2e_gpui.rs` (append)

**Interfaces:**
- Consumes: Task 1's `recover_untitled_recordings`, `RescuedRecordingsRow`.
- Produces:
  - `CoreCalls::recover_untitled_recordings(&self) -> Result<Option<RescuedRecordingsRow>, VizError>`, **with no default body**, so no fake can reach the real one.
  - `FakeCore::set_rescued(Option<RescuedRecordingsRow>)`; the call is recorded as `recover_untitled_recordings`.
  - `launch_recovery::start(cx: &mut App)`.

- [ ] **Step 1: Write the failing tests**, with the `launch` helper of `tests/open_files.rs`:

  | Test | Asserts |
  |---|---|
  | `a_launch_asks_the_core_once` | one `recover_untitled_recordings` in `core.calls()`, after the first window is there; with `None` nothing shows |
  | `rescued_recordings_are_told_on_the_window` | `showing` has `Asked("Recovered Recordings")`; its OK leaves the revealer uncalled |
  | `show_in_finder_reveals_the_folder` | the second button reveals `folder` (`report::set_revealer`) |
  | `the_message_survives_its_window` | closing the window before an answer leaves a store alert with the same text, which then shows |
  | `under_the_channel_it_is_an_alert_to_report` | no prompt; `store.alert()` has the title "Recovered Recordings" and the line |
  | `a_rescue_that_moved_nothing_is_told_too` | `folder: None`: an alert with OK only |
  | `a_refused_rescue_never_stops_the_launch` | `fail_next("recover_untitled_recordings", …)`: one window, no alert |

- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test launch_recovery`. Expected: FAIL to compile.
- [ ] **Step 3: Implement.**
  - `launch` calls `launch_recovery::start(cx)` last, inside its one update and after `alerts::present`. The core skips our own pid, so documents already open are safe.
  - `start` runs the core call on `cx.background_executor()`, because a copy across disks can be large. Back on the main thread it writes `VizDAW: <line>` to stderr. With the channel on, no folder or no document window it posts `AlertItem::new(RECOVERY_TITLE, line)`. Otherwise it asks with `alerts::ask(front window, Ask::with_labels(PromptLevel::Info, RECOVERY_TITLE, Some(&line), &["OK", SHOW]))`; a dropped answer posts the alert. `SHOW` is "Show in Finder" on macOS and "Show in Files" elsewhere (share the constant of `settings_window/co_producer.rs`).
  - `RECOVERY_TITLE` ("Recovered Recordings") exists in `document/recovery.rs`. Swift's "Recordings Moved to the Trash" would be untrue.
  - Existing tests that compare all of `FakeCore::calls()` after a launch take the new line.
- [ ] **Step 4: Append the e2e `gpui_rescues_an_untitled_recording_after_a_crash`:**
  - `App::start_with(home, false, [("VIZDAW_AUDIO_INPUT", "fake"), ("VIZDAW_TRASH_DIR", …)])`, `file.new`, `track.new_audio` (and the input command of the registry if a new track has no input), `transport.arm_previous`, `record.set` with no count-in or pre-roll, `transport.record`, and wait for `frames >= 48 000`.
  - `app.launched.child.kill()` and `wait()`. Start a second app in the same home.
  - Poll `state.get windows` until `alerts[0].title` is "Recovered Recordings". Exactly one `.caf` is in `<support>/Recovered Recordings/Untitled/`, where support is `Library/Application Support/VizDAW` on macOS and `.local/share/vizdaw` elsewhere, under the home. `CafReader` reads at least 24 000 frames from it. The trash folder is empty.
  - `media.import` of that file into the second app gives an online item (the file is usable).
  - Quit, start a third app: wait for its document, then `alerts` is `[]`.
- [ ] **Step 5: Run** `cargo test -p vizdaw-app`, `cargo test -p vizdaw-gpui`, and the e2e on the Mac with `gpui_record_recover_trash_over_the_channel` beside it. Expected: PASS.
- [ ] **Step 6: Commit** `feat(gpui): recordings of a lost untitled project are saved and told at launch`.

### Task 3: Learned commands and controls hear MIDI with no surface

**Files:**
- Modify: `crates/core-ffi/src/surfaces.rs` (`load_from`, `service`, their comments)
- Test: the `tests` module of the same file

- [ ] **Step 1: Write the failing tests** (hold `CLAIMS_TESTS`, as the neighbours do; file paths in a temp folder):

  | Test | Asserts |
  |---|---|
  | `learned_commands_alone_make_the_transport_at_launch` | a `surfaces.json` with one command and no surface (write `serde_json::to_string(&r.file())` of a registry holding one `CommandEntry`), loaded into `Registry::new()` (its `ports` is `None`): after `load_from`, `ports` is `Some` and `checked` is set |
  | `learned_controls_alone_make_the_transport` | `Registry::new()` with focus 7 and a map through `focus(7, maps)`: after `service(now())`, `ports` is `Some`; a second `service` 2 s later moves `checked` |
  | `an_unfocused_sessions_controls_make_it_too` | only `session_maps` has a map (a background song that holds the engine): the same |
  | `nothing_to_hear_makes_no_transport` | no units, commands or maps: `load_from` and `service` leave `ports` at `None` |

- [ ] **Step 2: Run** `cargo test -p core-ffi --lib surfaces`. Expected: the first three FAIL on `ports.is_some()`. **This is the row's confirmation.** If they pass, stop and report: the row is then wrong and the task ends with its tests.
- [ ] **Step 3: Implement** `fn hears_something(&self) -> bool` (any unit, command, focused map or session map) and use it in place of `units.is_empty()` in `load_from` and `service`. After quit `refresh_and_check` already returns. `state`'s problem line for shared names now refreshes every 2 s with learned controls alone; say so in the backlog (Task 12).
- [ ] **Step 4: Run** the crate's full tests. Expected: PASS.
- [ ] **Step 5: Commit** `fix(surfaces): learned commands and controls listen without a surface`. No e2e: the channel can't send real MIDI, and `midi.inject` never needed the transport. By hand: M47.

### Task 4: A block drag touches only its own gesture and sequence

**Files:**
- Modify: `crates/vizdaw-app/src/arrangement/block_drag.rs` (`BlockDragState` gains `pub serial: Option<u64>`), `crates/vizdaw-app/src/document/block_drag.rs`, `crates/vizdaw-gpui/src/arrangement.rs` (`cancel_block_drag` only)
- Test: `crates/vizdaw-app/tests/block_drag.rs`, `crates/vizdaw-gpui/tests/arrangement.rs`

**Interfaces:**
- Produces: `DocumentModel::cancel_block_drag(&mut self, machine, drag, own: Option<u64>, frame)`. `own` is the serial of the last gesture the canvas opened.

- [ ] **Step 1: Write the failing tests.**

```rust
// vizdaw-app/tests/block_drag.rs
/// Puts another view's gesture in place of the drag's.
fn replaced(m: &mut DocumentModel) {
    assert!(m.cancel_gesture());
    assert!(m.begin_gesture("Other", vec![(3, 31)]));
}

#[test]
fn a_late_release_never_ends_another_gesture() {
    let (f, mut m, mut v) = arrangement();
    v.down(&mut m, ON_CHORDS, NONE);
    v.drag(&mut m, p(300., 70.), NONE);
    replaced(&mut m);
    f.clear_calls();
    v.drag(&mut m, p(400., 20.), NONE);
    v.up(&mut m, p(400., 20.), NONE);
    assert!(f.calls().is_empty(), "{:?}", f.calls());
    let g = m.gesture().unwrap();
    assert_eq!((g.label.as_str(), g.finishing), ("Other", false));
    assert_eq!(g.lanes, BTreeSet::from([(3, 31)]), "its tracks are its own");
}

#[test]
fn a_block_drag_ends_when_another_sequence_is_shown() {
    let (f, mut m, mut v) = arrangement();
    v.down(&mut m, ON_CHORDS, NONE);
    v.drag(&mut m, p(300., 70.), NONE);
    m.select(Some(2));
    let sent = f.gesture_edits().len();
    v.up(&mut m, p(300., 20.), NONE);
    assert_eq!(f.gesture_edits().len(), sent);
    assert!(!m.gesture_open());
    assert_eq!(f.calls().last().unwrap(), "abort_edit");
}
```

  In the GPUI file, `escape_on_a_block_drag_cancels_any_gesture` becomes `escape_on_a_block_drag_leaves_another_gesture`: after `replace_gesture` and Escape, `other_is_open()`, and the release changes nothing. Add `escape_in_the_arrangement_leaves_another_views_pending_end`: a gesture "Other" that the canvas did not open, finishing on Busy, survives Escape on the focused canvas.
- [ ] **Step 2: Run** both targets with the filters `block_drag` and `escape_`. Expected: FAIL (the "Other" gesture ended or aborted; an edit was sent).
- [ ] **Step 3: Implement** as `region_handles.rs:180-200` does: `begin_block_drag` stores `gesture_serial()`. Move and End act only while that serial is open. When the shown sequence is no longer `source.seq` they cancel the drag's own gesture instead. Cancel aborts only its own. `cancel_block_drag` aborts a pending End only when `own` is the open serial. In the canvas, `open` becomes "the open serial is `own_gesture`". `escape_aborts_a_released_drag_pending_on_busy` stays green.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app` and `cargo test -p vizdaw-gpui --test arrangement --test piano_roll --test editor_windows`. Expected: PASS.
- [ ] **Step 5: Commit** `fix(arrangement): a block drag ends only its own gesture, in its own sequence`.

### Task 5: A held Escape acts once

**Files:**
- Modify: `crates/vizdaw-gpui/src/shell.rs` (`root`)
- Test: `crates/vizdaw-gpui/tests/arrangement.rs`

- [ ] **Step 1: Write the failing test** `a_held_escape_does_nothing_more`. Copy `held` from `tests/step_keys.rs:93` (a `KeyDownEvent` with `is_held: true`) into the file's `Setup`. After `release_on_busy` a held Escape leaves the pending End (`gesture().finishing`), and a plain one aborts it. With the Blocks menu open a held Escape leaves it open, and a plain one closes it.
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test arrangement held_escape`. Expected: FAIL, the held key aborted.
- [ ] **Step 3: Implement** one `capture_key_down` listener in `DocumentWindow::root`: `escape` with `is_held` stops there. Document, Mixer and torn-off editor windows share `root`, so every canvas, header and menu handler is covered. Its comment says that X11 (and XWayland) reports no repeats at this GPUI pin, and that Task 4's rule covers the harm there.
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui`. Expected: PASS.
- [ ] **Step 5: Commit** `fix(gpui): a held Escape acts once`.

### Task 6: The MIDI FX model: drafts, updates and reorder

**Files:**
- Create: `crates/vizdaw-app/src/input_fx/settings.rs`
- Modify: `crates/vizdaw-app/src/input_fx.rs`
- Test: `crates/vizdaw-app/tests/input_fx.rs`, `midi_fx_section.rs`

**Interfaces:**
- Produces:

```rust
// vizdaw-app::input_fx, on DocumentModel
pub fn midi_fx_update(&mut self, i: usize, kind: InputFxKindRow);      // one edit, none when equal
pub fn midi_fx_begin_draft(&mut self);                                  // of the selected row
pub fn midi_fx_set_draft(&mut self, kind: InputFxKindRow);              // no drag: one edit
pub fn midi_fx_commit_draft(&mut self);                                 // one edit when it differs
/// Slot `from` of `lane` lands at slot `to`: one edit; false when refused or nothing moved.
pub fn midi_fx_reorder(&mut self, lane: u64, from: usize, to: usize) -> bool;
impl InputFx { pub fn draft(&self) -> Option<&InputFxKindRow>; }
// vizdaw-app::input_fx::settings
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FxSlider { Gate, Scale, Offset, Strength }
impl FxSlider {
    pub fn range(self) -> (i64, i64);        // 5..200, 0..400, -127..127, 0..100
    pub fn label(self) -> &'static str;      // "Gate", "Scale", "Offset", "Strength"
    pub fn of(self, k: &InputFxKindRow) -> Option<i64>;
    pub fn with(self, k: &InputFxKindRow, value: i64) -> InputFxKindRow;  // clamped, rest kept
    pub fn text(self, value: i64) -> String; // "Gate 50%", "Scale 100%", "Offset +0" / "Offset \u{2212}5", "Strength 100%"
}
pub const DIVISIONS: [u8; 7]; // 1 2 4 8 16 32 64
pub const FEELS: [(FeelRow, &str); 3]; // Straight, Dotted, Triplet
/// The next interval from `value` in direction `step` (±1) within ±48, not 0, not in `others`.
pub fn next_interval(value: i64, step: i64, others: &[i8]) -> Option<i8>;
/// What "+" adds: up from the highest, else down from 0; None with 6 intervals.
pub fn added_interval(intervals: &[i8]) -> Option<i8>;
```

- `midi_fx_chain(lane)` shows the draft in the selected row of the open track. `midi_fx_open`, `close` and a change of `selected` drop the draft; `midi_fx_close_settings` commits it first (`M/InputFxModel.swift:99-104`).

- [ ] **Step 1: Write the failing tests.** Port from `T/InputFxModelTests.swift` and `T/MidiFxSectionTests.swift:120-150`: `a_slider_drag_is_one_edit_at_its_end`, `a_slider_change_without_a_drag_is_one_edit_each`, `a_draft_belongs_to_its_row`, `reorder_is_one_edit_and_the_selection_follows`, `closing_the_settings_commits_the_draft`, `the_slot_shows_the_draft`. New:

```rust
/// Review Focus 3: the chain changed while the slider was held.
#[test]
fn a_draft_never_lands_on_a_changed_row() {
    for now in [vec![arp()], vec![], vec![row(InputFxKindRow::Transpose { semitones: 3 }, false)]] {
        let (f, mut m) = model(vec![up12()]);
        m.midi_fx_open(31);
        m.midi_fx_click_slot(0, 31, 1, P::Window, false);
        m.midi_fx_begin_draft();
        m.midi_fx_set_draft(InputFxKindRow::Transpose { semitones: 5 });
        set_chain(&f, &mut m, 31, now.clone()); // a new snapshot, as an Undo brings
        let before = f.edits().len();
        m.midi_fx_commit_draft();
        assert_eq!(f.edits().len(), before, "{now:?}");
        assert!(m.input_fx().draft().is_none());
    }
}

#[test]
fn intervals_step_over_zero_and_each_other() {
    assert_eq!(next_interval(-1, 1, &[]), Some(1));
    assert_eq!(next_interval(4, 1, &[5, 7]), Some(6));
    assert_eq!(next_interval(48, 1, &[]), None);
    assert_eq!(added_interval(&[4, 7]), Some(8));
    assert_eq!(added_interval(&[48]), Some(-1));
    assert_eq!(added_interval(&[1, 2, 3, 4, 5, 6]), None);
}
```

  `set_chain` is a helper of the test: `set_lanes` on the fake, then `m.apply` of a snapshot with the next version. `P` is `MixerPlacement`. And `sliders_keep_the_other_settings` (each slider's `of`, `with` at both ends and one past, over `default_kind`), and `a_reorder_of_another_tracks_slot_is_refused` (`midi_fx_reorder` for a track not shown, and out-of-range places: false, no edit).
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test input_fx --test midi_fx_section`. Expected: FAIL to compile.
- [ ] **Step 3: Implement.** The draft holds the kind it began from. A commit sends only when the selected row still has that kind. Swift wrote it over whatever was there (Ruling 5).
- [ ] **Step 4: Run** `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(midi fx): drafts, settings edits and reorder in the model`.

### Task 7: The Sequences pane leftovers

**Waits for the 10s merge.**

**Files:**
- Modify: `crates/vizdaw-gpui/src/sequences_pane.rs`, `shell.rs` (`follow_views`, `escape_menus`), `list_editor.rs` (`list_press`, the key handler); `crates/vizdaw-app/src/list/model.rs`
- Test: `crates/vizdaw-gpui/tests/sequences_pane.rs`, `list.rs`; `crates/vizdaw-app/tests/list_model.rs`

**Interfaces:**
- Produces: `DocumentModel::list_open_reference_in(&mut self, slot: DetailSlot, id: &str) -> bool`: the parent goes on `navigation`, the referenced sequence is selected, and the slot's List shows it with no track filter and no cursor (`M/ListEditorModel.swift:276-284`). False for another kind of row or a sequence that is gone.

- [ ] **Step 1: Write the failing tests:**

  | Test | Asserts |
  |---|---|
  | `a_pane_change_commits_the_sequence_rename` | type a name, then run `ui.pane` left to the Inspector: one Rename edit with the typed name, `renaming_seq()` is `None` |
  | `escape_closes_the_sequences_menus` | "+" and a row's menu: Escape closes each, and a waiting MIDI learn is not cancelled by that press |
  | `a_pane_change_closes_the_row_menu` | no `menuitem` left, also after the pane comes back |
  | `a_click_on_the_shown_sequence_keeps_the_back_trail` | after `open_reference`, a click on the selected row leaves `navigation` as it was; a click on another clears it |
  | `a_double_click_on_a_reference_row_opens_its_sequence` | on the Kind and Data 1 cells only; on Position it edits the cell (`E/ListEditorView.swift:449-459`) |
  | `command_down_opens_the_reference_row` | `secondary-down` on the selected reference row; on a note nothing happens (`:438`) |
  | `opening_a_reference_opens_its_sequence` (app) | port of `T/ListEditorModelTests.swift:161-171` |

- [ ] **Step 2: Run** the three targets. Expected: each FAILS on its first assertion.
- [ ] **Step 3: Implement.** `follow_views` also calls `end_sequence_rename(true, …)` and clears `sequences.menu`. `escape_menus` takes `sequences.menu`. The row click calls `choose` only for another sequence.
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui` (with `--test icon_names` in it) and `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `fix(sequences): renames commit on a pane change, menus close, the list opens references`.

### Task 8: Escape closes the strips' own menus

**Waits for the 10s merge.**

**Files:**
- Modify: `crates/vizdaw-gpui/src/mixer_view.rs` (`MixerView::escape`), `shell.rs` (rename `close_strip_input_pickers` to `escape_strips`)
- Test: `crates/vizdaw-gpui/tests/mixer_slots.rs`, `mixer_midi.rs`

- [ ] **Step 1: Write the failing tests:** `escape_closes_every_strip_menu` opens in turn the automation mode menu, the output menu, the name's menu with a submenu open, a slot's, a send's, the send "+", M's, a group tag's, a VCA's two and the MIDI FX "+". Each has menu items, Escape leaves none and `view.submenu()` is empty, and nothing was edited. `escape_closes_the_midi_fx_popover`: `input_fx().settings()` is `None` after it, and Escape in one window leaves another placement's popover.
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test mixer_slots --test mixer_midi escape_closes`. Expected: FAIL at the automation menu.
- [ ] **Step 3: Implement:** any open `menu` or `bar_menu` is closed by `close_menu`; then the browser; then the MIDI FX settings of this view's placement through `midi_fx_close_settings`. Each press closes one thing and answers true, so a waiting MIDI learn keeps waiting.
- [ ] **Step 4: Run** every `mixer*` target, `channel_strip` and `icon_names`. Expected: PASS.
- [ ] **Step 5: Commit** `fix(mixer): Escape closes the strips' menus and the MIDI FX popover`.

### Task 9: The MIDI FX settings in the popover

**Waits for Tasks 6 and 8 and the 10s merge.**

**Files:**
- Create: `crates/vizdaw-gpui/src/midi_fx/settings.rs`
- Modify: `crates/vizdaw-gpui/src/midi_fx.rs` (`popover`: the top row, then the controls; `FxLane` takes `midi_fx_chain`), `mixer_view.rs` (two fields, below)
- Test: `crates/vizdaw-gpui/tests/midi_fx_settings.rs` (new, on `mixer_support`)

**Interfaces:**
- Consumes: Task 6; `controls::stepper::{Range, stepper_buttons}`; `sheets::audio_format::toggle`; `input_picker::items_popup`; `icons::{icon, SIZE}` with `AppIcon::{Add, Remove}`.
- Produces:
  - `MixerView::fx_picker: Option<FxPicker>` (`Mode, Rate, Feel, Velocity, Grid`): which list is open. `MixerView::escape` closes it before the popover.
  - `MixerView::fx_slider: Option<(FxSlider, Bounds<Pixels>)>`: the slider held.
  - `settings::controls(view, lane, i, kind, scope, window, cx) -> AnyElement`.

The controls, 260 wide, one column (`S/InputFxSettings.swift:72-316`):

| Effect | Controls (tree: role, name) |
|---|---|
| Arpeggiator | `menu` Mode (the seven `mode_title`s); `menu` Rate (`1/n`) and `menu` Feel in one row; stepper "Octaves n" 1–4; `slider` Gate; `menu` Velocity (As Played, Fixed) with stepper "Fixed velocity" 1–127 when fixed (it starts at 100); `checkbox` Latch |
| Transpose | stepper "Semitones +12", −48 to 48 |
| Velocity | `slider` Scale, `slider` Offset; steppers "Min n" 1–max, "Max n" min–127; `checkbox` Fixed with its stepper |
| Chord | per interval: stepper "Interval n: +4" (`next_interval`), `button` "Remove interval n" (off with one left); `button` "Add an interval" (off with six) |
| Input Quantize | `menu` Grid (`quantize_grids`); `slider` Strength |

- [ ] **Step 1: Write the failing tests** over `rack(vec![…])` as in `mixer_midi.rs`. Each reads the edits sent (`SetInputFx`):

  | Test | Asserts |
  |---|---|
  | `each_effect_shows_its_controls` | the table above, by role and name, for the five defaults |
  | `a_picker_edits_once_and_closes` | Mode › Down; Rate 1/8; Feel Triplet; Velocity Fixed gives 100; Grid 1/8T |
  | `steppers_stop_at_their_ends` | octaves 4 and 1; Min can't pass Max; the disabled button edits nothing |
  | `a_gate_drag_is_one_edit_at_its_end` | press, two moves, release: one edit; the slot's summary shows the draft meanwhile |
  | `a_slider_press_whose_release_was_lost_commits_once` | a move without the button ends it with one edit; hiding the pane or closing the popover does the same |
  | `chord_intervals_step_add_and_remove` | 4→5, 4→6 over a 5, six at most, one at least |
  | `escape_closes_an_open_list_before_the_popover` | two presses |
  | `the_settings_edit_their_own_track` | after the focus moved to another strip's track, a click in the open popover edits the track it was opened on, or nothing |
  | `the_popover_fits_a_low_window` | in a 1152×720 window the Arpeggiator's last control is inside the viewport |

- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test midi_fx_settings`. Expected: FAIL at the first missing control.
- [ ] **Step 3: Implement.** Every edit goes through `focus(d, lane)` and then `midi_fx_update(i, kind)`. A slider's press calls `midi_fx_begin_draft`, a move `midi_fx_set_draft`, its release `midi_fx_commit_draft`. The value is `lo + share × (hi − lo)`, rounded, with the share of the track's bounds at the press. The window listeners are registered on every paint, as `plugin_windows/view.rs` `drag_listeners` does. The lists hang from the card with a deferred priority of 3 or more (nested deferred draws are supported at this pin). A card taller than the window scrolls. `midi_fx_close_settings` also clears `fx_picker`.
- [ ] **Step 4: Run** the new target, `mixer_midi`, `channel_strip`, `mixer_slots`, `theme_editors`, `icons`, `icon_names`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(gpui): the settings of each MIDI effect`. The popover opens nothing under the channel (Swift's rule, `SECTION_ON_CHANNEL`), so its e2e is Task 10's slot drag and the existing `lane.set_input_fx`.

### Task 10: Dragging a MIDI FX slot

**Waits for Task 9 and the 10t merge.**

**Files:**
- Modify: `crates/vizdaw-gpui/src/midi_fx.rs` (`slot`), `mixer_view.rs` (the drag beside `InsertDrag`, its listeners)
- Test: `crates/vizdaw-gpui/tests/mixer_midi.rs`, `crates/vizctl/tests/e2e_gpui.rs` (append)

**Interfaces:**
- Consumes: `midi_fx_reorder` (Task 6); `INSERT_PITCH`, `DRAG_START`, and `drag_insert`'s rule for the place.
- Produces: `MixerView::fx_drag() -> Option<FxDrag>`, `FxDrag { key: u64, lane: u64, from: usize, count: usize, origin: f32, over: Option<usize> }`.

- [ ] **Step 1: Write the failing tests:** `dragging_an_effect_moves_it_in_one_step` and `an_effect_dropped_where_it_was_moves_nothing`, as the inserts' two tests in `mixer_slots.rs:396-447` (a click still opens the popover; a drag doesn't; a lost release moves nothing). `a_chain_changed_mid_drag_moves_nothing`: a snapshot with another chain arrives during the drag, and the drop sends no edit.
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test mixer_midi effect`. Expected: FAIL, no drag.
- [ ] **Step 3: Implement** as the inserts' drag. `FxDrag` ends when its strip's column goes, when its track's chain is no longer the one at the press, or at the next press.
- [ ] **Step 4: Append the e2e `gpui_reorders_midi_effects_by_a_drag`:** the fixture of `gpui_the_midi_fx_section_and_the_inspector_name_the_destination`; `lane.set_input_fx` with Transpose and Chord; `ui.drag` from the Chord slot's centre to the Transpose slot's. Undo is "Set Input Effects". The saved project's chain is Chord, Transpose. Undo puts it back.
- [ ] **Step 5: Run** every `mixer*` target, `channel_strip`, `icon_names`, and the e2e. Expected: PASS.
- [ ] **Step 6: Commit** `feat(gpui): MIDI effects are reordered by dragging their slots`.

### Task 11: The left strip's "Destination of <track>" menu

**Waits for Task 8 and the 10t merge.**

**Files:**
- Modify: `crates/vizdaw-gpui/src/midi_strip.rs` (`header`), `mixer_view.rs` (`MidiParts`, `StripMenu::MidiDest`, `escape` through `close_menu`), `routing_picker.rs` (the list drawn for any owner)
- Test: `crates/vizdaw-gpui/tests/channel_strip.rs`, `crates/vizctl/tests/e2e_gpui.rs` (append)

**Interfaces:**
- Consumes: `track_routing::{destination_menu, pick, RoutingRow, RoutingPick}`.
- Produces:
  - `routing_picker::rows_popup(id: &'static str, rows: &[RoutingRow], scope, window, close: Close, choose: Rc<dyn Fn(&RoutingPick, &mut Window, &mut App)>) -> Vec<AnyElement>`, which the track header's own popup now uses.
  - `MixerView::dest_rows: Option<DestMenu>`, `DestMenu { seq: u64, lane: u64, rows: Vec<RoutingRow> }`, read once as the menu opens.
  - `MidiParts::dest_menu: Option<String>`: the track's name in `MixerPlacement::Strip` with a track, else `None`.

- [ ] **Step 1: Write the failing tests** in `channel_strip.rs`:

  | Test | Asserts |
  |---|---|
  | `the_left_strips_name_is_its_tracks_destination_menu` | `menu` "Destination of Juno track", value "Juno"; with none, "No Destination"; its items and checks equal the track header's picker for the same track |
  | `a_pick_in_the_left_strip_sets_the_destination` | one `SetDest` edit for that track; "No Destination" sends `None`; the checked one sends nothing (`M/MidiStrip.swift:236`) |
  | `the_strips_destination_pick_stays_with_its_track` | open it, focus another track through the model: the menu is gone, or a pick still edits the track it was opened on |
  | `the_mixers_midi_strips_have_no_menu` | Mix view and Mixer window: `text`, no such menu |
  | `escape_closes_the_destination_menu` | as Task 8's |

  `a_midi_track_shows_its_destination_strip` takes the menu in place of the text.
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test channel_strip destination`. Expected: FAIL, no menu.
- [ ] **Step 3: Implement.** The name line keeps its place and height (16 points; the header's height doesn't change), centred, with `AppIcon::MenuDown` at its right end, and 10t's legend case and font on the drawn text only. A click toggles the menu; under the channel it opens too, as the header's does. The tree has `menu`, "Destination of <track>", value the name, and no `text` for the name. `StripMenu::MidiDest` uses `midi_fx_key` as its ID, so `column` maps it as `MidiFx`. A pick equal to the track's destination sends nothing. The header's row and the strip's now share one name, so check every e2e that looks for "Destination of" (grep it) and search in its pane.
- [ ] **Step 4: Append the e2e `gpui_the_left_strip_sets_the_destination`:** a project with two fake external destinations, the block focuses Keys, the Left Pane's "Destination of Keys" menu is clicked, then the second destination's item. Undo is one step, and the strip's name and the Inspector's "Plays" follow.
- [ ] **Step 5: Run** `cargo test -p vizdaw-gpui`, the e2e, and `gpui_midi_mix_reaches_state_get`. Expected: PASS. If `icon_names` differs, stop: the controller blesses (see "Order").
- [ ] **Step 6: Commit** `feat(gpui): the left strip's name is the track's destination menu`.

### Task 13: Linux has a Trash (owner, 2026-12-03)

Waits for Task 2. Runs before Task 12. Takes the backlog row "Linux Trash for media retention" and the Trash half of gap H4.

**Files:**
- Create: `crates/core-ffi/src/trash_xdg.rs` (compiled on every unix, so its tests run on the Mac too; used by `retention::platform` only off macOS)
- Modify: `crates/core-ffi/src/retention.rs` (`platform`, the `not(macos)` arm)
- Test: `crates/core-ffi/tests/trash_xdg.rs`; the three places that pin "this platform has no Trash support yet" (`vizctl/tests/e2e_gpui.rs:4348`, `vizdaw-gpui/tests/control.rs:2837`, `vizdaw-app/tests/record.rs:1287,1314`); fakes that only quote the sentence keep it or take another refusal

**Interfaces:**
```rust
/// Where the desktop's Trash is, for a file on the home disk and elsewhere.
pub struct TrashPlaces { pub home_trash: PathBuf /* $XDG_DATA_HOME/Trash, else ~/.local/share/Trash */, pub uid: u32 }
/// Moves the file or folder at `path` to the desktop's Trash (freedesktop.org Trash specification 1.0).
pub fn move_to_trash(places: &TrashPlaces, path: &Path) -> Result<(), String>;
```

**Rules** (std and `libc` only, no new dependency):
- Same device as the home trash: `files/<name>` and `info/<name>.trashinfo`. The info file is made first with `create_new`, which reserves the name; a taken name in either folder takes the next number. `[Trash Info]`, `Path=` percent-encoded and absolute, `DeletionDate=` local time `YYYY-MM-DDThh:mm:ss`. Then `rename`. If the rename fails, the info file goes and the source stays.
- Another device: `<top>/.Trash/<uid>` when `<top>/.Trash` is a real, sticky folder (no link), else `<top>/.Trash-<uid>` (made 0700, a real folder owned by us); `Path=` relative to `<top>`. `<top>` is the mount point: the highest parent on the file's device.
- When neither can be used, or `<top>` is the system temp folder's own disk (a file manager doesn't show a Trash there, and a restart empties it): copy to the home trash, sync, compare the lengths, rename into place, and only then remove the source. Use Task 1's `place_by_copy`; share it, don't write a second one. Any error keeps the source.
- Never replaces or deletes anything already in a Trash. Never follows a link: a link is trashed as a link.
- With `test-hooks` the platform Trash still refuses: no test touches a real Trash.

**Tests:** a file and a folder; the info file's text for a name with spaces, `%`, and non-UTF-8 bytes; a second file of the same name keeps both; an orphan in `files/` or `info/` isn't replaced; a read-only trash keeps the source and says why; `.Trash` as a link or without the sticky bit isn't used; the copy path; a failed copy leaves the source and no partial. On Linux CI the e2e `gpui_record_recover_trash_over_the_channel` expects the same as on the Mac (it uses `VIZDAW_TRASH_DIR`; check what it really pins).

**Task 1's `closed` marker stays:** it covers a Trash that refuses.

**By hand (L54):** Discard an untitled take, Move to Trash in Recovered Recordings, and Compact then Save: each file is in the file manager's Trash and Restore puts it back.

**Docs (Task 12):** the backlog row done, the checklist's "gap H4" Trash notes and rows, README, L41's expected text.

### Task 14: A played keyboard reaches Step Entry

Found by host track H3's preflight (F7, 2026-12-03). The checklist row "Keys and step entry (plan 4f)" is ticked without it. Waits for Task 3 (both touch when MIDI inputs are opened). Runs before Task 12. Not live on Linux until H3.

**The gap:** Swift's `NoteInputHub` (`app/Sources/VizDAWAppModel/NoteInputHub.swift`, with its tests; made in `VizDAWApp.swift:134`) polled the played notes about 60 times a second and gave them to the focused document that listens. Core has `NoteInput` (`core-ffi/src/input.rs`); `DocumentModel::receive_step_notes` (`vizdaw-app/src/step_entry.rs`) is called from tests only.

**Files:** Create `crates/vizdaw-app/src/note_input_hub.rs` (a port, with Swift's tests); `CoreCalls::note_input_{start,stop,take}` in `vizdaw-app/src/session.rs`, with `LiveCore` and `FakeCore`; the poll on the app's existing timer in `vizdaw-gpui`, while the focused document's Step Entry is on.

**Rules**
- Nothing is opened until a document listens. Opening runs off the UI thread. No device, or a refused one, is an error the Step Entry pane says in words, never a crash. `NoteInput` is stopped when the last listener goes, at quit too.
- Only the focused document gets the notes. Playing and recording don't change: this is a second listener of the same ports, as in Swift.
- A held note at the moment listening stops leaves nothing stuck.
- The offline build and the tests never open a port.
- Then look at the List editor's "MIDI In" (Swift). If it is the same poll with a few lines more, build it in a second commit; else it is a backlog row.

**Tests:** Swift's tests of the hub, ported; `step_entry_hears_the_played_keyboard` (vizdaw-gpui, `FakeCore`): with Step Entry on, a fake note inserts one event at the insertion point and off inserts none; a note for a document without focus inserts none. e2e: over the channel if `midi.inject` can reach it, else M47.

**By hand (M47):** Step Entry on, play notes and a chord on the keyboard: each appears once, at the chosen length, and the cursor moves on. Off: nothing is entered.

### Task 12: The docs

**Files:** `docs/superpowers/specs/2026-11-22-parity-checklist.md`, `docs/testing/manual-checks.md`, `docs/feature-backlog.md`, `README.md`, and this plan's Outcome. Go by row name. The Linux cells are the controller's, after CI.

- [ ] **Step 1: Checklist.**
  - "MIDI input effects (plan 5g-1)": the settings and the reorder are S10r, with the test names; 239–243 by ear: M47. Open README 238–244 first and tick only what a test asserts or M47 has.
  - "MIDI strips (plan 5g-1b)": the left strip's menu is S10r.
  - "Editors (plan 4a)" and "Keys and step entry (plan 4f)": the Sequences and List leftovers.
  - "Recording (plan 5c)": the untitled rescue is S10r. It differs from Swift on purpose (Ruling 1).
  - "Linux gaps": "Move to Trash for recovered recordings" also says that the launch rescue does not need a Trash. Add a row: a held Escape can't be told from presses under X11 and XWayland.
- [ ] **Step 2: Manual checks.** `grep -nE "\| (M47|L54) \|" docs/testing/manual-checks.md` prints nothing first. Remove "the settings of each MIDI input effect" from "Not in the app yet" and from `README.md`.
  - **M47 (Mac)**, built with `scripts/make-gpui-app.sh`. **Lost recordings:** New Project, an audio track, record ten seconds, stop, record again and force-quit during it. Relaunch. Press Show in Finder, drag a file onto a track and play it. Relaunch once more. Then, with an untitled project recording in one VizDAW, start a second (`open -n`). Close an untitled project with a take without saving, and relaunch. **Learned command:** learn Play on a pad with no surface set up, quit, relaunch, and press the pad. **MIDI FX (README 238–244):** each effect's settings on a held chord, a Gate drag, a Chord slot dragged above Transpose, ⌘Z after each, save and reopen. **The left strip:** its destination menu on a hardware synth's track. **Escape:** hold it down with a strip menu open, and during a block drag. Each of the six themes for the popover.
    Expected: both takes are in "Untitled", play, and are told once. The second VizDAW takes nothing from the first. The discarded take is in the Trash and is not told. The pad plays. No note hangs, and a slider drag is one Undo. Escape closes one thing.
  - **L54 (Linux, XWayland)**, with `VIZDAW_AUDIO=offline VIZDAW_AUDIO_INPUT=fake`: the same lost recording with `kill -9` (the folder is `~/.local/share/vizdaw/Recovered Recordings`, `/tmp` is another disk), Show in Files, a song opened from the file manager while the first VizDAW records an untitled song, and an untitled project closed without saving, then a relaunch. The MIDI FX popover, its lists near the window's bottom edge and a slot drag. The left strip's menu. Escape.
    Expected: as M47. Nothing is told for the project closed without saving.
- [ ] **Step 3: Backlog.**
  - **Done:** "Recordings an untitled project lost in a crash" (and correct its "Nothing is lost"), "The MIDI FX per-effect settings in GPUI", "Learned commands with no surface …", the held Escape in "GPUI slice 10q: review leftovers", and the parts Task 7 closes in the two Sequences rows.
  - **Correct:** the Mixer window already takes keyboard slots; Swift moved one sequence row at a time; "Listener timing for MIDI ports": the list is now refreshed with learned controls alone.
  - **New rows:** each item of "Not in this slice" that has none, and "GPUI slice 10r: review leftovers".
- [ ] **Step 4: Fill the Outcome**, as 10q's.
- [ ] **Step 5: Commit** `docs: slice 10r checklist, manual checks and backlog`.

## Not in this slice

- **Where untitled recordings are written.** They stay in the temp folder while the song is untitled, so a power cut or a restart before the next launch can still lose them. Moving the scratch folder is a core change with its own cleaning rules. The owner decided (2026-12-04) that recovered recordings stay in the support folder and that untitled songs will record to `~/Music/VizDAW/Untitled Song <n>/`; that move is planned in host track H3, Task 11, not here.
- **The rest of a lost untitled project:** its notes and its document (no autosave without a path), imported copies (the originals exist) and `Media/Edits`. Swift left them too.
- **A package whose pid is ours again** (or a program's that runs): left for a later launch.
- **A held Escape in sheets and in a waiting MIDI learn,** and on X11: GPUI's keystroke interceptors and its X11 client don't report repeats.
- **The Sequences pane:** a multi-line comment editor (GPUI's field is one line; a whole control), keyboard slots in plug-in windows (those windows take no document key at all), the slots' yield rule (no Swift compatibility), a slot in `state.get document` and control IDs (Swift had neither), and the other 10n minors.
- **Open Swift differences with no slice, found while planning, each with its own backlog row:**
  - "Shift held at launch" and "a MIDI file opened at launch whose import fails late" ("GPUI slice 10q: review leftovers"): opening paths, not recordings.
  - "Maps sheet stays open when its mixer pane hides", "Hide the Modify panel when the app is inactive" (GPUI has no option), "Faults popover can't scroll", "GPUI » Main View entry is a text", "GPUI bar menus open submenus on a click", "The quit question differs from Swift's", "Expression pane in a roll shorter than 176 pt", "Licences window: keys and selectable text".
  - User themes (owner, 2026-12-01), the six Co-Producer e2e (owner), the keypad twins (GPUI), the screen reader (27.2), and the by-hand rows M1–M46.
  None loses data or overwrites wrongly.
- **No other row is marked "slice 10r".** The grep finds the three backlog rows in the Spec and 10q's plan.

## Rulings made while planning

1. **The recordings go to `<support folder>/Recovered Recordings/`, not to the Trash.** Swift's way can lose them on macOS and does nothing on Linux. Cost if wrong: one path in `rescue.rs` and the wording.
2. **A package closed on purpose is marked `closed` and left alone.** Otherwise every discarded untitled song on Linux would be "recovered" at the next launch. Cost if wrong: a take the Trash refused at close stays in the temp folder until the system cleans it, as today.
3. **The rescue runs after the first window, off the UI thread.** Swift ran it before any document. The own-pid rule makes that safe, and a copy across disks can take seconds. Cost if wrong: the alert comes a moment later.
4. **The old core functions are removed, not kept beside the new one.** The Swift sources no longer match them, and nothing builds those. Cost if wrong: one wrapper.
5. **A slider draft is dropped when its row changed.** Swift wrote it over the new row. Cost if wrong: one lost slider move.
6. **Escape on a block drag no longer cancels another view's gesture.** The test that pinned Swift's behaviour is turned round. Cost if wrong: one more Escape in the other view.
7. **Held Escape goes by `is_held` only.** Tracking key-ups for X11 could leave Escape dead after a lost key-up. Cost if wrong: on Linux a held Escape closes several things one after another.
8. **The left strip's menu has the header picker's whole list,** so the MPE Output sections too. Swift's strip menu had only the destinations. Cost if wrong: one filter.
9. **The transport is made for learned controls as well as commands.** It is one rule, and the same gap. Cost if wrong: a MIDI client for songs with learned controls.
10. **`Show in Finder` in the message,** because the folder is hidden in the user's Library on macOS. Cost if wrong: one button.

## Owner questions (no task waits)

1. **Should untitled songs record outside the temp folder?** Default: not in this slice; a backlog row, before live recording on Linux (H3).
2. **Is the app's own folder right for recovered recordings, or the Music folder?** Default: the app's own folder, with the button.

## Outcome

Thirteen implementation tasks (1 to 11, 13 and 14) plus the docs task (12) (plan commit 1d7b6d2b; implementation 2624fa69..266f42d3, with `next` merged in twice: e50f8723 with slice 10s, and 9eb2b101 with slices 10t, H4 and H5; then this docs commit). Tasks 1, 2, 4, 6 to 11, 13 and 14 had a review by a subagent, with fix rounds on Tasks 1 (two), 2, 7 and 13; the controller read the diffs of Tasks 3 and 5. Controller rulings, with their cost if wrong:

1. Planning rulings 1 to 10 stand as written; the owner was told of 1 (a folder, not the Trash) and answered the two questions: recovered recordings stay in the support folder (2026-12-03), and untitled songs will record to `~/Music/VizDAW/Untitled Song <n>/` (2026-12-04, host track H3, Task 11). Cost if wrong: one path in `rescue.rs`.
2. The preflight's F1 to F15 override the plan where they differ (for example F13: a block drag owns its gesture by serial; F7: a discarded untitled take on Linux is not marked closed while a take is kept). Cost if wrong: rework in the named task.
3. A Linux Trash joined the slice as Task 13 (owner, 2026-12-03) and a played keyboard into Step Entry as Task 14 (found by H3's preflight: no app crate used `NoteInput`). Cost if wrong: one task each.
4. Save As to another disk could remove the originals before the copies were synced (found in Task 1's review): fixed in the same task, with a sync of each file and folder. Cost: about 0.6 s on a 100-file save to another SSD.
5. The two flaky `surfaces` tests and a third (the V-pot) were fixed by root cause in Task 3's first commit, since they could stop a merge. Cost: one commit.
6. Escape on a block drag no longer cancels another view's gesture (Ruling 6 of the plan), and a held Escape goes by `is_held` only; on X11 and XWayland, which report no repeats, a held Escape closes one thing after another (a Linux gap, L54). Cost if wrong: one more Escape in another view.
7. A change from outside (an Undo, the Co-Producer) that changes the open MIDI FX chain closes its popover and drops a held slider, since rows have no identity (Task 10). Cost if wrong: one lost slider gesture.
8. Step Entry's input errors go to the status line, as Swift's words, because the GPUI app has no Step Entry pane; "No MIDI input is connected." is new text. Cost if wrong: a line moved.
9. Task 13's scoped re-review is part of the slice's final review. Cost: none if the final reviewer reads be2f1ec5.

**The checklist.** "MIDI input effects (plan 5g-1)" and "MIDI strips (plan 5g-1b)" are ticked on the Mac, 239 to 243 by ear in M47; the icon check of the left strip's menu (40) is closed; "Editors (plan 4a)", "Keys and step entry (plan 4f)" (with a new row for the played keyboard, which the row had been ticked without) and "Recording (plan 5c)" name what S10r added. The Trash rows and the Linux gap for it are closed naming this slice, and a Linux gap for a held Escape under X11 is new. "Recording (plan 5c)" stays open for the owner's by-hand checks (M46, M47, L53, L54). The Linux cells and the CI run numbers are the controller's, after CI.

**Left out, with backlog rows:** where untitled recordings are written (H3, Task 11), the rest of a lost untitled project, a package whose pid is ours again, a held Escape in sheets and a waiting learn, the keypad twins, Shift held at launch, a MIDI file whose import fails late, and the List editor's MIDI In. The reviews' minors are in the "GPUI slice 10r: review leftovers" row, Task 11's one marked item (the left strip's menu deciding "checked" from the rows read when it opened, so a pick after an Undo could be lost) was fixed in 266f42d3, with a test. Nobody has seen the popover's settings, the slot drag, the strip's menu or Step Entry from a keyboard on a real device yet: M47 and L54.
