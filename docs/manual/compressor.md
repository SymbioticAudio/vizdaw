---
title: Compressor
topic: compressor
commands: [mixer.add_insert, mixer.set_param, mixer.set_sidechain, mixer.load_preset]
---

# Compressor

## What it is for

The Compressor turns loud parts down so a part sits steadily in the mix: an even vocal, a glued drum bus, a tighter bass.
It can also listen to another track, its **key**, and turn this one down whenever the key is loud. That is how a pad ducks under a kick.
Both sides are compressed together, by whichever is louder, so the stereo image stays put.

## The panel

The curve shows the level that comes out for each level that goes in, with the makeup gain. Drag its handle left or right to set **Threshold**. The **GR** meter shows the gain reduction. See [The effect window](built-in-effects.md#the-effect-window).

## Parameters

- **Threshold** (ID 1): −60 to 0 dB, default −20 dB. Levels above this are turned down.
- **Ratio** (ID 2): 1:1 to 30:1, default 4:1. How hard: at 4:1, 4 dB over the threshold comes out 1 dB over.
- **Knee** (ID 3): 0 to 24 dB, default 6 dB. How gently compression starts around the threshold. 0 is a hard knee.
- **Attack** (ID 4): 0.01 to 300 ms, default 10 ms. How quickly it turns down. Slower lets the front of a drum hit through.
- **Release** (ID 5): 1 to 3000 ms, default 100 ms. How quickly it lets go.
- **Makeup** (ID 6): −40 to +40 dB, default 0 dB. Gain after compression, to bring the level back up.
- **Auto Makeup** (ID 7): Off (0) or On (1), default Off. Adds makeup gain to match the threshold and ratio, half the reduction a full-scale signal would get.
- **Detector** (ID 8): Peak (0) or RMS (1), default Peak. Peak reacts to every transient; RMS follows the average loudness, which sounds smoother.
- **SC High-Pass** (ID 9): 20 to 500 Hz, default 20 Hz (off). Keeps lows out of the detector, so a bass line does not pump the whole mix.
- **Mix** (ID 10): 0 to 100%, default 100%. Blends the compressed sound with the dry sound, for parallel compression.
- **Gain Reduction** (ID 11): read only, 0 to −40 dB. How far the Compressor is turning the level down.

Every parameter except **Gain Reduction** can be automated.

## Duck a pad from the kick

1. Put a Compressor on the pad's strip and load the **Sidechain Pump** preset.
2. In the Compressor's insert menu, choose **Sidechain ▸** and the kick's strip.
3. Play: the pad dips on every kick and swells back between them. Adjust **Threshold** for depth and **Release** for how quickly it swells back.

The key is the kick strip's post-fader output, so the kick's fader changes how deep the ducking is. [[cmd:mixer.set_sidechain]] routes the key by command.
While no sidechain is routed, the Compressor listens to its own input. When you remove the key, it goes back to its own input within 10 ms.

## Presets

- **Gentle Bus:** −18 dB, 2:1, attack 30 ms, release 200 ms, Auto Makeup on.
- **Vocal:** −24 dB, 3:1, attack 5 ms, release 100 ms.
- **Drum Smash:** −30 dB, 10:1, attack 1 ms, release 60 ms, mix 50%.
- **Bass Glue:** −20 dB, 4:1, attack 20 ms, release 150 ms.
- **Sidechain Pump:** −30 dB, 8:1, attack 1 ms, release 150 ms. Needs a key.

## Latency

None.

## Co-Producer

Co-Producer adds the Compressor as `builtin:compressor` with [[cmd:mixer.add_insert]], for example on a drum bus, or on a parallel bus with Drum Smash at Mix 100%. It routes a key with [[cmd:mixer.set_sidechain]], sets the parameters above by ID with [[cmd:mixer.set_param]], such as ID 1 for Threshold, and loads a preset by name with [[cmd:mixer.load_preset]]. It can read Gain Reduction to tell you, say, that the Compressor is taking off about 4 dB.
