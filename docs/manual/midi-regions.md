---
title: MIDI Regions and the Split Tool
topic: midi-regions
commands: [region.rename, region.move, region.trim, region.split, region.delete, region.join, region.mute, region.loop, region.create, edit.loop_regions, edit.split_at_playhead, edit.join, edit.mute_regions, edit.rename_region, region.copy]
---

# MIDI Regions and the Split Tool

## What a MIDI region is

A MIDI region is a box on a MIDI or instrument track that holds notes and other MIDI events, as an audio region holds audio.
Every note, controller, pitch bend, pressure, program change and text event on a track belongs to a region. You grab, move, copy, trim, split, join, rename, mute, loop and delete the region, and its events go with it.

A region can also be a **pattern**, which plays rows of steps instead of notes. Its box has a small mark of steps before its name and draws the hits it plays, and each repeat of its loop draws them again. Move, copy, trim, split, loop and mute it as any other region; it cannot be joined until you convert it to notes. See [The Step Editor](step-editor.md).

## Songs made before MIDI regions

When you open an older song, VizDAW groups each track's notes into regions for you. A new region starts after 4 beats of silence, and each region is named after its track.
The song plays exactly as before. The Blocks menu then only affects events that are not in a region yet.

## Move, copy and trim

- Drag a region with the Arrow to move it, with all its events. Drop it on another track to move it there.
- Hold Option (Alt on Linux and Windows) while dragging to copy it.
- Drag a region's left or right edge to trim it. The pointer changes over the edge. Events outside the region are silent, and a note that crosses the end stops there. What you trimmed away does not come back when the region gets longer again, by its edge or because you made a note longer: a cut note keeps its cut length, and hidden notes are removed; the status line says how many. Undo brings it all back. Audio regions get edge trimming too, and there trimming out brings the audio back.
- What you hear is the note. The editors draw a cut note as long as it sounds, and moving, resizing, copying or typing a new start works from that length. A hidden note is drawn faint, like a muted one: you can't grab it, Select All and Copy leave it out, and an edit passes it by. Only deleting and trimming reach it. Moving or copying the region takes all its notes along.

Moving a region moves only its own events. Automation on the track stays where it is.

## The Split tool

The Split tool is the fourth tool on the tool bar, after Arrow, Pencil and Eraser. Press C to pick it. It splits audio and MIDI regions.
- Click a region to split it where you click. Snap applies when it is on.
- If you click one of several selected regions, all of them split at that point.
- Option-click (Alt-click) splits the region into equal pieces, each as long as from the region's start to the click.
- A line under the pointer shows where the cut will go.

When a MIDI region splits, events before the cut stay in the left region and events at or after it go to the right. A note that crosses the cut is shortened to end there. The editors keep their three tools; the Split tool is only in the arrangement.

## Split at Playhead and Join

[[cmd:edit.split_at_playhead]] (**Edit ▸ Split at Playhead**) splits the selected regions at the playhead, or every region under the playhead on the shown tracks when none is selected.
[[cmd:edit.join]] (**Edit ▸ Join**) joins two or more selected MIDI regions on one track into one. It spans the earliest start to the latest end and takes the first region's name. It plays as the regions did: notes a trim had hidden or cut inside the joined span stay so. Hidden notes there are removed, and the status line says how many.

A looped region cannot be split or joined. Set its loop to Off first. Join does not work on audio regions yet.

## The region menu

Right-click a region for Open in Piano Roll, List or Drum Editor, Rename…, Mute, Bounce in Place, Loop ▸, Split at Playhead, Join, Make Reference, Takes ▸ and Delete.
- **Mute** silences the region.
- **Bounce in Place** turns the region into audio on a new track. See [Bounce in Place](bounce-in-place.md).
- [[cmd:edit.mute_regions]] and [[cmd:edit.rename_region]] in the **Edit** menu act on the selected regions, and you can give them keys.
- **Loop ▸** repeats it 2 to 16 times, or until the next region. Repeats show as lighter copies after it.
- [[cmd:edit.loop_regions]] (**Edit ▸ Loop or Unloop Regions**) switches the selected MIDI regions between looping until the next region and playing once. For a set number of repeats, use **Loop ▸**.
- Double-click a region to open the current editor on just that region.

## Where new regions come from

Anything that makes MIDI makes regions: recording, step entry, drawing, MIDI file and DAWproject import, the stems import and Co-Producer.
- A note drawn inside a region joins it. A note drawn in empty space gets a new region spanning the bars it covers.
- The arrangement's Pencil on empty space makes an empty one-bar region.
- A note drawn, inserted or dragged into a pattern is refused. A note pasted, nudged, repeated or quantized to a pattern gets an ordinary region over it. Step entry turns on the pattern's step instead.
- A note moved out of its region joins the region it lands in, or its region grows to cover it.
- Each recorded pass makes a region, rounded out to bar lines. An overdub joins the region it overlaps, or the one that starts last if there are several, and that region grows to hold it. The next two points are the exceptions.
- An overdub leaves patterns and muted and looped regions as they are. With no other region there, the overdub gets a region of its own. Over a region that loops until the next one, or over its repeats, that new region starts where the loop starts, so the loop keeps playing. Step entry does the same over the repeats. Replace does the same when its region would otherwise stop such a loop early. If you Replace over the start of the region a loop runs up to, the loop keeps its length but no longer follows the next region. To make it follow again, delete any short piece at its end and choose **Loop ▸ Until next region**.
- A region takes only an overdub that lies wholly inside it when growing would reach notes, ends of held notes or controller moves you trimmed away, or change where a loop ends. Any other overdub goes into a newer region there that can take it, or else into a new one, which further passes like it join.

## For Co-Producer and scripts

The region commands [[cmd:region.rename]], [[cmd:region.move]], [[cmd:region.copy]], [[cmd:region.trim]], [[cmd:region.split]] and [[cmd:region.delete]] work on MIDI regions as well as audio ones.
[[cmd:region.join]] joins regions, [[cmd:region.mute]] mutes or unmutes one, [[cmd:region.loop]] sets its loop, and [[cmd:region.create]] makes an empty MIDI region. These four have no menu item of their own; bind a key to them in Settings › Keys.
Co-Producer may change its own tracks' regions freely and asks before changing yours.
