# Audio and MIDI menus, and Thin Automation

Owner, 2026-12-21: an Audio menu in place of Region, a MIDI menu holding
sequence, step and drum, and a "thin automation data" command. The layout
below was shown to the owner on 2026-12-22 ("Let's try it").

## The menu bar

VizDAW, File, Edit, View, Editors, Modify, Track, **Audio**, **MIDI**,
Transport, Automation, Window, Help: 13 menus where there were 15.

- **Audio** replaces Region: its eight commands in their order, then Audio
  Editor.
- **MIDI** replaces Sequence, Drum and Step: Piano Roll, List, Strip Chart
  and Drum Grid, then the submenus Sequence, Drum and Step Entry with what
  those menus held.
- **Editors** stays. The editors are in both places.
- Command IDs, registry categories and keys do not change, so neither do a
  user's own keys. A region's right-click menu stays as it is.

## Thin Automation

A submenu, Low, Medium and High, in Automation and in Modify (so also in
every editor's Modify menu): `automation.thin_low`, `automation.thin_medium`
and `automation.thin_high`.

- **What it acts on:** the selected automation points. With none selected,
  every point of the automation on show in the pane with the keys: the Strip
  Chart's automation rows, else the selected track's open automation lanes.
- **What it keeps:** the ends of each run, peaks, and every point further
  from the played line than the setting allows: 0.04, 0.1 or 0.2 dB on faders
  and sends, 0.1, 0.25 or 0.5 % elsewhere, as Settings › Automation › Thinning
  uses. Mute, solo and stepped parameters lose only repeats.
- **What it never touches:** a point at either end of a curved or held
  segment, a muted point, and a point that was not selected.
- One undo step. The status line says how many points went; with none to
  remove it says so and changes nothing.
- One function (`core_model::thin`) serves this and the thinning of written
  automation.

## A fault found on the way

Written automation measured its error along a line straight in dB. Playback
is straight in the stored value, so a long fader move even in dB could lose
points it needed: 0 to −60 dB played some 14 dB too loud half way. The shared
function measures against what plays.

## Co-Producer

`automation.thin` takes a sequence, target, range and amount, through a
preview, as `automation.set_shape` does. The three menu commands act on the
composer's selection, so Co-Producer does not get them.
