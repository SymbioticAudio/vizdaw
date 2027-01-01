---
title: Editors and the Piano Roll
topic: editors
commands: [editors.piano_roll, editors.list, editors.strip_chart, editors.drum_grid, editors.piano_roll_window, editors.list_window, editors.strip_chart_window, editors.drum_grid_window, editors.close_detail, editors.nudge_earlier, editors.nudge_later, editors.nudge_up, editors.nudge_down, edit.cut, edit.copy, edit.paste, edit.duplicate, edit.repeat, edit.select_all]
---

# Editors and the Piano Roll

## The four MIDI editors

VizDAW has four editors for MIDI: the Piano Roll, the List, the Strip Chart and the Drum Grid. Each shows the same events in a different way.
An editor opens in the bottom pane, or in a window of its own. Edits in one show at once in the others.
- [[cmd:editors.piano_roll]] shows the Piano Roll in the bottom pane.
- [[cmd:editors.list]] shows the List. See [The List Editor](list-editor.md).
- [[cmd:editors.strip_chart]] shows the Strip Chart. See [The Strip Chart](strip-chart.md).
- [[cmd:editors.drum_grid]] shows the Drum Grid. See [The Drum Grid](drum-grid.md).

The editor opens on what you selected: a block, a time range or tracks. Double-clicking a block opens it in the editor you used last.

## Editors in their own windows

[[cmd:editors.piano_roll_window]], [[cmd:editors.list_window]], [[cmd:editors.strip_chart_window]] and [[cmd:editors.drum_grid_window]] open an editor in a separate window.
An editor window has an Editor picker at its top, so you can switch it to another editor. You can keep several open, for example a Piano Roll beside a List. Editor windows reopen with the song.

## Close an editor

[[cmd:editors.close_detail]] closes the bottom pane's editor. With an editor window in front, it closes that window.

## Nudge

The nudge commands move the selected events by a small step.
- [[cmd:editors.nudge_earlier]] and [[cmd:editors.nudge_later]] move them in time.
- [[cmd:editors.nudge_up]] and [[cmd:editors.nudge_down]] move notes in pitch, or raise and lower other values.

Settings ▸ Editing sets the steps. **Nudge in Time** is a note value (with Triplet) or a number of ticks. **Nudge in Pitch** is semitones or scale steps; for scale steps choose a root and scale, or follow the sequence's key signature.

## The Piano Roll

The Piano Roll shows notes as bars on a keyboard grid: pitch goes up, time goes right.
The bar at its top holds the tools (Arrow, Pencil, Eraser), the **Keyboard** toggle, the **Tracks** menu (which tracks it shows), the **Insert Into** menu (which track new notes go on), **Shorter Rows** and **Taller Rows**, **Exact**, and the zoom buttons. Notes of the Insert Into track are drawn on top; the others are drawn in their own colours behind.

## Edit notes in the Piano Roll

- **Arrow:** click a note to select it, Shift-click to add, or drag a rubber band around several. Drag a note to move it; drag its end to change its length. Hold Option (Alt) to copy.
- **Pencil:** click or drag to draw a note.
- **Eraser:** click a note to delete it.
- **Delete** removes the selected notes.

A note sounds when you press it. Click the keyboard at the left to hear a pitch. Click the ruler to move the playhead; drag along it to select a time range. Drag along its bottom strip to draw the loop, or drag the loop's ends or middle to change it.

## Patterns in the editors

A pattern plays steps, not notes. The Piano Roll and the Drum Grid show what it plays dimmed, with a dashed outline, and you cannot select or change it there. A looped pattern shows its first pass only.
Drawing, inserting or dragging a note into a pattern is refused. The status line then offers **Convert to Notes**, which makes the pattern an ordinary region, as one undo step.
Paste, Nudge, Repeat and Quantize can put a note over a pattern. It gets an ordinary region there, and both play.
The List and the Strip Chart do not show what a pattern plays, and say so. Change a pattern in the [Step Editor](step-editor.md).

## Copy, paste, duplicate and repeat

These work in the pane that has the keys: the arrange window, or an editor in the bottom pane or in its own window. Opening an editor gives it the keys, and so does a click anywhere in its pane. A thin line shows which pane has them.

- [[cmd:edit.copy]] copies the selected notes, controllers, points or regions. [[cmd:edit.cut]] also takes them out.
- [[cmd:edit.paste]] puts the copy at the playhead, on the track the editor works on. In the arrange window it goes on the selected track. The status line says where it landed.
- [[cmd:edit.duplicate]] puts a copy straight after the selection, without touching what you copied before.
- [[cmd:edit.repeat]] asks how many copies you want, up to 99, and puts them one after another straight after the selection, as one undo step. The last copy is then selected, so repeating again carries on from there.
- [[cmd:edit.select_all]] selects everything in the pane.

A region brings its notes with it. What you paste is selected, so you can move or change it at once, and each paste is one undo step. If you copied from several tracks, the copy goes on the same number of tracks, counted down from the one you paste onto.
You can paste notes and controllers into another open song. Audio regions, sequence blocks and automation can be pasted only into the song they came from.
While you type in a text field, these keys work on its text instead.

## The Modify button

Every editor has a **Modify ▾** button with the same items as the Modify menu, and a right-click in the editor opens it too. It works on the selected notes. See [Modify](modify.md).

## Scroll and zoom in the Piano Roll

The wheel scrolls. With Command (Ctrl on Linux and Windows) held, or with a pinch, it zooms around the pointer.
The Piano Roll keeps its own horizontal zoom. When it opens it centres the notes it shows.

## The audio strip and the expression pane

Under the notes the Piano Roll can show the song's audio regions, one line per output, so you can line MIDI up with audio. Turn it on with the Audio toggle.
Under that, the expression pane shows a per-note value for each note of the Insert Into track: per-note pitch bend, timbre and other per-note controllers. Choose the kind at the pane's side, and draw or erase values over the notes.

## Exact Mode in the editors

With Exact Mode on, a note or block drag does not move anything at once. It opens the Select and Modify panel filled in with the drag's amounts, so you can check or type the exact values before you apply. See [Modify](modify.md).
