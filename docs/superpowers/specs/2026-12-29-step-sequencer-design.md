# Step sequencer: design

29 December 2026. For VizDAW. Approved by the owner on 30 December 2026 with every recommended decision. Nothing is built yet.
Mockup: `docs/mockups/step-sequencer.html` (clickable, makes sound). **(owner)** marks what the owner decided; the rest is a proposal.

## 1. What it is and why

A fast way to build a beat from steps. You click hits into rows, and each row can have its own length, so rhythms drift against each other and meet again.

A **pattern** is a region on a track. The **Step Editor** is where you change it. The pattern stays live: change a step, and every bar it plays changes.

The Drum Grid already paints hits on a grid. It cannot give a row its own length or step size, roll a hit, or change a beat once and hear it in every bar.

**Goals**

- A basic beat with no setup: make a pattern, click, press Play.
- 6 against 4 is easy to make and easy to see.
- What you hear is what is bounced and exported.
- Every action has a bindable command and a Co-Producer command. All six themes, with cues from EG13. **(owner)**

**First release:** drum-style rows only. Melodic rows come in the release after. **(owner)**

## 2. What you see

- **Header:** the pattern's name, and "Rows meet every 3 bars".
- **Overview:** the pattern's real hits over its whole length. Arrows mark where all rows start together. Click a bar to show it.
- **Rows:** mute, name, note number, number of steps, step size. Under the name, the row's length in words: "3 beats", "6 in a bar".
- **Steps:** drawn to scale in time, so a quarter triplet is wider than a sixteenth. The fill's height is the velocity. A step with three repeats shows three bars.
- **Later passes:** after a row's end, its steps appear again with dashed outlines. Click one and the original changes.
- **Lower lane:** velocity or repeats for the selected row.
- **Bottom bar:** swing, even spreading, add a row, Convert to Notes.

One playhead crosses all rows, because all rows share the same time. State is never shown by colour alone. The editor opens in the bottom pane or its own window. Play is the normal transport; the mockup's button is only for trying it.

## 3. How you play and edit it

### Steps

- Click turns a step on or off. Drag paints or erases, as in the Drum Grid.
- **Velocity:** drag in the lower lane. A new hit starts at 100.
- **Repeats:** 1 to 8 even hits inside one step, for rolls.
- **Hit length** is set per row, not per step. Length per step comes with melodic rows, where it matters.

### Rows

- A new pattern copies the track's drum rows: name, note and destination. The pattern keeps its own copy, so it can move to another track.
- Rows can be added, renamed, moved, muted and removed. Up to 32 rows.
- **Spread** places a number of hits as evenly as possible (Euclidean). **Turn** moves the row one step later.

### 6 against 4

A row has 1 to 64 steps and a step size from 1/4 to 1/32, with triplets. That gives both kinds:

| You want | Set | What happens |
|---|---|---|
| 6 beats against 4 | 6 steps of 1/4 | The row drifts and meets the bar every 3 bars |
| 6 even hits in the time of 4 | 6 steps of 1/4T | The row fills one 4/4 bar exactly |

Drag a row's end, or use − and +.

### Swing

One setting per pattern, 50 (straight) to 75. It delays every second sixteenth, counted in time and not by row step, so uneven rows still swing together. Triplet rows do not swing.

The track's play quantize is ignored for patterns. It would pull triplets and repeats back onto its grid. The track's nudge still applies.

### Chance

Left out of the first release. Uneven rows already give variation. Chance needs fixed dice so a bounce matches what you heard, a way to roll again, and rules for loops and exports. It fits better with melodic rows and the backlog's aleatoric idea.

## 4. How it lives in the song

| | Good | Bad |
|---|---|---|
| **A. A new kind of MIDI region (recommended)** | Moves, copies, loops, names and mutes like any region. One change feeds playback, bounce and export. | Editors that read stored notes must learn to show a pattern |
| B. Ordinary notes, with a smarter Drum Grid | Least work. Nothing new in the song. | A row's length is forgotten once written. Changing one step means changing it in every bar. |
| C. A MIDI effect that plays steps | Works live on any track | Not visible in the arrangement. Always on, unless automated. |

**A**, because uneven rows must stay live to be useful, and it reuses what regions already do.

Rules:

- **The region's length decides.** Rows go round until the region ends. Drag its right edge out for more, with the rows still drifting.
- **Looping the region restarts the rows** on each pass. For a longer drift, stretch it instead.
- **Trim and split keep the groove in place.** After a split, the two halves are separate patterns.
- **Join** with a pattern is refused, with an offer to convert first.
- **Convert to Notes** makes an ordinary region, in one undo step.
- **Make Pattern from Notes** goes the other way. It says how many hits had to move onto a step.
- To change one pattern in many places at once, put it in a sequence and use references, as today.

## 5. With the rest of VizDAW

**Drum Grid.** It stays the editor for real notes: played drums, fills, loose timing. It and the Piano Roll show a pattern's hits dimmed; double-click opens the Step Editor. Drawing into a pattern there is refused, with an offer to convert.

**Recording.** Overdub never writes into a pattern: your playing gets its own region, as over a looped region today. Replace cuts the pattern where you recorded, as it does any region, and the rest plays on in place. Undo restores it.

**Undo.** Each click, drag or setting is one step.

**Exports.** MIDI, DAWproject, bounce and stems get the notes as played. DAWproject and MIDI exports add a line: "Patterns became notes". A pattern does not come back on import.

**Song format.** One new version. Songs without a pattern sound the same.

## 6. Controllers and keys

- **Keys:** arrows move, Return toggles, and velocity and repeats have up and down commands. All can be changed in Settings › Keys.
- **Step entry** (the existing mode): play a pad or key, and the row with that note gets a hit at the cursor, with your velocity. Pads hit together land together. Then the cursor moves on. Rest skips a step.
- **Pads as step buttons:** MIDI Learn can only learn commands that need no extra information. So there are 16 plain commands, Step 1 to Step 16: learned to 16 pads, each toggles that step of the selected row, in the bar shown.
- **Not yet:** tapping hits into a playing pattern, and pads that light up. Lit pads are a backlog row of their own.

## 7. Commands and Co-Producer

`step.*` already belongs to step entry, so these are `pattern.*`.

| You do | Bindable command | Co-Producer |
|---|---|---|
| Make a pattern | `pattern.create` | same, with track, place and length |
| Open the editor | `editors.step_editor` | same |
| Toggle, paint | `pattern.toggle_step`, `pattern.step_1` … `step_16` | `pattern.set_steps`: a whole row at once |
| Velocity, repeats | `pattern.velocity_up` / `_down`, `pattern.repeats_up` / `_down` | `pattern.set_steps` |
| Row length, step size | `pattern.longer`, `pattern.shorter`, `pattern.next_size` | `pattern.set_row` |
| Name, note, hit length, mute | `pattern.rename_row`, `pattern.change_note`, `pattern.hit_length`, `pattern.mute_row` | `pattern.set_row` |
| Add, remove, move a row | `pattern.add_row`, `pattern.remove_row`, `pattern.row_up`, `pattern.row_down` | same, with the row named |
| Select a row or step | `pattern.next_row`, `pattern.previous_row`, `pattern.next_step`, `pattern.previous_step` | `pattern.select` |
| Spread, turn | `pattern.spread`, `pattern.fewer_hits`, `pattern.more_hits`, `pattern.turn` | same, with numbers |
| Swing | `pattern.swing_up`, `pattern.swing_down` | `pattern.set_swing` |
| Convert either way | `pattern.to_notes`, `pattern.from_notes` | same |

Co-Producer can also read a pattern with `pattern.get`. It asks before changing your tracks, as now. The MIDI menu gets Step Editor under Drum Grid, and a Pattern submenu beside Drum.

## 8. Not in the first release

Melodic **(owner)** and controller rows, chance, length per step, ties, other directions, tapping in live, lit pads, audio slices. No score view at all **(owner)**.

## 9. Risks

- **Two drum editors.** The largest risk. One rule: notes in the Drum Grid, patterns in the Step Editor.
- **Code that expects every note to be stored.** Two places are known: the DAWproject export, and playback's lookup of a note's own destination. Search for others first.
- **Many notes.** Long regions with fast rows and repeats add up. Set a limit per region, with a clear message.
- **The looper is being built now** and has taken song format 18. This takes the next free number.

## 10. Size

| # | Part | Needs | Size |
|---|---|---|---|
| 1 | Pattern in the song: format, playback, trim, split, recording rules | – | L |
| 2 | Commands, Co-Producer, convert both ways | 1 | M |
| 3 | Step Editor: rows, steps, velocity, repeats, overview | 2 | L |
| 4 | Keys, step entry, step buttons for pads | 3 | M |
| 5 | Drum Grid, Piano Roll and arrangement show patterns | 1 | M |
| 6 | Exports, limits, manual, hand checks | 1 | M |

Two large parts, against the looper's three. 5 and 6 can run beside 2 and 3. Users get it only when all six are in.

## 11. Decisions for the owner

1. **Is a pattern its own kind of region that stays live?** Recommended: yes, with Convert to Notes when you want it.
2. **Do rows start again on each loop of the region?** Recommended: yes. Stretch the region for a longer drift.
3. **Does chance wait for the melodic release?** Recommended: yes.
4. **Are step entry and 16 step buttons enough for pads at first?** Recommended: yes. Tapping into a playing pattern comes next.
5. **Are the names "Pattern" and "Step Editor" right?** Recommended: yes. "Step sequencer" is easy to mix up with Step Entry and with our Sequences.

## Appendix: checked in the code

Read on 29 December in `vizdaw-looper`, under `crates/`.

- Drum rows, regions: `core-model/src/lane.rs`, `event.rs`
- Playback, play quantize, nudge: `core-model/src/query/flatten.rs`
- Recording over regions: `core-model/src/command/record.rs`
- Even spreading (32 steps at most today): `core-model/src/input_fx.rs`
- Song format 18: `core-model/src/file.rs`
- Destination lookup: `core-engine/src/schedule/compile.rs`
- DAWproject: `core-io/src/dawproject/export_timeline.rs`
- MIDI Learn: `core-ffi/src/surfaces.rs` (`bindable`)
- Step entry: `vizdaw-app/src/step_entry.rs`
- Menu, commands: `vizdaw-gpui/src/menus.rs`, `core-control/src/registry.rs`
- Themes: `vizdaw-app/assets/symbiotic-tokens.json`
