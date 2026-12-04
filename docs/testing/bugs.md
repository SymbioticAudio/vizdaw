# Bug log

One file per testing session's findings. Dictated or rough notes are fine:
Claude tidies each entry into the shape below when it triages them.

## How it works

1. Test one build of the 27.1 app (see "Getting the build" in
   `manual-checks.md`). Note the commit (`git log -1 --oneline`).
2. Note the build once at the top of your session, then log what you find.
   Screenshots go in `docs/testing/shots/` (not committed), named after the
   bug if you can (`B-012.png`), otherwise anything.
3. Tell Claude "bugs ready". Claude numbers and tidies the entries, finds
   the cause of each, writes findings and questions into the entry, and
   moves its status along: open → investigating → fixed (commit) → verify.
4. Retest the "verify" ones on the next test build and mark them closed.

## Entry shape

```
## B-000 Short title
- Build: 23b48c6
- Where: view › pane, theme
- Steps: 1. … 2. … 3. …
- Expected: …
- Actual: …
- Screenshot: shots/B-000.png
- Status: open
- Notes: (Claude's findings and questions)
```

---

# Session: (date, build)

# Session: 2026-12-03, build e0ceaccd (27.1 GPUI, `next`), owner's manual checks on macOS

## B-002 A MIDI region can be copied onto an audio track
- Build: e0ceaccd
- Where: arrangement, MIDI region → audio track
- Steps: 1. Select a MIDI region. 2. Copy it onto an audio track.
- Expected: refused; a MIDI region only goes on a MIDI or instrument track.
- Actual: the MIDI region lands on the audio track.
- Screenshot: —
- Status: open
- Notes: Question: was it copy-and-paste (⌘C/⌘V), an Option-drag, or
  both? Does a plain drag (a move) do the same?

## B-003 The Arrow tool can't select a MIDI region
- Build: e0ceaccd
- Where: arrangement, Arrow tool, MIDI region on a MIDI track
- Steps: 1. Choose the Arrow tool. 2. Click a MIDI region on its track.
- Expected: the region is selected (highlighted).
- Actual: the region is not selected.
- Screenshot: —
- Status: open
- Notes: Questions: do audio regions select with the Arrow tool? Does a
  rubber-band drag over the MIDI region, or ⇧-click, select it? Does the
  click do anything else (move the playhead, open an editor)?

## B-004 Settings › Keys won't record ⌘W for Go to Locator 2
- Build: e0ceaccd
- Where: Settings › Keys, Go to Locator 2 (manual check M21)
- Steps: 1. Settings › Keys. 2. Start recording a key on Go to Locator 2.
  3. Press ⌘W.
- Expected: ⌘W is recorded on the row; no window closes.
- Actual: ⌘W is not recorded.
- Screenshot: —
- Status: open
- Notes: Questions: did ⌘W close the Settings window (or another window),
  or did nothing happen? Does a plain key (no ⌘) record on that row? Did
  ⌘Q record on another row, or quit the app?

## B-005 Another app asks to lower security settings to load Multi-Q
- Build: e0ceaccd
- Where: Settings › Plug-ins › Install Multi-Q for other apps (manual check M22)
- Steps: 1. Install Multi-Q for other apps. 2. Open another app that hosts
  AUs and load Multi-Q.
- Expected: the other app loads Multi-Q without a security prompt.
- Actual: the other app prompts to "lower security settings to proceed".
- Screenshot: —
- Status: open (product question)
- Notes: Probably the installed component isn't signed and notarized, so
  macOS blocks it; to confirm. Owner's question: do we need "Install
  Multi-Q for other apps" at all? Revisit before fixing the signing.
  Questions: which app showed the prompt? Did the install land in
  ~/Library/Audio/Plug-Ins/Components, and did the second install ask to
  replace?

## B-006 A plug-in added to an insert slot doesn't open its editor window
- Build: e0ceaccd
- Where: insert slot › plug-in browser (manual check M26)
- Steps: 1. Open an insert slot's browser. 2. Add a plug-in.
- Expected: the plug-in's editor window opens.
- Actual: the plug-in goes on the slot but no window opens.
- Screenshot: —
- Status: open
- Notes: Questions: does the editor open when asked for directly (a click
  or double-click on the slot, or its menu)? Is it every format (AU, CLAP,
  VST3) or only some? Built-in plug-ins (Multi-Q) too?


# Session: 2026-11-19, build dd36914d (26.0.0), README checks 439–456 run by Claude through the control channel

## B-001 A VCA's automation track exports to DAWproject as a synth track
- Build: dd36914d
- Where: File › Export DAWproject, a project with a VCA that has automation
- Steps: 1. Make a VCA from two strips. 2. Set it to Touch, play and move
  its level (this makes the track "VCA VCA 1 Fader"). 3. Export a
  DAWproject. 4. Import it as a new project.
- Expected: the VCA's moves go out as the VCA channel's automation; no
  extra track.
- Actual: the export counts the VCA's track as a sixth track and reports
  "Track … plays the built-in synth"; on import, "VCA VCA 1 Fader" comes
  back as an instrument track on Built-in Synth with no events. The VCA
  itself comes back with level, mute and solo (check 447 holds).
- Status: fixed on `next` (c8f5e542; labels 445d425f). To verify in the 27.1 app (`controller-checks.md`, DAWproject import row).
- Notes: The report said "7 automation points" were written, so the moves
  may also reach the VCA channel; not yet traced. The track name repeats
  "VCA" ("VCA VCA 1 Fader", `StripLane.swift:172`) when the VCA keeps its
  default name; the strip's accessibility labels do the same ("Fader of VCA
  VCA 1").
