# VizDAW app (SwiftUI shell)

A minimal macOS 14+ app over the Rust core (`crates/core-ffi`, UniFFI).
It builds with the Command Line Tools alone; no Xcode project.

## Build and run

```bash
scripts/build-ffi.sh              # Rust static library + generated Swift bindings
scripts/swift.sh run VizDAW       # opens a window (add --demo to start with the demo)
scripts/swift.sh test             # Swift Testing suite (needs build-ffi.sh first)
scripts/make-app.sh               # dist/VizDAW.app, ad-hoc signed
```

`scripts/swift.sh` adds `--build-system native` and the Swift Testing
framework paths that the Command Line Tools need. With full Xcode installed
it runs plain `swift`.

Launch arguments: `--demo` opens the demo project; a path ending in
`.vizdaw` opens that project; `--no-scan` skips the plugin scan at launch;
`--control PATH` turns on the agent control channel (below); `--smoke`
plays the demo for 3 s with the mixer open, puts the system's AUDelay
on the first strip and opens its window, prints the transport, the mixer
and the editor size, and exits 0 when all of them worked. `--smoke` uses a
temporary support folder and never scans.

## Plugins

- The catalog lives in `~/Library/Application Support/VizDAW/plugins.json`
  (`VIZDAW_SUPPORT_DIR` moves the whole folder, crash markers included;
  with it set, preferences are kept in memory, not saved).
  At launch VizDAW scans new or changed AU and CLAP plugins in the
  background with `vizdaw-scan` (next to the app's executable in the
  bundle; `scripts/swift.sh` points `VIZDAW_SCANNER` at
  `target/ffi/vizdaw-scan`).
- Window > Plugin Manager (⌥⌘P) lists every plugin with its status;
  disable one that crashes VizDAW there. Window > Mixer (⌥⌘M) shows the
  focused document's mixer.
- The built-in synth plays through its strip's constant-power pan, so it
  is 3 dB quieter than in 2c (3a ruling).
- Muting a strip also silences its pre-fader sends (plan 3c ruling).

## Editors (plan 4a)

- The document window shows the arrangement (the selected sequence's
  tracks and their blocks) over the bottom pane's editor (plan 7a: Left,
  Bottom and Right Pane, see steps 199-206). The piano roll (plan 4b),
  list (4c), Strip Chart (4d), drum grid (4e) and audio editor (7c) are
  all built.
  Cmd-1 to Cmd-4 choose piano roll, list, Strip Chart or drum grid and
  Cmd-5 the audio editor;
  Option-Cmd-1 to Option-Cmd-4 open one in its own window.
- Blocks follow the arrangement bar's rule (silence gap, fixed bars,
  whole track);
  a reference is always its own purple block named after its sequence.
  Drag moves, Option-drag copies, dragging onto another track merges; G
  toggles snap; Escape cancels a drag; a drag in the ruler selects a time
  range, a click there locates.
- Keys follow the key bindings (plan 4f): every command, menu item or
  not, has a stable ID and can be bound in VizDAW > Settings > Keys;
  menus show the bound keys. Single unmodified keys drive the transport
  and the modes (Space, S, R, Y, K, Return, comma and period, L, O, I, T,
  G; Shift-comma and Shift-period rewind and fast-forward a bar, plan 7d); P, E and U focus the Position, Edit In and Punch In fields; 0-9 go
  to locators, Option-digit sets one and Option-Shift-digit clears it.
  A text field always keeps the keys it types: a letter typed into any
  field is never a shortcut, and while a text field (rename, comment,
  keyboard slot, reference parameters, a panel's field) has the keyboard
  the single-key and Option/Shift transport, locator and mode commands
  are unavailable. A plain key VizDAW does not use goes to the window,
  never to the main menu. In a plugin window plain keys go to the plugin
  (the single-key transport shortcuts do not work while a plugin window
  is in front; Command keys do). While an input method is composing,
  keys go to the text.
- The editor layout (the bottom pane's editor, editor windows and their
  frames, the sequence list's order, block rule, light mode, snap, zoom,
  and from plan 7a each main view's panes and the document window's
  frame) is saved in the project's `ui.json` when you save; it is not an
  undo step.

`VIZDAW_AUDIO=offline` renders through the offline backend in real time
(no sound, device label "Offline"). Never set it for normal use.

Generated files (not in git): `app/Sources/VizDAWCore/vizdaw_ffi.swift`,
`app/Sources/vizdaw_ffiFFI/include/`, `target/ffi/`, `dist/`.

## Agent control channel

Off by default. `VizDAW --control PATH` (or `VIZDAW_CONTROL=PATH`) listens
for JSON-lines requests on a Unix socket at PATH (spec
`docs/superpowers/specs/2026-10-18-control-channel-design.md`). The
socket's folder must be private (VizDAW makes it 0700 when missing and
refuses one other users can open); the socket is 0600 and goes when
VizDAW quits. There is no network port. While the channel is on VizDAW
opens no dialog of its own: a call that would needs the answer as a
parameter (`dialog_required` names the dialog and the parameter, for
example `app.open` asks for `restore_autosave` when an autosave exists),
and alerts (app-level and documents' alerts, which open no sheet) are
printed to stderr once each and listed by `state.get windows`; a
document's alert also stays in `state.get document` until it is replaced.
Undo and redo answer `busy` while a plugin call is on the main thread, and
`modify.template` answers `unavailable` when there are no templates. Model
edits and loads refuse tick positions or lengths beyond +-2^40.

Automation (plan 5e-1): `automation.set_mode {"strips": "all" | "1,2",
"mode": "touch"}`, `automation.gesture {"target": "fader:3", "phase":
"touch" | "value" | "release", "value": "0.5"}` (targets `fader:`, `pan:`,
`mute:`, `solo:` with a strip ID, `send:<strip>:<n>` with n from 1,
`param:<slot>:<param>`, `vca:<vca>`; values are text, 0 to 1) and `automation.suspend`
(absent `on` toggles; it is app-wide). A `touch` without `value` starts at
the value heard now. A touch from the channel lasts until its release, a
Stop's landing keeps it, closing the window ends it; a Locate or a Play
while writing lands what was written so far.
Each call is its own connection, so a touch outlives the call that made
it: a client that lost track of its touches releases the ones `state.get
automation` lists. A release takes no `value`, and a release of a target
that is not touched (or no longer exists) does nothing and answers `ran`.
`state.get automation` lists each strip's mode, the touched targets and
whether automation is suspended or being written. `state.get input`'s
`levels` are each channel's peak since the last read (held, so a quiet
read can still show a recent peak) and its list is as long as the channel
count at the last poll (one poll stale after a device change).

Windows and panes (plan 7a): `state.get layout` answers the document
window's main view (`arrange` or `mix`), each view's left, bottom and
right panes (shown, view, size and the views on that pane's list) and
what the left pane shows (`left_shows`: `strip`, `inspector`, `sequences`,
`nothing` or `hidden`; `left_strip`: the strip the rule picks).
`state.get editor`'s `detail` is the bottom pane's editor whether or not
it shows; `state.get layout` says whether it does.
`ui.view_arrange` and `ui.view_mix` switch the main view;
`ui.toggle_left`, `ui.toggle_bottom` and `ui.toggle_right` show and hide
a pane (absent `on` toggles); `ui.pane {"pane": "right", "view":
"markers", "size": 300, "shown": true, "main": "mix"}` sets one pane of
one view, refusing a view off that pane's list with `invalid_params` and
changing nothing. None of them opens a dialog; `window.mixer` and
`window.media_pool` still open their own windows.

`vizctl` drives it from a shell:

```bash
cargo build -p vizctl && scripts/make-app.sh
target/debug/vizctl launch --app dist/VizDAW.app --demo --env VIZDAW_AUDIO=offline
export VIZDAW_CONTROL=/tmp/vizctl-.../ctl/vizdaw.sock   # the socket launch printed
target/debug/vizctl state windows
target/debug/vizctl run transport.play_stop && target/debug/vizctl wait playing
target/debug/vizctl screenshot --out /tmp/play.png
target/debug/vizctl find Play          # element IDs for click, drag and key
target/debug/vizctl key space && target/debug/vizctl wait stopped
target/debug/vizctl quit
```

`launch` runs VizDAW in a throwaway home (its own `HOME`, support folder
(`VIZDAW_SUPPORT_DIR`) and log under `/tmp`, no plugin scan), never in
yours. It passes `-ApplePersistenceIgnoreState YES`, and with
`VIZDAW_SUPPORT_DIR` set the app keeps preferences in memory, so a launched
VizDAW never reads or writes your real preferences. `vizctl --help` lists
every command; `vizctl commands` lists the menu commands by ID. `--timeout`
and `--timeout-ms` must be finite numbers (otherwise exit 2);
`--restore-autosave` takes only `true` or `false`. Exit codes: 0 done, 1
VizDAW answered with an error, 2 bad usage, 3 no connection, launch failure
or timeout. `launch` refuses (exit 3) a `--home` where a VizDAW still
answers, before touching its log, and an existing `--home` that is a link,
belongs to another user or others can write to; without `--home` it makes a
new private folder in `/tmp`. Clicks and keys go into
VizDAW's own windows: VizDAW need not be the active app and the pointer does
not move. A `ui.click` on an element is refused (`no_element`) when the
element's frame is non-finite or empty or its centre lies outside the
window; only mouse events posted by the channel are accepted as first clicks.
A key runs what the current key bindings give it (plan 4f): its command
on the window's document (a menu command's too, with `dialog_required`
for one that would open a dialog), a sequence's keyboard slot, or, typed
into a text field or unbound, the window's own handling.

Agents implementing or reviewing VizDAW may run checklist steps this way
against a throwaway home, read state and attach screenshots; computer-use
tools stay banned. A screenshot does not replace steps that need ears,
VoiceOver or real devices.

## Manual smoke test

1. `scripts/build-ffi.sh && scripts/swift.sh run VizDAW`. A window appears
   in front with a menu bar (File, Edit, View, Editors, Modify, Sequence,
   Region, Drum, Transport, Step, Automation, Window).
2. File > Create Demo Project. A second window opens; the sidebar shows
   Song under "Top-level" and Beat (1) and Groove (2) under "Used as
   reference".
3. Song is selected; the arrangement shows the tracks Groove and Chords. Press
   Space: the demo sounds through the speakers, the position display
   advances (the Bar readout reads bar.beat.unit, the Time readout m:ss.fff), the tempo slows over the last two
   bars, and playback stops by itself at the end.
4. Press Space again and, while it plays, click M in the Chords track header: the
   chords drop out within a moment. Edit > Undo Set Track Mute/Solo/Arm
   brings them back.
5. Double-click Beat in the sidebar, type `Kit`, press Return; the title
   gains " — Edited". Typing a space in the name field types a space and
   does not start playback.
6. File > Save As… `~/Desktop/demo.vizdaw`, close the window (Cmd-W),
   File > Open… and choose `~/Desktop/demo.vizdaw`: the sequence is still
   called Kit. Choosing a folder without `.vizdaw` shows an alert.
7. Unplug or switch the output device during playback: within a moment
   playback continues on the new device from the same position (the UI may
   pause briefly); if no output device is left, an alert appears.
8. `scripts/make-app.sh`, then `open dist/VizDAW.app`; double-click
   `~/Desktop/demo.vizdaw` in Finder: it opens in VizDAW.

### Plugins (plan 3c)

Use `dist/VizDAW.app` from step 8 and your own plugins (for example
Diva, a CLAP effect, a reverb, a compressor with a sidechain input and a
multi-output drum instrument).

9. Launch: within a minute the scan finishes (Window > Plugin Manager
   shows "Scanning n of m…" until then). Every installed plugin is listed
   with name, vendor, format, version, type and status. The search field
   and the AU/CLAP filter narrow the table.
10. Open the demo, then Window > Mixer: strips "Built-in Synth" and
    "Master", each with a fader, pan, M/S, an output menu and a meter that
    moves while playing. The bar along the top of the mixer shows the
    DSP load.
11. The mixer's bar > Instruments > "Built-in Piano: MIDI → Plugin…": the
    browser lists instruments grouped by vendor; pick Diva. A "Built-in
    Piano" instrument strip appears; its slot turns green once loaded.
    Play Song: the chords sound through Diva. (Instruments > New Plugin
    Instrument… adds a destination of its own.) Double-click the slot: a window
    "Built-in Piano — Diva" shows Diva's own editor. Turning a knob in it and then
    Edit > Undo returns the knob (one undo step per drag). Closing the
    window does not remove the plugin.
12. On a strip, "+": add a CLAP effect and an AU effect. Drag the second
    above the first: the order changes. Bypass one from its slot menu
    and from its window's header. Remove one, then Undo: it comes back
    with the settings it had.
13. "Add Bus", rename it "Verb" (double-click its name), add a reverb to
    it, add a send from the "Built-in Piano" strip to Verb; drag the send level and
    toggle Pre: the reverb follows. Solo that strip: the bus still
    sounds, other strips go dim and silent.
14. Sidechain: put a compressor with a sidechain input on a pad strip,
    choose the kick's strip in its Sidechain menu, play: the pad ducks on
    the kick.
15. Multi-output: with a multi-output instrument, the strip's name menu
    offers "Add Outputs"; add one: a new strip plays that output.
16. Tempo sync: an AU delay set to a note value follows the song's tempo
    (it slows over the last two bars of Song).
17. Plugin Manager: with the project playing, turn the CLAP effect off.
    At once, in every open project, its slot turns into the dimmed
    placeholder "Disabled in Plugin Manager" (an open plugin window for
    it shows no editor) and audio passes through. Turn it back on: the
    slot reloads with the settings it had. "Rescan All" scans every
    plugin; a crashing plugin shows "Blocklisted: crashed (signal 11)" and
    "Clear Blocklist" scans it again.
18. Save, leave two plugin windows open, close the project and reopen
    it: both windows reopen.
19. Safe mode: open a project with a heavy plugin and quit VizDAW with
    `kill -9` while it loads (Activity Monitor > Force Quit works too).
    Reopen the project: "VizDAW quit unexpectedly while this project was
    open, while loading ‹plugin›" offers Open with Plugins Off / Open
    Normally / Cancel / Disable ‹plugin›. With plugins off, every slot is
    dimmed "Plugins off (safe mode)"; a slot's Load and a strip's "Load
    All" load them. Opening with Shift held asks the same question.
20. Autosave: edit a saved project, wait 2 minutes (or load a plugin),
    then `kill -9` VizDAW. Reopen: "has an autosave newer than its last
    save" offers Restore Autosave / Open Last Saved; restoring shows the
    edit and the title says Edited.

### Editors (plan 4a)

Use the demo project (File > Create Demo Project; its window is titled
"Untitled" until saved) unless a step says otherwise.

21. Song shows two track rows. Groove holds two purple "Groove" reference
    blocks (bars 1-4 and 5-8); Chords one blue block with small note dashes
    (bars 1-12). The ruler numbers bars 1, 2, 3...; with Cmd-scroll or a
    pinch the view zooms around the pointer and the bar labels thin out
    when zoomed far out.
22. Playhead: press Space. The red playhead glides smoothly (no visible
    steps), slows over the last two bars, and when it reaches the right
    edge the view jumps one page. Turn Follow off: the view stays put.
    Stop: the playhead stays where playback stopped.
23. Ruler: drag in the ruler from bar 2 to bar 4 with any tool chosen: the
    range is shaded (snapped to beats) in the ruler and across both tracks.
    Click in the ruler: the Bar and Time readouts and the Position field jump there.
24. Drag feel: press on the second Groove block and move 2 points: nothing
    moves. Drag it one bar right: it follows the pointer (and, while
    playing, the music follows within a moment). Press Escape before
    releasing: it snaps back and Edit has no new undo step. Drag again and
    release: Edit > Undo Move Block puts it back in one step. With Snap off
    (G) it moves freely.
25. Option-drag the Chords block one bar right: a copy appears and the
    original stays (Undo Copy Block). Drag the Chords block down onto the
    Groove row: its events join that track (Undo restores). Drag a block to
    the right edge and hold: the view scrolls and the block keeps following.
26. Track headers: M, S and R toggle mute, solo and record arm (mute is
    audible while playing); the destination menu lists the instruments;
    double-click a track name, type, Return renames it; "+ Add Track" opens
    a menu of New Audio Track, New Instrument Track and New MIDI Track, and
    the new track is named "Audio 1", "Inst 1" or "MIDI 1" (the number
    counts up per kind). Light drawing: Light > On draws outlines only; Automatic
    draws filled blocks for the demo (fewer than 1 500 visible).
27. Blocks menu > 1 Bar: Chords splits into twelve blocks; Whole Track joins
    them.
28. Sidebar: Groove shows 2 and Beat 1 (uses). Drag Groove above Beat: the
    order sticks after Save and reopen. Context menu > Comment... shows the
    comment under the name; Keyboard Slot... with Option and "a" shows
    Option-A. Duplicate adds "Groove copy". "+" > New from Template > Drum
    Kit adds and selects "Sequence 1" with a drum track "Drums"; Same Tracks
    as Song copies Song's tracks and tempo without events. Delete... on Beat
    asks first (it is in use) and removes Groove's references to it; Undo
    brings both back.
29. Make a reference: drag in the ruler over bars 1-4, Sequence > Make
    Reference from Selection (Option-Cmd-R): Song gains a new sequence in
    the sidebar and the selected range of every track becomes one purple
    block. Undo restores the events. A right-click on the Chords block >
    Make Reference does the same for that block.
30. Open a reference: double-click a Groove block: the arrangement shows
    Groove, the sidebar selects it, and "◀ Song" goes back (Cmd-[ too).
31. Reference context menu (right-click a Groove block): Make Private Copy
    makes "Groove copy" and relabels that block only; Flatten replaces the
    block with ordinary events (the drums and bass inline); Re-point To >
    Beat relabels it; Re-point To > Song shows "reference cycle..." in the
    status line and changes nothing; Parameters... (the repeats sheet) with
    Repeats 2 doubles the block, Transpose +5 is audible. Each is one Undo
    step.
32. Bottom pane: double-click the Chords block: the pane below shows the
    piano roll (see plan 4b); Cmd-2 switches to List; Option-Cmd-1 opens a
    "Piano Roll — Untitled" window. Option-Cmd-2 also opens a List window.
    Select Beat in the sidebar, open a window on it, then Delete... Beat:
    the window closes (so does one whose track disappears, for example
    through Undo). Move and resize one, Save As `~/Desktop/editors.vizdaw`,
    close the project and reopen it: the window comes back (now titled "...
    — editors") at the same place; the arrangement keeps its block rule,
    snap and zoom. Window frames and the sidebar order are saved with the
    project on Save; moving a window alone does not mark the project edited.
33. Busy: put an AU v3 instrument with a slow editor on a strip (plan 3c
    steps), open its window and, while it is opening, drag a block and
    release: no alert appears; the block lands (perhaps a moment later) and
    Undo reverts it in one step.
34. Typing never plays: with a project open and stopped, press Space in
    each of these and check that a space is typed and playback does not
    start: the track name field (double-click a track name), the sidebar
    rename field, the Comment... editor, the Keyboard Slot... key field,
    and the Parameters... sheet (focus the Repeats stepper, press Space).
    Return in the track name field commits the name and does not jump to
    the start.
35. VoiceOver (Cmd-F5): the arrangement is a group "Arrangement"; moving
    through it reads blocks such as "Block on Chords, bars 1 to 12, 40
    events" and "Reference to Groove on Groove, bars 1 to 4"; VO-Space on a
    block selects it. The track headers read "Instrument track, Chords, Built-in Piano"; the
    arrangement bar's controls (tool, Snap, Blocks, Light, Follow, zoom)
    are labelled.

### Piano roll (plan 4b)

Use the demo project (File > Create Demo Project) unless a step says
otherwise. The audio engine starts on the first Play: until then pressing a
note shows "Notes sound once the audio engine runs: press Play once." once,
so press Space twice (play, stop) before the sound steps.

36. Double-click the Chords block: the bottom pane shows the piano roll with
    its bar (Arrow/Pencil/Eraser, Keyboard, Tracks, Insert Into, Audio,
    Expression, row-height and zoom buttons), a keyboard on the left with
    its C keys labelled (C4, C5), the ruler, and one three-note chord per
    bar in orange (Chords is Song's second track, after Groove; track colours
    follow the track's position) with black-key rows shaded and a line under
    every C. The Keyboard toggle hides the keys (the column stays). Taller
    Rows / Shorter Rows (hover help) and the zoom buttons change the rows
    and the zoom; Cmd-scroll zooms around the pointer; scrolling moves both
    ways and the keyboard follows. Key labels disappear below 8-point rows.
37. Sound: click a note: it is outlined (selected) and sounds while the
    button is held and stops on release. Click a key: it sounds; drag down
    the keyboard: each key plays in turn; release: silence.
38. Cursor zones: over a note's left edge the pointer is an open hand, over
    the middle up-down arrows, over the right edge a resize arrow. Zoom out
    until notes are a few points wide: the zones still work (the middle
    stays reachable, nothing flickers). Drag the middle of a note up two
    rows: it follows in semitones and sounds at each new pitch; release,
    then Edit > Undo Transpose Notes restores it in one step. Drag the left
    edge one quarter right: it moves on the grid (Undo Move Notes). Drag
    the right edge: the length changes on the grid (Undo Resize Notes).
    Option-drag the left edge or the middle: a copy appears (Undo Copy
    Notes). Press Escape during any drag: everything snaps back, the sound
    stops and Edit has no new undo step.
39. Rubber band: with the arrow, drag over empty space around a chord: its
    three notes are selected; drag one of them up: all three move together;
    drag far up: the chord stops when its top note reaches G9 (no
    squashing).
40. Pencil: choose Pencil and click an empty row: a one-grid-step note
    appears and sounds while held; Edit shows Undo Insert Note. Drag right
    from empty space: the new note's length follows the pointer in grid
    steps (one undo step, "Insert Note"). Press G (snap off): the pencil
    paints any length. Eraser: a click deletes a note; dragging across
    notes deletes each one crossed, with one undo step "Undo Erase Notes".
    Select notes and press Delete: they go (one undo step).
41. Several tracks: double-click a Groove block (it opens Groove), then
    double-click its Bass block. Tracks > Drums adds the Drums track. It has
    no notes of its own (it only references Beat), so use Insert Into >
    Drums and the pencil to add a few notes: they are drawn in blue (Drums
    is Groove's first track) and the Bass notes (orange, its second) are
    drawn fainter while Drums is the active track. Press a Bass note: "Insert
    Into" switches back to Bass and the Bass notes are drawn on top.
    Overlapping notes of the two tracks: the click picks the one drawn on
    top. Tracks > Drums again hides it (the target's own track, Bass, cannot
    be hidden).
42. Playing: Transport > Loop on, Space; drag a chord note up and hold it
    while the loop restarts: the dragged note keeps sounding until you
    release; the music follows the edit; Stop silences everything.
43. Torn window: Option-Cmd-1 opens "Piano Roll — Untitled" on the same
    target. With it in front: Space plays and stops, Cmd-Z undoes (the
    Edit menu names the step), Cmd-2 switches that window to List,
    Option-Cmd-1 opens another window on its target, Cmd-1 to Cmd-4 switch
    that window and Option-Cmd-1 to Option-Cmd-4 open windows from it. Open
    a second project (File > New, then Create Demo Project) with its own
    piano-roll window: while a window of one project is in front, Space,
    Cmd-Z and the shortcuts act on that project only; click the other
    project's window and they move to it. Press and hold a keyboard key in
    a torn window and close it with Cmd-W: no note keeps sounding.
44. Audio: File > Create Demo Project with Audio; press Cmd-1 with nothing
    selected: the piano roll shows Song with the Chords and Loop tracks. Under
    the notes the strip "Audio 1-2" holds two teal regions labelled Loop at
    bars 1 and 5 (silent until sub-project 5). M and S toggle mute and solo
    of the "Audio 1-2" mixer strip (Window > Mixer shows the same, and a
    toggle there shows here); Undo reverts. Drag a region one bar right: it
    moves on the grid (Undo Move Region). The Audio toggle hides the strip.
45. Expression: the pane under the strip shows "Bend ▾" and a centre line.
    Select a chord note and draw across it in the pane: a stepped line
    follows the pointer inside that note only (Undo Draw Expression). "Bend
    ▾" > Registered 74 (Timbre) shows that kind; the eraser removes values
    (Undo Erase Expression). Escape during a stroke removes it. Save As,
    close, reopen: the values and the chosen kind are still there. (The
    built-in instruments are MIDI 1.0 and ignore per-note data; the compile
    report says so.) The Expression toggle hides the pane.
46. Nudge: VizDAW > Settings… (Cmd-,) shows "Nudge in Time" (Step: Edit
    Grid) and "Nudge in Pitch" (Step: Semitones, Amount: 1). Select a chord:
    Option-Right (Editors > Nudge Later) moves it one grid step later,
    Option-Left back, Option-Up a semitone up, Option-Down back. The items
    are disabled with nothing selected. Choose Scale Steps with "Follow the
    sequence's key signature" on: Option-Up turns C-E-G into D-F-A (C
    major). Turn following off, Root D, Scale Dorian: steps follow D
    Dorian. Quit and relaunch: the settings are kept (not in a `vizctl`
    home or with `VIZDAW_SUPPORT_DIR` set: preferences then stay in
    memory). In a track name field
    and the Comment... editor Option-arrows move the text cursor, not notes.
47. Busy: with an AU v3 instrument whose editor opens slowly (plan 3c
    steps), start opening it and at once drag a piano-roll note and
    release: no note keeps sounding, and the drag lands (perhaps a moment
    later) as one undo step. If a note-off cannot be delivered the status
    line says "A note may still be sounding — press Stop."; Stop silences it.
48. VoiceOver (Cmd-F5): the piano roll is a group "Piano Roll" whose notes
    read like "Note C4, bar 1 beat 1, velocity 56"; VO-Space selects one.
    The keyboard reads "Keyboard", the strip "Audio Regions" with "Mute
    Audio 1-2" and "Solo Audio 1-2", its regions "Region on Loop, Audio
    1-2", the pane "Expression: Per-Note Pitch Bend".
49. Layout: change Keyboard, row height and zoom, show an extra track, Save,
    close and reopen: the piano roll and its torn windows come back the
    same.
50. Typing never plays (again): with a project open and stopped, press Space
    in the text fields added or reused by 4b (the track name field, the
    Comment... editor, the Settings window fields) and check a space is
    typed and playback does not start; Space in the piano roll itself still
    plays and stops.

### List editor and Select and Modify (plan 4c)

Use the demo project (File > Create Demo Project; its window is titled
"Untitled" until saved) unless a step says otherwise. In the demo, Song's
Chords track holds 36 notes (three per bar, bars 1-12, velocity 56), a
Program and a Controller 7 = 100 event at 1.1.0 and two Pitch Bend events in
bar 12 (the block has 40 events); Song's tempo map is 120 BPM at 1.1.0, a
120 ramp at 11.1.0 and 90 at 13.1.0. The status line is the strip under the
editors (and at the bottom of the panel).

51. List: double-click the Chords block and press Cmd-2: the bottom pane
    shows an "Event List" table with the columns Position, Length, Kind,
    Destination, Data 1, Data 2 and Mute (a Track column appears only when
    the list covers more than one track) and "40 rows" in its bar. The first
    rows at 1.1.0 are Program (Data 1 0), Controller (7, 100) and three
    "Note" rows (pitch name such as C4 in Data 1, velocity 56 in Data 2).
    Click a row, then use Up and Down: the cursor moves; the selected rows
    are the document's selection (Cmd-1 shows those notes selected in the
    piano roll; Cmd-2 comes back).
52. Typing a position: click a note row in bar 1 and press Return: its
    Position cell edits. Type 3 and press Return: the note moves to 3.1.0,
    the list scrolls to it and keeps it selected (the cursor follows the
    moved event, not the old row) and Edit shows "Undo Move Events". On
    another note press Return, type ".3" and Return: only its beat changes;
    type "..480": only its unit changes. Type "abc": the status line says
    "abc" is not a position (type a bar, bar.beat or bar.beat.unit) and the
    cell shows the old value. Return on the Program row works the same way.
53. Cells and keys: click a note row, press Return (Position edits), then
    Tab: the cursor moves through Length, Destination, Data 1 and Data 2
    (Tab skips read-only cells; Shift-Tab goes back). In Data 1 type D4, in
    Data 2 type 100: each changed cell is one undo step "Edit Event" and the
    list stays on the row; a cell you leave unchanged adds no step. Type
    "H9" in Data 1: the status line explains the refusal. Escape in any cell
    leaves it unchanged with no undo step and the table keeps the keyboard.
    Double-click a cell edits it too; Delete removes the selected rows
    ("Undo Delete Events").
54. Typing never plays: while a cell is edited, Space types a space and the
    transport does not start, and Return commits the cell without the
    playhead jumping to the start. With the list focused but not
    editing, Return edits the selected row (it does not return to the
    start) and Space plays and stops. Click the arrangement: Return returns
    to the start again.
55. Insert: with a note row selected click "Insert Note": a C4 quarter note
    (velocity 100) appears at the selected row's position and becomes the
    selection ("Undo Insert Events"). With no row selected it goes at the
    stopped playhead if that lies in the block, else at the block's start.
    Open the arrow of the Insert button, choose Controller: a Controller 7
    = 64 appears and the button now reads "Insert Controller". Press Cmd-I
    (Editors > Insert Event): another controller is added at the new
    selected row's position. Insert's menu offers Note, Controller, Pitch
    Bend, Channel Pressure, Poly Pressure, Program, SysEx and Text and, in
    a block's list, no Reference, Audio Region, Tempo, Meter or Marker.
    While a cell is edited the Cmd-I item is greyed.
56. Optional columns: Columns > turn on End, Release Velocity and SMPTE and
    pick SMPTE Frame Rate 25 fps (Length is on by default and can be turned
    off): End appears after Position, Release before Mute and SMPTE before
    Mute. A note's End is its Position plus its Length. Type 00:00:02:00 in
    the SMPTE cell of a bar-1 note: it moves to 2.1.0 (two seconds at 120
    BPM; "Undo Move Events"). Type 2.1.0 in a note's End cell: its length
    changes ("Undo Edit Event"); an End before the note's Position is
    refused in the status line. Type 64 in a Release cell: it changes.
    Quit and relaunch: the column choices and the frame rate are kept (not
    in a `vizctl` home or with `VIZDAW_SUPPORT_DIR` set).
57. Filters: Show lists every kind (Note, Controller, ... Marker) and the
    destinations Built-in Piano, Built-in Bass and Built-in Drums. Turn off
    Controller: the Controller row disappears and the row count drops; turn
    off Built-in Piano (the Chords track's destination): every row
    disappears; Show Everything restores them. Option-Cmd-2 opens a second
    list window on the same block: it shows everything (the filter is per
    list). In the first list turn off Controller and choose Apply to All
    Lists: the other list hides Controller too. Choose Save as Default
    (this keeps hidden kinds only, not destinations), then File > Create
    Demo Project and press Cmd-2 on its Chords block: that list starts with
    Controller hidden. Restore with Show Everything and Save as Default.
58. Whole sequence: click Song in the sidebar, click empty arrangement
    space (nothing selected) and press Cmd-2: at 1.1.0 the list shows a
    Tempo row (Data 1 120.00, Data 2 jump) and a Meter and Key row (4/4, C
    major), then every track's rows with a Track column (Groove, Chords);
    Tempo rows for 11.1.0 (120.00, ramp) and 13.1.0 (90.00, jump) follow in
    position order. Select a note row in bar 3 and choose Insert > Marker
    (the menu now also offers Tempo, Meter and Marker): "Marker 1" appears
    at 3.1.0 (Data 2 holds its name, editable; Undo Set Markers). Type 100
    in the first Tempo row's Data 1: the tempo changes ("Undo Set Tempo")
    and Play is slower.
59. Tempo, meter and marker refusals: the first Tempo and Meter rows'
    Position cells do not edit (Return does nothing); press Delete on the
    first Tempo row: the status says "The first tempo change stays." On
    the 13.1.0 tempo row type 11 in Position: "A tempo change is already
    at that position." Select the 11.1.0 Tempo row and choose Insert >
    Meter: a Meter row appears at 11.1.0; type 11.2 in its Position: "Meter
    changes must start on a barline."; type 12: it moves to 12.1.0. Select
    the first Tempo row (1.1.0) and choose Insert > Meter: "There is
    already a meter change at the next barline." Clear a marker's Data 2:
    "A marker needs a name."
60. References: Song's list shows two "Reference" rows (Data 1 "Groove",
    Data 2 "×1 0" and "×1 +5"). Type "×2 +12" (or "x2 +12") in the first
    one's Data 2: that use repeats twice an octave up ("Undo Edit Event");
    "abc" is refused with a hint. Select a Reference row and press Cmd-Down
    (or double-click its Kind or Data 1 cell): the list and the
    arrangement show Groove; Sequence > Back to Parent Sequence (Cmd-[)
    returns the arrangement to Song.
61. MIDI In (needs a MIDI keyboard connected): in a Chords list turn on MIDI
    In and select a note row, then play a key: the row takes the played
    pitch and velocity ("Undo Edit Event"). Edit a Data 1 cell (Return,
    Tab until Data 1) and play: the note name appears in the cell, selected,
    and Return commits it; in a Data 2 cell the played velocity (0-127)
    appears. With two projects open, play: only the front project's list
    receives (the other's MIDI In stays on but ignores the notes). Press
    Cmd-1 (the pane becomes the piano roll) and play: nothing is entered;
    Cmd-2 again shows a list whose MIDI In is off. Turn MIDI In off: playing
    changes nothing. If input cannot start the status line says "MIDI input
    couldn't start." With no keyboard, MIDI In does nothing.
62. Modify menu and panel: Modify lists Select by Rule... (Ctrl-Cmd-S),
    Transpose... (Ctrl-Cmd-T), Quantize... (Ctrl-Cmd-U), Change Values...
    (Ctrl-Cmd-M), Move... (Ctrl-Cmd-V), Modify Again (Ctrl-Cmd-R),
    Templates and Exact Mode (Ctrl-Cmd-E). Select the Chords block and
    choose Transpose...: the floating panel "Select and Modify — Untitled"
    opens with Task "Transpose", the Modify switch on and a "semitones"
    field. Type 12 and press Apply: the chords move up an octave and Edit
    shows "Undo Transpose". Choose each other menu item: the panel's Task
    follows it. Choose "To a Copy", Transpose, type 4, Apply: a harmonizing
    copy a third higher appears and the originals stay. The panel floats
    above the document windows; note that it also floats above the windows
    of other open projects (each project has its own panel) and hides when
    VizDAW is not the active app.
63. Select half: select the Chords block, Modify > Select by Rule... (Ctrl-
    Cmd-S): Select is on and Modify off, Kind is Note and Position is inside
    the block. Add Condition > Pitch (it starts inside C4 to C5): set "to"
    to E4 and press Apply: only notes from C4 to E4 are selected, in the
    list and the piano roll, and Edit gains no undo step. Set Result to
    "Refine the Selection", change the Pitch comparison to "is" (C4 to C4)
    and Apply: only the C4 notes stay selected. Set Result to "Replace the
    Selection", click empty arrangement space (nothing selected) and
    Apply: the status says "Select tracks to search first: drag in a ruler
    or select a block." Set Result to "Refine the Selection" and Apply
    again with nothing selected: that message does not appear (Refine skips
    the check). The minus button removes a condition; Match "Any Condition"
    selects notes meeting either of two conditions.
64. Shapes: select the Chords block, Modify > Change Values... (Ctrl-Cmd-M):
    it starts as Velocity, Add, Constant. Choose Operation "Set to", Amount
    "Along a Line", from 20 to 120 and Apply: the list shows velocities
    rising across the selection ("Undo Change Velocity"); the Curve picker
    offers Straight, Ease In, Ease Out and S-Curve. Choose Amount
    "Oscillating", Wave Square, low 30, high 110, period 8.0 and Apply: the
    velocities alternate bar by bar between 110 and 30. Type "abc" in a
    field: it turns red and Apply says "Fix the fields marked in red
    first." Modify... in the list bar opens the panel on Change Values with
    that list's hidden kinds left alone.
65. Templates and Modify Again: choose Transpose..., type 12, type "Octave
    Up" in Template name and Save as Template: the panel's Templates menu
    lists Load "Octave Up" and Delete "Octave Up", and Modify > Templates
    lists "Octave Up". Save As, close and reopen the project: the template
    is still there. Select other notes and choose Modify > Templates >
    Octave Up: it runs at once ("Undo Transpose"). Modify > Modify Again now
    reads "Modify Again: Transpose" (Ctrl-Cmd-R) and repeats the last
    modification on the current selection, in place even after a "To a
    Copy"; the panel's Modify Again button shows "Modify Again changes the
    selection in place." on hover and is disabled in a project with no
    modification yet. Delete "Octave Up" in the panel: Templates in the
    Modify menu is greyed again. Saving a template with no name says "Name
    the template first."
66. Exact mode: open the piano roll (Cmd-1) on Chords and choose Modify >
    Exact Mode (Ctrl-Cmd-E; the piano roll bar's Exact toggle shows it
    too). Drag a chord note's left edge one beat right: it follows the
    pointer and, on release, goes back while the panel opens on Move with
    "by" 1.0 and "Apply
    acts on the dragged events."; Apply moves it as one undo step. A
    middle-zone drag straight up three rows opens Transpose with semitones
    3; a diagonal middle drag opens whichever axis is stronger with a
    notice "The vertical part of the drag was left out." or "The horizontal
    part of the drag was left out."; an end-zone drag opens Change Values
    (Length, Add); an Option-drag of a note's start or middle opens
    Move/Transpose with "To a Copy" chosen (end-zone drags resize and ignore
    Option); a rubber band opens Select by Rule with Kind, Position and
    Pitch conditions (Shift-band: Result "Add to the Selection"). Drag a
    Chords block one bar right in the arrangement: Move opens with "by" 4.0;
    Option-drag it one bar right in its own track: Move opens with "by" 4.0
    and "To a Copy" chosen, and Apply leaves the original and adds the copy
    as one undo step. An Option-drag of a block into another track copies at
    once, as usual. Region drags (Audio project), a drag into another track,
    pencil clicks, the eraser and expression strokes still apply as usual.
    Escape during a drag opens nothing and leaves no undo step. Turn Exact
    Mode off: drags apply again.
67. Keyboard and VoiceOver: with the panel in front, Cmd-Z undoes in its
    document, Space in a panel field types a space and playback does not
    start, and Space with no field focused does not play; Space and Return in
    the Template name and condition fields type. Close the panel and reopen
    it with Ctrl-Cmd-M: it comes back where it was. With a torn list or
    piano roll window in front, the Modify menu and Modify Again act on that
    window's document. With VoiceOver (Cmd-F5) the list is a table "Event
    List" with the column names as headers and rows that read like "Note
    C4, bar 1 beat 1, velocity 56", "Controller, bar 1 beat 1, 7, 100" or
    "Tempo, bar 1 beat 1, 120.00, jump" (with the row's own values); the
    panel's controls read their labels (Task, Result, Match, Operation,
    Apply, Comparison, Amount, Curve, Wave, "Pitch from", "Pitch to",
    Remove Condition, Template name).


### Strip Chart and automation (plan 4d)

Use the demo project (File > Create Demo Project) unless a step says
otherwise. Its built-in synth plays through the "Built-in Synth" strip; Song
holds Groove and Chords. Turn snap on (the default, quarters) unless a step
says otherwise. "The level" means what you hear and the master meter.

68. Strip Chart: double-click the Chords block and press Cmd-3: the bottom
    pane shows "Strip Chart" with one row titled "Velocity ▾" and a bar
    (Mode: Draw, Modify, Erase; Shape; Step; Rows: 1). The chords' 36
    velocities show as bars at their starts; selected notes are accented.
    Rows + makes a second row "Controller 7 (Volume) ▾" showing the
    Controller 7 = 100 event at 1.1.0 as a held step.
69. Draw: in the velocity row drag from bar 1 near the bottom to bar 4 near
    the top: the bars follow the pointer while dragging and the notes of bars
    1–4 rise in a straight line; Edit > Undo "Change Velocity" restores them
    in one step. A drag from right to left works the same way. A single
    click sets the one note at that grid line. A drag that leaves the row
    above or below pins its end at the top or bottom.
70. Shapes: in the controller row choose Shape Curved (Ease In), Flat,
    Random, Free and Oscillator (Sine, Musical 1/4; then Clock 250 ms; then
    Bars 1 with a meter change added in the list) and draw over bars 5–8
    each time: the steps follow the shape; Free follows the pointer; an
    Oscillator's period stays a quarter, 250 ms, or one bar whatever the
    bar's length; Step 1/64 gives a denser line than 1/8. Each drawing
    replaces the controller events in its range ("Draw Controllers").
71. Modify: Mode Modify, Operation Scale: drawing a flat line at the top
    over bars 1–4 doubles those velocities, at the middle leaves them,
    at the bottom zeroes them; Add at the middle changes nothing; Max Limit
    and Min Limit clip; Compress drawn as a rectangle maps the lowest value
    in its range to its bottom and the highest to its top; in a Length row,
    Legato makes each note end at the next; in the controller row Thin
    (Step 1/4) leaves one event per quarter and Thicken fills between.
    Option at the press limits the change to the selected notes.
72. Erase: Mode Erase in the controller row deletes the controller events
    under the drag; in the velocity row the status says "Erase works on
    controller, program and automation rows." and nothing changes. Escape
    during any drag leaves no undo step.
73. Automation: add a track "Auto" to Song (track header menu), select it,
    press Cmd-3; on the row title choose Automation > Built-in Synth >
    Fader · Built-in Synth; draw a straight line from bar 1 at the bottom to
    bar 5 at about two thirds up. Play from bar 1: the chords fade in
    smoothly (no zipper noise, no clicks), reaching about unity at bar 5;
    the list (Cmd-2 on Auto) shows two Automation rows "Fader · strip …"
    with "0.0%" and about "63%".
74. Stop and move: stop in the middle of the fade: the level stays where it
    stopped; start an auditioned note (piano keyboard) to hear it. Move the
    mixer's Built-in Synth fader: the level follows the fader. Play again
    from bar 1: automation takes over at once. While playing, moving the
    fader does not hold (automation wins). Delete the Auto track's points and
    play: the fader's own value plays.
    With an insert whose parameter is automated, bypass it during playback
    and un-bypass it: the parameter jumps to where the automation is now,
    not to stale values.
75. Mute, solo, pan and sends: add rows Mute · Built-in Synth and Pan ·
    Built-in Synth to Auto's Strip Chart; draw mute on for bar 3 only (top
    half), pan from left to right over bars 1–4: playback mutes exactly for
    bar 3 (the mute row shows a held block) and pans across; with a bus and
    a send (mixer), Send 1 automation changes the bus level; Solo on a bus
    silences what does not feed it.
76. Plugin parameters: add the system's AUDelay (or the CLAP test gain if
    installed) as an insert on Built-in Synth; Automation lists it with its
    automatable parameters; draw Dry/Wet Mix (or Gain) from 0 to full over
    bars 1–4 and play: the effect follows; the plugin's own window moves its
    control while playing; no "Set Plugin Parameters" undo steps appear.
    Stop: the plugin keeps the last value.
77. Velocity scale and tempo: a row Automation > Velocity Scale > (the
    chords' destination) drawn low over bars 1–4 makes those chords softer
    on playback (the notes' own velocities in the list do not change). A
    Tempo row drawn as a straight line from 120 down to 60 over bars 5–8 gives
    a smooth slow-down; the list shows two tempo rows (the first "ramp"),
    the transport's BPM falls steadily, and the ruler's bar lines spread. Drawing a tempo
    line inside an existing tempo ramp leaves the tempo before and after the
    drawn range unchanged.
78. Panel and exact mode: Modify > Change Values… (Ctrl-Cmd-M), Operation
    Strip Chart Line: target, operation and shape pickers and the From, To,
    Start, End and Step fields edit the line numerically; an Automation
    Target condition lists the targets; Apply acts on the selection (one undo
    step); Modify Again repeats it. With Exact Mode on (Ctrl-Cmd-E) a Strip
    Chart drag previews, goes back on release, and opens the panel with the
    same line and a Position condition; Apply then makes it. The Kind
    condition's menu offers "Automation". With several tracks selected,
    Modify acts on every selected track even though the chart shows only the
    shown track.
79. Scale time: in the piano roll select two chords and Command-drag the end
    of the last selected note one beat right: both chords stretch around the
    first one's start ("Scale Time", one undo step); with Exact Mode on the
    panel opens on Scale Time with the ratio filled in.
80. Windows and VoiceOver: Option-Cmd-3 opens the Strip Chart in its own
    window with the same rows; changing rows in one does not change the
    other; Save, close and reopen the project: rows, bar settings and the
    window come back. With VoiceOver (Cmd-F5) the chart is a group "Strip
    Chart" whose values read like "Velocity 56, bar 1 beat 1" or "Fader ·
    Built-in Synth -6.0 dB, bar 3 beat 1"; the bar's controls read their
    labels (Mode, Operation, Shape, Curve, Wave, Period Kind, Period,
    Phase, Step, Rows).

### Control channel (plan CC)

Run these from a shell in the repository, with `V=target/debug/vizctl`.

81. Off by default, in a throwaway home (never your real one; `vizctl
    launch` always turns the channel on, so start the binary directly):
    `HOME=$(mktemp -d) VIZDAW_SUPPORT_DIR=$(mktemp -d)
    dist/VizDAW.app/Contents/MacOS/VizDAW` without `--control` and with
    `VIZDAW_CONTROL` unset prints no "control channel on" line, and no
    socket appears anywhere. Quit it.
82. `$V launch --app dist/VizDAW.app --demo` prints `pid`, `socket`,
    `home` and `log`; `ls -l` of the socket's folder shows `drwx------`
    and the socket `srw-------`; with `VIZDAW_CONTROL` set to it,
    `$V state windows` lists one "document" window titled "Untitled".
    A second `$V launch` with the same `--home` fails: "another VizDAW is
    listening".
83. `$V run transport.play_stop`, `$V wait playing`, `$V screenshot --out
    /tmp/play.png`: the PNG shows the arrangement with Groove's purple
    reference block, the Chords block and the red playhead, even while
    VizDAW's window is behind other windows. `$V run transport.play_stop`
    and `$V wait stopped`.
84. Dialogs: `$V run file.save` answers `dialog_required` with dialog
    "Save" and no panel appears; `$V run file.save '{"path":
    "/tmp/Demo.vizdaw"}'` saves (the window title becomes "Demo").
    `$V open /tmp/Demo.vizdaw` opens a second window.
85. Input: `$V find Play` gives the transport bar's Play button ID;
    `$V click <ID>` plays without the pointer moving or VizDAW coming to
    the front;
    `$V key space` stops; `$V drag 600,168 800,168` (points in the
    arrangement's ruler, from `$V find Arrangement`) selects a range
    (`$V state selection` shows `time_range`); with VoiceOver on, its
    outline sits on the block it reads.
86. Hostile input and quitting: `printf 'garbage\n' | nc -U
    $VIZDAW_CONTROL` answers `parse_error`; `$V call nope` answers
    `unknown_command`; `$V quit`: VizDAW quits and the socket file is gone.

### Drum grid (plan 4e)

Use the demo project. To reach Beat, double-click Song's first Groove
block, then Groove's Beat block; its track "Drums" is a drum track with
rows Kick, Snare and Closed Hat. Groove's own Drums track is a plain track
that references Beat, not a drum track. Snap stays on (quarters) unless a
step says otherwise.

87. Open: click Beat's block and press Cmd-4. The bottom pane shows
    "Drum Grid" with a bar (Paint/Erase, Step Matrix, 1/16, 1/16, 1/32,
    Vel 100, +, "Drums: Off") and row headers Kick C2, Snare D2 and
    Closed Hat F#2 under a "Drums" header. Kick lights the cells at beats
    1 and 3, Snare at 2 and 4, Closed Hat every eighth, brighter on the
    beats (louder hits). The ruler, zoom (Cmd-scroll) and playhead work
    as in the other editors. At the default document window width
    (980 pt) the bar fits on its one line: every control is visible and
    none is clipped at either edge (check by eye; channel screenshots
    cannot show the SwiftUI bar yet).
88. Paint: click an empty Kick cell: it lights; Edit > Undo "Paint Drum
    Hits" takes it back. Click a lit cell: it goes dark ("Erase Drum
    Hits"). Drag along the Snare row: every cell the drag passes lights
    while dragging, and the whole run is one undo step; dragging back
    towards the start shrinks the run; Escape during the drag leaves
    nothing. A drag that wanders into other rows stays on its own row.
89. Settings: Spacing 1/8 makes a drag light every second cell; Length
    1/16 makes new hits longer; Step 1/8 halves the number of cells, and a
    cell lights when any hit starts in it. Timeline shows the hits at
    their true starts and lengths: a click on a hit erases it, a click
    elsewhere paints one at the grid line before the pointer (G toggles
    snap; with snap off, exactly where you click).
90. Erase tool: choose Erase; a drag erases every hit it crosses; a click
    on an empty cell does nothing and adds no undo step.
91. Velocity lane: right-click Snare's header > Show Velocity: the row
    grows a track with a bar per hit. Painting in that row sets each new
    hit's velocity from the pointer's height (top 127, bottom 1); a run
    dragged up and down gives each hit the velocity where the pointer
    passed it, and the bars and the cells' brightness show it. Vel in the
    bar sets new hits in rows whose velocity lane is hidden.
92. Rows: + adds "Open Hat" (A#2) and selects it. Double-click a row name
    to rename it. Drag a row header up or down to reorder; onto another
    drum track to move it there; below the last track ("Drop a row here to
    give it a track of its own") to give it a new track named after it,
    its notes going along. Escape during a row-header drag cancels it:
    nothing moves and no undo step is added. The header menu's Split Row
    to Own Track does the same as the last drop; Remove Row deletes the
    row and its notes. Each is one undo step, and the arrangement shows
    the new track.
93. Drum tracks: in Song, right-click the Chords track header > Drum Track:
    Chords becomes a drum track with a row per pitch, and Cmd-4 on Song
    shows it; Drum Track again makes it a normal track (its notes stay).
    Drum > Drum Track does the same for the selected track (click its
    block first). A sequence without drum tracks shows "No Drum Tracks".
94. Play quantize and nudge: play Beat (Space) and choose "Drums: Off" >
    1/8 Swing 66%: the hats' offbeats play late (a shuffle) while the
    list editor still shows them on the grid. Nudge Later a few times:
    the drums play slightly behind Groove's bass (play Groove); the menu
    reads "Nudge: +360 ticks". Off and Nudge Earlier undo it; both are
    saved with the project.
95. Clean starts: play Song from the middle of a beat (click in the
    ruler): the first drum hits heard are the ones after the position,
    never the rest of a hit that began earlier. Play Beat, then mute and
    unmute Beat's Drums track while it plays (unmute mid-bar): the drums
    come back at their next hit; the same with solo. (Groove's Drums track
    is a plain track referencing Beat, not a drum track, so test the mute
    on Beat itself.)
96. Windows and the Drum menu: Option-Cmd-4 opens the grid in its own
    window; Drum > Add Drum Row, Show Velocity, Split Row to Own Track and
    Remove Drum Row act on the grid you last clicked in (its selected
    row), Drum > Timeline View switches every grid. Save, close and
    reopen: the bar's settings and the window come back.
97. VoiceOver (Cmd-F5): the grid is a group "Drum Grid" whose cells read
    "Kick, bar 1 beat 1, on, velocity 96" or "Snare, bar 1 beat 1 tick
    3840, off"; the headers are a group "Drum Rows" reading "Kick, C2,
    Drums, Built-in Drums". Every row header shows its destination; one
    inherited from the track is dimmed, one set on the row itself is
    drawn at full strength. The "Drums" header band reads "Drums ·
    Built-in Drums"; a row with a destination of its own shows it after
    its name.
98. Channel: with `vizctl` (steps 81–86) and VizDAW in the background,
    `$V run editors.drum_grid_window` on Beat (selected in the sidebar),
    then `$V find "Snare, bar 1 beat 1 tick 3840, off"` gives a cell ID;
    `$V click <ID>` paints it (`$V state document` shows undo "Paint Drum
    Hits") without VizDAW coming to the front. `$V run drum.add_row` adds
    and selects a row, `$V run drum.remove_row` removes it again, and
    `$V run drum.timeline '{"on": true}'` switches the view; in a fresh
    launch, `$V run drum.split_row` before any row was clicked answers
    `unavailable`.

### Keys and step entry (plan 4f)

Use the demo project in a throwaway home (VizDAW > Settings changes
preferences). Keys are the defaults unless a step changes them.

99. Menus and defaults: the Transport menu lists Play / Stop (Space),
    Stop (S), Play Selection (Option-Space), Play from Selection
    (Shift-Space), Play from Edit-In (Y), Record (R, dimmed until a
    sequence is selected) and Scrub (K, always dimmed), Return to Start
    (Return), Rewind and Fast Forward (Shift-comma, Shift-period; plan 7d),
    Previous and Next Marker (comma, period), Loop (L), Overdub (O), Punch (I), the Go
    to ... Field items (P, E, U) and Arm Previous/Next Track
    (Option-Shift-Up/Down). The Step menu lists Step Entry (T) and the
    note values 1/1 to 1/32 (1-6), Dotted (.), Triplet (/), Tie (=), Rest
    (0) and Delete Last Step (Delete, shown as ⌫ in the menu); Editors >
    Snap to Grid is G. Check the glyphs by eye: Delete Last Step shows ⌫
    (not ⌦), and the note values show the number row's 1-6. Bind a keypad
    key as a command's first key (Settings > Keys): the menu shows it as
    its digit; pressing the keypad key runs the command.
100. Transport keys: S while Song plays stops and goes back to where
    playback actually began; select a time range in the ruler and press
    Option-Space: only the range plays, loop on or off; Shift-Space plays
    on from its start; with markers in Song (list editor: insert two
    Marker rows), comma and period jump between them. O and I tick
    Overdub and Punch (they matter once you record, steps 144-154); K does
    nothing (`$V run transport.scrub` answers `unavailable`: "Scrubbing is
    not available yet."); R records (plan 7d: the old "R does nothing" is gone).
    Open a plugin's window (Plugins) and type letters: they go to the
    plugin, not to VizDAW's commands (single-key transport shortcuts do
    not work while a plugin window is in front; Command keys do). A plain
    key VizDAW does not use never rings through to the main menu.
101. Fields: P (or one click on the field) selects the Position field's text: type `5` and Return: the
    playhead jumps to bar 5 and the keys work again; `9:3:480` (colons,
    commas or spaces separate like dots) lands on bar 9 beat 3 and a half.
    E focuses Edit In: typing `3` and pressing Return selects bar 3 in the
    ruler; Tab to Edit
    Out and type `7` and Return: the range runs to bar 7 (Tab and
    Shift-Tab go round all five fields, so Edit Out and Punch Out, which
    have no key, are reached from the keyboard); an Edit Out
    before Edit In is refused in the status line. U focuses Punch In; Punch Out
    before Punch In is refused. Escape in a field puts its text back; so does clicking away
    (plan 7d: Return or Tab commits, nothing else does).
    Typing letters into any text field (a field, the sidebar rename, the
    list editor's cells) types them and never runs a key; while such a
    field has the keyboard, the single-key and Option/Shift transport,
    locator and mode commands are unavailable (a menu item is dimmed).
    With a Japanese (or other) input method composing in a field, Return
    confirms the text and does not press the sheet's button.
102. Locators: at bar 5 press Option-2; Return goes to bar 1; 2 jumps to
    bar 5; Option-Shift-2 clears it, and 2 then does nothing (`$V run
    locator.go_2` answers `unavailable`: "Locator 2 is not set."). Locators
    are saved with the project.
103. Record arm: Option-Shift-Down arms Song's first track (the header's
    arm button lights), again moves the arm to the next track (one track
    armed), Option-Shift-Up moves it back; past the last track the status
    line says there is none. Each move is one undo step "Move Record Arm".
104. Step entry: select Chords' block, stop, put the playhead on bar 2
    and press T: the transport bar above the arrangement shows "Step Entry
    · Chords · 1/4". Press 4 (1/8) and play a chord on a MIDI keyboard:
    when the last key is released, the chord is entered at bar 2 as one
    undo step "Step Entry", selected, and the playhead moves on an
    eighth. Press = (tie: the chord grows by an eighth), 0 (a rest: the
    playhead moves on, nothing is entered), . (dotted: the bar shows "1/8
    dotted"), then Delete twice (the rest, then the tie taken back; the
    playhead goes back with them) and once more (the chord goes).
    Clicking in the ruler moves where the next step goes. Number keys
    choose values only while step entry is on; T turns it off and 0–9
    are locators again. Step entry ends with a status line the moment
    the shown sequence changes (select another sequence) or its track is
    deleted: the step bar goes, Step > Step Entry is unchecked, 2 jumps
    to locator 2 and one T starts step entry in the shown sequence.
    While playing, step keys only say "Stop playing to enter steps." in
    the status line (Delete deletes nothing). Holding T, L, O, I, G or
    Space, or a keyboard slot's key, acts once; holding 0, = or Delete
    repeats. With no MIDI keyboard, `vizctl run step.notes
    '{"pitches": "C4 E4 G4"}'` enters a chord.
105. Reserved number row: Settings > Keys > "Number keys always go to
    locators": during step entry 1-6 go to locators and the keypad's 1-6
    choose values.
106. Keyboard slots: give Groove the slot Option-G (sidebar > Keyboard
    Slot...). Option-G selects Groove and plays it from its start; during
    step entry in Song it enters a reference to Groove at the playhead and
    moves on by Groove's length ("Step Entry"). A slot Cmd-S is refused in
    the sheet: "⌘S is the key of “Save”."; a slot whose key is a step-entry
    command's key (for example Delete) is refused the same way, naming that
    command ("Delete is the key of “Delete Last Step”."); a key that is
    also a global command's (4) names the global one ("Go to Locator 4").
    A slot Cmd-Q is refused: "⌘Q is the key of “Quit VizDAW”." (so are ⌘H,
    ⌥⌘H, ⌘M, ⌘, ⌘W and ⌘Tab). Return and Escape in the keyboard-slot sheet's field
    still Save and Cancel.
107. Keys settings: Settings > Keys lists every command by menu with its
    keys (step entry's marked). Record on Stop, press X: X stops; record
    Space for Stop: "Space is the key of “Play / Stop”. Replace it?" -
    Replace moves it, Cancel keeps both as they were. Reset puts a
    command's keys back; Save... writes a `.vizkeys` file; Reset All, then
    Load... brings the saved keys back; a damaged file is refused with its
    reason and changes nothing. Menus show the new keys at once: after
    recording X for Stop, open the Transport menu: Stop shows X (no
    relaunch, no other menu opened first).
108. Channel: `$V key t`, `$V key 4`, `$V run step.notes '{"pitches":
    "60 64"}'`, `$V state editor` shows `"step": {"value": "eighth", ...}`
    and the transport's locators; `$V run keys.load '{"path":
    "/tmp/x.vizkeys"}'` loads a bindings file and `$V key` follows it;
    `$V state editor` reads the snap division snake_case
    (`thirty_second`).

### Audio playback (plan 5a)

Use a throwaway home (`vizctl launch`) and a few audio files of your own:
a WAV, an AIFF, an MP3 or AAC, and one at 44.1 kHz.

109. New project: File > New opens a "New Project" dialog ("Every audio
     file of the project is stored in this format.") with Sample rate and
     Bit depth pop-ups, pre-filled with 48 kHz / 24-bit; choose 44.1 kHz
     and 16-bit and press Create. The next File > New offers 44.1 kHz /
     16-bit. File > Project Settings… shows "Format: 44.1 kHz, 16-bit.
     The project has no audio files yet."
110. Import Audio: open the demo, select a track, put the playhead on bar
     3 and choose File > Import Audio… (⇧⌘I) with one stereo WAV. A bar
     shows "Importing audio…" with progress and a Cancel button, then the
     region sits on that track at bar 3. Undo removes it (one step,
     "Import Audio"). Import two files at once: each gets a new track
     "Audio n". A text file renamed `.wav` in the batch is listed by a
     bar (Dismiss clears it) and the others import; imported alone, it
     raises an "Import Failed" alert.
111. It plays: Play from bar 1. The region sounds through the output path
     strip "Audio 1" (use the plain Create Demo Project) in the mixer; its fader, pan, mute and solo work; the
     region's sound starts at its bar exactly (record the output or
     listen against the click of a MIDI track).
112. Loops and locates: loop bars 3–4 over a long region: the loop wraps
     with no gap or click beyond the region's own audio at the seam.
     Click in the ruler in the middle of a region while playing: the
     sound resumes from there at once. No "Disk too slow: some audio
     played as silence." bar shows on a normal disk (if it does, Dismiss
     clears it).
113. Formats: use the project from step 109 (44.1 kHz / 16-bit, with a
     file imported into it; the demo is not in that format). File >
     Project Settings… says how many audio files the change converts
     (one undo step); choose 48 kHz / 24-bit and press
     Change: a "Converting media…" bar, then the regions sit where they
     were and sound the same. Edit > Undo ("Change Project Format")
     restores 44.1 kHz and the old files.
114. Media in another format: in a saved project, replace a file in its
     `Media/` folder (Finder > Show Package Contents) with a CAF at
     another rate, then switch back to VizDAW: a bar says "1 media file
     is not in the project format (…) and stay silent."; that region is
     silent. "Convert 1 File": the bar goes and the region plays.
     `$V state media` lists the item with `"offline": false` afterwards.
115. Missing media: rename a media file in Finder and switch back: its
     region is silent and `$V state media` shows `"offline_reason":
     "missing"`; rename it back and switch again: it plays.
116. Device rate: in Audio MIDI Setup set the output to 44.1 kHz, open a
     48 kHz project and press Play: VizDAW switches the device to 48 kHz
     (Audio MIDI Setup shows it). With a device that cannot run at 48 kHz
     (or set the project to 192 kHz on a 48 kHz-only device), after the
     first Play a bar says "The audio device runs at … ; this project is
     …. Audio regions are muted." while MIDI still plays, and "Change
     Project Rate to …" converts the project to the device's rate.
     Afterwards set the device's rate in Audio MIDI Setup back to what it
     was (the throwaway home does not protect this system setting).
117. Save As during a job: in a saved project, import a long or large
     audio file (a few hundred MB, or several files at once) so the
     "Importing audio…" bar stays up for a while, and at once choose File
     > Save As…: it is refused with "Wait for the import or conversion
     to finish, then save." Once the bar ends, Save As works.

### Regions in the editors (plan 5b)

Use a throwaway home (`vizctl launch`), a few audio files of your own
(one long, one stereo WAV), and the Finder.

118. Waveforms: open the demo and Import Audio… a stereo WAV onto a track.
     Within a second its region in the arrangement shows the waveform of
     both channels. Zoom in until single samples show (the waveform may
     look blocky for a moment, then sharp) and out until the whole song
     fits: it stays drawn, scrolling never stalls. Open the Piano Roll on
     the sequence: the region strip draws the same waveform.
119. Fades: with the arrow tool, drag the region's top-left corner square
     to the right: the waveform ramps in and a line shows the fade; Edit
     > Undo says "Undo Fade In". Drag the top-right square to the left
     ("Fade Out"). Right-click inside a fade: "Fade In: Linear …
     S-Curve" with the current shape checked; choose S-Curve and listen.
     A region narrower than about 24 points shows no handles.
120. Gain: drag the region's top edge up: a readout shows "+3.0 dB" and
     the waveform grows; release: one step "Region Gain". With ⇧ the
     steps are finer. ⌥-click the top edge: back to "0.0 dB".
121. Region menu: select the region; Region > Normalize… offers -0.3;
     enter -1: the loudest peak reaches -1 dBFS (the waveform touches
     near the top), one step "Normalize". Put the playhead inside the
     region: Region > Fade In to Cursor and Fade Out from Cursor set the
     fades there; Remove Fades clears them. With nothing selected the
     items are disabled; with the playhead outside the region the status
     line says "the cursor is not inside a selected audio region".
122. Drag-in: drag a WAV from the Finder onto a track at bar 3: a bar
     "Importing audio…", then a region at bar 3 (snapped to the grid).
     Drop two files below the last track: two new tracks "Audio n". Drop a
     file on the Piano Roll's region strip: it lands on that region's
     track. A text file renamed `.wav` among them is listed in a Problems
     bar.
123. Media Pool: Window > Media Pool lists Name, Duration, Channels,
     Origin, Uses, Used and Offline. Select Unused selects items no
     region uses; Compact removes them (one undo step). Rename… renames
     (the arrangement's VoiceOver label follows). Reveal in Finder shows
     the file. Import… adds files to the pool only. Delete on an item
     in use first lists its regions ("Song › Audio 3, bar 1"), then
     removes the item and those regions as one step. Double-click a row
     (or Select Regions): its sequence shows with its regions selected.
124. Offline and Relink: save, close, move one media file out of the
     package (Show Package Contents > Media), reopen: the "missing or
     changed" sheet lists it as Missing and its region is hatched and
     says "Offline". Locate… the moved file: the bar "Relinking media…",
     then the region plays again (the file is copied into Media/ as
     "<name> 2.caf"). Leave Offline closes the sheet; File > Relink
     Media… reopens it while something is offline. Search Folder… on the
     folder holding the moved file finds it even renamed. Replace a
     media file with another of the same length and format (copy one in
     under its name) and switch back to VizDAW: after a moment the item
     is "Changed" and silent; put the original back: it plays.
125. Retention: in a saved project, import a file, Undo, Save: the file
     is still in Media/. Make any other edit and Save: the file is now
     in the Finder's Trash (Put Back restores it). Compact an unused
     item and Save: its file stays (Undo could bring it back) until
     another edit and Save. Once, run `cargo test -p platform-macos --
     --ignored a_file_goes_to_the_real_trash`: a
     "vizdaw-trash-check-<pid>.txt" appears in the Trash (delete it).
126. Overview cache: quit, delete the package's `Media/.overviews`
     folder, reopen: waveforms come back within a second or two; a
     garbage file put there in place of a `.vzov` is replaced the same
     way.
127. Channel: with a region selected, `$V run region.normalize
     '{"peak_db": "-0.3"}'` answers with `"undo": "Normalize"`; `$V run
     region.normalize` fails naming the "Normalize" dialog; `$V run
     media.relink '{"media": 1, "path": "/abs/file.wav"}'` waits for the
     job; `$V state media` shows `used_percent` and, for a changed file,
     `"offline_reason": "changed"`; `$V run window.media_pool` opens the
     pool and `$V state windows` lists it as `media_pool`.
128. Look and access: switch macOS between Light and Dark appearance:
     regions, waveforms, handles and the offline hatching follow the
     system colours. With VoiceOver, regions read "Region <name> on
     <track>, bar n, gain …"; the Relink sheet's buttons read "Locate
     <name>", "Search Folder…" and "Leave Offline".

### Recording (plan 5c)

These steps use real hardware, so they are by eye: an audio interface
with a microphone or a line source, a MIDI keyboard, and a loopback
cable (an output wired back to an input). Use a throwaway home
(`vizctl launch`) for the channel steps. The track headers' input
pickers, monitor buttons and meters, the transport bar's Record button and
Settings › Audio (steps 144–159) do what the channel commands below do;
the channel steps stay as they are.

129. Microphone permission: macOS keeps the permission per app bundle,
     not per home, so a fresh home does not ask again. To re-test, run
     `tccutil reset Microphone org.vizdaw.VizDAW` first. Set a track's
     input to audio channel 1 (`$V run lane.set_input '{"seq": 1,
     "lane": 2, "kind": "audio", "channel": 1}'`), arm it and press
     Play or Record: macOS asks for the microphone once ("VizDAW records
     audio from your audio interface…"; arming alone does not ask, the
     prompt comes once the document holds the engine). Deny it, then
     press Record: the transport's faults say "VizDAW may not use audio
     input. Allow it in System Settings › Privacy & Security ›
     Microphone…", a second Record says the same, and the input stays
     closed. Allow it in System Settings and arm again: input opens, and
     `$V state input` shows the channels, their names and nonzero
     latencies.
130. Record and monitor: with the interface as output and input, arm
     an audio track (monitor Auto): stopped, you hear the input through
     the track's strip; play without recording: you hear playback only;
     press R: you hear the input while recording, the transport rolls,
     and Stop (or R again) leaves one region on the track and one undo
     step "Record". The media pool lists "<track> <date> <time>"
     (Recorded, the project's rate and depth). Set the monitor to Input
     (`$V run lane.set_monitor '{"seq": 1, "lane": 2, "mode":
     "input"}'`): always heard; Off: never.
131. Loopback calibration: wire output 1 to input 1, put a region with
     a sharp click on one track and record input 1 on another with its
     monitor Off. Zoom into the recorded region: its click starts within
     2 samples of the original's.
     - The trim correction: if the click is off, the interface
       misreports its latency; Settings › Audio › Latency trim moves the
       recording by that many frames; record again to check, then Reset
       Trim.
     - The aggregate loopback: repeat with a separate input device (step
       132) wired the same way. If its recording lands late by about the
       aggregate device's own input safety offset, the input latency
       should include that offset too: note how many samples it lands
       off and the device's safety offset (Audio MIDI Setup does not show
       it; `$V state input` shows the latencies VizDAW used) and file it
       (the open question from plan 5c Task 11).
     - With Auto and a plugin with latency elsewhere in the mix, the
       monitored input is silent for the first few milliseconds after the
       roll (the compensation lead), exactly as the playback is: not a
       dropout (plan 5d-1 carry #10).
132. Separate input device: in Settings › Audio choose another device
     for input, e.g. the built-in microphone while playing through the
     interface (back to "Same as output" afterwards). A new device takes
     effect at once, even with a track armed; while recording or
     measuring, once that stops, so the next recording uses it (5d-2
     final review I1: choose the device mid-pass, stop, record again and
     listen: the new take is from the new device). Recording works,
     stays in time with playback on the output, playback stays on the
     interface, and Audio MIDI Setup shows no extra device (the
     aggregate is private). Close the document or quit: no "VizDAW
     Input" aggregate is left behind. Rate: set the input device to
     44.1 kHz in Audio MIDI Setup with a 48 kHz project, then arm: the
     input device's nominal rate is set to 48 kHz before the aggregate
     is built. With a device locked to another rate, the transport
     faults say "audio input could not open: … did not change to the
     project's 48000 Hz", and playback goes on without input.
133. MIDI keyboard: set a track's input to MIDI from your keyboard
     (`"kind": "midi", "port": "<its name>"`), arm it: what you play
     sounds on the track's instrument at once (thru), stopped or
     playing. Record a phrase: the notes land where you played them
     against what you heard, not a buffer late. Overdub (transport >
     Overdub) merges a second pass; Replace with Punch on clears only
     the punch range. With an external MIDI synth mixed into the same
     monitors as VizDAW's audio, its clicks and VizDAW's line up by ear.
134. Loop passes: arm an audio track (a MIDI track makes takes only with
     MIDI passes as takes on: step 328), turn Loop on and record over a short sequence for
     three passes; after the first pass run `$V run record.keep_pass`,
     after the second `$V run record.discard_pass`, then Stop: the track
     has two new takes ("Take 2", "Take 3"), the last plays, and one
     Undo removes both.
135. Crash recovery: record a few seconds into a saved project, then
     kill VizDAW (`kill -9`). Reopen the project: the document window
     comes to the front with the "Recovered Recordings" alert on it,
     offering the file; Import into New Tracks adds a track with it at
     bar 1 (one undo step "Recover Recordings"); repeat and choose Move
     to Trash: the file is in the Finder's Trash; choose Later: it is
     offered again next time and Save never trashes it. Repeat with a
     media file also moved away, so the Relink sheet is due at open
     too: the alert still shows once the sheet is dealt with (SwiftUI
     shows no alert over a sheet on the same view); if it never shows,
     file it.
     Open the project again while it is open: its window comes to the
     front and no second alert shows. No automated test covers the
     alert or the fronting in a live window.
136. Unplug mid-recording: record from a USB interface and pull its
     cable: within a moment recording stops with "Recording stopped: the
     audio device went away; what was recorded is kept." and the region
     holds what was recorded. A full disk stops the same way ("the disk
     is almost full"); below 1 GB a warning shows first.
137. Channel: `$V state record` while recording shows `recording`, the
     `pass`, `frames` and each track's file; `$V state input` names the
     device's input channels and latencies; `$V run midi.inject
     '{"port": "Keys", "bytes": "90 3c 64"}'` plays into tracks listening
     to "Keys"; malformed bytes are `invalid_params`. The e2e test
     `records_audio_loop_takes_and_midi` runs steps 130, 134 and 137
     against the offline device's fake input
     (`VIZDAW_AUDIO=offline VIZDAW_AUDIO_INPUT=fake`), which opens no
     hardware and asks for no permission.
138. Input only while needed: with no track armed or monitoring Input,
     the menu bar's microphone indicator is off; arming an audio track
     (and pressing Play or Record) turns it on, disarming turns it off.
139. Known hardware-only gaps (plan 5c Task 11; watch for them, file
     them if seen):
     - Arming an audio track while playing restarts the device mid-play
       to open input: expect a short glitch. That is by design (input
       opens only when needed); anything worse is a bug.
     - If reopening the device for input fails and even the output-only
       reopen fails, playback stays broken until the audio host is
       rebuilt (quit and relaunch VizDAW to recover).
     - The rate-mismatch flag is not refreshed when the device reopens
       for input: if the rate changes on that reopen, the mismatch
       warning may be stale.

### Synth tracking (plan 5c-2)

These steps run through the channel; the track menu's Track Synth… and
New MIDI Destination… sheets do the same by hand (steps 155–156). Make
the hardware synth's destination with New MIDI Destination… (or `$V run
destination.add_midi '{"name": "Juno", "port": "<its MIDI port>"}'`).
The IDs below come from `$V state document` (tracks) and the project's
instrument list.

140. Track Synth: on a MIDI track playing the synth's destination, `$V run
     lane.track_synth '{"seq": 1, "lane": 1, "channel": 3}'`: a track
     "<synth> audio" appears just below, records input 3, is armed, and
     `$V state document` shows its input's `return_of`; the MIDI track is
     disarmed (so a Replace pass never clears its part); one undo step
     "Track Synth". Again with `"stereo": true`: the same track now
     records inputs 3–4. With `"arm_midi": true` the MIDI track is armed
     too; with `"mute_after": true` the next recording also mutes the MIDI
     track, inside its "Record" step. It works while playing, but with an
     edit open it is `busy`. Setting the audio track's input again with
     `lane.set_input` and no `return_of` unlinks it from the synth.
141. Measure: with the synth's output wired to input 3 and the transport
     stopped, `$V run destination.measure_return '{"dest": <id>}'` plays
     five middle Cs half a second apart (you hear them through the track's
     strip) and answers `return_latency_ms` (a few milliseconds for most
     hardware) and `onsets` 5; one undo step "Set Return Latency". Pull the
     cable and measure again: "No signal on the synth's return input", and
     nothing changes. While playing, or with an edit open, it is `busy`.
     Don't play the keyboard or audition notes while it measures: MIDI
     thru reaches the synth and its notes add onsets that skew the value.
     Each onset counts only for the latest note played, and a note's
     onset needs 5 ms of quiet before it: a pad whose release rings into
     the next note fails rather than reading 0 ms; type its latency
     instead (`$V run destination.set_return_latency '{"dest": <id>,
     "ms": "6.5"}'`).
     After a Measure, the track's plugin inserts come back on their own
     within a moment (the engine may restart once); the playhead does not
     move.
142. Track: Record (`transport.record`) to the end: the part plays the
     synth and the audio track records it in one pass, one "Undo Record".
     Zoom in on a note's attack in the recorded region and on the MIDI
     note above it: they start within a millisecond. By ear: mute the MIDI
     track and play: the printed synth sits in time with the rest. A loop
     pass with the MIDI track armed makes matching MIDI and audio takes.
     The e2e test `tracks_the_fake_synth` runs 140–142 against the offline
     device's fake synth (`VIZDAW_AUDIO=offline VIZDAW_FAKE_SYNTH=25`),
     which opens no hardware and asks for no permission. The fake synth's
     delay is not exactly the one asked for: a delay below one block is
     answered one block late, and the delay grows to cover the largest
     block rendered, with the engine's negative MIDI offset (when there
     is one) raising its floor; tests read `synth_delay()` after a run
     for the delay a measurement should find.
143. Owner checks (by ear, by eye or on hardware; not run by the tests):
     - On real hardware, Measure against a synth whose latency you know
       reads close to it.
     - The 5 ms quiet rule: a synth whose release never falls quiet (a
       drone, a long reverb tail) cannot be measured; type its latency
       instead (`destination.set_return_latency`).
     - Measure runs off the main thread, from the sheet and from the
       channel: menus and meters keep moving while it measures (plan 5d-2
       Ruling 6).

### Record UI and monitoring (plans 5d-1 and 5d-2)

By eye, on real hardware where a step says so (an interface with a
microphone or line input, a MIDI keyboard, a loopback cable). No test
drives these views; their models are tested (`RecordOptionsTests`,
`LaneInputsTests`, `AudioReadoutsTests`, `SynthSheetsTests`,
`GrowingTakeTests`) and the e2e `arms_meters_counts_in_and_draws_the_take`
checks the same behaviour through the channel. Steps that record
(144, 145, 149, 153, 154) record over tracks: use a throwaway project or
a copy, not one you care about.

144. Record button and popover: the transport bar shows a Record button (a
     circle) and a chevron after Loop. R and the button both record; the
     button turns red while recording and stops on the next press. A
     refusal (no track armed with an input, step entry on) shows in the
     status line. The chevron's popover holds Replace/Overdub, Punch with
     its In and Out fields, Loop, Count-in (off to 4 bars), Pre-roll (off
     to 8 bars) and MIDI passes as takes. Type `3` in Punch In and press
     Return: the punch starts at bar 3, as the transport bar's field
     shows; typing R or Space in the field types it (no transport key
     fires). With Overdub chosen and an audio track armed, the popover says
     "Audio overdub replaces what it overlaps: record into another track or
     take to layer." While recording the popover's controls are dimmed.
145. Count-in: set Count-in to 1 bar and press Record: four clicks (the
     first higher) play while the transport bar shows "Count-in" and the
     playhead waits, then the transport rolls on the downbeat. 2 bars at
     3/4 is six clicks. The click is never recorded. If the audio device
     restarts during the count-in (another device chosen, a sample-rate
     change), the rest of the count-in is skipped and recording starts at
     once (known; backlog).
146. Time left and loop counters: with one stereo audio track armed, the
     transport bar shows the recording time left (for 48 kHz / 24-bit stereo,
     about one hour per 1 GB free beyond the last 100 MB); arming a second
     stereo track halves it; with only MIDI tracks armed it is gone. Loop
     record: the transport bar counts "Pass 2", then "Pass 3 · 1 kept" after
     Keep Pass.
147. Track header: each track has a monitor button (A, I or –) left of M:
     clicking cycles Auto → Input → Off, one undo step "Set Track Monitor"
     each. The second line splits into the destination and the input
     picker: an audio track's picker lists "No Input", each device channel
     by its name ("In 1 (Mic)") and the pairs ("In 1+2"); a MIDI track's
     lists All MIDI Inputs and each keyboard, then Any Channel and
     channels 1–16. On a new project (it has no tracks: add one with
     Track › New Audio Track), before any Play or arm, the audio
     picker already lists every channel of the chosen input device by
     name, and no microphone prompt appears (5d-2 final review I4); a
     mono input lists In 1 alone. The track's input is checked; choosing
     another is one undo step "Set Track Input". While a track is armed or
     monitors Input,
     a thin meter runs under its controls; a full-scale peak (or a
     clipped sample in a 16/24-bit recording) lights the red mark at its
     end for two seconds. While the input is opening (the first arm may
     show macOS's microphone prompt), the meter track is yellow and the
     status line says so. A track made by Track Synth shows
     "⇠ <synth> · In 3", cut in the middle when it is long so the
     channel stays visible.
148. Mixer: each AudioPath strip shows the same input picker and monitor
     button above its inserts, for the shown sequence's track that plays
     through it (the armed one if several). Changing either in the mixer
     changes the track header at once, and the reverse.
149. Monitoring latency (plan 5d-1, Review Focus 1): put a plugin that
     reports latency (a look-ahead limiter, a linear-phase EQ) on the
     master strip; monitor a track on Input and clap into the microphone:
     you hear it with no more delay than with the plugin bypassed (the
     round trip Settings › Audio shows). Play: the playback stays in time
     with the click, through a loop wrap, at the end of the song and after
     a locate, and nothing from before the play point is heard. Move the
     plugin onto the monitored track's own strip: now its latency adds to
     what you hear, as it should. While recording, the track's old take is
     silent inside the record range when its input is heard (Auto or
     Input), and plays outside it.
150. Arm before Play (plan 5d-1 Ruling 16): open a project and, without
     pressing Play, arm an audio track on Auto: its input is heard at once
     and its meter moves. Arm a MIDI track: the keyboard plays thru at
     once. Plug in a second keyboard, disarm and arm again: it plays too.
     With another window playing, arming here changes nothing there
     (that window keeps playing; this one is heard at its next Play).
151. Settings › Audio: Input device lists "Same as output" and every
     input device; a chosen device that is unplugged shows "(not
     connected)". A new device takes effect at once, even with a track
     armed (the meter and monitoring move to it); while recording or
     measuring, once that stops, so the next recording uses it (the
     caption says so). Software Monitoring off: a
     monitored input falls silent at once while the keyboard still plays
     thru and Record still records. I/O Buffer Size: each size changes
     the readout; once the input has opened it reads "Round trip … ms
     (input … + output … + 2 × … frames)" (at 48 kHz and 128 frames,
     5.3 ms plus the device's own latencies); a device that refuses a
     size says the size it runs at. A device that refuses every buffer
     size stops playback, with the error shown in red (5d-1 T6 n2).
     Choose another size while recording: "Stop recording to change the
     I/O buffer size." shows in red and nothing changes. The latency trim
     steps in frames with its milliseconds; Reset Trim zeroes it. RAM
     cache and Disk read-ahead apply from the next Play. Quit and
     relaunch: every setting is kept (they are app preferences, never in
     a project).
152. Settings › Recording: the sample rate and bit depth are what File >
     New offers first. Count-in, Pre-roll and MIDI passes as takes are what
     the next opened document's popover starts with (open documents keep
     theirs). Monitoring for new tracks set to Input: "+ Add Track" makes a
     track of any kind (audio, instrument, MIDI) showing I, and one Undo
     removes the track (the setting applies to every new track). The low-disk
     thresholds read "Recording warns below 1 GB … and stops below 100
     MB."
153. Save while recording (plan 5d-1 Ruling 19): in a saved project,
     press ⌘S while recording: the status line says "Saved. The take is
     saved when recording stops."; Stop: close the window, no unsaved
     changes are asked about, and reopening shows the take. Closing asks
     only about unsaved changes (checks 433–438): after ⌘S during a pass,
     closing the window keeps the take that was announced (it is saved),
     even with no Save after Stop. ⇧⌘S (Save As) while recording says "Stop recording
     to use Save As: the take is being written into this project." and
     opens no panel; so does ⌘S in an untitled project.
154. The growing take: while recording, a red region grows on every
     armed audio track from the record range's start, drawing its
     waveform as it goes; at Stop the finished region replaces it in the
     same place (after a Locate during the pass it may shift). With Punch
     on, it starts at Punch In and stops growing at Punch Out while the
     transport plays on.
155. Track Synth sheet (spec §6.7): right-click a MIDI track that plays an
     external MIDI destination: Track Synth… is enabled (dimmed on other
     tracks). The sheet sets the return input (In 3, or In 3+4 with
     Stereo), Also record the MIDI track, and Mute the MIDI track after
     recording; Track Synth adds "<synth> audio" below as step 140 does
     (one undo step) and the sheet stays open. Measure: a spinner shows,
     the five notes play, and the window stays responsive (except that
     the first Measure may pause it for up to 3 s while the input
     opens): meters move, menus open, until "Return latency … ms (5 of 5
     notes heard)." Done closes it. After a Measure, the track's plugin
     inserts come back on their own within a moment (the engine may
     restart once); the playhead does not move.
156. New MIDI Destination…: right-click a track: the sheet's MIDI port
     lists the system's MIDI destinations; Add makes the destination and
     points the track at it (two undo steps, "Add Destination" and "Set
     Track Destination"); the track's destination now names it and Track
     Synth… is enabled for it. With no MIDI destination connected, Add is
     dimmed.
157. Under the control channel (`vizctl launch`), choosing Track Synth…
     or New MIDI Destination… from a track menu opens no sheet: the status
     line names `lane.track_synth` or `destination.add_midi`. `$V run
     destination.measure_return '{"dest": <id>}'` answers after the
     measurement while other calls (`$V state transport`) keep answering
     meanwhile.
158. VoiceOver: a track header reads like "Vocal, no destination, armed,
     input In 1+2, monitoring input"; the transport bar's buttons read "Record"
     (or "Stop Recording") and "Record Options"; a mixer strip's monitor
     button reads its mode.
159. Microphone prompt left up (plan 5d-1 final review m1): on a Mac where
     VizDAW has never asked (reset it with `tccutil reset Microphone
     org.vizdaw.VizDAW`, as in step 129), arm an audio track and leave
     macOS's prompt unanswered for more than 2 minutes. The input does
     NOT open (the meter stays yellow, then empty), and the fault popover
     says "audio input could not open: waiting for microphone permission;
     arm the track again". Answer Allow, arm again: it opens.

### Automation recording, the engine (plan 5e-1)

Through the control channel (`vizctl launch … --env VIZDAW_AUDIO=offline`
for steps 160–162; plan 5e-2 adds the mixer's mode popups, rings and
Settings › Automation, steps 166 on). `$V` is `target/debug/vizctl`.
The e2e `touch_writes_a_fader_over_the_channel` runs step 160.

160. Touch: `$V state automation` lists each strip's mode (all `read`).
     `$V run automation.set_mode '{"strips": "<synth>", "mode": "touch"}'`,
     play, `$V run automation.gesture '{"target": "fader:<synth>", "phase":
     "touch", "value": "0.4"}'`, a few `"phase": "value"` calls, then
     `"release"`; the fader is heard at 0.4 at once and glides back over a
     quarter of a second after the release. Stop: Edit > Undo reads "Undo
     Write Automation"; a track "Built-in Synth Fader" was added at the end
     of Song; the Strip Chart on it shows the move and a ramp back. One
     Undo removes the track. A Locate (or Play) while writing lands what
     was written so far as its own Write Automation step.
161. Write and Latch: set the strip to `write` and play a few bars without
     touching anything, Stop: tracks for its fader, pan and mute hold their
     values from the play point to Stop, and `$V state automation` shows
     the strip on `latch` (Settings › Automation's After Write, plan 5e-2);
     one Undo puts both back. On `latch`, touch and release the pan: it
     holds until Stop, and with Loop on it holds until the loop wraps.
     Automation inside a referenced sequence is not replaced by a write.
162. Off and suspend: set the strip to `off`: its automation is not
     heard (the fader stays where the mixer has it). `$V run
     automation.suspend`: it is heard again (every strip behaves as Read);
     run it again to resume.
163. Plugin windows (manual checklist "plugin-window automation"; a real
     AU and a real CLAP plugin): put a plugin on the Built-in Synth strip,
     set the strip to Touch, play, and move a knob in the plugin's own
     window: the move is written into a track named "Built-in Synth
     <parameter>", and there is no "Change Plugin Parameter" step under
     it. A plugin that reports no gesture start or end (some older AUs)
     writes from its first value to half a second after its last. In
     Read, a move in its window is one "Change Plugin Parameter" step, as
     before. Moves in a plugin's window are placed when VizDAW reads them,
     up to a sixtieth of a second late.
164. Latency (5d-1 ruling C2): put a plugin with latency (a linear-phase
     EQ or a look-ahead limiter) on a bus, so audio tracks are read ahead;
     write a mute on an audio track at a bar line: it cuts exactly at the
     bar as heard, with and without the plugin. Zoom in on a bounce
     (plan 5f) to check to the sample.
165. Hardware checks for automation recording (owner checklist, plan
     5e-1): by ear, with a real AU and a real CLAP plugin. In 5e-1 a
     fader is ridden through the control channel; riding it with the
     mouse comes with plan 5e-2 (the mixer's gestures) and with a control
     surface with plan 5f, which complete step a for those.
     a. Write, Touch, Latch and Trim: for each mode, set the strip with
        `automation.set_mode`, play and ride its fader with `$V run
        automation.gesture` (`touch`, a few `value` calls a moment apart,
        `release`). Write replaces from the play point; Touch writes only
        while held and glides back on release; Latch holds the last value
        until Stop; Trim moves the existing automation by the offset you
        ride, relative, without a jump when you grab. Stop each pass: one
        "Write Automation" step. With the strip's automation lane muted
        (or another track soloed), the pass writes into a track that plays
        (a new one when none plays) and the muted track keeps its points.
     b. Plugin-window rides: in an AU's own window and in a CLAP's own
        window, ride a parameter in Touch while playing; it is written to
        a track named for the strip and the parameter, with no "Change
        Plugin Parameter" step.
     c. Undo of a pass: after each pass, Edit > Undo removes the whole
        pass in one step (tracks and points), Redo puts it back.
     d. Save and reopen: save a project with a plugin parameter that has a
        static value (set in Read) and a written track; reopen it: the
        static value is kept, and the track plays back as written.

### Automation recording, the UI (plan 5e-2)

By eye; the models are tested (`MixerGestureTests`,
`AutomationPreferencesTests`, `AutomationCommandsTests`,
`StripChartModelTests`, `RecordUiCarryTests`) and the e2e
`touch_writes_a_fader_over_the_channel` drives the same core through the
channel.

166. Mixer: each strip shows its automation mode above the fader ("Read",
     green); the popup lists Off, Read, Touch, Latch, Write, Trim, each in
     its colour (gray, green, yellow, orange, red, purple). Choose Touch:
     one undo step "Set Automation Mode". Click a strip's name: it is
     selected (tinted); ⌘-click adds another; double-clicking the name
     still renames it. The name's menu has "Set All Strips to ▸ …": every
     strip changes in one undo step. While you drag a fader, pan or send
     level, a ring shows around it; the fader's ring should sit around the
     visible fader track (the slider is rotated). A mute or solo click
     shows no ring (its touch and release are sent at once); a mute or
     solo pressed in the piano roll's output writes like the mixer's but
     shows no ring either. A touch held from `vizctl` rings: `$V run
     automation.gesture '{"target": "mute:<synth>", "phase": "touch"}'`
     rings the synth's mute until the same call with `"phase":
     "release"`; a fader or pan touched that way rings too.
     Stopped, a fader drag is one "Set Fader" step, a mute click one
     "Mute" step, as before. With Full Keyboard Access on, Tab to a fader
     and press the arrow keys: each press is heard and is one "Set Fader"
     step stopped, and afterwards other edits work (no touch left open;
     the same for a plugin window's slider). Stopped, click a fader's
     track away from its knob and drag: one Edit > Undo puts the fader back
     where it was (not two steps); opening the mixer or a plugin window
     adds no undo step (note it if either fails: the slider's event order,
     final re-review N1).
167. Record popover keys (5d-2 T3 M1): open the record popover without
     clicking a field: R records and Space plays (if the popover passes
     keys on; note it if it does not). Click Punch In: typing R or Space
     types into the field; Tab to Punch Out, then click outside the field:
     the keys work again.
168. Writing from the mixer: riding a fader with the mouse now completes
     165a's mouse half. On Touch, play and move the Built-in Synth
     fader: you hear it at once; let go: it glides back over a quarter of
     a second. Drag a fader slowly while playing: no zipper noise (note it
     if there is). Stop: "Undo Write Automation"; the track "Built-in Synth
     Fader" appears at the end of the sequence and the Strip Chart opens on
     its fader row, even if you edited the Strip Chart's rows before.
     While playing, the Strip Chart on that track draws the move in red as
     you make it. While looping, the next cycle plays what was just
     written, and one Undo removes the whole looped pass. A new track made
     while another track is soloed is not soloed (the status line says so).
     Play again and grab the fader while its new automation moves it: the
     sound does not jump (the write starts at the heard value); the
     fader's knob shows the static value until you move it (showing the
     heard value is a backlog row). Latch: the fader holds where you let
     go until Stop. Write: play without touching: at Stop the strip's
     fader, pan and mute tracks hold their values from the play point, and
     the strip's popup reads Latch (Settings › Automation's After Write).
     Trim on a strip with a fader ramp: moving the fader up 3 dB raises the
     whole ramp under it by 3 dB, keeping its shape.
169. Track › Automation: with two strips selected, Write under Selected
     Strips sets both (one step); with none selected it is dimmed.
     Suspend Automation (checked) makes every strip play as Read: Off
     strips play their automation again and nothing is written; uncheck it.
170. Settings › Automation: After Write (Off, Read, Touch, Latch, Trim),
     Return time (0–2000 ms; at 0 the fader jumps back), Thinning (High
     writes fewer points: compare a track's points in the List editor), and
     "Write plugin parameters only when touched", on and dimmed, and the
     line "Changes apply from the next Play.": change After Write during a
     Write pass, and the strip takes the old setting at that Stop. Quit
     and relaunch: kept.
171. Plugin windows: a plugin without its own editor shows sliders; on
     Touch, playing, dragging one writes a track "Built-in Synth <parameter>"
     (no "Change Plugin Parameter" step); stopped, a drag is one "Change
     Plugin Parameter" step.
172. Settings › Audio: with Settings open, arm an audio track: within a
     second the round-trip readout shows the device's latencies (5d-2 T7
     Minor 2). Turn Software Monitoring off: an Input-monitored track's
     meter goes at once. Hover the track header's monitor button (A, I or
     –): its tooltip explains the mode. ⌘S in an untitled project while
     recording says "Stop recording to save this new project: its take is
     being written into it."

### Control surfaces and MIDI learn (plan 5f-1)

By eye and by hand; the protocols are tested byte by byte
(`core-surface` tests), the core through the fake ports
(`core-ffi/tests/surfaces.rs`, `learn.rs`, `holders.rs`) and the e2e
`drives_a_fader_and_a_button_from_an_mcu`.

173. Settings › Surfaces: Add Surface lists MCU-compatible, MCU
     XT-compatible and HUI-compatible; the port pickers list your MIDI
     ports. A unit with no ports plugged in shows "Disconnected"; plug
     it in: within 2 s it shows "Connected" and its display fills. A
     track's input picker now shows the unit's port as "(used by a
     surface)". Record-arm a MIDI track on All MIDI Inputs and touch a
     fader or press Play on the unit: nothing is recorded, played thru or
     step-entered. Surface buttons keep working while you type in a text
     field, except Go to Position, Edit In and Punch, which wait.
174. MIDI learn: in the mixer, right-click a fader › MIDI Learn: the
     banner says "Waiting for MIDI…". Turn a knob on a controller: the
     banner goes, Edit shows "Undo MIDI Learn". Turn the knob from far
     below the fader's position: nothing moves until the knob passes the
     fader (pick-up, kept per map), then the fader follows; let go: half
     a second later the move is one "Set Fader" step. Mixer strip menu >
     MIDI Learn Maps… lists the map; untick Pick-up and the fader jumps
     to the knob at once. A 14-bit fader learns as "CC n/n+32" and moves
     smoothly; an endless encoder learns as Relative (no Pick-up box);
     the mode picker changes one. With a MIDI track armed on that
     keyboard, the learned knob is not recorded, played thru or
     step-entered; the keys and other knobs are. Learned messages stay
     out of the tracks, and only the learned target's automation is
     written.
175. A real MCU-compatible unit, if one is available (manual checklist
     "a real MCU or HUI unit"): faders move by motor to the mixer's
     values and do not fight your hand; with fader automation in Read,
     play: the motor faders follow it; names and pan values show on the
     scribble strips; bank and channel buttons move eight and one strip;
     mute, solo and select light up; Play only starts the transport
     (pressing it while playing does nothing), Stop stops (its LED is lit
     at rest), Record records; tap Rewind or Fast Forward: the position
     jumps to the previous or next marker (or bar line, without markers);
     hold one: the position winds, faster the longer you hold; the jog
     wheel moves by sixteenths; the position display counts bars and
     beats; meters move, and the mixer window's meters keep moving too.
     Power-cycle check: unplug the unit and plug it back at once (and, for
     a virtual or network port, delete and recreate it within 2 s): the
     faders and displays come back each time.
176. A real HUI-compatible unit, if one is available: the same checks
     (its V-pots move pan only); the unit stays online (the ping), and
     the 40-character display shows the position and the selected strip.
     Check the timecode digits (leading zeros show), that a ring value of
     0 is dark, and that a fader moves to the right place after a lone
     low byte (it combines with the last high byte).
177. README 165a, the surface half: on Touch, Latch, Write and Trim,
     play and ride the Built-in Synth fader from the unit (or a learnt
     knob): you hear it at once, the strip's ring shows the touch, and
     Stop lands one "Write Automation" step. Hold the same fader with the
     mouse and with the unit: it stays touched until you let go of both,
     and letting go of the mouse first neither glides back nor holds; a
     mouse release never ends a hold the unit or a `vizctl` script has.
     Rest a hand on a stopped unit's fader and edit notes, add a bus and
     change an automation mode: each works and is its own undo step.
178. Settings › Keys › Learn MIDI next to a command, then press a pad:
     the pad runs the command (with a project open). Settings › Surfaces
     lists the command maps; Remove takes one away.
179. Pull a unit's cable while holding a fader: within 2 s the unit
     shows "Disconnected", the fader is released (the ride lands as
     written); plug it back: the unit refreshes completely and that fader
     moves by motor again. Remove a unit in Settings › Surfaces while
     holding a fader: it is released. Close the project the unit drives:
     its displays go blank and its faders go down.

### Bounce and export (plan 5f-2)

By ear and by eye; the renderer is tested (`core-engine/tests/bounce.rs`),
the files (`core-media/tests/export.rs`), the job (`core-ffi/tests/bounce.rs`)
and the e2e `bounces_the_demo_and_checks_the_file`.

180. File › Bounce…: the sheet defaults to WAV at the project's rate and
     depth (Dither on at 16 bits). Bounce the demo song (with an audio
     file imported) to a file while it plays: playback goes on; the file
     plays in Finder's preview and sounds like the mix, reverb tails
     included. Push master hot and bounce at 32-bit float: the file holds
     peaks above 0 dBFS (float bounces keep overs); at 16 or 24 bits the
     samples clip and the Problems banner says how many ("mix.wav: <n>
     samples clipped"). When the
     bounce ends, the editor status lists every file written, each under
     its final name. Press Escape while a bounce runs: it is cancelled.
     A bounce the core refuses (a bad destination, a file that exists, a
     place inside the project) shows its reason inside the sheet, which
     stays open. A plugin that renders in real time only, or that has an
     offline mode and is not in it, is named in the Problems banner;
     other plugins say nothing.
181. README 164's check: with a latent plugin on a bus, bounce Stems of
     two tracks and the Mix to files; zoom in on them in another editor
     (or import them back): every file starts at the same sample, a mute
     written at a bar line cuts the Mix exactly there, and the muted
     track's stem file plays on through it (files ignore mute and solo).
182. Add to project: the bounce appears on a new track "Mix" at the range
     start, in the media pool as Bounced; one Undo removes it. With Add to
     project on, the sheet shows "Also write the files": on (the default),
     it asks for a destination and writes the files as well; off, it asks
     for none and only adds to the project. Mute one track, solo nothing,
     and bounce Stems with Add to project: the muted track's new track is
     silent and the others sound (bounce in place is as heard, while the
     files written beside it ignore mute and solo); with a mute written
     at a bar line, its track cuts there, as the mix does. Route a track
     into a bus and mute the bus: the track's bounced-in-place track is
     silent too, as heard. In a 16- or 24-bit project, push a track hot
     and bounce its stem with Add to project: the Problems banner names
     it ("<track> (added to the project): <n> samples clipped"). With the
     real audio device (not the offline mode the tests use), put the
     built-in synth on a track and bounce the Mix with Add to project:
     the new track sounds like the synth did, by ear (the bounce renders
     it through the system synth, a path no test exercises).
183. A project with a track playing a hardware synth: the sheet says
     "1 track plays external MIDI and will be silent. Track it as audio
     first: Track Synth…", and the synth is silent in the file.
184. Cancel a long bounce: no file and no ".partial" is left next to
     where it was going. Bounce the mix over an existing file: the save
     panel asks to replace it, and the old file stays until the new one
     is complete. Bounce Stems into a folder that already holds them:
     nothing is asked, the old files are untouched, and the new files are
     numbered ("Bass 2.wav"); the status lists them under those names.
     A name ending in your own digits keeps them: a taken "Kick 808.wav"
     becomes "Kick 808 2.wav".

### External sample editor (plan 5f-3)

By hand; the watcher is tested (`ExternalEditWatcherTests`), the core
(`core-ffi/tests/external.rs`) and the e2e
`edits_a_region_through_the_stub_editor`.

185. Settings › Editing › External Sample Editor › Choose… lists your
     applications; choose a sample editor. Clear forgets it. With none
     chosen, only Region › Open in External Editor asks for one first; a
     key bound to it (or a control-surface button) says "Choose an
     external editor in Settings › Editing." in the status line and
     opens nothing.
186. The manual checklist's "external editor round trip": select one
     audio region, Region › Open in External Editor: the editor opens
     "<name> edit 1.wav". Trim it shorter and save: about a second later
     the region plays the edit, Edit shows "Undo External Edit", and the
     media pool lists the edit as External Edit. Other regions using the
     original sound as before. Undo puts the original back.
187. Save again in the editor, twice quickly: one more "External Edit"
     step, not two. Region › Reload External Edit with nothing changed
     says the edit is unchanged and imports nothing. Start a long media
     job (File › Bounce… of a long song) and save in the editor
     meanwhile: the status line says "The external edit waits for the
     media job to finish." once, and the edit lands when the job ends;
     Reload External Edit pressed during the job is retried the same way. Delete the
     region and save in the editor: the alert says the region was
     deleted, and later saves say nothing.
188. Edit copies exist only while the project is open. Move the copy to
     the Trash in Finder, then put it back: it imports. Close the
     project: the edit copies go to the Trash (with the other unused
     files); reopen it: Reload External Edit says the copy is gone. An
     untitled project's copies go to the Trash too, when it closes or is
     first saved (Save As). Save As of a saved project does not move the
     copies: they stay in the old package, still watched, until that
     package is next saved or closed.

### Host-integration keyboards (plan 5f-4)

By hand, on the owner's 88-key host-integration keyboard (newest
firmware, MIDI 1.0 mode). The protocol is tested byte by byte (`core-surface` `kontrol_*` tests), the
core through the fake ports (`core-ffi/tests/kontrol.rs`), presets on
the system's AUDistortion (`platform-macos/tests/au.rs`) and the e2e
`drives_the_mixer_from_a_kontrol_mk3`. Each step is an action, then what
you should see; report anything else, and every value step 198 asks for.

189. Adding the keyboard, in three cases:
     a. Plug the keyboard in by USB and open Settings › Surfaces › Add
        Surface…. Choose Type "Host-integration keyboard (DAW mode)": Input
        and Output both switch to the keyboard's DAW port (named like
        "KONTROL S88 MK3 DAW"), and the sheet shows the help line.
        Write down the exact names the Input and
        Output pickers list for every port of the keyboard. Click Add:
        the row says "Connected", and within 2 s the keyboard's screen leaves its
        own view and shows the mixer with the project's first eight
        tracks' names.
     b. With the keyboard unplugged, choose the type: the sheet says "No
        host-integration keyboard “DAW” port is connected: pick its ports by
        hand." and leaves the pickers as they were.
     c. With firmware older than 2.0, add it: the row says "Connected ·
        not answering" and, under it in orange, "the keyboard answered
        protocol version …; VizDAW needs version 4 (keyboard firmware
        2.0 or later)". After updating the firmware and plugging it back
        in, the row says "Connected" and the orange line is gone.
190. Arm a MIDI track on All MIDI Inputs and play the keys: the notes
     record and play thru. Turn a knob and press Play on the keyboard:
     the knob moves a fader and the transport starts, and neither the
     knob nor the button is recorded or played thru. The track's input
     picker shows the DAW port as "(used by a surface)" and the Main port
     as a normal input.
191. Transport: Play starts (pressing it again while playing does
     nothing); Stop stops; Record records; Loop turns the loop on and
     off; Shift+Play (Restart) jumps to the start and plays; Undo and Redo
     undo and redo the last edit. Play, Stop, Record and Loop light with
     VizDAW's state, including when you use VizDAW's own buttons;
     Restart, Undo and Redo stay lit. Press Count-in: the record
     popover's Count-in reads 1 bar (or the bars it had before), and the
     button lights; press it again: Count-in reads off and the light goes
     dark. Set Count-in to 2 bars in the record popover: the button lights
     within 2 s. Press Automation: Track › Automation › Suspend Automation
     is checked and the button lights; press again: unchecked, dark; choose
     the menu item: the light follows. Metro and Quantize stay dark and do
     nothing. Turning the 4-D encoder in its transport function moves the
     position by sixteenths.
192. Mixer: turn knob 1: the first track's fader moves in VizDAW's mixer
     and the screen shows its level ("-6.1 dB" style; "-inf dB" all the
     way down). While you turn, and after you let go, Edit shows "Undo
     Set Fader". Wait 1 s after letting go, then choose Undo once: the
     fader returns to where it was before the turn (the whole turn is one
     step). Pan knobs (push the encoder up or down to switch volume/pan)
     move pan and show "C", "L23", "R50". Mute and solo buttons light and
     mute or solo the track in VizDAW; one press toggles exactly once (if
     it toggles twice, the keyboard sends a release: report that as a
     bug); with one track soloed, the others show muted-by-solo. Play:
     the meters move with the mixer's. Look at the strips on the screen:
     instrument tracks blue, audio tracks green, bus tracks orange.
193. Navigation: the track left/right buttons select the next/previous
     track, and VizDAW's mixer selection follows; past the eighth track
     the screen moves along with it. The bank buttons move by eight. At
     the first and last track and bank the matching light is dark. An
     MCU-compatible unit, if added, keeps its own bank throughout.
194. Tempo: wait 1 s after any knob turn before each tempo check (a
     tempo turn within half a second of a fader ride is refused). The
     screen shows VizDAW's tempo (120 in the demo). Change the tempo in
     VizDAW: the screen follows within 2 s. Stopped at bar 1, turn the
     keyboard's tempo control from 120 to 125 and let go: VizDAW's tempo
     at bar 1 reads 125, and Edit shows "Undo Set Tempo"; one Undo puts
     it back to 120 (the whole turn is one step). Tap Tap Tempo four
     times about half a second apart: the tempo reads within 4 BPM of 120
     and the taps are one more "Set Tempo" step. Do the same while
     playing: the tempo changes at the playhead and the song keeps
     playing. Start recording and turn the tempo control: VizDAW's tempo
     does not change, the screen goes back to it within 2 s, and Tap
     Tempo's light is dark until you stop.
195. Plug-in mode: select a track with a plug-in instrument and an insert
     (for example a system AU instrument plus AUDelay) and press the
     keyboard's Plug-in button: at once the soft buttons name the chain
     (the instrument first), the screen shows eight parameter names and
     values, "Page 1" and the page count. Turn knob 1: that parameter
     moves in the plug-in's window. The page buttons move through the
     pages; the soft buttons pick another plug-in of the chain, starting
     at its page 1. Select another track: the view starts over at its
     first plug-in.
196. Presets: with AUDistortion focused, the preset buttons step through
     its factory presets and the screen names each one; the window title
     shows Edited, and Edit's Undo is unchanged. At the first and last
     preset the button does nothing more. Put the track in Write and play
     while stepping presets: no automation lane appears for the plug-in's
     parameters. Repeat with a JUCE-built AU you own: Undo is unchanged
     and no automation lane appears, even while writing; report any
     flicker of the Undo label or a track while stepping. Save, close and
     reopen the project: the last preset's sound and parameter values are
     back; an automated parameter keeps its own static value, as it does
     after picking a preset in the plug-in's own window. A CLAP plug-in's
     preset buttons stay dark.
197. Pull the USB cable while turning a knob: within 2 s the row says
     "Disconnected" and the fader is released (the ride lands as one
     step). Plug it back: it says "Connected", the screen fills again, and
     the knobs work. Switch the keyboard out of DAW mode (to MIDI mode, or
     its own browser view) and wait 5 s: VizDAW pulls it back into DAW
     mode (owner, 2026-11-03), the screen shows the whole mixer again, and
     the knobs work; write down how long it took and whether the row read
     "Connected · not answering" meanwhile. Turn a knob and, while it is
     still moving, remove the surface: the keyboard leaves DAW mode at
     once, and Edit shows "Undo Set Fader" (the ride ended). Add it again
     and quit VizDAW: the keyboard leaves DAW mode.
198. Hardware checks to report (the research could not settle them):
     the firmware version the keyboard shows; the macOS port names (step
     189), including in MIDI 2.0 mode, and whether the DAW port works with
     the keyboard maker's hardware connection service quit; where the page name (SysEx
     0x75) appears; how many characters of a long track name, parameter
     name, value and volume text fit; whether the "Generic" background is
     readable (else try "VizDAW", Ruling 4), and how readable it is in
     Plug-in mode (step 195); whether mute and solo work on instrument
     (MIDI-type) tracks; how the knob step feels (200 steps for the whole
     travel, Ruling 5); whether the meters' scale and the colours look
     right; whether the Plug-in button ever toggles twice per press and
     whether the keyboard echoes the mode; whether the track buttons
     (select, mute, solo, arm) send a press and a release; how the
     parameter names look with the 0x72 type at 0 (unipolar); whether the
     navigation lights' bits are the right way round (left = previous);
     whether switching out of DAW mode makes the keyboard say goodbye
     (`BF 02`) and whether a hello brings it back, and that after
     VizDAW's own goodbye the keyboard also gets CC 123, all notes off;
     how an empty track instance (0x41) shows; whether the keyboard ever
     sends a page number (0x74); whether it echoes VizDAW's tempo (0x19)
     back, and how the tempo control steps (half a second between turns
     makes a new Undo step); and whether the Count-in, Tap and Automation
     lights light.

### Window, main views and panes (plan 7a)

Checked by hand; the layout rules are tested (`WindowLayoutTests`,
`PaneGeometryTests`, `LeftPaneTests`, `RightPaneTests`, `ViewCommandsTests`)
and the e2e `window_views_and_panes_over_the_channel`. Where earlier steps
say the sidebar, use the left pane's picker, Sequences; the toolbar is now the
transport bar; the mixer's toolbar is the bar along the top of the mixer;
the detail pane is the bottom pane's editor.

199. File > Create Demo Project. The window shows the transport bar along
     the top (Return to Start, Rewind, Fast Forward, Play, Loop, Record
     with its chevron, the Bar, Time, Tempo and Sig readouts, the transport
     fields, Arrange | Mix and three pane buttons; when the window is too
     narrow for one row, the readouts and fields move to a second row or
     more, and the step-entry summary, shown only while step entry is on,
     sits in front of them or above them; plan 7d), the
     left pane (Channel Strip) running the full height, which says
     "Select a track to see its channel strip." until a track is selected
     or armed, the arrangement in the centre and the "No Editor Open"
     pane below it. The right pane is hidden.
200. Scroll the arrangement to bar 9 and zoom in once. Press ⌃2: the
     mixer fills the window under the transport bar, with no arrangement.
     Press ⌃1: the arrangement comes back where you left it (bar 9, the
     same zoom), with the panes as they were. (If macOS switches desktops
     instead, Mission Control owns ⌃1/⌃2: rebind Arrange View and Mix View
     in Settings › Keys › View.) A sequence's keyboard slot on ⌃1, ⌃2 or
     ⌃⌘←/↓/→ no longer fires: the View command wins (backlog).
     In the Mix view with no editor showing, the nudges and Modify Again are greyed out, and their keys say why in the status line.
201. Press ⌃⌘→: the right pane opens beside the bottom pane, under the
     arrangement. Press ⌃⌘↓: the bottom pane hides and the right pane runs
     beside the arrangement for the full height. Press ⌃⌘↓: the bottom
     pane comes back. Press ⌃⌘← twice: the left pane hides and comes back
     with the same view and size. The View menu's Left, Bottom and Right
     Pane items show the same check marks. In the left pane's picker
     choose Sequences, double-click Song, type `Verse` and press ⌃⌘←: the
     left pane hides and the rename is kept, as Return would keep it (⌃⌘←
     again shows the new name). Press Space: the transport plays, and the status line
     does not say "A text field has the keyboard.". Undo the rename.
     Double-click the Chords block and select a note, press ⌃⌘↓, press
     Delete, then ⌃⌘↓ again: the note is still there.
202. Drag the line between the arrangement and the bottom pane up and down:
     the line follows the pointer, without running ahead of it, and stops
     at the pane's smallest and largest size; the pane takes the new size
     when you let go. With the right pane shown, shrink the window as far
     as it goes (700×450): the panes shrink to their smallest and the
     arrangement keeps a usable area; nothing hides at this size. Grow it again: the panes go back to their sizes.
203. Click the Chords track header and play Song: the left pane shows the
     Built-in Synth's strip. Move its fader: the mixer (⌥⌘M) and the Mix
     view (⌃2) show the same level, and the meters fall at the same speed
     in all three. Press ⌃1. With the mixer window open, click the left
     strip's insert "+": the browser opens on the left strip only, not in
     the mixer window. Right-click the Chords track, choose New MIDI
     Destination… (any port, such as the IAC Driver; with none listed,
     turn on the IAC Driver in Audio MIDI Setup) and Add, which points the
     track at it (step 156): the left pane shows the Inspector, naming that
     destination. Undo twice: Chords plays Built-in Piano again and the
     strip comes back.
204. Open each pane's picker: the left lists Channel Strip, Sequences and
     Inspector; the bottom lists Piano Roll, List, Strip Chart, Drum Grid
     and Mixer (the Mix view's bottom has no Mixer), and the bottom pane
     shows no second row of editor buttons; the right lists Controllers,
     Media Pool, Plug-ins and Markers. Choose each one: each shows its
     view, and nothing opens a dialog. Press ⌘1: the bottom pane
     shows the piano roll on the selection; ⌥⌘1 still opens it in a window.
205. In the right pane, Plug-ins: with the Chords track selected, choose an
     effect: it appears as the last insert on the left strip and in the
     mixer; double-click its slot: its window opens floating. Markers:
     click a row: the position moves there. Controllers: the Strip Chart
     shows the selected track's controller. Press ⌃2 and ⌃⌘→ (Plug-ins),
     click the Built-in Synth strip's name to select it, choose an effect:
     it appears as that strip's last insert.
206. Window > Mixer opens the mixer in its own window with its own
     transport bar: Play there plays the document. Set the Mix view's
     right pane to Markers, save, close and reopen the project: both views
     come back as you left them, and the window at the same size and place.

### Themes and the channel strip (plan 7b)

Checked by hand; the rules are tested (`AppearanceTests`, `AppIconTests`,
`ThemeScanTests`, `UserThemeTests`, `StripEntryTests`, `StripLayoutTests`,
`MixerStripTests`, the core's EQ slot and strip colour tests) and the e2e
`themes_and_the_strip_over_the_channel`.

207. Open Settings › Appearance, choose Classic Light if another theme is
     chosen, then File > Create Demo Project: light grey panels, white
     editing areas, dark text and one blue selection colour. Settings ›
     Appearance lists Classic Light, Studio Dark, Flat, Console, Symbiotic
     and EG13, with Classic Light chosen.
208. With the demo window, the mixer window (⌥⌘M), a torn-off piano roll
     (⌥⌘1), Modify › Transpose and Settings open, choose each theme in
     turn: every window changes at once, the arrangement and piano roll
     canvases included, and no window keeps the old colours. Open Window >
     Mixer and File > New: both come up in the chosen theme, and a strip's
     context menu and the File menu follow it too. In every theme the
     piano roll's keys stay white and black. Turn macOS Dark Mode on:
     Classic Light stays light and Studio Dark stays dark. Quit and start
     VizDAW again: the last theme is still chosen.
209. Press ⌃2: each strip shows, from the top, a colour bar and its name;
     the input (audio strips); "EQ ＋"; the inserts and "+"; its sends,
     each a name over a knob and its level; "→ Master"; a pan knob
     reading "C"; a large fader cap beside a dB scale and a meter;
     "0.0 dB"; M S R I; the automation mode. The Built-in Synth's cap, an
     audio strip's cap and master's cap have three different colours. Add
     a bus and give the synth a send to it: the bus's cap takes the
     aux-return colour. Route an audio strip's output to the bus: the
     bus's cap changes to the bus colour.
210. Right-click the Built-in Synth's name and open Colour ▸: it lists
     None and eight swatches, and each swatch's dot shows its own colour,
     not one grey. Choose Blue: its colour bar turns blue in the Mix view,
     the bottom pane's mixer, the mixer window and (select a track that
     plays through the Built-in Synth) the left strip; the tracks that play
     through it and their regions turn blue too, and its fader cap keeps
     the instrument colour. Undo: the bar shows the instrument colour
     again. Redo, save, close and reopen: the bar is still blue.
211. Right-click a track header in the arrangement and open Colour ▸: None
     and the same eight swatches, each dot in its own colour. Choose
     Green: that track's header bar and regions, every other track on the
     same strip, and the strip's bar in the mixer turn green; the fader
     cap keeps its kind's colour (channel, instrument, aux return, bus or
     master). Choose None: they show the kind's colour again. Then
     Settings › Appearance › Show channel colour bars off: the strips'
     and track headers' colour bars go, in all four places, and the
     regions keep their colour. Turn it back on: the bars return.
212. Click the Built-in Synth's level box, type `-4.2` and press Return:
     the fader moves down and the box reads "−4.2 dB"; Edit shows "Undo
     Set Fader", and one Undo puts it back to "0.0 dB". Type `abc` and
     press Return: the box still reads "0.0 dB" and the status line says
     "Type a level in dB, like −4.2 or −inf.". Type `-inf`: "−∞ dB" and
     the cap at the bottom. Type `40`: "+12.0 dB". Type `-0.04`: "0.0 dB".
     Paste a long line of 9s and press Return: refused, the box unchanged.
     Press Escape while typing: nothing changes. Type `-9` and click
     the fader (or anywhere outside the box) without pressing Return: the
     box goes back to its value and nothing changes, because a number
     box cancels when you click away and only Return commits. In its pan box type
     `L 24`: the knob turns left and the box reads "L 24"; then `r10`:
     "R 10"; then `c`: "C"; then `LR`: refused, with "Type a pan like
     L 24, C or R 10." in the status line.
213. Drag the pan knob up and down on the trackpad: it follows without
     jumping; press ⌥ half-way through a drag: the knob does not jump,
     then moves a tenth as far. Click the knob once without moving:
     nothing changes. Double-click it: it returns to C. Focus it and
     press the arrow keys: it steps. Do the same on a send knob and its
     level box. Drag the fader cap from the bottom to the top: the cap is
     easy to grab, the throw is long, and the "0" mark lines up with
     0.0 dB; the scale reads +12 down to −48, then "−∞" at the bottom.
     Drag the bottom pane's divider down to its smallest size with the
     bottom pane on Mixer: the strips scroll, the fader keeps a usable
     throw, and M S R I stay reachable. Show the left strip on a 700×450
     window: it scrolls the same way.
214. On an audio strip click "EQ ＋" and choose any effect plug-in: the
     slot shows its name. Click it: the plug-in's window opens. Turn its
     bypass on and off from the slot: the slot shows each state. Add two
     inserts and drag the second above the first: the EQ stays at the
     top. Try to drag the EQ among the inserts: it does not move. Save,
     close and reopen: the EQ is still there. Remove EQ from its menu:
     "EQ ＋" again; Undo brings it back with its settings. Open the
     project in a VizDAW build from before plan 7b (`git worktree add
     /tmp/vz7a 9375170 && (cd /tmp/vz7a && scripts/build-ffi.sh &&
     scripts/make-app.sh)`, then open `/tmp/vz7a/dist/VizDAW.app`): it
     refuses with "project format version 4 is newer than this build
     supports". Quit it, then `git worktree remove /tmp/vz7a`.
215. Choose Console: fader caps, knobs and panels look shaded and
     bevelled, like hardware, drawn with no photographs or textures and no
     brand names. Choose each of the other five: their knobs and caps are
     flat. In every theme the pan knob's ring and the send knobs' rings
     have their own colours, and the fader caps keep their kinds' colours.
216. In Settings › Appearance click Duplicate as File…: a new JSON file
     appears in the Themes folder (`~/Library/Application
     Support/VizDAW/Themes`; Show Themes Folder opens it), "‹theme› Copy.json"
     (then " 2", " 3" …), never over an existing file. Its "name" and
     "base" are required: the name must not be a built-in theme's, and the
     base is one of classic-light, studio-dark, flat, console, symbiotic or
     eg13. Edit it: under "values" change `accent.accent` and
     `strip.master`. Save the file:
     Settings lists the theme at once, and choosing it shows the new
     accent and master cap. Give a token a bad value (`"accent": "blue"`)
     and an unknown group: those tokens fall back to the base theme, and
     Settings › Appearance lists each problem. Set both "style" →
     "corners" and a "radius" value: the radius wins. A file may set
     "appearance", "knobFinish", "style" (labels, legendFamily,
     numberFamily, corners, panelBands, knobSkirt, capStyle, tile) and,
     under "values", these groups and items: surface (window, panel,
     raised, inset, separator, selection, focusRing), text (primary,
     secondary, disabled, inverse), accent (accent, onAccent), state
     (record, play, solo, mute, warning, error, offline), meter
     (background, low, mid, high, clip), graph (line, fill, grid, handle,
     handleSelected), control (gain, eqLow, eqLowMid, eqHighMid, eqHigh,
     send, pan, dynamics, filter), strip (channel, instrument, auxReturn,
     bus, master), spacing (xxs, xs, s, m, l, xl), radius (none, s, m, l),
     iconStroke (s16, s24, s32), type (caption, body, label, title,
     display), knob (skirt, cap, track, indicator), fader (well, scale,
     capLine), relief (highlight, shadow, capTop, capBottom, panelTop,
     panelBottom), swatch (red, orange, yellow, green, teal, blue, purple,
     pink), keys (white, black), readout (background, text) and band
     (light, dark); "brand" is not theirs to change. Delete the file: the
     theme leaves the list.

     No-brand check, after the theme check: `rm -rf app/.build`, build
     with `VIZDAW_NO_BRAND=1 scripts/make-app.sh` and open
     `dist/VizDAW.app`: every control that shows an icon still shows one.
     The folder is emptied first because a build folder left over from a
     branded build keeps the branded module. Rebuild without the variable
     afterwards (`rm -rf app/.build && scripts/make-app.sh`).

### Audio editor (plan 7c)

Checked by hand; the rules are tested (`AudioEditorEntryTests`,
`FrameAxisTests`, `AudioEditorGeometryTests`, `AudioEditorModelTests`,
`AudioEditorViewTests`, the core's envelope and trim tests) and the e2e
`edits_a_region_in_the_audio_editor`.

217. File > Create Demo Project, import a stereo audio file of a few
     seconds (File > Import Audio…), click its region and press ⌘5: the
     bottom pane's picker reads "Audio Editor" and shows the region's
     waveform across the pane, each channel in its own band; the file's
     audio outside the region is dimmed; a ruler along the top reads the
     file's time (0:00.000 …); the level scale at the left reads 0 at the
     top of each band and −∞ at its centre line. At the default bottom-pane
     height the scale shows only 0 and −∞: drag the pane's top edge up to
     make it taller, and the scale shows its other marks too. Click an
     empty part of the arrangement: "Select one audio region to edit it.";
     select two regions: the same; select the region again: it comes back.
218. Click Zoom In, Zoom Out and Fit Region, then ⌘-scroll and pinch over
     the waveform: it zooms around the pointer and stops at its limits;
     scroll sideways: it stops when the file's start or end reaches the
     middle of the pane. Click Taller Waveform: quiet parts grow and the
     level marks relabel, and after the first click the "0" mark is gone;
     Shorter Waveform undoes it. Select another region: the editor fits it;
     select the first again: it fits again.
219. Drag the band along the top of the region up: a readout follows
     ("+3.0 dB") and the waveform grows; hold ⇧ for finer steps; release:
     Edit shows "Undo Region Gain". Drag the band again and press Esc
     before releasing: the gain snaps back and nothing is added to Edit's
     Undo. ⌥-click the band: 0.0 dB. In the Gain box type `-4.2` and press
     Return: "−4.2 dB", the waveform shrinks, and Edit shows "Undo Set
     Region Gain". Type `abc`: the box is unchanged and
     the status line says "Type a gain in dB, like −4.2 or +6.". Type `30`:
     "+24.0 dB", and red clip marks appear along the band tops where the
     audio now goes over 0 dBFS. Type `-inf`: "−∞ dB" and a flat line.
     Type `-9` and click away without Return: nothing changes; type `-9`
     and press Esc: nothing changes either.
220. Drag the square at the region's top-left corner right: a fade-in curve
     is drawn over the waveform and the Fade In box follows in ms; the
     square stops at the fade-out's square; release: "Undo Fade In". Choose
     each Fade In Shape (Linear, Equal Power, Exponential, S-Curve): the
     curve changes and its length stays. Right-click inside the fade: the
     same four shapes, the current one checked. Type `250` in Fade In:
     "250 ms"; `1.5 s`: "1500 ms"; a length longer than the region: it stops
     where the fade out begins; `-5`: refused with "Type a fade like 250 ms
     or 1.5 s.". Do the same with the fade out at the top-right corner.
221. Drag the region's left edge right: the region starts later in the file
     and in the arrangement by the same time, its audio stays where it was,
     and the Start box follows; drag it left past the file's start: it
     stops at 0:00.000, or where the region would begin before the
     sequence's start, whichever is nearer (a region at bar 1 cannot be
     extended earlier); release: "Undo Trim Start". Drag the right edge past
     the file's end: it stops there; "Undo Trim End". Type `0.5` in Start:
     the region's end stays put; type `1` in Length: its start stays put;
     each is "Undo Trim Region". Type `10:00` in Length: it stops at the
     file's end. Trim the region shorter than its fades: the fades shorten
     to fit.
222. Type `-1` in Peak and click Normalize: the gain becomes what brings the
     loudest sample to −1 dBFS (a file peaking at −12 dBFS reads "+11.0 dB")
     and Edit shows "Undo Normalize"; no dialog opens. Type `-inf` in Peak:
     refused with "Type a peak from −96 to 0 dB, like −0.3."; `+3`: the Peak
     box reads "0.0 dB" (the region's gain is unchanged).
     Right after an import Normalize may say the waveform is still being
     built: try again a moment later. Move the region's file away in Finder
     so it goes offline: the region is hatched with "Offline" and its fades
     and gain line still show; Normalize says to relink it, in the status
     line, with no alert.
223. Play while dragging a handle and while typing: each change is heard at
     once. Undo and Redo step through the edits one at a time. Save, close
     and reopen: the gain, fades, shapes and trim are as you left them, and
     the bottom pane still shows the Audio Editor. Open the project in a
     build from before plan 7c (`git worktree add /tmp/vz7b ba0224b && (cd
     /tmp/vz7b && scripts/build-ffi.sh && scripts/make-app.sh)`, then open
     `/tmp/vz7b/dist/VizDAW.app`): it opens with the same gain, fades and
     trim, and its bottom pane shows its default editor. Quit it, then
     `git worktree remove /tmp/vz7b`.
224. Press ⌃2: the Mix view's bottom pane picker lists Audio Editor too, and
     shows the same region. Choose each theme in Settings › Appearance: the
     editor's waveform, scale, handles and boxes change with it. The editor
     has no pan control and nothing that changes the audio file: after
     every step above, the file in the project's Media folder has its
     original modification date.

### Clean-up (plan 7d)

Checked by hand; the rules are tested (`TransportShuttleTests`,
`TransportCommandsTests`, `TransportReadoutsTests`, `TransportFieldsTests`,
`RecordOptionsTests`, `KeyBindingsTests`, `AppKitButtonTests`,
`ThemeScanTests`, `NameScanTests`, the core's bar step and wind tests) and
the e2e `transport_jumps_readouts_and_fields_over_the_channel`.

225. File > Create Demo Project. The transport bar shows four readouts, Bar,
     Time, Tempo and Sig, labelled in capitals (lower case in themes whose
     labels are lower case), reading "1.1.0", "0:00.000", "120.00" and
     "4/4". Choose each
     theme in Settings › Appearance and compare the readouts with the
     design repo's 0.2.0 mockups (`docs/mockups/0.2.0`): Flat shows them as
     tiles in the accent colour, the other themes as one edged group. Play:
     the digits change and no box changes width. Narrow the window to its
     700-pt minimum: the readouts and the fields wrap onto lines below the
     buttons and nothing is covered or cut. Do the same in the mixer
     window (⌥⌘M).
226. Click ⏮ (Return to Start), then ⏪ (Rewind) and ⏩ (Fast Forward):
     each click moves one bar. ⇧-click ⏪ or ⏩: it goes to the previous or
     next marker; with none, the status line says "No marker after the
     position." (or "before"). Hold ⏩: after a moment it starts to move,
     then speeds up; hold ⏪ and it stops at bar 1. While playing, each of
     these moves the playhead and playing continues from the new place.
     While playing, ⏪ (also ⇧, and the keypad −) within a beat after a
     bar line goes to the bar before, and further into the bar goes to
     that bar's start: click it twice, a moment apart, to go back two
     bars.
     While recording, click ⏪: the status line says "Stop recording
     first." and nothing moves. Put a strip in Write and play, then hold ⏩
     for a few seconds: Edit shows one "Undo Write Automation" step for the
     whole hold, and the strip switches to its After Write mode once; a
     click instead of a hold lands the pass as a ruler click does. Click ⏮
     (or the ruler), then ⏩ at once: it lands one bar after where ⏮ went.
     Start typing a strip's name and hold ⏩: the status line says "A text
     field has the keyboard." and nothing moves. Type in Position, then
     press ⏩: the typing is cancelled and ⏩ moves one bar. Hold ⇧. while a
     strip writes: one "Write Automation" step, made when you let go.
227. Press ⇧, and ⇧.: one bar back and on. The keypad's − and + do the same.
     Hold a key: it steps bar by bar until you let go. The Transport menu
     has Rewind and Fast Forward, showing ⇧, and ⇧. as their keys; each
     moves one bar. Rebind them in Settings › Keys: the new keys work and
     the menu shows them. Load a keys file made before plan 7d that gives
     Keypad+ to another command: Keypad+ still runs that command and Fast
     Forward has only ⇧.; a saved sequence's keyboard slot on Keypad+ still
     plays it.
228. In each of the five fields (Position, Edit In, Edit Out, Punch In and
     Punch Out) and the record popover's Punch In and Punch Out, type a
     position: Return sets it; Tab sets it and moves to the next field.
     One click on any of the five fields selects all its text, so typing
     replaces it (in the mixer window's bar too). Type again, then click a
     bar button, a readout or the arrangement,
     press Esc, switch to another window or app, or close the popover: the
     typing is dropped and the field shows the value in use. Type a punch
     time in the popover and, with it still open, use Record on a surface
     (or `vizctl run transport.record`; an R from the keyboard goes into
     the field as an "r"): the status line says "Press Return to set the punch, or Esc
     to discard it." and nothing records. Type a punch time in the popover
     and click the bar's Record button: the same status line, nothing
     records, and the popover stays open showing what you typed; Return
     then sets it. Type a punch time and click elsewhere: the popover
     closes and its fields show the old range. In the mixer window, P, E
     and U give its own Position, Edit In and Punch In the keyboard. In a
     strip's number box and in an audio editor box, press Esc, or type a
     refused value and press Return: one click on the box starts editing
     it again.
229. Choose Flat, Symbiotic and Studio Dark in turn and open each Settings
     tab, Bounce, Relink, MIDI Learn Maps and the synth sheets: the text
     uses the theme's sizes and weights and the gaps are even. In Flat the
     sheet and pane titles read clearly at the theme's title size and
     weight. Open the record popover (the chevron next to Record) in each
     theme: it follows the theme, as the rest of the window does.
230. Settings › Surfaces › Add: the keyboard entry reads "Host-integration
     keyboard (DAW mode)" with plain wording and no product names. A
     keyboard added before still connects and drives the mixer.
231. Set a track's height to 46, 47 and 48 pt: its meter stays clear of the
     separator below it at each height. Give two tracks the same input path:
     the strip's input picker shows "Vox: In 1" for the shared track. Record
     across a tempo change: the growing waveform lines up with the region
     drawn at Stop.
232. Import a 44.1 kHz file into a 48 kHz project and set a fade: the
     inspector's fade in ms equals the audio editor's. Make a region 16 pt
     high: its gain band can still be dragged. Drag a pane divider and let
     go outside it: the cursor goes back to the arrow. Start renaming a
     strip in the bottom pane's mixer, then press ⌘1: the rename is kept.

### Tracks (plan tracks)

233. Make a new project. Arrange shows "Sequence 1", the bar, the empty
     track headers and "+ Add Track". Nothing grey covers them, and the
     ruler starts at 1. The window opens large: 1440 × 900 pt, or 90% of
     the screen if that is smaller (a saved window keeps its own size).
     Scroll and zoom the arrangement, and open the piano roll, drum grid
     and strip chart: no editor paints outside its frame. Click into each
     transport field and into a list cell: each focus ring shows whole, and
     the list's rows are a little taller than before. If you have granted
     Screen Recording, `vizctl screenshot --live` matches what you see (a
     rebuilt app needs the grant again); without it, it says how to grant
     it and asks nothing.
234. Track › New Audio Track (⌥⌘A), New Instrument Track (⌥⌘S) and New
     MIDI Track (⌥⌘X): each adds a track below the selected one, with its
     kind's icon and routing (an audio track's header shows "→" and its
     output). The tracks are named Audio 1, Inst 1 and MIDI 1. Edit › Undo
     removes each in one step. Play the instrument track: the built-in
     synth sounds. The MIDI track with no external destination says so in
     the status line.
235. Duplicate Track copies the notes but not the automation; on a Track
     Synth return track it says why it cannot. Rename Track opens the
     header's field; an empty name is refused. Delete the last track: the
     "+ Add Track" row stays, and its click offers the three kinds.
236. The Mix view's Add Track beside Add Bus offers the same three kinds.
     A strip appears when the track brings a new output or the first
     built-in synth; a second track on the same output or synth shares its
     strip. At the default window size every strip of a small project fits.
237. Delete every sequence: "No Sequence" shows a New Sequence button,
     which makes and selects one with no tracks, like a new project's
     "Sequence 1" (the sidebar's "+" › Empty does the same; one Undo
     removes it; Drum Kit and Same Tracks still make their tracks). Nowhere in the menus, headers, Settings,
     status lines or alerts says "lane" (a rare "unknown id" refusal still
     prints an id such as lane5). An old project's "Lane 1" keeps
     its name.

### MIDI input effects (plan 5g-1)

By ear and by eye; the chain is tested (`core-engine/tests/input_fx*.rs`),
the recording (`core-ffi/tests/passes.rs`, `record.rs`) and the e2e
`arpeggiates_an_injected_chord_while_recording`.

238. Track headers are unchanged: no FX control, and the name field
     keeps its full width. In the Mix view, a plugin instrument's strip
     and the Built-in Synth strip show a "MIDI FX" section under Inserts,
     its heading unlit while the chain is empty. Audio strips, buses and
     master have no such section. Click its empty "+" slot: a menu lists
     Arpeggiator, Transpose, Velocity, Chord and Input Quantize. Add a
     Transpose: the heading lights in the theme's accent colour. Click
     the slot's dot: it is bypassed and the heading is unlit again. Click
     the slot: its settings open in a popover beside it. Check this in
     each theme. Put two tracks on the Built-in Synth and arm one: the
     Mix view's section edits the armed track. Select the other track:
     the left pane's strip edits the selected one.
239. A real keyboard on a MIDI track, armed: add an Arpeggiator (Up, 1/16).
     Stopped, hold a chord: it arpeggiates at once at the project tempo;
     change the tempo and it follows. Play with the click on: the notes
     fall on the sixteenths, and a chord pressed between steps waits for
     the next one. Hold ⏪ or ⏩ and loop a bar while holding: no burst of
     notes and no gap. Try each mode, 2–4 octaves, a triplet and a dotted
     rate.
240. Latch: hold a chord and let go: it keeps playing; press a new chord
     with no key down: the pattern changes to it.
241. Transpose +12 then Chord (+4 +7) near the top of the keyboard, then
     drag the Chord slot above the Transpose slot: the top notes differ
     (notes past the highest key are dropped, never folded).
242. Hold a chord through the arpeggiator and bypass it (its slot's
     dot), change its rate, drag a velocity slider, arm another track,
     disarm this one: no note hangs, and a latched arpeggio survives
     arming another track. Start a MIDI Learn and press a key: the key is
     learned, and nothing plays or arpeggiates.
243. Add Input Quantize (1/16, 100%) and record a loose phrase: thru is
     never delayed; the recorded notes start on the sixteenths and keep
     their lengths. At 50% they move half way.
244. Each change in the MIDI FX section or a settings popover is one
     Undo ("Set Input Effects"); a slider drag is one step. A change made
     while recording is undone with the take. Save, close and reopen: the
     chain is there. Duplicate Track copies it.

### MIDI strips (plan 5g-1b)

By ear and by eye on an external synth; the sending is tested
(`core-engine/tests/midi_strip.rs`, `rt_alloc_midi_strip.rs`, and through
the session, Undo and Redo included, `core-ffi/tests/midi_strip.rs`), the model
(`MidiStripTests`) and the e2e `midi_mix_reaches_state_get`.

245. Put a MIDI track on an external synth and select it: the left pane
     shows its MIDI strip: the destination's name, MIDI FX, pan, a fader
     scaled 0–127 with a thin meter, the volume box, and M and R. No
     input, EQ, inserts, sends, output, solo or automation mode. Before
     any change the fader sits at 100 and pan at C, both dimmed. The
     Mixer shows one MIDI strip per external destination, used or not,
     after the instrument and audio strips and before the buses; its
     header shows the name and the "MIDI · Ch n" line, with no menu.
     Select the track: its synth's strip in the Mixer has the accent
     edge. Check this in each theme.
246. Open a saved project and, stopped and without arming, drag the
     fader, then the pan knob: the synth's level and pan follow as you
     move, and the values stop being dimmed. Each drag is one Undo ("Set
     MIDI Mix"); Undo puts the synth back and Redo moves it again. Undo
     back to the first change: the values dim again and the synth stays
     as it is. Type "90" in the volume box and "R 10" in the pan box:
     both take. "200" and "L 70" are refused, and nothing changes. A
     Mixer strip for a synth no track of the shown sequence plays moves
     and is saved, and the synth gets it once a sequence that plays it
     plays. While another window plays, the strip still moves and the
     synth gets it at the next Play.
247. Stop, set the strip's level and pan, then Play from bar 1: the synth
     gets them right after the destination's patch. A part with its own
     volume moves (CC 7) still plays them, and from then on they win.
     Start mid-song after such a move: the recorded value is sent, not
     the strip's.
248. Hold a long note on the track and press M: the note ends at once.
     Controllers (a mod wheel or pitch bend in the part) still play while
     muted; no note plays. Press M again: the next note plays. Press M,
     then Undo: the next note plays too.
249. Play: the meter beside the fader rises with each note sent, by its
     velocity (soft notes low, loud notes high), and falls between notes.
250. Give a MIDI track no destination in the left pane's header menu: the
     strip reads "No Destination", and pan, the fader, the volume box and
     M are off, while MIDI FX and R still work. Pick the synth again in
     the same menu: the strip comes back. Save, close and reopen: the
     strip's level, pan and mute are as you left them.

### MPE input and output (plan 5g-2)

By ear and by eye; the codec is tested (`core-engine/tests/mpe*.rs`), the
recording and round trip (`core-ffi/tests/passes.rs`), the session
(`core-ffi/tests/mpe.rs`) and the e2e `records_mpe_as_per_note_expression`.

251. A MIDI track's input menu has an "MPE Input" section: choose Lower
     Zone; "Member Channels" and "Pitch Bend Range" sections appear, and
     the input shows "Port · MPE" (no channel) in the track header, the
     strip's input picker and the inspector. Each choice is one Undo
     ("Set Track MPE").
252. With an MPE controller (if one is available) on that track, armed,
     and an MPE synth or plugin as its destination with "MPE Output" on
     (in the destination menu): play, slide, press and move along the
     keys: each note bends, swells and brightens on its own, thru and in
     the recording. Open the note in the piano roll: its per-note bend
     and timbre are there; pressure is in the poly pressure row. For an
     external synth, its MIDI strip reads "MIDI · MPE Lower" (or Upper),
     the meter moves with every note, and the fader and pan reach every
     note. A MIDI-learn map on the controller's pitch bend or CC 74 takes
     those messages first: the track then gets no bend or timbre from it.
253. Play the recording back to the MPE synth: it sounds as played, also
     when you start mid-song (the synth is told its MPE zone again). Play
     it to a plain synth: the notes play with poly pressure, and the
     report says how many per-note controllers were dropped. Mute the
     MPE synth's strip: no notes play; controllers still do.
254. Plug the controller in (or send its MPE configuration) while the
     track is set to 15 members: if the controller says 7, the track's
     setting changes to 7 as one Undo step; during a recording it changes
     after Stop.
255. Hold more notes than the destination's member channels: the oldest
     note ends to make room, nothing hangs, and `state.get input`'s
     `mpe_stolen` counts it.
256. With an arpeggiator or a transpose on the MPE track: transposed notes
     keep their own bends; arpeggiated notes play without per-note
     expression (by design).

### MIDI files (plan 6a)

By eye and by ear; the readers and writers are tested (`core-io/tests/smf_bytes.rs`,
`clip_bytes.rs`, `midi_in.rs`, `midi_out.rs`, and the fuzzers `smf_fuzz.rs`,
`clip_fuzz.rs`), the jobs and refusals (`core-ffi/tests/interchange.rs`), the
sheets' models (`InterchangeTests`, `ProjectSettingsModelTests`,
`AudioDropViewTests`), the commands (`InterchangeCommandsTests`) and the e2e
`midi_files_round_trip_over_the_channel`.

257. File › Import MIDI File… on a type 1 file shows the sheet: where (this
     project at the playhead, or a new project), the channel → destination
     table with suggestions, Split by channel, Treat as MPE, Use the file's
     tempo map (off). Import: new tracks at the playhead; one Undo ("Import
     MIDI File") removes them all.
258. The report sheet opens after the import: the summary line, Changed /
     Left out / Notes with counts and disclosure rows naming tracks and
     bars; Copy and Save as Text… work; File › Last Import or Export
     Report… reopens it.
259. A type 0 file splits into one track per channel; channel 10 becomes a
     drum track with General MIDI row names.
260. Drop a `.mid` on the arrangement: it lands at the drop point (on the
     track under it for a one-track file). Drop a `.wav` and a `.mid`
     together: both import.
261. File › Open… a `.mid` (and double-click one in Finder after
     `scripts/make-app.sh`, choosing VizDAW): a new untitled project with
     the file's tempo and title.
262. File › Export › MIDI File…: the sheet's type, resolution, tracks and
     MPE options update "What won't transfer" as you change them; Export
     asks for a place; the file opens again in VizDAW with the same notes.
263. File › Export › MIDI Clip File… with one track writes one `.midi2`;
     with three tracks, a folder of three; with a time selection, only that
     range.
264. Exporting over an existing file asks first; choosing a place inside
     the project is refused with a message; Cancel during a long export
     leaves no file.
265. File › Project Settings… has a Song info section: type a title and
     composer, OK; Undo ("Set Song Info") clears them; Save, close and
     reopen: they are there.
266. Select a region: the inspector's Region name can be typed (one Undo,
     "Rename Region"); the arrangement shows the new name at the region's
     top left; clearing it shows the file's name again.

**Owner check (manual, only the owner can do):** export the demo song as a
MIDI file, open it in the DAW you use that reads MIDI files, and check
tracks, notes, tempo and markers; export a MIDI file from that DAW and
import it into VizDAW. Also export one track as a MIDI Clip File and open it
in any other software that reads `.midi2`, if you have one (F20).

### Export for another DAW (plan 6b)

By eye and by ear; the folder's layout, names, MIDI files and About file are
tested (`core-io/tests/for_daw.rs`, `midi_out.rs`), the job, its stems,
cancelling at every stage and the refusals (`core-ffi/tests/for_daw.rs`), the
command (`core-control/tests/commands.rs`, `InterchangeCommandsTests`),
the sheet's model (`ForDawModelTests`, `InterchangeTests`) and the e2e
`exports_for_another_daw_over_the_channel`.

267. File › Export › For Another DAW… shows the sheet:
     - the line under the title;
     - every track's strip and each send-only bus ticked;
     - Format, Bits, Rate and Dither as in Bounce;
     - "Add the stems to this project" (off);
     - the start sentence and length;
     - "What won't transfer", which updates as you change any option.

     Then open File › Bounce…: it looks and behaves as before (the shared
     format rows; F15).
268. Export asks for a place, then writes "<Song> for another DAW" there,
     with `Audio/`, `MIDI/` (one file per MIDI track plus `All MIDI.mid`),
     `Tempo map.mid` and `About these files.txt`. Exporting again makes
     "… 2", and the first folder is untouched. The report sheet opens, and
     Show in Finder shows the folder.
269. Open `About these files.txt`: start, tempo, meter, sample rate and
     format, the song info, every file, and the report.
270. A track on an external MIDI destination gets a MIDI file and no stem,
     and the report says so. Mute a track's strip in the mixer: its stem is
     still written, and the report says the strip is muted. Mute an audio
     track itself: the report names the track as muted (F14). Untick a
     strip: the report lists it.
271. Give the song a one-beat pickup. The sheet and the About file say every
     file starts one beat before bar 1. Import the folder's `All MIDI.mid`
     and a stem into a new project at its start: they line up.
272. Tick "Add the stems to this project": new tracks named after the stems
     at the start point; one Undo ("Add Stems") removes them all, and the
     folder stays.
273. Cancel during a long export, in the sheet (it stays up with its
     progress and Cancel): no folder is left and the project is unchanged.
     Drop two MIDI files, then start an export at once: the sheet waits,
     then exports after the imports.

**Owner check (manual, only the owner can do):** drop the folder's stems and
MIDI files at bar 1 in the DAW you use that reads only audio and MIDI files.
Check that they line up and that the tempo is right. Repeat with a song that
has a pickup, placing the files where the About file says.

### Crossfades (plan 6c)

By eye and by ear; the model, its checks and what each edit does to a
crossfade are tested (`core-model/tests/crossfades.rs`), the sound of every
shape (`core-engine/tests/crossfades.rs`), the edits, rows and warnings
(`core-ffi/tests/crossfades.rs`), the commands (`RegionCommandsTests`), the
X handle and its menu (`RegionEditingTests`), the typed box
(`AudioEditorModelTests`) and the e2e `crossfades_over_the_channel`.

274. Put two regions on one track so that the second starts inside the
     first, select both and choose Region › Crossfade. An X covers the start
     of the overlap: 10 ms, or the whole overlap when it is shorter. Region ›
     Remove Crossfade turns it back into a plain fade-in; Undo brings the
     crossfade back.
275. Drag the X's handle. The length follows, with an "<n> ms" readout. It
     stops at the end of the first region, and at 1 frame. One Undo
     ("Crossfade") puts it back; Escape mid-drag changes nothing.
276. Right-click the X. There are four "Crossfade: …" shapes (the current one
     ticked) and Remove Crossfade. Each shape changes the sound, not the
     length, and VoiceOver still names the region with ", crossfade".
277. Select the later region alone (a click on a crossfaded region's body
     selects both: click its X handle or its top edge instead, or click it on
     the Piano Roll's region strip). In the audio editor the Crossfade box
     and shape picker replace Fade In. Type "25 ms", then "1200 frames": both
     land as one Undo step each. Type "abc": the status says how to type a
     fade.
278. With that region still selected alone, the inspector shows "Crossfade
     10 ms, Equal Power" for it.
279. On the Piano Roll's region strip (a body drag in the arrangement moves
     both regions), move the later region right until it overlaps the first
     by less than the crossfade: the crossfade shortens and the status says so. Move it
     past the first region's end: the crossfade goes, with a status line, and
     moving it back does not bring it back (Undo does). Split inside the X:
     refused with its sentence. Split later in the region: the new part has
     no X.
280. Listen across the overlap with Linear and with Equal Power: no click, no
     gap. Open a project saved before this build that has overlapping
     regions: they still cut hard from one to the next.
281. Settings › Editing › Default crossfade: set 50 ms. Region › Crossfade on
     a long overlap makes 50 ms; the value is kept after a relaunch.

**Owner check (manual, only the owner can do):** make, drag, type and remove
a crossfade, and listen through it (spec §12).

### DAWproject (plan 6d)

By eye; the ZIP and XML readers and writers, the export, the import and the
hostile files are tested (`core-io/tests/zip.rs`, `xml.rs` and
`dawproject_*.rs`), the jobs, plug-in state, checks and cancelling at every
stage (`core-ffi/tests/dawproject.rs`), the preset codec
(`platform-macos/tests/plist.rs`), the sheet's model, the commands and the
store (`DawprojectModelTests`, `InterchangeCommandsTests`) and the e2e
`dawproject_round_trip_over_the_channel`.

282. File › Export › DAWproject… opens the sheet with its header line, the
     Region gain picker and "What won't transfer". Choosing Leave out adds
     "Region gain" to the list (on a project with region gain). Cancel
     closes it.
283. Export… proposes "<Song>.dawproject". After the job, the report opens
     with its summary and groups; Show in Finder selects the file.
284. Export again to the same name. The panel asks to replace; Cancel there
     leaves the old file; Replace writes the new one.
285. Start a bounce, then export a DAWproject. The sheet says it is waiting
     and exports when the bounce ends.
286. File › Import Project › DAWproject… with the file from 283. The prompt
     of 292 appears; choose New Project. A new untitled window opens, with:
     - the tracks, regions with their fade lengths and the crossfade's X;
     - notes with per-note expression in the Piano Roll;
     - the tempo ramp, markers, levels, sends and automation.

     Edit › Undo is unavailable. The report says "This file came from a
     VizDAW project".
287. Double-click the `.dawproject` in Finder, and drop it on the Dock icon.
     Each does what 286 does, through the same prompt. If another installed
     app owns `.dawproject`,
     double-click may open that app instead: use File › Import Project ›
     DAWproject… or File › Open… then.
288. Import a file whose instrument is not installed. The track's instrument
     shows as a placeholder named after the plug-in, and the report says it
     is not installed and keeps its settings.
289. Cancel an import from its progress. The new window closes and nothing
     new is in the project's media.
290. Fill every Song info field in Project Settings, then export and import.
     The new project's Song info matches, and its comment has no "VizDAW
     export" line.

**Owner check (manual, only the owner can do; spec §12, 6d's part):**
- export the demo song;
- open it in the DAW you use that reads DAWproject;
- check tracks, clips, fades, notes with expression, tempo, markers, levels,
  sends and automation;
- export a DAWproject back from it and import that into VizDAW as a new
  project; check what arrived against the report.

### DAWproject merge (plan 6e)

By eye; matching, the merge rules, applying, shared sequences, hostile
records and the edit-script properties are tested (`core-io`'s
`dawproject_merge*.rs`), the job, its preview, hold and apply, snapshots and
cancelling at every stage (`core-ffi/tests/dawproject_merge.rs`), the sheet's
model, the prompt's store and the channel's parameters (`MergeModelTests`,
`DocumentStoreTests`, `InterchangeCommandsTests`) and the e2e
`dawproject_merge_over_the_channel`.

Over the channel, `file.import_dawproject` with `mode: "merge"` and
`preview` leaves open a project the command itself opened through
`project`. A project opened through `project` that asks a recovery question
can't answer it there: open it first with `file.open`, then merge without
`project`.

291. Make the demo files: `VIZDAW_MERGE_DEMO=<an empty folder> cargo test -p
     core-ffi --test dawproject_merge write_merge_demo -- --ignored` (the
     folder must exist and be outside `~/Library`). It writes `Merge
     Demo.vizdaw`, `Returned.dawproject` and `Other.dawproject` there and
     prints their paths. Open `Merge Demo.vizdaw`. "Drums" and "Keys" play a
     test instrument that is not installed, so they show its placeholder;
     the merge keeps it.
292. File › Import Project › DAWproject… with `Returned.dawproject`. The
     prompt says "This DAWproject came from a VizDAW project.", names the
     open project ("It matches “Merge Demo”, which is open."), and offers
     New Project, Merge With Existing Project… and Cancel. Cancel does
     nothing.
293. Again, and choose New Project: a new untitled window opens, as in 286.
294. Again, and choose Merge With Existing Project…: the project's window
     shows the Merge DAWproject sheet, with "Reading the file…" and then the
     counts line and two conflicts under "Conflicts (VizDAW's version is
     kept)": the "Drums" level and the "Keys" notes. Cancel leaves the
     project and Edit › Undo's label unchanged.
295. Merge: the note moved, the "Bass" level changed and the "Bridge" marker
     arrived. "Drums" keeps its level. "Keys" has a take "Returned <today>"
     that is not active. The report opens titled "Merge Report", with
     "Conflicts" first. The keyboard slot, the input effect and the second
     sequence are still there.
296. Edit › Undo Merge DAWproject restores everything from 295 in one step;
     Redo brings it back.
297. Close the project. Drop `Returned.dawproject` on the Dock icon: the
     prompt says no project is open ("Merge it into the project it came
     from, or open it as a new project."). Merge With Existing Project…
     shows an Open panel; choose `Merge Demo.vizdaw`; it opens and the sheet
     follows.
298. Merge the same file a second time. The sheet lists the same two
     conflicts and nothing added or removed. After Merge, "Keys" has no
     second "Returned" take, and Edit › Undo's label is what it was before
     (Ruling 6: nothing ran). While a merge waits for Merge or Cancel,
     Convert, a format change in Project Settings and Relink are
     unavailable, with a tooltip saying why.
299. Open `Other.dawproject` from the demo folder (a file from another
     source): no prompt; it opens as a new project.

**Owner check (manual, only the owner can do; spec §12, 6e's part):**
- export the demo song;
- open it in the DAW you use that reads DAWproject; move a note, change a
  level and add a marker there; export a DAWproject back;
- merge it into the original. Check that the three edits arrived and that
  keyboard slots, input effects and other sequences are still there;
- undo the merge.

300. On the demo song, add a send to a bus, an insert, and mute one region.
     File › Export ▸ AAF…: the sheet shows the options and "What won't
     transfer", listing the send, the insert and the muted region. Change
     "Clip gain" off: a line "Clip gain (turned off)" appears.
301. Export: "<Song> AAF" holds `<Song>.aaf` and `<Song> MIDI.mid`; the report
     opens with Show in Finder.
302. Export again: "<Song> AAF 2" appears; the first folder is unchanged.
303. With "Embed audio" off, export: the folder also holds `Audio/` with
     numbered WAVs.
304. File › Import Project ▸ AAF… on `<Song>.aaf`: the sheet names the MIDI
     file beside it. Import opens a new project whose tracks, regions, fades,
     crossfade X handle and markers match the demo (less the muted region),
     with bars in the right place.
305. The same with "Add to this project" into a project with one track: new
     tracks appear; Edit › Undo Import AAF removes them in one step.
306. Move one WAV of the external export elsewhere, then import: its region
     is offline with Relink…. Import again, choosing that folder under "Look
     for missing audio in…": it is online.
307. Import the export made with left and right mono tracks: one stereo track
     per pair; with "Join…" off, two mono tracks.
308. Drop `<Song>.aaf` on the Dock icon: a new project opens with it, with no
     sheet.
309. Make the demo file: `VIZDAW_AAF_DEMO=<an empty folder> cargo test -p
     core-io --test aaf_read write_aaf_demo -- --ignored` (the folder must
     exist and be outside `~/Library`). Import `Other shapes.aaf` from it:
     the report lists "Picture and other non-audio tracks" and the Selector
     Note.

**Owner check (manual, only the owner can do; spec §12, 6f's part):**
- export with the defaults;
- open the AAF and the MIDI file beside it in each DAW you use that reads
  AAF;
- check clip positions to the sample (a click track lines up), fades,
  crossfades, clip gain, volume and pan automation, markers and track names;
- export an AAF from that DAW and import it into VizDAW.

Plan 6g, Multi-Q (the bundled EQ):

310. In Finder, Show Package Contents on VizDAW.app: `Contents/PlugIns` holds
     `Multi-Q.clap` and `Multi-Q.component`, and
     `Contents/Resources/Licences/Multi-Q` holds the licences and `SOURCE.txt`.
311. First launch after installing (let the plug-in scan finish), then in a
     new project Track › New Audio Track. The new strip's EQ slot shows
     "Multi-Q", and clicking it opens Multi-Q's window, flat. Track › New
     Instrument Track (the built-in synth, one strip per project) does the
     same. A second audio or instrument track shares that strip and adds no
     EQ. Add Bus: the bus shows "Multi-Q" too (plan 6g-2).
312. Edit › Undo once: the track and its EQ go together.
313. Settings › Plug-ins, turn "Put an EQ on new channels" off. In a new
     project, the first audio track shows "EQ ＋". Turn it back on.
314. Plugin Manager: disable Multi-Q. A new track shows "EQ ＋", and existing
     Multi-Q slots show as unavailable, as any disabled plug-in does. Enable
     it again.
315. Settings › Plug-ins › "Install Multi-Q for other apps": the status says
     "Installed in …/Components". Press it again: VizDAW asks to replace it.
     Cancel: nothing changes.
316. Import a DAWproject from another DAW whose track has its built-in EQ with
     a bell and a high-pass. The track's EQ slot is Multi-Q with those bands
     (open its window). The report lists anything left out.
317. Export the project as DAWproject and import it back: the Multi-Q EQ and
     its settings are unchanged.

Plan 6g-2, the chosen default EQ and New Bus:
318. File › New: the master's EQ slot shows "Multi-Q". Open a project saved
     before this build: its master and buses are as they were, and the
     project is not marked edited.
319. Settings › Plug-ins: "EQ for new channels" lists "Multi-Q (built in)"
     and your installed effects. Choose another EQ. A new audio track, a new
     bus and File › New's master show it.
320. Plugin Manager: disable the EQ you chose. A new track gets Multi-Q, and
     the status line says "<name> is not available, so new channels get
     Multi-Q."; Settings › Plug-ins says the same under the picker. Enable
     it again, and choose Multi-Q again.
321. In the mixer, on an audio track's strip with no sends, click ＋ in the
     send area. A bus "Bus N" appears with Multi-Q in its EQ slot, and the
     strip has a send to it. Edit › Undo once: the bus and the send go
     together. Redo.
322. On a strip that already has a send, open its Send menu: the buses, then
     "New Bus". Choose it: a second send to a new bus.
323. Show the mixer in the arrange window and repeat step 321 on a strip
     there: the same.
324. With Settings › Plug-ins' switch off, New Bus makes a bus with "EQ ＋".
     Turn it back on.
325. Look at a narrow channel strip, in the arrange window and in the mixer:
     the ＋ and "New Bus" sit inside the strip, and nothing is clipped or
     overlaps the fader, the pan or the next strip.

Plan 5c-2 takes, choosing takes and MIDI loop recording that layers:

326. File › New: the transport bar shows "Overdub" beside Record. Pencil four
     notes into a MIDI track. Turn Loop on and record three passes, playing
     different notes each time. Everything plays together from one take, the
     pencilled notes are still there, and the header shows no take name. One
     Undo removes only what you played.
327. Click "Overdub" on the bar: it reads "Replace", and the Record ⌄
     popover's Mode says Replace too. Loop-record over the same range: the
     notes in the loop range are replaced by what you played across the
     passes, and notes outside the loop stay. Click back to "Overdub".
328. Settings › Recording › New Documents: turn on "MIDI passes as takes",
     then make a new project, or turn it on in the Record ⌄ popover.
     Loop-record two MIDI passes. Right-click the track's header › Takes:
     "Take 1" to "Take 3", with the last checked, and the header reads
     "<track> · Take 3". Choose Take 1: the pencilled notes play again.
329. Takes › Rename "Take 1"…: type "Verse". The header shows it. Undo puts the
     old name back. Right-click a region on the track: the same Takes menu.
330. Takes › Delete "Verse": the take goes, and the one before it plays, or the
     next when it was first. Undo brings it back with its notes. On a track
     with one take, Delete is greyed out.
331. Arm an audio track and loop-record two passes with "MIDI passes as takes"
     off: you get two takes anyway. Choose between them in Takes, and each
     plays its pass.
332. Open a project saved before this build that recorded in Replace: the bar
     shows "Replace" before you press Record.
333. Look at the transport bar at its narrowest, in the document window and in
     the mixer window: the mode switch sits between Record and ⌄, and nothing
     is clipped or overlaps.

Plan 8a, Co-Producer safety and the server:

334. Settings › Co-Producer: the switch is off on a fresh install. Turn it
     on: the status says it is on and shows the path of `vizdaw-mcp`. "Copy
     Path" copies it.
335. Add the copied path to Claude Code as an MCP server (`claude mcp add
     vizdaw -- <path>`), and ask Claude to "add two audio tracks". Two
     tracks appear. Edit › Undo once: both go together. The undo item reads
     "Undo Co-Producer: Add Two Audio Tracks", or the name Claude gave.
336. While Claude is adding things, rename one of your tracks by hand. Undo
     twice: first Claude's later steps, "(continued)", go; then your rename
     goes on its own.
337. Ask Claude to rename one of your tracks. Claude Code asks you directly,
     with the exact change listed. Say no: nothing changes. Ask again and
     say yes: it is renamed, as one undo step.
337a. With the current release of Claude Code (2026-11) connected to
     `vizdaw-mcp`, ask for a change to one of your own tracks. The approval
     request shows in Claude Code as a form (elicitation) listing the
     change, not as a list and a token in the chat. Answer Allow in the
     form: VizDAW then checks again with its own approval sheet, and the
     change is made only after you allow it there too. Don't Allow in
     either place changes nothing.
338. In a host that cannot ask you itself (Claude's desktop app, as of
     2026-11), ask for the same: Claude shows the list in the chat and
     waits for your yes before applying it.
339. Ask Claude to delete a track, or to compact media, or to record:
     deleting goes through your yes; Compact Media and recording are
     refused.
340. Ask Claude to export MIDI to a file that already exists: it is
     refused, and the file is unchanged.
341. After a request, File › Open Co-Producer Copy…: the copy named "<date>
     <time> before <request>" opens as a new untitled project, as the song
     was before the request. Close it without saving.
342. Delete the track Claude added, Compact Media and Save, then open the
     copy again: it still opens complete, with its audio.
343. Turn Co-Producer off in Settings while Claude is connected. Claude's
     next action says Co-Producer is turned off in VizDAW's Settings. Turn
     it back on: Claude works again.
344. Settings › Co-Producer shows the number and size of saved copies in
     your open projects.

Plan 8b, the Co-Producer notes file and the librarian:
345. Window › Song Notes on a saved song: `Notes.md` opens in the Mac's
     default Markdown editor, with the song's name as its heading. Write
     "never touch the piano part" and save.
346. Ask Claude for something new ("add a reverb bus"). Claude first reads
     the notes and mentions your rule. When it is done, Window › Song
     Notes shows one new entry at the end: what you asked, what was
     added, the undo step and the saved copy. Your own text is untouched.
347. Keep `Notes.md` open in the editor, type a line, and ask Claude for
     another change without saving first. After saving, both your line
     and Claude's new entry are there.
348. The tracks and buses Claude added are named "… (Co-Producer)", drawn
     in the theme's accent colour, and show the small Co-Producer badge
     on the track header and the mixer strip. Check this in each theme.
349. Ask Claude to rename or colour one of its own tracks: it happens
     without asking you. Then record a few notes on that track and ask
     Claude to delete it: now it asks for your yes first.
350. Track › Make Mine on a Co-Producer track: the badge and the
     "(Co-Producer)" text go, and the track uses its kind's colour again.
     Undo brings them back. Renaming a Co-Producer track yourself also
     makes it yours.
351. Duplicate a Co-Producer track yourself: the copy is yours, with no
     badge.
352. Ask Claude to export stems: the folder is "<song> — Stems — <date>",
     next to the song or where you told Claude the first time. A second
     export the same day makes "… 2". Exports never include `Notes.md`.
353. In a new untitled song, ask Claude to add a track, then File › Save:
     the song's package now holds `Notes.md` and `Co-Producer/Copies`.
354. With a song that has Co-Producer copies, Media Pool › Compact: after
     Compact, a sheet lists each copy with its size, none ticked. Keep
     All removes nothing. Tick one and Remove Selected: it goes to the
     Trash. After the next Save, the files only it used go too.
355. Compact Media asked of Claude is still refused, and no sheet appears.
356. Ask Claude, in Claude's desktop app, to rename one of your own
     tracks. After Claude's own question (or your yes in chat), VizDAW
     shows "Allow Co-Producer to Change Your Song?" on the song's
     window, with the rename listed and the app's name. Don't Allow
     leaves the track as it was. Ask again and click Allow: the track is
     renamed. Pressing Return on the sheet never allows.
357. Ask again and tick "Always allow <App>" before Allow. The next
     change from that app applies with no VizDAW sheet. Settings ›
     Co-Producer lists the app, its team and identifier, and today's
     date. Click Revoke: the next change shows the sheet again.
358. Use a command-line host, or start
     `VizDAW.app/Contents/MacOS/vizdaw-mcp` yourself from Terminal, and
     ask for a change through it. The sheet says VizDAW cannot identify
     the app, and still offers "Always allow". Tick it and click Allow:
     the warning "VizDAW can't check which program this is. Any program
     you run from Terminal could use this approval." appears. Cancel
     saves nothing. Always Allow Anyway saves it, and Settings ›
     Co-Producer lists it marked "unverified". Revoke it, and the next
     change asks again. Leave a sheet open for 10 minutes: it closes,
     and the change is not made.
358a. Ask Claude to add a track in a new untitled song, then close the song
     without saving. Settings › Co-Producer shows "Notes and copies kept
     for 1 unsaved song (…)" with Show in Finder and Delete…. Show in
     Finder opens the Untitled folder. Delete… asks "Delete the notes and
     copies Co-Producer kept for 1 song that was never saved?"; Cancel
     keeps them, Delete removes them and the line goes. A song that is
     open right now is not counted and is not deleted.

The approval sheet, by hand on a real Mac (an ad-hoc build, and a signed
one for step 364). Watch the log with
`log stream --predicate 'subsystem == "VizDAW" AND category == "co-producer-approval"'`.
Presses from VoiceOver, Switch Control, Voice Control and Screen Sharing are
refused on the sheet by design, so use "Always allow" with those.
359. A real click: with Co-Producer on and no developer channel, ask Claude
     for a change to one of your own tracks, then click Allow. The change
     applies and nothing is logged. If it is refused, note the logged
     type, pid and age.
360. The keyboard: run the change again, Tab to Allow and press Space.
     Then repeat with Return on a focused Allow (this needs Full Keyboard
     Access). Both apply. If either is refused, record the logged type
     and key, which shows whether AppKit fires on key-down or key-up.
361. Return and Esc with nothing focused are both Don't Allow, and Claude
     reports "The composer did not allow this in VizDAW."
362. An accessibility press is refused. With the sheet open, run
     `osascript -e 'tell application "System Events" to tell process "VizDAW" to click button "Allow" of sheet 1 of window 1'`
     (Terminal needs Accessibility access). Nothing applies, the sheet
     says "That press didn't come from your mouse or keyboard. Click
     Allow yourself.", and the log shows type none (or a stale or
     other-window event).
363. A posted click is refused. Post a click at Allow's position from
     another process (a small `CGEventPost` tool, or a remote-control or
     gesture utility). It is refused, and the log shows the poster's
     source pid.
364. A signed app: Always allow a signed, hardened host app. Settings lists
     it with its team and identifier. Revoke makes the next change ask
     again, and Revoke All empties the list.
365. The Keychain after an ad-hoc rebuild: Always allow an app, rebuild
     with `scripts/make-app.sh`, relaunch, and ask for another change.
     Note whether macOS asks for the Keychain item "VizDAW Co-Producer
     approvals". With Deny, VizDAW just asks on the sheet. Note whether
     the approval survives Always Allow. Repeat with a Developer-ID-signed
     build.
366. Stale and timed-out sheets. Leave the sheet unanswered for 10
     minutes: Claude reports VizDAW's no. Make a hand edit while the
     sheet is open: it closes with the same no. Close the document, or
     turn Co-Producer off, while it is open: the same no.
367. Assistive input, accepted knowingly: try Allow with VoiceOver, Switch
     Control, Voice Control and Screen Sharing. Each is refused by design,
     and the refusal line shows. Record which of these you want allowed
     in a later release.

26.0.0 release fixes:

368. Arm a MIDI track with a 1-bar count-in and press Record. On beat 2, choose
     another output device in Settings › Audio: the count-in carries on from
     the next beat and recording starts on the bar, with no doubled click.
369. Connect two interfaces with the same name, if you have them: Settings ›
     Audio lists "<name>" and "<name> (2)", and your choice survives a
     relaunch.
370. With a slow MIDI setup (or at first launch), open a MIDI track's input
     picker: the window never stalls. A source plugged in appears the next
     time the picker opens.
371. Arm a track while another document's engine winds down: the window stays
     responsive, and the input is heard within about half a second.
372. Open a plug-in with a read-only meter parameter, set its strip to Touch,
     play, and drag that slider: no automation track appears.
373. Write fader automation, play, and watch the mixer: the fader follows what
     you hear. Grab it: it starts from there. Stop: it shows the static
     value.
374. In the Mix view with no editor pane, press ⌥→: nothing moves, and the
     status line says why. Edit › Nudge is greyed out.
375. Rename a region in the inspector: its name shows at the region's top left
     in the arrangement. Narrow the region: the name truncates, then hides.
376. Click "→ Audio 1" on an audio track's header: pick another output. One
     Undo puts it back.
377. With a keyboard surface connected, colour a track: its LED takes the
     colour. "No colour" brings back the kind's colour.
378. Double-click the Built-in Synth slot on an instrument strip: the Built-in
     Synth window opens. Choose Bass, then Drums, playing a few notes after
     each: the sound changes, and Drums plays a kit. Undo brings back Bass.
379. On a track with an external destination, choose Edit Destination…: type a
     return latency, or press Measure with the synth's return input
     connected. The field shows the measured value, and one Undo puts the
     old one back.
380. Trim the start of an audio region in the middle of a waveform with "Snap
     audio edits to zero crossings" on (Settings › Editing): zoom in, and the
     edge sits on a zero crossing. Play: no click at either edge. With the
     setting off, the edge stays exactly where you dropped it, still without
     a click.
381. Give a region a 10 ms fade-in: it sounds exactly as before this build. A
     crossfaded start sounds as before too.
382. Choose the Console theme: the strip legends use the new face. Every other
     theme is unchanged.

Plan 8c, Co-Producer chores:

383. On a saved song, ask Claude to "export all tracks as a DAWproject". A
     folder "<song> — DAWproject — <date>" appears next to the song,
     holding "<song>.dawproject". Open that file in another music app: the
     tracks are there. Window › Song Notes shows the entry, with the file
     under "Files".
384. Ask Claude to "bounce to stems". A folder "<song> — Stems — <date>"
     holds one audio file per strip. Ask again: a second folder "… 2"
     appears, and the first is untouched.
385. Tell Claude to put exports in another folder, then ask for a mix. The
     mix goes there, and the next export goes there too, without asking.
386. Ask Claude for an AAF and for "a folder for another DAW": each lands in
     its own dated folder, and Claude reports what did not transfer.
387. Ask Claude to "quantize the bass to sixteenths". It first shows exactly
     which track and how many notes change. Say no: nothing changes. Ask
     again and say yes: the notes move, as one undo step "Co-Producer: …".
388. Ask Claude to transpose a track up two semitones, and to set the
     velocities of another to 100. Each asks first, and Undo takes each
     back.
389. Ask Claude to add markers "Verse" and "Chorus": they appear at once.
     Ask it to rename "Chorus" to "Hook": it asks first.
390. Ask Claude to bounce a track's stem onto a new track. The new track is
     named "… (Co-Producer)", has the badge, and one Undo removes it with
     the rest of the request.
391. In Claude's desktop app or another host that shows MCP Apps views, ask
     Claude to "show my tracks". A small list shows each track and strip,
     with Co-Producer's marked. Ask for a change to your work: a preview
     shows each item before you answer. After an export, a result view
     shows the files and "Show in Finder".
392. In a host without views, the same requests answer in plain text with
     the same lists.
393. Ask Claude to export into the song's own package, or over an existing
     file: it is refused, and nothing is written.
394. In Claude's desktop app, ask for a change to your work, "show my
     tracks", and an export. The change preview, the track list and the
     export result views each draw, and follow the app's light and dark
     mode (switch it and ask again). In the export result, "Show in
     Finder" opens the export folder.

Plan 8d, Co-Producer mixer and plug-ins:

395. Ask Claude which plug-ins it can use. It lists your installed
     instruments and effects and the built-in Multi-Q and Built-in Synth.
     Turn a plug-in off in the Plugin Manager and ask again: it is gone.
396. Ask Claude to "set up a drum bus". A bus "Drums (Co-Producer)"
     appears with the badge. Claude then shows exactly which of your
     tracks' strips will go to it, and waits. Say no: your strips stay
     where they were, and the bus stays. Ask again and say yes: they go to
     the bus, as one undo step "Co-Producer: …".
397. Ask Claude to put an EQ or compressor on its own bus: it happens
     without a question. Ask it to put one on your vocal track: it asks
     first.
398. Ask Claude to add a reverb send from your snare to a new reverb bus.
     It asks first, and shows the send's level and whether it is
     pre-fader.
399. Ask Claude to turn your bass down 3 dB and pan it a little left. It
     shows "volume … → …" and "pan …", and asks.
400. Open the plug-in window of an insert Co-Producer added to your track,
     and ask Claude to change one of its settings. It asks first, because
     the track is yours. The control moves when you say yes, and Undo puts
     it back.
401. Ask Claude to remove its own bus while your tracks feed it. It asks,
     and lists your strips that go back to the master.
402. Ask Claude for a new instrument track with a named installed
     instrument. It appears named "… (Co-Producer)", playing that
     instrument.
403. Ask Claude to load a plug-in you turned off, or an instrument as an
     effect: it says why not, and nothing changes.
404. In Claude's desktop app or another host that shows MCP Apps views,
     ask Claude to "show the mixer". A view shows each strip's volume,
     pan, routing, EQ, inserts and sends, with Co-Producer's strips
     marked. In a host without views, the same answer comes as text.
405. Make Multi-Q the bus EQ through Claude, change the audio sample rate,
     and play: the EQ still shapes the sound, as it does when you load it
     yourself.
406. Ask Claude to solo one of its own tracks, or to mute and solo any
     track. Every solo change asks first, and says "other tracks are
     silent". Say no: nothing is soloed, and your tracks still play.
407. Ask Claude to send one of its own tracks into a bus of yours. It asks
     first, because it changes what your bus plays. Say no: the track
     stays where it was.

Plan 8e, Co-Producer creative help and starter projects:

408. Ask Claude to "set up a new template project in a sort of 80s synthwave
     style". A new untitled song opens with a tempo, meter, section
     markers, instrument tracks for drums, bass, pad, lead and arpeggio,
     and reverb and delay buses, all with the Co-Producer badge. No track
     holds any notes.
409. Look at which instruments and effects it chose: they are plug-ins you
     have installed. Claude tells you which roles fell back to the
     Built-in Synth or Multi-Q, and that tracks on the Built-in Synth
     share one sound for now.
410. Turn off every instrument in the Plugin Manager and ask for another
     starter project: it still opens, on the Built-in Synth, and says so.
411. Undo once in the new song: it goes back to an empty new song.
412. Ask Claude to "help me figure out how to mix my drums". It makes a drum
     bus, shows exactly which of your drum tracks' strips will go to it,
     and waits for your yes. It talks about levels from the faders, and
     asks you to play and read the meters.
413. Ask for a shared reverb, then for parallel compression on the drums,
     then for a delay into the reverb. Each new bus appears without a
     question. Sends from your tracks are listed first and wait for your
     yes.
414. Ask Claude to fade out the song's last four bars. In a host that shows
     views, a curve appears first. It asks before writing on your master
     or track strips, and the fade plays as real automation points you can
     edit.
415. Ask Claude for a filter sweep on a filter plug-in Co-Producer added to
     one of your tracks. It asks first, because the track is yours.
416. Ask Claude to turn the held chords on your piano track into an
     arpeggio. Claude reads your piano's notes and describes an arpeggio
     idea in the chat. No track is added, and no track's notes change, the
     piano's included.
417. In a host that offers prompts, open the prompt list: the recipes are
     there, and the starter project prompt takes a style.
418. In a host without MCP Apps views, ask for the automation curve: the same
     answer comes as text.
419. Add an audio track, then another. Each has its own mixer channel in
     the Mix view. Delete one of them and its channel goes with it; one
     Undo brings the track and its channel back together.
420. Ask Claude to mute, pull to silence, send elsewhere or remove a bus it
     made, while your tracks feed that bus. It asks first and names the
     tracks that go silent or move. Say no: the bus stays as it was.

Plan 8f, Co-Producer time tracking and coaching:

421. Open Settings > Co-Producer on a fresh install: "Count where my time
     goes" is off, and the overview reads "No time records.". No `Metrics`
     folder is in VizDAW's support folder.
422. Turn counting on with Co-Producer itself off. Work in a piano roll with
     the pencil for a few minutes, then in the mixer. The overview line
     shows one song and some minutes.
423. Look at `~/Library/Application Support/VizDAW/Metrics/time.json` in
     Terminal (`ls -l`): it is readable and writable by you alone, and the
     folder is yours alone. The file holds the song's name, dates, minutes
     and VizDAW's own command names, and nothing about your notes, your
     track names or other files.
424. Leave VizDAW untouched for five minutes without playing: the overview
     total does not grow.
425. Undo quickly six times, rename tracks one after another a dozen times,
     and leave a menu open for ten seconds before choosing something.
426. Turn Co-Producer on and ask Claude "where does my time go?". Claude
     tells you the time per category for this song and all songs, and names
     the undo bursts, the repeated renames and the long menu hunt. It
     suggests at most three chores it could take over and starts none until
     you pick one.
427. Work on for a while without asking. Claude never mentions your time
     unless you ask again.
428. Ask "what could you help with this week?": the answer covers only the
     last seven days.
429. Turn Co-Producer off and ask again: Claude says Co-Producer is off in
     Settings and cannot read anything.
430. Click Delete All Time Records...: it asks first. Cancel keeps
     everything. Delete removes the `Metrics` folder, and the overview
     reads "No time records.".
431. Turn counting off, work for a few minutes, and check that no `Metrics`
     folder appears.
432. In a host that offers prompts, the coaching prompt is in the list
     beside the other recipes.

26.0.0 release gate, unsaved changes:

433. Make a new untitled song and add a track. The close button shows the
     edited dot within a second. Press ⌘W: a sheet asks "Do you want to
     save the changes you made to “Untitled”?" with "Your changes will be
     lost if you don't save them.", and Save (Return), Don't Save (⌘D) and
     Cancel (Escape). Click Save: the Save panel opens. Cancel it: the
     window stays open with the track. Undo back to the start: the dot goes
     and ⌘W closes without asking.
434. Open a saved song, move a region, and click the red close button.
     Click Don't Save: the window closes, and reopening the song shows the
     region where it was. Repeat with Save: it closes, and reopening shows
     the move. File › Close and Window › Close ask the same way; Cancel
     keeps the window open.
435. Edit two songs and press ⌘Q. An alert reads "You have 2 VizDAW
     documents with unsaved changes. Do you want to review these changes
     before quitting?" with Review Changes…, Discard Changes and Cancel.
     Click Review Changes…: the first song comes to the front with its
     sheet. Click Don't Save (it closes), then Cancel at the second: VizDAW
     keeps running with the second song open and still edited. ⌘Q again
     with one edited song shows only that song's sheet; Save or Don't Save
     quits.
436. With an edited song, close it with `vizctl run file.close`, then
     edit another and `vizctl quit`: neither asks.
437. Edit a song, press ⌘W, and while its sheet shows press ⌘Q: VizDAW
     brings that window to the front and does not quit. Click Don't Save:
     the window closes and VizDAW keeps running normally (menus work; ⌘Q
     then quits). It is never stuck. In a saved song, press ⌘S while
     recording, move a fader, then press ⌘W: the sheet reads "Recording is
     still going. The take and your changes will be saved when it stops."
     and offers only Save and Cancel.
438. Edit song A, click song B's window, then click A's red close button
     without clicking into A first: it still asks.

**Owner check (manual, only the owner can do):**
- after step 315, open a DAWproject exported from VizDAW in another DAW on
  this Mac: the track's Multi-Q loads there with the same curve;
- check the About or licence wording against D1.

### Fader groups, VCAs and the transport bar (plan groups-vcas-transport)

439. Group three strips; drag one: all move by the same dB, and ⌘Z undoes
     "Move Group ‹name›" in one step.
440. ⌥-drag a grouped fader: it moves alone.
441. Push a group up until a member hits +12: the whole move stops; drag
     back: the balance returns.
442. Mute and solo one member: the others follow while the group's mute and
     solo switches are on; turn a switch off and they don't.
443. Make a VCA from two strips and pull it to −6: the faders don't move,
     each strip shows "VCA −6.0", and the sound drops.
444. Mute and solo the VCA: the members' own buttons stay off and their
     "VCA" mark lights.
445. Automate the VCA in Touch, then play it back in Read: its fader follows
     the recorded move.
446. Delete a member's track, then undo: the membership returns.
447. Export a DAWproject with a VCA and a group: the report lists "VCA
     assignments" and "Fader groups" as left out. Import it back: the VCA comes
     back with its level, mute and solo but no members, and the report says
     so.
448. Customize the transport bar: drag items in, out and along; add a
     Command button for Mixer and click it: a mixer window opens. Reset to
     Default: the bar returns to the standard layout.
449. Add a Command button for Bounce…: clicking it opens the Bounce sheet,
     and nothing is bounced until you confirm there.
450. Narrow the mixer window to its smallest: the bar stays one row, and »
     lists the rest.
451. Quit and reopen: the bar is the same in both windows.
452. Turn Click on and play: a click on every beat, the downbeat higher and
     louder, through a tempo change and a meter change.
453. Set Click to Record Only: silent while playing, clicking while
     recording; set its level to −24 dB and hear it drop.
454. Bounce the song with Click on: the file has no clicks. Save, close and
     reopen: the click settings are kept.
455. Take Punch fields off the bar (or narrow the window) and press P: »
     opens with Punch In ready; Return commits; a click outside cancels.
456. The mixer window at 1600 pt shows no ».

### Small fixes on `next` (after the beta)

These apply to a build from `next`, not the beta test build.

457. Give a VCA moves on its own track, export a DAWproject and import it
     back as a new project: there is no extra instrument track, and the VCA
     plays its moves. (To make the moves: set the VCA to Touch, play, and
     move its level.)
458. A VCA named "VCA 1" reads "VCA 1 Fader" in the track list; with
     VoiceOver on, its fader says "Fader of VCA 1". A VCA named "Strings"
     reads "VCA Strings Fader".
459. Open a plug-in window for an Audio Unit that has a read-only
     parameter (a meter, say): its slider is greyed out and does not move.
460. Edit an external destination: change its name, port and channel, then
     press ⌘Z once: all three go back together.
461. Drag a trim in the audio editor quickly: the edge snaps to a zero
     crossing and the drag does not stutter.
462. Record into a saved song and press ⌘W: it asks whether to save. Choose
     Don't Save: the window closes and the file on disk is as it was.
463. Open a saved song with no edits and start recording: the window shows
     its edited dot while it records.
464. Open two songs and press Save in one while it is recording, then press
     ⌘Q and choose Discard Changes: the alert says that song will still be
     saved when its recording ends, and it is.
