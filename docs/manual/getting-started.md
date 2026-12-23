---
title: Getting Started
topic: getting-started
commands: [file.create_demo, file.create_demo_audio, edit.undo, edit.redo]
---

# Getting Started

## What VizDAW is

VizDAW is a MIDI-first music workstation that records, edits and mixes MIDI and audio in one song.
It runs on macOS, Linux and Windows. Its way of working comes from the integrated MIDI and audio sequencers of the 1990s: sequences you can reuse as references, a list of every event, a Strip Chart for controllers, and a Modify menu that edits whole selections by rule.

## The first launch

When VizDAW starts with no song open, use File ▸ New to make an empty song, or open a demo.
New asks for the song's sample rate and bit depth. You can change both later in File ▸ Project Settings….

## Try a demo song

[[cmd:file.create_demo]] makes a short MIDI song you can play at once.
[[cmd:file.create_demo_audio]] makes the same kind of song with audio tracks as well, so you can try the audio editing tools. Both open as new, untitled songs. Nothing is written over.

## The song window

Each open song has one window. From top to bottom it holds:

- **The transport bar:** Play, Stop, Record, Loop, the position readouts and fields, and the record options. See [Transport and Click](transport-and-click.md).
- **The tool bar:** the Arrow, Pencil and Eraser tools, Snap, and the zoom buttons. See [The Arrange Window](arrange-window.md).
- **The centre:** the track headers and the arrangement in the Arrange view, or the mixer in the Mix view.
- **Three panes** around the centre: left, bottom and right. Each has a picker that chooses what it shows.
- **The status line** at the bottom, where VizDAW says what it did, or why it could not.

On Linux and Windows the menu bar is drawn at the top of each song window. On macOS it is the system menu bar.

## Menus at a glance

- **VizDAW:** About VizDAW, Licences…, Settings… and Quit.
- **File:** new, open, save, import, export, bounce and project settings.
- **Edit:** Undo, Redo, Cut, Copy, Paste and Select All.
- **View:** the Arrange and Mix views, the three panes, and Customize Transport Bar….
- **Editors:** the Piano Roll, List, Strip Chart, Drum Grid and Audio Editor, the nudges and Snap.
- **Modify:** Select by Rule, Transpose, Quantize, Change Values, Move, Modify Again, templates, Thin Automation and Exact Mode.
- **Track:** make, duplicate, rename and delete tracks.
- **Audio:** Normalize, fades, crossfades, your sample editor and the Audio Editor.
- **MIDI:** the MIDI editors, and submenus for Sequence, Drum and Step Entry.
- **Transport:** playback, recording, markers and the click.
- **Automation:** automation modes and Thin Automation.
- **Window:** the Mixer and the other windows.

## Undo and Redo

[[cmd:edit.undo]] takes back the last change to the song, and [[cmd:edit.redo]] puts it back.
The menu item names the step, such as "Undo Move Notes". Almost every change is one undo step, including a whole Co-Producer request. Changes to settings and to the window layout are not undo steps.

## Getting help

Help ▸ Search… finds any command or control as you type, with its shortcut and a Show button that takes you to it. Help ▸ VizDAW Manual opens this manual, which works offline. Help ▸ Keyboard Shortcuts lists every key.

## Where to go next

- Make tracks and record: [Tracks](tracks.md) and [Recording](recording.md).
- Edit MIDI: [Editors](editors.md) and [Modify](modify.md).
- Mix: [The Mixer](mixer.md).
- Let an assistant help: [Co-Producer](co-producer.md).
