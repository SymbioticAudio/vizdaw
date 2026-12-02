# 27.1.0 Slice 10n: The Sequences Pane Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The GPUI app gets Swift's sequence sidebar as the left pane's Sequences view, and keyboard slots work from the keyboard and in step entry.
- **The list** (audit NEW gap, "large"; README 28, 30's sidebar half, 204):
  - Two sections, "Top-level" and "Used as reference", each in the user's order (`M/SequenceOrder.swift`, `M/DocumentModel.swift:567-572`).
  - Each row shows the name, the comment under it (one line), the keyboard slot ("⌥G") and the uses count. The shown sequence is the selected row.
  - A click shows that sequence and starts the reference trail over (`choose`, `M/DocumentModel.swift:633-636`).
  - A double-click on the name renames it in place: Return, blur and Esc behave as Swift's `onSubmit`, `onChange(of: focused)` and `onExitCommand` (`S/SequenceSidebar.swift:80-91`).
  - Dragging a row within its section reorders it. The order is saved in `ui.json` as `sequenceOrder` (`M/EditorLayout.swift:14-15`).
- **The menus** (`S/SequenceSidebar.swift:25-38,55-69,117-125`):
  - "+" (help "New Sequence") offers "New Sequence" and "New from Template" ▸ "Empty", "Drum Kit", a separator, then "Same Tracks as <name>" per sequence.
  - A row's menu offers "Rename", "Duplicate", "Comment…", "Keyboard Slot…", "New from Template" ▸, a separator, and "Delete…".
  - Delete… of a used sequence asks "Delete this sequence and every reference to it?" first (`:42-51`). An unused one goes at once.
- **The Comment and Keyboard Slot sheets** (`S/SequenceSidebar.swift:129-188`). A slot whose key is a command's is refused in the sheet: "⌘S is the key of “Save”." (`M/DocumentModel+Sequences.swift:137-146`).
- **Keyboard slots** (README 106; `M/DocumentModel+Sequences.swift:153-162`, `M/KeyBindings.swift:174-207`): a slot's key shows its sequence and plays it from its start. During step entry it enters a reference to that sequence instead. This is what slice 10m's "Not in this slice" left for here.
- **No Sequence.** With no sequence left, the arrangement says "No Sequence" and offers "New Sequence" (`S/ArrangementPane.swift:25-31`).

**Architecture:**
- **Swift's models are ported as they were**, one file per responsibility, as earlier slices did:
  - `M/SequenceOrder.swift` and `M/DocumentModel+Sequences.swift` (the intents, `KeySlotFormat`, `CommentDraft`, `KeySlotDraft`) → `vizdaw-app/src/sequences.rs` (new).
  - `M/DocumentModel.swift:72-85,567-572,633-655,707-709,989-991` (the rename draft, the sections, `choose`, the rename) also → `sequences.rs`.
  - `M/KeyBindings.swift:138-140` (`slotClash`) and `:201-207` (the slot half of `KeyRouter.route`) → `sequences.rs`.
- **App (`vizdaw-app`).**
  - `document.rs`: four new fields: `renaming_seq`, `comment_draft`, `slot_draft` and `pending_delete`. `apply` drops a rename whose sequence is gone (`M/DocumentModel.swift:989-991`).
  - `editor/layout.rs`: `EditorLayout` gains `sequence_order: Vec<u64>`, read and written under `"sequenceOrder"`.
  - `session.rs` (shared): `DocSession` gains `new_sequence_from_template`. `testing.rs` (shared): `FakeSession` records it in `templates()`.
- **GPUI (`vizdaw-gpui`).**
  - `sequences_pane.rs` (new): the list, the rename field, the "+" and row menus, the drag, and `slot_pressed`.
  - `sheets/sequence_comment.rs` and `sheets/key_slot.rs` (new): the two sheets.
  - `shell.rs` (shared): one branch in the pane content for `PaneView::Sequences`, the pane's state on `DocumentWindow`, and one slot branch in `key_down`.
  - `panes.rs` (shared): `note` loses its Sequences fallback (the arm stays for a pane that cannot show the list).
  - `arrangement.rs` (shared): the "No Sequence" state.
- **The core is not changed.** Every call exists:
  - `EditCommand::Sequence { edit: SequenceEdit::{Duplicate, Rename, Delete, SetComment, SetKeyboardSlot} }` (`core-ffi/src/edit.rs:695`, `:1231-1325`; undo names at `core-model/src/command/sequence.rs:105-116`: "Duplicate Sequence", "Rename Sequence", "Delete Sequence", "Set Keyboard Slot", "Set Comment");
  - `Session::new_sequence_from_template` (`core-ffi/src/session.rs:5875`, undo "New Sequence from Template"; `core-ffi/src/templates.rs` `SequenceTemplate::{Empty, DrumKit, SameLanesAs { seq }}`);
  - `Keymap::slot_clash` (`core-control/src/bindings.rs:390`), `Chord::of_slot` (`:241`) and `RESERVED` (`:26-34`);
  - `StepInputRow::Reference { seq }` (`core-ffi/src/step.rs:127`), through `DocumentModel::step_input`;
  - `DocumentModel::start_playing` (`document.rs:957`).
- **No new control ids.** Swift's sidebar had none (`M/ControlCommands.swift` has only `sequence.make_reference` and `sequence.back`). The channel reaches the pane through `ui.click` and `ui.key`, as it reaches the block menu (Ruling 3).

**Tech Stack:** Rust 2024; GPUI at the slice 1 pin. Also `core-ffi`, `core-control` and `vizctl`. No new dependency.

**Spec:** the parity audit `/Users/lattawb/workspace/vizdaw-next/.superpowers/parity-audit-2026-12-01.md`. It is git-ignored, so read it by that absolute path. This slice implements its NEW row "Sequences pane: sequence list, new, duplicate, delete, templates, Same Tracks as Song, comment, keyboard slot, reorder, uses count (also blocks keyboard slots in step entry)".
- Parity rows in `docs/superpowers/specs/2026-11-22-parity-checklist.md`:
  - the sheets "Comment (`CommentSheet`)" (:434) and "Key slot (`KeySlotSheet`)" (:435);
  - the alert "Delete this sequence and every reference to it?" (:450);
  - the README headings "Editors (plan 4a)" (:502), "Keys and step entry (plan 4f)" (:508) and "Window, main views and panes (plan 7a)" (:520).
- Earlier rulings that hold:
  - slice 10m's "Not in this slice" (keyboard slots and step entry entering a reference; the sidebar halves of README 28–30) and its Ruling 4 (Back skips parents that are gone; now `choose` resets the trail, as Swift's sidebar did);
  - slice 10i Ruling 3 (sheets open nothing under the control channel);
  - slice 10e Outcome 5 (no pane leaks) and Outcome 6 (no per-frame writes);
  - `alerts.rs:119-121`: the app's own questions show under the channel too.
- Swift sources, all at tag `swift-parity-baseline`. Read them with `git show "swift-parity-baseline:<path>"`, quoted (zsh reads `:a` as a history modifier).
  - `S/` = `app/Sources/VizDAW/`, `M/` = `app/Sources/VizDAWAppModel/`, `T/` = `app/Tests/VizDAWAppModelTests/`.
  - **The sidebar view:** `S/SequenceSidebar.swift` (all):
    - the sections "Top-level" `:15` and "Used as reference" `:19`, each `onMove` `:17,21`;
    - "+" `:27-35`: "New Sequence" `:28`, help "New Sequence" `:35`;
    - the delete question `:42-51`: "Delete this sequence and every reference to it?" `:43`, "Delete" (destructive) `:47`, "Cancel" `:48`, "Other sequences use it; their references are removed too. Undo brings both back." `:50`;
    - `TemplateItems` `:56-69`: "New from Template" `:60`, "Empty" `:61`, "Drum Kit" `:62`, the divider `:63`, "Same Tracks as \(s.name)" `:65` over `snapshot.sequences` (snapshot order, not the user's);
    - `SequenceRow` `:71-127`: the field "Name" `:81`, Return `:83`, Esc `:84`, blur commits `:86-88`, the double-click `:91`, the comment `:93-98` (caption, secondary, one line), the slot `:101-106` (help "Keyboard slot" `:105`), the count `:107-113` (help "Used by \(n) reference(s)" `:112`), the menu `:117-125` ("Rename", "Duplicate", "Comment…", "Keyboard Slot…", `TemplateItems`, divider, "Delete…");
    - `CommentSheet` `:129-150`: title "Comment" `:135`, the editor 320 × 120 `:141`, "Cancel" `:144`, "Save" `:145`;
    - `KeySlotSheet` `:152-188`: title "Keyboard Slot" `:166`, the field "Key (empty clears the slot)" `:168`, the toggles "⌃", "⌥", "⇧", "⌘" `:171-174`, the problem line in the error colour `:176-178`, "Cancel" `:181`, "Save" `:182`, width 320 `:186`.
  - **The intents:** `M/DocumentModel+Sequences.swift` (all): `KeySlotFormat.text` `:5-15`, `CommentDraft` `:18-22`, `KeySlotDraft` `:25-43`, `moveSequences` `:48-53`, `duplicate` `:55-57`, `uniqueName` `:60-65`, `newSequence` `:99-111`, `beginComment` `:113-116`, `commitComment` `:118-122`, `beginSlot` `:124-133`, `commitSlot` `:137-146` (the problem `:140`), `pressSlot` `:153-162`, `requestDelete` `:166-173`, `confirmDelete` `:175-179`.
  - `M/SequenceOrder.swift` (all: `sorted` `:8-19`, `moved` `:24-36`).
  - `M/DocumentModel.swift`: `renamingSeq` `:72`, `renameDraft` `:75`, the drafts `:83-85`, `topLevel`/`referenced` `:567-572`, `textFieldHasKeyboard` `:598-601`, `choose` `:633-636`, `beginRename` `:638-641`, `cancelRename` `:643`, `commitRename` `:647-655`, `rename` `:707-709`, the rename drop in `apply` `:989-991`.
  - `M/EditorLayout.swift:14-15,40,51` (`sequenceOrder`).
  - `M/KeyBindings.swift:138-140` (`slotClash`), `:174-198` (`KeyRouter.route`: typing first, then a command, then a slot), `:201-207` (`slot`).
  - `S/KeyMonitor.swift:124-133` (a refused slot press sets the status line and uses the key up).
  - `S/ArrangementPane.swift:25-31` ("No Sequence", "Add a sequence to arrange tracks in.", "New Sequence").
  - `S/DocumentShell.swift:231` (the left pane's Sequences view is the sidebar).
  - **Tests:** `T/SidebarTests.swift` (all), `T/SequenceOrderTests.swift` (all), `T/DocumentModelTests.swift:130-144` (`blankOrUnchangedRenameSendsNoCommand`), `T/StepEntryTests.swift:139-147` (`keyboardSlotsPlayTheirSequenceOrEnterAReference`) and `:149-167` (`aSlotThatIsACommandsKeyIsRefused`), `T/KeyBindingsTests.swift:69-71,147-148` (`slotClash`).
  - **The README**, `app/README.md` at the tag: 28 (:300-307), 30 (:313-314), 32's Delete… half (:324-326), 106 (:958-969), 204 (:1961-1967).
  - Every string below is copied from those files. Cite the file:line next to each constant.

## Global Constraints

- **Rules from slices 7a–10m that still apply:**
  - The Swift app is retired: match its behaviour, but don't keep compatibility with it.
  - Use Swift's exact strings, citing file:line. This includes:
    - U+2026 in "Comment…", "Keyboard Slot…" and "Delete…" (`S/SequenceSidebar.swift:120-124`);
    - U+201C and U+201D in "⌘S is the key of “Save”." (`M/DocumentModel+Sequences.swift:140`);
    - the glyphs ⌃ ⌥ ⇧ ⌘ in that order in slot text (`:9-12`), and a one-character key upper-cased (`:13`);
    - "reference(s)" as written (`S/SequenceSidebar.swift:112`).
  - The UI says "track", never "lane".
  - GPUI tests press `secondary-` keys.
  - Linux CI runs the GPUI tests and the e2e on the offline backend, and every 10n test must pass there.
- **No brand names.** No vendor, DAW or brand names in repo or UI text: Opcode, Logic, Apple beyond platform facts, Midas, Soundcraft, NI/Native Instruments, Microsoft, Ableton, Steinberg/Cubase, ROLI. Licence notices are exempt. Test fixtures name an external destination "Rack" or "Fake Synth", never a hardware synth's brand. Docs name no desktop environment.
- **Linux.** The app runs on macOS and Linux. Each macOS-specific part has a Linux behaviour here:
  - A slot's ⌘ is Ctrl on Linux, through the keymap's `secondary` (`menus::keystroke`), as every menu key. The sheet's toggles and the row keep Swift's glyphs, as the Keys settings do.
  - The "+" menu, the row menu and the "New from Template" ▸ submenu are in-window GPUI cascades (`cascade_menu.rs`). They are not OS menus, so they behave the same under X11, XWayland and Wayland.
  - The delete question is an `alerts::ask`: the native prompt on macOS, GPUI's in-window prompt on Linux.
  - The drag to reorder and the double-click rename are in-window and the same on both.
- **Every cargo command runs under a process-group alarm**, with `~/.cargo/bin` on PATH (`export PATH="$HOME/.cargo/bin:$PATH"`). macOS has no `timeout`. Wrap every `cargo` call, including `fmt` and `clippy`, like this:
  ```
  CARGO_BUILD_JOBS=4 perl -e '$t=shift;$p=fork;if(!$p){setpgrp(0,0);exec @ARGV}$SIG{ALRM}=sub{kill 9,-$p;exit 142};alarm $t;waitpid($p,0);exit($?>>8)' 1500 cargo test -p vizdaw-app
  ```
  - The first number is seconds. Use 1500 for a crate's tests or clippy, and 2400 for the e2e build plus run.
  - Exit 142 means it timed out. Treat that as a hang to diagnose, never as a pass, and never rerun it longer to get past it.
  - Run every test suite in the foreground. Never background a cargo command and poll it.
  - Leave nothing running. Never kill a process you did not start.
- **Write the failing test before the code.** Each task's Step 1 writes the tests, and Step 2 runs them and sees them fail for the stated reason before any production line is written.
- **Before every commit**, run each of these under the alarm, in order:
  - `cargo fmt --all -- --check`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - the tests the task names

  CI stops at Format. Each task leaves the whole tree green. No task leaves a red test for a later one.
- **Running the e2e on the Mac:** `cargo build -p vizdaw-gpui -p vizdaw-scan`, then `VIZDAW_E2E_APP=target/debug/vizdaw-gpui VIZDAW_AUDIO=offline cargo test -p vizctl --test e2e_gpui -- --ignored --exact <name>`. Both run under the alarm.
  - Every new e2e must pass on Linux CI's offline backend.
  - The Linux CI window is 1152×720, and the arrangement bar needs about 780 pt (backlog "Arrangement bar at narrow widths"). So no e2e clicks an arrangement-bar button. The e2e reaches the list through `ui.pane {pane: "left", view: "sequences", shown: true}` and clicks only rows, "+" and menu items in the left pane.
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
  - Edits are read through `FakeSession::edits()`, templates through `templates()` (Task 2), plays through `plays_from()`, and step inputs through `step_inputs()`.
  - Refusals are scripted with `set_edit_error` and `refuse_next`.
  - A new sequence appears through `bump` with the next snapshot.
- **No pane leaks (10e Outcome 5).** A row click, a rename, a menu item, a sheet's Save, a drag and a slot key each act on the document of the window they are in. Tasks 4, 5 and 8 each test this against a second document.
- **No per-frame writes and no per-frame session reads (10e Outcome 6).**
  - Render only reads `snapshot().sequences` and `layout().sequence_order`, which the model already holds. The sections are sorted in render; that is a read.
  - The rename field and its subscriptions are made on the double-click that begins editing, never in render, as the track header's rename (`shell.rs` `begin_rename`, `:1497`).
  - A per-frame `cx.notify()` or `cx.defer` that always fires is a bug, even when the test does not hang.
- **Programmatic calls (Ruling 3).**
  - Under the control channel (`control::channel_on`), Comment… and Keyboard Slot… open no sheet and set the status line (`sequences::COMMENT_ON_CHANNEL`, `sequences::SLOT_ON_CHANNEL`).
  - A row click, the rename field, "+", the row menu and Delete… of an unused sequence work under the channel. Delete… of a used one asks, as every app question does.
- **The look:** theme tokens only.
  - Rows take the Markers view's metrics (`text_xs`, 22 pt rows, `colors::text()`, the hover `colors::button()`). The selected row takes the list editor's selected-row colour.
  - The comment, the slot and the section headings use `colors::dim()`. The slot is monospaced, as `S/SequenceSidebar.swift:103`.
  - The count is a capsule in `tokens().surface_raised` (Swift `theme.surface.raised`, `:111`).
  - `no_source_file_keeps_a_colour_literal` stays green.
- **Shared files.** Parallel slice 10o (the piano roll's audio region strip) is planned and built at the same time. Expect to merge after it, or it after this. Keep edits to these files small and additive, and touch nothing else in them:
  - `crates/vizdaw-app/src/document.rs`: the four fields, their defaults, and the rename drop in `apply`.
  - `crates/vizdaw-app/src/session.rs` and `crates/vizdaw-app/src/testing.rs`: one trait method, its two impls, and `templates()`.
  - `crates/vizdaw-app/src/editor/layout.rs`: the field, its default, and one line each in `decode` and the encoder.
  - `crates/vizdaw-gpui/src/shell.rs`: the pane branch (Task 4), the `sequences` field on `DocumentWindow` (Task 4), and the slot branch in `key_down` (Task 8).
  - `crates/vizdaw-gpui/src/panes.rs`: the `note` arm's comment only.
  - `crates/vizdaw-gpui/src/arrangement.rs`: the "No Sequence" state (Task 5).
  - `crates/vizctl/tests/e2e_gpui.rs`: the new tests, appended at the end with their helpers.
  - the parity checklist, `docs/testing/manual-checks.md` (M39 and L45 only), `docs/feature-backlog.md` (append, and the rows Task 10 names).
- **Review pace (the owner's rule):** keep scope tight. Reviewers fix only crashes, data loss and wrong overwrites. Every other edge case goes to a `docs/feature-backlog.md` row, not a new task.

## Review Focus

1. **Delete never removes the wrong sequence, or a used one without asking (data loss).**
   - Delete… of a used sequence sends nothing until the question's Delete. Cancel sends nothing.
   - The question deletes the sequence it was asked for, even if the list or the selection changed while it was up.
   - An unused sequence goes at once, with `delete_references: false`.

   Tests: `deleting_a_used_sequence_asks_first` (Task 2), and `delete_asks_for_a_used_sequence_and_cancel_keeps_it` and `the_question_deletes_the_sequence_it_asked_about` (Task 5).
2. **A rename lands on its own sequence (a wrong overwrite).** The field names the sequence it was opened on. A click on another row commits to the first, never to the newly clicked one. A sequence deleted meanwhile (an Undo) drops the rename quietly.

   Tests: `a_rename_of_a_sequence_that_is_gone_is_dropped` (Task 2) and `clicking_another_row_commits_the_rename_to_the_first` (Task 4).
3. **A slot key never runs over a command.** A slot whose key is a command's (global or step entry's) or a reserved key is refused in the sheet, which stays open. A slot press while a field has the keyboard types. A command bound later to a slot's key wins.

   Tests: `a_slot_that_is_a_commands_key_is_refused` (Task 3), and `a_slot_key_types_while_a_field_has_the_keyboard` and `a_command_bound_to_the_key_wins_over_the_slot` (Task 8).
4. **Step entry enters a reference and keeps the shown sequence.** During step entry a slot never plays, never changes the shown sequence, and enters one reference.

   Tests: `keyboard_slots_play_their_sequence_or_enter_a_reference` (Task 3) and `gpui_keyboard_slots_play_and_enter_references` (Task 9).
5. **A reorder never loses or duplicates a sequence.** Moving within one section leaves the other's rows in place. Stale IDs in a saved order are ignored. The order survives encode and decode.

   Tests: `moving_within_a_section_keeps_the_others_in_place`, `listed_first_then_the_rest_by_id` and `the_order_round_trips_through_the_layout` (Task 1), and `dragging_a_row_reorders_its_section_only` (Task 7).

---

### Task 1: The sections, the order and `choose` in the app

**Files:**
- Create: `crates/vizdaw-app/src/sequences.rs`
- Modify:
  - `crates/vizdaw-app/src/lib.rs`: `pub mod sequences`.
  - `crates/vizdaw-app/src/editor/layout.rs`: `EditorLayout` gains `pub sequence_order: Vec<u64>` (default empty). `decode` reads `field(&obj, "sequenceOrder", d.sequence_order)`, and the encoder writes `("sequenceOrder", Some(to_value(&self.sequence_order)))`.
- Test: `crates/vizdaw-app/tests/sequences.rs` (new)

**Interfaces:**
- Consumes: `DocumentModel::{snapshot, editor, update_layout, select, navigation}` (the trail is `pub(crate) navigation: Vec<u64>` from slice 10m).
- Produces (`sequences.rs`):
  - `pub const TOP_LEVEL: &str = "Top-level";` (`S/SequenceSidebar.swift:15`)
  - `pub const USED_AS_REFERENCE: &str = "Used as reference";` (`:19`)
  - `pub fn sorted(rows: &[SeqRow], order: &[u64]) -> Vec<SeqRow>` (`M/SequenceOrder.swift:8-19`): IDs in `order` first, in that order (the first rank of a repeated ID wins); the rest after them by ID; stale IDs ignored.
  - `pub fn moved(all: &[SeqRow], order: &[u64], visible: &[u64], from: &[usize], to: usize) -> Vec<u64>` (`:24-36`, the `onMove` convention: `to` counts positions before the move).
  - `pub fn key_slot_text(slot: Option<&KeySlotRow>) -> String` (`M/DocumentModel+Sequences.swift:5-15`): ⌃ for bit 2, ⌥ for 4, ⇧ for 1, ⌘ for 8, in that order; then the key, upper-cased when it is one character.
  - `impl DocumentModel`:
    - `pub fn top_level(&self) -> Vec<SeqRow>` and `pub fn referenced(&self) -> Vec<SeqRow>` (`M/DocumentModel.swift:567-572`).
    - `pub fn move_sequences(&mut self, section: &[SeqRow], from: &[usize], to: usize)` (`M/DocumentModel+Sequences.swift:48-53`): `update_layout` with the `moved` order.
    - `pub fn choose(&mut self, seq: Option<u64>)` (`M/DocumentModel.swift:633-636`): clears `navigation`, then `select(seq)`.

- [ ] **Step 1: Write the failing tests** in `tests/sequences.rs`. Port each by name, with every assertion and Swift's values. The rows are `testing::seq(1, "Beat", false, 1)`, `seq(2, "Groove", false, 2)` and `seq(3, "Song", true, 0)`.
  - `listed_first_then_the_rest_by_id` (`T/SequenceOrderTests.swift:12-16`): `[3]` gives `[3, 1, 2]`; `[]` gives `[1, 2, 3]`; `[99, 2]` gives `[2, 1, 3]`.
  - `moving_within_a_section_keeps_the_others_in_place` (`:18-25`): `moved(rows, [], [1, 2], [1], 0) == [2, 1, 3]`, then `moved(rows, &that, [2, 1], [0], 2) == [1, 2, 3]`.
  - `key_slots_use_the_modifier_order` (`T/SidebarTests.swift:8-12`): `("a", 15)` is "⌃⌥⇧⌘A"; `("F5", 0)` is "F5"; `None` is "".
  - `reordering_a_section_stores_the_order` (`:14-20`), on `demo_fake()`: `move_sequences(&referenced(), &[1], 0)` makes `referenced()` IDs `[2, 1]`, `layout().sequence_order == [2, 1, 3]`, and `top_level()` IDs `[3]`.
  - Then add:
    - `the_order_round_trips_through_the_layout` (Review Focus 5): a layout with `sequence_order: vec![2, 1, 3]` encodes to JSON holding `"sequenceOrder":[2,1,3]`, and `EditorLayout::decode` of it gives the same order. A layout JSON without the key decodes to `[]`, and one whose value is `"x"` decodes to `[]`.
    - `choosing_a_sequence_starts_the_trail_over`: on `editor_fake()`, `open_reference` on Groove's block (trail `[3]`), then `choose(Some(1))`: `selected_seq() == Some(1)` and `navigation()` is empty.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test sequences`. Expected: FAIL (no `sequences` module).
- [ ] **Step 3: Implement** `sequences.rs`, the layout field and `choose`.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app`. Expected: PASS, the layout tests included.
- [ ] **Step 5: Commit** `sequences: the sections, the saved order and choose`.

### Task 2: New, Duplicate, Rename and Delete in the app

**Files:**
- Modify:
  - `crates/vizdaw-app/src/sequences.rs`
  - `crates/vizdaw-app/src/session.rs` (shared): `DocSession` gains `fn new_sequence_from_template(&self, name: String, template: SequenceTemplate) -> Result<DocSnapshot, VizError>;`. `impl DocSession for Session` forwards to `Session::new_sequence_from_template`.
  - `crates/vizdaw-app/src/testing.rs` (shared): `FakeSession` records `(name, template)` and returns the bumped snapshot as `edit` does. `pub fn templates(&self) -> Vec<(String, SequenceTemplate)>`.
  - `crates/vizdaw-app/src/document.rs` (shared): `DocumentModel` gains `pub(crate) renaming_seq: Option<u64>`, `pub(crate) rename_draft: String` and `pub(crate) pending_delete: Option<u64>`. In `apply`, after the shown-sequence fallback, `renaming_seq` is cleared, with `end_text_editing(RENAME_OWNER)`, when its sequence is gone (`M/DocumentModel.swift:989-991`).
- Test: `crates/vizdaw-app/tests/sequences.rs` (append)

**Interfaces:**
- Consumes: Task 1; `DocumentModel::{edit, apply, report, begin_text_editing, end_text_editing, gesture_open, set_status}`.
- Produces:
  - `pub const NEW_SEQUENCE: &str = "New Sequence";` (`S/SequenceSidebar.swift:28`)
  - `pub const RENAME_OWNER: &str = "sequence-name";` (the text-editing owner).
  - `impl DocumentModel`:
    - `pub fn duplicate_sequence(&mut self, seq: u64)` (`M/DocumentModel+Sequences.swift:55-57`): `SequenceEdit::Duplicate { seq }`.
    - `pub fn unique_name(&self, base: &str) -> String` (`:60-65`): `"<base> <n>"` with the smallest `n ≥ 1` not taken. It always numbers.
    - `pub fn new_sequence(&mut self, template: SequenceTemplate)` (`:99-111`): the name is `unique_name("Sequence")`. On success it `apply`s and `choose`s the sequence not in the IDs before. On error it `report`s and changes nothing else. With a drag open it sets the status `GESTURE_OPEN` and sends nothing, as every edit does.
    - `pub fn begin_rename(&mut self, seq: u64)` (`M/DocumentModel.swift:638-641`): the draft is the name, and `begin_text_editing(RENAME_OWNER)`.
    - `pub fn rename_draft(&self) -> &str`, `pub fn set_rename_draft(&mut self, text: &str)` and `pub fn renaming_seq(&self) -> Option<u64>`.
    - `pub fn cancel_rename(&mut self)` (`:643`).
    - `pub fn commit_rename(&mut self)` (`:647-655`): ends editing. It trims whitespace and newlines and sends `SequenceEdit::Rename { seq, name }` only when the result is non-empty and differs from the current name.
    - `pub fn request_delete(&mut self, seq: u64)` (`M/DocumentModel+Sequences.swift:166-173`): a used sequence sets `pending_delete`; an unused one sends `Delete { seq, delete_references: false }`.
    - `pub fn pending_delete(&self) -> Option<u64>`, `pub fn cancel_delete(&mut self)` and `pub fn confirm_delete(&mut self)` (`:175-179`): `Delete { seq, delete_references: true }` for the pending one.

- [ ] **Step 1: Write the failing tests**, appended to `tests/sequences.rs`. Port each by name:
  - `duplicate_is_a_command` (`T/SidebarTests.swift:22-27`).
  - `a_new_sequence_from_a_template_is_selected` (`:29-37`): `bump` a snapshot with `seq(4, "Sequence 1", true, 0)` appended, then `new_sequence(DrumKit)`. `templates() == [("Sequence 1", DrumKit)]` and `selected_seq() == Some(4)`.
  - `new_names_skip_taken_ones` (`:39-44`): with "Sequence 1" present, `unique_name("Sequence") == "Sequence 2"`.
  - `deleting_a_used_sequence_asks_first` (`:68-79`, Review Focus 1): `request_delete(1)` sets `pending_delete() == Some(1)` and sends nothing; `confirm_delete()` sends `Delete { seq: 1, delete_references: true }`; `request_delete(3)` sends `Delete { seq: 3, delete_references: false }` and `pending_delete()` is `None`.
  - `blank_or_unchanged_rename_sends_no_command` (`T/DocumentModelTests.swift:130-144`): `begin_rename(1)` gives the draft "Beat" and `transport_keys_enabled()` false; a commit of "   " sends nothing and gives it back true; "Beat" sends nothing; "  Kit " sends `Rename { seq: 1, name: "Kit" }` only.
  - Then add:
    - `cancel_delete_sends_nothing`: `request_delete(1)`, `cancel_delete()`, then `confirm_delete()`: no edit.
    - `a_rename_of_a_sequence_that_is_gone_is_dropped` (Review Focus 2): `begin_rename(1)`, then `bump` a snapshot without sequence 1 and `undo()`. `renaming_seq()` is `None`, `transport_keys_enabled()` is true, and a later `commit_rename()` sends nothing.
    - `a_refused_template_says_why`: `refuse_next("new_sequence_from_template", VizError::Model { message: "no" })`, then `new_sequence(Empty)`. `selected_seq()` is unchanged, and the alert or status carries "no", as `report` shows any refusal.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test sequences`. Expected: FAIL.
- [ ] **Step 3: Implement.** `refuse_next` must know the call name `"new_sequence_from_template"`; follow the fake's existing pattern for `duplicate_track`.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `sequences: new from template, duplicate, rename and delete`.

### Task 3: Comments, keyboard slots and the slot press in the app

**Files:**
- Modify:
  - `crates/vizdaw-app/src/sequences.rs`
  - `crates/vizdaw-app/src/document.rs` (shared): `pub(crate) comment_draft: Option<CommentDraft>` and `pub(crate) slot_draft: Option<KeySlotDraft>`.
- Test: `crates/vizdaw-app/tests/sequences.rs` (append) and `crates/vizdaw-app/tests/step_entry.rs` (append)

**Interfaces:**
- Consumes: Tasks 1–2; `core_control::bindings::{Keymap, Chord}`, `core_control::registry::find`, `DocumentModel::{step_entry_on, step_input, start_playing}`, `AlertItem::from_error`.
- Produces:
  - `#[derive(Debug, Clone, PartialEq, Eq)] pub struct CommentDraft { pub seq: u64, pub text: String }` (`:18-22`).
  - `#[derive(Debug, Clone, PartialEq, Eq)] pub struct KeySlotDraft { pub seq: u64, pub key: String, pub shift: bool, pub control: bool, pub option: bool, pub command: bool, pub problem: Option<String> }` with `pub fn slot(&self) -> Option<KeySlotRow>` (`:37-42`: the trimmed key, `None` when empty; bits shift 1, control 2, option 4, command 8).
  - `pub const COMMENT_OWNER: &str = "sequence-comment";` and `pub const SLOT_OWNER: &str = "sequence-slot";`.
  - `pub fn clash_message(slot: &KeySlotRow, holder: &str) -> String`: `format!("{} is the key of \u{201C}{}\u{201D}.", key_slot_text(Some(slot)), title)`, where `title` is `registry::find(holder).map_or(holder, |s| s.title)` (`M/KeyBindings.swift:138-140`, `M/DocumentModel+Sequences.swift:140`).
  - `pub fn slot_at(chord: Chord, sequences: &[SeqRow]) -> Option<u64>` (`M/KeyBindings.swift:201-207`): the first sequence whose slot's `Chord::of_slot(key, modifiers & 15)` is `chord`.
  - `impl DocumentModel`:
    - `pub fn begin_comment(&mut self, seq: u64)` (`:113-116`), `comment_draft(&self) -> Option<&CommentDraft>`, `set_comment_text(&mut self, text: &str)`, `cancel_comment(&mut self)` and `commit_comment(&mut self)` (`:118-122`: `SetComment { seq, comment: text }`, as typed). Begin calls `begin_text_editing(COMMENT_OWNER)`; commit and cancel end it.
    - `pub fn begin_slot(&mut self, seq: u64)` (`:124-133`), `slot_draft(&self) -> Option<&KeySlotDraft>`, `set_slot_draft(&mut self, d: KeySlotDraft)`, `cancel_slot(&mut self)` and `commit_slot(&mut self, keys: &Keymap)` (`:137-146`). A clash (`keys.slot_clash(key, modifiers)`) keeps the draft with `problem = clash_message(…)` and sends nothing. Otherwise the draft goes and `SetKeyboardSlot { seq, slot }` is sent (`None` clears). Begin calls `begin_text_editing(SLOT_OWNER)`; commit (on success) and cancel end it.
    - `pub fn press_slot(&mut self, seq: u64) -> Result<(), String>` (`:153-162`): with step entry on, `step_input(StepInputRow::Reference { seq })`, a refusal's message the `Err`. Otherwise `choose(Some(seq))`, then `start_playing(Some(0), None)`, a refusal's `AlertItem::from_error(&e, "").message` the `Err`.

- [ ] **Step 1: Write the failing tests.**
  - In `tests/sequences.rs`, port `comments_and_slots_are_commands` (`T/SidebarTests.swift:46-66`) with every edit: `SetComment { seq: 3, comment: "verse idea" }`, `SetKeyboardSlot { seq: 3, slot: Some(KeySlotRow { key: "a", modifiers: 4 }) }`, `SetKeyboardSlot { seq: 3, slot: None }`. Both drafts end `None`. Use `Keymap::default()`.
  - Then add to `tests/sequences.rs`:
    - `a_slot_that_is_a_commands_key_is_refused` (`T/StepEntryTests.swift:149-167`, Review Focus 3):
      - "s" with command: `problem == Some("⌘S is the key of “Save”.")`, no edit;
      - the same draft with command off and control on commits, and the draft goes;
      - "=" plain: "= is the key of “Tie”.";
      - "q" with command: "⌘Q is the key of “Quit VizDAW”." (`RESERVED`);
      - the last edit is `SetKeyboardSlot { seq: 3, slot: Some(KeySlotRow { key: "s", modifiers: 2 }) }`.
    - `the_slot_and_comment_drafts_hold_the_keyboard`: `begin_comment(3)` makes `transport_keys_enabled()` false and `cancel_comment()` true again; the same for `begin_slot(3)` and `cancel_slot()`.
    - `begin_slot_reads_the_saved_slot`: Song with slot `("g", 4)` gives a draft with key "g", option on and the rest off.
    - `a_slot_press_finds_its_sequence`: Groove with slot `("g", 4)`. `slot_at(Chord::of_slot("g", OPTION), …) == Some(2)`; `("g", OPTION | SHIFT)` and `("h", OPTION)` give `None`.
  - In `tests/step_entry.rs`, port `keyboard_slots_play_their_sequence_or_enter_a_reference` (`T/StepEntryTests.swift:139-147`, Review Focus 4) on that file's demo setup:
    - `press_slot(1)` is `Ok`, `selected_seq() == Some(1)`, and `plays_from().last() == Some(&(1, 0, None))`;
    - stop as that file's tests do, `choose(Some(3))`, start step entry, then `press_slot(1)` is `Ok`;
    - the last of `step_inputs()` is `Reference { seq: 1 }`, and `selected_seq() == Some(3)`: entered, not played.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test sequences --test step_entry`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `sequences: comments, keyboard slots and the slot press`.

### Task 4: The Sequences pane's list in GPUI

**Files:**
- Create: `crates/vizdaw-gpui/src/sequences_pane.rs`
- Modify:
  - `crates/vizdaw-gpui/src/lib.rs`: `mod sequences_pane`.
  - `crates/vizdaw-gpui/src/shell.rs` (shared):
    - the pane content (`:2150-2175`) gains `else if view == PaneView::Sequences { crate::sequences_pane::render(self, &mut scope.container(), window, cx) }` before the final `panes::content`;
    - `DocumentWindow` gains `pub(crate) sequences: crate::sequences_pane::PaneState` (the rename field and its subscriptions, the open menu, the drag).
  - `crates/vizdaw-gpui/src/panes.rs` (shared): `note`'s fallback comment says the Sequences view draws itself (`crate::sequences_pane`).
- Test: `crates/vizdaw-gpui/tests/sequences_pane.rs` (new; its setup copied from `tests/inspector_pane.rs:22-60`, taking a fake)

**Interfaces:**
- Consumes: Tasks 1–3, `TextInput`, `RegistryScope::{control, control_with, control_selected}`, `sheet_host::with_help`.
- Produces:
  - `pub const KEY_SLOT_HELP: &str = "Keyboard slot";` (`S/SequenceSidebar.swift:105`)
  - `pub fn uses_help(n: u32) -> String`: `format!("Used by {n} reference(s)")` (`:112`).
  - `pub fn row_value(r: &SeqRow) -> String`: the non-empty parts of the comment, `key_slot_text`, and `uses_help` (when `use_count > 0`), joined by ", " (Ruling 4).
  - `pub const NAME_PLACEHOLDER: &str = "Name";` (`:81`)
  - `#[derive(Default)] pub(crate) struct PaneState { … }`.
  - `pub(crate) fn render(view: &mut DocumentWindow, scope: &mut RegistryScope, window: &mut Window, cx: &mut Context<DocumentWindow>) -> AnyElement`:
    - a scrolling column; each section a `header` (`TOP_LEVEL`, then `USED_AS_REFERENCE`) and its rows. A section with no rows shows its header only, as Swift's `List`.
    - Each row registers `control_selected("row", name, true, Some(&row_value(r)), r.id == selected_seq)`. The slot carries help `KEY_SLOT_HELP` and the capsule `uses_help(n)`.
    - A click runs `choose(Some(id))`. A double-click on the row runs `begin_sequence_rename(id, …)`.
    - The renamed row draws the field in place of the name, registered `"textfield"` `NAME_PLACEHOLDER` with the draft as its value.
  - `impl DocumentWindow`:
    - `pub(crate) fn begin_sequence_rename(&mut self, seq: u64, window, cx)`: a commit of any rename already open, then `begin_rename(seq)`, then the field with the name, focused with its text selected. Confirm (Return) and blur commit; Cancel (Esc) cancels. The field goes in each case.
    - When the model's `renaming_seq()` becomes `None` (a commit from elsewhere, or `apply` dropped it), the field goes in the window's model-change hook, not in render.

- [ ] **Step 1: Write the failing tests** in `tests/sequences_pane.rs`. Each sets the left pane to Sequences with `update_layout`.
  - `the_list_has_two_sections_with_uses` (README 28): on `demo_fake()`, the registry has header "Top-level", then row "Song" selected; header "Used as reference", then rows "Beat" and "Groove". Groove's value is "Used by 2 reference(s)" and Beat's "Used by 1 reference(s)".
  - `a_row_shows_its_comment_and_slot`: Groove with comment "verse idea" and slot `("a", 4)` has the value "verse idea, ⌥A, Used by 2 reference(s)", and the text "⌥A" carries help "Keyboard slot".
  - `the_saved_order_orders_each_section`: with `sequence_order: [2, 1, 3]`, the "Used as reference" rows are Groove, then Beat.
  - `a_click_shows_the_sequence`: a click on "Beat" makes `selected_seq() == Some(1)` and its row selected. After `open_reference` on Groove's block, a click on "Song" empties the trail.
  - `opening_a_reference_selects_its_row` (README 30's sidebar half): `open_reference` on Groove's block selects row "Groove".
  - `a_double_click_renames_in_place`: double-click "Beat", select all, type "Kit", "enter": one edit `Rename { seq: 1, name: "Kit" }`. Double-click again, type "x", "escape": no new edit.
  - `clicking_another_row_commits_the_rename_to_the_first` (Review Focus 2): double-click "Beat", type "Kit" without Return, then click "Groove". The last edit is `Rename { seq: 1, name: "Kit" }`, no edit names 2, and Groove is shown.
  - `the_transport_keys_wait_while_a_name_is_typed`: with the field focused, `transport_keys_enabled()` is false; after "enter" it is true.
  - `a_row_click_acts_on_its_own_window` (10e Outcome 5): two documents on two `demo_fake()`s. A rename in A reaches A's fake only, and a click in B changes only B's shown sequence.
  - `the_list_reads_nothing_per_frame` (10e Outcome 6): after `run_until_parked`, draw ten frames (`cx.refresh`). The fake's call count does not grow.
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test sequences_pane`. Expected: FAIL.
- [ ] **Step 3: Implement.** Follow `begin_rename`'s pattern (`shell.rs:1497-1523`) for the field.
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui --test sequences_pane --test panes`. Expected: PASS. A `panes.rs` test that expected "Sequences comes in a later version." now expects the header "Top-level".
- [ ] **Step 5: Commit** `sequences: the left pane's list and the in-place rename`.

### Task 5: The "+" and row menus, Delete…, and No Sequence

**Files:**
- Modify:
  - `crates/vizdaw-gpui/src/sequences_pane.rs`
  - `crates/vizdaw-gpui/src/arrangement.rs` (shared): with `selected_seq()` `None`, the arrangement area draws the "No Sequence" state in place of the lanes.
- Test: `crates/vizdaw-gpui/tests/sequences_pane.rs` (append) and `crates/vizdaw-gpui/tests/arrangement.rs` (append)

**Interfaces:**
- Consumes: Tasks 1–4, `cascade_menu::{CascadeEntry, cascade}`, `alerts::ask`, `sheet_host::{Ask, SheetButton, ButtonRole}`, `control::channel_on`.
- Produces (`sequences_pane.rs`), each citing `S/SequenceSidebar.swift`:
  - `pub const NEW_FROM_TEMPLATE: &str = "New from Template";` (`:60`), `EMPTY: &str = "Empty"` (`:61`), `DRUM_KIT: &str = "Drum Kit"` (`:62`).
  - `pub fn same_tracks_as(name: &str) -> String`: `format!("Same Tracks as {name}")` (`:65`).
  - `pub const RENAME: &str = "Rename"`, `DUPLICATE: &str = "Duplicate"`, `COMMENT: &str = "Comment\u{2026}"`, `KEY_SLOT: &str = "Keyboard Slot\u{2026}"`, `DELETE: &str = "Delete\u{2026}"` (`:118-124`).
  - `pub const DELETE_QUESTION: &str = "Delete this sequence and every reference to it?";` (`:43`), `DELETE_DETAIL: &str = "Other sequences use it; their references are removed too. Undo brings both back.";` (`:50`), and the buttons "Delete" (`ButtonRole::Destructive`) and "Cancel" (`ButtonRole::Cancel`) (`:47-48`).
  - `fn template_entries(view, cx) -> CascadeEntry`: the submenu `NEW_FROM_TEMPLATE` with `EMPTY`, `DRUM_KIT`, a separator, and `same_tracks_as` per `snapshot().sequences`, in snapshot order. Each runs `new_sequence`.
  - "+": a `button` at the pane's foot, labelled and with help `NEW_SEQUENCE` (`:35`). Its menu: `NEW_SEQUENCE` (`new_sequence(Empty)`), then `template_entries`.
  - The row menu, on a right-click: `RENAME` (`begin_sequence_rename`), `DUPLICATE`, `COMMENT`, `KEY_SLOT`, `template_entries`, a separator, `DELETE`.
  - Delete… runs `request_delete(seq)`. When `pending_delete()` is then set, it asks `DELETE_QUESTION` in this window. "Delete" runs `confirm_delete()` and "Cancel" `cancel_delete()`.
  - `arrangement.rs`: `pub const NO_SEQUENCE: &str = "No Sequence";`, `NO_SEQUENCE_DETAIL: &str = "Add a sequence to arrange tracks in.";` (`S/ArrangementPane.swift:27-28`), and a `button` `NEW_SEQUENCE` that runs `new_sequence(Empty)` (`:30`).

- [ ] **Step 1: Write the failing tests.**
  - In `tests/sequences_pane.rs`:
    - `plus_offers_new_and_the_templates`: a click on button "New Sequence" lists `["New Sequence", "New from Template"]`. Its submenu lists "Empty", "Drum Kit", then "Same Tracks as Beat", "Same Tracks as Groove", "Same Tracks as Song".
    - `drum_kit_makes_and_selects_sequence_1` (README 28): with a bumped snapshot adding `seq(4, "Sequence 1", true, 0)`, "Drum Kit" gives `templates() == [("Sequence 1", DrumKit)]` and row "Sequence 1" selected. "Same Tracks as Song" gives `SameLanesAs { seq: 3 }`.
    - `the_row_menu_offers_swifts_items`: a right-click on "Groove" lists `["Rename", "Duplicate", "Comment…", "Keyboard Slot…", "New from Template", "Delete…"]`, with a separator before "Delete…". "Duplicate" sends `Duplicate { seq: 2 }`.
    - `delete_of_an_unused_sequence_needs_no_question`: Delete… on "Song" sends `Delete { seq: 3, delete_references: false }`, and no prompt shows.
    - `delete_asks_for_a_used_sequence_and_cancel_keeps_it` (Review Focus 1): Delete… on "Beat" shows the prompt `DELETE_QUESTION` with `DELETE_DETAIL`. `simulate_prompt_answer("Cancel")` sends nothing. Again with "Delete" sends `Delete { seq: 1, delete_references: true }`.
    - `the_question_deletes_the_sequence_it_asked_about` (Review Focus 1): Delete… on "Beat", then a click on "Groove" before answering, then "Delete": the edit names 1.
    - `the_menus_act_on_their_own_window` (10e Outcome 5): two documents. Duplicate from A's menu reaches A's fake only.
  - In `tests/arrangement.rs`:
    - `no_sequence_offers_new_sequence`: a fake with no sequences shows text "No Sequence" and "Add a sequence to arrange tracks in.", and button "New Sequence" sends the template `Empty` named "Sequence 1".
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test sequences_pane --test arrangement`. Expected: FAIL.
- [ ] **Step 3: Implement.** Comment… and Keyboard Slot… call Task 6's `show` functions. Until Task 6 lands, they call `begin_comment` and `begin_slot` only.
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui`. Expected: PASS.
- [ ] **Step 5: Commit** `sequences: the + and row menus, Delete… and No Sequence`.

### Task 6: The Comment and Keyboard Slot sheets

**Files:**
- Create: `crates/vizdaw-gpui/src/sheets/sequence_comment.rs` and `crates/vizdaw-gpui/src/sheets/key_slot.rs`
- Modify:
  - `crates/vizdaw-gpui/src/sheets/mod.rs`: `pub mod sequence_comment; pub mod key_slot;`.
  - `crates/vizdaw-gpui/src/sequences_pane.rs`: Comment… and Keyboard Slot… call `show`.
- Test: `crates/vizdaw-gpui/tests/sheets.rs` (append)

**Interfaces:**
- Consumes: Task 3's drafts, `TextInput`, `sheets::audio_format::toggle`, `sheet_host::{Sheet, SheetButton, ButtonRole}`, `AppState`'s `keys.keymap()`. Follow `sheets/rename_take.rs` for a sheet with a field.
- Produces:
  - `sequence_comment.rs`:
    - `pub const TITLE: &str = "Comment";` (`S/SequenceSidebar.swift:135`)
    - `pub const COMMENT_ON_CHANNEL: &str = "Comment opens a sheet: use the sequence menu by hand.";` (Ruling 3)
    - `pub fn show(view: &mut DocumentWindow, seq: u64, window, cx)`: under the channel it sets `COMMENT_ON_CHANNEL` and opens nothing. Otherwise `begin_comment(seq)`, then the sheet: the title, one field 320 wide holding the comment (labelled `TITLE`, Ruling 5), "Cancel" (Cancel; `cancel_comment`) and "Save" (Default; `set_comment_text` then `commit_comment`) (`:141-145`).
  - `key_slot.rs`:
    - `pub const TITLE: &str = "Keyboard Slot";` (`:166`)
    - `pub const KEY_PLACEHOLDER: &str = "Key (empty clears the slot)";` (`:168`)
    - `pub const SLOT_ON_CHANNEL: &str = "Keyboard Slot opens a sheet: use the sequence menu by hand.";` (Ruling 3)
    - `pub fn show(view: &mut DocumentWindow, seq: u64, window, cx)`: under the channel `SLOT_ON_CHANNEL`. Otherwise `begin_slot(seq)`, then the sheet, 320 wide (`:186`):
      - the field (placeholder `KEY_PLACEHOLDER`) holding the key;
      - the toggles "⌃", "⌥", "⇧", "⌘", in that order (`:171-174`);
      - the problem line, in `colors::error()`, when set (`:176-178`);
      - "Cancel" (Cancel; `cancel_slot`) and "Save" (Default). Save writes the field into the draft, then `commit_slot(keymap)`. The sheet closes only when the draft went.

- [ ] **Step 1: Write the failing tests** in `tests/sheets.rs`, on `demo_fake()` with the left pane on Sequences:
  - `comment_saves_the_typed_text`: Comment… on "Song", type "verse idea", click "Save": one edit `SetComment { seq: 3, comment: "verse idea" }`, and the sheet closes.
  - `comment_cancel_sends_nothing`.
  - `key_slot_saves_option_a` (README 28): Keyboard Slot… on "Song", type "a", toggle "⌥", Save: `SetKeyboardSlot { seq: 3, slot: Some(KeySlotRow { key: "a", modifiers: 4 }) }`.
  - `a_clashing_slot_keeps_the_sheet_open` (README 106): type "s", toggle "⌘", Save: the sheet stays, the text "⌘S is the key of “Save”." shows, and no edit. Toggle "⌘" off and "⌃" on, Save: the sheet closes and the slot is sent with `modifiers: 2`.
  - `an_empty_key_clears_the_slot`: on Groove with slot `("g", 4)`, clear the field and Save: `slot: None`.
  - `return_and_escape_in_the_key_field_save_and_cancel` (README 106's last sentence).
  - `under_the_channel_the_sheets_open_nothing`: no sheet, the status is `COMMENT_ON_CHANNEL` then `SLOT_ON_CHANNEL`, and no edit.
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test sheets`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui`. Expected: PASS.
- [ ] **Step 5: Commit** `sequences: the Comment and Keyboard Slot sheets`.

### Task 7: Reorder by drag

**Files:**
- Modify: `crates/vizdaw-gpui/src/sequences_pane.rs`
- Test: `crates/vizdaw-gpui/tests/sequences_pane.rs` (append)

**Interfaces:**
- Consumes: Task 1's `move_sequences`, GPUI `on_drag` and `on_drop` as `sheets/customize_transport.rs:241,327` use them.
- Produces: each row is draggable (`Dragged(SeqDrag { section: Section, index: usize })`). A drop on a row of the same section moves the dragged row before it, and a drop on the lower half of the section's last row moves it to the end: `move_sequences(&section_rows, &[from], to)`. A drop on the other section does nothing (`S/SequenceSidebar.swift:17,21`: each section has its own `onMove`).

- [ ] **Step 1: Write the failing tests.** Use the drag helper of `tests/customize_sheet.rs:189-207`.
  - `dragging_a_row_reorders_its_section_only` (README 28, Review Focus 5): drag "Groove" onto "Beat": the "Used as reference" rows are Groove, Beat; `sequence_order == [2, 1, 3]`; "Song" stays under "Top-level".
  - `a_drop_on_the_other_section_does_nothing`: drag "Song" onto "Beat": `sequence_order` is unchanged and no edit is made.
  - `the_order_marks_the_document_layout_only`: the drag makes no `edits()`, as Swift's `updateLayout`.
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test sequences_pane`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui`. Expected: PASS.
- [ ] **Step 5: Commit** `sequences: drag a row to reorder its section`.

### Task 8: Keyboard slots from the keyboard and `ui.key`

**Files:**
- Modify:
  - `crates/vizdaw-gpui/src/sequences_pane.rs`: `slot_pressed`.
  - `crates/vizdaw-gpui/src/shell.rs` (shared): in `key_down`, after the held-key branch and before the Escape check, one branch: when `slot_pressed` names a sequence, stop propagation and run `press_slot`. On `Err(why)` set the status to `why` (`S/KeyMonitor.swift:124-133`).
- Test: `crates/vizdaw-gpui/tests/keys.rs` (append)

**Interfaces:**
- Consumes: Task 3's `slot_at`-equivalent rule and `press_slot`, `menus::keystroke`, the keymap's `lookup`.
- Produces: `pub(crate) fn slot_pressed(k: &Keystroke, d: &DocumentModel, keys: &Keymap, reserve: bool) -> Option<u64>` (`M/KeyBindings.swift:174-207`):
  - `None` when a field has the keyboard (`!d.transport_keys_enabled()`) and the stroke has no ⌘ or ⌃ (`:178`).
  - Otherwise the first sequence whose slot's chord (`Chord::of_slot`), as a GPUI keystroke (`menus::keystroke`), is `k`, compared as `held_key` compares (`shell.rs:3045-3071`).
  - `None` when `keys.lookup(chord, d.step_entry_on(), reserve)` names a command: a command wins (`:179-196`, Ruling 6).
  - `ui.key` needs no change: `bound_command` (`control.rs:1697`) finds no command for a slot's key, so `deliver` sends it to the window, where `key_down` takes it.

- [ ] **Step 1: Write the failing tests** in `tests/keys.rs`, on `demo_fake()` with Beat's slot `("g", 4)`:
  - `a_slot_key_shows_and_plays_its_sequence` (README 106): "alt-g" makes `selected_seq() == Some(1)`, and `plays_from().last() == Some(&(1, 0, None))`.
  - `during_step_entry_a_slot_enters_a_reference` (Review Focus 4): with step entry on in Song, "alt-g" sends one step input `Reference { seq: 1 }`, and the shown sequence stays Song.
  - `a_slot_key_types_while_a_field_has_the_keyboard` (Review Focus 3): with a sequence rename field focused, "alt-g" plays nothing and the field's text changes.
  - `a_command_bound_to_the_key_wins_over_the_slot` (Review Focus 3): bind a command to ⌥G in the keymap; "alt-g" runs it and plays nothing.
  - `a_refused_slot_press_says_why`: with `refuse_next("play_from", …)`, "alt-g" sets the status to the refusal's message.
  - `a_slot_key_acts_on_its_own_window` (10e Outcome 5): two documents with the same slot; the key in B plays B's fake only.
  - `a_slot_reaches_the_window_through_ui_key`: `ui.key {key: "g", modifiers: ["option"]}` aimed at the window has the same effect as the first test.
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test keys`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui --test keys --test step_keys --test control`. Expected: PASS.
- [ ] **Step 5: Commit** `sequences: keyboard slots play or enter a reference`.

### Task 9: The e2e

**Shared files:** `crates/vizctl/tests/e2e_gpui.rs`. Append the two tests at its end, below `gpui_close_detail_closes_an_editor_window`. Any new helper goes at the very end.

**Files:**
- Modify: `crates/vizctl/tests/e2e_gpui.rs`. Reuse these helpers: `start_demo`, `App::start`, `temp_home`, `wait_for_undo`, `wait_for_state`, `wait_in_tree`, `wait_for_node`, `labelled_like`, `click_role`, `wait_for_role_value`, `wait_for_editor`, `count_like`; `core_engine::fixtures::Builder`, as `gpui_keys_drive_step_entry_and_locators` builds "Tune".
- Test: the same file.

**Interfaces:**
- Consumes: Tasks 1–8.

- [ ] **Step 1: Write the two e2e tests.** Each is `#[ignore = "needs a window server and VIZDAW_E2E_APP"]`, with a temp home. Neither clicks an arrangement-bar button.
  - `gpui_the_sequences_pane_makes_renames_and_deletes` (README 28, 30, 204):
    1. `start_demo`. `ui.pane {pane: "left", view: "sequences", shown: true}`. The tree has header "Top-level" and "Used as reference"; row "Song" is selected; row "Groove" has the value "Used by 2 reference(s)".
    2. Click button "New Sequence", then `menuitem` "New from Template", then "Drum Kit": `wait_for_undo("New Sequence from Template")`. `state.get document`'s `selected_seq` is the new sequence named "Sequence 1", and its `lanes` hold "Drums".
    3. Right-click row "Sequence 1", then "Duplicate": `wait_for_undo("Duplicate Sequence")`, and a row "Sequence 1 copy" shows.
    4. Right-click row "Sequence 1 copy", then "Delete…": it is unused, so `wait_for_undo("Delete Sequence")` with no prompt, and the row is gone.
    5. Double-click row "Beat", `ui.key {text: "Kit\n"}`: `wait_for_undo("Rename Sequence")` and row "Kit" shows. `edit.undo`: row "Beat" again.
    6. Click row "Groove": `selected_seq` is Groove's ID.
    7. Right-click row "Groove", then "Comment…": no sheet (no `textfield` within 500 ms), and `state.get editor`'s status is `COMMENT_ON_CHANNEL`.
  - `gpui_keyboard_slots_play_and_enter_references` (README 106):
    1. Builder: a destination "Synth" (`builtin:synth`); sequence "Tune" with track "Keys"; sequence "Riff" with track "Lead" and one note. Run `SequenceCmd::SetKeyboardSlot { seq: riff, slot: Some(KeySlot { key: "g", modifiers: 4 }) }` and `SetComment { seq: riff, comment: "verse idea" }`. Save and `app.open`.
    2. `ui.pane` left Sequences: row "Riff" has the value "verse idea, ⌥G".
    3. `ui.key {key: "g", modifiers: ["option"]}`: `selected_seq` becomes Riff's ID and `state.get transport` is playing. `transport.play_stop`, then wait for stopped.
    4. Click row "Tune". `ui.key {key: "t"}` (step entry on, as `gpui_keys_drive_step_entry_and_locators`), then `wait_for_editor` until step entry is on.
    5. `ui.key {key: "g", modifiers: ["option"]}`: `wait_for_undo("Step Entry")`. Track "Keys" has `references == 1` in `state.get document`'s `lanes`, and `selected_seq` is still Tune's.
    6. `ui.key {key: "t"}` turns step entry off.
- [ ] **Step 2: Run** each e2e on the Mac (the Global Constraints command, under the 2400-second alarm), in the foreground. Expected: PASS. When a step fails for an app reason, fix the app with a test that fails first, not the e2e.
- [ ] **Step 3: Commit** `e2e: the Sequences pane and keyboard slots`.

### Task 10: The checklist, manual checks and backlog

**Shared files:** all three docs. Edit only the rows and lines named.

**Files:**
- Modify:
  - `docs/superpowers/specs/2026-11-22-parity-checklist.md`
  - `docs/testing/manual-checks.md`
  - `docs/feature-backlog.md`

- [ ] **Step 1: Checklist** (Mac cells only; the Linux cells are the controller's post-CI tick):
  - **Sheets:**
    - "Comment (`CommentSheet`)" (:434): "S10n (`sheets` tests; never under the channel; on screen: M39)".
    - "Key slot (`KeySlotSheet`)" (:435): "S10n (`sheets` tests, `gpui_keyboard_slots_play_and_enter_references`; never under the channel; on screen: M39)".
  - **Alert** "Delete this sequence and every reference to it?" (:450): "S10n (`sequences_pane` tests; on screen: M39)".
  - **README headings**, each Mac cell gaining an "S10n (…)" part:
    - "Editors (plan 4a)": replace "28 and the sidebar halves of 29–30: later, Sequences pane" with "28 and 30's sidebar half: S10n (`gpui_the_sequences_pane_makes_renames_and_deletes`; on screen: M39)".
    - "Keys and step entry (plan 4f)": "S10n (106: `gpui_keyboard_slots_play_and_enter_references`; on screen: M39; the rest: open)".
    - "Window, main views and panes (plan 7a)": replace "Sequences: later" with "204's Sequences view: S10n (`gpui_the_sequences_pane_makes_renames_and_deletes`)".
- [ ] **Step 2: Manual checks.** M38 and L44 belong to slice 10m, and 10o takes the pair after this slice's. Check first that M39 and L45 are free.
  - **M39 (Mac)**, README 28, 30, 32's Delete… half and 106, in the GPUI app:
    - The Sequences view: the uses counts; drag Groove above Beat, Save, close and reopen; Comment… and Keyboard Slot… (Option and "a"); Duplicate; "+" › New from Template › Drum Kit, then Same Tracks as Song; Delete… on Beat (asks), then ⌘Z; double-click a name to rename, with Return, Esc and a click away.
    - Open a List window on Beat, then Delete… Beat: the window closes.
    - Keyboard slots: Option-G on Groove plays it from its start; in step entry in Song it enters a reference; the refusals ⌘S, Delete, 4 and ⌘Q.
    - Delete every sequence: "No Sequence" and its button.
    - Each of the six themes.

    Expected: as README 28, 30, 32 and 106 say; every change is one undo; the order survives the reopen; every theme is legible.
  - **L45 (Linux, XWayland):**
    - the "+" menu and its New from Template ▸ submenu near the pane's bottom edge;
    - the row menu near the window's left edge;
    - the delete question as GPUI's in-window prompt;
    - a slot with ⌘ pressed as Ctrl, and a slot with ⌥;
    - the rename field with an input method active.

    Expected: the menus stay on screen; the prompt's Delete and Cancel work; the slots play their sequence; the name takes the typed text.
- [ ] **Step 3: Backlog:**
  - Add "The Sequences pane: Not in this slice" with each item of this plan's "Not in this slice" list.
  - Add "Keyboard slots on Linux: ⌃ and ⌘ are both Ctrl" (Ruling 7).
  - Add a "GPUI slice 10n: review leftovers" row for the minors found in review.
- [ ] **Step 4: Fill the Outcome** section of this plan (tasks, commit range, controller rulings), as 10m's.
- [ ] **Step 5: Commit** `docs: slice 10n checklist, manual checks and backlog`.

## Not in this slice

Each gets a backlog row (Task 10).
- **A multi-line comment editor.** The comment field is one line, and Return saves (Ruling 5). Swift's `TextEditor` took newlines.
- **Keyboard slots in the Mixer window and the plug-in windows.** Swift's key monitor took a slot in any window of the document. Here the document window and its torn-off editor windows take it.
- **Committing a sequence rename on a view switch** (`M/ViewCommands.swift:180`). Here the rename commits on Return, blur, a row click, Save, Close and Quit.
- **Moving several rows in one drag.** Swift's `onMove` took a set; GPUI's drag moves one row.
- **Control ids for the sidebar** (New, Duplicate, Rename, Delete, Comment, Slot). Swift had none (Ruling 3).
- **A slot for a sequence in `state.get document`**, which would be a core change.
- **The List editor's double-click on a reference row** (from slice 10m; `T/ListEditorModelTests.swift:161-171`).
- **A slot saved on a key a later default took** (`M/KeyBindings.swift:181-186`, the yield rule). Ruling 6.

## Rulings made while planning

1. **Scope.** The slice is the audit's Sequences pane row and README 106's keyboard slots, plus the "No Sequence" state that deleting the last sequence now reaches. Ten tasks.
2. **The pane is the left pane's Sequences view only**, as Swift's (`S/DocumentShell.swift:231`). There is no separate sidebar.
3. **No new control ids, and the two sheets open nothing under the channel.** Swift's sidebar had no control commands. The channel reaches rows, "+" and the row menu by `ui.click`, as it reaches the block menu. Comment… and Keyboard Slot… set "Comment opens a sheet: use the sequence menu by hand." and "Keyboard Slot opens a sheet: use the sequence menu by hand.", by slice 10i Ruling 3 and 10m Ruling 6. The delete question still shows under the channel, as every app question does (`alerts.rs:119-121`). So the e2e deletes only an unused sequence; the GPUI tests answer the question.
4. **A row is registered as `row`, labelled with its name, with its comment, slot and uses joined by ", " as its value.** Swift's row was one combined accessibility element (`S/SequenceSidebar.swift:116`). The joined value keeps the tree readable for the e2e.
5. **The comment field is one line, and Return saves.** GPUI's `TextInput` is single-line. The row shows one line of the comment anyway (`:97`).
6. **A command wins over a slot, and there is no yield rule.** Swift let a slot keep a key a later yielding default took (`M/KeyBindings.swift:181-186`), for projects saved before that default. 27.1 keeps no Swift compatibility, and `commit_slot` refuses any key a command holds. So a slot meets a command only when the user binds that command later, and then the command wins, as Swift's route does.
7. **On Linux a slot's ⌘ is Ctrl**, as every menu key. A ⌃ slot and a ⌘ slot on the same key are then the same press; the first sequence in snapshot order wins. This goes to the backlog.
8. **Rename goes through `EditCommand::Sequence { Rename }`**, not a session call of its own as Swift's `renameSequence`. A refusal is the status line, as every edit's.
9. **`choose` starts the reference trail over** (`M/DocumentModel.swift:633-636`), which slice 10m Ruling 4 left for the sidebar.

## Controller decisions

- Ruling 3: confirm that the Comment and Keyboard Slot sheets open nothing under the channel, with those two strings, or ask for them to open.
- Ruling 5: confirm the one-line comment field, or ask for a multi-line editor in this slice.

## Outcome

Nine tasks plus this docs task (627f8249 plan commit; implementation ec69f37c..5b5b0528, then this docs commit), each task reviewed; every review clean, Task 7 after one fix round. Controller rulings, with their cost if wrong:

1. Planning rulings 1-9 stand as written. The Comment and Keyboard Slot sheets open nothing under the channel (two strings) and the comment field is one line; both confirmed by the controller. Cost if wrong: two strings, and a later multi-line editor.
2. Preflight: Task 8 reuses Task 3's `slot_at`; Task 4's rename field syncs its draft on every change and the rename also commits on Save, Close and Quit; Task 3's and Task 5's drafts have no sheet until Task 6 (an accepted intermediate). Cost if wrong: rework in that task.
3. Task 5: Delete… asks under the channel like every app question, and the "+" menu opens above its button so hover does not open the submenu. Cost if wrong: none.
4. Task 7: a drop on a row's lower half inserts after the row, as SwiftUI's `onMove` does (the brief said before); fixed in one round. Cost if wrong: one line.
5. Task 8: off macOS a slot's ⌘ is Ctrl, so a ⌃ slot is unreachable on Linux and a ⌃G command can lose to a ⌘G slot; a backlog row. The Linux branch type-checks but runs only in CI. Cost if wrong: a slot that does not fire on Linux.
6. Task 9: the real `state.get` field is `references`, not the preflight's guess. Cost if wrong: none.
7. Task 10: backlog rows for the "Not in this slice" items, the Linux slot gap and the slice's review leftovers; M39 and L45 hold the by-hand checks; `same_tracks_as` regained its doc comment. The checklist's Linux cells wait for CI. Cost if wrong: none.
