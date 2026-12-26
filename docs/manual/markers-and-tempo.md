---
title: Markers and Tempo
topic: markers-and-tempo
commands: [transport.previous_marker, transport.next_marker, marker.add, marker.rename, marker.remove, marker.move, transport.insert_tempo, transport.insert_meter, transport.set_tempo, transport.set_meter, transport.remove_tempo, transport.remove_meter, ui.tempo_lane]
---

# Markers and Tempo

## Markers

A marker is a named point in a sequence, such as "Verse" or "Chorus".
Markers are events in the List editor: insert one with the List's Insert menu, then type its name and position. The right pane's **Markers** view lists the markers and set locators in time order; click a row to move the playhead there.

## Jump between markers

[[cmd:transport.previous_marker]] moves the playhead to the marker before it, and [[cmd:transport.next_marker]] to the marker after it.

## Markers by command

These commands are for Co-Producer and scripts. A marker is named by its place in the sequence, counting from 1 in time order.
- [[cmd:marker.add]] adds a named marker at a position.
- [[cmd:marker.rename]] renames a marker.
- [[cmd:marker.move]] moves a marker.
- [[cmd:marker.remove]] removes a marker.

## Tempo and meter changes

Each sequence has its own tempo map and meter map. A tempo change sets the speed from a point on; a meter change sets the time signature from a bar line on.
- [[cmd:transport.insert_tempo]] inserts a tempo change at the playhead. The List shows the new row so you can type its tempo.
- [[cmd:transport.insert_meter]] inserts a meter change at the bar line at or after the playhead, ready to type in the List.
- Right-click the ruler for the same two items.
- Double-click the transport bar's Tempo or Sig readout to change the tempo or meter in effect at the playhead.
- While stopped, the Bar, Time, Tempo and Sig readouts are those of the sequence you see. While playing, they are those of the sequence that plays.

Tempo can be from 5 to 999 BPM. Meters are typed as beats over note value, such as 3/4 or 7/8.

## Tempo changes by command

For Co-Producer and scripts, tempo points and meter entries are named by their place in the map, counting from 0, the start of the song.
- [[cmd:transport.set_tempo]] changes a tempo point's BPM, position or curve shape.
- [[cmd:transport.set_meter]] changes a meter entry.
- [[cmd:transport.remove_tempo]] and [[cmd:transport.remove_meter]] remove one. The first point always stays.

## The tempo lane

The tempo lane shows the tempo map as a line under the ruler, where you can draw and shape it.
Right-click the ruler and choose **Show Tempo Lane** or **Hide Tempo Lane**. [[cmd:ui.tempo_lane]] does the same. Drag the lower edge of its header to make it taller; double-click the edge for the usual height. Edit it with the arrangement's tools:
- **Arrow:** click or rubber-band to select points; drag to move them.
- **Pencil:** click to add a point; drag to draw.
- **Eraser:** click or drag to remove points.

## Tempo curves

A tempo point can hold its tempo until the next point, or move toward it along a curve: Straight, Ease In, Ease Out or S-Curve.
Right-click a segment to choose its shape, or Option-drag (Alt-drag) it to bend it. New tempo changes hold until the next one. The metronome, count-in, recording and every MIDI time follow the curve exactly.
