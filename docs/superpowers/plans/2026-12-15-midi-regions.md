# MIDI Regions and the Split Tool — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:**
- Every MIDI event on a track belongs to a stored, named MIDI region. Regions move, copy, trim, split, join, rename, mute, loop and delete like audio regions do.
- Audio regions gain edge trimming in the arrangement.
- A fourth tool, Split, cuts audio and MIDI regions. Edit ▸ Split at Playhead and Edit ▸ Join do the same from the menu.
- Old songs open with their notes grouped into regions, and they play exactly as before.
- Co-Producer reaches all of it through the widened `region.*` commands.

**Architecture:**
- **Model:** a region is a new event, `EventBody::MidiRegion`, in the take, with absolute ticks. Each MIDI or Text event gains `Event.region: Option<EventId>`, naming its owner. Notes stay flat, so the event index, selection, every `EventCmd`, Modify, undo and the editors keep working.
- **Ownership:** one shared helper, `midi_region::rehome`, applies the spec's "moving notes" rule. Every command that inserts events or changes an event's tick calls it.
- **Playback:** `flatten` plays an owned event only inside its region's window `[start, start + length)` on the raw tick. It cuts notes at the region's end, skips muted regions and repeats looped ones.
- **Commands:** a new `RegionCmd` (`command/region.rs`) holds Insert, Move, Copy, Trim, Split, SplitEvery, Join, SetName and SetLoop. Mute reuses `EventCmd::SetMute` and delete reuses `EventCmd::Delete`, which takes a region's owned events with it.
- **FFI and UI:** blocks become one box per region, MIDI or audio. Loose events still show as computed blocks. The app sends `EditCommand::Region { edit: RegionEdit }`.

**Tech Stack:** Rust workspace. Crates: core-model, core-engine, core-io, core-ffi (package `core-ffi`, imported as `vizdaw_ffi`), core-control, vizdaw-app, vizdaw-gpui (GPUI), vizdaw-mcp, vizctl.

**Spec:** `docs/superpowers/specs/2026-12-15-midi-regions-design.md`. Read it with this plan. Recon with file:line references is in `.superpowers/recon-midi-regions.md` (git-ignored; the controller pastes the relevant lines into each brief).

## Global Constraints

- Format VERSION 16, with `migrate_v15_to_v16`. The MIDI effects slice merges v15 first. If this branch runs Task 2 before that merge, the controller adjusts the numbers.
- Migration grouping: a new region after `SILENCE_GAP` = 4 beats (4 × `PPQ` = 61 440 ticks) of silence. A region runs from its first event's tick to the latest event end, and is at least 1 tick past its last event's tick. Its name is the track's name.
- `fixtures/demo.offline.txt` must not change (`crates/vizdaw-play/tests/cli.rs`).
- Ownership: `region` is set only on events where `midi_region::ownable` is true (`is_midi()`, plus Text). It is never set on Automation, AudioRegion, Reference or MidiRegion events. The owner must be a MidiRegion in the same take. This is checked when commands run, not when a file is validated.
- Window: an owned event plays only if its raw tick (before play quantize and play shift) is in `[start, start + length)`. A note still sounding at the end is cut there.
- Bars: "to the bar line" means `bar_floor` for a start and `bar_ceil` for an end, using the sequence's `MeterMap`.
- Refusal words, verbatim:
  - "Nothing to split here"
  - "Unloop the region to split it"
  - "Unloop the regions to join them"
  - "Join regions on one track"
  - "Join works on MIDI regions"
  - "Join brought back N hidden notes" (only when N > 0)
- Loops: `LoopCount::Count(1)` is off. `Count(2..=16)` comes from the menu. `LoopCount::Fill` is "Until next region". In FFI rows, `0` means Fill.
- Split tool: `Tool::Split` comes fourth, titled "Split". Its icon role is `tool.split` with a placeholder file until symbiotic-design 0.2.5 is tagged; then the standard icon is `razor`, labelled "Split tool". Never commit glyph artwork (`icons/svg/glyph-*`, `glyphs.json`, `coverage.md`, `roles.json`).
- B-003 (the arrangement won't select or drag a MIDI block) is fixed by the controller outside this plan. The GPUI tasks build on that fix.
- Subagents have no GUI. GPUI work is tested through `vizdaw-app` models (`FakeSession`, `DocumentModel`) and the existing `vizdaw-gpui/tests` patterns (`TestAppContext`, `region_menu.rs`).
- No vendor, DAW or brand names (`crates/core-control/tests/names.rs`).
- Never overwrite or delete `.proptest-regressions`. If a property test fails, fix the code.
- Before every commit, run `cargo fmt --check` and `cargo clippy --workspace --all-targets -- -D warnings`. `cargo test` takes one name filter per run.
- Every new feature gets Co-Producer commands in its own task (coverage rule). Ask rules follow the base rule: free on Co-Producer's own tracks, ask on the composer's.
- Manual check rows: M81 onward, L74 onward, W49 onward (`docs/testing/manual-checks.md`).
- Commit trailers:
  `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`
  `Claude-Session: https://claude.ai/code/session_01QPzFTS3DgR5v1Njo5p5jh7`

## Review Focus

1. **An old song whose silence-gap group ends on a point event (a CC or program change) or starts on a pickup (negative tick).** It still plays that event. A region ending exactly at the last point would hide it. Pinned in Task 2: `migration_keeps_a_trailing_point_and_a_pickup_audible`.
2. **An old song with notes on inactive takes.** Every take is grouped, and switching to an old take plays its notes. Pinned in Task 2: `every_take_is_grouped_and_a_take_switch_plays_its_notes`.
3. **Play quantize or play shift that pushes a note across a region's edge.** The window tests the raw tick, so a note inside the region still plays, and one outside it stays silent, whatever the quantize does. Pinned in Task 3: `quantize_and_shift_never_hide_a_note_inside_the_window`.
4. **Dragging a region to a drum track, or to a track whose active take is not the first.** The owned notes keep their owner, go into the target's active take and get drum rows. Hidden notes go too. Pinned in Task 5: `moving_a_region_to_a_drum_track_keeps_owners_and_adds_rows`.
5. **Saving and reopening a song with a trimmed region (hidden notes) and a looped region.** It reopens identical and plays the same. Pinned in Task 18: `a_trimmed_looped_region_saves_and_reopens_the_same`.

---

### Task 1: Model — the region event, the owner field, shared grouping

**Files:**
- Create: `crates/core-model/src/midi_region.rs` (exported from `lib.rs`)
- Modify:
  - `crates/core-model/src/event.rs`: `EventBody::MidiRegion`, `EventKind::MidiRegion`, `Event.region`. `is_point` and `is_midi` are false for MidiRegion.
  - `crates/core-model/src/rules.rs`: field checks.
  - Every exhaustive match on `EventBody`/`EventKind` across the workspace (the compiler lists them).
  - The three `Event { .. }` literals: `command/audio.rs:322`, `core-ffi/src/edit.rs:88`, `vizdaw-app/src/list/rows.rs:396`.
  - `crates/core-ffi/src/events.rs`: `EventKindRow::MidiRegion`. A MidiRegion row has `duration` = length, `region_name` = name, and `ref_loops` = the loop count (0 = Fill).
  - `crates/core-ffi/src/blocks.rs`: the `SilenceGap` branch uses `gap_groups`, and the old grouping code goes.
- Test: `crates/core-model/tests/midi_regions.rs`, `crates/core-ffi/tests/blocks.rs` (existing, must pass unchanged)

**Interfaces:**
- Produces:
  - `EventBody::MidiRegion { length: Tick, #[serde(default, skip_serializing_if = "Option::is_none")] name: Option<String>, loop_count: LoopCount }`.
  - `EventBody::midi_region(length: Tick) -> EventBody`, with no name and `Count(1)`.
  - `Event.region: Option<EventId>`, with `#[serde(default, skip_serializing_if = "Option::is_none")]`. `Event::spec()` drops it, and `EventSpec::with_id` sets it to `None`.
  - In `midi_region`:
    - `pub const SILENCE_GAP: Tick` (4 × PPQ).
    - `pub struct GapGroup { pub start: Tick, pub end: Tick, pub last: Tick, pub members: Vec<usize> }`.
    - `pub fn gap_groups(spans: &[(Tick, Tick)], gap: Tick) -> Vec<GapGroup>`. Input is `(tick, end)` sorted by tick. A span joins the group when `tick − group.end < gap.max(1)`, which is the blocks.rs rule.
    - `pub fn region_span(g: &GapGroup) -> (Tick, Tick)`, returning `(start, length)` with `length = max(end, last + 1) − start`.
    - `pub fn ownable(body: &EventBody) -> bool`.
    - `pub fn window(e: &Event) -> Option<(Tick, Tick)>`, giving `[start, end)` for a MidiRegion.
    - `pub fn owned(take: &Take, region: EventId) -> Vec<EventId>`, in take order.
    - `pub fn owner_at(take: &Take, tick: Tick) -> Option<EventId>`: the latest-starting region whose window holds `tick`, with the higher id winning a tie.
    - `pub fn bar_floor(meter: &MeterMap, t: Tick) -> Tick` and `pub fn bar_ceil(meter: &MeterMap, t: Tick) -> Tick`. A tick already on a bar line returns itself.
    - `pub fn wrap_loose(events: &mut Vec<Event>, name: Option<String>, alloc: &mut dyn FnMut() -> EventId)`: groups the loose ownable events by `SILENCE_GAP`, pushes one region per group with the `region_span` extent, and sets the owners.
    - `pub fn has_loose(doc: &Document, seq: SeqId) -> bool`.
  - Rules: `length ≥ 1` (key `region.length`). The name uses the audio region name rules (`valid_name`, `MAX_INFO_BYTES`). For `Count(n)`, n ≥ 1.

- [ ] **Step 1: Write the failing tests** in `midi_regions.rs`:
  - `gap_groups_split_after_four_beats`: spans (0,100), (100+SILENCE_GAP−1, …) and (far, …) give 2 groups. A span starting exactly `SILENCE_GAP` after the end starts a new group.
  - `region_span_reaches_one_past_a_trailing_point`: group start 0, end 3840, last 7680 (a CC) gives `(0, 7681)`.
  - `owner_at_prefers_the_latest_start`: regions [0,4·PPQ) and [2·PPQ,6·PPQ). At 3·PPQ the second wins, and at PPQ the first.
  - `bar_floor_and_ceil_follow_the_meter`: in 4/4, bar_ceil(1) = 4·PPQ and bar_floor(4·PPQ) = 4·PPQ. After a 3/4 change, the bar lines are 3·PPQ apart.
  - `wrap_loose_skips_automation_and_owned_events`.
  - `a_region_round_trips_through_json_and_owner_is_omitted_when_none`.
  - `region_fields_are_checked`: length 0, a name with a control character, and `Count(0)` are refused.
- [ ] **Step 2: Run** `cargo test -p core-model --test midi_regions` and expect FAIL (no `midi_region`).
- [ ] **Step 3: Implement** the items above. Text counts as ownable.
- [ ] **Step 4: Run** `cargo test -p core-model --test midi_regions`, `cargo test -p core-ffi --test blocks`, and `cargo build --workspace --all-targets`. Expect PASS.
- [ ] **Step 5: Commit** `feat(model): MIDI region event and owner field`.

### Task 2: Format v16 — group old songs into regions

**Files:**
- Modify: `crates/core-model/src/file.rs`: `VERSION = 16`, plus `migrate_v15_to_v16` appended to `MIGRATIONS`.
- Modify: `crates/core-model/tests/snapshots/file__*.snap` (accept the regenerated ones and review the diff: regions appear and the version is 16). Also the tests that pin the previous version as newer: move that test to `version_17_is_refused_as_newer` in the new file.
- Create: `crates/core-model/tests/file_v16.rs`
- Test: also `cargo test -p vizdaw-play --test cli` (the golden), `crates/vizdaw-play/tests/cli.rs`

**Interfaces:**
- Consumes: `wrap_loose`, `SILENCE_GAP` (Task 1).
- Produces: `pub fn migrate_v15_to_v16(v: Value) -> Result<Value>`. For every sequence, lane and take, it deserializes the events as `Vec<Event>`, calls `wrap_loose` with the lane's name (`None` when empty), writes them back, and advances `document.counters.event` past the new ids.

- [ ] **Step 1: Write the failing tests** in `file_v16.rs`:
  - `a_v15_song_opens_with_its_notes_in_regions`: notes at bars 1–2 and bars 9–10 give 2 regions named after the track, each owning its notes.
  - `migration_keeps_a_trailing_point_and_a_pickup_audible` (Review Focus 1): a group ending on a CC, and a note at tick −PPQ. `flatten` of the migrated doc equals `flatten` of the v15 doc loaded with the owners stripped.
  - `every_take_is_grouped_and_a_take_switch_plays_its_notes` (Review Focus 2).
  - `automation_and_audio_regions_stay_unowned`.
  - `new_ids_do_not_collide`: the counters move past the largest new region id. Then insert an event and expect a fresh id.
  - `version_17_is_refused_as_newer`.
- [ ] **Step 2: Run** `cargo test -p core-model --test file_v16` and expect FAIL.
- [ ] **Step 3: Implement.** Use the v12 demo fixture (`tests/fixtures/v12/demo.json`) through all migrations as a further case.
- [ ] **Step 4: Run** `file_v16`, `cargo test -p core-model --test file` (accept the snapshots with `cargo insta accept` only after reading them), and `cargo test -p vizdaw-play --test cli`. Expect PASS, with `demo.offline.txt` unchanged (`git diff --exit-code fixtures/`).
- [ ] **Step 5: Commit** `feat(model): format v16 groups old songs into MIDI regions`.

### Task 3: Playback — windows, cut notes, mute, loops

**Files:**
- Modify:
  - `crates/core-model/src/query/flatten.rs` (`Walk::lane`): a per-take map from region id to `(start, length, mute, loop_count)`, built once per lane call.
  - `crates/core-model/src/query/length.rs`: `event_end` of a MidiRegion is `start + length × n`. For Fill, it is the next region's start on the take, or the lane length when there is none.
- Test: `crates/core-model/tests/region_playback.rs`, plus `crates/core-io/tests/midi_out.rs` (one new case)

**Interfaces:**
- Consumes: `window`, `owner_at` (Task 1).
- Rules, in `Walk::lane`:
  - MidiRegion events emit nothing.
  - An owned event plays only if its region is unmuted and its raw `e.tick` is in the window.
  - The `win_end` passed to `emit` is `min(lw.1, region_end + base + play_shift)`. That is how a sounding note is cut.
  - For a loop `Count(n)`, pass j in 1..n re-emits each windowed event at `tick + j × length`.
  - For Fill, passes repeat while `start + j × length` is before the next region's start on the take, and inside the lane limit and the window.
  - The lane loop and the lane length apply afterwards, as today.
  - Loose events play as today.

- [ ] **Step 1: Write the failing tests:**
  - `hidden_events_are_silent`: a region [0, 4·PPQ) owning notes at 0 and 5·PPQ gives one note.
  - `a_note_past_the_end_is_cut`: a note at 3·PPQ lasting 2·PPQ in a 4·PPQ region plays with duration PPQ.
  - `a_muted_region_plays_nothing`.
  - `overlapping_regions_both_play`.
  - `count_three_repeats_three_times`: notes at 0, L and 2L.
  - `an_until_next_loop_stops_at_the_next_region_and_the_lane_length`.
  - `quantize_and_shift_never_hide_a_note_inside_the_window` (Review Focus 3): play_quantize 1/1 and play_shift +PPQ on a note at region end − 1. It plays at its quantized and shifted tick. A hidden note at end + 1 that quantizes back inside the window stays silent.
  - `loose_events_play_as_before`.
  - `region_length_counts_into_the_sequence_length`.
  - In core-io `midi_out.rs`: `smf_export_plays_what_the_regions_play` (a trimmed and looped region).
- [ ] **Step 2: Run** `cargo test -p core-model --test region_playback` and expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `region_playback`, `cargo test -p core-model --test query_flatten`, `cargo test -p core-io --test midi_out`, `cargo test -p core-engine --test offline` and `cargo test -p vizdaw-play --test cli`. Expect PASS.
- [ ] **Step 5: Commit** `feat(model): regions shape playback`.

### Task 4: The ownership rule — inserts and every tick change

**Files:**
- Modify:
  - `crates/core-model/src/midi_region.rs` (`rehome`, `check_owner`)
  - `crates/core-model/src/command/event.rs`: `insert_specs`, plus the `Move`, `Nudge`, `Duplicate`, `Replace` and `Resize` arms all call `rehome` on the ids they touched.
  - `crates/core-model/src/command/mod.rs`: `SelectAndModify` and `ModifyNotes` rehome the events whose tick or duration changed.
- Modify: tests that count take events after inserting and now see a region (fix the counts; never the `.proptest-regressions` files).
- Test: `crates/core-model/tests/region_owners.rs`

**Interfaces:**
- Consumes: `owner_at`, `bar_floor`, `bar_ceil` (Task 1).
- Produces:
  - `pub(crate) fn rehome(d: &mut Document, ids: &[EventId], r: &mut Report) -> Result<()>`. For each ownable id, in tick order:
    1. If its current owner's window holds its new tick, it stays.
    2. Otherwise, if `owner_at` finds a region on its take, it moves there.
    3. Otherwise its own region (if any) grows to cover the event's whole span, from `bar_floor(tick)` to `bar_ceil(end)`, unless growing would overlap another region.
    4. Otherwise a new region spanning `[bar_floor(tick), bar_ceil(max(end, tick + 1)))` is inserted (created id reported, named after the track), and the event joins it.
    - In steps 1 and 2, a note whose end passes the region's end grows that region's end to `bar_ceil(end)` when that overlaps nothing. Otherwise the note is cut as Task 3 says.
  - `pub(crate) fn check_owner(d: &Document, id: EventId) -> Result<()>`: the owner exists, is a MidiRegion in the same take, and the event is ownable.
  - Inserted events with no region follow the same rule (the spec's "drawing" rule).

- [ ] **Step 1: Write the failing tests:**
  - `a_note_drawn_inside_a_region_joins_it`.
  - `a_note_drawn_in_an_overlap_joins_the_latest_start`.
  - `a_note_drawn_in_empty_space_gets_whole_bar_region`: a note at bar 3 beat 2 lasting 2 bars gives a region [bar 3, bar 5), named after the track.
  - `a_moved_note_changes_owner_when_it_lands_in_another_region`.
  - `a_note_moved_before_its_region_grows_the_start_to_the_bar_line`.
  - `a_note_moved_past_a_neighbour_gets_a_new_region_instead_of_overlapping`.
  - `a_nudged_note_never_goes_silent`: nudge 64 random notes by ±PPQ. Every note is in its owner's window.
  - `quantize_rehomes_moved_notes`: Modify Quantize via `SelectAndModify`.
  - `automation_inserts_stay_unowned`.
  - `insert_undoes_in_one_step_with_its_new_region`.
- [ ] **Step 2: Run** `cargo test -p core-model --test region_owners` and expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `region_owners`, then the core-model suite one test file at a time (`cargo test -p core-model --test <name>`), plus `cargo test -p core-ffi --test events` and `--test editors`. Expect PASS.
- [ ] **Step 5: Commit** `feat(model): one ownership rule for inserts and moves`.

### Task 5: `RegionCmd` — Move and Copy, on a track or onto another

**Files:**
- Create: `crates/core-model/src/command/region.rs`
- Modify: `crates/core-model/src/command/mod.rs`: `pub mod region`, `pub use region::RegionCmd`, `Command::Region(RegionCmd)`, and the arms in `name` and `apply_in`.
- Test: `crates/core-model/tests/cmd_midi_regions.rs`

**Interfaces:**
- Consumes: `owned`, `check_owner` (Tasks 1, 4).
- Produces:
  - `pub enum RegionCmd { Move { regions: Vec<EventId>, delta: Tick, to_lane: Option<(SeqId, LaneId)> }, Copy { regions: Vec<EventId>, delta: Tick, to_lane: Option<(SeqId, LaneId)> } }`. Later tasks add variants.
  - Names: "Move Region" and "Copy Region".
  - Move shifts each region and every owned event, hidden ones included. With `to_lane`, they go into the target's active take, call `ensure_drum_row` for each event, and the ids are reported as moved.
  - Copy creates a new region and copies of all its owned events, owned by the copy.
  - Audio regions are accepted and simply have no owned events. A MIDI region onto an audio track is refused with the existing `MIDI_ON_AUDIO` words, and an audio region onto a MIDI track with `AUDIO_ON_MIDI`.
  - Automation never moves.

- [ ] **Step 1: Write the failing tests:**
  - `moving_a_region_moves_its_notes_hidden_ones_too_and_not_automation`.
  - `copying_a_region_owns_its_copies`.
  - `moving_a_region_to_a_drum_track_keeps_owners_and_adds_rows` (Review Focus 4): the target's active take is its second take.
  - `a_midi_region_onto_an_audio_track_is_refused`.
  - `move_undoes_in_one_step`.
- [ ] **Step 2: Run** `cargo test -p core-model --test cmd_midi_regions` and expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** it and expect PASS.
- [ ] **Step 5: Commit** `feat(model): move and copy MIDI regions`.

### Task 6: `RegionCmd` — Trim, Split, SplitEvery

**Files:**
- Modify:
  - `crates/core-model/src/command/region.rs`
  - `crates/core-model/src/command/audio.rs`: extract the `AudioCmd::Split` arm into `pub(crate) fn split_audio(d: &mut Document, event: EventId, at: Tick, r: &mut Report) -> Result<EventId>`.
- Test: `crates/core-model/tests/cmd_midi_regions.rs`

**Interfaces:**
- Produces:
  - `RegionCmd::Trim { region: EventId, start: Tick, length: Tick }`, named "Trim Region". It sets the tick and length (≥ 1) of a MIDI region. The owned events stay put.
  - `RegionCmd::Split { regions: Vec<EventId>, at: Tick }`, named "Split Region".
    - A MIDI region with `start < at < end` splits as the spec says: events before `at` stay, those at or after it move to a new right region (same name and mute, `Count(1)`), and a note crossing `at` is shortened to end at `at`.
    - Audio regions go through `split_audio`.
    - Regions without `at` strictly inside are skipped. If none splits, the error is "Nothing to split here".
    - Any looped region in the list is refused with "Unloop the region to split it".
  - `RegionCmd::SplitEvery { region: EventId, every: Tick }`, named "Split Region": equal pieces of length `every`, from the start to the end. It refuses as Split does.
  - `pub const NOTHING_TO_SPLIT: &str` and `pub const UNLOOP_TO_SPLIT: &str`, both in `command/region.rs`.

- [ ] **Step 1: Write the failing tests:**
  - `trim_hides_without_deleting_and_untrim_brings_back`.
  - `trim_to_zero_length_is_refused`.
  - `split_moves_later_events_right_and_shortens_crossing_notes`.
  - `split_outside_the_open_interval_says_nothing_to_split`: at == start and at == end.
  - `split_of_a_looped_region_is_refused_with_words`.
  - `split_of_mixed_audio_and_midi_selection_is_one_undo_step`.
  - `split_every_makes_equal_pieces`: a 4-bar region with every = 1 bar gives 4 regions.
- [ ] **Step 2: Run** `cargo test -p core-model --test cmd_midi_regions` and expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** it, plus `cargo test -p core-model --test cmd_regions` (audio split unchanged). Expect PASS.
- [ ] **Step 5: Commit** `feat(model): trim and split MIDI regions`.

### Task 7: Region ids in the generic commands; Insert and Rename

**Files:**
- Modify:
  - `crates/core-model/src/command/event.rs`. A MidiRegion id in `events` brings its owned events:
    - `Delete` deletes all of them.
    - `Move`, `Nudge` and `Duplicate` carry all of them, and duplicates are owned by the duplicated region.
    - `SetVelocity`, `SetPitch`, `TransposeInScale`, `Resize` and `SetDuration` act on the owned **audible** events only.
  - `crates/core-model/src/command/mod.rs`: `SelectAndModify` with a region in the selection modifies the region's owned audible events.
  - `crates/core-model/src/command/region.rs`
- Test: `crates/core-model/tests/cmd_midi_regions.rs`

**Interfaces:**
- Produces:
  - `RegionCmd::Insert { seq: SeqId, lane: LaneId, tick: Tick, length: Tick, name: Option<String>, events: Vec<EventSpec> }`, named "Insert Region". The events must be ownable and lie in the window. Each is owned by the new region and runs through `ensure_drum_row`. An empty `events` makes an empty region.
  - `RegionCmd::SetName { region: EventId, name: Option<String> }`, named "Rename Region", with the audio rename rules. It works on MIDI and audio regions.
  - Mute is `EventCmd::SetMute` on the region event.
  - `pub(crate) fn expand_regions(d: &Document, ids: &[EventId], audible_only: bool) -> Vec<EventId>` in `midi_region.rs`.

- [ ] **Step 1: Write the failing tests:**
  - `deleting_a_region_deletes_its_hidden_notes_too`.
  - `transpose_on_a_selected_region_skips_hidden_notes`.
  - `duplicate_of_a_region_owns_its_copies`.
  - `insert_region_owns_its_events_and_refuses_events_outside`.
  - `rename_trims_and_clears`.
  - `mute_on_a_region_silences_it_in_flatten`.
- [ ] **Step 2: Run** `cargo test -p core-model --test cmd_midi_regions` and expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** it, plus `--test select_modify` and `--test cmd_event`. Expect PASS.
- [ ] **Step 5: Commit** `feat(model): region ids in event commands, Insert and Rename Region`.

### Task 8: FFI — region rows, region boxes, `RegionEdit`

**Files:**
- Modify:
  - `crates/core-ffi/src/events.rs`: `EventRow.region: Option<u64>` with `#[uniffi(default = None)]`.
  - `crates/core-ffi/src/blocks.rs`: each MidiRegion and each AudioRegion is its own block. Only loose ownable events group by the rule. Automation is in no block.
  - `crates/core-ffi/src/edit.rs`: `EditCommand::Region`, `RegionEdit` and `to_command`.
  - `crates/core-ffi/src/session.rs`: `has_loose_events`.
  - `crates/vizdaw-app/src/session.rs` (trait plus the real impl) and `vizdaw-app/src/testing` (`FakeSession`).
  - The editors ignore MidiRegion rows: `vizdaw-app/src/piano_roll/model.rs`, `list/rows.rs`, `drum_grid/model.rs` and `strip_chart/model.rs`.
- Test: `crates/core-ffi/tests/midi_regions.rs` (create), `crates/core-ffi/tests/blocks.rs`, `crates/vizdaw-app/tests/list_rows.rs`

**Interfaces:**
- Consumes: `RegionCmd` (Tasks 5–7), `has_loose` (Task 1).
- Produces:
  - `BlockKind::{Events, Reference, MidiRegion, AudioRegion}`.
  - `BlockRow.region: Option<u64>` (`#[uniffi(default = None)]`), `BlockRow.loops: u32` (default 1, 0 = until next), `BlockRow.name: Option<String>`. A region block's `events` is `[region id]`, and `start`/`end` are its window.
  - `pub enum RegionEdit { Insert { seq: u64, lane: u64, tick: i64, length: i64, name: Option<String>, events: Vec<EventRow> }, Move { regions: Vec<u64>, delta: i64, to_lane: Option<LaneRef> }, Copy { regions: Vec<u64>, delta: i64, to_lane: Option<LaneRef> }, Trim { region: u64, start: i64, length: i64 }, Split { regions: Vec<u64>, at: i64 }, SplitEvery { region: u64, every: i64 }, SetName { region: u64, name: Option<String> } }`. Join and SetLoop come in Tasks 19 and 18.
  - `pub fn has_loose_events(doc: &Document, seq: SeqId) -> bool` (blocks.rs), and `Session::has_loose_events(&self, seq: u64) -> bool`.

- [ ] **Step 1: Write the failing tests:**
  - `each_region_is_one_block_and_loose_events_still_group`.
  - `audio_regions_are_their_own_blocks`.
  - `automation_points_are_in_no_block`.
  - `rows_name_their_owner`.
  - `region_edit_round_trips_to_region_cmd`: for each variant.
  - `has_loose_events_turns_false_once_everything_is_owned`.
  - In app `list_rows.rs`: `the_list_does_not_show_region_rows`.
- [ ] **Step 2: Run** `cargo test -p core-ffi --test midi_regions` and expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** it, plus `--test blocks`, `--test edit` and `--test events`, and `cargo test -p vizdaw-app --test block_drag`, `--test list_rows`, `--test piano_roll_model` and `--test drum_grid_model`. Expect PASS.
- [ ] **Step 5: Commit** `feat(ffi): region rows, one block per region, RegionEdit`.

### Task 9: Arrangement — region boxes, select, drag, copy, move to track

Builds on the controller's B-003 fix.

**Files:**
- Modify:
  - `crates/vizdaw-app/src/arrangement/block_drag.rs`: `BlockDrag::command` sends `RegionEdit::Move`/`Copy` for region blocks, and `EventEdit` for loose blocks as today. `BlockDrag::label(copy, region)` returns "Move Region"/"Copy Region" or "Move Block"/"Copy Block".
  - `crates/vizdaw-app/src/document/block_drag.rs`: a refused target sets the status line with the existing kind words. It is never silent.
  - `crates/vizdaw-app/src/document/editing.rs`: `select_block` selects the region event, and `arrangement_select_all` selects every region and reference block (loose blocks as today).
  - The block-rule picker (spec "View ▸ Block Rule") lives in the arrangement tool bar (`vizdaw-gpui/src/arrangement.rs:1398`, `ToolbarState.block_rule`). Add `ToolbarState.show_block_rule: bool` from `DocumentModel::shows_block_rule()`, which is false when `has_loose_events` is false.
  - `crates/vizdaw-gpui/src/arrangement.rs`: draws a region box per block. A MIDI box shows mini notes from the rows whose `region` is the block's, within the window, plus the name. Audio boxes draw as today. Colours use existing theme tokens.
- Test: `crates/vizdaw-app/tests/block_drag.rs`, `crates/vizdaw-app/tests/arrangement.rs`, `crates/vizdaw-gpui/tests/arrangement.rs`

**Interfaces:**
- Consumes: `BlockKind::MidiRegion`/`AudioRegion`, `BlockRow.region`, `RegionEdit` (Task 8).
- Produces:
  - `DocumentModel::region_notes(&self, lane: u64, block: &BlockRow) -> Vec<EventRow>`: the audible owned notes the box draws.
  - `DocumentModel::shows_block_rule(&self) -> bool`.

- [ ] **Step 1: Write the failing tests:**
  - `dragging_a_region_block_sends_one_region_move`.
  - `option_dragging_a_region_block_sends_a_region_copy`.
  - `dragging_selected_regions_carries_them_all`.
  - `a_refused_target_says_why_in_the_status_line`.
  - `select_all_selects_every_region`.
  - `block_rule_is_hidden_once_nothing_is_loose`.
  - `region_notes_skip_hidden_notes`.
  - In gpui: `a_region_box_draws_its_name` (following the existing arrangement draw tests).
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test block_drag` and expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the three test files (one filter each) and expect PASS.
- [ ] **Step 5: Commit** `feat(app): region boxes move, copy and change track`.

### Task 10: Edge trimming for MIDI and audio regions

**Files:**
- Create: `crates/vizdaw-app/src/arrangement/region_edges.rs`
- Modify:
  - `crates/vizdaw-app/src/arrangement/block_drag.rs`: `ArrangementHit::Edge`.
  - `crates/vizdaw-app/src/arrangement/lanes.rs` (`arrange_hit`): edges are tested after region handles.
  - `crates/vizdaw-app/src/document/block_drag.rs`: the edge drag gesture.
  - `crates/vizdaw-gpui/src/arrangement.rs`: the trim cursor and the live preview.
- Test: `crates/vizdaw-app/tests/region_edges.rs`

**Interfaces:**
- Produces:
  - `pub const EDGE_PX: f32 = 6.0`.
  - `pub enum Edge { Left, Right }`.
  - `ArrangementHit::Edge { lane: u64, index: usize, edge: Edge }`.
  - `pub fn edge_at(block: &BlockRow, axis: &TimeAxis, row_top: f32, row_height: f32, point: Point) -> Option<Edge>`: within `EDGE_PX` of either side, below the corner handle area (the fade handles keep their corners).
  - `pub enum ArrangeCursor { Default, Trim(Edge), SplitAt(i64) }` and `DocumentModel::arrange_cursor(&self, frame: &ArrangementFrame, at: Point) -> ArrangeCursor`.
  - `DocumentModel::begin_edge_drag(&mut self, lane: u64, index: usize, edge: Edge, from: Point) -> Option<EdgeDragState>`, Arrow only.
  - `EdgeDragState::command(&self, to_tick: i64, snap: &Snap, meter: &[MeterEntryRow]) -> Option<EditCommand>`:
    - MIDI: `RegionEdit::Trim` (snapped when Snap is on, length ≥ 1).
    - Audio: `AudioEdit::Trim`, with frames from ticks through the tempo map, as the audio editor does (`audio_editor/model.rs:637`).

- [ ] **Step 1: Write the failing tests:**
  - `edges_hit_within_six_px_and_not_on_the_fade_corners`.
  - `dragging_a_midi_left_edge_trims_start_and_length`.
  - `dragging_an_audio_right_edge_sends_audio_trim_in_frames`.
  - `trim_snaps_when_snap_is_on`.
  - `trim_never_reaches_zero_length`.
  - `the_cursor_is_trim_over_an_edge`.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test region_edges` and expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** it, plus `--test region_handles` and `--test block_drag`. Expect PASS.
- [ ] **Step 5: Commit** `feat(app): trim region edges in the arrangement`.

### Task 11: The Split tool

**Files:**
- Modify:
  - `crates/vizdaw-app/src/editor/mod.rs`: `Tool::Split`. `Tool::ALL` has 4 entries, and a new `Tool::EDITOR: [Tool; 3]` holds Arrow, Pencil and Eraser.
  - `crates/vizdaw-app/src/app_icon.rs`: `AppIcon::Split` with `("tool.split", Standard, icon_file!(Standard, "split-stacked"))` as the placeholder, and `of_tool`.
  - `crates/vizdaw-app/tests/app_icon.rs`: the case count goes from 88 to 89, and the tool roles gain `"tool.split"`.
  - `crates/vizdaw-gpui/src/arrangement.rs`: `tool_picker` takes the tool list. The arrangement passes `Tool::ALL`, and `piano_roll.rs:667` passes `Tool::EDITOR`. The cut line is drawn at `ArrangeCursor::SplitAt`.
  - `crates/vizdaw-app/src/document/editing.rs`: `split_click`.
  - The piano roll, drum grid and list treat `Tool::Split` as Arrow.
- Test: `crates/vizdaw-app/tests/split_tool.rs` (create), `crates/vizdaw-app/tests/app_icon.rs`, `crates/vizdaw-gpui/tests/icons.rs`

**Interfaces:**
- Consumes: `RegionEdit::Split`/`SplitEvery` (Task 8), `ArrangeCursor` (Task 10).
- Produces: `DocumentModel::split_click(&mut self, lane: u64, index: usize, tick: i64, option: bool) -> bool`.
  - The tick is snapped when Snap is on.
  - With `option`, it sends `SplitEvery { every: tick − start }`.
  - Otherwise, if the clicked region is selected, it sends `Split` with all selected regions. If not, `Split` with the clicked one.
  - A refusal shows its words in the status line.
- No keyboard key: no tool has one today (backlog row in Task 24).

- [ ] **Step 1: Write the failing tests:**
  - `split_is_the_fourth_tool_titled_split`.
  - `editors_offer_three_tools_and_treat_split_as_arrow`.
  - `a_split_click_splits_the_clicked_region_at_the_snapped_tick`.
  - `a_split_click_on_a_selected_region_splits_every_selected_one`.
  - `option_split_makes_equal_pieces`.
  - `a_split_click_on_an_edge_says_nothing_to_split`.
  - `the_cursor_marks_the_cut_with_the_split_tool`.
  - In `app_icon.rs`: update `the_sets_are_the_owners` and the table count.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test split_tool` and expect FAIL.
- [ ] **Step 3: Implement.** Do not copy any `razor` artwork yet. Task 24 records the switch for when 0.2.5 is tagged.
- [ ] **Step 4: Run** `split_tool`, `app_icon`, and `cargo test -p vizdaw-gpui --test icons`. Expect PASS.
- [ ] **Step 5: Commit** `feat(app): Split tool`.

### Task 12: Region menu, Edit ▸ Split at Playhead, rename in the inspector

**Files:**
- Modify:
  - `crates/core-control/src/registry.rs`: `edit.split_at_playhead` (Edit, "Split at Playhead", no key, Change).
  - `crates/vizdaw-app/src/region_commands.rs`: `SPLIT_AT_PLAYHEAD` and `run` arms.
  - `crates/vizdaw-app/src/commands.rs` (enabled state).
  - `crates/vizdaw-gpui/src/menus.rs` (Edit menu).
  - `crates/vizdaw-gpui/src/arrangement.rs`: `block_menu`, with an entry list for `MidiRegion`/`AudioRegion` blocks.
  - `crates/vizdaw-app/src/inspector.rs:160`: rename for MIDI regions through `RegionEdit::SetName`.
- Test: `crates/vizdaw-app/tests/region_commands.rs`, `crates/vizdaw-app/tests/inspector.rs`, `crates/vizdaw-gpui/tests/region_menu.rs`, `crates/core-control/tests/commands.rs` (registry count)

**Interfaces:**
- Produces:
  - `DocumentModel::split_at_playhead(&mut self) -> bool`: the selected regions, or else every region under the playhead on visible tracks.
  - Region menu order: Open in Piano Roll, Open in List, Open in Drum Editor (drum tracks only), Rename…, Mute/Unmute, Split at Playhead, Make Reference, Takes ▸, Delete. Loop ▸ and Join are added in Tasks 18 and 19.
  - The constants `RENAME`, `MUTE`, `UNMUTE`, `SPLIT_AT_PLAYHEAD` and `OPEN_IN_DRUM_EDITOR` live in `vizdaw-gpui/src/arrangement.rs`.
  - Mute sends `EventEdit::SetMute` for the region events.

- [ ] **Step 1: Write the failing tests:**
  - `split_at_playhead_splits_selected_regions`.
  - `split_at_playhead_with_no_selection_splits_every_region_under_it`.
  - `split_at_playhead_with_nothing_under_it_says_nothing_to_split`.
  - In gpui `region_menu.rs`: `a_midi_region_menu_lists_its_entries_in_order`, `mute_toggles_and_undoes`, `rename_opens_the_sheet_and_renames`.
  - `the_inspector_renames_a_midi_region`.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test region_commands` and expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** it, plus `cargo test -p vizdaw-gpui --test region_menu`, `--test menus` and `cargo test -p core-control --test commands`. Expect PASS.
- [ ] **Step 5: Commit** `feat(app): region menu and Split at Playhead`.

### Task 13: Drawing — arrangement Pencil, editors and step entry make regions

**Files:**
- Modify: `crates/vizdaw-app/src/piano_roll/model.rs` (`pencil_opens_piano_roll`)
- Test: `crates/vizdaw-app/tests/pencil_arrange.rs`, `crates/core-ffi/tests/editors.rs`, `crates/core-ffi/tests/step.rs`

**Interfaces:**
- Consumes: `RegionEdit::Insert` (Task 8), the insert rule (Task 4).
- Behaviour:
  - A Pencil click on empty space of a MIDI or instrument track sends `RegionEdit::Insert` for an empty one-bar region at `bar_at(tick)`, named after the track.
  - It then opens the piano roll as today (`EditorTarget::Lane` with the reveal). Task 14 switches this to the region's scope.
  - On an audio track it does nothing, as today.
- Piano roll, drum grid and list inserts already go through `EventCmd::Insert`, so they follow the drawing rule. These tests pin it end to end through a real `Session`.

- [ ] **Step 1: Write the failing tests:**
  - `pencil_on_empty_space_makes_a_one_bar_region_and_opens_it`.
  - `pencil_on_an_audio_track_still_does_nothing`.
  - In core-ffi `editors.rs`: `a_note_drawn_in_the_piano_roll_lands_in_the_region_under_it` and `a_note_drawn_in_empty_space_gets_a_bar_region`.
  - In `step.rs`: `step_entry_follows_the_drawing_rule`.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test pencil_arrange` and expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the three files and expect PASS.
- [ ] **Step 5: Commit** `feat(app): drawing makes regions`.

### Task 14: Double-click opens a region; editor scope and ⌘A

**Files:**
- Modify:
  - `crates/vizdaw-app/src/editor/detail.rs`: `EditorTarget::Region`, plus `seq`, `lane` and the title.
  - `crates/vizdaw-app/src/document/editing.rs`: `open_block_detail` opens `Region` for region blocks and `Block` for loose ones.
  - The scope readers of `EditorTarget::Block` in `piano_roll`, `list`, `drum_grid` and `strip_chart` resolve the region's current window at read time.
  - Editor ⌘A selects every event in the scope.
  - `pencil_opens_piano_roll` (Task 13) opens `EditorTarget::Region` for the region it made.
- Test: `crates/vizdaw-app/tests/detail.rs`, `crates/vizdaw-app/tests/editor.rs`

**Interfaces:**
- Produces:
  - `EditorTarget::Region { seq: u64, lane: u64, region: u64 }` (serde like the other variants).
  - `DocumentModel::target_range(&self, t: &EditorTarget) -> Option<(i64, i64)>`: a region's live window, a block's start and end, or `None` for a lane or sequence.
  - A target whose region is gone falls back to `EditorTarget::Lane`.

- [ ] **Step 1: Write the failing tests:**
  - `double_clicking_a_region_opens_the_editor_scoped_to_it`.
  - `the_scope_follows_a_trim`.
  - `a_deleted_region_falls_back_to_its_track`.
  - `select_all_in_an_editor_selects_the_scope`.
  - `a_saved_ui_json_with_a_region_target_reopens`.
  - In `pencil_arrange.rs`: `pencil_opens_the_new_region_scope`.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test detail` and expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `detail`, `editor`, `pencil_arrange`, `piano_roll_model` and `list_model`, and expect PASS.
- [ ] **Step 5: Commit** `feat(app): open a region in the editors`.

### Task 15: Recording makes regions

**Files:**
- Modify:
  - `crates/core-model/src/command/record.rs`: `RecordedContent.window`, plus `insert_content` and the Replace clear.
  - `crates/core-ffi/src/passes.rs`: fills `window` from `window()` (:352) for each kept pass and each new take.
- Test: `crates/core-model/tests/cmd_record.rs`, `crates/core-ffi/tests/passes.rs`, `crates/core-ffi/tests/record.rs`

**Interfaces:**
- Produces: `RecordedContent.window: Option<(Tick, Tick)>`, the pass window in ticks. Literals elsewhere add `window: None`.
- Rules in `record::apply`:
  - The region span is `[bar_floor(window.0), bar_ceil(window.1))`.
  - **Merge:** if the span overlaps regions on the take, the latest-starting one owns the events and grows to cover them. Otherwise a new region named after the track.
  - **Replace:** for each clear range, a region with an edge strictly inside is split there (Task 6's MIDI split). Pieces lying wholly inside the range are deleted with their owned events. Then the new region goes in.
  - **Passes as takes:** each new take gets one region.
  - With `window: None`, the Task 4 rule applies.

- [ ] **Step 1: Write the failing tests:**
  - `a_recorded_pass_gets_one_bar_rounded_region`.
  - `overdub_joins_the_latest_overlapping_region_and_grows_it`.
  - `replace_splits_and_removes_regions_in_the_cleared_range`.
  - `passes_as_takes_give_one_region_per_take`.
  - `record_undoes_in_one_step`.
  - In `passes.rs`: `plan_fills_the_pass_window`.
- [ ] **Step 2: Run** `cargo test -p core-model --test cmd_record` and expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cmd_record`, `cargo test -p core-ffi --test passes` and `--test record`. Expect PASS.
- [ ] **Step 5: Commit** `feat(record): recorded MIDI lands in regions`.

### Task 16: MIDI file import makes regions

**Files:**
- Modify: `crates/core-io/src/midi_in.rs` (`apply`, :290)
- Test: `crates/core-io/tests/midi_in.rs`, `crates/core-ffi/tests/translate_midi.rs` (`file.import_midi`)

**Interfaces:**
- Consumes: `gap_groups`, `region_span`, `SILENCE_GAP` (Task 1), `RegionCmd::Insert` (Task 7).
- Rule: each imported track's ownable specs are split by `gap_groups`. Each group becomes one `RegionCmd::Insert` named after the new track (or the drop track), with the `region_span` extent. Events that are not ownable go in as today. It stays one undo step, as today.

- [ ] **Step 1: Write the failing tests:**
  - `an_imported_track_gets_a_region_per_silence_group`.
  - `import_onto_a_drop_track_makes_regions_there`.
  - `imported_playback_is_unchanged`: flatten equals the pre-change import, compared by note ticks and durations.
  - `co_producer_import_midi_makes_regions`.
- [ ] **Step 2: Run** `cargo test -p core-io --test midi_in` and expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** it, plus `cargo test -p core-io --test smf_bytes` and `cargo test -p core-ffi --test translate_midi`. Expect PASS.
- [ ] **Step 5: Commit** `feat(io): MIDI file import makes regions`.

### Task 17: Co-Producer — widen `region.*` to MIDI, add `region.mute` and `region.create`, read-back, diff

**Files:**
- Modify:
  - `crates/core-control/src/registry.rs`:
    - `REGION_EVENT` help ("a MIDI or audio region's event id…").
    - `REGION_MOVE_PARAMS` lane help (a track of the region's kind).
    - `REGION_TRIM_PARAMS`: `start_frames` and `length_frames` become `required: false`, and optional `tick` and `length_ticks` are added.
    - New `region.mute` and `region.create` (both Change).
  - `crates/core-control/src/co_producer.rs` (TRANSLATED, TARGETS).
  - `crates/core-ffi/src/translate/regions.rs`: `region()` returns `Target::Audio(Region)` or `Target::Midi { id, loc }`, and the MIDI arms are added.
  - `crates/core-ffi/src/translate.rs` (entries).
  - `crates/core-ffi/src/regions_read.rs`: `RegionReadRow` gains `kind: String` ("audio", "midi", "reference"), `mute: bool`, `loop_count: u32` (0 = until next) and `events: u64`. A MIDI `length` is in ticks.
  - `crates/core-ffi/src/translate/midi.rs` and `co_producer_fixture.rs`: read-back skips MidiRegion events. Add fixture cases for a MIDI region move, trim, split, mute and create.
  - `crates/core-model/src/diff.rs`: `held()` counts MidiRegion as a region. Region moves, trims, splits and mutes are worded like the audio ones. The result reads "2 regions, 14 notes".
  - `crates/vizdaw-app/src/translated_commands.rs`, `crates/vizdaw-gpui/src/control.rs`, `crates/vizdaw-mcp/src/tools.rs`.
- Test: `crates/core-ffi/tests/translate_regions.rs`, `crates/core-ffi/tests/co_producer_ask.rs`, `crates/core-model/tests/diff.rs`, `crates/core-control/tests/commands.rs`, `crates/core-control/tests/co_producer.rs`, `crates/vizdaw-gpui/tests/co_producer_parity.rs`, `crates/vizctl/tests/e2e.rs`

**Interfaces:**
- Consumes: `RegionCmd` (Tasks 5–7), `EventCmd::SetMute`/`Delete`.
- Translator, MIDI region branch:
  - `region.rename` sends `RegionCmd::SetName`.
  - `region.move` sends `RegionCmd::Move`, with the lane a MIDI or instrument track of the same sequence.
  - `region.trim` sends `RegionCmd::Trim` and needs `tick` and `length_ticks`. Error: "region.trim: give `tick` and `length_ticks` for a MIDI region". For audio the error is "region.trim: give `start_frames` and `length_frames` for an audio region".
  - `region.split` sends `RegionCmd::Split`, with the Task 6 words.
  - `region.delete` sends `EventCmd::Delete` (owned events included).
  - `region.set_gain` and `region.set_fades` on a MIDI region are refused: "`event` must be an audio region".
- New commands:
  - `region.mute { event, mute: Flag }` sends `EventCmd::SetMute`, for both kinds.
  - `region.create { seq, lane, bar: Int ≥ 1, bars: Int 1–64 optional (default 1), name: Text optional }` sends `RegionCmd::Insert` with no events.
- `midi.write_notes` already follows the drawing rule through `EventCmd::Insert`. Pin it with a test.

- [ ] **Step 1: Write the failing tests:**
  - `region_move_moves_a_midi_region_with_its_notes`.
  - `region_trim_on_midi_needs_ticks`.
  - `region_split_on_a_looped_midi_region_is_refused_with_words`.
  - `region_delete_takes_hidden_notes`.
  - `region_mute_and_create_preview_equals_apply`.
  - `state_get_reads_back_midi_regions`.
  - `write_notes_follow_the_drawing_rule`.
  - In `co_producer_ask.rs`: `region_edits_on_the_composers_track_ask` and `region_edits_on_its_own_track_are_free`.
  - In `diff.rs`: `the_diff_counts_midi_regions`.
  - In vizctl: `vizctl_moves_and_splits_a_midi_region`.
- [ ] **Step 2: Run** `cargo test -p core-ffi --test translate_regions` and expect FAIL.
- [ ] **Step 3: Implement.** Follow commit 384a8e91's file list (`git show --stat 384a8e91`).
- [ ] **Step 4: Run** the files above one at a time. The parity test is `cargo test -p vizdaw-gpui --test co_producer_parity` (~150 s). Expect PASS.
- [ ] **Step 5: Commit** `feat(co-producer): region commands reach MIDI regions`.

### Task 18: Loop

**Files:**
- Modify:
  - `crates/core-model/src/command/region.rs` (`SetLoop`)
  - `crates/core-ffi/src/edit.rs` (`RegionEdit::SetLoop`)
  - `crates/vizdaw-gpui/src/arrangement.rs`: region menu Loop ▸ (Off, 2–16, Until next region, with the current one checked). Ghost repeats draw lighter after the box, using `DocumentModel::loop_ghosts`.
  - `crates/core-control/src/registry.rs`, `translate/regions.rs`, `co_producer.rs`, the fixture, `translated_commands.rs`, `control.rs`, `tools.rs`: `region.loop`.
- Test: `crates/core-model/tests/cmd_midi_regions.rs`, `crates/core-model/tests/file_v16.rs`, `crates/vizdaw-app/tests/arrangement.rs`, `crates/vizdaw-gpui/tests/region_menu.rs`, `crates/core-ffi/tests/translate_regions.rs`

**Interfaces:**
- Produces:
  - `RegionCmd::SetLoop { regions: Vec<EventId>, loop_count: LoopCount }`, named "Loop Region". It accepts MIDI regions only. An audio region is refused with "Loop works on MIDI regions".
  - `RegionEdit::SetLoop { regions: Vec<u64>, loops: u32 }`, where 0 = Fill.
  - `DocumentModel::loop_ghosts(&self, lane: u64, block: &BlockRow) -> Vec<(i64, i64)>`: each repeat's span, with Fill stopping at the next region or the lane end.
  - `region.loop { event, loop: Choice("off","2",…,"16","until_next") }`.

- [ ] **Step 1: Write the failing tests:**
  - `set_loop_repeats_and_off_restores`.
  - `loop_on_an_audio_region_is_refused`.
  - `a_trimmed_looped_region_saves_and_reopens_the_same` (Review Focus 5): save, then load, and expect an equal doc and an equal `flatten`.
  - `loop_ghosts_stop_at_the_next_region`.
  - In gpui: `the_loop_submenu_checks_the_current_count`.
  - `region_loop_preview_equals_apply`.
- [ ] **Step 2: Run** `cargo test -p core-model --test cmd_midi_regions` and expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the listed files, plus the parity test. Expect PASS.
- [ ] **Step 5: Commit** `feat: loop MIDI regions`.

### Task 19: Join

**Files:**
- Modify:
  - `crates/core-model/src/command/region.rs` (`Join`)
  - `crates/core-ffi/src/edit.rs` (`RegionEdit::Join`)
  - `crates/core-control/src/registry.rs`: `edit.join` (Edit, "Join", no key) and `region.join`.
  - `crates/vizdaw-app/src/region_commands.rs` (`JOIN`)
  - `crates/vizdaw-gpui/src/menus.rs`, plus the region menu entry (enabled with ≥ 2 selected regions).
  - The translator, Co-Producer, fixture, `translated_commands.rs`, `control.rs` and `tools.rs` for `region.join`.
- Test: `crates/core-model/tests/cmd_midi_regions.rs`, `crates/vizdaw-app/tests/region_commands.rs`, `crates/vizdaw-gpui/tests/region_menu.rs`, `crates/core-ffi/tests/translate_regions.rs`

**Interfaces:**
- Produces:
  - `RegionCmd::Join { regions: Vec<EventId> }`, named "Join Regions". It needs ≥ 2 MIDI regions on one track and take.
  - The result spans from the earliest start to the latest end, keeps the first region's id, name and mute, and takes every owned event. The others are removed.
  - Unselected regions in between are untouched.
  - When N > 0 hidden notes become audible, `Report.warnings` gets "Join brought back N hidden notes".
  - Refusals: `UNLOOP_TO_JOIN`, `JOIN_ONE_TRACK`, `JOIN_MIDI_ONLY` (consts in `command/region.rs`). Fewer than two regions gives "Select two or more regions to join".
  - `RegionEdit::Join { regions: Vec<u64> }`.
  - `region.join { events: Text }`: comma-separated region ids, 2–64, each once.

- [ ] **Step 1: Write the failing tests:**
  - `join_spans_and_takes_all_events`.
  - `join_reports_hidden_notes_brought_back`.
  - `join_refuses_looped_regions_other_tracks_and_audio_with_words`.
  - `unselected_regions_between_are_untouched`.
  - `edit_join_is_enabled_with_two_selected`.
  - `region_join_preview_equals_apply`.
- [ ] **Step 2: Run** `cargo test -p core-model --test cmd_midi_regions` and expect FAIL.
- [ ] **Step 3: Implement.** The app shows the warning in the status line.
- [ ] **Step 4: Run** the listed files, plus the parity test. Expect PASS.
- [ ] **Step 5: Commit** `feat: join MIDI regions`.

### Task 20: DAWproject — note clips are regions

**Files:**
- Modify:
  - `crates/core-io/src/dawproject/import/timeline/walk.rs` (`place_clip` :343, `put`): each top-level note clip becomes one region (clip start and length, clip name). A clip's loop becomes `loop_count` when it is a whole number of repeats, and is flattened as today otherwise.
  - `crates/core-io/src/dawproject/import/apply.rs`.
  - `crates/core-io/src/dawproject/export_timeline.rs`: one note clip per MidiRegion (name, start, length, mute, loop). `ClipRule` grouping is used only for loose events.
- Test: `crates/core-io/tests/dawproject_timeline_in.rs`, `crates/core-io/tests/dawproject_timeline_out.rs`, `crates/core-io/tests/dawproject_round_trip.rs`

**Interfaces:**
- Consumes: `RegionCmd::Insert` (Task 7), `window`, `owned` (Task 1).

- [ ] **Step 1: Write the failing tests:**
  - `each_note_clip_imports_as_a_region`.
  - `each_region_exports_as_one_note_clip_with_hidden_notes_left_out`.
  - `a_looped_region_exports_a_looped_clip`.
  - `round_trip_keeps_region_boundaries`.
- [ ] **Step 2: Run** `cargo test -p core-io --test dawproject_timeline_in` and expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the three files, plus `dawproject_import`, `dawproject_export` and `dawproject_merge`. Expect PASS.
- [ ] **Step 5: Commit** `feat(io): DAWproject note clips map to regions`.

### Task 21: Stems import — MIDI parts make regions

**Files:**
- Modify: `crates/core-ffi/src/stems.rs` (`moved` :915 and `apply` :1117): each stem's MIDI goes in through `RegionCmd::Insert` per `gap_groups` group, named after the stem.
- Test: `crates/core-ffi/tests/stems.rs`

- [ ] **Step 1: Write the failing test** `stems_midi_parts_land_in_regions`, plus `stems_import_is_one_undo_step`.
- [ ] **Step 2: Run** `cargo test -p core-ffi --test stems` and expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** it and expect PASS.
- [ ] **Step 5: Commit** `feat(stems): MIDI parts make regions`.

### Task 22: Drum Split Row to Own Track keeps regions

**Files:**
- Modify: `crates/core-model/src/command/drum.rs` (`DrumCmd::SplitRowToLane`, :363)
- Test: `crates/core-model/tests/cmd_drum.rs`

**Interfaces:**
- Rule: for each source region owning moved notes, a matching region is created on the new track (same tick, length, name, mute and loop), and the moved notes are owned by it. Source regions stay, even if left empty.

- [ ] **Step 1: Write the failing test** `split_row_makes_matching_regions_on_the_new_track`, plus `split_row_plays_the_same`.
- [ ] **Step 2: Run** `cargo test -p core-model --test cmd_drum` and expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** it and expect PASS.
- [ ] **Step 5: Commit** `feat(model): drum row split keeps region boundaries`.

### Task 23: References carry regions

**Files:**
- Modify: `crates/core-model/src/command/reference.rs`:
  - `FromSelection` and `FromRange` (:44–:87): with a region id in the selection, its owned events move. Moved events are wrapped in regions in the new sequence that mirror their source windows, clipped to the range.
  - `Flatten` (:374): one region over the flattened span, named after the reference's sequence.
- Test: `crates/core-model/tests/cmd_reference.rs`

- [ ] **Step 1: Write the failing tests:**
  - `make_reference_from_a_selected_region_moves_its_notes_into_a_region`.
  - `make_reference_from_range_wraps_the_moved_events`.
  - `flatten_makes_one_region`.
  - `reference_playback_is_unchanged`: flatten before and after for each case.
- [ ] **Step 2: Run** `cargo test -p core-model --test cmd_reference` and expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** it and expect PASS.
- [ ] **Step 5: Commit** `feat(model): references carry regions`.

### Task 24: Docs and manual checks

**Files:**
- Modify:
  - `docs/testing/manual-checks.md` (rows below)
  - `README.md` (feature list: MIDI regions, the Split tool)
  - `docs/feature-backlog.md`, adding these rows:
    - "Join audio regions"
    - "Split/join looped regions"
    - "Split tool keyboard key"
    - "Switch `tool.split` to the `razor` icon when symbiotic-design 0.2.5 is tagged (copy `icons/standard/razor.svg`, bump the pins in `app_icon.rs` tests)"
    - "Region transpose/velocity"
  - `crates/vizdaw-mcp/src/server.rs` INSTRUCTIONS: one sentence saying `region.*` works on MIDI and audio regions.
  - Release notes draft line: old songs are grouped with the 4-beat rule, not the View ▸ Block Rule setting.
- Test: `cargo test -p core-control --test names`

Manual checks (exact rows):

| Row | Check | Expected |
|---|---|---|
| M81 | Open a song saved before 27.2 with MIDI on several tracks and play it | Notes show as named region boxes split at 4-beat gaps. It plays exactly as before. |
| M82 | Arrow-drag a MIDI region along its track, then ⌥-drag it, then drag it onto another MIDI track | It moves, copies, and moves tracks with its notes. Automation stays. Each is one Undo. |
| M83 | Drag a MIDI region onto an audio track | It refuses, and the status line says why. |
| M84 | Trim a MIDI region's left and right edges, then drag them back out | Trimmed notes go silent and come back. The cursor shows trim over the 6 px edges. Audio regions trim the same, and their fade corners still work. |
| M85 | Split tool: click inside a MIDI region, an audio region, and ⌥-click a 4-bar MIDI region one bar in | Each splits at the line shown (snapped with Snap on). ⌥-click makes 4 one-bar regions. A note crossing the cut is shortened. |
| M86 | Edit ▸ Split at Playhead with nothing selected, then Edit ▸ Join on two selected MIDI regions with two trimmed notes between | It splits everything under the playhead. Join makes one region, and the status line says "Join brought back 2 hidden notes". |
| M87 | Region menu: Rename…, Mute, Loop ▸ 4, then Loop ▸ Until next region | The name shows. Muted plays nothing. The loop plays 4 times, with lighter copies drawn. Until next stops at the next region. Splitting a looped region says "Unloop the region to split it". |
| M88 | Pencil on empty space of a MIDI track, draw notes, and double-click another region | A one-bar region appears and its piano roll opens. Notes drawn outside any region get a bar region. Double-click opens that region only. |
| M89 | Record over an existing region in Merge, then in Replace | Merge grows that region. Replace cuts the region at the range and puts a new one in. |
| M90 | Import a MIDI file and a DAWproject, then export DAWproject | Each silence group or note clip is a region. The export has one clip per region. |
| M91 | Co-Producer: ask it to move, split, mute and loop one of your MIDI regions, then to make a region on its own track | It asks first on yours and not on its own. The approval reads like "2 regions, 14 notes". |
| L74 | As M81–M88 | Linux (XWayland; Ctrl for ⌘). |
| L75 | As M89–M91 | Linux (XWayland). |
| W49 | As M81–M88 | Windows (Ctrl for ⌘). |
| W50 | As M89–M91 | Windows. |

- [ ] **Step 1: Write the rows and docs.**
- [ ] **Step 2: Run** `cargo test -p core-control --test names` and `cargo test -p vizdaw-mcp` and expect PASS.
- [ ] **Step 3: Commit** `docs: MIDI regions and the Split tool — manual checks, README, backlog`.
