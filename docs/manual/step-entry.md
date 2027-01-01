---
title: Step Entry
topic: step-entry
commands: [step.entry, step.whole, step.half, step.quarter, step.eighth, step.sixteenth, step.thirty_second, step.dot, step.triplet, step.tie, step.rest, step.delete_last, step.notes]
---

# Step Entry

## What step entry does

Step entry writes notes one step at a time, without the transport running. Play a note or chord on your MIDI keyboard and it is written at the step position with the chosen length; the position then moves on by that length.
It is good for parts that are hard to play in time, and for entering music from a score.

## Turn step entry on

[[cmd:step.entry]] turns step entry on or off.
Steps go onto the first selected track of the shown sequence, or its first track, starting at the playhead. The transport bar's Step Entry summary shows the note value and the position. Step entry cannot start while the song is playing, and Record is off while it is on. It ends by itself if you show another sequence or delete its track.

## Choose a note value

Choose the length of the next steps:
- [[cmd:step.whole]] whole note
- [[cmd:step.half]] half note
- [[cmd:step.quarter]] quarter note
- [[cmd:step.eighth]] eighth note
- [[cmd:step.sixteenth]] sixteenth note
- [[cmd:step.thirty_second]] thirty-second note

[[cmd:step.dot]] makes the value dotted and [[cmd:step.triplet]] makes it a triplet. Each stays on until you turn it off.

## Enter notes, ties and rests

Play a note or chord on your MIDI keyboard to write it. A chord is written when you let go of its keys, with each note's own velocity.
- [[cmd:step.tie]] lengthens the last notes by one more step.
- [[cmd:step.rest]] moves on by one step and writes nothing.
- [[cmd:step.delete_last]] takes back the last step and moves the position back.

Holding the rest, tie or Delete Last Step key repeats it. Moving the playhead moves where the next step goes.

## Enter hits in a pattern

With the playhead inside a [pattern](step-editor.md) on the step track, a note or pad turns on a step in the row that plays that note, with the velocity you play. Pads you hold together land together.
The hit goes to the step under the playhead, and the playhead moves on by one step of the row selected in the Step Editor. The note value you chose is not used there. A step that is on already keeps its repeats and gets the new velocity.
If an ordinary region lies over the pattern there, the pattern gets the hit only while a Step Editor shows that pattern; otherwise the region gets the note, as in the other editors.
- If no row plays the note, nothing changes and VizDAW says so, such as "No row plays D#2. Add one first."
- If the pattern's edge cuts the step under the playhead so that the hit would not be heard there, nothing changes and VizDAW says so. Move the playhead to the next step.
- [[cmd:step.rest]] moves on by one step of the selected row.
- [[cmd:step.delete_last]] takes back the last hit: the step is as it was before. If you moved the pattern to another track or deleted it, nothing is deleted and VizDAW says so.
- [[cmd:step.tie]] does not lengthen a hit. How long hits are is the row's Hit Length. A note on the track that ends where the pattern starts can still be tied, but it is heard only up to the pattern.

After the end of the pattern, step entry writes notes on the track again. Over the repeats of a region that loops until the next one, the notes get a region that starts where the loop starts, so the loop keeps playing.
A pad that you gave a command with Learn MIDI enters nothing.

## Step entry keys

While step entry is on, its keys take over from the usual ones. The number row chooses note values, and other keys give dot, triplet, tie, rest and Delete Last Step. The keypad works too.
If you use the number row for locators, turn on **Number keys always go to locators (step entry uses the keypad)** in Settings ▸ Keys. Step entry then takes note values from the keypad only.

## Enter a reference

With step entry on, a sequence's keyboard slot key enters a reference to that sequence at the step position. See [Sequences and References](sequences.md).

## Enter notes by command

[[cmd:step.notes]] enters a chord at the step position from note numbers or names, such as "60 64 67" or "C4 E4 G4".
It is for Co-Producer and scripts, and needs no MIDI keyboard. Typed notes have velocity 100.
