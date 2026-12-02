# 27.1.0 Slice 10o: The Piano Roll's Audio Region Strip Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The GPUI Piano Roll gets Swift's audio region strip (README 44, and the strip half of README 118).
- **The strip** sits under the notes and the keyboard column, on the roll's own time axis:
  - one 22-point line per audio output path of the shown tracks that hold regions, in track order, then "No Output";
  - each line's regions in time order, drawn as the arrangement draws them (body, waveform, fade lines, outline), labelled with their track's name;
  - the line's title beside its first region, left out where a region covers it (`E/RegionStrip.swift:34-99`, `E/RegionStripView.swift:96-165`).
- **M and S** in the side column of each line with an output toggle the mute and solo of that output's mixer strip, as the mixer's click gesture (`M/PianoRollModel.swift:133-190`).
- **A region click** selects it (⇧ adds). **A region drag** moves it on the grid as one "Move Region" step. Escape, or the roll leaving the pane, cancels it (`E/RegionStripView.swift:243-340`).
- **The bar's "Audio" toggle** hides and shows the strip. It is saved as `pianoRoll.showRegions` (`S/PianoRollPane.swift:70`, `M/PianoRollSettings.swift:55`).

**Architecture:**
- **Swift's split is kept.**
  - The pure layout `RegionStripLayout` (`E/RegionStrip.swift`) and the model half of `PianoRollModel` (`M/PianoRollModel.swift:133-190`: `regionLanes`, `outputStrips`, `setOutputMute`, `setOutputSolo`, `noStripMessage`) go to `vizdaw-app/src/piano_roll/region_strip.rs` (new).
  - The press machine of `RegionStripView` (`:191-340`) also goes there, as `StripPointer`. This is the roll's own pattern: its `RollPointer` lives in the app crate and the GPUI canvas only feeds it points.
- **Waveforms: one cache per view.**
  - Today `DocWaves` holds one `RegionWaves`, and it is keyed to one zoom. `zoom()` clears every entry when the zoom changes. The arrangement and the roll draw at different zooms in the same window, so they would clear each other's rows every frame and read without end.
  - `region_waves.rs` gains `WaveView { Arrangement, Roll(DetailSlot) }`. `DocWaves` keeps the arrangement's cache as it is and adds one `RegionWaves` per roll slot. Each request and reply carries its view, so a reply lands in its own cache.
  - Media news, overview news and new snapshots reach every cache. A roll slot's cache goes when its roll goes (`roll_slots_changed`).
- **App (`vizdaw-app`).**
  - `piano_roll/region_strip.rs` (new) and `piano_roll/mod.rs` (its `pub use`).
  - `piano_roll/model.rs`: `roll_slots_changed` drops a closed slot's wave cache.
  - `piano_roll/settings.rs`: doc comment only.
  - `region_waves.rs`: `WaveView` and the per-roll caches.
  - `store/opening.rs`: `want_roll_region_waves`, which runs the reads as `want_region_waves` does.
  - `document.rs` (shared): the two `self.waves.cache.*_changed()` calls become `self.waves.*_changed()`, which reach every cache.
  - `testing.rs` (shared, append only): the `region_out_fake` fixture.
- **GPUI (`vizdaw-gpui`).**
  - `region_strip.rs` (new): the strip's state, its painting, its tree records and its pointer wiring.
  - `piano_roll.rs`: `RollState` gains the strip. `render` stacks the strip under the keyboard and notes row. The bar gains the "Audio" toggle after "Exact". Escape and detach also drop a strip press.
  - `region_drawing.rs`: `paint_region_with(…, pill: bool)` (the strip has no Offline pill, `E/RegionStripView.swift:145`). `paint_region` calls it with `true`. Also a pure `visible_want`.
  - `lib.rs` (shared): `pub mod region_strip;`.
- **The core is not changed.** Every call exists:
  - `EditCommand::Event { edit: EventEdit::Move { events, delta, to_lane: None } }` (`core-ffi/src/edit.rs:157`);
  - the mixer's click gesture (`MixerModel::toggle_mute`, `toggle_solo`, `mixer/model.rs:892-916`);
  - `DocSession::region_waveform` (`region_waves.rs` `WaveRequest::run`).

**Tech Stack:** Rust 2024; GPUI at the slice 1 pin. Also `core-ffi`, `core-control` and `vizctl`. No new dependency.

**Spec:** the parity audit `/Users/lattawb/workspace/vizdaw-next/.superpowers/parity-audit-2026-12-01.md`. It is git-ignored, so read it by that absolute path. This slice implements its NEW row "Piano roll region strip (audio regions, Audio toggle, strip M/S)", rated medium. The owner confirmed it is in 27.1.
- Parity rows in `docs/superpowers/specs/2026-11-22-parity-checklist.md`: the README headings "Piano roll (plan 4b)" (:503) and "Regions in the editors (plan 5b)" (:510).
- Earlier rulings that hold:
  - slice 5 plan D4, which declared the strip out of scope; this slice picks it up;
  - slice 10e Outcome 5 (no pane leaks) and Outcome 6 (no per-frame writes, no per-frame session reads);
  - plan 8c's waveform rule: render reads no waveform; reads run off the UI thread (`region_waves.rs` module doc).
- Swift sources, all at tag `swift-parity-baseline`. Read them with `git show "swift-parity-baseline:<path>"`, quoted (zsh reads `:a` as a history modifier).
  - `S/` = `app/Sources/VizDAW/`, `M/` = `app/Sources/VizDAWAppModel/`, `E/` = `app/Sources/VizDAWEditors/`, `T/` = `app/Tests/VizDAWAppModelTests/`, `TE/` = `app/Tests/VizDAWEditorsTests/`.
  - **Layout:** `E/RegionStrip.swift` (all):
    - `RegionItem` `:6-14`, `RegionLine` `:17-21`, `RegionHit` `:23-30`;
    - `rowHeight` 22 `:35`;
    - `lines` `:39-60`, with "Output \(o)" `:56` and "No Output" `:58`;
    - `height` `:62`, `rect` `:66-70`, `titleCovered` `:75-79`;
    - `muteRect` `:81` and `soloRect` `:82`;
    - `hit` `:84-99` and `moveCommand` `:120-125`.

    `handleHit` `:108-117` and `dropLane` `:102-105` are Not in this slice.
  - **View:** `E/RegionStripView.swift`:
    - `wantedHeight` `:101-103`;
    - `draw` `:107-165`: the ruler background, the 1-point separator on top, M and S, regions with `offlineLabel: false` and their strip label, and the title at `(side + 4, 22·i + 4)`;
    - `button` `:167-185`;
    - `hitForPress` `:207-212` (the handle half is Not in this slice);
    - Escape `:217-227`, leaving the window `:231-241`, `handle` `:243-281` (the `.region` cases only), `target` `:324-327`, `click` `:329-340`;
    - the accessibility label "Audio Regions" `:346`, and "Mute \(line.title)" and "Solo \(line.title)" `:358,363`.
  - **Container:** `E/PianoRollContainer.swift:24` (`sideWidth` 64) and `:77-90` (a lower pane's height is `min(max(h, 0), max(bottom - 80, 0))`: the notes keep 80 points).
  - **Strip label:** `E/RegionDrawing.swift:221-229` (`stripLabel`: the lane name; offline "<name> — Offline" with U+2014, or "Offline" for no name; `stripLabelOrigin`: `(minX + 4, minY + band + 0.5)`).
  - **Model:** `M/PianoRollModel.swift:118-120` (`regions`), `:133-190` (`regionLanes`, `outputStrips`, `noStripMessage` "This output has no mixer strip." `:154`, `setOutputMute`, `setOutputSolo`, `clickOutput`, `mixerEdit`: an open drag sets `EditorModel.gestureOpenMessage`, "Finish the drag first.", `M/EditorModel.swift:233`).
  - **Bar:** `S/PianoRollPane.swift:68-71` ("Exact", then `Toggle("Audio", …)`).
  - **Settings:** `M/PianoRollSettings.swift:55` (`showRegions = true`).
  - **Tests:**
    - `TE/RegionStripTests.swift` (all);
    - `T/RegionOutputTests.swift:6-83`;
    - `T/PianoRollViewTests.swift:346-363` (`leavingTheWindowCancelsARegionMove`);
    - `T/ExactGestureTests.swift:196-207` (`aRegionMoveAppliesInExactMode`).
  - **The README**, `app/README.md` at the tag: step 44 (:415-421) and the last sentence of step 118 (:1050-1055).
  - Every string below is copied from those files. Cite the file:line next to each constant.

## Global Constraints

- **Rules from slices 7a–10m that still apply:**
  - The Swift app is retired: match its behaviour, but don't keep compatibility with it.
  - Use Swift's exact strings, citing file:line. This includes:
    - U+2014 in "<name> — Offline" (`E/RegionDrawing.swift:222`);
    - the hyphen-minus and "+" in the region label's gain ("gain 0.0 dB", `region_gain_label`, already ported).
  - The UI says "track", never "lane".
  - GPUI tests press `secondary-` keys.
  - Linux CI runs the GPUI tests and the e2e on the offline backend, and every 10o test must pass there.
- **No brand names.** No vendor, DAW or brand names in repo or UI text: Opcode, Logic, Apple beyond platform facts, Midas, Soundcraft, NI/Native Instruments, Microsoft, Ableton, Steinberg/Cubase, ROLI. Licence notices are exempt. Test fixtures name an output "Audio 1-2" and a track "Loop", as Swift's did. Docs name no desktop environment.
- **Linux.** The app runs on macOS and Linux. Nothing in the strip is macOS-specific; each part's Linux behaviour:
  - The strip, M, S and the regions are one GPUI canvas with its own hit test, so they behave the same under X11, XWayland and Wayland.
  - Escape cancels a drag on both platforms. ⇧-click adds on both.
  - The torn-off roll window has its own strip and its own wave cache. On Linux the editor windows are free windows (memory: plug-in and editor windows rule, 2026-11-24).
  - The "Audio" toggle is a bar button in the roll's bar, not an OS control.
- **Every cargo command runs under a process-group alarm**, with `~/.cargo/bin` on PATH (`export PATH="$HOME/.cargo/bin:$PATH"`). macOS has no `timeout`. Wrap every `cargo` call, including `fmt` and `clippy`, like this:
  ```
  CARGO_BUILD_JOBS=4 perl -e '$t=shift;$p=fork;if(!$p){setpgrp(0,0);exec @ARGV}$SIG{ALRM}=sub{kill 9,-$p;exit 142};alarm $t;waitpid($p,0);exit($?>>8)' 1500 cargo test -p vizdaw-app
  ```
  - The first number is seconds. Use 1500 for a crate's tests or clippy, and 2400 for the e2e build plus run.
  - Exit 142 means it timed out. Treat that as a hang to diagnose, never as a pass, and never rerun it longer to get past it.
  - Leave nothing running. Never kill a process you did not start.
- **Run every test suite in the foreground.** Never use `run_in_background` or `&` for a build or test. Wait for the result before the next step.
- **Write the failing test before the code.** Each task's Step 1 writes its tests, and Step 2 runs them and sees them fail for the stated reason before any production code is written. A test that passes before the code exists is wrong: fix the test.
- **Before every commit**, run each of these under the alarm, in order:
  - `cargo fmt --all -- --check`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - the tests the task names

  CI stops at Format. Each task leaves the whole tree green. No task leaves a red test for a later one.
- **Running the e2e on the Mac:** `cargo build -p vizdaw-gpui -p vizdaw-scan`, then `VIZDAW_E2E_APP=target/debug/vizdaw-gpui VIZDAW_AUDIO=offline cargo test -p vizctl --test e2e_gpui -- --ignored --exact <name>`. Both run under the alarm.
  - Every new e2e must pass on Linux CI's offline backend.
  - The Linux CI window is 1152×720. The roll's bar is about 830 pt wide with "Audio" added, and the bottom pane may be narrower than the window. So no e2e clicks a roll bar button. The "Audio" toggle is tested in the GPUI tests and by hand (M40, L46). M, S and the regions sit at the strip's left and in its body, which every width shows.
  - The control channel has no `ui.drag` in GPUI (`e2e_gpui.rs:5916`). So the region drag is tested in the app and GPUI tests and by hand, not in the e2e.
- **Disk:** `target/debug` fills the disk. When `df -h .` shows less than 20 GB free, run `cargo clean -p vizdaw-gpui -p vizdaw-app` before building.
- **Safety:**
  - Never launch the app against the real home directory: tests use `temp_home()`.
  - No GUI or computer-use tools.
  - Never commit `.DS_Store`, `.superpowers/`, generated FFI files, `target/` or brand assets.
- **Commit trailers:**
  ```
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01QPzFTS3DgR5v1Njo5p5jh7
  ```
- **Seams:** no app or GPUI unit test opens a real session.
  - Edits are read through `FakeSession::gesture_edits()` and `calls()` ("begin_edit(Move Region)", "end_edit", "abort_edit").
  - Mixer clicks are read through `FakeSession::gestures()`, and refusals are scripted with `refuse_next("gesture_value", …)`.
  - Waveforms are scripted with `set_region_waveform` and `set_idle_overviews_changed`, and counted with `count("region_waveform")`.
- **No pane leaks (10e Outcome 5).** A strip press, M, S and a wave read act on the document and the roll slot of the window they are in. A torn-off roll's strip uses its own `WaveView::Roll(DetailSlot::Window(id))` cache. Tasks 1 and 3 test this.
- **No per-frame writes and no per-frame session reads (10e Outcome 6).**
  - Render and prepaint only read. The strip's lines come from `lane_events_read` (cached per snapshot version). Its looks come from `roll_region_wave_in` (held rows only), and its M/S states from `DocumentModel::mixer()` (no `ensure_mixer`).
  - Wave reads are asked with a `cx.defer` only when a look needs one (`WaveLook::needs`), as the arrangement does (`arrangement.rs:560-570`).
  - The mixer is made at most once per mount, from a `cx.defer` behind the roll's `mixer_asked` flag. That flag is set before the defer and reset on unmount.
  - A per-frame `cx.notify()` or `cx.defer` that always fires is a bug, even when the test does not hang.
- **The look:** theme tokens only.
  - The background is `colors::ruler()`, the top line `colors::separator()` and the titles `colors::tick()`.
  - The region labels are `colors::label()`, or `colors::offline()` when offline.
  - M is `tokens().state_mute` and S is `tokens().state_solo` when on; both are `tokens().surface_raised` when off. Their border is `colors::separator()`. The legend is `tokens().legend_on(fill)` when on, else `colors::label()`.
  - `no_source_file_keeps_a_colour_literal` stays green.
- **Shared files.** Parallel slice 10n (the Sequences pane) is built at the same time. Expect to merge after it. Keep edits to these files small and additive, and touch nothing else in them:
  - `crates/vizdaw-app/src/document.rs`: the two `waves` news calls (Task 1).
  - `crates/vizdaw-app/src/testing.rs`: `region_out_fake`, appended (Task 2).
  - `crates/vizdaw-gpui/src/lib.rs`: one `pub mod region_strip;` line (Task 4).
  - `crates/vizdaw-gpui/src/shell.rs`: none expected. If Escape or detach needs a hook there, use one call added beside the roll's.
  - `crates/vizctl/tests/e2e_gpui.rs`: the new test, appended at the end with its helper.
  - the parity checklist, `docs/testing/manual-checks.md` (M40 and L46 only), `docs/feature-backlog.md` (append, and the rows Task 7 names).
- **Review pace (the owner's rule):** keep scope tight. Reviewers fix only crashes, data loss and wrong overwrites. Every other edge case goes to a `docs/feature-backlog.md` row, not a new task.

## Review Focus

1. **A move edits only the pressed region, as one step, and a cancelled move leaves nothing (wrong overwrite, data loss).**
   - The gesture moves `[item.row.id]` only, whatever else is selected (`E/RegionStrip.swift:124`).
   - Escape, or the roll leaving the pane mid-drag, aborts with no undo step.
   - A strip cancel never aborts another view's open gesture.

   Tests: `a_drag_moves_the_pressed_region_snapped`, `cancelling_aborts_only_its_own_move` and `leaving_the_roll_cancels_a_region_move` (Task 3); `escape_cancels_a_strip_drag` (Task 5).
2. **M and S click the right mixer strip, or nothing.**
   - Each line's buttons click the strip of that line's output path, as touch, value and release.
   - An output with no strip sets the status line and clicks nothing. An open drag sets "Finish the drag first." and clicks nothing.

   Tests: `mute_and_solo_click_the_output_paths_strip`, `an_output_without_a_strip_says_so` and `output_buttons_wait_for_an_open_drag` (Task 3).
3. **Two views never thrash one wave cache.** With the arrangement and the roll both on screen at different zooms, each region is read once per view, and further frames read nothing.

   Tests: `the_roll_keeps_its_own_waveforms_beside_the_arrangements` (Task 1) and `the_strip_draws_ready_waveforms_without_more_reads` (Task 4).
4. **Lines group by output, in order.** Tracks sharing an output share a line in time order; "No Output" is last and has no buttons; a track with no regions makes no line.

   Tests: the `TE/RegionStripTests.swift` ports (Task 2).
5. **The toggle hides and persists.** "Audio" off removes the strip and its tree nodes, gives the notes the room back, and is saved as `showRegions: false`.

   Tests: `the_audio_toggle_hides_the_strip_and_is_saved` (Task 5).

---

### Task 1: One waveform cache per view

**Files:**
- Modify:
  - `crates/vizdaw-app/src/region_waves.rs`
  - `crates/vizdaw-app/src/store/opening.rs`: `want_roll_region_waves`, beside `want_region_waves` (:1019).
  - `crates/vizdaw-app/src/document.rs` (shared): `:478` `self.waves.cache.document_changed()` becomes `self.waves.document_changed()`, and `:590` `self.waves.cache.overviews_changed()` becomes `self.waves.overviews_changed()`.
  - `crates/vizdaw-app/src/piano_roll/model.rs`: `roll_slots_changed` calls `self.waves.drop_roll(id)` for each removed slot.
- Test: `crates/vizdaw-app/tests/region_waves.rs` (append)

**Interfaces:**
- Consumes: `DetailSlot` (`editor/windows.rs:41`; it is `Ord`, so it can key a `BTreeMap`).
- Produces:
  - `#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)] pub enum WaveView { Arrangement, Roll(DetailSlot) }`, re-exported from `region_waves`.
  - `WaveRequest` and `WaveReply` each gain `pub view: WaveView`. `RegionWaves` gains a `view` field. `RegionWaves::new(session)` is the arrangement's. `pub fn for_view(session, view: WaveView) -> Self` makes the others. `want` stamps the request, and `run` copies the view into the reply.
  - `DocWaves` gains `rolls: BTreeMap<DetailSlot, RegionWaves>`, plus:
    - `pub(crate) fn document_changed(&mut self)` and `pub(crate) fn overviews_changed(&mut self)`, which reach every cache;
    - `pub(crate) fn drop_roll(&mut self, slot: DetailSlot)`.

    A media change, handled in the `want_*` calls by `media_version`, also clears every cache.
  - `impl DocumentModel`:
    - `pub fn roll_region_wave_in(&self, slot: DetailSlot, region: &EventRow, media: &[MediaRow], ticks_per_point: f64) -> WaveLook` is the roll's `region_wave_in`. A slot with no cache yet reads `WaveLook::nothing(None)`, or `Offline` for offline media.
    - `pub fn want_roll_region_waves(&mut self, slot: DetailSlot, ticks_per_point: f64, wants: &[RegionWant]) -> usize` makes the slot's cache on first use.
    - `land_waves` routes each reply by `reply.view`. A reply for a dropped roll cache is ignored.
  - `DocumentStore::want_roll_region_waves(&mut self, doc: DocId, slot: DetailSlot, ticks_per_point: f64, wants: &[RegionWant]) -> usize`, which then calls `start_wave_reads(doc)`.

- [ ] **Step 1: Write the failing tests** (in `tests/region_waves.rs`, reusing its `media`, `region`, `span`, `wave`, `store_with` and `want` helpers):

```rust
use vizdaw_app::editor::{DetailSlot, TornId};

/// The arrangement (384 ticks per point) and the roll (96) hold their own
/// rows: each is read once, both read `ready`, and asking again reads
/// nothing (one shared cache would clear on every zoom).
#[test]
fn the_roll_keeps_its_own_waveforms_beside_the_arrangements() {
    let fake = Arc::new(demo_fake());
    fake.set_media(vec![media(5, None)]);
    fake.set_region_waveform(1, wave(OverviewStateRow::Ready));
    let (mut store, id) = store_with(&fake);
    let r = region(1, 0, BAR, 5);
    let pane = DetailSlot::Pane;
    for _ in 0..3 {
        store.want_region_waves(id, 384., &[want(&r, span(0, BAR), 160.)]);
        store.want_roll_region_waves(id, pane, 96., &[want(&r, span(0, BAR), 640.)]);
        store.run_reads();
    }
    assert_eq!(
        fake.region_waveform_asks(),
        vec![(1, 0, BAR, 160), (1, 0, BAR, 640)],
        "once per view"
    );
    let d = store.document(id).unwrap();
    let media_rows = d.media_rows();
    assert_eq!(d.region_wave(&r, 384.).state, WaveState::Ready);
    assert_eq!(
        d.roll_region_wave_in(pane, &r, &media_rows, 96.).state,
        WaveState::Ready
    );
    // A torn roll window has its own cache, empty until it asks.
    let torn = DetailSlot::Window(TornId(1));
    assert_eq!(
        d.roll_region_wave_in(torn, &r, &media_rows, 96.).state,
        WaveState::None
    );
}

/// Overview news and a new snapshot reach the roll's cache too: its
/// pending rows are asked again once.
#[test]
fn news_reaches_the_rolls_cache() {
    let fake = Arc::new(demo_fake());
    fake.set_media(vec![media(5, None)]);
    let (mut store, id) = store_with(&fake);
    let r = region(1, 0, BAR, 5);
    let pane = DetailSlot::Pane;
    store.want_roll_region_waves(id, pane, 96., &[want(&r, span(0, BAR), 640.)]);
    store.run_reads();
    assert_eq!(
        store.want_roll_region_waves(id, pane, 96., &[want(&r, span(0, BAR), 640.)]),
        0,
        "pending: not before the news"
    );
    fake.set_region_waveform(1, wave(OverviewStateRow::Ready));
    fake.set_idle_overviews_changed();
    assert!(store.document_mut(id).unwrap().idle());
    assert_eq!(
        store.want_roll_region_waves(id, pane, 96., &[want(&r, span(0, BAR), 640.)]),
        1
    );
}
```

  Check the `TornId` constructor and path against `editor/windows.rs` and use what is there.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test region_waves` (under the alarm). Expected: FAIL to compile: no `want_roll_region_waves`, no `roll_region_wave_in`.
- [ ] **Step 3: Implement** the Interfaces above. `drop_roll` runs from `roll_slots_changed` for each slot it removes.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app` (under the alarm). Expected: PASS, including the existing `region_waves` and `arrangement` tests unchanged.
- [ ] **Step 5: Commit** `feat(app): one region waveform cache per view (arrangement, each roll)`.

### Task 2: The strip's layout

**Files:**
- Create: `crates/vizdaw-app/src/piano_roll/region_strip.rs`
- Modify:
  - `crates/vizdaw-app/src/piano_roll/mod.rs`: `mod region_strip; pub use region_strip::{…}`.
  - `crates/vizdaw-app/src/testing.rs` (shared, append only): `region_out_fake`.
  - `crates/vizdaw-app/tests/support/mod.rs`: add `region_out_fake` to the re-export.
- Test: `crates/vizdaw-app/tests/region_strip.rs` (new)

**Interfaces:**
- Consumes: `arrangement::{Point, Rect, TimeAxis}`, `piano_roll::NoteDrag::time_delta` (`drag.rs:89`), `editor::Snap`, `MeterEntryRow`.
- Produces (`region_strip.rs`, every constant citing its Swift line):
  - `pub const ROW_HEIGHT: f32 = 22.;` (`E/RegionStrip.swift:35`)
  - `pub const SIDE: f32 = 64.;` (`E/PianoRollContainer.swift:24`; equal to the GPUI `piano_roll::SIDE_WIDTH`)
  - `pub const NO_OUTPUT: &str = "No Output";` (`:58`)
  - `pub const NO_STRIP_MESSAGE: &str = "This output has no mixer strip.";` (`M/PianoRollModel.swift:154`)
  - `pub const MOVE_REGION: &str = "Move Region";` (`E/RegionStripView.swift:249`)
  - `pub const GROUP: &str = "Audio Regions";` (`:346`)
  - `pub const AUDIO: &str = "Audio";` (`S/PianoRollPane.swift:70`)
  - `#[derive(Debug, Clone, PartialEq)] pub struct RegionItem { pub lane: LaneRef, pub row: EventRow }`
  - `#[derive(Debug, Clone, PartialEq)] pub struct RegionLine { pub output: Option<u64>, pub title: String, pub items: Vec<RegionItem> }`
  - `#[derive(Debug, Clone, PartialEq)] pub enum RegionHit { Mute(u64), Solo(u64), Region(RegionItem), None }`
  - `#[derive(Debug, Clone, PartialEq)] pub struct RegionLane { pub lane: LaneRef, pub output: Option<u64>, pub regions: Vec<EventRow> }`
  - `pub fn lines(lanes: &[RegionLane], names: &HashMap<u64, String>) -> Vec<RegionLine>`: lines in first-seen output order; a missing name is `format!("Output {o}")` (`:56`); lanes with no output go to a last "No Output" line; each line's items are sorted by `row.tick`, and the sort is stable.
  - `pub fn height(lines: usize) -> f32`: 0 for none, else `lines × 22 + 1` (`:62`).
  - `pub fn rect(r: &EventRow, line: usize, axis: &TimeAxis) -> Rect`: `x = SIDE + axis.x(tick)`, `y = 22·line + 2`, `width = max(axis.x(tick + duration) − axis.x(tick), 3)`, `height = 18` (`:66-70`).
  - `pub fn title_covered(title: Rect, line: &RegionLine, index: usize, axis: &TimeAxis) -> bool` (`:75-79`).
  - `pub fn mute_rect(line: usize) -> Rect` (`x 4, y 22·line + 3, 18 × 16`) and `pub fn solo_rect(line: usize) -> Rect` (`x 24`, the same otherwise) (`:81-82`).
  - `pub fn hit(p: Point, lines: &[RegionLine], axis: &TimeAxis) -> RegionHit` (`:84-99`). In the side column only a line with an output has buttons. In the body the last region whose rect contains `p` wins. A non-finite or negative `y` is `None`.
  - `pub fn move_command(item: &RegionItem, raw_ticks: i64, snap: &Snap, meter: &[MeterEntryRow]) -> Option<EditCommand>`: `NoteDrag::time_delta(raw_ticks, item.row.tick, snap, meter)`. A delta of 0 is `None`, else `Event { edit: Move { events: vec![id], delta, to_lane: None } }` (`:120-125`).
  - `pub fn strip_label(name: &str, offline: bool) -> String`: offline gives "Offline" when `name` is empty, else `format!("{name} \u{2014} Offline")`; not offline gives `name` (`E/RegionDrawing.swift:221-223`).
- Produces (`testing.rs`): `pub fn region_out_fake() -> FakeSession`, Swift's `audioFake` (`T/RegionOutputTests.swift:6-23`). It is `roll_fake()` plus:
  - track Loop (33): `audio_out: Some(7)`, `audio_out_name: Some("Audio 1-2")`, `region_count: 1`, `kind: TrackKindRow::Audio` (check the variant name in `core-ffi/src/tracks.rs`), appended to Song's (3) tracks;
  - region 8 on 3/33: `EventRow::blank(8, 0, EventKindRow::AudioRegion)`, `duration: 61_440`, `media: Some(5)`, `frames: 96_000`;
  - `set_media(vec![audio_media_row()])`;
  - the mixer: `strip_row(40, "Audio 1-2", StripKindRow::AudioPath { path: 7 })` and `strip_row(0, "Master", StripKindRow::Master)`.

- [ ] **Step 1: Write the failing tests** (`tests/region_strip.rs`, Swift `TE/RegionStripTests.swift`):

```rust
//! Swift `RegionStripTests`: the strip's lines, rects, hits and move.

mod support;

use std::collections::HashMap;

use vizdaw_app::arrangement::{Point, Rect, TimeAxis};
use vizdaw_app::editor::Snap;
use vizdaw_app::piano_roll::{
    NO_OUTPUT, RegionHit, RegionItem, RegionLane, RegionLine, SIDE, height, hit, lines,
    move_command, strip_label, title_covered,
};
use vizdaw_ffi::edit::{EditCommand, EventEdit, LaneRef};
use vizdaw_ffi::events::{EventKindRow, EventRow, MeterEntryRow};

const Q: i64 = 15_360;
const A: LaneRef = LaneRef { seq: 3, lane: 40 };
const B: LaneRef = LaneRef { seq: 3, lane: 41 };
const C: LaneRef = LaneRef { seq: 3, lane: 42 };

fn region(id: u64, tick: i64) -> EventRow {
    let mut r = EventRow::blank(id, tick, EventKindRow::AudioRegion);
    r.duration = 2 * Q;
    r
}

fn lane(lane: LaneRef, output: Option<u64>, regions: Vec<EventRow>) -> RegionLane {
    RegionLane { lane, output, regions }
}

fn axis() -> TimeAxis {
    TimeAxis::new(96., 0)
}

fn meter() -> Vec<MeterEntryRow> {
    vec![MeterEntryRow { tick: 0, num: 4, den: 4, sharps: 0, minor: false }]
}

#[test]
fn one_line_per_output_path_in_lane_order_no_output_last() {
    let names = HashMap::from([(7, "Audio 1-2".to_owned())]);
    let ls = lines(
        &[
            lane(C, None, vec![region(9, 0)]),
            lane(A, Some(7), vec![region(2, Q), region(1, 0)]),
            lane(LaneRef { seq: 3, lane: 43 }, Some(8), vec![]),
            lane(B, Some(7), vec![region(3, 4 * Q)]),
        ],
        &names,
    );
    let titles: Vec<&str> = ls.iter().map(|l| l.title.as_str()).collect();
    assert_eq!(titles, ["Audio 1-2", NO_OUTPUT]);
    assert_eq!(ls[0].output, Some(7));
    let ids: Vec<u64> = ls[0].items.iter().map(|i| i.row.id).collect();
    assert_eq!(ids, [1, 2, 3], "time order across tracks");
    assert_eq!(ls[1].items[0].lane, C);
    let unnamed = lines(&[lane(A, Some(5), vec![region(1, 0)])], &HashMap::new());
    assert_eq!(unnamed[0].title, "Output 5");
    assert_eq!(height(0), 0.);
    assert_eq!(height(2), 45.);
}

/// Final review V1: the title is left out where a region covers it.
#[test]
fn the_line_title_gives_way_to_a_region() {
    let title = Rect { x: SIDE + 4., y: 4., width: 30., height: 12. };
    let early = RegionLine {
        output: Some(7),
        title: "Au".into(),
        items: vec![RegionItem { lane: A, row: region(1, 0) }],
    };
    let late = RegionLine {
        items: vec![RegionItem { lane: A, row: region(1, 8 * Q) }],
        ..early.clone()
    };
    assert!(title_covered(title, &early, 0, &axis()));
    assert!(!title_covered(title, &late, 0, &axis()));
}

#[test]
fn hits_find_buttons_and_regions() {
    let ls = lines(
        &[lane(A, Some(7), vec![region(1, Q)]), lane(C, None, vec![region(9, 0)])],
        &HashMap::new(),
    );
    let at = |x: f32, y: f32| hit(Point { x, y }, &ls, &axis());
    assert_eq!(at(10., 11.), RegionHit::Mute(7));
    assert_eq!(at(30., 11.), RegionHit::Solo(7));
    assert_eq!(at(10., 33.), RegionHit::None, "No Output has no buttons");
    assert_eq!(
        at(SIDE + 200., 11.),
        RegionHit::Region(RegionItem { lane: A, row: region(1, Q) })
    );
    assert_eq!(at(SIDE + 50., 11.), RegionHit::None);
    assert_eq!(at(10., 99.), RegionHit::None);
    assert_eq!(at(10., f32::NAN), RegionHit::None);
}

#[test]
fn a_region_drag_moves_it_snapping_its_start() {
    let mut bar = Snap::default();
    bar.enabled = true;
    bar.division = vizdaw_app::editor::Division::Bar;
    let item = RegionItem { lane: A, row: region(1, Q) };
    assert_eq!(
        move_command(&item, 3 * Q, &bar, &meter()),
        Some(EditCommand::Event {
            edit: EventEdit::Move { events: vec![1], delta: 3 * Q, to_lane: None }
        })
    );
    let quarter = Snap::default();
    assert_eq!(move_command(&item, 100, &quarter, &meter()), None, "back on its quarter");
}

#[test]
fn the_strip_label_says_offline() {
    assert_eq!(strip_label("Loop", false), "Loop");
    assert_eq!(strip_label("Loop", true), "Loop \u{2014} Offline");
    assert_eq!(strip_label("", true), "Offline");
}
```

  `Snap::default()` must be a quarter with snap on, as Swift's `Snap()`; check `editor/snap.rs:70` and the `Division::Bar` variant name. Keep the two assertions. Assert also that `SIDE == vizdaw_gpui::piano_roll::SIDE_WIDTH` in Task 4's GPUI tests; the app crate cannot see GPUI.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test region_strip`. Expected: FAIL to compile (no `region_strip` items).
- [ ] **Step 3: Implement** the Interfaces above, and the fixture.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(app): the piano roll region strip's layout`.

### Task 3: The strip's reads, M and S, and the region press in the app

**Files:**
- Modify:
  - `crates/vizdaw-app/src/piano_roll/region_strip.rs`
  - `crates/vizdaw-app/src/piano_roll/settings.rs`: doc comment only. `show_regions` is drawn now; `expression` and `show_expression` are still carried as read.
- Test: `crates/vizdaw-app/tests/region_strip.rs` (append)

**Interfaces:**
- Consumes:
  - Task 2's layout;
  - `DocumentModel::{roll_lane_notes_in, lane_events_read, roll_row, roll_select_in, begin_gesture_from, update_gesture, end_gesture, cancel_gesture, gesture_serial, layout, with_mixer, mixer}`;
  - `GestureOrigin::RegionStrip` (`select_modify/exact.rs:24`; `exact_request` gives no panel for it);
  - `MixerModel::{toggle_mute, toggle_solo, strip, strips}`;
  - `editor::GESTURE_OPEN`;
  - `arrangement::tool_machine::{ToolMachine, MachineEvent, Modifiers}`.
- Produces (`impl DocumentModel` unless noted):
  - `pub fn roll_region_lanes_in(&self, slot: DetailSlot) -> Vec<RegionLane>` (`M/PianoRollModel.swift:136-138`). These are the shown lanes (`roll_lane_notes_in`), each with its row's `audio_out` and its `AudioRegion` events from `lane_events_read`, which is cached per version.
  - `pub fn roll_output_strips(&self) -> HashMap<u64, StripRow>`: the audio-path strips of `self.mixer()` by path. It is empty while no mixer is made, and it never makes one (`:142-151`).
  - `pub fn roll_region_lines_in(&self, slot: DetailSlot) -> Vec<RegionLine>`: `lines(…)` with names from the strips. Where a path has no strip, the name is the first lane's `audio_out_name` (Ruling 3).
  - `pub fn set_output_mute(&mut self, output: u64, on: bool)` and `pub fn set_output_solo(&mut self, output: u64, on: bool)` (`:156-190`):
    - while a gesture is open, the status is `GESTURE_OPEN` and nothing is clicked;
    - with no strip for `output` once the mixer is made, the status is `NO_STRIP_MESSAGE`;
    - otherwise `with_mixer(|m, d| …)` clicks `toggle_mute` or `toggle_solo` on that strip when its state differs from `on`.
  - `pub struct StripFrame { pub axis: TimeAxis, pub lines: Vec<RegionLine> }` (strip points: x includes the side column, y from the strip's top).
  - `#[derive(Default)] pub struct StripPointer { machine: ToolMachine<RegionHit>, moving: Option<StripMove> }` with `pub fn pressing(&self) -> bool` and `pub fn moving(&self) -> bool`. `StripMove` is private: `{ item: RegionItem, start_tick: i64, serial: Option<u64> }`.
  - `pub fn strip_mouse_down_in(&mut self, slot: DetailSlot, p: &mut StripPointer, f: &StripFrame, at: Point, clicks: u32, m: Modifiers)`.
  - `pub fn strip_mouse_drag_in(&mut self, slot: DetailSlot, p: &mut StripPointer, f: &StripFrame, to: Point, m: Modifiers)`.
  - `pub fn strip_mouse_up_in(&mut self, slot: DetailSlot, p: &mut StripPointer, f: &StripFrame, at: Point, m: Modifiers)`.
  - `pub fn strip_cancel_in(&mut self, slot: DetailSlot, p: &mut StripPointer) -> bool`: Escape and detach. It cancels the machine, and aborts the open gesture only when its serial is the move's own. It answers whether anything was cancelled.
  - The machine's events (`E/RegionStripView.swift:243-281, 329-340`):
    - `Click(Mute(o))` calls `set_output_mute(o, !strips[o].mute)`; `Click(Solo(o))` likewise.
    - `Click(Region(item))` calls `roll_select_in(slot, &[(item.lane, item.row.id)], m.shift)`.
    - `Begin(Region(item))` calls `begin_gesture_from(MOVE_REGION, vec![(lane.seq, lane.lane)], GestureOrigin::RegionStrip)`. On success it keeps `StripMove { item, start_tick: axis.tick_at(from.x − SIDE), serial: gesture_serial() }`.
    - `Move` calls `update_gesture(move_command(item, axis.tick_at(to.x − SIDE) − start_tick, &layout().snap, &meter))`, and `End` calls `end_gesture` with the same.
    - `Cancel` calls `strip_cancel_in`.
    - The meter is the detail's sequence's (as `roll_snap` reads it).

- [ ] **Step 1: Write the failing tests** (append to `tests/region_strip.rs`; Swift `T/RegionOutputTests.swift:27-83`, `T/PianoRollViewTests.swift:346-363`, `T/ExactGestureTests.swift:196-207`):

```rust
use std::sync::Arc;

use support::{FakeSession, region_out_fake};
use vizdaw_app::DocumentModel;
use vizdaw_app::arrangement::Modifiers;
use vizdaw_app::editor::{DetailEditorKind, DetailSlot, EditorTarget, GESTURE_OPEN};
use vizdaw_app::piano_roll::{MOVE_REGION, NO_STRIP_MESSAGE, StripFrame, StripPointer};
use vizdaw_ffi::VizError;
use vizdaw_ffi::events::{AutomationTargetRow as Target, GesturePhaseRow as Phase};

const PANE: DetailSlot = DetailSlot::Pane;
const LOOP: LaneRef = LaneRef { seq: 3, lane: 33 };

/// Song's roll on `region_out_fake` (a sequence target shows Loop).
fn song() -> (Arc<FakeSession>, DocumentModel) {
    let f = Arc::new(region_out_fake());
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.open_detail(EditorTarget::Sequence { seq: 3 }, Some(DetailEditorKind::PianoRoll));
    (f, m)
}

fn frame(m: &DocumentModel) -> StripFrame {
    StripFrame { axis: TimeAxis::new(96., 0), lines: m.roll_region_lines_in(PANE) }
}

#[test]
fn a_sequence_target_shows_region_lanes_and_their_output() {
    let (_, mut m) = song();
    let loop_lane = m
        .roll_region_lanes_in(PANE)
        .into_iter()
        .find(|l| l.lane == LOOP)
        .expect("Loop shown");
    assert_eq!(loop_lane.output, Some(7));
    let ids: Vec<u64> = loop_lane.regions.iter().map(|r| r.id).collect();
    assert_eq!(ids, [8]);
    assert!(m.roll_output_strips().is_empty(), "no mixer made by a read");
    assert_eq!(m.roll_region_lines_in(PANE)[0].title, "Audio 1-2", "the track's output name");
    m.ensure_mixer();
    assert_eq!(m.roll_output_strips()[&7].id, 40);
}

#[test]
fn mute_and_solo_click_the_output_paths_strip() {
    let (f, mut m) = song();
    m.set_output_mute(7, true);
    m.set_output_solo(7, true);
    let phases: Vec<(Target, Phase)> = f.gestures().into_iter().map(|(t, p, _)| (t, p)).collect();
    let mute = Target::StripMute { strip: 40 };
    let solo = Target::StripSolo { strip: 40 };
    assert_eq!(
        phases,
        vec![
            (mute, Phase::Touch { value: Some(1.) }),
            (mute, Phase::Value { value: 1. }),
            (mute, Phase::Release),
            (solo, Phase::Touch { value: Some(1.) }),
            (solo, Phase::Value { value: 1. }),
            (solo, Phase::Release),
        ]
    );
    assert!(!f.calls().iter().any(|c| c.starts_with("mute") || c.starts_with("solo")), "no direct call");
}

#[test]
fn an_output_click_whose_value_fails_still_releases() {
    let (f, mut m) = song();
    m.ensure_mixer();
    f.refuse_next("gesture_value", VizError::Model { message: "boom".into() });
    m.set_output_mute(7, true);
    let phases: Vec<Phase> = f.gestures().into_iter().map(|(_, p, _)| p).collect();
    assert_eq!(phases.first(), Some(&Phase::Touch { value: Some(1.) }));
    assert_eq!(phases.last(), Some(&Phase::Release));
}

#[test]
fn output_buttons_wait_for_an_open_drag() {
    let (f, mut m) = song();
    assert!(m.begin_gesture("Move Notes", vec![(3, 31)]));
    m.set_output_mute(7, true);
    assert!(f.gestures().is_empty());
    assert_eq!(m.status(), Some(GESTURE_OPEN));
}

#[test]
fn an_output_without_a_strip_says_so() {
    let (f, mut m) = song();
    m.set_output_solo(99, true);
    assert_eq!(m.status(), Some(NO_STRIP_MESSAGE));
    assert!(f.gestures().is_empty());
}

#[test]
fn a_click_selects_the_region_and_its_track() {
    let (_, mut m) = song();
    let f = frame(&m);
    let mut p = StripPointer::default();
    let at = Point { x: SIDE + 50., y: 11. };
    m.strip_mouse_down_in(PANE, &mut p, &f, at, 1, Modifiers::NONE);
    m.strip_mouse_up_in(PANE, &mut p, &f, at, Modifiers::NONE);
    assert_eq!(m.selection().events, vec![8]);
    assert_eq!(m.selection().lanes, vec![LOOP]);
    assert_eq!(m.roll_edit_lane_in(PANE), Some(LOOP), "Insert Into follows");
}

#[test]
fn a_drag_moves_the_pressed_region_snapped() {
    let (f, mut m) = song();
    m.update_layout(|l| l.snap.enabled = false);
    // Something else selected: the move is the pressed region's only.
    m.set_selection(vizdaw_ffi::selection::SelectionRow {
        time_range: None,
        lanes: vec![LaneRef { seq: 3, lane: 31 }],
        events: vec![1],
    });
    let fr = frame(&m);
    let mut p = StripPointer::default();
    m.strip_mouse_down_in(PANE, &mut p, &fr, Point { x: SIDE + 50., y: 11. }, 1, Modifiers::NONE);
    m.strip_mouse_drag_in(PANE, &mut p, &fr, Point { x: SIDE + 210., y: 11. }, Modifiers::NONE);
    assert_eq!(m.gesture().map(|g| g.label.as_str()), Some(MOVE_REGION));
    m.strip_mouse_up_in(PANE, &mut p, &fr, Point { x: SIDE + 210., y: 11. }, Modifiers::NONE);
    assert_eq!(
        f.gesture_edits().last(),
        Some(&EditCommand::Event {
            edit: EventEdit::Move { events: vec![8], delta: 160 * 96, to_lane: None }
        })
    );
    assert!(f.calls().contains(&format!("begin_edit({MOVE_REGION})")));
    assert_eq!(f.calls().last().map(String::as_str), Some("end_edit"));
}

/// Swift `leavingTheWindowCancelsARegionMove`.
#[test]
fn leaving_the_roll_cancels_a_region_move() {
    let (f, mut m) = song();
    let fr = frame(&m);
    let mut p = StripPointer::default();
    m.strip_mouse_down_in(PANE, &mut p, &fr, Point { x: SIDE + 50., y: 11. }, 1, Modifiers::NONE);
    m.strip_mouse_drag_in(PANE, &mut p, &fr, Point { x: SIDE + 150., y: 11. }, Modifiers::NONE);
    assert!(m.strip_cancel_in(PANE, &mut p));
    assert!(m.gesture().is_none());
    assert_eq!(f.calls().last().map(String::as_str), Some("abort_edit"));
    m.strip_mouse_up_in(PANE, &mut p, &fr, Point { x: SIDE + 150., y: 11. }, Modifiers::NONE);
    assert!(m.gesture().is_none());
    assert!(!f.calls().iter().any(|c| c == "end_edit"));
}

/// A strip cancel with no move of its own leaves another view's drag.
#[test]
fn cancelling_aborts_only_its_own_move() {
    let (f, mut m) = song();
    assert!(m.begin_gesture("Move Notes", vec![(3, 31)]));
    let mut p = StripPointer::default();
    assert!(!m.strip_cancel_in(PANE, &mut p));
    assert!(m.gesture().is_some());
    assert!(!f.calls().iter().any(|c| c == "abort_edit"));
}

/// Swift `aRegionMoveAppliesInExactMode`: no panel for the strip.
#[test]
fn a_region_move_applies_in_exact_mode() {
    let (f, mut m) = song();
    m.set_exact_mode(true);
    let fr = frame(&m);
    let mut p = StripPointer::default();
    m.strip_mouse_down_in(PANE, &mut p, &fr, Point { x: SIDE + 50., y: 11. }, 1, Modifiers::NONE);
    m.strip_mouse_drag_in(PANE, &mut p, &fr, Point { x: SIDE + 150., y: 11. }, Modifiers::NONE);
    m.strip_mouse_up_in(PANE, &mut p, &fr, Point { x: SIDE + 150., y: 11. }, Modifiers::NONE);
    assert_eq!(f.calls().last().map(String::as_str), Some("end_edit"));
    assert!(!m.take_modify_present());
}

/// M in the side column clicks the line's strip (no pane leak: a second
/// document's mixer is untouched).
#[test]
fn a_side_column_click_toggles_mute() {
    let (f, mut m) = song();
    let (other, _second) = song();
    m.ensure_mixer();
    let fr = frame(&m);
    let mut p = StripPointer::default();
    let at = Point { x: 10., y: 11. };
    m.strip_mouse_down_in(PANE, &mut p, &fr, at, 1, Modifiers::NONE);
    m.strip_mouse_up_in(PANE, &mut p, &fr, at, Modifiers::NONE);
    assert_eq!(f.gestures().first().map(|g| g.0), Some(Target::StripMute { strip: 40 }));
    assert!(other.gestures().is_empty());
}
```

  Adjust accessors to the crate's names where they differ: `selection()`, `status()`, `gesture().label`, `set_selection`, `ensure_mixer`, the `VizError::Model` shape. Keep every assertion.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test region_strip`. Expected: FAIL to compile (no `roll_region_lanes_in`, `StripPointer`, …).
- [ ] **Step 3: Implement** the Interfaces above.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(app): the region strip's reads, mute and solo, and region press`.

### Task 4: The strip drawn under the notes

**Files:**
- Create: `crates/vizdaw-gpui/src/region_strip.rs`
- Modify:
  - `crates/vizdaw-gpui/src/lib.rs` (shared): `pub mod region_strip;`.
  - `crates/vizdaw-gpui/src/piano_roll.rs`:
    - `RollState` gains `pub(crate) strip: Option<region_strip::StripState>`, built in `RollState::of`.
    - `PianoRoll` gains `strip_layout: Rc<Cell<Bounds<Pixels>>>`, `strip_pointer: StripPointer` and `mixer_asked: Rc<Cell<bool>>`. `unmount` resets all three.
    - `render` wraps the existing keyboard and notes row in a `flex_col`: that row (`flex_1`, `min_h(px(80.))`), then the strip (`flex_none`, `h(height)`), when `state.strip` is `Some`.
    - The module doc replaces "The region strip and the expression pane are not here yet" with one line on the strip; the expression pane stays "not here yet".
  - `crates/vizdaw-gpui/src/region_drawing.rs`:
    - `pub(crate) fn paint_region_with(d: &RegionDraw, o, pill: bool, window, cx)`; `paint_region` calls it with `true`.
    - `pub(crate) fn visible_want(e: &EventRow, look: &WaveLook, rect: Rect, from_x: f32, to_x: f32, axis: &TimeAxis) -> Option<RegionWant>`: the arrangement's `region_want` arithmetic (`arrangement.rs:1722-1746`) on a rect clipped to `from_x..to_x`. The arrangement keeps its own copy (backlog row, Task 7).
- Test: `crates/vizdaw-gpui/tests/piano_roll.rs` (append)

**Interfaces:**
- Consumes: Tasks 1–3; `RegionDraw`, `wave_rect`; `region_a11y_label` and `region_name` (`vizdaw_app::arrangement`); `RegistryScope::record_value`; `strip_palette::tokens`.
- Produces (`region_strip.rs`):
  - `pub use vizdaw_app::piano_roll::{GROUP, AUDIO};`
  - `pub(crate) struct StripState`, with these fields:
    - `lines: Vec<RegionLine>`;
    - `buttons: HashMap<u64, (bool, bool)>` (mute and solo by output, from `roll_output_strips`, empty before the mixer is made);
    - `regions: HashMap<u64, RegionLook>`, where `RegionLook { look: WaveLook, offline: bool, label: String, a11y: String }`;
    - `selected: HashSet<u64>`;
    - `tool: Tool`;
    - `needs_mixer: bool` (some line has an output and `d.mixer()` is `None` and not `mixer_refused()`).
  - `pub(crate) fn StripState::of(d: &DocumentModel, slot: DetailSlot, axis: &TimeAxis, bars: &MeterBars) -> Option<StripState>`: `None` when `layout().piano_roll.show_regions` is false or there are no lines.
    - `label` is `strip_label(lane name, offline)`.
    - `a11y` is `region_a11y_label(row, region_name(row, media name), lane name or "a track", bars, offline)` (`E/RegionStripView.swift:371-374`).
  - `pub(crate) fn render(roll: &PianoRoll, state: &StripState, axis: TimeAxis, scope: &mut RegistryScope, cx: &mut Context<DocumentWindow>) -> AnyElement`:
    - one `canvas` the strip's full width;
    - prepaint stores its bounds in `strip_layout`, collects `visible_want`s for regions whose look needs rows and defers `want_roll_region_waves(slot, tpp, wants)`, and defers `d.ensure_mixer()` once when `needs_mixer && !mixer_asked`;
    - paint draws:
      - the background and the 1-point top line;
      - per line: M and S (letters "M" and "S", `E/RegionStripView.swift:117-118`) when it has an output;
      - then, clipped to `x ≥ SIDE`, the regions with `paint_region_with(…, pill: false)` and their label at `(rect.x + 4, rect.y + BAND + 0.5)`;
      - then the title at `(SIDE + 4, 22·i + 4)` unless `title_covered`.
  - Tree records, in this order: a `group` `GROUP`, then per line its `button`s `"Mute {title}"` and `"Solo {title}"` (value "on"/"off"), then each region on screen as a `button` labelled `a11y`, valued `look.state.as_str()`, and selected when in `selected`.

- [ ] **Step 1: Write the failing tests** (append to `tests/piano_roll.rs`; add a `redraw(n)` helper to `Setup` as `tests/arrangement.rs` has one):

```rust
use vizdaw_app::testing::{ScriptedWave, region_out_fake};
use vizdaw_ffi::OverviewStateRow;

const STRIP: &str = "Audio Regions";
const TONE: &str = "Region tone on Loop, bar 1, gain 0.0 dB";

/// Song's roll on `region_out_fake` (Chords, Bass and Loop shown).
fn song_roll(cx: &mut TestAppContext) -> Setup {
    roll_on(cx, region_out_fake(), EditorTarget::Sequence { seq: 3 })
}

impl Setup {
    fn strip(&mut self) -> Vec<Element> {
        let g = self.element("group", STRIP);
        self.inside(&g)
    }
}

#[gpui::test]
fn the_strip_shows_under_the_notes_with_its_buttons_and_region(cx: &mut TestAppContext) {
    let mut s = song_roll(cx);
    assert_eq!(vizdaw_app::piano_roll::SIDE, vizdaw_gpui::piano_roll::SIDE_WIDTH);
    let group = s.element("group", STRIP);
    let canvas = s.canvas();
    assert_eq!(group.bounds.size.height, px(23.), "one line: 22 + 1");
    assert_eq!(group.bounds.origin.y, canvas.origin.y + canvas.size.height);
    let labels: Vec<(String, Option<String>)> =
        s.strip().into_iter().map(|e| (e.label, e.value)).collect();
    assert_eq!(
        labels,
        vec![
            ("Mute Audio 1-2".into(), Some("off".into())),
            ("Solo Audio 1-2".into(), Some("off".into())),
            (TONE.into(), Some("pending".into())),
        ]
    );
    let region = s.element("button", TONE);
    assert_eq!(region.bounds.origin.x, group.bounds.origin.x + px(64.));
    assert_eq!(region.bounds.size.width, px(640.).min(group.bounds.size.width - px(64.)));
}

#[gpui::test]
fn the_strip_makes_the_mixer_once(cx: &mut TestAppContext) {
    let mut s = song_roll(cx);
    let reads = s.fake.mixer_reads();
    assert!(reads >= 1, "made after the first frame");
    s.redraw(3);
    assert_eq!(s.fake.mixer_reads(), reads, "not every frame");
}

#[gpui::test]
fn the_strip_draws_ready_waveforms_without_more_reads(cx: &mut TestAppContext) {
    let mut s = song_roll(cx);
    let asked = s.fake.count("region_waveform");
    assert!(asked >= 1);
    s.redraw(3);
    assert_eq!(s.fake.count("region_waveform"), asked, "no busy loop");
    s.fake.set_region_waveform(
        8,
        ScriptedWave { state: OverviewStateRow::Ready, channels: 1, min: -0.5, max: 0.5 },
    );
    s.fake.set_idle_overviews_changed();
    s.redraw(2);
    s.cx.run_until_parked();
    let value = s.strip().into_iter().find(|e| e.label == TONE).and_then(|e| e.value);
    assert_eq!(value.as_deref(), Some("ready"));
    let settled = s.fake.count("region_waveform");
    s.redraw(3);
    assert_eq!(s.fake.count("region_waveform"), settled, "render reads none");
}

#[gpui::test]
fn a_track_target_without_regions_has_no_strip(cx: &mut TestAppContext) {
    let mut s = chords_roll(cx);
    assert!(s.find("group", STRIP).is_none());
}
```

  `tick`, the idle poll that lands news, is how `tests/arrangement.rs` delivers `set_idle_overviews_changed`. Use the same call here if `redraw` alone does not poll.
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test piano_roll` (under the alarm). Expected: FAIL: no "Audio Regions" group.
- [ ] **Step 3: Implement** the Interfaces above.
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui` (under the alarm). Expected: PASS, with the arrangement's wave tests unchanged and `no_source_file_keeps_a_colour_literal` green.
- [ ] **Step 5: Commit** `feat(gpui): the piano roll draws its audio region strip`.

### Task 5: The strip's presses and the Audio toggle

**Files:**
- Modify:
  - `crates/vizdaw-gpui/src/region_strip.rs`: the canvas's `on_mouse_down`, and the window-level move and up listeners in paint (as the note canvas does). A press first focuses the roll's canvas (`roll.focus`), so Escape reaches it.
  - `crates/vizdaw-gpui/src/piano_roll.rs`:
    - the bar's "Audio" `bar_button("roll-audio", AUDIO, AUDIO, 60., on, Some("on"/"off"), scope)` after "Exact" (`S/PianoRollPane.swift:68-70`); a click closes the bar menu and runs `d.update_layout(|l| l.piano_roll.show_regions = !l.piano_roll.show_regions)`;
    - `cancel_roll` (Escape) first tries the strip;
    - `drop_roll_presses` (detach and window loss) also calls `strip_cancel_in`;
    - `roll_closing` likewise.
- Test: `crates/vizdaw-gpui/tests/piano_roll.rs` (append)

**Interfaces:**
- Consumes: Task 3's `StripPointer`, `StripFrame` and `strip_*_in`; Task 4's `StripState`.
- Produces (`impl DocumentWindow`, in `region_strip.rs`):
  - `fn strip_press(&mut self, e: &MouseDownEvent, cx)`, `fn strip_drag_to(&mut self, at: Point<Pixels>, m: Modifiers, cx)`, `fn strip_release(&mut self, at: Point<Pixels>, m: Modifiers, cx)` and `pub(crate) fn cancel_strip(&mut self, cx) -> bool`.
  - Each converts the window point to strip points (`at − strip_layout.origin`). Each builds a `StripFrame` from the roll's axis and `roll_region_lines_in(slot)`, and calls the Task 3 method in `with_model`.

- [ ] **Step 1: Write the failing tests** (append to `tests/piano_roll.rs`):

```rust
use gpui::MouseMoveEvent;
use vizdaw_ffi::events::AutomationTargetRow as Target;

impl Setup {
    fn press(&mut self, at: gpui::Point<Pixels>, modifiers: Modifiers) {
        self.cx.simulate_event(MouseDownEvent {
            position: at,
            modifiers,
            button: MouseButton::Left,
            click_count: 1,
            first_mouse: false,
        });
        self.cx.run_until_parked();
    }
    fn drag_to(&mut self, at: gpui::Point<Pixels>) {
        self.cx.simulate_event(MouseMoveEvent {
            position: at,
            modifiers: Modifiers::none(),
            pressed_button: Some(MouseButton::Left),
        });
        self.cx.run_until_parked();
    }
    fn release(&mut self, at: gpui::Point<Pixels>) {
        self.cx.simulate_event(MouseUpEvent {
            position: at,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count: 1,
        });
        self.cx.run_until_parked();
    }
}

#[gpui::test]
fn m_and_s_click_the_outputs_strip(cx: &mut TestAppContext) {
    let mut s = song_roll(cx);
    s.fake.clear_gestures();
    let m = s.element("button", "Mute Audio 1-2").bounds.center();
    s.click_at(m);
    let solo = s.element("button", "Solo Audio 1-2").bounds.center();
    s.click_at(solo);
    let targets: Vec<Target> = s.fake.gestures().into_iter().map(|g| g.0).collect();
    assert_eq!(targets[..3], [Target::StripMute { strip: 40 }; 3]);
    assert_eq!(targets[3..], [Target::StripSolo { strip: 40 }; 3]);
}

#[gpui::test]
fn a_region_click_selects_it(cx: &mut TestAppContext) {
    let mut s = song_roll(cx);
    let r = s.element("button", TONE).bounds;
    s.click_at(point(r.origin.x + px(20.), r.center().y));
    assert_eq!(s.model(|d| d.selection().events.clone()), vec![8]);
    let selected = s.strip().into_iter().find(|e| e.label == TONE).unwrap();
    assert!(selected.selected);
}

#[gpui::test]
fn a_region_drag_moves_it_one_step(cx: &mut TestAppContext) {
    let mut s = song_roll(cx);
    s.update_model(|d| d.update_layout(|l| l.snap.enabled = false));
    let r = s.element("button", TONE).bounds;
    let from = point(r.origin.x + px(20.), r.center().y);
    s.press(from, Modifiers::none());
    s.drag_to(point(from.x + px(80.), from.y));
    s.drag_to(point(from.x + px(160.), from.y));
    s.release(point(from.x + px(160.), from.y));
    let delta = (160. * s.axis().ticks_per_point()).round() as i64;
    assert_eq!(
        s.fake.gesture_edits().last(),
        Some(&EditCommand::Event {
            edit: EventEdit::Move { events: vec![8], delta, to_lane: None }
        })
    );
    assert!(s.fake.calls().contains(&"begin_edit(Move Region)".to_owned()));
}

#[gpui::test]
fn escape_cancels_a_strip_drag(cx: &mut TestAppContext) {
    let mut s = song_roll(cx);
    let r = s.element("button", TONE).bounds;
    let from = point(r.origin.x + px(20.), r.center().y);
    s.press(from, Modifiers::none());
    s.drag_to(point(from.x + px(120.), from.y));
    s.keys("escape");
    assert!(s.model(|d| d.gesture().is_none()));
    assert_eq!(s.fake.calls().last().map(String::as_str), Some("abort_edit"));
    s.release(point(from.x + px(120.), from.y));
    assert!(!s.fake.calls().iter().any(|c| c == "end_edit"));
}

#[gpui::test]
fn the_audio_toggle_hides_the_strip_and_is_saved(cx: &mut TestAppContext) {
    let mut s = song_roll(cx);
    let before = s.canvas().size.height;
    assert_eq!(s.roll_control("button", "Audio").value.as_deref(), Some("on"));
    s.click("button", "Audio");
    assert_eq!(s.roll_control("button", "Audio").value.as_deref(), Some("off"));
    assert!(s.find("group", STRIP).is_none());
    assert_eq!(s.canvas().size.height, before + px(23.), "the notes get the room");
    assert!(!s.model(|d| d.layout().piano_roll.show_regions));
    let saved = s.saved_layout("vizdaw-10o-audio-toggle.vizdaw");
    assert_eq!(saved["pianoRoll"]["showRegions"], false);
    s.click("button", "Audio");
    assert!(s.find("group", STRIP).is_some());
}
```

  If `MouseMoveEvent` has other fields at the pin, fill them as the existing roll drag tests do (`dragging_moves_copies_transposes_and_resizes`, `:979`).
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test piano_roll`. Expected: FAIL: no "Audio" button; clicks do nothing.
- [ ] **Step 3: Implement** the Interfaces above.
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(gpui): the region strip's mute, solo, select, drag and Audio toggle`.

### Task 6: The e2e

**Files:**
- Modify: `crates/vizctl/tests/e2e_gpui.rs` (append at the end, with its helper)

- [ ] **Step 1: Write the e2e** `gpui_the_region_strip_mutes_solos_and_selects` (README 44, on the real core; the demo with audio: output "Audio 1-2" and track Loop with regions at bars 1 and 5, `core-engine/src/fixtures.rs:482-540`):

```rust
// ---- Slice 10o: the Piano Roll's audio region strip. The channel has no
// `ui.drag` and the roll's bar may be clipped at the Linux CI width, so
// the drag and the Audio toggle are left to the GPUI tests and M40/L46.

/// The nodes of the strip's group whose label starts with `prefix`.
fn strip_nodes(nodes: &Value, prefix: &str) -> Option<Vec<Value>> {
    let kids = children_of(nodes, "Audio Regions")?;
    Some(
        kids.as_array()?
            .iter()
            .filter(|n| n["label"].as_str().is_some_and(|l| l.starts_with(prefix)))
            .cloned()
            .collect(),
    )
}

/// README 44: ⌘1 with nothing selected on the audio demo shows Song's
/// roll with the strip "Audio 1-2" and Loop's two regions; M and S set
/// that mixer strip's mute and solo (Undo reverts the mute); a region
/// click selects it with its track.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_the_region_strip_mutes_solos_and_selects() {
    let home = temp_home();
    let mut app = App::start(home.path(), false);
    let opened = app.call("app.new_demo", json!({"audio": true}));
    let w = opened["window"].clone();
    app.wait(&w, json!({"condition": "documents_at_least", "count": 1}));
    app.call("command.run", json!({"id": "editors.piano_roll", "window": w}));
    app.wait(&w, json!({"condition": "detail_kind", "kind": "piano_roll"}));
    let regions = wait_in_tree(&mut app, &w, "two strip regions", |n| {
        strip_nodes(n, "Region ").filter(|r| r.len() == 2)
    });
    assert!(regions.iter().all(|r| r["label"].as_str().unwrap().contains(" on Loop, ")));

    let mute = wait_in_tree(&mut app, &w, "Mute Audio 1-2", |n| {
        strip_nodes(n, "Mute Audio 1-2")?.pop()
    });
    app.call("ui.click", json!({"window": w, "element": mute["id"]}));
    wait_for_state(&mut app, &w, "mixer", |m| strip_named(m, "Audio 1-2")["mute"] == true);
    app.call("command.run", json!({"id": "edit.undo", "window": w}));
    wait_for_state(&mut app, &w, "mixer", |m| strip_named(m, "Audio 1-2")["mute"] == false);

    let solo = wait_in_tree(&mut app, &w, "Solo Audio 1-2", |n| {
        strip_nodes(n, "Solo Audio 1-2")?.pop()
    });
    app.call("ui.click", json!({"window": w, "element": solo["id"]}));
    wait_for_state(&mut app, &w, "mixer", |m| strip_named(m, "Audio 1-2")["solo"] == true);
    let solo = wait_in_tree(&mut app, &w, "Solo lit", |n| {
        strip_nodes(n, "Solo Audio 1-2")?.pop().filter(|s| s["value"] == "on")
    });
    app.call("ui.click", json!({"window": w, "element": solo["id"]}));
    wait_for_state(&mut app, &w, "mixer", |m| strip_named(m, "Audio 1-2")["solo"] == false);

    app.call("ui.click", json!({"window": w, "element": regions[0]["id"]}));
    let s = selection(&mut app, &w);
    assert_eq!(s["events"].as_array().unwrap().len(), 1, "{s}");
    let doc = app.call("state.get", json!({"target": "document", "window": w}));
    let loop_id = doc["lanes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["name"] == "Loop")
        .map(|l| l["id"].clone())
        .expect("Loop");
    assert_eq!(s["lanes"][0]["lane"], loop_id, "{s}");
    app.quit();
}
```

  Read the field names `state.get mixer` and `selection` give (`mute`, `solo`, `events`, `lanes`) from the existing tests (`strip_named`, `gpui_the_piano_roll_draws_selects_and_deletes`). Use them as they are.
- [ ] **Step 2: Run** the e2e on the Mac (the Global Constraints commands, under the 2400-second alarm). Expected: PASS. When a step fails for an app reason, fix the app with a test that fails first, not the e2e.
- [ ] **Step 3: Commit** `e2e: the piano roll's region strip mutes, solos and selects`.

### Task 7: The checklist, manual checks and backlog

**Shared files:** all three docs. Edit only the rows and lines named.

**Files:**
- Modify:
  - `docs/superpowers/specs/2026-11-22-parity-checklist.md`
  - `docs/testing/manual-checks.md`
  - `docs/feature-backlog.md`

- [ ] **Step 1: Checklist** (Mac cells only; the Linux cells are the controller's post-CI tick):
  - **README headings:**
    - "Piano roll (plan 4b)" (:503): "S10o (44: `gpui_the_region_strip_mutes_solos_and_selects`; the drag and the Audio toggle: `piano_roll` tests; on screen: M40; 45, the Expression pane: later)".
    - "Regions in the editors (plan 5b)" (:510): append "; S10o (118's region strip waveform: `the_strip_draws_ready_waveforms_without_more_reads`; on screen: M40; the strip's handles and drop: later)".
- [ ] **Step 2: Manual checks.** M39 and L45 belong to slice 10n, so this slice uses M40 and L46. Check first that both are free.
  - **M40 (Mac)**, README 44 and 118's strip half, in the GPUI app:
    - File › Create Demo Project with Audio, then ⌘1 with nothing selected.
    - With Window › Mixer open: M and S on the strip, a mute toggled in the mixer, and ⌘Z.
    - Drag a region one bar right, then ⌘Z. Escape mid-drag. ⇧-click the second region.
    - The Audio toggle, then Save, close and reopen.
    - Import Audio… a real stereo WAV onto Loop, open the roll, and zoom the roll in and out.
    - A torn-off roll window (⌥⌘1) beside the pane's.
    - Each of the six themes.

    Expected:
    - The strip "Audio 1-2" shows Loop's regions at bars 1 and 5, labelled "Loop — Offline", since the demo's loop.wav is missing.
    - M and S light and match the mixer both ways, and ⌘Z reverts.
    - The drag moves on the grid as one "Move Region" step; Escape leaves no step.
    - The toggle hides the strip and stays off after reopening.
    - The imported region shows the same waveform as the arrangement, at every zoom, with no stall.
    - Both rolls draw their strips.
    - Every theme is legible.
  - **L46 (Linux, XWayland):**
    - the strip, M and S;
    - a region drag and Escape;
    - the "Audio" toggle in the roll's bar at the window's default width;
    - a torn-off roll window.

    Expected: as M40. Note if the roll's bar cuts "Audio" off at the default width.
- [ ] **Step 3: Backlog:**
  - Update "Drag-in of audio files from the file manager in GPUI" (:388): the strip now exists; what stays is its drop.
  - Add "The Piano Roll region strip's handles and fade-shape menu" for README 119–120 in the strip:
    - `E/RegionStrip.swift:107-117`;
    - `E/RegionStripView.swift:205-212, 251-306, 308-322`;
    - `T/RegionHandleViewTests.swift:104-170`.

    Note that the arrangement's own handles also wait.
  - Add "Region strip accessibility press": Swift's per-node press for M, S and the regions (`E/RegionStripView.swift:348-383`). GPUI's tree records them, and the channel clicks them by element.
  - Add "One `region_want` for the arrangement and the strip": `arrangement.rs` `Scene::region_want` and `region_drawing::visible_want` do the same arithmetic.
  - Add a "GPUI slice 10o: review leftovers" row for the minors found in review.
- [ ] **Step 4: Fill the Outcome** section of this plan (tasks, commit range, controller rulings), as 10m's.
- [ ] **Step 5: Commit** `docs: slice 10o checklist, manual checks and backlog`.

## Not in this slice

Each gets or keeps a backlog row (Task 7).
- **The strip's fade and gain handles, its gain readout and its fade-shape menu** (README 119–120 in the strip). The arrangement has none yet either.
- **Dropping files on the strip** (README 122's last case, `E/RegionStripView.swift:40-65`).
- **The Expression pane under the strip** (README 45): the audit's own NEW row, rated large.
- **The accessibility press per node** (VoiceOver and Orca actions); the tree records the nodes.

## Rulings made while planning

1. **Scope.** The slice covers README 44 (strip, M/S, select, move, Audio toggle) and the strip half of README 118 (the waveform). Handles, the fade menu and the drop wait. That is the audit's row, and the owner's "Audio toggle, and mute and solo buttons on the strip".
2. **One wave cache per view.** Swift read waveforms synchronously in `draw`, so each view asked at its own zoom. Here the cache is keyed to one zoom. Shared by the arrangement and the roll, it would clear on every frame and read without end. Each view, and each roll slot, gets its own `RegionWaves`, and requests carry their view.
3. **The mixer is made lazily, as everywhere in GPUI.**
   - Reads never make it. The strip makes it once per mount from a deferred call, as the track header's menu does (`track_headers.rs:1306-1310`).
   - Until then, M and S read off, and a line's title is the track's `audio_out_name`. That name is the core's output name, the same as the strip's name in the demo; "Output <n>" is the last fallback. Swift had the mixer at hand and used the strip's name only.
4. **The strip is one canvas with Swift's hit test.** It does not use per-button elements. M and S are painted 18 × 16 buttons and recorded as `button` nodes with on/off values. Regions are recorded with the arrangement's label and their wave state, as the arrangement records them.
5. **Layout.** The strip runs the roll's full width under the keyboard column and the notes. Its height is `lines × 22 + 1`. The notes keep at least 80 points (Swift's container clamp). With no lines, or with "Audio" off, there is no strip and no tree node.
6. **No new control-channel command.** Swift had none for the strip or its toggle. The e2e clicks tree nodes. It leaves the drag (no `ui.drag`) and the bar toggle (Linux CI width) to the GPUI tests and M40/L46.
7. **The press model lives in the app crate** (`StripPointer`), as the roll's `RollPointer` does, so Swift's view tests port as model tests. A strip cancel aborts only the gesture its own move opened.
8. **A press focuses the roll's canvas**, so Escape cancels the drag, as Swift's `makeFirstResponder(self)`. Delete with a region selected still deletes the selected notes only (`roll_delete_selected`), as before.

## Controller decisions

- Ruling 3: confirm the title fallback to the track's output name while the mixer is not yet made.
- Ruling 6: confirm the Audio toggle stays out of the e2e.

## Outcome

Six implementation tasks plus this docs task (5090095f plan commit; implementation f45bb74b..9423fc87, then this docs commit), each task reviewed and approved, with no fix round. Controller rulings, with their cost if wrong:

1. Planning rulings 1-8 stand as written (one wave cache per view; the strip is one canvas with Swift's hit test; the press model is `StripPointer` in the app crate). Cost if wrong: a rework of the strip's model.
2. Ruling 3: a line's title falls back to the track's output name until the mixer is made, once per mount from a deferred call. Cost if wrong: a brief wrong title.
3. Ruling 6: the region drag and the "Audio" toggle are covered by GPUI tests and by hand (M40/L46), not the e2e (no `ui.drag`; the bar may clip at the Linux CI width). Cost if wrong: no channel coverage for those two.
4. Task 6: the e2e clicks by point, because the tree nodes carry no press action, and waits for one region (the roll lists on-screen regions only, as Swift). Cost if wrong: a looser e2e.
5. Left out, with backlog rows: the strip's handles and fade-shape menu, the drop, the accessibility press, and the Expression pane (README 45). The review's minors are in the "GPUI slice 10o: review leftovers" row. The strip row's height in a 720 px pane is unverified until M40/L46.
