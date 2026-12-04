# Slice s88: the S-Series MK3 keyboard fixes and the loop range (design)

Owner decisions of 2026-12-03, the owner's first hardware report (a build of
about 3163a1ea), and the code diagnosis of that report. The diagnosis cites
each finding by file and line. This design does not repeat that evidence.

## Intent

The owner's first session with the S-Series MK3 keyboard on hardware went
badly:

- the knobs moved only the selected track's volume;
- the keyboard ignored VizDAW's mixer view;
- choosing the keyboard's Main port silenced all MIDI;
- Loop played one bar more than expected, and its length could not be set.

The owner approved this design on 2026-12-03 and answered its questions.
Their answers are marked "(owner)" below.

The same day, the owner's hands-on session with build ac33ca57 found that
tempo and meter changes could not be found. The List offered them only on
a whole sequence, and ⌘2 kept the open detail's track. The owner's ruling:
"it should be visible at all times". This design adds it (see "Tempo and
meter" below). The slice also carries one CI fix: the Mac runner's
test-plugin bundle flake.

This slice fixes what the code reading confirmed. It builds the two
features the owner chose: the keyboard follows VizDAW's mixer, and a loop
range set with locators on the ruler. The parts that only hardware can
settle wait for one owner capture and are built after it, not guessed.

## What the owner will see

1. **Settings › Surfaces** offers only the keyboard's "DAW" port for the
   keyboard type. Typing the Main port, or adding it over the channel, is
   refused, and the refusal says to use the "DAW" port. If a saved setup
   already uses the Main port, that surface loads but is not driven (owner):
   its port is left to the tracks, so the keys play at once. Its row reads
   "Not driven", with a line saying to remove it and add it again with the
   "DAW" port.
2. **Selecting a track in the arrangement** selects its mixer strip for the
   keyboard. Its plug-in pages and the 4-D encoder then act on that track.
3. **While VizDAW shows its mixer** (the Mixer window, the Mix view or the
   bottom pane), the keyboard's bank of 8 starts at the mixer's first strip
   shown, and it moves when the mixer scrolls. The keyboard's selected strip
   is the mixer's. Following works both ways (owner): the keyboard's Bank
   buttons scroll that mixer by 8 strips, and its Track buttons scroll it by
   one strip when the selection leaves the 8 shown, and they select the
   strip in the mixer.
4. **Pressing the keyboard's Mixer or Plug-in button** resends everything
   the keyboard shows, even when VizDAW thought it was in that mode
   already.
5. **The ruler shows a loop brace.** Dragging the brace's ends or the whole
   brace changes the loop. A drag in the ruler's lower band where there is
   no brace draws a new one. The transport bar has Loop Start and Loop End
   fields. Transport › Set Loop to Selection and Clear Loop Range work, and
   each change is one undo step. The range is saved with the song. Drawing
   a new brace, and Set Loop to Selection, also turn Loop on (owner).
   Moving a brace, typing in the fields, and the channel and assistant
   commands leave Loop as it is.
6. **With no range set,** Loop plays bar 1 to the song's end, as today.
   While Loop is on, the brace shows that default range dimmed.
7. **The List's Insert ▾ always offers Tempo, Meter and Key, and Marker**
   (owner), on a single track's List too. Swift hid them there; this
   is a deliberate change from Swift. Inserting one from a single track's
   List puts it in the sequence, and the List switches to the whole
   sequence with the new row under its cursor.
8. **⌘2 (Editors › List) with no track selected shows the whole
   sequence,** even when a detail editor is already open on a track.
   Swift, and the port until now, kept the open editor's track.
9. **Transport › Insert Tempo Change and Insert Meter Change** insert at
   the playhead. A meter change goes on the next barline, as the List
   puts it. The arrangement ruler's right-click menu has both items. Each
   insert is one undo step. The List then shows the new row, so the BPM
   or meter can be typed at once. The Co-Producer (previewed, with the
   composer's yes) and `vizctl` can run both, giving the value
   themselves.

## Goals

- **Main port.** It can never be the keyboard surface's input or output.
  The core refuses it in `check_unit`, with a message that names the "DAW"
  port. The Add Surface pickers steer to the DAW port.
- **Arrangement selection.** A track selection in the arrangement reaches
  the surfaces, as a mixer-strip click does.
- **Mode reports.** Any mode report from the keyboard (`BF 05 00` or
  `BF 05 01`) brings a full resend.
- **Bank and selection.** The keyboard's bank and selection follow
  VizDAW's shown mixer (owner decision 2), and the keyboard's Bank and Track
  buttons scroll that mixer (owner).
- **Loop range** (owner decision 1):
  - locators on the ruler: both ends and the whole brace drag;
  - Start and End fields;
  - a command that sets the range from the time selection;
  - commands that the Co-Producer (previewed, with the composer's yes) and
    `vizctl` can call;
  - undo;
  - a file format version in which older songs load unchanged.
- **Plug-in mode.** One owner capture of the keyboard's bytes, and a task
  ready to change the mode handling once that capture is in.
- **Tempo and meter at all times** (owner, 2026-12-03): items 7 to 9
  above.
- **The Mac CI flake.** The test-plugin bundle installs from one read of
  its library, so a cargo run that re-creates the library meanwhile no
  longer fails a test.

## Non-goals

- **Guessing the Plug-in mode bytes.** No mode byte changes before the
  capture.
- **Sending a mode to the keyboard.** VizDAW does not switch the keyboard
  into its mixer screen. Owner decision 2 is about the bank and the
  selection.
- **Other surfaces.** MCU and HUI banks do not follow the mixer.
- **Other rulers.** The loop brace is not drawn in the Piano Roll, Drum
  Grid, Strip Chart or Audio Editor rulers.
- **The derived song length.** It still rounds up to the next barline. The
  set range is the fix the owner asked for.
- **The keyboard's Move Loop control** (`0x35`).
- **A heard log per surface** (plan kontrol-ui-takes Task 2). The capture
  uses a MIDI monitor app instead.
- **⌘1, ⌘3 and ⌘4 with no track selected.** They keep today's target
  rule. Only ⌘2 changes.
- **Editing tempo and meter on the ruler** (dragging or typing there).
  The ruler's menu inserts a change, and the List edits it.
- **The other CI flakes** (the scan test's timeouts) and the app job's
  extra test-plugins builds. These go to backlog rows.

## Constraints

- No vendor, DAW or plug-in brand names in repo or UI text. Say "the
  S-Series MK3 keyboard", or the surface type's existing name, Kontrol MK3.
  The UI says "track". Colours come from theme tokens.
- The Swift app is retired. It had no loop range, so the range has no
  Swift behaviour to match. The List's Insert rule and ⌘2's target are
  deliberate changes from Swift (owner, 2026-12-03). The code comments
  and the parity checklist say so.
- Everything works on Linux, under X11 and XWayland. The keyboard itself
  needs live MIDI, which comes with host track H3.
- Review loops fix only crashes, data loss and wrong overwrites or results.
  The rest goes to the backlog.

## Approach, as decided

**The keyboard.**

- *Main port.* A helper beside `is_daw_port` in `core-surface` recognises
  the keyboard's other ports: their words include `KONTROL` and `MK3` but
  not `DAW`.
  - `check_unit` refuses such a port for a Kontrol MK3.
  - A loaded `surfaces.json` does not run that refusal. The unit loads
    disabled (owner):
    - its input is left out of the claims, so the Main port's notes reach
      the tracks;
    - it gets no hello, no feedback and no input;
    - `SurfaceRow.driven` is false, and Settings shows "Not driven";
    - `state` adds a computed problem line for it.
  - The owner's own file keeps loading and the surface stays removable from
    Settings. Nothing in the file is rewritten.
  - The pickers hide those ports for the keyboard type.
- *Arrangement selection.* When the arrangement's track selection changes,
  `DocumentModel` maps the selected tracks to their strips with the
  existing `StripFocus::strip_of` and calls `set_selected_strips`.
  - A selection with no strip (an external MIDI track) leaves the strip
    selection alone.
- *Mixer follow.*
  - Each shown mixer placement reports the first audio strip at least half
    in view, and only when that strip changes.
  - `DocumentModel` chooses one placement: the Mixer window, else the Mix
    view, else the bottom pane. It passes that strip to a new
    `Session::set_surface_mixer`.
  - The core sets every Kontrol bank's offset to that strip's display index,
    clamped so that 8 strips show. It does this only while the session
    holds the surfaces' focus, and again when the focus comes back.
  - While no mixer shows, the bank stays where it is, and the keyboard's
    buttons move it as today.
- *Two-way follow* (owner). While a mixer shows, its first visible strip
  is the one source of truth for where the bank starts.
  - A Bank or Track-navigation press on the keyboard moves the bank at
    once, clamped as before, so the keyboard answers without waiting. It
    also emits a surface event, `ScrollMixer { strip }`, for the strip that
    is now first.
  - The app scrolls the mixer that counts (the same order: the Window, the
    Mix view, then the pane) so that strip is first. The mixer clamps the
    scroll to its own room.
  - The mixer then reports its first visible strip, as for any scroll, and
    the core follows that report. If the mixer could not scroll that far,
    the bank moves to where the mixer really is.
  - There is no echo loop:
    - `set_surface_mixer` never emits `ScrollMixer`;
    - the core changes the bank only when the offset differs;
    - the app reports only when the first visible strip changes.
  - A press and a hand scroll in the same frame end in one report: the
    mixer's last position.
  - Track-button selection already reaches the mixer, through the relay's
    `Select`.
- *Mode reports.* `0x05` with 0 or 1 always calls `refresh()`. The mode and
  the page still change only on a difference.
- *Plug-in mode.* The owner captures what the keyboard sends, on both its
  DAW and Main ports, when Plug-in and Mixer are pressed, using the current
  build and a MIDI monitor app. A decision table in the plan maps each
  possible capture to one change. If the capture is not in when the rest is
  done, that task becomes a backlog row.

**The loop range.**

- *Model.*
  - `Sequence.loop_range: Option<LoopRange>`, with ticks `0 ≤ start < end`.
    Each sequence has its own range, because each sequence has its own
    timeline.
  - `SequenceCmd::SetLoopRange` is the one undo step for every change,
    named "Set Loop Range".
  - The field is absent from the file when there is no range.
  - Format version 13, with a no-op migration from 12: older songs load
    unchanged, and an older build refuses a newer song with its "newer
    format" message.
  - The change preview says "loop set to A to B" or "loop range removed".
- *Engine.*
  - The compiled schedule's loop range is the sequence's range, in frames,
    when one is set. Otherwise it is bar 1 to the length, as now. The
    engine's default-loop path then follows every edit and tempo change.
  - A Play that starts inside the active loop but past the song's end
    starts there, instead of jumping to bar 1.
- *Core-ffi.*
  - `SequenceEdit::SetLoopRange`.
  - `SequenceInfo.loop_range`.
  - `loop_range` in `state.get document`.
  - Edits refused while recording ("Stop recording to change the loop
    range.").
- *Commands.*
  - `transport.set_loop_range` (seq, start, end) and
    `transport.clear_loop_range` (seq) can be previewed by the Co-Producer,
    which must name `seq`.
  - `transport.loop_to_selection` is for the composer only.
  - The last two are Transport menu items, after Loop.
- *Loop on* (owner).
  - Loop's on/off is session state, not an undo step: the Loop button
    calls `set_loop` and nothing goes into History. That stays.
  - Drawing a new brace, and Set Loop to Selection, make the range edit
    (one undo step) and then turn Loop on if it is off. An undo restores
    the range and leaves Loop on, as an undo does today after the Loop
    button.
  - A refused edit turns nothing on.
  - Moving an end, moving the whole brace, the fields, and
    `transport.set_loop_range` and `transport.clear_loop_range` never
    change Loop's on/off.
- *Fields.* A new bar item, Loop Fields ("Loop Start" and "Loop End"), sits
  on the standard bar after the Edit fields. Typing one end with no range
  set starts from the default range.
- *Ruler.*
  - The arrangement ruler's lower band (y 14 to 22 of its 22 points) is
    the loop band. A click anywhere in the ruler still moves the playhead,
    and a drag above the band still selects a time range.
  - A drag in the band does one of four things: it moves the start or the
    end (within 4 points of one), moves the whole brace (inside it), or
    draws a new range (outside it). It snaps as the ruler's range drag
    does, and the release is one undo step.
  - The brace is filled with `accent.accent` while Loop is on, and drawn
    dimmed while Loop is off.

**Tempo and meter** (owner, 2026-12-03: "it should be visible at all
times").

- *The List.*
  - Insert ▾ lists every insertable kind on any target.
  - A tempo, meter or marker row inserted from a single track's List goes
    into the sequence, by the List's existing rules for the tick and the
    barline.
  - Once the edit succeeds, that List shows the whole sequence, with no
    track filter, and its cursor is on the new row.
  - A refused insert changes nothing.
- *⌘2.* While no track is selected, Editors › List shows the shown
  sequence whole, even over an open detail. In every other case it keeps
  today's rule.
- *Commands.* `transport.insert_tempo` (seq, tick, bpm) and
  `transport.insert_meter` (seq, tick, meter) are Transport menu items.
  - Every argument is optional for the menu and the channel. The defaults
    are the shown sequence, the playhead's tick, and the tempo or meter in
    force there.
  - They are core chores, like the marker commands, so the Co-Producer's
    preview and the run build the same command. The Co-Producer must name
    `seq` and `tick`.
  - A meter change goes on the barline at the tick or the next one, and
    keeps the key in force.
  - A point already at the tick changes only when a BPM is given. A meter
    entry already on that barline is refused, as the List refuses it.
  - Each insert is one undo step, "Insert Tempo Change" or "Insert Meter
    Change".
  - The change preview says "tempo change added at A: N BPM" or "meter
    change added at A: n/d".
- *Revealing the row.* When the value is left to type (the menu and the
  ruler give none), the pane's detail shows the List on the whole
  sequence, with its cursor on the new row.
- *Ruler menu.* A right press anywhere in the arrangement ruler opens a
  menu with both items. It inserts at the snapped tick under the press,
  the tick a click there would locate to.

**The Mac CI flake.** On macOS, a cargo build of test-plugins re-creates
the uplifted library even when it rebuilds nothing. The bundle installer
read that library twice outside its lock. It now reads it once, retrying
briefly while the file is missing, and writes the bundle's binary from
those bytes with mode 0755.

## Rulings (my calls; cost if wrong)

1. **One range per sequence, not per song.** Cost if wrong: the model
   field moves to the document settings, and the commands lose `seq`.
2. **Loop on (owner, 2026-12-03).** A new brace and Set Loop to Selection
   turn Loop on. Everything else leaves it.
3. **A saved Main-port keyboard (owner, 2026-12-03)** loads disabled:
   - it is not refused or kept aside;
   - it is not driven, and its port is not claimed.
4. **The bank follows only while a mixer shows. Hidden, it stays.** While a
   mixer shows, the follow works both ways (owner, 2026-12-03). Cost if
   wrong: a reset in `set_surface_mixer(None)`.
5. **The loop band is the ruler's lower 8 points,** so that the clicks and
   drags in the ruler's upper part behave as today. Cost if wrong: one
   constant.
6. **The Loop fields are on the standard bar.** A user's own saved bar
   gains them only through Customize. Cost if wrong: one line in
   `TransportLayout::standard`.
7. **Tempo and meter at all times (owner, 2026-12-03).** The List offers
   the map kinds on any target, and ⌘2 with no track selected shows the
   whole sequence.
8. **The List opens only when the value is left to type.** The menu and
   the ruler give no value, so the List shows the new row. The channel
   and the Co-Producer give one, so nothing opens. Cost if wrong: one
   condition in `insert_map_change`.
9. **The ruler menu inserts where it was opened, not at the playhead.**
   Cost if wrong: one argument in `ruler_menu_choose`.
10. **Only ⌘2 changes its target rule.** Cost if wrong: the same test in
    `show_detail` for the other kinds.

## Left to the builder

- How the brace draws its ends and its label.
- How the mixer view's report gets from render to the model (directly or
  deferred). It must happen only when the reported strip changes.
- Error text not fixed above. It must follow the existing status-line
  style.
