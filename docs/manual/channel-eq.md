---
title: Channel EQ
topic: channel-eq
commands: [mixer.add_insert, mixer.set_param, mixer.set_eq, plugins.default_eq, mixer.load_preset]
---

# Channel EQ

## What it is for

Channel EQ shapes the tone of a track, bus or the master: cut rumble, tame a boxy middle, add presence or air.
It has a high-pass filter, a low shelf, three bell bands (low mid, mid and high mid), a high shelf and a low-pass filter, with input and output gain. It is the EQ that new channels get when **Put an EQ on new channels** is on, on every system. See [The EQ slot](mixer.md#the-eq-slot).
At its default settings Channel EQ passes the sound through bit for bit: a band at 0 dB and a filter that is off do nothing at all.

## The panel

The graph shows the whole EQ's response from 20 Hz to 20 kHz. Drag handles **1** to **5** to set a band's frequency and gain, and **H** or **L** to move a filter that is on. The band you touched last is outlined and its own curve is shaded. **Graph** switches the scale between ±12 and ±24 dB; the wider one comes by itself when a band's gain is over 12 dB. See [The effect window](built-in-effects.md#the-effect-window).

## Parameters

- **Input** (ID 1): −24 to +24 dB, default 0 dB. Gain before the EQ.
- **HPF** (ID 2): Off (0) or On (1), default Off. The high-pass filter, which removes lows below its frequency.
- **HPF Freq** (ID 3): 10 Hz to 2 kHz, default 80 Hz.
- **HPF Slope** (ID 4): 6 dB/oct (0), 12 dB/oct (1), 18 dB/oct (2) or 24 dB/oct (3), default 12 dB/oct. How steeply it cuts.
- **LF Freq** (ID 5): 20 Hz to 1 kHz, default 100 Hz. The low shelf's corner.
- **LF Gain** (ID 6): −24 to +24 dB, default 0 dB.
- **LF Q** (ID 7): 0.3 to 2.0, default 0.707. Higher values give the shelf a sharper knee.
- **LMF Freq** (ID 8): 20 Hz to 2 kHz, default 250 Hz. The low-mid bell's centre.
- **LMF Gain** (ID 9): −24 to +24 dB, default 0 dB.
- **LMF Q** (ID 10): 0.1 to 10, default 1.0. Higher values make a narrower bell.
- **MF Freq** (ID 11): 100 Hz to 8 kHz, default 1 kHz. The mid bell's centre.
- **MF Gain** (ID 12): −24 to +24 dB, default 0 dB.
- **MF Q** (ID 13): 0.1 to 10, default 1.0.
- **HMF Freq** (ID 14): 500 Hz to 20 kHz, default 4 kHz. The high-mid bell's centre.
- **HMF Gain** (ID 15): −24 to +24 dB, default 0 dB.
- **HMF Q** (ID 16): 0.1 to 10, default 1.0.
- **HF Freq** (ID 17): 1 kHz to 20 kHz, default 8 kHz. The high shelf's corner.
- **HF Gain** (ID 18): −24 to +24 dB, default 0 dB.
- **HF Q** (ID 19): 0.3 to 2.0, default 0.707.
- **LPF** (ID 20): Off (0) or On (1), default Off. The low-pass filter, which removes highs above its frequency.
- **LPF Freq** (ID 21): 1 kHz to 20 kHz, default 18 kHz.
- **LPF Slope** (ID 22): 6, 12, 18 or 24 dB/oct (0 to 3), default 12 dB/oct.
- **Output** (ID 23): −24 to +24 dB, default 0 dB. Gain after the EQ.

All parameters can be automated. Frequencies above what the song's sample rate can hold are kept just below it. Turning a filter on or off, or changing its slope, crossfades over 10 ms, so it never clicks.

## Presets

- **Flat:** every setting at its default.
- **Low Cut:** high-pass at 80 Hz, 12 dB/oct.
- **Vocal Presence:** high-pass at 100 Hz; +3 dB at 3 kHz; +2 dB shelf at 10 kHz.
- **Kick Punch:** +4 dB shelf at 60 Hz; −4 dB at 350 Hz; +3 dB at 4 kHz.
- **Bass Clarity:** high-pass at 30 Hz; −3 dB at 250 Hz; +2 dB at 800 Hz.
- **Bright Air:** +4 dB shelf at 12 kHz.
- **Telephone:** high-pass at 400 Hz and low-pass at 3 kHz, both 24 dB/oct; +4 dB at 1.5 kHz.

## Latency

None.

## Co-Producer

Co-Producer adds Channel EQ as `builtin:channel-eq`, in the inserts with [[cmd:mixer.add_insert]] or in the EQ slot with [[cmd:mixer.set_eq]]. [[cmd:plugins.default_eq]] with `builtin:channel-eq` makes it the EQ for new channels.
It sets the parameters above by ID with [[cmd:mixer.set_param]], such as ID 12 for the mid band's gain, and loads a preset by name with [[cmd:mixer.load_preset]].
