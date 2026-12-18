# Bug log

One file per testing session's findings. Dictated or rough notes are fine:
Claude tidies each entry into the shape below when it triages them.

## How it works

1. Test one build of the 27.1 app (see "Getting the build" in
   `manual-checks.md`). Note the commit (`git log -1 --oneline`).
2. Note the build once at the top of your session, then log what you find.
   Screenshots go in `docs/testing/shots/` (not committed), named after the
   bug if you can (`B-012.png`), otherwise anything.
3. Tell Claude "bugs ready". Claude numbers and tidies the entries, finds
   the cause of each, writes findings and questions into the entry, and
   moves its status along: open → investigating → fixed (commit) → verify.
4. Retest the "verify" ones on the next test build and mark them closed.

## Entry shape

```
## B-000 Short title
- Build: 23b48c6
- Where: view › pane, theme
- Steps: 1. … 2. … 3. …
- Expected: …
- Actual: …
- Screenshot: shots/B-000.png
- Status: open
- Notes: (Claude's findings and questions)
```

---

# Session: (date, build)

# Session: 2026-12-06, build f2a8194f (27.1 GPUI, `testbuild-2026-12-06b`), owner's own use on macOS, with the plug-in trace

## B-020 Audio Unit presets still don't load, or load without the editor showing them
- Build: f2a8194f
- Where: Audio Unit editors: plug-in A (B-018's) and plug-in D (a MIDI
  effect), on the Built-in Synth's strip
- Steps: 1. Open the plug-in's editor. 2. Plug-in A: open its own preset
  window, double-click a preset or press Return on one. Plug-in D: step
  through presets with its arrows or menu.
- Expected: the preset loads and the editor shows it, as in another host
  on the same Mac, where both work.
- Actual: plug-in A loads nothing. Plug-in D's values change, but its
  editor shows no change.
- Screenshot: —
- Status: fixed in `main` via PR #49 (e4b65dec); the spike passed for plug-in A on the owner's machine. To verify on the release build with M59. VizDAW
  made and initialised Audio Unit v2 plug-ins on its loader thread, and
  frameworks that take the creating thread as their message thread never
  ran their deferred work (loading modules, redrawing). Spike 4179babe
  makes them on the main thread: the owner confirmed plug-in A's presets
  load ("fixed").
- Ruled out on the way: VizDAW's GPUI window (the same failure in a plain
  AppKit window), attaching the view while hidden, the engine not
  rendering the insert (it renders whether stopped or playing; a minimal
  reference host on the same Mac loads the presets).
- Notes: The owner's two trace logs from the other Mac (2026-12-06), and
  one from a throwaway home on this Mac:
  - Plug-in A: with its preset window key for 4.6 s, it sent no notice
    at all: no parameter, no preset. VizDAW wrote nothing.
  - Plug-in D: every preset step sent its new values (begin, value,
    end), and VizDAW took them as the owner's change. VizDAW wrote
    nothing back, yet the editor didn't redraw.
  - Common to both: the plug-in's own interface doesn't act on, or show,
    its own change inside VizDAW's editor window. Suspects: event
    delivery to the plug-in's own windows (the vendored-GPUI
    first-responder patch in the backlog), or the run loop or display of
    the plug-in's view under GPUI's window. First test: the same view in
    a plain AppKit window inside VizDAW.

## B-021 Plug-in Manager should open from Settings › Plug-ins
- Build: f2a8194f
- Where: Settings › Plug-ins; the Window menu
- Expected: Settings › Plug-ins has a link that opens the Plug-in
  Manager. The owner: it makes no sense for it to live in Window on its
  own.
- Actual: the Plug-in Manager opens only from the Window menu.
- Status: verify. Fixed in PR #52 (6cb969f9): a "Plugin Manager"
  button under the formats list in Settings › Plug-ins.

## B-022 The left pane's Channel Strip shows the Inspector, with "Plays: Nothing", on a Built-in Synth track
- Build: f2a8194f
- Where: the main window's left pane, set to Channel Strip; a new song
  with the instrument track "Inst 1" on Built-in Synth
- Expected: the Built-in Synth's channel strip (fader, inserts, sends).
- Actual: the Inspector's rows (Name, Plays, Input, Monitor, Takes,
  Armed), with Plays "Nothing", though the track header says Built-in
  Synth.
- Screenshot: the owner's screenshot, 2026-12-06 morning
- Status: open; not reproduced. A throwaway home with the owner's
  plug-in list, offline and live audio, shows the strip.
- Notes: The Inspector shows when the focused track's Built-in Synth
  destination isn't found among the mixer's destinations
  (`StripFocus::strip_of`). Settings had been opened, with nothing
  changed. Question: what came just before it?

## B-024 Recording an armed audio track does nothing
- Build: to be asked (beta 1 release or the test app)
- Where: a MacBook Pro; an audio track, armed; reported 2026-12-06
- Steps: 1. Arm an audio track, leaving its input at the default.
  2. Press Record. 3. Press Play.
- Actual: the transport stopped after four bars and nothing was recorded.
  With the track's input changed to the microphone, recording worked
  (owner, 2026-12-07).
- Expected: the default input records from the system's input, or VizDAW
  says why it can't; recording never stops on its own without a message.
- Status: verify. Fixed in PR #53 (merge 78f4996e). With no input
  chosen, the default input is the output device's own inputs if it has
  any, otherwise the system input, and it follows a change of system
  input. Checks M60 (MacBook) and L66 (Linux).
- Likely cause: a new audio track records "In 1" of the engine's input
  device. With no input device chosen in Settings, the Mac uses the
  output device's own inputs. On a MacBook Pro the speakers and the
  microphone are separate devices, so the speakers have none. Record is then refused with a status-line message ("…the audio
  input has 0 channel(s)") that is easy to miss, and Play runs as a plain
  play that stops at the song's end. Choosing the microphone gives the
  input channels, so it records.
- Notes: When the microphone permission is missing VizDAW should ask macOS,
  or show "VizDAW may not use audio input…". To ask: which Mac and build,
  the input hardware (the Mac mini has no built-in microphone), whether
  VizDAW is listed and on in Privacy & Security › Microphone (each new
  test build is a new app to that list), any status-line message, and
  where the input is being chosen (Settings › Audio or the track's Input).

## B-023 Plug-in B crashed while its editor was loading
- Build: f2a8194f
- Where: a throwaway home on the Mac mini; plug-in B (B-018's) added to
  the Built-in Synth's strip after plug-in A
- Actual: VizDAW quit (SIGSEGV) about 18 s after plug-in B's editor
  window opened showing "Loading…"; the host had not yet traced its load.
- Status: open; seen once.
- Notes: The crash is on the main thread, inside plug-in B's own
  interface code: an asynchronous slider update on a freed slider, called
  from its message queue's run-loop source. Report:
  `~/Library/Logs/DiagnosticReports/vizdaw-gpui-2026-12-06-090515.ips`.
  Which format (AU or VST3) is to be asked. Likely the same cause as
  B-020 (the plug-in's message queue ran on the wrong thread): to check
  with the fix.

# Session: 2026-12-05, build 9f063d3f (27.1 GPUI, `testbuild-2026-12-04b`), owner's own use on macOS

## B-018 A preset picked in an Audio Unit's own menu often doesn't load
- Build: 9f063d3f
- Where: a third-party Audio Unit's editor window, its own preset menu
- Steps: 1. Load an Audio Unit plug-in on a track. 2. Open its editor.
  3. Pick a preset from the plug-in's own preset menu.
- Expected: the preset loads, and the sound and the controls change.
- Actual: often the preset doesn't load.
- Screenshot: —
- Status: fixed in `main` via PR #48 (stale write-back, one "Change Plugin Settings" undo step, Close asks, editor focus). To verify in the next test build with M58 and a trace run; a pick from plug-in B's three-level list may still need the window patch that waits for that trace.
- Notes: Claude's diagnosis (read-only, 2026-12-05). Most likely: VizDAW
  doesn't notice a preset the plug-in loads from its own menu. A test
  program listening the way VizDAW does got no notice at all when a preset
  changed on three system Audio Units. VizDAW's record of the plug-in's
  values keeps the old preset and can write it back later (when the
  plug-in restarts after a latency change, or on undo or redo). The same
  gap means a preset change never marks the song edited, so closing
  without saving loses it with no question. Other candidates: the
  plug-in isn't rendered until the song first plays or a track is armed
  or monitoring; the 27.1 window taking the click or focus while the
  plug-in's menu is open. Questions: which plug-in, and instrument or
  effect? When it fails, (a) the menu closes with nothing chosen, (b) it
  shows the new name but the sound stays, or (c) it loads then jumps
  back (on Play?)? Had the song played since it was opened, and does
  Play make the preset take effect? Had you turned any of its knobs
  first, or is there automation for it? Was the keyboard connected with
  that track focused? Does a second pick work? Did it work in the 26.x
  beta?
  Owner's answers (2026-12-05): two third-party effect Audio Units, from
  two makers, each in an insert slot on an existing audio track. The menu closes with nothing chosen. The song had played;
  Play doesn't make it take effect. A second pick doesn't work either.
  Not tried in 26.x (presets weren't changed there). No keyboard
  connected. Editing the plug-in's controls works; only loading its
  presets fails, and it differs by plug-in:
  - Plug-in A (a channel-strip suite): its previous/next preset arrows in
    the main window don't load, and neither does its separate preset
    window: a double-click or Return there loads nothing, though Tab and
    the arrow keys move through the list.
  - Plug-in B (a compressor): its previous/next arrows load presets, but
    picking from its drop-down list of all presets doesn't.
  - Plug-in C (a compressor with a plain drop-down preset menu): works.
  Owner's screen recording (2026-12-05, 2:17 PM, 69 s), read by Claude:
  in plug-in A's own preset window a preset is chosen, and the plug-in's
  header then shows that preset's name in its highlight colour, which in
  that plug-in usually marks a preset changed after loading. That fits
  VizDAW writing its old values back over the new preset. Plug-in B's
  full list is three menu levels deep; a pick there changes nothing, while
  its arrows change the preset.

## B-019 A plug-in's editor reopens as a black window
- Build: 9f063d3f
- Where: an Audio Unit in an insert slot (plug-in A of B-018), its editor
  window
- Steps: 1. Open the plug-in's editor from the insert slot. 2. Close it
  with the window's close button. 3. Open it again from the insert slot.
- Expected: the plug-in's editor is drawn again.
- Actual: the window opens with its Bypass and Learn bar, but the
  plug-in's area is black.
- Screenshot: the owner's screen recording of 2026-12-05, 2:17 PM
- Status: likely cause fixed in `main` via PR #48: the editor's view grew to twice its container (only its lower-left quarter showed). To confirm with M58's reopen step; stays open until then.
- Notes: Seen once, after the B-018 preset attempts. Question: does it
  happen every time with that plug-in, and with others?

# Session: 2026-12-03, build ac33ca57 (27.1 GPUI, `next`; app built 07:18, after slice-icons merged), owner's manual checks on macOS

## B-002 A MIDI region can be copied onto an audio track
- Build: ac33ca57
- Where: arrangement, MIDI region → audio track
- Steps: 1. Select a MIDI region. 2. Copy it onto an audio track.
- Expected: refused; a MIDI region only goes on a MIDI or instrument track.
- Actual: the MIDI region lands on the audio track.
- Screenshot: —
- Status: fixed (84b884f2, 5cafe82b) in `main` via PR #45. To verify in the next test build: a region goes only on a track of its kind, by drag, ⌥-drag or paste; a blank track takes either kind; an import onto a selected track of the other kind gets a new track.
- Notes: Question: was it copy-and-paste (⌘C/⌘V), an Option-drag, or
  both? Does a plain drag (a move) do the same?

## B-003 The Arrow tool can't select a MIDI region
- Build: ac33ca57
- Where: arrangement, Arrow tool, MIDI region on a MIDI track
- Steps: 1. Choose the Arrow tool. 2. Click a MIDI region on its track.
- Expected: the region is selected (highlighted).
- Actual: the region is not selected.
- Screenshot: —
- Status: fixed — confirmed by the owner 2026-12-15 (MIDI blocks select and drag in the 27.2.0 test build).
- Notes: Questions: do audio regions select with the Arrow tool? Does a
  rubber-band drag over the MIDI region, or ⇧-click, select it? Does the
  click do anything else (move the playhead, open an editor)?

## B-004 Settings › Keys won't record ⌘W for Go to Locator 2
- Build: ac33ca57
- Where: Settings › Keys, Go to Locator 2 (manual check M21)
- Steps: 1. Settings › Keys. 2. Start recording a key on Go to Locator 2.
  3. Press ⌘W.
- Expected: ⌘W is recorded on the row; no window closes.
- Actual: ⌘W is not recorded.
- Screenshot: —
- Status: open
- Notes: Questions: did ⌘W close the Settings window (or another window),
  or did nothing happen? Does a plain key (no ⌘) record on that row? Did
  ⌘Q record on another row, or quit the app?

## B-005 Another app asks to lower security settings to load Multi-Q
- Build: ac33ca57
- Where: Settings › Plug-ins › Install Multi-Q for other apps (manual check M22)
- Steps: 1. Install Multi-Q for other apps. 2. Open another app that hosts
  AUs and load Multi-Q.
- Expected: the other app loads Multi-Q without a security prompt.
- Actual: the other app prompts to "lower security settings to proceed".
- Screenshot: —
- Status: fixed (e91fa427) in `main` via PR #45. To verify in the next test build: the Multi-Q install button is hidden until VizDAW has a Developer ID.
- Notes: Probably the installed component isn't signed and notarized, so
  macOS blocks it; to confirm. Owner's question: do we need "Install
  Multi-Q for other apps" at all? Revisit before fixing the signing.
  Questions: which app showed the prompt? Did the install land in
  ~/Library/Audio/Plug-Ins/Components, and did the second install ask to
  replace?

## B-006 A plug-in added to an insert slot doesn't open its editor window
- Build: ac33ca57
- Where: insert slot › plug-in browser (manual check M26)
- Steps: 1. Open an insert slot's browser. 2. Add a plug-in.
- Expected: the plug-in's editor window opens.
- Actual: the plug-in goes on the slot but no window opens.
- Screenshot: —
- Status: fixed (02616c4a) in `main` via PR #45. To verify in the next test build: adding a plug-in to an insert slot opens its editor.
- Notes: Questions: does the editor open when asked for directly (a click
  or double-click on the slot, or its menu)? Is it every format (AU, CLAP,
  VST3) or only some? Built-in plug-ins (Multi-Q) too?

## B-007 Double-clicking a number in the Transpose panel doesn't select it
- Build: ac33ca57
- Where: Modify › Transpose… panel, number fields (manual check M27b)
- Steps: 1. Open Modify › Transpose…. 2. Double-click the number in a field.
- Expected: the number is selected, so typing replaces it.
- Actual: the number is not selected.
- Screenshot: —
- Status: fixed (979a913f) in `main` via PR #45. To verify in the next test build (M53).
- Notes: Questions: does the double-click put the caret in the field at
  all? Does ⌘A in the field select it? Is it the same in other number
  fields (Audio Editor boxes, Settings)?

## B-008 Transpose "Apply To a Copy" +4 makes no copy
- Build: ac33ca57
- Where: Modify › Transpose… panel, Apply To a Copy (manual check M27c)
- Steps: 1. Select a MIDI block with notes. 2. Modify › Transpose…, To a
  Copy, +4. 3. Apply.
- Expected: the originals stay and a copy 4 semitones up is added.
- Actual: no copy is made.
- Screenshot: —
- Status: open
- Notes: Questions: did the original notes move up 4 instead, or did
  nothing change? Does Edit › Undo show a step for it?

## B-009 Transpose "Change Values": no shape pictures, and Apply changes nothing
- Build: ac33ca57
- Where: Modify › Transpose… panel, Change Values (manual check M27d)
- Steps: 1. Select notes with varied velocities. 2. Modify › Transpose…,
  Change Values. 3. Pick a shape. 4. Apply.
- Expected: each shape shows its picture; Apply changes the values as drawn.
- Actual: the shapes have no picture; Apply makes no visible change.
- Screenshot: —
- Status: fixed (6c4ad90b, 83ac3b5c) in `main` via PR #45. To verify in the next test build: Change Values starts with useful defaults, and an amount resets when the Operation crosses Scale. The shape pictures are a backlog row.
- Notes: A plain +4 transpose in place applies correctly, so Apply itself
  works; the failure is in Change Values (and To a Copy, B-008).

## B-010 Transpose panel's Template Name keeps the last template's name on reopen
- Build: ac33ca57
- Where: Modify › Transpose… panel, Template Name field (manual check M27e)
- Steps: 1. Save as Template with a name. 2. Save As the project, close,
  reopen. 3. Open Modify › Transpose….
- Expected: Template Name is empty (or the panel's own default) until a
  template is loaded.
- Actual: Template Name already shows the previous template's name before
  Load Template is chosen.
- Screenshot: —
- Status: fixed (6c4ad90b) in `main` via PR #45. To verify in the next test build: choosing a task clears the Template Name.
- Notes: The template itself is listed after reopen and loads and runs
  (M27e otherwise passes). Owner saw "some UI bugs"; this is the one
  reported. Question: did the panel's other settings also come back as
  the template's, or only the name?

## B-011 A note in the Piano Roll pane can't be dragged left or right
- Build: ac33ca57
- Where: Piano Roll (bottom pane), a single note
- Steps: 1. Open a MIDI block in the Piano Roll pane. 2. Click a note (it
  selects). 3. Drag it left or right.
- Expected: the note moves in time with the drag.
- Actual: the note selects, but a sideways drag doesn't move it. Changing
  its pitch (transposing it) works.
- Screenshot: —
- Status: fixed (270c42ba) in `main` via PR #45. To verify in the next test build (M55): a note moves from anywhere but its right end, which resizes.
- Notes: Found during M28. Exact Mode is off. First reported as "can't
  select a note"; corrected: selecting works, only the move in time fails.
  Questions: does the pitch change come from an up/down drag, or from the
  arrow keys / Transpose panel? Does ⌥←/→ (which passed in M27h) move the
  note in time? Is snap on, and at what value (a coarse snap could hide
  short drags)?

## B-012 A single click in a Strip Chart row doesn't set a value
- Build: ac33ca57
- Where: Strip Chart (⌘3), Draw tool, a row (manual check M28a)
- Steps: 1. Select a block, ⌘3. 2. Draw tool. 3. Click once in a row.
- Expected: the click sets one value at that spot.
- Actual: nothing is set.
- Screenshot: —
- Status: fixed (e3e210a4) in `main` via PR #45. To verify in the next test build: a click sets the nearest note's value.
- Notes: A left-to-right drag draws its line fine. Questions: does a
  right-to-left drag draw? Which row was clicked (velocity, a controller,
  automation)? Possibly the same click handling as B-003 and B-011.

## B-013 The Strip Chart's tool buttons have no icons
- Build: ac33ca57
- Where: Strip Chart (⌘3), tool buttons (Draw and the others)
- Steps: 1. Select a block, ⌘3. 2. Look at the tool buttons.
- Expected: each tool button shows its icon.
- Actual: the icons are missing (Draw at least).
- Screenshot: —
- Status: fixed (d17f7e82, 57b613b6) in `main` via PR #45. To verify in the next test build.
- Notes: The build includes the icons slice (ac33ca57 merged it at 07:14,
  the app was built at 07:18). Questions: are the buttons blank or do they
  show text? Is it every tool, and every theme? Are icons missing anywhere
  else (the arrangement's tools, the transport)?

## B-014 Strip Chart shapes Osc, Curve and Random don't draw as named
- Build: ac33ca57
- Where: Strip Chart (⌘3), Draw tool shapes (manual check M28b)
- Steps: 1. Select a block, ⌘3. 2. Draw tool, pick Osc, Curve or Random.
  3. Drag across a row.
- Expected: each draws its shape (a wave, a curve, random values).
- Actual: Osc, Curve and Random all fail.
- Screenshot: —
- Status: fixed (e3e210a4, af43e2f8) in `main` via PR #45. To verify in the next test build: a sideways drag fills the row with the shape, in Draw only.
- Notes: Line works (M28a). Questions: does each draw nothing, or a
  straight line? Did Step 1/64 against 1/8 make a difference? Any other
  shapes in the list, and do they work?

## B-015 Erase does nothing on the Strip Chart's velocity row
- Build: ac33ca57
- Where: Strip Chart (⌘3), Erase tool, Velocity row (manual check M28d)
- Steps: 1. Select a block, ⌘3. 2. Erase tool. 3. Drag across the
  Velocity row.
- Expected: per M28, Erase deletes a row's values, and on a note row it
  says why it cannot.
- Actual: nothing happens on the Velocity row. On the controller Volume
  row Erase works.
- Screenshot: —
- Status: answered: by design. Erase refuses on the Velocity row and says why in the status line at the window's bottom ("Erase works on controller, program and automation rows."); the line is small and shows for 6 s, so it was likely missed. The status timer now restarts when the same message repeats (97a1c834). Close this if you agree.
- Notes: Velocities belong to notes, so the Velocity row may be the "note
  row" the check means: then refusing is right and the bug is that it is
  silent (no message saying why). To confirm against the design. Question:
  did a status line or alert say anything?

## B-016 The channel strip's fader doesn't follow volume automation on playback
- Build: ac33ca57
- Where: Strip Chart volume row → Mixer channel strip fader (manual check M28e)
- Steps: 1. Set a track to Auto. 2. Draw a volume fade in its Strip Chart
  row. 3. Play.
- Expected: the track fades as drawn and its fader moves with it; the
  List shows the two Automation rows at "0.0%" and about "63%".
- Actual: the fader on the channel strip doesn't move, though the volume
  automation is there in the List and the Strip Chart.
- Screenshot: —
- Status: not reproduced. The fader follows Fader automation the same way as pan and sends, and tests cover it. Likely cause: the row drawn was "Controller 7 (Volume)", which is MIDI CC 7 to the synth (it fades the sound, not the fader). The fader's row is Automation › "Fader · Built-in Synth". Reopen with the row's name if it happens on that row.
- Notes: Questions: does the sound fade (only the fader drawing is
  wrong), or does it stay at full level? Was the track's mode Auto (or
  Read) at the time? Did the List show the two rows at "0.0%" and "63%"?
  Mute, pan and sends automation do play back (M28f passed), so the
  playback of automation works in general; look at the volume target.

## B-017 Regions and notes can't be selected and deleted in the arrangement or a sequence; ⌘A doesn't help
- Build: ac33ca57
- Where: arrangement, and a sequence window (MIDI notes and audio)
- Steps: 1. Click a region in the arrangement, press Delete. 2. In the
  arrangement or a sequence window, press ⌘A, then Delete.
- Expected: the clicked region is deleted; ⌘A selects all the notes or
  audio, and Delete removes them.
- Actual: a region can't be selected and deleted; ⌘A doesn't select
  (or the Delete that follows doesn't delete) notes or audio.
- Screenshot: —
- Status: fixed (97a1c834) in `main` via PR #45. To verify in the next test build (M54): Delete removes selected regions in the arrangement, and ⌘A selects every event in the view.
- Notes: Found during M28f. Likely tied to B-003 (Arrow tool can't select
  a MIDI region). Questions: does ⌘A highlight anything at all? Does
  Edit › Select All, and Edit › Delete from the menu, behave differently
  from the keys? Does Backspace (⌫) differ from Forward Delete (⌦)? Does
  a rubber band select regions that then delete?

# Session: 2026-11-19, build dd36914d (26.0.0), README checks 439–456 run by Claude through the control channel

## B-001 A VCA's automation track exports to DAWproject as a synth track
- Build: dd36914d
- Where: File › Export DAWproject, a project with a VCA that has automation
- Steps: 1. Make a VCA from two strips. 2. Set it to Touch, play and move
  its level (this makes the track "VCA VCA 1 Fader"). 3. Export a
  DAWproject. 4. Import it as a new project.
- Expected: the VCA's moves go out as the VCA channel's automation; no
  extra track.
- Actual: the export counts the VCA's track as a sixth track and reports
  "Track … plays the built-in synth"; on import, "VCA VCA 1 Fader" comes
  back as an instrument track on Built-in Synth with no events. The VCA
  itself comes back with level, mute and solo (check 447 holds).
- Status: fixed on `next` (c8f5e542; labels 445d425f). To verify in the 27.1 app (`controller-checks.md`, DAWproject import row).
- Notes: The report said "7 automation points" were written, so the moves
  may also reach the VCA channel; not yet traced. The track name repeats
  "VCA" ("VCA VCA 1 Fader", `StripLane.swift:172`) when the VCA keeps its
  default name; the strip's accessibility labels do the same ("Fader of VCA
  VCA 1").
