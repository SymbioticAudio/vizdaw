---
title: Sequences and References
topic: sequences
commands: [sequence.make_reference, sequence.back, sequence.show, sequence.new, sequence.duplicate, sequence.rename, sequence.delete, sequence.set_comment, sequence.set_key_slot, sequence.set_reference, sequence.make_private_copy, sequence.flatten, sequence.re_point]
---

# Sequences and References

## What a sequence is

A sequence is a set of tracks with its own tempo, meter and events. A song holds one or more sequences.
The window shows one sequence at a time. Use separate sequences for song sections, alternative arrangements, or a drum pattern you want to reuse.

## What a reference is

A reference is a block that plays another sequence, like a pattern placed in the song.
Edit the referenced sequence once and every reference to it plays the change. A reference can play a shorter or longer length than its sequence, repeat, and be transposed.

## The Sequences pane

Choose Sequences in the left pane's picker to list the song's sequences.
The list has two sections: **Top-level**, and **Used as reference**. Each row shows the name, its comment, its keyboard slot and how many references use it.
- Click a row to show that sequence. [[cmd:sequence.show]] does the same by command.
- Double-click a name to rename it. [[cmd:sequence.rename]] renames by command.
- The **+** button's menu makes a new sequence: **New from Template ▸ Empty**, **Drum Kit**, or **Same Tracks as** another sequence (its tracks, tempo and meter, without notes). [[cmd:sequence.new]] makes one by command.
- A row's menu has **Rename**, **Duplicate**, **Comment…**, **Keyboard Slot…** and **Delete…**.

## Duplicate and delete a sequence

[[cmd:sequence.duplicate]] copies a sequence with everything on it.
[[cmd:sequence.delete]] deletes a sequence and every reference to it. VizDAW asks first when other sequences use it. Undo brings both back. A song always keeps at least one sequence.

## Comments

[[cmd:sequence.set_comment]] sets a sequence's comment: a short note shown in the Sequences pane.

## Keyboard slots

A keyboard slot is a key that plays a sequence. Press it and the sequence is shown and plays from its start.
With step entry on, the slot key enters a reference to the sequence at the step position instead. Set a slot with **Keyboard Slot…** in the row menu, or with [[cmd:sequence.set_key_slot]]. A key that a command already uses cannot be a slot.

## Make a reference from a selection

[[cmd:sequence.make_reference]] moves the selected events into a new sequence and leaves a reference in their place.
Select a time range across tracks, or a block, first. The new sequence is as long as the selection. The block menu's **Make Reference** does the same for one block.

## Open a referenced sequence

Double-click a reference block, or choose **Open Sequence** from its menu, to show the sequence it plays.
[[cmd:sequence.back]] returns to the sequence that holds the reference. The **Back** button on the tool bar does the same.

## Reference parameters

**Parameters…** in a reference block's menu sets how the reference plays: its length per use, how many times it repeats, and a transpose in semitones.
A length of 0 uses the sequence's own length. A repeat count of 0 repeats until the length is filled. Drum tracks are never transposed. [[cmd:sequence.set_reference]] sets the same by command.

## Make a private copy, flatten or re-point

- [[cmd:sequence.make_private_copy]] gives the reference a copy of its sequence of its own, so edits to it no longer change the others.
- [[cmd:sequence.flatten]] replaces the reference with the events it plays.
- [[cmd:sequence.re_point]] makes the reference play another sequence. **Re-point To ▸** in the block menu lists the choices.
