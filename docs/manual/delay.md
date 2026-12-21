---
title: Delay
topic: delay
commands: [mixer.add_insert, mixer.set_param, mixer.load_preset]
---

# Delay

## What it is for

Delay repeats a sound as echoes: a quick slapback on a vocal, dotted-eighth echoes on a guitar, or long throws at the end of a phrase.
With **Sync** on, the echoes follow the song's tempo. **Ping-Pong** bounces them between left and right.

## The panel

The picture shows the echoes, the left side up and the right side down, over beats with **Sync** on and over seconds with it off. A bar's height is its level, down to −60 dB. Pick the division in the grid: dotted, straight or triplet notes. See [The effect window](built-in-effects.md#the-effect-window).

## Parameters

- **Sync** (ID 1): Off (0) or On (1), default On. On: the echo time is a note value at the song's tempo. Off: it is **Time** in ms.
- **Division** (ID 2): the note value with Sync on, default 1/4. See the list below.
- **Time** (ID 3): 1 to 4000 ms, default 375 ms. The echo time with Sync off.
- **Feedback** (ID 4): 0 to 95%, default 35%. How much of each echo comes back as the next. Higher means more repeats.
- **Mix** (ID 5): 0 to 100%, default 25%. The share of echoes against the dry sound. At 0% the sound passes through bit for bit.
- **Ping-Pong** (ID 6): Off (0) or On (1), default Off. The input, summed to mono, starts on the left, and each repeat crosses to the other side.
- **Low Cut** (ID 7): 20 Hz to 2 kHz, default 80 Hz. Thins each repeat.
- **High Cut** (ID 8): 1 kHz to 20 kHz, default 8 kHz. Darkens each repeat.
- **Mod Rate** (ID 9): 0.05 to 5 Hz, default 0.5 Hz. The speed of a slow wobble in the echo time, like tape.
- **Mod Depth** (ID 10): 0 to 100%, default 0%. How far the wobble goes, up to 5 ms.

All parameters can be automated.
The cuts sit in the feedback loop: the first echo is the sound itself, and each repeat after it is thinner and darker than the one before, as on a tape echo.

## Divisions

The **Division** choices, with the number to use by command:
- 0 1/32, 1 1/16 triplet, 2 1/16, 3 1/16 dotted;
- 4 1/8 triplet, 5 1/8, 6 1/8 dotted;
- 7 1/4 triplet, 8 1/4, 9 1/4 dotted;
- 10 1/2 triplet, 11 1/2, 12 1/2 dotted;
- 13 1/1.

The menu and Co-Producer show them in these plain words, such as "1/8 dotted".

## Sync and tempo changes

With Sync on, the echo time is worked out from the tempo at each moment of the song, so echoes stay in time through tempo changes.
- When the time changes by up to a quarter of a second, it glides, like tape: the pitch of the echoes bends a little, never backwards, and settles within half a second.
- A bigger jump crossfades from the old echo time to the new one over 30 ms, with no click.
- Locating or looping does not clear the echoes that are still sounding.

## The 4-second ceiling

An echo is at most 4 seconds long. A synced time longer than that, such as 1/1 below 60 bpm, is held at 4 seconds. Every division is exact at 60 bpm and above.

## Presets

- **Slapback:** Sync off, 110 ms, feedback 10%, mix 25%.
- **Quarter:** Sync on, 1/4, feedback 35%.
- **Dotted Eighth:** Sync on, 1/8 dotted, feedback 40%.
- **Ping-Pong Eighths:** Sync on, 1/8, Ping-Pong on.
- **Tape Echo:** Sync off, 320 ms, feedback 50%, low cut 150 Hz, high cut 3.5 kHz, mod 0.4 Hz at 30%.
- **Long Throw:** Sync on, 1/2, feedback 55%, mix 20%.

## Latency

None. The echoes fade to true silence, so bounces end cleanly.

## Co-Producer

Co-Producer adds the Delay as `builtin:delay` with [[cmd:mixer.add_insert]], often on a bus at Mix 100% that feeds a reverb. It sets the parameters above by ID with [[cmd:mixer.set_param]], such as ID 2 with value 6 for 1/8 dotted, and loads a preset by name with [[cmd:mixer.load_preset]].
