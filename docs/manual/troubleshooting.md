---
title: Troubleshooting
topic: troubleshooting
commands: [record.recover, automation.release_all, media.relink, help.save_log]
---

# Troubleshooting

## A song crashed while opening

If VizDAW quit while a song was open, it asks "Open with Plugins Off?" the next time you open that song.
- **Open with Plugins Off** opens the song with every plug-in unloaded, so you can find the one at fault.
- **Open Normally** loads everything as usual.
- **Disable <plug-in>** turns off the plug-in that was loading when VizDAW quit.
- **Cancel** does not open the song.

Hold Shift while opening a song to be asked this anytime.

## Report a problem

Start VizDAW again and choose Help ▸ Save Log File… ([[cmd:help.save_log]]), then send the file with a few words on what you did. After a crash, the log of the run that crashed is in it. If a plug-in crashed VizDAW, the last line often names it. See [Help and the Manual](help.md).

## Plug-ins left off

A plug-in that was not loaded shows as a placeholder in its slot. Its settings are kept and saved.
Choose **Load** in the slot's menu to load it, or **Load All** in the banner to load every one. A plug-in missing from this computer stays a placeholder until you install it. The Plugin Manager shows plug-ins that failed their scan as Blocklisted; see [Instruments and Plug-ins](instruments-and-plug-ins.md).

## Restore an autosave

VizDAW saves a backup of each changed song in the background. If the song has a newer autosave when you open it, VizDAW asks which to use.
**Restore Autosave** opens the backup; **Open Last Saved** opens the song as you last saved it.

## Recordings after a crash

When VizDAW quits during a recording, the recorded audio is kept. Opening the song again offers **Import into New Tracks** or **Move to Trash**.
A song you never saved comes back as `Recovered Song.vizdaw` in the `VizDAW` folder of your music folder, as it was at its last autosave, and VizDAW offers to open it. If it had no autosave yet, its takes go to the Recovered Recordings folder:
- macOS: `~/Library/Application Support/VizDAW/Recovered Recordings`
- Linux: `~/.local/share/vizdaw/Recovered Recordings`

The message comes back at each launch until you answer it.

[[cmd:record.recover]] answers the offer by command.

## Missing audio files

When a song's audio files have moved, the Media Pool marks them missing. Use File ▸ Relink Media… to find them.
[[cmd:media.relink]] points one file at its new place. See [The Media Pool](media-pool.md).

## Faults and messages

When something goes wrong while playing, such as a dropout or a plug-in error, the transport bar shows **Faults**. Click it to read the faults and compile messages.

## No live audio on Linux

VizDAW plays and records live audio on Linux through PipeWire 0.3.65 or newer. Without it, VizDAW still opens, edits and bounces songs, but cannot play live.
Settings ▸ Audio shows **No live audio: why** with the reason. MIDI on Linux uses the ALSA sequencer.

## Plug-in editors on Linux

Plug-in editor windows on Linux run under X11. On a Wayland desktop they run through XWayland, which most desktops include.

## Option-drags do not work on Linux

Many Linux window managers use Alt-drag to move windows, so Option-drags (Alt-drags) never reach VizDAW. Set your window manager to use the Super key for moving windows.

## The first launch is blocked

This version of VizDAW is not signed by a known developer.
- **macOS:** the first time, the system refuses to open it. Open System Settings ▸ Privacy & Security and choose **Open Anyway**.
- **Windows:** the system may warn about an unknown publisher. Choose **More info**, then **Run anyway**.

## A fader is stuck after a script

If a script or control surface stopped in the middle of moving a control, the strip may go on writing automation.
[[cmd:automation.release_all]] lets go of every control still held.

## Where VizDAW keeps its files

- **macOS:** settings and support files in `~/Library/Application Support/VizDAW`.
- **Linux:** `~/.local/share/vizdaw`.
- **Windows:** settings in `%APPDATA%\VizDAW`, caches in `%LOCALAPPDATA%\VizDAW`.

## Low disk space

VizDAW warns when less than 1 GB of disk space is free, and stops recording below 100 MB. Free some space before you record again.
