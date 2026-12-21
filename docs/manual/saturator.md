---
title: Saturator
topic: saturator
commands: [mixer.add_insert, mixer.set_param, mixer.load_preset]
---

# Saturator

## What it is for

The Saturator adds harmonics by driving the sound into a curve, from gentle warmth to hard crunch. Use it to make a bass speak on small speakers, add tape-like weight to drums, or dirty up a synth.

## The panel

The first picture is the curve: what comes out for what goes in. The second is a sine wave before (dashed) and after it. See [The effect window](built-in-effects.md#the-effect-window).

## Parameters

- **Drive** (ID 1): 0 to 36 dB, default 6 dB. How hard the sound is pushed into the curve.
- **Curve** (ID 2): Soft (0), Tape (1), Tube (2) or Hard (3), default Soft. Soft and Tape round the peaks off smoothly; Tube treats the two halves of the wave differently, for even harmonics; Hard clips flat, for crunch.
- **Asymmetry** (ID 3): 0 to 100%, default 0%. Pushes one half of the wave harder than the other, which adds even harmonics.
- **Tone** (ID 4): 1 kHz to 20 kHz, default 20 kHz (off). A low-pass on the driven sound, to soften fizz.
- **Mix** (ID 5): 0 to 100%, default 100%. Blends the driven sound with the dry sound.
- **Output** (ID 6): −24 to +12 dB, default 0 dB. Gain after the curve, to match levels when you compare.
- **Oversampling** (ID 7): Off (0), 2× (1) or 4× (2), default 2×. See below.

Every parameter except **Oversampling** can be automated.

## Oversampling and latency

Driving a sound into a curve makes new, higher harmonics. Those above what the sample rate can hold fold back down as harsh, out-of-tune tones, called aliasing, most at high drive on the Hard curve.
**Oversampling** runs the curve at two or four times the sample rate and filters the extra harmonics away before coming back down, so the top end stays clean.
- **Off:** no extra cost and no delay; the most aliasing.
- **2×:** the default; delays the sound by 15 samples.
- **4×:** the cleanest; delays the sound by 23 samples.

The delay is the same at every sample rate, and VizDAW lines the rest of the mix up with it. Changing Oversampling restarts the effect with its new delay, so it cannot be automated. The dry part of **Mix** is delayed by the same amount, so blending never smears.
At 44.1 kHz the oversampling filters take a little off the very top: just under 1 dB at 18 kHz.

## Presets

- **Warm:** Soft, drive 6 dB.
- **Tape-ish:** Tape, drive 9 dB, tone 12 kHz.
- **Crunch:** Hard, drive 18 dB, mix 70%.
- **Bass Grit:** Tube, drive 12 dB, asymmetry 30%.
- **Lo-Fi-ish:** Hard, drive 24 dB, tone 4 kHz, oversampling Off.

## Latency

Off: none. 2×: 15 samples. 4×: 23 samples.

## Co-Producer

Co-Producer adds the Saturator as `builtin:saturator` with [[cmd:mixer.add_insert]]. It sets the parameters above by ID with [[cmd:mixer.set_param]], such as ID 1 for Drive, and loads a preset by name with [[cmd:mixer.load_preset]].
