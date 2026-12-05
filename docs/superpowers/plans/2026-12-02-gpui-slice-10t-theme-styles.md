# GPUI Slice 10t: The Theme Styles Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Each of the six themes looks in the GPUI app as it did in the Swift app, Console first: its panels, bands, knurled knobs, ridged caps, engraved-style legends and lit readouts come back.

**Architecture:** `vizdaw-app` gains the missing theme data (`type`), the label-case rules and the band-aware strip grid. `vizdaw-gpui` gains `controls/relief.rs` (a control as a list of layers, computed from the theme with no window, then painted as quads) and `legend.rs` (fonts). Faders, knobs, panels, number boxes and readouts draw from them. Nothing changes in the accessibility tree.

**Tech Stack:** Rust, the pinned GPUI (`linear_gradient`, `paint_quad`, `paint_svg`, `FontFeatures`). No new crate; `Cargo.lock` doesn't change.

**Spec:** the owner's report of 2026-12-02 ("console theme doesn't look the same as it did in Swift, it lost a lot of the 'analog' feel"); slice 9b's deferral (`2026-11-26-gpui-slice-9b-themes.md:8`); and the Swift app at the tag `swift-parity-baseline`. `S/` is `app/Sources/VizDAW/`, `M/` is `app/Sources/VizDAWAppModel/`, `E/` is `app/Sources/VizDAWEditors/`. `D/` is `Sources/SymbioticControls/` in `/Users/lattawb/workspace/symbiotic-design` at tag 0.2.3. Read with `git show "swift-parity-baseline:<path>"` (quoted: zsh) and `git -C /Users/lattawb/workspace/symbiotic-design show 0.2.3:<path>`.

## What was checked in the code

- **Licence.** `D/` is MIT: `LICENSE` covers code and design tokens, and `ASSETS-LICENSE` lists no file of `D/`. Nothing this slice needs is reserved. `controls/knob.rs` and `fader.rs` are already ports of it.
- **Only Console has a relief.** Every `relief.*` and `band.*` token is fully transparent in the other five themes, and only Console's `knobFinish` is `shaded`.
- **No theme uses `numberFamily: serif` or `legendFamily: serif`.** Both stay undrawn until user themes exist.
- **Swift never drew a strip tile.** 9b's "strip tile" comes from the token's description. In Swift `style.tile` was read in one place only: the transport readouts (`M/TransportReadouts.swift:114`). So Flat's loss is in the transport bar, not in the strips.
- **Swift never read `style.corners`;** the radius tokens decide. GPUI's `appearance::corner` gives the same result in all six.
- **Meters match Swift already.** Swift had no segments, peak hold or glass.

### The inventory

GPUI lines are at `e4efc266`; files are in `crates/vizdaw-gpui/src/`. **"9b" says whether the 9b deferral covered it. "NO" is a difference nobody had written down as deferred** ("leftover": it is in the backlog's "GPUI slice 9b: review leftovers").

| # | Token | Swift drew | GPUI draws now | 9b | Task |
|---|---|---|---|---|---|
| | **Console first** | | | | |
| 1 | `relief.panelTop/Bottom` | **Console:** a vertical gradient `#33363B`→`#25272B` over each strip (`S/ChannelStrip.swift:222-241`). Others: `surface.raised` | `mixer_view.rs:2121` `panel`: flat `surface.raised`, so Console's strips are a lighter, plain grey `#45484E` | NO | 5 |
| 2 | `style.panelBands`, `band.*` | **Console:** EQ, inserts, MIDI FX and pan on dark blue `#1D2738`, sends on `#3C3F45`, the strip's full width, 4 pt above and below (`S/ChannelStrip.swift:175-188,1142-1158`, `S/MidiStripCells.swift:44-49`) | `mixer_view.rs:2156` `strip`, `midi_strip.rs`: nothing | yes | 5 |
| 3 | `style.capStyle` `ridged`, `relief.cap*` | **Console:** hard shadow 1.5 pt below the cap, cap gradient, eight ridges each with a light edge, no outline, value line (`D/Fader.swift:195-233`) | `controls/fader.rs:193`: a flat outlined cap | yes | 3 |
| 4 | `style.knobSkirt` `knurled`, `relief.*` | **Console:** skirt shaded highlight→clear→shadow, 48 knurls, cap gradient, cap rim (`D/Knob.swift:252-296`) | `controls/knob.rs:150`: flat discs | yes | 4 |
| 5 | `knobSkirt`, `control.*` | **Console:** no value arc; the cap in the function's colour (pan yellow, send green) with the pointer (`S/ChannelStrip.swift:1100`) | `controls/knob.rs:170-179`: grey cap, coloured arc | NO | 4 |
| 6 | `style.legendFamily` `technical` | **Console:** strip, kind, group, VCA and MIDI strip names in DIN Alternate (`D/Palettes.swift` `themedLabelFont`) | `mixer_view.rs:2497,2559`, `vca_strip.rs:137,187`, `midi_strip.rs:156,169`: the system font | yes | 6 |
| | **Labels and type** | | | | |
| 7 | `style.labels` | The same names in capitals in **Console, Symbiotic, EG13**, lower case in **Flat** (`S/ChannelStrip.swift:1106`) | As typed in every theme | yes | 6 |
| 8 | `labels` `condensedCaps` | **Symbiotic, EG13:** the same names in a condensed face | The system font | yes | 6 |
| 9 | `style.labels` | Headings "inserts", "sends", "midi fx" and the readouts' labels in lower case in **Flat**, capitals elsewhere (`M/TransportReadouts.swift:138`) | `mixer_view.rs:2641`: always capitals; `transport_bar.rs:1329`: "Bar", as written | yes | 6, 7 |
| 10 | `type.*` | Strip name 13 semibold; heading 10 semibold; PRE chip and VCA offset 10; track name 13 medium; track rows 11 (**Flat** semibold, **Symbiotic** bold, others medium); track toggles 10 bold | Not parsed. Name 12, heading 9, chip 9, offset 9 (`mixer_view.rs`); track name 14 regular, rows and toggles 12 regular (`track_headers.rs:863,896,915`) | NO | 2, 6, 8 |
| 11 | digits (`E/EditorTheme.swift:189`) | Number boxes, readouts, DSP Load, the loop pass and the VCA offset in digits of one width | Proportional digits, which jitter; the pass in a font Linux lacks (`transport_bar.rs:937`) | NO | 4, 7 |
| | **Boxes, readouts, edges** | | | | |
| 12 | `surface.separator` **alpha** | Hairlines at the token's own alpha: **Studio Dark** white at 12 %, **Console** black at 70 %, **EG13** black at 20 % | `strip_palette.rs:187`, `transport_bar.rs:256`, `arrangement.rs:123` and five more drop the alpha: **Studio Dark has solid white lines round every strip, box and menu, EG13 solid black ones** | NO | 1 |
| 13 | `readout.*` | Number box edge: `readout.text` at 35 % (`S/ChannelStrip.swift:1161`) | `controls/number_box.rs:394`: at full strength (solid amber in **Console**, black in the light themes) | NO | 4 |
| 14 | `readout.*` | A number box being typed in keeps the readout's fill and digit colour (`S/ChannelStrip.swift:1123`) | `number_box.rs:378`: `surface.raised`, then `text_input.rs:732`'s field colours: the lit box goes plain | NO | 4 |
| 15 | `style.tile` `tile`, `type.title` | **Flat:** readouts are accent-blue tiles, each a bar item of its own, the bar's spacing apart (the look's 4 pt `gap` spaced boxes only inside one view; see row 16), with 20 pt light digits (`M/TransportReadouts.swift:114`, `E/TransportReadoutsView.swift:143`) | `transport_bar.rs:1311` `readout`: grey boxes, 16 pt regular | yes (as "tile") | 7 |
| 16 | `readout.*`, `type` | **Others:** each readout a box of its own in the readout colours with a 1-pt `surface.separator` edge round it, the bar's spacing apart; 15 pt semibold digits. **Corrected 2026-12-03** (this row first said "one LCD group … hairlines between boxes"): `TransportReadoutsView` can hold several boxes in one edged group (`E/TransportReadoutsView.swift:199-217`), but the bar makes one view per item, `TransportReadoutsView(document: document, boxes: [b], size: item.size)` (`E/TransportRowView.swift:136`), so no group ever spans two readouts | Four separate boxes with no edge, 16 pt regular, in a fixed 84 pt that clips "999:59.999" | NO | 7 |
| 17 | readout size | `bar:small` draws body digits, `bar:large` title digits (`E/TransportReadoutsView.swift:143`) | `transport_bar.rs:1311` ignores the saved size, so the Customize sheet's Small and Large do nothing | NO | 7 |
| 18 | `radius.m` | Panel corner 6 | `mixer_view.rs:121` `PANEL_RADIUS` 5 | NO | 5 |
| 19 | `capStyle` `flush` | **Flat:** no outline on the cap | `fader.rs:191-201`: a white outline | yes | 3 |
| 20 | indicator | A capsule with round ends, 0.42 of the cap long (`D/KnobGeometry.swift`) | `knob.rs:182-190`: square ends, and shorter by its own width, in every theme | NO | 4 |
| 21 | `text.disabled` | Bypassed slot dot, disabled send's name, unlit VCA mark (`S/ChannelStrip.swift:790`, `S/VcaStrip.swift:236`) | `text.secondary`, two of them at half alpha (`mixer_view.rs:1784,2428,3244`) | NO | 6 |
| 22 | strip colour | **Every theme:** an arrangement region and the Audio Editor's region are filled with their track's strip colour (`E/EditorTheme.swift:33`, `E/ArrangementView.swift:206,238`, `E/AudioEditorCanvas.swift:423`) | `arrangement.rs:1980`, `region_drawing.rs:327`, `audio_editor/canvas.rs:776`: `graph.fill` everywhere. The Piano Roll's strip is untinted in Swift too | leftover | 8 |

**What matters most per theme.** Console: 1–6, 12–14, 16. Flat: 7, 9, 15, 19. Studio Dark: 12. EG13: 8, 12, 16. Symbiotic: 7, 8, 16. Classic Light: 13, 16, and 22, which touches all six.

**Not differences of style, so not here:** system controls Swift took from the system (buttons, checkboxes, menus); the `shadow_md` under GPUI's menus, which stands in for system menu shadows; icons (slice 10s); region names in the arrangement; the title bar following the system's light or dark mode (the last two are in the backlog).

## What the pinned GPUI can draw

| Swift | GPUI at `f4fe0be1` | Used here |
|---|---|---|
| Two-stop linear gradient in a round rect or circle | Yes: `linear_gradient(180., from, to)` as a quad's background, in sRGB, dithered, on Metal and wgpu. 180° runs top to bottom | Panel, caps |
| Three-stop gradient (highlight, clear, shadow) | No: two stops only | Two quads of the same shape: highlight 0 → its own clear at 0.5, and shadow's clear at 0.5 → shadow at 1. Stops clamp outside their range, so it is the same picture |
| Offset hard shadow | Yes, as a quad | The cap's shadow has no blur in Swift, so `BoxShadow` isn't needed |
| 48 knurl lines, 0.75 pt | Paths: yes, but tessellated every frame | Two SVG masks (light and dark teeth) through `paint_svg`, cached in the sprite atlas, each tinted with its relief token |
| Lines at fractional places (ridges at 42/11 pt) | Quads snap to whole device pixels; borders are at least 1 px | Ridges are placed symmetrically about the value line, rounded to the device pixel. At 1× a 0.75 pt line is 1 px |
| Round line caps | Yes: `PathBuilder.style` is public; set `start_cap` and `end_cap` to `LineCap::Round` | The indicator |
| Monospaced digits | `FontFeatures` `tnum` on both platforms | `legend::digits` |
| `Font.width(.condensed)` | **No.** `Font` has no width, and the matcher asks for normal width, so condensed faces inside a family can't be reached | A family that is condensed by itself (below) |
| Missing family | GPUI falls back through its own list (a code font first), **not** to the window's font | Ask `all_font_names()` first; set no family when none is there |

**The fonts** (first one installed; else the window's own font):

| Legend | macOS | Linux |
|---|---|---|
| Technical (Console) | DIN Alternate, as Swift: ships with macOS, one bold weight | D-DIN, Barlow; else the system sans, bold, in capitals (Swift's own fallback) |
| Condensed caps (Symbiotic, EG13) | Avenir Next Condensed: ships with macOS. Swift's condensed system face can't be reached | Roboto Condensed, Ubuntu Condensed, Nimbus Sans Narrow; else the system sans in capitals |
| Digits | the system font with `tnum` | the same; a font without `tnum` nearly always has even digits |

**GPUI can't match:** the condensed system face; sub-pixel ridges and knurls at 1×; the exact Linux face.

## Owner decisions

**No task waits.** Each has a default the tasks follow.

- **OWNER 1: the condensed face on the Mac.** Recommended and planned: Avenir Next Condensed. The alternatives are the system face in plain capitals, or DIN Condensed (bold only). Changing it is one line in `legend.rs`. Decide on the screenshots.
- **OWNER 2: bundle fonts for Linux?** Without it a Linux desktop shows Console's legends in its own sans. Recommended: **not in this slice**; look at L52 first. If he wants it, a DIN-like and a condensed font under the SIL OFL can ship in the app (`TextSystem::add_fonts`), with the licence of the exact files checked then.
- **OWNER 3: region colours (row 22).** In the plan, because Swift did it in every theme and he asked for it there. It is Task 8 alone, so it can be dropped.

## Rulings

1. **Swift's values win,** token by token. Where GPUI can't, the table above says what is drawn.
2. **The drawn text changes, the recorded text doesn't.** Case and font apply to the `.child(…)` text only. `scope.control(…)` keeps the name as typed, and element paths don't move.
3. **A solo-muted strip is dimmed in every theme, Console too.** Swift dimmed the panel's fill alone to 0.5 (`S/ChannelStrip.swift:230`) and painted the opaque gradient over it, which hid the dimming in Console. **Amended after the screenshots (2026-12-03):** the panel alone at 0.5 is a contrast of 1.06 to 1.13 against a playing strip's in the six themes, so the whole strip (panel, bands, controls, legends; not its edge) takes Swift's 0.5 (`mixer_view::SOLO_DIMMED`): the name then differs from a playing one's by 2.69 (Studio Dark) to 4.73. Tests: `a_solo_muted_strip_is_dimmed_in_every_theme`, `a_dimmed_legend_stands_apart_from_a_playing_one`.
4. **Bands follow the strip's own rows:** a strip without sends has no sends band, and the 5 pt between rows stays panel.
5. **Readouts keep GPUI's 8 pt side padding** (Swift: 12), so the bar doesn't fold sooner than it must. Their width is the widest text in the theme's font.
6. **Each readout is a box of its own** (corrected 2026-12-03 from Swift's source; this ruling first said "a run of neighbouring readout pieces is one group"): Swift's bar made one `TransportReadoutsView` per item with `boxes: [b]` (`E/TransportRowView.swift:136`), so each box has its own 1-pt `surface.separator` edge in a lit theme and none in a tile theme, and neighbours stand the bar's gap apart, as any two items (Swift: the row's `theme.spacing.m`; GPUI's bar keeps its `GAP`, 8, for every item). Each stays one `text` element.
7. **Type sizes outside the strips, the track headers and the readouts stay,** sheet titles included (Flat's were 20 light). They go to the backlog.
8. **The relief is drawn only where its tokens aren't clear** and, for knobs, where `knobFinish` is `shaded`. No code asks for a theme by name.
9. **The other four themes' knobs keep their arc** and change only by row 20.

## Global Constraints

- **Names.** The list of vendor and product names the repo bans is in slice 10s's Global Constraints ("No brand names"). It applies to every file, commit message and report here. Font family names in `legend.rs` are data the platforms require. The owner's "symbiotic-design" is allowed in assets, licence text, docs and comments, never in UI text.
- **The design repo is read-only:** `git show 0.2.3:<path>`, never a checkout, build or commit there. Nothing from `ASSETS-LICENSE`'s list enters this repo. Port from `D/` only, and say "ported from symbiotic-design 0.2.3, MIT" in the module comment.
- **Theme tokens only.** `no_source_file_keeps_a_colour_literal` (`tests/theme_editors.rs`) and `no_chrome_file_keeps_a_colour_literal` stay green, with no new exception.
- **The tree doesn't change.** Labels, roles, values, enabled state and element indices stay as they are. After 10s, `tests/icon_names.txt` has no difference.
- **No per-frame work that isn't drawing:** no font lookup, SVG text or token parsing in a paint.
- **Every cargo command runs under a process-group alarm,** with `export PATH="$HOME/.cargo/bin:$PATH"`:
  ```
  CARGO_BUILD_JOBS=4 perl -e '$t=shift;$p=fork;if(!$p){setpgrp(0,0);exec @ARGV}$SIG{ALRM}=sub{kill 9,-$p;exit 142};alarm $t;waitpid($p,0);exit($?>>8)' 3000 cargo test -p vizdaw-app
  ```
  1500 seconds for one test target or `cargo fmt`; 3000 for a crate's full tests, the workspace clippy and the e2e. Exit 142 is a hang to diagnose, never a pass. Never kill a process you did not start. Run every suite in the foreground.
- **Write the failing test first** and see it fail for the stated reason.
- **Before every commit,** under the alarm: `cargo fmt --all -- --check` (CI stops there); `cargo clippy --workspace --all-targets -- -D warnings`; the tests the task names. No `#[allow(dead_code)]` waiting for a later task.
- **Linux CI** runs the GPUI tests and the e2e in a 1152×720 window. Where GPUI's test platform paints nothing, tests read the layers; only `mixer_pixels.rs` renders, on the Mac.
- **No GUI or screen-control tools for implementers,** and no screenshots to the owner before Task 9. Never launch the app against the real home directory.
- **Disk:** when `df -h .` shows less than 20 GB free, `cargo clean -p vizdaw-gpui -p vizdaw-app` first.
- **Review pace (owner):** review loops fix only crashes, data loss and wrong overwrites. Here a changed accessible name, text under its contrast floor and a missed performance budget also count. The rest goes to the backlog.
- Never commit `.DS_Store`, `.superpowers/` or `target/`. Don't push.
- **Commit trailers:**
  ```
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01QPzFTS3DgR5v1Njo5p5jh7
  ```

## The performance budget

The mixer redraws while any meter moves, so every layer is paid for at 60 Hz. The M1 measurement (slice 6a: release build, 1440×900, 64 strips metering, 12 drawn) was 60.0 fps, 0 dropped in 605 frames, build p50 3.2 ms, p99 6.3 ms, max 7.7 ms.

- **Checked by tests on every run** (Tasks 3 and 4). In Console a fader is at most 41 quads (Classic Light today: 21). A knob is at most 5 quads, 2 sprites and 1 path (today: 2 quads and 3 paths). A panel adds at most 5 quads.
- **Measured by the controller** (Task 9), with `VIZDAW_FRAME_STATS=meters` and the `frames` object of `state.get windows` (`frame_stats.rs`), same scene as M1, on the Mac mini with no CI job running. First on the merge-base in Classic Light and Console, then on the branch in all six themes; at least 600 frames each, after one discarded read.
  - **Pass:** 0 dropped; `build_ms` p99 ≤ 8.0 and p50 at most 1.0 above the merge-base's same theme, in every theme.
  - The first frame after switching to Console, Symbiotic or EG13 (the font list is read once) is under 100 ms.
  - `build_ms` is CPU time from render to paint end. GPU cost shows only as dropped frames.
- **If it misses,** in this order: the ridges become one pair of SVG masks, as the knurls; the fader's ticks become one mask; the panel and its bands become one element.

## Overlaps and order

**Best order: slice-10q, then 10s (icons), then this.** Then find places by name, not by line. While 10s runs, only Tasks 3 and 4 can be built beside it: it doesn't touch `controls/{fader,knob,number_box}.rs`.

| File | slice-10q | 10s (icons) | This slice |
|---|---|---|---|
| `arrangement.rs`, `region_drawing.rs` | **Yes, much**: handles, the gain line, Follow | Tool pickers, zoom | Task 1 (`separator()`), Task 8 (fills) |
| `region_strip.rs`, `audio_editor/canvas.rs` | **Yes** | No | Task 1, Task 8: one line each |
| `mixer_view.rs`, `controls/menu_face.rs`, `midi_fx.rs` | No | EQ bypass, +, ✓, the menu arrow | Tasks 1, 5, 6: other lines |
| `transport_bar.rs` | No | **Task 4**: `Face`, `cluster_button`, `Shows::measured` | Task 7: `readout`, `readout_width`, `Shows` |
| `track_headers.rs` | No | The kind icon's colour and size | Task 8: text sizes |
| `vizdaw-app/src/theme.rs` | No | `icon_stroke` | Task 2: `type_scale`, label rules |
| `tests/theme_editors.rs`, `lib.rs` | A line each | A line each | A line each |
| `docs/` | Its last task | Its Task 10 | Task 10: add rows only |

- **slice-fixes** is in `core-engine` and its tests: no shared file.
- **slice-stems** is in `core-io` now. Its sheet comes later and shares only `docs/`.
- `slice-wav` is already merged.

## Review Focus

1. A name drawn in capitals reaches the tree, the rename field, a tooltip or a menu in capitals. Task 6 (`the_tree_is_the_same_in_every_theme`, `a_rename_starts_from_the_typed_name`).
2. The theme is switched while strips are showing: a kept font, SVG or row height from the old theme. Task 5 (`switching_to_a_banded_theme_moves_the_rows_at_once`), Task 6 (`the_font_follows_the_theme`).
3. A legend font isn't installed and GPUI falls back to a code font. Task 2 (`a_missing_family_is_never_set`).
4. A short pane in Console: banded rows are taller, so the strip must scroll rather than overflow. Task 5 (`a_short_mixer_scrolls_in_a_banded_theme`).
5. A long readout or a customised bar at 1152 pt: text cut, or Play folded away. Task 7 (`the_widest_readout_fits_in_every_theme`).

## File Structure

| File | Responsibility |
|---|---|
| `crates/vizdaw-app/src/theme.rs` | `TypeScale`, `Theme::legend`, `Theme::heading`, `Theme::has_relief` |
| `crates/vizdaw-app/src/mixer/layout.rs` | `BandShade`, `band_of`, `banded`, `BAND_PADDING` |
| `crates/vizdaw-app/src/transport.rs` | `ReadoutLook` |
| `crates/vizdaw-gpui/src/legend.rs` (create) | Which family a theme's legends take; type styles and digits on an element |
| `crates/vizdaw-gpui/src/controls/relief.rs` (create) | `Layer`, the shading layers, the knurls' SVG, `paint` |
| `crates/vizdaw-gpui/src/controls/{fader,knob,number_box}.rs` | Their layers, from the theme |
| `crates/vizdaw-gpui/src/strip_palette.rs` | `separator` with its alpha, `text_disabled` |
| `crates/vizdaw-gpui/tests/theme_styles.rs` (create) | Every style per theme |

---

### Task 1: Hairlines at their own alpha

Inventory 12. The smallest change that shows most in Studio Dark and EG13.

**Files:** Modify `strip_palette.rs`, `transport_bar.rs` (`colors::border`), `arrangement.rs` (`colors::separator`), `sheet_host.rs` (`card_colours`), `plugin_windows/view.rs`, `settings_window/mod.rs`, and every user the compiler then names (about 40 lines in 20 files). Tests: `tests/theme_styles.rs` (create), `theme_editors.rs`, `theme_tokens.rs`.

**Interfaces:**
- Produces: `StripTokens::separator: u32` as **0xRRGGBBAA** (`Color::rgba()`), in place of `surface_separator`, drawn with `gpui::rgba(t.separator)`. The old name goes, so no user can keep `rgb(…)`. `colors::border()`, `colors::separator()`, `card_colours().border` and the plug-in window's divider answer `Hsla` through `arrangement::colors::paint`.
- Produces, in `tests/theme_styles.rs`: `const IDS: [&str; 6]` and the `app` / `use_theme` helpers copied from `theme_editors.rs`.

- [ ] **Step 1: Write the failing tests:**

```rust
#[gpui::test]
fn a_hairline_keeps_its_alpha(cx: &mut TestAppContext) {
    app(cx);
    for (id, want) in [("studio-dark", 0xFFFFFF1F), ("console", 0x000000B3), ("eg13", 0x00000033),
        ("classic-light", 0x7A7A7AFF), ("flat", 0xD4D4D4FF), ("symbiotic", 0x000000FF)] {
        let t = use_theme(cx, id);
        assert_eq!(tokens().separator, want, "{id}");
        assert_eq!(colors::separator(), colors::paint(t.surface.separator), "{id}");
        assert_eq!(transport_bar::colors::border(), colors::paint(t.surface.separator), "{id}");
    }
}

/// Nothing under `src` reads the separator's channels without its alpha.
#[test]
fn no_file_drops_the_separators_alpha() { /* no code line contains "separator.rgb" but not "separator.rgba()" */ }
```

- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test theme_styles`. Expected: FAIL to compile, no field `separator`.
- [ ] **Step 3: Implement.** A border and a background in one quad blend the border over the fill, as Swift's overlay did. A 1-pt line that is its own `div` needs a painted parent: check each of the window and pane dividers has one, and give it its neighbour's surface where it hasn't. `CLASSIC_LIGHT` takes `0x7A7A7AFF`. Update the two assertions in `theme_editors.rs` (`separator`, `divider`).
- [ ] **Step 4: Run** `--test theme_styles`, `theme_editors`, `theme_tokens`, `theme_chrome`, `transport`, `mixer`, `mixer_pixels`, `settings_window`. Expected: PASS.
- [ ] **Step 5: Commit** `themes: hairlines keep their alpha`.

### Task 2: The type scale, the label rules and the legend fonts

Inventory 7–11, the data half. Nothing on screen changes but the loop pass's font.

**Files:**
- Modify: `crates/vizdaw-app/src/theme.rs`, `crates/vizdaw-gpui/src/lib.rs` (`pub mod legend;`), `transport_bar.rs:937`
- Create: `crates/vizdaw-gpui/src/legend.rs`
- Test: `crates/vizdaw-app/tests/theme.rs`, `crates/vizdaw-gpui/tests/theme_styles.rs`

**Interfaces:**
- Produces, in `vizdaw_app::theme`:
  ```rust
  #[serde(rename_all = "camelCase")]
  pub enum TypeWeight { UltraLight, Thin, Light, Regular, Medium, Semibold, Bold, Heavy, Black }
  pub struct TypeStyle { pub size: f32, pub weight: TypeWeight }
  pub struct TypeScale { pub caption: TypeStyle, pub body: TypeStyle, pub label: TypeStyle, pub title: TypeStyle, pub display: TypeStyle }
  // Theme.type_scale: the JSON's `type`
  impl Theme {
      /// A strip legend as drawn (Swift `stripLabel`).
      pub fn legend<'a>(&self, text: &'a str) -> Cow<'a, str>;
      /// A heading or readout label: lower case in a lower-case theme, else capitals.
      pub fn heading(&self, text: &str) -> String;
      /// Any of highlight, shadow, capTop, capBottom isn't clear (Swift `Relief.isNone`, negated).
      pub fn has_relief(&self) -> bool;
  }
  ```
- Produces, in `vizdaw_gpui::legend`:
  ```rust
  /// The first installed family `t`'s legends take; `None`: leave the font alone.
  pub fn family(t: &Theme, installed: &dyn Fn(&str) -> bool) -> Option<&'static str>;
  /// Reads the installed families once, when the current theme first needs one. Called where a mixer renders.
  pub fn prepare(window: &Window);
  pub trait Typed: Styled + Sized {
      fn type_size(self, s: TypeStyle) -> Self;                       // size and weight
      fn legend_type(self, s: TypeStyle, w: Option<FontWeight>) -> Self; // and the current theme's family
      fn digits(self) -> Self;                                        // "tnum"
  }
  impl<T: Styled> Typed for T {}
  pub fn digits_features() -> FontFeatures;
  /// The family the current theme's legends take now.
  pub fn current_family() -> Option<&'static str>;
  /// Tests: the families to take as installed, in place of the text system's.
  pub fn set_installed(families: &[&str]);
  ```
  Weights map to GPUI's `FontWeight` by name (`Heavy` is `EXTRA_BOLD`).

**Values:** the font table above, in that order, both platforms' lists joined per style: technical `["DIN Alternate", "D-DIN", "Barlow"]`; condensed caps `["Avenir Next Condensed", "Roboto Condensed", "Ubuntu Condensed", "Nimbus Sans Narrow"]`; system `[]`.

- [ ] **Step 1: Write the failing tests** (`vizdaw-app`):

```rust
#[test]
fn the_labels_follow_the_theme() {
    let say = |id: &str| theme(id).unwrap().legend("Lead Vox").into_owned();
    assert_eq!((say("classic-light"), say("studio-dark")), ("Lead Vox".into(), "Lead Vox".into()));
    assert_eq!(say("flat"), "lead vox");
    for id in ["console", "symbiotic", "eg13"] { assert_eq!(say(id), "LEAD VOX", "{id}"); }
    assert_eq!(theme("flat").unwrap().heading("Inserts"), "inserts");
    assert_eq!(theme("classic-light").unwrap().heading("Inserts"), "INSERTS");
}
#[test]
fn the_type_scale_is_the_tokens() {
    let t = &theme("flat").unwrap().type_scale;
    assert_eq!((t.title.size, t.title.weight), (20., TypeWeight::Light));
    assert_eq!(t.label.weight, TypeWeight::Semibold);
    assert_eq!(theme("symbiotic").unwrap().type_scale.label.weight, TypeWeight::Bold);
}
#[test]
fn only_console_has_a_relief() { /* has_relief() is true for "console" alone; its knob_finish is Shaded, the rest Flat */ }
```

  and (`theme_styles.rs`):

```rust
#[test]
fn a_missing_family_is_never_set() {
    let t = |id| theme(id).unwrap();
    let mac = |f: &str| ["DIN Alternate", "Avenir Next Condensed"].contains(&f);
    assert_eq!(family(t("console"), &mac), Some("DIN Alternate"));
    assert_eq!(family(t("eg13"), &mac), Some("Avenir Next Condensed"));
    assert_eq!(family(t("symbiotic"), &mac), Some("Avenir Next Condensed"));
    assert_eq!(family(t("console"), &|f| f == "Barlow"), Some("Barlow"));
    for id in IDS { assert_eq!(family(t(id), &|_| false), None, "{id}"); }
    for id in ["classic-light", "studio-dark", "flat"] { assert_eq!(family(t(id), &|_| true), None, "{id}"); }
}
```

- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test theme` and `--test theme_styles`. Expected: FAIL to compile.
- [ ] **Step 3: Implement.** The installed set is a `thread_local` `Option<HashSet<String>>` from `window.text_system().all_font_names()`; a theme with `LegendFamily::System` and no condensed caps never reads it. The answer is kept per `appearance::current_index()`. The pass (`transport_bar.rs:937`) drops its monospaced family for `.digits()`.
- [ ] **Step 4: Run** both tests and `--test transport`. Expected: PASS.
- [ ] **Step 5: Commit** `themes: the type scale, the label rules and the legend fonts`.

### Task 3: The fader

Inventory 3, 19.

**Files:** Create `crates/vizdaw-gpui/src/controls/relief.rs`. Modify `controls/mod.rs`, `controls/fader.rs`. Test: `tests/theme_styles.rs`, `tests/mixer_pixels.rs`.

**Interfaces:**
- Produces, in `controls::relief`:
  ```rust
  #[derive(Debug, Clone, Copy, PartialEq)]
  pub struct Layer { pub bounds: Bounds<Pixels>, pub radius: f32, pub fill: Background, pub border: Option<(f32, Hsla)> }
  /// Top to bottom.
  pub fn down(from: theme::Color, to: theme::Color) -> Background;
  /// Highlight to clear to shadow, as two layers.
  pub fn shade(bounds: Bounds<Pixels>, radius: f32, t: &Theme) -> [Layer; 2];
  pub fn paint(layers: &[Layer], window: &mut Window);
  ```
- Produces, in `controls::fader`: `pub struct CapLook { pub value: f64, pub throw: f64, pub cap: Rgba, pub scale: f32 }` and `pub fn layers(look: &CapLook, marks: &[f64], t: &Theme) -> Vec<Layer>`, with its origin at the cap column's top left. `scale` is the window's, for rounding. Focus and touch rings stay in `Drawing::paint`, after the layers.

**Values** (`D/Fader.swift:180-238`; cap 29 × 42 at the value, radius `radius.s`), in order:
1. The well and the ticks, as now (1 + 18 layers on the dB scale).
2. With a relief, unless `flush`: the cap's shape 1.5 lower in `relief.shadow`.
3. The cap in its colour; `outlined` alone has the 1-pt border, `fader.capLine` at 0.6.
4. With a relief: the cap's shape again, `down(capTop, capBottom)`.
5. `ridged`: for i in 1..=4 and each sign, a line 4 in from each side at `middle ± i × 42 / 11`, 1 high, in `relief.shadow`; 1 below it a 0.75-high line in `relief.highlight`. Without a relief: `capLine` at 0.4, no second line.
6. The value line: 2 high, 2 in from each side, `fader.capLine`.

- [ ] **Step 1: Write the failing tests** (`marks9()` is `fader::marks()`'s positions; `paint_of` is `arrangement::colors::paint`):

```rust
#[test]
fn consoles_cap_is_ridged_and_shaded() {
    let t = theme("console").unwrap();
    let l = layers(&CapLook { value: 0.5, throw: 200., cap: rgb(t.strip.bus.rgb), scale: 2. }, &marks9(), t);
    assert_eq!(l.len(), 1 + 18 + 1 + 1 + 1 + 16 + 1);
    let (shadow, body, shine) = (l[19], l[20], l[21]);
    assert_eq!(shadow.bounds.origin.y - body.bounds.origin.y, px(1.5));
    assert_eq!(shadow.fill, Background::from(paint_of(t.relief.shadow)));
    assert_eq!(body.border, None);
    assert_eq!(body.bounds.size, size(px(29.), px(42.)));
    assert_eq!(shine.fill, down(t.relief.cap_top, t.relief.cap_bottom));
    // The ridges are symmetrical about the value line, on whole device pixels.
}
#[test]
fn the_other_caps_are_flat() {
    // flat: flush: 1 + 18 + 1 + 1 layers and no border at all.
    // classic-light, studio-dark, symbiotic, eg13: the same count, the cap bordered 1 pt in capLine at 0.6.
}
#[test]
fn a_fader_keeps_to_its_budget() { for id in IDS { /* layers().len() <= 41, and <= 21 but for console */ } }
```

  And in `mixer_pixels.rs`, generalise `switch_and_draw` to take a theme id: `consoles_caps_are_shaded`: in Console, on the master's cap column, the cap's top rows are lighter than its colour and its bottom rows darker, and the rows just under the cap are darker than the well's surround. It returns early where there is no offscreen renderer, as the file's other test does.
- [ ] **Step 2: Run** `--test theme_styles fader cap`. Expected: FAIL to compile, no `layers`.
- [ ] **Step 3: Implement.** `Drawing::paint` offsets the layers by the bounds' origin and paints them.
- [ ] **Step 4: Run** `--test theme_styles`, `controls`, `mixer`, `mixer_pixels`, `mixer_vca`, `mixer_midi`. Expected: PASS. The existing pixel test (Classic Light: the cap's own colour is found) passes unchanged.
- [ ] **Step 5: Commit** `themes: ridged, flush and outlined fader caps`.

### Task 4: Knobs and number boxes

Inventory 4, 5, 11, 13, 14, 20.

**Files:** Modify `controls/{relief,knob,number_box}.rs`, `text_input.rs` (a colour override). Test: `tests/theme_styles.rs`, `tests/mixer_pixels.rs`.

**Interfaces:**
- Consumes: `Layer`, `shade`, `down`, `Typed`, `digits_features`.
- Produces, in `controls::knob`:
  ```rust
  pub struct Face { pub skirt: Vec<Layer>, pub knurled: bool, pub arc: bool, pub cap: Vec<Layer> }
  pub fn face(size: KnobSize, function: Rgba, t: &Theme) -> Face;   // about the knob's centre
  pub fn knurls(size: KnobSize) -> &'static [(SharedString, Arc<[u8]>); 2]; // light teeth, dark teeth: atlas key and SVG
  pub fn indicator(size: KnobSize, value: f64) -> (Point<f64>, Point<f64>, f64); // ends for a round-capped line, and its width
  ```
- Produces, in `controls::number_box`: `pub fn edge(refused: bool, focused: bool) -> (Hsla, f32)`; in `text_input`: `TextInput::set_colours(&mut self, colours: Option<(u32, u32)>)` (fill, text), default as now.

**Values:**
- **Skirt:** a disc in `knob.skirt`; with a relief and `knobFinish` `shaded`, `shade(…)` over it; `knurled` then adds the teeth: 48 lines every 7.5° from `skirt radius − 0.15 × band` to `skirt radius − 0.25`, 0.75 wide, even ones `relief.highlight`, odd ones `relief.shadow` (`D/Knob.swift:259-268`). Each SVG is `0 0 d d` with 24 lines, black, and is built once per size (`OnceLock`).
- **Arc:** off where the skirt is knurled; the cap is then in the function's colour, else `knob.cap`.
- **Cap:** shaded adds `down(capTop, capBottom)` with a 0.75 border in `relief.shadow`.
- **Indicator:** `knob.indicator`, width `max(2, 0.07 d)`, whole length 0.42 of the cap with its round ends, centre 0.25 of the cap above the knob's centre.
- **Number box:** 1-pt edge, `readout.text` at 0.35; refused 1 pt `state.error`; focused 2 pt `focusRing`. The text is `type.label`'s size with `.digits()`. While typing, `readout.background` and `readout.text`.

- [ ] **Step 1: Write the failing tests:**
  - `console_knobs_are_knurled_with_a_coloured_cap`: for Small and Medium, `arc` false, `knurled` true, skirt 3 layers, cap 2 layers: the first's fill is the function's colour, the second's `down(…)` with the rim.
  - `the_other_knobs_keep_their_arc`: the five others: `arc` true, `knurled` false, one skirt layer, one cap layer in `knob.cap`.
  - `a_knob_keeps_to_its_budget`: at most 5 layers.
  - `the_knurls_draw`: each SVG of each size, parsed and rasterised with `cx.svg_renderer()` at 2×, has ink only in the outer ring (none inside `0.8 × radius`), and the two masks don't overlap.
  - `the_indicator_is_a_capsule`: for Medium at 0.5, length with round ends `0.42 × cap` and pointing straight up.
  - `a_number_box_is_a_readout`: `edge(false, false)` is `readout.text` at 0.35 in each theme; while editing, the input's colours are the readout's.
  - `readout_text_reads_on_its_box`: contrast of `readout.text` on `readout.background` ≥ 4.5 in each theme.
  - In `mixer_pixels.rs`, `consoles_pan_cap_is_yellow`: the pan knob's cap, off the indicator, is `control.pan` hue, not grey.
- [ ] **Step 2: Run** them. Expected: FAIL to compile.
- [ ] **Step 3: Implement.** Set the indicator's caps through `PathBuilder.style`. `paint_svg`'s error is dropped (the skirt still draws). The knurls are painted in the relief colours at their own alpha.
- [ ] **Step 4: Run** `--test theme_styles`, `controls`, `mixer`, `mixer_pixels`, `mixer_slots`, `audio_editor` (its boxes are the same), `theme_chrome`. Expected: PASS.
- [ ] **Step 5: Commit** `themes: knurled knobs and lit number boxes`.

### Task 5: The strip panel and its bands

Inventory 1, 2, 18.

**Files:** Modify `crates/vizdaw-app/src/mixer/layout.rs`, `crates/vizdaw-gpui/src/mixer_view.rs` (`gather`, `Place`, `strip`, `edge`), `midi_strip.rs`. Test: `crates/vizdaw-app/tests/strip_layout.rs`, `tests/theme_styles.rs`, `tests/mixer.rs`, `mixer_pixels.rs`.

**Interfaces:**
- Produces, in `mixer::layout`:
  ```rust
  pub enum BandShade { Dark, Light }
  /// Eq, Inserts, MidiFx and Pan dark; Sends light; the rest none (Swift `StripCells`, `MidiStripCells`).
  pub fn band_of(k: StripRowKind) -> Option<BandShade>;
  pub const BAND_PADDING: f64 = 4.;   // RowHeights::BAND_PADDING, above and below
  /// `rows` with each banded row 8 taller.
  pub fn banded(rows: BTreeMap<StripRowKind, f64>) -> BTreeMap<StripRowKind, f64>;
  ```
- Produces, in `mixer_view`: `Place.banded: bool`; `Place::row(k)` answers the **content's** top and height (4 in, 8 less, in a banded theme), so no caller changes; `Place::band(k, has: bool) -> Option<Div>`: full strip width (120), the row's whole height, in its band's colour. `pub fn panel_fill(t: &Theme, dimmed: bool) -> Background`.

- [ ] **Step 1: Write the failing tests:**

```rust
#[test] // strip_layout.rs
fn bands_make_their_rows_taller() {
    let plain = rows_of(&audio(), true, Some(0));
    let b = banded(plain.clone());
    for k in StripRowKind::ALL {
        let Some(h) = plain.get(&k) else { continue };
        assert_eq!(b[&k], h + if band_of(k).is_some() { 8. } else { 0. }, "{k:?}");
    }
    assert_eq!(band_of(K::Sends), Some(BandShade::Light));
    assert_eq!(band_of(K::Header), None);
}
#[test] // theme_styles.rs
fn consoles_panel_is_a_gradient() {
    let t = theme("console").unwrap();
    assert_eq!(panel_fill(t, false), down(t.relief.panel_top, t.relief.panel_bottom));
    assert_eq!(panel_fill(t, true), down(t.relief.panel_top, t.relief.panel_bottom).opacity(0.5));
    for id in IDS.iter().filter(|i| **i != "console") { /* the plain surface.raised, at 0.5 when dimmed */ }
}
#[test]
fn strip_text_reads_on_every_surface_under_it() {
    // console: panelTop, panelBottom, band.light, band.dark; others: surface.raised.
    // text.primary, text.secondary and fader.scale on each: >= 4.5. (Computed while planning: the least is Studio Dark's secondary text, 5.25.)
}
```

  - `mixer.rs`, `switching_to_a_banded_theme_moves_the_rows_at_once`: the pan slider's top moves by the bands above it when `ui.theme` goes to Console and back, in the next frame, and the faders still line up.
  - `mixer.rs`, `a_short_mixer_scrolls_in_a_banded_theme`: at the least height, `room().1 > 0` and the mode menu is reachable by scrolling.
  - `mixer_pixels.rs`, `consoles_strip_has_bands`: the pixel at the strip's side padding beside the pan knob is `band.dark`, beside the sends `band.light`; master has no sends band.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test strip_layout` and `--test theme_styles`. Expected: FAIL to compile.
- [ ] **Step 3: Implement.** `gather` maps its rows through `banded` when `styles.panel_bands` is `Banded`. Bands are drawn after the panel and before the content, so `edge` still covers their ends. `PANEL_RADIUS` becomes `theme.radius.m`. `midi_strip` draws the MIDI FX and pan bands; the VCA column has none.
- [ ] **Step 4: Run** both tests, every `mixer*` test, `channel_strip`, `panes`. Expected: PASS. Classic Light's element frames are unchanged.
- [ ] **Step 5: Commit** `themes: Console's panels and bands`.

### Task 6: The strips' legends

Inventory 6–10, 21.

**Files:** Modify `mixer_view.rs`, `vca_strip.rs`, `midi_strip.rs`, `controls/menu_face.rs`, `midi_fx.rs`, `strip_palette.rs` (`text_disabled`). Test: `tests/theme_styles.rs`, `tests/mixer.rs`, `mixer_groups.rs`, `mixer_vca.rs`.

**Interfaces:**
- Consumes: `Theme::{legend, heading}`, `Typed`, `legend::prepare`.
- Produces: `menu_face` gains a sibling `legend_menu_face(…same…)`, whose text takes `legend_type(type.caption, None)` (the group tag, as `S/ChannelStrip.swift:388`; also a left-pane MIDI strip's destination menu, if it exists by then). `StripLook` loses `Copy` and gains `legends: (String, String)`, the name and kind **as drawn**; `MixerView::drawn` returns it. `StripParts`, `VcaParts` and `MidiParts` gain `drawn_name` and `drawn_kind`, made in `gather`.

**Values:** name `type.body` semibold; kind line `type.caption`; group tag `type.caption`; headings `type.caption` semibold in the **system** font, `theme.heading`; PRE chip and VCA mark `type.caption` bold; VCA offset `type.caption` with `.digits()`; fader scale 9 with `.digits()`; slot names, plug-in names, send names, output and mode faces stay as written (Swift: `theme.type.caption.font`). Bypassed dots, disabled sends' names and the unlit VCA mark take `text.disabled`. Row heights don't change.

- [ ] **Step 1: Write the failing tests:**
  - `strip_legends_are_drawn_in_the_themes_case`: with a strip "Lead Vox", its `drawn()` legend is "Lead Vox", "Lead Vox", "lead vox", "LEAD VOX", "LEAD VOX", "LEAD VOX" in `IDS` order; a VCA's and a MIDI strip's the same.
  - `the_tree_is_the_same_in_every_theme`: the Mix view with an EQ, inserts, a pre-fader send, a group, a VCA and a MIDI strip: each element's (path, role, label, value, enabled) in the five other themes equals Classic Light's.
  - `a_rename_starts_from_the_typed_name`: in Console, a double-click on the name shows "Lead Vox" in the field; Return with no change renames nothing.
  - `the_font_follows_the_theme`: after `legend::set_installed(&["DIN Alternate"])`, `current_family()` is the technical one in Console, none in Flat, and the technical one again after switching back.
  - `headings_follow_the_theme`: `heading_lit` draws `pub fn heading_text(text: &str) -> String` (the current theme's `heading`): "midi fx" in Flat, "MIDI FX" in Console. No `to_uppercase()` is left in `mixer_view.rs`.
- [ ] **Step 2: Run** them. Expected: FAIL, the drawn names are as typed.
- [ ] **Step 3: Implement.** `mixer_view::render` calls `legend::prepare(window)` first. A rename field keeps its font.
- [ ] **Step 4: Run** `--test theme_styles`, every `mixer*` test, `channel_strip`, `co_producer_badge`, `icon_names` (no difference). Expected: PASS.
- [ ] **Step 5: Commit** `themes: the strips' legends`.

### Task 7: The transport readouts

Inventory 9, 11, 15–17.

**Files:** Modify `crates/vizdaw-app/src/transport.rs`, `crates/vizdaw-gpui/src/transport_bar.rs`, `sheets/customize_transport.rs` (`chip` colours). Test: `crates/vizdaw-app/tests/transport.rs`, `tests/theme_styles.rs`, `tests/transport.rs`.

**Interfaces:**
- Produces, in `vizdaw_app::transport`:
  ```rust
  /// Swift `TransportReadouts.look`.
  pub struct ReadoutLook { pub fill: u32, pub value: u32, pub label: u32, pub edge: Option<Color>, pub radius: f32 }
  impl ReadoutLook { pub fn of(t: &Theme) -> ReadoutLook; }
  ```
  Tile: the accent, `onAccent` twice, no edge, `radius.m`. Else: `readout.background`, `readout.text`, the 0.72 mix, `surface.separator`, `radius.m`. (Swift's look also has a `gap`, 4 or 1, between boxes inside one view; the bar never put two boxes in one view (Ruling 6), so the build has none.)
- Produces, in `transport_bar`: `Piece::Readout(ReadoutBox, Size)` (Signature is Large); `Shows.readouts: Option<…>`, the widths measured per box and size; `readout_width` stays as the width planned with no window. `colors::readout*` read the look.

**Values:** value text `type.title` (Large) or `type.body` (Small), at its weight, `.digits()`; label `type.caption`, `theme.heading(title)`. Width: the wider of `TransportReadouts::WIDEST` and the label in their fonts, + 2 × 8, rounded up.

- [ ] **Step 1: Write the failing tests:**
  - `the_readout_look_is_swifts`: Flat: fill `0x2F5FC4`, value and label `0xFFFFFF`, no edge; Console: fill `0x07090B`, value `0xFFC24A`, edge the separator at its alpha.
  - `the_readouts_read_in_every_theme`: value on fill ≥ 4.5; label on fill ≥ 4.5, but 4.3 in EG13 (Swift's own pair is 4.31:1; the token stays, and Task 10 adds it to the backlog).
  - `the_widest_readout_fits_in_every_theme`: for each theme, box and size, the measured width holds the widest text.
  - `a_small_readout_is_smaller`: `bar:small` and `bar:large` give different widths in Classic Light.
  - `each_readout_has_its_own_edge` (first planned as `neighbouring_readouts_are_one_group`; corrected with Ruling 6): a bar `cluster,bar,time,space,tempo` in Console, Studio Dark, EG13 and Flat: each box's face is the box itself; in a lit theme each has its own 1-pt edge in the separator at its alpha, in Flat none; Bar and Time's faces are the bar's gap apart, as Swift's one view per item.
  - `the_standard_bar_at_1152_keeps_its_items`: list what the standard bar shows at 1152 in Classic Light **before** the change; nothing more folds after it.
- [ ] **Step 2: Run** them. Expected: FAIL to compile.
- [ ] **Step 3: Implement.** If the last test fails, side padding goes to 4; if it still fails, keep 4, write down what folds, and fix the e2e tests that clicked it through `ui.set_transport_bar`. Two readouts are the bar's `GAP` apart, as any two items (Ruling 6).
- [ ] **Step 4: Run** both `transport` tests, `--test theme_styles`, `theme_chrome`, `customize_sheet`, `bar_items`, `icon_names`. Expected: PASS.
- [ ] **Step 5: Commit** `themes: the transport readouts`.

### Task 8: The track area: region colours and type

Inventory 10 (headers), 22. OWNER 3. **Not before slice-10q has merged.**

**Files:** Modify `arrangement.rs`, `region_drawing.rs`, `audio_editor/canvas.rs`, `track_headers.rs`, `shell.rs` (the place that calls `lane_bars`). Test: `tests/theme_editors.rs`, `theme_styles.rs`, `arrangement.rs`, `tracks.rs`.

**Interfaces:**
- Produces, in `arrangement::colors`: `pub fn region_fill_of(tint: Option<Bar>) -> Hsla`: the tint's colour at `min(graph.fill's alpha, 0.45)`, else `region_fill()`. `BlockDraw.tint`, `RegionDraw.tint` and the Audio Editor's region each an `Option<Bar>`, from `lane_bars(…, true)`: tints show with colour bars off (`E/LaneHeaderView.swift:21`).

- [ ] **Step 1: Write the failing tests:**
  - `a_region_takes_its_tracks_colour`: a red strip's track: `region_fill_of` is `swatch.red` at 0.45 in Classic Light and at `0x59 / 255` in Studio Dark; a track that plays nowhere takes `graph.fill`; a reference block stays purple; a muted one keeps the 0.4 factor.
  - `tints_show_with_colour_bars_off`.
  - `region_ink_reads_on_every_tint` (Swift `regionNamesReadOnTheDrawnFill`): every swatch and the five kind colours, muted or not, over the block over the canvas: `region_name_ink` ≥ 4.5 in each theme.
  - `waveforms_show_on_every_tint`: `graph.line` at 0.65 against the region's fill as drawn ≥ 1.6 in each theme (Swift's own pairs; the least while planning were Studio Dark's yellow, 1.61, and Console's, 1.68). The tokens stay; M45 has the owner look at a yellow track in both.
  - `track_headers_take_the_type_scale`: the name's style is body, medium; the rows' is label at the theme's weight; the toggles' caption, bold. Read from a `pub fn header_type(t) -> HeaderType`, which the render uses.
- [ ] **Step 2: Run** them. Expected: FAIL to compile.
- [ ] **Step 3: Implement.** The Piano Roll's region strip stays untinted (Swift passes no tint). Keep the place table in `track_headers::place`; the smaller text fits it.
- [ ] **Step 4: Run** the four files, `region_menu`, `piano_roll`, `audio_editor`, `track_menu`, `icon_names`. Expected: PASS.
- [ ] **Step 5: Commit** `themes: regions in their track's colour`.

### Task 9: The e2e, the measurement and the look

**Files:** Modify `crates/vizctl/tests/e2e_gpui.rs` (append at the end), `crates/vizdaw-gpui/tests/theme_styles.rs`.

- [ ] **Step 1: The e2e,** `gpui_every_theme_keeps_the_mixers_names`: `start_demo`, `ui.view_mix`, then `ui.theme` to each of the six ids: `ui.tree`'s nodes have the same labels, roles and values as at first; in Console a `ui.drag` (10q's Task 2) from the middle of "Fader of Master" 40 pt down changes its value, and an undo restores it; back in Classic Light, the frames are the first ones. No screenshot.
- [ ] **Step 2: A source guard,** `every_style_is_drawn`: each of `labels`, `panel_bands`, `knob_skirt`, `cap_style`, `tile`, `legend_family`, `has_relief` and `knob_finish` is read somewhere outside `theme.rs`. `number_family` is listed in the test with its reason (no built-in theme uses it).
- [ ] **Step 3: Run** the e2e by name, `gpui_themes_and_the_strip_over_the_channel`, then the whole `vizdaw-gpui` and `vizdaw-app` suites once. Expected: PASS. **Commit** `themes: the e2e and the style guard`.
- [ ] **Step 4 (controller): the measurement** of "The performance budget". Write the numbers into this plan's Outcome. A miss goes back to Task 3's owner with the fallbacks, before the screenshots.
- [ ] **Step 5 (controller): the screenshots,** only now that every task is in. `scripts/make-gpui-app.sh release`, a temporary home, and `ui.screenshot` at scale 2, in each of the six themes:
  1. the Mix view of a demo project with an EQ, two inserts, a pre-fader send, a group, a VCA, a MIDI strip, one strip selected, one solo-muted, one fader down and a pan off centre;
  2. the document window with the arrangement, an audio region, the left pane's strip and the transport bar stopped;
  3. Console only: one strip cropped at scale 4.

  If the Swift 26.0 beta is still installed, take shot 1 with its own `ui.screenshot` and set the pairs side by side. Look at each against the inventory, row by row, and fix what is wrong first. Then send the owner Console, then the other five, as whole windows, with OWNER 1 and OWNER 2 as the only questions. **No partial-UI screenshot goes to him at any earlier point.**

### Task 10: The docs

**Files:** `docs/testing/manual-checks.md`, `docs/testing/controller-checks.md`, `docs/feature-backlog.md`, `docs/superpowers/specs/2026-11-22-parity-checklist.md`, `crates/vizdaw-app/assets/README.md`, `crates/vizdaw-gpui/src/controls/LICENSE` (create). Go by row name.

- [ ] **Step 1: Manual checks.** M45 and L52 were free on 2026-12-02 in every local branch and worktree (M42 is 10q's, M43 stems', M44 and L51 the icons'). Check again: `for b in $(git for-each-ref --format='%(refname)' refs/heads refs/remotes); do git grep -nwE 'M45|L52' $b -- docs; done`.
  - **M45 (Mac):** in each theme, the Mix view, the left pane's strip and the Mixer window with a song playing. Console: the panel's shading, the bands, the knurled knobs and the pointer, a cap moved from end to end, the lit boxes while typing. Flat: lower-case names, the blue readout tiles, plain caps. Studio Dark and EG13: soft hairlines. Symbiotic and EG13: the condensed names. The arrangement's region colours with colour bars on and off. A yellow track's waveform in Studio Dark and Console. A 1× display if there is one. **Expect:** each theme as in the Swift app; nothing jumps, stutters or is cut off; every name is legible. Say which condensed face he wants (OWNER 1).
  - **L52 (Linux, XWayland):** the same in Console, EG13 and Flat at scale 1 and 2, with and without a DIN-like font installed. **Expect:** as M45, with the legends in the installed face or the system sans, never in a code font; meters stay smooth. Say if fonts should be bundled (OWNER 2).
- [ ] **Step 2: `controller-checks.md`,** "Themes (9b)": the rows on every look in each theme are ticked by Task 9's screenshots, or say what is open.
- [ ] **Step 3: The backlog, what this slice closes.** "Theme styles in the mixer" becomes Done (slice 10t), with the correction that Swift drew no strip tile. "GPUI slice 9b: review leftovers" loses "regions are not tinted by their strip colour". The 10f leftovers lose the region fill's missing tint. Add: "Type scale outside the strips" (sheet titles, sheets and panes: Swift's `type.*`, Flat's 20 light); "Serif legends and numbers" (with user themes); "Bundled legend fonts for Linux" (OWNER 2); "GPUI slice 10t: review leftovers".
- [ ] **Step 4: The backlog's product names.** Reword these rows so they keep their meaning and status and name no vendor, product or device on 10s's list, nor any other maker's. Don't quote the old text in the commit message.

| Row (line at `e4efc266`) | What to write |
|---|---|
| "Four themes (SP7)" (31) | Themes 1–4 as: "a light classic look after 1990s MIDI sequencers", "a modern dark look", "the flat look (below)", "a hardware look after a small analogue desk: textured panel, …". The rest of the row stays, with "Flat" and "Console" for the two styles it names at the end |
| The flat theme's row (32) | Title "Theme inspired by flat, typography-led interfaces", no link; the last sentence: "Inspiration only: no vendor logos, fonts or assets (use our own or open fonts)." |
| "Low Latency Mode (…)" (36) | Drop the bracket from the title |
| "Live MIDI through software instruments …" (37) | "(a "live mode" for the selected track)" with no product name |
| The keyboard hand-off row (61) | "the maker's own plug-ins" for the two-letter short name. The keyboard's own name stays where the app supports that hardware |
| "Open-firmware hardware modules" (213) | Read it: the platform word may stay as a fact. The module numbers stay |

  Then search the whole file with 10s's list and read each hit: `docs/superpowers/plans/2026-12-02-gpui-slice-10s-icons.md`, "No brand names". Licence notices and the names of open-source projects the app uses or may use are exempt. Other files are out of scope; list any hit you see in the report.
- [ ] **Step 5: The checklist.** Under "Themes and the channel strip (plan 7b)": one row per group (hairlines; faders and knobs; panels and bands; legends; readouts; region colours), Mac cell S10t with the test's name. Linux cells stay blank for the controller's post-CI tick.
- [ ] **Step 6: The licence.** `controls/LICENSE`: the design repo's `LICENSE` at 0.2.3, whole, with one line above it: "knob.rs, fader.rs, number_box.rs and relief.rs are ported from symbiotic-design 0.2.3." 10s's backlog row "Icon licence in packaging" gains this file. `scripts/third-party-notices.sh` already lists that repo as the owner's own.
- [ ] **Step 7: Commit** `docs: the theme styles`.

## Not in this slice

- Any change to symbiotic-design or its tokens, and any new look Swift didn't have.
- User themes, serif faces, region names in the arrangement, the title bar's appearance.
- The type scale in sheets, panes and Settings.
- Bundled fonts (OWNER 2).
