# Edit in panes: copy and paste, and one Modify menu

Owner, 2026-12-21: with an editor or the arrange window in focus, Select
All, Copy, Paste and the rest should work on the notes or audio in that
pane; Modify should be reachable, looking the same, in every editor and its
window; Copy and Modify act on the selected notes; the outline of a
selected note is very hard to read. ("Build both.")

## What has the keys

- Opening an editor gives its view the keyboard. So does a press anywhere
  in its pane that no control takes (header and bar included). A text field
  keeps the keyboard while it is edited.
- A thin line in the theme's accent goes round the pane that has the keys,
  while more than one pane could have them.
- The document model holds it (`EditPane`), so a command from the control
  channel acts in the same pane.

## Cut, Copy, Paste, Duplicate, Select All

- They act on the selected events, never on a shaded time range alone.
- A selected region brings the events it owns, hidden ones too, and its copy
  owns the copies. Notes copied by themselves join the region under them, or
  get one, as an insert does.
- Paste puts the first event on the playhead, on the track the pane edits;
  in the arrange window on the selected track. Several tracks go below it as
  far apart as they were; with too few tracks it refuses. A track of the
  wrong kind refuses the whole paste.
- Duplicate puts the copy right after the selection on the same tracks, and
  leaves the clipboard alone. Notes alone move by whole beats.
- Each is one undo step, and leaves the new events selected.
- The clipboard is the app's, for every open song. Audio regions, sequence
  blocks and automation name media, sequences and strips of their own song,
  so they paste only there. Notes and controllers paste anywhere, without
  their own destination.
- The menu items keep dispatching the text fields' actions: a field deeper
  in the tree takes them first, the window's pane otherwise.
- Core: `EventCmd::Paste`, one command that keeps ownership and answers the
  selection.

## Modify

- `modify_menu.rs` draws the menu bar's own Modify items (titles, keys,
  checks, templates) under a "Modify ▾" button in the bars of the Piano Roll,
  List, Strip Chart (also Controllers) and Drum Grid, and at the pointer on a
  right-click. The editor windows draw the same bars.
- In a List the panel leaves out the kinds the list hides, as before.
- A List's highlighted rows follow the song's selection when something else
  made it. They could differ before, so Modify changed events the window did
  not show as selected.

## Selected notes

The outline took `graph.handleSelected`, which has a contrast of 1.0 to 2.0
against the track colours in most themes. A selected note is now filled with
the theme's primary text colour, ringed in its track's colour; selected bars,
points and expression lines use the same ink.

## Co-Producer

The Edit commands act on the composer's selection, so Co-Producer does not
get them. `region.copy` copies a named region to a named tick and track;
notes were covered by `midi.write_notes`.
