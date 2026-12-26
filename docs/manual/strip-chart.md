---
title: The Strip Chart
topic: strip-chart
commands: [editors.strip_chart, editors.strip_chart_window]
---

# The Strip Chart

## What the Strip Chart shows

The Strip Chart shows values over time as stacked rows: velocity, note length, controllers, pitch bend, pressure, program changes, tempo and automation.
Use it to draw or reshape a run of values, such as a crescendo of velocities, a modulation sweep or a fader ride. [[cmd:editors.strip_chart]] opens it in the bottom pane, and [[cmd:editors.strip_chart_window]] in its own window. The right pane's **Controllers** view is a Strip Chart of the focused track.

## Rows

Each row shows one kind of value. Its title, at the row's left, opens the row menu.
- Choose what the row shows: Velocity, Release Velocity, Length, a controller (Modulation, Breath, Foot, Volume, Pan, Expression, Sustain, Brightness or any number), Pitch Bend, Channel Pressure, Poly Pressure, Program, Tempo, or an automation target of the track's mixer strip.
- **MIDI Learn** (on an automation row) links the row's control to a knob or fader on a MIDI controller.
- **Add Row** and **Remove Row**. The **Rows** buttons on the bar add or remove rows too.

## The bar

The bar sets what a stroke does.
- **Mode:** Draw writes new values, Modify changes the values already there, Erase removes them.
- **Operation** (in Modify mode): Set, Scale, Add, Max Limit, Min Limit, Compress, Thin, Thicken or Legato.
- **Shape:** Straight, Curved (Ease In, Ease Out or S-Curve), Flat, Free, Random or Oscillator. Oscillator has its own wave, period and phase.
- **Step:** the distance between drawn points, also the spacing Thin and Thicken use. It can be musical, in clock time, or in bars that follow the meter.
- **Track:** which track the chart edits, when the chart shows a whole sequence.

## Draw a stroke

Press in a row and drag. The stroke's preview shows over the row; release to apply it as one undo step.
Escape cancels a stroke. Straight and Curved strokes write just two points with a curve between them. Free, Random, Oscillator and Flat strokes write a point at every step.

## Bend a segment

Right-click a line segment between two points to give it a shape: Straight, Ease In, Ease Out, S-Curve or Hold.
Option-drag (Alt-drag on Linux and Windows) on a segment of an automation row bends it: up for Ease Out, down for Ease In, further for a stronger curve. On other rows an Option-drag draws, but changes only the selected events. Bending works in the arrangement's automation lanes too; see [Automation](automation.md).

## Ruler, scroll and zoom

Click the ruler to move the playhead; drag along it to select a time range on the shown track. Drag along its bottom strip to draw the loop, or drag the loop's ends or middle to change it.
The wheel scrolls. With Command (Ctrl) held, or a pinch, it zooms and remembers the zoom.

## Exact Mode

With Modify ▸ Exact Mode on, a Strip Chart stroke opens the Select and Modify panel with the stroke's values, so you can adjust them before applying. See [Modify](modify.md).
