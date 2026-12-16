---
title: Mixer Channel Menu
topic: mixer-channel-menu
status: upcoming
commands: [mixer.new_group, mixer.delete_group, mixer.new_vca, mixer.assign_vca, mixer.unassign_vca]
---

# Mixer Channel Menu

This page describes a change that is still being built. Details may change before it ships.

## What changes

Grouping and VCA actions move out of the Mixer menu and into the mixer itself: the channel name menu and the mixer bar.
The Mixer menu is removed from the menu bar on every platform. Everything it did is in the mixer window or pane.

## The channel name menu

Right-click a channel's name, or click it, for its menu. Below Rename… and Colour ▸ it will have:
- **Group** and **Ungroup** (today [[cmd:mixer.new_group]] and [[cmd:mixer.delete_group]])
- **New VCA from Selection** (today [[cmd:mixer.new_vca]])
- **Assign to VCA ▸**: each VCA, then New VCA (today [[cmd:mixer.assign_vca]])
- **Remove from VCA ▸** (today [[cmd:mixer.unassign_vca]])

These act on all the selected channels when the channel you clicked is one of them. A right-click on a channel outside the selection selects that channel first and acts on it alone.

## Add VCA on the mixer bar

The mixer bar gets an **Add VCA** button next to Add Bus.

## Keys for every action

Group, Ungroup, New VCA from Selection, Assign to VCA and Remove from VCA become commands of their own.
You can give each one a key in Settings ▸ Keys and run it without opening a menu. Assign to VCA and Remove from VCA, run from a key, open a small VCA picker at the channel. Co-Producer can run them too, with the usual rules: it asks before changing your channels.

## The floating Mixer window

The Mixer window opened with Window ▸ Mixer no longer shows its own transport bar, since the song window's is always open.
Transport keys, such as Space for play and stop, keep working while the Mixer window is in front.

## Until this ships

Use the Mixer menu and the strip name menu as described in [Groups and VCAs](groups-and-vcas.md).
