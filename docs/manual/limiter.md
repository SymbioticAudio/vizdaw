---
title: Limiter
topic: limiter
commands: [mixer.add_insert, mixer.set_param, mixer.load_preset]
---

# Limiter

## What it is for

The Limiter keeps a signal under a ceiling, most often on the master so a mix never clips. **Input Gain** pushes the level up into it to make a mix louder.
It looks 5 ms ahead, so it turns the level down smoothly before a peak arrives instead of clipping it.

## The panel

The curve shows the level that comes out for each level that goes in. Drag its handle up or down to set **Ceiling**, the dashed line. The **GR** meter shows the gain reduction. See [The effect window](built-in-effects.md#the-effect-window).

## Parameters

- **Input Gain** (ID 1): 0 to +24 dB, default 0 dB. Gain before limiting.
- **Ceiling** (ID 2): −24 to 0 dB, default −1 dB. The output never goes over this.
- **Release** (ID 3): 1 to 1000 ms, default 60 ms. How quickly the level comes back after a peak. Short is louder; long is smoother, with less pumping.
- **True Peak** (ID 4): Off (0) or On (1), default On. See below.
- **Gain Reduction** (ID 5): read only, 0 to −40 dB. How far the Limiter is turning the level down.

Every parameter except **Gain Reduction** can be automated. Switching True Peak crossfades over 10 ms and never changes the latency.

## True peak and sample peak

A digital recording is a row of samples, but the sound wave that a player rebuilds from them can swing higher between two samples. Those in-between peaks are **true peaks**.
- With **True Peak** off, the Limiter holds the samples under the ceiling. The rebuilt wave can still go a little over, so a file at −0.3 dB may clip after conversion to a compressed format or on a cheap player.
- With **True Peak** on, the Limiter also estimates the peaks between samples and holds those under the ceiling, read in dBTP. −1 dBTP is a safe ceiling for streaming and for files that will be converted.

## Presets

- **Master −1 dBTP:** True Peak on, ceiling −1 dB.
- **Master −0.3 dB:** True Peak off, ceiling −0.3 dB.
- **Loud:** input +6 dB, ceiling −0.5 dB, release 30 ms.
- **Safety:** ceiling −0.1 dB, release 200 ms.
- **Gentle:** release 300 ms.

## Latency

The Limiter always delays the sound by its 5 ms look-ahead plus 8 samples: 229 samples at 44.1 kHz, 248 at 48 kHz, 488 at 96 kHz and 968 at 192 kHz. The delay is the same with True Peak on or off.
VizDAW lines the rest of the mix up with it, so playback stays in time. On the master, though, everything you hear comes about 5 ms later, including an input you monitor while recording. Bypassing keeps the delay, so if it bothers you while recording, add the Limiter when you mix instead.

## Co-Producer

Co-Producer adds the Limiter as `builtin:limiter` with [[cmd:mixer.add_insert]]. Its "keep the master from clipping" recipe puts it on the master with the Master −1 dBTP preset; the master is yours, so it asks first. It sets the parameters above by ID with [[cmd:mixer.set_param]], such as ID 2 for Ceiling, loads a preset by name with [[cmd:mixer.load_preset]], and can read Gain Reduction to tell you how hard the Limiter is working.
