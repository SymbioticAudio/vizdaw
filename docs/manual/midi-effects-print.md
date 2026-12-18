---
title: Print MIDI Effects
topic: midi-effects-print
status: upcoming
commands: [lane.set_fx_acts_on]
planned_commands: [track.print_midi_fx]
---

# Print MIDI Effects

This page describes a feature that is still being built. Details may change before it ships.

## What Print does

Print turns what a track's MIDI effects play into ordinary notes on a new track, so you can edit them, export them or switch the effects off.
It works on a track whose MIDI effects are set to **Playback** ([[cmd:lane.set_fx_acts_on]]). See [MIDI Effects](midi-effects.md).

## Print a track

Choose **Print MIDI Effects…** from the Track menu or the track header's menu.
A sheet asks for the range to print:
- **Time selection**, if there is one;
- **Loop range**, if Loop is on;
- **Whole sequence.**

It starts on the first of these that applies; ranges that do not apply are greyed. Choose **Print**, or **Cancel**.

## What you get

- A new track just below the source, named "<track> (printed)". Printing again makes "(printed 2)" and so on.
- The new track plays the same destination as the source and has no MIDI effects of its own, so it sounds the same.
- The source track is muted. Its notes and effects are not changed.

One Undo removes the printed track and unmutes the source. The undo step is named "Print MIDI Effects".

## What is printed

Only notes that start inside the range go through the effects. A printed note still sounding at the range end is cut there.
A Euclidean effect playing on its own prints its rhythm even with no notes on the track. Printing the same range twice gives the same notes, even with a random arpeggio.

## When Print is not available

- On a track set to **Input**, the menu item reads "Print MIDI Effects… (needs Playback)" and is greyed.
- It is greyed when the chain has no effect that is switched on.
- If the effects produce no notes in the range, the sheet says "Nothing to print in that range" and stays open.

## Exports

When you export MIDI, DAWproject or AAF from a song with playback effects, the export report notes that the effects were left out and suggests printing them first.

## Co-Producer

Co-Producer will be able to print a track too. On its own tracks it prints without asking; on yours it asks first, because the source track gets muted.
