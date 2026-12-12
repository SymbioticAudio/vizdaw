# List editor: per-note rows and full-resolution values — design

**Date:** 2026-12-07. **Target:** 27.2, branch `next-27.2` (slice branch `list-midi2`).
**Source:** the owner's two backlog rows in `docs/feature-backlog.md` ("The List editor shows per-note expression", "High-resolution values in the List editor"), 2026-12-07. The owner opted out of design questions for these rows, so every open choice below marked **Controller's call** is the controller's, with its reason.

## Intent

The model already stores MIDI 2.0 data: 16-bit velocities, 32-bit controller, pressure and bend values, and per-note controllers on each note (`Note.per_note`). The List editor shows only a MIDI 1.0 view of the values and nothing of the per-note controllers; only the piano roll's Expression pane shows those. The List editor should show and edit everything a note carries, at the resolution the model keeps.

## Goals

1. A value-resolution choice for the List editor: **MIDI 1.0 (0–127)** (the default, today's display) or **Full Resolution**.
2. Per-note controller values shown as rows under their note, filterable, editable (position, controller, value, delete) and insertable, each edit one undo step.

## Non-goals

- MIDI-CI, live MIDI 2.0 input, and sending full-resolution values to plug-ins. These wait for the owner (backlog row "Live MIDI 2.0 on the Mac").
- The piano roll, the Expression pane, the Strip Chart, and Select and Modify. They keep their own value display.
- Linux- or Windows-specific work.
- Note attributes (`NoteAttribute`). **Controller's call:** out. Showing one needs its own column or row and names for the attribute types, and editing it needs type-specific ranges, so it is not trivial.
- Any change to the project file format. Per-note data and every value are already in the model.

## Constraints

- No vendor, DAW or brand names in repo or UI text. UI copy is plain English and matches the List editor's existing copy (Title Case menu items, "X must be A to B." refusals).
- `cargo fmt --check` and `cargo clippy -D warnings` are CI gates.
- View work is verified by the gpui headless tests (`crates/vizdaw-gpui/tests/list.rs`), not by screenshots.
- `docs/testing/bugs.md`, `LICENSE` and `icons/svg/glyph-*` are not touched.

## What the code has today (findings that shape the design)

- **View options live in the bar's Columns menu,** not in a View menu or toolbar. The SMPTE frame rate sits there as a labelled group of choices. They are stored in `ListColumns` inside `ListPrefs`, under the preferences key `list` (`prefs.rs` `set_list_columns`), and every open document takes them through `AppState::push_list_prefs`. `ListColumns` is part of the rows cache key, and `ListContext` is built from it, so cell text can follow it.
- **7-bit mode already keeps untouched low bits.** `ListEdit::commit` treats text equal to the shown cell as no change. A cell edit sends `EventEdit::Replace` with a clone of the whole row, changing one field. An edited value is written with the MIDI 2.0 upscale (`Velocity7::up`, `Value7::up`, `Bend14::up`). Nothing needs fixing; tests pin it.
- **Per-note values reach the List already:** `EventRow.per_note: Vec<PerNotePoint { kind: PerNoteKindRow, offset, value }>`. `EventEdit::Replace` round-trips them. The core does **not** check per-note offsets on Replace, so the List must keep each offset inside the note (`0..duration`) and keep the list sorted by offset, as `SetPerNote` does.
- **`SetPerNote` replaces every value of one kind in a tick range.** It cannot move one point without deleting the others in between. So per-note edits use `Replace` on the note.
- **Poly pressure insertion** is the Insert split button and menu (`DocumentModel::list_insert_in` → `ListInsert::command` → `EventEdit::Insert`). It inserts at the cursor row's tick with pitch 60, and does **not** take the selected note.
- **The Expression pane's names** are "Per-Note Pitch Bend", "Registered n (Name)" and "Assignable n" (`piano_roll/expression.rs`). There is no RPN/ANN/CC wording in the code base.
- **A human form for 32-bit values:** the code has `percent` (one decimal place) for automation, but it holds about 1000 steps and cannot round-trip a 32-bit value. Select and Modify's Value fields use the raw range `0..=u32::MAX`.

## Approaches considered

**Resolution:**
- (A) One global toggle, two modes. **Chosen** (given in the brief).
- (B) A separate column for the full value. Rejected: it doubles the width, and it is unclear which of the two cells is the one you type into.
- (C) Per-kind settings. Rejected: more UI for no request.

**Per-note rows:**
- (A) Rows of their own, kept under their note. **Chosen.**
- (B) A note row that expands. Rejected: the List has no tree today, and the keyboard model would need new keys.
- (C) Per-note rows sorted by absolute time among the other events. Rejected: a point would land far from its note, under other notes' rows.

**Per-note edits:**
- (A) `Replace` on the note with an edited `per_note`. **Chosen:** one undo step, and it can move one point exactly.
- (B) `SetPerNote`. Rejected for the reason above.
- (C) A new core command. Rejected: not needed, and it would widen the change.

## Decided

**Resolution (given):**
- A two-way choice. **MIDI 1.0 (0–127)** is the default. **Full Resolution** shows velocity and release velocity 0–65535 and pitch bend as a signed value centred on 0.
- Typing writes at the shown resolution. An untouched field never changes.
- It is a per-user preference, not saved in the project.

**Resolution — Controller's calls:**
- **Full Resolution shows CC, channel pressure, poly pressure and per-note controllers as raw integers 0–4294967295.** Reason: the only human form in the code (`percent`) is lossy, and raw integers match Select and Modify's Value range.
- **Pitch bend in Full Resolution is −2147483648…2147483647,** with 0 at the model's centre `0x8000_0000`. Reason: the 32-bit form of today's −8192…8191.
- **The choice lives in the Columns menu,** after the frame rate group: a label "Value Resolution" and two choices, "MIDI 1.0 (0–127)" and "Full Resolution". Reason: that is where the List's other view options are, laid out as the frame rate group is. The items are Title Case to match the menu ("Release Velocity", "Show Everything").
- **It is stored as `ListColumns.values: ValueResolution`** (`"midi1"` or `"full"`, default `midi1`) in the `list` preference. Reason: the frame rate is stored there, and an older preferences file with no key reads as the default.
- **The row summary (the screen reader's label) follows the mode,** for example "velocity 32768". Reason: it reads what is shown.
- **Program, controller number, bank, automation percent and positions do not change with the mode.** Reason: they have no hidden resolution.

**Per-note rows (given):**
- Rows are indented under their note.
- Position is note start + offset.
- Data 1 is the controller number where there is one; Data 2 is the value.
- There is a new "Per-Note" entry in the Show menu's kinds.
- Position, value and delete are editable.
- Insert puts a per-note value at the note's start, through the Insert menu.
- Every edit is one undo step.

**Per-note rows — Controller's calls:**
- **The Kind column reads "Per-Note Pitch Bend", "Per-Note Registered" or "Per-Note Assignable",** and Data 1 holds the number ("74"; empty for bend). Reason: these are the Expression pane's MIDI 2.0 names, and a Controller row is laid out the same way (Kind "Controller", Data 1 = number).
- **The new kind is `ListKind::PerNote`,** titled "Per-Note" and named `perNote` in preferences and `ui.json`. It is placed after Note in the Show menu. Reason: the rows live under notes. An unknown name in an older build's filter is already kept as it is (`ListFilter::other_kinds`), so this is a new value in an existing list of strings, not a format change.
- **Per-note rows show only when their note row shows:** the Note and Per-Note kinds are both shown, the note's destination passes the destination filter, and the note starts inside the block. Reason: a point with no note above it has nothing to be indented under.
- **Per-note rows show by default,** like every other kind. Reason: that is what the owner asked to see. Show hides them.
- **Ordering:** a note's points follow it, sorted by offset and then by kind (bend, registered, assignable). Reason: this is stable and readable, and it matches the model's sort by offset.
- **Row ID** is `p<note id>.<index in per_note>`. After an edit, the cursor finds its row again by note, kind and tick. Reason: an index shifts when points re-sort.
- **Columns on a per-note row:**
  - Position can be edited. SMPTE is shown but read-only.
  - Track shows the note's track.
  - Destination, End, Length, Release and Mute are empty and read-only, because the point has none of its own.
  - Reason: the smallest set that covers the brief.
- **Moving a point clamps its offset to `0..=duration−1`** (0 for a note with no length). Landing on a point of the same kind at the same offset replaces that point. Reason: `SetPerNote`'s rule is that only ticks inside the note count and one value is kept per tick.
- **Data 1 can be edited on a per-note row.** It accepts:
  - a number 0–255, which keeps the family (on a bend row it means Registered);
  - `r 74` or `registered 74`;
  - `a 3` or `assignable 3`;
  - `bend` or `pitch bend`.
  The value is kept as it is. Reason: Insert always makes a bend, and this is how the user turns it into Timbre (Registered 74). It is the same pattern as poly pressure, where Insert makes C4 and the user types the pitch into Data 1.
- **Insert:**
  - The Insert menu gains "Per-Note" (no ellipsis, as no dialog opens).
  - It adds a Per-Note Pitch Bend at centre (`0x8000_0000`) at the start of the cursor row's note. The cursor row can be the note or one of its per-note rows.
  - It refuses, with a status line, when there is no such note ("There is no note to insert into: select a note first."), when the note has no length ("A note with no length has no per-note values."), or when the note already has a bend at its start ("This note already has a per-note pitch bend at its start.").
  - Reason: this follows the brief's "on a selected note … at the note's start". The poly pressure route (`list_insert_in`) is reused, with a branch, because this edits a note instead of inserting an event.
- **Undo names:** an edit, a move or an insert is the core's "Edit Event", as other List cell edits are. A delete is the List's existing "Delete" group. Deleting a note and its points together sends only the note's delete. Reason: the existing command path; no new names.
- **Selecting a per-note row selects its note** in the document selection. Reason: the selection holds events, and the note is the event.
- **A note's per-note rows share one `Arc<EventRow>` of the note.** Reason: a drawn or recorded stroke can hold hundreds of points, and copying the note per row would cost O(n²).

## Left to the builder

- The indentation's width. Suggested: 12 points on the Kind cell, using the existing cell padding.
- Helper names inside `format.rs`, `rows.rs` and `edit.rs`, beyond the interfaces the plan fixes.
- The wording of test names.
