---
title: Groups and VCAs
topic: groups-and-vcas
commands: [mixer.new_group, mixer.delete_group, mixer.rename_group, mixer.set_group_colour, mixer.add_to_group, mixer.remove_from_group, mixer.set_group_links, mixer.new_vca, mixer.delete_vca, mixer.rename_vca, mixer.set_vca_colour, mixer.assign_vca, mixer.unassign_vca, mixer.set_vca]
---

# Groups and VCAs

## Groups and VCAs in short

A fader group moves its members' faders together. A VCA turns its members up or down without moving their faders.
Use a group to keep a set of parts in balance while you ride them, such as backing vocals. Use a VCA to ride a whole section, such as all the drums, from one fader. Track strips and buses can be members; the master and VCAs cannot.

## Make a group

Select the strips, then choose **Group** in a strip name's menu.
[[cmd:mixer.new_group]] makes a group by command. A group has a name and a colour, and each member shows the group's tag under its kind. A strip can be in one group at a time.

## Move a group

Drag any member's fader and every member moves by the same number of dB.
- Hold Option (Alt on Linux and Windows) when you press to move that one fader alone.
- A member at −∞ stays there.
- When any member would pass the top or the lowest step of its fader, the whole move stops, so the balance holds.

A group move is one undo step.

## The group tag menu

Click a member's group tag for its menu.
- **Link Mutes** and **Link Solos:** when on, mute or solo on one member does it for all. Both start on. [[cmd:mixer.set_group_links]] sets them by command.
- **Remove from Group** takes this strip out ([[cmd:mixer.remove_from_group]]).
- **Ungroup** deletes the group. **Ungroup** in a strip name's menu does the same for the selected strips' group ([[cmd:mixer.delete_group]]).

By command you can also rename a group ([[cmd:mixer.rename_group]]), set its colour ([[cmd:mixer.set_group_colour]]) and add strips to it ([[cmd:mixer.add_to_group]]).

## Make a VCA

Select the strips, then choose **New VCA from Selection** in a strip name's menu, or click **Add VCA** on the mixer bar. **Assign to VCA ▸ New VCA** in the same menu does the same.
[[cmd:mixer.new_vca]] makes one by command. VCA strips sit after the other strips. Each shows its name, "VCA · n members", a fader, a level box, M and S, and an automation mode.

## Assign strips to a VCA

In a strip name's menu, **Assign to VCA ▸** adds the selected strips to a VCA and **Remove from VCA ▸** takes them out.
To take out one strip, click the **VCA** mark under its level box and choose **Remove from VCA**. The track header's menu has the same item for the track's strip.
[[cmd:mixer.assign_vca]] and [[cmd:mixer.unassign_vca]] do the same by command. A strip can belong to several VCAs and to a group at the same time.

## How a VCA works

A member is heard at its own fader level plus the offsets of all its VCAs, in dB. A VCA at 0 dB changes nothing, and a VCA at −∞ silences its members.
- The members' faders and automation are never rewritten. While a song has a VCA, each strip shows its VCA offset under its level box.
- A VCA scales its members' main output and post-fader sends, not their pre-fader sends.
- A VCA's mute mutes its members; its solo solos them. A member shows a lit VCA mark when a VCA is muting or soloing it.
- A VCA's fader can be automated, in Off, Read, Touch or Latch.

[[cmd:mixer.set_vca]] sets a VCA's level, mute, solo and mode by command.

## Rename, colour and delete a VCA

Double-click a VCA's name to rename it. Its menu has **Rename VCA…** and **Delete VCA**.
Deleting a VCA leaves its members exactly as their own faders say. By command: [[cmd:mixer.rename_vca]], [[cmd:mixer.set_vca_colour]] and [[cmd:mixer.delete_vca]].

The strip name menu and the mixer bar are described in [Mixer Channel Menu](mixer-channel-menu.md).
