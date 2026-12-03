# GPUI Slice 10s: The Icons Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every place the Swift app drew a symbiotic-design icon draws it in the GPUI app, and the Arrow, Pencil and Eraser tools get icons too.

**Architecture:** `vizdaw-app` holds the icon table (`AppIcon`: role, set, SVG text) and copies of the MIT icons it uses. `vizdaw-gpui/src/icons.rs` draws one through GPUI's own SVG renderer, in the text colour around it and the theme's icon stroke, and records it in the window's registry without taking an element index. Task 11 adds the owner's brand glyphs at build time, from outside the repo.

**Tech Stack:** Rust, the pinned GPUI (`Window::paint_svg`, `App::svg_renderer`). No new crate; `Cargo.lock` doesn't change.

**Spec:** the owner's report of 2026-12-02 ("no icons for arrow, pencil, eraser (no symbiotic design language in icons)"), and the Swift app at the tag `swift-parity-baseline`: `M/AppIcon.swift`, `M/CommandButtons.swift:37-50`, `T/AppIconTests.swift`. In the paths below, `M/` is `app/Sources/VizDAWAppModel/`, `S/` is `app/Sources/VizDAW/`, `E/` is `app/Sources/VizDAWEditors/` and `T/` is `app/Tests/VizDAWAppModelTests/`. Read them with `git show "swift-parity-baseline:<path>"` (quoted: zsh).

## What was checked in the code

- **The design repo** (`/Users/lattawb/workspace/symbiotic-design`, read-only): tag 0.2.3 is commit `fe1e8fe`, and its `icons/` and licences are the same in the working tree. `crates/vizdaw-app/assets/symbiotic-tokens.json` is already a copy from that commit.
- **The licence of `standard` and `angular` is MIT.** `LICENSE` covers "the CODE, DESIGN TOKENS and STANDARD ICONS". `ASSETS-LICENSE` says the standard icon set and "the angular icon set in icons/angular/ … are MIT-licensed under LICENSE". MIT is GPL-compatible, and asks that its notice go with the copies.
- **`icons/svg/glyph-*`, `icons/glyphs.json` and `icons/coverage.md` are all rights reserved.** `icons/roles.json` is in neither list by name, so it isn't copied: the table is written out in Rust.
- **Only two roles VizDAW shows have a brand glyph:** `mode.loop` (glyph-40) and `editor.envelope` (glyph-05, Settings › Automation). The other brand mappings are roles VizDAW never drew, or drew from `angular` (`editor.piano-roll`). So the plain build already shows what Swift showed, but for those two icons and the app's own icon (glyph-39).
- **GPUI at the pin:** `svg()` and `paint_svg` render SVG bytes with `usvg`/`resvg` (already in `Cargo.lock`) into an alpha mask at twice the size, tinted with one colour, cached by path and size. `svg()` ignores the inherited text colour. A `canvas` paints inside its parent's text style, so `window.text_style().color` there is the colour a text glyph would have had, with hover and disabled opacity. Bytes can be passed directly, so no `AssetSource` is needed, and the tests' `()` asset source is no problem.
- **SVG subset:** the icons use `line`, `polyline`, `polygon`, `circle`, `rect`, `path` and `g` with rotate/translate, `currentColor`, root stroke 1.2, and child strokes of 0.86 and 1.71 only. `usvg` reads all of it.
- **Element IDs hold the element's path,** its index among its container's children (`registry.rs`). A recorded icon that took an index would change every ID after it.

### The inventory

Lines are at `e4efc266`. "std" is the standard set (a brand glyph where one maps the role), "ang" the angular set. Files without a path are in `crates/vizdaw-gpui/src/`. Size is 16 unless given.

| # | Swift | Role, set | GPUI today | Task |
|---|---|---|---|---|
| 1 | Arrangement tool picker (text, `S/ArrangementPane.swift:65`) | `tool.arrow`/`.pencil`/`.eraser`, std | `arrangement.rs:891` `tool_picker`, text | 3 |
| 2 | Piano Roll tool picker (text, `S/PianoRollPane.swift:49`) | the same | `piano_roll.rs:659`, the same function | 3 |
| 3 | Drum Grid Paint/Erase (text, `S/DrumGridPane.swift:95`) | `tool.pencil`, `tool.eraser`, std | `drum_grid/mod.rs:592`, text | 3 |
| 4 | Return to Start (`S/TransportItemViews.swift:88`) | `transport.return-to-zero`, ang | `transport_bar.rs:824` `\|◀` | 4 |
| 5 | Rewind | `transport.rewind`, ang | `:798` `◀◀` | 4 |
| 6 | Fast Forward | `transport.fast-forward`, ang | `:796` `▶▶` | 4 |
| 7 | Play, Stop | `transport.play`, `.stop`, ang | `:835-839` `▶` `■` | 4 |
| 8 | Record, recording (`S/RecordControls.swift:21`) | `transport.record`, `.recording`, ang | `:890` `●` | 4 |
| 9 | Record Options (`:75`) | `nav.down`, std | `record_popover.rs:378` `⌄` | 4 |
| 10 | Loop (icon only, `S/TransportItemViews.swift:177`) | `mode.loop`, std | `transport_bar.rs:1299` text | 4 |
| 11 | Click Options (`:351`) | `nav.down`, std | `:1088` `⌄` | 4 |
| 12 | Faults (`:230`) | `status.fault-indicator`, ang | `:1986` `⚠` | 4 |
| 13 | Left, Bottom, Right Pane (`:286`) | `view.left-pane`/`bottom-pane`/`right-pane`, std | `:332-336` `◧ ⬓ ◨` | 4 |
| 14 | Command buttons: Mixer, Piano Roll, List, Drum Grid, Loop, Record | `view.mixer` std, `editor.piano-roll` ang, `editor.list` std, `editor.drum-grid` std, `mode.loop` std, `transport.record` ang | `:1266` text only | 4 |
| 15 | Arrangement Zoom Out, Zoom In (`S/ArrangementPane.swift:115,121`) | `view.zoom-out`, `.zoom-in`, ang | `arrangement.rs:1014,1024` `−` `+` | 5 |
| 16 | Piano Roll Shorter, Taller Rows (`S/PianoRollPane.swift:76,82`) | `view.collapse`, `.expand`, std | `piano_roll.rs:807,809` `▾` `▴` | 5 |
| 17 | Piano Roll zoom (`:88,94`) | as 15 | `:811,813` | 5 |
| 18 | Audio Editor zoom (`S/AudioEditorPane.swift:145`) | as 15 | `audio_editor/mod.rs:577-588` | 5 |
| 19 | Audio Editor Shorter, Taller Waveform (`:151`) | as 16 | `:607-618` `▿` `▵` | 5 |
| 20 | Drum Grid Add Row (`S/DrumGridPane.swift:125`) | `edit.add`, std | `drum_grid/mod.rs:720` `+` | 5 |
| 21 | Close Detail Editor (`S/DetailPane.swift:43`) | `edit.close`, std | `detail_pane.rs:112` `✕` | 5 |
| 22 | New Sequence menu (`S/SequenceSidebar.swift:31`) | `edit.add`, std | `sequences_pane.rs:513` `+` | 5 |
| 23 | Format banner (`S/ProjectBanners.swift:31`) | `status.warning`, std | `banners.rs:159` `glyph`, `⚠` | 6 |
| 24 | Rate banner (`:38`) | `status.audio-muted`, std | the same, `⊘` | 6 |
| 25 | Disk banner (`:45`) | `status.disk-slow`, std | the same, `⏱` | 6 |
| 26 | Problems banner (`:50`) | `status.problem`, std | the same, `⚠` | 6 |
| 27 | Status line (`S/ArrangementPane.swift:138`) | `status.warning`, std, `state.warning` | `shell.rs:1462`, nothing | 6 |
| 28 | Learn banner (`S/LearnMapsSheet.swift:90`) | `control.midi-learn`, std | `learn_banner.rs:40`, nothing | 6 |
| 29 | "No Sequence" (`S/ArrangementPane.swift:27`), 40 | `editor.list`, std | `arrangement.rs:678`, nothing | 6 |
| 30 | "No Editor Open" (`S/DetailPane.swift:81`), 40 | `view.split`, std | `detail_pane.rs:236`, nothing | 6 |
| 31 | "No MIDI or Instrument Tracks", "Choose a Track" (`S/DrumGridPane.swift:37,42`), 40 | `editor.drum-grid`, std | `drum_grid/mod.rs:401`, nothing | 6 |
| 32 | "Audio Editor" with nothing to edit (`S/AudioEditorPane.swift:21`), 40 | `input.audio`, ang | `audio_editor/mod.rs:350`, nothing | 6 |
| 33 | "Mixer Unavailable" (`S/DocumentShell.swift:103,239`, `S/PaneViews.swift:85`), 40 | `view.mixer`, std | `mixer_view.rs:2060`, nothing | 6 |
| 34 | Track kinds (`E/LaneHeaderView.swift:194`) | audio `input.audio` ang, instrument `slot.source` std, MIDI `control.midi-learn` std | `track_headers.rs:683,999` `∿ ♫ ♪` | 7 |
| 35 | Strip menu faces (`S/ChannelStrip.swift:522`), 12 | `nav.down`, std | `controls/menu_face.rs:57` `▾` | 7 |
| 36 | EQ bypass (`:633`) | `mixer.eq`, std | `mixer_view.rs:3105`, three drawn bars | 7 |
| 37 | New Bus beside an empty Sends menu (`:756`) | `edit.add`, std | `mixer_view.rs:3356` `+` | 7 |
| 38 | ✓ in the automation mode menu (`:1082`), 12 | `edit.confirm`, std | `mixer_view.rs:3947`, the shared menu, `✓` | 7 |
| 39 | ✓ in a VCA's mode menu (`S/VcaStrip.swift:200`) | the same | the same line | 7 |
| 40 | ✓ in a MIDI strip's destination menu (`S/MidiStripCells.swift:117`) | the same | the same line | 7 |
| 41 | ✓ in the strip's input menu (`S/StripInputView.swift:23`), 12 | `edit.confirm`, std | `input_picker.rs:231` `✓` | 7 |
| 42 | Remove a MIDI effect (`S/InputFxSettings.swift:48`) | `edit.remove`, ang | `midi_fx.rs:390` `−` | 7 |
| 43 | Modify notice (`S/ModifyPanel.swift:98`) | `status.info`, std | `modify_panel/mod.rs:1224` `ⓘ` | 7 |
| 44 | Remove Condition (`:198`) | `edit.remove`, ang | `modify_panel/mod.rs:927` `⊖` | 7 |
| 45 | Bounce warning (`S/BounceSheet.swift:50`) | `status.warning`, std | `sheets/bounce.rs:387` `⚠` | 8 |
| 46 | Bounce error (`:57`) | `status.fault`, ang | `sheets/bounce.rs:407` `✖` | 8 |
| 47 | Export for another DAW: warning (`S/ForDawSheet.swift:51`) | `status.warning`, std | `sheets/for_daw.rs:317` | 8 |
| 48 | Its error (`:59`), and the AAF and DAWproject errors (`S/AafSheet.swift:63`, `S/DawprojectSheet.swift:35`) | `status.fault`, ang | `sheets/for_daw.rs:181` `error_row`, shared | 8 |
| 49 | Export MIDI error (`S/MidiSheets.swift:174`) | `status.fault`, ang | `sheets/export_midi.rs:617` | 8 |
| 50 | Merge error and conflict lines (`S/MergeSheet.swift:48,137`) | `status.warning`, std | `sheets/merge.rs:296` (`error_row`), `:230` | 8 |
| 51 | Relink rows (`S/RelinkSheet.swift:23`) | `status.warning`, std | `sheets/relink.rs:151` | 8 |
| 52 | Report, Conflicts heading (`S/ReportSheet.swift:108`) | `status.warning`, std | `sheets/report.rs:177` | 8 |
| 53 | Media Pool, offline (`S/MediaPoolWindow.swift:145`) | `status.warning`, std | `media_pool/mod.rs:363` | 8 |
| 54 | Customize Transport, chosen command (`S/TransportCustomizeSheet.swift:232`) | `edit.confirm`, std | `sheets/customize_transport.rs:542` `✓` | 8 |
| 55 | Settings' nine tabs (`S/VizDAWApp.swift:270-287`) | Appearance `settings.appearance` std; Editing `tool.pencil` std; Keys `settings.keys` ang; Audio `settings.audio` ang; Recording `transport.record` ang; Automation `editor.envelope` std; Surfaces `settings.surfaces` std; Plug-ins `mixer.eq` std; Co-Producer `control.link` std | `settings_window/mod.rs:1330`, text | 8 |
| 56 | Co-Producer badge, headers (`E/LaneHeaderView.swift:203`), 12 | `control.link`, std | `co_producer_badge.rs`, the owner's glyph-10 in code | 11 |
| 57 | Co-Producer badge, strips (`S/ChannelStrip.swift:368`), 12 | the same | the same | 11 |
| 58 | The app's icon (`scripts/make-app.sh:56`, glyph-39) | `brand.logo` | `scripts/make-gpui-app.sh`, none | 11 |

**58 places.** 14 of them draw only a word, or nothing, today; the rest draw a stand-in character, or (36, 56 and 57) shapes.

**Swift places with no GPUI control, so nothing to do:** "Editor Closed", and the Mixer and Media Pool windows' "No Document" (their GPUI windows close with the document); the chord interval's + and − in the MIDI FX settings (next slice: backlog).

**Text that stays text,** because Swift drew it as text or as a system control: "EQ ＋" and the dashed "+" of inserts and MIDI FX, ✓ and ▸ in the other menus, ▾ of the sheets' pickers, checkboxes and radio buttons, steppers' − and +, », M S R, the routing and input rows' "▾", and the Customize palette's "+".

## Owner decisions

**Nothing before Task 11 waits on these.** Each has a default the tasks follow.

- **OWNER 1: how the brand glyphs reach a build (Task 11).** A cargo dependency can't do it: the design repo has no `Cargo.toml` and must not change, and even an optional git dependency needs the network for `cargo fetch`. A submodule or a copy would put the reserved files in, or tie them to, a public GPL repo.
  - **(a) Recommended: at build time, from a folder outside the repo.** `VIZDAW_BRAND_ICONS=<folder>` makes a `build.rs` in `vizdaw-app` embed the named glyph files. Unset (every plain build, fork and CI run), the standard icons draw. `scripts/make-gpui-app.sh` fills the folder from a local symbiotic-design checkout at tag 0.2.3 unless `VIZDAW_NO_BRAND=1`. This is the Swift arrangement: the official build has the glyphs, the source doesn't.
  - **(b)** Files in the app bundle read at run time. No build step, but the artwork then ships as loose SVGs.
  - **(c)** Never: the standard icons everywhere. Costs two icons (Loop, Settings › Automation).
  - For (a) and (b): `LICENSE`'s section 7 permission names "SymbioticAudio's SymbioticBrand library". Only the owner can say it also covers the glyph artwork embedded in a Rust build. Recommended: he adds that sentence himself, or approves the one in Task 11.
- **OWNER 2: the badge is a copy of reserved artwork.** `co_producer_badge.rs` holds glyph-10's three circles, scaled by 0.5, and it is in the public `main` under the GPL (slice 10l, commit `1edeb667`). Slice 10l's Ruling 7 called it "drawn, not embedded", but the geometry is the artwork. Swift drew `control.link` there (the standard chain link). Choose:
  - **(a) Recommended:** the brand build draws glyph-10 from the folder; the plain build draws the standard `link`, as Swift did. The coordinates leave the source. They stay in git history, which only he can accept or have rewritten.
  - **(b)** Keep the code, with his written permission noted in the file and in `LICENSE`.

  Until he answers, the badge stays exactly as it is.
- **OWNER 3: tools as icons alone, or icon and word?** Recommended and planned: **icons alone**, with the word as hover title and accessible name. The pickers shrink from 212 to 104 points, which gives back the room slice 10q's "Follow" toggle takes in the arrangement's bar. Adding the word later is one `.child` in `tool_picker`.
- **OWNER 4: Loop loses its word on the bar,** as in Swift: an icon, with "Loop" as hover title and name. Recommended and planned.

## Rulings

1. **Roles and sets are Swift's,** case by case (`M/AppIcon.swift`), plus `Arrow` and `Eraser`. Swift's `armed` and `pencil` cases had no view: `armed` is left out, and `Pencil` is now the tool's.
2. **Only the SVGs in use are copied:** 29 standard, 16 angular. A test fails on a file no case uses.
3. **Colour is the text colour around the icon.** Every place keeps the colour its glyph has today (button text, disabled, `state.play` while playing, `state.record`, the Faults tint, `dim` in the banners), so on and off, hover and disabled need no icon code. Exceptions, to match Swift: the track kinds take `text.primary` (was secondary), the status line's icon takes `state.warning`, and the bypassed EQ icon takes `text.disabled`.
4. **On is still the button's `colors::on()` fill,** not Swift's accent tint. The themes slice chose that for every toggle on the bars.
5. **Stroke is the theme's `iconStroke`,** by Swift's rule (`width(forSize:)`), applied by rewriting the SVG's `stroke-width` values. Filled shapes don't change.
6. **Sizes are Swift's:** 16, 40 in placeholders, 12 for the badge. Menu chevrons and check marks are 12 here, because the GPUI strip's menu faces are lower than Swift's.
7. **Names don't move.** Labels, roles, values, enabled state and element indices stay as they are. New hover titles are tooltips only and never a `value` in the tree.
8. **The evidence is in the tree, not in pixels.** `ui.tree`'s reply gains a top-level `icons` array (`{"icon": "<role id>", "frame": {…}}`) beside `nodes`. It is additive and gives tests and e2e a screenshot-free check.

## Global Constraints

- **Rules from slices 7a–10q that still apply:** Swift's exact strings, cited by file and line. The UI says "track", never "lane". GPUI tests press `secondary-` keys.
- **The design repo is read-only.** Read it with `git show 0.2.3:<path>`; never check anything out, generate or commit there. **No file or coordinate from `icons/svg/`, `icons/glyphs.json`, `icons/coverage.md` or `Sources/SymbioticBrand/` goes into this repo,** in code, tests, fixtures or docs.
- **No network and no design-repo checkout needed** for `cargo build`, `cargo test` or CI. No new dependency; `Cargo.lock` doesn't change.
- **No brand names.** No vendor, DAW or brand names in repo or UI text: Opcode, Logic, Apple beyond platform facts, Midas, Soundcraft, NI/Native Instruments, Microsoft, Ableton, Steinberg/Cubase, ROLI. Licence notices are exempt. The owner's own "symbiotic-design" and "SymbioticAudio" are allowed where the repo already uses them: assets, licence text, docs and comments. They never appear in UI text. Docs name no desktop environment.
- **Every cargo command runs under a process-group alarm**, with `~/.cargo/bin` on PATH (`export PATH="$HOME/.cargo/bin:$PATH"`). macOS has no `timeout`. Wrap every `cargo` call, including `fmt` and `clippy`, like this:
  ```
  CARGO_BUILD_JOBS=4 perl -e '$t=shift;$p=fork;if(!$p){setpgrp(0,0);exec @ARGV}$SIG{ALRM}=sub{kill 9,-$p;exit 142};alarm $t;waitpid($p,0);exit($?>>8)' 3000 cargo test -p vizdaw-app
  ```
  - The first number is seconds: 1500 for one test target or `cargo fmt`; 3000 for a crate's full tests, the workspace clippy, and the e2e build plus run.
  - Exit 142 means it timed out. Treat that as a hang to diagnose, never as a pass, and never rerun it longer to get past it.
  - Leave nothing running. Never kill a process you did not start.
- **Run every suite in the foreground.** Never use `run_in_background` or `&` for a build or test, and never poll one.
- **Write the failing test before the code**, and see it fail for the stated reason. Task 2's name baseline is the exception: it records the app before the change and passes from the start.
- **Before every commit**, under the alarm, in order: `cargo fmt --all -- --check`; `cargo clippy --workspace --all-targets -- -D warnings`; the tests the task names. CI stops at Format. Each task passes clippy on its own and leaves the tree green on both platforms. No `#[allow(dead_code)]` waiting for a later task.
- **The look:** theme tokens only. `no_source_file_keeps_a_colour_literal` (`tests/theme_editors.rs`) stays green.
- **No per-frame work:** the SVG text with its stroke is built once per icon, size and theme. Painting never parses.
- **Linux CI** runs the GPUI tests and the e2e in a 1152×720 window. No e2e clicks a Piano Roll bar button (they may be clipped).
- **Running the e2e on the Mac:** `cargo build -p vizdaw-gpui -p vizdaw-scan`, then `VIZDAW_E2E_APP=target/debug/vizdaw-gpui VIZDAW_AUDIO=offline cargo test -p vizctl --test e2e_gpui -- --ignored --exact <name>`. Both run under the 3000-second alarm.
- **Disk:** when `df -h .` shows less than 20 GB free, run `cargo clean -p vizdaw-gpui -p vizdaw-app` before building.
- **Safety:** never launch the app against the real home directory (tests use `temp_home()`). No GUI or computer-use tools. Never commit `.DS_Store`, `.superpowers/`, generated FFI files or `target/`. Don't push.
- **Review pace (owner):** review loops fix only crashes, data loss and wrong overwrites. Here a changed accessible name also counts. Everything else goes to the backlog.
- **Commit trailers:**
  ```
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01QPzFTS3DgR5v1Njo5p5jh7
  ```

## Branches being built at the same time

**Start from `next` after slice-10q has merged,** then find places by name, not by line. If it can't wait, do Tasks 1, 2, 4, 6's banners and 8 first, and rebase before Tasks 3 and 5.

| File | `slice-10q` | `slice-fixes` |
|---|---|---|
| `vizdaw-gpui/src/arrangement.rs` | **Yes:** a "Follow" `bar_button` in `toolbar`, right before the zoom buttons of Task 5, and `ToolbarState`; much canvas code (untouched here) | No |
| `vizdaw-gpui/src/piano_roll.rs` | Deactivation and the ruler; more in its Tasks 7–8. Not the bar | No |
| `vizdaw-gpui/src/audio_editor/` | `canvas.rs` only; this slice edits `mod.rs` | No |
| `vizdaw-gpui/src/control.rs` | `ui.drag` and click code. This slice doesn't edit it | No |
| `vizdaw-gpui/src/lib.rs`, `tests/theme_editors.rs` | A `mod` line or an allowance each: keep ours to one line | No |
| `scripts/make-gpui-app.sh` | Its Task 9 adds Info.plist document types; Task 11 here adds the icon key and the brand step | No |
| `vizctl/tests/e2e_gpui.rs` | Its Tasks 10–11 append tests | **Yes** (uncommitted), in the record tests. Append ours at the end |
| `docs/` (checklist, manual checks, backlog) | Its Task 12 | Perhaps: add rows only |

`slice-fixes` is otherwise in `core-engine` and `core-ffi`, which this slice never touches. After a rebase onto 10q, the baseline of Task 2 gains "Follow"'s line and no other.

## Review Focus

1. A control the e2e or a screen reader finds by name loses it, or an icon shifts an element ID. Task 2 (`the_names_are_the_ones_before_the_icons`, `an_icon_takes_no_index`).
2. The theme is switched while the windows are open: a cached icon must take the new stroke and colour. Task 2 (`a_theme_change_gives_another_svg`).
3. An icon drawn blank (a bad `viewBox`, an unsupported element, a stroke rewritten to 0) leaves an unlabelled empty button. Task 1 and Task 2 (`every_icon_draws_ink_at_every_size_in_every_theme`).
4. A disabled button whose icon looks enabled (Play with no sequence). Task 2 (`an_icon_takes_the_text_colour_around_it`).
5. `VIZDAW_BRAND_ICONS` names a folder with a file missing or the wrong kind: the build must stop with the file's name, never fall back silently in a release. Task 11.

## File Structure

| File | Responsibility |
|---|---|
| `crates/vizdaw-app/assets/icons/standard/`, `angular/` (create) | Copies of the 45 MIT SVGs, byte for byte |
| `crates/vizdaw-app/assets/icons/LICENSE`, `README.md` (create) | The design repo's MIT text; source, tag, commit and "do not edit" |
| `crates/vizdaw-app/src/app_icon.rs` (create) | `AppIcon`: role, set, SVG, stroke rule |
| `crates/vizdaw-app/src/theme.rs` | `icon_stroke` |
| `crates/vizdaw-app/src/bar_items.rs` | `command_icon`, `CommandButtonFace::icon` |
| `crates/vizdaw-gpui/src/icons.rs` (create) | The icon element, its SVG cache, `Face` |
| `crates/vizdaw-gpui/src/registry.rs` | The drawn icons, and `icons` in the tree |
| `crates/vizdaw-gpui/tests/icons.rs`, `icon_names.rs`, `icon_names.txt` (create) | Icons per place; the name baseline |

---

### Task 1: The icon table

**Files:**
- Create: `crates/vizdaw-app/assets/icons/**`, `crates/vizdaw-app/src/app_icon.rs`, `crates/vizdaw-app/tests/app_icon.rs`
- Modify: `crates/vizdaw-app/src/theme.rs`, `crates/vizdaw-app/src/lib.rs` (`pub mod app_icon;`)

**Interfaces:**
- Produces, in `vizdaw_app::app_icon`:
  ```rust
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
  pub enum IconSet { Standard, Angular }
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
  pub enum AppIcon {
      Warning, Problem, Fault, FaultIndicator, Info, Mixer,
      Add, Remove, Confirm, Close, ZoomIn, ZoomOut,
      Audio, DrumGrid, PianoRoll, List, Muted, Loop, Split, DiskSlow,
      Record, Recording, Expand, Collapse, MenuDown,
      Arrow, Pencil, Eraser,
      LeftPane, BottomPane, RightPane,
      SettingsEditing, SettingsKeys, SettingsAudio, SettingsRecording, SettingsAutomation,
      SettingsSurfaces, SettingsAppearance, SettingsPlugins, SettingsCoProducer,
      Eq, Play, Stop, MidiLearn, ReturnToStart, Rewind, FastForward,
      AudioTrack, InstrumentTrack, MidiTrack,
  }
  impl AppIcon {
      pub const ALL: &'static [AppIcon];
      pub fn role(self) -> &'static str;        // "tool.arrow"
      pub fn set(self) -> IconSet;
      pub fn source(self) -> &'static str;      // the SVG text, include_str!
      pub fn of_track(kind: TrackKindRow) -> AppIcon;
      pub fn of_tool(tool: Tool) -> AppIcon;
      /// `source` with every stroke-width w as w × (width × 24 / size) / 1.2; `width` is the theme's stroke in points at `size`.
      pub fn svg(self, size: f32, width: f32) -> String;
  }
  ```
- Produces, in `theme`: `pub struct IconStroke { pub s16: f32, pub s24: f32, pub s32: f32 }` (as `Radius`), `Theme.icon_stroke` (JSON `iconStroke`), and `IconStroke::width(&self, size: f32) -> f32`: `s16·size/16` to 16, linear to 24, linear to 32, then `s32·size/32`.

**The files** (copy with `git -C /Users/lattawb/workspace/symbiotic-design show 0.2.3:icons/<set>/<name>.svg`):
- standard (29): `add alert-circle appearance bottom-pane check chevron-down close collapse drive-warning drum-grid envelope eq eraser expand info left-pane link list loop midi-learn mixer oscillator pencil pointer right-pane speaker-off split-stacked surfaces warning`. (`empty` was only for "Editor Closed".)
- angular (16): `audio fast-forward fault fault-indicator piano-roll play record recording remove return-to-zero rewind settings-audio settings-keys stop zoom-in zoom-out`.

Role to file where the names differ: `status.problem` alert-circle, `status.audio-muted` speaker-off, `status.disk-slow` drive-warning, `edit.confirm` check, `nav.down` chevron-down, `view.split` split-stacked, `tool.arrow` pointer, `slot.source` oscillator, `control.link` link, `editor.envelope` envelope, `mixer.eq` eq, `input.audio` (ang) audio.

- [ ] **Step 1: Write the failing tests** (`tests/app_icon.rs`):

```rust
#[test]
fn the_sets_are_the_owners() {
    use AppIcon::*;
    let angular = [Fault, FaultIndicator, Remove, ZoomIn, ZoomOut, Audio, PianoRoll, Record, Recording, SettingsKeys,
        SettingsAudio, SettingsRecording, Play, Stop, ReturnToStart, Rewind, FastForward, AudioTrack];
    for &i in AppIcon::ALL {
        let want = if angular.contains(&i) { IconSet::Angular } else { IconSet::Standard };
        assert_eq!(i.set(), want, "{i:?}");
    }
    assert_eq!(of_tools(), ["tool.arrow", "tool.pencil", "tool.eraser"]); // Tool::ALL through of_tool().role()
    assert_eq!(SettingsCoProducer.role(), "control.link");
    assert_eq!(InstrumentTrack.role(), "slot.source");
}

#[test]
fn every_copied_file_is_used_and_is_a_house_svg() {
    // Each case's source is one of the files; each file is some case's source.
    // Every file has viewBox="0 0 24 24", stroke="currentColor" and stroke-width="1.2" on its root.
}

#[test]
fn the_stroke_follows_the_theme_and_the_size() {
    let s = theme_or_default("flat").icon_stroke;
    assert_eq!((s.width(8.), s.width(16.), s.width(20.), s.width(24.), s.width(64.)), (0.8, 1.6, 1.8, 2.0, 4.8));
    // Classic Light at 16: 1 pt is 1.5 units; a child's 1.71 keeps its ratio.
    let zoom = AppIcon::ZoomIn.svg(16., 1.);
    assert!(zoom.contains(r#"stroke-width="1.5""#) && zoom.contains(r#"stroke-width="2.1375""#), "{zoom}");
    assert!(!zoom.contains(r#"stroke-width="1.2""#));
}
```

Compare the widths with a 1e-4 tolerance. The written number is rounded to four places with trailing zeros dropped.

- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test app_icon`. Expected: FAIL to compile, "unresolved import `vizdaw_app::app_icon`".
- [ ] **Step 3: Copy the files, the MIT `LICENSE` (whole, from the tag) and write the README** ("Copies of icons from symbiotic-design 0.2.3 (commit fe1e8fe): `icons/standard/` and `icons/angular/`, the owner's own work, MIT licence (LICENSE). The branded glyphs are not here and must not be. Do not edit; update from the source repo."). Check with `diff` against `git show` that each copy is byte for byte.
- [ ] **Step 4: Implement** the enum, the theme field and the functions. Fill `ALL` by hand; `match` without a wildcard, so a new case can't be forgotten in `role`, `set` or `source`.
- [ ] **Step 5: Run** the test and `cargo test -p vizdaw-app --test theme`. Expected: PASS.
- [ ] **Step 6: Commit** `icons: the icon table and the MIT icons it uses`.

### Task 2: Drawing an icon, and the names baseline

**Files:**
- Create: `crates/vizdaw-gpui/src/icons.rs`, `crates/vizdaw-gpui/tests/icons.rs`, `tests/icon_names.rs`, `tests/icon_names.txt`
- Modify: `crates/vizdaw-gpui/src/registry.rs`, `src/lib.rs` (`pub mod icons;`), `src/banners.rs` (the first user, so nothing is dead code: inventory 23–26)

**Interfaces:**
- Consumes: Task 1.
- Produces, in `crate::icons`:
  ```rust
  pub const SIZE: f32 = 16.;
  pub const SMALL: f32 = 12.;
  pub const PLACEHOLDER: f32 = 40.;
  /// `icon` as a `size` square that doesn't shrink, in the text colour where it is drawn.
  pub fn icon(scope: &RegistryScope, icon: AppIcon, size: f32) -> impl IntoElement + use<>;
  /// The SVG drawn at `size` in the current theme, with its atlas key. Cached.
  pub fn svg_for(icon: AppIcon, size: f32) -> (SharedString, Arc<[u8]>);
  ```
- Produces, in `registry`: `#[derive(Debug, Clone, PartialEq)] pub struct DrawnIcon { pub icon: AppIcon, pub bounds: Bounds<Pixels>, pub color: Hsla }`; `Registry::icons(&self) -> &[DrawnIcon]`, cleared with the elements; `RegistryScope::registry(&self) -> SharedRegistry`; `tree()` gains `"icons": [{"icon": role, "frame": {"x","y","width","height"}}]`.

**How it draws:** a `gpui::canvas(prepaint, paint)` sized `size` × `size`, `flex_none`. Paint reads `window.text_style().color`, records the `DrawnIcon`, and calls `window.paint_svg(bounds, key, Some(&bytes), TransformationMatrix::unit(), color, cx)` and drops an error (the cell stays blank, the name stays). The key is `icon:<role>:<set>:<size>:<stroke>`: GPUI's atlas is keyed by it, so a theme with another stroke must give another key. The cache is a `thread_local` map from `(AppIcon, size.to_bits(), appearance::current_index())`. The icon takes no registry index.

- [ ] **Step 1: The baseline, before any drawing code.** `tests/icon_names.rs`, `the_names_are_the_ones_before_the_icons`: for each scene, a heading and one sorted line per element, `role | label | value | enabled | selected` (no IDs, no frames), compared with `icon_names.txt`. `VIZDAW_BLESS=1` writes the file. Scenes: the arrangement; each of the four editors in the detail pane; the Audio Editor with a region and without; the empty detail; the Mix view with an EQ and a VCA; a MIDI strip; the left pane's Sequences view; the problems and rate banners; a waiting learn; the Modify panel; the nine Settings tabs; a bar with the six glyph commands as buttons. Build each with the setups in `tests/{transport,panes,piano_roll,drum_grid,audio_editor,mixer_support,banners,learn_maps,settings_window,modify…}.rs`. Sheets are covered by their own tests, which find every control by name.
- [ ] **Step 2: Bless it once on the unchanged app,** read the file over, and run it again without the variable: PASS. It is never blessed again in this slice. (After a rebase onto slice-10q, add its "Follow" line by hand.)
- [ ] **Step 3: Write the failing tests** (`tests/icons.rs`):
  - `every_icon_draws_ink_at_every_size_in_every_theme`: for each theme, `AppIcon::ALL` and `[12., 16., 40.]`, parse with `cx.svg_renderer().parse_svg(&svg_for(i, s).1)` and rasterise with `render_parsed(&p, SvgSize::ExactSize(size(DevicePixels(n), DevicePixels(n))))` at n = 2 × s. The alpha bytes of `as_bytes(0)` have more than `n / 2` inked pixels, fewer than `n * n`, and the four corners are clear. This is the "parses" test; it needs no window server or GPU.
  - `a_theme_change_gives_another_svg`: `svg_for(Loop, 16.)` under `classic-light` and `flat` differ in key and bytes; back to `classic-light` gives the first pair.
  - `an_icon_takes_the_text_colour_around_it`: a test view with an icon in a div coloured red and one in a child div of another colour; `registry.icons()` has each colour. (In a test file a literal colour is allowed; the scan reads `src`.)
  - `an_icon_takes_no_index`: a scope with control, icon, control gives paths `[0]` and `[1]`.
  - `the_banners_lead_with_their_icon`: each `ProjectBanner` draws its inventory icon to the left of its text, on the same line.
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui --test icons`. Expected: FAIL to compile, no `icons` module.
- [ ] **Step 5: Implement.** `banners::glyph` takes `&RegistryScope` and answers the icon in `colors::dim()`: RateMismatch `Muted`, DiskTooSlow `DiskSlow`, Problems `Problem`, the rest `Warning`.
- [ ] **Step 6: Run** `--test icons`, `--test icon_names`, `--test banners`, `--test control` and the registry's own tests. Expected: PASS, with `icon_names.txt` unchanged (`git diff --exit-code`).
- [ ] **Step 7: Commit** `icons: draw the icons, and pin every control's name`.

### Task 3: The tool pickers

Inventory 1–3; OWNER 3.

**Files:** Modify `crates/vizdaw-gpui/src/arrangement.rs` (`tool_picker`, `bar_button`), `src/drum_grid/mod.rs` (the tool segments). Test: `tests/icons.rs`.

**Interfaces:**
- Produces, in `arrangement`: `pub(crate) const TOOL_SEGMENT: f32 = 34.;` and
  ```rust
  /// As [`bar_button`], showing `icon` alone; `label` is its name and its hover title.
  pub(crate) fn bar_icon_button(id: impl Into<gpui::ElementId>, icon: AppIcon, label: &str, width: f32, on: bool, scope: &mut RegistryScope) -> gpui::Stateful<gpui::Div>;
  ```
  It records exactly what `bar_button(.., on, None, ..)` records. `bar_button_frame` takes its content as a child from both callers.

- [ ] **Step 1: Write the failing tests:**
  - A helper `icon_in(&Registry, role, label) -> Option<AppIcon>`: the drawn icon whose centre lies in that element's bounds. Later tasks use it.
  - `the_tools_are_icons`: in the arrangement and in an open Piano Roll, the buttons "Arrow", "Pencil" and "Eraser" hold `Arrow`, `Pencil` and `Eraser`; each is 34 wide; "Arrow" is selected; a click on "Pencil" makes `d.tool()` `Tool::Pencil` and moves `selected`.
  - `the_drum_tools_are_icons`: "Paint" holds `Pencil`, "Erase" holds `Eraser`.
- [ ] **Step 2: Run** `--test icons tools`. Expected: FAIL, `icon_in` answers `None`.
- [ ] **Step 3: Implement.** Arrow, Pencil and Eraser through `AppIcon::of_tool`, hover title `tool.title()`. The drum segments use `TOOL_SEGMENT`, with "Paint" and "Erase" as titles; delete the drum grid's `TOOL_WIDTH` if nothing uses it.
- [ ] **Step 4: Run** `--test icons`, `icon_names`, `arrangement`, `piano_roll`, `drum_grid`. Expected: PASS. A test that fails because it assumed a picker's old width takes the new one; one that fails on a name means the code is wrong.
- [ ] **Step 5: Commit** `icons: the Arrow, Pencil and Eraser tools`.

### Task 4: The transport bar

Inventory 4–14; OWNER 4.

**Files:** Modify `crates/vizdaw-gpui/src/transport_bar.rs`, `src/record_popover.rs` (`chevron`), `src/icons.rs`, `crates/vizdaw-app/src/bar_items.rs`; and, for the new signature only, the callers of `cluster_button` in `arrangement.rs`, `piano_roll.rs`, `strip_chart.rs`, `drum_grid/mod.rs`, `audio_editor/mod.rs`, `detail_pane.rs`. Tests: `tests/icons.rs`, `crates/vizdaw-app/tests/bar_items.rs`.

**Interfaces:**
- Produces:
  ```rust
  // icons.rs
  pub enum Face<'a> { Text(&'a str), Icon(AppIcon) }
  // transport_bar.rs: as today, but the glyph is a Face, and `help` is a hover title (no tree value)
  pub(crate) fn cluster_button(id: &'static str, face: Face<'_>, label: &str, help: Option<&str>, enabled: bool, background: u32, scope: &mut RegistryScope) -> Stateful<Div>;
  // bar_items.rs (Swift CommandGlyphs)
  pub fn command_icon(id: &str) -> Option<AppIcon>;
  pub struct CommandButtonFace { /* … */ pub icon: Option<AppIcon> }   // None for a stale id
  ```
  `face(id, text, …)` keeps its signature for text buttons and is joined by `face_frame(id, enabled, background)`, which both use.

**Values:**
- Hover titles (`S/TransportItemViews.swift:88-101`): "Return to Start"; "Rewind one bar; hold to wind; ⇧-click: previous marker" and "Fast Forward one bar; hold to wind; ⇧-click: next marker" (off macOS "Shift-click" for "⇧-click"); "Play (Space)" and "Stop (Space)"; "Loop"; "{pane title} ({key})" with the key from `menus::key_text`, and the title alone when the command has no key. Record, Record Options, Click Options and Faults keep theirs.
- `command_icon`: `window.mixer` Mixer, `editors.piano_roll` PianoRoll, `editors.list` List, `editors.drum_grid` DrumGrid, `transport.loop` Loop, `transport.record` Record; else `None`.
- A command button draws its icon, 4 points, then its label. `Shows::measured` adds `SIZE + 4` to its width when it has one, so nothing is clipped or folded late.
- `Piece` widths are otherwise unchanged (`CLUSTER_BUTTON` 32, `LOOP` 48), so every fold test still holds.
- The Loop button in » and the » menu's rows stay text.

- [ ] **Step 1: Write the failing tests:**
  - `command_icons_are_swifts` (bar_items): the six above and `file.save` → `None`; `CommandButtonFace::make("gone.command", ..).icon` is `None`.
  - `the_transport_bar_draws_its_icons`: each of "Return to Start", "Rewind", "Fast Forward", "Play", "Record", "Record Options", "Loop", "Click Options" and the three panes holds its inventory icon; playing, "Stop" holds `Stop` in `state.play`; recording, "Stop Recording" holds `Recording` in `state.record`; with a fault, "Faults" holds `FaultIndicator` in `state.error`.
  - `a_disabled_transport_button_draws_a_disabled_icon`: with no sequence, the icon colour of "Return to Start" is `text.disabled`; with one, it is the button's text colour.
  - `a_command_button_fits_its_icon`: a bar with `window.mixer` and `file.save`: the Mixer button's icon and label lie inside its bounds, and `file.save` has no icon.
- [ ] **Step 2: Run** `--test icons transport` and `cargo test -p vizdaw-app --test bar_items`. Expected: FAIL (no icon; no `command_icon`).
- [ ] **Step 3: Implement.** The other callers of `cluster_button` pass `Face::Text` and `None` until Task 5. `PANE_TOGGLES` holds an `AppIcon` in place of the character.
- [ ] **Step 4: Run** `--test icons`, `icon_names`, `transport`, `record_popover`, `customize_sheet`, `panes`. Expected: PASS.
- [ ] **Step 5: Commit** `icons: the transport bar`.

### Task 5: The editors' bars

Inventory 15–22.

**Files:** Modify `arrangement.rs` (`toolbar`), `piano_roll.rs` (the bar), `audio_editor/mod.rs` (`icon_button`), `drum_grid/mod.rs` (Add Row), `detail_pane.rs` (Close), `sequences_pane.rs` (the foot), `media_pool/mod.rs` (`button` takes a `Face<'static>` for its title). Test: `tests/icons.rs`.

**Interfaces:** Consumes `Face`, `cluster_button`, `icon_in`.

- [ ] **Step 1: Write the failing test** `the_editor_bars_draw_their_icons`: a table of (scene, label, icon): "Zoom Out" `ZoomOut` and "Zoom In" `ZoomIn` in the arrangement, Piano Roll and Audio Editor; "Shorter Rows" `Collapse`, "Taller Rows" `Expand`; "Shorter Waveform" `Collapse`, "Taller Waveform" `Expand`; "Add Row" `Add`; "Close Detail Editor" `Close`; "New Sequence" `Add` at the Sequences view's foot. Take the labels from the modules' own constants.
- [ ] **Step 2: Run it.** Expected: FAIL at the first row.
- [ ] **Step 3: Implement.** Hover title = label where the button had none (Swift's `.help`). The steppers of the Strip Chart and the Drum Grid's velocity stay `Face::Text`.
- [ ] **Step 4: Run** `--test icons`, `icon_names`, `arrangement`, `piano_roll`, `audio_editor`, `drum_grid`, `detail`, `strip_chart`, `sequences_pane`, `media_pool_pane`, `media_pool_window`. Expected: PASS.
- [ ] **Step 5: Commit** `icons: zoom, rows, add and close in the editors`.

### Task 6: The status line, the learn banner and the empty states

Inventory 27–33 (23–26 are in Task 2).

**Files:** Modify `shell.rs` (`status_line` only), `learn_banner.rs`, `arrangement.rs` (No Sequence), `detail_pane.rs`, `drum_grid/mod.rs`, `audio_editor/mod.rs`, `mixer_view.rs` (`unavailable`). Test: `tests/icons.rs`.

- [ ] **Step 1: Write the failing tests:**
  - `the_status_line_and_the_learn_banner_lead_with_an_icon`: `Warning` in `state.warning`, `MidiLearn` in the banner's text colour, each left of its text.
  - `the_empty_states_show_their_icon`: 40 × 40, centred over the title: "No Sequence" `List`, "No Editor Open" `Split`, "No MIDI or Instrument Tracks" and "Choose a Track" `DrumGrid`, "Audio Editor" with no region `Audio`, "Mixer Unavailable" `Mixer`. The icon is in `text.secondary`.
  - `a_small_pane_still_shows_the_empty_text`: "No Editor Open" in the lowest detail pane the window allows: the title's bounds stay inside the pane.
- [ ] **Step 2: Run them.** Expected: FAIL, no icons.
- [ ] **Step 3: Implement,** the icon as the first child of each column or row. A mixer that is only being read again still shows nothing. If the third test fails, the icon is left out when the pane is under 96 points high (pass the pane's height, which the layout already has).
- [ ] **Step 4: Run** `--test icons`, `icon_names`, `detail`, `drum_grid`, `audio_editor`, `mixer`, `learn_maps`, `window`. Expected: PASS.
- [ ] **Step 5: Commit** `icons: the status line, the learn banner and the empty states`.

### Task 7: Track headers, strips and the Modify panel

Inventory 34–44.

**Files:** Modify `track_headers.rs` (`kind_glyph` goes), `controls/menu_face.rs`, `mixer_view.rs` (EQ bypass, New Bus, the menu's check), `input_picker.rs`, `midi_fx.rs`, `modify_panel/mod.rs`. Test: `tests/icons.rs`.

- [ ] **Step 1: Write the failing tests:**
  - `a_track_header_shows_its_kind`: audio `AudioTrack`, instrument `InstrumentTrack`, MIDI `MidiTrack`, 16 × 16 at `place::KIND`, in `text.primary`.
  - `the_strip_draws_its_icons`: a strip menu face holds `MenuDown` at 12 at its right edge; "Bypass EQ of …" holds `Eq` in `state.play`, and "Turn On EQ of …" in `text.disabled`; the new-bus button holds `Add`.
  - `a_chosen_menu_item_has_a_check`: open the automation mode, VCA mode and MIDI destination menus and the input picker: exactly the checked item holds `Confirm`, at 12, left of its title.
  - `remove_and_notice_icons`: "Remove <effect>" and "Remove Condition" hold `Remove`; the Modify notice leads with `Info`.
- [ ] **Step 2: Run them.** Expected: FAIL.
- [ ] **Step 3: Implement.** The EQ bypass keeps its size, its place and its drawn help; the three bars go. `menu_face` is shared with the Modify panel and Settings; all of them take the icon.
- [ ] **Step 4: Run** `--test icons`, `icon_names`, `tracks`, `co_producer_badge`, every `mixer*` test, `inspector_pane`, `channel_strip`, `settings_window`, and `cargo test -p vizdaw-gpui --lib modify_panel`. Expected: PASS.
- [ ] **Step 5: Commit** `icons: track headers, strips, MIDI FX and Select and Modify`.

### Task 8: The sheets, the Media Pool and Settings

Inventory 45–55.

**Files:** Modify `sheets/{bounce,for_daw,export_midi,merge,relink,report,customize_transport}.rs`, `media_pool/mod.rs`, `settings_window/mod.rs`. Test: `tests/icons.rs`.

**Interfaces:** Produces `sheets::for_daw::warning_row(text: &str, scope: &mut RegistryScope) -> AnyElement` (as `error_row`: the icon in `colors::warning()`, the text in the sheet's), used by the Bounce, Export for another DAW and Merge rows.

- [ ] **Step 1: Write the failing tests:**
  - `a_sheets_warning_and_error_lead_with_an_icon`: Bounce with a warning and an error: `Warning` in the theme's warning colour, `Fault` in its error colour. The same for Export for another DAW, Export MIDI's error and Relink's rows. Merge's error holds `Warning` (Swift's, `S/MergeSheet.swift:48`), not `error_row`'s `Fault`.
  - `the_report_and_the_pool_warn_with_an_icon`: the Conflicts heading, whose recorded label is unchanged, and an offline pool row.
  - `the_chosen_command_has_a_check`: Customize Transport.
  - `every_settings_tab_has_its_icon`: for each of `SettingsTab::ALL`, the inventory's icon, centred above the label. On every tab, at the window's own size, the tabs take as many rows as before and the content below the strip is at least as high as before.
- [ ] **Step 2: Run them.** Expected: FAIL.
- [ ] **Step 3: Implement.** `SettingsTab::icon(self) -> AppIcon`. The icon goes above the label, as in a macOS Settings toolbar, so the tabs get no wider; `STRIP_HEIGHT` goes from 72 to 108 (two rows, 18 more each). Report's heading becomes an icon and the heading without "⚠ ".
- [ ] **Step 4: Run** `--test icons`, `icon_names`, `bounce`, `for_daw`, `export_midi`, `aaf`, `merge`, `relink`, `report`, `customize_sheet`, every `media_pool*` and `settings*` test. Expected: PASS.
- [ ] **Step 5: Commit** `icons: the sheets, the Media Pool and Settings`.

### Task 9: No stand-in comes back, and the e2e

**Files:** Modify `crates/vizdaw-gpui/tests/icons.rs`, `crates/vizctl/tests/e2e_gpui.rs` (append at the end).

- [ ] **Step 1: The source scan,** `no_source_file_draws_a_stand_in_glyph` (Swift `theAppUsesNoSystemSymbols`): no code line (comments aside) under `src` has, as a character or an escape in either case, U+25C0, 25B6, 25A0, 25CF, 25E7, 2B13, 25E8, 2304, 2715, 2716, 26A0, 2298, 23F1, 223F, 266A, 266B, 2296, 24D8, 25BF, 25B5 or 25B4. And `every_icon_is_drawn_somewhere`: each `AppIcon` case's name appears in a `src` file of either crate other than `app_icon.rs` (a case used only through `of_track`, `of_tool`, `command_icon` or `SettingsTab::icon` is listed in the test with that function's name). See the first fail by putting one character back, then take it out. Fix any hit that is a real leftover; the inventory's "stays text" characters are not in the list.
- [ ] **Step 2: The e2e,** `gpui_draws_the_icons_over_the_channel`, with no screenshot:
  1. `start_demo`; `ui.tree` of the document window. A helper `icon_at(&tree, label) -> Option<String>` finds the node by label and the entry of `tree["icons"]` whose centre is in its frame.
  2. "Arrow", "Pencil", "Eraser" → `tool.arrow`, `tool.pencil`, `tool.eraser`; "Return to Start", "Rewind", "Fast Forward", "Play", "Record", "Loop" → `transport.return-to-zero`, `transport.rewind`, `transport.fast-forward`, `transport.play`, `transport.record`, `mode.loop`. These are in the cluster and the first items, shown at 1152 points; an item folded into » is added with `ui.set_transport_bar`, as `:1385` does.
  3. `ui.click` on "Pencil" by its ID: "Pencil" is selected, "Arrow" is not, and its icon is still `tool.pencil`.
  4. `ui.theme` to each of the six themes: the same names and the same icons.
- [ ] **Step 3: Run** `--test icons` and the e2e by name on the Mac. Expected: PASS. Also run `gpui_themes_and_the_strip_over_the_channel`, which reads many nodes by name.
- [ ] **Step 4: Run the whole `vizdaw-gpui` suite** once, and `git diff --exit-code` on `icon_names.txt` against Task 2's commit. Expected: PASS and no difference (other than 10q's line after a rebase).
- [ ] **Step 5: Commit** `icons: a guard against stand-in glyphs, and the e2e`.

### Task 10: The docs

**Files:** `docs/testing/manual-checks.md`, `docs/feature-backlog.md`, `docs/superpowers/specs/2026-11-22-parity-checklist.md`, `README.md`. Go by row name. Edit only what is named.

- [ ] **Step 1: Manual checks.** M44 and L51 were free on 2026-12-02 in every local branch (M42, M43, L48, L49 and L50 are taken). Check again: `for b in $(git branch -a --format='%(refname:short)'); do git grep -nE "\| (M44|L51) \||\*\*(M44|L51)\b" $b -- docs; done`.
  - **M44 (Mac):** in each of the six themes, look at the tool pickers (arrangement, Piano Roll, Drum Grid), the transport bar stopped, playing and recording, a disabled Play, the pane toggles on and off, the Mix view with an EQ on and bypassed, the track kinds, the nine Settings tabs, a Bounce error and an empty detail pane. Rest the pointer on the tools and on Loop. Switch to a 1× display if there is one. **Expect:** symbiotic-design's icons, sharp and centred; on, off and disabled can be told apart; each icon-only button says its name on hover. Say if the tools should also show their word (OWNER 3).
  - **L51 (Linux, XWayland):** the same at scale 1 and 2, in two themes, and whether the arrangement's bar fits at the default width with "Follow" and the smaller tool picker. **Expect:** as M44.
- [ ] **Step 2: Backlog.** "GPUI bar menus open submenus on a click, and command buttons draw no icon" loses its second half, with "(icons done in slice 10s)"; its hover half stays. "The MIDI learn glyph in the banner" is struck and marked Done, with the correction that the standard set has `midi-learn`. "GPUI slice 9b: review leftovers": drop "the kind glyph is `text.secondary` where Swift used the label colour". 10q's "Arrangement bar at narrow widths" row, if merged, notes the 108 points the tool picker gave back. Add "Icon design gaps": no track-kind, Co-Producer or armed-record roles of their own in symbiotic-design; track kinds borrow others' icons. Add "Icon licence in packaging": THIRD-PARTY.txt for the GPUI build must carry `crates/vizdaw-app/assets/icons/LICENSE`. Add "GPUI slice 10s: review leftovers" for the reviews' minors.
- [ ] **Step 3: Checklist.** A new section "Icons (missed by the parity audits; slice 10s)" before "Manual checks": one row per task's group (tool pickers, transport bar, editor bars, banners and empty states, strips and headers, sheets and Settings, brand glyphs), Mac cell S10s with the test's name. The brand row stays open. Linux cells stay blank for the controller's post-CI tick.
- [ ] **Step 4: README.md:** in the License section, after the paragraph on the branded icons, add: "The standard and angular icons in `crates/vizdaw-app/assets/icons/` are symbiotic-design's, under the MIT licence."
- [ ] **Step 5: Commit** `docs: the icons`.

### Task 11: The owner's brand glyphs (waits for OWNER 1 and OWNER 2)

**Don't start before the owner has answered both.** The slice is complete and can merge without this task. Written for 1(a) and 2(a); with 1(c), do only the plain half of 2(a). With 2(b), leave `co_producer_badge.rs` alone, add his permission text to it and to `LICENSE`, and drop glyph-10 below.

**Files:**
- Create: `crates/vizdaw-app/build.rs`, `scripts/brand-icons.sh`
- Modify: `crates/vizdaw-app/src/app_icon.rs`, `crates/vizdaw-gpui/src/co_producer_badge.rs`, `scripts/make-gpui-app.sh`, `README.md`, `LICENSE` (only with the owner's approved sentence), the docs of Task 10
- Test: `crates/vizdaw-app/tests/app_icon.rs`, `tests/brand_build.rs` (create), `crates/vizdaw-gpui/tests/co_producer_badge.rs`

**Interfaces:**
- Consumes: `AppIcon::{source, role}`, `icons::icon`.
- Produces: `AppIcon::CoProducerBadge` (role `control.link`, Standard); `app_icon::BRANDED: bool` (from `build.rs`); `AppIcon::source` answers the embedded glyph for `Loop` (glyph-40), `SettingsAutomation` (glyph-05) and, in the brand build, `CoProducerBadge` and `SettingsCoProducer` (glyph-10: one mark, as Swift kept the two alike), else the MIT icon. `SMALL` is the badge's side; `co_producer_badge::{SIDE, LABEL}` are unchanged.

**The rules:**
- `build.rs` (std only) writes `OUT_DIR/brand.rs`: `pub const BRANDED: bool` and `pub fn glyph(n: u8) -> Option<&'static str>`. It prints `cargo:rerun-if-env-changed=VIZDAW_BRAND_ICONS` and `rerun-if-changed` per file.
  - Unset or empty: `false` and `None`. Nothing else is looked at, and no path is guessed.
  - Set: `glyph-05.svg`, `glyph-10.svg` and `glyph-40.svg` must each be a regular file of at most 64 KB, starting with the house root element (`viewBox="0 0 24 24"`, `stroke-width="1.2"`). Otherwise the build panics with the variable, the file's name and the reason.
- `scripts/brand-icons.sh <out-dir>`: takes the checkout from `VIZDAW_BRAND_SOURCE`, else `../symbiotic-design` beside the repo root. Checks that `0.2.3^{commit}` is `fe1e8fe8b6e1cf047695fa0a9b6bbb350e904a22`, then writes the glyphs (05, 10, 40 and 39 for the app's icon) with `git show`, so an edited working tree can't leak in. Exit 3 when there is no checkout. It never uses the network and never writes to the checkout. The out-dir must be under `target/`.
- `make-gpui-app.sh`: with `VIZDAW_NO_BRAND=1`, no brand. Otherwise it runs the script into `target/brand-icons` and exports `VIZDAW_BRAND_ICONS`; on exit 3 it prints "standard icons only: no symbiotic-design checkout" and goes on, unless `VIZDAW_REQUIRE_BRAND=1` (a release), when it stops. The branded build also makes the app's icon from glyph-39 with `scripts/make-icon.swift`, as `make-app.sh:56-66` did, and adds `CFBundleIconFile`.
- `co_producer_badge::badge` becomes a `SIDE` square holding `icon(scope, CoProducerBadge, SIDE)` in the accent, with the same `scope.control("image", LABEL, true)`. The circles' coordinates go.

- [ ] **Step 1: Write the failing tests:**
  - `a_plain_build_has_the_mit_icons`: skipped when `BRANDED`; `Loop.source()` is the copied `loop.svg` and `CoProducerBadge.source()` is `link.svg`.
  - `brand_build.rs` includes `build.rs` as a module (`#[path = "../build.rs"]`) and calls its `fn generate(dir: Option<&Path>) -> Result<String, String>`: `None` gives `BRANDED: bool = false`; a temporary folder of **made-up squares** named as the glyphs gives `true`; a missing file, a directory in its place, a 65 KB file and a text file each give an error that names the file.
  - `co_producer_badge.rs`: `the_badge_draws_the_icon`: the image holds `CoProducerBadge` in the accent, 12 × 12, on a header and a strip. The file's existing four tests stay as they are.
- [ ] **Step 2: Run them.** Expected: FAIL to compile.
- [ ] **Step 3: Implement.** `AppIcon::ALL` gains the case, so Task 1's and Task 2's tests cover it.
- [ ] **Step 4: Run** the three files, `--test icons`, `icon_names` (unchanged), and `cargo metadata --locked --offline` (the lockfile is the same). Then, on the owner's Mac only, `scripts/brand-icons.sh target/brand-icons` and `VIZDAW_BRAND_ICONS=$PWD/target/brand-icons cargo test -p vizdaw-gpui --test icons`: the ink test passes with the real glyphs. Expected: PASS.
- [ ] **Step 5: Check nothing reserved is in the diff:** `git diff next --stat` has no `glyph-*.svg`, and `grep -nE "CIRCLES|RADIUS" crates/vizdaw-gpui/src/co_producer_badge.rs` prints nothing.
- [ ] **Step 6: The words.**
  - `LICENSE`, if the owner approves: after "…SymbioticBrand library, containing parts covered by the terms of its ASSETS-LICENSE" add a sentence: "In this permission, the SymbioticBrand library includes SymbioticAudio's branded glyph files from the symbiotic-design repository, in any form."
  - README's Build section: plain builds have the standard icons; the two variables; forks need do nothing.
  - Task 10's checklist row, and M44 gains "Loop, Settings › Automation, the badge and the Dock icon show the owner's glyphs in the build from `make-gpui-app.sh`".
- [ ] **Step 7: Commit** `icons: the owner's glyphs in official builds`.

## Not in this slice

- Any new drawing, or a change to symbiotic-design. Missing roles go to the backlog, and the owner decides.
- Icons where Swift showed text (the list under the inventory), the tools aside.
- Hover opening of the bar's submenus, and the MIDI FX settings' controls (their own rows).
- Rewriting git history for the badge (OWNER 2).

## Outcome

Eleven tasks (5073232e plan commit; implementation 292a1cd2..9dbdd9fd, then 3f87054e and this docs commit). The order was 1 to 9, 11, 10. `next` was merged in at 9802557c, 8df58246, 5619f0ac and 66ed7d47, the last before the docs and with docs changes only. A preflight found F1-F20 before Task 1. Tasks 1, 2, 4 and 11 had a review by a subagent, with nothing Critical or Important and no fix round. The controller read the diffs of Tasks 3 and 5-9.

Every place of the inventory has its icon but **row 40**: the GPUI app has no "Destination of ‹track›" menu on the left pane's MIDI strip (backlog; slice 10r, Task 11). Beyond the inventory, the notes of the Import Stems Folder sheet, which came in by a merge, use the shared icon rows.

**The owner's decisions (2026-12-02), as built:**

- **OWNER 1: (a).** The owner's glyphs are used in official builds, built in from a folder outside the repo. `LICENSE`'s section 7 is taken to cover shipping them (ruling 2 below has the gap in its words).
- **OWNER 2: (a),** the recommendation; the owner was told that the controller goes with it. The badge is glyph-10 in brand builds and the standard link elsewhere. Its coordinates are out of the tree (F7).
- **OWNER 3 and 4:** the tools and Loop are icons only.

**The controller's rulings, with their cost if wrong:**

1. The preflight's recommended rulings of F1-F5 and F9-F20 override the plan's text. Cost: rework in the named task. The ones that changed what was built:
   - F1 and F4: one names baseline for both platforms. A line has the element's path, in tree order; the Settings scenes have the tab strip only. Cost: a renamed control in a Settings tab's body is left to the `settings_*` tests.
   - F2: Task 2 waited for slice-fixes in `next`, and the registry has one `registry()`. Cost: the wait.
   - F3: the glyph check is in `crates/vizdaw-app/build/brand.rs`, with `Option<&str>` constants. Cost: none, a file layout.
   - F5: `plain_source()`, and an atlas key by case, not by role. Cost: none.
   - F10: the tests ask for an icon by name and hold the whole table. Cost: a few lines of tests.
   - F11: the bypassed EQ takes the transport bar's disabled colour. Cost: one line.
   - F13: one hover title an element. Cost: none.
   - F14: one `tests/icon_support`. Cost: none.
   - F16: Merge's error is all in the warning colour, as Swift's was. Cost: one colour.
   - F17: the shared menu face and menu rows take the icon wherever they draw; a "✓" in a title stays. Cost: a mixed look in some menus (backlog).
   - F18: Settings › Co-Producer is 724 high, so that its window stays as high as it was. Cost: the last rows on a full tab (backlog).
   - F19: the Linux and release packaging are not in this slice. Cost: a release with the standard icons, if the backlog row is forgotten.
2. F6: `LICENSE` is not touched. The owner is told that its words name only the SymbioticBrand library. Cost: an owner edit to `LICENSE`.
3. F7: the badge's coordinates leave the tree, also from slice 10l's plan, and the git history stays. The owner was told on 2026-12-02 and has not objected. Cost: a later rewrite is no harder than now.
4. F8: Settings › Co-Producer keeps the standard link icon in every build. Cost: one line in `source()`.
5. Order: Task 1 before slice-fixes was in `next`, Task 11 before Task 10. No cost was stated.
6. Task 9's scan: the stems sheet's "◀ beat" and "beat ▶" stay text, as "◀ Song" does. They are accessible names. Cost: a listed exception by file and text.
7. After Task 11's review: `brand-icons.sh` also sets `GIT_ALLOW_PROTOCOL=none` (3f87054e), which keeps an older git from fetching. Cost: one line. The other script minors are in the backlog.

**Found on the way and fixed:** the badge's coordinates were also in slice 10l's plan (Task 11). Settings › Co-Producer had no test that its fullest state fits; it has one (Task 8).

**Not run or not verified:**

- **Linux:** nothing of this slice has run there yet. `icon_names.txt` was made on the Mac and read for platform differences; only the CI run can confirm it. The checklist's Linux cells wait for that run.
- **By eye:** nobody has looked at the icons, on any platform: M44 and L51 are open. The tests check the frames, the colours and that every icon has ink. No test sees a hover title shown.
- **`make-gpui-app.sh` as a whole** has not run with the brand step: its steps were run one by one, on a stand-in bundle. Not checked: the signing after the app's icon goes in, and the app itself.
- **`brand-icons.sh`** ran on the Mac only (bash 3.2, git 2.54). That an older git refuses the fetch was not tried.
- **The brand build** (in Task 11, on the Mac): `app_icon`, `brand_build`, `co_producer_badge`, `icons` and `icon_names` passed with the real glyphs, and clippy was clean. The full suites were not run in it.
- **The plain build:** the suites of `vizdaw-app` and `vizdaw-gpui` passed at 9dbdd9fd (3485 tests, macOS). On the last merge (66ed7d47) fmt and workspace clippy are clean, and `icon_names`, `icons`, `stems` and `app_icon` passed. The other crates' suites were not run in this slice's tasks.
- **The e2e:** `gpui_draws_the_icons_over_the_channel` and `gpui_themes_and_the_strip_over_the_channel` passed on macOS before 0cea8c5b was committed. The full e2e suite was not run in this slice's tasks.

**Left out, with backlog rows:** "Icon design gaps", "Icon licence in packaging" (**needed before 27.1.0 ships**: the GPUI app carries no `THIRD-PARTY.txt` yet), "Brand glyphs in release and Linux packaging", "The left strip's Destination menu", "Escape doesn't close the mixer strips' own menus", and the reviews' minors in "GPUI slice 10s: review leftovers".
