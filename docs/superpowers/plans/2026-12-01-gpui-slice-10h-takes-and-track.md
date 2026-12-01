# 27.1.0 Slice 10h: Takes, Make Mine and the track's routing Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The GPUI app has the Swift app's take commands, Make Mine, and the track header's routing menus, with the four track commands that were channel-only.
- A track header's right-click menu holds Takes ▸ (one item per take, the playing one checked, then Rename “…”… and Delete “…”), Colour ▸ and, on a Co-Producer track, Make Mine. A region's right-click menu holds the same Takes ▸.
- Rename “<take>”… asks in a sheet titled "Rename Take". Choosing, renaming and deleting are each one undo step ("Set Active Take", "Rename Take", "Delete Take"). While recording, each is refused with "Stop recording to change which tracks record.".
- Track › Make Mine (after a separator) and the mixer strip name's Make Mine take a Co-Producer track or strip over as one undo step "Make Mine".
- Each track header gets Swift's routing row. An audio track shows "→ <output>", and its click opens the output picker (`lane.set_output`, "Set Track Output"). A MIDI or instrument track shows "▾ <destination>", and its click opens the destination picker, with the destination's "MPE Output" sections.
- The input picker of a MIDI track gains the "MPE Input" sections (`lane.set_mpe`, "Set Track MPE").
- `track.choose_take`, `track.rename_take`, `track.delete_take`, `track.make_mine`, `mixer.make_mine`, `lane.set_output`, `lane.set_mpe`, `destination.set_mpe`, `lane.set_input_fx` and `lane.track_synth` answer on the control channel as Swift's did.

**Architecture:**
- **Swift's model is ported as it was**, split by responsibility:
  - `M/TakeCommands.swift` and `E/TakesMenu.swift` → `take_commands.rs`
  - `M/TrackCommands.swift` (Make Mine, Set Track Output, `waitRefusal`) → `commands.rs` and `track_routing.rs`
  - `M/MpeCommands.swift` and `M/MpeMenus.swift` → `track_routing/mpe.rs`
  - `M/InputFxCommands.swift` and `M/SynthCommands.swift:131-149` → `track_routing.rs`
  - `E/LaneHeaderView.swift:386-584` (the track header menu and the three pickers) → the GPUI header
- **App (`vizdaw-app`).**
  - `take_commands.rs` (new): `TAKE_COMMANDS`, the menu entries, the channel arm and the Takes menu's pure model.
  - `track_routing.rs` and `track_routing/mpe.rs` (new): `ROUTING_COMMANDS`, Set Track Output, the output and destination menus, the MPE sections, and the channel arms for input effects and Track Synth.
  - `commands.rs`: `track.make_mine` joins `DOCUMENT_COMMANDS`, and `wait_refusal` guards the Track commands (Ruling 8). The new tables route through `enabled`, `perform_from_menu_in`, `is_on` and `run_in`, as `REGION_COMMANDS` do.
  - `mixer/commands.rs`: `mixer.make_mine`, beside `mixer.set_colour`.
- **Session seams.** `DocSession` gains `make_mine_track`, `make_mine_strip`, `output_paths`, `set_destination_mpe` and `track_synth`. They forward to core-ffi methods that exist already (`session.rs:3465,3476,8453,8683`, `session/fixes.rs:102`). Takes, outputs, destinations, MPE and input effects use the `edit` path that exists. `FakeSession` scripts them all.
- **GPUI.**
  - `track_headers.rs`: the routing row (`place::DESTINATION`), its two pickers, the row's right-click menu on `cascade_menu::cascade`, and the MPE sections in the input picker.
  - `arrangement.rs`: the block menu moves to `cascade_menu` and gains Takes ▸.
  - `sheets/rename_take.rs` (new): the Rename Take sheet on `sheet_host`, built as `sheets/normalize.rs` is.
  - `menus.rs`: Track › Make Mine, and `routed` takes the new tables.
  - `mixer_view.rs`: the strip name's menu gains Make Mine.
  - `input_picker.rs`: titled sections whose choices can be MPE choices.
- **The core is not changed.** Every edit (`LaneEdit::{SetActiveTake, RenameTake, RemoveTake, SetOutput, SetDest, SetInputFx, SetMpe}`), the five Session methods, `input_fx_from_json`, the state JSON (`take_list`, `co_producer`, `audio_out`, `input_fx`, `mpe`; `core-ffi/src/control.rs:1951-1966`) and the registry entries (`core-control/src/registry.rs:3389-3424,3750-3771,3812-3816`) exist already.

**Tech Stack:** Rust 2024; GPUI at the slice 1 pin; `core-ffi` (`edit`, `make_mine_track`, `make_mine_strip`, `output_paths`, `destinations`, `set_destination_mpe`, `track_synth`, `input_fx_from_json`), `core-model` (`lane::valid_name`, the e2e fixtures), `core-control`, `vizctl`. No new dependency.

**Spec:** `docs/superpowers/specs/2026-11-20-cross-platform-27-1-design.md`.
- Earlier plans whose rulings hold:
  - plan 5c-2 takes (`docs/superpowers/plans/2026-11-14-takes-and-midi-loop.md`): Rulings 4–6 and Task 4's e2e;
  - plan 8b (`docs/superpowers/plans/2026-11-16-co-producer-8b.md`): Ruling 1 (Make Mine) and Task 5's menu rules (:747-748);
  - plan 5g-2 Ruling 11 (the MPE menus) and plan 5g-1 Task 7 (`lane.set_input_fx`), as cited in the Swift sources;
  - plan release-fixes Task 6 (the output picker), as cited in `M/TrackCommands.swift:23-35`.
- Parity rows in `docs/superpowers/specs/2026-11-22-parity-checklist.md`:
  - the Track rows `lane.set_output`, `lane.set_input_fx`, `lane.set_mpe`, `lane.track_synth` (:213-216) and `track.make_mine`, `track.choose_take`, `track.rename_take`, `track.delete_take` (:223-226);
  - `mixer.make_mine` (:238) and `destination.set_mpe` (:337), which share their Swift functions;
  - e2e `takes_and_layered_midi_loop_over_the_channel` (:576);
  - README headings, in part (Task 7 says which part):
    - "Tracks (plan tracks)" (:524)
    - "MIDI input effects (plan 5g-1)" (:525)
    - "MPE input and output (plan 5g-2)" (:527)
    - "Synth tracking (plan 5c-2)" (:512)
- Swift sources, all at tag `swift-parity-baseline`. Read them with `git show "swift-parity-baseline:<path>"`, quoted (zsh reads `:a` as a history modifier).
  - `S/` = `app/Sources/VizDAW/`, `M/` = `app/Sources/VizDAWAppModel/`, `E/` = `app/Sources/VizDAWEditors/`, `T/` = `app/Tests/VizDAWAppModelTests/`.
  - The files:
    - `M/TakeCommands.swift` (all of it) and `E/TakesMenu.swift` (all of it)
    - `M/TrackCommands.swift`:
      - the strings `:23-47`
      - `enabled` `:61-65`
      - `makeMineFromMenu` `:85-90`
      - the Make Mine arm `:119-131`
      - `waitRefusal` `:147-156`
      - `setOutput`, `outputWait`, `pathName` and `runSetOutput` `:226-300`
    - `M/MpeCommands.swift` and `M/MpeMenus.swift` (all of each), and `M/InputFxCommands.swift` (all of it)
    - `M/SynthCommands.swift:131-149` (the `lane.track_synth` arm)
    - `M/ControlCommands.swift:734-760` (`runStrip`: `mixer.make_mine`) and `M/MixerModel.swift:580-583`
    - `E/LaneHeaderView.swift`:
      - the routing row's text `:219-224`
      - the clicks `:312-322`
      - `menu(for:)` and `laneMenu` `:378-421`
      - `colourItem` `:432-453`
      - `outputMenu` `:474-503`
      - `destinationMenu` `:507-543`
      - `inputMenu`'s MPE half `:566-568`
      - `addMpe` `:573-584`
    - `E/ArrangementView.swift:562-598` (the block menu's Takes ▸)
    - `S/DocumentView.swift:26-30` (the Rename Take question)
    - `S/AppCommands.swift:265-275` (the Track menu)
    - `S/ChannelStrip.swift:384-387` (the strip menu's Make Mine)
  - The tests:
    - `T/TakeCommandsTests.swift`
    - `T/TrackCommandsTests.swift:77-92` and `:173-218`
    - `T/MpeCommandsTests.swift`
    - `T/MpeMenusTests.swift`
    - `T/InputFxCommandsTests.swift`
    - `T/SynthCommandsTests.swift:54-105` and `:326-344`
  - The Swift e2e is `crates/vizctl/tests/e2e.rs`: `takes_and_layered_midi_loop_over_the_channel` (:4888-5083), and `tracks_the_fake_synth`'s `lane.track_synth` step (:1214-1275).
  - The README's manual steps are `app/README.md` at the tag:
    - 140 (:1255-1266)
    - 234 (:2291-2296)
    - 251 and 252's MPE Output (:2408-2422)
    - 326–333 (:2780-2806)
    - 348–351 (:2860-2872)
  - Every string below is copied from those files; cite the file:line next to each constant.

## Global Constraints

- **Rules from slices 7a–10g that still apply:**
  - The Swift app is retired: match its behaviour, but don't keep compatibility with it.
  - Use Swift's exact strings, citing file:line. This includes the curly quotes U+201C and U+201D and the U+2026 in "Rename “Take 1”…" (`E/TakesMenu.swift:28`), U+2192 in "→ Audio 1" and U+25BE in "▾ No Destination" (`E/LaneHeaderView.swift:221,224`).
  - The UI says "track", never "lane". Internal ids such as `lane.set_output` and the registry's help texts stay as they are.
  - No vendor or DAW brand names in repo text (Opcode, Logic, Apple beyond platform facts, Midas, Soundcraft, NI/Native Instruments, Microsoft, Ableton, Steinberg/Cubase, ROLI). Licence notices are exempt. Name no hardware synth in tests, docs or comments; the fixture's external destination is "Fake Synth".
  - GPUI tests press `secondary-` keys.
  - Linux CI runs the GPUI tests and the e2e on the offline backend, and every 10h test must pass there. No 10h test imports audio. If one ever does, it uses a VizDAW CAF, or it asserts the H4 refusal on Linux.
- **Every cargo command runs under a process-group alarm.** macOS has no `timeout`. Wrap every `cargo` call, including `fmt` and `clippy`, like this:
  ```
  perl -e '$t=shift;$p=fork;if(!$p){setpgrp(0,0);exec @ARGV}$SIG{ALRM}=sub{kill 9,-$p;exit 142};alarm $t;waitpid($p,0);exit($?>>8)' 1500 cargo test -p vizdaw-app
  ```
  - The first number is seconds. Use 1500 for a crate's tests or clippy, and 2400 for the e2e build plus run.
  - Exit 142 means it timed out. Treat that as a hang to diagnose, never as a pass, and never rerun it longer to get past it.
  - Leave nothing running. Never kill a process you did not start.
- **Before every commit:** `export PATH="$HOME/.cargo/bin:$PATH"`, then run each of these under the alarm:
  - `cargo fmt --all -- --check`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - the tests the task names

  CI stops at Format. Each task leaves the whole tree green. No task leaves a red test for a later one.
- **Disk:** `target/debug` fills the disk. When `df -h .` shows less than 20 GB free, run `cargo clean -p vizdaw-gpui -p vizdaw-app` before building.
- **Running the e2e on the Mac:** `cargo build -p vizdaw-gpui -p vizdaw-scan`, then `VIZDAW_E2E_APP=target/debug/vizdaw-gpui VIZDAW_AUDIO=offline cargo test -p vizctl --test e2e_gpui -- --ignored --exact <name>`. Both run under the alarm.
- **Safety:**
  - Never launch the app against the real home directory: tests use `temp_home()`.
  - No GUI or computer-use tools.
  - Never commit `.DS_Store`, `.superpowers/`, generated FFI files, `target/` or brand assets. This slice adds no FFI.
- **Commit trailers:**
  ```
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01F7df6grqTdqHgc2d2X359P
  ```
- **Seams:** no app or GPUI unit test opens a real session or touches the real disk outside a temp folder.
  - `takes_fake()` (Task 1) ports Swift's `takesDemo()` (`T/TakeCommandsTests.swift:10-24`) on `editor_fake()`. Groove (30) has Take 1 (300) and Take 2 (301, playing); Chords (31) has one take (310).
  - `routing_fake()` (Task 2) is `editor_fake()` with Chords (31) made an audio track on output 5, and output paths 5 "Audio 1" and 6 "Audio 2" (`T/TrackCommandsTests.swift:174-177`).
  - Edits are read through `f.edits()` and calls through `f.calls()`. A recording is started through the fake's `record()`, as `tests/record.rs` does. Never set a private flag for it.
- **No pane leaks (10e Outcome 5).**
  - Every command acts on the document of the window it came from. A menu or key uses the key window's document. A header, block or strip menu uses the document whose view drew it. The channel uses the `window` argument's document. Never use `store.front()`.
  - The Rename Take sheet belongs to the window that opened it. Its OK renames in that window's document, even if another window is key by then.
  - Each path has a test against a second document (Tasks 1, 4 and 5).
- **No per-frame writes and no per-frame session reads (10e Outcome 6).**
  - Render and prepaint only read. The header menu, the Takes menu and the MPE sections are built from `LaneRow`s the model already holds.
  - The output and destination pickers read `output_paths()` and `destinations()` once, when they open, and keep the rows in their open state (Ruling 5). They never read during render.
  - A per-frame `cx.notify()` or `cx.defer` that always fires is a bug, even when the test does not hang.
- **Stale snapshots.** Every edit is built at action time, from rows read then.
  - A take chosen from a menu opened before an Undo is checked against the track's takes now (`take_track`, as Swift's `track(seq:lane:)` `:126-129`). A take that is gone is refused with "There is no take <n> on this track." and sends nothing.
  - An MPE choice applies over the setting now, never over the menu's (`resolved`, `M/MpeMenus.swift:67-78`).
  - An output pick is checked against the paths read at the pick (`pathName`, `M/TrackCommands.swift:256-266`).
- **The gesture-serial guard.** No 10h command runs while a drag is open. Each refuses with `GESTURE_OPEN` before any call. Swift's arms check `m.editor.gesture` first: `M/MpeCommands.swift:42`, `M/InputFxCommands.swift:26`, `M/SynthCommands.swift:132`, `M/ControlCommands.swift:749`, and `waitRefusal` `M/TrackCommands.swift:148`.
- **Linux menu-bar labels.** The Linux in-window menu bar has "Track", and 10h adds "Make Mine" to it. The header menu holds "Make Mine", "Takes" and take names, and the header row's label starts "MIDI track, …".
  - The e2e never finds a node by a bare label.
  - It finds a menu item with `find_role(nodes, "menuitem", …)` inside the open context menu's list, or a control with `find_role_value`.
  - It finds a header row with `labelled_like(nodes, "MIDI track, Keys")`.
- **No wall-clock timing in tests.** No test asserts on elapsed time, uses a fixed sleep, or relies on a frame or a window event arriving within a deadline. GPUI tests advance with `run_until_parked`. The e2e waits on state with a deadline (`wait_for_state`, `wait_for_undo`, `wait_for_record`, up to `WAIT_MS`).
- **The look:** theme tokens only. The menus take `cascade_menu`'s chrome, and the sheet takes `sheet_host`'s. `no_source_file_keeps_a_colour_literal` stays green.
- **Out of scope** (Ruling 1):
  - **The strip's MIDI FX section** and its settings popover: README 238–250, `S/StripMidiFx.swift`, `S/InputFxSettings.swift`, `M/InputFxModel.swift`.
  - **The track header menu's Track Synth…, Edit Destination… and New MIDI Destination…** with their sheets, Measure, `tracks_the_fake_synth` and the other `destination.*` commands.
  - **The Co-Producer badge glyph** (Ruling 9).
  - **The block menu's reference items** (Open Sequence, Parameters…, Make Private Copy, Flatten, Re-point To) and Make Reference.
- **Review pace:** reviewers fix only crashes, data loss and wrong overwrites. Every other edge case goes to the backlog.

## Review Focus

1. **A take menu that outlived its take (wrong overwrite).** The Takes menu is open, then the take goes (an Undo, or the channel's delete). Choose, Rename… or Delete on it is refused with "There is no take <n> on this track." and sends nothing. Rename… never opens its sheet for a take that is gone. A sheet left open while its take goes refuses at OK.

   Tests: `a_stale_takes_menu_refuses_a_gone_take` (Task 1) and `the_rename_sheet_refuses_a_take_that_went` (Task 4).
2. **Edits during a recording.** Choose, rename and delete take, Make Mine, Set Track Output and the five Track commands are refused with Swift's busy text before any call. The take commands and the Track commands use `recordingBusy`; the output uses `recordingOutput`. The status line says it, and no alert is raised.

   Tests: the port of `takeCommandsWaitWhileRecording`, `set_output_refuses_hostile_input`'s recording half and `track_commands_wait_while_recording` (Tasks 1–2).
3. **Hostile channel arguments.** Each of these is refused before the core is called:
   - a NUL, a blank, or a zero-width character in a take name;
   - `output` as `"5"`, `-1`, `"1e30"`, `true` or `999`;
   - `members` 16 or `bend_range` 0, or either given with `off`;
   - a `chain` that is `"{"`, `"[1]"`, an unknown effect, or `semitones` 300;
   - `channel` 0, 257 or `i64::MAX`;
   - a `strip` that is text.

   Each is `invalid_params` or `unknown_id`, and `f.edits()` and `f.calls()` are unchanged. A chain that parses but breaks the model's rules (nine effects) reaches the core and answers `failed`.

   Tests: the ports in Tasks 1–3, with the new zero-width case.
4. **Menus act on their own window's document.** With two documents open, these act on window A's document only, even when window B is key:
   - the header menu's Takes › Take 1 from window A;
   - A's output picker;
   - A's Rename Take sheet.

   The Track menu's Make Mine follows the key window's selection.

   Tests: `the_header_menu_acts_on_its_own_windows_document`, `the_rename_sheet_keeps_its_window` (Task 4) and `the_routing_pickers_act_on_their_own_document` (Task 5).
5. **The pickers read the session once.** An open output picker and an open destination picker draw from rows read when they opened. Three `cx.refresh()` rounds add no `output_paths` or `destinations` call. A `Busy` read shows the disabled "Outputs unavailable (busy)" or "Destinations unavailable (busy)" item and raises no alert.

   Tests: `the_pickers_read_the_session_once` and `a_busy_read_says_so_in_the_menu` (Task 5).

---

### Task 1: The take commands and Make Mine in the app

**Files:**
- Create: `crates/vizdaw-app/src/take_commands.rs`
- Modify:
  - `crates/vizdaw-app/src/lib.rs`: `pub mod take_commands`.
  - `crates/vizdaw-app/src/commands.rs`:
    - `DOCUMENT_COMMANDS` (32-41) gains `"track.make_mine"`, after `"track.rename"`.
    - `enabled` (431): Make Mine needs the selection's first track to be `co_producer`.
    - `run_in` (667): the Make Mine arm.
    - `wait_refusal`, called by `run_in`'s and `perform_from_menu_in`'s Track arms before any call (Ruling 8).
    - `enabled`, `perform_from_menu_in` (490), `is_on` (604) and `run_in` route `TAKE_COMMANDS` to the new module, beside the `REGION_COMMANDS` arms. `pub use crate::take_commands::TAKE_COMMANDS`.
  - `crates/vizdaw-app/src/mixer/commands.rs`: `"mixer.make_mine"` in `MIXER_COMMANDS` (74) and an arm beside `set_colour` (468). Update the doc comment that says Make Mine is "not yet".
  - `crates/vizdaw-app/src/mixer/model.rs`: `MixerModel::make_mine(&mut self, doc, strip: u64)`. It does nothing unless the strip is `co_producer` (`M/MixerModel.swift:580-583`); otherwise it runs `self.command(doc, "Make Mine Failed", …)`.
  - `crates/vizdaw-app/src/session.rs`: `DocSession::{make_mine_track(seq, lane), make_mine_strip(strip)} -> Result<DocSnapshot, VizError>`; the `Session` impl forwards each.
  - `crates/vizdaw-app/src/testing.rs`:
    - `takes_fake()`;
    - `FakeSession` records `make_mine_track(3,31)` and `make_mine_strip(4)` in `calls()`, and `set_co_producer(seq, lane, bool)` and `set_strip_co_producer(strip, bool)`.
    - Its `edit` already refuses the take edits while recording (`testing.rs:2584`). Keep it.
- Test: `crates/vizdaw-app/tests/take_commands.rs` (new) and `crates/vizdaw-app/tests/tracks.rs`

**Interfaces:**
- Consumes: `DocumentModel::{lanes, selected_seq, selected_lane, session, apply_result, refresh_record, record, gesture_open, set_status}`, `commands::{Ran, ran, check_names, from_viz}`, `core_model::lane::valid_name` (`lane.rs:130`), `vizdaw_ffi::session::RECORDING_LANES` (`core-ffi/src/session.rs:7439`; the same words as `M/TrackCommands.swift:43`).
- Produces:
  - **`take_commands.rs`** (ports `M/TakeCommands.swift`):
    - `pub const TAKE_COMMANDS: &[&str] = &["track.choose_take", "track.rename_take", "track.delete_take"]`.
    - `pub const ONLY_TAKE: &str = "A track keeps at least one take."` (`:17`), `BAD_NAME` (`:21`) and `fn no_take(take: u64) -> String` (`:24`).
    - `pub fn take_track(doc: &DocumentModel, seq: u64, lane: u64) -> Option<LaneRow>` (`:126-129`). For the shown sequence it reads the model's rows; for another, `session().lanes(seq)`.
    - The menu entries. Each sends one `LaneEdit` and reports a refusal in the status line (`:43-61, 85-94`):
      - `pub fn choose(doc, seq, lane, take) -> Result<Ran, ControlError>`
      - `pub fn rename(doc, seq, lane, take, name: &str) -> Result<Ran, ControlError>`
      - `pub fn delete(doc, seq, lane, take) -> Result<Ran, ControlError>`
    - `pub fn run(id, args, doc) -> Result<Ran, ControlError>`: the channel (`:137-164`).
      - `seq` and `lane` default as `track.rename` does; `take` is required.
      - `name` must pass `valid_name`, or it is `invalid_params` "`<id>`: `BAD_NAME`" (Ruling 4). The trimmed name is sent.
      - The answer's `status` is the take's name: the chosen take's, the new name, or the deleted take's.
      - A busy core stays `busy`.
    - `pub struct TakesMenu { pub takes: Vec<(u64, String, bool)>, pub playing: Option<(u64, String)>, pub rename_title: String, pub delete_title: String, pub rename_enabled: bool, pub delete_enabled: bool }` and `pub fn takes_menu(lane: &LaneRow) -> TakesMenu` (`E/TakesMenu.swift:12-41`).
      - The titles are "Rename “<name>”…" and "Delete “<name>”". The name is the playing take's, or `lane.active_take` when no row matches.
      - Delete is enabled only with a playing take and more than one take.
  - **`commands.rs`:**
    - `pub(crate) fn wait_refusal(doc: &mut DocumentModel) -> Option<ControlError>` (`M/TrackCommands.swift:147-156`).
      - An open gesture is `unavailable` `GESTURE_OPEN`.
      - Otherwise it calls `refresh_record(true)`. A recording is `busy` `RECORDING_LANES`, and the status line says so.
    - `pub fn make_mine_track(doc, seq, lane) -> Result<Ran, ControlError>`: the header's entry (`:85-90`). A refusal goes to the status line.
- [ ] **Step 1: Write the failing tests.**
  - `take_commands.rs`: port each test of `T/TakeCommandsTests.swift` by name, with every assertion, on `takes_fake()`:
    - `choose_rename_delete_run_on_the_track` (`:43-59`)
    - `take_commands_refuse_hostile_input` (`:61-101`), without the `askTakeName` lines (Ruling 3). Add `"a\u{200B}b"` to the bad names.
    - `take_commands_wait_while_recording` (`:103-120`)

    New:
    - `the_takes_menu_lists_and_titles`: on Groove, `takes_menu` gives `[(300, "Take 1", false), (301, "Take 2", true)]`, "Rename “Take 2”…", "Delete “Take 2”", and both enabled. On Chords, Delete is disabled.
    - `a_stale_takes_menu_refuses_a_gone_take` (Review Focus 1): build the menu on Groove, then `set_lanes` without take 300. `choose(doc, 3, 30, 300)` is `Err` `unknown_id` "There is no take 300 on this track.", the status line says it, and `edits()` is empty.
    - `the_take_commands_act_on_their_own_document`: two models on two `takes_fake()`s. `choose(A, 3, 30, 300)` sends one edit to A's fake and none to B's.
  - `tracks.rs`: port `make_mine_needs_a_co_producer_track` (`T/TrackCommandsTests.swift:77-92`).
    - Without the mark, `enabled("track.make_mine")` is false.
    - With Chords marked, it is enabled, and `perform_from_menu` calls `make_mine_track(3,31)`.
    - `make_mine_track(doc, 3, 30)` calls `make_mine_track(3,30)`.

    New:
    - `track_commands_wait_while_recording` (Review Focus 2): with a pass recording, `track.delete`, `track.rename {name}` and `track.make_mine` are `busy` `RECORDING_LANES`, the status says it, and `edits()` and `calls()` gain nothing.
    - `mixer_make_mine_checks_its_strip`. These are `invalid_params` "mixer.make_mine: `strip` is a strip ID (see state.get mixer)" (`M/ControlCommands.swift:738-740`):
      - `strip: "x"`
      - `strip: -1`
      - no strip

      `strip: 4` calls `make_mine_strip(4)`. `MixerModel::make_mine` on an unmarked strip calls nothing.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test take_commands --test tracks`. Expected: FAIL (no `take_commands` module).
- [ ] **Step 3: Implement.** Do every refusal before any edit, in Swift's order (`:97-106`): the track, then the take, then the name, then `wait_refusal`.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `tracks: take commands and Make Mine in the app`.

### Task 2: Set Track Output and the routing menus in the app

**Files:**
- Create: `crates/vizdaw-app/src/track_routing.rs`
- Modify:
  - `crates/vizdaw-app/src/lib.rs`: `pub mod track_routing`.
  - `crates/vizdaw-app/src/commands.rs`: route `ROUTING_COMMANDS` as Task 1 routes `TAKE_COMMANDS`. Each is enabled when a sequence is selected; `perform_from_menu_in` answers `unavailable` "There is no command <id>." for them, because they are key-only.
  - `crates/vizdaw-app/src/session.rs`: `DocSession::output_paths() -> Result<Vec<OutputPathRow>, VizError>`.
  - `crates/vizdaw-app/src/testing.rs`: `routing_fake()`, and `set_output_paths(rows)` and `set_output_paths_error(Option<VizError>)` on `FakeSession`. Each read is recorded as `output_paths` in `calls()`, and each `destinations` read as `destinations`.
- Test: `crates/vizdaw-app/tests/track_routing.rs` (new)

**Interfaces:**
- Consumes: Task 1's `wait_refusal` pattern, `DocumentModel::{edit, record, refresh_record, report, set_status}`, `DocSession::destinations`.
- Produces (ports `M/TrackCommands.swift:23-35,226-300` and `E/LaneHeaderView.swift:474-543`):
  - `pub const ROUTING_COMMANDS: &[&str] = &["lane.set_output", "lane.set_mpe", "destination.set_mpe", "lane.set_input_fx", "lane.track_synth"]`. Task 3 fills the last four, and until then each answers `unavailable` "There is no command <id>.".
  - **Constants** (cite each):
    - `NO_OUTPUT = "No Output"`
    - `NOT_AUDIO`
    - `RECORDING_OUTPUT`
    - `fn unknown_output(n) -> String` (`:269`)
    - `NO_DESTINATION = "No Destination"` (`E/LaneHeaderView.swift:512`)
    - `OUTPUTS_UNAVAILABLE = "Outputs unavailable"` and its busy form "Outputs unavailable (busy)" (`:494`)
    - `DESTINATIONS_UNAVAILABLE` and its busy form (`:524-525`)
  - **`pub fn set_output(doc, seq, lane, output: Option<u64>) -> Result<Ran, ControlError>`** (`:226-241`).
    - An open gesture is refused first.
    - A recording is `busy` `RECORDING_OUTPUT`, and the status line says so (`outputWait`, `:244-252`).
    - The output path is checked against a fresh `output_paths()` read. A failed read is reported, and a `Busy` read is `busy` (`pathName`, `:256-266`).
    - It sends one `LaneEdit::SetOutput`. The status is the path's name or `NO_OUTPUT`.
  - **The channel's `lane.set_output`** (`runSetOutput`, `:273-300`):
    - `output` is an integer from 0, or the registry's null ("none"). Anything else is `invalid_params` "lane.set_output: `output` is an output id from 0, or null for none".
    - A track that is not audio is `failed` `NOT_AUDIO`.
    - An unknown output is `unknown_id` `unknown_output(n)`.
  - **The menus**, as data the GPUI draws. Each is built once when its picker opens (Ruling 5):
    - `pub enum RoutingRow { Choice { title: String, pick: RoutingPick, checked: bool }, Disabled(String), Title(String), Separator }`.
    - `pub enum RoutingPick { Output(Option<u64>), Dest(Option<u64>), DestMpe { dest: u64, choice: MpeChoice } }`. `MpeChoice` is Task 3's; in this task `DestMpe` exists but no row makes it.
    - `pub fn output_menu(doc: &mut DocumentModel, lane: &LaneRow) -> Vec<RoutingRow>`: "No Output" (checked when `audio_out` is none), a separator, then each path (`:474-503`). A failed read gives the one disabled row. Only an error other than `Busy` is reported.
    - `pub fn destination_menu(doc: &mut DocumentModel, lane: &LaneRow) -> Vec<RoutingRow>`: "No Destination", then each destination, the track's checked (`:507-536`). Task 3 appends the MPE Output sections (`:537-542`).
    - `pub fn pick(doc: &mut DocumentModel, seq: u64, lane: u64, p: &RoutingPick) -> bool`:
      - `Output` runs `set_output`.
      - `Dest` sends `LaneEdit::SetDest`, whose undo label is the core's.
      - `DestMpe` is Task 3's.
  - **`pub fn routing_text(lane: &LaneRow) -> String`** (`E/LaneHeaderView.swift:219-224`): "→ <audio_out_name or No Output>" for an audio track, else "▾ <destination or No Destination>".
- [ ] **Step 1: Write the failing tests** (`routing_fake()`):
  - `set_output_refuses_hostile_input`: port `setOutputRefusesHostileInput` (`T/TrackCommandsTests.swift:173-218`) with every assertion. This includes "There is no output 999.", "Only an audio track has an output.", the status "Audio 2" then "No Output", and `busy` while recording with no edit sent (Review Focus 2).
  - `the_output_menu_lists_the_paths`: rows "No Output", a separator, "Audio 1" (checked), "Audio 2". Picking "Audio 2" sends `SetOutput { seq: 3, lane: 31, output: Some(6) }`.
  - `a_busy_paths_read_is_a_disabled_row`: with `set_output_paths_error(Busy)`, the menu is the one `Disabled("Outputs unavailable (busy)")`, no alert is up, and the status is unchanged. With a `Model` error, it is "Outputs unavailable", and the status is the error's message.
  - `the_destination_menu_checks_the_tracks`: on Groove (30), "No Destination", then the fake's destinations, the track's checked. A pick sends `SetDest { seq: 3, lane: 30, dest }`.
  - `routing_text_names_the_output_or_destination`: "→ Audio 1" for Chords, "→ No Output" with none, "▾ Piano" for a track on Piano, and "▾ No Destination" with none.
  - `a_stale_output_pick_is_refused`: build the menu, then remove path 6 from the fake. Picking "Audio 2" is `unknown_id` "There is no output 6." and sends nothing.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test track_routing`. Expected: FAIL.
- [ ] **Step 3: Implement.** A pick never reuses the rows the menu was built from. It reads again, as Swift's `setOutput` does.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `tracks: Set Track Output and the routing menus in the app`.

### Task 3: MPE, input effects and Track Synth on the channel and in the menus

**Files:**
- Create: `crates/vizdaw-app/src/track_routing/mpe.rs`
- Modify:
  - `crates/vizdaw-app/src/track_routing.rs`:
    - the arms of `lane.set_mpe`, `destination.set_mpe`, `lane.set_input_fx` and `lane.track_synth`;
    - `destination_menu` appends `mpe_output_sections` for the track's destination;
    - `pick`'s `DestMpe` arm.
  - `crates/vizdaw-app/src/lane_inputs.rs`: `InputGroup` gains the MPE sections through a new `pub fn input_menu(&self, lane: &LaneRow) -> (Vec<InputGroup>, Vec<MpeSection>)`. `groups` stays as it is for the mixer strip's callers.
  - `crates/vizdaw-app/src/session.rs`: `DocSession::{set_destination_mpe(dest, mpe: Option<MpeRow>), track_synth(seq, lane, first: u16, stereo, arm_midi, mute_after)} -> Result<DocSnapshot, VizError>`.
  - `crates/vizdaw-app/src/testing.rs`:
    - `track_synth_calls() -> Vec<(u64, u64, u16, bool, bool, bool)>` and `set_synth_error(Option<VizError>)`;
    - `set_destination_mpe` recorded in `calls()` as `set_destination_mpe(7,Some(Lower,15,48))`.
- Test: `crates/vizdaw-app/tests/track_routing_mpe.rs` and `crates/vizdaw-app/tests/track_routing_channel.rs` (new)

**Interfaces:**
- Consumes: Task 2's `RoutingRow`, `RoutingPick`, `pick` and `destination_menu`; `vizdaw_ffi::{input_fx_from_json, mpe::{MpeRow, MpeZoneRow}}`; `alerts::error_message`.
- Produces:
  - **`mpe.rs`** (ports `M/MpeMenus.swift`):
    - `pub enum MpePart { Zone, Members, BendRange }`;
    - `pub struct MpeChoice { pub title: String, pub mpe: Option<MpeRow>, pub checked: bool, pub part: MpePart }`;
    - `pub struct MpeSection { pub title: String, pub choices: Vec<MpeChoice> }`.
    - `pub fn mpe_input_sections(lane: &LaneRow) -> Vec<MpeSection>` (`:30-33`). It is empty unless the input is MIDI. The title is "MPE Input".
    - `pub fn mpe_output_sections(d: &DestRow) -> Vec<MpeSection>` (`:36-38`), titled "MPE Output: <name>".
    - The sections (`:40-63`):
      - "Off", "Lower Zone", "Upper Zone";
      - with MPE on, "Member Channels" 1–15;
      - with MPE on, "Pitch Bend Range" 2, 12, 24, 48, 96;
      - defaults 15 and 48 (`:26-27`).
    - `fn resolved(c: &MpeChoice, current: Option<MpeRow>) -> Option<Option<MpeRow>>` (`:67-78`).
    - `pub fn choose_mpe_input(doc, seq, lane, c: &MpeChoice) -> bool`. It reads the track's row now and sends one `LaneEdit::SetMpe` (`:82-85`).
    - `pub fn choose_mpe_output(doc, dest, c: &MpeChoice) -> bool`. It reads `destinations()` now and calls `set_destination_mpe` (`:89-94`).
    - `pub(crate) fn mpe_from_args(args) -> Option<Option<MpeRow>>` (`M/MpeCommands.swift:18-34`).
  - **The channel arms** in `track_routing::run`:
    - `lane.set_mpe` and `destination.set_mpe` (`M/MpeCommands.swift:41-64`). They use the usage line plus Swift's tail, verbatim (`:45-49`).
    - `lane.set_input_fx` (`M/InputFxCommands.swift:25-46`):
      - A parse error is `invalid_params` "lane.set_input_fx: <message>".
      - A core refusal is `failed`, and a `Busy` is `busy`.
    - `lane.track_synth` (`M/SynthCommands.swift:131-149`):
      - `channel` defaults to 1 and is checked 1…256; the core gets `channel - 1`.
      - The flags default to false.
      - A core refusal is `failed` with the core's text, and a `Busy` is `busy` with its text unchanged.
    - Every arm checks the gesture first, as the Swift arms do.
- [ ] **Step 1: Write the failing tests.**
  - `track_routing_mpe.rs`: port each test of `T/MpeMenusTests.swift` by name, with every assertion:
    - `the_input_sections_follow_the_lane` (`:14-38`)
    - `the_output_sections_name_the_destination` (`:40-45`)
    - `choices_are_one_edit_each` (`:47-71`)
    - `a_stale_menu_applies_to_the_current_setting` (`:73-96`)
    - `the_destination_menu_offers_mpe_for_any_destination_the_track_plays` (`:98-115`), against Task 2's `destination_menu`: its rows hold the `Title("MPE Output: <name>")` and the `DestMpe` choices.

    New: `the_input_menu_has_the_mpe_sections`: on a MIDI-input track, `input_menu` gives the input groups and then the "MPE Input" section, and on an audio track no MPE section.
  - `track_routing_channel.rs`: port these with every assertion:
    - `mpe_commands_check_their_arguments` (`T/MpeCommandsTests.swift:25-53`)
    - `input_fx_commands_check_their_arguments` (`T/InputFxCommandsTests.swift:26-50`)
    - `a_drag_keeps_the_channel_off` (`:52-60`), extended to all five `ROUTING_COMMANDS`: each is `unavailable` and sends nothing
    - `track_synth_asks_the_core_with_channels_from_one` (`T/SynthCommandsTests.swift:54-105`)
    - `track_synth_with_a_fader_drag_open_is_busy` (`:326-344`), the `lane.track_synth` half

    New: `nine_effects_reach_the_core_and_fail`: a chain of nine `transpose` effects parses, reaches the fake (one `edits()` entry attempted), and the fake's model refusal answers `failed`.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test track_routing_mpe --test track_routing_channel`. Expected: FAIL.
- [ ] **Step 3: Implement** in `mpe.rs` and `track_routing.rs`. Reuse `commands::{check_names, from_viz}`.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `tracks: MPE, input effects and Track Synth on the channel`.

### Task 4: The header menu, Takes ▸, Make Mine and the Rename Take sheet in GPUI

**Files:**
- Create: `crates/vizdaw-gpui/src/sheets/rename_take.rs`
- Modify:
  - `crates/vizdaw-gpui/src/sheets/mod.rs`: `pub mod rename_take`.
  - `crates/vizdaw-gpui/src/track_headers.rs`:
    - `TrackHeaders` gains `menu: Option<HeaderMenu { lane: u64, at: Point<Pixels>, open: Vec<usize> }>`.
    - A right-button press on a row opens it and leaves the selection as it is (`E/LaneHeaderView.swift:378-385`). It is drawn with `cascade_menu::cascade` and `id` "track-header-menu".
  - `crates/vizdaw-gpui/src/arrangement.rs`: `block_menu` (552) moves to `cascade_menu::cascade` and keeps its items. Takes ▸ for the block's track goes just above the separator before Delete (`E/ArrangementView.swift:593-597`).
  - `crates/vizdaw-gpui/src/menus.rs`:
    - Track (800-809): a separator, then `cmd("track.make_mine")` (`S/AppCommands.swift:273-274`);
    - `routed` (251) also takes `TAKE_COMMANDS` and `ROUTING_COMMANDS`.
  - `crates/vizdaw-gpui/src/mixer_view.rs` `strip_entries` (3516): "Make Mine" after Rename…, for a `co_producer` strip only (`S/ChannelStrip.swift:384-387`).
  - `crates/vizdaw-gpui/src/control.rs`: nothing new beyond `routed`. Check that `run_command` (691) sends the new ids through `run_routed`, and that no `not_yet` list names them.
- Test:
  - `crates/vizdaw-gpui/tests/track_menu.rs` (new), set up as `tests/tracks.rs` with `takes_fake()`.
  - Update `tests/menus.rs` (the Track menu's items) and `tests/arrangement.rs` (the block menu, if it asserts its rows). Change no other assertion.
  - `tests/control.rs`: `track_commands_answer_on_the_channel`.

**Interfaces:**
- Consumes: Task 1 (`takes_menu`, `take_commands::{choose, rename, delete, take_track}`, `commands::make_mine_track`, `MixerModel::make_mine`), `cascade_menu::{CascadeEntry, cascade}`, `sheet_host::{Sheet, SheetDialog}`, `text_input::TextInput`, `commands::run("mixer.set_colour", …)`, `StripFocus::strip_of`, `StripPalette::{SWATCHES, NO_COLOUR_TITLE, title}`.
- Produces:
  - **`pub fn header_menu(d: &DocumentModel, lane: &LaneRow, strips, dests) -> Vec<HeaderEntry>`** in `track_headers.rs`. It is pure and built from rows already held.
    - The rows are Takes ▸, a separator, then Colour ▸ (`E/LaneHeaderView.swift:409-411`).
      - Colour ▸ holds None, a separator, then the eight swatches, the strip's checked (`:432-453`).
      - It is disabled when `StripFocus::strip_of` finds no strip.
    - For a `co_producer` track only: a separator, then "Make Mine" (`:412-418`).
    - `HeaderEntry` maps one to one onto `CascadeEntry`. The menu's picks call the Task 1 entries on the view's own document. A colour pick runs `mixer.set_colour` on the strip.
  - **Takes ▸** (both menus): one item per take, the playing one checked, a separator, then Rename “…”… and Delete “…”, enabled as `TakesMenu` says.
  - **The sheet** (`S/DocumentView.swift:26-30`):
    - The title is "Rename Take", and the message is "A new name for “<name>”:".
    - One `TextInput` labelled "Take name" holds the current name. The buttons are "Cancel" and "Rename" (default).
    - OK calls `take_commands::rename` on the sheet's own document. A refusal shows in that document's status line, and the sheet closes.
    - Under the control channel no sheet shows; the channel uses `track.rename_take {name}` (Ruling 3).
    - `pub fn show(view: &mut DocumentWindow, seq: u64, lane: u64, take: u64, window: &mut Window, cx: &mut Context<DocumentWindow>)`. Before showing, it checks `take_track` for the take. A take that is gone sets the status `no_take(take)` and shows nothing.
- [ ] **Step 1: Write the failing tests:**
  - `menus.rs`, `the_track_menu_ends_with_make_mine`: the Track menu's items are New Audio Track, New Instrument Track, New MIDI Track, a separator, Duplicate Track, Delete Track, Rename Track, a separator, "Make Mine". With Chords selected and unmarked, Make Mine is disabled. Marked, it is enabled.
  - `track_menu.rs`:
    - `the_header_menu_lists_takes_colour_and_make_mine` (README 328): a right-press on Groove's row opens "track-header-menu", whose rows are Takes, a separator and Colour. Takes opens "Take 1", "Take 2" (selected), a separator, "Rename “Take 2”…" and "Delete “Take 2”". With Groove marked, a separator and "Make Mine" follow. The selection is unchanged.
    - `choosing_a_take_plays_it` (README 328): Takes › Take 1 sends `SetActiveTake { seq: 3, lane: 30, take: 300 }`, and the menu closes.
    - `rename_asks_in_a_sheet` (README 329): Rename “Take 2”… shows the sheet "Rename Take" with "Take 2" in its field. Typing "Chorus" and Return sends `RenameTake { …, take: 301, name: "Chorus" }`. Esc sends nothing.
    - `delete_is_disabled_with_one_take` (README 330): on Chords, Delete “Take 1” is disabled.
    - `the_block_menu_has_takes` (README 329): a right-press on Groove's block shows the block menu with "Takes" above the separator before "Delete". Its Take 1 sends the same edit.
    - `the_strip_menu_offers_make_mine` (README 350): the strip name's menu shows "Make Mine" only for a `co_producer` strip. Picking it calls `make_mine_strip(<id>)`.
    - `the_header_menu_acts_on_its_own_windows_document` (Review Focus 4): two windows on two `takes_fake()`s, B activated last. A's header menu › Takes › Take 1 sends to A's fake only.
    - `the_rename_sheet_keeps_its_window` (Review Focus 4): open the sheet on A, activate B, then type and Return in A's sheet. A's fake has the rename, and B's has none.
    - `the_rename_sheet_refuses_a_take_that_went` (Review Focus 1): open the sheet for 301, then `set_lanes` without 301, then Return. No edit is sent, and A's status is "There is no take 301 on this track.".
    - `a_steady_window_rebuilds_nothing`: with the header menu open and Takes expanded, after `run_until_parked`, three `cx.refresh()` rounds leave `calls().len()` unchanged.
  - `control.rs`, `track_commands_answer_on_the_channel`:
    - `track.choose_take {lane: 30, take: 300}` answers status "Take 1" and undo "Set Active Take".
    - `track.rename_take` with no `name` is `invalid_params`.
    - `track.make_mine` on an unmarked track answers with no new undo step.
    - `lane.set_output` on the demo answers `failed` "Only an audio track has an output.".
    - No sheet and no alert are up after any of them.
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test track_menu --test menus --test control`. Expected: FAIL.
- [ ] **Step 3: Implement.** Follow `sheets/normalize.rs` for the sheet. Follow the Strip Chart's row menu for `cascade` with a pointer position. A pick closes the menu before it runs.
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui` and `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `tracks: the header menu, Takes, Make Mine and the Rename Take sheet`.

### Task 5: The header's routing row and the MPE sections in GPUI

**Files:**
- Modify:
  - `crates/vizdaw-gpui/src/track_headers.rs`:
    - `place::DESTINATION = (8., 24., 92., 17.)` (`E/ArrangementLayout.swift:235`).
    - The routing row draws `routing_text(lane)` in one line, truncated at its tail (`E/LaneHeaderView.swift:219-224`). It is recorded as `menu` "Output of <track>" (audio) or "Destination of <track>", with the text as its value.
    - A click selects the track, as the input row's does, and opens the picker. The picker reads its rows once, through `output_menu` or `destination_menu`, and keeps them in `TrackHeaders.routing_picker: Option<(u64, Vec<RoutingRow>)>`. A pick runs `track_routing::pick`. Only one picker is open per window.
    - `header()` (271) is unchanged; it already names the routing.
  - `crates/vizdaw-gpui/src/input_picker.rs`:
    - `PickerRow` gains `Mpe { choice: MpeChoice }`.
    - `rows` takes the `(groups, mpe_sections)` pair. Each MPE section has a separator and its disabled title, then its choices (`addMpe`, `E/LaneHeaderView.swift:573-584`).
    - A pick of an `Mpe` row calls `choose_mpe_input`. The mixer strip's picker (`mixer_view.rs`) passes its track's sections the same way (README 251: "the strip's input picker").
  - `crates/vizdaw-gpui/src/track_headers.rs` `picker_rows` (158): builds from `LaneInputs::input_menu`.
- Test: `crates/vizdaw-gpui/tests/track_routing.rs` (new), and update `tests/tracks.rs` and `tests/mixer.rs` where they assert the picker's rows (change no other assertion).

**Interfaces:**
- Consumes: Tasks 2 and 3 (`routing_text`, `output_menu`, `destination_menu`, `RoutingRow`, `RoutingPick`, `pick`, `MpeChoice`, `input_menu`, `choose_mpe_input`), `input_picker::popup`.
- Produces: `PickerRow::Mpe`, `TrackHeaders::routing_picker() -> Option<u64>`.
- [ ] **Step 1: Write the failing tests** (`routing_fake()`):
  - `the_routing_row_names_the_output_or_destination` (README 234): Chords' row has `menu` "Output of Chords" with value "→ Audio 1". Groove's has "Destination of Groove" with "▾ <its destination>".
  - `the_output_picker_sets_the_output`: a click on Chords' routing row opens "No Output", "Audio 1" (selected) and "Audio 2". Picking "Audio 2" sends `SetOutput { …, output: Some(6) }`, and the status is "Audio 2".
  - `the_destination_picker_sets_the_destination_and_its_mpe` (README 252's menu half): on Groove, picking "No Destination" sends `SetDest { …, dest: None }`. Re-opened on a track playing destination 7, the rows hold the title "MPE Output: <name>", and "Lower Zone" calls `set_destination_mpe(7,Some(Lower,15,48))`.
  - `the_input_picker_has_mpe_input` (README 251): on a MIDI-input track, the picker ends with the titled section "MPE Input" (Off selected). "Lower Zone" sends `SetMpe { …, mpe: Some(Lower, 15, 48) }`. Re-opened, it shows "Member Channels" and "Pitch Bend Range".
  - `the_pickers_read_the_session_once` (Review Focus 5): with the output picker open, three `cx.refresh()` rounds after `run_until_parked` add no `output_paths` to `calls()`. The same holds for the destination picker and `destinations`.
  - `a_busy_read_says_so_in_the_menu` (Review Focus 5): with `set_output_paths_error(Busy)`, the picker shows the disabled "Outputs unavailable (busy)", and no alert is up.
  - `the_routing_pickers_act_on_their_own_document` (Review Focus 4): two windows. A's output picker's pick sends to A's fake only, with B key.
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test track_routing`. Expected: FAIL.
- [ ] **Step 3: Implement.** Reuse `input_picker::popup` for the routing picker's look and its backdrop. Its rows are a second row type, not a second popup.
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui` and `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `tracks: the header's routing row and the MPE menus`.

### Task 6: The e2e

**Files:**
- Modify: `crates/vizctl/tests/e2e_gpui.rs`. Reuse these helpers:
  - `App::start_with` 63, `find_node` 146, `labelled_like` 157, `wait_for_state` 190, `wait_for_undo` 919, `window_numbers` 227
  - `wait_for_record` 3455, `lane_named` 3471, `find_role` 4427, `find_role_value` 6119, `wait_for_role_value` 6110
  - Port Swift's `button_labelled` from `e2e.rs` if `e2e_gpui.rs` has none, built on `find_role(…, "button", …)`.
- Test: the same file.

**Interfaces:**
- Consumes: Tasks 1–5.
- [ ] **Step 1: Write the two e2e tests.** Each is `#[ignore = "needs a window server and VIZDAW_E2E_APP"]`, with a temp home.
  - `gpui_takes_and_layered_midi_loop_over_the_channel`: port Swift's `takes_and_layered_midi_loop_over_the_channel` (`e2e.rs:4888-5083`) step for step. That covers the fixture, the Overdub switch, layering with one Undo, MIDI passes as takes, the three take commands with their statuses and labels, the Undo of a delete, and `unknown_id` for take 999 999. Then the GUI half:
    1. `ui.click {button: "right"}` on the Keys row (`labelled_like(nodes, "MIDI track, Keys")`). Find "Takes" with `find_role(…, "menuitem", "Takes")` inside "track-header-menu", and click it. Click the `menuitem` "Take 3": `active_take` becomes "Take 3", and `wait_for_undo("Set Active Take")`.
    2. Right-click again, then Takes › "Rename “Take 3”…". The sheet "Rename Take" shows; find its field with `find_role_value(…, "textfield", "Take name", "Take 3")`. Type "Chorus" and Return. `take_list` holds "Chorus", and `wait_for_undo("Rename Take")`.
    3. `window_numbers` is unchanged at the end: no leftover sheet or menu window.
  - `gpui_track_routing_and_make_mine_over_the_channel`: new; Swift has no single test (Ruling 13). Start with `App::start_with(home, false, &[("VIZDAW_FAKE_SYNTH", "25")])`, as `e2e.rs:1221` does. The fixture is built with `core_engine::fixtures::Builder`, as `record_fixture` (3485) is:
    - one sequence at 120 BPM with outputs "Audio 1" and "Audio 2";
    - "Mic", an audio track on "Audio 1";
    - "Keys", on the built-in synth, with MIDI input port "Keys";
    - "Part", on destination "Fake Synth" (`b.dest("Fake Synth", "Fake Synth", 0)`);
    - "Pad (Co-Producer)", on the built-in synth, with `co_producer = true` set on the `Document`'s lane before `core_model::file::save`.

    Steps:
    1. **Output.**
       - `lane.set_output {lane: Mic, output: <Audio 2>}` answers status "Audio 2" and undo "Set Track Output", and `audio_out` follows.
       - `output: "none"` gives "No Output".
       - `output: 999999` is `unknown_id`.
       - On Keys it is `failed` "Only an audio track has an output.".
       - Then by the UI: click Mic's `menu` "Output of Mic" (`find_role`), then the `menuitem` "Audio 1". `audio_out` is Audio 1's id.
    2. **MPE.**
       - `lane.set_mpe {seq, lane: Keys, zone: "lower"}` gives `mpe.zone == "lower"`, with undo "Set Track MPE".
       - `members: 16` is `invalid_params`.
       - Then click Keys' `menu` "Input of Keys", then the `menuitem` "Upper Zone". `mpe.zone == "upper"`.
       - `destination.set_mpe {dest: <Fake Synth>, zone: "lower"}` sets the destination's `mpe`.
    3. **Input effects.**
       - `lane.set_input_fx {seq, lane: Keys, chain: "[{\"kind\": {\"transpose\": {\"semitones\": 12}}}]"}` puts one transpose in `input_fx`, with undo "Set Input Effects".
       - `chain: "["` is `invalid_params`.
       - `chain: "[]"` clears it.
    4. **Track Synth** (README 140): `lane.track_synth {seq, lane: Part, channel: 3}` gives:
       - a track "Fake Synth audio" whose `input` is `{"kind": "audio", "channel": 3, "stereo": false, "return_of": <Fake Synth>}`;
       - Part disarmed;
       - undo "Track Synth".

       `channel: 257` is `invalid_params`.
    5. **Make Mine** (README 350):
       - `track.make_mine {lane: <Pad>}` gives `co_producer == false` and the name "Pad", with undo "Make Mine".
       - `edit.undo` brings back "Pad (Co-Producer)" and the mark.
       - `mixer.make_mine {strip: "x"}` is `invalid_params`.
       - Right-click Pad's row: the header menu holds a `menuitem` "Make Mine". Clicking it unmarks the track again.
    6. `window_numbers` is unchanged at the end.
- [ ] **Step 2: Run** each e2e on the Mac (the Global Constraints command, under the 2400-second alarm). Expected: PASS. When a step fails for an app reason, fix the app with a test that fails first, not the e2e.
- [ ] **Step 3: Commit** `e2e: takes, the track's routing and Make Mine`.

### Task 7: The checklist, manual checks and backlog

**Files:**
- Modify:
  - `docs/superpowers/specs/2026-11-22-parity-checklist.md`
  - `docs/testing/manual-checks.md`
  - `docs/feature-backlog.md`

- [ ] **Step 1: Checklist** (Mac cells only; the Linux cells are the controller's post-CI tick):
  - Track rows (:213-216, :223-226). Each Mac cell reads "S10h (`<test>`)":
    - the three take rows: `take_commands` and `gpui_takes_and_layered_midi_loop_over_the_channel`;
    - `track.make_mine`: `tracks.rs` and `gpui_track_routing_and_make_mine_over_the_channel`;
    - `lane.set_output`, `lane.set_mpe`, `lane.set_input_fx` and `lane.track_synth`: their `track_routing*` tests and `gpui_track_routing_and_make_mine_over_the_channel`.
  - `mixer.make_mine` (:238) and `destination.set_mpe` (:337): "S10h (`<test>`)".
  - e2e row `takes_and_layered_midi_loop_over_the_channel` (:576): "S10h (`gpui_takes_and_layered_midi_loop_over_the_channel`; the header menu's Takes by UI)".
  - README headings:
    - "Tracks (plan tracks)": "S10h (step 234's routing row; the rest: owner's check M33)".
    - "MIDI input effects (plan 5g-1)": "S10h (`lane.set_input_fx` on the channel only; the strip's MIDI FX section: later slice)".
    - "MPE input and output (plan 5g-2)": "S10h (251, and 252's menu half; by ear: M33; `records_mpe_as_per_note_expression`: later)".
    - "Synth tracking (plan 5c-2)": "S10h (step 140 over the channel; Measure, the sheets and `tracks_the_fake_synth`: Destination slice)".
  - README 326–333 and 348–351 sit at the tag under no heading of their own (after "DAWproject merge (plan 6e)", README:2778-2872). The checklist has no row for them, so add none; M33 covers them.
- [ ] **Step 2: Manual checks.** The next free numbers are M33 and L39.
  - **M33 (Mac)**, README 234, 251–252 (the menus), 326–333 and 348–351, in the GPUI app:
    - A MIDI track's header menu › Takes after a two-pass loop with "MIDI passes as takes": choose, Rename… (the sheet, Esc and Return), Delete and Undo. Then the same Takes from a region's right-click.
    - Make Mine from the Track menu, the header and the strip, with Undo.
    - Each header's routing row: "→ Audio 1" on an audio track and its picker; "▾ <destination>" and its picker with MPE Output; the input picker's MPE Input sections.
    - Each of the six themes, and the header at its narrowest.
  - **L39 (Linux, XWayland):**
    - the header and block menus open at the pointer, and the Takes submenu opens on hover;
    - the Rename Take sheet takes Return and Esc;
    - Track › Make Mine is in the in-window bar;
    - the routing row's pickers stay on screen near the window's bottom edge.
- [ ] **Step 3: Backlog:**
  - New row "The strip's MIDI FX section and its settings in GPUI" (Ruling 1).
  - New row "The track header menu's Track Synth…, Edit Destination… and New MIDI Destination… in GPUI", with the Destination rows (Ruling 1).
  - New row "The Co-Producer badge on GPUI headers and strips" (Ruling 9).
  - New row "The block menu's reference items in GPUI" (Ruling 10).
  - Add a "GPUI slice 10h: review leftovers" row for the minors found in review.
- [ ] **Step 4: Fill the Outcome** section of this plan (tasks, commit range, controller rulings), as 10g's.
- [ ] **Step 5: Commit** `docs: slice 10h checklist, manual checks and backlog`.

## Rulings made while planning

1. **The slice is takes, Make Mine and the header's routing row and menus, plus the four channel-only track commands.** (owner to confirm)
   - Two pieces of Swift UI behind those commands go to later slices:
     - The strip's MIDI FX section and its settings popover, behind `lane.set_input_fx` (README 238–250). It is five effect editors and a slice of its own.
     - The track header menu's Track Synth…, Edit Destination… and New MIDI Destination…, behind `lane.track_synth`. Their shared sheets model (`M/SynthSheets.swift`) is Measure's and the `destination.*` commands', so they go with the Destination section.
   - In 10h those two commands answer on the channel only, as their registry entries (`key_only`) allow.
   - Cost if wrong: README 238–250 and the sheet row "Track synth (`TrackSynthSheet`)" wait for those slices.
2. **Takes ▸ lives where Swift put it**: the header's right-click menu and the block menu (`E/LaneHeaderView.swift:409`, `E/ArrangementView.swift:593-595`). It is not in the menu bar, whose Track menu gains only Make Mine (`S/AppCommands.swift:265-275`). The registry's "menu item = true" on the three take rows is met by those menus. (owner to confirm; the other option is a Track › Takes ▸ submenu on the selection's first track.)
3. **Rename… asks in a `sheet_host` sheet with Swift's `TextPanel` strings.** GPUI always has the window the menu was drawn in, so Swift's `noAsk` status ("Show the document window to rename a take.") has no use and is not ported. Under the control channel no sheet shows; `track.rename_take` takes `name`.
4. **A take name is checked with `core_model::lane::valid_name`.** It refuses blank names, control characters and the zero-width set, so a zero-width name is `invalid_params` before the core, as Swift's `CharacterSet.controlCharacters` check made it. The core checks it again.
5. **The routing pickers read the output paths and destinations once, when they open, and keep the rows; a pick reads again.** Swift read them when it built the `NSMenu` (`:486-498`, `:516-528`); GPUI rebuilds its tree every frame, so reading in render would call the session each frame. Cost if wrong: a path renamed while the picker is open shows its old name until the picker reopens; the pick itself is checked fresh.
6. **The header's pickers and menus open under the control channel**, as 8c's input picker does, instead of Swift's status line `outputOnChannel` (`M/TrackCommands.swift:34-35`). GPUI menus are not modal, and the e2e drives them. (owner to confirm) Cost if wrong: a script's click opens a picker where Swift set a status line.
7. **`destination.set_mpe` comes with `lane.set_mpe`.** Swift ran both from one function (`M/MpeCommands.swift:41-64`), and the destination picker's MPE Output sections need it.
8. **Every Track command refuses while recording before any call** (`waitRefusal`, `M/TrackCommands.swift:147-156`). This covers the five existing ones, Make Mine and the take commands; `lane.set_output` uses its own text (`outputWait`). The GPUI's Track arms had no such refusal; the core refused some of them with the same `RECORDING_LANES` words, and Delete and Rename not at all. This is Swift's behaviour, ported.
9. **The Co-Producer badge glyph is not drawn in 10h.** (owner to confirm) A marked track already shows the accent colour bar (`strip_palette.rs:314`) and the " (Co-Producer)" name, and Make Mine shows only on marked tracks and strips. The badge's icon comes from the design repo's glyphs and is backlogged. Cost if wrong: README 348 and 350's "badge" half wait.
10. **The block menu moves to `cascade_menu` to hold Takes ▸ and keeps its present items.** Swift's reference items (Open Sequence, Parameters…, Make Private Copy, Flatten, Re-point To) and Make Reference are not added here (backlog).
11. **The header menu leaves the selection alone** (`menu(for:)`, `E/LaneHeaderView.swift:378-385`). The block menu selects the block, as it does today (`E/ArrangementView.swift:558`).
12. **The core is not changed.** Every call and edit exists (Architecture).
13. **`gpui_track_routing_and_make_mine_over_the_channel` is new.** Swift covered these commands across several e2e tests that this slice does not port whole (`tracks_the_fake_synth`, `release_fixes_over_the_channel`, the Co-Producer MCP tests). Its fixture marks a lane through the saved `Document`, because the Co-Producer socket is not ported. A strip mark cannot be set that way (`Document`'s mixer is private), so `mixer.make_mine` on a marked strip is proven by the app and GPUI tests only.

## Controller decisions

- Ruling 1: the MIDI FX section and the Track Synth/destination sheets go to later slices. Confirm, or pull either in.
- Ruling 2: Takes ▸ only in the header and block menus, as Swift. Confirm, or ask for Track › Takes ▸ too.
- Ruling 6: the header's pickers open under the control channel. Confirm.
- Ruling 9: no Co-Producer badge glyph yet. Confirm.

## Outcome (2026-12-01)

Seven tasks, 7 commits after the plan (c811bd79..d7b905c7, then this docs commit), each task reviewed; every review clean, and the final whole-branch review found 0 Critical and 0 Important. Controller rulings, with their cost if wrong:

1. Plan Rulings 1-13 stand as written, with Rulings 1, 2, 6 and 9 awaiting the owner's confirmation (see the controller decisions above).
2. Task 1: `mixer.make_mine` sits in `MIXER_COMMANDS` in `commands.rs`, where the table lives; a bad take name from a menu answers `failed` (`invalid_params` on the channel only); `mixer.make_mine` has the gesture guard but no recording refusal, as in Swift. Cost if wrong: none.
3. Task 2: `destinations` reads are not logged in the fake's `calls()`, because 18 mixer tests compare `calls()` exactly; `destination_reads()` counts them. Cost if wrong: none, the count exists.
4. Task 3: a wrongly typed `channel`, flag or `members` is `invalid_params`, where Swift treated it as absent (or channel 1); a bad flag reads "lane.track_synth: `<name>` is true or false". This follows Review Focus 3. Cost if wrong: a script sending `"1"` as text gets an error where Swift used channel 1.
5. Task 4: the GPUI `routed()` took `ROUTING_COMMANDS` in Task 4, not 5, because Task 4's control test needs `lane.set_output`; opening the header menu builds the mixer model once on the right press (`ensure_mixer`), never in render, so Colour ▸ works in the Arrange view. Cost if wrong: none.
6. Task 5: the routing row and pickers live in `routing_picker.rs`; a pick uses the drawing document's selected sequence at the moment of the pick. Cost if wrong: none.
7. Task 6: under the control channel Rename… shows no sheet (plan Ruling 3), so the e2e asserts no sheet and renames through `track.rename_take`; the sheet's OK is covered by GPUI tests and M33. Built-in-synth rows read "Instrument track, …"; the fixture gives Mic an audio input so it stays an audio track once its output is removed; no output is sent as JSON `null`. Cost if wrong: the sheet's OK is not driven end to end.
8. Task 7: its check was folded into the final review, which read the cells against the tests. Cost if wrong: a wrong test name in a cell.
9. Final review: a ledgered gap ("`RoutingPick::Dest` skips the gesture guard") was not real (`doc.edit` goes through `DocumentModel::change`, which refuses an open drag) and was struck from the backlog; M33 gained Colour ▸; the stale header menu after an Undo went to the backlog.
