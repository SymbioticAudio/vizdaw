# 27.1.0 Slice s88: the S-Series MK3 Keyboard Fixes and the Loop Range Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** fix what the owner's first hardware session with the keyboard showed, and add a loop range set by locators on the ruler.

Four fixes for the keyboard:
- its Main port cannot be the surface's port;
- a track picked in the arrangement reaches it;
- every mode report brings a full resend;
- its bank follows VizDAW's shown mixer, and its own Bank and Track buttons scroll that mixer.

The loop range has a ruler brace, Start and End fields, commands, undo and a saved range.

Tempo and meter changes become visible at all times (owner, 2026-12-03): the List offers them on any target, ⌘2 with no track selected shows the whole sequence, and Transport › Insert Tempo Change and Insert Meter Change work at the playhead, also from the ruler's right-click menu.

First, Task 0 fixes the Mac CI's test-plugin bundle flake.

**Architecture:**
- **CI flake (Task 0).** `crates/test-plugins/src/bundle.rs` installs the bundle from one read of the library, so a cargo run that re-creates the library meanwhile no longer breaks it.
- **Keyboard (Tasks 1–7, with 6b).**
  - The codec (`core-surface/src/kontrol.rs`) gets a port-name helper and the resend rule.
  - The core's registry (`core-ffi/src/surfaces.rs`) refuses the keyboard's other ports and moves the keyboard's bank on request.
  - `vizdaw-app` turns arrangement selections and shown mixers into the two existing kinds of core call: selection and bank.
  - The keyboard's buttons scroll the shown mixer through one surface event. The mixer's report is the only thing that settles where the bank starts.
  - Task 7 is gated on the owner's capture.
- **Loop range (Tasks 8–12).**
  - The range is a field of the sequence, `Sequence.loop_range`, changed by one command, `SequenceCmd::SetLoopRange`.
  - The engine already loops `schedule.loop_range` and follows it on every reload, so the compiler only fills it from the field.
  - The app reads `SequenceInfo.loop_range` and edits through `EditCommand::Sequence`. The commands, the fields and the ruler are all thin over that one edit.
- **Tempo and meter at all times (Tasks 4b, 10b and 12b).**
  - The List's Insert ▾ offers every insertable kind on any target. A map row inserted from a single track's List goes into the sequence, and that List switches to the whole sequence (Task 4b). ⌘2 with no track selected shows the whole sequence (Task 4b).
  - `transport.insert_tempo` and `transport.insert_meter` are core chores, like the marker commands: `core-ffi/src/chores.rs` builds the command for both the Co-Producer's preview and the run, so the preview shows exactly what runs (Task 10b).
  - The Transport menu and the ruler's right-click menu run them with the value left to type. The List then shows the new row (Tasks 10b and 12b).

**Tech Stack:** Rust 2024; GPUI at the slice 1 pin; uniffi records in `core-ffi`. No new dependency; `Cargo.lock` doesn't change.

**Spec:** `docs/superpowers/specs/2026-12-03-s88-and-loop-range-design.md` (read it first). The owner approved it on 2026-12-03, with answers on Loop on, two-way follow and the saved Main port. The design holds them, marked "(owner)". Later that day, after a hands-on session with build ac33ca57, the owner added tempo and meter at all times ("it should be visible at all times"; design, "Tempo and meter").
- The diagnosis, with file:line evidence for every finding: `/private/tmp/claude-503/-Users-lattawb-workspace-SVP/1356a9a3-a485-46f6-abef-46c956d44807/scratchpad/s88-diag/diagnosis.md`. That file is in a scratch folder: if it is gone, the design's "Approach" holds everything a task needs.
- The keyboard plan: `docs/superpowers/plans/2026-11-03-kontrol-mk3.md`, Rulings 2–6.
- The Swift app had no loop range. For the keyboard it ran the same core: `git show "swift-parity-baseline:<path>"`, quoted.

## Global Constraints

- **No vendor, DAW or plug-in brand names** in code, UI text, docs, commits or reports. The list is in slice 10q's plan, Global Constraints. Licence notices are exempt.
  - Say "the S-Series MK3 keyboard", or the surface type's existing name, Kontrol MK3.
  - Port-name test strings use the keyboard's own port names, as `tests/kontrol.rs` does (`KONTROL S88 MK3 DAW`, `… Main`). They name no vendor.
- **The UI says "track", never "lane".** GPUI tests press `secondary-` keys.
- **Colours come from theme tokens only:** `no_source_file_keeps_a_colour_literal` stays green.
- **Everything works on Linux** (X11 and XWayland). Linux CI runs the GPUI tests and the e2e offline in a 1152×720 window.
- **Every cargo command runs under a process-group alarm,** with `export PATH="$HOME/.cargo/bin:$PATH"` (macOS has no `timeout`), and that includes `fmt` and `clippy`:
  ```
  CARGO_BUILD_JOBS=4 perl -e '$t=shift;$p=fork;if(!$p){setpgrp(0,0);exec @ARGV}$SIG{ALRM}=sub{kill 9,-$p;exit 142};alarm $t;waitpid($p,0);exit($?>>8)' 3000 cargo test -p vizdaw-app
  ```
  - Use 1500 seconds for one test target or `cargo fmt`, and 3000 for a crate's full tests, the workspace clippy and the e2e.
  - Exit 142 is a hang to diagnose, never a pass.
  - Leave nothing running, and never kill a process you did not start. Run every suite in the foreground.
- **Write the failing test first,** and see it fail for the stated reason.
- **Before every commit,** under the alarm:
  - `cargo fmt --all -- --check`. CI stops there.
  - `cargo clippy --workspace --all-targets -- -D warnings`.
  - The tests the task names.
  - No `#[allow(dead_code)]`, and no unused item waiting for a later task.
- **e2e on the Mac:**
  - Build with `cargo build -p vizdaw-gpui -p vizdaw-scan`.
  - Run with `VIZDAW_E2E_APP=target/debug/vizdaw-gpui VIZDAW_AUDIO=offline cargo test -p vizctl --test e2e_gpui -- --ignored --exact <name>`.
  - New e2e tests go at the end of `crates/vizctl/tests/e2e_gpui.rs`. Wait on conditions, never sleep.
  - **Before the PR,** run the full Mac e2e: `cargo test -p vizctl --test e2e_gpui -- --ignored`.
- **Linux** runs through the box script (`box.sh` in the session's scratch folder; the controller's). Never run builds on the box's main SSD.
- **Safety:**
  - Tests use `temp_home()` and never the real home, `surfaces.json` or support folder.
  - No GUI or screen tools.
  - Never commit `.DS_Store`, `.superpowers/`, generated FFI files, `target/` or brand assets.
  - Don't push.
- **No per-frame writes or session reads.** Render reads cached rows only. A shown mixer reports to the model only when the value it reports changes.
- **Disk:** under 20 GB free (`df -h .`), run `cargo clean -p vizdaw-gpui -p vizdaw-app` first.
- **Review pace (owner):** review loops fix only crashes, data loss and wrong overwrites or results. The rest goes to the backlog.
- **Commit trailers,** on every commit:
  ```
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01QPzFTS3DgR5v1Njo5p5jh7
  ```

## Order, and the files other slices own

Branch `slice-s88`, from `origin/next` 3163a1ea. Slices 10r, 10t, H3 and H4 are being built at the same time. Find places by name, not by line, after a merge.

| Task | Waits for | Files shared with other slices |
|---|---|---|
| 0 Bundle flake | nothing; **first** | none |
| 1 Codec | nothing | none |
| 2 Core: other ports | 1 | `surfaces.rs`: 10r Task 3 and H3 change `load_from` and `service`; this task changes only `check_unit`, `parse_file` and `state` |
| 3 Add Surface | 1 | `sheets/add_surface.rs` (10t: one line) |
| 4 Arrangement selection | 2 | `document/editing.rs` |
| 4b The List: map rows at all times, ⌘2 | nothing | `list/model.rs`, `tests/list_model.rs`, `vizdaw-gpui/tests/list.rs` (10r adds beside them); `document/editing.rs` (Task 4: another function) |
| 5 Core: bank follows | 2 | `session.rs` (10r: other functions) |
| 6 App: mixer reports | 5, and **10t merged into `next`, and `next` into slice-s88** | `mixer_view.rs` (10r, 10t), `shell.rs` |
| 6b Keyboard scrolls the mixer | 6 | `surface_relay.rs`, `mixer_view.rs` |
| 7 Plug-in mode | **the M50 capture**, and 1 | `kontrol.rs` |
| 8 Model | nothing | none |
| 9 Engine and core | 8 | `session.rs` (10r: other functions) |
| 10 Commands | 9 | `commands.rs`, `registry.rs` |
| 10b Insert Tempo and Meter Change | 4b, 10 | `chores.rs`, `diff.rs` (Task 8), `registry.rs` and `commands.rs` (Task 10), `testing.rs` (10r, H3: other functions), `e2e_gpui.rs` (append) |
| 11 Fields | 10, and **the 10t merge** | `transport_bar.rs` (10t) |
| 12 Ruler brace | 10, and **the 10t merge** | `arrangement.rs` (10t, 10r: other functions) |
| 12b Ruler menu | 10b, 12, and **the 10t merge** | `arrangement.rs` (`block_menu_press`; 10t and 10r change other functions) |
| 13 Docs | all but 7 | the checklist, backlog and manual checks (other slices write there too) |

- **Start at once:** Task 0 first (it unblocks the Mac CI), then Tasks 1–5 with 4b, and 8–10. Two implementers can work in parallel: one on 1–5 and 4b, one on 8–10, then 10b.
- **Task 7** runs only once the owner's M50 capture is in. If it is not in when Task 13 starts, Task 13 writes Task 7 out as a backlog row, and the slice merges without it.
- **Pinned icon names:** `tests/icon_names.txt` (10s) pins the names of every scene in `icon_support`. If Task 11 changes it, the only allowed difference is the new "Loop Start" and "Loop End" field rows; if Task 10 or 10b changes it, only their new Transport menu rows. The implementer stops and reports the diff, and **the controller reads it and blesses it** (`VIZDAW_BLESS=1`). Implementers never bless.

## Owner checks this plan asks for

- **M50 (now, with the build the owner already has):** the capture that decides Task 7. Send it to the owner when the slice starts. It is written out in Task 13, Step 2.
- **M51** (the keyboard fixes on hardware), **M52** (the loop range, and tempo and meter changes, by hand on the Mac) and **L64** (the same on Linux, plus the keyboard once H3 is in): after the merge.

## Review Focus

1. **The owner's own `surfaces.json` names the Main port (data loss of a setup).**
   - The file still loads: no `.bad` copy, and no "VizDAW starts with no surfaces".
   - The other units are driven.
   - The keyboard's row is there as "Not driven", with a line under it, and Remove works.
   - The Main port's notes reach an armed track at once.
   - Tests: `a_saved_keyboard_on_its_main_port_loads_disabled_with_a_line` and `a_disabled_keyboards_port_reaches_an_armed_track` (Task 2).
2. **Songs from before this slice (wrong result).**
   - A version-12 song loads with no loop range.
   - It is saved as version 13 with no `loop_range` key, and is otherwise the same.
   - An older build refuses a version-13 song with "newer format".
   - Test: `a_version_12_song_loads_unchanged_and_saves_without_a_loop_range` (Task 8).
3. **A brace drag while the shown sequence changes (wrong overwrite).**
   - The release sets the range of the sequence the drag started on, or none. It never sets another sequence's range.
   - Test: `a_brace_drag_changes_only_its_own_sequence` (Task 12).
4. **A loop range change while recording loop passes (wrong result).**
   - Refused with `Busy` "Stop recording to change the loop range.", and the passes keep wrapping where they did.
   - Test: `the_loop_range_waits_for_recording_to_stop` (Task 9).
5. **The bank following a mixer near its end, or with fewer than 8 strips (wrong result or a panic).**
   - The offset is clamped so that 8 strips show, or 0 when there are fewer.
   - A strip that no longer exists moves nothing.
   - Test: `the_keyboards_bank_is_clamped_at_the_mixers_end` (Task 5).

---

### Task 0: The test-plugin bundle installs from one read of its library (the Mac CI flake)

**Why.** Run 47151739534 failed `core-ffi`'s `mixer_chores` test `task4::parameters_need_a_running_plugin` with a bare `No such file or directory (os error 2)` at `bundle.rs:197`.
- Diagnosis (the controller's scratch folder; if it is gone, this section holds what the task needs): `/private/tmp/claude-503/-Users-lattawb-workspace-SVP/1356a9a3-a485-46f6-abef-46c956d44807/scratchpad/bundle-flake/diagnosis.md`.
- On macOS, every `cargo build` of test-plugins deletes and re-creates `target/test-plugins/debug/libtest_plugins.dylib`, even a build that rebuilds nothing (cargo uplifts by copying there).
- About 20 child test processes run that build back to back. `install()` reads the library outside any lock. A read that lands while the file is gone makes `same_bytes` answer "different". `std::fs::copy(&lib, &bin)` then fails with ENOENT.

**Files:**
- Modify: `crates/test-plugins/src/bundle.rs` only (`install`, `same_bytes`, a new `read_lib`, and a new `#[cfg(test)] mod tests`).

**Interfaces:**
- Produces (private to the module; nothing public changes):
  ```rust
  /// The library's bytes, read once. A missing file is read again every 10 ms,
  /// up to 100 times (a cargo run is re-creating it). Any other error, or a file
  /// still missing after that, is an Err naming `lib`.
  fn read_lib(lib: &Path) -> Result<Vec<u8>, String>;
  /// `install`'s body, with the library and the target directory passed in, so
  /// that the tests can point both at a temporary folder.
  fn install_from(lib: &Path, target: &Path, name: &str, layout: Layout, plist: &str)
      -> Result<PathBuf, String>;
  ```
  `install` becomes `build_lib()?`, then `install_from(&lib, &target, name, layout, plist)`.

- [ ] **Step 1: Reproduce first** (the diagnosis's stress loop), on the Mac, in this worktree. Run it as one foreground script under the alarm, so that the alarm's process-group kill also stops the background builder:
  ```sh
  CARGO_BUILD_JOBS=4 perl -e '$t=shift;$p=fork;if(!$p){setpgrp(0,0);exec @ARGV}$SIG{ALRM}=sub{kill 9,-$p;exit 142};alarm $t;waitpid($p,0);exit($?>>8)' 3000 bash -c '
    cargo test -p core-ffi --test mixer_chores --no-run || exit 1
    ( while :; do cargo build -q -p test-plugins --lib --target-dir target/test-plugins; done ) & B=$!
    trap "kill $B" EXIT
    for i in $(seq 50); do
      cargo test -q -p core-ffi --test mixer_chores 2>&1 | grep -m1 -E "bundle\.rs:[0-9]+|No such file" && { echo "failed on run $i"; break; }
    done'
  ```
  - Expected: a line naming `bundle.rs` or "No such file" within the 50 runs. Put the run number in the report.
  - If no run fails, run the diagnosis's step 2: a loop of `[ -e target/test-plugins/debug/libtest_plugins.dylib ]` beside the same builder, under the same alarm. It shows the gap. Say so in the report and go on: Step 2's first test is the deterministic proof.
- [ ] **Step 2: Write the failing tests** in `bundle.rs`'s new `mod tests`:
  - Each test uses its own folder, `std::env::temp_dir()` joined with the test's name and the process ID, and removes it at the end. No new dependency.
  - The library is any bytes the test writes, such as `b"library v1"`.

  | Test | Asserts |
  |---|---|
  | `a_library_missing_for_a_moment_still_installs` | For `clap_layout` and `vst3_layout`: the library is absent; a thread writes it 50 ms later, to a side file that it then `rename`s into place (cargo's copy is atomic too). `install_from` is `Ok`. The bundle's binary (the bundle itself when the layout is `None`) holds the library's bytes. On Unix its mode `& 0o777` is `0o755`. |
  | `a_library_that_never_appears_is_an_error_naming_it` | `Err` whose text contains the library's path, returned within 5 s |
  | `an_identical_bundle_is_left_alone` | Install twice. The second call leaves the binary untouched: the same `modified()`, and on Unix the same inode (`MetadataExt::ino`). |
  | `a_changed_library_replaces_the_bundle` | Change the library's bytes and install again: the binary holds the new bytes, with mode `0o755` on Unix. |
- [ ] **Step 3: Run** `cargo test -p test-plugins --lib bundle`. Expected:
  - The first test FAILS with "No such file or directory" (today's `fs::copy`).
  - The second FAILS, because today's error does not name the path.
  - The other two pass. They pin today's behaviour.
- [ ] **Step 4: Implement.**
  - `read_lib` as in Interfaces. Only `ErrorKind::NotFound` is retried.
  - `install_from` begins with `let bytes = read_lib(lib)?;`. Both checks compare `std::fs::read(&installed)` with `bytes`. A missing or unreadable bundle still counts as different; a missing library no longer does.
  - The binary is written with `std::fs::write(&bin, &bytes)`, both in the `Some(rel)` layout and in the `None` one. On Unix, it then gets `set_permissions(Permissions::from_mode(0o755))`, the mode that `fs::copy` used to carry over.
  - `same_bytes` is then unused: remove it.
  - Leave `build_lib`, the lock and `copy_tree` as they are. The diagnosis rejected the alternatives:
    - holding `bundle.lock` around cargo breaks once a cold build takes longer than the lock's 60 s;
    - copying from `deps/` breaks under cargo's new build-dir layout on the runner.
- [ ] **Step 5: Run.**
  - Step 2's tests: PASS.
  - Step 1's loop again: nothing in 50 runs.
  - `cargo test -p test-plugins` and `cargo test -p core-ffi --test mixer_chores`: PASS.
  - On Linux (the box script): `cargo test -p test-plugins`: PASS. It covers the CLAP layout `None`.
- [ ] **Step 6: Commit** `fix(test-plugins): install the bundle from one read of its library`.

### Task 1: The codec resends on every mode report and knows the keyboard's other ports

**Files:**
- Modify: `crates/core-surface/src/kontrol.rs` (`is_daw_port`'s neighbour; the `0x05` arm of `control`)
- Test: `crates/core-surface/tests/kontrol_input.rs`, and the `tests` module of `kontrol.rs` if it has one (else `kontrol_input.rs`)

**Interfaces:**
- Produces: `pub fn is_other_keyboard_port(name: &str) -> bool`. It splits `name` into words as `is_daw_port` does, and answers true when the words include `KONTROL` and `MK3` but not `DAW`.

- [ ] **Step 1: Write the failing tests.**
  - `the_keyboards_other_ports_are_known`:
    - true for `KONTROL S88 MK3 Main`, `KONTROL S49 MK3 MIDI 2.0`, `KONTROL S61 MK3 Ext` and `kontrol s88 mk3 main`;
    - false for `KONTROL S88 MK3 DAW`, `IAC Bus 1`, `KONTROL S88 MK2 Main`, `MK3 Main` and `""`.
  - `a_mode_report_vizdaw_already_has_resends_everything`, with `online(&v, 0)`:
    - take one feedback; a second feedback with the same view is empty;
    - input `BF 05 00` (Mixer, which it already is); the next feedback holds the slot-0 name SysEx (`0x48`) and `BF 05 00` again;
    - `k.mode()` is still `Mixer`, and `ignored()` is unchanged.
  - `a_repeated_plugin_report_keeps_the_page_and_resends`: in Plug-in mode with a page shown, `BF 05 01` again keeps the mode and resends the chain SysEx (`0x71`).
- [ ] **Step 2: Run** `cargo test -p core-surface --test kontrol_input`. Expected: compile error (no `is_other_keyboard_port`). Once that function is stubbed, the two resend tests fail on the empty second feedback.
- [ ] **Step 3: Implement.**
  - `is_other_keyboard_port` as above.
  - In the `0x05` arm, values 0 and 1 always call `self.refresh()`. The mode, and clearing `page` on Mixer, still happen only when the mode differs.
- [ ] **Step 4: Run** `cargo test -p core-surface`. Expected: PASS.
- [ ] **Step 5: Commit** `fix(kontrol): every mode report resends the keyboard's state; the keyboard's other ports are known`.

### Task 2: The core refuses the keyboard's other ports; a saved one loads disabled, with a line

**Files:**
- Modify: `crates/core-ffi/src/surfaces.rs`:
  - `check_unit`, `parse_file` and `Registry::state`;
  - `Unit` (`disabled`), `Unit::row`, `SurfaceRow` (`driven`);
  - `publish`, `route`, the greeting (`refresh_and_check`'s hello) and `feedback`/`due`.
- Modify: `crates/vizdaw-app/src/surface_settings.rs` (`status`).
- Test: `crates/core-ffi/tests/kontrol.rs`, `crates/vizdaw-app/tests/surface_settings.rs`

**Interfaces:**
- Consumes: `core_surface::kontrol::is_other_keyboard_port` (Task 1).
- Produces:
  - `fn check_layout(units, kept, kind, input, output, position) -> Result<u8, VizError>`: today's `check_unit` body, renamed.
  - `check_unit`: the new port check, then `check_layout`.
  - `parse_file` calls `check_layout`.
  - `Registry::wrong_keyboard_ports(&self) -> Vec<String>`, added to `state()`'s problems after `shared_names()`.
  - `Unit.disabled: bool`. `parse_file` sets it for a `KontrolMk3` whose input or output is the keyboard's other port, and `add` never sets it.
  - What `disabled` means for the unit:
    - `publish` leaves its input out of the claims' `names` and `inputs`;
    - `route` never hands it bytes;
    - it gets no hello and is never due for feedback;
    - it is saved back as written.
  - `SurfaceRow.driven: bool`, which is `!disabled`.
  - `surface_settings::status` gives "Not driven" when `!driven`, before the connected cases.

- [ ] **Step 1: Write the failing tests** (hold `serial()`, as the neighbours do):

  | Test | Asserts |
  |---|---|
  | `the_main_port_is_refused_for_the_keyboard` | `surface_add(KontrolMk3, MAIN, DAW)`, `(DAW, MAIN)` and `(MAIN, MAIN)` are each `Err(Model)`, with the message (see Step 3) naming `MAIN`; `surface_list()` is empty; `surface_add(Mcu, MAIN, MAIN)` is accepted (only the keyboard type is checked) |
  | `a_saved_keyboard_on_its_main_port_loads_disabled_with_a_line` | write `debug_support_file()` by hand: version 1, an MCU on `M In`/`M Out` and a `kontrol_mk3` on `MAIN`/`MAIN`; `surfaces_load()`: `surface_list()` has both; the keyboard's row has `driven == false`, the MCU's `true`; no `surfaces.json.bad` beside it; `debug_sent(MAIN)` stays empty after `debug_advance(3000)` (no hello); `surfaces_state().problems` holds the line (Step 3) for the keyboard's ID; `surface_remove(<keyboard id>)` succeeds, and the line is gone from the next `surfaces_state()` |
  | `a_disabled_keyboards_port_reaches_an_armed_track` | the same file, loaded; a demo session; arm its instrument track with `MAIN` as its MIDI input, record (as `tests/record.rs` does), `inject_midi(MAIN, note on)`, then `note off`, stop: the pass holds the note; the keyboard's `ignored` stays 0 |
  | `status_says_a_disabled_surface_is_not_driven` (vizdaw-app) | a row with `driven: false` and `connected: true` reads "Not driven" |
  | `the_daw_port_keyboard_is_still_accepted` | the existing `kontrol(&s)` helper's add on `DAW` still works (a pin) |

- [ ] **Step 2: Run** `cargo test -p core-ffi --test kontrol`. Expected: FAIL to compile (no `driven`). Once that field is stubbed, these fail:
  - the refusal test, because the add is accepted;
  - the load test, because the line is missing and a hello is sent;
  - the armed-track test, because the surface claims `MAIN`.
- [ ] **Step 3: Implement.**
  - **Refusal.** For `SurfaceKind::KontrolMk3`, `check_unit` checks the input first, then the output. For the first one where `is_other_keyboard_port` is true, it returns `crate::events::bad` with exactly:
    `“<port>” is not the keyboard’s “DAW” port: choose its “DAW” port for input and output. Its “Main” port stays a MIDI keyboard for your tracks.`
  - **Load line.** `wrong_keyboard_ports` gives one line per such unit. It names the first offending port, in the format the Settings row matches (`surface <id>: `):
    `surface <id>: “<port>” is not the keyboard’s “DAW” port, so its keys reach no track: remove this surface and add it again with its “DAW” port.`
  - A loaded unit on such a port is disabled as in Interfaces (owner, design Ruling 3). It still counts toward `MAX_SURFACES` and holds its ID.
- [ ] **Step 4: Run** `cargo test -p core-ffi --test kontrol --test surfaces --test record`, `cargo test -p core-ffi --lib surfaces`, and `cargo test -p vizdaw-app --test surface_settings`. Expected: PASS.
- [ ] **Step 5: Commit** `fix(surfaces): the keyboard's Main port is refused; a saved one loads disabled and leaves the keys to the tracks`.

### Task 3: Add Surface offers the keyboard only its DAW port

**Files:**
- Modify: `crates/vizdaw-app/src/surface_settings.rs`; `crates/vizdaw-gpui/src/sheets/add_surface.rs` (the pickers read `draft_ports()` instead of `ports()`)
- Test: `crates/vizdaw-app/tests/surface_settings.rs`, `crates/vizdaw-gpui/tests/settings_surfaces.rs`

**Interfaces:**
- Consumes: `vizdaw_ffi`'s re-export of `core_surface::kontrol::is_other_keyboard_port`. Add `pub use core_surface::kontrol::is_other_keyboard_port;` in `core-ffi/src/surfaces.rs` if the app cannot reach `core_surface`. The app calls this pure function directly, as it calls `vizdaw_ffi::overviews::check_columns`.
- Produces: `SurfaceSettings::draft_ports(&self) -> SurfacePortsRow`. It is `ports()` with every name for which `is_other_keyboard_port` is true removed from both lists, while the draft's kind is `KontrolMk3`. For any other kind, and with no draft, it is `ports()` unchanged.

- [ ] **Step 1: Write the failing tests.**
  - `the_keyboards_pickers_leave_out_its_other_ports` (vizdaw-app, `FakeCore` ports `[DAW, MAIN, "IAC Bus 1"]`):
    - after `set_draft_kind(KontrolMk3)`, `draft_ports().sources` is `[DAW, "IAC Bus 1"]`, and the same for destinations;
    - after `set_draft_kind(Mcu)`, all three are listed.
  - `a_refused_main_port_shows_in_the_sheet` (vizdaw-gpui): with a `FakeCore` whose `surface_add` answers the Task 2 message, set the draft input to `MAIN` through `set_draft_input` and press Add. The sheet stays open and shows the message.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test surface_settings` and `cargo test -p vizdaw-gpui --test settings_surfaces`. Expected: FAIL (no `draft_ports`).
- [ ] **Step 3: Implement** `draft_ports`, and use it for both pickers and their faces in `add_surface.rs`.
- [ ] **Step 4: Run** both test targets. Expected: PASS.
- [ ] **Step 5: Commit** `feat(surfaces): Add Surface offers the keyboard only its DAW port`.

### Task 4: A track picked in the arrangement selects its strip for the surfaces

**Files:**
- Modify: `crates/vizdaw-app/src/document/editing.rs` (`set_selection`)
- Test: `crates/vizdaw-app/tests/document.rs`, `crates/vizctl/tests/e2e_gpui.rs` (append)

**Interfaces:**
- Consumes: `StripFocus::strip_of` (`vizdaw-app/src/view.rs`); `DocumentModel::set_selected_strips`; `FakeCore::surface_selections()`.
- Produces: no new public item.

- [ ] **Step 1: Write the failing tests** (vizdaw-app, the demo fake):

  | Test | Asserts |
  |---|---|
  | `a_track_picked_in_the_arrangement_selects_its_strip` | `select_track(<Chords>)`: `surface_selections().last()` is `[<the strip Chords plays through>]` (compute it with `StripFocus::strip_of` over the fake's mixer and destinations); `selected_strips()` is the same set |
  | `several_tracks_select_their_strips` | `select_track(a)`, then `select_track(b, extend)`: the strips of both, once each, even when they share a strip |
  | `a_track_with_no_strip_keeps_the_strip_selection` | an external-MIDI track (script one with `midi_dest` of an `external` destination): the strip selection and `surface_selections()` are unchanged |
  | `a_time_range_alone_sends_nothing_new` | `set_time_range(..)` with the tracks unchanged: no new `set_surface_selection` call |

- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test document`. Expected: the first two FAIL (no call).
- [ ] **Step 3: Implement** in `set_selection`'s `Ok` path.
  - Act only when the selection's tracks of the shown sequence differ from before.
  - Map them with `StripFocus::strip_of`. Read the strips and destinations from `self.mixer()` when it is there, else from `session.mixer()` and `session.destinations()`. That read happens on a selection change, never per frame.
  - An empty result leaves the strip selection alone. Otherwise call `set_selected_strips` with the set.
- [ ] **Step 4: Append the e2e `gpui_the_keyboard_follows_the_arrangement_and_refuses_its_main_port`:**
  - `start_demo`, then `surface.add` with `kontrol_mk3` on `KONTROL S88 MK3 Main` for both ports: refused, and the message names the "DAW" port.
  - Add it on `KONTROL S88 MK3 DAW`, and `surface.inject` `bf 01 04`.
  - `select_chords`. Wait until `state.get surfaces`' `feedback[0].messages` holds `core_surface::midi::hex(&sysex(0x42, 1, <slot of Chords' strip>, &[]))`. Find the slot by Chords' strip's index in `state.get mixer`'s display order (master excluded).
- [ ] **Step 5: Run** `cargo test -p vizdaw-app`, `cargo test -p vizdaw-gpui`, and the e2e on the Mac with `gpui_drives_the_mixer_from_a_kontrol_mk3` beside it. Expected: PASS.
- [ ] **Step 6: Commit** `fix(surfaces): a track picked in the arrangement is the keyboard's selected strip`.

### Task 4b: The List offers tempo, meter and marker rows at all times; ⌘2 with no track selected shows the whole sequence (owner, 2026-12-03)

**Owner decision (2026-12-03, after a hands-on session with build ac33ca57): "it should be visible at all times."** This is a deliberate change from Swift, and the code comments say so:
- Swift's List hid Tempo, Meter and Key, and Marker from Insert ▾ unless it showed the whole sequence. The port kept that rule in `list_insert_kinds_in`.
- Swift's ⌘1–⌘4 kept an open detail's target (`S/AppCommands.swift:194-197`), as `show_detail` does today. So ⌘2 after clearing the track selection still showed "Sequence 1 › Inst 2".

**Files:**
- Modify: `crates/vizdaw-app/src/list/model.rs` (`list_insert_kinds_in`; `list_insert_in`; a new `list_show_sequence_in`; `INSERT_MAP_NEEDS_SEQUENCE` removed); `crates/vizdaw-app/src/list/mod.rs` (that constant's re-export); `crates/vizdaw-app/src/document/editing.rs` (`show_detail`)
- Test: `crates/vizdaw-app/tests/list_model.rs`, `crates/vizdaw-app/tests/detail.rs`, `crates/vizdaw-gpui/tests/list.rs`

**Interfaces:**
- Consumes: `DocumentModel::update_detail_in`, `slot_states`, `slots_changed`; `DetailState::set_lanes`.
- Produces:
  - `list_insert_kinds_in(slot)`: all of `ListKind::INSERTABLE` whenever `slot` has a list target.
  - The new helper:
    ```rust
    /// `slot`'s detail shows the whole of sequence `seq`, with no track
    /// filter and no cursor (through `update_detail_in`, then
    /// `slots_changed(before)`).
    pub(crate) fn list_show_sequence_in(&mut self, slot: DetailSlot, seq: u64);
    ```
    Slice 10r's `list_open_reference_in` makes the same three changes. If 10r is merged first, it calls this helper instead.
  - `list_insert_in` with Tempo, Meter or Marker on a single-track target:
    - the row goes into the target's sequence, as on a whole-sequence List, with today's tick rule (the cursor row's tick, else the stopped transport's, else the target's start);
    - once the edit succeeds, `list_show_sequence_in(slot, seq)` runs, and the cursor goes to the new row, found as today (the first row of that kind at or after the tick);
    - a refused insert switches nothing; for example, a meter change already at the next barline leaves the status `INSERT_METER_TAKEN`.
  - `show_detail(kind)`: for `DetailEditorKind::List`, while the selection has no track (`selection.lanes` is empty) and a sequence is shown, the target is `EditorTarget::Sequence { seq: <the shown one> }`, even when a detail is open.
    - Every other case keeps today's rule: the open detail's target, else `detail_target()`.
    - The other editors (⌘1, ⌘3, ⌘4) and torn-off windows (`set_window_kind`) are unchanged.

- [ ] **Step 1: Write the failing tests.**

  | Test | Asserts |
  |---|---|
  | `insert_offers_tempo_meter_and_marker_on_a_track` (list_model) | on `lane_target()`, `list_insert_kinds()` equals `ListKind::INSERTABLE` |
  | `a_tempo_inserted_in_a_track_list_goes_into_the_sequence` | on `lane_target()`, with the cursor on a row at tick `t`: `list_insert(Some(Tempo))` makes one edit, `SetTempo { seq: 3, .. }`, with a point at `t`. `list_target()` is `Sequence { seq: 3 }`, the cursor is on the new Tempo row, and `list_filter()` is unchanged. |
  | `a_meter_inserted_in_a_track_list_goes_to_the_next_barline` | the same with Meter, at a tick inside a bar: the entry is at the next barline. A second insert at the same tick makes no edit, and the status is `INSERT_METER_TAKEN`. |
  | `a_marker_inserted_in_a_track_list_goes_into_the_sequence` | one `SetMarkers` edit with "Marker N" at the tick; the List shows the sequence |
  | `a_refused_map_insert_keeps_the_track_list` | `set_edit_error(Some(..))`, then insert Tempo: the target stays `lane_target()` |
  | `the_list_with_no_track_selected_shows_the_whole_sequence` (detail.rs) | `open_detail(Lane { seq: 3, lane: 31 }, Some(PianoRoll))` with no track selected; `show_detail(List)` gives a List on `Sequence { seq: 3 }`. `commands::run("editors.list", ..)` does the same. |
  | `the_other_editors_keep_the_open_target` | no track selected, a List open on a track: `show_detail(PianoRoll)` stays on that track |
  | `the_insert_menu_lists_every_kind_on_a_track` (vizdaw-gpui, `list_view`) | Insert Kind's menu items are every `INSERTABLE` title in order, including "Tempo", "Meter and Key" and "Marker". Clicking "Tempo" makes one `SetTempo` edit, and the table then shows the whole sequence. |

  Update the tests that pinned Swift's rules. Never loosen an assertion:
  - `insert_repeats_the_last_kind` (list_model): drop the step that expected Tempo to be refused on a track (the new tests cover it). Keep the rest.
  - `the_bar_inserts_and_chooses_columns_and_kinds` (vizdaw-gpui): the expected menu becomes every `INSERTABLE` title.
  - `another_target_drops_the_piano_roll_lanes_but_keeps_the_rest` (detail.rs) opens a track's detail with no track selected, then calls `show_detail(List)`. Select track 31 first, which is the setup it means. Give any other test that does the same the same one-line fix, for example `a_chart_that_stops_showing_drops_its_stroke` in `strip_chart_model.rs` if it fails. List each one in the report.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test list_model --test detail` and `cargo test -p vizdaw-gpui --test list`. Expected: FAIL.
  - The kinds tests fail because the map kinds are missing.
  - The insert tests fail with the status "Open the whole sequence to add tempo, meter or marker rows." and no edit.
  - The ⌘2 test fails because the target stays the track.
- [ ] **Step 3: Implement** as in Interfaces. Remove `INSERT_MAP_NEEDS_SEQUENCE` and its re-export. Each changed function's doc says what Swift did and that this is the owner's change.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app`, `cargo test -p vizdaw-gpui`, and the e2e tests `gpui_the_list_edits_inserts_and_deletes` and `gpui_blocks_select_and_open_in_the_list`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(list): tempo, meter and marker rows from any List; ⌘2 with no track selected shows the whole sequence`.

### Task 5: The core moves the keyboard's bank to the shown mixer's first strip

**Files:**
- Modify: `crates/core-ffi/src/surfaces.rs` (a `follow_mixer` function next to `focus`); `crates/core-ffi/src/session.rs` (`set_surface_mixer`; `focus_surfaces`; the surfaces part of `Inner` gains `mixer_first: Option<StripId>`)
- Test: `crates/core-ffi/tests/kontrol.rs`

**Interfaces:**
- Produces:
  ```rust
  // core-ffi/src/session.rs, in the #[uniffi::export] impl with set_surface_selection
  /// The first strip the app's shown mixer shows (None: no mixer shows). While this
  /// session has the surfaces, every Kontrol MK3's bank starts there, clamped so that
  /// 8 strips show; hidden, the banks stay. An unknown strip moves nothing.
  pub fn set_surface_mixer(&self, first: Option<u64>) -> Result<(), VizError>;
  // core-ffi/src/surfaces.rs
  /// While `id` has the focus: `Some(first)` sets every Kontrol group's offset to
  /// `first` (clamped to `strips`), refreshes the units of a group that moved, and
  /// marks the registry as following a mixer; `None` ends following and moves nothing.
  /// False: not focused, so nothing changed.
  pub(crate) fn follow_mixer(id: u64, first: Option<usize>, strips: usize) -> bool;
  ```

- [ ] **Step 1: Write the failing tests** (add 12 buses, as `track_navigation_moves_the_kontrols_own_bank_with_the_selection` does; `strips = s.mixer().unwrap().strips`, display order):

  | Test | Asserts |
  |---|---|
  | `the_keyboards_bank_follows_the_shown_mixer` | `set_surface_mixer(Some(strips[4].id))`; after `feed(&s)`, slot 0's name SysEx (`0x48`, index 0) is `strips[4]`'s name; an MCU added beside it still shows `strips[0]` in its slot 0 |
  | `the_keyboards_bank_is_clamped_at_the_mixers_end` | `Some(<the last strip>)`: slot 0 shows `strips[len - 8]`; on a demo with fewer than 8 strips, slot 0 shows `strips[0]`; `Some(999_999)` changes nothing |
  | `a_hidden_mixer_leaves_the_bank` | `Some(strips[4])`, then `None`: slot 0 still shows `strips[4]` |
  | `the_keyboards_own_bank_buttons_still_move_it` | after `Some(strips[4])`, inject `BF 31 01` (bank right): slot 0 shows `strips[12]`, or the clamp |
  | `a_background_songs_mixer_moves_no_bank` | two sessions; `b.set_surface_mixer(Some(..))` while `a` has the focus: nothing moves; `b.focus_surfaces()`: the bank moves to `b`'s strip |

- [ ] **Step 2: Run** `cargo test -p core-ffi --test kontrol`. Expected: FAIL to compile.
- [ ] **Step 3: Implement.**
  - `set_surface_mixer` stores the strip in `mixer_first`, and stores `None` for an unknown strip. It calls `follow_mixer` with the strip's index in `display_order` (or `None`) and the order's length.
  - The registry keeps `following: bool`, set and cleared only by `follow_mixer`. Task 6b reads it.
  - `focus_surfaces` does the same after it takes the focus, before its feed.
  - `follow_mixer` touches only `Group::Kontrol` banks: `offset = first`, then `Bank::clamp`, and `refresh()` on that group's units if the offset changed.
- [ ] **Step 4: Run** the crate's full tests. Expected: PASS.
- [ ] **Step 5: Commit** `feat(surfaces): the keyboard's bank follows the mixer VizDAW shows`.

### Task 6: A shown mixer tells the core its first strip

**Files:**
- Modify: `crates/vizdaw-app/src/session.rs` (`CoreCalls`, `LiveCore`); `testing.rs` (`FakeCore`); `crates/vizdaw-gpui/tests/control_files.rs` (`PanickyCore`); `crates/vizdaw-app/src/mixer/mod.rs` (`DocumentModel::set_mixer_shown`); `crates/vizdaw-gpui/src/mixer_view.rs` (`gather`, `Gathered`, `MixerView`); `crates/vizdaw-gpui/src/shell.rs` (`place_mixer`)
- Test: `crates/vizdaw-app/tests/mixer_model.rs`, `crates/vizdaw-gpui/tests/mixer.rs`

**Interfaces:**
- Consumes: `Session::set_surface_mixer` (Task 5).
- Produces:
  - `CoreCalls::set_surface_mixer(&self, first: Option<u64>) -> Result<(), VizError>`, with no default body.
  - `FakeCore::surface_mixers(&self) -> Vec<Option<u64>>`, every call in order.
  - `DocumentModel::set_mixer_shown(&mut self, placement: MixerPlacement, first: Option<u64>)`. It keeps one value per placement. The value that counts is the Window's, else the View's, else the Pane's; `Strip` is ignored. It calls the core only when the value that counts changes.

- [ ] **Step 1: Write the failing tests.**

  | Test | Asserts |
  |---|---|
  | `the_shown_mixer_that_counts_reaches_the_core` (vizdaw-app) | `set_mixer_shown(Pane, Some(5))` gives `[Some(5)]`; `(Window, Some(7))` adds `Some(7)`; `(Pane, Some(6))` adds nothing; `(Window, None)` adds `Some(6)`; `(Pane, None)` adds `None`; `(Strip, Some(1))` adds nothing; the same value twice adds nothing |
  | `a_scrolled_mixer_reports_its_first_strip` (vizdaw-gpui, the Mixer window over a fake with 12 strips) | after the first draw, `surface_mixers().last()` is `Some(<first strip>)`; `scroll_to(<x of strip 5's left edge>, 0)` and a draw report strip 5's ID once; a second draw with no scroll reports nothing new; closing the window reports `None` |
  | `the_channel_strip_pane_reports_nothing` | only the left pane's strip shows: no call |

- [ ] **Step 2: Run** both test targets. Expected: FAIL to compile.
- [ ] **Step 3: Implement.**
  - `gather` fills `Gathered.first_audio: Option<u64>`: the first `MixerColumn::Audio` column (not master), left to right, with `left + StripLayout::WIDTH / 2 >= scroll.0` and `left < scroll.0 + view.0`.
  - `MixerView` keeps `reported: Option<Option<u64>>`, and reports through `set_mixer_shown(placement, first_audio)` where it stores `g.scroll` back, only when the value differs. If the store cannot be updated during render, defer the call.
  - `place_mixer(p, false)` reports `(p, None)` when its slot held a view.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app` and `cargo test -p vizdaw-gpui`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(mixer): the shown mixer's first strip reaches the surfaces`.

### Task 6b: The keyboard's Bank and Track buttons scroll the shown mixer (owner, 2026-12-03)

**Rule:** while a mixer shows, its first visible strip is the one source of truth for where the bank starts.
- The keyboard's press moves the bank at once, and asks the app to scroll the mixer there.
- The mixer's report then settles the bank: Task 6's path, unchanged.
- No side acts on a value it already has, so nothing echoes.

**Files:**
- Modify: `crates/core-ffi/src/surfaces.rs` (`SurfaceEventRow::ScrollMixer`; `unit_actions`' `Bank`/`Channel` arm); `crates/core-ffi/src/session.rs` (where the registry's acts become surface events: the offset becomes a strip ID through `display_order`)
- Modify: `crates/vizdaw-app/src/surface_relay.rs` (`RelayStep::ScrollMixer`); `crates/vizdaw-app/src/mixer/mod.rs` (`DocumentModel::scroll_mixer_to`, `take_mixer_scroll`); `crates/vizdaw-gpui/src/mixer_view.rs` (the placement that counts takes the request)
- Test: `crates/core-ffi/tests/kontrol.rs`, `crates/vizdaw-app/tests/surface_relay.rs`, `crates/vizdaw-gpui/tests/mixer.rs`

**Interfaces:**
- Consumes: Task 5's `follow_mixer` and `following`; Task 6's `set_mixer_shown`, the placement order, and `MixerView::scroll_to`.
- Produces:
  - `SurfaceEventRow::ScrollMixer { strip: u64 }`: the strip now first in a Kontrol's bank. It is emitted only when a Kontrol's `Bank` or `Channel` action moved its group's offset while the registry was `following` for the focused session.
  - `DocumentModel::scroll_mixer_to(&mut self, strip: u64)`: a request for the placement that counts (Window, then View, then Pane). With no mixer shown, it does nothing.
  - `DocumentModel::take_mixer_scroll(&mut self, placement: MixerPlacement) -> Option<u64>`: taken once by that placement's view.
  - In `MixerView`, a taken request scrolls so that the strip's column is the first visible one, `scroll_to(<column left> − PADDING, y)`. `gather` clamps that to the room.

- [ ] **Step 1: Write the failing tests.**

  | Test | Asserts |
  |---|---|
  | `a_bank_press_asks_the_mixer_to_scroll` (core-ffi; 12 buses, `set_surface_mixer(Some(strips[0]))`) | inject `BF 31 01`: `take_surface_events()` holds `ScrollMixer { strip: strips[8].id }`, and slot 0 shows `strips[8]` at once; `BF 31 7F` gives `strips[0]` |
  | `a_track_press_past_the_bank_scrolls_by_one` | selection on `strips[7]`, bank at 0: `BF 30 01` gives `Select { strips[8] }` and `ScrollMixer { strips[1] }` |
  | `a_bank_press_at_the_end_asks_nothing` | bank already at the clamp: `BF 31 01` gives no `ScrollMixer`, and nothing moves |
  | `with_no_mixer_shown_the_bank_moves_alone` | `set_surface_mixer(None)`: `BF 31 01` moves the bank and gives no `ScrollMixer` (today's behaviour) |
  | `the_mixers_report_never_comes_back_as_a_scroll` | after a press, `set_surface_mixer(Some(strips[8]))` (the report) and `feed`: no new event, no refresh (feedback holds nothing new); a report of `strips[6]` (the mixer could not reach 8) moves slot 0 to `strips[6]` and gives no event |
  | `the_relay_scrolls_the_mixer_that_counts` (vizdaw-app) | with Window and Pane shown, `ScrollMixer { 9 }` makes `take_mixer_scroll(Window) == Some(9)`, once; `take_mixer_scroll(Pane) == None` |
  | `a_bank_press_scrolls_the_shown_mixer_by_8` (vizdaw-gpui, the Mixer window over a fake with 20 strips) | relay `ScrollMixer { <strip 8> }`; after a draw, `scroll().0` puts strip 8's column first, and `surface_mixers()` gains exactly `Some(<strip 8>)`; two more draws add nothing |
  | `a_scroll_moves_the_keyboard` | `scroll_to` strip 3's column: `surface_mixers()` gains `Some(<strip 3>)` once |
  | `a_press_and_a_scroll_in_one_frame_settle_once` | relay `ScrollMixer { <strip 8> }` and `scroll_to(<strip 3's column>)` before one draw: exactly one new report, the mixer's position after the draw (the hand scroll, applied after the request); two more draws add nothing |
  | `a_track_button_selects_the_strip_in_the_mixer` (vizdaw-app) | relay `Select { s }`: `selected_strips() == {s}` (a pin of today's path) |

- [ ] **Step 2: Run** `cargo test -p core-ffi --test kontrol`, `cargo test -p vizdaw-app --test surface_relay` and `cargo test -p vizdaw-gpui --test mixer`. Expected: FAIL to compile.
- [ ] **Step 3: Implement.**
  - **Core.** In the `Bank`/`Channel` arm, after `shift`, compare the group's offset with its value before. When it moved, the group is `Group::Kontrol` and the registry is `following`, push an act that the session turns into `ScrollMixer { strip: display_order[offset] }`.
  - **Relay.** `RelayStep::ScrollMixer` calls `scroll_mixer_to`.
  - **Mixer view.** It takes its request at the start of a draw, before the hand scroll of that frame is applied. A hand scroll then wins, and the report goes out once, from the draw.
- [ ] **Step 4: Run** `cargo test -p core-ffi`, `cargo test -p vizdaw-app` and `cargo test -p vizdaw-gpui`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(surfaces): the keyboard's Bank and Track buttons scroll the shown mixer`.

### Task 7: Plug-in mode as the keyboard really sends it (after the M50 capture)

**Gate:** start only when the owner has sent M50's capture. Paste it into this task (bytes, port and step) before Step 1, and pick the row below that it matches. Never guess bytes.

**Files:**
- Modify: `crates/core-surface/src/kontrol.rs` (`control` or `command`, `send_state`, `send_page`), and for row D also `crates/core-ffi/src/surfaces.rs` (`due`, `Due.page`) and `crates/core-ffi/src/session.rs` (`feed_surfaces`, `surface_view`)
- Test: `crates/core-surface/tests/kontrol_input.rs`, `kontrol_feedback.rs`, `crates/core-ffi/tests/kontrol.rs`

| Capture on the DAW port, when Plug-in is pressed | Change | Tests |
|---|---|---|
| A: `BF 05 01` (and `BF 05 00` for Mixer) | None in the codec. Task 4 was the gap. | `the_captured_mode_bytes_switch_modes`: the captured bytes, pinned as today's behaviour |
| B: another CC or value | The `0x05` arm becomes the captured CC and values (Task 1's resend rule kept), and the echo in `send_state` sends the same. | `the_captured_plugin_bytes_enter_plugin_mode`, `the_captured_mixer_bytes_leave_it`, and the echo in `kontrol_feedback.rs` |
| C: a SysEx | A `command` arm for the captured command and value, with the same effect as the `0x05` arm. | as B, with the SysEx |
| D: nothing on the DAW port | The keyboard waits for the host. `send_page`'s chain message (`CMD_CHAIN` and the instance name) is also sent in Mixer mode for the selected strip. `due.page` holds for a Kontrol in either mode. | `the_chain_is_announced_in_mixer_mode`; `a_selected_strip_with_an_instrument_announces_it` (core-ffi) |
| E: bytes only on the Main port | Stop and ask the owner: the protocol is not what plan 5f-4 assumed. Write a backlog row with the capture. | none |

- [ ] **Step 1:** write the row's failing tests with the captured bytes verbatim.
- [ ] **Step 2: Run** `cargo test -p core-surface --test kontrol_input`. Expected: FAIL (except row A, a pin).
- [ ] **Step 3:** implement the row's change, and nothing else.
- [ ] **Step 4: Run** `cargo test -p core-surface -p core-ffi --test kontrol`. Expected: PASS.
- [ ] **Step 5: Commit** `fix(kontrol): Plug-in mode as the keyboard sends it (owner capture M50)`.

### Task 8: The model keeps a loop range per sequence (format version 13)

**Files:**
- Modify: `crates/core-model/src/sequence.rs`; `command/sequence.rs`; `rules.rs` (`validate`); `file.rs` (`VERSION`, `MIGRATIONS`); `diff.rs` (`sequences`)
- Test: `crates/core-model/tests/cmd_sequence.rs`, `file.rs`, `diff.rs`

**Interfaces:**
- Produces:
  ```rust
  // core-model/src/sequence.rs
  /// A loop range `[start, end)` in ticks of its sequence.
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
  #[serde(deny_unknown_fields)]
  pub struct LoopRange { pub start: Tick, pub end: Tick }
  impl LoopRange {
      /// 0 <= start < end <= MAX_TICKS (`ModelError::range` naming `loop_range`).
      pub fn check(&self) -> Result<()>;
  }
  // on Sequence, after `length`:
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub loop_range: Option<LoopRange>,
  // command/sequence.rs; name "Set Loop Range"
  SequenceCmd::SetLoopRange { seq: SeqId, range: Option<LoopRange> }
  // file.rs
  pub fn migrate_v12_to_v13(v: Value) -> Result<Value>; // returns v unchanged
  ```

- [ ] **Step 1: Write the failing tests.**

  | Test | Asserts |
  |---|---|
  | `set_loop_range_sets_and_clears_in_one_step` | set `[2 bars, 4 bars)` on the demo's song, then `None`; each is one history step named "Set Loop Range"; undo restores the previous value each time |
  | `a_bad_loop_range_is_refused` | `start == end`, `start > end`, `start < 0` and `end > MAX_TICKS`: each `Err(Range)`, document unchanged |
  | `duplicate_sequence_keeps_the_loop_range` | the copy has the same range |
  | `a_version_12_song_loads_unchanged_and_saves_without_a_loop_range` | a v12 fixture (`from_json`) loads; every sequence's `loop_range` is `None`; saved text has `"version": 13` and no `loop_range`, and is otherwise equal to a save of the same document before this change (compare the parsed JSON with `version` removed) |
  | `a_loop_range_round_trips` | set, save, load: equal; the JSON has `"loop_range": {"start": …, "end": …}` on that sequence only |
  | `a_file_with_a_bad_loop_range_is_refused` | `end <= start` in the JSON: load fails with the integrity error naming `loop_range` |
  | `the_preview_names_a_loop_range_change` (diff) | set: `item("Sequence 1, Song", "loop set to 3.1.0 to 5.1.0")`; changed: the same with the new ends; cleared: `item("Sequence 1, Song", "loop range removed")`. Positions use `meter.tick_to_bbu(t, 960)` as `bar.beat.unit` |

  Update the tests that pin `VERSION == 12` to 13.
- [ ] **Step 2: Run** `cargo test -p core-model`. Expected: FAIL to compile.
- [ ] **Step 3: Implement** as in Interfaces. `validate` runs `check()` on every set range. The migration's doc comment follows `migrate_v10_to_v11`'s: an optional field, so the document is unchanged, and the bump makes an older build answer "newer format".
- [ ] **Step 4: Run** `cargo test -p core-model`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(model): a loop range per sequence, one undo step, format version 13`.

### Task 9: The engine loops the range; the core edits and reports it

**Files:**
- Modify: `crates/core-engine/src/schedule/compile.rs` (`loop_range`); `crates/core-engine/src/transport.rs` (`play`); `crates/core-ffi/src/edit.rs` (`SequenceEdit`, `to_command`); `events.rs` (`SequenceInfo`, where it is filled); `session.rs` (`check_records`, the `set_loop` doc); `control.rs` (`ControlResult::Document`, its JSON); `crates/vizdaw-gpui/src/control.rs` (fills `loop_range` where it fills `markers`)
- Test: `crates/core-engine/tests/transport.rs`, `schedule.rs`; `crates/core-ffi/tests/transport.rs`

**Interfaces:**
- Consumes: Task 8's `LoopRange`, `SetLoopRange`.
- Produces:
  - `SequenceEdit::SetLoopRange { seq: u64, range: Option<crate::selection::TickRange> }`.
  - `SequenceInfo.loop_range: Option<TickRange>`.
  - `pub const RECORDING_LOOP: &str = "Stop recording to change the loop range.";` in `core-ffi/src/session.rs`.
  - `ControlResult::Document.loop_range: Option<TickRange>`, written as `"loop_range": {"start", "end"}` or `null`.

- [ ] **Step 1: Write the failing tests.**

  | Test | Asserts |
  |---|---|
  | `a_set_range_is_the_schedules_loop` (engine, `schedule.rs`) | compile a sequence with `[1 bar, 3 bars)`: `loop_range == Some((frame(1 bar), frame(3 bars)))`; without one, it is as today |
  | `play_inside_a_loop_past_the_end_starts_there` (engine, `transport.rs`) | `loop_range = (100, 200)`, `pos = 150`, `length = 120`, `play(120)`: `pos` stays 150; with no loop it goes to 0 as today |
  | `a_loop_range_wraps_at_its_end` (core-ffi, after `loop_wraps_to_bar_one`) | edit `[2 BAR, 3 BAR)` on the demo's song, `set_loop(true)`, locate `3 BAR - PPQ / 4`, play, `ms(400)`: the tick is in `[2 BAR, 3 BAR)` |
  | `a_range_set_while_looping_moves_the_loop` | looping bar 1 to the end, play from `BAR`; edit `[BAR, 2 BAR)`; locate `2 BAR - PPQ / 4`, `ms(400)`: the tick is in `[BAR, 2 BAR)` |
  | `clearing_the_range_loops_to_the_end_again` | after a clear, the `loop_wraps_to_bar_one` case holds |
  | `the_loop_range_waits_for_recording_to_stop` | start a recording (as `tests/record.rs` does); the edit is `Busy` with `RECORDING_LOOP`; the sequence's range is unchanged |
  | `sequence_info_has_the_loop_range` | `sequence_info(song).loop_range` is `None`, then the edited range |

- [ ] **Step 2: Run** `cargo test -p core-engine --test schedule --test transport` and `cargo test -p core-ffi --test transport`. Expected: FAIL to compile.
- [ ] **Step 3: Implement.**
  - `compile.rs`: the sequence's range in frames when it is set and `end > start`, else today's `(bar1, length)` rule.
  - `play`: keep `pos` when it is inside `active_loop()`.
  - `check_records`: a `SetLoopRange` while `recording`, `finishing` or a pass waits gives `Busy` `RECORDING_LOOP`.
  - `set_loop`'s doc: "Loops the sequence's loop range, else bar 1 to its end."
  - `FakeCore` takes the same rule in Task 10.
- [ ] **Step 4: Run** the full tests of `core-engine` and `core-ffi`, and the real-time allocation tests (`rt_alloc*`). Expected: PASS.
- [ ] **Step 5: Commit** `feat(engine): Loop plays the sequence's loop range; the core edits and reports it`.

### Task 10: Set, clear and from-selection commands, for the menu, the channel and the Co-Producer

**Files:**
- Modify: `crates/core-control/src/registry.rs` (three entries right after `transport.loop`); `co_producer.rs` (`PREVIEWABLE`, `admit_planned`); `crates/vizdaw-app/src/commands.rs` (`TRANSPORT_COMMANDS`, `run`, the enabled rules); `crates/vizdaw-app/src/document.rs` (the loop functions, next to `toggle_loop`); `testing.rs` (`FakeCore::edit`, `waits` rule)
- Test: `crates/core-control/tests/co_producer.rs`, `crates/vizdaw-app/tests/transport_commands.rs`, `co_producer_commands.rs`, `crates/vizctl/tests/e2e_gpui.rs` (append)

**Interfaces:**
- Consumes: Task 9's `SequenceEdit::SetLoopRange`, `SequenceInfo.loop_range`.
- Produces:
  - **Registry entries:**
    - `transport.set_loop_range`: `key_only`, `Class::Change`. Params: `seq` (`opt_id_param`, "The sequence (default: the shown one)."), `start` and `end` (`Int { min: 0, max: MAX_TICK }`, required, "In ticks."). Title "Set Loop Range".
    - `transport.clear_loop_range`: a menu item "Clear Loop Range", `Class::Remove`, param `seq` (optional).
    - `transport.loop_to_selection`: a menu item "Set Loop to Selection", `Class::Refused`, no params.
    - None has a default key.
  - **`DocumentModel`:**
    ```rust
    /// The shown sequence's loop range, if one is set.
    pub fn loop_range(&self) -> Option<TickRange>;
    /// Bar 1 to the shown sequence's length; None for a length of 0 or no sequence.
    pub fn default_loop(&self) -> Option<TickRange>;
    /// One undo step "Set Loop Range"; false with the status saying why.
    pub fn set_loop_range(&mut self, seq: u64, range: Option<TickRange>) -> bool;
    /// The range edit as `set_loop_range`; when it succeeded, Loop is turned on if it
    /// was off (owner: a new brace, Set Loop to Selection). Loop's on/off is session
    /// state, not an undo step, as for the Loop button today.
    pub fn set_loop_range_and_loop(&mut self, seq: u64, range: TickRange) -> bool;
    /// The time selection as the shown sequence's range, through
    /// `set_loop_range_and_loop`; NEEDS_RANGE without one.
    pub fn loop_to_selection(&mut self) -> bool;
    ```

- [ ] **Step 1: Write the failing tests.**

  | Test | Asserts |
  |---|---|
  | `loop_range_commands_preview_with_a_sequence` (core-control) | both are in `PREVIEWABLE`; a planned `transport.set_loop_range` without `seq` is refused with "name the sequence's `seq`"; with `seq` it is admitted; `command.run` of it on the Co-Producer socket is refused with the "preview it with co_producer.preview" message; `transport.loop_to_selection` "cannot be run" |
  | `set_loop_to_selection_sets_the_shown_sequences_range` (vizdaw-app) | with a time range, `run("transport.loop_to_selection")` gives one `edit` of `SetLoopRange` with that range; with none, it is refused with `NEEDS_RANGE` and nothing is edited |
  | `set_loop_to_selection_turns_loop_on` | Loop off: after the command, `looping()` is true and the fake saw `set_loop(true)` after the edit; Loop already on: no `set_loop` call; an edit the fake refuses: no `set_loop` call, and Loop stays off; an undo afterwards restores the range and leaves Loop on |
  | `set_and_clear_from_the_channel_leave_loop_alone` | `transport.set_loop_range` and `transport.clear_loop_range` run with Loop off and with Loop on: no `set_loop` call either way |
  | `clear_loop_range_is_enabled_only_with_a_range` | menu enabled false, then true after a set; running it edits `range: None` |
  | `set_loop_range_over_the_channel_checks_its_ends` | `end <= start` is refused with "End must be after Start." and nothing is edited; `seq` defaults to the shown sequence |
  | `a_loop_range_previews_and_applies` (`co_producer_commands.rs`) | the preview of `transport.set_loop_range` with `start: 2 BAR, end: 4 BAR` lists `("Sequence 1, Song", "loop set to 3.1.0 to 5.1.0")`; applying it is one undo step |
  | `the_fake_refuses_a_loop_range_while_recording` | `FakeCore`, like the core: `Busy` `RECORDING_LOOP` while a pass records |

- [ ] **Step 2: Run** `cargo test -p core-control --test co_producer` and `cargo test -p vizdaw-app --test transport_commands --test co_producer_commands`. Expected: FAIL.
- [ ] **Step 3: Implement.**
  - The registry entries.
  - `admit_planned` requires `seq` for the two, as it does for `track.rename`.
  - The `run` arms, and the enabled rules: from-selection needs a sequence and a time range; clear needs a range; set needs a sequence.
  - The `DocumentModel` functions.
  - `FakeCore::edit` stores a `SetLoopRange` into the scripted `sequence_info` and labels it "Set Loop Range".
  - Tests that list every registry command or every Transport menu item take the three new rows.
- [ ] **Step 4: Append the e2e `gpui_loops_a_set_range_over_the_channel`** (real core, offline audio):
  - On the demo, run `transport.set_loop_range` with `{start: 61440, end: 122880}`.
  - `state.get document`'s `loop_range` equals it, and `undo` is "Set Loop Range".
  - Run `transport.loop`, locate `110000`, `transport.play`. Poll `state.get transport` until a tick below 70000 follows one above 110000. Every tick seen after the first wrap is in `[61440, 122880)`.
  - Stop, Save As in the temp home, and check that `project.json` has `"loop_range"` and `"version": 13`.
  - `edit.undo`: `loop_range` is `null`.
- [ ] **Step 5: Run** `cargo test -p core-control -p vizdaw-app -p vizdaw-mcp`, `cargo test -p vizdaw-gpui --test menus`, and the e2e. Expected: PASS.
- [ ] **Step 6: Commit** `feat(transport): set, clear and loop-to-selection commands for the loop range`.

### Task 10b: Insert Tempo Change and Insert Meter Change at the playhead: menu, channel and Co-Producer (owner, 2026-12-03)

**Why core chores.** These two are built like `marker.add` (plan 8c). `core-ffi/src/chores.rs::command_for` builds the command from the arguments, and both the Co-Producer's preview (`co_producer::preview_items`, through `PREVIEWABLE_CHORES`) and the run (`Session::run_chore`) use it. So the preview shows exactly what the yes runs.

**Files:**
- Modify:
  - `crates/core-ffi/src/chores.rs` (`CHORE_IDS`, `PREVIEWABLE_CHORES`, `command_for`, `label`, a new `METER_TAKEN`);
  - `crates/core-ffi/src/session.rs` (`run_chore`: the tempo and meter arms);
  - `crates/core-model/src/diff.rs` (`sequences`: the tempo and meter items);
  - `crates/core-control/src/registry.rs` (two entries right after Task 10's three; `chore_rules`);
  - `crates/core-control/src/starter.rs` (`meter`'s text rule as a public function);
  - `crates/core-control/src/co_producer.rs` (`PREVIEWABLE`, `admit_planned`);
  - `crates/vizdaw-app/src/commands.rs` (`TRANSPORT_COMMANDS`, `transport_enabled`, `run_transport`);
  - `crates/vizdaw-app/src/list/model.rs` (`MapChange`, `insert_map_change`; `INSERT_METER_TAKEN` becomes `vizdaw_ffi::chores::METER_TAKEN`);
  - `crates/vizdaw-app/src/testing.rs` (`FakeSession::run_chore`).
- Test: `crates/core-ffi/tests/chores.rs`, `crates/core-ffi/tests/co_producer.rs`, `crates/core-model/tests/diff.rs`, `crates/core-control/tests/co_producer.rs`, `crates/vizdaw-app/tests/transport_commands.rs`, `crates/vizctl/tests/e2e_gpui.rs` (append)

**Interfaces:**
- Consumes: `DocumentModel::open_detail` and Task 4b's way of finding the new row; Task 10's registry entries (the new ones follow them) and its `admit_planned` rule for `seq`.
- Produces:
  - **Registry entries** (menu items in the Transport menu, after Clear Loop Range, `Class::Change`, no default key):
    - `transport.insert_tempo`, "Insert Tempo Change". Params:
      - `seq` (`opt_id_param`, "The sequence (default: the shown one).");
      - `tick` (`Int { min: 0, max: MAX_TICK }`, optional, "Where, in ticks (default: the playhead).");
      - `bpm` (Text, optional, "The tempo in BPM, a plain decimal from 5 to 999 (default: the tempo there).").
    - `transport.insert_meter`, "Insert Meter Change". Params:
      - `seq` (as above);
      - `tick` ("In ticks; the change goes on the barline there, else the next one (default: the playhead).");
      - `meter` (Text, optional, "\"<beats>/<value>\", such as \"3/4\" (default: the meter there).").
    - `chore_rules` checks `bpm` with `stems_tempo` (the tempo map's own range, 5 to 999) and `meter` with `starter::meter_text`. A refusal names the parameter.
  - `pub fn meter_text(text: &str) -> Result<(u8, u8), String>` in `starter.rs`: today's `meter` rule, applied to a string. `meter` calls it.
  - **core-ffi `chores`.** Both IDs go in `CHORE_IDS` and `PREVIEWABLE_CHORES`. `command_for` requires `seq` and `tick` (the app fills them in):
    - `transport.insert_tempo`:
      - a point at `tick`, with `ramp: false`;
      - its tempo is `bpm` when given, else that of the last point at or before `tick` (the List's rule in `ListInsert::command`);
      - a point already at `tick`: with `bpm`, that point's tempo changes; without one, the command is refused with "There is already a tempo change there.".
    - `transport.insert_meter`:
      - an entry at `meter.barline_at_or_after(tick)`;
      - its meter is `meter` when given, else the one in force there; its key is the one in force there (`entry_at`);
      - an entry already at that barline: refused with `pub const METER_TAKEN: &str = "There is already a meter change at the next barline."`.
    - `label`: "Insert Tempo Change", "Insert Meter Change".
  - **`run_chore`.** `SetTempo` and `SetMeter` go through `edit_all(label, ..)`, as the marker arm does, so that the undo step carries the label.
  - **`diff::sequences`.** For each sequence, after its markers:
    - `"tempo change added at <bar.beat.unit>: <bpm> BPM"` for each new point (the BPM through the file's `value`);
    - `"meter change added at <bar.beat.unit>: <num>/<den>"` for each new entry;
    - `"tempo map changed"` or `"meter map changed"` for any other difference.
    - Positions are as in Task 8 (`meter.tick_to_bbu(t, 960)`, using the new map).
  - **core-control.** Both IDs go in `PREVIEWABLE`. `admit_planned` requires both `seq` and `tick` for the two ("name the sequence's `seq` and the `tick`"), because a plan holds explicit targets.
  - **vizdaw-app:**
    ```rust
    // list/model.rs
    pub enum MapChange { Tempo, Meter }
    /// Inserts a tempo (meter) change in `seq` at `tick` through the core's
    /// chore: one undo step, "Insert Tempo Change" ("Insert Meter Change").
    /// With `value` None (the value is left to type: the menu and the ruler),
    /// the pane's detail then shows the List on the whole sequence, with its
    /// cursor on the new row. False, with the status saying why, when refused.
    pub fn insert_map_change(&mut self, kind: MapChange, seq: u64, tick: i64,
        value: Option<String>) -> bool;
    ```
    - The `run_transport` arms fill in what the arguments leave out:
      - `seq`: the shown sequence;
      - `tick`: the transport's tick when `last_transport().seq == Some(seq)`, else 0.
    - Enabled while a sequence is shown and no gesture is open (`GESTURE_OPEN`, as for the marker chores).
    - The reveal is `open_detail(EditorTarget::Sequence { seq }, Some(DetailEditorKind::List))`, which also covers a pane already showing a List on one track, followed by the cursor on the new row: the Tempo row at `tick`, or the first Meter row at or after `tick`.
  - **`FakeSession::run_chore`** labels the two IDs. Like `add_marker`, it adds the point or entry to the scripted `sequence_info`; the meter entry goes on the next barline, found with `arrangement::bar_at`.

- [ ] **Step 1: Write the failing tests.** `BAR` is 3840; the demo is 120 BPM in 4/4.

  | Test | Asserts |
  |---|---|
  | `insert_tempo_and_meter_build_from_the_song` (core-ffi `chores.rs`) | On the demo: tempo at `2 * BAR` with no `bpm` adds a point there at the tempo in force; with `bpm: "90"` it is 90 000 (milli-BPM). Meter at `2 * BAR + 100` with `"3/4"` adds an entry at `3 * BAR`, 3/4, with the key in force. Each is one undo step with its label. Refused, with the document unchanged: a tempo with no `bpm` where a point already is; a meter where an entry already is (`METER_TAKEN`); `tick: -1`; an unknown `seq`. |
  | `inserting_tempo_and_meter_previews_what_runs` (core-ffi `co_producer.rs`) | The preview of `transport.insert_tempo` with `{seq, tick: 2 * BAR, bpm: "90"}` lists `("Sequence 1, Song", "tempo change added at 3.1.0: 90 BPM")`. `transport.insert_meter` with `{seq, tick: 2 * BAR + 100, meter: "3/4"}` lists `"meter change added at 4.1.0: 3/4"`. Applying either is one undo step. |
  | `the_diff_names_tempo_and_meter_changes` (core-model `diff.rs`) | the two "added" items; a changed BPM on an existing point gives `"tempo map changed"` |
  | `insert_commands_preview_with_a_sequence_and_a_tick` (core-control) | Both are in `PREVIEWABLE`. A plan without `seq`, or without `tick`, is refused with that text; with both it is admitted. `command.run` on the Co-Producer socket is refused with the "preview it" message. `bpm` "abc", "4" and "1000", and `meter` "5/5" and "x", are refused on both sockets, naming the parameter. `creative_commands_have_their_class` pins `PREVIEWABLE.len()`: add 2, and name Task 10b in its message. |
  | `insert_tempo_from_the_menu_inserts_at_the_playhead_and_shows_the_row` (vizdaw-app `transport_commands.rs`) | The transport is at `2 * BAR` on the shown sequence, with no detail open. `run("transport.insert_tempo")`: `chores_run().last()` is `transport.insert_tempo` with `seq`, `tick: 2 * BAR` and no `bpm`. The undo label is "Insert Tempo Change". The pane's detail is a List on `Sequence { seq }`, with its cursor on the Tempo row at `2 * BAR`. |
  | `insert_meter_from_the_menu_goes_to_the_next_barline` | The transport is at `2 * BAR + 100`: the chore has that tick, and the List's cursor is on the Meter row at `3 * BAR`. |
  | `a_given_value_opens_no_list` | `run("transport.insert_tempo", bpm "90")`: the chore runs, and no detail opens |
  | `a_refused_insert_opens_no_list` | With `run_chore` scripted to fail: the status gives the core's message, and no detail opens. |
  | `insert_needs_a_sequence_and_no_open_drag` | The enabled rules for both IDs. |

  Tests that list every registry command or every Transport menu item take the two new rows.
- [ ] **Step 2: Run** `cargo test -p core-ffi --test chores --test co_producer`, `cargo test -p core-model --test diff`, `cargo test -p core-control --test co_producer` and `cargo test -p vizdaw-app --test transport_commands`. Expected: FAIL (unknown IDs; no diff items).
- [ ] **Step 3: Implement** as in Interfaces.
- [ ] **Step 4: Append the e2e `gpui_inserts_tempo_and_meter_changes_at_the_playhead`** (real core, offline audio). Read the readouts as `gpui_transport_jumps_readouts_and_fields_over_the_channel` does:
  - On the demo, set the bar to `cluster,bar,time,tempo,signature`. Run `transport.fast_forward` twice, so the tick is `2 * BAR`.
  - Run `transport.insert_tempo` with no params:
    - `undo` is "Insert Tempo Change";
    - `state.get editor`'s detail is the List on the whole sequence.
  - Run `transport.insert_tempo` with `{tick: 2 * BAR, bpm: "60"}`:
    - "Tempo Readout" is "60.00";
    - after `transport.fast_forward`, "Time Readout" is "0:08.000" (two bars at 120, then one at 60).
  - Run `transport.insert_meter` with `{tick: 2 * BAR + 100, meter: "3/4"}`: at `3 * BAR`, "Signature Readout" is "3/4".
  - Run the same insert again: it is refused with "There is already a meter change at the next barline.".
  - Run `edit.undo` three times: the readouts are "120.00" and "4/4" again.
- [ ] **Step 5: Run** `cargo test -p core-model -p core-control -p core-ffi -p vizdaw-app -p vizdaw-mcp`, `cargo test -p vizdaw-gpui --test menus`, and the e2e. Expected: PASS.
- [ ] **Step 6: Commit** `feat(transport): Insert Tempo Change and Insert Meter Change at the playhead`.

### Task 11: Loop Start and Loop End fields in the transport bar

**Files:**
- Modify: `crates/vizdaw-app/src/transport_fields.rs`; `transport_bar.rs` (`TransportItem::LoopFields`, its token, `standard()`); `transport_customize.rs` (the palette); `crates/vizdaw-gpui/src/transport_bar.rs` (`Piece::LoopFields`)
- Test: `crates/vizdaw-app/tests/transport_fields.rs`, `transport_bar.rs`; `crates/vizdaw-gpui/tests/transport.rs`

**Interfaces:**
- Consumes: Task 10's `loop_range`, `default_loop` and `set_loop_range`.
- Produces:
  - `TransportField::LoopStart` and `LoopEnd`, titled "Loop Start" and "Loop End". In `ALL` and `EVERY` they come after `EditOut`.
  - `TransportItem::LoopFields`, token `loop_fields`. It goes in `standard()` after `EditFields`, and in the palette after `EditFields`.
  - `Piece::LoopFields`, labelled "Loop Start and End".

- [ ] **Step 1: Write the failing tests.**

  | Test | Asserts |
  |---|---|
  | `loop_fields_show_the_range_or_nothing` | empty with no range; `3.1.0` and `5.1.0` after a set |
  | `typing_loop_start_with_no_range_keeps_the_songs_end` | no range, the fake's song `length_ticks` L > 4 BAR: Loop Start `5` gives `[4 BAR, L)`; with L at or before the start, the end is the start plus one bar |
  | `typing_loop_end_with_no_range_starts_at_bar_one` | Loop End `9` gives `[0, 8 BAR)` |
  | `loop_end_must_be_after_loop_start` | with `[4 BAR, 8 BAR)`: Loop End `3` is refused with "Loop End must be after Loop Start." and nothing is edited |
  | `loop_start_after_the_end_moves_the_end` | with `[4 BAR, 8 BAR)`: Loop Start `10` gives `[9 BAR, 10 BAR)` |
  | `the_loop_fields_leave_loop_alone` | typing either field with Loop off: no `set_loop` call |
  | `the_standard_bar_has_the_loop_fields` | `standard()` has `LoopFields` right after `EditFields`; `parse("…,loop_fields")` round-trips |
  | `the_loop_fields_edit_from_the_bar` (vizdaw-gpui) | click "Loop Start", type `3`, press Return: the fake's last edit is `SetLoopRange` with `start: 2 BAR`; Tab from Edit Out goes to Loop Start |

- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test transport_fields --test transport_bar` and `cargo test -p vizdaw-gpui --test transport`. Expected: FAIL to compile.
- [ ] **Step 3: Implement.**
  - `field_tick` and `commit_field` arms by the rules in the tests, through `set_loop_range(selected_seq, …)`.
  - `item_holding` and the GPUI piece, like the Punch pair.
  - Fix the tests that pin `standard()` or the bar's item count. Run `icon_names` and follow "Order" if it changes.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app` and `cargo test -p vizdaw-gpui`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(transport): Loop Start and Loop End fields`.

### Task 12: The loop brace on the arrangement's ruler

**Files:**
- Modify: `crates/vizdaw-app/src/arrangement.rs` (`LoopBrace`, next to `RulerSelection`); `crates/vizdaw-gpui/src/arrangement.rs` (`RulerDrag`, `arrangement_mouse_down`, `ruler_drag_to`, `auto_scroll_step`, `ruler_release`, `cancel_ruler_drag`, `paint_ruler`, the frame's cached brace)
- Test: `crates/vizdaw-app/tests/arrangement.rs`, `crates/vizdaw-gpui/tests/arrangement.rs`, `crates/vizctl/tests/e2e_gpui.rs` (append)

**Interfaces:**
- Consumes: Task 10's `loop_range`, `default_loop`, `set_loop_range`; `DocumentModel::looping`.
- Produces:
  ```rust
  // vizdaw-app/src/arrangement.rs
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum LoopGrab { Start, End, Whole, New }
  pub struct LoopBrace;
  impl LoopBrace {
      /// The ruler's loop band: y from here to RULER_HEIGHT.
      pub const BAND_TOP: f32 = 14.;
      /// How near an end, in points, grabs it.
      pub const EDGE: f32 = 4.;
      /// What the brace shows: the set range (true), else the default while
      /// looping (false), else nothing.
      pub fn shown(set: Option<TickRange>, default: Option<TickRange>, looping: bool)
          -> Option<(TickRange, bool)>;
      /// What a press at `x` grabs of `shown`.
      pub fn grab(shown: Option<TickRange>, x: f32, axis: &TimeAxis) -> LoopGrab;
      /// The range a drag of `grab` from tick `anchor` to `x` makes; None while empty.
      pub fn dragged(grab: LoopGrab, shown: Option<TickRange>, anchor: i64, x: f32,
          axis: &TimeAxis, snap: &Snap, meter: &[MeterEntryRow]) -> Option<TickRange>;
  }
  ```
  - **`grab`:**
    - `Start` within `EDGE` of the start's x, `End` within `EDGE` of the end's x. When both match, the nearer one wins, and `End` wins a tie.
    - `Whole` inside the brace, `New` elsewhere, and `New` when nothing is shown.
  - **`dragged`:**
    - `Start` and `End` move that end to the snapped tick at `x`, and are `None` when the range is empty.
    - `Whole` moves both ends by `snap(start + (tick_at(x) − anchor)) − start`, at least to 0.
    - `New` is `RulerSelection::range`.

- [ ] **Step 1: Write the failing tests.**
  - vizdaw-app, `LoopBrace`:
    - `the_brace_shows_the_set_range_or_the_default_while_looping`;
    - `a_press_near_an_end_grabs_it_and_inside_grabs_the_whole`, including a brace narrower than `2 * EDGE`;
    - `dragging_an_end_snaps_and_never_crosses_the_other`;
    - `dragging_the_whole_keeps_its_length_and_stops_at_bar_one`;
    - `a_new_drag_is_a_ruler_range`.
  - vizdaw-gpui (FakeCore, `setup(cx, with_blocks())`):

  | Test | Asserts |
  |---|---|
  | `a_drag_in_the_loop_band_draws_a_range` | drag from `(40, 18)` to `(200, 18)`: one edit `SetLoopRange` of `[BAR / 4, 5 * BAR / 4)` (the same snapping as `a_ruler_drag_selects_a_range`); the time selection is unchanged |
  | `the_ruler_above_the_band_still_selects_and_a_click_still_locates` | `a_ruler_click_locates` and `a_ruler_drag_selects_a_range` at y 10 pass unchanged; a click at y 18 locates |
  | `a_new_brace_turns_loop_on` | Loop off: the drag above also turns Loop on (`set_loop(true)` after the edit); Loop on: no `set_loop` call |
  | `dragging_the_braces_end_changes_only_the_end` | with `[BAR, 2 BAR)` set, drag from the end's x at y 18 to 1 bar later: `[BAR, 3 BAR)`; with Loop off, Loop stays off (no `set_loop` call); the same for a drag of the whole brace |
  | `escape_during_a_brace_drag_changes_nothing` | no edit |
  | `a_brace_drag_changes_only_its_own_sequence` | press in the band, then show another sequence (`select` it in the model), then release: no `SetLoopRange` edit, or one naming the first sequence; never the second |
  | `the_brace_draws_in_the_accent_while_looping` | the frame's cached brace has the set range and `bright == looping`; with no range and Loop on, the default range dimmed; no range and Loop off: none |

  - e2e `gpui_the_loop_brace_drags_on_the_ruler`:
    - `ui.drag` in the band from `x + 40` to `x + 200` at canvas `y + 18`;
    - `state.get document`'s `loop_range` is `{start: 15360, end: 76800}` (README 85's numbers);
    - `undo` is "Set Loop Range";
    - `state.get record`'s `loop` is true (Loop was off).
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test arrangement` and `cargo test -p vizdaw-gpui --test arrangement`. Expected: FAIL to compile.
- [ ] **Step 3: Implement.**
  - **Press.** A press at `y >= LoopBrace::BAND_TOP` in the ruler starts a `RulerDrag` with `loop_grab: Some(grab)` and the shown sequence's ID, `seq`.
  - **Moves.** They update a brace preview instead of the selection preview. Auto-scroll works as for the range drag.
  - **Release.** A release that moved acts only if `seq` is still the shown sequence. A click locates, as everywhere in the ruler.
    - A `New` grab calls `set_loop_range_and_loop(seq, range)`.
    - `Start`, `End` and `Whole` call `set_loop_range(seq, Some(range))`.
  - **Paint.** `paint_ruler` draws the cached brace in the band:
    - the fill is `accent.accent` at `colors::RULER_SHADE` while bright, and `text.disabled` at the same alpha while dim;
    - each end is a 2-point bar in the same token, at full alpha.
  - **Render** reads only the frame's cached brace.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app`, `cargo test -p vizdaw-gpui`, and the e2e with `gpui_drags_over_the_channel` beside it. Expected: PASS.
- [ ] **Step 5: Commit** `feat(arrangement): the loop brace on the ruler`.

### Task 12b: The ruler's right-click menu inserts tempo and meter changes (owner, 2026-12-03)

**Files:**
- Modify: `crates/vizdaw-gpui/src/arrangement.rs`:
  - `block_menu_press`, which today returns on a press in the ruler (`at.y < 0`);
  - a `RulerMenu` beside `BlockMenu`, drawn with `cascade` as `block_menu` is;
  - `ruler_menu_choose`;
  - the Escape handler.
- Test: `crates/vizdaw-gpui/tests/arrangement.rs`

**Interfaces:**
- Consumes: Task 10b's `insert_map_change` and `MapChange`; `ruler_snap` and the axis, as a ruler click uses them to locate.
- Produces: `RulerMenu { at: Point<Pixels>, seq: u64, tick: i64 }` in the arrangement's state. Its items are "Insert Tempo Change" and "Insert Meter Change", the registry titles of `transport.insert_tempo` and `transport.insert_meter`.
- Rules:
  - A right press anywhere in the ruler, both bands, opens the menu at the press. It closes the block and fade menus. It does not locate, select or start a drag.
  - `tick` is the snapped tick under the press: the tick a left click there would locate to.
  - Choosing an item calls `insert_map_change(kind, seq, tick, None)`, so the List shows the new row. This happens only if `seq` is still the shown sequence, as in Task 12's release rule.
  - Escape, or a press anywhere else, closes the menu.

- [ ] **Step 1: Write the failing tests** (FakeSession, `setup(cx, with_blocks())`):

  | Test | Asserts |
  |---|---|
  | `a_right_click_in_the_ruler_offers_tempo_and_meter` | A right press at `(120, 10)`, and again at `(120, 18)`, gives the menu items `["Insert Tempo Change", "Insert Meter Change"]`. No locate, no edit, no change to the time selection. |
  | `the_ruler_menu_inserts_where_it_was_opened` | Choose "Insert Tempo Change": `chores_run().last()` is `transport.insert_tempo` with the shown `seq` and the tick that a left click at x 120 locates to. The List shows the whole sequence. Do the same for "Insert Meter Change". |
  | `the_ruler_menu_keeps_to_its_sequence` | Open the menu, show another sequence, then choose: no chore runs. |
  | `escape_closes_the_ruler_menu` | no chore runs |
  | `a_right_click_below_the_ruler_still_opens_the_block_menu` | a pin of today's behaviour |
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test arrangement`. Expected: FAIL (no menu).
- [ ] **Step 3: Implement** as in Interfaces.
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(arrangement): the ruler's menu inserts tempo and meter changes`.

### Task 13: The docs

**Files:** `docs/testing/manual-checks.md`, `docs/feature-backlog.md`, `docs/superpowers/specs/2026-11-22-parity-checklist.md`, and this plan's Outcome. Go by row name.

- [ ] **Step 1: Checklist.**
  - Add rows for `transport.set_loop_range`, `transport.clear_loop_range` and `transport.loop_to_selection`, with S88 and the test names. They are new: Swift had none.
  - Add rows for `transport.insert_tempo` and `transport.insert_meter`, with S88 and the test names. They are new: Swift had none.
  - In the `editors.list` row, note S88: with no track selected, ⌘2 shows the whole sequence. Note also that the List's Insert ▾ offers tempo, meter and marker rows on any target, a deliberate change from Swift (owner, 2026-12-03).
  - Add rows for the e2e tests `the_keyboard_follows_the_arrangement_and_refuses_its_main_port`, `loops_a_set_range_over_the_channel`, `the_loop_brace_drags_on_the_ruler` and `inserts_tempo_and_meter_changes_at_the_playhead`. The Linux cells are the controller's, after CI.
- [ ] **Step 2: Manual checks.** First, `grep -nE "\| (M5[0-2]|L64) \|" docs/testing/manual-checks.md` must print nothing.
  - **M50 (Mac, the build the owner has now; the capture for Task 7).**
    - *Setup:* the keyboard is set up in Settings › Surfaces on its "DAW" port, and the row says it answers. Open a MIDI monitor app that shows every MIDI source, and watch the keyboard's "DAW" and "Main" sources at once. In VizDAW, open a song with a software instrument track, and click that track's strip in the mixer.
    - *Presses:* clear the monitor, then:
      1. press the keyboard's Plug-in button, wait two seconds, and press its Mixer button;
      2. turn knob 1 one notch right;
      3. turn the 4-D encoder one notch;
      4. press one track's Mute button once.
    - *What to send:* every line the monitor shows, with its source port, in that order.
    - *Expected:* nothing to judge. The bytes decide Task 7.
  - **M51 (Mac, built from `main` after the merge with `scripts/make-gpui-app.sh`).**
    - In Settings › Surfaces, add the keyboard: only its "DAW" port is offered. Typing its Main port is refused, with the message.
    - Pick tracks in the arrangement: the keyboard shows each one as selected. Plug-in mode shows the track's instrument (after Task 7).
    - With the Mixer window open, scroll the mixer: the keyboard's 8 tracks follow. Press the keyboard's Bank buttons and Track buttons: the mixer scrolls with them, and the Track buttons select the strip on screen too. Move a fader on screen: the keyboard's knob value and text follow.
    - If an older setup had the keyboard on its Main port, its row reads "Not driven", and the keys play a track before anything is changed.
    - Press Mixer and Plug-in on the keyboard: its screen redraws in full.
    - Expected: as said, and the keys play a track the whole time.
  - **M52 (Mac, same build).** The loop range:
    - with Loop off, drag a new brace in the ruler's lower band: Loop turns on; drag its two ends and its middle: Loop stays as it is; ⌘Z after each;
    - type Loop Start and Loop End;
    - Transport › Set Loop to Selection, then Clear Loop Range;
    - play with Loop on, and listen that it wraps at the brace's end;
    - Save, close and reopen;
    - in each of the six themes, the brace bright and dim.
    - Tempo and meter changes:
      - Open the List on one track (⌘2 with the track selected). Insert ▾ offers Tempo, Meter and Key, and Marker. Insert Tempo: the List switches to the whole sequence, with the cursor on the new row. Type a BPM there.
      - Click empty space so that no track is selected, open the Piano Roll (⌘1), then press ⌘2: the List shows the whole sequence.
      - Move the playhead to bar 3 and choose Transport › Insert Tempo Change: the List shows the new row at 3.1.0. Type 60, play across bar 3, and hear the tempo halve.
      - Move the playhead into the middle of bar 4 and choose Transport › Insert Meter Change: the row is at 5.1.0. Make it 3/4; the ruler's bars follow.
      - Right-click the ruler at bar 6: the menu offers both, and each inserts at bar 6.
      - ⌘Z after each: one step, named "Insert Tempo Change" or "Insert Meter Change".
  - **L64 (Linux, XWayland, `VIZDAW_AUDIO=offline`).**
    - M52's steps, the tempo and meter ones included, and whether the Loop fields fit at the window's default width or fold into ».
    - After H3: M51's steps with the keyboard plugged into the Linux box.
- [ ] **Step 3: Backlog.**
  - **New rows:**
    - "Kontrol MK3: Plug-in mode bytes", only if Task 7 did not run: the M50 steps and Task 7's table.
    - "MCU and HUI banks follow the shown mixer".
    - "The loop brace in the editors' rulers".
    - "A heard log per surface" (plan kontrol-ui-takes Task 2, pointing at M50).
    - "A loop shortened under the playhead plays on to the song end".
    - "The Mac CI's scan test times out" (`vizdaw-play` `scan_fills_the_catalog_and_plugins_lists_it`: the hanger timed out on every entry in jobs 143597998946, 143230193776 and 143042381761; Task 0's diagnosis, Side notes).
    - "The CI app job builds test-plugins without line-tables-only" (`ci.yml`: the `rust` job sets `CARGO_PROFILE_DEV_DEBUG=line-tables-only` and the `app` job does not, so each job rebuilds test-plugins).
    - "Slice s88: review leftovers".
  - **Correct:** "Kontrol MK3: a keep-alive…" and "Kontrol MK3: track buttons on release": M50 step 4 answers whether Mute sends one message or two. Write what it showed.
- [ ] **Step 4: Fill the Outcome**, as 10q's.
- [ ] **Step 5: Commit** `docs: slice s88 checklist, manual checks and backlog`.

## Not in this slice

- Sending a mode to the keyboard, or switching its screen when VizDAW's view changes (design, Non-goals).
- MCU and HUI banks following the mixer (backlog row, Task 13).
- Handing a plug-in to the keyboard's own instrument mode (backlog row "…hand-off…", Maybe).
- The derived length's rounding up to the next barline, and a note held at Stop ending at the Stop tick. The set range is the owner's fix.
- The keyboard's Move Loop control (`0x35`), Metro, Quantize and Clear (existing backlog rows).
- The loop brace in the Piano Roll, Drum Grid, Strip Chart and Audio Editor.
- ⌘1, ⌘3 and ⌘4 with no track selected: they keep today's target rule (Task 4b changes only ⌘2).
- Dragging or typing tempo and meter changes on the ruler itself: the ruler menu inserts them, and the List edits them.

## Outcome

Tasks 0, 1, 2, 3, 4, 4b, 5, 6, 6b, 8, 9, 10, 10b, 11, 12 and 12b, the owner-bug Tasks 14a–14i, and this docs task (b41b7fa6 plan commit; implementation 47a4e6f7..056a7975, with `next` merged in at b2788291, 3669bd36, 7ca01045 and 85e0c85a, then this docs commit). Every task had a review by a subagent, and the controller read the diffs where a review flagged something. Fix rounds followed Important findings in Tasks 4b, 9, 11, 14a, 14f, 14g and 14h. Task 7 did not run. Controller rulings, with their cost if wrong:

1. Preflight findings F1–F8 each take the preflight's recommended ruling (`preflight.md`). Cost if wrong: rework in the named task.
2. **Task 7 (the keyboard's Plug-in mode) was not built.** It needs the owner's M50 capture, and no mode byte changes before it. The backlog row "Kontrol MK3: Plug-in mode bytes" holds the steps. Cost if wrong: the keyboard's Plug-in mode shows nothing of the track's instrument until the capture.
3. The ruler's right-click inserts a tempo or meter change where it was clicked (owner, 2026-12-03). The List's Insert ▾ offers tempo, meter and marker rows on any target, and ⌘2 with no track selected shows the whole sequence, a deliberate change from Swift. ⌘1–4 keep a block target.
4. Copying a sequence (Duplicate, Make Private Copy) copies its loop range, as the brief says (Task 8). Cost if wrong: the user clears it on the copy.
5. A loop range has a minimum of 1920 ticks; Play at exactly the loop end starts at the loop start; a looped Record with the playhead outside the range is refused with a sentence (Task 9).
6. The keyboard's bank may stay ahead of a mixer that cannot scroll further, so the last strips stay reachable (Task 6b). Owner question open. Cost if wrong: one dedupe change.
7. Task 6b ran with no mutation runs for the missing RED, and Task 11's first "all green" ran without `--features test-support`, so its fix round re-pinned four tests. Cost if wrong: a weak test found at the final review.
8. At the default 1152-wide window the standard transport bar folds "Loop Start and End" into » (Task 11). A Start or New brace drag left of bar 1 is refused by the core, not clamped (Task 12).
9. The owner's bugs ride on this slice (owner, 2026-12-04): the PR is named "S88 keyboard and loop range, plus the owner's bugs B-002–B-017". Rulings among them: a blank track takes a region of either kind, and an import onto a selected wrong-kind track goes to a new track (B-002); B-006 is the insert slot, so the EQ slot's pick and the Instruments button's pick still open no window; the start zone and the middle of a note become one move zone, and the end resizes (B-011); the Strip Chart's flat-drag fill applies in Draw mode only, with the smallest playable value as its floor (B-012, B-014); crossing the Scale boundary resets the Transpose amount to the new Operation's default (B-009); Delete and ⌘A for events are added against Swift parity (B-017). Cost if wrong: one rule each. `docs/testing/bugs.md` is marked by the controller at merge.

**The owner's bugs.**
- **Fixed in this slice:** B-002 (a region goes only on a track of its kind, both ways), B-005 (the "Install Multi-Q for other apps" button is hidden until a Developer ID; the code stays behind the `multiq-install` feature), B-006 (adding a plug-in opens its editor), B-007 (double-click selects the word or number, triple-click all, in every text field), B-009 and B-010 (the Transpose panel's defaults, and the Template Name clears when a task is chosen), B-011 (a note drags from anywhere), B-012 (a Strip Chart click sets the nearest note), B-013 (the Strip Chart's tool icons), B-014 (the shapes fill a flat drag), B-017 (Delete and ⌘A for events, and the status line restarts its timer for a repeated message).
- **Still open:** B-003 and B-004 await the owner's answers (B-003: was the Pencil the active tool, and does the Arrow fail too? B-004: did the "⌘W is the key of “Close”. Replace it?" line appear?), and so does B-008 (did the originals move up 4, and was "To a Copy" still highlighted at Apply?).
- **Not a defect:** B-015 is by design (the refusal shows in the status line, which is easy to miss; the status timer now restarts for a repeated message). B-016 was not reproduced (the line was likely drawn on the MIDI CC7 row).

**The checklist.** The five new transport commands (`transport.set_loop_range`, `clear_loop_range`, `loop_to_selection`, `insert_tempo`, `insert_meter`) and the four new e2e tests have rows, and the `editors.list` row says what changed. The command count is 245. The Linux cells are the controller's, after CI.

**Manual checks.** M50 (the capture for Task 7), M51 (the keyboard follows), M52 (the loop range, tempo and meter changes) and L64 (Linux). M53–M55 are the owner bugs' checks. Nobody has seen the brace or the keyboard's follow on screen yet.

**Left out, with backlog rows:** the keyboard's Plug-in mode bytes, MCU and HUI banks following the mixer, the loop brace in the other editors' rulers, a heard log per surface, a loop shortened under the playhead, the Mac CI's scan test timing out, and the app job's test-plugins rebuild. The reviews' minors are in the "Slice s88: review leftovers" row.
