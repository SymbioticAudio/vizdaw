---
title: Import and Export
topic: import-and-export
commands: [file.import_midi, file.export_midi, file.export_midi_clip, file.import_stems, file.import_dawproject, file.export_dawproject, file.import_aaf, file.export_aaf, file.export_for_daw, file.bounce, file.interchange_report]
---

# Import and Export

## Which export to use

- **DAWproject:** the most complete: tracks, mix, plug-ins and automation, for programs that read the open DAWproject format. It can also come back into VizDAW and merge.
- **AAF:** audio, fades and volume, for video and post-production programs. MIDI goes beside it as MIDI files.
- **For Another DAW:** audio stems and MIDI files that any program can import.
- **MIDI File** and **MIDI Clip File:** the notes only.
- **Bounce:** the mix, or stems, as audio files.

Exports never write over a file without asking, and export folders are never replaced: a new one is numbered.

## Import a MIDI file

[[cmd:file.import_midi]] reads a Standard MIDI File or a MIDI Clip File.
The sheet shows what the file holds, then asks:
- **Import into:** this song at the playhead, or a new song.
- **Destination** for each channel: a new Built-in Synth, or one of the song's destinations. In a new song every channel plays a new Built-in Synth.
- **Split by channel**, for files that put every channel on one track.
- **Treat as MPE**, for files recorded from an MPE controller.
- **Use the file's tempo map.** It is always used when the sequence has no events yet.

You can also drop MIDI files on the arrangement.

## Export a MIDI file

[[cmd:file.export_midi]] writes a Standard MIDI File of the shown sequence.
Choose the **Type** (0: one track, or 1: one track per track), the **Resolution**, which **Tracks** to include, and whether to write per-note expression as MPE. **What won't transfer** lists anything the file cannot hold.

[[cmd:file.export_midi_clip]] writes MIDI Clip Files instead, the MIDI 2.0 file type: one file per track, into a folder when there are several. **Time selection only** exports just the selected range.

## Patterns in exported files

Other programs have no [patterns](step-editor.md) like VizDAW's. MIDI files, MIDI Clip Files, DAWproject, and the MIDI files beside an AAF or in an export for another DAW get the notes the patterns play, and the report says "Patterns became notes". Your song keeps its patterns. Muted rows are left out.

## Import a folder of stems

[[cmd:file.import_stems]] makes a new song from a folder of audio stems and their MIDI files, such as the parts an online music generator gives you.
The stems can be WAV, AIFF, CAF, FLAC, M4A or MP3. If a stem is there in several formats, VizDAW reads one, WAV first, and lists the others as left out. On Windows and Linux, CAF files are read only if VizDAW wrote them.
The sheet shows:
- **Song:** the new song's name.
- **Tempo:** from the MIDI files, or a BPM field when they give none.
- **Bar 1:** which beat of the audio falls on bar 1. Use ◀ beat and beat ▶ to move it.
- A tick box per track, with what it holds, and any problems found.

Choose **Import**. The new song opens at the stems' sample rate, with progress in its banner. Afterwards Co-Producer can give the MIDI tracks instruments, with your yes. Co-Producer cannot run this import itself.

## DAWproject

[[cmd:file.export_dawproject]] writes a `.dawproject` file of the shown sequence. **Region gain** can be applied to the audio or left out. The file cannot say which tracks are hidden or locked: all are written, and the export report names those that were.
[[cmd:file.import_dawproject]] (File ▸ Import Project ▸ DAWproject…) opens one as a new song. When the file came from VizDAW, it asks whether to open it as a **New Project** or **Merge With Existing Project…**.

## Merge a DAWproject back in

Merge brings changes made in another program back into the song the file was exported from.
VizDAW opens that song (or asks you to find it), reads the file and shows a preview: what will change, and any conflicts. Where both sides changed the same thing, VizDAW's version is kept. Choose **Merge** to apply it as one undo step, or **Cancel**. If the file lost its export mark, VizDAW asks which export it came from. Built-in effects are not in the file; on a strip whose plug-ins the other program changed, they stay with their settings and automation. A plug-in that both sides still have keeps its automation and sidechain too, wherever the other program moved it. A looped MIDI region keeps its loop when the other program changed every repeat alike; if it changed only some of them, the loop is written out as notes, and the report names the region. If the other program deleted a track or bus whose strip held built-in effects, they go with it, and the report names the strip. If it deleted the bus that a [loop](looper.md) goes to, or routed that bus into the loop's channel, the loop plays through its channel again, and the report names it.

## Merging into locked tracks

A track locked with [[cmd:track.lock]] keeps its name, regions, notes, automation and takes when you merge. What the other program changed on it is not applied: the report lists it, with the name of the locked track. Its mixer settings are merged as usual. A looped region on it stays a loop, also when the other program made the song shorter: it then repeats less often, and the report names it.
A looped [pattern](step-editor.md) on a track that is not locked keeps its repeats when the other program made the song shorter: it no longer follows the end of the song, and the report names it.
A sequence that your song uses can have a locked track too. If the other program changed that track in the sequence itself, nothing is merged and the message names the sequence. Unlock the track and merge again. Changes to the sequence's other tracks are merged.
If the other program changed only one of several uses of the sequence, that use gets its own copy of it with the change, and the track is locked in the copy too. The sequence and its other uses stay as they are.

## AAF

[[cmd:file.export_aaf]] writes a folder with an AAF file. Choose whether to embed the audio, the bit depth, how stereo tracks are written, the start timecode, the frame rate, and whether to include clip gain and track volume and pan.
[[cmd:file.import_aaf]] (File ▸ Import Project ▸ AAF…) opens an AAF file as a new song, or adds its tracks to this one. It can read a MIDI file beside it for the tempo map and MIDI tracks, look for missing audio in a folder, and join left and right tracks into stereo tracks.

## Export for another DAW

[[cmd:file.export_for_daw]] writes audio stems and MIDI files into a new folder named "<song> for another DAW".
Choose which strips get a stem, the audio format, and whether to add the stems to this song. The sheet shows where every file starts and how long the stems are.

## Bounce

[[cmd:file.bounce]] renders the song to audio files.
- **Bounce:** the **Mix**, or **Stems** with a tick box per strip.
- **Time selection only**, or the whole song.
- **Format** (WAV, AIFF, CAF or FLAC), **Bits** (16, 24 or 32-bit float; FLAC is 16 or 24), **Rate** (or Other…) and **Dither**.
- **Normalize loudness** (Mix only) brings the file to a loudness: -14 LUFS suits music streaming, -16 LUFS spoken word, and -23 LUFS European broadcast. It only turns the whole file up or down, so nothing is compressed. The true peak stays at -1 dBTP or lower; if that stops the file short of the target, the status line says so. A copy added to the project keeps its level.
- **Add to project** puts the result on new tracks. **Also write the files** keeps the files too.

When a mix is done, the status line gives its loudness (LUFS) and true peak (dBTP), normalized or not.

A bounce plays as you hear it: muted strips are silent. After the end, it renders on until the sound dies away, up to the **Bounce tail limit** in Settings ▸ Audio. External MIDI devices cannot be bounced; the sheet warns when a song uses them.

To turn one track or some regions into audio inside the song, see [Bounce in Place](bounce-in-place.md).

## The import and export report

After an import, export or merge, a report lists conflicts, what changed, what was left out, and notes.
[[cmd:file.interchange_report]] shows the last report again. **Copy** copies it, **Save as Text…** saves it, and the show-in-folder button shows what an export wrote.
