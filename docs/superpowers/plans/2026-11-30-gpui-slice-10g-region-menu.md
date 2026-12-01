# 27.1.0 Slice 10g: The Region menu (Normalize…, fades, crossfades and the external sample editor) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The GPUI app has the Swift app's Region menu, with its keys-free items, its control-channel commands and the external sample editor behind two of them.
- Region › Normalize… asks for a peak level in a sheet (default −0.3), then normalizes the selected regions as one undo step "Normalize". The measuring runs off the UI thread.
- Region › Fade In to Cursor, Fade Out from Cursor and Remove Fades act on the selected regions at the transport position.
- Region › Crossfade makes the default crossfade (Settings › Editing, 10 ms; the whole overlap when shorter), Equal Power, on the later of two overlapping regions. Remove Crossfade turns it back into a plain fade in.
- Region › Open in External Editor writes the region's copy, opens it in the chosen editor (asking for one first from the menu), and watches it: each stable save lands as one "External Edit" step. Reload External Edit imports by hand.
- `region.normalize`, `region.crossfade`, `region.remove_crossfade`, `region.set_fade_shape`, `region.open_external` and `region.reload_external` answer on the control channel as Swift's did, with `VIZDAW_EXTERNAL_EDITOR=stub` for the e2e.

**Architecture:**
- **Swift's model is ported as it was**, split by responsibility:
  - `M/RegionCommands.swift` (the commands, the crossfade target, the channel arms)
  - `M/ExternalEditWatcher.swift` (the stable rule) and `M/ExternalEditModel.swift` (one document's copies)
  - `S/ExternalEditing.swift` (the live opener) and `S/AppCommands.swift:276-310,495-520` (the menu and its two dialogs)
- **App (`vizdaw-app`).**
  - `region_commands.rs` (new): `REGION_COMMANDS`, `enabled`, `run`, `perform_from_menu`, the crossfade target and the channel arms. `commands.rs` routes to it as it routes the Modify commands.
  - `normalize.rs` (new): the Normalize request, run off the UI thread through the store's `read` path (Ruling 2). It replaces the body of 10f's `DocumentModel::normalize_events`, so the Audio Editor's Normalize button moves off the thread too.
  - `external/` (new): `watcher.rs` (stamps, the probe, the stable rule), `model.rs` (`ExternalEdits`, per document), `opener.rs` (the opener trait, the fake, the stub and the live one).
- **Session seams.** `DocSession` gains `open_external`, `external_edit` and `apply_external_edit`. They forward to core-ffi methods that exist already (`session.rs:12159,12254,12312`). `FakeSession` scripts them. `normalize_regions` exists (10f).
- **GPUI.**
  - `menus.rs`: the Region menu, after Track and before Drum.
  - `sheets/normalize.rs` (new): the Normalize… sheet on `sheet_host`, as `sheets/project_settings.rs` is built.
  - `shell.rs`: `run_command` opens the sheet on the `"Normalize"` dialog and the editor chooser on `"Choose External Editor"`, as it starts the rename on `"Rename Track"`.
  - `control.rs` and `menus::routed`: the `region.*` ids go through `commands::run_in`.
- **The core is not changed.** Every edit (`AudioEdit::{FadeTo, RemoveFades, Crossfade, RemoveCrossfade, SetFades}`), `normalize_regions`, the external-edit calls and the registry entries (`core-control/src/registry.rs:1695-1800,3045-3125`) exist already.

**Tech Stack:** Rust 2024; GPUI at the slice 1 pin; `core-ffi` (`edit`, `normalize_regions`, `open_external`, `external_edit`, `apply_external_edit`, `job`), `core-control`, `core-media` (the e2e's CAF writer), `vizctl`. No new dependency (Ruling 5).

**Spec:** `docs/superpowers/specs/2026-11-20-cross-platform-27-1-design.md`.
- The Region menu:
  - plan 5b (`docs/superpowers/plans/2026-10-19-regions-in-editors.md`), Task 8 and Ruling 18 (the Normalize… level);
  - plan 5f-3 (`docs/superpowers/plans/2026-11-02-external-editor.md`), Rulings 2–7, and spec §11–12.1 it cites;
  - plan 6c (`docs/superpowers/plans/2026-11-11-crossfades.md`), Task 5 and its Rulings 5 and 9.
- Parity rows in `docs/superpowers/specs/2026-11-22-parity-checklist.md`:
  - the nine Region rows (:116-124)
  - README heading "External sample editor (plan 5f-3)" (:518)
  - README heading "Crossfades (plan 6c)" (:530), its Region-menu half
  - README heading "Regions in the editors (plan 5b)" (:510), step 121 only
  - e2e `regions_normalize_relink_and_trash` (:548, its Normalize half), `edits_a_region_through_the_stub_editor` (:558) and `crossfades_over_the_channel`
- Swift sources, all at tag `swift-parity-baseline`. Read them with `git show "swift-parity-baseline:<path>"`, quoted (zsh reads `:a` as a history modifier).
  - `S/` = `app/Sources/VizDAW/`, `M/` = `app/Sources/VizDAWAppModel/`, `T/` = `app/Tests/VizDAWAppModelTests/`.
  - The files:
    - `M/RegionCommands.swift` (all of it)
    - `M/ExternalEditModel.swift`
    - `M/ExternalEditWatcher.swift`
    - `S/ExternalEditing.swift` (the live watch and opener)
    - `S/AppCommands.swift:276-310` (the menu) and `:495-520` (Normalize… and Open in External Editor)
    - `M/ControlCommands.swift:618-631` (the channel arms)
    - `M/KeyBindings.swift:190,247,262-270` (keys and surfaces)
  - The tests:
    - `T/RegionCommandsTests.swift`
    - `T/ExternalEditWatcherTests.swift`
    - `T/ExternalEditModelTests.swift`
    - `T/ExternalCommandsTests.swift`
  - The Swift e2e is `crates/vizctl/tests/e2e.rs`: `regions_normalize_relink_and_trash` (:812-984), `edits_a_region_through_the_stub_editor` (:2054-2178) and `crossfades_over_the_channel` (:4149-4337).
  - The README's manual steps are `app/README.md` at the tag: 121 (:1065-1070), 185–188 (:1735-1764) and 274, 276, 278 and 281 (:2534-2575).
  - Every string below is copied from those files; cite the file:line next to each constant.

## Global Constraints

- **Rules from slices 7a–10f that still apply:**
  - The Swift app is retired: match its behaviour, but don't keep compatibility with it.
  - Use Swift's exact strings, citing file:line. This includes U+2212 in "−96" (`M/RegionCommands.swift:101`), U+203A "›" in "Choose an external editor in Settings › Editing." (`:52`) and U+2026 in "Normalize…".
  - The UI says "track", never "lane". Swift's channel help texts say "track" already; keep them.
  - No vendor or DAW brand names in repo text (Opcode, Logic, Apple beyond platform facts, Midas, Soundcraft, NI/Native Instruments, Microsoft, Ableton, Steinberg/Cubase, ROLI). Licence notices are exempt. Name no third-party sample editor in tests, docs or comments; write "a sample editor".
  - GPUI tests press `secondary-` keys.
  - Linux CI runs the GPUI tests and the e2e on the offline backend, and every 10g test must pass there.
- **Every cargo command runs under a process-group alarm.** macOS has no `timeout`. Wrap every `cargo` call, including `fmt` and `clippy`, like this:
  ```
  perl -e '$t=shift;$p=fork;if(!$p){setpgrp(0,0);exec @ARGV}$SIG{ALRM}=sub{kill 9,-$p;exit 142};alarm $t;waitpid($p,0);exit($?>>8)' 1500 cargo test -p vizdaw-app
  ```
  - The first number is seconds. Use 1500 for a crate's tests or clippy, and 2400 for the e2e build plus run.
  - Exit 142 means it timed out. Treat that as a hang to diagnose, never as a pass, and never rerun it longer to get past it.
  - Leave nothing running. Never kill a process you did not start.
- **Before every commit:** `export PATH="$HOME/.cargo/bin:$PATH"`, then, each under the alarm:
  - `cargo fmt --all -- --check`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - the tests the task names

  CI stops at Format.
- **Disk:** `target/debug` fills the disk. When `df -h .` shows less than 20 GB free, run `cargo clean -p vizdaw-gpui -p vizdaw-app` before building.
- **Running the e2e on the Mac:** `cargo build -p vizdaw-gpui -p vizdaw-scan`, then `VIZDAW_E2E_APP=target/debug/vizdaw-gpui VIZDAW_AUDIO=offline cargo test -p vizctl --test e2e_gpui -- --ignored --exact <name>`. Both run under the alarm.
- **Safety:**
  - Never launch the app against the real home directory: tests use `temp_home()`.
  - No GUI or computer-use tools.
  - No test launches a real application. App and GPUI tests use `FakeOpener`; the e2e uses `VIZDAW_EXTERNAL_EDITOR=stub`. Only `LiveOpener` spawns a process, and only from the app binary.
  - Never commit `.DS_Store`, `.superpowers/`, generated FFI files, `target/` or brand assets. This slice adds no FFI.
- **Commit trailers:**
  ```
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01F7df6grqTdqHgc2d2X359P
  ```
- **Seams:** no app or GPUI unit test opens a real session or touches the real disk outside a temp folder.
  - `region_fake()` (Task 1) ports Swift's `RegionCommandsTests.model()` (`T/RegionCommandsTests.swift:10-14`), `crossfade_fake()` its `crossfadeModel()` (`:85-100`) and `fade_shape_fake()` its `fadeShapeModel()` (`:362-377`). Build each on `audio_fake_with` (10f) where the regions fit; cite the Swift lines.
  - Edits are read through `f.edits()`, calls through `f.calls()`, normalizations through `f.normalizations()`.
  - The external model takes `ExternalTools { opener, probe, now }` (Task 3); tests pass `FakeOpener`, `FakeProbe` and a `FakeClock`.
- **No pane leaks (10e Outcome 5).**
  - Every Region command acts on the document of the window it came from: the key window's document for a menu item or key, the `window` argument's for the channel. Never `store.front()` and never another document's selection.
  - The Normalize… sheet belongs to the window that opened it, and its OK acts on that window's document even if another window is key by then.
  - Each external watch belongs to one document. Closing a document stops only its own watches.
  - Each such path has a test against a second document (Tasks 1, 2, 3 and 5).
- **No per-frame writes (10e Outcome 6).**
  - Render and prepaint read only. The Region menu's model is built from `commands::enabled`, which reads; building it writes nothing.
  - The external tick runs in `DocumentModel::idle`, never in render. It reads each copy's stamp at most every `STAT_EVERY = 250 ms` (Ruling 5) and writes only when a stamp changed or an import started or ended.
  - A per-frame `cx.notify()` or `cx.defer` that always fires is a bug, even when the test does not hang.
- **Stale snapshots.** Every edit is built at action time from the rows read then: the crossfade target, the fade shape's lengths, the selection's events. A Normalize that lands applies a fresh `session.snapshot()`, never the snapshot its request carried (Ruling 2).
- **The gesture-serial guard.** No Region command runs while a drag is open: each refuses with `GESTURE_OPEN` ("Finish the drag first.") and opens no gesture of its own. Normalize running holds the document's other edits off the same way (Ruling 2). A drag that opens while a Normalize runs is refused before `begin_edit`.
- **Linux menu-bar labels.** The Linux in-window menu bar gains "Region", which is also a word in region element labels ("Region tone on …") and the Audio Editor's "Region Gain". The e2e never finds a node by the bare label "Region": it uses `find_role_value`, the region's `labelled_like` prefix "Region tone on ", or searches inside the editor group (`in_audio_editor`).
- **No wall-clock timing in tests.** No test asserts on elapsed time, uses a fixed sleep, or relies on a frame or a window event arriving within a deadline.
  - The watcher's one-second rule runs on a `FakeClock` the test advances.
  - Background Normalize in app tests runs through `take_normalize_read().run()` on the test thread, or through the store with a `ReadHold` the test releases. GPUI tests advance with `run_until_parked`.
  - The e2e waits on state with a deadline (`wait_for_state`, `wait_for_undo`, up to `WAIT_MS`). It never sleeps a fixed time in place of a condition.
- **Long work off the UI thread.** Normalize measures audio, so it runs through the store's `read` path (Task 2). Nothing the menu, a key or the channel runs reads audio on the UI thread. The trim snap stays where 10f left it (Ruling 3).
- **The look:** theme tokens only. The Normalize… sheet takes `sheet_host`'s chrome. `no_source_file_keeps_a_colour_literal` stays green.
- **Out of scope:**
  - **Region handles in the arrangement and the Piano Roll's region strip** (README 119, 120, 275, 276 and 279's drags). They are "Regions in the editors (plan 5b)" (10f Out of scope). The Audio Editor's X handle, Crossfade box and shape menu are 10f's.
  - **The Media Pool, Relink's copy-back, Rename Media and the trash on Save** (the rest of `regions_normalize_relink_and_trash`; Ruling 10).
  - **The Inspector's crossfade line** (README 278). It is the Inspector's.
  - **`ui.drag`** (10f Ruling 5).
- **Review pace:** reviewers fix only crashes, data loss and wrong overwrites. Every other edge case goes to the backlog.

## Review Focus

1. **A Normalize that lands on a document that moved (wrong overwrite).** While a Normalize runs, the document's edits, undo, redo, drags and a second Normalize are refused with `NORMALIZE_RUNNING`. When it lands, the document shows the session's state then, never the snapshot from the start. A reply for a closed document is dropped. A reply that failed leaves the lock released.

   Tests: `a_running_normalize_holds_other_edits_off`, `the_landing_reads_a_fresh_snapshot`, `a_reply_for_a_closed_document_is_dropped` and `a_failed_normalize_releases_the_lock` (Task 2).
2. **Crossfade and fade-shape targets from a hostile selection.** Three selected regions, a duplicated id, two regions on two tracks, a MIDI event among them, a region that overlaps nothing, or ids from the channel that name another track: no target, no edit, and the channel answers before any edit. A shape edit keeps both lengths as they are at the action.

   Tests: Task 1's ports of `crossfadeTargetsTheLaterRegion`, `crossfadeChannelRefusesHostileArguments` and `setFadeShapeRefusesHostileArguments`, and the new `the_target_never_spans_two_tracks`.
3. **External copies saved quickly, deleted or outliving their document.** Two saves within the stable second land as one import. A region deleted after Open stops its watch, with one alert at most. A closed document starts no import. A busy core retries at the next tick without a second status line or an alert loop.

   Tests: Task 3's ports of `aSecondSaveRestartsTheSecond`, `aDeletedRegionStopsItsWatch`, `closingStopsEveryWatch`, `aBusyImportIsRetried`, and the new `a_watch_never_crosses_documents`.
4. **Hostile `app` paths and copy paths for the opener.** A relative path, a missing file, a macOS path that is not a `.app` folder, a Linux path that is not an executable file, and a path with spaces, quotes, `;` or `$(…)` are refused or passed as one argument, never through a shell.

   Tests: `editor_app_refuses_what_is_not_an_application` and `the_live_opener_passes_one_argument_and_no_shell` (Task 4).
5. **The menu and its sheet act on their own window's document.** With two documents open, Region › Crossfade from the second window crosses only its regions. The Normalize… sheet opened on window A normalizes A's selection even when B is key at OK. The menu's enabled flags follow the key window's document.

   Tests: `the_menu_acts_on_its_own_windows_document` and `the_normalize_sheet_keeps_its_window` (Task 5).

---

### Task 1: The Region commands in the app

**Files:**
- Create: `crates/vizdaw-app/src/region_commands.rs`
- Modify:
  - `crates/vizdaw-app/src/lib.rs`: `pub mod region_commands`.
  - `crates/vizdaw-app/src/commands.rs`: `enabled` 424, `perform_from_menu_in` 480, `is_on` 585 and `run_in` 647 route `REGION_COMMANDS` and `"region.set_fade_shape"` to the new module, beside the `MODIFY_COMMANDS` arms. `pub use crate::region_commands::REGION_COMMANDS`.
  - `crates/vizdaw-app/src/editor/nudge.rs` (or a sibling `region_prefs` on `DocumentModel`): `set_region_prefs(RegionPrefs)`, stamped before each command as `set_nudge_settings` is (Ruling 7).
  - `crates/vizdaw-app/src/testing.rs`: `region_fake()`, `crossfade_fake()` and `fade_shape_fake()`.
- Test: `crates/vizdaw-app/tests/region_commands.rs` (new)

**Interfaces:**
- Consumes: 10f's `audio_editor::handles::{FADE_SHAPES, crossfade_room}`, `DocumentModel::{selection, selected_seq, lane_events, media_rows, last_transport, edit, gesture_open, refresh_selection, report, set_status}`, `editing_prefs::CROSSFADE_DEFAULT`, `mixer::math::StripEntry::clean`, `commands::{Ran, ran, check_names}`.
- Produces (ports `M/RegionCommands.swift`):
  - **The ids:** `pub const REGION_COMMANDS: &[&str]` with the eight menu ids of `:31-33`, in menu order, and `pub const SET_FADE_SHAPE: &str = "region.set_fade_shape"` (key-only, not in the list, as Swift's `ids`).
  - **Constants** (cite each): `CROSSFADED_START` (`:28`), `NO_CROSSFADE_TARGET` (`:47`), `NO_CROSSFADE_MESSAGE` (`:48`), `NO_EDITOR` (`:52`), `ONE_REGION_MESSAGE` (`:53`), `DEFAULT_PEAK_DB = -0.3` (reuse 10f's `audio_editor::model::DEFAULT_PEAK_DB`), `MAX_CROSSFADE_MS = 3_600_000.` (`:122`), and the menu's Normalize strings: `NORMALIZE_TITLE = "Normalize"`, `NORMALIZE_MESSAGE` (`S/AppCommands.swift:512`), `NORMALIZE_LABEL = "Peak level in dB"` and `NORMALIZE_BAD_LEVEL = "Enter a level from \u{2212}96 to 0 dB, like -0.3."` (`:516`).
  - **`pub struct RegionPrefs { pub crossfade_ms: f64, pub editor: ExternalEditorChoice }`** with `Default` (`CROSSFADE_DEFAULT`, `None`). `ExternalEditorChoice` is defined here as `pub enum ExternalEditorChoice { None, App(PathBuf), Stub }` (`M/ExternalEditModel.swift:6-10`); Task 4 builds it from the prefs and the environment.
  - **Pure helpers:**
    - `parse_peak(&str) -> Option<f64>` (`:117-121`): U+2212 reads as `-`; finite, −96…0.
    - `parse_length_ms(&str) -> Option<f64>` (`:125-132`): `StripEntry::clean`, then only `0123456789.eE+-`, finite, `> 0`, `≤ MAX_CROSSFADE_MS`.
    - `shape(&str) -> Option<FadeShapeRow>` (`:135-143`).
    - `sample_rate(row, d) -> u32` (`:147-151`) and `frames_for_ms(ms, row, d) -> u64` (`:155-159`): rounded, at least 1, at most 1e15.
  - **On `DocumentModel` (or free functions taking `&mut DocumentModel`):**
    - `crossfade_target(d) -> Option<(EventRow, (u64, u64))>` (`:60-79`), reading this document's selection and `lane_events` only.
    - `selected_region(d) -> Option<EventRow>` (`:332-341`).
  - **The command entries:**
    - `enabled(id, d) -> bool` (`:65-71`): false while a gesture is open or a Normalize runs (Task 2 adds the second); Crossfade needs a target, Remove Crossfade a target with a crossfade, the external pair exactly one selected event, the rest at least one.
    - `run(id, args, d) -> Result<Ran, ControlError>`: the channel. Normalize with `peak_db` calls `d.normalize_events` (Task 2 makes it run in the background); without `peak_db` it is `ControlError::dialog("Normalize", &["peak_db"])`; a bad one is `invalid_params` "`peak_db` must be a level from -96 to 0 dB, like \"-0.3\"" (`M/ControlCommands.swift:621-624`). Crossfade and Remove Crossfade are `runChannel` (`:191-268`), with Swift's `bad(param, why)` texts. `region.set_fade_shape` is `runSetFadeShape` (`:281-330`), status "Fade In: S-Curve". Fade In/Out to Cursor and Remove Fades send `FadeTo { events, at: last_transport().tick, fade_in }` and `RemoveFades { events }` (`:84-90`). The external pair returns `unavailable` here until Task 4 fills it.
    - `perform_from_menu(id, d) -> Result<Ran, ControlError>`: the menu and keys. Normalize is `ControlError::dialog("Normalize", &["peak_db"])` (the UI opens the sheet, Task 5). Crossfade uses `RegionPrefs.crossfade_ms` with `CrossfadeLengthRow::UpTo`. A refusal goes to the status line, as `modify_commands::perform_from_menu` does.
    - `is_on(id, d) -> bool`: always false (`:72`).
- [ ] **Step 1: Write the failing tests.** Port each test of `T/RegionCommandsTests.swift` by name, with every assertion:
  - `every_command_needs_selected_events` (`:15-22`)
  - `fades_use_the_transport_position` (`:24-40`): with the fake's transport at tick 15 360, Fade In to Cursor sends `FadeTo { events: [71], at: 15_360, fade_in: true }`.
  - `normalize_sends_the_peak_and_reports_busy` (`:42-60`). Until Task 2 this runs synchronously; Task 2 rewrites its middle to run the taken request.
  - `peak_text_parses` (`:62-69`): `"−1"` (U+2212) is `Some(-1.0)`; `"1"`, `"nan"`, `"-inf"`, `"-97"` and `""` are `None`.
  - `a_gesture_blocks_the_commands` (`:71-83`)
  - `crossfade_targets_the_later_region` (`:102-120`)
  - `menu_crossfade_sends_the_default_up_to` (`:122-132`): with `RegionPrefs { crossfade_ms: 10., .. }` at 48 kHz, `Crossfade { event, length: UpTo { frames: 480 }, shape: EqualPower }`.
  - `crossfade_channel_builds_the_edit` (`:134-167`)
  - `crossfade_channel_refuses_hostile_arguments` (`:169-235`): every case, each `invalid_params` with Swift's message, and `f.edits()` unchanged.
  - `crossfade_channel_carries_the_settle_notes` (`:237-247`)
  - `crossfade_is_unavailable_during_a_gesture` (`:249-262`)
  - `remove_crossfade_needs_a_crossfade` (`:264-284`)
  - `crossfade_ids_never_run_fade_to` (`:286-330`)
  - `channel_remove_without_a_crossfade_is_unavailable_before_the_core` (`:332-347`)
  - `a_bad_default_length_still_makes_one_frame` (`:349-360`)
  - `set_fade_shape_keeps_the_length` (`:379-418`)
  - `set_fade_shape_refuses_hostile_arguments` (`:420-479`)

  New:
  - `the_target_never_spans_two_tracks` (Review Focus 2): two overlapping regions selected on two different tracks give `crossfade_target == None`, and `enabled("region.crossfade")` is false.
  - `the_commands_act_on_their_own_document` (the second instance): two `DocumentModel`s on two fakes, A with region 71 selected and B with nothing. `perform_from_menu("region.remove_fades", A)` sends one edit to A's fake and none to B's; on B it is refused with `NO_SELECTION` ("Select audio regions first.", `:59`).
  - `normalize_from_the_menu_names_its_dialog`: `perform_from_menu("region.normalize")` is `Err` with `dialog == Some("Normalize")` and sends nothing.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test region_commands`. Expected: FAIL (no `region_commands` module).
- [ ] **Step 3: Implement** in `region_commands.rs`. Build every edit from rows read at the call (Global Constraints: stale snapshots). Reuse `FADE_SHAPES` and `crossfade_room` from 10f's `handles.rs`; add no second copy.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `region: the Region commands in the app`.

### Task 2: Normalize off the UI thread

**Files:**
- Create: `crates/vizdaw-app/src/normalize.rs`
- Modify:
  - `crates/vizdaw-app/src/audio_editor/model.rs`: `normalize_events` 706 starts the request instead of calling the session.
  - `crates/vizdaw-app/src/document.rs`: a field `normalize: NormalizeState`. `DocumentModel::normalizing() -> bool`.
  - `crates/vizdaw-app/src/document/editing.rs`: `change` 82 refuses while `normalizing()`.
  - `crates/vizdaw-app/src/editor/gesture.rs`: `begin_gesture_from` 86 refuses while `normalizing()`, before `begin_edit`.
  - `crates/vizdaw-app/src/document.rs`: `undo` 1066 and `redo` refuse while `normalizing()`.
  - `crates/vizdaw-app/src/store/opening.rs`: `ReadFor::Normalize(DocId)`, `ReadAnswer::Normalize(NormalizeReply)`, `DocumentStore::start_normalize(doc)`, landed in `land_answer` 1210.
  - `crates/vizdaw-app/src/region_commands.rs`: `enabled` is false while `normalizing()`.
  - Update 10f's tests that read `normalizations()` straight after a Normalize: `tests/audio_editor_model.rs:341` (`normalize_uses_the_typed_peak_and_never_a_dialog`) and Task 1's `normalize_sends_the_peak_and_reports_busy`. Each runs the taken request on the test thread, then lands it. Change no other assertion.
- Test: `crates/vizdaw-app/tests/normalize.rs` (new)

**Interfaces:**
- Consumes: `DocSession::{normalize_regions, snapshot}`, the store's `read`/`land` path and `ReadHold` (`tests/region_waves.rs`'s thread test), `apply`, `refresh_selection`, `report`.
- Produces (Ruling 2):
  - **Constants** (new, no Swift source; Ruling 2): `NORMALIZING = "Normalizing\u{2026}"` (the status line while it runs) and `NORMALIZE_RUNNING = "Normalize is still running; try again in a moment."` (the refusal).
  - **`pub struct NormalizeRequest { events: Vec<u64>, peak_db: f32, session: Arc<dyn DocSession>, generation: u64 }`** with `fn run(self) -> NormalizeReply`. `NormalizeReply { generation, result: Result<(), VizError> }`. The request's snapshot is dropped in `run`, never carried.
  - **On `DocumentModel`:**
    - `normalize_events(&mut self, events: &[u64], peak_db: f64) -> Result<(), String>` keeps its 10f checks and messages (`NO_SELECTION`, `GESTURE_OPEN`, `PEAK_RANGE`), adds `NORMALIZE_RUNNING`, then queues the request, sets the status to `NORMALIZING`, and answers `Ok(())` for "started".
    - `take_normalize_read(&mut self) -> Option<NormalizeRequest>`.
    - `land_normalize(&mut self, reply: NormalizeReply) -> bool`. A reply for another generation is dropped. `Ok` applies `session.snapshot()` read now, then `refresh_selection`, and clears the status if it is still `NORMALIZING`. `Busy` sets the status to the core's message with no alert; another error is `report`ed. Either way the lock is released.
  - **On `DocumentStore`:** `start_normalize(doc)` runs the waiting request through `read`, one per document. `normalize_events` callers that hold the store call it after; the GPUI paths do so in Task 5. A closed document's reply is dropped by `land_answer`.
- [ ] **Step 1: Write the failing tests** (`audio_fake()`, region 71 selected):
  - `normalize_runs_off_the_calling_thread`: through `DocumentStore`, with a `ReadHold`, the fake records the normalize on a thread other than the test's. Follow `tests/region_waves.rs`'s thread test; no sleep.
  - `a_running_normalize_holds_other_edits_off` (Review Focus 1): after `normalize_events(&[71], -1.)` and before landing:
    - `edit(SetGain {..})` is false and the status is `NORMALIZE_RUNNING`;
    - `begin_gesture("Region Gain", ..)` is false and `calls()` has no `begin_edit`;
    - `undo()` sends no `undo` call;
    - a second `normalize_events` is `Err(NORMALIZE_RUNNING)`;
    - `region_commands::enabled("region.fade_in_to_cursor")` is false.
  - `the_landing_reads_a_fresh_snapshot`: the fake's `snapshot()` after the run has region 71 at +11.04 dB and a bumped version. After `land_normalize`, the model shows that version, and `calls()` holds a `snapshot` call made after the normalize.
  - `a_failed_normalize_releases_the_lock`: with `set_normalize_error(Some(Busy("…still being built…")))`, the status is that message, no alert is up, and `edit(..)` works again.
  - `a_reply_for_a_closed_document_is_dropped`: start through the store with a hold, close the document, release: nothing panics, and no other document's model changes.
  - `the_audio_editor_normalize_runs_in_the_background`: `audio_normalize()` queues the request with the Peak box's level; `normalizations()` is empty until it runs.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test normalize`. Expected: FAIL.
- [ ] **Step 3: Implement** as `audio_editor/waves.rs` does its reads. Keep every refusal at the choke points named above; touch no other edit path (others are backlog, Ruling 2).
- [ ] **Step 4: Run** `cargo test -p vizdaw-app`. Expected: PASS, with the two updated 10f tests green.
- [ ] **Step 5: Commit** `region: Normalize runs off the UI thread`.

### Task 3: The external edit watcher and model

**Files:**
- Create:
  - `crates/vizdaw-app/src/external/mod.rs`
  - `crates/vizdaw-app/src/external/watcher.rs`
  - `crates/vizdaw-app/src/external/model.rs`
  - `crates/vizdaw-app/src/external/opener.rs` (the trait and the fakes; the live opener is Task 4's)
- Modify:
  - `crates/vizdaw-app/src/lib.rs`: `pub mod external`.
  - `crates/vizdaw-app/src/session.rs`: `DocSession` gains `open_external(event) -> Result<ExternalEditRow>`, `external_edit(event) -> Result<ExternalEditStateRow>` and `apply_external_edit(event, path: String) -> Result<u64>`; the `Session` impl forwards each.
  - `crates/vizdaw-app/src/testing.rs`: `FakeSession` scripts the three (`set_external_copy(event, path)`, `set_external_state(event, ExternalEditStateRow)`, `set_apply_external_error(Option<VizError>)`, `applied_external() -> Vec<(u64, String)>`), and the job states it answers for an import (`set_job_state(id, JobStateRow)` if not there).
  - `crates/vizdaw-app/src/document.rs`: a field `external: ExternalEdits`; `idle` 426 calls `external_tick()`; `save_as` 1161 calls `external_forget_gone()` after an untitled project's Save As.
  - `crates/vizdaw-app/src/store.rs`: `close` 457 calls the document's `external_stop_all()` first.
- Test: `crates/vizdaw-app/tests/external_watcher.rs` and `crates/vizdaw-app/tests/external_model.rs` (new)

**Interfaces:**
- Consumes: `DocumentModel::{start_job, jobs, alert, status}`, `JobKindRow::ExternalEdit` (`jobs.rs:187,207`), core-ffi's `ExternalEditRow` and `ExternalEditStateRow`.
- Produces (ports `M/ExternalEditWatcher.swift`, `M/ExternalEditModel.swift`):
  - **`watcher.rs`:**
    - `pub struct FileStamp { pub size: u64, pub modified: SystemTime }` (`Copy, Eq`).
    - `pub trait FileProbe { fn stamp(&self, path: &Path) -> Option<FileStamp>; }`, `DiskProbe` (`symlink_metadata`, regular files only), and `FakeProbe` (a shared map the test sets).
    - `pub trait Clock { fn now(&self) -> Instant; }`, `SystemClock` and `FakeClock` (`advance(Duration)`).
    - `pub const STABLE: Duration = Duration::from_secs(1)` (`:89`) and `pub const STAT_EVERY: Duration = Duration::from_millis(250)` (Ruling 5).
    - `pub struct ExternalEditWatcher` with `new(path, applied: Option<FileStamp>)`, `poll(&mut self, probe, now)` (reads the stamp at most every `STAT_EVERY`; a stamp unlike the last seen is Swift's `changed()`), `due(probe, now) -> Option<FileStamp>`, `applied(s)`, `skip(s)`, `changed_since_applied(probe) -> Option<FileStamp>`, `stop()`, `path() -> &Path`. The rules of `:115-160` are kept exactly.
  - **`opener.rs`:** `pub trait ExternalOpener { fn open(&self, file: &Path, app: Option<&Path>) -> Result<(), VizError>; fn late_failures(&self) -> Vec<String>; }`. `FakeOpener` records `opened() -> Vec<(PathBuf, Option<PathBuf>)>` and has `set_error` and `set_late_failure` (`M/ExternalEditModel.swift:38-60`). `StubOpener` records `last()` and opens nothing (`:64-72`).
  - **`pub struct ExternalTools { pub opener: Rc<dyn ExternalOpener>, pub probe: Rc<dyn FileProbe>, pub clock: Rc<dyn Clock> }`**, defaulting to the fakes. `DocumentModel::set_external_tools(ExternalTools)` is how the GPUI app hands over the live ones (Task 4).
  - **`model.rs`:** `pub enum ExternalOutcome { Importing(u64), Unchanged, Unavailable(String), Busy(String), Failed(String) }` (`:13-25`), the constants `OPEN_FAILED_TITLE`, `FAILED_TITLE`, `GONE_MESSAGE`, `NO_EDIT_MESSAGE`, `IMPORTING_MESSAGE` and `WAITING_MESSAGE` (`:101-106`), and `pub(crate) struct ExternalEdits` holding the watchers, `running`, `written`, `waiting`, `retries` and `closed` of `:108-131`.
  - **On `DocumentModel`:** `external_open(region, app: Option<&Path>) -> Result<String, VizError>`, `external_reload(region, announce: bool) -> ExternalOutcome`, `external_tick()`, `external_forget_gone()`, `external_stop_all()`, `external_watched() -> Vec<u64>` and `external_importing() -> Vec<u64>`. Each follows its Swift function (`:136-262`), on this document's own `external` and session only. A late failure from the opener is drained in `external_tick` and becomes the alert `OPEN_FAILED_TITLE`.
- [ ] **Step 1: Write the failing tests.**
  - `external_watcher.rs`: port each test of `T/ExternalEditWatcherTests.swift` by name, with every assertion, on `FakeProbe` and `FakeClock`. Swift's `watching.fire(path)` becomes a stamp change on the probe followed by `poll` past `STAT_EVERY`:
    - `a_change_is_due_after_one_stable_second` (`:39-56`)
    - `a_second_save_restarts_the_second` (`:58-71`)
    - `a_file_still_growing_is_not_due` (`:73-87`)
    - `one_change_is_applied_once` (`:89-106`)
    - `the_probe_reads_the_file_a_rename_put_there` (`:108-119`), on a temp folder with `DiskProbe`
    - `a_deleted_file_waits_for_its_return` (`:121-139`)

    New: `the_disk_is_read_at_most_every_quarter_second`: a counting probe sees one read across ten `poll`s within 200 ms, and a second at 250 ms.
  - `external_model.rs`: port each test of `T/ExternalEditModelTests.swift` by name, with every assertion: `open_writes_opens_and_watches` (`:47`), `a_stable_change_starts_one_import` (`:59`), `a_save_during_an_import_is_applied_after_it` (`:84`), `reload_re_checks` (`:105`), `reload_right_after_open_is_unchanged` (`:117`), `reload_after_reopen_says_the_copy_is_gone` (`:127`), `closing_stops_every_watch` (`:139`), `open_failures_are_reported` (`:164`), `a_cancelled_import_stays_armed` (`:182`), `a_deleted_region_stops_its_watch` (`:204`), `a_busy_import_is_retried` (`:225`), `a_busy_reload_is_retried` (`:253`), `a_busy_reload_retries_a_skipped_change` (`:278`), `a_busy_channel_reload_is_not_retried` (`:294`), `an_untitled_save_as_stops_the_trashed_copies_watches` (`:308`), `a_titled_save_as_keeps_watching` (`:324`), `an_untitled_save_as_keeps_a_copy_left_behind` (`:336`), `a_settled_unchanged_copy_is_not_read_each_tick` (`:346`) and `reopening_during_an_import_keeps_the_new_copys_stamp` (`:364`).

    New: `a_watch_never_crosses_documents` (Review Focus 3, the second instance): documents A and B each open a copy; a stable change to A's copy starts one import on A's fake and none on B's; `external_stop_all()` on A leaves B's copy watched.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test external_watcher --test external_model`. Expected: FAIL.
- [ ] **Step 3: Implement.** The watcher and model call no clock or disk directly: only through `ExternalTools`. `external_tick` writes nothing when no stamp changed and no import started or ended.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `external editor: the watcher and the per-document model`.

### Task 4: The external commands and the live opener

**Files:**
- Create: `crates/vizdaw-app/src/external/live.rs` (the live opener)
- Modify:
  - `crates/vizdaw-app/src/region_commands.rs`: the external pair in `run` (`runExternal`, `M/RegionCommands.swift:395-427`), `perform_from_menu` (`runMenu`, `:433-458`) and `editor_app` (`:353-375`).
  - `crates/vizdaw-app/src/editing_prefs.rs`: `pub fn external_editor_choice(&self) -> ExternalEditorChoice`, which is `Stub` when `VIZDAW_EXTERNAL_EDITOR=stub` (read once at start through a function the tests can bypass), else `App(path)` or `None`.
  - `crates/vizdaw-app/src/surface_relay.rs`: nothing new (`region.normalize` is listed at 36); check that the key path's `NO_EDITOR` refusal is reported as the status, as `M/KeyBindings.swift:247` did.
- Test: `crates/vizdaw-app/tests/external_commands.rs` (new)

**Interfaces:**
- Consumes: Task 1 (`RegionPrefs.editor`, `ONE_REGION_MESSAGE`, `NO_EDITOR`), Task 3 (`external_open`, `external_reload`, `ExternalOutcome`, `ExternalOpener`).
- Produces:
  - **`editor_app(arg: Option<&str>, choice: &ExternalEditorChoice) -> Result<Option<PathBuf>, ControlError>`** (`:353-375`): `None` with no `app` is `unavailable` `NO_EDITOR`; `Stub` is `Ok(None)`. The path must be absolute and exist. On macOS it must be a folder ending in `.app`; on Linux an executable regular file (Ruling 6). Otherwise `failed` "`<path>` is not an application." (`:371`).
  - **The channel:** `region.open_external` answers `Ran` with status "editing `<copy>`"; Reload answers `ControlError` `failed`/`unavailable`/`busy` per outcome, status "unchanged" for `Unchanged`, and an import as a job reply (`Ran` plus the job id, as `media.import`'s channel answer carries its job; reuse that shape).
  - **The menu (`perform_from_menu`):** Open with `ExternalEditorChoice::None` is `ControlError::dialog("Choose External Editor", &["app"])`, which Task 5 turns into the chooser. Reload's outcomes go to the status line or an alert titled "Reload External Edit Failed", as `:433-447`; Open's refusal is the alert `OPEN_FAILED_TITLE`.
  - **`pub struct LiveOpener`** (`live.rs`), implementing `ExternalOpener`:
    - macOS: `Command::new("/usr/bin/open").arg("-a").arg(app).arg(file)`.
    - Linux: `Command::new(app).arg(file)`.
    - Either is spawned with no shell, `stdin`/`stdout`/`stderr` null. A thread waits for the child and sends a non-zero exit as "`<app name>` could not open `<file name>`." to a channel that `late_failures` drains (Ruling 6).
    - With `app == None` it refuses with `NO_EDITOR`, as `S/ExternalEditing.swift` `WorkspaceOpener` did.
- [ ] **Step 1: Write the failing tests.** Port each test of `T/ExternalCommandsTests.swift` by name, with every assertion, on `FakeOpener` and a temp folder (`:54-58`):
  - `external_commands_check_their_arguments` (`:60-105`)
  - `open_answers_with_the_copys_path` (`:107-123`)
  - `reload_with_nothing_changed_answers_unchanged` (`:125-132`)
  - `reload_with_a_change_is_a_job` (`:134-149`)
  - `the_menu_items_are_enabled_for_one_region` (`:151-167`)
  - `a_key_with_no_editor_shows_the_settings_message` (`:169-190`)
  - `the_open_key_with_an_editor_set_opens_the_copy` (`:192-211`)
  - `a_key_or_surface_reload_reports_as_the_menu_does` (`:213-228`)
  - `the_menu_items_report_in_the_window` (`:230-245`)
  - `the_editor_preference_is_kept` (`:247-257`), against `EditingPrefs` and `Prefs` in a temp home.

  New:
  - `editor_app_refuses_what_is_not_an_application` (Review Focus 4): a relative path is `invalid_params` (the registry's `Path` kind) or `failed`, as the e2e's step 1 expects; a missing path, a plain file on macOS and a non-executable file on Linux (`cfg`-gated) are `failed` "… is not an application.".
  - `the_live_opener_passes_one_argument_and_no_shell` (Review Focus 4): with a temp script as the "editor" that writes its `$#` and `$1` to a file, `LiveOpener::open` on a copy named `a b; $(touch x) "q".wav` gives `1` and that exact name, and no `x` appears. On macOS the test targets the Linux branch through a `pub(crate) fn command(app, file) -> Command` both branches build, and asserts its program and arguments instead of running `open`.
  - `the_stub_choice_comes_from_the_environment`: `ExternalEditorChoice` built with the stub flag is `Stub`, and without it follows the saved path.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test external_commands`. Expected: FAIL.
- [ ] **Step 3: Implement.** No `sh -c`, no string-built command line.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `external editor: the commands and the live opener`.

### Task 5: The Region menu, the Normalize… sheet and the channel in GPUI

**Files:**
- Create: `crates/vizdaw-gpui/src/sheets/normalize.rs`
- Modify:
  - `crates/vizdaw-gpui/src/sheets/mod.rs`: `pub mod normalize`.
  - `crates/vizdaw-gpui/src/menus.rs`:
    - `menu_model` 656: `menu("Region", …)` after "Track" and before "Drum", with `cmd(id)` for each of `REGION_COMMANDS` in order and a separator before `region.open_external` (`S/AppCommands.swift:276-310`). The comment cites the Swift lines.
    - `routed` 210: also `REGION_COMMANDS` and `SET_FADE_SHAPE`.
  - `crates/vizdaw-gpui/src/shell.rs` `run_command` 805:
    - stamps `d.set_region_prefs(RegionPrefs { crossfade_ms: s.editing.crossfade_ms(), editor: s.editing.external_editor_choice() })` beside `set_nudge_settings` 826;
    - on `e.dialog == Some("Normalize")` shows `sheets::normalize::show(self, window, cx)`;
    - on `e.dialog == Some("Choose External Editor")` opens `settings_window::editing::EDITOR_PANEL` (as `choose_editor` 358 does), saves the choice, then runs `region.open_external` again from the menu path; a cancelled panel does nothing (`S/AppCommands.swift:500-506`);
    - after a Normalize starts, calls `store.start_normalize(doc)`.
  - `crates/vizdaw-gpui/src/audio_editor/mod.rs`: the bar's Normalize button calls `store.start_normalize(doc)` after `audio_normalize`.
  - `crates/vizdaw-gpui/src/control.rs` `run_command` 672: stamps the same `RegionPrefs`; starts a queued Normalize; an import job from Reload is answered as other job commands are.
  - `crates/vizdaw-gpui/src/app_state.rs`: each document gets `ExternalTools { opener: LiveOpener or StubOpener (by the choice), probe: DiskProbe, clock: SystemClock }` when it opens.
- Test:
  - `crates/vizdaw-gpui/tests/region_menu.rs` (new), set up as `tests/audio_editor.rs` with `region_fake()`/`crossfade_fake()` and `FakeOpener`.
  - Update `tests/menus.rs` (the menu order and the Region menu's items) and the control tests that listed `region.*` as `not_yet`, if any. Change no other assertion.

**Interfaces:**
- Consumes: Tasks 1, 2 and 4; `sheet_host::{Sheet, SheetDialog}`, `text_input::TextInput`, `file_panels::choose`.
- Produces:
  - **The sheet** (`S/AppCommands.swift:509-519`): title "Normalize", message `NORMALIZE_MESSAGE`, one `TextInput` labelled `NORMALIZE_LABEL` holding "-0.3", buttons "Cancel" and "Normalize" (default). OK parses with `parse_peak`. A bad level shows the alert "Normalize" / `NORMALIZE_BAD_LEVEL` and normalizes nothing. A good one calls `normalize_events(selection, peak)` on the sheet's own document, then `start_normalize`. Under the control channel no sheet shows (`sheet_host`'s rule).
  - `pub fn show(view: &mut DocumentWindow, window: &mut Window, cx: &mut Context<DocumentWindow>)`.
- [ ] **Step 1: Write the failing tests:**
  - `menus.rs`, `the_region_menu_follows_the_track_menu`: the titles run "… Modify, Track, Region, Drum, …", and the Region menu is "Normalize…", "Fade In to Cursor", "Fade Out from Cursor", "Remove Fades", "Crossfade", "Remove Crossfade", a separator, "Open in External Editor", "Reload External Edit". With nothing selected every item is disabled.
  - `region_menu.rs`:
    - `normalize_opens_the_sheet_with_the_default_level` (README 121): the menu item shows a sheet titled "Normalize" whose field reads "-0.3". Typing `-1` and Return, then `run_until_parked`, gives `normalizations() == [(vec![71], -1.0)]` and the undo title "Undo Normalize".
    - `a_bad_level_is_an_alert_and_normalizes_nothing`: `1` and Return shows the alert "Normalize" with `NORMALIZE_BAD_LEVEL`; `normalizations()` is empty.
    - `escape_cancels_the_sheet`: nothing is normalized.
    - `fade_in_to_cursor_uses_the_transport` (README 121): with the transport at 15 360, the item sends `FadeTo { at: 15_360, fade_in: true }`.
    - `crossfade_uses_the_settings_length` (README 281): with Settings › Editing's default crossfade at 50 ms, the item sends `UpTo { frames: 2_400 }`.
    - `open_external_with_no_editor_asks_first` (README 185): with no editor set and a fake panel backend (`file_panels::set_backend`) answering a path, the item saves it in `editing.external_editor()` and the `FakeOpener` opens the copy with it. A cancelled panel opens nothing.
    - `the_menu_acts_on_its_own_windows_document` (Review Focus 5): two demo windows, A with a crossfadable pair selected and B with nothing. The model built for B has Crossfade disabled; running the item from B's window sends nothing to A's fake.
    - `the_normalize_sheet_keeps_its_window` (Review Focus 5): the sheet opens on A, B is activated, then A's sheet takes `-1` and Return: A's fake has the normalization and B's has none.
    - `a_steady_window_rebuilds_nothing`: after `run_until_parked`, three `cx.refresh()` rounds leave `calls().len()` and the menu model unchanged (no per-frame writes).
  - Control, in `tests/control.rs`: `region_commands_answer_on_the_channel`: `region.normalize` with no params is `dialog_required` "Normalize"; with `peak_db: "-1"` it answers, and after `run_until_parked` the undo label is "Normalize"; `region.crossfade` on `crossfade_fake()` with `length_ms: "100"` and `shape: "linear"` answers undo "Crossfade"; no sheet and no alert are up after any of them.
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test region_menu --test menus --test control`. Expected: FAIL.
- [ ] **Step 3: Implement.** Follow `sheets/project_settings.rs` for the sheet and `run_command`'s Rename Track arm for the dialogs. Keys: none by default (registry); a bound key goes through `perform_from_menu` like the menu.
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui` and `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `region: the Region menu, the Normalize sheet and the channel`.

### Task 6: The e2e

**Files:**
- Modify: `crates/vizctl/tests/e2e_gpui.rs`. Reuse these helpers:
  - `App::start_with` 63, `find_node` 146, `labelled_like` 157, `wait_for_state` 190, `window_numbers` 227, `wait_for_tick` 527, `wait_for_undo` 919
  - `audio_file` 2321, `read_wav16` 2335, `find_role_value` 6119, `one_undo_step` 6412 and `in_audio_editor` 6446
  - Port Swift's `audio_file_level`, `wav` and `wait_for_label_like` from `e2e.rs` where `e2e_gpui.rs` has none.
- Test: the same file.

**Interfaces:**
- Consumes: Tasks 1–5.
- [ ] **Step 1: Write the three e2e tests.** Each is `#[ignore = "needs a window server and VIZDAW_E2E_APP"]`, with a temp home.
  - `gpui_crossfades_over_the_channel`: Swift's `crossfades_over_the_channel` (`e2e.rs:4149-4337`) step for step. Region selection clicks the gain band at `at` of the region's width, as Swift's `select` does; if the GPUI arrangement selects one region on a body click, keep Swift's point anyway. Assert `window_numbers` unchanged at the end (no sheet or panel).
  - `gpui_edits_a_region_through_the_stub_editor`: Swift's `edits_a_region_through_the_stub_editor` (`e2e.rs:2054-2178`) step for step, with `App::start_with(home, false, &[("VIZDAW_EXTERNAL_EDITOR", "stub")])`. Each wait is `wait_for_undo` or `wait_for_state` with the deadline, never a sleep.
  - `gpui_regions_normalize_and_fade_to_cursor`: the Normalize half of `regions_normalize_relink_and_trash` (`e2e.rs:812-860`), then README 121's fades (Ruling 10):
    1. The demo and `tone.caf` (96 000 frames, 0.25) imported at tick 0; the region selected by its element.
    2. `region.normalize` without params: `dialog == "Normalize"`. `"loud"`, `"nan"`, `"1"` and `-1` (a number) are `invalid_params`.
    3. `peak_db: "-1"`: then `wait_for_undo("Normalize")` (Ruling 2: the answer comes at the start), and the region's label reaches "gain +11.0 dB".
    4. Move the playhead inside the region as `transport_jumps_readouts_and_fields_over_the_channel` (`e2e_gpui.rs:812-835`) does: click the "Position" field (`find_role_value`, never a bare label search), type `1.3.1.0` and Return, then `wait_for_tick(.., 30_720)` (1 s at 120 BPM). `region.fade_in_to_cursor` gives `state.get audio_editor`'s `fade_in.frames == 48_000` (after `editors.audio_editor`), then `region.fade_out_from_cursor` gives `fade_out.frames == 48_000`, then `region.remove_fades` gives 0 for both, each `wait_for_undo` its label.
    5. The playhead outside the region: `region.fade_out_from_cursor` is refused, and the error says "the cursor is not inside a selected audio region" (README 121).
- [ ] **Step 2: Run** each e2e on the Mac (the Global Constraints command, under the 2400-second alarm). Expected: PASS. When a step fails for an app reason, fix the app with a test that fails first, not the e2e.
- [ ] **Step 3: Commit** `e2e: the Region menu's crossfades, Normalize and the stub editor`.

### Task 7: The checklist, manual checks and backlog

**Files:**
- Modify:
  - `docs/superpowers/specs/2026-11-22-parity-checklist.md`
  - `docs/testing/manual-checks.md`
  - `docs/feature-backlog.md`

- [ ] **Step 1: Checklist** (Mac cells only; the Linux cells are the controller's post-CI tick):
  - The nine Region rows (:116-124): "S10g (`<test>`)", naming the GPUI test or e2e that covers each: `region_commands` tests for all, plus `gpui_regions_normalize_and_fade_to_cursor` (normalize, fades), `gpui_crossfades_over_the_channel` (crossfade, remove crossfade, remove fades, set fade shape via the app test) and `gpui_edits_a_region_through_the_stub_editor` (the external pair).
  - "Regions in the editors (plan 5b)" (:510): "S10g (step 121 only: the Region menu; the arrangement's region handles: later)".
  - "External sample editor (plan 5f-3)" (:518): "S10g (watcher, model, menu, chooser, stub e2e; on screen: M32)".
  - "Crossfades (plan 6c)" (:530): append "; S10g (Region › Crossfade and Remove Crossfade, `region.crossfade`, `region.remove_crossfade`, `gpui_crossfades_over_the_channel`; the arrangement's X handle: later)".
  - e2e rows: `crossfades_over_the_channel` "S10g (`gpui_crossfades_over_the_channel`)", `edits_a_region_through_the_stub_editor` "S10g (`gpui_edits_a_region_through_the_stub_editor`)" and `regions_normalize_relink_and_trash` "S10g (Normalize half: `gpui_regions_normalize_and_fade_to_cursor`; relink, trash and the Media Pool: later)".
- [ ] **Step 2: Manual checks.** The next free numbers are M32 and L38.
  - **M32 (Mac)**, README 121, 185–188, 274, 276 (the menu half) and 281, in the GPUI app:
    - Region › Normalize… offers −0.3; −1 brings the peak to −1 dBFS as one undo step; `1` is refused with its alert; Esc does nothing. On a long region, the window stays responsive while it measures, and an edit tried meanwhile says it is still running.
    - Fade In to Cursor, Fade Out from Cursor and Remove Fades, with the playhead inside and outside the region; every item disabled with nothing selected.
    - Crossfade on two overlapping regions (10 ms, or the overlap when shorter), Remove Crossfade, Undo; then 50 ms in Settings › Editing, kept after a relaunch.
    - The external editor round trip of README 185–188 with a real sample editor: choose one when asked, save twice quickly, Reload with nothing changed, a save during a long Bounce, delete the region and save again, Trash and restore the copy, close and reopen.
  - **L38 (Linux, XWayland):** the Region menu in the in-window bar; Normalize…'s sheet keys; choosing an executable as the external editor in Settings › Editing, Open in External Editor launching it with the copy, and a save landing; an editor path that is not executable refused with "… is not an application.".
- [ ] **Step 3: Backlog:**
  - Mark "The Region menu" row done (slice 10g), naming what stays: the arrangement's region handles (README 119, 120, 275, 276, 279).
  - Narrow "Normalize and the trim snap off the UI thread" to the trim snap (Ruling 3), and note Normalize's lock covers `change`, gestures, undo and redo only (Ruling 2).
  - New row "File-system events for external copies" if polling is to be replaced (Ruling 5).
  - New row "Linux external editors from desktop entries" (Ruling 6).
  - Add a "GPUI slice 10g: review leftovers" row for the minors found in review.
- [ ] **Step 4: Fill the Outcome** section of this plan (tasks, commit range, controller rulings), as 10f's.
- [ ] **Step 5: Commit** `docs: slice 10g checklist, manual checks and backlog`.

## Rulings made while planning

1. **Scope is the nine Region rows, Crossfade and Remove Crossfade, and the external sample editor behind two of them.** The arrangement's handle drags (fades, gain, the X) stay with "Regions in the editors (plan 5b)", as 10f ruled. Cost if wrong: README 119, 120, 275, 276 and 279 wait for an arrangement slice.
2. **Normalize runs off the UI thread, through the store's `read` path, with a lock.**
   - It measures each region's span (`normalize_regions`, "No file is read under the session lock"), so a long region would pause the window. The backlog row from 10f Ruling 3 asked for this, and the slice's constraints require it.
   - While it runs the document refuses edits (`change`), gestures (`begin_gesture_from`, before `begin_edit`), undo, redo and a second Normalize with `NORMALIZE_RUNNING`. Paths that call the session without `change` are not locked; they are backlog.
   - It lands by reading `session.snapshot()` fresh, so nothing the core did meanwhile is painted over. The core serialises the edit itself.
   - The channel's `region.normalize` answers when the measure starts (status `NORMALIZING`), not when it lands, unlike Swift's. The e2e waits on the undo label. Cost if wrong: a script that reads `undo` from the reply sees the old label; a later slice can answer as a job.
   - The two strings are new (Swift had none): "Normalizing…" and "Normalize is still running; try again in a moment.".
3. **The zero-crossing snap stays on the UI thread** (10f Ruling 3). It reads at most ±3 ms through the core's cached reader per Return or drag move. Cost if wrong: a stutter on a slow disk during a trim drag (backlog row narrowed).
4. **Normalize… is a `sheet_host` sheet on the window that asked**, with Swift's `TextPanel` strings. A bad level is the alert Swift showed. Under the control channel no sheet shows; `peak_db` answers the dialog, as the registry says (`registry.rs:3045-3049`).
5. **External copies are watched by polling their stamps on the document's idle tick, at most every 250 ms each, with no new dependency.**
   - Swift used a `DispatchSource` with a 0.5 s reopen after a rename (`S/ExternalEditing.swift`). A stamp poll covers write, rename-over and delete the same way on macOS and Linux, and keeps Swift's one-second stable rule unchanged.
   - Stat calls run on the UI thread: one per copy per 250 ms.
   - Cost if wrong: a save is seen up to 250 ms later than with events; a backlog row covers moving to file-system events.
6. **The live opener spawns without a shell.** macOS: `open -a <app> <copy>`; a non-zero exit is the late alert "Open in External Editor Failed", as Swift's completion was. Linux: the chosen file is run with the copy as its one argument; Settings › Editing already accepts any file there. `editor_app` checks an absolute existing `.app` folder on macOS and an executable regular file on Linux. Cost if wrong: Linux users of an editor installed only as a desktop entry must pick its executable (backlog row).
7. **The crossfade length and the editor choice are stamped onto the document before each command** (`RegionPrefs`), as the nudge steps are (`shell.rs:826`, `control.rs:694`). Swift read `AppControlHost.shared`. Cost if wrong: none found; every entry stamps them.
8. **The Region menu sits after Track and before Drum**, with Swift's separator before the external pair (`S/AppCommands.swift:276-310`), and no default keys (the registry has none).
9. **Open in External Editor asks for an editor only from the menu item** (owner answer 2026-11-03, `M/RegionCommands.swift:50-52`). Keys, surfaces and the channel say `NO_EDITOR` in the status line. The app reports it as `ControlError::dialog("Choose External Editor", ["app"])`, matching the registry's dialog name (`registry.rs:3104-3109`).
10. **`regions_normalize_relink_and_trash` is ported for its Normalize half only**, as `gpui_regions_normalize_and_fade_to_cursor`, with README 121's fades. Relink's copy-back, Rename Media, the trash on Save and the Media Pool window belong to a Media Pool slice. Cost if wrong: that row stays partial.
11. **A Normalize from the Audio Editor's bar runs in the background too.** It shares `normalize_events` (10f Ruling 8). The 10f tests that read `normalizations()` at once are updated to run the request; the 10f e2e already waits on state.

## Controller decisions

- Ruling 2: the channel's `region.normalize` answers when the measure starts, not when it lands. Confirm, or ask for a job-style answer now.
- Ruling 5: external copies are polled every 250 ms rather than watched with file-system events. Confirm.
- Ruling 6: on Linux the external editor is an executable run with the copy as its argument. Confirm, or ask for desktop-entry support.

## Outcome (2026-12-01)

Seven tasks, 8 commits including the plan (3454377e..9ff2b8cb, then this docs commit), each task reviewed; every review clean. Controller rulings, with their cost if wrong:

1. Plan Rulings 1-11 stand as written, with Rulings 2, 5 and 6 awaiting the owner's confirmation (see the controller decisions above): the channel's `region.normalize` answers at the start of the measure; external copies are polled every 250 ms; Linux editors are executables.
2. Task 2: two 10f busy assertions changed form (Err became Ok plus a status after landing), forced by plan Ruling 2. Cost if wrong: a busy Normalize could report success to a scripted caller; the status still says busy.
3. Task 4: the live `ExternalTools` are installed by `DocumentStore::live()`'s single add path, not `app_state.rs`. Cost if wrong: a store built another way in the app would run with fakes (tests pin `live()`).
4. Task 5: a key that `perform_from_key` passes on falls through to the enabled menu item (a Normalize key opens the sheet), as Swift's keys fall to menus; the chooser is never opened by a key. Cost if wrong: a key opens a sheet where the owner wanted a status line.
5. Task 5: `drum_grid.rs` `the_drum_menu_is_in_the_menu_bar` now expects Track, Region, Drum, as the plan places Region between them. Cost if wrong: none.
6. Task 6: the e2e types `1.3.0`, not the brief's `1.3.1.0` (`parse_position` takes bar.beat.unit; the same target tick, 30720). Cost if wrong: none.
7. Task 6: in the crossfade e2e, where Swift's gain-band click selects both regions of an overlapping pair, the test selects the one region through `editors.list`, because the arrangement's hit test knows only blocks. Cost if wrong: the e2e does not prove clicking one region of a pair in the arrangement; backlogged with the region handles.
8. Test waits: `tests/external_commands.rs` `until_not_busy` uses a bounded sleep backoff, a deadline wait outside the no-sleep rule, because ETXTBSY on Linux is a real OS race. Cost if wrong: a flake on slow CI.
9. Controller checks of two reviewer doubts (Task 6): an in-place truncate and write cannot race the watch (the watcher's one-second stable rule), and `editors.list` called twice goes through the same open-editor command path.
10. Backlog: "The Region menu" is marked done with the arrangement's region handles left; "Normalize and the trim snap off the UI thread" is narrowed to the trim snap and notes the lock's reach (`change`, gestures, undo, redo); new rows for file-system events, Linux desktop-entry editors and "GPUI slice 10g: review leftovers". The checklist's Mac cells are filled; the Linux cells and the manual checks M32 and L38 are open.
