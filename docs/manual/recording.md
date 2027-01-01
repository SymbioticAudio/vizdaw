---
title: Recording
topic: recording
commands: [transport.record, transport.overdub, transport.punch, transport.set_overdub, transport.set_punch, transport.go_punch, record.keep_pass, record.discard_pass, record.set, record.recover]
---

# Recording

## Record a part

[[cmd:transport.record]] starts recording on every armed track, from the playhead.
1. Arm the track with its R button.
2. Choose its input in the track header's input row.
3. Press Record. Press Stop when you are done.

An audio take is drawn on the track as it records. Stop ends the pass and keeps what was recorded.

## Replace or overdub

Recording either replaces what is on the track in the record range, or adds to it.
[[cmd:transport.overdub]] switches between the two. The Replace/Overdub item on the transport bar shows which is on. [[cmd:transport.set_overdub]] sets it by command. Overdub adds new MIDI to the old; for audio, the new take plays over the old.
Over a [pattern](step-editor.md), Overdub gives the new notes a region of their own, and Replace takes the pattern out of the range you recorded.

## Punch in and out

With Punch on, recording only happens between the Punch In and Punch Out points, while the song plays from before them.
[[cmd:transport.punch]] turns Punch on or off. Type the points in the Punch In and Punch Out fields on the transport bar or in the record options. [[cmd:transport.go_punch]] puts the cursor in the Punch fields so you can type at once. [[cmd:transport.set_punch]] sets both points by command.

## Count-in and pre-roll

Count-in clicks for a number of bars before the transport rolls. Pre-roll starts playback a number of bars before the record point, so you can hear the lead-in.
Set both in the record options. Settings ▸ Recording sets the values new songs start with.

## Loop recording and takes

With Loop on, recording repeats over the loop range, and each pass becomes a take.
- Audio passes always become takes. **MIDI passes as takes** in the record options does the same for MIDI; otherwise MIDI passes add up in one take.
- [[cmd:record.keep_pass]] keeps the passes so far and goes on recording.
- [[cmd:record.discard_pass]] throws away what was recorded since the last keep.

Choose which take plays from the track's Takes ▸ menu. See [Tracks](tracks.md).

## The record options

The chevron next to Record on the transport bar opens the record options. They are off while a pass records.
- Replace or Overdub, with a note on what Overdub does.
- Punch, with its In and Out fields.
- Loop.
- Count-in and Pre-roll, in bars.
- MIDI passes as takes.
- The recording time left on the disk.

[[cmd:record.set]] sets all of these by command. Each song keeps its own options.

## Disk space

Recording warns when less than 1 GB of disk space is free, and stops below 100 MB.
The record options show how much time is left.

## Record an external synth

To record the audio of a hardware synth that a MIDI track plays, use **Track Synth…** in the MIDI track's header menu. See [MIDI Devices and Setup](midi-devices.md).

## Recording and locked tracks

A track locked with [[cmd:track.lock]] cannot be armed or recorded onto, and Step Entry does not start on it. A track that is being recorded cannot be locked or hidden until you stop.
If you lock the Step Entry track, the next step is refused and the position stays where it is. Unlock the track to go on.

## Recordings saved after a crash

If VizDAW quits while recording, the recordings are not lost. When you open the song again, VizDAW offers them to you.
**Import into New Tracks** puts them on new tracks; **Move to Trash** discards them. [[cmd:record.recover]] gives the same answer by command. For untitled songs, the takes go to the Recovered Recordings folder; see [Troubleshooting](troubleshooting.md).
