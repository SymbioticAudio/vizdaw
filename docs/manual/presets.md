---
title: Presets
topic: presets
commands: [mixer.load_preset, mixer.save_preset, mixer.rename_preset, mixer.delete_preset, plugins.show_presets_folder]
---

# Presets

A preset is the sound of one plug-in, kept under a name. VizDAW's built-in effects come with **factory** presets. You can save your own for any effect or instrument plug-in, and use them in every song.

## The Preset menu

Every plug-in window has a **Preset** button in its header. It shows the preset the plug-in has now, or **Custom**. Its menu lists the plug-in's factory presets, then yours; a tick marks the one that is loaded. Pick a preset to load it.
- The list is read again each time you open the menu, so a preset you saved in another copy of VizDAW is there too.
- **Show Presets Folder** shows the folder of this plug-in's presets.
- A line in the menu says when some of your presets could not be read.
- A name that is too long is cut. Hover it to see all of it.
- In a narrow window, click **Rename** or **Delete** to open its list. In a wider one it opens when you point at it.
- When a preset takes a while to load, the button says "Loading…".
- When the plug-in is not running, the button is dimmed and opens nothing. Hover it to see why.

## Save a preset

[[cmd:mixer.save_preset]] saves the sound a plug-in has now under a name you give.
- The plug-in must be running.
- A name has at most 100 characters. It cannot be the name of one of the plug-in's factory presets.
- When you already have a preset of that name for the plug-in, saving is refused unless you say that it may replace the old one. The old one then goes to the Trash.

Presets are kept with the app, not in the song. Undo does not take a saved preset away.

## Load a preset

[[cmd:mixer.load_preset]] loads a preset by name, as one undo step named "Load Preset".
- When a factory preset and one of yours have the same name, the factory one loads unless you ask for yours.
- A song keeps the sound itself. It plays the same when the preset is renamed, deleted or not on this computer.
- When a plug-in refuses a preset, or its file is damaged, VizDAW says so and the plug-in keeps the sound it had.

A new insert starts with the plug-in's own sound: there is no default preset.

## What a preset holds

A preset holds the plug-in's settings and the values of its parameters. It does not hold:
- bypass and the sidechain
- automation: a parameter with automation takes the preset's value, and its automation goes on moving it
- the strip's level, pan, sends or other plug-ins
- sample files the plug-in reads from your disk; many plug-ins store only where they are

A preset belongs to one plug-in in one format. A preset you save in the VST3 version of a plug-in is not offered in its CLAP or AU version.

## The name that is shown

A plug-in shows a preset's name while its sound is still the preset's. After a change it shows **Custom**. Undo brings the name back.
The name is not saved in the song, so a song you open again shows **Custom** for your own presets. The sound is the one you saved.

## Rename and delete

[[cmd:mixer.rename_preset]] gives one of your presets another name, and [[cmd:mixer.delete_preset]] moves it to the Trash. A rename writes a new file; the one with the old name goes to the Trash too. Factory presets cannot be renamed or deleted. When two of your presets have the same name, these commands do not guess: rename or remove one of the files yourself.
Undo does not bring back a preset. To get back one you deleted or replaced, move its file from the Trash to the folder it was in.

## The presets folder

[[cmd:plugins.show_presets_folder]] shows the folder of all your presets in your file manager, or that of one plug-in. Each plug-in has a folder of its own in it, and each preset is one file ending in `.vizpreset`.

To use your presets on another computer:
1. Show the presets folder on this computer and copy it, or the folders of some plug-ins, to a drive.
2. Show the presets folder on the other computer, and copy them into it. Keep the names of the plug-ins' folders.
3. Install the same plug-ins there, in the same formats.

## The Built-in Synth and the looper

The Built-in Synth has its five sounds and no presets: it is not a plug-in in a slot. The looper has no presets either, and the commands refuse it.

## With Co-Producer

Co-Producer can load your presets and save new ones. Loading asks first on your strips, as any change does.
- It never replaces a preset: it saves under a new name.
- It asks before it renames or deletes one, always, also when you always allow the app. A deleted one goes to the Trash.
- The song's notes say which presets it saved, renamed or deleted.
- When a preset changes after Co-Producer showed you what it will do, nothing is done and it has to ask again.
- Undoing a request does not take away a preset it saved.
