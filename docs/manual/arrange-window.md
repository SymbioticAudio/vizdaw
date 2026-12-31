---
title: The Arrange Window
topic: arrange-window
commands: [ui.view_arrange, ui.view_mix, ui.toggle_left, ui.toggle_bottom, ui.toggle_right, ui.pane, editors.snap, editors.tool_arrow, editors.tool_pencil, editors.tool_eraser, editors.tool_split, selection.set]
---

# The Arrange Window

## Two main views

The song window has two main views: Arrange, for tracks and regions, and Mix, for the mixer.
[[cmd:ui.view_arrange]] shows the Arrange view and [[cmd:ui.view_mix]] shows the Mix view. The Main View picker on the transport bar does the same. Each view keeps its own pane layout.

## The panes

Three panes sit around the centre, and each shows one view at a time, chosen from the picker at its top.
- **Left pane:** Channel Strip, Sequences or Inspector.
- **Bottom pane:** one of the editors (Piano Roll, List, Strip Chart, Drum Grid), the Audio Editor, or, in the Arrange view, the Mixer.
- **Right pane:** Controllers, Media Pool, Plug-ins or Markers.

[[cmd:ui.toggle_left]], [[cmd:ui.toggle_bottom]] and [[cmd:ui.toggle_right]] show or hide each pane. The three pane buttons on the transport bar do the same. Drag a pane's inner edge to resize it. A window too small for every pane hides some until it is larger again.

[[cmd:ui.pane]] sets a pane's view, size and visibility in one go. It is for Co-Producer and scripts.

## The left pane

- **Channel Strip:** the mixer strip of the focused track, with its inserts, sends and MIDI effects. The focused track is the first selected track, else the first armed one. See [The Mixer](mixer.md).
- **Sequences:** every sequence in the song. See [Sequences and References](sequences.md).
- **Inspector:** details of the selected region or event. Click the Region name to rename the region.

## The right pane

- **Controllers:** a Strip Chart of the focused track. See [Strip Chart](strip-chart.md).
- **Media Pool:** a compact Media Pool. See [The Media Pool](media-pool.md).
- **Plug-ins:** the effect browser. A pick goes on the end of the focused strip's inserts and opens its window.
- **Markers:** the markers and set locators in time order. Click a row to move the playhead there.

## The tool bar

The tool bar above the arrangement holds the tools and view settings.
- **Arrow, Pencil, Eraser:** the editing tools, shared with the Piano Roll.
- **Split:** cuts the region you click. Press C to pick it.
- **Snap** and its division menu (with Triplet and Dotted).
- **Blocks:** how MIDI is grouped into blocks: after a silence of 1, 2 or 4 beats, every 1, 2, 4 or 8 bars, or the whole track.
- **Light:** draws blocks as outlines to keep a busy song quick. Automatic does this only when many blocks are in view; On and Off force it.
- **Follow:** keeps the playhead in view while playing.
- **Zoom Out** and **Zoom In.**
- **Back:** when a sequence opened from a reference is shown, returns to the sequence that holds it.

## Pick a tool from the keyboard

[[cmd:editors.tool_split]] picks the Split tool.
[[cmd:editors.tool_arrow]], [[cmd:editors.tool_pencil]] and [[cmd:editors.tool_eraser]] pick the others. They have no keys until you set them in Settings.

## Snap to the grid

[[cmd:editors.snap]] turns Snap on or off.
With Snap on, clicks, drags and new events land on the grid. Choose the grid size in the division menu next to the Snap button.

## Work in the arrangement

- **Click** a block or region to select it; Shift-click adds to the selection. Click empty space on a track to clear it and select that track, so its channel strip shows even before anything is recorded. Click below the tracks to select nothing.
- **Drag** with the Arrow to move a block or region. Hold Option (Alt on Linux and Windows) to copy it. Drop it on another track to move it there. You can also copy, paste and duplicate: see [Editors](editors.md).
- **Double-click** a block to open it in the bottom pane's editor.
- **Eraser:** click a block to delete its events.
- **Right-click** a block for its menu: Open in Piano Roll, Open in List, Make Reference, Takes ▸ and Delete. A reference block has Open Sequence, Parameters…, Make Private Copy, Flatten, Re-point To ▸ and Bounce in Place instead.
- **Delete** or Forward Delete removes the selected regions while the arrangement has the keyboard.
- **Escape** cancels a drag in progress.

## The ruler

Click the ruler to move the playhead. Drag along it to set a time selection. Drag along its bottom strip to draw the loop, or drag the loop's ends or middle to change it.
Right-click the ruler for Insert Tempo Change, Insert Meter Change and Show Tempo Lane. See [Markers and Tempo](markers-and-tempo.md).

## Scroll and zoom

The wheel or trackpad scrolls. With Command (Ctrl on Linux and Windows) held it zooms around the pointer.

## Drop files on the arrangement

Drop audio files to import them where they land. Drop MIDI files to import them one after another.

## Selection by command

[[cmd:selection.set]] shows a selection in the window: tracks, a time range or events.
Co-Producer uses it to show you what it means before it acts. It changes nothing in the song.
