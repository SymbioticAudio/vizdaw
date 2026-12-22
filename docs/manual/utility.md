---
title: Utility
topic: utility
commands: [mixer.add_insert, mixer.set_param, mixer.load_preset]
---

# Utility

## What it is for

Utility is a set of small fixes: trim a level, balance left against right, narrow or widen the stereo image, check a mix in mono, flip polarity, swap channels or remove a DC offset.
At its default settings it passes the sound through bit for bit.

## The panel

The fan shows the stereo width, with the normal width dashed. Its line is the balance: drag its handle left or right to set it. See [The effect window](built-in-effects.md#the-effect-window).

## Parameters

- **Gain** (ID 1): −60 to +24 dB, default 0 dB.
- **Balance** (ID 2): −100% (left) to +100% (right), default 0%. Turns one side down to favour the other.
- **Width** (ID 3): 0 to 200%, default 100%. 0% is mono, 100% unchanged, 200% twice as wide.
- **Mono** (ID 4): Off (0) or On (1), default Off. Sums both sides to mono.
- **Invert Left** (ID 5): Off (0) or On (1), default Off. Flips the left side's polarity.
- **Invert Right** (ID 6): Off (0) or On (1), default Off. Flips the right side's polarity.
- **Swap** (ID 7): Off (0) or On (1), default Off. Swaps left and right.
- **Channel Mode** (ID 8): Stereo (0), Mid Only (1) or Side Only (2), default Stereo. Mid Only keeps what both sides share; Side Only keeps only their difference.
- **DC Filter** (ID 9): Off (0) or On (1), default Off. Removes a DC offset with a gentle high-pass at 5 Hz.

All parameters can be automated. They act in this order: Swap, Invert, Channel Mode, Width, Mono, Balance, Gain, DC Filter.

## Balance is not pan

**Balance** is unity at centre: at 0% both sides pass at full level, and moving it only turns the far side down. At +100% the left side is silent and the right is untouched.
The strip's **Pan** is different: it is constant power, so at centre each side is 3 dB down. Use Balance to correct a stereo recording that leans to one side without changing its level.

## Presets

- **Mono:** Mono on.
- **Swap L/R:** Swap on.
- **Flip Polarity:** both sides inverted.
- **−6 dB Pad:** gain −6 dB.
- **Mid Only:** Channel Mode Mid Only.
- **Side Only:** Channel Mode Side Only.
- **Wide:** width 150%.

## Latency

None.

## Co-Producer

Co-Producer adds Utility as `builtin:utility` with [[cmd:mixer.add_insert]]. It sets the parameters above by ID with [[cmd:mixer.set_param]], such as ID 4 with value 1 for Mono, and loads a preset by name with [[cmd:mixer.load_preset]].
