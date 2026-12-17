---
title: Mixer Channel Menu
topic: mixer-channel-menu
commands: [mixer.new_group, mixer.delete_group, mixer.new_vca, mixer.assign_vca, mixer.unassign_vca]
---

# Mixer Channel Menu

## Where the grouping actions are

Grouping and VCA actions live in the mixer itself: the channel name menu and the mixer bar. The Mixer menu was removed from the menu bar on every platform.

## The channel name menu

Right-click a channel's name, or click it, for its menu. Below Rename… and Colour ▸ it has:
- **Group** and **Ungroup** ([[cmd:mixer.new_group]] and [[cmd:mixer.delete_group]] by command)
- **New VCA from Selection** ([[cmd:mixer.new_vca]])
- **Assign to VCA ▸**: each VCA, then New VCA ([[cmd:mixer.assign_vca]])
- **Remove from VCA ▸** ([[cmd:mixer.unassign_vca]])

These act on all the selected channels when the channel you clicked is one of them. A right-click on a channel outside the selection selects that channel first and acts on it alone.

## Add VCA on the mixer bar

The mixer bar has an **Add VCA** button next to Add Bus. It makes a VCA of the selected strips, or an empty VCA when none are selected.

## Keys for every action

Group, Ungroup, New VCA from Selection, Assign to VCA and Remove from VCA are commands of their own.
You can give each one a key in Settings ▸ Keys and run it without opening a menu. Assign to VCA and Remove from VCA, run from a key, open a small VCA picker at the channel. Co-Producer can run them too, with the usual rules: it asks before changing your channels.

## The floating Mixer window

The Mixer window opened with Window ▸ Mixer does not show its own transport bar, since the song window's is always open.
Transport keys, such as Space for play and stop, keep working while the Mixer window is in front.

See [Groups and VCAs](groups-and-vcas.md) for what groups and VCAs do.
