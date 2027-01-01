---
title: Automation
topic: automation
commands: [automation.mode.off, automation.mode.read, automation.mode.touch, automation.mode.latch, automation.mode.write, automation.mode.trim, automation.suspend, automation.set_mode, automation.gesture, automation.release_all, automation.write, automation.set_shape, automation.thin_low, automation.thin_medium, automation.thin_high, automation.thin, ui.automation_lane]
---

# Automation

## What automation does

Automation records and plays back moves of mixer controls over time: faders, pan, mute, solo, send levels and plug-in parameters.
Each mixer strip has an automation mode that decides whether it plays, writes or ignores its automation.

## Automation modes

- **Off:** the strip ignores its automation.
- **Read:** the strip plays its automation.
- **Touch:** while you hold a control, your moves are written. When you let go, the control glides back to the written values.
- **Latch:** writing starts when you touch a control and goes on until playback stops.
- **Write:** writes every control of the strip from the moment playback starts.
- **Trim:** your moves raise or lower the automation already there, instead of replacing it.

The Automation menu sets the mode of the selected strips: [[cmd:automation.mode.off]], [[cmd:automation.mode.read]], [[cmd:automation.mode.touch]], [[cmd:automation.mode.latch]], [[cmd:automation.mode.write]] and [[cmd:automation.mode.trim]].
Each strip also has its own mode menu at the bottom, and a strip name's menu has **Set All Strips to ▸**. [[cmd:automation.set_mode]] sets modes by command.

## Suspend automation

[[cmd:automation.suspend]] stops every strip from reading or writing automation, without changing their modes.
Turn it off again to go back to how they were. This is a setting of the whole app, not of one song.

## Automation settings

Settings ▸ Automation sets how writing behaves. Changes apply from the next Play.
- **After Write:** the mode a strip goes to after a Write pass: Off, Read, Touch, Latch or Trim.
- **Return time:** how long Touch takes to glide back after you let go, up to 2 seconds.
- **Thinning:** how closely written automation follows your move: Low, Medium or High. Fewer points are easier to edit.
- Plug-in parameters are written only when you touch them. This is always on, so a write does not bury the tracks in points.

## Automation lanes in the arrangement

Each track can show its automation as lanes under it, where you draw and edit points with the arrangement's tools.
Click the track header's **Automation** button to open or close its lanes. The first lane shows a value that already has automation, or the strip's fader (the master's, on a track that plays nothing). Each lane header has:
- the **value picker**, listing the strip's fader, pan, mute, solo, each send, and each plug-in's parameters. Values with automation come first, marked with a dot. The master's fader, mute, solo and plug-ins, and the fader of each [VCA](groups-and-vcas.md), follow on every track;
- the **automation mode** of the strip or VCA the lane shows;
- **✕** to close the lane (the automation is kept);
- **+**, on the last lane, to add another.

The master and VCAs have no track of their own, so their points are kept on the track whose lane you draw them in. To keep them apart, draw them on an empty MIDI track; "(also on …)" in the value picker says when another track has points for the same value.

Drag the lower edge of a lane's header to make the lane taller, for finer moves; double-click the edge for the usual height. Each lane's height is kept with the song.

[[cmd:ui.automation_lane]] shows or hides a lane by command, and can set its height.

## Edit points

- **Arrow:** click or rubber-band to select points; drag to move them. A plain vertical drag on a segment moves both its ends.
- **Pencil:** click to add a point; drag to draw freehand.
- **Eraser:** click or drag to remove points.

Snap follows the arrangement's grid. Selected points work with Cut, Copy, Paste, Duplicate, Repeat and Delete, and with the Modify menu; each segment keeps its shape. To paste points into another value, such as another track's fader or a VCA's, click in that lane first: they take its value, at the same height, and mute and solo lanes turn them into on or off. With no lane clicked, a pasted point goes to the value it came from (a fader point stays a fader point). With points selected, [[cmd:edit.select_all]] selects every point of their lanes. See [Editors](editors.md).

## Curves

Each segment between two points has a shape: Straight, Hold, Ease In, Ease Out or S-Curve.
Right-click a segment to choose its shape. Option-drag (Alt-drag on Linux and Windows) on a segment bends it; the direction picks Ease In or Ease Out and the distance sets how strong the curve is. Mute and solo always hold. The Strip Chart edits the same points and shapes; see [The Strip Chart](strip-chart.md).

When a song is exported as DAWproject or AAF, curves are written as many straight points, so they play the same in other programs.

## Thin Automation

Automation written from a moving fader or knob can hold far more points than its shape needs. Thin Automation takes out the ones it can do without; peaks stay, and it sounds the same.
Select the points to thin. With none selected, it thins the lanes open on the selected track, or the automation rows of the Strip Chart you are in. Then choose Automation ▸ Thin Automation ▸, or the same in the Modify menu:
- [[cmd:automation.thin_low]] stays closest: within 0.04 dB on faders and sends, 0.1% elsewhere.
- [[cmd:automation.thin_medium]] stays within 0.1 dB, or 0.25%.
- [[cmd:automation.thin_high]] removes the most: within 0.2 dB, or 0.5%.

Both ends of a curved or held segment stay. Mute, solo and other switches lose only repeats. The status line says how many points went, and Undo brings them back.
**Thin Out** in the Select and Modify panel is another thing: it removes every event closer than a spacing you type, peaks too.

## Automation on a locked track

On a track locked with [[cmd:track.lock]], automation plays as it is and cannot be changed: its points cannot be moved, drawn, bent or erased in a lane or in the Strip Chart.
Its fader, pan and sends still work, and you hear what you do. In Touch, Latch, Write or Trim nothing is written to the locked track, and the status line says so. The tempo line of the Strip Chart is the sequence's, so it can still be drawn.

## Automation by command

These are for Co-Producer and scripts.
- [[cmd:automation.write]] writes a list of points for one control over a range, with an optional shape. Co-Producer shows it as a preview first. The control can be a VCA's fader too: Co-Producer asks first when the VCA, or a channel in it, is yours, or when the fade would silence a bus your tracks go through.
- [[cmd:automation.set_shape]] changes the shape of the segments of one control within a range.
- [[cmd:automation.thin]] thins one control's points within a range by a low, medium or high amount.
- [[cmd:automation.gesture]] touches, moves and releases a control as a hand would, so the strip's mode writes it.
- [[cmd:automation.release_all]] lets go of every control a script is still holding, for example after a script stopped in the middle of a move.
