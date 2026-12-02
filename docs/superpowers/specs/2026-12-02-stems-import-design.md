# Import Stems Folder: design

Status: approved as written by the owner, 2026-12-02. Release: 27.1 (owner, 2026-12-02).
Items marked **(owner)** are the owner's words or choices. Items marked **(call)** are the controller's and can be changed.

## Intent
An AI song service exports a song as one audio stem and one MIDI file per instrument. The owner wants that export in VizDAW as a foundation to work from. Some parts are kept or cleaned up. Others are replaced: the MIDI is re-assigned to a softsynth and re-tracked, and guitars, vocals and others are recorded again. **(owner)**

Every new take is played against the imported song, so the grid has to be right. **(call)**

## Goals
1. Choose a folder and get a project with named, paired audio and MIDI tracks.
2. The grid follows the song, and the first downbeat is on a bar line. Audio is never stretched.
3. The result is an 85-90% clean import, ready to record against; the user does the rest. **(owner)**
4. The import works with Co-Producer off.
5. Co-Producer can read the track names and propose software synths for the MIDI tracks. **(owner)**

## Non-goals for 27.1
- Section markers: backlog. **(owner)**
- Noise and artifact removal: left to the user's own plug-ins. **(owner)**
- Isolating cleaner stems: mostly done in the song service before export. **(owner)**
- A back-and-forth workflow with the song service for single tracks. **(owner)** Replacing a stem is an ordinary file drop onto a track, then muting the old one. **(call)**
- Tempo or beat detection from audio. **(call, part of the picked approach)**
- MIDI note correction, key detection, and choosing between alternative stems. **(call)** The owner re-tracks the MIDI.
- A timing nudge control. The owner is happy to nudge by hand, and their scripts' latest import of the sample felt very clean. **(owner)**
- Re-timing MIDI whose tempo map differs from the others. **(call)**

## Comes first: WAV import on Linux
**(owner: required for 27.1)** Today Linux reads only VizDAW CAF files (`crates/core-ffi/src/media.rs`, `importer()`), so no WAV can be imported there at any rate. A WAV reader is its own slice, built before this one. It serves ordinary audio import, file drops and the external editor too.
- **(call)** It reads PCM 16/24/32-bit and 32-bit float WAV, 1 to 64 channels (wide files are split as on the Mac), at the project's sample rate. It refuses malformed or hostile files without a crash, and the Mac importer is unchanged.
- **(call)** Sample-rate conversion stays with host track H4. A stems import avoids it, because the new project takes the stems' own rate.

## Anti-goals
- A grid that is a beat out, or drifts from the drums.
- Losing or changing the user's original files.

## What the sample export shows
One export was measured: "Wednesday Soon", 2026-12-02.
- 11 WAV files named `Song (Instrument).wav`, each with a matching `.mid`. There is no full mix. All are 48 kHz, 16-bit stereo, 202.84 s long.
- All 11 MIDI files carry the same tempo map: 399 changes at 480 ticks per beat, about one per beat, and no time signature. The first beat is an outlier (151.3 BPM). The rest lie between 132.4 and 135.1.
- That map's spread against the drum hits is about 2 ms, as good as the owner's script (2-3 ms). The comparison covered 7.6 s to 197 s.
- The script's detected downbeat (7.648 s) is the map's 17th beat counted from 0, which is beat 2 of a bar. So the bar lines need moving by a beat.
- The documented export is different: files numbered 0-8, a full mix as number 0, and MIDI that may be missing or in a subfolder.

This is one song. The plan must not assume that every export has a per-beat map.

## Approaches considered
1. **Use the export's own tempo map (picked; the owner accepted it by skipping markers, after the amendment below).** Cheap, and it avoids guessing the beat from audio. It needs MIDI with a tempo map. Amended after the measurement: smooth the map and anchor the downbeat, which is what the owner's scripts add.
2. **Analyse the audio in VizDAW.** Works without MIDI and could find sections. Far more work, and beat tracking goes wrong in ways the scripts' commit history shows. It can be added later.
3. **Keep the external scripts and import their output.** The least VizDAW work, but every user needs Python and ffmpeg.

## Licence and naming
- The owner's scripts are AGPL-3.0 and a fork of someone else's project. VizDAW is GPL-3.0-only. The behaviour is rebuilt from the scripts' documentation and from measurements. No source is copied or ported, and implementers do not read the scripts' source.
- No service, DAW or vendor name appears in the UI, code, tests or fixtures. Fixtures are synthetic. The owner's song is never committed.

## The design

### Entry point (call)
- **File › Import Stems Folder…** opens a folder chooser, then a sheet.
- It always makes a new project. Importing into an open song is out of scope, because it would have to merge two grids.

### Reading the folder (call)
- Audio: WAV at the top level. MIDI: `.mid` at the top level or in any subfolder. Output folders, hidden files and non-WAV audio are skipped and listed in the report.
- Names: `Song (Instrument)` and `N Instrument` are both understood. `N` = 0, or a name equal to the song's, is the full mix.
- An audio file and a MIDI file with the same instrument are a pair. An unpaired file still gets its track.
- All WAVs should share one sample rate and length. A mismatch is a warning in the sheet, never a silent fix.
- ZIP files are not opened. The user unzips first.

### Tracks (call)
- Each instrument is an audio track with its MIDI track directly below. Order: vocals, backing vocals, drums, percussion, bass, guitar, keyboards, synths, strings, brass, others, FX. The full mix, if there is one, comes last and is muted.
- Audio tracks start unmuted. MIDI tracks have no destination, so they are silent. **(owner)** A MIDI track that is imported to, or later given, a softsynth starts muted until the user unmutes it. **(owner: "maybe"; the exact rule is a call)**
- Nothing else changes a mute. Approving a synth leaves the MIDI track and its audio stem as they were; the user flips them. **(owner)**
- The existing MIDI import gives every channel a destination and refuses a project that already has tracks, so this import builds its tracks itself.
- Files are copied into the project as an ordinary audio import does. Originals are untouched.

### The grid (call, from the picked approach)
- If the MIDI files share one tempo map, use it. If they differ, use the drums' map, else the one most files share. Files with another map are imported with a warning and are not re-timed.
- Smooth it to a few tempo points. The smoothed grid must stay within 10 ms of the original map at every beat. Notes keep their tick positions, and no note is rewritten.
- A lone outlier at the first beat must not shift the rest. The audio's start stays aligned with the notes.
- Meter: 4/4 unless the MIDI states another.
- **Bar 1:** guess the first downbeat from the drum and bass notes, then move the whole song later by 0-3 beats so the downbeat falls on a bar line. The existing import snaps an off-bar start back to the bar, so this step is new. The sheet shows the guess, its time in seconds and `◀ beat ▶` to move it. The choice is applied before anything is imported.
- With no tempo in the MIDI, or no MIDI at all, the user types one tempo, and bar 1 is the start of the audio.

### The sheet
```
Import Stems Folder
Song    Wednesday Soon
Tempo   follows the song (132.8-134.9)
Bar 1   [◀ beat]  7.6 s  [beat ▶]
☑ Vocals   audio + MIDI
☑ Drums    audio + MIDI
…
Warnings, if any
                     [Cancel]  [Import]
```
Cancel changes nothing. Import is one job with progress, and it can be cancelled. A cancelled or failed import leaves no half-made project.

### Report
The existing report sheet lists what was imported, skipped and warned about.

### Co-Producer (owner's idea; the shape is a call)
- After an import, Co-Producer can read the track names and propose a set of sounds, such as "Bass MIDI → this synth". The user approves before anything changes, through the existing approval sheet, as one undo step.
- Known pieces: the installed plug-in list and `track.new_plugin_instrument`, which always makes a new track and is not previewable. `lane.set_output` is for audio tracks only. So a small new, previewable command is needed that gives an existing MIDI track a software instrument as one undo step. The core's `LaneCmd::SetDest` exists. Swapping the plug-in of an existing instrument stays a backlog item.
- A MIDI track that gets a synth this way is muted, as above.
- The proposal itself is made by the connected assistant. VizDAW adds a prompt for it, beside the existing ones.

### Linux
The same feature on both platforms, once the WAV reader above has landed. A rate or format it can't read is refused in the sheet, before anything is imported.

## Testing
- Unit tests on synthetic folders: both naming styles, missing MIDI, missing audio, mismatched lengths, differing tempo maps, an outlier first beat, a downbeat 0-3 beats off, and the 10 ms limit.
- A session test that the import leaves no partial project when it is cancelled.
- One end-to-end test on a generated folder.
- By hand: the owner imports "Wednesday Soon" and checks the grid by ear, at the start, middle and end, against the scripts' version. The measurement showed a steady 8-13 ms offset on both grids, which may come from the method; the scripts' version felt clean, so no correction is planned.

## Left to the builder
The smoothing method, the downbeat scoring, the module layout and the exact strings (plain, no brand names).
