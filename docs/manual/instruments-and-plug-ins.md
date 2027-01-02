---
title: Instruments and Plug-ins
topic: instruments-and-plug-ins
commands: [window.plugin_manager, plugins.rescan, plugins.set_enabled, track.new_plugin_instrument, track.set_instrument, destination.set_sound, mixer.set_param]
---

# Instruments and Plug-ins

## The Built-in Synth

The Built-in Synth is VizDAW's own instrument. Every new instrument track plays it until you choose a plug-in.
It has five sounds: Piano, Bass, Pad, Lead and Drums. Double-click the Built-in Synth slot on a strip to open its window and choose a sound. Every track that plays the same Built-in Synth changes with it. [[cmd:destination.set_sound]] chooses the sound by command.

## Use a plug-in instrument

Click an instrument strip's instrument slot to open the instrument menu, and pick a plug-in. It replaces the instrument and opens its window.
- The mixer bar's **Instruments ▸ New Plugin Instrument…** makes a new instrument track on a plug-in you choose. [[cmd:track.new_plugin_instrument]] does the same by command.
- [[cmd:track.set_instrument]] gives a MIDI track that has no instrument yet the Built-in Synth or a plug-in instrument. Co-Producer uses it after a stems import.

## Add an effect

Effects go in a strip's inserts or its EQ slot. Click **+** in the inserts, or **EQ ＋**, to open the browser. See [The Mixer](mixer.md).
The right pane's **Plug-ins** view is the same browser at full height: a pick goes on the end of the focused strip's inserts.

## The plug-in browser

The browser has a **Search** field at the top, then the **Built-in** folder, then one folder per plug-in format, each with a section per maker.
The Built-in folder holds VizDAW's own effects: Channel EQ, Compressor, Delay, Gate, Limiter, Looper, Modulation, Reverb, Saturator and Utility. They are always there, on every system, and need no scan. See [Built-in Effects](built-in-effects.md).
Click a folder to open or close it; VizDAW remembers which are open. Typing in Search shows matches from every format. Click a row to pick it, or press Return when the search leaves one row. Escape closes the browser.

## Plug-in windows

Each plug-in has a window with its own editor. Double-click an insert, or choose Open in its menu.
- **Bypass** at the top bypasses the plug-in, as one undo step.
- **Learn** links the parameter you last touched to a MIDI control. See [MIDI Devices and Setup](midi-devices.md).
- **Preset** lists the plug-in's presets and loads the one you pick. See [Presets](presets.md).
- When a plug-in has no editor of its own, or none can be shown, the window lists its parameters with sliders instead.
- VizDAW's built-in effects open on their own panels. **Panel | List** in the header switches to a list of parameters. See [The effect window](built-in-effects.md#the-effect-window).

Close the window with its close button or the close-window key. On Linux, plug-in editors run under X11 or XWayland. [[cmd:mixer.set_param]] sets a plug-in parameter by command.

## Presets

You can save the sound of any plug-in as a preset and load it in every song. See [Presets](presets.md).

## The Plugin Manager

[[cmd:window.plugin_manager]] opens the Plugin Manager, which lists every plug-in VizDAW has found. The built-in effects are not listed there: they cannot be scanned or turned off.
- The table shows On, Name, Maker (Vendor), Format, Version, Type (Effect or Instrument) and Status. Hover a row to see its file path.
- **On** turns a plug-in on or off. Turning one off unloads it from every open song at once; its settings in each song are kept. [[cmd:plugins.set_enabled]] does the same by command.
- **Rescan Selected** and **Rescan All** scan again. [[cmd:plugins.rescan]] scans new or changed plug-ins, or all of them.
- **Clear Blocklist** gives plug-ins that failed their scan another chance.
- **Reveal** shows the selected plug-in's file in your file manager.
- The format picker and the search field narrow the list.

## Plug-in status

- **Blocklisted:** the plug-in failed or crashed its scan. The reason is shown. Clear Blocklist to try again.
- **Missing:** a song uses it but it is not installed.
- **Not validated:** it has not passed its scan yet.
- **Disabled:** turned off in the Plugin Manager.
- **Off in Settings:** its format is switched off in Settings ▸ Plug-ins.

## Settings ▸ Plug-ins

- A switch for each plug-in format. Plug-ins of a format that is off are not scanned or offered, but songs that use them still load them.
- **Put an EQ on new channels** and **EQ for new channels**. See [The Mixer](mixer.md).
- On macOS, a button installs the bundled EQ for other apps, so songs you take to other programs keep their EQ settings. The command `plugins.install_multiq` does the same, but only builds that include the bundled EQ register it, so it is not listed with the other commands.
