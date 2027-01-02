---
title: Built-in Effects
topic: built-in-effects
commands: [mixer.add_insert, mixer.set_param, mixer.load_preset, plugins.show_panels]
---

# Built-in Effects

## What they are

VizDAW comes with ten effects of its own. They need no installing and no scan, and they sound the same on macOS, Linux and Windows, so a song keeps its sound when you move it between systems.
- [Channel EQ](channel-eq.md): a seven-band EQ with high-pass and low-pass filters. It is the EQ new channels get.
- [Reverb](reverb.md): room, hall and plate.
- [Delay](delay.md): echoes in time with the song, with ping-pong.
- [Utility](utility.md): gain, balance, width, mono, polarity and channel swap.
- [Limiter](limiter.md): keeps the master under a ceiling, with true-peak detection.
- [Compressor](compressor.md): evens out levels, and ducks from a key such as a kick.
- [Modulation](modulation.md): chorus, flanger and phaser.
- [Gate](gate.md): silences bleed and noise, or chops a pad from a key.
- [Saturator](saturator.md): warmth to crunch, with oversampling.
- [Looper](looper.md): records what you play and repeats it in layers.

The Looper works differently from the others: it has buttons in place of parameters, so what this page says about the parameter list, presets and automation does not apply to it.

## Add one

Click **+** in a strip's inserts, or **EQ ＋** in its EQ slot. The browser shows the **Built-in** folder first, with one row per effect under VizDAW, in name order. Pick one and its window opens. Search finds them too.
Built-in effects are not listed in the Plugin Manager: they are always there and cannot be turned off. [[cmd:mixer.add_insert]] adds one by command, as `builtin:` and the effect's ID, such as `builtin:reverb`.

## The effect window

A built-in effect opens on its panel: knobs and switches with a picture of what the settings do, under the usual header with **Bypass** and **Learn**. The panel takes its colours, knobs and lettering from the theme you picked, and changes with it.
- Drag a knob up or down. Hold ⌥ (Alt) to move ten times finer. Double-click it for its default. With a knob selected, the arrow keys step it, and ⇧ makes ten steps.
- Drag a round handle on a picture to set what it stands for, such as an EQ band's frequency and gain together. One drag is one undo step. Double-click a handle for its default.
- A control that changes nothing at the current settings is dimmed, such as the Delay's **Time** while **Sync** is on. You can still set it.
- The Compressor, Limiter and Gate show a **GR** meter: how many dB the effect is turning the sound down now.

**Panel | List** at the right of the header switches every built-in effect between its panel and a plain list of its parameters. VizDAW remembers it. [[cmd:plugins.show_panels]] does the same, and you can give it a key.

In the list, each parameter has a row:
- A slider row shows its value with a unit, such as "2.20 s", "4.00 kHz" or "35%".
- Frequency and time sliders move evenly in ratio, so the middle of a 20 Hz to 20 kHz slider is about 632 Hz. Small values get as much travel as large ones.
- A row with a few choices, such as a reverb's model, is a pop-up menu of those choices.
- **Gain Reduction** rows, on the Compressor, Limiter and Gate, show a level bar of how much the effect is turning the sound down. You cannot set them.

Every change is one undo step. [[cmd:mixer.set_param]] sets a parameter by command: give the parameter's ID and its value in the parameter's own range. For a choice, give its number, counting from 0 in the order the menu lists them.

## Presets

The **Preset** menu in the window's header lists the effect's factory presets, and your own below them. Picking a factory preset sets every parameter at once, as one undo step named "Load Preset"; a parameter the preset does not mention goes back to its default. The button shows the preset's name while every value still matches it.
The command [[cmd:mixer.load_preset]] loads a preset by name. A controller's preset buttons step through the same list.
You can save presets of your own too, for these effects and for any other plug-in: see [Presets](presets.md).

## Automation

Every continuous parameter can be automated, and most choices too; each page says which cannot. A choice changes exactly at its automation point and never glides. Lanes show the parameter's own units, such as Hz or ms. See [Automation](automation.md).
The effects smooth every change themselves, so sweeping a frequency or moving a level by hand or by automation never clicks or zips.

## Latency

Only two built-in effects delay the sound, and VizDAW lines the rest of the mix up with them, as for any plug-in.
- The **Limiter** looks 5 ms ahead, always.
- The **Saturator** delays the sound by a few samples when its **Oversampling** is on.

The other eight add no delay. A bypassed effect keeps its latency, so bypassing never shifts the timing.

## Live and bounce sound the same

A built-in effect runs the same code in a bounce as when you play, with nothing random, so a bounce matches what you heard. The Reverb's and Delay's tails fade to true silence, so a bounce that ends on its tail stops cleanly.

## Things to know

- Effects that take a key (the Compressor and the Gate) listen to it only while a sidechain is routed to them; otherwise they listen to their own input. See [Inserts](mixer.md#inserts).
- A song saved with built-in effects opens with the same settings on every system.
