---
title: Songs and Files
topic: songs-and-files
commands: [file.new, file.open, file.close, file.save, file.save_as, file.project_settings, file.set_song_info, window.song_notes]
---

# Songs and Files

## Songs are packages

A VizDAW song is saved as a `.vizdaw` package: one folder that holds the song, its recordings, its imported audio and its notes.
Your file manager may show the package as a single file. Move or copy the whole package to move the song. On Linux the package is a folder with a `project.json` file inside.

## Make a new song

[[cmd:file.new]] makes an empty, untitled song in a new window.
A sheet asks for the sample rate and bit depth first. Settings ▸ Recording sets the rate and depth it starts with.

## Open a song

[[cmd:file.open]] opens a saved song in its own window.
You can also open a song from your file manager, or drop a MIDI file on the app. If VizDAW quit while the song was open, it asks how to open it; see [Troubleshooting](troubleshooting.md). Hold Shift while opening to be offered the same choice on purpose.

## Save a song

[[cmd:file.save]] writes the song to its package.
The first save of an untitled song asks where to put it. [[cmd:file.save_as]] always asks, and the window then edits the new copy. VizDAW also autosaves in the background; when an autosave is newer than your last save, opening the song offers to restore it.

## Untitled songs and their recordings

An untitled song records into a folder of its own, `Untitled Song <n>` in the `VizDAW` folder of your music folder. VizDAW also autosaves a changed song there before you have ever saved it.
The folder goes when you save the song elsewhere, or close it without saving, unless you put a file of your own in it. If VizDAW quits unexpectedly, the next launch turns the autosave into a song, `Recovered Song.vizdaw`, with its takes in it, and offers to open it. When there was no autosave yet, it moves the takes to the Recovered Recordings folder and tells you where.

## Close a song

[[cmd:file.close]] closes the front window.
Closing a song's main window closes the song. If it has unsaved changes VizDAW asks whether to save them. While a save asked for during recording is still pending, the question offers no Don't Save, so the save you asked for is not lost.

## Project Settings

[[cmd:file.project_settings]] opens a sheet with the song's audio format and its song info.
- **Format:** the sample rate and bit depth of the song. Changing the format converts the song's audio to match, as a background job with a progress bar.
- **Song info:** title, artist, album, original artist, composer, songwriter, producer, arranger, year, genre, copyright, website and a comment. Exports that carry song info use these.

[[cmd:file.set_song_info]] sets the same song info fields without the sheet. It is for Co-Producer and scripts.

## Song notes

[[cmd:window.song_notes]] opens the song's notes file, `Notes.md`, in your usual text or Markdown editor.
The file lives inside the song's package. Write anything there: ideas, lyrics, reminders. Co-Producer reads it before it starts work, and adds a short entry for each request it carries out. It never rewrites what is already there.

## Banners above the editors

Bars across the top of the window tell you about work in progress and problems that need you.
- A running job, such as a bounce or a format change, shows its progress and a Cancel button.
- Media that is not in the song's format shows **Convert**.
- An audio device running at another rate shows **Change Project Rate**.
- Disk underruns, and problems found by a finished job, show **Dismiss**.
