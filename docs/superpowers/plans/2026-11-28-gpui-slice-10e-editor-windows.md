# 27.1.0 Slice 10e: Torn-off editor windows (Piano Roll, List, Strip Chart and Drum Grid in windows of their own) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The GPUI app has the Swift app's torn-off editor windows.
- Editors › Open Piano Roll / List / Strip Chart / Drum Grid in Window (⌥⌘1–⌥⌘4, Ctrl+Alt+1–4 off macOS) open a window on the bottom pane's target, else the selection's. From a key editor window they open one on that window's target.
- The bottom pane's header has "Open in Window": it tears the editor off and closes the pane's detail.
- An editor window is titled "‹editor› — ‹project›". It has an "Editor" picker, the target's title, the editor and the status line. While it is key, ⌘1–⌘4 switch that window's editor, not the pane's.
- Each window has its own editor: its target, piano roll tracks, list filter and cursor, Strip Chart rows and chosen track, drum row selection, scroll and stroke. The bar settings and the zoom stay per editor kind, as in Swift.
- A stroke ends with no undo step when its window loses focus, closes, switches editor or loses its target.
- The Drum menu acts on the grid last pressed in, and Insert Event on the list last focused.
- The windows, with their frames, are saved with the project and open again with it. A window whose sequence or track goes closes.

**Architecture:**
- **Swift's model is ported as it was** (`M/EditorModel+Windows.swift`, `M/DocumentModel.swift:328-493`, `S/EditorWindows.swift`):
  - The layout gains `windows: [TornWindow]`, each with an ID, a `DetailState` and a frame.
  - Each editor keeps one model per *slot*: the pane, or a window.
  - A slot's model is made when the slot shows that editor. It is dropped, stroke cancelled and note silenced, when the slot stops showing it.
- **App (`vizdaw-app`).**
  - `editor/windows.rs` (new) holds the layout half: `TornId`, `TornWindow`, `DetailSlot`, decoding, tear-off, close, kind, target, frame and prune.
  - `editor/slots.rs` (new) holds `SlotModels<T>`, the per-slot store.
  - One hook, `DocumentModel::slots_changed(before)`, replaces 10d's `detail_changed(before)`. Every layout change that can move a slot calls it: the pane's open and close, every window operation, and prune.
  - The editors' `DocumentModel` methods take the slot as their first argument, as 10c's `ChartSlot` methods already do. `ChartSlot` gains `Window(TornId)` (10c Ruling 12).
- **GPUI.** An editor window is a `DocumentWindow` of kind `WindowKind::Editor(TornId)`, as the Mixer window is a `DocumentWindow` of kind `Mixer` (Ruling 1).
  - It reuses the window's menu bar, actions, keys, status line and every editor's event handlers. Its four editor views are built with its slot.
  - `editor_windows.rs` (new) opens, finds and reopens them.
- **Nothing new in the core.** `TornRow` (`core-ffi/src/control.rs:666`) and the four `editors.*_window` registry commands (`core-control/src/registry.rs:2852-2878`) exist already.

**Tech Stack:** Rust 2024; GPUI at the slice 1 pin; `core-ffi` (`control::TornRow`), `core-control`, `core-engine` fixtures (e2e), `vizctl`.

**Spec:** `docs/superpowers/specs/2026-11-20-cross-platform-27-1-design.md`.
- Torn-off editors: the editors spec's §3.7 (`docs/superpowers/specs/2026-10-16-editors-design.md`), Plan 4b Rulings 18 and 22, Plan 4d Ruling 21 and Plan 4e Ruling 2.
- Parity rows in `docs/superpowers/specs/2026-11-22-parity-checklist.md`:
  - `editors.piano_roll_window`, `editors.list_window`, `editors.strip_chart_window` and `editors.drum_grid_window` (:77-80)
  - "Torn-off editor: Piano Roll / List / Strip Chart / Drum Grid" (:383-386)
  - the torn-off halves of README rows "Strip Chart and automation (plan 4d)" (:505) and "Drum grid (plan 4e)" (:507)
- Swift sources, all at tag `swift-parity-baseline`. Read them with `git show "swift-parity-baseline:<path>"`, quoted (zsh reads `:a` as a history modifier).
  - `S/` = `app/Sources/VizDAW/`, `M/` = `app/Sources/VizDAWAppModel/`, `T/` = `app/Tests/VizDAWAppModelTests/`.
  - The files:
    - `S/EditorWindows.swift`
    - `M/EditorModel+Windows.swift`
    - `M/EditorTypes.swift:157-169` (`TornWindow`)
    - `M/DocumentModel.swift:328-515` (per-slot models, `activeDrumGrid`, `activeList`)
    - `S/DetailPane.swift`
    - `S/AppCommands.swift:36-44,191-213`
    - `M/ControlCommands.swift:291,634-635,945`
  - The tests:
    - `T/LayoutTests.swift:25-85`
    - `T/TornFocusTests.swift`
    - `T/StripChartModelTests.swift:233-264`
    - `T/DrumGridModelTests.swift:73-105`
    - `T/DrumGridViewTests.swift:45`
    - `T/ListEditorViewTests.swift:169-214`
    - `T/ListEditorModelTests.swift:100-109,311-330`
    - `T/PianoRollModelTests.swift:183-208`
    - `T/KeyboardTests.swift:59-71`
    - `T/EditorModelTests.swift:172-182`
  - The Swift e2e is `crates/vizctl/tests/e2e.rs:340-408`. It ran the drum grid in a torn window.
  - The README's manual steps are `app/README.md`: 32 (:322-330), 43 (:405-414), 49 (:451-453), the list half of 59 (:527-529), the window halves of 67 (:647-649), 80 (:746-753) and 96 (:856-860), and 208 (:1992-1993).
  - Every string below is copied from those files; cite the file:line next to each constant.

## Global Constraints

- **Rules from slices 7a–10d that still apply:**
  - The Swift app is retired: match its behaviour, but don't keep compatibility with it. This includes its `ui.json` (Ruling 3).
  - Use Swift's exact strings, citing file:line. This includes the "—" (U+2014) in "Piano Roll — Untitled".
  - The UI says "track", never "lane".
  - No vendor or DAW brand names in repo text (Opcode, Logic, Apple beyond platform facts, Midas, Soundcraft, NI/Native Instruments, Microsoft, Ableton, Steinberg/Cubase, ROLI). Licence notices are exempt.
  - GPUI tests press `secondary-` keys.
  - Linux CI runs the GPUI tests and the e2e on the offline backend, and every 10e test must pass there.
- **Keys off macOS** follow the codebase's existing mapping (10b Outcome 3):
  - ⌥⌘1–⌥⌘4 are Ctrl+Alt+1–4. GPUI tests press `secondary-alt-1`.
  - ⌘1–⌘4 are Ctrl+1–4.
- **Before every commit:** `export PATH="$HOME/.cargo/bin:$PATH"`, then `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and the tests the task names. CI stops at Format.
- **Disk:** `target/debug` fills the disk. When `df -h .` shows less than 20 GB free, run `cargo clean -p vizdaw-gpui -p vizdaw-app` before building.
- **Running the e2e on the Mac:** `cargo build -p vizdaw-gpui -p vizdaw-scan`, then `VIZDAW_E2E_APP=target/debug/vizdaw-gpui VIZDAW_AUDIO=offline cargo test -p vizctl --test e2e_gpui -- --ignored --exact <name>`.
- **Safety:**
  - Never launch the app against the real home directory: tests use `temp_home()`.
  - No GUI or computer-use tools.
  - Never kill a process you did not start.
  - Never commit `.DS_Store`, `.superpowers/`, generated FFI files, `target/` or brand assets. This slice adds no FFI.
- **Commit trailers:**
  ```
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01F7df6grqTdqHgc2d2X359P
  ```
- **Seams:** no app or GPUI unit test opens a real session. They use `FakeSession`:
  - `editor_fake()`: sequence 3 with Groove 30 and Chords 31 (event 1), and sequence 2 with track 20.
  - `roll_fake()`: Chords 31 with notes 1 and 2, and Bass 32.
  - `drum_fake()`: Drums 40 with Kick and Snare, Perc 41 with Clap, Groove 30 and Vocals 42.
  - Edits are read through `tests/support`'s `edit_calls(&f)`.
- **No wall-clock timing in tests.** Recent CI flakes came from it (`automation::a_landed_cycle_is_heard_soon_after_the_wrap`, backlog row "Flaky dls test…").
  - No test asserts on elapsed time, uses a fixed sleep, or relies on a frame or a window event arriving within a deadline.
  - GPUI tests advance with `run_until_parked`, and app tests with explicit calls.
  - Window activation and bounds changes are driven by `VisualTestContext` (`deactivate_window`, `simulate_resize`) and then `run_until_parked`.
  - The e2e waits on state with a deadline: the `wait_in_tree`/`wait_for_*` helpers up to `WAIT_MS`. Each new wait loop polls a condition the same way. It never sleeps a fixed time in place of a condition, and never asserts a duration.
- **The look:** theme tokens only (`crate::arrangement::colors`, `transport_bar::colors`, `strip_palette::tokens()`). `no_source_file_keeps_a_colour_literal` stays green.
- **Nothing per frame touches the session** beyond what the pane's editors already read. Each slot's caches are its own, keyed as the pane's are. A window that is drawn but not changed reads nothing new.
- **Out of scope:**
  - The Audio Editor (`editors.audio_editor`).
  - Swift's `aWindowThatNeverDrewSnapshotsItsRowsAndCells` (`T/DrumGridViewTests.swift:132-157`). It tests AppKit layer contents. GPUI draws a window for `ui.screenshot` and keeps `ui.tree` from its last frame. The e2e reads the tree of a window that is not key instead (Task 7, Ruling 11).
  - List "Apply to All Lists" and "Save as Default" (`T/ListEditorModelTests.swift:108-111`). They are not in the GPUI list yet. Only "a new list starts from the default" is ported.
- **Review pace:** fix crashes, data loss and wrong overwrites. Log other edge cases to the backlog.

## Review Focus

1. **A stroke that outlives its window or its editor.** Each of these leaves no open session edit and no undo step, and cancels only that slot's gesture. A stroke open in another slot stays open (the serial guard of 10c Outcome 5 and 10d):
   - the window loses focus
   - the window is closed by the user
   - the window switches editor (⌘1–⌘4 or its picker)
   - the window's target is pruned (its track deleted, or an undo)
   - the document closes

   Tests:
   - `a_chart_whose_slot_stops_showing_one_goes` and `a_window_grid_that_stops_showing_drops_its_stroke` (Task 2)
   - `a_closing_window_silences_its_roll` (Task 3)
   - `a_window_stroke_ends_when_the_window_loses_focus` and `closing_a_window_mid_stroke_leaves_no_undo_step` (Task 6)
   - `a_pane_stroke_survives_a_window_switching_editor` (Task 6)
2. **Edits landing in the wrong slot (wrong overwrite).** An edit made in a window goes to that window's target and state, never the pane's, and the other way round:
   - Strip Chart rows
   - piano roll shown tracks
   - list filter and cursor
   - drum selection
   - a "Choose a Track" pick

   The Drum menu acts on the grid last pressed in, and Insert Event on the list last focused. A stale `TornId` (a closed window) is a no-op, never a panic.

   Tests:
   - `a_torn_window_has_its_own_strip_chart` and `the_drum_menu_acts_on_the_grid_last_pressed_in` (Task 2)
   - `a_torn_window_roll_writes_to_its_window` and `a_window_list_and_the_pane_list_keep_their_own_filter` (Task 3)
   - `stale_window_ids_do_nothing` (Task 1)
   - `the_window_drum_grid_paints_its_own_target` (Task 6)
3. **A hostile or old `ui.json`.** These read entry by entry and never panic. Ten thousand windows open at most `MAX_WINDOWS`:
   - `windows` not an array
   - an entry without `id` or `detail`
   - a Swift UUID string id
   - a duplicate id
   - an unknown kind
   - a frame of three numbers, a negative or zero size, or `1e308`
   - 10 000 entries

   Tests: `windows_decode_tolerantly` (Task 1); `ten_thousand_saved_windows_open_at_most_sixteen` (Task 5).
4. **The ⌘ keys and the menu in the right window.**
   - With an editor window key, ⌘2 switches that window and leaves the pane alone, and ⌥⌘1 copies that window's target.
   - From the document window, ⌘2 switches the pane.
   - The control channel aimed at an editor window does as its menu does.
   - Space plays and ⌘Z undoes in an editor window (README 43).

   Tests: `the_command_keys_act_on_the_window_that_is_key` and `space_and_undo_work_in_an_editor_window` (Task 6); `commands_aimed_at_an_editor_window_act_on_it` (Task 4).
5. **Windows and the project's life.**
   - Closing the project closes its windows but keeps them in the layout.
   - Closing one by hand removes it.
   - Reopening opens each one at its saved frame, or 720 × 420 centred.
   - Asking again for an open window brings it to the front, never a second (`S/EditorWindows.swift:17-20`).
   - Moving one marks nothing dirty.

   Tests:
   - `closing_the_project_keeps_its_windows_in_the_layout` and `a_window_comes_back_at_its_frame` (Task 5)
   - `a_frame_that_did_not_change_writes_nothing` (Task 1)
   - the e2e's reopen step (Task 7)

---

### Task 1: The windows in the layout, slots, tear-off and prune

**Files:**
- Create:
  - `crates/vizdaw-app/src/editor/windows.rs`
  - `crates/vizdaw-app/src/editor/slots.rs`
- Modify:
  - `crates/vizdaw-app/src/editor/mod.rs`: exports, and `prune` 192 also prunes the windows.
  - `crates/vizdaw-app/src/editor/layout.rs`:
    - `EditorLayout` 486, `Default` 530, `decode` 595, `entries` 640.
    - `merge_key` 693: "windows" is replaced whole. Each detail's unmodelled keys ride in `DetailState::extra`.
    - The module doc at 1-6 no longer lists torn windows as unmodelled.
  - `crates/vizdaw-app/src/document/editing.rs`:
    - `detail_changed` 242 becomes `slots_changed(before: SlotStates)`.
    - `open_detail_in` 193 and `close_detail` 248 call it.
  - `crates/vizdaw-app/src/document.rs`: `idle` (after `self.editor.prune(&s)` at 342) calls `slots_changed`.
  - `crates/vizdaw-app/src/strip_chart/model.rs` and `crates/vizdaw-app/src/drum_grid/{model.rs,stroke.rs}`: their `*_detail_changed(before)` take `&SlotStates` and keep their pane-only behaviour. Tasks 2 and 3 generalise them.
- Test: `crates/vizdaw-app/tests/editor_windows.rs` (new)

**Interfaces:**
- Produces (ports `M/EditorTypes.swift:157-169`, `M/EditorModel+Windows.swift:32-129`):
  - **IDs and records:**
    - `#[serde(transparent)] pub struct TornId(pub u64)`: `Copy, Ord, Hash, Display`. The display is the decimal, as `state.get editor` shows it in Task 7.
    - `pub struct TornWindow { pub id: TornId, pub detail: DetailState, pub frame: Option<[f64; 4]> }`. The JSON keys are `id`, `detail` and `frame` (`[x, y, width, height]`, GPUI screen points with the origin at the top left, Ruling 4).
    - `pub enum DetailSlot { Pane, Window(TornId) }`: `Copy, Ord, Hash`.
    - `pub type SlotStates = BTreeMap<DetailSlot, (DetailEditorKind, EditorTarget)>`.
  - **Constants:**
    - `pub const MAX_WINDOWS: usize = 16` (Ruling 5).
    - `pub const NOTHING_TO_TEAR_OFF: &str = "Open an editor or select a track first."` (Ruling 6).
    - `pub fn window_title(kind: DetailEditorKind, project: &str) -> String`: "‹kind title› — ‹project›" (`S/EditorWindows.swift:90`).
  - **The layout:**
    - `EditorLayout.windows: Vec<TornWindow>` under "windows". It is always written, `[]` when empty.
    - `fn decode_windows(v: &Value) -> Vec<TornWindow>`:
      - Anything but an array is empty.
      - An entry that fails to decode is dropped, and so is a later entry with an id already seen.
      - At most `MAX_WINDOWS` are kept, the first ones.
      - `frame` goes through `sane_frame`.
    - `pub fn sane_frame(v: &Value) -> Option<[f64; 4]>`: four finite numbers, with width and height in `1.0..=100_000.`, else `None` (`M/WindowLayout.swift:213`'s rule plus the size).
  - **`SlotModels<T: Default>`** (`slots.rs`), `pub(crate)`:
    - `pane: T` and `windows: BTreeMap<TornId, T>`.
    - `get(DetailSlot) -> Option<&T>` and `get_mut(DetailSlot) -> Option<&mut T>`. The pane always answers.
    - `ensure(TornId) -> &mut T`, `remove(TornId) -> Option<T>` and `window_ids() -> Vec<TornId>`.
  - **On `DocumentModel`:**
    - `editor_windows() -> &[TornWindow]` and `editor_window(id) -> Option<&TornWindow>`.
    - `detail_in(slot) -> Option<&DetailState>`: the pane's detail, or the window's.
    - `pub(crate) update_detail_in(slot, f: impl FnOnce(&mut DetailState))`. Nothing happens for a missing slot.
    - `slot_states() -> SlotStates`: the pane (when it has a detail) and every window.
    - `tear_off(kind) -> Option<TornId>` (`:35-49`):
      - The target is the pane's detail target, else `detail_target()`. Neither gives `None`.
      - A Drum Grid prepares the target's track first (`prepare_drum_grid`, `:37`).
      - The new detail copies the pane detail's `lanes`, `stripRows` and `stripRowsLane` (via `extra`). It does not copy the list filter (`T/ListEditorModelTests.swift:105-107`).
      - The window is appended, with `last_kind = kind` and the frame `None`.
      - The id is one more than the largest id in the layout (1 when there are none).
    - `tear_off_from(from: TornId, kind) -> Option<TornId>` (`:54-64`): a copy of window `from`'s whole detail with `kind`. A Drum Grid prepares the target's track. A missing `from` gives `None`.
    - `close_window(id)` (`:66-68`).
    - `set_window_frame(id, frame: [f64; 4])` (`:70-74`): nothing is written when the frame is unchanged or does not pass `sane_frame`.
    - `set_window_target(id, target)` (`:77-81`) and `set_window_kind(id, kind)` (`:83-90`):
      - Both prepare a Drum Grid's track.
      - `set_window_kind` sets `last_kind`.
    - Each operation above takes `slot_states()` before the change and calls `slots_changed` after it. A missing id does nothing.
    - `pub(crate) fn slots_changed(&mut self, before: SlotStates)`. It calls each editor's half: `strip_slots_changed`, `drum_slots_changed` and, from Task 3, `roll_slots_changed` and `list_slots_changed`.
  - **Prune** (`:93-129`):
    - A window whose sequence or track is gone is dropped.
    - Each window's gone `lanes` are cleaned as the pane's are.
- [ ] **Step 1: Write the failing tests** in `tests/editor_windows.rs`. Port by name:
  - `tearing_off_adds_a_window_and_closing_removes_it` (`T/LayoutTests.swift:41-54`):
    - `w` (Piano Roll) and `w2` (List) differ, and the kinds are `[PianoRoll, List]`.
    - `set_window_frame(w, [10., 20., 700., 400.])` and `set_window_kind(w, StripChart)` give frame `Some([10., 20., 700., 400.])` and kind `StripChart`.
    - `close_window(w)` leaves `[w2]`, and `layout().last_kind == StripChart`.
  - `a_torn_off_copy_keeps_the_shown_tracks` (`:25-36`):
    - The pane is `Sequence{3}` with `lanes [30, 32]`. `tear_off(PianoRoll)`'s detail has `lanes() == Some(vec![30, 32])`.
    - With a list filter set on the pane, `tear_off(List)`'s `list_filter` is `None`.
  - `tearing_off_from_a_window_copies_its_target` (`T/TornFocusTests.swift:42-52`):
    - Open `Lane{3,31}`, tear off a Piano Roll, then `close_detail()`.
    - `tear_off_from(w, List)`'s detail is `DetailState::new(List, Lane{3,31})`, and the ids are `[w, w2]`.
    - `tear_off_from(TornId(99), List)` is `None`.
  - `nothing_to_show_tears_off_nothing`: on `FakeSession::new(vec![])`, `tear_off(PianoRoll)` is `None`.
  - `targets_of_deleted_sequences_are_dropped` (`T/LayoutTests.swift:56-65`): `Lane{2,20}` torn off; a snapshot without sequence 2 through `set_idle` and `idle()` empties `editor_windows()`, and the pane's detail is `None`.
  - `targets_of_deleted_lanes_are_dropped` (`:67-85`):
    - A List torn off on `Block{3,31,0,61_440}` and a Piano Roll on `Lane{3,30}`.
    - After `track.delete` of 31, only the second window is left and the pane keeps `Lane{3,30}`.
    - After deleting 30, no window is left and the pane's detail is `None`.
  - `a_drum_grid_window_prepares_its_track_too` (`T/DrumGridModelTests.swift:73-80`): with `drum_fake()`, open `Lane{3,30}` in the List (no edit). `tear_off(DrumGrid)` sends exactly `[Drum{MarkLane{3,30,true}}]`. `set_window_kind` and `set_window_target` to a plain track mark it the same way.
  - `the_layout_round_trips_its_windows` (`T/EditorModelTests.swift:178-181`): a layout with one window `{PianoRoll, Lane{3,30}, frame [1,2,3,4]}` decodes from its `encoded()` to itself.

  New:
  - `windows_decode_tolerantly` (Review Focus 3):
    - `{"windows":5}` gives `[]`.
    - `[{"id":1}, {"id":"0F3C…","detail":…}, {"id":2,"detail":{"kind":"bogus",…}}, ok3, dup3, {"id":4,"detail":ok,"frame":[1,2,3]}, {"id":5,"detail":ok,"frame":[0,0,-5,9]}, {"id":6,"detail":ok,"frame":[0,0,1e308,9]}]` keeps ids `[3, 4, 5, 6]`, each with frame `None`.
    - 10 000 good entries keep 16.
  - `a_frame_that_did_not_change_writes_nothing`: the second identical `set_window_frame` adds no `"set_ui_layout"` to `calls()`. A NaN frame writes nothing.
  - `stale_window_ids_do_nothing` (Review Focus 2): after `close_window(w)`, `set_window_kind(w, List)`, `set_window_target(w, …)`, `set_window_frame(w, …)` and `close_window(w)` change nothing and send nothing, and `detail_in(Window(w))` is `None`.
  - `window_title_reads_kind_and_project`: `window_title(PianoRoll, "Untitled") == "Piano Roll \u{2014} Untitled"`.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test editor_windows`. Expected: FAIL (no `windows` module).
- [ ] **Step 3: Implement.** Reuse `layout.rs`'s `field` helper. `slots_changed` keeps 10d's pane behaviour exactly: `cargo test -p vizdaw-app --test drum_grid_model --test strip_chart_model` stays green.
- [ ] **Step 4: Run** the test and `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `editor: torn-off windows in the layout, slots, tear-off and prune`.

### Task 2: The Strip Chart and the Drum Grid per slot, and the Drum menu's grid

**Files:**
- Modify:
  - `crates/vizdaw-app/src/strip_chart/model.rs`: `ChartSlot` 29, `StripCharts` 77, `strip_chart(_mut)` 113-127, `strip_state` 163, `update_strip_rows` 300, `strip_showing` 420, and `strip_detail_changed` 543, which becomes `strip_slots_changed`.
  - `crates/vizdaw-app/src/drum_grid/{model.rs,stroke.rs,rows.rs,commands.rs}`: every slot-dependent `pub fn` takes `slot: DetailSlot` first.
  - `crates/vizdaw-app/src/document.rs`: the field `drum_grid` becomes `drum_grids: SlotModels<DrumGridModel>`, plus `active_drum_grid: Option<DetailSlot>`. `idle` 387 calls `take_drum_failure` for every slot.
- Test:
  - `crates/vizdaw-app/tests/strip_chart_model.rs`, `drum_grid_model.rs` and `drum_commands.rs`.
  - Update every existing call site to pass `DetailSlot::Pane`. This is mechanical: change no assertion.

**Interfaces:**
- Consumes: Task 1 (`DetailSlot`, `SlotModels`, `slots_changed`, `detail_in`, `update_detail_in`).
- Produces (ports `M/DocumentModel.swift:348-428`, `M/DrumGridModel.swift:59-71,118-125`):
  - **The Strip Chart:**
    - `ChartSlot::Window(TornId)` beside `Pane` and `Controllers`, and `impl From<DetailSlot> for ChartSlot`.
    - `StripCharts` gains `windows: BTreeMap<TornId, StripChartModel>`.
    - `strip_chart(slot)` answers a shared empty `StripChartModel` for a window that has none.
    - `strip_state(Window(id))` is the window's detail. `update_strip_rows` writes the window's detail through `update_detail_in`.
    - `strip_showing(Window(id))`: the window's kind is `StripChart`.
    - `strip_slots_changed(&before)`, for each of Pane and every window:
      - The stroke is cancelled when the slot's (kind, target) changed or went.
      - A window's model is dropped when the window does not show a Strip Chart, and made when it starts to.
  - **The Drum Grid:**
    - These take `slot: DetailSlot` first:
      - `drum_showing`, `drum_seq`, `drum_focus_range`, `drum_lanes`, `drum_layout`, `drum_spot`, `drum_row`
      - `drum_selected_row`, `drum_selected`, `drum_select`, `drum_current_lane`, `drum_select_range`, `drum_tracks`, `drum_open_lane`
      - `drum_stroke`, `drum_stroke_began`, `drum_stroke_moved`, `drum_stroke_ended`, `drum_stroke_cancelled`
      - `drum_add_row`, `drum_remove_selected_row`, `drum_split_selected_row`, `drum_show_velocity`, `drum_rename`, `drum_drop`, `drum_set_quantize`, `drum_nudge`
    - These stay document-wide: `drum_settings`, `update_drum_settings` (one bar per kind, README 96) and `set_drum_extend_for_test`.
    - `drum_open_lane(Window(id), lane)` calls `set_window_target(id, Lane{seq, lane})` (`M/DrumGridModel.swift:123`). The pane keeps `open_detail`.
    - `pub fn drum_grid_pressed(&mut self, slot: DetailSlot)` sets `active_drum_grid` (Swift `becameActive`, `:71`). `drum_stroke_began` calls it, and Task 6's header press does too.
    - `pub fn drum_command_slot(&self) -> Option<DetailSlot>` (`M/DocumentModel.swift:424-428`): `active_drum_grid` while that slot shows a Drum Grid, else `Pane` while the pane shows one, else `None` (Ruling 7).
    - `drum_slots_changed(&before)`, per slot:
      - The stroke is cancelled when the slot's (kind, target) changed or went.
      - The selection is cleared when the slot stops showing the grid.
      - A window's model is dropped then.
      - `active_drum_grid` is cleared when it names that slot (`:414`).
    - **The Drum menu** (`commands.rs`): `drum_enabled`, `drum_is_on` and `run_drum` act on `drum_command_slot()`. `None` is `NO_GRID`, as 10d's `drum_showing()` false was.
- [ ] **Step 1: Write the failing tests.** Port by name:
  - `a_torn_window_has_its_own_strip_chart` (`T/StripChartModelTests.swift:233-244`), on `make(chords())`:
    - `set_strip_row(Pane, 0, Tempo)`, then `w = tear_off(StripChart)`. `strip_rows(Window(w)) == [Tempo]` ("a window starts with the pane's rows").
    - `set_strip_row(Window(w), 0, Program)`: the pane's rows are `[Tempo]` and the window's `[Program]`.
    - `set_strip_seed_for_test(Window(w), 7)`, then `close_window(w)`: `strip_chart(Window(w)).seed == None` ("a closed window's chart goes").
  - `a_chart_whose_slot_stops_showing_one_goes` (`:246-264`): Review Focus 1.
    - A stroke on `Window(w)` began at `pt(0, 1)` and moved to `pt(q, 2)`: `gesture_open()`.
    - `set_window_kind(w, List)`: no gesture is open, and the last call is `abort_edit`.
    - Back to the Strip Chart, the chart is fresh (seed `None`). `close_window(w)` drops it again.
    - A pane stroke begun first is still open after all this ("the pane's stays").
  - `shows_the_drum_lanes_of_the_shown_sequence` (window half, `T/DrumGridModelTests.swift:96-104`):
    - `drum_command_slot() == Some(Pane)`.
    - `w = tear_off(DrumGrid)` and `drum_grid_pressed(Window(w))`: `drum_command_slot() == Some(Window(w))`.
    - `open_detail(Lane{3,40}, Some(List))`, then `close_window(w)`: `None` ("only while a slot shows a drum grid").
  - `a_click_in_the_pane_makes_it_the_active_grid` (`T/DrumGridViewTests.swift:45`): after a pane click stroke, `active_drum_grid == Some(Pane)`.

  New:
  - `the_drum_menu_acts_on_the_grid_last_pressed_in` (Review Focus 2):
    - The pane is on `Lane{3,40}` with Snare selected. A window on `Lane{3,41}` has Clap selected and was pressed last.
    - `run_drum("drum.remove_row")` sends `RemoveRow{3,41,3}`.
    - After `drum_grid_pressed(Pane)` it sends `RemoveRow{3,40,2}`.
  - `a_window_grid_that_stops_showing_drops_its_stroke`: a window stroke mid-drag, then `set_window_target(w, Lane{3,41})`: the last call is `abort_edit` and `drum_stroke(Window(w))` is `None`. Do the same with `close_window`.
  - `choose_a_track_in_a_window_retargets_the_window`: `drum_open_lane(Window(w), 30)` sets the window's target to `Lane{3,30}` and sends `MarkLane{3,30,true}`. The pane's detail is unchanged.
  - Update `tests/drum_commands.rs` `the_drum_menu_follows_the_grid`: the message is still "Open a drum grid first." when no slot shows one.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test strip_chart_model --test drum_grid_model --test drum_commands`. Expected: FAIL.
- [ ] **Step 3: Implement.** Move the caches into the per-slot `DrumGridModel` as they are. Each slot reads its own lanes once per snapshot version.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app`. Expected: PASS. `cargo build -p vizdaw-gpui` fails until Task 5 passes slots: leave the GPUI call sites compiling by passing `DetailSlot::Pane` and `ChartSlot::Pane` where they call these now.
- [ ] **Step 5: Commit** `editor windows: a Strip Chart and a Drum Grid per slot; the Drum menu's grid`.

### Task 3: The Piano Roll and the List per slot, and Insert Event's list

**Files:**
- Modify:
  - `crates/vizdaw-app/src/editor/mod.rs`: `EditorModel.roll` 73 becomes `rolls: SlotModels<PianoRollModel>`, and `list` 71 becomes `lists: SlotModels<ListModel>`. `open_detail_in` 136 uses the pane's.
  - `crates/vizdaw-app/src/piano_roll/{model.rs,drag.rs}`: every `pub fn roll_*` that reads the detail or the roll's own state takes `slot: DetailSlot` first. The exceptions are `pencil_opens_piano_roll` (the pane's) and `roll_audition`.
  - `crates/vizdaw-app/src/list/{model.rs,edit.rs}`: every `pub fn list_*` takes `slot: DetailSlot` first, except `list_prefs`, `set_list_prefs` and `list_focused()`.
  - `crates/vizdaw-app/src/document.rs`:
    - `list_focused: bool` 89 becomes `list_focused: Option<DetailSlot>`, plus `active_list: Option<DetailSlot>`.
    - `transport_keys_enabled` 770 reads `list_focused.is_none()`.
  - `crates/vizdaw-app/src/commands.rs`: `insert_event_ready` 838 and the `editors.insert_event` arm 800.
- Test:
  - `crates/vizdaw-app/tests/piano_roll_model.rs`, `list_model.rs` and `editor_windows.rs`.
  - Update every existing call site to pass `DetailSlot::Pane`. This is mechanical: change no assertion.

**Interfaces:**
- Consumes: Task 1.
- Produces (ports `M/DocumentModel.swift:328-346,451-515`):
  - `piano_roll(slot) -> Option<&PianoRollModel>`. The pane always answers.
  - `roll_slots_changed(&before)`: a window that stops showing a Piano Roll has its held note silenced (`roll_silence(slot)`) and its model dropped (`:343-346`). A window that starts showing one gets a fresh model.
  - `roll_focused(slot)` and `set_roll_focused(slot, on)`.
  - `list(slot) -> Option<&ListModel>`, `list_open(slot)`, `list_target(slot)`, `list_filter(slot)` and so on. A window's filter is its detail's `list_filter`, else the app's default (`T/ListEditorModelTests.swift:105-107`).
  - `set_list_focused(slot, on)`:
    - `true` sets `list_focused` and `active_list` to `slot`.
    - `false` clears `list_focused` only when it is `slot`, so a blur elsewhere keeps it (`T/TornFocusTests.swift:24-31`'s rule).
  - `list_focused() -> bool`: some list has the keyboard.
  - `pub fn list_command_slot(&self) -> Option<DetailSlot>` (`:489-493`): `active_list` while that slot shows a List, else `Pane` while the pane's list is open (10d kept this fallback, Ruling 8).
  - `list_slots_changed(&before)`, for a slot that stops showing a List:
    - The model is dropped (a window's) or retargeted (the pane's).
    - `active_list` and `list_focused` are cleared when they name the slot (`:482-487`).
  - **Insert Event** acts on `list_command_slot()`. With `None`, it is still `unavailable(NO_LIST)`.
- [ ] **Step 1: Write the failing tests.** Port by name:
  - `a_torn_window_roll_writes_to_its_window` (`T/PianoRollModelTests.swift:183-193`), on `roll_fake()` with the pane on `Sequence{3}`:
    - `w = tear_off(PianoRoll)`. `roll_shown_lanes(Window(w)) == [LaneRef{3,31}, LaneRef{3,32}]`.
    - `roll_toggle_shown(Window(w), 31)`: the window's `lanes() == Some(vec![32])`, and the pane's `lanes()` is `None` ("the pane is untouched").
  - `a_vanished_lane_leaves_a_torn_window` (`:195-208`):
    - The window on `Lane{3,31}` toggled 32 on, so its `lanes() == Some(vec![32])`.
    - `track.delete` of 32 gives `lanes() == None` and shown `[LaneRef{3,31}]`.
  - `a_closing_window_silences_its_roll` (`T/KeyboardTests.swift:59-71`): `roll_sound(Window(w), 60, 0x8000, Some(5))`, then `close_window(w)`: the fake's last audition is an off for pitch 60 on dest 5. A new roll on that id is fresh (`sounding() == None`).
  - `a_window_list_and_the_pane_list_keep_their_own_filter` (`T/ListEditorModelTests.swift:100-107`):
    - `list_toggle_kind(Pane, Note)` empties the pane's rows.
    - `w = tear_off(List)`: `list_rows(Window(w)).len() == 2` ("a new list starts from the default").
    - `list_set_cursor(Window(w), Some("e2"))` leaves the pane's cursor alone.
  - `a_torn_list_goes_when_its_window_closes_or_changes_kind` (`T/ListEditorViewTests.swift:197-214`): `set_window_kind(a, PianoRoll)` and `close_window(b)` make `list(Window(a))` and `list(Window(b))` `None`. The pane's list is untouched.
  - `switching_the_pane_away_from_the_list_drops_its_focus` (`:181-195`): `set_list_focused(Pane, true)`, then open the Piano Roll: `active_list == None`, `list_focused()` is false, and `transport_keys_enabled()` is true.
  - `insert_event_goes_to_the_list_last_focused` (`T/ListEditorModelTests.swift:311-330`'s rule):
    - With the pane and a window both lists and `set_list_focused(Window(w), true)` then `(…, false)`, `editors.insert_event` inserts into the window's target.
    - After `set_list_focused(Pane, true)` it inserts into the pane's.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test piano_roll_model --test list_model --test editor_windows`. Expected: FAIL.
- [ ] **Step 3: Implement.** As in Task 2, leave GPUI call sites compiling with `DetailSlot::Pane`.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `editor windows: a Piano Roll and a List per slot; Insert Event's list`.

### Task 4: The Editors commands: Open in Window, and ⌘1–⌘4 in a window

**Files:**
- Modify: `crates/vizdaw-app/src/commands.rs`:
  - `Ran` 238
  - `EDITOR_COMMANDS` 43
  - `enabled` ~395
  - `perform_from_menu` 444
  - `run` 595
  - `run_editor` 785
- Test:
  - `crates/vizdaw-app/tests/editor_windows.rs`
  - Update `tests/detail.rs:334` and `tests/drum_commands.rs:196`: they now assert the `_window` ids are in `EDITOR_COMMANDS`.

**Interfaces:**
- Consumes: Tasks 1–3.
- Produces (ports `S/AppCommands.swift:191-213`, `M/ControlCommands.swift:291,634-635`):
  - `pub const WINDOW_COMMANDS: [(&str, DetailEditorKind); 4]`: `editors.piano_roll_window`, `editors.list_window`, `editors.strip_chart_window` and `editors.drum_grid_window`. They join `EDITOR_COMMANDS`.
  - `Ran.open_editor_window: Option<TornId>`: the UI opens (or brings forward) that window after the update.
  - `pub fn run_in(id, args, doc, window: Option<TornId>) -> Result<Ran, ControlError>` and `pub fn perform_from_menu_in(id, doc, window: Option<TornId>)`. `run` and `perform_from_menu` call them with `None`. `window` is the editor window the command came from (Ruling 2).
  - `run_editor` with a window:
    - `editors.<kind>` with `Some(w)` is `set_window_kind(w, kind)` (`:194-195`). With `None` it is `show_detail(kind)` as before.
    - `editors.<kind>_window` is `tear_off_from(w, kind)` with `Some(w)` and `tear_off(kind)` with `None` (`:209`). It sets `open_editor_window`. A `None` result is `unavailable(NOTHING_TO_TEAR_OFF)`.
  - `enabled` is true for the four `_window` ids, as Swift's `disabled(docID == nil)` was.
- [ ] **Step 1: Write the failing tests** in `tests/editor_windows.rs`:
  - `open_in_window_tears_off_the_pane_target`:
    - With the pane on `Lane{3,31}` (List), `run("editors.piano_roll_window")` gives `open_editor_window == Some(w)`.
    - Window `w` shows `PianoRoll` on `Lane{3,31}`, and the pane still shows the List.
  - `commands_aimed_at_an_editor_window_act_on_it` (Review Focus 4):
    - `run_in("editors.list", &[], &mut m, Some(w))` sets window `w` to List and leaves the pane's kind as it was.
    - `run_in("editors.strip_chart_window", …, Some(w))` opens a third window on `w`'s target.
    - `run_in("editors.list", …, Some(TornId(99)))` changes nothing and is `Ok`.
  - `open_in_window_with_nothing_to_show_is_unavailable`: on an empty session, `run("editors.drum_grid_window")` is `Unavailable` with `NOTHING_TO_TEAR_OFF`.
  - `the_window_commands_are_editor_commands`: the four ids are in `EDITOR_COMMANDS` and `commands::enabled(id, &m)`.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test editor_windows --test detail --test drum_commands`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p vizdaw-app` and `cargo test -p core-control`. Expected: PASS.
- [ ] **Step 5: Commit** `editor windows: Open in Window and the ⌘ keys of an editor window`.

### Task 5: The editor window: views with a slot, open, title, frame, close and reopen

**Files:**
- Create: `crates/vizdaw-gpui/src/editor_windows.rs`.
- Modify:
  - `crates/vizdaw-gpui/src/app_state.rs`:
    - `WindowKind` 21 gains `Editor(TornId)`, with `name()` "editor" (`S/EditorWindows.swift:92`, Swift's `.editor` tag). `is_document_window` is true for it.
    - `editor_window_of(doc, id)`.
    - `window_title` 325.
  - `crates/vizdaw-gpui/src/shell.rs`:
    - `DocumentWindow::new` 307: the views are built with the window's slot. The observer closes the window when its document or its `TornWindow` is gone, and follows the title.
    - `observe_window_bounds` saves the frame.
    - `on_release` 374: an Editor window drops its views' presses (`roll_closing`, `charts_closing` and `drum_closing` on its slot).
    - `should_close` 1686: an Editor window calls `close_window(id)` and closes without asking.
    - `restart_polling` 1569: any window but a Document forwards to the document's.
    - `run_command` 735: an Editor window passes `Some(id)` and opens `ran.open_editor_window` after the update.
    - `render` 2232 gains `render_editor`.
    - `open` 183 defers `editor_windows::reopen_saved(doc, cx)` beside the plug-in windows'.
  - `crates/vizdaw-gpui/src/{piano_roll.rs,list_editor.rs,strip_chart.rs,drum_grid/mod.rs,drum_grid/canvas.rs,drum_grid/headers.rs}`:
    - `PianoRoll::new`, `ListEditor::new` and `DrumGridView::new` take `slot: DetailSlot`.
    - Each view keeps `slot`, and each `prepare`/`of` and every model call uses it, replacing Tasks 2–3's `Pane` placeholders.
  - `crates/vizdaw-gpui/src/detail_pane.rs`:
    - The editor match at 123-174 becomes `pub(crate) fn editor_area(kind, list, roll, chart, drum, scope, window, cx)`, shared with the window.
    - The header gains the button "Open in Window" before the close button (`S/DetailPane.swift:38-41`). It runs `editors.<kind>_window`, then `close_detail` (`:74-77`). Its help is the bound key's text (`menus::key_text`).
  - `crates/vizdaw-gpui/src/menus.rs`:
    - `ROUTED_EDITOR_COMMANDS` 188 gains the four `_window` ids.
    - The Editors menu at 705 gains, after the four editors and a separator, the four "Open … in Window" items, then a separator (`S/AppCommands.swift:206-214`).
  - `crates/vizdaw-gpui/src/lib.rs`.
- Test: `crates/vizdaw-gpui/tests/editor_windows.rs` (new), set up as `tests/drum_grid.rs:37-60`. Update `tests/menus.rs` for the Editors menu.

**Interfaces:**
- Consumes: Tasks 1–4.
- Produces (ports `S/EditorWindows.swift`, `S/DetailPane.swift`):
  - `pub fn open_editor_window(doc: DocId, id: TornId, cx: &mut App) -> Option<WindowHandle<DocumentWindow>>`:
    - An open one is activated and returned, never a second (`:17-20`).
    - The window is titled `window_title(kind, project)`.
    - Its bounds are the saved frame, else 720 × 420 centred on the screen (`:86-106`). The bounds are clamped into the visible screen, as `default_window_size` does.
    - A failure is the alert "Window Failed".
    - Call it outside `AppState::update`.
  - `pub(crate) fn reopen_saved(doc: DocId, cx: &mut App)`: `open_editor_window` for every window in the layout (`:51-55`).
  - **`render_editor`** (`:140-158`), top to bottom:
    - the menu bar (off macOS)
    - a header: the `group` "Editor" holding four segment `button`s titled by `DetailEditorKind::title()`, 380 wide in all, the current one selected (Ruling 9); then the target's title as `text`
    - a divider
    - `editor_area` for the window's kind, on its slot
    - the status line
  - A picker segment calls `set_window_kind(id, kind)`.
  - **Constants:** `EDITOR_PICKER = "Editor"` (`S/DetailPane.swift:27`), `OPEN_IN_WINDOW = "Open in Window"` (`:39`), and `WINDOW_SIZE = (720., 420.)` (`S/EditorWindows.swift:87`).
- [ ] **Step 1: Write the failing GPUI tests** in `tests/editor_windows.rs`, with `roll_fake()` and the pane on `Lane{3,31}`:
  - `option_command_1_opens_a_piano_roll_window` (README 32, 43):
    - After `secondary-alt-1`, the app's windows are `[Document, Editor(w)]`.
    - The window's title is `format!("Piano Roll \u{2014} {title}")`, and its size is 720 × 420.
    - Its tree has the `group` "Piano Roll", the `group` "Editor" with `button` "Piano Roll" selected, and the `text` "Song › Chords".
  - `asking_again_brings_it_forward`: after `open_editor_window(doc, w)` a second time, the window count is unchanged.
  - `the_bottom_pane_opens_its_editor_in_a_window`: a click on `button` "Open in Window" in the pane opens a Piano Roll window, and the pane's `detail_kind_name()` is "none".
  - `each_editor_draws_in_a_window`: `secondary-alt-2`, `-3` and `-4` (with `drum_fake()` for the grid) open windows whose trees hold the `table` "Event List" and the `group`s "Strip Chart" and "Drum Grid".
  - `the_picker_switches_the_window_editor`: a click on segment "List" makes the window's kind List and its title "List — ‹title›". The pane is still the Piano Roll.
  - `a_window_comes_back_at_its_frame` (Review Focus 5, README 32 and 49):
    - `simulate_resize` to 800 × 500, then `run_until_parked`: the window's saved frame has width 800 and height 500.
    - Encode the layout, open a new store with it and `reopen_saved`: the window opens at 800 × 500.
  - `ten_thousand_saved_windows_open_at_most_sixteen` (Review Focus 3): a `ui.json` with 10 000 entries opens 16 editor windows.
  - `closing_a_window_by_hand_removes_it`: `CloseWindow` dispatched in the window removes it, and `editor_windows()` is empty.
  - `closing_the_project_keeps_its_windows_in_the_layout` (`S/EditorWindows.swift:63-66`, `T/ListEditorViewTests.swift:207-213`): `close_document(doc)` closes the editor window. The layout the session was last given still lists it (read `fake.ui_layout()`).
  - `a_pruned_window_closes_itself` (README 32): `track.delete` of 31 closes the window.
  - `the_editors_menu_offers_the_windows`: the Editors menu reads Piano Roll, List, Strip Chart, Drum Grid, a separator, then "Open Piano Roll in Window" … "Open Drum Grid in Window", then a separator, with the keys ⌥⌘1–⌥⌘4 (`menus::key_text`).
  - `a_key_editor_window_makes_its_project_the_front_one` (`T/TornFocusTests.swift:12-22`): with two demo projects, activating the first one's editor window makes `store.front()` that project.
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test editor_windows`. Expected: FAIL.
- [ ] **Step 3: Implement.** The Mixer window is the pattern: `open_mixer` 251, its observer 316-323, and `render_mixer` 2143.
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui` and `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `editor windows: the window, its picker, frame, close and reopen`.

### Task 6: Working in an editor window: keys, strokes, the Drum menu and Insert Event

**Files:**
- Modify:
  - `crates/vizdaw-gpui/src/shell.rs`: the activation observer at 330-363. An Editor window that loses the keyboard runs the deactivation handlers on its own views (already wired), and they now act on its slot.
  - `crates/vizdaw-gpui/src/drum_grid/{canvas.rs,headers.rs}`: a press on the canvas, the headers, the ruler or the bands calls `drum_grid_pressed(slot)`.
  - `crates/vizdaw-gpui/src/list_editor.rs:960-1016`: focus calls `set_list_focused(slot, …)`.
- Test: `crates/vizdaw-gpui/tests/editor_windows.rs`

**Interfaces:**
- Consumes: Tasks 2–5.
- Produces: no new names. This task proves the behaviour, and fixes what the tests find.
- [ ] **Step 1: Write the failing GPUI tests:**
  - `the_command_keys_act_on_the_window_that_is_key` (README 43; Review Focus 4):
    - In the Piano Roll window, `secondary-2` switches the window to List and leaves the pane a Piano Roll.
    - `secondary-alt-1` opens a third window on the window's target.
    - In the document window, `secondary-2` switches the pane.
  - `space_and_undo_work_in_an_editor_window` (README 43):
    - `space` in the window starts the transport (`play` reaches the fake), and `space` again stops it.
    - After an edit, `secondary-z` in the window sends `undo` to the session.
  - `a_window_stroke_ends_when_the_window_loses_focus` (Review Focus 1): a Strip Chart window drag (down and two moves) opens a gesture. `deactivate_window` and `run_until_parked` make the last call `abort_edit`, and the release after that sends nothing. Do the same for a Drum Grid window.
  - `closing_a_window_mid_stroke_leaves_no_undo_step`: a Drum Grid window drag, then `CloseWindow`: the last call is `abort_edit` and no gesture is open.
  - `a_pane_stroke_survives_a_window_switching_editor`:
    - A pane Strip Chart drag is open, and a window shows a Drum Grid.
    - `set_window_kind(w, List)` leaves the pane's gesture open, and the pane's release ends it with `end_edit`.
  - `the_window_drum_grid_paints_its_own_target` (Review Focus 2):
    - The pane's grid is on `Lane{3,40}` and a window's on `Lane{3,41}`.
    - A click on the window's "Clap, bar 1 beat 1, off" sends `Paint{seq 3, lane 41, row 3, …}`.
    - Then `drum.add_row` from the menu acts on the window's grid (`AddRow{3,41,…}`).
    - A pane click then moves the Drum menu back to the pane.
  - `insert_event_goes_to_the_focused_window_list`: a click in a List window's table, then Editors › Insert Event, inserts into the window's target.
  - `a_held_roll_key_stops_when_its_window_closes` (README 43, `T/KeyboardTests.swift:59-71`): press a key on a Piano Roll window's keyboard strip, then `CloseWindow`: the last audition is its note-off.
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test editor_windows`. Expected: FAIL where a handler still acts on the pane.
- [ ] **Step 3: Implement** the fixes the tests show.
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui`. Expected: PASS.
- [ ] **Step 5: Commit** `editor windows: keys, strokes, the Drum menu and Insert Event in a window`.

### Task 7: The control channel and the e2e

**Files:**
- Modify:
  - `crates/vizdaw-gpui/src/control.rs`:
    - the routed branch at 685-715: pass `Some(id)` when `entry.kind` is `Editor(id)`, and open `ran.open_editor_window` as `open_mixer_window` is opened
    - `editor_state` 1003: `windows` is `TornRow { id: id.to_string(), detail }` per window (`M/ControlCommands.swift:945`)
    - `closes_itself` 1500: true for `Editor` windows (Ruling 10)
  - `crates/vizdaw-gpui/tests/control.rs:1745-1752`: `editors.drum_grid_window` now opens a window.
  - `crates/vizctl/tests/e2e_gpui.rs`. Reuse:
    - `temp_home` 134, `wait_in_tree` 169, `wait_for_node` 494, `wait_for_editor` 515 and `wait_for_undo` 919
    - `find_role` 4427, `click_role` 6103, `wait_for_role_value` 6110 and `find_role_value` 6119, which matches by role, label and value, because the Linux in-window menu bar shares "View" and "Track" with the editor bars
    - `run_in` 1676, `App::call_err` 90, and `core_engine::fixtures::Builder` as in `gpui_drum_grid_paints_and_erases_by_element` 6252
- Test: `crates/vizdaw-gpui/tests/control.rs`; `crates/vizctl/tests/e2e_gpui.rs`

**Interfaces:**
- Consumes: Tasks 4–6.
- Produces: `fn wait_for_editor_window(app: &mut App) -> Value` in the e2e file. It polls `state.get windows` for a row with `kind == "editor"` until `WAIT_MS`, as `wait_for_modify_panel` 5866 does, and returns that row.
- [ ] **Step 1: Write the failing GPUI control test** `editor_windows_over_the_channel`:
  - `command.run editors.piano_roll_window` on the demo answers ok, and `state.get windows` lists a row with `kind == "editor"` and title "Piano Roll — ‹title›".
  - `state.get editor` has one `windows` entry, with `detail.kind == "piano_roll"`.
  - `command.run editors.list` aimed at that window's number makes the entry's kind "list". The pane's `detail.kind` is unchanged.
  - `command.run file.close` aimed at it closes only the window: the document stays, and `windows` is empty.
  - Update `the_drum_grid_commands_run_over_the_channel`: `editors.drum_grid_window` now answers ok.
- [ ] **Step 2: Write the e2e test** `gpui_drum_grid_paints_in_a_torn_window`. It is the Swift `drum_grid_paints_and_erases_by_element` as Swift ran it, in a torn window (`crates/vizctl/tests/e2e.rs:340-408`), plus the reopen. It is `#[ignore = "needs a window server and VIZDAW_E2E_APP"]`, with a temp home.
  1. Build "Beat" as `gpui_drum_grid_paints_and_erases_by_element` does, save it into the home and `app.open` it.
  2. Click the Drums block. Then `command.run editors.drum_grid_window` on the document window, and `wait_for_editor_window`. Its title is "Drum Grid — Beat".
  3. Without making the window key, wait in its tree for "Kick, bar 1 beat 1, on, velocity 64" (Ruling 11).
  4. Click "Snare, bar 1 beat 1, off" in the window, then `wait_for_undo("Paint Drum Hits")`. Click "Snare, bar 1 beat 1, on, velocity 100", then `wait_for_undo("Erase Drum Hits")`.
  5. `command.run drum.add_row` aimed at the editor window gives `wait_for_undo("Add Drum Row")` and "Closed Hat, bar 1 beat 1, off" in the window.
  6. `drum.timeline {"on": true}`: `menu` "View" reads "Timeline" in the window (`find_role_value`).
  7. Save As, close and reopen. An editor window titled "Drum Grid — Beat 2" comes back with `menu` "View" at "Timeline". `state.get editor` lists one window, of kind "drum_grid".
- [ ] **Step 3: Run** `cargo test -p vizdaw-gpui --test control`, then the e2e on the Mac (the Global Constraints command). Expected: PASS. When an e2e step fails for an app reason, fix the app with a test that fails first, not the e2e.
- [ ] **Step 4: Commit** `control: editor windows over the channel` and `e2e: the Drum Grid paints in a torn window and comes back`.

### Task 8: The checklist, manual checks and backlog

**Files:**
- Modify:
  - `docs/superpowers/specs/2026-11-22-parity-checklist.md`
  - `docs/testing/manual-checks.md`
  - `docs/feature-backlog.md`

- [ ] **Step 1: Checklist** (Mac cells only; the Linux cells are the controller's post-CI tick):
  - Rows 77-79, `editors.piano_roll_window`, `editors.list_window` and `editors.strip_chart_window`: "S10e (on screen: M30)".
  - Row 80, `editors.drum_grid_window`: "S10e (`gpui_drum_grid_paints_in_a_torn_window`)".
  - Rows 383-386, "Torn-off editor: …": "S10e" each. Write "S10e (e2e)" on the Drum Grid row.
  - Rows 505 and 507: replace "torn-off windows: later slice" with "torn-off windows: S10e".
- [ ] **Step 2: Manual checks.** The next free numbers are M30 and L36.
  - **M30 (Mac)**: README 32, 43, 49, the list half of 59, the window halves of 67, 80 and 96, and 208, in the GPUI app:
    - ⌥⌘1 to ⌥⌘4 and the pane's Open in Window. Each window is titled "‹editor› — ‹project›" and has its own scroll.
    - With a window in front: Space, ⌘Z, ⌘2 (that window only), and ⌥⌘1 from it.
    - Two projects, each with a window: the keys act on the project in front.
    - A held key on a Piano Roll window's keyboard strip, then ⌘W: no note keeps sounding.
    - Two List windows on one block, each with its own filter.
    - The Modify menu with a List window in front acts on its project.
    - The Strip Chart window's rows, which change independently.
    - The Drum menu acting on the grid last clicked in, and Timeline View switching every grid.
    - Deleting a window's track, and an undo that removes it: the window closes.
    - Move and resize a window, Save As, close and reopen: each window comes back at the same place.
    - Each theme with an editor window open (README 208).
  - **L36 (Linux, XWayland)**:
    - Ctrl+Alt+1 to Ctrl+Alt+4 open the windows. Note whether the desktop takes Ctrl+Alt+digit.
    - Each window draws the in-window menu bar and the system font.
    - Closing one with Ctrl+W leaves the project open.
    - A window moved and resized comes back at its place after reopen. Note whether XWayland reports the frame the window manager placed.
    - A Drum Grid window's row menu opens at the pointer.
- [ ] **Step 3: Backlog:**
  - Close row 362 ("The Strip Chart and the Drum Grid in torn-off editor windows"): delivered in 10e. Say how each part was handled:
    - `ChartSlot::Window`
    - Swift's `aTornWindowHasItsOwnStripChart` and the window half of `aChartWhoseSlotStopsShowingOneGoes`, both ported in Task 2
    - `activeDrumGrid` (Ruling 7)
    - `tornWindowsAndTheKindSwitchPrepareTheLaneToo`, ported in Task 1
    - `aWindowThatNeverDrewSnapshotsItsRowsAndCells`, not ported (Ruling 11)
  - New row: List "Apply to All Lists" and "Save as Default" (`T/ListEditorModelTests.swift:108-111`, README 59), now that more than one list can show.
  - New row: per-window zoom, if the owner wants it (Ruling 12).
  - Add a "GPUI slice 10e: review leftovers" row for the minors found in review.
- [ ] **Step 4: Commit** `docs: slice 10e checklist, manual checks and backlog`.

## Rulings made while planning

1. **An editor window is a `DocumentWindow` of kind `Editor(TornId)`, not a new view type.** The Mixer window set this pattern. The editors' key, pointer, focus-loss and close handlers live on `DocumentWindow` (`roll_deactivated`, `charts_deactivated`, `drum_deactivated`, `roll_closing`, …), as do the menu bar, actions and status line. A separate view would forward every action, as the Modify panel does, and duplicate the editors' event plumbing. Cost if wrong: one more `kind` branch in a large file.
2. **Commands carry the window they came from (`run_in`, `perform_from_menu_in`), rather than a stored "key torn window".** Swift kept `tornFocus` on the store (`S/AppCommands.swift:36-44`) because SwiftUI menus could not tell which window they came from. GPUI dispatches each menu action and key in its own window, and the control channel names its window, so the origin is explicit. That keeps the channel deterministic under CI, where no window may be key. The store's key window (`focus_document`) still picks the project, which covers `aKeyTornWindowIsTheCommandTarget`. Swift's channel always acted on the pane (`M/ControlCommands.swift:632-635`). Here a command aimed at an editor window does what its menu does. Cost if wrong: a script that aimed at an editor window expecting the pane.
3. **The window IDs are numbers, and Swift's UUID-keyed windows are dropped.** The no-compatibility rule allows it, and the code needs no uuid dependency. The next ID is the largest saved one plus 1. Cost if wrong: a beta project's torn windows do not come back.
4. **The frame is saved in GPUI screen points, top-left origin, on every bounds change.** That is what `state.get windows` reports. Swift saved AppKit's bottom-left frame on move end and resize end (`S/EditorWindows.swift:131-137`); GPUI has no end event. An unchanged frame writes nothing, and the layout is in memory until Save, so a live resize costs one in-memory write per event. Cost if wrong: frames from another coordinate convention would be off; none exist.
5. **At most 16 saved windows open** (`MAX_WINDOWS`). Swift had no cap, and a hostile `ui.json` could open thousands. Cost if wrong: a user with more than 16 windows loses the rest on reopen.
6. **Open in Window with nothing to show is `unavailable` "Open an editor or select a track first."** Swift's `tearOff` returned nil silently (`M/EditorModel+Windows.swift:36`), so a menu click did nothing and the channel said ok. The menu still does nothing visible. The channel now says why. Cost if wrong: one string.
7. **The Drum menu acts on the grid last pressed in, not on the key window's grid** (`M/DocumentModel.swift:396-428`, README 96 "the grid you last clicked in"). A press in a window makes it key and active together, so the two rules differ only when a window is made key without a press (its title bar). There Swift's rule is kept. Strokes always belong to the grid they were pressed in. Cost if wrong: one condition in `drum_command_slot`.
8. **Insert Event acts on the list last focused, else the pane's open list.** Swift had no pane fallback (`:489-493`). 10d's app falls back to the pane (`insert_event_ready`), and dropping that would break the existing behaviour. Cost if wrong: Insert Event works in one more case than Swift's.
9. **The window's Editor picker is four segment buttons in a `group` "Editor", 380 wide** (`S/DetailPane.swift:26-33`), as 10d's Paint/Erase segments are. The bottom pane keeps no picker of its own: its pane picker chooses (plan 7a Ruling 3). Cost if wrong: the tree's shape.
10. **`file.close` aimed at an editor window closes that window, not the project.** ⌘W in a torn window closed only it (`S/EditorWindows.swift:120-125`, README 43), as for plug-in windows (`closes_itself`). Cost if wrong: one match arm.
11. **`aWindowThatNeverDrewSnapshotsItsRowsAndCells` is not ported.** It tests that an AppKit window behind others still snapshots its layers. GPUI renders `ui.screenshot` itself, and `ui.tree` keeps the last frame, so the e2e reads the tree of a window that is not key instead (Task 7 step 3). Cost if wrong: a pixel check of a background window, should that ever differ.
12. **Zoom and bar settings stay per editor kind, shared by the pane and every window; scroll is per view.** This is Swift: each view adopts the layout's `ticksPerPoint` when it changes (`E/DrumGridView.swift:61-62,93-94`, `S/PianoRollPane.swift:86-92`), and Timeline View "switches every grid" (README 96). The brief asked for "its own zoom". Swift had none, so following it keeps `ui.json` simple and the views as they are. Cost if wrong: a `zoom` field per `TornWindow` and one read per view (backlog row).
13. **A window's models are made when it starts showing an editor and dropped when it stops.** This matches Swift's `prune*` (`M/DocumentModel.swift:388-392,417-420,482-487`). Switching a window to another editor and back starts that editor fresh: its chosen track, seed and selection go. Cost if wrong: none found. Swift's tests assert it.
14. **One hook, `slots_changed(before: SlotStates)`, replaces `detail_changed(before)`**, and prune calls it too. Before this slice, a pane pruned mid-stroke relied on the stroke's serial guard alone. Now every slot change cancels the stroke of a slot whose (kind, target) changed. Cost if wrong: none; it is 10d's rule applied to more slots.

## Controller decisions

- Ruling 12: the brief asked for per-window zoom; Swift shared one zoom per editor kind. Confirm parity, or ask for per-window zoom (a `zoom` per window in `ui.json`).
- Ruling 2: commands aimed at an editor window act on it (Swift's channel acted on the pane). Confirm.
- Ruling 5: the cap of 16 saved windows.

## Outcome

Filled in by the controller after the final review.

## Outcome (2026-11-29)

Eight tasks, 14 commits (2a0e7a11..15f9e6db), each task reviewed; final whole-branch review: one Important finding, fixed in 15f9e6db and re-reviewed. Controller rulings:

1. Ruling 12 confirmed: zoom and bar settings stay shared per editor kind, as Swift. Ruling 2 confirmed: a channel command aimed at an editor window acts on it, and without one on the pane. Ruling 5 confirmed: at most 16 saved windows reopen.
2. Slot-taking `*_in(slot, …)` variants were added and the old names kept as pane wrappers, instead of editing about 500 call sites; no existing assertion changed.
3. Window ids are never reused within a session (a task review graded the reuse minor; promoted, because a late event from a closed window could close or re-frame a new one). At ids saturated by a hostile `ui.json` the fallback can still reissue one; backlogged.
4. Close Detail Editor run from an editor window refuses with "No detail editor is open." Swift closed the pane's detail from there (`S/AppCommands.swift:215`); one window's command should not close another window's editor.
5. Three tasks shipped a "pane leak", a window path reading pane-only or document-wide state: a window's drum nudge, a window roll's Escape cancelling any gesture, and a List window's cell edit and focus. Each was fixed with a test against a window on another target, and the final review grepped all 68 pane wrappers for more.
6. The List focus leak caused a per-frame notify loop that hung a test for about 25 hours before the controller noticed. Every agent now runs cargo under a process-group timeout, and the controller runs a watchdog during each task.
7. Closing an editor window mid cell edit now commits the typed value; any other way a window goes ends the edit unsaved and gives the keys back.

