# Looper: design

29 December 2026. For VizDAW, 27.2.0 (planned for the release after it until 1 January 2027). Approved by the owner on 29 December 2026. Built on 29 and 30 December 2026; the manual page `docs/manual/looper.md` describes what it does.
Mockup: `docs/mockups/looper.html`. **(owner)** marks what the owner decided; everything else is a proposal.

## 1. What it is and why

A looper you play like a good two-switch pedal, inside VizDAW. Press to record, press to loop, press to overdub. It is for playing: building a part live, trying ideas, performing. What a pedal cannot do, it adds: every layer is kept, loops of different lengths run against each other, and a finished loop goes onto the timeline.

**Goals**

- One button per loop and one Stop. A synced loop works with no setup. **(owner: simple and elegant)**
- Each loop has its own length in bars, beats or free, so 6 beats can run against 4. **(owner)**
- It is an effect on a channel strip. **(owner)**
- Its look follows the owner's synth app, drawn with VizDAW's tokens and icons, in every theme. **(owner)**
- No recorded loop is ever lost by a device change, a save, a crash or an undo.

**Not in the first version:** MIDI loops, more than two loops, effects per loop, layers that fade with age, speeds other than half, multiply and divide, automation of the buttons, following a tempo change.

**It has failed if** it needs a manual for a basic loop, a press lands audibly late, or a loop disappears.

## 2. Approaches

| | Good | Bad |
|---|---|---|
| **A. A built-in effect on a strip (chosen by the owner)** | Loops whatever reaches the strip. Familiar. | Built-in effects hold settings, not recordings. Needs a home for audio. |
| B. A new kind of track | Closer to the timeline | Changes the song model, mixer, exports and every editor |
| C. One looper for the whole app | Least work | Only one. Its place in the mix is unclear |

Inside A, the audio could sit in the effect's saved settings (simple, but it bloats the song and its undo history), or as media files the song knows about. **This design uses media files.**

## 3. How it behaves

### The loop button

| Loop is | A press |
|---|---|
| Empty | Records |
| Recording | Ends the recording and plays it |
| Playing | Overdubs |
| Overdubbing | Keeps the overdub and plays on |
| Stopped | Plays from the top, on the nearest beat (at once if Free) |

- The dry sound always passes through.
- Overdub over several rounds makes one layer per round. A silent round makes none.
- Pressing loop 2 while loop 1 records ends loop 1 and starts loop 2.

### Stop

- Press: stops what plays. While recording, it ends the loop without playing it. While overdubbing, it drops the current round only.
- **Stop at:** Now, Loop end, or Fade (over the rest of the loop). A second press always stops at once.
- Hold for one second: clears both loops. **Clear** on a card clears just that loop. Edit ▸ Undo brings them back.

### Length

- **Bars** or **Beats**, on Auto: the end press rounds to the nearest whole bar or beat, never less than one.
  - Pressed late: the extra is trimmed.
  - Pressed early: it keeps recording to the rounded end, then plays. The panel shows it is finishing.
- With a number set: recording ends by itself at that length. A press before then ends it at the nearest bar or beat instead.
- **Free:** the exact length between the two presses.
- The start of a Bars or Beats loop is the nearest **beat** of the song. A slightly late press reaches back into audio already held; a slightly early one waits.
- A bar is the song's meter at the loop's start.
- Length is fixed once recorded. Clear the loop to choose again.
- The header shows when both loops line up: "Meet every 3 bars". With a Free loop it says "Free: not in step".
- 6 beats against 4 share one beat and drift. Six even hits in the time of four is played, not a mode.

### Timing: one rule

**Once a loop plays, it runs on by itself until something stops it.** It does not follow the song's position.

- The song looping a section does not disturb it. 6 against 4 carries on through every wrap.
- A jump in the song does not restart it. A Bars or Beats loop only shifts by the part of a beat needed to stay on the beat.
- While the song is stopped, beats run on the looper's own clock at the song's tempo.
- **Tempo:** a loop keeps the speed it was recorded at. If the song's tempo differs, it drifts, its card says "Recorded at 120", and the header says "Not in step" instead of "Meet every". Following the tempo comes with the stretching release.

### With song

A switch, on by default. It decides what the song's Play and Stop do.

- **A loop is on** from when it plays until the looper stops it (Stop, or its turn ending). The song's Stop silences it but leaves it on; its card says "Starts with song".
- **Play** starts every loop that is on, in the same places against each other and the bar as before. For this the looper keeps an **origin**: the bar line before the first loop's start (or its first press, if the song was stopped), and each loop's distance from it. At Play, the origin moves to the bar line at or before the playhead.
- So Play from bar 1 sounds a loop from bar 1, wherever it was recorded. Pressing a stopped loop again gives it a new distance.
- **Song Stop** while recording works like the looper's Stop. While overdubbing, it keeps what was played in that round.
- **Sequences:** the looper remembers the sequence its first loop was made in. Only that sequence's Play starts the loops. In any other, they play only from the looper's own buttons.
- **Off:** the song's Play and Stop do nothing to the loops.

### Layers, reverse, half

- **Undo** and **Redo** on a card take away and return layers, newest first. The first layer stays; Stop-and-hold clears it.
- **Reverse** and **Half** apply at once, to one loop. Half is an octave lower and twice as long, and the "meet" text counts that.
- A layer overdubbed at half speed sounds as played now, and doubles in speed if Half is turned off, as tape would.

### Together or Take turns

Take turns lets one loop play at a time. Starting one stops the other, following **Stop at**.

### To track

- Puts the loop on a new audio track, at the playhead, on the nearest beat (Free loops exactly at the playhead).
- With the song's loop range on, it starts at the range's start and fills the range with copies, the last one cut to fit. Otherwise it places one pass.
- The copies share one audio file. They are ordinary regions: the song has no looping audio region today, and this does not add one.
- Reverse, Half and level are included.
- A menu chooses **Mixed** (default) or **One track per layer**.
- The looper's copy stops, so it is not heard twice. It is not cleared.
- Effects after the looper on the strip are not copied. The status line says so when there are any.
- One undo step.

## 4. The panel

As in the mockup: two cards, a ring per loop with beats marked, layers as inner rings, a moving hand, state in words and an icon, never colour alone. A bar below holds Stop, Together/Take turns, Stop at, and With song. Each card has Clear.

- Colours, corners and type come from the current theme at each draw, as the other built-in panels do.
- On an audio track whose input is not reaching the strip, the panel says "Not hearing the input" with a **Listen** button, which sets the track's monitoring to Input. With automatic monitoring, the input reaches the strip only while the song is stopped or recording (`core-engine/src/input.rs:387`).
- Reverse and half speed need new icons from the shared set. Until then they are words.
- Buttons have names and states for screen readers. A change of loop state is announced.
- The hand and rings update on the window's tick. They never affect sound.

## 5. Control

Every action is a command, so keys, MIDI Learn and Co-Producer can all use it:

`looper.loop_1`, `looper.loop_2`, `looper.stop`, `looper.clear` (the last pressed loop), `looper.clear_all`, `looper.undo_layer`, `looper.redo_layer`, `looper.reverse`, `looper.half`, `looper.to_track`, `looper.set_length`, `looper.set_level`, `looper.set_option`.

- Commands from a key or pedal go to the **active looper**: the one last touched, or the only one. Its panel shows a frame. The layer, reverse, half and track commands use its last pressed loop.
- One pedal switch on `looper.loop_1` can play the whole of loop 1.
- Clear is a separate command for pedals. Hold-to-clear on a pedal needs press and release from MIDI Learn, which it does not have today; later.
- Co-Producer may set options, lengths and levels, and send to a track. Recording, clearing and playing need the user's yes.

### Timing of a press

A MIDI press reaches the engine today up to about 16 ms plus one audio block late, more if the screen is busy. So:

- Each press carries the time it happened, from the MIDI or key event.
- The looper always holds the last 2 seconds of its input and works out what it should have recorded.
- Playback may begin a few milliseconds after the press. The loop's length and content are still exact.

## 6. How it is built

**Four parts**

1. **Loop engine** (`core-dsp`): the button rules, the clock, recording into and playing from memory it is given. No files, no locks, no allocation. Testable alone.
2. **Loop store** (`core-host`): belongs to the plug-in slot, not to the running effect. It holds the audio while the effect is remade. It passes memory in and finished layers out through lock-free queues.
3. **Loop files** (`core-media`): a worker writes each finished layer to `Media/Loops` as 32-bit float at the rate it was captured, and reads them back on open.
4. **Song model** (`core-model`): the insert slot gains an optional loop set: for each loop its unit, length, distance from the origin, meter, tempo, level, reverse, half and on/off; for each layer its media item, speed when captured, and whether it is undone.

**Why each is needed (from the code at e32eef25)**

- `activate` makes a new effect on a new output device, a rate change or a larger buffer (`core-host/src/builtin/instance.rs:115-156`). The store survives that.
- Saving trashes files under `Media` that the song does not list (`core-ffi/src/retention.rs:106-178`). Layers are therefore real media items, and the pool must count a loop as a use, so Remove Unused leaves them alone.
- Crash recovery without an autosave moves only `Media/Recorded` (`rescue.rs:68-224`). It must take `Media/Loops` too.
- A built-in is told only beats, tempo and playing (`core-dsp/src/lib.rs:44-51`). It also needs the frame count, meter, jumps, and press times. These go in a new structure, so the nine other effects do not change.
- Skipped blocks are not reported. The engine compares frame counts and moves its clock on, so a dropout is a short gap, not a drift.

**Memory:** fixed blocks, handed over before they are needed. Limit: 10 minutes of stereo per looper across all layers, about 230 MB at 48 kHz. When full, recording ends as if pressed, and the card says "Full". Nothing is allocated until the first press except the 2-second holding buffer.

**Joins:** a 5 ms crossfade at the loop's end and at every start, stop, reverse and trim.

**Alignment**

- A strip playing back tracks: the captured audio needs no shift.
- A strip with live input: the player hears VizDAW late, so the capture is moved earlier by the device delay plus the graph delay, less the delay up to the looper. The recording path already knows these.
- A live instrument: the same without the audio input delay.
- A bus with live and played-back sound cannot suit both. The live sound wins, and the panel suggests putting the looper on the input's own strip.
- The looper picks by whether the strip has live input when recording starts. The existing recording trim applies.
- Moving the capture earlier means reading the input a little later, so the end of a layer is filled in just after its loop starts to play. Nothing audible waits for it.

**Undo in the app:** recording a loop, keeping an overdub, undoing a layer, clearing, and To track are each one step. Starting and stopping are not. The files stay while any undo step needs them.

**Bounce and stems:** a bounce plays what Play from the start would play: loops that are on, with **With song** on, in the sequence they belong to. Live Play from the start does the same, so the two match. They stop at the end of the song. It never records. Loops with With song off are left out, and the bounce says so. Stored layers are converted if the rates differ.

**Exports:** DAWproject, AAF and MIDI leave the looper out, with a line that suggests To track.

**Song format:** one new version. Every song is written in it, with a looper or without, so 27.2 will refuse any song saved by this version, with its usual message.

## 7. Tests

- Button rules: every state against every press, as a table.
- Same presses at block sizes 1, 17, 64, 480 and 4096 give the same samples.
- Press times: late, early, out of order, across a song jump, across a tempo change.
- 4 against 6 beats for 1,000 rounds: no drift, meets where the panel says, also while the song loops 16 beats.
- Play, Stop, jump and wrap in every loop state. Two loops keep their places against each other after Stop and Play.
- Loops survive: device change, rate change, larger buffer, graph rebuild, moving the insert, removing and undoing.
- Files survive: save, Save As, Remove Unused, close and open, crash with and without an autosave, never-saved songs.
- Alignment through a simulated input delay: a click played on the heard beat lands on the beat.
- Bounce equals live playback from the start.
- No allocation or lock on the audio thread. Memory limit reached mid-record.
- By hand: a pedal, a mic, a synth, one hour of playing, on Mac and Linux.

The existing effect tests assume a clock that never moves and a bounded output. The looper gets its own versions of both.

## 8. Slices

| # | Slice | Needs | Size |
|---|---|---|---|
| 1 | Loop engine and its tests | – | L |
| 2 | Song model, format, commands, undo | – | M |
| 3 | Loop store, memory hand-over, clock and press times | 1 | L |
| 4 | Loop files, save, recovery, media pool | 2, 3 | L |
| 5 | Panel | 2, 3 | M |
| 6 | Keys, MIDI Learn, active looper, Co-Producer | 3 | M |
| 7 | To track: render, place, fill a range | 4 | M |
| 8 | Alignment, bounce, exports, manual | 4 | M |

1 and 2 can run together, then 5 and 6. It is offered to users only when all eight are in, so no one can record a loop that will not be saved.

## 9. Risks

- **Rounding by ear.** Trimming a late press may cut a ringing note. Try it early, in slice 1, with rendered examples.
- **Alignment on real devices** depends on what drivers report. The trim is the fallback.
- **Many small files** in long sessions. The limit bounds it.
- **CPU** with many layers. Layers are plain sums; measure at the limit.

## 10. Choices the owner approved

Approved 29 December 2026.

1. **The song's Play and Stop also start and stop the loops,** with a switch to turn that off.
2. **A loop starts on the nearest beat, even in Bars.** Waiting for a whole bar can feel like the button did not work.
3. **A bounce includes loops that are on,** so it matches what you hear.
4. **Loops run on through the song's own loop and jumps,** so uneven lengths keep drifting as they should.
5. **Loops belong to the sequence they were made in.**

## 11. Review

A fresh reviewer read the first draft on 29 December against the code. It found a wrong claim (audio regions cannot loop) and gaps on timing, the "on" state, sequences, clearing one loop, monitoring and mixed buses. All are answered above.
