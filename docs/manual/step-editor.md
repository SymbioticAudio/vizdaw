---
title: The Step Editor
topic: step-editor
commands: [pattern.get, pattern.create, pattern.set_steps, pattern.set_row, pattern.add_row, pattern.remove_row, pattern.row_up, pattern.row_down, pattern.spread, pattern.turn, pattern.set_swing, pattern.to_notes, pattern.from_notes]
---

# The Step Editor

## What a pattern is

A pattern is a MIDI region that plays rows of steps instead of notes.
Each row plays one note, such as a kick or a snare. Its steps are on or off, and each step that is on has a velocity. The rows can have different numbers of steps, so they drift apart and meet again.
A pattern plays for as long as its region does. Move, trim, split, loop, mute, rename and copy it as any other [MIDI region](midi-regions.md).

## Make a pattern

[[cmd:pattern.create]] puts an empty pattern on a MIDI or instrument track. Its rows are the track's drum rows, or kick, snare and hi-hat, with 16 steps each.
[[cmd:pattern.from_notes]] turns a MIDI region into a pattern. Every hit goes to the nearest step, and VizDAW says what had to change, such as "3 hits moved onto steps". A region with controllers, pitch bends or muted notes cannot become a pattern.

## Steps

[[cmd:pattern.set_steps]] gives a row all its steps at once, as text with one entry for each step:
- `.` is off.
- `100` is a hit with that velocity, from 1 to 127.
- `100x3` is three even hits inside the step. A step takes up to 8.

So `100 . . . 80x2 . . .` is a row of eight steps with a strong hit on the first and two softer ones on the fifth.
- [[cmd:pattern.spread]] places a number of hits as evenly as they go. A step that stays on keeps its velocity.
- [[cmd:pattern.turn]] moves the steps earlier or later. What leaves one end comes in at the other.

## Rows

- [[cmd:pattern.add_row]] adds an empty row, with the next free drum note if you give none. A pattern has at most 32 rows.
- [[cmd:pattern.set_row]] changes a row's name, its note, how many steps it has (1 to 64), how long each step is (1/4 to 1/32, and their triplets), how long its hits are, and its mute. Two rows cannot play the same note on the same destination.
- [[cmd:pattern.row_up]] and [[cmd:pattern.row_down]] move a row.
- [[cmd:pattern.remove_row]] removes a row and its hits. The last row stays.

[[cmd:pattern.set_swing]] sets how late the off-beat sixteenths of the whole pattern play: 50 is straight, 67 a triplet feel, 75 the most.

## Read a pattern

[[cmd:pattern.get]] shows a pattern's rows and steps, and after how many beats all rows start together again.

## Convert to notes

[[cmd:pattern.to_notes]] makes the pattern an ordinary region with the notes it plays, so you can edit each one. If the track has a play quantize, which leaves patterns alone, VizDAW says that it now moves these notes.
Commands that change notes, such as transpose and velocity, leave patterns as they are, and VizDAW says so.

## Patterns and Co-Producer

[Co-Producer](co-producer.md) reads and edits patterns with these commands. It shows you every change to your patterns first, with what a conversion has to move, and it asks before it puts a new pattern on a track of yours: a new region ends a loop that runs until the next region.
Asked to change notes where there is only a pattern, it is told to use the pattern commands. Where there are notes too, the notes change, and it is told that the pattern did not.
