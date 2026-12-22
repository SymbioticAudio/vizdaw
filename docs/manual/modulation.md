---
title: Modulation
topic: modulation
commands: [mixer.add_insert, mixer.set_param, mixer.load_preset]
---

# Modulation

## What it is for

Modulation moves a sound with a slow wave: a **Chorus** thickens it, a **Flanger** gives the jet-plane sweep, and a **Phaser** a softer, swirling one. Choose the effect with **Mode**.
Use it on clean guitar, electric piano, pads and synths.

## The panel

The picture shows two sweeps, the left side solid and the right side dashed: of the delay time for the chorus and the flanger, of the centre frequency for the phaser. **Spread** moves the two apart. See [The effect window](built-in-effects.md#the-effect-window).

## Parameters

- **Mode** (ID 1): Chorus (0), Flanger (1) or Phaser (2), default Chorus. Changing it fades over 10 ms.
- **Rate** (ID 2): 0.02 to 10 Hz, default 0.8 Hz. The speed of the sweep.
- **Sync** (ID 3): Off (0) or On (1), default Off. On: one sweep lasts **Division** at the song's tempo, from 0.02 to 10 Hz.
- **Division** (ID 4): the note value with Sync on, default 1/1. The same 14 choices as the Delay, 0 (1/32) to 13 (1/1); see [Divisions](delay.md#divisions).
- **Depth** (ID 5): 0 to 100%, default 50%. How far the sweep goes.
- **Delay** (ID 6): 0.1 to 30 ms, default 12 ms. Chorus and Flanger: the base delay. Short delays flange; longer ones chorus.
- **Feedback** (ID 7): −95 to +95%, default 0%. Feeds the effect back into itself for a sharper, more resonant sound. Negative values give a hollower colour.
- **Stages** (ID 8): 2 (0), 4 (1), 6 (2), 8 (3) or 12 (4), default 6. Phaser only: more stages give more notches.
- **Centre** (ID 9): 100 Hz to 4 kHz, default 800 Hz. Phaser only: the middle of the sweep.
- **Spread** (ID 10): 0 to 100%, default 100%. How far apart the left and right sweeps run: 100% is opposite, for the widest sound; 0% is mono movement.
- **Mix** (ID 11): 0 to 100%, default 50%. The share of effect against the dry sound. At 0% the sound passes through bit for bit; at 100% a chorus becomes vibrato.

Every parameter except **Mode** can be automated. The sweep runs freely: it is not locked to the bar, so it does not restart when you locate. With Sync on, a tempo change moves its speed over 20 ms.

## Presets

- **Classic Chorus:** Chorus at its defaults.
- **Wide Chorus:** Chorus, spread 100%, depth 70%.
- **Jet Flange:** Flanger, delay 2 ms, feedback 60%, rate 0.2 Hz.
- **Slow Phase:** Phaser, rate 0.25 Hz, 6 stages.
- **Vibrato:** Chorus, mix 100%, depth 30%, delay 5 ms.
- **Synced Phase:** Phaser, Sync on, 1/2.

## Latency

None.

## Co-Producer

Co-Producer adds Modulation as `builtin:modulation` with [[cmd:mixer.add_insert]]. It sets the parameters above by ID with [[cmd:mixer.set_param]], such as ID 1 with value 2 for Phaser, and loads a preset by name with [[cmd:mixer.load_preset]].
