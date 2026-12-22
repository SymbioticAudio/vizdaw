---
title: Automation
topic: automation
commands: [automation.mode.off, automation.mode.read, automation.mode.touch, automation.mode.latch, automation.mode.write, automation.mode.trim, automation.suspend, automation.set_mode, automation.gesture, automation.release_all, automation.write, automation.set_shape, ui.automation_lane]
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
Click the track header's **Automation** button to open or close its lanes. The first lane shows a value that already has automation, or the strip's fader. Each lane header has:
- the **value picker**, listing the strip's fader, pan, mute, solo, each send, and each plug-in's parameters. Values with automation come first, marked with a dot;
- the strip's **automation mode**;
- **✕** to close the lane (the automation is kept);
- **+**, on the last lane, to add another.

[[cmd:ui.automation_lane]] shows or hides a lane by command.

## Edit points

- **Arrow:** click or rubber-band to select points; drag to move them. A plain vertical drag on a segment moves both its ends.
- **Pencil:** click to add a point; drag to draw freehand.
- **Eraser:** click or drag to remove points.

Snap follows the arrangement's grid. Copy and paste keep each segment's shape: select the points in the List, then see [Editors](editors.md).

## Curves

Each segment between two points has a shape: Straight, Hold, Ease In, Ease Out or S-Curve.
Right-click a segment to choose its shape. Option-drag (Alt-drag on Linux and Windows) on a segment bends it; the direction picks Ease In or Ease Out and the distance sets how strong the curve is. Mute and solo always hold. The Strip Chart edits the same points and shapes; see [The Strip Chart](strip-chart.md).

When a song is exported as DAWproject or AAF, curves are written as many straight points, so they play the same in other programs.

## Automation by command

These are for Co-Producer and scripts.
- [[cmd:automation.write]] writes a list of points for one control over a range, with an optional shape. Co-Producer shows it as a preview first.
- [[cmd:automation.set_shape]] changes the shape of the segments of one control within a range.
- [[cmd:automation.gesture]] touches, moves and releases a control as a hand would, so the strip's mode writes it.
- [[cmd:automation.release_all]] lets go of every control a script is still holding, for example after a script stopped in the middle of a move.
