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

[[cmd:mixer.save_preset]] saves the sound a plug-in has now under a name you give. Pick **Save Preset…** in the Preset menu, type a name and click **Save** or press Return.
- The plug-in must be running. The sound saved is the one it has when you click **Save**.
- A name has at most 100 characters. It cannot be the name of one of the plug-in's factory presets.
- When you already have a preset of that name for the plug-in, the button says **Replace**. Click it to replace the old one, which goes to the Trash. Return cancels then, so you cannot replace a preset by accident.
- When the preset cannot be saved, the dialog says why and keeps the name you typed. Try again when the reason is gone, for example when another copy of VizDAW has finished changing your presets.
- When another copy of VizDAW changed the preset you are about to replace, rename or delete, nothing is done. The dialog says so and asks again.
- The title of the dialog names the track and the plug-in.

Presets are kept with the app, not in the song. Undo does not take a saved preset away.

## Load a preset

[[cmd:mixer.load_preset]] loads a preset by name, as one undo step named "Load Preset".
- When a factory preset and one of yours have the same name, the factory one loads unless you ask for yours.
- A song keeps the sound itself. It plays the same when the preset is renamed, deleted or not on this computer.
- When a plug-in refuses a preset, or its file is damaged, VizDAW says so and the plug-in keeps the sound it had.

A new insert starts with the plug-in's own sound: there is no default preset.

A lock on a track ([[cmd:track.lock]]) leaves its channel free, so you can load and save presets there too. If you load another sound while the track is being bounced, the bounce adds nothing; see [Bounce in Place](bounce-in-place.md).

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

[[cmd:mixer.rename_preset]] gives one of your presets another name, and [[cmd:mixer.delete_preset]] moves it to the Trash. A rename writes a new file; the one with the old name goes to the Trash too. Factory presets cannot be renamed or deleted. In the Preset menu, pick **Rename** or **Delete**, then the preset. A name you already use for another preset of the plug-in is refused. Before a preset is deleted, a dialog asks you; Return cancels.
When two of your presets have the same name, the menu lists both, and you pick the one you mean. A script that gives only the name is refused.
Undo does not bring back a preset. To get back one you deleted or replaced, move its file from the Trash to the folder it was in.

## Keys for presets

No preset command has a key at first. Give them keys in Settings › Keys: **Load Preset**, **Save Preset**, **Rename Preset** and **Delete Preset** are in the Mixer group, **Show Presets Folder** in the Settings group.

The keys act on the plug-in window in front:
- **Load Preset** opens the Preset menu.
- **Save Preset** opens its dialog.
- **Rename Preset** and **Delete Preset** open the menu with the list of your presets to pick from.
- **Show Presets Folder** shows the folder of that plug-in's presets. In a song's window it shows the folder of all your presets.

With another window in front, the first four do nothing, and the song's status line says "Open a plug-in window first." In the Built-in Synth's window it says that the Built-in Synth has no presets. While a plug-in's own view has the keyboard, the plug-in gets each key first. If it takes the key, click the header of the window and press it again.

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
