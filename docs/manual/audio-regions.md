---
title: Audio Regions
topic: audio-regions
commands: [editors.audio_editor, region.normalize, region.fade_in_to_cursor, region.fade_out_from_cursor, region.remove_fades, region.crossfade, region.remove_crossfade, region.set_fade_shape, region.open_external, region.reload_external, region.set_gain, region.rename, region.move, region.trim, region.split, region.delete, region.set_fades, region.copy]
---

# Audio Regions

## What a region is

An audio region is a box on an audio track that plays part of one media file.
A region has a start in the song, a start and length in its file, a gain, a fade in and a fade out. Editing a region never changes its file; only Normalize and an external edit make new audio.

## Select and move regions

Click a region to select it, and drag it with the Arrow tool to move it. Hold Option (Alt on Linux and Windows) to copy it.
Drop it on another audio track to move it there. Press Delete to remove the selected regions.

## Handles on the region

With the Arrow tool, the region's corners and top edge are handles.
- Drag a **top corner** inward to make a fade in or fade out.
- Drag the **top edge** up or down to change the region's gain. Option-click (Alt-click) it to reset the gain to 0 dB.
- Where two regions overlap, the corner handle sets a **crossfade**.

Each drag is one undo step. Right-click a fade to choose its shape: Linear, Equal Power, S-Curve or Exponential.

## The Audio menu

The Audio menu works on the selected audio regions. It also opens the Audio Editor.
- [[cmd:region.normalize]] raises or lowers each region's gain so its loudest peak reaches a level you type, such as −0.3 dB.
- [[cmd:region.fade_in_to_cursor]] makes a fade in from the region's start to the playhead.
- [[cmd:region.fade_out_from_cursor]] makes a fade out from the playhead to the region's end.
- [[cmd:region.remove_fades]] removes the fades.
- [[cmd:region.crossfade]] crossfades two overlapping regions on one track, over the whole overlap up to the default crossfade length in Settings ▸ Editing.
- [[cmd:region.remove_crossfade]] removes a crossfade.

[[cmd:region.set_fade_shape]] changes a fade's shape and keeps its length. It is the right-click menu's choice as a command.

To put a region's sound with the track's effects in a new file, right-click it and choose **Bounce in Place**. See [Bounce in Place](bounce-in-place.md).

## Edit in another program

[[cmd:region.open_external]] opens the region's audio in your sample editor.
Choose the editor in Settings ▸ Editing; if none is set, VizDAW asks for one. When you have saved your changes there, [[cmd:region.reload_external]] brings the edited audio back as a new media item for the region.

## The Audio Editor

[[cmd:editors.audio_editor]] shows the Audio Editor in the bottom pane. It edits one selected audio region.
Its bar has boxes for Gain, Fade In (or Crossfade) with its shape, Fade Out with its shape, Start and Length, a Peak readout and Normalize, the zoom buttons and the waveform height. Type values such as "−4.2" for gain, "250 ms" or "1.5 s" for a fade, or "0:01.250" for a time. Below the bar the waveform shows the whole file, dimmed outside the region, with handles for the region's start and end, the fades and the gain.

## The region strip in the Piano Roll

The Piano Roll shows the song's audio regions in a strip under the notes, one line per output, with mute and solo buttons.
It helps you place MIDI against audio. The same handles and fade menu work there.

## Region edits by command

These commands do what the handles and the Audio Editor do. They are for Co-Producer and scripts, and you can bind them to keys.
- [[cmd:region.set_gain]] sets a region's gain in dB.
- [[cmd:region.rename]] renames a region. An empty name shows its media's name again.
- [[cmd:region.move]] moves a region to a new start, and optionally to another audio track.
- [[cmd:region.copy]] puts a copy of a region at a new start, and optionally on another audio track.
- [[cmd:region.trim]] sets which part of its media the region plays.
- [[cmd:region.split]] splits a region in two at a point inside it.
- [[cmd:region.delete]] deletes a region.
- [[cmd:region.set_fades]] sets the fade lengths and keeps their shapes.

The Split tool cuts audio and MIDI regions: see [MIDI Regions and the Split Tool](midi-regions.md).
