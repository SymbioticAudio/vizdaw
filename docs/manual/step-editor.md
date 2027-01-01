---
title: The Step Editor
topic: step-editor
commands: [editors.step_editor, editors.step_editor_window, pattern.get, pattern.create, pattern.set_steps, pattern.set_row, pattern.add_row, pattern.remove_row, pattern.row_up, pattern.row_down, pattern.spread, pattern.turn, pattern.set_swing, pattern.to_notes, pattern.from_notes, pattern.select, pattern.next_row, pattern.previous_row, pattern.next_step, pattern.previous_step, pattern.next_bar, pattern.previous_bar, pattern.show_repeats, pattern.toggle_step, pattern.velocity_up, pattern.velocity_down, pattern.repeats_up, pattern.repeats_down, pattern.longer, pattern.shorter, pattern.next_size, pattern.rename_row, pattern.change_note, pattern.hit_length, pattern.mute_row, pattern.fewer_hits, pattern.more_hits, pattern.swing_up, pattern.swing_down, pattern.step_1, pattern.step_2, pattern.step_3, pattern.step_4, pattern.step_5, pattern.step_6, pattern.step_7, pattern.step_8, pattern.step_9, pattern.step_10, pattern.step_11, pattern.step_12, pattern.step_13, pattern.step_14, pattern.step_15, pattern.step_16]
---

# The Step Editor

## What a pattern is

A pattern is a MIDI region that plays rows of steps instead of notes.
Each row plays one note, such as a kick or a snare. Its steps are on or off, and each step that is on has a velocity. The rows can have different numbers of steps, so they drift apart and meet again.
A pattern plays for as long as its region does. Move, trim, split, loop, mute, rename and copy it as any other [MIDI region](midi-regions.md). Its steps are not cut by a trim: make the pattern longer again and they come back, where a region's trimmed notes do not.

## Step Editor or Drum Grid

- Use the **Step Editor** to build a beat from steps: rows of different lengths, hits spread evenly, swing for the whole beat, and a beat that goes on by itself for as long as the region is.
- Use the [Drum Grid](drum-grid.md) for hits that are notes: what you recorded, hits off the grid, or a part where each bar is different.

A pattern can become notes at any time, and notes can become a pattern, so you can start in either.

## Your first beat

1. Add an instrument track with a drum sound, select it, and put the playhead where the beat starts.
2. Choose **MIDI ▸ Pattern ▸ Create Pattern**. The Step Editor opens with four bars of kick, snare and hi-hat.
3. Click steps to turn them on: the kick on 1, 5, 9 and 13, the snare on 5 and 13, and drag across the hi-hat's row.
4. Press Space to hear it. You can change steps while it plays.

With a time range selected on the track, the pattern is as long as the range.

## Make a pattern

[[cmd:pattern.create]] puts an empty pattern on the selected MIDI or instrument track. In a Step Editor that offers a pattern, it uses that editor's track. Its rows are the track's drum rows, or kick, snare and hi-hat, with 16 steps each.
[[cmd:pattern.from_notes]] turns a MIDI region into a pattern. Every hit goes to the nearest step, and VizDAW says what had to change, such as "3 hits moved onto steps". A region with controllers, pitch bends or muted notes cannot become a pattern. From a trimmed region it takes what you hear: notes the trim hid are removed, and the status line says how many.

## Open the editor

Double-click a pattern to open it in the Step Editor.
- [[cmd:editors.step_editor]] shows the Step Editor in the bottom pane: the selected pattern, or one on the selected track: the one already open, else the one at the playhead. On a track without one it keeps the pattern that is open, else it offers to create one.
- [[cmd:editors.step_editor_window]] opens it in a window of its own.

The editor shows one bar of the pattern at a time, and the whole region small above it. It says when all rows start together again, such as "Rows meet every 3 bars". When a row starts over inside the region, its steps come again. They are the same steps, so a change to one changes it in every pass.
What you select and the bar you look at are not part of the song, and undo leaves them alone. When the pattern moves to another track, the editor stays with it. When the pattern is deleted, the editor closes.

## Locked and hidden tracks

On a track locked with [[cmd:track.lock]] the editor opens and you can select in it, but no step, row or swing changes, from pads and step entry too. The status line says "Beat is locked. Nothing was changed.", with the track's name.
If you hide the track with [[cmd:track.hide]], an editor that shows its pattern stays open and still edits it.

## Select a step

The pattern commands act on the row and step selected in the Step Editor you used last.
- [[cmd:pattern.next_step]] and [[cmd:pattern.previous_step]] move along the row, and go round at its ends.
- [[cmd:pattern.next_row]] and [[cmd:pattern.previous_row]] move between rows.
- [[cmd:pattern.next_bar]] and [[cmd:pattern.previous_bar]] show another bar.
- [[cmd:pattern.select]] selects a row and step by number.

## Keys

These keys work while the Step Editor has the keyboard. Click in it to give it the keyboard.

- ← and → select the step before and the next one. ↑ and ↓ select the row above and below.
- Return turns the selected step on or off.
- ⇧↑ and ⇧↓ make it louder and softer.
- ⇧→ and ⇧← give it one more repeat and one less.

Hold a key to go on; Return acts once per press. Everywhere else, and in a menu, a dialog or a text field, these keys do what they always do. Space still plays. While [step entry](step-entry.md) is on, its keys come first.
Settings ▸ Keys has all of them under Pattern, marked **Step Editor**. A key can be used once in the Step Editor, once in step entry and once everywhere else.

Cut, Copy and Duplicate do nothing while the Step Editor has the keyboard. To copy the whole region, click it in the arrangement first.

## Change the selected step

- [[cmd:pattern.toggle_step]] turns it on or off. Shift-click a step to turn it on, and again to give it one more repeat.
- [[cmd:pattern.velocity_up]] and [[cmd:pattern.velocity_down]] change its velocity by 5.
- [[cmd:pattern.repeats_up]] and [[cmd:pattern.repeats_down]] change how many even hits it plays, from 1 to 8.
- [[cmd:pattern.show_repeats]] shows the row's repeats under the steps instead of its velocity.

## Change the selected row

- [[cmd:pattern.longer]] and [[cmd:pattern.shorter]] add a step at its end or take one away. The rest of the row stays. When hits go, VizDAW says how many.
- You can also drag the end of a row, but not in a pattern that was split or trimmed at its start. There a longer or shorter row, or another step size, can make the row begin with another step, and VizDAW says which.
- [[cmd:pattern.next_size]] gives it the next step size, from 1/4 to 1/32T.
- [[cmd:pattern.rename_row]], [[cmd:pattern.change_note]] and [[cmd:pattern.hit_length]] ask for its name, its note, and how long its hits are in percent of a step.
- [[cmd:pattern.mute_row]] mutes it, or lets it play again.

## 6 against 4

There are two ways, and they sound different. Use − and + beside a row's steps, or drag the row's end, and set its step size from the list. In 4/4:

- **The row drifts:** give one row 4 steps of 1/4 and another 6 steps of 1/4. Both step at the same speed, but the second needs six beats to come round, so it starts at another place in each bar. The editor says "Rows meet every 3 bars".
- **The row fits the bar:** give one row 4 steps of 1/4 and another 6 steps of 1/4T. Six even hits play in the time of four, and both rows start together at every bar.

## Swing

Swing delays every second sixteenth of the whole pattern. 50 is straight, 67 a triplet feel, 75 the most. It counts sixteenths in time, not a row's steps, so rows of different lengths swing together. Rows with triplet steps do not swing.
[[cmd:pattern.swing_up]] and [[cmd:pattern.swing_down]] change it by one, and [[cmd:pattern.set_swing]] sets it. The track's play quantize leaves patterns alone.

## Longer: stretch or loop

- **Stretch** the region by dragging its right edge in the arrangement. The rows go round on and on, so rows of different lengths keep drifting.
- **Loop** the region with **Loop ▸** in its menu. Every pass starts all rows again from the beginning.

A new region on the track ends a loop that runs until the next region.

## Play steps from pads

Sixteen commands turn the steps of the bar shown on and off in the selected row, so pads can work as step buttons:
- [[cmd:pattern.step_1]]
- [[cmd:pattern.step_2]]
- [[cmd:pattern.step_3]]
- [[cmd:pattern.step_4]]
- [[cmd:pattern.step_5]]
- [[cmd:pattern.step_6]]
- [[cmd:pattern.step_7]]
- [[cmd:pattern.step_8]]
- [[cmd:pattern.step_9]]
- [[cmd:pattern.step_10]]
- [[cmd:pattern.step_11]]
- [[cmd:pattern.step_12]]
- [[cmd:pattern.step_13]]
- [[cmd:pattern.step_14]]
- [[cmd:pattern.step_15]]
- [[cmd:pattern.step_16]]

Give each pad its command with **Learn MIDI** in Settings ▸ Keys. A learned pad is a button only: it plays no note.
Step 1 is the first step that starts in the bar shown. When the row has fewer steps there, nothing changes and VizDAW says so, such as "Kick has only 4 steps in this bar".
To play hits into the rows instead, use [step entry](step-entry.md#enter-hits-in-a-pattern).

## Steps

[[cmd:pattern.set_steps]] gives a row all its steps at once, as text with one entry for each step:
- `.` is off.
- `100` is a hit with that velocity, from 1 to 127.
- `100x3` is three even hits inside the step. A step takes up to 8.

So `100 . . . 80x2 . . .` is a row of eight steps with a strong hit on the first and two softer ones on the fifth.
- [[cmd:pattern.spread]] places a number of hits as evenly as they go. A step that stays on keeps its velocity. [[cmd:pattern.fewer_hits]] and [[cmd:pattern.more_hits]] choose how many for the selected row.
- [[cmd:pattern.turn]] moves the steps earlier or later. What leaves one end comes in at the other.

## Rows

- [[cmd:pattern.add_row]] adds an empty row, with the next free drum note if you give none. A pattern has at most 32 rows.
- [[cmd:pattern.set_row]] changes several things of a row at once: its name, its note, how many steps it has (1 to 64), how long each step is (1/4 to 1/32, and their triplets), how long its hits are, and its mute. Two rows cannot play the same note on the same destination.
- [[cmd:pattern.row_up]] and [[cmd:pattern.row_down]] move a row.
- [[cmd:pattern.remove_row]] removes a row and its hits. The last row stays.

## Read a pattern

[[cmd:pattern.get]] shows a pattern's rows and steps, and after how many beats all rows start together again.

## Convert to notes

[[cmd:pattern.to_notes]] makes the pattern an ordinary region with the notes it plays, so you can edit each one. If the track has a play quantize, which leaves patterns alone, VizDAW says that it now moves these notes.
Commands that change notes, such as transpose and velocity, leave patterns as they are, and VizDAW says so.

[[cmd:pattern.from_notes]] goes the other way.
Files for other programs get notes too: see [Import and Export](import-and-export.md#patterns-in-exported-files).

## Notes over a pattern

A pattern holds no notes of its own, so a note that comes to the same place is not put into it.
- Drawing, painting, inserting or dragging a note into a pattern is refused, and the status line offers **Convert to Notes**.
- Paste, Nudge, Repeat and Quantize can put a note there. It gets an ordinary region over the pattern, and both play.
- Recording over a pattern gives the new notes a region of their own; Replace takes the pattern out of the recorded range.
- [Step entry](step-entry.md#enter-hits-in-a-pattern) turns steps on in the pattern.

## Patterns and Co-Producer

[Co-Producer](co-producer.md) reads and edits patterns with these commands. It shows you every change to your patterns first, with what a conversion has to move, and it asks before it puts a new pattern on a track of yours: a new region ends a loop that runs until the next region.
Asked to change notes where there is only a pattern, it is told to use the pattern commands. Where there are notes too, the notes change, and it is told that the pattern did not.

## What is not there yet

- Rows with a pitch for each step, for bass lines and melodies.
- A length for each step. Hit Length is for the whole row.
- Chance: steps that play only some of the time.
- Tapping hits into a pattern while it plays. Use step entry, or record notes and make a pattern of them.
- Pads that light up with the steps.
- Copying steps from one row to another.
