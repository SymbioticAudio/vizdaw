---
title: The Media Pool
topic: media-pool
commands: [window.media_pool, media.import, media.relink, media.rename, media.remove, media.compact, media.users, media.convert]
---

# The Media Pool

## What the Media Pool is

The Media Pool lists every audio file the song uses or holds: imported, recorded, bounced and edited files.
A region on a track plays part of one media item. Several regions can share one item.

## Open the Media Pool

[[cmd:window.media_pool]] opens the Media Pool window for the front song.
The right pane can show a compact Media Pool too: choose Media Pool in its picker. The pane shows Name, Duration and Offline, and puts the window's buttons in one Actions menu.

## The columns

Each row shows the item's name, its length, mono or stereo, where it came from (Imported, Recorded, Bounced or External Edit), how many regions use it, and whether it is offline.
An offline item's file is missing or has changed; its regions show a hatched "Offline" mark in the arrangement.

## Import audio

[[cmd:media.import]] adds audio files to the song.
The audio starts at the playhead. One file with a track selected goes on that track; otherwise each file goes on a new track. You can also drop audio files on the arrangement. Files that are not in the song's sample rate or bit depth are offered for conversion in a banner.

## Convert media to the song's format

The Convert banner converts media that is not in the song's format, as a new file beside the original.
[[cmd:media.convert]] does the same for one item, or for every such item, without the banner. It is for Co-Producer and scripts.

## Rename an item

[[cmd:media.rename]] renames the selected media item.
Only the name in the song changes; the file on disk keeps its name.

## Relink missing media

[[cmd:media.relink]] finds files the song can no longer reach.
The Relink sheet lists each missing or changed item with its reason and path. Choose **Locate…** to point one item at its file, **Search Folder…** to look for all of them in a folder, or **Leave Offline**. VizDAW offers the sheet by itself when a song opens with missing items.

## See which regions use an item

**Select Regions** in the Media Pool selects the regions that play the chosen item.
[[cmd:media.users]] answers the same question for Co-Producer and scripts.

## Delete an item

**Delete** in the Media Pool removes the item and every region that uses it.
[[cmd:media.remove]] does the same by command. The file is not deleted at once: it stays as long as an undo step could still need it.

## Compact: remove unused media

[[cmd:media.compact]] removes media that no region uses and that no undo step needs.
In the Media Pool it is **Compact (Remove Unused Items)**; **Select Unused** shows what it would remove first. After a compact, VizDAW may offer to remove old Co-Producer copies of the song too. Each copy has its own checkbox, none is ticked, and Keep All is the default.
