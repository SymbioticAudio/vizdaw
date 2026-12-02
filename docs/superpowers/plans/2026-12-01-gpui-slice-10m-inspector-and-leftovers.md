# 27.1.0 Slice 10m: The Inspector and the Parity Leftovers Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The GPUI app gets Swift's left-pane Inspector, and the parity audit's "Leftovers" rows are closed or ticked. Close Detail Editor closes a torn-off editor window, and the Linux notes tell users how to keep Alt-drag.
- **Inspector** (audit NEW gap; README 203, 204, 232, 266):
  - The left pane's Inspector view, and the Channel Strip view when the focused track has no strip, list the followed track: Name, Plays, Input, Monitor, Takes and Armed.
  - With one audio region selected they also list Region, Gain, Fade In (or Crossfade) and Fade Out, with fades in ms at the file's rate (`M/PaneContent.swift:62-189`).
  - The Region name can be typed. Return renames it as one "Rename Region" step, Esc puts it back, and a blank name clears it (`M/DocumentModel.swift:656-705`, `S/PaneViews.swift:138-189`).
  - "Plays" names the track's destination, which is README 203's "naming that destination".
- **References** (audit Leftovers, plan 4a steps 29–31):
  - Sequence › Make Reference from Selection (⌥⌘R) and Back to Parent Sequence (⌘[).
  - A double-click on a reference block opens its sequence, and the bar's "◀ <parent>" button goes back.
  - The block menu gains the reference items (Open Sequence, Parameters…, Make Private Copy, Flatten, Re-point To ▸), and an events block gains Make Reference.
  - Parameters… opens the Reference sheet (`M/EditorModel+References.swift`, `S/ReferenceSheet.swift`, `E/ArrangementView.swift:471-476,566-598`, `S/AppCommands.swift:255-264`, `S/ArrangementPane.swift:58-63`).
- **MIDI FX section** (audit Leftovers, plan 5g-1b step 245):
  - Instrument, Built-in Synth and MIDI strips show "MIDI FX": one slot per effect with its bypass dot, then "+" while the chain holds fewer than 8.
  - "+" pops up the five effects. A click on a slot shows its settings popover's top row (the title, Bypass and Remove) (`S/StripMidiFx.swift`, `M/InputFxModel.swift`, `S/InputFxSettings.swift:34-60`, `S/MixerView.swift:395-408`).
- **Write-pass hold** (audit Leftovers, plan 7d step 226): the shuttle is already ported (`vizdaw-app/src/transport.rs` `Shuttle`). An e2e proves on the real core that a held ⏩ key while a strip writes lands one "Write Automation" step and switches the strip to its After Write mode once.
- **Close Detail Editor in a torn-off window** closes that window, as ⌘W does (owner ruling 2026-12-01, M30).
- **Alt-drag on Linux** keeps Alt. The README's Linux line and manual check L34 tell users to move the window manager's drag key to Super (owner ruling; docs only).

**Architecture:**
- **Swift's models are ported as they were**, one file per responsibility, as earlier slices did:
  - `M/PaneContent.swift:110-189` (`EditedRegion` is already ported in `audio_editor/model.rs`; `InspectorRow`, `Inspector.rows`) and `M/DocumentModel.swift:76-79,656-705` (the region name draft) → `vizdaw-app/src/inspector.rs` (new).
  - `M/EditorModel+References.swift`, `M/EditorModel.swift:428-452` (the navigation trail) and `M/ControlCommands.swift:674-683` (the two Sequence commands) → `vizdaw-app/src/references.rs` (new).
  - `M/InputFxModel.swift` (the strip section's half) and `M/MixerModel.swift:235-276` (`showsMidiFx`, `midiFxLane`) → `vizdaw-app/src/input_fx.rs` (new) and `mixer/midi_fx.rs` (new). `M/MidiStrip.swift:220-225` (`midiFxKey`) also goes into `mixer/midi_fx.rs`.
- **App (`vizdaw-app`).**
  - `document.rs`: four new fields: `region_name_draft`, `navigation`, `reference_draft` and `input_fx`. `select` and the snapshot's sequence fallback (`:385`) call `self.input_fx.close()` when the shown sequence changes (`T/InputFxModelTests.swift:149-158`).
  - `commands.rs` (shared): one `SEQUENCE_COMMANDS` dispatch line in `run_in` and one in `enabled`. Close Detail Editor's enabled rule widens (Task 8).
  - `mixer/layout.rs`: `RowHeights::midi_fx(n)`. `rows_of` and `midi_rows` take the section's slot count.
- **GPUI (`vizdaw-gpui`).**
  - `inspector_pane.rs` (new): the rows grid and the Region name box with its field. `panes::content` and `channel_strip_pane` draw it in place of the note.
  - `arrangement.rs`: the block menu's reference items, the double-click, and the "◀" bar button.
  - `sheets/reference.rs` (new): the Reference sheet.
  - `menus.rs` (shared): the Sequence menu between Modify and Track, and `routed` gains `SEQUENCE_COMMANDS`.
  - `midi_fx.rs` (new): the section, the "+" menu and the settings popover. `mixer_view.rs` and `midi_strip.rs` each call it.
  - `shell.rs` and `control.rs` (shared): Close Detail Editor from an editor window closes that window (Task 8).
- **The core is not changed.** Every call exists:
  - `EditCommand::Audio { edit: AudioEdit::SetName }` (`core-ffi/src/edit.rs:819`; undo "Rename Region", `core-model/src/command/audio.rs:161`);
  - `EditCommand::Reference { edit: ReferenceEdit::* }` (`core-ffi/src/edit.rs:274-330`; the undo names are at `core-model/src/command/reference.rs:90-95`);
  - `LaneEdit::SetInputFx` (undo "Set Input Effects", `core-model/src/command/lane.rs:254`);
  - `transport_key_step` and `transport_hold_end` (already wired).

**Tech Stack:** Rust 2024; GPUI at the slice 1 pin. Also `core-ffi`, `core-control` and `vizctl`. No new dependency.

**Spec:** the parity audit `/Users/lattawb/workspace/vizdaw-next/.superpowers/parity-audit-2026-12-01.md`. It is git-ignored, so read it by that absolute path. This slice implements its NEW row "Region and destination Inspector pane" and every "Leftovers" verdict except `automation.write`.
- Parity rows in `docs/superpowers/specs/2026-11-22-parity-checklist.md`:
  - `editors.close_detail` (:81), `sequence.make_reference` and `sequence.back` (:109-110), `lane.set_input_fx` (:214);
  - the sheet "Reference (`ReferenceSheet`)" (:416);
  - the README headings "Editors (plan 4a)" (:502), "Keys and step entry (plan 4f)" (:508), "Window, main views and panes (plan 7a)" (:520), "Clean-up (plan 7d)" (:523), "MIDI input effects (plan 5g-1)" (:525), "MIDI strips (plan 5g-1b)" (:526) and "MIDI files (plan 6a)" (:528).
- Earlier rulings that hold:
  - slice 10h Ruling 1 (the MIDI FX section waited for a later slice) and Ruling 10 (the block menu's reference items waited);
  - slice 10e Ruling 10 (an editor window's ⌘W closes only that window), Outcome 5 (no pane leaks) and Outcome 6 (no per-frame writes);
  - slice 10c Ruling 11 (Alt-press drag on Linux, now answered by the owner);
  - slice 10i Ruling 3 (sheets open nothing under the control channel).
- Swift sources, all at tag `swift-parity-baseline`. Read them with `git show "swift-parity-baseline:<path>"`, quoted (zsh reads `:a` as a history modifier).
  - `S/` = `app/Sources/VizDAW/`, `M/` = `app/Sources/VizDAWAppModel/`, `E/` = `app/Sources/VizDAWEditors/`, `T/` = `app/Tests/VizDAWAppModelTests/`.
  - **Inspector:**
    - `M/PaneContent.swift:58-89` (`editedRegion`, `inspectorRows`), `:91-95` (`fileRate`) and `:123-189` (`InspectorRow`, `Inspector`: `emptyMessage` `:141`, the rows `:150-176`, `crossfadeText` `:180-183`, `fadeText` `:185-188`);
    - `M/DocumentModel.swift:76-79` (`regionNameDraft`) and `:656-705` (`renameRegion`, `regionNameText`, `editRegionName`, `cancelRegionName`, `commitRegionName`, `regionExists`, `regionSelectionChanged`);
    - `S/PaneViews.swift:120-124` (the strip view's inspector case) and `:136-189` (`InspectorPane`: the grid `:150-170`, the field `:176-189`, its placeholder `:180`, its label "Region name" `:187`).
  - **Inspector tests:** `T/LeftPaneTests.swift:6-50` (fixtures), `:97-173` and `:213-227`; `T/ProjectSettingsModelTests.swift:71-143`.
  - **References:**
    - `M/EditorModel+References.swift` (all: `ReferenceDraft` `:3-34`, the workflow `:36-86`, the status `:43`);
    - `M/EditorModel.swift:428-452` (`openReference`, `back`, `openSequence`, `push`, `pop`, `resetNavigation`);
    - `S/ReferenceSheet.swift` (all: the strings `:17-32`, width 340 `:36`);
    - `S/AppCommands.swift:255-264` (the Sequence menu);
    - `S/ArrangementPane.swift:58-63` (the "◀" button and its help);
    - `E/ArrangementView.swift:471-476` (the double-click) and `:566-598` (`blockMenu`);
    - `M/ControlCommands.swift:674-683` (the two commands and their refusals).
  - **Reference tests:** `T/ReferenceWorkflowTests.swift` (all) and `T/NavigationTests.swift:16-25`.
  - **MIDI FX:**
    - `M/InputFxModel.swift`: the names `:5-8`, `open`/`close` `:34-47`, `SettingsSlot` `:52-65`, `sectionOnChannel` `:67-68`, `chain(of:)` `:72-74`, `clickEmpty` `:86-93`, `clickSlot` `:98-109`, `showsSettings` `:111-113`, `closeSettings` `:117-120`, `toggleBypass` `:124-128`, `chain` `:157-161`, `showsSection` `:165-170`, `isLit` `:173-175`, `defaultKind` `:178-187`, `title` `:190-198`, `quantizeGrids` `:203-209`, `modeTitle` `:220-230`, `summary` `:233-253`, `add` `:257-271`, `remove` `:274-281`, `setBypass` `:299-304`, `send` `:345-348`;
    - `M/MixerModel.swift:235-276` (`showsMidiFx`, `midiFxLane`, `midiLane`, `playingLane`) and `M/MidiStrip.swift:220-225` (`midiFxKey`);
    - `S/StripMidiFx.swift` (all), `S/InputFxSettings.swift:34-60` (the popover's top row), `S/MixerView.swift:395-408` (`MidiFxMenu`);
    - `S/ChannelStrip.swift:177-183` and `S/MidiStripCells.swift:44-48` (where the section goes, with each one's empty help).
  - **MIDI FX tests:** `T/MidiFxSectionTests.swift:47-117` and `:119-142,152-155` (the click halves; the drag and draft halves are Not in this slice); `T/InputFxModelTests.swift:29-50` (the add, remove and bypass halves), `:90-158`.
  - **Close Detail Editor:** `S/AppCommands.swift:215-216`.
  - **Write hold:** `M/TransportShuttle.swift:126-157` (`keyStep`, `keyUp`).
  - **The README**, `app/README.md` at the tag: 29–31 (:308-321), 203–204 (:1950-1966), 226 (:2210-2229), 232 (:2272-2276), 245 (:2364-2373) and 266 (:2477-2479).
  - Every string below is copied from those files. Cite the file:line next to each constant.

## Global Constraints

- **Rules from slices 7a–10k that still apply:**
  - The Swift app is retired: match its behaviour, but don't keep compatibility with it.
  - Use Swift's exact strings, citing file:line. This includes:
    - the hyphen-minus in the Inspector's Gain ("-3.5 dB", `String(format: "%.1f dB")`, `M/PaneContent.swift:169`), while the MIDI FX summaries use U+2212 ("−5", `M/InputFxModel.swift:212`);
    - U+2026 in "Parameters…" (`E/ArrangementView.swift:574`);
    - U+25C0 in "◀ Song" (`S/ArrangementPane.swift:61`);
    - U+00B7 in "Up 1/16 · 1 oct · 50%" (`M/InputFxModel.swift:241`);
    - U+00D7 and U+2013 in the Velocity summary (`:246-247`).
  - The UI says "track", never "lane".
  - GPUI tests press `secondary-` keys.
  - Linux CI runs the GPUI tests and the e2e on the offline backend, and every 10m test must pass there.
- **No brand names.** No vendor, DAW or brand names in repo or UI text: Opcode, Logic, Apple beyond platform facts, Midas, Soundcraft, NI/Native Instruments, Microsoft, Ableton, Steinberg/Cubase, ROLI. Licence notices are exempt. Test fixtures name an external destination "Rack" or "Fake Synth", never a hardware synth's brand (backlog "Test fixtures that name a hardware synth"). Docs name no desktop environment.
- **Linux.** The app runs on macOS and Linux. Each macOS-specific part has a Linux behaviour here:
  - ⌥⌘R and ⌘[ are Alt+Ctrl+R and Ctrl+[ through the keymap's `secondary`, as every other menu key.
  - The Sequence menu is in the in-window menu bar.
  - The MIDI FX "+" menu and the settings popover are in-window GPUI elements (deferred and anchored, as the block menu is). They are not OS menus, so they behave the same under X11, XWayland and Wayland.
  - Close Detail Editor closes the torn-off window on both platforms. On Linux the editor windows are free windows (memory: plug-in and editor windows rule, 2026-11-24).
  - Alt-drag: owner ruling, Task 10.
- **Every cargo command runs under a process-group alarm**, with `~/.cargo/bin` on PATH (`export PATH="$HOME/.cargo/bin:$PATH"`). macOS has no `timeout`. Wrap every `cargo` call, including `fmt` and `clippy`, like this:
  ```
  CARGO_BUILD_JOBS=4 perl -e '$t=shift;$p=fork;if(!$p){setpgrp(0,0);exec @ARGV}$SIG{ALRM}=sub{kill 9,-$p;exit 142};alarm $t;waitpid($p,0);exit($?>>8)' 1500 cargo test -p vizdaw-app
  ```
  - The first number is seconds. Use 1500 for a crate's tests or clippy, and 2400 for the e2e build plus run.
  - Exit 142 means it timed out. Treat that as a hang to diagnose, never as a pass, and never rerun it longer to get past it.
  - Leave nothing running. Never kill a process you did not start.
- **Before every commit**, run each of these under the alarm, in order:
  - `cargo fmt --all -- --check`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - the tests the task names

  CI stops at Format. Each task leaves the whole tree green. No task leaves a red test for a later one.
- **Running the e2e on the Mac:** `cargo build -p vizdaw-gpui -p vizdaw-scan`, then `VIZDAW_E2E_APP=target/debug/vizdaw-gpui VIZDAW_AUDIO=offline cargo test -p vizctl --test e2e_gpui -- --ignored --exact <name>`. Both run under the alarm.
  - Every new e2e must pass on Linux CI's offline backend.
  - The Linux CI window is 1152×720, and the arrangement bar needs about 780 pt (backlog "Arrangement bar at narrow widths"). So no e2e clicks a bar button: Back is `sequence.back`, and the Blocks menu is not used.
- **Disk:** `target/debug` fills the disk. When `df -h .` shows less than 20 GB free, run `cargo clean -p vizdaw-gpui -p vizdaw-app` before building.
- **Safety:**
  - Never launch the app against the real home directory: tests use `temp_home()`.
  - No GUI or computer-use tools.
  - Never commit `.DS_Store`, `.superpowers/`, generated FFI files, `target/` or brand assets.
- **Commit trailers:**
  ```
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01QPzFTS3DgR5v1Njo5p5jh7
  ```
- **Seams:** no app or GPUI unit test opens a real session.
  - Edits are read through `FakeSession::edits()`, and refusals are scripted with `set_edit_error`.
  - Selections are set with `DocumentModel::set_selection` on the fake, which keeps them.
  - The project rate is set with `set_project_info`, and its absence with `refuse_next("project_info", …)` then `refresh_project_info()`.
- **No pane leaks (10e Outcome 5).** A Region name typed, a Sequence menu item, a block menu item, a MIDI FX click and Close Detail Editor each act on the document of the window they are in. Tasks 2, 4, 7 and 8 each test this against a second document.
- **No per-frame writes and no per-frame session reads (10e Outcome 6).**
  - Render and prepaint only read: `inspector_rows`, `edited_region`, `blocks` and `media_rows` are the cached reads the audio editor already draws from.
  - The Region name field and its subscriptions are made on the click that begins editing, never in render, as the track header's rename (`shell.rs` `begin_rename`).
  - A per-frame `cx.notify()` or `cx.defer` that always fires is a bug, even when the test does not hang.
- **Programmatic calls open nothing.**
  - Under the control channel (`control::channel_on`), "+" and a slot click open no menu and no popover and set the status line (`M/InputFxModel.swift:86-109`).
  - The Reference sheet opens nothing under the channel and sets "Parameters opens a sheet: use the block menu by hand." (Ruling 6).
  - The bypass dot, the block menu items and the Region name field work under the channel.
- **The look:** theme tokens only.
  - The Inspector's labels use `colors::dim()` and its values `colors::text()`, at `text_xs`, as the Markers view.
  - The MIDI FX section takes the inserts' chrome: the heading, `StripAddFace`'s "+" and the slot face.
  - The Reference sheet takes `track_synth.rs`'s steppers and toggles.
  - `no_source_file_keeps_a_colour_literal` stays green.
- **Shared files.** Parallel slice 10l (Co-Producer) is built at the same time and adds a `did_turn_off` field to `commands::Ran`. Expect to merge after it. Keep edits to these files small and additive, and touch nothing else in them:
  - `crates/vizdaw-app/src/commands.rs`: the `SEQUENCE_COMMANDS` dispatch in `run_in`, its arm in `enabled`, and the `editors.close_detail` enabled rule and comment (Task 8). **`Ran` gains no field in 10m.**
  - `crates/vizdaw-gpui/src/menus.rs`: the Sequence menu and one `routed` term.
  - `crates/vizdaw-gpui/src/control.rs`: one `run_command` arm (Task 8).
  - `crates/vizdaw-gpui/src/shell.rs`: one early return in `run_command` (Task 8) and the inspector's field state on `DocumentWindow` (Task 2).
  - `crates/vizctl/tests/e2e_gpui.rs`: the new tests, appended at the end with their helpers.
  - the parity checklist, `docs/testing/manual-checks.md` (M30, L34, M38 and L44 only), `docs/feature-backlog.md` (append, and the rows Task 10 names) and `README.md` (the one Linux line).
- **Review pace (the owner's rule):** keep scope tight. Reviewers fix only crashes, data loss and wrong overwrites. Every other edge case goes to a `docs/feature-backlog.md` row, not a new task.

## Review Focus

1. **A Region name draft never lands on the wrong region (a wrong overwrite).**
   - A draft belongs to the region it was typed for.
   - When the selection changes, the draft commits to that region, never to the newly selected one.
   - A draft for a region deleted meanwhile (an Undo) is dropped quietly: no edit, no alert.

   Tests: `a_draft_commits_to_its_own_region_when_the_selection_changes` and `a_draft_for_a_deleted_region_is_dropped` (Task 1), and `selecting_another_region_commits_the_typed_name_to_the_first` (Task 2).
2. **Back never shows a sequence that is gone.** Make Reference, open the new reference, then Undo removes that sequence. Back skips parents that no longer exist, does nothing when none is left, and the "◀" button hides with the trail.

   Tests: `back_skips_a_parent_that_is_gone` (Task 3) and `the_back_button_names_the_parent_and_hides_with_the_trail` (Task 4).
3. **Close Detail Editor from an editor window closes that window only.** The pane's detail, the document, other editor windows and another document's windows stay. From the document window it still closes the pane's detail.

   Tests: `close_detail_in_an_editor_window_closes_that_window` and `close_detail_from_the_document_window_still_closes_the_pane` (Task 8), and `gpui_close_detail_closes_an_editor_window` (Task 9).
4. **MIDI FX edits the right track's chain.**
   - The section edits the track `midi_fx_lane` names: in the left pane the focused track, elsewhere the armed one, else the first.
   - A bypass or Remove from one strip never edits another track's chain.
   - A ninth effect and a second Input Quantize are refused with the status line.

   Tests: `a_strip_two_tracks_share_edits_the_armed_one_in_the_mix_view`, `the_left_pane_edits_the_focused_track` and `the_chain_is_bounded` (Task 6), and `a_bypass_in_the_left_pane_edits_the_focused_track` (Task 7).
5. **The Inspector shows region rows only for one audio region.** A note, a reference or two events show the track rows only. Fades show at the file's rate, the project's rate when the media row is missing or has no rate, and frames with neither. A crossfade replaces the Fade In row.

   Tests: the `T/LeftPaneTests.swift` ports (Task 1).

---

### Task 1: The Inspector's rows and the Region name draft in the app

**Files:**
- Create: `crates/vizdaw-app/src/inspector.rs`
- Modify:
  - `crates/vizdaw-app/src/lib.rs`: `pub mod inspector`.
  - `crates/vizdaw-app/src/document.rs`: `DocumentModel` gains `pub(crate) region_name_draft: Option<crate::inspector::RegionNameDraft>` (default `None`).
- Test: `crates/vizdaw-app/tests/inspector.rs` (new)

**Interfaces:**
- Consumes:
  - `DocumentModel::{edited_region, focus_lanes, media_rows, project_info, selected_seq, lanes, lane_events_read, edit}`;
  - `LaneInputs::{title_of, monitor_label}`;
  - `audio_editor::handles::FADE_SHAPES` (the fade shapes' titles, as `RegionCommands.fadeShapes`).
- Produces (`inspector.rs`):
  - `pub const EMPTY_MESSAGE: &str = "Select a track or a region.";` (`M/PaneContent.swift:141`)
  - `pub const REGION_NAME_LABEL: &str = "Region name";` (`S/PaneViews.swift:187`)
  - `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum InspectorRowKind { Text, RegionName }`
  - `#[derive(Debug, Clone, PartialEq, Eq)] pub struct InspectorRow { pub label: String, pub value: String, pub kind: InspectorRowKind }` with `InspectorRow::text(label, value)`.
  - `pub fn rows(lane: Option<&LaneRow>, region: Option<&EventRow>, region_name: Option<&str>, dests: &[DestRow], strips: &[StripRow], sample_rate: f64) -> Vec<InspectorRow>` (`:145-177`):
    - Lane rows: "Name", "Plays", "Input", "Monitor", "Takes", "Armed".
    - "Plays" is "Audio: <strip name>" for an audio path with a strip, the destination's name for a MIDI destination found, else "Nothing".
    - "Armed" is "Yes" or "No".
    - Region rows: "Region" (`RegionName`; the name, else "Region"), then "Gain" (`format!("{:.1} dB")`).
    - Then "Crossfade" ("<fade>, <shape title>", "Linear" when the shape is unknown) when `region.crossfade`, else "Fade In".
    - Then "Fade Out".
  - `pub fn fade_text(frames: i64, rate: f64) -> String`: "<n> frames" when `rate <= 0`, else `format!("{:.0} ms", frames as f64 / rate * 1000.)` (`:185-188`).
  - `pub(crate) struct RegionNameDraft { event: u64, text: String, name: String }`.
  - `impl DocumentModel` (`M/DocumentModel.swift:656-705`):
    - `pub fn inspector_rows(&self, dests: &[DestRow], strips: &[StripRow]) -> Vec<InspectorRow>` (`M/PaneContent.swift:83-89`).
      - The lane is `focus_lanes().first()`.
      - The region name is the region's own non-empty `region_name`, else its media row's name.
      - The rate is the media row's non-zero `sample_rate`, else `project_info()`'s format rate, else 0.
    - `pub fn rename_region(&mut self, event: u64, name: &str) -> bool`: `AudioEdit::SetName { event, name }`, with `None` for an empty name.
    - `pub fn region_name_text(&self, event: u64) -> String`.
    - `pub fn edit_region_name(&mut self, event: u64, text: &str)`.
    - `pub fn cancel_region_name(&mut self)`.
    - `pub fn commit_region_name(&mut self)`: trims whitespace and newlines. It sends only when the trimmed text differs from the name at the start and the event is still in one of the shown sequence's tracks.
    - `pub fn region_selection_changed(&mut self)`: `commit_region_name`.
    - `pub fn region_name_draft(&self) -> Option<(u64, &str)>`.

- [ ] **Step 1: Write the failing tests** in `tests/inspector.rs`.
  - The fixture `inspector_document(events31, rate, media_rate, media)` ports `T/LeftPaneTests.swift:31-44` onto `editor_fake()`:
    - Song (3) holds "Lane 30" (armed) and "Lane 31";
    - 3/31 holds `events31`;
    - media 7 is "loop" with `media_rate` (when given);
    - the project's rate is `rate`.
  - A region row is `EventRow::blank(id, tick, EventKindRow::AudioRegion)` with `duration`, `frames`, `media: Some(7)` and the fades set.
  - Port each test by name, with every assertion and Swift's values:
    - `the_inspector_describes_the_lane_and_region` (`T/LeftPaneTests.swift:97-103`): "Name" / "Lane 1" first; "Plays" / "Ext Synth" (an external destination row named "Ext Synth"); no lane and no region give no rows.
    - `the_inspector_finds_a_region_on_a_lane_other_than_the_followed_one` (`:104-110`): first row "Name" / "Lane 30"; it contains `RegionName` "Region" / "loop".
    - `a_selected_note_or_reference_gives_no_region_rows` (`:111-121`).
    - `two_selected_events_give_no_region_rows` (`:122-131`).
    - `the_inspectors_fades_use_the_project_rate` (`:132-141`):
      - fade in 4 410 at a 44 100 project with media rate 0 is "100 ms";
      - with `project_info` refused and re-read it is "4410 frames".
    - `the_inspector_shows_fades_at_the_files_rate` (`:142-157`):
      - 11 025 frames of a 44.1 kHz file in a 48 kHz project is "250 ms";
      - with no media row it is "230 ms".
    - `the_inspector_names_an_audio_path_and_a_region` (`:158-173`): "Audio: Strip 10", `RegionName` "Take.wav", "-3.5 dB", "10 ms", "0 ms".
    - `inspector_shows_the_crossfade` (`:214-227`): "Crossfade" / "10 ms, Equal Power"; no "Fade In"; "Fade Out" / "100 ms"; the last four labels are `["Region", "Gain", "Crossfade", "Fade Out"]`.
    - `region_name_shows_in_the_inspector` (`T/ProjectSettingsModelTests.swift:71-77`): on `audio_fake()` with region 71 selected and `region_name: Some("Take 3")`, "Region" / "Take 3"; with none, "tone".
    - `renaming_a_region_is_one_undo_step` (`:79-85`): `rename_region(71, "Take 4")` then `rename_region(71, "")` send `SetName { event: 71, name: Some("Take 4") }` then `name: None`.
    - `the_inspectors_name_field_commits_once` (`:87-110`), with event 71, every step and message.
    - `a_draft_commits_to_its_own_region_when_the_selection_changes` (`:112-130`).
    - `a_draft_for_a_deleted_region_is_dropped` (`:132-143`): the fake's 3/30 events emptied and the next snapshot's revision bumped, then `undo()`. No edit, no draft, `alert()` is `None`.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test inspector`. Expected: FAIL (no `inspector` module).
- [ ] **Step 3: Implement** `inspector.rs` and the field. `rename_region` goes through `DocumentModel::edit`, so a refusal is the status as every edit's.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `inspector: the rows and the Region name draft`.

### Task 2: The Inspector pane in GPUI

**Files:**
- Create: `crates/vizdaw-gpui/src/inspector_pane.rs`
- Modify:
  - `crates/vizdaw-gpui/src/lib.rs`: `mod inspector_pane`.
  - `crates/vizdaw-gpui/src/panes.rs`:
    - `content` draws `inspector_pane::render` for `PaneView::Inspector`;
    - `note` keeps the arm for the views still to come;
    - `HostState` gains `inspector: Vec<InspectorRow>` and `inspector_region: Option<(u64, String, String)>` (event, typed or own name, placeholder), read in `HostState::of` only when the left pane shows the Inspector or `LeftStrip::Inspector`.
  - `crates/vizdaw-gpui/src/channel_strip_pane.rs`: `LeftStrip::Inspector` draws `inspector_pane::render` (`S/PaneViews.swift:122-123`).
  - `crates/vizdaw-gpui/src/shell.rs`: `DocumentWindow` gains `pub(crate) inspector_name: Option<inspector_pane::NameEdit>` (the field, its event and its subscriptions).
- Test: `crates/vizdaw-gpui/tests/inspector_pane.rs` (new; its setup copied from `tests/panes.rs:34-212`, taking a fake)

**Interfaces:**
- Consumes: Task 1, `TextInput`, `RegistryScope::{control, control_with}`, `DocumentModel::{begin_text_editing, end_text_editing}`.
- Produces:
  - `pub(crate) fn render(rows: &[InspectorRow], region: Option<&(u64, String, String)>, editing: Option<&Entity<TextInput>>, scope: &mut RegistryScope, cx: &mut Context<DocumentWindow>) -> AnyElement`.
    - With no rows it draws `panes::note_view(EMPTY_MESSAGE)`.
    - Otherwise a scrolling two-column grid: each label right-aligned and dim, each value one line, ellipsised in the middle where GPUI allows it, else at the end.
    - Each row registers `scope.control_with("text", label, true, Some(value), false)`.
    - The `RegionName` row is a box, registered `"textfield"` / `REGION_NAME_LABEL` with the shown text as its value. It shows the name, or the placeholder dimmed when the region has no name of its own.
  - `impl DocumentWindow`:
    - `pub(crate) fn begin_region_name(&mut self, event: u64, window, cx)`: a click on the box. It makes the field with the region's own name (empty when it has none) and the placeholder `region.media name` or "Region" (`S/PaneViews.swift:180`), focuses it, and calls `begin_text_editing("inspector-name")`.
      - Confirm: `edit_region_name(event, text)` then `commit_region_name()`, and the field goes.
      - Cancel: `cancel_region_name()`, and the field goes.
      - Blur: as Confirm (Swift's `onDisappear` commit).
    - `pub(crate) fn end_region_name(&mut self, commit: bool, window, cx)`.
    - In `HostState::of`'s caller: when the field's event is no longer `edited_region()`'s, the field commits to its own event and goes (`S/PaneViews.swift:186`). This is checked in the window's model-change hook, not in render.

- [ ] **Step 1: Write the failing tests** in `tests/inspector_pane.rs`. Each sets the left pane to the Inspector with `update_layout`, unless it says otherwise.
  - `the_inspector_view_lists_the_followed_track_and_its_region`: on `audio_fake_with(AudioFakeOptions { fade_in: 4_800, .. })`, with region 71 selected, the registry has:
    - text "Name" value "Groove";
    - text "Gain" value "0.0 dB";
    - text "Fade In" value "100 ms";
    - textfield "Region name" value "tone".
  - `the_empty_inspector_says_so`: nothing selected and nothing armed, so the text `EMPTY_MESSAGE` shows.
  - `the_strip_view_shows_the_inspector_when_the_track_has_no_strip`: `mixer_fake()`, with Chords made an instrument track on a plugin destination (7) that has no instrument strip, and selected. `StripFocus::of` then answers `Inspector` (`view.rs:327-350`), and the left pane's Channel Strip view shows text "Name" value "Chords".
  - `typing_a_region_name_renames_once` (README 266):
    - Click the box and type "Lead". With "enter", the fake's last edit is `SetName { event: 71, name: Some("Lead") }`, and only one edit was made.
    - Click again, type "x", then "escape": no new edit, and the box shows "Lead".
    - Click, select all and type " ", then "enter": `name: None`.
  - `the_transport_keys_wait_while_the_name_is_typed`: with the field focused, `transport_keys_enabled()` is false. After "enter" it is true.
  - `selecting_another_region_commits_the_typed_name_to_the_first` (Review Focus 1): type "Lead" into 71's field and do not confirm. Then `set_selection` to region 72 and `run_until_parked`. The last edit is `SetName { event: 71, … }`, and no edit names 72.
  - `a_name_typed_in_one_window_renames_in_its_own_document` (10e Outcome 5): two demo windows on two `audio_fake()`s. A rename in A reaches A's fake only.
  - `the_inspector_reads_nothing_per_frame` (10e Outcome 6): after `run_until_parked`, draw ten frames (`cx.refresh`). `media_reads()` and the fake's `lane_events` read count do not grow.
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test inspector_pane`. Expected: FAIL.
- [ ] **Step 3: Implement.** Follow `begin_rename`'s pattern (`shell.rs:1487-1513`) for the field.
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui --test inspector_pane --test panes --test channel_strip`. Expected: PASS. A `panes.rs` test that expected "Inspector comes in a later version." now expects `EMPTY_MESSAGE`.
- [ ] **Step 5: Commit** `inspector: the left pane's Inspector and the Region name field`.

### Task 3: References and the Sequence commands in the app

**Files:**
- Create: `crates/vizdaw-app/src/references.rs`
- Modify:
  - `crates/vizdaw-app/src/lib.rs`: `pub mod references`.
  - `crates/vizdaw-app/src/document.rs`: `DocumentModel` gains `pub(crate) navigation: Vec<u64>` and `pub(crate) reference_draft: Option<ReferenceDraft>`.
  - `crates/vizdaw-app/src/commands.rs` (shared, additive):
    - in `run_in`, `if SEQUENCE_COMMANDS.contains(&id) { return crate::references::run(id, args, doc); }`;
    - in `enabled`, `if SEQUENCE_COMMANDS.contains(&id) { return crate::references::enabled(id, doc); }`.
- Test: `crates/vizdaw-app/tests/references.rs` (new)

**Interfaces:**
- Consumes: `DocumentModel::{edit, select, selected_seq, selection, set_selection, lane_events_read, snapshot, gesture_open, status, set_status}`, `arrangement::PPQ`, `commands::{ran, unavailable, failed}`. Make the latter two `pub(crate)` if they are private.
- Produces (`references.rs`):
  - `pub const SEQUENCE_COMMANDS: [&str; 2] = ["sequence.make_reference", "sequence.back"];`
  - `pub const NEEDS_RANGE: &str = "Select a time range in the ruler (or a block) first.";` (`M/EditorModel+References.swift:43`)
  - `pub const MAKE_UNAVAILABLE: &str = "Select a sequence and finish the drag first.";` (`M/ControlCommands.swift:676`)
  - `pub const MAKE_REFUSED: &str = "Make Reference was refused.";` (`:679`)
  - `pub const NO_PARENT: &str = "There is no parent sequence to go back to.";` (`:682`)
  - `pub const BACK_HELP: &str = "Back to the sequence this reference sits in";` (`S/ArrangementPane.swift:62`)
  - `#[derive(Debug, Clone, PartialEq, Eq)] pub struct ReferenceDraft { pub event: u64, pub use_sequence_length: bool, pub length_beats: i64, pub fill: bool, pub loops: i64, pub transpose: i64 }`, with:
    - `ReferenceDraft::of(row: &EventRow) -> Self` (`:17-24`; `length_beats = max((ref_length or duration) / PPQ, 1)`);
    - `fn command(&self) -> EditCommand` (`:26-33`; the length is `None` when using the sequence's, the loop count 0 when filling, the transpose clamped to `i8`).
  - `pub fn re_point_targets(excluding: Option<u64>, rows: &[SeqRow]) -> Vec<SeqRow>` (`:83-85`).
  - `impl DocumentModel`:
    - `pub fn make_reference_from_selection(&mut self, seq: u64) -> bool` (`:41-47`): `FromSelection { seq, per_lane: false, round_to_bars: true, loop_count: 1 }`, or the status `NEEDS_RANGE` and false.
    - `pub fn make_reference_from_block(&mut self, lane: u64, block: &BlockRow) -> bool` (`:51-54`): sets the selection to the block's range (at least one tick) on that one track, then makes the reference.
    - `pub fn make_private_copy(&mut self, event: u64)`, `pub fn flatten_reference(&mut self, event: u64)` and `pub fn re_point(&mut self, event: u64, target: u64)`.
    - `pub fn edit_reference(&mut self, lane: u64, block: &BlockRow)` (`:69-74`): the draft from the block's first event when it is a reference row.
    - `pub fn reference_draft(&self) -> Option<&ReferenceDraft>`, `pub fn set_reference_draft(&mut self, d: Option<ReferenceDraft>)` and `pub fn commit_reference(&mut self) -> bool`.
    - `pub fn open_reference(&mut self, block: &BlockRow)` (`M/EditorModel.swift:428-432`): pushes the shown sequence and shows `block.ref_seq`.
    - `pub fn back(&mut self)` (`:435-438`): pops until a parent that is still in `snapshot().sequences` (Ruling 4), and shows it.
    - `pub fn navigation(&self) -> &[u64]` and `pub fn back_title(&self) -> Option<String>`: "◀ <name of the last parent>" (`S/ArrangementPane.swift:58-61`).
  - `pub fn enabled(id: &str, doc: &DocumentModel) -> bool`. Make Reference needs a shown sequence and no open drag. Back needs a non-empty trail (`S/AppCommands.swift:259,262`).
  - `pub fn run(id: &str, args: &[(String, ArgValue)], doc: &mut DocumentModel) -> Result<Ran, ControlError>` (`M/ControlCommands.swift:674-683`):
    - with no sequence or a drag open: `unavailable(MAKE_UNAVAILABLE)`;
    - a refused make: `failed(status or MAKE_REFUSED)`;
    - an empty trail: `unavailable(NO_PARENT)`;
    - no parameters: any is `invalid_params`, as `check_names` does.

- [ ] **Step 1: Write the failing tests** in `tests/references.rs`, on `editor_fake()`. Chords is 3/31. Groove (3/30) holds reference event 7 to sequence 2. Port each test by name, with every assertion:
  - `making_a_reference_needs_a_range` (`T/ReferenceWorkflowTests.swift:19-25`).
  - `a_reference_is_made_from_the_selection` (`:27-36`).
  - `a_block_becomes_a_reference_by_selecting_it_first` (`:38-45`): the selection afterwards is `0..61_440` on `[LaneRef { seq: 3, lane: 31 }]`.
  - `copy_flatten_and_re_point_are_commands` (`:47-59`).
  - `a_refused_re_point_shows_why` (`:61-67`): the status is "reference cycle: Groove uses Song".
  - `the_parameters_draft_reads_and_writes_the_reference` (`:69-82`), with the reference row of `:5-15`.
  - `editing_a_reference_opens_its_draft_and_commit_sends` (`:84-94`).
  - `re_point_targets_skip_the_current_one` (`:96-99`).
  - `opening_a_reference_shows_its_sequence_and_back_returns` (`T/NavigationTests.swift:16-25`).
  - Then add:
    - `back_skips_a_parent_that_is_gone` (Review Focus 2): open the reference (trail `[3]`), then remove sequence 3 from the fake and apply a snapshot. `back()` changes nothing, the trail is empty and `back_title()` is `None`.
    - `the_sequence_commands_refuse_as_swift_did`:
      - `sequence.back` with an empty trail is `unavailable` `NO_PARENT`;
      - `sequence.make_reference` with no range is `failed` `NEEDS_RANGE`;
      - with a range it answers undo "Make Reference from Selection" (the fake's label for `FromSelection`);
      - `{"x": 1}` is `invalid_params`;
      - `enabled("sequence.back")` is false, then true after `open_reference`.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test references`. Expected: FAIL.
- [ ] **Step 3: Implement.** No trail reset is added to `select`: there is no sidebar (Ruling 4).
- [ ] **Step 4: Run** `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `references: Make Reference, open and Back, and the Sequence commands`.

### Task 4: References in the arrangement and the Sequence menu

**Files:**
- Modify:
  - `crates/vizdaw-gpui/src/menus.rs` (shared): `menu("Sequence", vec![cmd("sequence.make_reference"), cmd("sequence.back")])` between Modify and Track (`S/AppCommands.swift:255-264`); `routed` gains `|| SEQUENCE_COMMANDS.contains(&id)`.
  - `crates/vizdaw-gpui/src/arrangement.rs`:
    - **The block menu** (`block_menu`, `block_menu_choose`), Swift's order (`E/ArrangementView.swift:566-598`). The doc comment drops "without the reference items, Ruling 10".
      - A reference block gets "Open Sequence", "Parameters…", "Make Private Copy", "Flatten" and "Re-point To" ▸. Its submenu has one item per `re_point_targets(block.ref_seq, sequences)`, titled with the sequence's name.
      - An events block gets "Open in Piano Roll", "Open in List" and "Make Reference".
      - Then Takes ▸, a separator, and "Delete", as now.
    - **The double-click** (`:2107-2111`) opens a reference block's sequence (`open_reference`), and the comment "A reference opens its sequence in a later slice." goes.
    - **The bar button.** `ToolbarState` gains `back: Option<String>` (`back_title()`). `toolbar` draws a `bar_button("back", title, title, …)` first, with help `BACK_HELP`, that runs `back()`. With no trail there is no button.
  - `crates/vizdaw-gpui/src/lib.rs`: nothing new; Parameters… calls Task 5's `sheets::reference::show`. Until Task 5 lands, Task 4 stubs it with `edit_reference` only.
- Test: `crates/vizdaw-gpui/tests/arrangement.rs` (append) and `crates/vizdaw-gpui/tests/menus.rs` (append)

**Interfaces:**
- Consumes: Task 3. `CascadeEntry::submenu` as the Takes ▸ entries build theirs (`track_headers::cascade_entries`).
- Produces: `pub const OPEN_SEQUENCE: &str = "Open Sequence"`, `PARAMETERS: &str = "Parameters\u{2026}"`, `MAKE_PRIVATE_COPY`, `FLATTEN`, `RE_POINT_TO: &str = "Re-point To"` and `MAKE_REFERENCE: &str = "Make Reference"`, each citing `E/ArrangementView.swift:573-591`.

- [ ] **Step 1: Write the failing tests.**
  - In `tests/menus.rs`:
    - `the_sequence_menu_sits_between_modify_and_track`: the item titles are "Make Reference from Selection" and "Back to Parent Sequence", with the keys `alt-secondary-r` and `secondary-[`. Back is disabled with an empty trail.
  - In `tests/arrangement.rs`, on `editor_fake()`:
    - `a_reference_blocks_menu_offers_swifts_items`: a right-click on Groove's reference block lists `[OPEN_SEQUENCE, PARAMETERS, MAKE_PRIVATE_COPY, FLATTEN, RE_POINT_TO, <Takes when present>, "Delete"]`. Re-point To ▸ lists "Beat" and "Song", not "Groove".
    - `an_events_blocks_menu_offers_make_reference`: Chords' menu has `MAKE_REFERENCE` after "Open in List". Choosing it sends `FromSelection { seq: 3, … }`, and the selection is Chords' block range.
    - `the_reference_items_send_their_edits`: Make Private Copy, Flatten, and Re-point To ▸ Beat send `MakePrivateCopy { event: 7 }`, `Flatten { event: 7 }` and `RePoint { event: 7, target: 1 }`, in order.
    - `a_double_click_on_a_reference_opens_its_sequence`: `selected_seq()` is `Some(2)` and the trail is `[3]`. No detail opens.
    - `the_back_button_names_the_parent_and_hides_with_the_trail` (Review Focus 2): after the double-click the registry has button "◀ Song" with help `BACK_HELP`. A click shows Song, and the button is gone.
    - `secondary_left_bracket_goes_back`: the key reaches `sequence.back`.
    - `a_block_menu_acts_on_its_own_window` (10e Outcome 5): two documents. Flatten from A's menu reaches A's fake only.
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test arrangement --test menus`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui`. Expected: PASS.
- [ ] **Step 5: Commit** `references: the block menu, the double-click, Back and the Sequence menu`.

### Task 5: The Reference sheet

**Files:**
- Create: `crates/vizdaw-gpui/src/sheets/reference.rs`
- Modify:
  - `crates/vizdaw-gpui/src/sheets/mod.rs`: `pub mod reference`.
  - `crates/vizdaw-gpui/src/arrangement.rs`: Parameters… calls `sheets::reference::show(view, lane, &block, window, cx)`.
- Test: `crates/vizdaw-gpui/tests/sheets.rs` (append)

**Interfaces:**
- Consumes: Task 3's draft calls. `controls::stepper::{Range, stepper_buttons}`, `sheets::audio_format::toggle` and `sheet_host::{Sheet, SheetButton, ButtonRole}`, as `sheets/track_synth.rs` uses them.
- Produces:
  - `pub const LABEL: &str = "Reference";` (the checklist's row name; Ruling 6).
  - `pub const ON_CHANNEL: &str = "Parameters opens a sheet: use the block menu by hand.";` (Ruling 6).
  - `pub fn show(view: &mut DocumentWindow, lane: u64, block: &BlockRow, window: &mut Window, cx: &mut Context<DocumentWindow>)`.
    - Under the channel it sets `ON_CHANNEL` and opens nothing.
    - Otherwise `edit_reference`, then the sheet on the draft, 340 wide (`S/ReferenceSheet.swift:36`).
  - The body, in order (`:17-28`):
    - the toggle "Use the sequence's length";
    - the stepper "Length: <n> beats" (1…9 999), disabled while using the sequence's length;
    - the toggle "Fill the length with repeats";
    - the stepper "Repeats: <n>" (1…999), disabled while filling;
    - the stepper "Transpose: <n> semitones" (−48…48).
  - The buttons: "Cancel" (Cancel; clears the draft) and "Apply" (Default; `commit_reference`) (`:31-32`).
- [ ] **Step 1: Write the failing tests** in `tests/sheets.rs`, on `editor_fake()` with 3/30 holding `referenceRow(loops: 2)`:
  - `parameters_opens_the_reference_sheet_on_its_draft`: the sheet `LABEL` shows "Repeats: 2". Two "Increase Transpose" clicks show "Transpose: 2 semitones". Apply sends `SetParams { event: 7, length: None, loop_count: 2, transpose: 2 }` and closes.
  - `cancel_sends_nothing`.
  - `the_steppers_follow_their_toggles`: Length is disabled while "Use the sequence's length" is on, and Repeats while "Fill the length with repeats" is on.
  - `under_the_channel_parameters_opens_nothing`: no sheet, the status is `ON_CHANNEL`, and no edit.
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test sheets`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui`. Expected: PASS.
- [ ] **Step 5: Commit** `references: the Reference sheet`.

### Task 6: The MIDI FX section's model in the app

**Files:**
- Create: `crates/vizdaw-app/src/input_fx.rs` and `crates/vizdaw-app/src/mixer/midi_fx.rs`
- Modify:
  - `crates/vizdaw-app/src/lib.rs`: `pub mod input_fx`. `mixer/mod.rs`: `mod midi_fx` and its exports.
  - `crates/vizdaw-app/src/document.rs`: `pub(crate) input_fx: crate::input_fx::InputFx`. Its `close()` runs in `select` and at the sequence fallback (`:385`) when the shown sequence changes.
  - `crates/vizdaw-app/src/mixer/layout.rs`:
    - `RowHeights::midi_fx(n: usize) -> f64`: the heading, then the slots and the "+" (when `n < 8`), each after a 2-point gap. So `midi_fx(0) == INSERTS`.
    - `rows_of(s, input, midi_fx: Option<usize>)` adds `StripRowKind::MidiFx` when `Some`.
    - `midi_rows(midi_fx: usize)` always adds it.
    - Fix the callers, and drop the two "waits for its slice" comments.
- Test: `crates/vizdaw-app/tests/input_fx.rs` (new) and `crates/vizdaw-app/tests/midi_fx_section.rs` (new)

**Interfaces:**
- Consumes: `DocumentModel::{edit, lanes, selected_seq, focus_lanes, set_status}`, `StripFocus::strip_of`, `MixerModel::midi_lane`, `MixerPlacement`.
- Produces:
  - `input_fx.rs`:
    - `pub enum InputFxName { Arpeggiator, Transpose, Velocity, Chord, InputQuantize }` with `ALL`, in the menu's order.
    - `pub const MAX_EFFECTS: usize = 8;`
    - `pub const SECTION_ON_CHANNEL: &str = "MIDI FX opens a menu or a popover: use lane.set_input_fx over the control channel.";`
    - `pub const CHAIN_FULL: &str = "A chain holds at most 8 effects.";` and `ONE_QUANTIZE: &str = "A chain holds one Input Quantize.";` (`M/InputFxModel.swift:261,265`).
    - `pub fn shows_section(l: &LaneRow) -> bool`, `is_lit(l: &LaneRow) -> bool`, `default_kind(n: InputFxName) -> InputFxKindRow`, `title(k: &InputFxKindRow) -> &'static str`, `mode_title(m: ArpModeRow) -> &'static str` and `summary(k: &InputFxKindRow) -> String`.
    - `pub fn quantize_grids() -> Vec<(String, i64)>`: 15 grids. Only the summary uses them here.
    - `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub struct SettingsSlot { pub placement: MixerPlacement, pub strip: u64, pub index: usize }`.
    - `#[derive(Default)] pub struct InputFx { lane: Option<u64>, selected: Option<usize>, settings: Option<SettingsSlot> }`, with `open`, `close`, `lane()`, `selected()` and `settings()`.
  - `impl DocumentModel` (each calls into `self.input_fx`; `send` is one `LaneEdit::SetInputFx` on the shown sequence):
    - `pub fn midi_fx_chain(&self, lane: &LaneRow) -> Vec<InputFxRow>`;
    - `pub fn midi_fx_click_empty(&mut self, lane: u64, channel_on: bool) -> bool`;
    - `pub fn midi_fx_click_slot(&mut self, i: usize, lane: u64, strip: u64, p: MixerPlacement, channel_on: bool)`;
    - `pub fn midi_fx_shows_settings(&self, strip: u64, i: usize, p: MixerPlacement) -> bool` and `pub fn midi_fx_close_settings(&mut self)`;
    - `pub fn midi_fx_toggle_bypass(&mut self, i: usize, lane: u64)`;
    - `pub fn midi_fx_add(&mut self, n: InputFxName)`, `midi_fx_remove(&mut self, i: usize)` and `midi_fx_set_bypass(&mut self, i: usize, on: bool)`.
  - `mixer/midi_fx.rs`:
    - `impl MixerModel { pub fn shows_midi_fx(&self, s: &StripRow) -> bool; pub fn midi_fx_lane<'d>(&self, doc: &'d DocumentModel, s: &StripRow, p: MixerPlacement) -> Option<&'d LaneRow> }` (`M/MixerModel.swift:235-261`).
    - `pub fn midi_fx_key(dest: Option<u64>, lane: u64) -> u64` (`M/MidiStrip.swift:223-225`).
    - `pub const NO_TRACK_THROUGH_STRIP: &str = "No track in this sequence plays through this strip.";` (`S/StripMidiFx.swift:29`).
    - `MixerModel::midi_lane` gains the `shows_section` filter it already has as `kind != Audio`. No behaviour change.

- [ ] **Step 1: Write the failing tests.**
  - In `tests/midi_fx_section.rs`, with the fixture of `T/MidiFxSectionTests.swift:18-41` on `mixer_fake()`: Keys A (30, MIDI) and Keys B (31, instrument) on the Built-in Synth (dest 4, strip 1); Piano (32) on a plugin instrument (dest 7, strip 5); Vocal (33, audio, path 8, strip 6). Port by name, with every assertion:
    - `a_strip_two_tracks_share_edits_the_armed_one_in_the_mix_view` (`:47-61`);
    - `the_left_pane_edits_the_focused_track` (`:63-73`);
    - `audio_strips_and_buses_have_no_section` (`:75-90`);
    - `a_click_from_the_channel_opens_nothing` (`:95-117`);
    - `a_users_click_shows_the_slots_settings_where_it_was_clicked`: `:125` and `:138-142`, then `:152-155` (another sequence closes the popover). Leave out the drag and draft lines (`:126-137`, `:143-151`).
  - In `tests/input_fx.rs`, port:
    - `add_remove_and_bypass_are_one_edit_each`: `T/InputFxModelTests.swift:29-50` without its move step;
    - `the_chain_is_bounded` (`:90-101`);
    - `the_section_is_lit_for_an_active_chain` (`:103-117`);
    - `the_chain_follows_an_undone_lane_and_closes_with_the_sequence` (`:119-133`);
    - `titles_summaries_and_grids` (`:135-147`);
    - `an_undone_sequence_closes_the_editor` (`:149-158`).
    - Then add `the_midi_fx_row_heights`: `midi_fx(0) == RowHeights::INSERTS`, `midi_fx(2) == 14. + 3. * 2. + 2. * 20. + 24.`, and `midi_fx(8) == 14. + 8. * 2. + 8. * 20.`.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test input_fx --test midi_fx_section`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p vizdaw-app` and `cargo test -p vizdaw-gpui --test mixer_pixels --test mixer_midi`. Expected: PASS. The row change moves faders down only on strips with the section.
- [ ] **Step 5: Commit** `midi fx: the strip section's model and row`.

### Task 7: The MIDI FX section in GPUI

**Files:**
- Create: `crates/vizdaw-gpui/src/midi_fx.rs`
- Modify:
  - `crates/vizdaw-gpui/src/lib.rs`: `mod midi_fx`.
  - `crates/vizdaw-gpui/src/mixer_view.rs`: the strip cells draw `midi_fx::section` in the `MidiFx` row when `shows_midi_fx`, with the key `strip.id` and the empty help `NO_TRACK_THROUGH_STRIP`. The rows pass the chain length.
  - `crates/vizdaw-gpui/src/midi_strip.rs`: the MIDI strip draws it under the header, with the key `midi_fx_key(dest, lane)` and the empty help `MidiStripLabels::NO_TRACK_HELP` (`S/MidiStripCells.swift:44-48`). The module comment drops "waits".
- Test: `crates/vizdaw-gpui/tests/mixer_midi.rs` (append) and `crates/vizdaw-gpui/tests/channel_strip.rs` (append)

**Interfaces:**
- Consumes: Task 6, `cascade` (as `block_menu`), `sheets::audio_format::toggle`, `RegistryScope`, `control::channel_on`.
- Produces: `pub(crate) fn section(lane: Option<&LaneRow>, chain: &[InputFxRow], key: u64, name: &str, empty_help: &str, p: MixerPlacement, scope: &mut RegistryScope, cx: &mut Context<DocumentWindow>) -> AnyElement` (`S/StripMidiFx.swift:31-65`):
  - The container is labelled "MIDI FX of <track or strip name>", with the value "on" or "off" (`is_lit`).
  - The heading "MIDI FX" is lit as the inserts' heading is.
  - Each slot (`:82-139`):
    - a `button` bypass dot, with help "Turn <title> on" or "Bypass <title>";
    - the title, struck through when bypassed, and the summary;
    - registered `button` "<title>, <summary>" with the value "bypassed" or "on", and help the same text.
    - A click runs `midi_fx_click_slot`.
  - "+" (fewer than 8), with help "Add a MIDI effect" and label "Add a MIDI effect to <track>":
    - its click runs `midi_fx_click_empty(lane, channel_on)`, and on true opens the effect menu;
    - with no track it is disabled, with help `empty_help` and label "Add a MIDI effect".
  - The effect menu (`S/MixerView.swift:395-408`) has one item per `InputFxName::ALL`, titled `title(default_kind(n))`, each running `midi_fx_add`.
  - The settings popover, anchored under its slot while `midi_fx_shows_settings(key, i, p)`, 260 wide (`S/InputFxSettings.swift:28`):
    - the effect's title (semibold);
    - the toggle "Bypass" (`midi_fx_set_bypass`);
    - the button "Remove <title>", with help the same, which removes the effect and closes the popover (`:34-60`).
    - A click outside closes it (`midi_fx_close_settings`). The per-effect controls are Not in this slice.

- [ ] **Step 1: Write the failing tests.**
  - In `tests/mixer_midi.rs`, with an external destination "Rack" (7) played by MIDI track "Keys" (31) whose chain is `[Transpose +12]`:
    - `the_midi_strip_shows_the_midi_fx_section`: the group "MIDI FX of Keys" has value "on", and a button "Transpose, +12" has value "on". "+" is labelled "Add a MIDI effect to Keys".
    - `the_bypass_dot_edits_once`: a click on "Bypass Transpose" sends one `SetInputFx { seq: 3, lane: 31, chain: [Transpose +12 bypassed] }`.
    - `plus_opens_the_effect_menu_and_adds`: the menu lists "Arpeggiator", "Transpose", "Velocity", "Chord", "Input Quantize". "Chord" sends the chain plus `Chord { intervals: [4, 7] }`.
    - `a_slot_click_shows_its_popover_and_remove_removes`: the popover shows "Transpose" and "Remove Transpose". Remove sends `chain: []`, and the popover closes.
    - `under_the_channel_plus_and_a_slot_open_nothing`: no menu, no popover, the status is `SECTION_ON_CHANNEL`, and no edit. The dot still edits.
    - `a_strip_with_no_track_disables_plus`: Rack with no track has "+" disabled, with help "No track in this sequence plays this destination.".
  - In `tests/channel_strip.rs`:
    - `a_bypass_in_the_left_pane_edits_the_focused_track` (Review Focus 4): two tracks on the Built-in Synth, B armed, A selected. The left pane's section edits A's chain, and the Mix view's edits B's.
    - `the_midi_fx_section_acts_on_its_own_window` (10e Outcome 5).
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test mixer_midi --test channel_strip`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui`. Expected: PASS, `mixer_pixels` included.
- [ ] **Step 5: Commit** `midi fx: the strip's MIDI FX section, its menu and popover`.

### Task 8: Close Detail Editor closes a torn-off editor window

**Files:**
- Modify:
  - `crates/vizdaw-app/src/commands.rs` (shared):
    - `enabled`'s `"editors.close_detail"` arm becomes `doc.layout().detail.is_some() || !doc.editor_windows().is_empty()`, because the menu model knows only the front document (Ruling 7).
    - `run_in`'s fallback keeps `NO_DETAIL` for a window it is aimed at, and its comment says the UI closes the window before this is reached.
  - `crates/vizdaw-gpui/src/shell.rs` (shared): at the top of `run_command`, `if action.id.as_ref() == "editors.close_detail" && self.kind.torn().is_some()`, defer `close_by_hand` and return.
  - `crates/vizdaw-gpui/src/control.rs` (shared): in `run_command`, before the routed arm, add `"editors.close_detail" if matches!(entry.kind, WindowKind::Editor(_))`. It closes that window as the `file.close` editor arm does (`:747-753`) and answers `ran_json(id, doc, entry, None, None)`.
- Test: `crates/vizdaw-gpui/tests/editor_windows.rs` (rewrite one test, add one) and `crates/vizdaw-gpui/tests/control.rs` (append)

**Interfaces:**
- Consumes: `DocumentWindow::close_by_hand`, `WindowKind::Editor`, `DocumentModel::editor_windows`.
- Produces: no new names.

- [ ] **Step 1: Write the failing tests.**
  - In `tests/editor_windows.rs`:
    - Rewrite `close_detail_in_an_editor_window_leaves_the_pane` as `close_detail_in_an_editor_window_closes_that_window` (Review Focus 3). With the pane on List and a Piano Roll window `w` open, `s.menu_in(h, "editors.close_detail")`:
      - `s.window_detail(w)` is `None` and `s.editors()` is empty;
      - the pane still shows "list", and the document is open.
    - `close_detail_from_the_document_window_still_closes_the_pane`: the pane's detail goes and the window stays.
    - `close_detail_in_one_window_leaves_the_others`: two editor windows and a second document with one. Only the aimed one closes.
  - In `tests/control.rs`:
    - `close_detail_aimed_at_an_editor_window_closes_it`: `command.run editors.close_detail` with that window's number answers ok, and `state.get windows` has no editor row.
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test editor_windows --test control`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui` and `cargo test -p vizdaw-app --test commands`. Expected: PASS.
- [ ] **Step 5: Commit** `editor windows: Close Detail Editor closes the window it is run from`.

### Task 9: The e2e

**Shared files:** `crates/vizctl/tests/e2e_gpui.rs`. Append the five tests at its end, below `gpui_arrangement_blocks_and_light_menus`. Any new helper goes at the very end.

**Files:**
- Modify: `crates/vizctl/tests/e2e_gpui.rs`. Reuse these helpers:
  - `start_demo` 480, `run_in` 1676, `wait_for_undo` 919, `wait_for_state` 190, `wait_in_tree` 169;
  - `block_on` 901, `selection` 914, `audio_file` 2321, `select_region_by_element` 6847;
  - `wait_for_node` 494, `labelled_like` 157, `click_role` 6158, `wait_for_role_value` 6165;
  - `wait_for_editor_window`, `wait_for_state_windows` 8383;
  - `core_engine::fixtures::Builder`, as `gpui_midi_mix_reaches_state_get` (2129) builds "Rack".
- Test: the same file.

**Interfaces:**
- Consumes: Tasks 1–8.

- [ ] **Step 1: Write the five e2e tests.** Each is `#[ignore = "needs a window server and VIZDAW_E2E_APP"]`, with a temp home.
  - `gpui_the_inspector_renames_a_region` (README 204, 232, 266):
    1. Import `tone.caf` (`audio_file`, 96 000 frames) into the demo at tick 0, then `select_region_by_element(…, "tone", "gain 0.0 dB")`.
    2. `ui.pane {pane: "left", view: "inspector", shown: true}`. The tree has text "Gain" value "0.0 dB", text "Fade In" value "0 ms", and textfield "Region name" value "tone".
    3. Click the field, `ui.key {text: "Lead\n"}`, then `wait_for_undo("Rename Region")` and `wait_for_role_value("textfield", "Region name", "Lead")`. The tree has a node labelled like "Region Lead on ".
    4. `edit.undo`: the field's value is "tone" again.
  - `gpui_the_midi_fx_section_and_the_inspector_name_the_destination` (README 203, 245), on the Builder fixture "Rack" with track "Keys" and `VIZDAW_FAKE_SYNTH`:
    1. Select Keys by its header (`labelled_like(…, "MIDI track, Keys")`, as slice 10i's e2e finds "Part"; Keys has no events, so no block). The left pane's strip shows the group "MIDI FX of Keys" with the value "off".
    2. Click `button` "Add a MIDI effect to Keys". Under the channel no menu opens (no `menuitem` "Transpose" within 500 ms), and `state.get editor`'s status is `SECTION_ON_CHANNEL`.
    3. `lane.set_input_fx {seq, lane, chain: "[{\"transpose\":{\"semitones\":12}}]"}`. The JSON shape is `input_fx_json`'s; read it from `core-ffi/src/input_fx.rs:274`. Then the button "Transpose, +12" shows, and the group's value is "on".
    4. Click "Bypass Transpose": `wait_for_undo("Set Input Effects")`. The slot's value is "bypassed".
    5. `ui.pane {pane: "left", view: "inspector"}`: text "Plays" value "Rack", text "Name" value "Keys".
  - `gpui_references_open_back_make_and_flatten` (README 29–31):
    1. On the demo, read `selected_seq` (Song). Double-click (`ui.click` `count: 2`) Groove's reference block (`block_on(…, "Groove")`): `selected_seq` becomes the Groove sequence's ID, from `state.get document`'s `sequences`.
    2. `sequence.back`: Song again. A second `sequence.back` is `unavailable` with "There is no parent sequence to go back to.".
    3. `sequence.make_reference` with nothing selected is `failed` with "Select a time range in the ruler (or a block) first.".
    4. Right-click Chords' block, then `menuitem` "Make Reference": `wait_for_undo("Make Reference from Selection")`, and `state.get document` has one more sequence. Chords' first block is labelled "Reference to ".
    5. Right-click that block, then "Flatten": `wait_for_undo("Flatten Reference")`. Chords' first block is labelled "Block on Chords" again.
  - `gpui_a_held_fast_forward_key_lands_one_write_pass` (README 226, the Write half):
    1. On the demo, read the synth strip as `gpui_touch_writes_a_fader_over_the_channel` does, then `automation.set_mode {strips, mode: "write"}`.
    2. `transport.play_stop`, wait for `playing`, and `wait_for_state("automation", writing == true)`.
    3. Sleep 300 ms, then `ui.key {key: ".", modifiers: ["shift"]}`. The key-down steps a bar, and its key-up lands the pass.
    4. Still playing, `wait_for_undo("Write Automation")`. `state.get automation`'s `modes[0].mode` is "latch" (the After Write default, `automation_prefs.rs:63`).
    5. `transport.play_stop`, then wait for `stopped`.
  - `gpui_close_detail_closes_an_editor_window` (M30, owner ruling 2026-12-01):
    1. Click Chords' block, `editors.list`, and wait for `detail_kind` "list".
    2. `editors.piano_roll_window`, then `wait_for_editor_window`.
    3. `command.run editors.close_detail` with the editor window's number. `wait_for_state_windows` until no row has `kind` "editor". The document window's `detail_kind` is still "list".
- [ ] **Step 2: Run** each e2e on the Mac (the Global Constraints command, under the 2400-second alarm). Expected: PASS. When a step fails for an app reason, fix the app with a test that fails first, not the e2e.
- [ ] **Step 3: Commit** `e2e: the Inspector, MIDI FX, references, the Write hold and Close Detail Editor`.

### Task 10: The checklist, manual checks, Linux notes and backlog

**Shared files:** all four docs. Edit only the rows and lines named.

**Files:**
- Modify:
  - `docs/superpowers/specs/2026-11-22-parity-checklist.md`
  - `docs/testing/manual-checks.md`
  - `docs/feature-backlog.md`
  - `README.md`

- [ ] **Step 1: Checklist** (Mac cells only; the Linux cells are the controller's post-CI tick):
  - **Command rows:**
    - `sequence.make_reference` and `sequence.back` (:109-110): "S10m (`references` tests, `gpui_references_open_back_make_and_flatten`)".
    - `editors.close_detail` (:81): append "; from an editor window it closes that window: S10m (`gpui_close_detail_closes_an_editor_window`)".
  - **Sheet** "Reference (`ReferenceSheet`)" (:416): "S10m (`sheets` tests; on screen: M38)".
  - **README headings**, each Mac cell gaining an "S10m (…)" part:
    - "Editors (plan 4a)": "S10m (29–31: `gpui_references_open_back_make_and_flatten`; on screen: M38; 28 and the sidebar halves of 29–30: later, Sequences pane)".
    - "Keys and step entry (plan 4f)": leave empty. Step 106 needs keyboard slots, which wait for the Sequences pane.
    - "Window, main views and panes (plan 7a)": append "S10m (203's Inspector and 204's Inspector view: `gpui_the_midi_fx_section_and_the_inspector_name_the_destination`; Sequences: later)".
    - "Clean-up (plan 7d)": "S10m (226's Write hold: `gpui_a_held_fast_forward_key_lands_one_write_pass`; 232's inspector fade: `inspector` tests; the rest by hand: M38)".
    - "MIDI input effects (plan 5g-1)": replace "the strip's MIDI FX section: later slice" with "the section: S10m (`midi_fx_section` tests; its per-effect settings: later)".
    - "MIDI strips (plan 5g-1b)": "S10m (245's MIDI FX section: `gpui_the_midi_fx_section_and_the_inspector_name_the_destination`; the rest S6b)".
    - "MIDI files (plan 6a)": replace "266: later, Inspector" with "266: S10m (`gpui_the_inspector_renames_a_region`)".
- [ ] **Step 2: Manual checks.** M37 and L43 belong to slice 10l, so this slice uses M38 and L44. Check first that both are free.
  - **M30**: replace its "Close Detail Editor from a window says "No detail editor is open." and leaves the pane's detail as it was (the menu item may still look enabled)" with "Close Detail Editor from a window closes that window, as ⌘W does, and leaves the pane's detail as it was".
  - **M38 (Mac)**, README 29–31, 203–204, 226 (the Write hold), 232 and 245–246, in the GPUI app:
    - Inspector: the Inspector view with a track, then a region; type a Region name, then Return, Esc and a blank name, with ⌘Z; a 44.1 kHz file's fade in a 48 kHz project against the Audio Editor's.
    - References: Make Reference from Selection (⌥⌘R) over bars 1–4; Make Reference from Chords' menu; a double-click on a Groove block, then "◀ Song" and ⌘[; Make Private Copy, Flatten, Re-point To ▸ Beat and ▸ Song; Parameters… with Repeats 2 and Transpose +5 (by ear).
    - MIDI FX on an external synth's MIDI strip and on the Built-in Synth's strip: add each effect, bypass with the dot, then Remove in the popover.
    - Hold ⏩ for a few seconds while a strip writes.
    - Close Detail Editor from a List window.
    - Each of the six themes.

    Expected: as README 29–31, 203, 226, 232, 245 and 266 say; every step is one undo; "reference cycle..." shows in the status line for Song; the popover stays on screen; every theme is legible.
  - **L44 (Linux, XWayland):**
    - the Sequence menu in the in-window bar, with Alt+Ctrl+R and Ctrl+[;
    - the block menu's Re-point To ▸ submenu near the right edge;
    - the MIDI FX "+" menu and the popover near the window's bottom edge;
    - typing a Region name with an input method active.

    Expected: the keys run the commands; the submenu and popover stay on screen; the name takes the typed text.
  - **L34**: append to its "What to do": "If the window manager moves the window on Alt-drag, set its drag key to Super in the desktop's window settings (owner ruling 2026-12-01), then repeat." Append to its expected text: "with the drag key on Super, the Alt-press drag reaches the chart".
- [ ] **Step 3: README** (`README.md`, the Platforms section's Linux bullet): add the sentence "Some editors use an Alt-press drag; if your window manager moves windows on Alt-drag, set its drag key to Super in the desktop's window settings."
- [ ] **Step 4: Backlog:**
  - Strike "The block menu's reference items in GPUI" as done (S10m). Name what stays: the List's double-click on a reference row (`T/ListEditorModelTests.swift:161-171`).
  - Rewrite "The strip's MIDI FX section and its settings in GPUI": the section is done (S10m). What stays: the per-effect controls and their slider drafts (`S/InputFxSettings.swift:64-316`, `M/InputFxModel.swift:283-296,314-337`), and dragging a slot to reorder (`:130-148`).
  - Add "Alt-drag on Linux" as a ruling row: Alt is kept, the docs tell users to move the drag key to Super (owner, 2026-12-01), and no code change is made.
  - Add a "GPUI slice 10m: review leftovers" row for the minors found in review.
- [ ] **Step 5: Fill the Outcome** section of this plan (tasks, commit range, controller rulings), as 10i's.
- [ ] **Step 6: Commit** `docs: slice 10m checklist, manual checks, Linux notes and backlog`.

## Not in this slice

These are audit Leftovers or parts of this slice's features that would not fit. Each gets or keeps a backlog row (Task 10).
- **`automation.write`**: slice 10l.
- **Keyboard slots and step entry entering a reference** (plan 4f step 106): they need the Sequences pane (audit NEW, large).
- **The sidebar halves of README 28–30** (the sidebar selects the opened sequence; Comment, Duplicate, Delete): the Sequences pane.
- **The List editor's double-click on a reference row** (`T/ListEditorModelTests.swift:161-171`).
- **The MIDI FX popover's per-effect controls** (the Arpeggiator, Transpose, Velocity, Chord and Input Quantize settings, with their slider drafts) and **dragging a MIDI FX slot to reorder**. GPUI's mixer has no slot drag yet, for inserts either.
- **The MIDI strip's destination header menu** (step 250: No Destination and re-pick), which the audit files under Destinations, not Leftovers.

## Rulings made while planning

1. **Scope.** The slice is the Inspector, the four Leftovers groups (references, the Write hold, the MIDI FX section, and 4f's reference half, which goes to Not in this slice), Close Detail Editor in a window, and the Alt-drag docs. The MIDI FX popover keeps only its top row, so the section fits two tasks.
2. **The Inspector is read-only but for the Region name**, as Swift's (`S/PaneViews.swift:136-189`). "Naming a destination" (README 203) is its "Plays" row. The Destinations sheets from slice 10i need no new entry point here: the track header menu already opens them.
3. **The Region name is a box that a click turns into a field**, as the track header's rename and the number boxes. Swift's always-live `TextField` would need an entity made in render (10e Outcome 6). Return, Esc, blur and a region change behave as Swift's `onSubmit`, `onExitCommand`, `onDisappear` and `onChange`.
4. **Back skips parents that are gone, and nothing resets the trail on `select`.** Swift reset it only from the sidebar (`choose`, `T/NavigationTests.swift:27-33`), and GPUI has no sidebar yet. The skip covers the Undo of Make Reference after opening it, which Swift did not guard.
5. **The Write hold needs only an e2e.** The shuttle and its landing were ported in slices 3 and 8 (`transport.rs` `Shuttle`; `tests/transport.rs` `a_hold_winds_and_lands_once`). Only the real core's Write pass was unproven. The e2e uses the held key, because `ui.key` sends key-down then key-up, which is the landing path (`M/TransportShuttle.swift:151-157`). A held button needs wall-clock time over the channel.
6. **The Reference sheet's label is "Reference"** (the checklist's row; Swift's sheet had no title). Under the channel it opens nothing and sets "Parameters opens a sheet: use the block menu by hand.", by slice 10i Ruling 3's pattern. Swift had no such string, because its block menu was an `NSMenu` the channel never reached.
7. **Close Detail Editor's enabled rule** is "a detail or any editor window", because `menus::menu_model` knows only the front document, not the front window. From the document window with no detail it still refuses "No detail editor is open.". `Ran` gains no field, so 10l's `did_turn_off` merges cleanly. The UI intercepts the command before `commands::run_in`.
8. **Alt-drag on Linux** (owner ruling, 2026-12-01): keep Alt. The README's Linux line and L34 tell users to move the window manager's drag key to Super. This is docs only, and the docs name no desktop environment.

## Controller decisions

- Ruling 6: confirm the channel string for Parameters…, or ask for the sheet to open under the channel.
- Ruling 1: confirm that the MIDI FX per-effect controls wait (a later slice "10n" or the backlog).

## Outcome

Nine tasks plus this docs task (fb457aa2 plan commit; implementation 45e4e319..766650e0, then this docs commit), each task reviewed; every review clean, Task 2 after one fix round. Controller rulings, with their cost if wrong:

1. Planning rulings 1-8 stand as written. The Reference sheet's channel string and the deferral of the MIDI FX per-effect controls and slot reorder were confirmed by the controller. Cost if wrong: one string, and a later slice for the controls.
2. Task 2: the Region name also commits on Save, Close and Quit, and the field is dropped when the pane stops showing the Inspector (Swift's `onDisappear`); a cleared name was lost when the selection moved, fixed in one round (the draft starts on the first keystroke). Cost if wrong: a name typed and not committed.
3. Task 4: Back titles from the nearest live parent, and `perform_from_menu_in` gained its Sequence branch. Cost if wrong: a wrong Back title.
4. Task 5: a leftover Reference draft is inert except one narrow hole: if `edit_reference` finds no row, `show()` opens on a stale draft whose Apply would overwrite the old block. Ruled MUST FIX in the final-review fix wave (clear the draft before `edit_reference` in `show()`). Cost if wrong: a wrong overwrite. **Fixed in the final-review fix wave:** `edit_reference` clears the draft first, with a regression test (`parameters_on_a_missing_row_does_not_reuse_a_stale_draft`).
5. Task 6: `midi_fx_remove` and `midi_fx_set_bypass` act on `input_fx.lane`, so Task 7 focuses the clicked strip's lane first and uses one chain length for pixels and hit testing. The review confirmed no click edits another strip. Cost if wrong: an edit on the wrong strip.
6. Task 8: Close Detail Editor is enabled as Swift's was (a detail) plus a torn editor window in front; the native menu's enabled state may lag a focus change until the next rebind. Cost if wrong: a menu item that looks wrong for a moment.
7. Task 9: five e2e tests; the Keys test selects through a block, because a header click mutes on the channel. Cost if wrong: none.
8. Task 10: backlog rows for the MIDI FX per-effect settings, Alt-drag on Linux and the slice's review leftovers; M38 and L44 hold the by-hand checks. The checklist's Linux cells wait for CI. Cost if wrong: none.
