# MIDI Regions and the Split Tool — Design

Status: draft for owner review, 2026-12-15. Recon with file:line references: `.superpowers/recon-midi-regions.md` (git-ignored).

## Intent

The owner (2026-12-15): "I can't think of a current digital audio workstation that does not have midi regions, it's pretty unintuitive to try to grab and move notes in the arrange window and nothing happens", "especially since you can grab and move audio regions."

Today a MIDI track's notes sit loose in its take. The arrangement groups them into computed blocks by a rule (silence gap, fixed bars or whole lane). Those blocks are hard to grab and their edges move whenever a note crosses them. The goal is a MIDI region that behaves like an audio region does now: a box on the track that can be grabbed, moved, copied, trimmed and split, with its notes inside it.

The owner also noticed there is no tool for splitting a region, for audio or MIDI. The core has had `AudioCmd::Split` for a while, but no UI reaches it.

Target: part of 27.2.0. The owner wants a usable 27.2 build by the weekend of 2026-12-19/20, with parallel workers.

## Goals

1. Every MIDI note, controller, bend, pressure, program, sysex and text event on a track belongs to a stored, named MIDI region.
2. In the arrangement, MIDI regions do what audio regions do:
   - Arrow drag moves a region, ⌥-drag copies it, and dragging onto another track moves it there.
   - Its edges can be trimmed, and it can be split, joined, renamed, muted, looped and deleted.
3. Audio regions gain edge trimming in the arrangement. Today trimming exists only in the audio editor.
4. A **Split** tool, fourth in the tool bar after Arrow, Pencil and Eraser, splits audio and MIDI regions. Its icon is a blade: razor or saw, the owner's suggestion.
5. Edit ▸ Split at Playhead and Edit ▸ Join, for audio and MIDI.
6. Anything that creates MIDI creates regions: recording, drawing on empty space, MIDI file and DAWproject import, step entry, Co-Producer writes, and later Print (MIDI effects slice).
7. Old songs open with their notes grouped into regions. Playback stays identical: `fixtures/demo.offline.txt` must not change.
8. Co-Producer can do everything a person can do with regions (coverage rule). It gets this by widening the existing `region.*` commands to MIDI, not by adding new names.

## Non-goals

- Shared ("alias") MIDI regions. References already do that, and they stay as they are.
- Region-level transpose and velocity. The Modify panel covers these.
- Splitting or joining a looped region. Both are refused with words (see below), and the rest goes to the backlog.
- Regions for automation. Automation points stay on the track, outside regions, as lanes under it.
- Changing the file layout of audio regions.

## Anti-goals

- **A drag that silently does nothing.** The bugs B-003 and B-017 (the arrangement won't select or drag) are fixed first. Without that fix, regions add nothing. Every refused gesture says why in the status line.
- **Playback that changes when a song is opened.** Migration must not change what plays.
- **A drag that moves automation.** Today a MIDI block drag moves automation points too. After this change, moving a region moves only its own events.

## Approaches considered

- **A — Stored MIDI regions.** The owner picked this. They behave like audio regions.
- **B — Better computed blocks.** Cheaper, but the edges still move with the notes and neighbouring blocks merge. Rejected, because the owner's complaint is the computed-block feel.
- **C — Every region a Reference.** Move and loop already exist, but every region becomes a sequence in the sequence list, and editing means opening that sequence. Rejected as clunky.

**How A is stored (controller's call, from recon §1).** A region is a new event kind `EventBody::MidiRegion` in the take, with absolute ticks. Each MIDI event gains an optional `region: Option<EventId>`, naming the region that owns it. Notes stay flat in the take, with absolute ticks.
- Why this way: the event index, selection, every `EventCmd`, Modify, undo, the approval diff and all editors keep working, because they read flat events.
- The alternative was nesting events inside the region. That would rewrite about 40 readers and the event index, and add 8–10 tasks.

## The design

### The region

- **`EventBody::MidiRegion`:**
  - `length: Tick` (≥ 1)
  - `name: Option<String>`, with the same rules as an audio region's name
  - `loop_count: LoopCount`, reusing References' type, default 1
  - The region's start is the event's `tick`, and its mute is the event's `mute`.
- **Ownership.** `Event.region: Option<EventId>`.
  - It is set on every MIDI event (`is_midi()`, plus Text).
  - It is never set on Automation, AudioRegion, Reference or MidiRegion events.
  - The owner must be a MidiRegion in the same take. This is checked when a command runs, not in file validation, so tests that build loose notes still load.
- **Loose MIDI events** (owner `None`), which only come from old files or test fixtures, play as today. Any command that inserts MIDI wraps loose events into a region (next section).
- **Overlapping regions on one track are allowed.** Both play, as with audio regions.

### Playback (`flatten`)

- **Window.** A region plays its owned events whose raw tick (before play quantize and play shift) is in `[start, start + length)`.
- **Hidden events.** Events outside the window stay owned but are silent. That's how trimming hides events without deleting them. When an edge moves out again (a trim, an edited note that grows the region, Join), the events it hid are removed and the notes it cut keep the length they were heard with, so nothing comes back (owner, 2026-12-30). The events being edited grow with the region. One undo restores everything. The status line says once how many hidden notes a growth removed.
- **What you hear is the note.** Every edit takes a cut note at the length it is heard with, and the rows the editors read hold that length. Hidden notes are flagged there, drawn faint and not grabbed; an edit that names them leaves them alone, and one that names nothing else is refused with "These notes are hidden by the region's edge." Delete still deletes them. Events carried along with their region keep their stored lengths.
- **Cut notes.** A note still sounding at the region's end is cut there.
- **Muted regions** play nothing.
- **Looped regions.** A `loop_count` of n > 1, or infinite, repeats the window n times. Infinite repeats run until the next region on the track starts, or until the lane or sequence end. Each pass is offset by `length`.
- **Lane loop and lane length** apply after region rules, as they do today.
- **Exports.** SMF and Clip export go through `flatten`, so they export what plays.

### Gestures and commands

All of these are new `RegionCmd` variants, unless they extend `AudioCmd`. Each is one undo step.

| Action | MIDI | Audio |
|---|---|---|
| Move (Arrow drag), and move to another track | The region and all its owned events move, hidden ones included. Automation stays. | as today (`EventCmd::Move`) |
| Copy (⌥-drag) | A new region with copies of its owned events | as today |
| Trim the left or right edge (Arrow on the edge, 6 px) | Changes `tick` and `length`. Events stay where they are; an edge moved out brings back none it hid. Snapped when Snap is on. | `AudioCmd::Trim` (already in the model) |
| Split (Split tool click, or Split at Playhead) | See *Split* below | `AudioCmd::Split` |
| Join (Edit ▸ Join) | See *Join* below | Refused for audio in this slice ("Join works on MIDI regions"); backlog |
| Rename | Inspector and region menu | as today |
| Mute | Region menu ▸ Mute, and the Co-Producer `region.mute` | Same (`Event.mute`) |
| Loop | Region menu ▸ Loop ▸ Off / 2–16 / Until next region | Not in this slice |
| Delete | The region and all its owned events | as today |

#### Split

- **Split tool click.** It splits the clicked region at the pointer's tick, snapped when Snap is on.
  - If regions are selected and the clicked one is among them, it splits all of them at that tick.
  - ⌥-click splits the region into equal pieces of length (click tick − region start).
- **Split at Playhead.** It splits the selected regions, or every region under the playhead on visible tracks if none is selected.
- **MIDI split at tick t:**
  - Events with a raw tick before t stay in the left region, and those at or after t move to the right region.
  - A note that starts before t and ends after t is shortened to end at t. No note is created on the right.
  - The new right region gets a new id, the same name, the same mute, and a loop count of 1.
- **A split point outside the region's open interval does nothing** (start < t < end). The status line says "Nothing to split here".
- **A looped region is refused:** "Unloop the region to split it".

#### Join

- Two or more selected regions on one track and take join into one region.
  - It spans from the earliest start to the latest end, and is named after the first.
  - All their owned events move to it.
  - Regions in between are included only if selected.
- **Refused cases:**
  - If any region is looped: "Unloop the regions to join them"
  - If the regions are on different tracks: "Join regions on one track"

#### Creating and editing notes

- **Drawing in the piano roll, drum grid or list editor:**
  - A note drawn inside a region's window on that track belongs to that region. If several regions overlap there, it goes to the one that starts latest.
  - A note drawn where there is no region gets a new region spanning the whole bars the note covers, snapped to bar lines.
- **Moving notes in an editor:**
  - A moved note keeps its region if its new start is still inside that region's window.
  - If the new start is inside another region on the same track, it moves to that region.
  - Otherwise its region grows to cover it, to the next bar line, unless growing would overlap another region. In that case it gets a new region as for drawing.
- **The arrangement Pencil on empty space** creates an empty one-bar region at the snapped bar.
- **Double-clicking a region** opens the current detail editor scoped to that region. The scope replaces `EditorTarget::Block{start,end}` with the region's window.

#### Rulings on ownership, selection and join (controller's calls after the builder check)
- **One ownership rule for every tick change.** A shared core-model helper re-homes moved events, using the "moving notes" rule above. Every command that changes an event's tick calls it: `EventCmd::Move`/`Duplicate`/`Insert`, Modify (quantize, humanize, legato, etc.), Co-Producer MIDI edits and the editors. A note moved earlier than its region's start grows the region's start (to the bar line), as with the end. Nothing goes silent by being nudged.
- **Selection.** Clicking a region selects the region event. Modify, transpose and velocity act on its owned, audible events. Delete removes the region and all its owned events, hidden ones too. ⌘A in the arrangement selects every region. In an editor, ⌘A selects every event in the scope.
- **Join and hidden events.** Joining changes nothing that is heard: events a trim hid inside the joined span are removed, and cut notes keep the cut (owner, 2026-12-30). The status line says how many notes were removed. One undo restores them.

### Recording

- At Stop, recorded MIDI on each lane goes into a region per kept pass, through `passes::plan` and `record::apply`. The region spans the recorded range rounded out to bar lines.
- **Merge (overdub).** If the pass window overlaps an existing region on that take, the recorded events join that region, which grows to cover them. If the window overlaps several regions, they go to the one that starts latest, which grows. A muted or looped region never takes them. Growing must not change what already plays: a region does not grow if that would uncover events it hides, lengthen a note its end cuts, or make a loop until the next region stop elsewhere. Such a region still takes a recording that lies wholly inside it, without growing. Otherwise only a region made after it may take the recording (so further passes join the region the first one made, and no notes go into an older region below); if none can, the recording gets a new region.
- **Replace.** The cleared range trims or splits the regions in it, then the new region goes in.
- **Passes as takes.** Each new take gets one region.
- Step entry and Co-Producer `midi.write_notes` follow the "drawing" rule.

### Old songs (migration)

- **Format version.** 16. The MIDI effects slice's first part (Tasks 1–5 and 9: playback chains and the Euclidean effect) merges first with v15. Its Print tasks follow after this slice.
- **Grouping.** The migration groups each take's loose MIDI events into regions using the default block rule: a new region after 4 beats of silence.
  - The arrangement's saved block rule lives in `ui.json` and can't be read by a project migration, so it isn't used.
  - The grouping logic moves from `core-ffi/src/blocks.rs` into core-model, so the migration and anything else use one copy.
- **Region spans.** Each region runs from its first event's tick to the end of its last event. This is the computed block's extent, not rounded, so playback is identical.
- **Region names** are the track's name.
- **Must not change:** `fixtures/demo.offline.txt`.

### The arrangement

- **Each region is a box.** Every MIDI and audio region is drawn as its own box: MIDI with mini notes, as blocks are today, and audio as today.
- **References** stay as their own boxes.
- **Loose events** (old fixtures only) still show as computed blocks.
- **Block rule setting:** View ▸ Block Rule now only affects loose events, and is hidden once a song has none. That's the controller's call. The alternative was removing it, but it is still needed for unmigrated content.
- **A looped region** shows its repeats as lighter copies after it.
- **Edge trimming.** The pointer shows a trim cursor over the 6 px edge zones, for MIDI and audio regions. Audio's fade handles keep their corners. The edge zone is the side below the corner handle area.
- **Region menu** (right-click): Open in Piano Roll / List / Drum Editor, Rename…, Mute, Loop ▸, Split at Playhead, Join (enabled with ≥ 2 selected), Make Reference, Takes ▸, Delete.

### The Split tool

- **`Tool::Split`** comes fourth. Its title is "Split" and its key is the next free tool key.
- **Icon:** a blade (razor or saw). The owner's glyph artwork is theirs. Until a blade glyph exists, the button uses a plain built-in icon and the title "Split". The design session has drawn it: role key `tool.split`, standard icon `razor`, label "Split tool" (symbiotic-design 0.2.5, awaiting the owner's approval). Wire the role with the placeholder; switch when 0.2.5 is tagged.
- **Pointer:** with the Split tool over a region, a vertical line marks where it would cut.
- **In the piano roll and other editors,** the Split tool isn't offered. The editors' tool pickers keep their three tools.

### Co-Producer (coverage rule)

- **Widen these existing commands to MIDI regions:** `region.rename`, `region.move`, `region.trim`, `region.split`, `region.delete` (registry.rs:4793–4830).
- **Add:** `region.join`, `region.mute`, `region.loop`, and `region.create` (an empty MIDI region on a track at a bar).
- **Read-back:** each MIDI region with its id, name, start, length, mute, loop count and number of events.
- **Ask rules** are the base rule: free on Co-Producer's own tracks, ask on the composer's.
- **Notes written by Co-Producer** follow the drawing rule.

### Other paths that must create regions

- MIDI file import, `midi_in::apply`: one region per imported track per silence-separated group (the same 4-beat rule).
- DAWproject import: one region per note clip. DAWproject export: one note clip per region, replacing the `ClipRule` grouping.
- Stems import's MIDI parts.
- Drum Split Row to Own Track: the moved notes keep region boundaries. A matching region is created on the new track.
- `ReferenceCmd::FromSelection` / `FromRange` move a region's events into the new sequence, wrapped in a region there. `Flatten` creates a region for the flattened events.
- The approval diff counts regions: "2 regions, 14 notes".

### What's left to the builder

- The exact `RegionCmd` shape: one enum, or variants added to `EventCmd`.
- How `flatten` finds the owner (a per-take map is fine).
- The region box colours, using existing theme tokens.
- The next free key for the Split tool.

## Manual checks

New rows go after the MIDI effects slice's rows: M81 onward, L74 onward and W49 onward. The plan names them.

## Order

1. Fix B-003 (the arrangement won't select or drag a MIDI block; B-017 is already fixed in PR #45). The controller does it by hand with the running app, in parallel with the model tasks. The GPUI tasks build on that fix.
2. Model and migration.
3. Playback.
4. Commands.
5. Recording and import.
6. App and GPUI.
7. Co-Producer.
8. Docs.

The MIDI effects slice's Print tasks wait until this merges, so Print makes a region.
