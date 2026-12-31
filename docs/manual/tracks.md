---
title: Tracks
topic: tracks
commands: [track.new_audio, track.new_instrument, track.new_midi, track.duplicate, track.delete, track.rename, track.select_previous, track.select_next, track.make_mine, ui.track_height, track.set_flags, transport.arm_previous, transport.arm_next, lane.set_input, lane.set_monitor, lane.set_output, lane.set_destination, lane.set_play_quantize, lane.set_play_shift, track.choose_take, track.rename_take, track.delete_take]
---

# Tracks

## Three kinds of track

A track holds one part of the song: audio, or MIDI that plays an instrument or an external device.
- **Audio track:** records and plays audio regions through its own mixer channel.
- **Instrument track:** plays its MIDI through the Built-in Synth or a plug-in instrument.
- **MIDI track:** plays its MIDI to an external MIDI device, or to nothing yet.

The icon at the left of the track header shows the kind. An empty track with no routing takes either kind: the first thing you put on it decides.

## Make a track

[[cmd:track.new_audio]], [[cmd:track.new_instrument]] and [[cmd:track.new_midi]] add a track below the selected one, or at the end.
The **+ Add Track** row under the last track header, and the mixer's Add Track menu, offer the same three. New tracks are named "Audio 1", "Inst 1", "MIDI 1" and so on. Each new audio track gets its own mixer channel. A new instrument track plays the Built-in Synth.

## Duplicate, rename and delete

- [[cmd:track.duplicate]] copies the selected track with its events and settings, just below it.
- [[cmd:track.rename]] renames the selected track. You can also double-click the name in the track header.
- [[cmd:track.delete]] deletes the selected track and what is on it. Undo brings it back.

To turn a track into audio on a new track, see [Bounce in Place](bounce-in-place.md).

## Move between tracks

[[cmd:track.select_previous]] and [[cmd:track.select_next]] select the track above or below while the Arrange window has the keyboard. The view scrolls to the track, and the left pane's channel strip follows. In an editor, a text field or a slider, the arrow keys keep their own job.

## The track header

Each track header shows, from left to right: the kind icon, the name, the monitor button, and M (mute), S (solo) and R (record arm).
- Under them is the **input row**. Click it to choose what the track records.
- An **input meter** with a clip mark runs along the bottom.
- The **routing row** shows "→ output" for an audio track or "▾ destination" for a MIDI or instrument track. Click it to choose another.
- The **Automation** button opens the track's automation lanes. See [Automation](automation.md).

Click a header to select the track. Shift-click, or Command-click (Ctrl-click on Linux and Windows), adds or removes a track.

## Make a track taller

Drag the lower edge of a track header to make its row taller, for a closer look at its regions; double-click the edge for the usual height. Each track's height is kept with the song. [[cmd:ui.track_height]] sets it by command, for Co-Producer and scripts.

## Mute and solo

M mutes a track and S solos it. A soloed track silences every track that is not soloed.
[[cmd:track.set_flags]] sets mute and solo by command, for Co-Producer and scripts.

## Arm a track for recording

R arms a track, so the next recording goes onto it.
[[cmd:transport.arm_previous]] and [[cmd:transport.arm_next]] move the arm to the track above or below, so you can step through tracks while recording parts in turn.

## Choose the input

Click the input row to choose what the track records.
An audio track takes an input channel or a pair of channels. A MIDI or instrument track takes a MIDI source and channel, or every source and channel; it can also take an MPE input. Choose No Input to record nothing. [[cmd:lane.set_input]] sets the input by command.

## Monitoring

The monitor button decides when you hear a track's input. Click it to cycle through its three states.
- **A (Auto):** you hear the input when the track is armed and stopped, or recording inside the record range.
- **I (Input):** you always hear the input.
- **– (Off):** you never hear it through VizDAW.

[[cmd:lane.set_monitor]] sets the same by command. Settings ▸ Recording sets the state new tracks start with. Settings ▸ Audio ▸ Software Monitoring turns VizDAW's monitoring off altogether, for interfaces with their own direct monitoring.

## Choose the output or destination

Click the routing row to send an audio track to another output path, or a MIDI track to another destination.
[[cmd:lane.set_output]] and [[cmd:lane.set_destination]] do the same by command. Destinations are covered in [MIDI Devices and Setup](midi-devices.md).

## Play quantize and play shift

Play quantize plays a track's notes on a grid without moving them. Play shift plays the whole track a little early or late.
Both are in the Drum Grid's track menu. [[cmd:lane.set_play_quantize]] and [[cmd:lane.set_play_shift]] set them by command. A shift can be up to a quarter note either way.

## The header menu

Right-click a track header for its menu.
- **Track Synth…**, **Edit Destination…** and **New MIDI Destination…:** see [MIDI Devices and Setup](midi-devices.md).
- **Takes ▸:** choose, rename or delete a take (below).
- **Colour ▸:** the track's colour, which its mixer strip shares.
- **Remove from VCA:** one line for each VCA that holds the track's strip. See [Groups and VCAs](groups-and-vcas.md).
- **Bounce in Place:** turns the track into audio on a new track. See [Bounce in Place](bounce-in-place.md).
- **Make Mine:** on a track Co-Producer added (below).

## Takes

A take is one recorded version of a track's contents. Each loop pass of an audio recording becomes a take, and MIDI passes can too.
The Takes ▸ submenu of the header menu, and of a block's menu, lists the track's takes.
- [[cmd:track.choose_take]] chooses which take plays.
- [[cmd:track.rename_take]] renames a take.
- [[cmd:track.delete_take]] deletes a take.

## Co-Producer's tracks

Tracks and buses Co-Producer adds carry a Co-Producer mark: an accent edge and a "Co-Producer" label.
Co-Producer may change its own tracks without asking. [[cmd:track.make_mine]] takes a track over: the mark goes, and from then on Co-Producer asks before it changes the track. Renaming the track also makes it yours. Only you can run Make Mine; Co-Producer cannot.
