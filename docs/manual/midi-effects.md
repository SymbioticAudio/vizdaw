---
title: MIDI Effects
topic: midi-effects
commands: [lane.set_input_fx, lane.set_fx_acts_on]
---

# MIDI Effects

## What MIDI effects do

MIDI effects change notes before they reach the instrument: they arpeggiate, transpose, add chord notes, reshape velocities, quantize, or play rhythms.
Each MIDI or instrument track has a chain of up to eight effects, in the **MIDI FX** section of its channel strip. The left pane's Channel Strip shows the focused track's chain.

## Add, order and remove effects

- Click **+** under the MIDI FX heading and choose an effect. It goes at the end of the chain.
- Drag an effect up or down to change the order. Notes pass through the chain from top to bottom.
- Click an effect to open its settings. The top row has its title, **Bypass** and **Remove**.
- Right-click an effect for its menu: **Change To ▸** puts another effect in its place, **Bypass** or **Turn On**, and **Remove**.
- Click the dot at an effect's left to bypass it or turn it back on. A bypassed effect's title is struck through.

Each slot shows the effect's settings in one line, such as "Up 1/16 · 1 oct · 50%". Every change is one undo step. [[cmd:lane.set_input_fx]] sets the whole chain by command.

## Input or Playback

The switch at the right of the MIDI FX heading chooses what the chain acts on: **Input** or **Playback**.
- **Input:** the effects act on what you play live. What you hear is what gets recorded.
- **Playback:** the effects act on the notes the track plays back. Recording keeps what you actually played, and the effects stay live, so you can change them later. The heading shows a play mark in this mode.

The first effect you add to a track sets the switch to Playback, so you hear it on the notes already there. Click the switch for Input. An Undo takes back both.

[[cmd:lane.set_fx_acts_on]] sets it by command. Adding effects by command does not change it. Songs made before this setting existed open in Input mode.

## Arpeggiator

The Arpeggiator plays held notes one after another.
- **Mode:** Up, Down, Up/Down, Down/Up, As Played, Random or Chord.
- **Rate** and **Feel:** the note value, straight, dotted or triplet.
- **Octaves:** how many octaves the pattern climbs.
- **Gate:** how long each note sounds, as a share of the step.
- **Velocity:** as played, or fixed.
- **Latch:** keeps playing after you let go of the keys.

## Transpose

Transpose moves every note up or down by a number of **Semitones**.

## Velocity

Velocity reshapes how hard notes are played.
**Scale** multiplies each velocity, **Offset** adds to it, and **Min** and **Max** keep the result in a range. **Fixed velocity** gives every note the same velocity instead.

## Chord

Chord adds notes at set **intervals** above each note you play, such as a major third and a fifth.
Add or remove intervals in its settings.

## Input Quantize

Input Quantize moves what you record onto a **Grid**, with a **Strength** from gentle to full.
It changes only what is recorded, in either mode. It never changes playback.

## Euclidean

The Euclidean effect plays a rhythm that spreads a number of hits as evenly as possible over a number of steps.
- **Steps:** the length of the pattern, 1 to 32.
- **Hits:** how many steps play.
- **Rotate:** shifts the pattern to start on another step.
- **Rate** and **Feel:** the length of each step.
- **Gate** and **Velocity** (as played, or fixed).
- **Plays:** **Held notes** plays the notes you hold in the rhythm, with an **Order** (all at once, up, down, as played) and **Latch**. **On its own** plays one **Pitch** by itself, such as a kick drum, while the transport runs.

A row of dots shows the pattern; filled dots are hits. For example, 3 hits in 8 steps plays the classic "x..x..x." figure. The pattern follows the song's bars: step one falls on bar 1. On its own, the effect plays only while the transport runs, and on an Input track only while the track is armed or monitored.

## Things to know

- Mute and solo silence a track's effects too.
- Notes that play on their own destination skip the chain.
- After a stop, locate or loop wrap, the chain starts fresh; notes already under way are not picked up.
- Playback effects are not part of the notes, so MIDI, DAWproject and AAF exports leave them out. To keep them, print them to notes first: see [Print MIDI Effects](midi-effects-print.md).
