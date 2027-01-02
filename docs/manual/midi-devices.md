---
title: MIDI Devices and Setup
topic: midi-devices
commands: [destination.add_midi, destination.edit_midi, destination.set_midi_mix, destination.set_return_latency, destination.measure_return, lane.track_synth, lane.set_mpe, destination.set_mpe, surface.add, surface.remove, surface.learn, surface.unlearn, surface.inject, midi.inject]
---

# MIDI Devices and Setup

## MIDI in

VizDAW listens to every MIDI input your system offers. Each MIDI or instrument track chooses which input it records.
Click the input row in a track header and choose a source and channel, or every source and every channel. Played notes go to the armed tracks, and to step entry when it is on.

## MIDI destinations

A destination is where a MIDI track's notes go: a port and channel of an external MIDI device, the Built-in Synth, or a plug-in instrument.
Choose a track's destination with the "▾" routing row in its header.

## Add an external MIDI device

Choose **New MIDI Destination…** in a track header's menu. Give it a name, choose its MIDI port and a channel from 1 to 16, and choose Add.
[[cmd:destination.add_midi]] does the same by command. On Windows, virtual MIDI ports are not available yet.

## Edit a destination

**Edit Destination…** in the header menu of a track that plays an external device changes its name, port, channel and return latency.
Choose **Measure** to measure the return latency (below). [[cmd:destination.edit_midi]] edits by command.

## MIDI strips in the mixer

Each external MIDI destination has a strip in the mixer, before the buses.
It shows the destination's name and channel, a pan knob (controller 10), a 0–127 volume fader (controller 7) beside a note-activity meter, M (mute the destination's notes) and R (arm the track that plays it). Values not yet set are dimmed. [[cmd:destination.set_midi_mix]] sets volume, pan and mute by command.

## Record a hardware synth's audio: Track Synth

Track Synth sets up an audio track that records what an external synth plays from a MIDI track.
Choose **Track Synth…** in the MIDI track's header menu, then:
- choose the audio input the synth is wired to, and whether it is stereo;
- choose whether to arm the MIDI track too, to record the performance, or leave it playing as it is;
- choose whether to mute the MIDI track after the next recording, so you hear only the audio;
- set or **Measure** the return latency.

[[cmd:lane.track_synth]] does the same by command.

## Return latency

Return latency is the time from VizDAW sending a note to the synth's sound arriving back at the audio input. VizDAW moves the recording earlier by this much so it lines up.
**Measure** plays a test note with the transport stopped and times the return; it takes a few seconds. [[cmd:destination.set_return_latency]] sets it by hand, and [[cmd:destination.measure_return]] measures by command.

## MPE

MPE (MIDI Polyphonic Expression) gives each note its own pitch bend, pressure and timbre, by sending each note on its own channel.
- For an MPE controller, choose an **MPE Input** section in the track's input picker. [[cmd:lane.set_mpe]] sets it by command.
- For an MPE synth, choose an **MPE Output** section in the destination picker. [[cmd:destination.set_mpe]] sets it by command.

Each zone is lower (manager channel 1) or upper (manager channel 16), with a number of member channels and a pitch-bend range. The Piano Roll's expression pane shows and edits per-note values.

## Control surfaces

A control surface is a hardware controller with faders and buttons that drive the mixer and transport.
Set them up in Settings ▸ Surfaces. Choose **Add Surface…**, then the surface's type, its MIDI input and its MIDI output. An extender unit takes its place in the bank group. The tab shows each surface's connection state, and why a silent one is not answering. [[cmd:surface.add]] and [[cmd:surface.remove]] add and remove surfaces by command.

## MIDI learn

MIDI learn links a knob, fader or pad on any MIDI controller to a control or a command.
- **A mixer control:** choose **MIDI Learn** in the control's menu, then move the hardware control. A banner at the top of the mixer shows the learn is waiting; Escape or Cancel stops it.
- **A plug-in parameter:** touch the parameter in the plug-in window, then choose **Learn**.
- **A command:** in Settings ▸ Keys, choose **Learn MIDI** on the command's row, then press a pad or button. Only commands a key can run can be learned. Learn Tap Tempo this way to tap the tempo on a pad; see [Markers and Tempo](markers-and-tempo.md).

[[cmd:surface.learn]] and [[cmd:surface.unlearn]] learn and remove by command. **MIDI Learn Maps…** in a strip name's menu lists the song's learned controls, each with its source, what it drives, its mode and pick-up, and **Remove**. Commands learned to MIDI controls are listed in Settings ▸ Surfaces.

## Test tools

[[cmd:midi.inject]] plays MIDI bytes into VizDAW as if they came from a named source, and [[cmd:surface.inject]] does the same for a control surface. They are for testing and scripts; you do not need them in normal use.
