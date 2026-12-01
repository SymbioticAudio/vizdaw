# 27.1.0 Slice 10i: Destinations, Track Synth and Measure Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The GPUI app has the Swift app's Destination commands, the track header menu's Track Synth…, Edit Destination… and New MIDI Destination… with their three sheets, and Measure, off the UI thread, from the sheets and from the channel.
- `destination.set_return_latency`, `destination.set_sound`, `destination.add_midi`, `destination.edit_midi` and `destination.measure_return` answer on the control channel as Swift's did. `destination.set_midi_mix` (done in slice 6b) and `destination.set_mpe` (done in 10h) are ticked from their existing tests.
- A track header's right-click menu starts with Track Synth…, Edit Destination… and New MIDI Destination…, then Takes ▸ as in 10h. Track Synth… and Edit Destination… are enabled only on a track that plays an external MIDI destination.
- Track Synth… opens the sheet "Track <synth>". Its Track Synth button sets up "<synth> audio" (one undo step "Track Synth") and the sheet stays open for Measure. Measure shows "Measuring…", runs off the UI thread and ends with "Return latency 25.0 ms (5 of 5 notes heard)." (one undo step "Set Return Latency").
- New MIDI Destination… adds a destination on a chosen port and channel and points the track at it (two undo steps). Edit Destination… edits an external destination's name, port, channel and return latency, and measures it.
- Under the control channel no sheet opens; the status line names the command to use, as in Swift.
- `tracks_the_fake_synth` passes against the GPUI app.

**Architecture:**
- **Swift's model is ported as it was**, split by responsibility:
  - `M/SynthCommands.swift` (all but `lane.track_synth` and `destination.set_midi_mix`) and `M/AudioCommands.swift:48-55,116-137` (`fitsCore`, `destination.add_midi`) → `destination_commands.rs`.
  - `M/SynthSheets.swift` (the drafts, begin, commit, Measure's message) → `destination_sheets.rs`.
  - `M/MeasureJob.swift` → GPUI `measure.rs` (the background task) and `control/measure.rs` (the channel's deferred answer).
  - `S/SynthSheetViews.swift` → `sheets/track_synth.rs`, `sheets/new_destination.rs`, `sheets/edit_destination.rs`.
  - `E/LaneHeaderView.swift:392-408` (`laneMenu`'s first three items) → `track_headers.rs` `header_menu`.
- **App (`vizdaw-app`).**
  - `destination_commands.rs` (new): `DESTINATION_COMMANDS`, the channel arms, `parse_ms`, `fits_core`, `external_destinations`, and Measure's pure parts (`measure_target`, `apply_measured`, `measured_message`, `measure_failure`).
  - `destination_sheets.rs` (new): `TrackSynthDraft`, `NewDestinationDraft`, `EditDestinationDraft`, their `begin_*` and `commit_*`, and every sheet string.
  - `commands.rs`: `DESTINATION_COMMANDS` route through `enabled`, `perform_from_menu_in` (key-only: "There is no command <id>.") and `run_in`, as `ROUTING_COMMANDS` do. Four additive arms and one `pub use`.
- **Session seams.**
  - `DocSession` gains `set_return_latency`, `add_midi_destination`, `edit_midi_destination` and `measure_return`.
  - `CoreCalls` gains `midi_destination_ports()`, with a default body over `vizdaw_ffi::host::midi_destination_ports`.
  - Each forwards to a core-ffi method that exists. `FakeSession` and `FakeCore` script them all.
- **GPUI.**
  - `measure.rs` (new): one Measure on the background executor. The session `Arc` goes back to the UI thread with the result. Its step is applied to the document when it ends, whoever waits.
  - `control/measure.rs` (new): the pump's arm for `command.run destination.measure_return`, and its pending answers.
  - `sheets/track_synth.rs`, `sheets/new_destination.rs` and `sheets/edit_destination.rs` (new), on `sheet_host`.
  - `track_headers.rs`: three `HeaderEntry` items and three `HeaderAction` variants.
  - `menus.rs`: `routed` also takes `DESTINATION_COMMANDS` (one line).
  - `control.rs`: the pump calls `measure::start` for that one command and `measure::check` each tick, and counts its pending answers in `Tick::deferred` (three lines).
- **The core is not changed** (Ruling 14). These exist already:
  - `Session::{destinations, add_midi_destination, edit_midi_destination}` (`core-ffi/src/session.rs:3542,3587,3619`)
  - `Session::{track_synth, measure_return, set_return_latency}` (`:8453,8527,8699`)
  - `Session::set_builtin_sound` (`session/fixes.rs:241`)
  - `host::midi_destination_ports` (`host.rs:1119`)
  - `MeasureRow` (`synth.rs:42`)
  - `ControlResult::Measured` and its JSON (`control.rs:886,1831`)
  - the registry entries (`core-control/src/registry.rs:2178-2297,2409-2413,3426-3500`) and `destination_rules` (`:4388-4410`)

**Tech Stack:** Rust 2024; GPUI at the slice 1 pin; `core-ffi` (the calls above), `core-control`, `vizctl`, `core-engine::fixtures` (the e2e fixture). No new dependency.

**Spec:** `docs/superpowers/specs/2026-11-20-cross-platform-27-1-design.md`.
- Earlier plans whose rulings hold:
  - plan 5c-2 synth tracking (`docs/superpowers/plans/2026-10-26-synth-tracking.md`): Rulings 2, 5–9, 11, 14, and its Review Focus 1, 2 and 5;
  - plan 5d-2 record UI (`docs/superpowers/plans/2026-10-26-record-ui.md`): Ruling 6 (Measure jobs, the skip of a call that already timed out), Ruling 7 (New MIDI Destination's two steps) and Ruling 8 (no sheet under the channel);
  - plan release-fixes Task 8 (`docs/superpowers/plans/2026-11-16-release-fixes.md:679-792`): the Built-in Synth sound and the destination editor;
  - plan next small fixes Task 4 (`docs/superpowers/plans/2026-11-20-next-small-fixes.md:225-283`): the editor's name, port and channel, and `destination.edit_midi`;
  - slice 10h (`docs/superpowers/plans/2026-12-01-gpui-slice-10h-takes-and-track.md`): Ruling 1 (this slice's scope), and its header menu, `cascade_entries` and `routing_picker.rs`.
- Parity rows in `docs/superpowers/specs/2026-11-22-parity-checklist.md`:
  - Destination (:334-340), and Track `lane.track_synth` (:216);
  - sheets "Track synth (`TrackSynthSheet`…)", "New MIDI Destination" and "Destination editor (`DestinationEditorSheet`)" (:423-425);
  - e2e `tracks_the_fake_synth` (:550);
  - README headings (Task 7 says which part):
    - "Synth tracking (plan 5c-2)" (:512)
    - "Record UI and monitoring (plans 5d-1 and 5d-2)" (:513), steps 155–157 only
    - "Small fixes on `next` (after the beta)" (:534), step 460 only
- Swift sources (Ruling 2):
  - Read them from the working tree's `app/`, which is the last Swift on `next`. Small-fixes Task 4 (`5c832a0a`) changed `M/SynthCommands.swift`, `M/SynthSheets.swift` and `S/SynthSheetViews.swift` after the `swift-parity-baseline` tag. The other files are the same at the tag.
  - `S/` = `app/Sources/VizDAW/`, `M/` = `app/Sources/VizDAWAppModel/`, `E/` = `app/Sources/VizDAWEditors/`, `T/` = `app/Tests/VizDAWAppModelTests/`.
  - The files:
    - `M/SynthCommands.swift`:
      - the ids `:28-37`
      - `parseMs` `:58-68`
      - `externalDestinations` `:72-74` and `isExternal` `:79-82`
      - `extraTimeMs` and `shouldRun` `:89-102`
      - `applyMeasured` `:106-108` and `answer` `:113-123`
      - `notExternal` `:129-131`
      - the arms: `setReturnLatency` `:153-165`, `editMidi` `:166-186`, `measureReturn` `:214-227`
      - `runSetSound` `:236-270`
    - `M/AudioCommands.swift`: `fitsCore` `:52-55` and `runAddMidi` `:116-137`
    - `M/SynthSheets.swift` (all of it): the drafts `:6-87`, the strings `:110-118`, Track Synth `:123-196`, New MIDI Destination `:198-245`, and the editor `:298-357`
    - `M/MeasureJob.swift` (all of it)
    - `S/SynthSheetViews.swift` (all of it): `TrackSynthSheet` `:9-73`, `NewMidiDestinationSheet` `:83-124`, `DestinationEditorSheet` `:129-193`
    - `S/DocumentView.swift:84-113` (where the sheets attach, and `knownChannels ?? 256`)
    - `E/LaneHeaderView.swift:389-421` (`laneMenu`)
  - The tests:
    - `T/SynthCommandsTests.swift:109-173`, `:223-314` and `:377-436`
    - `T/AudioCommandsTests.swift:94-134`
    - `T/SynthSheetsTests.swift` (all of it)
  - The Swift e2e is `crates/vizctl/tests/e2e.rs` `tracks_the_fake_synth` (:1207-1352).
  - The README's manual steps are `app/README.md`:
    - 140–143 (:1246-1305)
    - 155–157 (:1426-1449)
    - 379 (:2982-2985)
    - 460 (:3250-3251)
  - Every string below is copied from those files; cite the file:line next to each constant. The Swift tests and the README name a hardware synth; the ports use "Fake Synth" and its port "Fake Synth" instead.

## Global Constraints

- **Rules from slices 7a–10h that still apply:**
  - The Swift app is retired: match its behaviour, but don't keep compatibility with it.
  - Use Swift's exact strings, citing file:line. This includes the U+2026 in "Track Synth…", "Edit Destination…", "New MIDI Destination…" (`E/LaneHeaderView.swift:396,403,407`) and "Measuring…" (`M/SynthSheets.swift:170`).
  - The UI says "track", never "lane". Internal ids such as `lane.track_synth` and the registry's help texts stay as they are.
  - No vendor or DAW brand names in repo text (Opcode, Logic, Apple beyond platform facts, Midas, Soundcraft, NI/Native Instruments, Microsoft, Ableton, Steinberg/Cubase, ROLI). Licence notices are exempt. Name no hardware synth in tests, docs or comments: the Swift tests' and the README's synth becomes "Fake Synth", and its port "Fake Synth".
  - GPUI tests press `secondary-` keys.
  - Linux CI runs the GPUI tests and the e2e on the offline backend, and every 10i test must pass there.
    - No 10i test imports audio. `gpui_tracks_the_fake_synth` reads back a CAF that VizDAW recorded, which Linux reads already. If a test ever imports audio, it uses a VizDAW CAF, or it asserts the H4 refusal on Linux.
    - Offline, `midi_destination_ports()` lists "Fake Synth" only when `VIZDAW_FAKE_SYNTH` is set. Off it, on Linux, it lists none until H3.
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
- **The parallel slice (10j, Media Pool and Song Notes).** It is built at the same time in another worktree.
  - Keep edits to these shared files small and additive, and put new code in the new files this plan names:
    - `crates/vizdaw-app/src/commands.rs`
    - `crates/vizdaw-app/src/lib.rs`, `session.rs` and `testing.rs`
    - `crates/vizdaw-gpui/src/menus.rs`, `control.rs`, `lib.rs` and `sheets/mod.rs`
    - `crates/vizctl/tests/e2e_gpui.rs` (append at the end only)
    - the parity checklist, `manual-checks.md` and `feature-backlog.md`
  - Don't reformat, reorder or move code in them. Append new trait methods, fake fields and table rows at the end of their groups. 10i does not touch `shell.rs` or `control/files.rs`.
  - Manual checks: M34 and L40 are 10i's; M35 and L41 are 10j's.
- **Seams:** no app or GPUI unit test opens a real session, touches the real disk outside a temp folder, or lists real MIDI ports.
  - `synth_fake()` (Task 1) is `editor_fake()` with these destinations:
    - Piano (5), a Built-in Synth with sound Piano and channel 0;
    - Bass Synth (6);
    - Fake Synth (7), external, return latency 12 ms, channel 0, port "Fake Synth".

    Groove (30) plays Piano (5), and Chords (31) plays Fake Synth (7). Its `FakeCore` lists the ports "Fake Synth" and "Second Port".
  - Edits are read through `f.edits()` and calls through `f.calls()`. Each new call has its own record: `return_latencies()`, `added_destinations()`, `edited_destinations()`, `measures()`, `track_synth_calls()` and `builtin_sounds()`.
  - `f.destination_reads()` counts `destinations()` reads, as in 10h (Outcome 3). `FakeCore::destination_port_reads()` counts port reads.
- **No pane leaks (10e Outcome 5).**
  - Every command acts on the document of the window it came from. A header menu item acts on the document whose view drew it. The channel uses the `window` argument's document. Never use `store.front()`.
  - Each sheet belongs to the window that opened it. Its buttons act on that window's document, even if another window is key by then. A Measure applies its step to the document it was started on, by `DocId`.
  - Each path has a test against a second document (Tasks 4 and 5).
- **No per-frame writes and no per-frame session reads (10e Outcome 6).**
  - Render and prepaint only read. The header menu's three items are built from the `DestRow`s the menu already holds (10h's `header_menu(d, lane, strips, dests)`).
  - A sheet reads at four moments only: when it opens, at its own commit, when its Measure lands, and when the port read lands (Ruling 6). It never reads during render. Swift re-read the return latency on every SwiftUI render; this port does not.
  - A per-frame `cx.notify()` or `cx.defer` that always fires is a bug, even when the test does not hang.
- **Stale snapshots.** Every edit is built at action time, from rows read then.
  - Edit Destination's commit compares the draft with the destination as read at the commit, never as it was at open (`M/SynthSheets.swift:338-345`). It sends `edit_midi_destination` only when the name, port or channel differs, and `set_return_latency` only when the latency differs.
  - A destination that went while its sheet was open is the core's refusal. It is shown in the sheet's message, and nothing else is sent.
  - A Measure's snapshot is applied only when its version is not older than the document's; otherwise the document reads a fresh snapshot (`applyMeasured`, `M/SynthCommands.swift:106-108`).
- **The gesture-serial guard.** No 10i command runs while a drag is open. Each refuses with `GESTURE_OPEN` before any call, as `M/SynthCommands.swift:135` and `M/AudioCommands.swift:130` do. A sheet's commit goes through `DocumentModel::change`, or checks `gesture_open()` first.
- **Linux menu-bar labels.** The Linux in-window menu bar has "Track". The header menu holds "Track Synth…", and the Track Synth sheet's title starts "Track ".
  - The e2e never finds a node by a bare label.
  - It finds a menu item with `find_role(nodes, "menuitem", …)` inside the open "track-header-menu" list, and a header row with `labelled_like(nodes, "MIDI track, Part")`.
- **No wall-clock timing in tests.**
  - No test asserts on elapsed time, uses a fixed sleep, or relies on a frame or a window event arriving within a deadline.
  - GPUI tests advance with `run_until_parked`. In a GPUI test, background tasks run only when the test parks, so "off the UI thread" is proven like this: `measures()` is empty right after the click, and holds the dest after `run_until_parked`.
  - The e2e waits on state with a deadline (`wait_for_state`, `wait_for_undo`, `wait_for_record`, `wait_for_editor`, up to `WAIT_MS`).
- **The look:** theme tokens only. The sheets take `sheet_host`'s chrome. The pickers follow `sheets/add_surface.rs`, the checkboxes `sheets/audio_format.rs`, and the steppers `controls/stepper.rs`. `no_source_file_keeps_a_colour_literal` stays green.
- **Out of scope:**
  - The strip's MIDI FX section (10h Ruling 1, still in the backlog).
  - Changing a destination's kind (backlog row "Destination editor: name, kind and channel").
  - A `port` and `channel` in `state.get document`'s destinations, which would be a core change (Ruling 14).
- **Review pace:** reviewers fix only crashes, data loss and wrong overwrites. Every other edge case goes to the backlog.

## Review Focus

1. **A Measure whose sheet or document goes while it runs (data loss, crash).**
   - Close the Track Synth sheet mid-Measure: the step is still applied to the document, and the status line is unchanged.
   - Close the document mid-Measure: nothing is applied, nothing panics, and the channel's call answers `no_document`.
   - The session's `Arc` is dropped on the UI thread, never on the background task (`SessionHold`, `M/MeasureJob.swift:37-50`).

   Tests: `a_measure_still_applies_when_its_sheet_closes` (Task 4) and `a_document_closed_mid_measure_answers_no_document` (Task 2).
2. **Measure and the channel's other calls.**
   - A queued `destination.measure_return` whose client already left is never run: `calls.extend` answered false, so no `measure_return` call and no step (`shouldRun`, `M/SynthCommands.swift:99-102`).
   - While one runs, other calls keep answering.
   - A second Measure in the same sheet does nothing until the first lands (`M/SynthSheets.swift:168-170`).

   Tests: `a_measure_nobody_waits_for_never_runs`, `other_calls_answer_while_measure_runs` (Task 2) and `one_measure_at_a_time_per_sheet` (Task 4).
3. **A stale editor (wrong overwrite).**
   - The Edit Destination sheet is open, then the destination's name or latency changes elsewhere (the channel, or Undo). Done sends only what the draft changes against the destination now.
   - A destination that is gone gets the core's refusal in the sheet's message, and no other call.
   - A Measure that lands while the editor is open sets the latency field to the measured value, never another destination's (`M/SynthSheets.swift:183-185`).

   Tests: `the_editor_commits_against_the_destination_now` and `a_measure_fills_only_its_own_editor` (Task 3).
4. **Hostile channel arguments.** Each of these is refused before the core is called, as `invalid_params`, and every fake record is unchanged:
   - `ms` as any of Swift's bad strings (`T/SynthCommandsTests.swift:144-147`), or as a number;
   - `dest` as text, -1, `i64::MAX`, unknown, or not external (the Built-in Synth);
   - a `name` or `port` that is blank, 256 characters, holds a control character, or is 200 combining pairs (`T/AudioCommandsTests.swift:122`);
   - `channel` 0, 17 or `"1"`;
   - `sound` "organ" or given twice, or an unknown parameter (`M/SynthCommands.swift:249-258`).

   Tests: the ports in Task 1.
5. **Sheets act on their own window's document.** With two documents open, A's Track Synth, New MIDI Destination and Edit Destination sheets each send to A's fake only, even when B is key at the button press. A's Measure applies to A.

   Tests: `the_destination_sheets_keep_their_window` (Task 5) and `the_track_synth_sheet_keeps_its_window` (Task 4).

---

### Task 1: The destination commands on the channel, and the session seams

**Shared files:** `commands.rs`, `lib.rs`, `session.rs` and `testing.rs` in `vizdaw-app` (additive only).

**Files:**
- Create: `crates/vizdaw-app/src/destination_commands.rs`
- Modify:
  - `crates/vizdaw-app/src/lib.rs`: `pub mod destination_commands`.
  - `crates/vizdaw-app/src/commands.rs`:
    - `pub use crate::destination_commands::DESTINATION_COMMANDS`, beside line 31;
    - one arm each in `enabled` (true while a document is open), `perform_from_menu_in` (`unavailable` "There is no command <id>.", key-only), `is_on` (false) and `run_in` (`destination_commands::run`), placed after the `ROUTING_COMMANDS` arms (:466, :553, :643, :730).
  - `crates/vizdaw-app/src/session.rs`, appended to `DocSession` and its `Session` impl:
    - `fn set_return_latency(&self, dest: u64, ms: f32) -> Result<DocSnapshot, VizError>`
    - `fn add_midi_destination(&self, name: String, port: String, channel: u8) -> Result<DocSnapshot, VizError>`
    - `fn edit_midi_destination(&self, dest: u64, name: String, port: String, channel: u8) -> Result<DocSnapshot, VizError>`
    - `fn measure_return(&self, dest: u64) -> Result<MeasureRow, VizError>`

    Appended to `CoreCalls`, with a default body: `fn midi_destination_ports(&self) -> Vec<String>` over `vizdaw_ffi::host::midi_destination_ports()`. It is slow (a CoreMIDI listing), so call it off the UI thread.
  - `crates/vizdaw-app/src/testing.rs`:
    - `synth_fake()`.
    - On `FakeSession`, the four calls, each `scripted` by its name, so `set_call_error("measure_return", …)` works. Each bumps the snapshot version and updates the fake's `DestRow`s. `add_midi_destination` appends a row with the next free id, and `measure_return` sets the latency.
    - The records `return_latencies() -> Vec<(u64, f32)>`, `added_destinations() -> Vec<(String, String, u8)>`, `edited_destinations() -> Vec<(u64, String, String, u8)>` and `measures() -> Vec<u64>`.
    - `set_measured(ms: f32, onsets: u32)`, defaulting to 25.0 and 5.
    - On `FakeCore`: `set_midi_destinations(Vec<String>)` and `destination_port_reads() -> usize`.
- Test: `crates/vizdaw-app/tests/destination_commands.rs` (new)

**Interfaces:**
- Consumes:
  - `commands::{Ran, ran, check_names, from_viz, unavailable}` and `DocumentModel::{session, apply_result, apply, gesture_open, set_status, snapshot}`;
  - `builtin_synth_window::{is_builtin_synth, sound_title, NOT_BUILTIN_SYNTH}` (reuse them; no new copies);
  - `editor::GESTURE_OPEN`.
- Produces (`destination_commands.rs`):
  - **Ids:** `SET_RETURN_LATENCY`, `SET_SOUND`, `MEASURE_RETURN`, `ADD_MIDI`, `EDIT_MIDI`, and `pub const DESTINATION_COMMANDS: &[&str]` holding those five.
  - **Numbers:**
    - `pub const MAX_RETURN_LATENCY_MS: f32 = 500.`
    - `pub const MEASURE_EXTRA_MS: u64 = 15_000` (`extraTimeMs`, `:89-91`)
  - **Pure checks:**
    - `pub fn parse_ms(text: &str) -> Option<f32>` (`:58-68`). Trimmed; 1–16 ASCII digits and dots; finite; 0 to 500.
    - `pub fn fits_core(t: &str) -> bool` (`M/AudioCommands.swift:52-55`). At most 255 chars and no `char::is_control`.
  - **Destination reads:**
    - `pub fn external_destinations(doc: &DocumentModel) -> Vec<DestRow>` (`:72-74`). A failed read is empty.
    - `fn is_external(dest: u64, doc: &DocumentModel) -> Option<bool>` (`:79-82`). `None` when the list cannot be read; the core then decides.
    - `fn not_external(id: &str, dest: u64) -> ControlError`: `invalid_params` "<id>: destination <dest> is not an external MIDI destination" (`:129-131`).
  - **`pub fn run(id: &str, args: &[(String, ArgValue)], doc: &mut DocumentModel) -> Result<Ran, ControlError>`.**
    - For `MEASURE_RETURN` it answers `unavailable` "There is no command destination.measure_return.". The channel's Measure is Task 2's, and never reaches here.
    - Otherwise it checks the gesture first (`:135`), then runs one arm. Each arm uses Swift's usage line verbatim:
      - **set_return_latency** (`:153-165`). `failed` "Set Return Latency Failed" on a core refusal. A `Busy` is `busy`.
      - **edit_midi** (`:166-186`). The name is trimmed and the port sent as given. The core gets `channel - 1`. `failed` "Edit Destination Failed".
      - **add_midi** (`M/AudioCommands.swift:116-137`). `channel` defaults to 1. The gesture check comes after the value checks, as in Swift (`:130`). `failed` "New MIDI Destination Failed".
      - **set_sound** (`runSetSound`, `:236-270`).
        - Unknown or repeated parameters are refused first.
        - An unknown dest is `unknown_id` "destination.set_sound: there is no destination <n>".
        - A destination that is not a Built-in Synth is `failed` `NOT_BUILTIN_SYNTH`.
        - An unreadable list is `failed` "Set Built-in Synth Sound Failed: the destinations cannot be read".
        - It calls `set_builtin_sound`, then applies `snapshot()`. The status, and the answer's `status`, is `sound_title` ("Drums").
  - **Measure's pure parts**, for Task 2 and the sheets:
    - `pub fn measure_target(args, doc: &DocumentModel) -> Result<u64, ControlError>`. Checks, in this order: the gesture (`unavailable`), then `dest` (`invalid_params` "destination.measure_return: `dest` names a destination"), then `is_external == Some(false)` (`not_external`).
    - `pub fn apply_measured(doc: &mut DocumentModel, row: &MeasureRow)` (`:106-108`). If the row's version is older, it applies a fresh `snapshot()` read instead.
    - `pub fn measured_message(row: &MeasureRow) -> String`: "Return latency {:.1} ms ({} of 5 notes heard)." (`M/SynthSheets.swift:186`).
    - `pub fn measure_failure(e: &VizError) -> ControlError` (`:120-122`, `thrown(_, "Measure Failed")`). A `Busy` is `busy` with its message unchanged; anything else is `failed` with the core's message, no dialog and no alert.
- [ ] **Step 1: Write the failing tests** (`synth_fake()`). Port each by name, with every assertion. Swift's external synth (7) is Fake Synth (7), and its MIDI port is "Fake Synth".
  - `edit_midi_takes_a_name_port_and_channel` (`T/SynthCommandsTests.swift:109-135`)
  - `return_latency_is_text_milliseconds_from_0_to_500` (`:137-173`), with the `parse_ms` edge asserts
  - `add_midi_destination_checks_its_values` (`T/AudioCommandsTests.swift:94-134`), except the `noDocument` line: the GPUI's `target()` covers that, in Task 2
  - `set_sound_refuses_hostile_input` (`T/SynthCommandsTests.swift:431-` to its end), on its own fake as Swift's: `dest_row` 7 a Built-in Synth with sound Piano, and 9 "Fake Synth", external
  - `an_unreadable_destination_list_leaves_the_check_to_the_core` (`:377-399`), the `set_return_latency` half (Measure's half is Task 2's)
  - `external_destinations_are_the_ones_track_synth_offers` (`:420-423`): `[7]`

  New:
  - `the_destination_commands_wait_for_a_drag`: with a drag open, each of the four arms is `unavailable` `GESTURE_OPEN`, and every record is unchanged.
  - `measure_target_checks_before_the_core`: these are `invalid_params`, and `measures()` stays empty:
    - `dest` 5 (the Built-in Synth), 99, -1, `"x"` and `i64::MAX`;
    - no `dest`.

    `dest` 7 is `Ok(7)`.
  - `apply_measured_keeps_a_newer_document`:
    - A row with an older version leaves the newer snapshot, and reads `snapshot()` once.
    - A row with a newer version is applied.
  - `measure_failure_keeps_the_cores_words`: each `Busy` message of `T/SynthCommandsTests.swift:268-276` stays `busy` and unchanged; each `Engine` or `Model` error of `:277-296` is `failed`.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test destination_commands`. Expected: FAIL (no module).
- [ ] **Step 3: Implement.** Do every refusal before any call, in Swift's order. Reuse `commands::check_names` for unknown parameters.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `destinations: the Destination commands on the channel`.

### Task 2: Measure on the channel, off the UI thread

**Shared files:** `vizdaw-gpui/src/menus.rs` (one line in `routed`), `control.rs` (three lines in `pump`) and `lib.rs` (`pub mod measure`).

**Files:**
- Create:
  - `crates/vizdaw-gpui/src/measure.rs`
  - `crates/vizdaw-gpui/src/control/measure.rs`
- Modify:
  - `crates/vizdaw-gpui/src/lib.rs`: `pub mod measure;`
  - `crates/vizdaw-gpui/src/control.rs`:
    - `mod measure;` beside `mod files;`.
    - In `pump`, before `command => match handle(…)`, an arm `Command::CommandRun { id, args, window } if id == MEASURE_RETURN => measure::start(calls, call.token, args, window.as_ref(), cx)`.
    - After `files::check`, the call `measure::check(calls, cx)`.
    - `tick.deferred` adds `measure::pending(cx)`.
  - `crates/vizdaw-gpui/src/menus.rs`: `routed` also takes `DESTINATION_COMMANDS`.
- Test: `crates/vizdaw-gpui/tests/control_measure.rs` (new). Copy `FakeCalls` from `tests/control_files.rs`, and have it record `extend` calls and answer them as scripted.

**Interfaces:**
- Consumes: Task 1 (`measure_target`, `apply_measured`, `measure_failure`, `MEASURE_EXTRA_MS`, `DocSession::measure_return`), `control::{target, doc_id, closed}`, `vizdaw_ffi::control::{ControlResult::Measured, result_json}`.
- Produces:
  - **`measure.rs`:** `pub fn spawn(doc: DocId, dest: u64, cx: &mut App, done: impl FnOnce(Result<MeasureRow, VizError>, &mut App) + 'static) -> bool`.
    - It takes the document's session `Arc` and runs `measure_return(dest)` on `cx.background_executor()`. The task hands the `Arc` back with its result, and the `Arc` is dropped inside the `cx.update` that follows (`M/MeasureJob.swift:30-34,41-50`).
    - When the task ends, it does two things:
      - an `Ok` row: `apply_measured` on `doc` if the document is still open, then `cx.notify` on the app state;
      - then `done`.
    - A panic in the task is the `Err` `VizError::Internal` "the measurement stopped". It returns false, and runs nothing, when `doc` is not open.
  - **`control/measure.rs`:**
    - `pub(super) fn start(calls: &impl CallSource, token: u64, args, window: Option<&WindowRef>, cx: &mut App)`:
      1. It resolves the window with `target`. An error is answered at once.
      2. It runs `measure_target` on that window's document. A refusal is answered at once.
      3. If `!calls.extend(token, MEASURE_EXTRA_MS)`, it answers nothing and calls nothing: the client left (`shouldRun`).
      4. Otherwise it calls `measure::spawn`, whose `done` stores the outcome in a `Global` `Measures` by token.
    - `pub(super) fn check(calls, cx)` answers each landed outcome once:
      - `Ok` is `result_json(&ControlResult::Measured { doc, dest, return_latency_ms, onsets })`;
      - `Err` is `measure_failure`;
      - a document that closed is `no_document` "the document closed".
    - `pub(super) fn pending(cx: &App) -> usize`.
- [ ] **Step 1: Write the failing tests** (`synth_fake()`, the channel on):
  - `measure_answers_with_the_milliseconds_and_applies_the_step` (port of `T/SynthCommandsTests.swift:236-263`):
    - `set_measured(24.9, 5)`. Right after the pump tick, `measures()` is empty and no reply has been sent: it did not block.
    - After `run_until_parked` and a second tick, the reply is `{doc, dest: 7, return_latency_ms: 24.9, onsets: 5}`, `measures() == [7]`, and the document's version moved.
    - The `Model` and `Busy` refusals answer `failed` and `busy`.
    - No `dest` is `invalid_params`.
  - `measure_refusals_have_their_codes` (port of `:265-314`):
    - every Busy and failed case;
    - no alert on the document;
    - the five bad `dest` values with `measures()` empty;
    - a drag open is `unavailable`.
  - `an_unreadable_destination_list_leaves_measure_to_the_core` (port of `:377-382`, `:394-396`).
  - `a_measure_nobody_waits_for_never_runs` (Review Focus 2): `FakeCalls` answers `extend` false. There is no reply, `measures()` is empty after `run_until_parked`, and the version is unchanged. `extend` was asked for 15 000 ms.
  - `a_measure_nobody_waits_for_still_applies_its_step` (port of `:223-234`): `extend` is true, then `is_waiting` turns false before the outcome lands. The step is still applied, and no reply is sent.
  - `other_calls_answer_while_measure_runs` (Review Focus 2): queue `destination.measure_return`, then `state.get transport`. One pump tick answers `state.get`, while Measure's reply waits until after `run_until_parked`.
  - `a_document_closed_mid_measure_answers_no_document` (Review Focus 1): start, close the document, then `run_until_parked` and tick. The answer is `no_document`, nothing panics, and nothing is applied.
  - `destination_commands_are_routed`: `command.run destination.set_return_latency {dest: 7, ms: "3"}` answers with the core's undo label. `destination.set_sound {dest: 5, sound: "drums"}` answers status "Drums". `destination.add_midi` and `destination.edit_midi` reach their fake records.
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test control_measure`. Expected: FAIL.
- [ ] **Step 3: Implement.** Follow `control/files.rs` `later` for the spawn and the landing (`:574-607`). Keep `Measures` apart from `files::Deferred`, so `files.rs` is untouched.
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui --test control_measure --test control` and `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `destinations: Measure on the channel, off the UI thread`.

### Task 3: The sheets' model in the app

**Shared files:** `vizdaw-app/src/lib.rs` (`pub mod destination_sheets`).

**Files:**
- Create: `crates/vizdaw-app/src/destination_sheets.rs`
- Test: `crates/vizdaw-app/tests/destination_sheets.rs` (new)

**Interfaces:**
- Consumes: Task 1's `parse_ms`, `fits_core`, `external_destinations`, `measured_message` and `DocSession` calls; `DocumentModel::{edit, apply_result, set_status, gesture_open}`; `LaneEdit::SetDest`.
- Produces (ports `M/SynthSheets.swift`):
  - **Strings** (cite each):
    - `TRACK_SYNTH_ON_CHANNEL`, `NEW_DESTINATION_ON_CHANNEL` and `EDIT_DESTINATION_ON_CHANNEL` (`:110-116`)
    - `NAME_NEEDED` (`:118`)
    - `NEEDS_EXTERNAL` = "Track Synth needs a track that plays an external MIDI destination." (`:137`)
    - `MEASURING` = "Measuring…" (`:170`)
    - `PORT_AND_CHANNEL` = "Choose a MIDI port and a channel from 1 to 16." (`:333`)
    - `LATENCY_RANGE` = "The return latency is 0 to 500 ms." (`:337`)
    - `fn tracked_message(synth: &str) -> String` = "<synth> audio records the return. Measure its latency with the synth connected." (`:155`)
    - `fn added_message(name: &str) -> String` = "Added <name>; choose it in the track's destination menu." (`:232`)
    - `pub fn ms_text(ms: f32) -> String`, as `%g` prints it ("12", "12.5") (`:298`)
  - **`pub fn synth_of(lane: &LaneRow, dests: &[DestRow]) -> Option<DestRow>`** (`:123-127`). It reads the rows given and never the session.
  - **Track Synth:**
    - `pub struct TrackSynthDraft { pub seq: u64, pub lane: u64, pub dest: u64, pub synth_name: String, pub channel: u16, pub stereo: bool, pub arm_midi: bool, pub mute_after: bool, pub tracked: bool, pub max_channel: u16 }`.
    - `pub fn begin_track_synth(doc: &mut DocumentModel, seq, lane: &LaneRow, channel_on: bool) -> Option<TrackSynthDraft>` (`:130-144`).
      - Under the channel it sets the status `TRACK_SYNTH_ON_CHANNEL`. Without a synth it sets `NEEDS_EXTERNAL`. Both give `None`.
      - It reads `destinations()` once.
      - `max_channel` is `doc.inputs.known_channels()` or 256 (`S/DocumentView.swift:88`).
    - `pub fn channel_range(d: &TrackSynthDraft) -> RangeInclusive<u16>`: `1..=max(max_channel - stereo as u16, 1)` (`S/SynthSheetViews.swift:26-28`).
    - `pub fn channel_text(d) -> String`: "In 3", or "In 3+4" with stereo (`:64-66`).
    - `pub fn commit_track_synth(doc, d: &mut TrackSynthDraft) -> Result<String, String>` (`:146-160`).
      - It does nothing once `tracked`.
      - `Ok` is the tracked message. `Err` is `error_message(e)`, and the draft is unchanged.
      - The channel sent is `max(channel, 1) - 1`.
  - **New MIDI Destination:**
    - `pub struct NewDestinationDraft { pub seq, pub lane, pub name: String, pub port: String, pub channel: u8, pub ports: Vec<String> }`.
    - `pub fn begin_new_destination(doc, seq, lane, ports: Vec<String>, channel_on: bool) -> Option<NewDestinationDraft>` (`:198-209`). The name and port are the first port, or "Synth" and "" with no ports.
    - `pub fn can_add(d) -> bool` (`:212-217`).
    - `pub fn commit_new_destination(doc, d) -> Result<(), String>` (`:220-238`):
      1. It reads the ids before, adds, and reads the ids after.
      2. It points the track at the last new id with one `LaneEdit::SetDest`.
      3. With no new id found, it sets the status `added_message`.
  - **The destination editor:**
    - `pub struct EditDestinationDraft { pub dest, pub title, pub name, pub port, pub channel: u8, pub latency_text, pub ports: Vec<String>, pub current_port }` with `port_choices()` and `port_title(&str)` (`:47-87`).
    - `pub fn begin_edit_destination(doc, dest, ports: Vec<String>, channel_on: bool) -> Option<EditDestinationDraft>` (`:303-317`). It gives `None`, setting no status, for a destination that is not external.
    - `pub fn commit_edit(doc, d: &EditDestinationDraft) -> Result<(), String>` (`:324-352`):
      1. It refuses in this order: the name, then the port and channel, then the latency.
      2. It reads the destination now.
      3. It sends `edit_midi_destination` only for a change, then `set_return_latency` only for a change. A refused edit skips the latency.
  - **Measure's landing:** `pub fn measured(d: Option<&mut EditDestinationDraft>, dest: u64, r: &Result<MeasureRow, VizError>) -> String`. It gives `measured_message` or `error_message`. On `Ok`, it sets `latency_text` only when `d.dest == dest` (`:183-185`).
- [ ] **Step 1: Write the failing tests.** Port each test of `T/SynthSheetsTests.swift` by name, with every assertion that is not about threads or SwiftUI, on `synth_fake()`:
  - `track_synth_sets_up_the_return_and_stays_open_for_measure` (`:33-60`)
  - `track_synth_needs_an_external_synth_and_no_channel` (`:62-71`)
  - `new_destination_counts_and_reports_as_the_core_does` (`:129-144`)
  - `new_destination_adds_it_and_points_the_lane_at_it` (`:146-177`): ports "Fake Synth" and "Second Port"
  - `the_destination_editor_commits_latency` (`:211-251`, without the Measure lines, which are Task 4's)
  - `the_destination_editor_edits_the_name_port_and_channel` (`:252-` to its end)

  New:
  - `the_editor_commits_against_the_destination_now` (Review Focus 3): open the editor on 7. Then the fake's row changes: the name becomes "Renamed" and the latency 30.
    - Done with the draft's name changed sends one `edit_midi_destination` with the draft's name.
    - Done with only the latency text equal to the old 12 sends `set_return_latency(7, 12)`, because the latency now is 30.
    - After `set_destinations` without 7, Done is `Err` with the fake's refusal, and no latency is sent.
  - `a_measure_fills_only_its_own_editor` (Review Focus 3): `measured(Some(editor on 7), 9, Ok(row 14.5))` leaves `latency_text` "12". For dest 7, it becomes "14.5".
  - `the_track_synth_channel_follows_stereo`: with `max_channel` 8, the range is 1..=8, and with stereo 1..=7; "In 3+4".
  - `begin_reads_the_session_once`: `begin_track_synth` adds one to `destination_reads()`, and `begin_edit_destination` one.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test destination_sheets`. Expected: FAIL.
- [ ] **Step 3: Implement.** No function here reads the ports: the GPUI hands them in (Ruling 5).
- [ ] **Step 4: Run** `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `destinations: the sheets' model`.

### Task 4: The header menu's three items, the Track Synth sheet and Measure in GPUI

**Shared files:** `vizdaw-gpui/src/sheets/mod.rs` (`pub mod track_synth`). `track_headers.rs` is 10h's and not shared with 10j.

**Files:**
- Create: `crates/vizdaw-gpui/src/sheets/track_synth.rs`
- Modify:
  - `crates/vizdaw-gpui/src/sheets/mod.rs`: `pub mod track_synth;`
  - `crates/vizdaw-gpui/src/track_headers.rs`:
    - `header_menu` (:282) starts with "Track Synth…" (enabled when `synth_of(lane, dests)` is some), "Edit Destination…" (the same) and "New MIDI Destination…" (always enabled). Then come Takes ▸, a separator, Colour ▸ and Make Mine, as now (`E/LaneHeaderView.swift:396-411`). No separator goes between the three items and Takes.
    - `HeaderAction` gains `TrackSynth { seq, lane }`, whose `run` arm calls `sheets::track_synth::show`.
    - "Edit Destination…" and "New MIDI Destination…" are drawn disabled, with no action, until Task 5 wires them.
- Test: `crates/vizdaw-gpui/tests/destination_sheets.rs` (new), set up as `tests/track_menu.rs` with `synth_fake()`. Update only the item lists of `tests/track_menu.rs`'s `the_header_menu_lists_takes_colour_and_make_mine`.

**Interfaces:**
- Consumes: Task 3 (`TrackSynthDraft`, `begin_track_synth`, `commit_track_synth`, `channel_range`, `channel_text`, `measured`, `MEASURING`), Task 2 (`measure::spawn`), `sheet_host::{Sheet, SheetButton, ButtonRole}`, `controls::stepper`, the checkbox of `sheets/audio_format.rs:99`, `control::channel_on`.
- Produces:
  - **`sheets/track_synth.rs`** (`S/SynthSheetViews.swift:9-73`):
    - `TITLE_PREFIX` "Track ", and `fn body(synth) -> String` = "Records <synth>'s audio return into a track below this one, armed and monitored, in the same pass as its MIDI." (`:20`).
    - The controls:
      - the stepper "Return input: <channel_text>";
      - the checkboxes "Stereo (two channels)", "Also record the MIDI track" and "Mute the MIDI track after recording", all disabled once tracked (`:26-33`);
      - the line "Return latency: {:.1} ms" from the latency the sheet holds (Ruling 6);
      - a `button` "Measure", with help "Plays five notes to the synth with the transport stopped and times its return", disabled while measuring (`:38-40`);
      - the message.
    - The sheet buttons are "Cancel" (Cancel) and "Track Synth" (Default) before tracking, then "Done" (Cancel) alone (`:47-55`).
      - Track Synth's press runs `commit_track_synth` on the sheet's own document and returns false, so the sheet stays open.
      - Done and Cancel close it.
    - The sheet holds its state in an `Entity<TrackSynthState { draft, latency: Option<f32>, measuring: bool, message: Option<String> }>`.
      - Measure sets `measuring` and `MEASURING`, then calls `measure::spawn(doc, dest, …)`. Its `done` writes `measured(None, dest, &r)`, clears `measuring` and re-reads the latency once, if the entity is still alive.
      - A second Measure while `measuring` does nothing.
    - `pub fn show(view: &mut DocumentWindow, seq, lane: u64, window, cx)`.
      - Under the channel it runs `begin_track_synth(…, true)`, which sets the status, and shows nothing.
      - Otherwise it shows the sheet from the draft.
      - Nothing shows while another sheet is up.
- [ ] **Step 1: Write the failing tests** (`destination_sheets.rs`):
  - `the_header_menu_starts_with_the_destination_items` (README 155): a right-press on Chords' row opens "track-header-menu". Its rows are "Track Synth…", "Edit Destination…", "New MIDI Destination…", "Takes", a separator and "Colour". "Track Synth…" is enabled on Chords and disabled on Groove (Piano). Update the 10h test's lists to match.
  - `track_synth_sets_up_the_return_and_stays_open` (README 155):
    1. Track Synth… on Chords shows the sheet labelled "Track Fake Synth".
    2. Increase the stepper twice, check Stereo, and press Return. The fake has `track_synth(3, 31, 2, true, false, false)`.
    3. The sheet is still up, with the message "Fake Synth audio records the return. Measure its latency with the synth connected.", and its buttons are "Done" alone.
  - `measure_runs_off_the_ui_thread_and_shows_the_result` (port of `T/SynthSheetsTests.swift:73-93`):
    1. `set_measured(12.5, 5)`, then click Measure. Right after the click, the message is "Measuring…", Measure is disabled, and `measures()` is empty.
    2. After `run_until_parked`: `measures() == [7]`, the message is "Return latency 12.5 ms (5 of 5 notes heard).", the line reads "Return latency: 12.5 ms", and the version moved.
    3. With `set_call_error("measure_return", Model "No signal on the synth's return input")`, the message is that text.
  - `one_measure_at_a_time_per_sheet` (Review Focus 2): two clicks before `run_until_parked` give `measures() == [7]`.
  - `a_measure_still_applies_when_its_sheet_closes` (Review Focus 1): click Measure, press Esc (Cancel), then `run_until_parked`. The document's version moved, the latency is the measured value, and nothing panics.
  - `under_the_channel_track_synth_opens_no_sheet` (README 157): with the channel on, Track Synth… shows no sheet, and the status is `TRACK_SYNTH_ON_CHANNEL`.
  - `the_track_synth_sheet_keeps_its_window` (Review Focus 5): two windows on two `synth_fake()`s. Open A's sheet, activate B, then press Return in A's sheet. Only A's fake has `track_synth`.
  - `a_steady_sheet_reads_nothing`: with the sheet up, after `run_until_parked`, three `cx.refresh()` rounds leave `destination_reads()` and `calls().len()` unchanged.
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test destination_sheets --test track_menu`. Expected: FAIL.
- [ ] **Step 3: Implement.** Follow `sheets/rename_take.rs` for `show` and the sheet's own document, and `sheets/add_surface.rs` for an `Entity` holding a sheet's state. The landing notifies the window that owns the sheet, through the entity.
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui` and `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `destinations: Track Synth… and its sheet, with Measure`.

### Task 5: New MIDI Destination… and Edit Destination… in GPUI

**Shared files:** `vizdaw-gpui/src/sheets/mod.rs` (two `pub mod` lines).

**Files:**
- Create:
  - `crates/vizdaw-gpui/src/sheets/new_destination.rs`
  - `crates/vizdaw-gpui/src/sheets/edit_destination.rs`
- Modify:
  - `crates/vizdaw-gpui/src/sheets/mod.rs`
  - `crates/vizdaw-gpui/src/track_headers.rs`: the "Edit Destination…" and "New MIDI Destination…" items' `HeaderAction::{EditDestination { dest }, NewDestination { seq, lane }}`. Task 4 drew them disabled until now.
- Test: `crates/vizdaw-gpui/tests/destination_sheets.rs`

**Interfaces:**
- Consumes: Task 3 (`NewDestinationDraft`, `begin_new_destination`, `can_add`, `commit_new_destination`, `EditDestinationDraft`, `begin_edit_destination`, `commit_edit`, `measured`), Task 2 (`measure::spawn`), `CoreCalls::midi_destination_ports`, Task 4's sheet patterns.
- Produces:
  - **Both sheets' `show(view, …)`** (Ruling 5):
    - Under the channel it sets the status (`*_ON_CHANNEL`) and reads nothing.
    - Otherwise it reads the ports once on the background executor. When the read lands, the sheet shows on that same window, if the window is still open and no other sheet is up.
  - **`sheets/new_destination.rs`** (`S/SynthSheetViews.swift:83-124`):
    - The title "New MIDI Destination".
    - The fields: a `TextInput` "Name"; the picker "MIDI port", or the text "No MIDI destination is connected." with no ports; and the stepper "Channel <n>", 1–16.
    - The message, in the error colour token.
    - "Cancel" (Cancel) and "Add" (Default, disabled unless `can_add`).
    - Add's press runs `commit_new_destination` on the sheet's own document. It returns true on `Ok`, and false on `Err` with the message kept.
  - **`sheets/edit_destination.rs`** (`S/SynthSheetViews.swift:129-193`):
    - The title is the draft's `title`.
    - The fields:
      - the `TextInput` "Name" (a11y "Destination name");
      - the picker "MIDI port" over `port_choices()`, titled by `port_title()` (a11y "MIDI port");
      - the picker "Channel", 1–16 (a11y "MIDI channel");
      - the `TextInput` "Return latency (ms)".
    - A body button "Measure", with the help of Task 4, disabled while measuring, and the message.
    - "Cancel" (Cancel) and "Done" (Default, Ruling 7). Done runs `commit_edit` and closes on `Ok`. On `Err` it keeps the sheet and shows the message.
    - Measure's landing runs `measured(Some(&mut draft), dest, &r)` and sets the latency field's text.
- [ ] **Step 1: Write the failing tests:**
  - `the_destination_items_are_wired`: on Chords, "Edit Destination…" and "New MIDI Destination…" are enabled; on Groove (Piano), "Edit Destination…" is disabled and "New MIDI Destination…" enabled.
  - `new_destination_adds_it_and_points_the_track_at_it` (README 156):
    1. New MIDI Destination… on Chords. After `run_until_parked`, the sheet "New MIDI Destination" shows "Fake Synth" in Name and in MIDI port.
    2. Pick "Second Port", increase Channel once, type "Sub", press Return. `added_destinations()` gains `("Sub", "Second Port", 1)`, and `edits()` ends with `SetDest { seq: 3, lane: 31, dest: <new id> }`.
  - `with_no_port_add_is_disabled` (README 156): with `set_midi_destinations(vec![])`, the sheet shows "No MIDI destination is connected.", Add is disabled, and Return sends nothing.
  - `the_destination_editor_commits_and_measures` (README 379; the Measure half of `T/SynthSheetsTests.swift:211-251`):
    1. Edit Destination… on Chords shows the sheet titled "Fake Synth", with latency "12".
    2. Type "abc" and press Return: the sheet stays with "The return latency is 0 to 500 ms." and nothing is sent.
    3. Type "12.5" and Return: `return_latencies() == [(7, 12.5)]`, `edited_destinations()` is empty, and the sheet closes.
    4. Reopen and click Measure with `set_measured(14.5, 5)`. After `run_until_parked`, the field reads "14.5".
  - `the_destination_editor_edits_the_name_port_and_channel` (README 460): rename to "Synth B", pick "Second Port", pick channel 10, Done. The fake has `(7, "Synth B", "Second Port", 9)` once.
  - `an_offline_port_stays_a_choice`: with the fake's port list lacking "Fake Synth", the picker offers "Fake Synth (offline)".
  - `under_the_channel_the_destination_sheets_open_nothing` (README 157): each item sets its status text, shows no sheet, and makes no port read (`destination_port_reads() == 0`).
  - `the_destination_sheets_keep_their_window` (Review Focus 5): two windows, with B activated after each sheet opens on A. A's Add and A's Done each reach A's fake only.
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test destination_sheets`. Expected: FAIL.
- [ ] **Step 3: Implement.** The port read follows the input picker's background read (`lane_inputs.rs` `SourceRead`). A read that lands after its window closed is dropped.
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui` and `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `destinations: New MIDI Destination and the destination editor`.

### Task 6: The e2e

**Shared files:** `crates/vizctl/tests/e2e_gpui.rs`. Append the two tests at its end, below `gpui_track_routing_and_make_mine_over_the_channel`, and add no helper above them. A new helper goes at the very end. The harness is one file with no shared module, so a second test file would copy every helper.

**Files:**
- Modify: `crates/vizctl/tests/e2e_gpui.rs`. Reuse these helpers:
  - `App::start_with`, `lane_named` 3471, `wait_for_record` 3455, `wait_for_undo` 919, `wait_for_editor`
  - `find_role` 4427, `labelled_like` 157, `window_numbers` 227, `wait_for_tick` 527
- Test: the same file.

**Interfaces:**
- Consumes: Tasks 1–5.
- [ ] **Step 1: Write the two e2e tests.** Each is `#[ignore = "needs a window server and VIZDAW_E2E_APP"]`, with a temp home.
  - `gpui_tracks_the_fake_synth`: port Swift's `tracks_the_fake_synth` (`e2e.rs:1207-1352`) step for step, with every assertion. That covers:
    - the fixture, with Part armed;
    - step 140: `lane.track_synth` channel 3, undo "Track Synth", the return track's `input`, and Part disarmed;
    - step 141: Measure gives `return_latency_ms` within 0.25 of 25 and `onsets` 5. `dest` 999 999 is `invalid_params`;
    - step 142: one Replace pass, Save, and the three clicks within 48 frames of their notes in the saved CAF.

    Then add: `window_numbers` is unchanged at the end.
  - `gpui_destinations_over_the_channel`: new; Swift spread these over its model tests (Ruling 15). Start with `App::start_with(home, false, &[("VIZDAW_FAKE_SYNTH", "25")])`. The fixture is built as `gpui_track_routing_and_make_mine_over_the_channel`'s:
    - "Synth" (`builtin:synth`) and "Fake Synth" (port "Fake Synth");
    - "Keys" on Synth;
    - "Part" on Fake Synth.

    Steps:
    1. **Add and edit.**
       - `destination.add_midi {name: " Second ", port: "Fake Synth", channel: 2}` answers undo "Add Destination", and `state.get document`'s destinations gain "Second".
       - `port: "Nowhere"` is `failed`.
       - `destination.edit_midi {dest: <Second>, name: "Third", port: "Fake Synth", channel: 3}` answers undo "Edit Destination", and the destination's name becomes "Third".
       - `channel: 17` is `invalid_params`.
    2. **Latency.**
       - `destination.set_return_latency {dest: <Fake Synth>, ms: "6.5"}` gives `return_latency_ms` 6.5, with undo "Set Return Latency".
       - `ms: "501"` and `dest: <Synth>` are `invalid_params`.
    3. **Sound.**
       - `destination.set_sound {dest: <Synth>, sound: "drums"}` answers status "Drums", and the destination's `sound` is "drums".
       - On Fake Synth it is `failed` "Only a Built-in Synth has these sounds.".
    4. **The header under the channel** (README 157). Right-click Part's row (`labelled_like(nodes, "MIDI track, Part")`). Inside "track-header-menu":
       - click the `menuitem` "Track Synth…": no sheet shows (`window_numbers` unchanged), and `wait_for_editor` sees the status "Track Synth opens a sheet: use lane.track_synth over the control channel.";
       - the same for "New MIDI Destination…" with its status.
    5. **Measure, queued.** `destination.measure_return {dest: <Fake Synth>}` with no track recording its return is `failed` with "Track Synth first".
    6. `window_numbers` is unchanged at the end.
- [ ] **Step 2: Run** each e2e on the Mac (the Global Constraints command, under the 2400-second alarm). Expected: PASS. When a step fails for an app reason, fix the app with a test that fails first, not the e2e.
- [ ] **Step 3: Commit** `e2e: tracks the fake synth, and the Destination commands`.

### Task 7: The checklist, manual checks and backlog

**Shared files:** all three docs. Edit only the rows and lines named.

**Files:**
- Modify:
  - `docs/superpowers/specs/2026-11-22-parity-checklist.md`
  - `docs/testing/manual-checks.md`
  - `docs/feature-backlog.md`

- [ ] **Step 1: Checklist** (Mac cells only; the Linux cells are the controller's post-CI tick):
  - **Destination rows** (:334-340). Each Mac cell reads "S10i (`<test>`)":
    - `set_return_latency`, `set_sound`, `add_midi` and `edit_midi`: `destination_commands` and `gpui_destinations_over_the_channel`;
    - `measure_return`: `control_measure`, `destination_sheets` and `gpui_tracks_the_fake_synth`;
    - `set_midi_mix`: "S6b (`midi_strips.rs` `set_midi_mix_*`, `gpui_midi_mix_reaches_state_get`)" (Ruling 13).
  - **`lane.track_synth`** (:216): replace its "the header menu's Track Synth… sheet: later slice" with "the sheet: S10i (`destination_sheets`)".
  - **Sheets** (:423-425): "S10i (`destination_sheets`; on screen: M34)".
  - **e2e** `tracks_the_fake_synth` (:550): "S10i (`gpui_tracks_the_fake_synth`)".
  - **README headings:**
    - "Synth tracking (plan 5c-2)": "S10h, S10i (140–142 by e2e; the sheets: `destination_sheets`; 143 by hand: M34)".
    - "Record UI and monitoring (plans 5d-1 and 5d-2)": "S10i (155–157 only; the rest: later)".
    - "Small fixes on `next` (after the beta)": "S10i (460 only: `the_destination_editor_edits_the_name_port_and_channel`; the rest: later)".
  - README 379 sits under no heading of its own, so add no row; M34 covers it.
- [ ] **Step 2: Manual checks.** The numbers are M34 and L40.
  - **M34 (Mac)**, README 141's hardware half, 143, 155–157, 379 and 460, in the GPUI app:
    - Track Synth… on a track that plays a hardware synth, with its return cabled: set up, Measure, listen; the window stays responsive while it measures.
    - New MIDI Destination… with a real port, then Track Synth… is enabled on it.
    - Edit Destination…: a typed latency, Measure, a rename, a port and a channel, each with ⌘Z.
    - Each sheet in each of the six themes.
  - **L40 (Linux, XWayland):**
    - the three sheets draw with the system font and take Return and Esc;
    - the steppers, checkboxes and pickers work with the mouse;
    - New MIDI Destination… shows "No MIDI destination is connected." until H3;
    - Track Synth… and Measure with `VIZDAW_AUDIO=offline VIZDAW_FAKE_SYNTH=25` show the measured latency.
- [ ] **Step 3: Backlog:**
  - Strike the row "The track header menu's Track Synth…, Edit Destination… and New MIDI Destination… in GPUI" as done (S10i).
  - Add the row "`state.get document` destinations lack `port` and `channel`" (Ruling 14).
  - Add a "GPUI slice 10i: review leftovers" row for the minors found in review.
- [ ] **Step 4: Fill the Outcome** section of this plan (tasks, commit range, controller rulings), as 10h's.
- [ ] **Step 5: Commit** `docs: slice 10i checklist, manual checks and backlog`.

## Rulings made while planning

1. **The slice is the Destination section, the three header items with their sheets, Measure, and `tracks_the_fake_synth`.**
   - `destination.set_midi_mix` was built in slice 6b and `destination.set_mpe` in 10h; their rows are ticked from existing tests.
   - The strip's MIDI FX section stays in the backlog (10h Ruling 1).
2. **The Swift source for this section is the last Swift on `next`, not the baseline tag.** `destination.edit_midi` and the editor's name, port and channel (small-fixes Task 4, `5c832a0a`) landed after `swift-parity-baseline`. The registry and core already carry them. Every other file cited is unchanged since the tag.
3. **Under the control channel the three header items open no sheet and set Swift's status line** (`M/SynthSheets.swift:110-116`; plan 5d-2 Ruling 8; README 157). This differs from 10h Ruling 6, where the routing pickers open under the channel. A picker is a menu the e2e drives; these are sheets, and `sheet_host` already refuses every sheet under the channel.
4. **The channel's Measure answers when it ends.**
   - The pump takes `command.run destination.measure_return` before `handle`. It extends the call by 15 s, never runs a call whose client left, and runs Measure on the background executor. Other calls keep answering (plan 5d-2 Ruling 6).
   - Reached any other way (a key bound in Settings › Keys), it answers "There is no command destination.measure_return.", as 10h's key-only commands do.
5. **The two port sheets read the MIDI ports off the UI thread, and show when the read lands.** (owner confirmed 2026-12-01) Swift read them on the main thread as the sheet opened. A CoreMIDI listing can stall, which is why the input picker's sources moved off the main thread. Cost if wrong: the sheet appears a moment after the click, where Swift's appeared at once.
6. **A sheet reads the session at four moments only:** when it opens, at its own commit, when its Measure lands, and when the port read lands. Swift's SwiftUI re-read the return latency at every render. Cost if wrong: a latency changed by the channel while the Track Synth sheet is open shows only after the next Measure or reopen.
7. **Return in the destination editor is Done.** (owner confirmed 2026-12-01)
   - In Swift, Return in a field committed and kept the sheet, and only Done closed it (`S/SynthSheetViews.swift:177-185`). `sheet_host` presses the default button on Return, and `TextInput` has no submit of its own.
   - Here Return commits and closes on success. A refused value keeps the sheet with its message.
   - The other option is a plain Done with Return doing nothing. Cost if wrong: typing a latency then pressing Return to stay for Measure closes the sheet.
8. **Track Synth's return input runs 1 to the device's known channel count, else 256, less one with Stereo** (`S/DocumentView.swift:88`, `S/SynthSheetViews.swift:26-28`). It is read once, when the sheet opens.
9. **New MIDI Destination is two undo steps**, "Add Destination" then the track's destination edit (plan 5d-2 Ruling 7). A new destination that cannot be found again is said in the status line (`M/SynthSheets.swift:228-233`).
10. **The header's three items read the `DestRow`s the menu holds** (the mixer model's, as Colour ▸ does). With no mixer model, Track Synth… and Edit Destination… are disabled. New MIDI Destination… is always enabled.
11. **A Measure's step is applied when it ends, whoever waits**, and the session's `Arc` is released on the UI thread (`M/MeasureJob.swift:19-50`; plan 5d-2 Task 8 reviews M1 and M2).
12. **`destination.set_sound` on the channel ports `runSetSound`**, with its parameter checks, before any call. It answers the sound's title, and never opens the Built-in Synth window.
13. **`destination.set_midi_mix` needs no code:** it is in `MIXER_COMMANDS` since slice 6b, with `midi_strips.rs` and `gpui_midi_mix_reaches_state_get`.
14. **The core is not changed.** Every call, `MeasureRow` and `ControlResult::Measured` exist (Architecture). `state.get document`'s destinations show `name` and `return_latency_ms` but not `port` or `channel`. So the e2e proves `destination.edit_midi` by the name and the undo label, and the app tests prove the port and channel. Adding them to the state JSON would be a core change, and is backlogged.
15. **`gpui_destinations_over_the_channel` is new.** Swift covered `set_return_latency`, `add_midi`, `edit_midi` and `set_sound` in its model tests, and README 157 by hand.

## Controller decisions

- Ruling 5: the port sheets show when the off-thread port read lands. Confirm, or read on the UI thread as Swift did.
- Ruling 7: Return is Done in the destination editor. Confirm, or ask for a plain Done.

## Outcome (2026-12-01)

Seven tasks, 6 commits after the plan's base (014b5e0b..168eb496, then this docs commit), each task reviewed; every review clean. Controller rulings, with their cost if wrong:

1. Plan Rulings 1-15 stand as written; Rulings 5 and 7 were confirmed by the owner on 2026-12-01.
2. Task 1: the Destination commands are in `destination_commands.rs`; the edit and add validation is a near-duplicate and `destination.set_sound` ignores a failed `snapshot()` after success, both parked in the backlog. Cost if wrong: two copies to keep in step.
3. Task 2: Measure runs on the background executor and the channel answers when it ends; the panic path is untested and parked. Cost if wrong: a panicking Measure is unproven.
4. Task 3: the sheets' model carries the Swift strings byte for byte; two doc citations in `destination_sheets.rs` were corrected, and Add stays disabled while `!can_add`. Cost if wrong: none.
5. Task 4: Track Synth… applies the Measure snapshot once, on spawn; a sheet reopened mid-Measure, or two sheets measuring at once, shows a stale latency (backlog). Cost if wrong: a stale number until the next read.
6. Task 5: the `press` bodies in `new_destination.rs` and `edit_destination.rs` are near-duplicates, ruled Important but not fixed (no crash or data loss; owner review-pace rule); a shared `commit_and_report` is in the backlog. The 16-item channel overlay may clip below about 460 px (backlog). Cost if wrong: two copies to keep in step.
7. Task 6: both e2e tests pass on the Mac with no app fixes; `wait_for_editor` ignores its `what` (pre-existing helper). Cost if wrong: a weak failure message.
8. Task 7: `state.get document` destinations lack `port` and `channel` (Ruling 14), so the backlog gained a row; M34 and L40 hold the by-hand checks. The checklist's Linux cells wait for CI. Cost if wrong: none.
