# 27.1.0 Slice 10k: Interchange, Licences and the Arrangement Bar's Menus Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The GPUI app takes files dropped on the arrangement as Swift did (README 122 and 260), has VizDAW › Licences… and the arrangement bar's Blocks and Light menus, and the interchange rows whose e2e tests already pass are ticked.
- **Drop.** Files dropped on the arrangement import at the drop point. A file dropped on a track goes on that track. Files dropped below the last track go on new tracks. MIDI files go through the MIDI import with its defaults. They queue one at a time behind each other, behind a blocking job and behind a held merge. Every other file goes through the audio import (`E/ArrangementView.swift:522-549`, `M/Interchange.swift:231-290`).
- **Licences.** VizDAW › Licences… opens one window, titled "Licences". It lists the build's licence files on the left and shows the chosen file's text on the right, read-only (`S/LicencesWindow.swift`, `M/LicencesModel.swift`).
- **Bar menus.** The arrangement bar gains "Blocks: <rule>" and "Light: <mode>" after the snap division (`S/ArrangementPane.swift:94-105`). A rule change reads the blocks again. Light On draws outlines only, and Automatic does that above 1 500 visible blocks.
- **Ticks.** The five interchange e2e rows and the README headings 6a, 6b, 6d and 6e get their Mac cells. Their tests were checked step by step against Swift's (Task 6, Step 1).

**Architecture:**
- **Swift's model is ported as it was**, split by responsibility:
  - `E/AudioDrop.swift` and `M/Interchange.swift:168-170,231-290` (`isMidi`, `importDropped`, the drop queue) → `vizdaw-app/src/drop_import.rs`.
  - `M/ProjectMedia.swift:205-225` and `M/DocumentModel.swift:270-277` (where the queue moves on) → two calls in `jobs.rs`.
  - `E/ArrangementView.swift:38,522-549` (the drop target) → `vizdaw-gpui/src/arrangement.rs`.
  - `M/EditorTypes.swift:30-69` (`LightMode`, `BlockRuleSetting`; mostly ported already in `editor/layout.rs`) gains `CHOICES` and `title`. `E/ArrangementLayout.swift:89-100` (`LightDrawing`) → `vizdaw-app/src/arrangement.rs`.
  - `S/ArrangementPane.swift:94-105` (the two menus) and `E/ArrangementView.swift:147-230` (light drawing) → `vizdaw-gpui/src/arrangement.rs`.
  - `M/LicencesModel.swift` → `vizdaw-app/src/licences.rs`. `S/LicencesWindow.swift` → `vizdaw-gpui/src/licences_window.rs`.
- **App (`vizdaw-app`).**
  - `drop_import.rs` (new): the drop's maths, the file filter and `DocumentModel::import_dropped` with its queue.
  - `document.rs`: one new field (`drops: DropQueue`). `document/editing.rs`: `update_layout` reads the blocks again when the rule changed. `DocumentModel::blocks` asks with `layout().block_rule.rule()`, not `BLOCK_RULE`.
  - `jobs.rs`: `poll_jobs` and `set_merge_held` move the drop queue on, before the waiting exports (two additive calls).
  - `licences.rs` (new): the model, its strings and the folder lookup per platform.
- **GPUI.**
  - `arrangement.rs`:
    - an `on_drop::<ExternalPaths>` on the canvas;
    - the Blocks and Light menus in `toolbar`, built like `division_menu`;
    - a `light` flag on `Prepared` that `paint` follows.
  - `licences_window.rs` (new): the window, its open function, the folder global and the `OpenLicences` action.
  - `menus.rs` (shared): the VizDAW menu gains "Licences…" first, then a separator; `action_for` gains one arm. `lib.rs`: one `on_action` and the global's default.
- **The core is not changed.** Every call exists:
  - `DocSession::{import_audio, import_midi, blocks}` (`vizdaw-app/src/session.rs:311,945`);
  - `ImportTargetRow` and `MidiImportRequestRow` (`core-ffi/src/interchange.rs:146-166`);
  - `BlockRule` (`vizdaw_ffi::blocks`).
- **Out of scope, to the backlog (Ruling 1):**
  - the Piano Roll's region strip as a drop target (`E/RegionStripView.swift:36-66`);
  - opening files from the file manager or the Dock (README 261, 287, 297, 308: GPUI's `on_open_urls` and the bundle's document types);
  - the inspector's Region name (README 266);
  - a release `THIRD-PARTY.txt` that covers `vizdaw-gpui`'s dependencies (Ruling 9).

**Tech Stack:** Rust 2024; GPUI at the slice 1 pin, using `ExternalPaths`, `FileDropEvent` and `list`/`ListState` (all at the pin: `crates/gpui/src/interactive.rs:715-790`, `elements/list.rs:24,313`). Also `core-ffi`, `core-control` and `vizctl`. No new dependency.

**Spec:** `docs/superpowers/specs/2026-11-20-cross-platform-27-1-design.md` (§ "Licence": "Keep their notices in the licences window").
- The audit rows for plans 4a, 5a, 5b, 6a, 6b, 6d and 6e, and its "NEW gaps" table, are in `/Users/lattawb/workspace/vizdaw-next/.superpowers/parity-audit-2026-12-01.md`. It is git-ignored, so read it by that absolute path.
- Parity rows in `docs/superpowers/specs/2026-11-22-parity-checklist.md`:
  - the window "Licences" (:394);
  - the sheets Export for Another DAW, Export DAWproject, Export AAF, Import AAF (:419-422), Import MIDI File, Export MIDI, Report, Project Settings, Merge DAWproject (:427-431), and the alert "Replace question" (:445);
  - the README headings "Editors (plan 4a)" (:502), "Regions in the editors (plan 5b)" (:510), "MIDI files (plan 6a)" (:528), "Export for another DAW (plan 6b)" (:529), "DAWproject (plan 6d)" (:531) and "DAWproject merge (plan 6e)" (:532);
  - the e2e rows :568, :569, :571, :572 and :573.
- Earlier plans whose rulings hold: slice 7c (`2026-11-24-gpui-slice-7c-interchange-sheets.md`): the sheets, and Task 4's note that drop holding was not ported. Slice 10j Ruling 1 sent drag-in (README 122) to this work.
- Swift sources, all at tag `swift-parity-baseline`. Read them with `git show "swift-parity-baseline:<path>"`, quoted (zsh reads `:a` as a history modifier).
  - `S/` = `app/Sources/VizDAW/`, `M/` = `app/Sources/VizDAWAppModel/`, `E/` = `app/Sources/VizDAWEditors/`, `T/` = `app/Tests/VizDAWAppModelTests/`, `ET/` = `app/Tests/VizDAWEditorsTests/`.
  - **Drop:**
    - `E/AudioDrop.swift` (all of it);
    - `E/ArrangementView.swift:38` (the registration) and `:522-549` (`draggingEntered`, `performDragOperation`, `drop`);
    - `M/Interchange.swift:168-170` (`isMidi`) and `:231-290` (`importDropped`, `dropQueue`, `startNextDrop`, `documentClosing`, `blockingEnded`, `importEnded`);
    - `M/ProjectMedia.swift:205-225` (where `pollJobs` calls them) and `M/DocumentModel.swift:270-277` (`holdEnded`).
  - **Drop tests:**
    - `ET/AudioDropTests.swift:11-41`;
    - `T/AudioDropViewTests.swift:11-39` (the arrangement half; `:40-65` is the region strip: backlog);
    - `T/InterchangeTests.swift:282-380` (`droppedMidiImportsWithDefaults`, `severalDroppedMidiFilesImportOneAfterAnother`, `twoDroppedFilesThatEndAtOnceBothImport`, `droppedMidiWaitsForTheExport`, `cancelledExportKeepsTheDropQueue`);
    - `T/ForDawModelTests.swift:105-128` (`exportWaitsForTheRunningJob`, its drop halves) and `:246-259` (`aDropAndAKeptExportWaitingOnTheSameJobBothProceedInOrder`);
    - `T/MergeModelTests.swift:214-228` (a drop waits for a held merge and goes first after it).
  - **Bar menus:**
    - `S/ArrangementPane.swift:94-105` (the two menus);
    - `M/EditorTypes.swift:30-69` (`LightMode`, `BlockRuleSetting.choices`, `rule`, `title`);
    - `E/ArrangementLayout.swift:89-100` (`LightDrawing`);
    - `E/ArrangementView.swift:147-160` (`visibleBlockCount`, light per frame) and `:197-230` (what light skips).
  - **Bar menu tests:**
    - `T/EditorModelTests.swift:63-73` (`blocksFollowTheRevisionAndTheRule`) and `:205-210` (`blockRuleSettingsMapToRules`);
    - `ET/ArrangementLayoutTests.swift:119-124` (`lightModeFollowsTheThreshold`);
    - `T/ArrangementViewTests.swift:204-214` (`lightModeCountsTheVisibleBlocksNotTheDirtyRect`).
  - **Licences:**
    - `M/LicencesModel.swift` (all: the strings `:20-26`, `bundled` `:36-38`, `init` `:40-45`, `text` `:48-59`, `scan` `:61-85`);
    - `S/LicencesWindow.swift` (all: the split `:13-27`, the sizes `:22,25,29`, the labels `:20,23,26,48`);
    - `S/AppCommands.swift:50-53` (the menu item) and `S/VizDAWApp.swift:20-21,262-266` (the window, 900×600);
    - `T/LicencesTests.swift` (all).
  - **The README**, `app/README.md` at the tag: 26–27 (:291-299), 122 (:1072-1077) and 257–309 (:2448-2720).
  - **The Swift e2e** is `crates/vizctl/tests/e2e.rs`: `midi_files_round_trip_over_the_channel` (:3809), `exports_for_another_daw_over_the_channel` (:3975), `dawproject_round_trip_over_the_channel` (:4334), `aaf_round_trip_over_the_channel` (:4486) and `dawproject_merge_over_the_channel` (:4577).
  - Every string below is copied from those files. Cite the file:line next to each constant.

## Global Constraints

- **Rules from slices 7a–10j that still apply:**
  - The Swift app is retired: match its behaviour, but don't keep compatibility with it.
  - Use Swift's exact strings, citing file:line. This includes:
    - U+2026 in "Licences…" (`S/AppCommands.swift:52`);
    - the plural rule of "Silence of 1 Beat", "Silence of 2 Beats", "1 Bar" and "2 Bars" (`M/EditorTypes.swift:64-65`);
    - "Blocks: " and "Light: " before the title (`S/ArrangementPane.swift:94,100`).
  - The UI says "track", never "lane". The rule `WholeLane` is titled "Whole Track" (`M/EditorTypes.swift:66`).
  - GPUI tests press `secondary-` keys.
  - Linux CI runs the GPUI tests and the e2e on the offline backend, and every 10k test must pass there.
- **No brand names.** No vendor, DAW or brand names in repo or UI text: Opcode, Logic, Apple beyond platform facts, Midas, Soundcraft, NI/Native Instruments, Microsoft, Ableton, Steinberg/Cubase, ROLI. Licence notices are exempt. That covers `AGPL_LINE`'s plug-in and framework names (`M/LicencesModel.swift:22-23`) and the texts the window shows. Where Swift named a platform file manager, the code uses neutral wording, as earlier slices did. No 10k string names one.
- **Linux.** The app runs on macOS and Linux. Each macOS-specific part has a Linux behaviour here:
  - **The licence folder** (Ruling 6):
    - macOS: `<exe>/../Resources/Licences`, the app bundle's `Contents/Resources/Licences`;
    - Linux: `<exe>/../share/vizdaw/Licences`;
    - each with its own missing note.
  - **The drop:** GPUI's `FileDropEvent` comes from XDND under X11 and XWayland, and from the data device under Wayland (`gpui_linux/src/linux/x11/client.rs:948-1029`). L42 checks it on the desktop.
  - **Licences…** is in the VizDAW menu of the in-window menu bar.
- **Every cargo command runs under a process-group alarm.** macOS has no `timeout`. Wrap every `cargo` call, including `fmt` and `clippy`, like this:
  ```
  CARGO_BUILD_JOBS=4 perl -e '$t=shift;$p=fork;if(!$p){setpgrp(0,0);exec @ARGV}$SIG{ALRM}=sub{kill 9,-$p;exit 142};alarm $t;waitpid($p,0);exit($?>>8)' 1500 cargo test -p vizdaw-app
  ```
  - The first number is seconds. Use 1500 for a crate's tests or clippy, and 2400 for the e2e build plus run.
  - Exit 142 means it timed out. Treat that as a hang to diagnose, never as a pass, and never rerun it longer to get past it.
  - Leave nothing running. Never kill a process you did not start.
- **Before every commit:** `export PATH="$HOME/.cargo/bin:$PATH"`, then run each of these under the alarm, in order:
  - `cargo fmt --all -- --check`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - the tests the task names

  CI stops at Format. Each task leaves the whole tree green. No task leaves a red test for a later one.
- **Disk:** `target/debug` fills the disk. When `df -h .` shows less than 20 GB free, run `cargo clean -p vizdaw-gpui -p vizdaw-app` before building.
- **Running the e2e on the Mac:** `cargo build -p vizdaw-gpui -p vizdaw-scan`, then `VIZDAW_E2E_APP=target/debug/vizdaw-gpui VIZDAW_AUDIO=offline cargo test -p vizctl --test e2e_gpui -- --ignored --exact <name>`. Both run under the alarm.
- **Safety:**
  - Never launch the app against the real home directory: tests use `temp_home()`.
  - No GUI or computer-use tools.
  - No test reads the real app bundle's licence folder: every test hands the model or the window a temp folder.
  - Never commit `.DS_Store`, `.superpowers/`, generated FFI files, `target/` or brand assets.
- **Commit trailers:**
  ```
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01QPzFTS3DgR5v1Njo5p5jh7
  ```
- **Seams:** no app or GPUI unit test opens a real session.
  - Drops in GPUI tests are `FileDropEvent::Entered { position, paths }` then `FileDropEvent::Submit { position }`, dispatched on the document window's `VisualTestContext`. The paths are real files and folders in a `tempfile::tempdir()`, because the filter reads the disk.
  - Started jobs are read through `FakeSession::jobs_started()` (`JobRequest::Import { paths, target }`, `JobRequest::ImportMidi(req)`).
  - Running jobs are scripted with `JobScript::done().steps(&[…])`, as `tests/for_daw.rs` `running` does.
  - The fake logs each `blocks(seq, lane, rule)` rule in `block_rules()` (Task 3).
- **No pane leaks (10e Outcome 5).** A drop acts on the document of the window it lands on. A bar menu acts on the document of the window that drew it. Licences belongs to no document. Each path has a test against a second document (Tasks 2 and 3).
- **No per-frame writes and no per-frame session reads (10e Outcome 6).**
  - Render and prepaint only read.
  - The block reads stay once per snapshot and rule.
  - The licence text is read once per selection and cached as Swift's was (`M/LicencesModel.swift:52-57`). It is never read in render.
  - A per-frame `cx.notify()` or `cx.defer` that always fires is a bug, even when the test does not hang.
- **No wall-clock timing in tests.** GPUI tests advance with `run_until_parked`. The e2e waits on state with a deadline (`wait_in_tree`, `wait_for_role_value`, up to `WAIT_MS`).
- **The look:** theme tokens only. The bar menus take `division_menu`'s chrome (`menu_list`, `menu_separator`, the "✓ " prefix). The Licences window takes the Plugin Manager's background (`settings_window::background()`). Its text pane uses `surface_inset` and `text_primary`. `no_source_file_keeps_a_colour_literal` stays green.
- **Shared files.** Parallel slice 10l (Co-Producer) is built at the same time in another worktree and merges alongside. Keep edits to these files small and additive, and touch nothing else in them:
  - `crates/vizdaw-app/src/commands.rs`: 10k does not touch it.
  - `crates/vizdaw-gpui/src/menus.rs`: two VizDAW menu items and one `action_for` arm.
  - `crates/vizdaw-gpui/src/control.rs` and `shell.rs`: 10k does not touch them.
  - `crates/vizdaw-app/src/testing.rs` and `session.rs`: one fake log (`block_rules`), appended.
  - `crates/vizctl/tests/e2e_gpui.rs`: one new test, and its one helper, appended at the end.
  - the parity checklist, `docs/testing/manual-checks.md` (M36 and L42 only) and `docs/feature-backlog.md` (append and the one row Ruling 1 names).
- **Review pace (the owner's rule):** keep scope tight. Reviewers fix only crashes, data loss and wrong overwrites. Every other edge case goes to a `docs/feature-backlog.md` row, not a new task.

## Review Focus

1. **A drop imports only files.** A folder, a path that does not exist, and a path that is not UTF-8 are left out. A drop with nothing left imports nothing and answers false (`E/AudioDrop.swift:22-30`).

   Tests: `only_files_are_taken` (Task 1) and `a_folder_or_a_missing_file_imports_nothing` (Task 2).
2. **Dropped MIDI files never meet a busy core.**
   - They queue behind each other, behind a running export or bounce, and behind a held merge.
   - A refused start is the alert "MIDI Import Failed", and the queue moves on.
   - A cancelled drop job clears the rest. A cancelled export keeps them.
   - A drop and a waiting export on the same job go drop first.

   Tests: the five `InterchangeTests` ports, `a_drop_and_a_kept_export_waiting_on_the_same_job_both_proceed_in_order` and `a_dropped_file_waits_for_a_held_merge` (Task 1).
3. **A drop acts on the window it lands on.** With two documents open and B key, a drop on A's arrangement starts A's import only.

   Test: `a_drop_acts_on_its_own_window` (Task 2).
4. **A rule change never leaves stale blocks (a wrong overwrite).**
   - The arrangement's blocks, its hit test and its block drag all read `DocumentModel::blocks`.
   - Cached blocks of the old rule would select and move the wrong events.
   - After a Blocks pick, the next read asks the core with the new rule, and a click on the first new block selects only its events.

   Tests: `blocks_follow_the_revision_and_the_rule` (Task 3, app) and `a_rule_change_redraws_and_selects_the_new_blocks` (Task 3, GPUI).
5. **A long or unreadable licence file.**
   - The text pane draws only the lines in view. A 200 000-line file builds fewer than 200 line items in a frame.
   - A file removed or made non-UTF-8 after the scan says "This file could not be read." and is not cached, so a later fix shows (`M/LicencesModel.swift:53,57`).

   Tests: `a_long_licence_draws_only_what_shows` (Task 4, GPUI) and `an_unreadable_file_says_so` (Task 4, app).

---

### Task 1: The drop's model and queue in the app

**Files:**
- Create: `crates/vizdaw-app/src/drop_import.rs`
- Modify:
  - `crates/vizdaw-app/src/lib.rs`: `pub mod drop_import`.
  - `crates/vizdaw-app/src/document.rs`: `DocumentModel` gains `pub(crate) drops: crate::drop_import::DropQueue` (default empty).
  - `crates/vizdaw-app/src/jobs.rs`:
    - In `poll_jobs`, collect each ended `ImportMidi` job's `(id, cancelled)`.
    - After `self.jobs = still;`, call `self.drop_job_ended(id, cancelled)` for each (`M/ProjectMedia.swift:215`).
    - Then, if any ended kind is in `for_daw::BLOCKING`, call `self.start_next_drop()` before the `for_daw_job_ended()` group (`:219-224`).
    - In `set_merge_held`, call `self.start_next_drop()` first when `held` is false (`M/DocumentModel.swift:272-276`).
- Test: `crates/vizdaw-app/tests/drop_import.rs` (new); `crates/vizdaw-app/tests/for_daw.rs` (one test added; its header note at `:9-12` rewritten to say the drop test is ported)

**Interfaces:**
- Consumes: `DocumentModel::{start_job, import_audio_at, jobs, merge_held, selected_seq, lanes, layout, sequence_info}`, `for_daw::BLOCKING`, `store::opening::is_midi`, `editor::Snap::apply`.
- Produces (`drop_import.rs`):
  - `pub fn drop_tick(tick: i64, snap: &Snap, meter: &[MeterEntryRow]) -> i64`: `max(0, snap.apply(tick, meter))` (`E/AudioDrop.swift:8-10`).
  - `pub fn drop_target(seq: Option<u64>, lanes: &[u64], row: Option<usize>, tick: i64, snap: &Snap, meter: &[MeterEntryRow]) -> Option<ImportTargetRow>` (`:14-20`). A row outside `lanes` is `lane: None`.
  - `pub fn dropped_files(paths: &[PathBuf]) -> Vec<String>` (`:24-30`): the paths that are files (`Path::is_file`, which follows a link) and valid UTF-8, in order.
  - `pub fn is_midi(path: &str) -> bool` (`M/Interchange.swift:168-170`): delegates to `store::opening::is_midi` ("mid", "midi", "smf", "midi2", any case).
  - `pub fn drop_request(path: &str, t: &ImportTargetRow) -> MidiImportRequestRow` (`:242-243`): `new_project: false`, the target's `seq`, `lane` and `tick`, `channel_map: vec![]`, `split_channels: None`, `mpe: false`, `use_tempo: false`.
  - `#[derive(Default)] pub struct DropQueue { waiting: VecDeque<MidiImportRequestRow>, job: Option<u64>, starting: bool }`.
  - `impl DocumentModel`:
    - `pub fn import_dropped(&mut self, paths: Vec<String>, target: ImportTargetRow)` (`:239-250`). The MIDI files are queued, and the queue starts if no drop job runs. The rest go to `import_audio_at(audio, Some(target))` when any are left.
    - `pub fn drop_on_arrangement(&mut self, paths: Vec<String>, row: Option<usize>, tick: i64) -> bool` (`E/ArrangementView.swift:540-549`). With no paths or no target it is false. Otherwise it is true after `import_dropped`. It uses the shown sequence, its track IDs in row order, the layout's snap and that sequence's meter (`sequence_info`).
    - `pub fn drops_waiting(&self) -> usize`.
    - `pub(crate) fn start_next_drop(&mut self)` (`:259-272`). It is guarded by `starting`, because `start_job` polls and so re-enters. While no drop job runs, the queue is not empty, `merge_held()` is false and no listed job's kind is in `BLOCKING`:
      - pop the next file and `start_job(ImportMidi, "MIDI Import Failed", …)`;
      - a refusal `continue`s;
      - a job still listed after the start becomes `job`.
    - `pub(crate) fn drop_job_ended(&mut self, id: u64, cancelled: bool)` (`:286-291`). It does nothing unless `id` is the drop job. Then it clears `job`, empties the queue if `cancelled`, and calls `start_next_drop`.
- [ ] **Step 1: Write the failing tests** in `drop_import.rs`, on the 7c fakes (`support::FakeSession`, `editor_fake()` for the target maths, and the `running` helper copied from `tests/for_daw.rs:100-155`). Port each by name, with every assertion and Swift's values:
  - `a_drop_lands_on_the_track_under_it_at_the_snapped_tick` (`ET/AudioDropTests.swift:11-28`).
    - With tracks [30, 31], row 1 and tick 31 104, the target is `(3, Some(31), 30 720)`. Row `None` and row 9 give `lane: None`.
    - Tick −900 is 0. No sequence is no target. With snap off the tick stays 31 104.
  - `only_files_are_taken` (`:30-41`): a temp file `a.wav`, its folder, a missing path and `"https://example.com/b.wav"` give only the file.
  - `dropped_midi_imports_with_defaults` (`T/InterchangeTests.swift:282-294`), with the `is_midi` cases at `:291-292`.
  - `several_dropped_midi_files_import_one_after_another` (`:299-325`).
  - `two_dropped_files_that_end_at_once_both_import` (`:328-346`). `fail_next("import_midi", …)` stands in for `interchangeError`.
  - `dropped_midi_waits_for_the_export` (`:349-364`) and `cancelled_export_keeps_the_drop_queue` (`:367-380`).
  - `a_dropped_file_waits_for_a_held_merge` (`T/MergeModelTests.swift:214-228`):
    - with `set_merge_held(true)`, a drop starts nothing;
    - with a kept DAWproject export also waiting, `set_merge_held(false)` starts the drop and the export still waits.
  - In `tests/for_daw.rs`:
    - `a_drop_and_a_kept_export_waiting_on_the_same_job_both_proceed_in_order` (`T/ForDawModelTests.swift:246-259`);
    - the drop half of `export_waits_for_the_running_job` (`:105-128`), appended to the existing test.
  - New: `drop_on_arrangement_needs_a_sequence_and_paths`. Empty paths and a document with no shown sequence each answer false and start no job.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test drop_import --test for_daw`. Expected: FAIL (no `drop_import` module).
- [ ] **Step 3: Implement.** Keep the `jobs.rs` edits to the call sites above. The queue's state lives in `DropQueue`, not in `jobs.rs`.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `interchange: dropped files and the drop queue in the app`.

### Task 2: The arrangement takes dropped files

**Files:**
- Modify: `crates/vizdaw-gpui/src/arrangement.rs`. The `div().id("arrangement")` in `Arrangement::render` gains `.on_drop::<ExternalPaths>(…)`, which calls a new `DocumentWindow::arrangement_drop(paths: &[PathBuf], at: Point<Pixels>, cx)`.
- Test: `crates/vizdaw-gpui/tests/file_drop.rs` (new; its setup is `tests/arrangement.rs`'s `setup` and `with_blocks`, copied)

**Interfaces:**
- Consumes: Task 1 (`dropped_files`, `DocumentModel::drop_on_arrangement`), `Arrangement::{body_point, geometry, axis}`, `Geometry::row_at`, `TimeAxis::tick_at`.
- Produces: `DocumentWindow::arrangement_drop(&mut self, paths: &[PathBuf], at: Point<Pixels>, cx: &mut Context<Self>) -> bool`. The drop point is `window.mouse_position()` at `on_drop`, because GPUI's drop listener carries no position.
  - The point goes through `body_point`, then `row_at(y, lanes)` and `axis.tick_at(x)`.
  - `with_model` runs `drop_on_arrangement(dropped_files(paths), row, tick)` on this window's document.
  - Nothing is drawn while dragging. Swift showed only the copy cursor, which the platform draws for an external drag.
- [ ] **Step 1: Write the failing tests** in `file_drop.rs`, on `demo_fake()` with `with_blocks()`'s blocks (Song (3): Groove (30) on row 0, Chords (31) on row 1; 48-point rows; 384 ticks a point):
  - `a_drop_imports_into_the_track_under_it` (`T/AudioDropViewTests.swift:11-25`, README 122).
    - A drop of `a.wav` at canvas `(81, RULER + 70)` starts `Import { paths: [a.wav], target: (3, Some(31), 30 720) }`.
    - A drop of `a.wav` and `b.wav` at `(81, RULER + 200)` starts one import with `lane: None`.
    - Two imports were started in all.
  - `midi_and_audio_dropped_together_both_import` (`:29-39`, README 260).
    - `a.mid` and `b.wav` at `(81, RULER + 70)` start `ImportMidi` with `path` `a.mid`, `seq` 3, `lane` 31, `tick` 30 720 and `new_project` false.
    - They also start `Import { [b.wav], (3, Some(31), 30 720) }`.
  - `a_folder_or_a_missing_file_imports_nothing` (Review Focus 1): a drop of a temp folder and a missing path starts no job and raises no alert.
  - `a_drop_acts_on_its_own_window` (Review Focus 3): two demo windows on two fakes, with B activated last. A drop on A's canvas starts a job on A's fake only.
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test file_drop`. Expected: FAIL (no drop listener).
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui` and `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `interchange: drop audio and MIDI files on the arrangement`.

### Task 3: The arrangement bar's Blocks and Light menus

**Files:**
- Modify:
  - `crates/vizdaw-app/src/editor/layout.rs` (`impl BlockRuleSetting`):
    - `pub const CHOICES: [BlockRuleSetting; 8]`: Silence 1, 2 and 4 beats, Fixed 1, 2, 4 and 8 bars, then Whole Lane (`M/EditorTypes.swift:49-52`);
    - `pub fn title(self) -> String`: "Silence of <n> Beat(s)", "<n> Bar(s)" or "Whole Track" (`:62-68`).
  - `crates/vizdaw-app/src/arrangement.rs`:
    - `pub const LIGHT_THRESHOLD: usize = 1_500`;
    - `pub fn is_light(mode: LightMode, visible_blocks: usize) -> bool`: On is true, Off is false, Automatic is `visible_blocks > LIGHT_THRESHOLD` (`E/ArrangementLayout.swift:89-100`).
    - `BLOCK_RULE` goes. Its one reader is `document.rs:688`.
  - `crates/vizdaw-app/src/document.rs`:
    - `blocks()` asks with `self.layout().block_rule.rule()`;
    - `pub(crate) fn reset_block_reads(&mut self)` empties every `LaneReads`.
  - `crates/vizdaw-app/src/document/editing.rs`: `update_layout` keeps the old `block_rule`, and calls `reset_block_reads()` when it changed.
  - `crates/vizdaw-app/src/testing.rs` (shared): the fake's `blocks` pushes its `rule` onto a log. `pub fn block_rules(&self) -> Vec<BlockRule>` is appended.
  - `crates/vizdaw-gpui/src/arrangement.rs`:
    - `ToolbarState` gains `block_rule: BlockRuleSetting` and `light_mode: LightMode`.
    - `Arrangement` gains `blocks_open: bool` and `light_open: bool`. `close_menus` clears them, and opening one menu closes the others.
    - `ArrangementState` gains `light_mode`.
    - `Prepared` gains `light: bool`. `prepare` counts the blocks whose rect meets the body before it builds any, then sets `light = is_light(mode, count)`.
    - In light, `paint_block` draws the outline only: no fill, sketch or label. Regions are not painted, `wants` is empty and `drawn_waves` is empty. The tree's block and region nodes are recorded as before.
    - `Arrangement::drew_light(&self) -> bool`: what the last frame drew, a test seam like `drawn_waves`.
- Test: `crates/vizdaw-app/tests/editor.rs` (append), `crates/vizdaw-gpui/tests/arrangement_bar_menus.rs` (new)

**Interfaces:**
- Consumes: `bar_button`, `menu_list`, `menu_separator`, `division_menu`'s backdrop pattern, `DocumentModel::update_layout`.
- Produces:
  - `pub const BLOCKS: &str = "Blocks"` and `pub const LIGHT: &str = "Light"` in GPUI `arrangement.rs`.
  - Each menu button draws "Blocks: <title>" or "Light: <title>". It is 210 or 140 points wide (`S/ArrangementPane.swift:99,105`).
  - The button records as `control_with("menu", BLOCKS, true, Some(<title>), false)`; Light records the same way.
  - Its items record as `control_selected("menuitem", <title>, true, None, <current>)`, in `CHOICES` order for Blocks and Automatic, On, Off for Light (`LightMode::ALL`, added if missing).
  - The current item carries "✓ ", as the division menu's does. Swift's plain Buttons had none (Ruling 4).
  - Menu ids are "blocks-menu" and "light-menu". A pick closes the menu and calls `update_layout`.
- [ ] **Step 1: Write the failing tests.**
  - In `vizdaw-app/tests/editor.rs`:
    - `block_rule_settings_map_to_rules` (`T/EditorModelTests.swift:205-210`), with Swift's four cases;
    - `block_rule_titles_and_choices` (`M/EditorTypes.swift:49-68`): the eight titles in order, exactly "Silence of 1 Beat", "Silence of 2 Beats", "Silence of 4 Beats", "1 Bar", "2 Bars", "4 Bars", "8 Bars", "Whole Track";
    - `light_mode_follows_the_threshold` (`ET/ArrangementLayoutTests.swift:119-124`);
    - `blocks_follow_the_revision_and_the_rule` (`T/EditorModelTests.swift:63-73`): a second read is cached. After `update_layout` sets `FixedBars { bars: 2 }`, the next read asks again, and `block_rules().last()` is `FixedBars { bars: 2 }`.
  - In `arrangement_bar_menus.rs` (`tests/arrangement.rs`'s setup):
    - `the_blocks_menu_lists_swifts_rules` (README 27):
      - the menu "Blocks" has the value "Silence of 4 Beats", and opening it lists the eight titles with "Silence of 4 Beats" selected;
      - "1 Bar" sets the layout's rule and closes the menu, and the value is "1 Bar";
      - the fake's last rule is `FixedBars { bars: 1 }`.
    - `a_rule_change_redraws_and_selects_the_new_blocks` (Review Focus 4):
      - the fake answers Chords' blocks per rule (`set_blocks` before and after the pick);
      - after "1 Bar" the tree shows the new blocks;
      - a click on the first selects only its events (`selection().events`).
    - `the_light_menu_sets_the_drawing` (README 26):
      - the value is "Automatic" and the items are Automatic, On, Off;
      - "On" makes `drew_light()` true. With `keep_drawn_waves` on an `audio_fake()` window, `drawn_waves()` is empty, and the tree still lists the blocks;
      - "Off" makes it false.
    - `light_counts_the_visible_blocks` (`T/ArrangementViewTests.swift:204-214`): with 1 501 one-bar blocks on Chords and the view zoomed out until they show, Automatic draws light. With the demo's blocks it does not.
    - `the_bar_menus_act_on_their_own_window`: two windows, B key. A pick in A's Blocks menu changes A's layout only.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test editor` and `cargo test -p vizdaw-gpui --test arrangement_bar_menus`. Expected: FAIL.
- [ ] **Step 3: Implement.** The menus follow `division_menu` (`arrangement.rs:781-900`). Order in `toolbar`: picker, Snap, division, Blocks, Light, spacer, zoom (`S/ArrangementPane.swift:64-123`; the Follow toggle is not in the GPUI bar and stays out).
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui` and `cargo test -p vizdaw-app`. Expected: PASS. `tests/arrangement.rs` stays green unchanged.
- [ ] **Step 5: Commit** `arrangement: the bar's Blocks and Light menus`.

### Task 4: VizDAW › Licences…

**Files:**
- Create: `crates/vizdaw-app/src/licences.rs`, `crates/vizdaw-gpui/src/licences_window.rs`
- Modify:
  - `crates/vizdaw-app/src/lib.rs`, `crates/vizdaw-gpui/src/lib.rs`: the modules.
  - `crates/vizdaw-gpui/src/lib.rs` `install`:
    - `cx.set_global(LicencesFolder(licences::bundled_folder(&current_exe, cfg!(target_os = "macos"))))`, where an unknown exe is `None`;
    - `cx.on_action(|_: &OpenLicences, cx| cx.defer(licences_window::open_licences))`.
  - `crates/vizdaw-gpui/src/menus.rs` (shared):
    - `const APP_LICENCES: &str = "app.licences"`, menu-local as `APP_SETTINGS` is;
    - the VizDAW menu starts `slice1(APP_LICENCES, "Licences…", None, keymap)`, then `ItemSpec::Separator`, then the present items;
    - `action_for` gains `APP_LICENCES => Box::new(OpenLicences)`.
  - `scripts/make-gpui-app.sh`: `cp LICENSE "$app/Contents/Resources/Licences/LICENSE"` beside the Multi-Q copy, as `scripts/make-app.sh:54` did.
- Test: `crates/vizdaw-app/tests/licences.rs` (new), `crates/vizdaw-gpui/tests/licences_window.rs` (new), `crates/vizdaw-gpui/tests/menus.rs` (append)

**Interfaces:**
- Produces (`vizdaw-app` `licences.rs`, porting `M/LicencesModel.swift`):
  - `pub const TITLE: &str = "Licences"` (`S/VizDAWApp.swift:262`) and `pub const MENU_ITEM: &str = "Licences…"` (`S/AppCommands.swift:52`).
  - `pub const PRODUCT_LINE`, `AGPL_LINE`, `MISSING` and `UNREADABLE`, verbatim from `:20-26`. `MISSING` is the macOS note.
  - `pub const MISSING_LINUX: &str = "The licence files are not in this build. VizDAW carries them in share/vizdaw/Licences beside its bin folder."` is new text (Ruling 6).
  - The labels `FILES_LABEL` "Licence files" and `TEXT_LABEL` "Licence text" (`S/LicencesWindow.swift:23,26`).
  - `pub fn bundled_folder(exe: &Path, mac: bool) -> Option<PathBuf>`. It is `<exe dir>/../Resources/Licences` on macOS and `<exe dir>/../share/vizdaw/Licences` elsewhere. It does not check the disk; `scan` does.
  - `pub struct Entry { pub id: String, pub title: String, pub path: PathBuf }`.
  - `pub struct LicencesModel { pub entries: Vec<Entry>, pub note: Option<String>, pub selection: Option<String>, cache: HashMap<String, String> }`.
    - `pub fn new(folder: Option<&Path>, mac: bool) -> Self` (`:40-45`). The note is `MISSING` or `MISSING_LINUX` when nothing is found.
    - `pub fn text(&mut self) -> String` (`:48-59`):
      - the note when nothing is selected;
      - `UNREADABLE` when the read fails or the file is not UTF-8, and that answer is not cached;
      - for `LICENSE`, `PRODUCT_LINE` + "\n" + (`AGPL_LINE` + "\n", only when an entry's id starts with "Multi-Q/"; Ruling 7) + "\n" + the file.
  - `fn scan(folder: &Path) -> Vec<Entry>` (`:61-85`):
    - "LICENSE" titled "VizDAW (GPL-3.0-only)", then "THIRD-PARTY.txt" titled "Third-party notices";
    - then each regular file under `Multi-Q/`, recursively, as id "Multi-Q/<rel>" titled "Multi-Q: <rel>", in natural order: case-insensitive, with digit runs compared as numbers;
    - links are not followed into folders.
- Produces (`vizdaw-gpui` `licences_window.rs`):
  - `actions!(vizdaw, [OpenLicences])`.
  - `pub struct LicencesFolder(pub Option<PathBuf>)`, a `Global`.
  - `pub struct LicencesWindow { model: LicencesModel, text: Arc<[String]>, list: ListState, registry: SharedRegistry, focus: FocusHandle }`.
    - `pub fn model(&self) -> &LicencesModel` and `pub fn registry(&self) -> &SharedRegistry`.
    - `pub fn lines_drawn(&self) -> usize`: the line items the last frame built, a test seam.
  - `pub fn open_licences(cx: &mut App)`: one window per app, brought to the front when open. Its handle is kept in a `Global` that `on_release` clears.
    - The window opens at 900×600 (`S/VizDAWApp.swift:265`), centred, with a least size of 680×420 (`S/LicencesWindow.swift:29`) and the title `TITLE`.
    - A failure is the alert "Window Failed", as `open_plugin_manager`'s is.
  - The body:
    - On the left, 240 points wide (200–360, `:22`), the rows. Each records `control_selected("row", title, true, Some(id), selected)` in the group `FILES_LABEL`, and a click selects it.
    - On the right, at least 420 wide (`:25`), the text on `surface_inset` in `text_primary`. It records the group `TEXT_LABEL`.
    - The text is one `gpui::list` item per line, wrapping, with an empty line kept one line high. A selection change rebuilds `text` from `model.text()` and resets the `ListState`, at the click, never in render.
  - Its key context is `"SettingsWindow Licences"`, so no document key acts in it. `CloseWindow` removes it (`plugin_manager_window.rs:470-473`).
- [ ] **Step 1: Write the failing tests.**
  - `vizdaw-app/tests/licences.rs`: port `T/LicencesTests.swift` by name, with every assertion:
    - `licences_list_names_the_three_sources`
    - `missing_folder_shows_a_plain_note`, with `mac` true; and with `mac` false the note is `MISSING_LINUX`
    - `the_agpl_line_is_the_owners_wording`
    - `an_unreadable_file_says_so` (Review Focus 5), plus a non-UTF-8 file and a later fix that then shows

    New:
    - `the_folder_is_per_platform`: `bundled_folder("/A/VizDAW.app/Contents/MacOS/vizdaw-gpui", true)` is `/A/VizDAW.app/Contents/Resources/Licences`, and `("/opt/vizdaw/bin/vizdaw-gpui", false)` is `/opt/vizdaw/share/vizdaw/Licences`.
    - `multi_q_files_sort_naturally`: `Multi-Q/b.txt`, `Multi-Q/A.txt`, `Multi-Q/x10.txt`, `Multi-Q/x9.txt` and `Multi-Q/sub/c.txt` list as A, b, sub/c, x9, x10.
    - `no_bundled_plug_in_no_agpl_line` (Ruling 7): with only LICENSE, the text starts with `PRODUCT_LINE` and has no `AGPL_LINE`.
  - `vizdaw-gpui/tests/licences_window.rs`, with `LicencesFolder` set to a temp folder after `install`:
    - `the_app_menu_opens_one_licences_window`: VizDAW › Licences… opens one window, and again fronts the same one. It lists the three rows, selects the first, and shows the product line. Its viewport is at least 680×420, and `secondary-w` closes it.
    - `a_click_shows_that_file`: a click on "Third-party notices" selects it and shows its text.
    - `a_missing_folder_shows_the_note`: `LicencesFolder(None)` lists no rows and shows the platform's note.
    - `a_long_licence_draws_only_what_shows` (Review Focus 5): a 200 000-line `THIRD-PARTY.txt` selected gives `lines_drawn()` < 200 after `run_until_parked`.
  - `menus.rs` (append), `the_app_menu_starts_with_licences`: the VizDAW menu is "Licences…", a separator, "Settings…", a separator, then Quit, and "Licences…" is enabled with no document.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test licences` and `cargo test -p vizdaw-gpui --test licences_window --test menus`. Expected: FAIL.
- [ ] **Step 3: Implement.** Follow `plugin_manager_window.rs:46-120,455-540` for the window, its focus and its opening.
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui` and `cargo test -p vizdaw-app`. Expected: PASS. `bash -n scripts/make-gpui-app.sh` passes.
- [ ] **Step 5: Commit** `app: VizDAW › Licences…`.

### Task 5: The e2e

**Files:**
- Modify: `crates/vizctl/tests/e2e_gpui.rs` (shared). Append one test and its helper at the end of the file. Reuse these helpers:
  - `start_demo` 480, `wait_in_tree` 169, `labelled_like` 157, `run_in`, `wait_for_editor` 515
  - `click_role` 6158, `wait_for_role_value` 6165, `find_role_value` 6174, `find_role` 4482
  - the reopen in `gpui_strip_chart_opens_draws_rows_and_saves_them` (6193-6247)

**Interfaces:**
- Consumes: Task 3. The drop and the Licences window have no channel path (Ruling 3), so they have no e2e.
- [ ] **Step 1: Write the test** `gpui_arrangement_blocks_and_light_menus` (README 26–27), `#[ignore = "needs a window server and VIZDAW_E2E_APP"]`, with a temp home. Add the helper `fn count_like(nodes: &Value, prefix: &str) -> usize`, which counts the nodes whose label starts with `prefix`.
  1. `start_demo`. Click the button "Zoom Out" four times, so the demo's bars all show.
  2. The menu "Blocks" has the value "Silence of 4 Beats". `count_like(tree, "Block on Chords")` is 1.
  3. Click the menu "Blocks", then the menuitem "1 Bar". Wait for the value "1 Bar", then for 12 Chords blocks (README 27). If the GPUI demo's Chords is not twelve bars, assert its bar count and say so in a comment.
  4. Click the menu "Blocks", then "Whole Track". Wait for one Chords block.
  5. The menu "Light" has the value "Automatic". Pick "On" and wait for the value "On". The Chords block is still in the tree.
  6. `file.save_as` to `<home>/bar-menus.vizdaw`, then `file.close`, then `app.open`. In the reopened window, "Blocks" is "Whole Track", "Light" is "On", and one Chords block shows.
- [ ] **Step 2: Run** it on the Mac (the Global Constraints command, under the 2400-second alarm). Expected: PASS. When a step fails for an app reason, fix the app with a test that fails first, not the e2e.
- [ ] **Step 3: Commit** `e2e: the arrangement bar's Blocks and Light menus`.

### Task 6: The checklist, manual checks and backlog

**Files:**
- Modify:
  - `docs/superpowers/specs/2026-11-22-parity-checklist.md`
  - `docs/testing/manual-checks.md`
  - `docs/feature-backlog.md`

- [ ] **Step 1: Verify the tick-only rows.** For each e2e below, diff the GPUI test against Swift's (`e2e.rs` lines in the Spec) and read it against the README steps. Planning found these:
  - `gpui_midi_files_round_trip_over_the_channel` (`e2e_gpui.rs:2829`) is Swift's step for step. It covers 257–259 and 261–265 over the channel.
  - `gpui_exports_for_another_daw_over_the_channel` (:2960) is Swift's, except one Linux branch: it asserts the WAV stem's refusal until H4 and skips the steps that need it. It covers 267–273.
  - `gpui_dawproject_round_trip_over_the_channel` (:3152), `gpui_aaf_round_trip_over_the_channel` (:3306) and `gpui_dawproject_merge_over_the_channel` (:3399) are Swift's step for step. They cover 282–290, 300–309 and 291–299.
  - The by-eye halves are S7c's sheets, pinned by `tests/{import_midi,export_midi,report,for_daw,aaf,merge,project_settings}.rs`, and go to M36.
  - Not covered:
    - 260, done here;
    - 261, 287, 297 and 308's file-manager and Dock opens (backlog);
    - 266's Region name (the Inspector: NEW).
  - "Audio playback (plan 5a)" was ticked by 10j (:509). It needs nothing.

  If a diff now shows a missing Swift step, port it into that test before ticking, with its own commit.
- [ ] **Step 2: Checklist** (Mac cells only; the Linux cells are the controller's post-CI tick):
  - Window "Licences" (:394): "S10k (`licences` and `licences_window` tests; on screen: M36)".
  - Sheets :419-422 and :427-431, and the alert :445: "S7c (`tests/<file>.rs`; on screen: M36)", naming each sheet's test file.
  - README headings:
    - "Editors (plan 4a)" (:502): "S10k (26's Light menu and 27's Blocks menu: `gpui_arrangement_blocks_and_light_menus`; on screen: M36; the rest: open)".
    - "Regions in the editors (plan 5b)" (:510): replace "drag-in 122 and" with "drag-in 122: S10k (the arrangement; the region strip: later);".
    - "MIDI files (plan 6a)" (:528): "S7c (sheets), S10k (`gpui_midi_files_round_trip_over_the_channel`; 260: the drop, `file_drop` tests; by hand: M36; 261's file-manager open: later; 266: later, Inspector)".
    - "Export for another DAW (plan 6b)" (:529): "S7c (sheets), S10k (`gpui_exports_for_another_daw_over_the_channel`; 273's drop then export: `drop_import` tests; by hand: M36, M18)".
    - "DAWproject (plan 6d)" (:531): "S7c (sheets), S10k (`gpui_dawproject_round_trip_over_the_channel`; by hand: M36, M18; 287's file-manager and Dock opens: later)".
    - "DAWproject merge (plan 6e)" (:532): "S7c (sheets), S10k (`gpui_dawproject_merge_over_the_channel`, and AAF 300–309: `gpui_aaf_round_trip_over_the_channel`; by hand: M36; 297 and 308's Dock opens: later)".
  - e2e rows :568, :569, :571, :572 and :573: "S10k (`gpui_<name>`, every Swift step)". For :569 add "; Linux: the WAV stems' re-import refused until H4".
- [ ] **Step 3: Manual checks.** The numbers are M36 and L42 (M35 and L41 are 10j's last).
  - **M36 (Mac)**, README 26–27, 122, 257–309 and the Licences window, in the GPUI app:
    - **Drop:**
      - drop a WAV from the file manager on Chords at bar 3, then two below the last track;
      - drop a `.mid` alone, then a `.wav` and a `.mid` together;
      - drop two `.mid` files and start Export For Another DAW at once.
    - **Interchange, each sheet once:**
      - Import MIDI File… on a type 1 and a type 0 file, with the report, Copy and Save as Text…;
      - Export › MIDI File… and MIDI Clip File… (one track, three, a time selection), and over an existing file;
      - Project Settings' Song info, with Undo;
      - For Another DAW… (the folder, "… 2", Add the stems, Cancel mid-export);
      - DAWproject… export, replace, and import as New Project;
      - the merge demo (291–299);
      - AAF export and import (300–309).
    - **Bar menus:** Blocks › 1 Bar, then Whole Track; Light › On, then Automatic.
    - **Licences:** VizDAW › Licences…; click each file; scroll THIRD-PARTY.txt; ⌘W.
    - **Themes:** each of the six themes with the bar menus open and the Licences window.
    - What should happen:
      - Each drop lands where README 122 and 260 say. The two `.mid` files import one after the other, and the export waits, then runs.
      - Each sheet behaves as its README step says.
      - 1 Bar splits Chords into twelve blocks and Whole Track joins them. Light On draws outlines only, and Automatic draws filled blocks.
      - The window lists the bundled files, VizDAW's licence first, and shows each one's text. It scrolls smoothly.
      - Every theme is legible.
  - **L42 (Linux, XWayland):**
    - drop a WAV and a `.mid` from the desktop's file manager onto the arrangement;
    - open the bar's Blocks and Light menus;
    - VizDAW › Licences… in the in-window bar, from a `cargo run` build (the note) and from a build with `share/vizdaw/Licences` beside its `bin` (the files);
    - the Import MIDI and DAWproject sheets with Return and Esc.
    - What should happen: the drop imports at the pointer, noting whether the desktop offers XDND to XWayland. The menus open under their buttons. The window shows the Linux note or the files. The sheets take Return and Esc.
- [ ] **Step 4: Backlog:**
  - Rewrite the row "Drag-in of audio files from the file manager in GPUI" as "**Done for the arrangement (slice 10k).**" Keep the Piano Roll's region strip as open (`E/RegionStripView.swift:36-66`, `T/AudioDropViewTests.swift:40-65`).
  - New row "Open files from the file manager and the Dock in GPUI": README 261, 287, 297 and 308. On macOS, GPUI's `on_open_urls` and the bundle's document types. On Linux, the desktop entry's MIME types and argv.
  - New row "THIRD-PARTY.txt for the GPUI build" (Ruling 9):
    - `scripts/third-party-notices.sh` lists `vizdaw-gpui`'s graph (GPUI is Apache-2.0) and drops its Swift section;
    - `make-gpui-app.sh` and the Linux package carry it in `Licences/`.
  - New row "Licences window: keys and selectable text": Up and Down move the selection, and the text can be selected and copied, as Swift's `List` and `NSTextView` allowed (Ruling 5).
  - Add a "GPUI slice 10k: review leftovers" row for the minors found in review.
- [ ] **Step 5: Fill the Outcome** section of this plan (tasks, commit range, controller rulings), as 10j's.
- [ ] **Step 6: Commit** `docs: slice 10k checklist, manual checks and backlog`.

## Rulings made while planning

1. **The slice has four parts: the arrangement drop, the drop queue, the two bar menus and Licences, plus ticking what already passes.** The region strip's drop, file-manager and Dock opens, and the Region name go to the backlog or their own slices. Cost if wrong: README 122's region-strip half and 261/287/297/308 wait.
2. **The drop queue lives in `DocumentModel`, beside the jobs, not in the MIDI import's sheet state.** Swift kept it in `InterchangeModel`. The Rust port's job polling is in `jobs.rs`, and the queue must move on there, before the exports. Cost if wrong: none.
3. **No e2e for the drop or for Licences.** The channel has no drop verb, and Swift's had none. Licences has no registry command (Swift's opened it with `openWindow`, `S/AppCommands.swift:52`). Both are pinned by GPUI tests that drive the real handlers, and by M36 and L42. Adding `ui.drop` or a `window.licences` command would change the protocol for a test only. Cost if wrong: the drop and the window are proven on CI only through GPUI's test platform.
4. **The bar menus mark the current choice with "✓ ", and record as `menu` with the title as value.** That is the GPUI division menu's convention and the strip chart's menus' role. Swift's plain Buttons had no mark. Cost if wrong: one glyph.
5. **The licence text is drawn as a virtualised list of wrapping lines. It cannot be selected, and the list has no arrow keys.** GPUI has no read-only selectable text view at this pin, and Swift's `NSTextView` was chosen for speed (`S/LicencesWindow.swift:33-34`). Selection, copy and arrow keys go to the backlog. Cost if wrong: a user cannot copy a licence from the window; the files are in the bundle.
6. **The licence folder is the bundle's `Contents/Resources/Licences` on macOS and `<prefix>/share/vizdaw/Licences` on Linux.** Linux has no packaging yet (design §"Packaging formats on Linux"), so a `cargo run` build shows the note. The Linux note is new text: "The licence files are not in this build. VizDAW carries them in share/vizdaw/Licences beside its bin folder." Cost if wrong: the packaging slice moves one path.
7. **The AGPL line shows only when the build carries `Multi-Q/` files.** Swift always showed it, but every Swift build bundled the plug-in. Linux builds do not (Linux gap: the bundled EQ is AU-only), and there the line would be false. Cost if wrong: none on macOS.
8. **A Blocks pick re-reads the blocks through `update_layout`, not a dedicated setter.** So every path that changes the rule clears the cache: the menu, the tests and a loaded layout. Cost if wrong: none.
9. **`THIRD-PARTY.txt` is not built for the GPUI app in this slice.** `make-gpui-app.sh` copies `LICENSE` only. The notices script still lists the Swift app's binaries and packages, and running it needs the Swift checkouts. Making it cover `vizdaw-gpui` (GPUI's Apache-2.0 notice, which the design requires in the window) is release packaging work. Cost if wrong: dev builds' Licences window lists VizDAW's licence and Multi-Q's, without the third-party notices, until the packaging slice.
10. **A drop on the ruler counts as below the tracks.** Swift's drop point was in content coordinates, where `row(atY:)` is nil above row 0 too. Cost if wrong: a drop on the ruler makes new tracks.

## Controller decisions

- Ruling 3: no e2e for the drop and Licences. Confirm, or ask for a channel verb.
- Ruling 6: the Linux licence folder and its note. Confirm the path and the wording.
- Ruling 9: the GPUI `THIRD-PARTY.txt` waits for packaging. Confirm, since the design wants GPUI's notice in the window by release.

## Outcome (2026-12-01)

Six tasks, in the commits 9eb93042..HEAD (Task 1 to 2e391766, Task 2 to e43a2d90, Task 3 to ffa94a32, Task 4 to aa66da12, Task 5 to 02359e91, then this docs commit), each task reviewed; every review clean. The Linux checklist cells stay empty for the controller's post-CI tick. Controller rulings, with their cost if wrong:

1. Task 3: fade and gain handle hits cannot be ignored in Light mode yet, since GPUI has no arrangement region handles; the rule went onto the backlog's "The Region menu" row (`ArrangementView.swift:162`). Cost if wrong: none.
2. Task 4: the Licences text cannot be selected or copied, and the list has no arrow keys (Ruling 5); this has its own backlog row. The GPUI `THIRD-PARTY.txt` row was already added by Task 4 (Ruling 9), so Task 6 did not add it twice. Cost if wrong: a user copies a licence from the bundle's files.
3. Task 5: the e2e counts (1, 12, 1) were read from the demo as it is. Cost if wrong: none.
4. Task 6: the tick-only rows (the five interchange e2e tests) are ticked from the existing GPUI tests; the file-manager and Dock opens (261, 287, 297, 308) and 266's Region name went to the backlog and the checklist's "later". The minors went to "GPUI slice 10k: review leftovers". Cost if wrong: none.
