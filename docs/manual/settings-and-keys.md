---
title: Settings and Key Bindings
topic: settings-and-keys
commands: [audio.set, keys.save, keys.load, keys.reset]
---

# Settings and Key Bindings

## Open Settings

VizDAW ▸ Settings… opens the Settings window, with one tab per area: Appearance, Editing, Keys, Audio, Recording, Automation, Surfaces, Plug-ins and Co-Producer.
Settings belong to this computer and apply to every song, unless a tab says otherwise.

## Appearance

Appearance chooses the theme and whether strips and tracks show their colour bars. See [Themes](themes.md).

## Editing

Editing sets how nudges move notes, and a few editing defaults.
- **Nudge in Time:** step by a **Note Value** (optionally a triplet) or by a number of **Ticks**.
- **Nudge in Pitch:** by **Semitones** or by **Scale Steps**, with a **Root** and **Scale**. **Follow the sequence's key signature** uses the key set in the sequence instead.
- **Crossfades:** the default crossfade length for new crossfades.
- **External Sample Editor:** the program Region ▸ Open in External Editor uses. **Choose…** picks it; **Clear** goes back to the system's default.

The **Snap audio edits to zero crossings** switch is saved but does not change edits yet.

## Audio

Audio sets the audio input and how VizDAW uses it.
- **Input device:** the device recording comes from. On Linux, if live audio is not available, **No live audio: why** explains what is missing.
- **Software Monitoring:** plays monitored inputs back through their strips, with effects. Turn it off to use your interface's direct monitoring instead.
- **I/O Buffer Size:** 32 to 1024 frames. Smaller is quicker to respond; larger is safer for big songs. It cannot change while recording. The round-trip latency is shown below it.
- **Latency trim:** moves where recorded audio lands, for a device that reports its latency wrongly. **Reset Trim** sets it back to zero.
- **Bounce tail limit:** how long a bounce goes on after the end, up to 30 seconds, while the sound dies away.
- **Streaming:** how much audio is kept in memory and how far ahead the disk is read.

[[cmd:audio.set]] changes these settings by command.

## Recording

- **New Projects:** the sample rate and bit depth new songs use.
- **New Documents:** the count-in, pre-roll, MIDI passes as takes, and the monitoring of new tracks (Auto, Input or Off) for new songs. Open songs keep their own options.
- **Disk:** VizDAW warns when less than 1 GB is free and stops recording below 100 MB.

See [Recording](recording.md).

## Automation, Surfaces, Plug-ins and Co-Producer

- **Automation:** what happens after Write, the Touch return time and thinning. See [Automation](automation.md).
- **Surfaces:** control surfaces and commands learned to MIDI controls. See [MIDI Devices and Setup](midi-devices.md).
- **Plug-ins:** which plug-in formats are used, and the EQ for new channels. See [Instruments and Plug-ins](instruments-and-plug-ins.md).
- **Co-Producer:** the switch, approvals, copies and time records. See [Co-Producer](co-producer.md).

## Key bindings

Settings ▸ Keys lists every command, grouped by menu, with its key. Every menu item and many commands with no menu item can have a key.
- Click a command's key to record a new one, then press the keys. If the key is already used, VizDAW asks whether to **Replace** it or **Cancel**.
- **Learn MIDI** links the command to a MIDI pad or button instead.
- **Reset** on a row puts that command's default key back.
- **Number keys always go to locators (step entry uses the keypad)** keeps the number row for locators during step entry.

Some commands in the list take values, such as a track or an amount. They are listed so you can find them, but a key cannot supply their values.

## Save and load key bindings

Your key bindings can be saved to a file and loaded on another computer.
- **Save…** writes them to a `.vizkeys` file ([[cmd:keys.save]]).
- **Load…** replaces your bindings with a file's ([[cmd:keys.load]]).
- **Reset All** puts every default back ([[cmd:keys.reset]]).

## Keyboard Shortcuts

Help ▸ Keyboard Shortcuts ([[cmd:help.shortcuts]]) shows every key binding in effect, including your own. The shortcuts in this manual always show your current keys. See [Help and the Manual](help.md).

## Modifier keys on each system

This manual names the macOS keys. On Linux and Windows, Command is Ctrl and Option is Alt. On Linux, many window managers use Alt-drag to move windows; set yours to use the Super key instead so Option-drags reach VizDAW.

## About and licences

VizDAW ▸ About VizDAW shows the version. VizDAW ▸ Licences… lists the open-source parts VizDAW uses and their licences.
