---
title: Looper
topic: looper
commands: [looper.loop_1, looper.loop_2, looper.stop, looper.clear, looper.clear_all, looper.undo_layer, looper.redo_layer, looper.reverse, looper.half, looper.to_track, looper.set_length, looper.set_level, looper.set_option, looper.set_output, looper.next_output, mixer.add_insert]
---

# Looper

## What it is for

The Looper records what you play and repeats it at once, so you can build a part live, layer on layer. It has two loops, each with a length of its own, and adds them to the sound that passes through, or sends each one to [an output of its own](looper.md#an-output-for-each-loop). Every layer is kept in the song, and a finished loop can go onto the timeline.
It is an effect on a strip: put it on the strip of the microphone, guitar or instrument you want to loop. See [Built-in Effects](built-in-effects.md#add-one).

## Your first loop

1. Click **+** in the strip's inserts and pick **Looper** in the **Built-in** folder. Its panel opens.
2. Click the ring of **Loop 1** and play. The card says "Waiting" until the beat, then "Recording".
3. Click the ring again where the phrase should start over. The loop plays, on the beat.
4. Click once more to add a layer over it, and again to keep the layer. **Stop** ends it.

[[cmd:looper.loop_1]] and [[cmd:looper.loop_2]] are the two rings, and [[cmd:looper.stop]] is **Stop**.

If the panel says "Not hearing the input", the track's input does not reach the strip. On an audio track, choose **Listen** beside it.

## What a press does

| The loop is | A press |
|---|---|
| Empty | Records. |
| Waiting | Cancels the recording before it starts. |
| Recording | Ends the recording and plays it. |
| Playing | Starts a new layer (overdub). |
| Overdubbing | Keeps the layer and plays on. |
| Stopped | Plays from the top: on the nearest beat, or at once if the loop is Free or nothing else is playing. |

- While a recording runs on to its bar or beat ("Finishing"), a press does nothing. A press on a loop that is running out after **Stop** makes it play on.
- An overdub over several rounds makes one layer per round. A silent round makes none.
- Pressing one loop while the other records ends that recording and keeps it. The loop plays on, but not with **Take Turns**. A loop that is only waiting is cancelled.
- **Stop** while recording keeps the loop without playing it. While overdubbing it drops the round you are in, and keeps the rounds before.
- **Now**, **Loop End** and **Fade** choose when a stopped loop falls silent: at once, at its end, or faded out over the rest of it. A second press of **Stop** is always at once.
- Hold **Stop** for one second to clear both loops. **Clear** on a card clears that loop. Edit ▸ Undo brings them back. [[cmd:looper.clear]] and [[cmd:looper.clear_all]] do the same by command.
- **Together** plays both loops. With **Take Turns**, starting one stops the other.
- Two presses of one button within 40 ms count as one, for switches that bounce. A press within 150 ms after a recording has ended by itself is taken as that same end.

## Lengths and uneven loops

Each card has a length: **Bars**, **Beats** or **Free**, with **−** and **+** for a number.
- On **Auto**, the closing press is rounded to the nearest whole bar or beat. Press a little early and it records on to the end; press a little late and the extra is cut off.
- With a number set, up to 32, the recording ends by itself. A press before that ends it at the nearest bar or beat.
- **Free** keeps the exact time between your two presses, and does not follow the beat.

A Bars or Beats loop starts on the nearest beat while the song or the other loop plays, and else at once. The length is fixed once the loop is recorded; clear it to choose again. [[cmd:looper.set_length]] sets the length by command.

The two loops need not be equally long. Set Loop 1 to 4 beats and Loop 2 to 6: they share one beat and drift against each other. After 12 beats, three rounds of the 4 and two of the 6, both start together again. In 4/4 the panel says "Meet every 3 bars". With a Free loop it says "Free: not in step".

## Layers, Reverse, Half and level

- **Undo** and **Redo** on a card take away and bring back its layers, the newest first. The first layer stays; clear the loop to remove it. [[cmd:looper.undo_layer]] and [[cmd:looper.redo_layer]] do the same.
- **Reverse** plays the loop backwards. [[cmd:looper.reverse]] switches it.
- **Half** plays it an octave lower and twice as long. [[cmd:looper.half]] switches it. A layer you add at half speed sounds as you played it, and doubles in speed when you turn Half off.
- The level turns one loop up or down. [[cmd:looper.set_level]] sets it by command.

Recording a loop, keeping an overdub, taking a layer away, clearing and **To Track** are each one step of Edit ▸ Undo. So are changes to Reverse, Half, the level, the output, the length and the options. Starting and stopping are not.

## An output for each loop

**Output** at the foot of a card says where the loop goes. Click it for the menu:
- **This channel**, as it is at first: the loop plays on through the rest of the channel, with your live sound.
- **Master**, or any bus. A bus that feeds this channel is grey, because the sound would go round in a circle.
- **New Bus** makes a bus and sends the loop there. One Undo takes back both.

This way a loop can have effects of its own: put them on the bus. [[cmd:looper.set_output]] sets the output by command. [[cmd:looper.next_output]] steps through the outputs in the order of the menu, for a key or a pedal, and the status line names the new one.

A loop that you send elsewhere leaves the channel at the Looper:
- It skips the effects after the Looper, and the channel's fader, pan and sends. Your live playing stays on the channel.
- The loop's level is its fader into the bus. It arrives there as from a channel with its fader at 0 dB and its pan in the centre.
- The channel's fader does not move it. The channel's **Mute** silences it, as it does a send. To silence only your live sound, pull the fader down.
- **Solo** on the channel lets you hear its loops through the bus. Solo on the bus lets you hear the loops, and the channels that feed the bus.

Clearing a loop keeps its output, and both loops stay in step wherever they go. If you delete the bus, its loops go back to **This channel**, and the status line says so. The same happens if you move the Looper to a channel that the bus feeds. Undo brings the output back.
On Master there is only **This channel**.

A change while the loop plays makes it dip for a moment, about 10 to 30 ms (longer with a very large audio buffer), and it stays in time. If the song has plug-ins that add delay, the whole mix can have a short gap, as with any change of routing. With such a plug-in on the bus, you may also hear your live input on this channel a little later.

## With Song

With **With Song** on, as it is at first, the song's Play and Stop work the loops too.
- **Play** starts every loop that is on, from the bar line at or before the playhead, with the two loops placed against each other as before.
- The song's **Stop** silences the loops but leaves them on; their cards say "Starts with song". The Looper's own **Stop** turns them off.
- Stopping the song while a loop records keeps the loop. While you overdub, it keeps what you played in that round.

A loop that plays runs on by itself: the song looping a section or jumping does not start it over, so uneven loops keep their drift.
Loops belong to the sequence they were made in, and only that sequence's Play starts them.
With **With Song** off, only the Looper's own buttons start and stop the loops. [[cmd:looper.set_option]] sets With Song, Take Turns and when a stopped loop falls silent.

## Pedals and keys

One switch is enough: put it on **Loop 1**, and it records, closes, overdubs and restarts. A second one on **Stop** makes a full pedal.
In Settings ▸ Keys, find the command, choose **Learn MIDI** and press the pedal, or give it a key. See [MIDI learn](midi-devices.md#midi-learn).
- A pedal or key works the Looper you used last, or the only one in the song. With several and none used yet, it asks you to choose one first.
- The card with the frame is the loop that a pedal's Clear, Undo, Reverse, Half, Next Loop Output and To Track act on. It is the loop you pressed last.
- Holding a pedal on Stop does not clear. Give [[cmd:looper.clear]] a switch of its own.
- A press counts from the moment you made it, so the loop's length does not depend on how busy the computer is. On Linux, a mouse click counts from when it reaches VizDAW, which can be a little later while the computer is busy.

## To Track

**To Track** puts the loop on a new audio track, at the playhead on the nearest beat. A Free loop goes exactly at the playhead. Near the end of the song the new region ends where the song ended, if a longer song would change what other tracks or loops play; the status line says so. [[cmd:looper.to_track]] does the same by command.
- With the song's loop on, it fills the loop range with copies and cuts the last one to fit.
- With more than one layer, choose **Mixed** or **One Track per Layer**.
- The loop's level, Half and Reverse are in the new audio.
- The new track takes the strip's fader and pan. It does not take sends, VCA, solo or automation, so under a VCA or a soloed strip it can be louder or softer than the loop was. Effects after the Looper are not taken either, and the status line says so. On the master, the new track plays through them anyway, and through the master's fader and pan.
- A loop with an output of its own takes that output to the new track, with the fader at 0 dB and the pan in the centre. It sounds the same there, and misses no effects, because it skipped those after the Looper anyway.
- The loop plays until the track is there. Then it stops, and is kept. One Undo takes the track away; it does not start the loop again.

While you record, the new track waits until the recording ends. So does other finished work that changes the song, such as an import or a bounce added to the project.

## Bounces and other programs

A bounce plays the loops that Play would start: those that are on, with **With Song** on, in their own sequence. Stems have them too: a loop is in the stem of its channel, or of the bus you sent it to. A loop you sent to **Master** is in no channel's stem, but the bounce of the whole song has it. If you make stems of a channel and a loop of its Looper is in none of them, the bounce says so: choose the loop's bus too, or use **To Track** first. It always names a loop you sent to **Master**. Other loops of channels you did not choose are not named.
- A Looper with **With Song** off is left out, and the bounce says so.
- With **Take Turns** and both loops on, the bounce plays Loop 1.
- Loops are silent in the pickup and start at bar 1. A bounce that starts inside a loop fades it in over 5 ms.
- DAWproject, AAF and MIDI files leave the Looper out. Use **To Track** first.

## Timing

VizDAW is heard a little after it plays, and an input arrives a little after you play. The Looper moves what it records by both, so a loop lies where you heard it.
- Notes played live on a keyboard can land up to one audio buffer late, as you hear them.
- On a bus that mixes live and played-back sound, only the live sound is on the beat. The panel says "Put the looper on the input's own strip". A loop that you send into such a bus is played-back sound there. With two live inputs whose plug-ins delay them differently, only one fits.
- An armed or monitored track counts as live. If it is playing its own regions instead, the loop is about 10 to 20 ms early.
- An input that is muted or behind a closed fader when you press does not count. Bring it up before you record.
- With the length on Auto or Free, and plug-ins that add delay elsewhere in the song, the first sound after the closing press can lose its start the first time round. Setting a length avoids this.
- Adding or removing such a plug-in while a loop records shifts what follows in that loop. So can a new output whose bus has one.

## Things to know

- A loop keeps the speed it was recorded at. At another tempo the card says "Recorded at 120", for example, and the panel says "Not in step".
- After a song opens, its loops need a moment to load. The card says "Loading", and a press is refused until they are ready. While the song's plug-ins are still loading, a press that would start a loop is refused too, and says so.
- A Looper holds 10 minutes of stereo sound, over both loops and all their layers, and 128 layers per loop. When it is full, the recording ends as if you had pressed, and the card says "Full". Ten minutes take about 230 MB of the computer's memory at 48 kHz, and about twice that after the sample rate has changed. Each Looper has its own, so ten full ones need more than 2 GB.
- A recording ends, and is kept, when audio starts again: when the audio device or its sample rate changes, or when another song plays. Changing the buffer size can end it too, if the audio stops for more than a second. So does removing the Looper or bypassing it for more than a second. Loop presses still waiting for their beat are then dropped.
- Moving the Looper, or adding, moving or removing other plug-ins, does not end a recording.
- When another song has played in between, the loops are stopped, and a press plays them from the top.
- "Not saved" on a card means that the loop's file could not be written, and the panel says why. "Missing audio" means that a file is gone.
- While a loop records or overdubs, autosave waits for up to 10 minutes, and runs once the loop is in the song. **Save** does not wait. If a press comes while a long Save runs, the press can be late: save before or after a **Free** loop, not during it.
- The Looper has no presets, no parameter list and nothing to automate.

## Not in this version

MIDI loops, more than two loops, effects on a loop's card (send the loop to a bus for that), layers that fade with age, speeds other than half, multiply and divide, automating the buttons, following a tempo change, and holding a pedal to clear.

## Latency

None.

## Co-Producer

Co-Producer adds the Looper as `builtin:looper` with [[cmd:mixer.add_insert]]. It can set lengths, levels, outputs and options, and send a loop to a track. It asks you before it presses a loop button, clears a loop, or changes layers you recorded. It also asks before it changes a Looper of yours, or sends a loop to a bus of yours or away from it. An app you [always allow](co-producer.md#always-allow-an-app) does these without a question.
