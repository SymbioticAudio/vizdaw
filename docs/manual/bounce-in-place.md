---
title: Bounce in Place
topic: bounce-in-place
commands: [track.bounce_in_place, region.bounce_in_place]
---

# Bounce in Place

## What it does

Bounce in Place turns a track, or some of its regions, into audio on a new track. The song sounds the same afterwards, and the original stays in the song, muted, so you can always go back.
Use it to fix a sound you are happy with, to edit an instrument's part as audio, or to hand a part to someone who does not have the plug-in.

## Bounce a track

Select one or more tracks and choose [[cmd:track.bounce_in_place]] in the **Track** menu, or right-click a track header and choose **Bounce in Place**. The header's item bounces that track, or all selected tracks if it is one of them.
- The **Bouncing … in place…** line shows how far it is, with a **Cancel** button. You can play, edit and save meanwhile. If you change the part that is being bounced, nothing is added, and VizDAW says so. Loading another sound or [preset](presets.md) into one of its plug-ins is such a change; saving a preset is not, and does not disturb the bounce.
- Each track gets a new audio track below it, named after it, such as "Pad (bounced)", and the original is muted.
- The status line says what was done. The new tracks are selected, unless you have selected something else in the meantime.
- Undo takes it all back in one step.

A track that was muted already gives a new track that is muted too. A track that makes no sound adds nothing.

## Bounce regions

Select regions and use [[cmd:region.bounce_in_place]], or right-click a region and choose **Bounce in Place**. The menu's item bounces that region, or all selected regions if it is one of them.
Regions on one track become one new track; regions on two tracks become two. Only those regions are muted, and the rest of the track plays on. Muted regions stay out of a bounce.
A reference is bounced in the same way, from its own menu too. To hear a muted reference again later, clear its **Mute** in the [List Editor](list-editor.md), as its menu has no Mute.

A controller, pitch bend or program change in a region can still act on the regions after it. Once the region is muted, it no longer reaches them. If a later region sounds different, give it a controller of its own, or bounce the whole track.

## What is in the audio, and what stays live

- **In the audio:** the notes, [patterns](step-editor.md) or audio, the track's MIDI effects, the instrument, and every effect on the track's channel, with their automation.
- **Still live:** the fader, pan, sends, output, group and VCAs. The new track gets the same ones, with their automation.

At the same audio buffer size, the new track's channel sounds the same as the old one's. Three things can make a small difference:
- A plug-in's moving knob is given to the plug-in in steps of the audio buffer, so at another buffer size a small difference can be measured.
- When a knob of another track's plug-in moves too, that track can differ a little for a moment.
- Some plug-ins never play twice alike. See Good to know, below.

The file is taken before the fader, so you can go on mixing. It is a 32-bit float file, so a loud channel does not clip before its fader.

A channel that several tracks share is not one part's alone. A compressor there may react differently to one part than to all of them together, so the bounce can sound a little different.

## Tails

Echoes and reverbs ring on after the last note, and the bounce keeps them until they are silent, up to the **Bounce tail limit** in Settings ▸ Audio (10 seconds to begin with, 30 at most). If a tail is longer, it is cut there and the status line says so. An echo that is silent for more than 2 seconds just as the limit comes can be cut without a word.

## Instruments with several outputs

An instrument that plays through several mixer channels, such as a drum machine with an output for each drum, gives one new track for each output that made a sound. A silent output gets none.

## Sidechains

An effect elsewhere in the song may listen to the track you bounce, such as a compressor on the bass that ducks to the kick. When you bounce a whole track and nothing else plays through its old channel, that effect is switched to the new channel. Otherwise the status line names the plug-in, so that you can check what it listens to.

## What it asks, and what it cannot do

- **A plug-in or an audio file is missing:** VizDAW says which, and asks. **Bounce** goes on without it; **Cancel** starts nothing.
- **An external instrument** makes its sound outside VizDAW, so it cannot be bounced. Record it with **Track Synth…** in the track header's menu. See [MIDI Devices and Setup](midi-devices.md).
- **The looper's loops** are left out: they play on from the old channel. Use the looper's **To Track** for them. A loop that goes to a bus an effect of the track listens to is still heard by that effect, and is in what it does. If a soloed bus gets nothing of the track but a loop, the new track is silent until the solo is off; VizDAW says so.
- One bounce runs at a time.
- While Normalize or the import of a MIDI or audio file is still at work, a bounce does not start, as it would miss the change. VizDAW says so: try again when it is done.

If you write automation on the track while its bounce gets ready, the bounce waits, and its line says so. Stop the song to add it. If the song is stopped already, let go of the control. **Save As…**, and the first save of a new song, have to wait until the bounce is added; **Save** does not.

## Locked and hidden tracks

- **A locked track** ([[cmd:track.lock]]) can be bounced whole, as a lock leaves its mute free. Its regions cannot be bounced by themselves, as that would change the track: "Pad is locked. Nothing was changed." If you lock the track while its regions are being bounced, nothing is added. The new track is not locked.
- **A hidden track** ([[cmd:track.hide]]) is heard as before, so an effect that listens to it still does. The new track of a hidden track is not hidden. If a hidden track you cannot see is still selected, the command leaves it and its regions out, and the status line says so.

## Good to know

- **Plug-ins with random behaviour will not bounce identically.** A plug-in that drifts, humanizes or picks samples by chance plays a little differently each time, and the bounce keeps one of those times.
- **A MIDI effect in Random mode goes on from region to region.** A region bounced by itself gets other random notes than in the song, and once it is muted, so do the regions after it. Bounce the whole track to keep them together.
- **If the track was soloed, the new one is too.** To hear the rest of the song again, switch Solo off on both.
- **An effect that makes a sound by itself, such as hiss, goes on in the old channel.** So does an instrument that sounds without notes. Mute that channel or bypass the plug-in.
- **If another sequence uses this one,** it plays the new track too. The new track does not follow automation that the other sequence has of its own for the old channel, nor a sidechain key that it plays itself. VizDAW says which sequence and which track; copy the automation by hand if you need it.
- **It does not save processor power by itself.** The original's plug-ins stay loaded while it is muted.
- When a bounce is added where the song plays at that moment, there can be a short gap.
- If a track sounds from the very first moment of the song, the first 1.5 milliseconds of its bounce are faded in, as with any audio file placed at bar 1.
- Changing the song's sample rate or bit depth later converts the bounced files as well. In a 16-bit or 24-bit song, that change, or a DAWproject export, clips a bounce that is louder than full scale.
- If you undid a step while the bounce ran, you cannot redo it once the bounce has been added.

## Go back to the original

Undo right after the bounce takes it back. Later on, do it by hand:
1. Unmute the original track, regions or references.
2. Delete the bounced track, or mute it.
3. If an effect was switched to the new channel as its sidechain, set it back to the original's channel.

## For Co-Producer and scripts

Co-Producer asks before it bounces, and shows which tracks it will add and what it will mute. The bounce is the last thing in its plan: to delete or change the old track, ask again once the new one is there. Normalize, the import of a MIDI file, a loop sent to a track, and the converting or relinking of media go on after their request, so ask for them first and for the bounce once they are done. The new tracks come when their files are made, and your selection stays as it is. If that is after Co-Producer has finished its request, the bounce is a step of its own: Undo takes back the bounce first, then the rest of the request.
Both commands take `seq`. [[cmd:track.bounce_in_place]] takes `lane`, or `lanes` for several, and [[cmd:region.bounce_in_place]] takes `events`. Without them, they use the selection. `without_missing` says yes to the question about what is missing.
