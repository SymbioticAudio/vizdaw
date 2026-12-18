# MIDI Effects on Playback, Euclidean Effect and Print — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:**
- A lane's MIDI effects chain can act on playback as well as on input.
- A sixth effect, Euclidean, plays held notes or a set pitch in a Euclidean rhythm.
- Print renders a playback chain's output into ordinary notes on a new track.
- All three are covered by Co-Producer commands.

**Architecture:**
- **Model:** `Lane` gains `acts_on`, and `InputFxKind` gains `Euclidean`.
- **Compile:** for playback-mode lanes, the schedule compiler sends notes into a per-lane event list instead of the global entries.
- **Real-time:** the renderer runs one `InputChain` per such lane, fed from that list and ticked by the block clock. It shares the chain with the lane's live route when the lane is armed.
- **Print:** an offline renderer in core-engine drives the same `InputChain` over a range with a simulated clock. A single model command, `LaneCmd::PrintMidiFx`, adds the printed lane, inserts the events and mutes the source, as one undo step.

**Tech Stack:** Rust workspace. Crates: core-model, core-engine, core-ffi, core-control, vizdaw-app, vizdaw-gpui (GPUI), vizdaw-mcp, vizctl.

**Spec:** `docs/superpowers/specs/2026-12-15-midi-fx-euclid-design.md`. Read it with this plan. Recon with file:line references is in `.superpowers/recon-midi-fx.md` (git-ignored; the controller pastes the relevant lines into each brief).

## Global Constraints

- Old songs open unchanged, and every chain defaults to `acts_on = input`. The format bumps to version 15 with a no-op migration. Saving writes 15.
- Euclidean ranges and defaults:
  - steps 1–32, default 8
  - hits 0–steps, default 3
  - rotation 0–steps−1, default 0
  - rate `NoteValue`, default `NoteValue::SIXTEENTH`
  - gate 5–200 %, default 50
  - velocity `None` (as played) or 1–127. Default `None` for held, and `Some(100)` when the source is set to own.
  - source `Held { order, latch }` (order is one of all at once, up, down, as played; default all at once; latch default false) or `Own { pitch }` (pitch 0–127, default 36).
- Pattern: Bjorklund. E(3,8) = `x..x..x.` Rotation shifts the pattern right: E(3,8) rotated by 1 = `.x..x..x`.
- Grid: step index = `floor(song_tick / rate_ticks) mod steps`, with tick 0 at bar 1. Stopped: held plays free at `ChainClock.bpm`, with the first step at once. Own is silent when stopped.
- Own in input mode runs only while the lane is armed or monitored.
- Input Quantize only quantises what is recorded, in both modes. It never touches playback or Print.
- After a flush (stop, locate, loop wrap, schedule swap, chain change), the chain sees only notes that start at or after the new position. Notes are not chased.
- Events with their own `dest` or `group_channel` override skip the chain and play dry.
- Mute and solo silence the chain's output. Own on a muted or soloed-out lane is silent.
- Print:
  - It is offered only in playback mode. In input mode the menu item reads "Print MIDI Effects… (needs Playback)" and is disabled.
  - The range defaults to the time selection, else the loop range if looping is on, else the whole sequence.
  - Only notes starting in the range feed the chain. Output notes still sounding at the range end are cut there.
  - The printed lane goes at source index + 1. It is named "<source> (printed)", then "(printed 2)" and so on. It copies `midi_dest` and `mpe`, and has an empty chain with `acts_on` input.
  - The source lane is muted.
  - The undo label is "Print MIDI Effects".
  - Empty output: "Nothing to print in that range", and nothing changes.
- RT safety: nothing reachable from `process`, `tick` or `flush` allocates. Extend the `rt_alloc_input_fx` pattern.
- Never overwrite or delete `.proptest-regressions`. No vendor or DAW names: `crates/core-control/tests/names.rs`.
- Run `cargo fmt --check` before every commit. Clippy: `cargo clippy --workspace --all-targets -- -D warnings`. `cargo test` takes one name filter per run.
- Commit trailers:
  `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`
  `Claude-Session: https://claude.ai/code/session_01QPzFTS3DgR5v1Njo5p5jh7`

## Review Focus

1. **A loop wrap in the middle of a Euclidean or Arpeggiator gate on a playback lane.** Every note it sounded ends at the wrap, and the pattern restarts in step at the loop start. Pinned in Task 4: `a_loop_wrap_ends_chain_notes_and_restarts_the_grid`.
2. **Stopping, or locating, while an own Euclidean plays.** No hung notes, and silence until play resumes. Task 4: `stop_and_locate_flush_the_playback_chain`.
3. **A tempo change inside the Print range.** The printed note starts equal the frames playback emitted, converted back to ticks. Task 6: `print_matches_playback_across_a_tempo_change`.
4. **Editing the chain, or flipping `acts_on`, while playing.** No hung notes and no doubled notes, because the old chain is flushed before the new one plays. Task 4: `changing_the_chain_while_playing_hangs_nothing`.
5. **Own Euclidean on a muted lane, and on a lane soloed out by another track's solo.** Both are silent. Task 3: `a_muted_or_soloed_out_lane_compiles_silent`.

---

### Task 1: Model — `acts_on`, the Euclidean kind, format v15, FFI rows

**Files:**
- Modify: `crates/core-model/src/input_fx.rs` (kind, struct, check, name), `crates/core-model/src/lane.rs` (field), `crates/core-model/src/command/lane.rs` (new command), `crates/core-model/src/diff.rs` (wording), `crates/core-model/src/file.rs` (VERSION 15, migration)
- Modify: `crates/core-ffi/src/input_fx.rs` (rows, JSON), `crates/core-ffi/src/edit.rs` (`LaneEdit::SetFxActsOn`), `crates/core-ffi/src/snapshot.rs` (`LaneRow.fx_acts_on`)
- Modify: tests that hard-code version 14 (listed in the recon §1). Change `file_v14.rs::version_15_is_refused_as_newer` to a `version_16` test in a new `file_v15.rs`.
- Test: `crates/core-model/tests/input_fx.rs`, `crates/core-model/tests/diff.rs`

**Interfaces:**
- Produces:
  - `pub enum FxActsOn { #[default] Input, Playback }`, serde snake_case, with `FxActsOn::is_input(&self) -> bool`.
  - `Lane.acts_on: FxActsOn` with `#[serde(default, skip_serializing_if = "FxActsOn::is_input")]`.
  - `InputFxKind::Euclidean(Euclid)`.
  - `pub struct Euclid { steps: u8, hits: u8, rotation: u8, rate: NoteValue, gate: u16, velocity: Option<u8>, source: EuclidSource }` (`Copy`, `deny_unknown_fields`, `Default` as in the Global Constraints).
  - `pub enum EuclidSource { Held { order: EuclidOrder, latch: bool }, Own { pitch: u8 } }`.
  - `pub enum EuclidOrder { AllAtOnce, Up, Down, AsPlayed }`.
  - `pub fn euclid_pattern(steps: u8, hits: u8, rotation: u8) -> u32` (bit i set = step i hits).
  - `LaneCmd::SetFxActsOn { seq, lane, acts_on: FxActsOn }`, label "Set MIDI Effects Mode".
  - `InputFxKind::name` returns "Euclidean" for the new kind.
  - Range error keys: `euclidean.steps`, `euclidean.hits`, `euclidean.rotation`, `euclidean.gate`, `euclidean.velocity`, `euclidean.pitch`.
  - FFI: `InputFxKindRow::Euclidean { .. }` mirroring `Euclid`; `LaneRow.fx_acts_on: FxActsOnRow`; `LaneEdit::SetFxActsOn { seq, lane, acts_on }`.

- [ ] **Step 1: Write the failing tests** in `core-model/tests/input_fx.rs`:
  - `euclid_patterns_are_bjorklund`:
    - `euclid_pattern(8,3,0)` = bits 0,3,6
    - `(8,5,0)` = `x.xx.xx.` (bits 0,2,3,5,6)
    - `(16,4,0)` = bits 0,4,8,12
    - `(8,0,0)` = 0
    - `(8,8,0)` = 0xFF
    - `(8,3,1)` = bits 1,4,7
    - `(1,1,0)` = 1
  - `euclid_ranges_are_checked`: `check()` refuses steps 0 and 33, hits > steps, rotation ≥ steps, gate 4 and 201, velocity `Some(0)` and `Some(128)`, and pitch 128. Each error key is named.
  - `a_lane_writes_acts_on_only_when_playback_and_reads_it_back`: a v15 round trip. Input-mode JSON has no `acts_on` key.
  - `a_version_14_project_opens_with_input_chains`: an old file opens with `acts_on == Input` and the chain unchanged.
  - `set_fx_acts_on_undoes`: execute, then undo, and the field is restored. Label "Set MIDI Effects Mode".
  - In `diff.rs`: `the_diff_names_the_acts_on_change`: the change text is "MIDI effects act on playback" or "MIDI effects act on input".
- [ ] **Step 2: Run** `cargo test -p core-model --test input_fx` and expect it to FAIL to compile (no `Euclid`).
- [ ] **Step 3: Implement.**
  - **Bjorklund:** use the remainder (Bjorklund) algorithm, not a modulo or Bresenham formula; those give rotations of the pattern (for example `x.x.xx.x` for E(5,8)). The result starts with a hit at step 0 when hits > 0, and the Step 1 tests pin it. Then rotate right by `rotation`.
  - **Format:** VERSION = 15 with a no-op `migrate_v14_to_v15`, following `migrate_v6_to_v7`.
  - **Exporters:** they treat a Euclidean entry like the other kinds: midi_out notes it, DAWproject and AAF leave it out.
- [ ] **Step 4: Run** `cargo test -p core-model` (one filter at a time if needed), then `cargo test -p core-ffi --test input_fx`, and expect PASS.
- [ ] **Step 5: Commit** `feat(model): MIDI effects acts_on, Euclidean kind, format v15`.

### Task 2: Engine — Euclidean stage in the live chain

**Files:**
- Create: `crates/core-engine/src/input_fx/euclid.rs`
- Modify: `crates/core-engine/src/input_fx/mod.rs` (add `Stage::Euclid(Box<EuclidState>)`, build it in `InputChain::new`, tick it in `InputChain::tick` beside `Stage::Arp`, flush it)
- Test: `crates/core-engine/tests/input_fx_euclid.rs`. Extend `crates/core-engine/tests/rt_alloc_input_fx.rs`.

**Interfaces:**
- Consumes: `Euclid`, `EuclidSource`, `EuclidOrder`, `euclid_pattern` (Task 1).
- Produces: `pub(crate) struct EuclidState`, with `new(&Euclid) -> Box<EuclidState>`, `input`, `tick`, `flush` and `take_dropped`, the same shapes as `ArpState` (`arp.rs`). The chain gains `pub fn wants_ticks_while_stopped(&self) -> bool`: true if any stage is a held Euclid or an arp.

- [ ] **Step 1: Write the failing tests.** Copy the `run()` helper from `tests/input_fx_arp.rs:27`, at 120 BPM, SR 48000, 1/16 = 6000 frames.
  - `held_all_at_once_plays_the_held_chord_on_the_hits`: hold C and E while playing from 0. The note-ons fall at frames 0, 18000 and 36000, both pitches each time, with nothing at the other steps of the first bar.
  - `held_up_cycles_through_the_held_notes`: order Up, holding C, E and G. The hits play C, E, G, C…
  - `own_plays_its_pitch_only_while_the_transport_runs`: own with pitch 36. Playing gives note-ons at the hit frames. Stopped gives no output over 48000 frames.
  - `the_grid_follows_song_position`: start playing from tick 3×(PPQ/4) (step 3) with E(3,8). The first note-on is at step 3's frame, not at the start.
  - `held_while_stopped_starts_at_once_at_the_free_tempo`: stopped with `bpm` 120. A key press at frame 100 sounds at frame 100.
  - `gate_ends_each_note`: gate 50 gives a note-off 3000 frames after each on.
  - `latch_keeps_playing_after_release`.
  - `zero_hits_is_silent`.
  - `flush_ends_every_sounding_note`.
  - In `rt_alloc_input_fx.rs`: `euclid_blocks_do_not_allocate`, playing held and own through a chain change, carry, stop and play.
- [ ] **Step 2: Run** `cargo test -p core-engine --test input_fx_euclid` and expect FAIL.
- [ ] **Step 3: Implement `EuclidState`.**
  - **Synced grid:** the step index is `table.frame_to_tick(f).div_euclid(rate_ticks)`. A hit happens when `pattern >> (k mod steps) & 1`. Map step k's start to frames with `tick_to_frame(k*rate_ticks)`, as `next_synced` does.
  - **Stopped:** use `free_step_frames`.
  - **Velocity:** `None` means the triggering note's velocity, or 100 for own. `Some(v)` uses v.
  - **Held set:** `[(u8,u16); MAX_HELD]`, with sounding notes tracked as in `ArpState`.
- [ ] **Step 4: Run** the new tests and `cargo test -p core-engine --test input_fx_arp` (no regressions), and expect PASS.
- [ ] **Step 5: Commit** `feat(engine): Euclidean MIDI effect`.

### Task 3: Compile — per-lane event lists for playback-mode lanes

**Files:**
- Modify: `crates/core-engine/src/schedule/mod.rs` (`Schedule.fx_lanes`), `crates/core-engine/src/schedule/compile.rs`
- Test: `crates/core-engine/tests/compile_fx_lanes.rs`

**Interfaces:**
- Produces:
  - `pub struct FxLane { pub lane: LaneId, pub targets: Box<[TargetIdx]>, pub channel: u8, pub mpe: Option<MpeConfig>, pub silent: bool, pub events: Box<[(u64, LiveMsg)]> }`. `events` is frame-sorted. `silent` is true when the lane is muted or soloed out.
  - `Schedule.fx_lanes: Box<[FxLane]>`.
  - `FxLane::cursor_at(frame) -> usize`.
- Compile rules:
  - For a top-level lane (`ResolvedEvent.path[0].lane`) with `acts_on == Playback` and a non-empty chain with at least one non-bypassed effect, events with no `dest` or `group_channel` override go to that lane's `FxLane.events` as `LiveMsg`, with note-offs at `max(on+1)` frames as today. Overridden events stay in `entries`.
  - A muted or soloed-out playback lane still gets an `FxLane` with `silent = true` and no events, so the chain exists and outputs nothing. This needs the lane's mute and solo state, which `flatten` drops. Read it from the document.

- [ ] **Step 1: Write the failing tests.**
  - `playback_lane_notes_leave_the_entries`: a doc with one playback lane holding 2 notes and one input lane holding 2 notes. `entries` holds only the input lane's 4 messages, and `fx_lanes[0].events` holds 4.
  - `overridden_events_stay_in_entries`.
  - `an_input_lane_compiles_as_before`: the entries are identical to compiling with no chain at all.
  - `a_muted_or_soloed_out_lane_compiles_silent`: covers both cases, with `silent == true`.
  - `a_bypassed_only_chain_compiles_as_input`.
- [ ] **Step 2: Run** `cargo test -p core-engine --test compile_fx_lanes` and expect FAIL.
- [ ] **Step 3: Implement** in `compile`. MPE-destination playback lanes keep `mpe: Some(..)`, and their notes stay un-encoded, because Task 4 encodes them at run time.
- [ ] **Step 4: Run** it, plus `cargo test -p core-engine --test schedule` (or the existing compile tests by name), and expect PASS.
- [ ] **Step 5: Commit** `feat(engine): compile playback-mode lanes into their own event lists`.

### Task 4: Renderer — playback chains

**Files:**
- Modify: `crates/core-engine/src/input.rs` (`InputRoutes.playback: Box<[PlaybackRoute]>`), `crates/core-engine/src/engine.rs` (`Engine::load` builds them), `crates/core-engine/src/render.rs` (feed, tick, flush, output)
- Test: `crates/core-engine/tests/playback_fx.rs`. Extend `rt_alloc_input_fx.rs`.

**Interfaces:**
- Consumes: `Schedule.fx_lanes` (Task 3), `InputChain` and the Euclid stage (Task 2).
- Produces:
  - `pub struct PlaybackRoute { pub lane: LaneId, pub chain: InputChain, pub encoder: Option<MpeEncoder>, cursor: usize }`.
  - It is built on the control thread for every `FxLane`, matched by lane id, and carried with `carry_from` across `SetInputs` when the configs are equal. Otherwise it is flushed through `emit_live`.
- Real-time behaviour:
  - In `Step::Play`, for each route not marked `silent`, feed the `FxLane` events with `frame < to` into `chain.process` at `At { block: off, record: off }`.
  - Tick every playback chain once per block with the block's `ChainClock` (playing: `Some((&s.tempo, info.frame))`).
  - Send the output to the `FxLane.targets` through `LiveOut` so it interleaves with `entries` by frame.
  - On `Wrap`, `Locate`, `Stop`, `End` and `SetSchedule`: `chain.flush`, then reset the cursor with `FxLane::cursor_at(new_frame)`. There is no note chase.

- [ ] **Step 1: Write the failing tests** using `OfflineBackend`/`OfflineSinks` and `EventLog`, following `tests/input_fx_live.rs`:
  - `a_playback_lane_plays_through_its_chain`: a Transpose +12 lane with note 60 logs note 72 at the note's frame.
  - `own_euclid_plays_on_an_unarmed_lane`: E(3,8) on pitch 36 over one bar logs 3 note-ons at the hit frames.
  - `a_loop_wrap_ends_chain_notes_and_restarts_the_grid`: loop bar 1 with gate 200. The log shows a note-off for every on at the wrap frame, and the first hit after the wrap is at the loop start.
  - `stop_and_locate_flush_the_playback_chain`: no on without an off. After a stop, nothing until play.
  - `changing_the_chain_while_playing_hangs_nothing`: swap Transpose +12 for +7 mid-note. Every on gets an off, and no pitch sounds twice at once.
  - `an_input_lane_is_untouched`: the playback log is identical to the same doc with `acts_on` input and the chain bypassed.
  - `a_silent_lane_outputs_nothing`.
  - RT: `playback_chains_do_not_allocate`.
- [ ] **Step 2: Run** `cargo test -p core-engine --test playback_fx` and expect FAIL.
- [ ] **Step 3: Implement**, following recon §3 points 1–5. The runtime `MpeEncoder` for MPE destinations works like `InputRoutes.encoders`.
- [ ] **Step 4: Run** `playback_fx`, `input_fx_live`, `input_fx_arp` and `rt_alloc_input_fx`, one filter each, and expect PASS.
- [ ] **Step 5: Commit** `feat(engine): playback MIDI effects chains`.

### Task 5: Shared instance and dry recording

**Files:**
- Modify: `crates/core-ffi/src/host.rs` (`input_spec`: include `acts_on`), `crates/core-engine/src/input.rs` (`MidiInputSpec.acts_on`, `MidiRoute.playback: Option<usize>`), `crates/core-engine/src/render.rs` (`live_midi`, `LiveOut::settle`)
- Test: `crates/core-engine/tests/input_fx_live.rs` (new cases)

**Interfaces:**
- Consumes: `PlaybackRoute` (Task 4).
- Rules:
  - When a route's lane is in playback mode, `live_midi` processes the live message through `playback[idx].chain`, not `MidiRoute.chain`. The route's own chain is empty.
  - The recorder (`tap.midi`) gets the **pre-chain** message, with `RecordQuantize` still applied.
  - Input mode is unchanged: post-chain recording.
  - Own in input mode runs only for armed or monitored routes. That's today's gating, since input-mode chains exist only on routes.

- [ ] **Step 1: Write the failing tests:**
  - `playback_mode_records_what_you_played`: Transpose +12 in playback mode, armed. Playing 60 records 60 and logs 72 thru.
  - `input_mode_still_records_the_chain_output`: the same with input mode records 72.
  - `overdub_shares_one_chain`: a held-mode Euclid on an armed playback lane with a recorded note C and a live note E, both held. The hits play both pitches together (all at once).
  - `input_quantize_quantises_the_dry_recording`.
- [ ] **Step 2: Run** `cargo test -p core-engine --test input_fx_live` and expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `input_fx_live`, `playback_fx` and `rt_alloc_input_fx`, and expect PASS.
- [ ] **Step 5: Commit** `feat(engine): playback-mode lanes share one chain with live input and record dry`.

### Task 6: Offline Print renderer

**Files:**
- Create: `crates/core-engine/src/print.rs` (exported from `lib.rs`)
- Test: `crates/core-engine/tests/print_fx.rs`

**Interfaces:**
- Consumes: `compile` with `FxLane` (Task 3), `InputChain` (Task 2), `TempoTable`.
- Produces:
  - `pub fn print_midi_fx(doc: &Document, seq: SeqId, lane: LaneId, range: (Tick, Tick), sample_rate: f64) -> Result<Vec<EventSpec>, PrintError>`.
  - `pub enum PrintError { NotPlayback, NoLane }`.
  - Output: notes as `EventSpec` note events (tick, length, pitch, velocity, per-note expression), and controllers, bend and program as their `EventSpec` kinds.
- Rules:
  - Build a fresh `InputChain` from the lane's chain, which gives the fixed arp seed.
  - Feed only the `FxLane` events whose note-on frame lies in the range. Note-offs for those notes are fed even past the range end.
  - Tick in 256-frame blocks with `transport: Some((&table, frame))` from the range start's frame to its end.
  - Pair the outputs into notes. A note still sounding at the range end is cut to end at the range end.
  - Convert frames to ticks with `frame_to_tick`.
  - An empty output gives `Ok(vec![])`.

- [ ] **Step 1: Write the failing tests:**
  - `print_matches_playback`: for a lane with a Euclid and a Velocity effect, the printed notes (ticks, pitches, velocities) equal the note-ons and offs in the `EventLog` of an offline engine playing the same range, converted to ticks.
  - `print_matches_playback_across_a_tempo_change`: the same with a 120→90 tempo change mid-range.
  - `own_euclid_prints_with_no_source_notes`.
  - `notes_past_the_range_end_are_cut`.
  - `notes_starting_before_the_range_are_ignored`.
  - `print_twice_is_identical` (Random arp mode).
  - `an_input_mode_lane_is_refused`: `PrintError::NotPlayback`.
- [ ] **Step 2: Run** `cargo test -p core-engine --test print_fx` and expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** it and expect PASS.
- [ ] **Step 5: Commit** `feat(engine): offline Print of a lane's MIDI effects`.

### Task 7: Model command `LaneCmd::PrintMidiFx`

**Files:**
- Modify: `crates/core-model/src/command/lane.rs`, `crates/core-model/src/diff.rs` if needed
- Test: `crates/core-model/tests/print_fx.rs`

**Interfaces:**
- Produces:
  - `LaneCmd::PrintMidiFx { seq: SeqId, lane: LaneId, events: Vec<EventSpec> }`, label "Print MIDI Effects".
  - `pub fn printed_name(doc: &Document, seq: SeqId, source: &str) -> String`, giving "<source> (printed)", then "(printed 2)" and so on, by the existing lane names in the sequence.
  - The apply, modelled on `fn duplicate` (`lane.rs:457`), inserts a new lane at source index + 1. The new lane copies `midi_dest` and `mpe`, has an empty chain, `acts_on` Input, the new events in its take, and the name from `printed_name`. The apply then sets the source's `mute = true` and pushes `r.created`. It does **not** push `r.copied`: the printed lane's owner follows who acted, as for any new lane.
  - Empty `events` → `ModelError` with "Nothing to print in that range".

- [ ] **Step 1: Write the failing tests:**
  - `print_adds_a_lane_below_mutes_the_source_and_undoes_in_one_step`.
  - `printed_names_count_up`.
  - `the_printed_lane_has_no_effects_and_the_sources_destination`.
  - `the_source_chain_and_notes_are_untouched`.
  - `an_empty_print_is_refused_and_changes_nothing`.
- [ ] **Step 2: Run** `cargo test -p core-model --test print_fx` and expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** it and expect PASS.
- [ ] **Step 5: Commit** `feat(model): Print MIDI Effects command`.

### Task 8: Session and commands — acts_on, Euclidean and Print for the app, vizctl and Co-Producer

**Files:**
- Modify: `crates/core-ffi/src/session.rs` (`Session::print_midi_fx(seq, lane, range: PrintRange) -> Result<(), VizError>`)
- Modify:
  - `crates/core-control/src/registry.rs`: `lane.set_fx_acts_on` (Change, params seq, lane, and `acts_on` as Choice `input`/`playback`), and `track.print_midi_fx` (Change, params seq, lane, and `range` as Choice `selection`/`loop`/`sequence`, optional, default by the Global Constraints rule).
  - `crates/core-control/src/co_producer.rs` (TRANSLATED, TARGETS).
  - `crates/core-ffi/src/translate.rs` plus `translate/routing.rs` (`set_fx_acts_on`, `print_midi_fx`). The Euclidean kind already passes through `set_input_fx`'s JSON.
  - `crates/core-ffi/src/control.rs` (read-back: `"fx_acts_on"` beside `"input_fx"`).
  - `crates/core-ffi/src/co_producer_fixture.rs` (cases: Euclidean chain, acts_on, print).
  - `crates/vizdaw-app/src/translated_commands.rs` (IDS), `crates/vizdaw-gpui/src/control.rs`.
  - `crates/vizdaw-mcp/src/tools.rs` (descriptions name the Euclidean JSON shape and `acts_on`).
- Test: `crates/core-ffi/tests/translate_print_fx.rs`, `crates/core-ffi/tests/co_producer_ask.rs` (new cases), `crates/core-control/tests/commands.rs` (registry count), `crates/vizdaw-gpui/tests/co_producer_parity.rs` (via the fixture), `crates/vizctl/tests/e2e.rs`

**Interfaces:**
- Consumes: `print_midi_fx` (Task 6), `LaneCmd::PrintMidiFx` (Task 7), `LaneCmd::SetFxActsOn` (Task 1).
- Translator: `print_midi_fx` resolves the range to ticks, calls `core_engine::print::print_midi_fx` with the session's sample rate, and returns `[LaneCmd::PrintMidiFx]`. `PrintError::NotPlayback` is refused with "Switch MIDI Effects to Playback to print". Empty output is refused with "Nothing to print in that range". A partly named target is refused with `ControlError::params`, as in the gap slice.
- Ask rules (base rule, no new rule):
  - On Co-Producer's own lane, Print and `set_fx_acts_on` need no yes.
  - On the composer's lane, both ask, because the source's mute is a change and acts_on is a change.

- [ ] **Step 1: Write the failing tests:**
  - `print_preview_equals_apply`.
  - `print_on_the_composers_track_asks` and `print_on_its_own_track_is_free`.
  - `set_fx_acts_on_reads_back_and_round_trips`.
  - `a_euclidean_chain_round_trips_through_set_input_fx_and_state_get`.
  - `print_in_input_mode_is_refused_with_words`.
  - In vizctl e2e: `vizctl_prints_midi_effects`.
- [ ] **Step 2: Run** `cargo test -p core-ffi --test translate_print_fx` and expect FAIL.
- [ ] **Step 3: Implement.** Follow the end-to-end file list from commit 384a8e91 (recon §6).
- [ ] **Step 4: Run** the new tests, `co_producer_ask`, the core-control `commands` and `co_producer` tests, and the parity test `cargo test -p vizdaw-gpui --test co_producer_parity` (~150 s). Expect PASS.
- [ ] **Step 5: Commit** `feat(control): Co-Producer and vizctl commands for MIDI effects mode, Euclidean and Print`.

### Task 9: GPUI — Euclidean settings

**Files:**
- Modify: `crates/vizdaw-app/src/input_fx.rs` (`InputFxName::Euclidean`, `ALL: [_; 6]`, `default_kind`, `title`, `summary`), `crates/vizdaw-app/src/input_fx/settings.rs` (`FxSlider` gate), `crates/vizdaw-gpui/src/midi_fx/settings.rs` (`fn euclidean(...)` beside `arpeggiator`), `crates/vizdaw-gpui/src/midi_fx.rs` (`effect_entries` gains Euclidean)
- Test: `crates/vizdaw-app` unit tests next to the existing input_fx tests. `crates/vizdaw-gpui` test following the existing midi_fx settings tests.

**Interfaces:**
- Consumes: `Euclid` and the FFI rows (Task 1).
- Controls, built with the existing `Editor` helpers:
  - steppers for Steps, Hits and Rotate (each clamped so the result is valid)
  - a Rate menu and a Feel menu (reuse `FxPicker::Rate`/`Feel`)
  - a Gate slider
  - a Velocity menu (As Played / Fixed, with a stepper)
  - a "Plays" menu: Held notes / On its own
  - for held: an Order menu (All at once, Up, Down, As played) and a Latch checkbox
  - for own: a Pitch stepper showing the note name (e.g. "C1 (36)")
  - a pattern row of `steps` dots, filled for hits, from `euclid_pattern`
- `summary` reads "E(3,8) 1/16" (plus " +r" when rotated, e.g. "E(3,8)+1 1/16").
- Switching Plays to "On its own" sets velocity `Some(100)` if it was `None`.

- [ ] **Step 1: Write the failing tests:**
  - `euclidean_is_offered_and_defaults`.
  - `summary_names_the_pattern`.
  - `hits_clamp_when_steps_shrink`: steps 8→2 with hits 3 gives hits 2 and rotation clamped.
  - `own_switch_sets_fixed_velocity`.
  - `the_pattern_row_matches_euclid_pattern`.
- [ ] **Step 2: Run** the vizdaw-app input_fx tests and expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** them, plus the vizdaw-gpui midi_fx tests, and expect PASS.
- [ ] **Step 5: Commit** `feat(gpui): Euclidean effect settings`.

### Task 10: GPUI — the acts-on toggle, Print menus and the range sheet

**Files:**
- Modify:
  - `crates/vizdaw-gpui/src/midi_fx.rs` (an Input/Playback toggle beside `heading_lit`; the heading reads "MIDI FX ▶" in playback mode)
  - `crates/vizdaw-app/src/input_fx.rs` (`DocumentModel::midi_fx_acts_on`, `midi_fx_set_acts_on`)
  - `crates/vizdaw-gpui/src/track_headers.rs` (`header_menu` entry and a `HeaderAction::PrintMidiFx`)
  - `crates/vizdaw-gpui/src/menus.rs` (`cmd("track.print_midi_fx")` in the Track menu)
- Create: `crates/vizdaw-gpui/src/sheets/print_midi_fx.rs`, modelled on `sheets/import_midi.rs:146` (radios: Time selection, Loop range, Whole sequence; disabled when unavailable)
- Test: following the existing track_headers and sheet tests.

**Interfaces:**
- Consumes: `LaneEdit::SetFxActsOn` (Task 1), `Session::print_midi_fx` (Task 8).
- Menu title in input mode: "Print MIDI Effects… (needs Playback)", disabled. It is also disabled when the chain has no non-bypassed effect.
- The sheet's default radio follows the Global Constraints rule. The buttons are Cancel and Print. An error shows in the sheet ("Nothing to print in that range") and the sheet stays open.

- [ ] **Step 1: Write the failing tests:**
  - `the_toggle_sets_acts_on_with_one_undo_step`.
  - `print_is_disabled_in_input_mode_with_the_needs_playback_title`.
  - `print_is_disabled_with_no_active_effect`.
  - `the_range_sheet_defaults_to_selection_then_loop_then_sequence`.
  - `an_empty_print_keeps_the_sheet_open_with_the_message`.
- [ ] **Step 2: Run** them and expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** them and expect PASS.
- [ ] **Step 5: Commit** `feat(gpui): MIDI effects mode toggle and Print MIDI Effects`.

### Task 11: Words, docs and manual checks

**Files:**
- Modify:
  - `docs/testing/manual-checks.md` (M75–M80, L73, W48)
  - `README.md` (feature list)
  - `docs/feature-backlog.md`:
    - mark Euclidean sequencing done
    - add "probability / chance steps" and "pattern variations" rows
    - add "chase notes into playback chains" and "export playback effects" rows
  - `crates/core-io/src/midi_out.rs` / `dawproject/export.rs` / `aaf/export.rs`: in playback mode, the export report notes "MIDI effects (playback) were left out; Print them first to keep them".
  - `crates/vizdaw-mcp/src/server.rs` INSTRUCTIONS: one sentence on Print and acts_on.
- Test: an exporter report test per format, following the existing `input_fx` LeftOut tests. `names.rs` must still pass.

Manual checks (exact rows):

| Row | Check | Expected |
|---|---|---|
| M75 | Euclidean on held notes | Add Euclidean to a track set to Playback, record a held chord, and play it back. The chord plays on the pattern's hits, and the dots match what you hear. |
| M76 | Euclidean on its own | Set Plays to On its own, pitch C1, on an empty drum track. A kick plays 3 of 8 sixteenths while the transport runs, and stops when it stops. |
| M77 | Input / Playback | Arm a track with Transpose +12 set to Playback and record. You hear the shifted notes, and the recorded notes are what you played. Set it to Input and record again: the shifted notes are recorded. |
| M78 | Print | Print with the loop range. A track "<name> (printed)" appears below with the same sound. The source is muted, and one Undo removes the print and unmutes the source. |
| M79 | Print disabled | On a track set to Input, the menu reads "Print MIDI Effects… (needs Playback)" and is greyed. |
| M80 | Co-Producer | Ask Co-Producer to print one of your tracks: it asks first. On its own track it prints without asking. |
| L73 | As M75–M78 | Linux (XWayland; Ctrl for ⌘). |
| W48 | As M75–M78 | Windows. |

- [ ] **Step 1: Write the failing exporter report tests.**
- [ ] **Step 2: Run them** and expect FAIL.
- [ ] **Step 3: Implement the report lines and the docs.**
- [ ] **Step 4: Run** the exporter tests and `cargo test -p core-control --test names`, and expect PASS.
- [ ] **Step 5: Commit** `docs: MIDI effects on playback, Euclidean and Print — manual checks, README, backlog`.
