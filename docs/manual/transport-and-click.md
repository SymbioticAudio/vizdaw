---
title: Transport and Click
topic: transport-and-click
commands: [transport.play_stop, transport.stop, transport.play, transport.play_selection, transport.play_from_selection, transport.play_from_edit_in, transport.scrub, transport.return_to_start, transport.rewind, transport.fast_forward, transport.loop, transport.set_loop_range, transport.clear_loop_range, transport.loop_to_selection, transport.go_position, transport.go_edit_in, transport.click, transport.set_click_level, transport.set_click_mode, transport.set_click, locator.go_0, locator.go_1, locator.go_2, locator.go_3, locator.go_4, locator.go_5, locator.go_6, locator.go_7, locator.go_8, locator.go_9, locator.set_0, locator.set_1, locator.set_2, locator.set_3, locator.set_4, locator.set_5, locator.set_6, locator.set_7, locator.set_8, locator.set_9, locator.clear_0, locator.clear_1, locator.clear_2, locator.clear_3, locator.clear_4, locator.clear_5, locator.clear_6, locator.clear_7, locator.clear_8, locator.clear_9, locator.set, locator.clear, ui.customize_transport, ui.set_transport_bar, ui.reset_transport_bar]
---

# Transport and Click

## Play and stop

[[cmd:transport.play_stop]] starts playback from the playhead, or stops it where it is.
[[cmd:transport.stop]] stops and returns the playhead to where playback started, so you can hear the same passage again. [[cmd:transport.play]] only starts playback; it is what a control surface's Play button runs.

## Play part of the song

- [[cmd:transport.play_selection]] plays the selected events from their start to their end, then stops.
- [[cmd:transport.play_from_selection]] plays from the start of the selected events and keeps going.
- [[cmd:transport.play_from_edit_in]] plays from the Edit In point, the start of the time selection.

## Move the playhead

- [[cmd:transport.return_to_start]] moves the playhead to the start of the song.
- [[cmd:transport.rewind]] and [[cmd:transport.fast_forward]] step back or forward one bar. Hold the key, or the button on the bar, to wind continuously.
- Click the ruler in the arrangement or an editor to move the playhead there.
- Markers and locators are below and in [Markers and Tempo](markers-and-tempo.md).

[[cmd:transport.scrub]] is listed for a scrub function that is not available yet; it does nothing in this version.

## Loop

[[cmd:transport.loop]] turns looping on or off. Playback repeats the loop range until you stop.
- [[cmd:transport.loop_to_selection]] sets the loop range to the time selection and turns Loop on.
- [[cmd:transport.clear_loop_range]] removes the loop range.
- [[cmd:transport.set_loop_range]] sets the range by command, from a start and an end.

Each sequence has its own loop range. With Loop on while recording, each pass becomes a take; see [Recording](recording.md).

## The transport bar

The bar across the top of the song window holds, from left to right by default:
- **The cluster:** Return to Start, Rewind, Fast Forward, Play/Stop and Record.
- **Loop**, and the **Click** button with its Level and Mode menu.
- **Readouts:** Bar, Time, Tempo and Sig (the meter). Double-click Tempo or Sig to type a new tempo or meter at the playhead. **Tap**, beside Tempo, sets the tempo from your taps; see [Markers and Tempo](markers-and-tempo.md).
- **Fields:** Position, Edit In and Out, Loop Start and End, and Punch In and Out.
- **Record items:** Replace/Overdub, Count-in, the Record Options chevron, and the Step Entry summary.
- **DSP Load**, **Audio Device**, and **Faults**, which appears when there are problems or messages to read.
- **Main View** and the three pane buttons.

When the window is too narrow, items fold into the **»** menu at the end, last first.

## Type in the fields

Click a field to edit it; all its text is selected. Type a position and press Return. Tab moves to the next field. Escape puts the old value back.
- [[cmd:transport.go_position]] puts the cursor in the Position field.
- [[cmd:transport.go_edit_in]] puts it in the Edit In field. Edit In and Out are the time selection.
- The Punch fields are in [Recording](recording.md).

While a field is being edited, single keys such as Space type into it instead of running the transport.

## The click

[[cmd:transport.click]] turns the metronome click on or off.
The Click button's menu sets its **Level** and **Mode**: Play and Record clicks on every beat while playing; Record Only clicks only while recording, pre-roll included. [[cmd:transport.set_click_level]], [[cmd:transport.set_click_mode]] and [[cmd:transport.set_click]] set these by command. The click settings are saved with the song.

## Locators

Locators are ten numbered positions, 0 to 9, that you can jump to with one key.
- [[cmd:locator.set_1]] (and the other Set Locator commands, 0 to 9) stores the playhead's position in that locator.
- [[cmd:locator.go_1]] (and the other Go to Locator commands) moves the playhead there.
- [[cmd:locator.clear_1]] (and the other Clear Locator commands) empties it.

All thirty commands are listed in Settings ▸ Keys under Locators: [[cmd:locator.go_0]], [[cmd:locator.go_2]], [[cmd:locator.go_3]], [[cmd:locator.go_4]], [[cmd:locator.go_5]], [[cmd:locator.go_6]], [[cmd:locator.go_7]], [[cmd:locator.go_8]], [[cmd:locator.go_9]]; [[cmd:locator.set_0]], [[cmd:locator.set_2]], [[cmd:locator.set_3]], [[cmd:locator.set_4]], [[cmd:locator.set_5]], [[cmd:locator.set_6]], [[cmd:locator.set_7]], [[cmd:locator.set_8]], [[cmd:locator.set_9]]; [[cmd:locator.clear_0]], [[cmd:locator.clear_2]], [[cmd:locator.clear_3]], [[cmd:locator.clear_4]], [[cmd:locator.clear_5]], [[cmd:locator.clear_6]], [[cmd:locator.clear_7]], [[cmd:locator.clear_8]], [[cmd:locator.clear_9]].
Set locators show in the right pane's Markers view. [[cmd:locator.set]] and [[cmd:locator.clear]] set or clear a locator by number, for Co-Producer and scripts. During step entry the number row chooses note values unless you reserve it for locators in Settings ▸ Keys.

## Customize the transport bar

[[cmd:ui.customize_transport]] opens a sheet where you arrange the bar.
Drag items onto the bar, along it, or back to the palette to remove them. Double-click a palette item, or select it and choose **Add to Bar**, to add it. A selected item has Move Left, Move Right and Remove; a readout can be made larger or smaller. You can add **command buttons**: each runs any command you choose, with a label of your own. **Reset to Default** changes only the draft; **Done** saves it and **Cancel** throws it away.
The bar's layout belongs to this computer, not to a song, and every window uses it.

[[cmd:ui.set_transport_bar]] sets the bar's items by command, and [[cmd:ui.reset_transport_bar]] puts the default bar back.
