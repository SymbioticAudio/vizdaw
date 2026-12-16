---
title: The List Editor
topic: list-editor
commands: [editors.list, editors.list_window, editors.insert_event]
---

# The List Editor

## What the List shows

The List shows every event as one row of text, in time order: notes, controllers, pitch bend, pressure, program changes, system exclusive, text, references, audio regions, tempo and meter changes, markers and automation points.
It is the most exact editor. Use it to read or type precise values. [[cmd:editors.list]] opens it in the bottom pane, and [[cmd:editors.list_window]] in its own window.

## The columns

Each row can show Position, End, Length, Kind, Track, Destination, Data 1, Data 2, Shape, Release, SMPTE and Mute.
Choose which columns show in the **Columns** menu. The same menu sets whether values show as MIDI 1.0 (0–127) or at full resolution.

## Show only some kinds

The **Show** menu chooses which kinds of event the List shows. **Show Everything** shows them all again.
The row count on the bar says how many rows are listed.

## Select rows

Click a row to select it. Shift-click extends the selection; Command-click (Ctrl-click on Linux and Windows) adds or removes one row.
The selection is the song's: it shows in the other editors too. Delete or Forward Delete removes the selected rows.

## Edit a value

Double-click a cell, or press Return on a selected row, to edit it.
Type the new value and press Return. Tab and Shift-Tab move to the next or previous cell in the row. Escape puts the old value back. Read-only cells cannot be edited.

## Insert an event

The **Insert** button inserts an event of the kind its menu shows, at the playhead, on the List's track.
Use its menu part to choose another kind: note, controller, pitch bend, pressure, program, text, tempo, meter and key, marker and more. [[cmd:editors.insert_event]] inserts the same kind again while the List has the keyboard.

## Tempo, meter and markers in the List

Tempo changes, meter changes and markers are rows like any other.
Insert them from the Insert menu and type their values. This is how you add a marker by hand. See [Markers and Tempo](markers-and-tempo.md).

## Keys in the List

While the List has the keyboard, Return edits rather than returning to the start. Space still plays and stops.
