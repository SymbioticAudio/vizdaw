---
title: The Mixer
topic: mixer
commands: [window.mixer, mixer.new_bus, mixer.remove_bus, mixer.rename_strip, mixer.set_colour, mixer.make_mine, mixer.set_strip, mixer.set_output, mixer.add_send, mixer.set_send, mixer.remove_send, mixer.add_insert, mixer.remove_insert, mixer.move_insert, mixer.replace_insert, mixer.set_bypass, mixer.set_eq, mixer.set_sidechain, mixer.reset_loudness, plugins.new_channel_eq, plugins.default_eq]
---

# The Mixer

## Where the mixer is

The mixer shows one channel strip for each audio path: audio tracks, instruments, buses and the master. External MIDI devices get strips too.
You can see it in four places:
- the **Mix view**: choose Mix in the Main View picker, or View ▸ Mix View;
- the **bottom pane** of the Arrange view: choose Mixer in its picker;
- its own window: [[cmd:window.mixer]] opens "Mixer — <song>". It has no transport bar of its own: press Space there to play and stop, as in the song window;
- the left pane's **Channel Strip**, which shows the focused track's strip alone.

## Channels of hidden tracks

When you hide a track ([[cmd:track.hide]]), its channel leaves the mixer too. It still plays, and comes back when you show the track. See [Tracks](tracks.md).
- A channel stays while any track you can see plays it, in this sequence or another. Notes, drum rows and step patterns set to play another instrument count too.
- A track that uses another sequence plays all of that sequence's tracks, so while you can see it, their channels stay. Hiding a track inside such a sequence does not take its channel out of the mixer.
- Buses, VCAs, the master and channels that no track plays never hide. An instrument's extra outputs hide with it.
- A channel is deselected when it hides, so what you do to the selected strips leaves it alone. **Set All Strips to ▸** leaves it out too, and the status line says how many were left out. The **Instruments** menu does not list a hidden track's instrument.
- On a channel that a hidden and a visible track share, R, I, the input and the MIDI effects are the visible track's. When only a hidden track of this sequence plays it, the input, I and the MIDI effects are not offered unless the left pane shows that track, and R brings the track back.
- With a hidden track selected in its editor, a pick in the **Plug-ins** pane goes on its channel only while the left pane shows that channel.
- Its group and its VCAs still move it, and a MIDI controller still has every channel.

## The mixer bar

The bar above the strips shows the DSP load and has four buttons.
- **Add Bus** adds an empty bus.
- **Add VCA** makes a VCA of the selected strips, or an empty VCA when none are selected.
- **Add Track** offers New Audio Track, New Instrument Track and New MIDI Track.
- **Instruments** offers New Plugin Instrument…, which makes a new instrument track on a plug-in you choose, and one item per existing instrument destination to change its plug-in.

## A channel strip, top to bottom

- **Header:** a colour bar, the name and the kind. Click to select the strip; Shift-click or Command-click (Ctrl-click) adds or removes strips. Double-click the name to rename it.
- **Instrument slot** (instrument strips): the Built-in Synth or a plug-in instrument.
- **EQ slot:** the strip's EQ.
- **Inserts:** effect plug-ins, in the order they process.
- **MIDI FX** (MIDI and instrument tracks): see [MIDI Effects](midi-effects.md).
- **Sends:** level knobs to buses.
- **Output:** where the strip goes, "→ Master" or a bus.
- **Pan**, the **fader** with its scale and meter, and the **level box**.
- **M S R I:** mute, solo, record arm and input monitor.
- **Automation mode.** See [Automation](automation.md).

The master strip has no sends, output, pan or solo. It shows the mix's loudness instead. A strip that is silent because others are soloed is dimmed.

## The master's loudness

While the song plays, the master strip shows how loud the mix is:
- **Integrated:** the whole of what has played, in LUFS. Quiet gaps are left out. Compare this one with a target, such as -14 LUFS for music streaming.
- **Short-term:** the last 3 seconds, in LUFS.
- **Momentary:** the last 0.4 seconds, in LUFS.
- **True peak:** the highest peak, in dBTP, counting peaks that fall between samples. It turns red over 0: the mix can then distort when it is played or converted.

The readings are of the master after its fader, without the metronome. Each Play starts them afresh, and Integrated and True peak stay after you stop. Going round a loop does not start them afresh. Click them to start afresh at any time, or use [[cmd:mixer.reset_loudness]].

Bounce measures the finished file, and can bring it to a target. See [Import and Export](import-and-export.md).

## Faders, knobs and level boxes

Drag a fader up or down. Hold Option (Alt on Linux and Windows) for fine moves. Double-click it for 0 dB.
Click a level box to type a value, such as "-6.5", and press Return. A value VizDAW cannot read leaves the old one and shows a hint in the status line.
[[cmd:mixer.set_strip]] sets a strip's level, pan, mute and solo by command.

## The strip name menu

Right-click a strip's name, or click it, for its menu.
- **Rename…** ([[cmd:mixer.rename_strip]] by command).
- **Make Mine**, on a strip Co-Producer added ([[cmd:mixer.make_mine]]). Only you can run it.
- **Set All Strips to ▸** an automation mode.
- **Remove Bus**, on a bus ([[cmd:mixer.remove_bus]]).
- **Colour ▸** None or one of eight colours ([[cmd:mixer.set_colour]]). A track and its strip share the colour. Settings ▸ Appearance can hide the colour bars.
- **Group**, **Ungroup**, **New VCA from Selection**, **Assign to VCA ▸** and **Remove from VCA ▸**. See [Groups and VCAs](groups-and-vcas.md).
- **MIDI Learn Maps…**: the song's MIDI-learned controls. See [MIDI Devices and Setup](midi-devices.md).

## Buses and outputs

A bus is a strip that other strips feed, through their output or through sends. Use one for a shared reverb, or to mix drums together.
- **Add Bus** on the mixer bar, or **New Bus** in a send menu, makes one. [[cmd:mixer.new_bus]] makes one by command, optionally with a send from a strip.
- The **output** menu sends a strip to Master or to a bus. [[cmd:mixer.set_output]] does the same by command.

## Sends

A send feeds a copy of a strip's signal to a bus, at its own level.
- The **Send** menu adds a send to any bus the strip may feed, or makes a New Bus for it.
- A send's own menu has **Pre-Fader** (the send is taken before the fader, marked PRE), **On**, **MIDI Learn** and **Remove Send**.
- Turn the send's knob, or type in its level box.

By command: [[cmd:mixer.add_send]], [[cmd:mixer.set_send]] and [[cmd:mixer.remove_send]].

## Inserts

An insert is an effect plug-in on the strip. Signal passes through the inserts from top to bottom.
- Click **+** to open the effect browser and pick one. The new insert's window opens.
- Drag an insert up or down to reorder it.
- Click an insert's dot to bypass it or turn it back on.
- Double-click an insert, or choose **Open**, to open its window.
- An insert's menu has **Open**, **Bypass** (or **Turn On**), **Sidechain ▸** for plug-ins with a sidechain input, and **Remove**.

By command: [[cmd:mixer.add_insert]], [[cmd:mixer.remove_insert]], [[cmd:mixer.move_insert]], [[cmd:mixer.replace_insert]] and [[cmd:mixer.set_bypass]]. [[cmd:mixer.set_sidechain]] feeds another strip's post-fader output into an insert's sidechain input.

## The EQ slot

Each strip has one EQ slot, above the inserts. Click it to open the EQ's window.
Its menu has **Open**, **Replace…**, **Bypass** (or **Turn On**) and **Remove EQ**. An empty slot shows **EQ ＋**: click it to choose an EQ. [[cmd:mixer.set_eq]] sets or removes it by command.
Any effect can go in the slot. VizDAW's own is [Channel EQ](channel-eq.md), which is the same on every system.

## An EQ on every new channel

New channels, buses and the master of new songs can start with an EQ in their EQ slot.
Turn this on with **Put an EQ on new channels** in Settings ▸ Plug-ins, and choose which EQ under it. Songs you already have are not changed. [[cmd:plugins.new_channel_eq]] and [[cmd:plugins.default_eq]] set the same two settings by command.
- **Channel EQ** is the default, on macOS, Linux and Windows alike. It is also what new channels get when the EQ you chose is not available; the status line says so.
- **Multi-Q**, the bundled EQ, is an extra choice on macOS and Linux, where it is installed with VizDAW. Any installed EQ plug-in can be chosen too.

## Songs with Multi-Q on Windows

Multi-Q is not available on Windows. A song that uses Multi-Q opens on Windows with that slot passing audio unchanged; its settings are kept. Saving keeps them too, so the song sounds as before when you open it again on macOS or Linux.
Use **Replace…** to put Channel EQ there. It starts flat: VizDAW never converts one EQ's settings to another's.
