---
title: Gate
topic: gate
commands: [mixer.add_insert, mixer.set_param, mixer.set_sidechain, mixer.load_preset]
---

# Gate

## What it is for

The Gate silences a sound when it falls below a threshold: the bleed between tom hits, the hiss between phrases. At a low **Ratio** it is a gentle expander that only lowers quiet parts.
It can also listen to another track, its **key**, and open only when the key plays. That is how a pad is chopped into a rhythm by a hi-hat.

## The panel

The curve shows the level that comes out for each level that goes in while the gate is closed. The shaded band is the hysteresis: an open gate closes at its left edge. Drag the handle left or right to set **Threshold**. The **GR** meter shows the gain reduction. See [The effect window](built-in-effects.md#the-effect-window).

## Parameters

- **Threshold** (ID 1): −90 to 0 dB, default −40 dB. The gate opens when the level reaches this.
- **Hysteresis** (ID 2): 0 to 12 dB, default 3 dB. The gate closes only below Threshold minus this, so a level hovering near the threshold does not chatter.
- **Ratio** (ID 3): 1:1 to 100:1, default 10:1. How steeply levels below the threshold are turned down. 100:1 is a hard gate; 2:1 a gentle expander.
- **Range** (ID 4): 0 to 90 dB, default 60 dB. The most the gate turns down when closed. A smaller range lets some sound through.
- **Attack** (ID 5): 0.01 to 100 ms, default 1 ms. The time to open fully, from closed to full level.
- **Hold** (ID 6): 0 to 2000 ms, default 50 ms. How long the level must stay below the closing point before the gate starts to close.
- **Release** (ID 7): 1 to 3000 ms, default 150 ms. The time to close fully, from full level down to the range.
- **SC High-Pass** (ID 8): 20 Hz to 2 kHz, default 20 Hz (off). Keeps lows out of the detector.
- **SC Low-Pass** (ID 9): 1 kHz to 20 kHz, default 20 kHz (off). Keeps highs out of the detector, such as cymbal bleed on a tom.
- **Gain Reduction** (ID 10): read only, 0 to −90 dB. How far the Gate is turning the level down.

Every parameter except **Gain Reduction** can be automated.
A new gate starts closed, so playback never starts with a burst of noise. Both sides are gated together, by whichever is louder.

## Gate a pad from a hi-hat track

1. Put a Gate on the pad's strip and load the **Keyed Trance Gate** preset.
2. In the Gate's insert menu, choose **Sidechain ▸** and the hi-hat's strip.
3. Play: the pad opens on each hat and shuts between them. Lengthen **Release** for softer chops.

The key is the hi-hat strip's post-fader output. [[cmd:mixer.set_sidechain]] routes the key by command.
While no sidechain is routed, the Gate listens to its own input.

## Presets

- **Drum Gate:** −30 dB, hold 20 ms, release 80 ms.
- **Noise Gate:** −50 dB, range 40 dB.
- **Gentle Expander:** ratio 2:1, range 15 dB.
- **Keyed Trance Gate:** −30 dB, attack 0.1 ms, hold 0 ms, release 30 ms. Needs a key.

## Latency

None.

## Co-Producer

Co-Producer adds the Gate as `builtin:gate` with [[cmd:mixer.add_insert]]. It routes a key with [[cmd:mixer.set_sidechain]], sets the parameters above by ID with [[cmd:mixer.set_param]], such as ID 1 for Threshold, and loads a preset by name with [[cmd:mixer.load_preset]].
