---
title: The Drum Grid
topic: drum-grid
commands: [editors.drum_grid, editors.drum_grid_window, drum.add_row, drum.rename_row, drum.set_row_note, drum.show_velocity, drum.split_row, drum.remove_row, drum.timeline]
---

# The Drum Grid

## What the Drum Grid shows

The Drum Grid shows a drum track as one row per drum sound, with hits on a step grid.
Each row plays one note, such as a kick or a snare, and can play on its own destination. [[cmd:editors.drum_grid]] opens it in the bottom pane, and [[cmd:editors.drum_grid_window]] in its own window. If the shown sequence has no drum track yet, the grid asks you to choose a MIDI or instrument track to use.

To build a beat from steps, with rows of different lengths or hits spread evenly, use the [Step Editor](step-editor.md#step-editor-or-drum-grid).

## Rows

The row headers at the left show each row's name, the destination its notes play on (dimmed when it is the track's own), and its note number.
- [[cmd:drum.add_row]] adds a row with the next free drum note. The bar's **Add Row** button does the same.
- [[cmd:drum.rename_row]] renames a row. You can also double-click its name.
- [[cmd:drum.set_row_note]] changes the MIDI note a row plays: click the note at the right of the row header and choose from the list. The row's hits move with it. A note another row already plays cannot be chosen. A row still named after its old note takes the new note's name.
- [[cmd:drum.remove_row]] removes the selected row and its hits.
- [[cmd:drum.split_row]] moves the selected row's hits to a new track of their own, for example to process the snare separately.

Right-click a row header for Rename…, Change Note…, Show Velocity, Split Row to Own Track and Remove Row. Drag a row to reorder it, to move it to another drum track, or out of the grid to split it to its own track.

## Paint and erase hits

Choose **Paint** or **Erase** on the bar, then click or drag across a row.
A drag places hits every **Spacing** apart. Each painted hit is **Length** long at velocity **Vel**.

## Step Matrix and Timeline

The **View** setting chooses how the grid draws hits.
- **Step Matrix:** one cell per step. **Step** sets the cell size.
- **Timeline:** each hit at its exact time and length, for playing that is not on the grid.

[[cmd:drum.timeline]] switches between the two.

## Patterns on a drum track

A pattern's hits show dimmed, with a dashed outline, on the rows that play the same notes. You cannot select, move or erase them here: a pattern is changed in the [Step Editor](step-editor.md). Painting inside a pattern is refused, and the status line offers **Convert to Notes**, which makes the pattern an ordinary region you can edit here.
A track that becomes a drum track gets a row for each of its patterns' notes, with the pattern's row names.
If a pattern plays a note that no row plays, a line under the bar says so. Muted hits are only an outline.

## Velocity

[[cmd:drum.show_velocity]] shows a velocity lane under each row. Draw in it to set the hits' velocities.
While the velocity lane is hidden, new hits take the bar's **Vel** value.

## The track menu

The last item on the bar is the current track's menu. It sets the track's **play quantize**, which plays its hits on a grid without moving them, and its **nudge**, which plays the whole track a little early or late. See [Tracks](tracks.md).

## Start a drum sequence

In the Sequences pane, **+ ▸ New from Template ▸ Drum Kit** makes a sequence with one drum track whose rows use the standard drum note numbers.
