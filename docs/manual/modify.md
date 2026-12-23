---
title: Modify
topic: modify
commands: [modify.select_by_rule, modify.transpose, modify.quantize, modify.change, modify.move, modify.again, modify.template, modify.exact_mode, modify.quantize_notes, modify.transpose_notes, modify.velocity_notes, modify.move_notes, modify.length_notes, modify.humanize_notes, modify.thin_notes]
---

# Modify

## What Modify does

The Modify menu edits many events at once by rule: select the notes you want, then transpose, quantize, change or move them in one step.
You can open it from the menu bar, from the **Modify ▾** button in the Piano Roll, List, Strip Chart and Drum Grid, or with a right-click in those editors. It is the same menu everywhere.
Every Modify task opens the Select and Modify panel, a small window for the front song. Each Apply is one undo step.

## Open the panel

Each Modify menu item opens the panel on its task:
- [[cmd:modify.select_by_rule]] selects events that match conditions.
- [[cmd:modify.transpose]] changes pitch.
- [[cmd:modify.quantize]] moves events toward a grid.
- [[cmd:modify.change]] changes values such as velocity or length.
- [[cmd:modify.move]] moves events in time.

The panel's Task picker switches between them. While the panel is in front, Return is Apply, and the song's menu keys still work.

The menu also has **Thin Automation ▸**, which works at once, without the panel; see [Automation](automation.md).

## The Select half

The Select half finds events by conditions, inside the tracks and time range you selected.
- Choose what the matches do to the selection, and whether **all** or **any** of the conditions must hold.
- Add a condition from **Add Condition**: Position, Kind, Pitch, Velocity, Release Velocity, Length, Value, Controller, Destination, Metric Position (such as every off-beat), Every Nth, Inside a Note, or Automation Target.
- Each condition tests "is", "is not", "inside" or "outside" a value or range.

Select the tracks to search first: drag in a ruler, or select a block.

## The Modify half

The Modify half says what to do to the matching or selected events.
- **Operations:** Transpose, Transpose in Scale, Snap to Scale, Invert, Note Map, Quantize, Change Values, Move, Scale Time, Trim Start, Set Destination, Substitute, Thin Out, Thicken, Delete, and Strip Chart Line.
- **In Place or To a Copy:** change the events themselves, or change copies and keep the originals.
- **Change Values** sets, scales, adds to, limits or compresses velocity, release velocity, length or a controller's value, or makes notes legato. The amount can be constant, follow a line (straight, ease in, ease out, S-curve), oscillate (sine, square, triangle, saw) or be random.
- **Quantize** takes a grid and an optional groove: one offset in ticks per grid line.
- **Note Map** maps pitches to pitches, such as "C2>D2, E2>F#2".
- **Substitute** turns notes into a controller, pitch bend, channel pressure or one pitch.

Fields with a problem turn red, and Apply waits until they are fixed.

## Apply and Modify Again

**Apply** runs the panel's task on the selection, or on the events a drag left behind in Exact Mode.
[[cmd:modify.again]] runs the last modification again on the current selection, without opening the panel. Its menu item names what it will repeat.

## Templates

A template saves the panel's settings under a name, so you can run them again later.
Type a name in **Template name** and choose **Save as Template**. Modify ▸ Templates ▸ lists saved templates; choosing one runs it on the selection. [[cmd:modify.template]] runs a template by name.

## Exact Mode

[[cmd:modify.exact_mode]] turns Exact Mode on or off.
With Exact Mode on, a drag of notes or blocks, or a Strip Chart stroke, opens the panel filled in with the drag's amounts instead of applying them at once. A rubber band in the Piano Roll becomes a Select by Rule. Check or type the exact values, then Apply.

## Quick note chores by command

These commands do common note edits with values you give, without the panel. They act on whole tracks or on a time range of them. Co-Producer uses them, and each one shows a preview first when it changes your own tracks.
- [[cmd:modify.quantize_notes]] quantizes to 1/4, 1/8, 1/16, 1/32, 1/8 triplet or 1/16 triplet, with a strength and an optional groove.
- [[cmd:modify.transpose_notes]] transposes by up to four octaves either way.
- [[cmd:modify.velocity_notes]] sets, adds to or scales velocities, or limits or compresses them into a range.
- [[cmd:modify.move_notes]] moves notes earlier or later.
- [[cmd:modify.length_notes]] sets, adds to or scales note lengths, or makes them legato.
- [[cmd:modify.humanize_notes]] loosens timing and velocity by random amounts you set. The same seed gives the same result.
- [[cmd:modify.thin_notes]] keeps one note in every few and deletes the rest.
