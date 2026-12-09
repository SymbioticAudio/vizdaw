# List editor: per-note rows and full-resolution values — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The List editor shows and edits velocities and 32-bit values at full resolution, if the user chooses, and shows each note's per-note controller values as editable, insertable rows under the note.

**Architecture:**
- A `ValueResolution` preference sits in `ListColumns`, beside the SMPTE frame rate, and reaches the cell text and typing through `ListContext`.
- Per-note rows are a new `ListSource::PerNote` that shares its note's `Arc<EventRow>`. Each per-note edit, insert or delete is an `EventEdit::Replace` of the note with an edited `per_note`.
- There are no core, FFI or file-format changes.

**Tech Stack:** Rust 2024, `vizdaw-app` (list logic, no GPUI), `vizdaw-gpui` (List view, headless `#[gpui::test]`), the scripted `FakeSession`.

**Spec:** `docs/superpowers/specs/2026-12-07-list-editor-midi2-design.md`. Read its "Decided" section before each task: the copy, ranges and controller's calls there are binding.

**Branch:** `list-midi2`, cut from `next-27.2`. The slice PR targets `next-27.2`, never `main`.

## Global Constraints

- **Scope:**
  - Files: `crates/vizdaw-app/src/list/*`, `crates/vizdaw-app/src/prefs.rs` (only if needed), `crates/vizdaw-gpui/src/list_editor.rs`, and their tests.
  - Do not change core-model, core-ffi, the piano roll, the Strip Chart or Select and Modify.
  - Do not touch `docs/testing/bugs.md`, `LICENSE` or `icons/svg/glyph-*`.
- **Model:** the project file format must not change; per-note data already exists in the model. If a task seems to need a format, core or FFI change, stop and report it; do not make it.
- **Out of scope:**
  - MIDI-CI, live MIDI 2.0 input, and full-resolution output to plug-ins.
  - Note attributes.
  - Linux- or Windows-specific work.
- **Names:** no vendor, DAW or brand names in repo or UI text.
- **UI copy:**
  - Plain English, matching the List editor's copy.
  - Use the spec's strings exactly: "Value Resolution", "MIDI 1.0 (0–127)", "Full Resolution", "Per-Note", "Per-Note Pitch Bend", "Per-Note Registered", "Per-Note Assignable", and the three insert refusals.
  - Range refusals use the existing form `"{what} must be {lo} to {hi}."`.
- **Resolution:** a value the user did not edit is never rewritten.
  - In MIDI 1.0 mode, an edited value is written with today's upscale (`Velocity7::up`, `Value7::up`, `Bend14::up`).
  - In Full Resolution mode, it is written exactly as typed.
- **Undo:** each user action is one undo step through `DocumentModel::edit` or `edit_all`. No new core command.
- **Gates:** `cargo fmt --check` and `cargo clippy --workspace --all-targets -- -D warnings` must pass before every push. CI stops at fmt.
- **Verification:** view work is verified by `crates/vizdaw-gpui/tests/list.rs` headless tests through the accessibility registry (`s.rows()`, `s.cell()`, `s.menu_items()`). Subagents have no GUI tools and take no screenshots.
- **Builds:** run `df -h ~` before building on the Mac, and clear `target/debug` between slices.
- **Commits:** end with the session's `Co-Authored-By` and `Claude-Session` lines.

## Review Focus

1. **An untouched value keeps its low bits** in either mode. This covers:
   - committing a cell's shown text;
   - editing another column of the same row;
   - switching modes and committing again;
   - editing one per-note point while the note's other points and its velocities stay bit-exact.
   Test: Task 2, `untouched_values_keep_every_bit`; Task 4, `editing_one_point_leaves_the_rest_bit_exact`.
2. **Notes with many points,** such as a drawn or recorded stroke with hundreds of points per note. The rows build quickly and do not copy the note per row. Test: Task 3, `a_note_with_two_thousand_points_builds_quickly`.
3. **Points outside their note.** A note shortened after its points were drawn, an imported offset at or past `duration`, or a note with no length must show without a panic. Moving such a point clamps it into the note. Test: Task 4, `moves_clamp_into_the_note`.
4. **Collisions.** Moving a point, or changing its controller, onto another point of the same kind at the same offset leaves exactly one point, the edited one. Test: Task 4, `a_point_landing_on_another_replaces_it`.
5. **Deleting a note together with some of its points,** or points of several notes, is one "Delete" step. It never sends a `Replace` for a note being deleted; the core would refuse it and the whole delete would fail. Test: Task 4, `deleting_a_note_with_its_points_sends_only_the_delete`.

---

### Task 1: The value-resolution preference and its formatting

**Files:**
- Modify: `crates/vizdaw-app/src/list/format.rs`. Add `ValueResolution`.
- Modify: `crates/vizdaw-app/src/list/rows.rs`. Add `ListColumns.values` and `ListContext.values`.
- Modify: `crates/vizdaw-app/src/list/model.rs` (`build_list`: `values: key.columns.values`).
- Modify: `crates/vizdaw-app/src/list/mod.rs` (export).
- Test: `crates/vizdaw-app/tests/list_format.rs`, `crates/vizdaw-app/tests/list_model.rs`

**Interfaces:**
- Produces, in `vizdaw_app::list`:
  - `#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)] #[serde(rename_all = "camelCase")] pub enum ValueResolution { #[default] Midi1, Full }`. It serialises as `"midi1"` and `"full"`.
  - `impl ValueResolution`:
    - `pub const ALL: [ValueResolution; 2]`
    - `pub fn title(self) -> &'static str`. Returns `"MIDI 1.0 (0–127)"` or `"Full Resolution"`.
    - `pub fn velocity(self, v: u16) -> i64`
    - `pub fn velocity_range(self) -> (i64, i64)`. Returns (0,127) or (0,65535).
    - `pub fn velocity_up(self, n: i64) -> u16`
    - `pub fn value(self, v: i64) -> i64`
    - `pub fn value_range(self) -> (i64, i64)`. Returns (0,127) or (0,4294967295).
    - `pub fn value_up(self, n: i64) -> u32`
    - `pub fn bend(self, v: i64) -> i64`
    - `pub fn bend_range(self) -> (i64, i64)`. Returns (−8192,8191) or (−2147483648,2147483647).
    - `pub fn bend_up(self, n: i64) -> u32`
    - In `Midi1` these call today's `Velocity7`, `Value7` and `Bend14`. In `Full` they are the identity, clamped. Bend is `v − 0x8000_0000`, and `bend_up(n) = (n + 0x8000_0000)` clamped to `0..=u32::MAX`.
  - `ListColumns.values: ValueResolution`. Serde key `values`, default `Midi1`. Keep `#[serde(default)]`.
  - `ListContext.values: ValueResolution`. `ListContext::new` sets `Midi1`.
  - `pub const VALUE_RESOLUTION: &str = "Value Resolution";` in `format.rs`, exported (the menu label).

- [ ] **Step 1: Write the failing tests.**
  - In `list_format.rs`, `value_resolution_reads_and_writes_both_ranges`:
    - `Midi1.velocity(0x8000) == 64` and `Full.velocity(0x8123) == 0x8123`.
    - `Full.velocity_up(65535) == 0xFFFF`.
    - `Full.value(i64::from(u32::MAX)) == 4294967295`.
    - `Full.bend(0x8000_0000) == 0`, `Full.bend(0) == -2147483648` and `Full.bend_up(2147483647) == u32::MAX`.
    - `Midi1.bend_up(0) == Bend14::up(0)`.
    - Every `*_up` clamps out-of-range input (`Full.value_up(-1) == 0`, `Full.velocity_up(70000) == 0xFFFF`).
  - In `list_model.rs`, `value_resolution_is_a_list_preference`:
    - A `Prefs::at` file written with `set_list_columns(ListColumns { values: ValueResolution::Full, ..Default::default() })` reads back `Full`.
    - A stored `list` value with no `values` key (`{"columns":{"fps":25}}`) reads `Midi1` and keeps `fps` 25.
    - `set_list_prefs` with `Full` rebuilds the rows (`builds()` goes up by one) and `list_context().values == Full`.
- [ ] **Step 2: Run them to see them fail.** `cargo test -p vizdaw-app --test list_format --test list_model value_resolution`. Expected: they do not compile (`ValueResolution` not found).
- [ ] **Step 3: Implement** the interfaces above.
- [ ] **Step 4: Run them to see them pass,** then run `cargo test -p vizdaw-app --test list_format --test list_model --test list_rows --test list_edit`. Expected: all pass.
- [ ] **Step 5: Commit** with the message `list: a value-resolution preference (MIDI 1.0 or full), stored with the columns`.

### Task 2: Cells and typing at the chosen resolution

**Files:**
- Modify: `crates/vizdaw-app/src/list/rows.rs`. `ListText::data2` and `ListText::summary` take `&ListContext`. The Data 2 cell, the Release cell and the summary use `c.values`.
- Modify: `crates/vizdaw-app/src/list/edit.rs`. `ListEdit::data2` takes `&ListContext`. Data 2 (note velocity, CC, channel and poly pressure, pitch bend) and Release parse and write through `c.values`.
- Test: `crates/vizdaw-app/tests/list_rows.rs`, `crates/vizdaw-app/tests/list_edit.rs`

**Interfaces:**
- Consumes: Task 1's `ValueResolution` and `ListContext.values`.
- Produces: no new public names. `ListText::cell` and `ListEdit::commit` keep their signatures.

- [ ] **Step 1: Write the failing tests.**
  - In `list_rows.rs`, `full_resolution_cells`, with `c.values = Full`:
    - A note with velocity `0x8123` and release `0x4000` shows Data 2 `"33059"` and Release `"16384"`.
    - A CC with value `0xFFFF_FFFF` shows `"4294967295"`.
    - Pitch bend `0x8000_0000` shows `"0"` and bend `0` shows `"-2147483648"`.
    - Program, CC number and automation cells read as they do in MIDI 1.0 mode.
    - The note's summary is `"Note C4, bar 1 beat 1, velocity 33059"`.
  - In `list_edit.rs`, `full_resolution_typing_writes_exact_values`, with `c.values = Full`:
    - Typing `"40000"` into a note's Data 2 sends `Replace` with `velocity == 40000`.
    - `"4294967295"` into a CC's Data 2 sends `value == 4294967295`.
    - `"-1"` into a bend sends `value == 0x7FFF_FFFF`.
    - `"65536"` into velocity is refused with `"Velocity must be 0 to 65535."`.
    - `"4294967296"` into a CC is refused with `"The value must be 0 to 4294967295."`.
  - In `list_edit.rs`, `untouched_values_keep_every_bit`, for each mode:
    - A note with velocity `0x8123`, release `0x4567` and one per-note point.
    - Committing the shown Data 2 or Release text is `ListChange::Unchanged`.
    - Committing `"D4"` into Data 1 sends a `Replace` whose velocity, release and `per_note` equal the original exactly.
    - In `Midi1`, typing `"65"` into Data 2 writes `Velocity7::up(65)` and leaves release `0x4567`.
  - Extend `hostile_text_never_traps` to run in `Full` too, adding `"99999999999999999999"`, `"-0"` and `"+5"`.
- [ ] **Step 2: Run them to see them fail.** `cargo test -p vizdaw-app --test list_rows --test list_edit`. Expected: the new tests fail; Full mode still shows 7-bit text.
- [ ] **Step 3: Implement.**
  - Route each 7-bit call in `rows.rs` `data2`/Release and `edit.rs` `data2`/Release through `c.values`.
  - Refusal ranges come from `*_range()`. Keep the `what` words used today: "Velocity", "Release velocity", "The value", "Pitch bend".
- [ ] **Step 4: Run them to see them pass,** with the whole `vizdaw-app` list suite: `cargo test -p vizdaw-app --test list_rows --test list_edit --test list_model --test list_format`.
- [ ] **Step 5: Commit** with the message `list: show and type velocities and 32-bit values at full resolution`.

### Task 3: Per-note rows: kind, source, ordering, filter and cell text

**Files:**
- Modify: `crates/vizdaw-app/src/list/rows.rs`
- Modify: `crates/vizdaw-app/src/list/mod.rs` (exports)
- Test: `crates/vizdaw-app/tests/list_rows.rs`

**Interfaces:**
- Consumes: Task 2's context-aware `data2`.
- Produces, in `vizdaw_app::list`:
  - **`ListKind::PerNote`:**
    - `name()` is `"perNote"` and `title()` is `"Per-Note"`.
    - `event_kind()` is `None` and `is_midi()` is `true`.
    - In `ALL`, it comes straight after `Note` (15 entries).
    - It is not yet in `INSERTABLE`; Task 5 adds it.
  - **`ListSource::PerNote { lane: LaneRef, note: Arc<EventRow>, index: usize }`.** `index` is the point's index in `note.per_note`. Every per-note row of one note shares the same `Arc`.
  - **`ListRow` additions:**
    - `ListRow::new` gives a per-note row the ID `format!("p{}.{}", note.id, index)`.
    - `pub fn per_note(&self) -> Option<(&EventRow, &PerNotePoint)>`. Returns the note and the point.
    - `pub fn note(&self) -> Option<&EventRow>`. Returns the event for a Note row, or the parent note for a per-note row.
    - `ListRow::event()` stays `None` for per-note rows.
    - `ListRow::tick()` is `note.tick + point.offset`.
    - `ListRow::kind()` is `PerNote`.
    - `ListRow::lane()` is the note's lane.
    - `pub fn is_child(&self) -> bool`. True for per-note rows.
  - **`pub fn per_note_title(kind: PerNoteKindRow) -> &'static str`.** Returns `"Per-Note Pitch Bend"`, `"Per-Note Registered"` or `"Per-Note Assignable"`.

- [ ] **Step 1: Write the failing tests** in `list_rows.rs`.
  - **`per_note_rows_follow_their_note`.** Notes 1 at 0 and 2 at Q. Note 1 has points (Registered 74 at offset Q/2, value `Value7::up(100)`), (PitchBend at 0, `0x8000_0000`) and (Assignable 3 at Q/2). Expected:
    - The IDs are `["e1", "p1.1", "p1.0", "p1.2", "e2"]`: sorted by offset, then bend, registered, assignable. The point at Q/2 stays under note 1 even though note 2 starts at Q.
    - The Kind cells are "Per-Note Pitch Bend", "Per-Note Registered" and "Per-Note Assignable".
    - Data 1 is `""`, `"74"` and `"3"`.
    - In `Midi1`, Data 2 is `"0"` for the bend and `"100"` for Registered 74.
    - In `Full`, the bend's Data 2 is `"0"` and Registered 74's is the raw value.
    - Position is the note start plus the offset.
    - Track is the note's track. Destination, End, Length, Release and Mute are `""`.
    - The summary is `"Per-Note Registered, bar 1 beat 1, 74, 100"`, following the existing kind/at/data join.
  - **`per_note_rows_obey_the_filter`:**
    - Hiding `PerNote` removes only the `p…` rows.
    - Hiding `Note` removes the notes and their points.
    - A destination filter that hides the note's destination hides its points.
    - A block range that starts after the note but before a point still leaves the point out, because the note is out.
    - `ListFilter`'s serde round trip keeps `"perNote"`.
  - **`per_note_rows_are_editable_where_the_spec_says`:**
    - `ListText::editable` is true for Position, Data 1 (registered and assignable only) and Data 2.
    - It is false for every other column.
  - **`a_note_with_two_thousand_points_builds_quickly`:** 200 notes with 2,000 points each build in under the bound the existing 100,000-event test uses. Every per-note row of one note holds the same `Arc` (`Arc::ptr_eq`).
- [ ] **Step 2: Run them to see them fail.** `cargo test -p vizdaw-app --test list_rows per_note`. Expected: compile errors (`ListKind::PerNote` not found).
- [ ] **Step 3: Implement.**
  - In `build_rows`, the sort key becomes `(tick, class, lane index, id, sub)`:
    - a note and its points share the note's tick and ID;
    - `sub` is 0 for the note and `1 + rank` for its points, where rank orders points by (offset, bend < registered < assignable, index).
  - Per-note rows are added only when the note's own row was added and `filter.shows(PerNote, note dest)`.
  - Data 2 for bend uses `c.values.bend` and the others use `c.values.value`.
  - Add the `PerNote` arm to every `match` on `ListSource` in `rows.rs`.
- [ ] **Step 4: Run them to see them pass,** then the full list suite (as in Task 2).
- [ ] **Step 5: Commit** with the message `list: per-note controller rows under their note, with a Per-Note filter`.

### Task 4: Editing and deleting per-note rows

**Files:**
- Modify: `crates/vizdaw-app/src/list/edit.rs` (`ListEdit::commit`, `ListDelete::commands`)
- Modify: `crates/vizdaw-app/src/list/model.rs` (`list_follow`, `list_select_in`)
- Test: `crates/vizdaw-app/tests/list_edit.rs`, `crates/vizdaw-app/tests/list_model.rs`

**Interfaces:**
- Consumes: Task 3's `ListSource::PerNote`, `ListRow::per_note()` and `ListRow::note()`.
- Produces:
  - **`pub(crate) fn with_per_note(note: &EventRow, change: impl FnOnce(&mut Vec<PerNotePoint>)) -> ListChange`** in `edit.rs`.
    - It applies `change`.
    - It drops duplicates of (kind, offset), keeping the last one written.
    - It sorts by offset, as a stable sort.
    - It returns `ListChange::Edit(EventEdit::Replace { event: note.id, row }, tick)`, or `Unchanged` when nothing changed.
  - `ListChange::Edit`'s tick for a per-note edit is the point's new absolute tick.

- [ ] **Step 1: Write the failing tests** in `list_edit.rs`.
  - **`per_note_cells_replace_their_note`:**
    - Typing a Position one beat later moves only that point's offset.
    - Typing `"110"` into Data 2 in `Midi1` writes `Value7::up(110)`. In `Full`, `"123456789"` writes 123456789.
    - On a bend in `Full`, `"-5"` writes `0x8000_0000 - 5`.
    - Data 1 accepts:
      - `"75"` on a Registered row: Registered 75;
      - `"a 4"`: Assignable 4;
      - `"bend"`: PitchBend, keeping the value;
      - `"74"` on a bend row: Registered 74.
    - `"256"` is refused with `"The controller number must be 0 to 255."`.
    - `"x"` is refused with `"Type a number 0 to 255, r 74, a 3 or bend."`.
    - Each result is a single `EventEdit::Replace` of the note.
  - **`editing_one_point_leaves_the_rest_bit_exact`:** after a value edit, the note's velocity, release velocity, attribute and every other point are equal to the originals.
  - **`moves_clamp_into_the_note`:**
    - A Position before the note start gives offset 0.
    - A Position past the end gives `duration - 1`.
    - On a note of length 0 every move gives 0.
    - A point already at offset `duration + 10` (a shortened note) shows, and moving it keeps it in range.
  - **`a_point_landing_on_another_replaces_it`:** moving a Registered 74 point onto another Registered 74 point's offset, or changing Data 1 to match one at the same offset, leaves one point there holding the edited value.
  - **`deleting_a_note_with_its_points_sends_only_the_delete`**, for `ListDelete::commands`:
    - Points of notes 1 and 2 give two `Replace`s.
    - Note 1 with its own points gives one `Delete { events: [1] }` and no `Replace` for 1.
    - A mix gives `Delete` plus `Replace` for note 2 only.
  - In `list_model.rs`, **`per_note_edits_follow_and_select_the_note`:**
    - After a `list_commit` on `p1.0` that moves it, the cursor is on the moved point's new row ID.
    - The document selection is `events == [1]`.
    - `list_delete` of two points from different notes is one `edit_all` named "Delete" (`fake.edit_alls()`).
- [ ] **Step 2: Run them to see them fail.** `cargo test -p vizdaw-app --test list_edit --test list_model per_note`. Expected: they fail.
- [ ] **Step 3: Implement.**
  - **Commit routing:** add `ListSource::PerNote` to the routing in `ListEdit::commit`. Position uses `Self::position`, then clamps the offset to `0..=max(duration - 1, 0)`.
  - **Delete:** `ListDelete::commands` collects per-note rows by note ID and skips the notes in `events`. Within the same note, it removes indices from the highest down.
  - **Follow and select in `model.rs`:**
    - `list_follow` finds a per-note row by note ID, `ListKind::PerNote` and tick. It selects the note.
    - `list_select_in` maps a per-note row to its note's ID, de-duplicated.
- [ ] **Step 4: Run them to see them pass,** then the full list suite.
- [ ] **Step 5: Commit** with the message `list: edit, move and delete per-note values, one undo step each`.

### Task 5: Inserting a per-note value

**Files:**
- Modify: `crates/vizdaw-app/src/list/rows.rs`. Add `ListKind::PerNote` to `INSERTABLE`, right after `PolyPressure` (12 entries).
- Modify: `crates/vizdaw-app/src/list/edit.rs` (`ListInsert::per_note`)
- Modify: `crates/vizdaw-app/src/list/model.rs`. In `list_insert_in`, add a `PerNote` branch before the map-kind handling, and the status constants.
- Modify: `crates/vizdaw-app/src/list/mod.rs` (exports)
- Test: `crates/vizdaw-app/tests/list_edit.rs`, `crates/vizdaw-app/tests/list_model.rs`

**Interfaces:**
- Consumes: Task 4's `with_per_note`. Task 3's `ListRow::note()`.
- Produces:
  - **`pub fn ListInsert::per_note(note: &EventRow) -> Result<EditCommand, &'static str>`.**
    - It adds `PerNotePoint { kind: PitchBend, offset: 0, value: 0x8000_0000 }`.
    - It returns one of the refusal constants below when it cannot.
  - **`pub const INSERT_NO_NOTE: &str = "There is no note to insert into: select a note first.";`**
  - **`pub const INSERT_NOTE_EMPTY: &str = "A note with no length has no per-note values.";`**
  - **`pub const INSERT_BEND_TAKEN: &str = "This note already has a per-note pitch bend at its start.";`**

- [ ] **Step 1: Write the failing tests.**
  - In `list_edit.rs`, **`inserting_a_per_note_bend`:**
    - On a note with no points, the result is a `Replace` whose `per_note == [bend at 0, 0x8000_0000]`.
    - On a note with a bend at 0, it is `Err(INSERT_BEND_TAKEN)`.
    - On a note with duration 0, it is `Err(INSERT_NOTE_EMPTY)`.
    - On a note with a Registered 74 point at 0, it adds the bend and keeps the Registered 74 point.
  - In `list_model.rs`, **`per_note_insert_uses_the_cursor_note`:**
    - With the cursor on `e1`, `list_insert(Some(PerNote))` sends one `Replace` of note 1. The cursor moves to the new `p1.*` row, and `last_insert_kind()` is `PerNote`.
    - With the cursor on a per-note row of note 2, it inserts into note 2.
    - With the cursor on a CC row or none, nothing is sent and the status is `INSERT_NO_NOTE`.
    - The list's target and lanes do not change: no `list_show_sequence_in`.
- [ ] **Step 2: Run them to see them fail.** `cargo test -p vizdaw-app --test list_edit --test list_model insert`. Expected: they fail.
- [ ] **Step 3: Implement** the interfaces. In `list_insert_in`, `PerNote` returns before `list_insert_tick` and before the `event_kind().is_none()` map-kind paths. It sets `last_insert_kind` only when the edit applied.
- [ ] **Step 4: Run them to see them pass,** then the full list suite. Check that the gpui test `the_insert_menu_lists_every_kind_on_a_track` still passes: it reads `INSERTABLE`. Run `cargo test -p vizdaw-gpui --test list`.
- [ ] **Step 5: Commit** with the message `list: Insert Per-Note adds a per-note bend at the selected note's start`.

### Task 6: The List view: the resolution menu, indented per-note rows, and editing them

**Files:**
- Modify: `crates/vizdaw-gpui/src/list_editor.rs`:
  - the Columns menu group;
  - `RowState.child`;
  - indentation in `row()`;
  - `same_row` for `PerNote`.
- Test: `crates/vizdaw-gpui/tests/list.rs`

**Interfaces:**
- Consumes:
  - Task 1's `ValueResolution::{ALL, title}` and `VALUE_RESOLUTION`. The menu items call `set_list_columns(|c| c.values = v, cx)`, as the frame rate items do.
  - Task 3's `ListRow::is_child()`.
  - Tasks 4–5 through the model.
- Produces:
  - `RowState.child: bool`. A child row's Kind cell gets 12 points of extra left padding.
  - `same_row` compares two `PerNote` sources by note ID, index and point kind.

- [ ] **Step 1: Write the failing headless tests** in `list.rs`. Add a fake in the test file: `roll_fake()` with note 1 given two points (PitchBend at 0, `0x8000_0000`; Registered 74 at 7680, `Value7::up(100)`) through `fake.set_events(3, 31, …)`.
  - **`the_columns_menu_chooses_the_value_resolution`:**
    - The Columns menu shows a `"Value Resolution"` label, then `"MIDI 1.0 (0–127)"` (selected) and `"Full Resolution"`.
    - Clicking `"Full Resolution"` sets `d.list_prefs().columns.values == Full` and `a.prefs.list().columns.values == Full`.
    - The first note's Data 2 cell reads `"32768"`.
    - Clicking `"MIDI 1.0 (0–127)"` brings back `"64"`.
  - **`per_note_rows_show_indented_and_edit`:**
    - The rows' labels are, in order: `FIRST`, `"Per-Note Pitch Bend, bar 1 beat 1, 0"`, `"Per-Note Registered, bar 1 beat 1, 74, 100"`, then `SECOND`.
    - The window's `ListState` rows for the `p…` IDs have `child == true`.
    - Begin editing `p1.1`'s Data 2, type `"110"` and press Return. The fake's last edit is a `Replace` of event 1 with Registered 74 at `Value7::up(110)`, and nothing else in the note changes.
    - Delete with `p1.0` selected sends a `Replace` of event 1 without the bend.
  - **`the_show_and_insert_menus_offer_per_note`:**
    - `"Per-Note"` is in the Show menu, toggled on, right after `"Note"`. Clicking it hides the `p…` rows.
    - With `e1` selected, the Insert menu's `"Per-Note"` sends one `Replace` of event 1, and the split button then reads `"Insert Per-Note"`.
- [ ] **Step 2: Run them to see them fail.** `cargo test -p vizdaw-gpui --test list per_note value_resolution`. Expected: they fail.
- [ ] **Step 3: Implement.**
  - The Columns menu, after the frame rate group: `Entry::Separator`, then `Entry::Label(VALUE_RESOLUTION)`, then one `Entry::item` per `ValueResolution::ALL`, selected when `state.prefs.values == v`.
  - `RowState.child` comes from `ListRow::is_child`.
- [ ] **Step 4: Run them to see them pass,** then run the whole view suite and the gates:
  - `cargo test -p vizdaw-gpui --test list`
  - `cargo test -p vizdaw-app`
  - `cargo fmt --check`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  Expected: all clean.
- [ ] **Step 5: Commit** with the message `list view: Value Resolution in Columns; per-note rows indented under their note`.
