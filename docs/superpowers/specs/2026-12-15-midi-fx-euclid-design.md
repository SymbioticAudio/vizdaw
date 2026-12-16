# MIDI effects on playback, a Euclidean effect, and Print — design

Status: draft for the owner's approval (2026-12-15). Branch `midi-fx-euclid` from next.

## Why

The owner wants a Euclidean sequencer that works like the Arpeggiator: a MIDI effect in a track's chain. You hear it live while you change its settings, and when you like the result you **print** its output to a track as ordinary notes and edit them by hand (owner, 2026-12-15). It should work both ways (owner: "both"):

- you hold notes and it plays them in the rhythm, or
- it runs on its own, on a set pitch.

Roadmap: this is item 2 of the post-27.2.0 order (owner 2026-12-12), "MIDI effects + Euclidean sequencer, that sort of thing". The gap review found that neither comparison DAW has a Euclidean tool.

## What exists today

- Each MIDI or instrument lane has a chain of up to 8 built-in effects (`core-model/src/input_fx.rs`): Arpeggiator, Transpose, Velocity, Chord and Input Quantize. The chain runs on the real-time thread (`core-engine/src/input_fx/`). Settings are in a popover (slice 10r).
- The chain acts **only on live input**, while the lane is armed or monitored. **Recording is post-effect:** what lands on the track is the chain's output. Playback of recorded events never passes through the chain (recording spec, §"Recording is post-effect").
- Co-Producer sets a chain with `lane.set_input_fx`.

## Goals

1. **The "acts on" switch.** One chain per track, with a setting:
   - **On input** (today's behaviour, and the default): the chain's output is recorded.
   - **On playback:** recorded parts play through the chain. Live input is heard through it while monitoring or armed, but **what you played** is what gets recorded.
2. **A sixth effect: Euclidean.** It spreads `hits` evenly over `steps`, with `rotation`, at a note-value rate. It has two sources:
   - **Held notes:** like the Arpeggiator, the rhythm plays the notes being held.
   - **On its own:** it plays a set pitch whenever the transport runs, even with nothing coming in.
3. **Print.** A track's chain output is rendered offline into ordinary notes on a new track, ready to edit by hand. This works for the whole chain (an arpeggio or a chord pattern prints the same way), not only for the Euclidean effect.
4. **Co-Producer coverage in the same slice** (owner rule 2026-12-12): the switch, the Euclidean settings and Print are all commands, with previews and the usual ask rules.

## Non-goals (to the backlog)

- Probability or chance steps, and pattern variations ("aleatoric sequencing" in the backlog).
- A second chain per track. The owner chose one chain with a switch over two chains.
- Third-party MIDI-effect plug-ins.
- Printing audio. This slice prints MIDI notes only.

## Anti-goals: a failure even if it technically works

- **Changing an existing song.** Old songs load with every chain on "on input" and sound and record exactly as before.
- **Print not matching what you heard.** Print uses the same effect code as playback, on the same song-position grid. Notes that are only heard live, and not on any track, can't print.
- **Print destroying the source.** The source part and its chain are kept, so you can print again with other settings.
- **Hung notes** when you stop, locate, loop, flip the switch, or edit the chain during playback.
- **Doubled effects:** the printed track must not run the chain a second time.

## Approaches considered

1. **One chain with an "acts on" switch. Picked by the owner, 2026-12-15.** It keeps one popover and today's default, and gives effects on recorded parts, Print and both Euclidean sources.
2. **Two chains per track, one on input and one on playback.** It is the most flexible, but it doubles the interface and makes it hard to tell which chain did what.
3. **Input only, with Print as a real-time recording pass.** It is the cheapest, but it can't print a part already recorded, and it runs in real time.

## The design

### The switch

- **Per lane.** The chain lives on the lane (`Lane.input_fx`). "Track" in the interface means the track's MIDI lane. `acts_on: input | playback` is a new `Lane` field beside `input_fx` (`#[serde(default)]` = input, `skip_serializing_if` default, so old songs read and write unchanged). *(my call)*
- **The playback chain runs whether or not the lane is armed or monitored.** It needs a chain instance per playback-mode lane in the render path, with its own tick, flush and held-note state, fed from the lane's scheduled events. This is new engine work and the largest part of the slice. *(my call)*
- **One chain instance per lane.** When a playback-mode lane is also armed or monitored, live input and playback share that one instance: one held-note set and one arpeggiator or Euclidean clock. Overdubbing works like holding the played and the recorded notes together. *(my call)*
- **In playback mode:**
  - The lane's recorded MIDI events (notes, controllers, pitch bend and everything else the chain passes through) go through the chain before reaching the lane's destination.
  - Live input goes through the chain too, so what you hear while playing matches what playback will do.
  - Recording captures the pre-chain input.
  - Input Quantize acts only on what is recorded, in both modes. In playback mode it quantises the dry recording, and it does nothing on playback or in Print. It never touches what you hear today, so this keeps that. *(my call)*
- **Flipping the switch, or editing the chain, while playing** flushes the chain, ending every note it sounded.
  - **Stop and locate** flush too. Loop wrap flushes the chain at the wrap.
  - **After a flush, the chain sees only notes that start at or after the new position.** The renderer chases no notes today, only bank, program, volume, pan and bend, so a note already sounding at a locate stays silent until its next start, as on any other track. Print follows the same rule at its range start. *(my call, after recon)*
- **Mute and solo** silence the chain's output, as they do on a lane today. An "own" Euclidean on a muted or soloed-out lane is silent.

### The Euclidean effect

- **Settings** (my calls, with ranges in the model's style):

  | Setting | Values | Default |
  |---|---|---|
  | `steps` | 1–32 | 8 |
  | `hits` | 0–`steps` | 3 |
  | `rotation` | 0–`steps`−1 | 0 |
  | `rate` | `NoteValue` | 1/16 straight |
  | `gate` | % of a step, 5–200 | 50 |
  | `velocity` | as played, or fixed 1–127 | as played (fixed 100 for "on its own") |
  | `source` | `held { order, latch }` or `own { pitch }` | held, order "all at once" |

  - `pitch` is a MIDI note, 0–127, default 36. `order` is a subset of the Arpeggiator's orders: all at once, up, down, as played. `latch` is like the Arpeggiator's.
- **Pattern:** Bjorklund distribution. E(3,8) = `x..x..x.`, then rotated. Tests pin E(3,8), E(5,8), E(4,16), E(0,n), E(n,n) and rotation.
- **Grid:** steps are anchored to song position. Step 0 falls on bar 1 beat 1, and the pattern repeats every `steps × rate`, so playback, loops and Print agree.
- **Transport stopped:** "held" plays free at the chain's free-running tempo (`ChainClock.bpm`, as the Arpeggiator does). Its first step sounds immediately on the first key press. "Own" is silent.
- **"Own" in input mode** runs only while the lane is armed or monitored. Its notes are then recorded, as with any input-mode effect, so they are not regenerated on playback and nothing doubles. To hear "own" on playback without recording it, use playback mode. *(my call)*
- **Order:** with "held" and order up, down or as played, each hit plays the next held note. With "all at once", each hit plays every held note.

### Print

- **Where:**
  - **Track menu:** "Print MIDI Effects…". It is enabled when the chain has an effect that isn't bypassed.
  - **A small sheet asks for the range:** the whole sequence, the loop range, or the time selection. The default is the selection if there is one, otherwise the loop range if it's on, otherwise the whole sequence.
- **What it does, in one undo step named "Print MIDI Effects":**
  - The chain runs offline over the range, against the tempo map. The arpeggiator's random order uses a fixed seed per print, so a re-print is the same.
  - The output's notes and controllers go onto a **new MIDI track** placed below the source. It has the same destination and the name "<source> (printed)", and an empty chain.
  - The **source lane is muted** so the result doesn't double.
  - The source's notes and chain stay untouched.
- **"On its own" Euclidean** prints over the range even when the source has no notes.
- **If the output is empty**, Print says "Nothing to print in that range" and changes nothing.
- **Print is offered only in playback mode.** In input mode the recorded notes already carry the effects, so printing would double them. The menu item is disabled, with a tooltip saying "Switch MIDI Effects to Playback to print". *(my call)*
- **Range edges:**
  - Only notes starting inside the range feed the chain, as playback does after a locate.
  - Output notes still sounding at the range end are cut at the range end.
  - The output goes into the new track's take; MIDI has no regions. Source takes are not mirrored.
- **What carries over:** the chain's output notes, controllers, pitch bend and per-note expression are printed. The new track copies the source lane's destination and MPE settings, so it sounds the same.
- **Events with their own destination or channel override** skip the chain and play dry, in playback and in Print, because the chain's output goes to the lane's destination. *(my call, after recon)*
- **Re-printing** adds another track, "<source> (printed 2)" and so on. A muted source stays muted. Earlier prints are never replaced. *(my call)*
- **Several lanes:** Print acts on one MIDI lane, the one whose chain it is. The new track has one lane. The **source lane** is muted, not the whole track. *(my call)*

### The interface (text sketch; the owner sees the finished look)

```
┌ MIDI Effects — Bass ──────────────────────────┐
│ Acts on:  ( ) Input — recorded through effects │
│           (•) Playback — recorded dry          │
│ ─────────────────────────────────────────────  │
│ ≡ Euclidean        [on]                        │
│   Steps 8  Hits 3  Rotate 0   Rate 1/16        │
│   ● · · ● · · ● ·                              │
│   Plays: Held notes ▾ (All at once)  Gate 50%  │
│ ≡ Velocity         [on]                        │
│ + Add effect                                   │
│                       [Print MIDI Effects…]    │
└────────────────────────────────────────────────┘
```

- **Where it lives (after recon):** the per-effect popover stays as it is, on the mixer strip's MIDI FX section. The "Acts on" switch is a small Input / Playback toggle beside that section's heading, and the heading shows "MIDI FX ▶" in playback mode. "Print MIDI Effects…" goes in the track header's context menu and the Track menu. In input mode it reads "Print MIDI Effects… (needs Playback)" and is disabled; menus have no tooltips.

### Co-Producer

- **`lane.set_input_fx`** gains the Euclidean kind and `acts_on`. It uses the existing ask rules: free on its own tracks, asks on the composer's.
- **New `track.print_midi_fx {seq, lane, range}`:**
  - The new track is an add.
  - Muting the source is a change, so it **asks on the composer's track** and is free on its own.
  - The preview names the new track ("added") and the source's mute.
  - It goes through the shared translator path, so preview equals apply.
- **Read-back:** the chain with `acts_on` and the Euclidean settings appears in the state Co-Producer already reads. Every value round-trips into its command.
- **Manual-check rows** for each of the above.

## File format

- `acts_on` and the Euclidean kind bump the document format to version 15, with a no-op migration (house rule). Old songs open unchanged; saving writes version 15.
- MIDI, DAWproject and AAF exports carry the dry notes. In playback mode the export report notes that MIDI effects were left out.

## Constraints

- **Real-time safety:**
  - No allocation on the audio thread (there is an `rt_alloc_input_fx` test pattern).
  - The Euclidean stage is a fixed-size pattern (at most 32 steps).
- **Proptest:** never overwrite or delete `.proptest-regressions`.
- **Names:** no vendor or DAW names. The effect is called "Euclidean".
- **Platforms:** CI on macOS, Linux and Windows, with `cargo fmt --check` first.

## Left to the builder

- Where in the render path playback events enter the chain, and how note chasing feeds it.
- The offline Print renderer's structure, reusing the chain's code with a simulated clock.
- The exact sheet layout and copy, following existing sheets.
- Test layout.
