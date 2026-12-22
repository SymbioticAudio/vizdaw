---
title: Reverb
topic: reverb
commands: [mixer.add_insert, mixer.set_param, mixer.load_preset]
---

# Reverb

## What it is for

Reverb puts a sound in a space: a small room, a concert hall or a bright metal plate.
The usual way is one Reverb on a bus at **Mix** 100%, with sends from the tracks that need it, so they share one space. On a single track, keep **Mix** lower to blend the space with the dry sound.

## The panel

The graph shows the tail falling to −60 dB after the pre-delay. The dashed line is the tail at 8 kHz, which **HF Damping** shortens. Drag the handle left or right to set **Decay**. See [The effect window](built-in-effects.md#the-effect-window).

## Parameters

- **Model** (ID 1): Room (0), Hall (1) or Plate (2), default Room. The kind of space. Changing it fades the old tail out and the new model in, so the tail is cut short rather than doubled.
- **Mix** (ID 2): 0 to 100%, default 30%. The share of reverb against the dry sound. At 0% the sound passes through bit for bit.
- **Pre-Delay** (ID 3): 0 to 250 ms, default 10 ms. A gap before the reverb starts, which keeps the dry attack clear.
- **Decay** (ID 4): 0.1 to 20 s, default 1.5 s. How long the tail takes to fade by 60 dB.
- **Size** (ID 5): 0 to 100%, default 50%. How big the space is.
- **HF Damping** (ID 6): 1 kHz to 20 kHz, default 6 kHz. Highs above this fade faster, as in a real room. Lower is darker.
- **Diffusion** (ID 7): 0 to 100%, default 70%. Low values let single echoes through; high values smear them into a smooth wash.
- **Width** (ID 8): 0 to 100%, default 100%. At 0% the reverb is mono.
- **Low Cut** (ID 9): 20 Hz to 1 kHz, default 20 Hz. Removes lows from the reverb so it does not muddy the mix.

Every parameter except **Model** can be automated.

## Presets

- **Small Room:** Room, decay 0.6 s, size 30%.
- **Big Room:** Room, decay 1.4 s, size 80%.
- **Hall:** Hall, decay 2.2 s.
- **Long Hall:** Hall, decay 4.5 s, pre-delay 30 ms.
- **Bright Plate:** Plate, decay 1.8 s, damping 12 kHz.
- **Dark Plate:** Plate, decay 2.5 s, damping 3.5 kHz.
- **Short Ambience:** Room, decay 0.3 s, diffusion 90%, mix 20%.

The presets leave **Mix** at 30% (20% for Short Ambience). On a reverb bus, set **Mix** to 100% after loading one.

## Latency

None. The tail fades to true silence, so bounces end cleanly.

## Co-Producer

Co-Producer adds the Reverb as `builtin:reverb` with [[cmd:mixer.add_insert]], usually on a new reverb bus at Mix 100%. It sets the parameters above by ID with [[cmd:mixer.set_param]], such as ID 4 for Decay, and loads a preset by name with [[cmd:mixer.load_preset]].
