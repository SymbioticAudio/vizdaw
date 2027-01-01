---
title: Co-Producer
topic: co-producer
commands: [settings.co_producer, settings.co_producer_metrics, settings.delete_time_records, settings.co_producer_answer, file.open_copy, midi.write_notes, midi.delete_notes, midi.move_notes, midi.set_notes, midi.write_controller]
---

# Co-Producer

## What Co-Producer is

Co-Producer lets an AI assistant work on your songs through VizDAW, at your request: chores such as exports, routing, naming and tidying MIDI, and creative help such as bus recipes, automation and variations.
You talk to the assistant in its own app. The assistant reaches VizDAW through `vizdaw-mcp`, a small program that ships with VizDAW and speaks the Model Context Protocol (MCP). VizDAW itself never goes online for it. Co-Producer cannot hear your audio; it sees the song's tracks, settings and levels.

## Turn it on

Co-Producer is off until you turn it on in Settings ▸ Co-Producer.
The tab shows where `vizdaw-mcp` is, with **Copy Path**, so you can add it to your assistant app's list of MCP servers. Turning the switch off cuts every connection at once and closes any open approval. [[cmd:settings.co_producer]] sets the switch by command.

## What it may do without asking

Co-Producer adds freely, and asks before it changes or deletes your own work.
- **Adds:** new tracks and buses with their own plug-ins, sends and automation; markers; files in new folders. These need no yes.
- **Changes and removals** of your work, including routing your tracks to a new bus or adding an insert or send to them, need your yes first.
- **Its own additions**, until you take them over, it may change or remove without asking.
- Some things it never does: record, close or overwrite files, compact media, change key bindings or app-wide settings.

## Your yes

Before it changes your work, Co-Producer shows you exactly what will change, and VizDAW asks you itself.
The sheet "Allow Co-Producer to Change Your Song?" lists the changes. **Don't Allow** is the default, so Return never allows. Only a real click or key press counts. An unanswered sheet counts as no after 10 minutes, and it also closes as no if the song changes, the assistant disconnects, or Co-Producer is turned off.

## Always allow an app

Tick **Always allow <app>** on the sheet to let that app change your songs without asking from then on. Renaming or deleting one of your [presets](presets.md) is still asked about every time, because Undo cannot bring the file back.
When VizDAW cannot confirm which program is asking, such as a command-line tool, it warns first: any program you run from a terminal could use this approval. Choose **Always Allow Anyway** only if you accept that. Settings ▸ Co-Producer lists every standing approval with **Revoke**, and **Revoke All**. Approvals are kept in the system's password store. On Linux every caller counts as unconfirmed.

## Locked and hidden tracks

Co-Producer cannot change what is on a locked track. It is told which track is locked, and nothing is changed.
It may lock and hide tracks: its own without asking, yours after your yes. Unlocking a track always needs your yes, on its own tracks too, and even for an app you always allow. So does an Undo or Redo that would unlock a track, or change or delete a locked one. You can use [[cmd:track.lock]] yourself at any time.

## One undo step per request

Each thing you ask for lands as one undo step, such as "Co-Producer: Set Up Drum Bus". One Undo takes it all back.
If you edit by hand while a request is open, your edit is its own step, so undoing Co-Producer never undoes your work.

## Saved copies

Before a request first changes the song, VizDAW saves a copy of it inside the package, named with the date, time and request.
[[cmd:file.open_copy]] opens a copy as a new, untitled song. Settings ▸ Co-Producer shows how much space the copies take. Copies are never deleted by Co-Producer; Compact in the Media Pool offers to remove old ones, and asks first.

## What it adds is marked

Tracks and buses Co-Producer adds are named with "(Co-Producer)", coloured, and marked on the track header and mixer strip.
Rename one, or use Make Mine, to make it yours. See [Tracks](tracks.md).

## Notes

Co-Producer reads the song's `Notes.md` before it starts, and follows what you wrote there, such as "never touch the piano part". It adds one short entry per request: what was asked, what it did, and the undo step's name.
Window ▸ Song Notes opens the file. For untitled songs, notes and copies are kept in VizDAW's support folder until the first save; Settings ▸ Co-Producer can show or delete them.

## Where your time goes

**Count where my time goes** in Settings ▸ Co-Producer counts time spent composing, recording, editing and mixing, per song and across songs. It is off until you turn it on.
The records stay on this computer, outside your songs. Your assistant sees totals only when you ask. **Delete All Time Records…** deletes them all. [[cmd:settings.co_producer_metrics]] and [[cmd:settings.delete_time_records]] do the same by command; Co-Producer cannot run them.

## Built-in effects

Co-Producer can use VizDAW's [built-in effects](built-in-effects.md) on any system, so its recipes work even when you have no third-party plug-ins. It names them `builtin:` and the effect's ID, such as `builtin:compressor` or `builtin:channel-eq`.
- Its plug-in list shows the built-in effects first, each with a category: EQ, dynamics, reverb, delay, modulation, distortion or utility. When no installed plug-in fits a job, it uses a built-in one and says so.
- Reading an effect's parameters gives their units, choices and, for built-in effects, factory preset names. For any plug-in it gives the names of your own [presets](presets.md). It can read Gain Reduction to tell you how hard a compressor is working.
- `mixer.load_preset` loads a factory preset or one of your own by name, as one undo step. Like setting a parameter, it asks first on your strips and needs no yes on its own.
- It can save a sound as a new preset, but never replaces one. It always asks before it renames or deletes one of yours, also when you always allow the app, and a deleted one goes to the Trash. Undoing a request does not take away a preset it saved.
- Recipes such as a drum bus, a shared reverb or a delay into a reverb name the built-in effects. "Keep the master from clipping" puts the Limiter on the master; the master is yours, so it asks first.
- It can set up the [Looper](looper.md), but asks before it presses a loop button or clears a loop.

## Note writing commands

These commands write MIDI with exact values. Co-Producer uses them, through a preview, for parts and edits you ask for.
- [[cmd:midi.write_notes]] adds notes to a track.
- [[cmd:midi.delete_notes]] deletes notes in a range, optionally of some pitches only.
- [[cmd:midi.move_notes]] moves notes in time and pitch.
- [[cmd:midi.set_notes]] sets the length, velocity, mute or channel of notes.
- [[cmd:midi.write_controller]] writes controller, pitch bend, pressure or program change points.

For a beat it can make a pattern of steps instead. See [The Step Editor](step-editor.md#patterns-and-coproducer).

## Testing hook

[[cmd:settings.co_producer_answer]] answers the approval sheet for automated tests. It works only in test builds with test hooks on, never from Co-Producer itself.
