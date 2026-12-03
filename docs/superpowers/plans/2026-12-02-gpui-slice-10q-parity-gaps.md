# 27.1.0 Slice 10q: The Remaining Parity Gaps Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Close what the 2026-12-02 parity audit still found missing, then make the checklist true.
- **Focus loss** also cancels a region-strip drag and an expression stroke.
- **`ui.drag`** works on the control channel (README 85).
- **The arrangement's ruler** snaps its range and its click (README 23), and the bar gets "Follow" (README 22). The audit called these built. They are not (Ruling 1).
- **Region handles** in the arrangement and on the Piano Roll's region strip: fade in, fade out, gain and the crossfade X, with the fade-shape menu (README 119, 120, 275–277).
- **A file dropped on the region strip** lands on that region's track (README 122's last case).
- **Opening files** from the file manager and the Dock on macOS, and from the file manager and the command line on Linux (README 8, 261, 287, 297, 308).
- **`records_mpe_as_per_note_expression`** is ported, and drags get e2e coverage.
- **Docs:** ticks, and stale "later" and "open" wording.

**Architecture:**
- **One handle model for both editors**, as in Swift (`E/RegionEditing.swift:146-156`, "one target for both editors").
  - The pure maths is already in `vizdaw-app/src/audio_editor/handles.rs` (slice 10f). It lacks `rects`, `hit` and `target`.
  - A new `vizdaw-app/src/region_handles.rs` holds the drag, its gesture and the clicks. The arrangement and the strip only feed it their tool machines' events.
- **`MachineEvent::Move` gains `modifiers`,** as Swift's `move` effect has (`E/ArrangementView.swift:423`), so ⇧ is read during a gain drag.
- **`ui.drag` is synchronous.** It sends a press, the moves and a release through the window's own hit testing, drawing the window before each event. No editor's pointer code changes (Ruling 2).
- **Files to open** arrive as URLs from GPUI's `on_open_urls` (macOS) or as arguments (both). Both end in the existing `open_path`.
- **The core is not changed.** `AudioEdit::{SetFades, SetGain, Crossfade, RemoveCrossfade}` and the imports exist.

**Tech Stack:** Rust 2024; GPUI at the slice 1 pin. `futures` is already a dependency of `vizdaw-gpui`. No new dependency.

**Spec:** the parity audit `/Users/lattawb/workspace/vizdaw-next/.superpowers/parity-audit-2026-12-02.md`. It is git-ignored, so read it by that absolute path.
- Parity rows: `docs/superpowers/specs/2026-11-22-parity-checklist.md`.
- Backlog rows this slice closes (`docs/feature-backlog.md`): "A `ui.drag` verb for the control channel", "The Region menu" (its handles), "Drag-in of audio files from the file manager in GPUI" (the strip), "Open files from the file manager and the Dock in GPUI", "Expression pane stroke in the e2e", and item (1) of "GPUI slice 10p: review leftovers".
- Earlier rulings that hold: 10f Ruling 8 (the handle maths is shared), 10o Ruling 7 (a cancel aborts only its own gesture), 10e Outcomes 5 and 6 (no pane leaks; no per-frame writes or session reads).
- Swift sources, all at tag `swift-parity-baseline`. Read them with `git show "swift-parity-baseline:<path>"`, quoted (zsh reads `:a` as a history modifier).
  - `S/` = `app/Sources/VizDAW/`, `M/` = `app/Sources/VizDAWAppModel/`, `E/` = `app/Sources/VizDAWEditors/`, `T/` = `app/Tests/VizDAWAppModelTests/`, `TE/` = `app/Tests/VizDAWEditorsTests/`.
  - **Handles:** `E/RegionEditing.swift:6-193`:
    - `size` 7 `:33`, `band` 4 `:35`, `minWidth` 24 `:37`;
    - labels "Fade In", "Fade Out", "Region Gain", "Crossfade" `:45-52`;
    - `rects` `:74-81`, `hit` with 2 points of slack `:85-88`, `target` `:149-156`, `fadeArea` `:182-187`, `gainLabel` `:190-192`.
  - **Arrangement:** `E/ArrangementView.swift`:
    - the hit test `:304-329` (arrow tool only, not in Light mode, last region first), the fade area `:332-342` (any tool, not in Light mode);
    - the readout `:353-376` (gain, or the crossfade's ms, at the pointer +12, −20);
    - a double-click uses the block's hit `:382-386`, Escape `:398-404`, the gesture `:418-453`, clicks `:482-490`, the right-click order `:553-561`.
  - **Strip:** `E/RegionStripView.swift`: drop `:36-65`, the handles drawn for the arrow only `:142-145`, `hitForPress` `:207-212`, the gesture `:251-281`, the readout `:292-300` (gain only, at +12, −18 and never above the strip), the menu `:309-322`, clicks `:335-337`. `E/RegionStrip.swift:102-117` (`dropLane`, `handleHit`).
  - **Drawing:** `E/RegionDrawing.swift`: `gainLineRect` `:44-47`, the gain line and the corner squares `:180-187`, the readout `:272-285`, the menu `:290-309` ("\(fade): \(title)", then "Remove Crossfade" for a crossfade).
  - **Ruler and Follow:** `E/Scrolling.swift:36-47`, `E/EditorCanvas.swift:434-444`, `S/ArrangementPane.swift:106-111`.
  - **Channel:** `E/ControlUI.swift:228-243` (`dragEvents`), `S/ControlChannel.swift:461-466`, and the control spec §5.5 (`docs/superpowers/specs/`, the `ui.drag` paragraph: the reply is `{window, events, x, y}`).
  - **Opening:** `S/VizDAWApp.swift:343-347` (`application(_:open:)`), `:606-636` (`LaunchArguments`), `M/DocumentStore.swift:630-647` (`enqueue`, `takePending() ?? newEmpty()`), and `scripts/make-app.sh:83-162` at the tag (the document types).
  - **Tests:** `TE/RegionEditingTests.swift:26-127`, `T/RegionHandleViewTests.swift` (all), `T/AudioDropViewTests.swift:40-65`, and `crates/vizctl/tests/e2e.rs:2882-2899, 3659-3786` at the tag.
  - **The README**, `app/README.md`: steps 1–456 at the tag. Steps 457–464 are only in the working tree's `app/README.md:3234-3259`.

## Global Constraints

- **Rules from slices 7a–10p that still apply:**
  - The Swift app is retired: match its behaviour, but don't keep compatibility with it.
  - Use Swift's exact strings, citing file:line. The UI says "track", never "lane".
  - GPUI tests press `secondary-` keys.
- **No brand names.** No vendor, DAW or brand names in repo or UI text: Opcode, Logic, Apple beyond platform facts, Midas, Soundcraft, NI/Native Instruments, Microsoft, Ableton, Steinberg/Cubase, ROLI. Licence notices are exempt. "MIDI 2.0", "MPE", "AAF" and "DAWproject" are standards and formats. Docs name no desktop environment beyond the rows that already do.
- **Linux CI** runs the GPUI tests and the e2e on the offline backend, in a 1152×720 window. Every 10q test must pass there. No e2e clicks a Piano Roll bar button (they may be clipped).
- **Every cargo command runs under a process-group alarm**, with `~/.cargo/bin` on PATH (`export PATH="$HOME/.cargo/bin:$PATH"`). macOS has no `timeout`. Wrap every `cargo` call, including `fmt` and `clippy`, like this:
  ```
  CARGO_BUILD_JOBS=4 perl -e '$t=shift;$p=fork;if(!$p){setpgrp(0,0);exec @ARGV}$SIG{ALRM}=sub{kill 9,-$p;exit 142};alarm $t;waitpid($p,0);exit($?>>8)' 3000 cargo test -p vizdaw-app
  ```
  - The first number is seconds. The machine is loaded (two slices build at once), so use 1500 for one test target (`--test <name>`) or `cargo fmt`, and 3000 for a crate's full tests, the workspace clippy, and the e2e build plus run.
  - Keep `CARGO_BUILD_JOBS=4` on every call.
  - Exit 142 means it timed out. Treat that as a hang to diagnose, never as a pass, and never rerun it longer to get past it.
  - Leave nothing running. Never kill a process you did not start.
- **Run every test suite in the foreground.** Never use `run_in_background` or `&` for a build or test, and never poll one.
- **Write the failing test before the code.** Run it and see it fail for the stated reason before any production code is written. A test that passes before the code exists is wrong: fix the test.
- **Before every commit**, run each of these under the alarm, in order:
  - `cargo fmt --all -- --check`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - the tests the task names

  Each task passes clippy on its own: no `#[allow(dead_code)]` and no unused `pub(crate)` item left for a later task. Each task leaves the whole tree green.
- **Running the e2e on the Mac:** `cargo build -p vizdaw-gpui -p vizdaw-scan`, then `VIZDAW_E2E_APP=target/debug/vizdaw-gpui VIZDAW_AUDIO=offline cargo test -p vizctl --test e2e_gpui -- --ignored --exact <name>`. Both run under the 3000-second alarm.
- **Disk:** when `df -h .` shows less than 20 GB free, run `cargo clean -p vizdaw-gpui -p vizdaw-app` before building.
- **Safety:**
  - Never launch the app against the real home directory: tests use `temp_home()`. Never register the bundle or a desktop entry with the system from a test.
  - No GUI or computer-use tools.
  - Never commit `.DS_Store`, `.superpowers/`, generated FFI files, `target/` or brand assets.
- **Commit trailers:**
  ```
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01QPzFTS3DgR5v1Njo5p5jh7
  ```
- **Seams:** no app or GPUI unit test opens a real session. Drags are read through `FakeSession::gesture_edits()`, `edits()` and `calls()`.
- **Own gesture only.** A handle drag records the gesture serial it opened. It updates, ends or aborts a gesture only while that serial is the open one.
- **No per-frame writes and no per-frame session reads.** Render and prepaint only read cached rows. A per-frame `cx.notify()` or `cx.defer` that always fires is a bug.
- **The look:** theme tokens only. `no_source_file_keeps_a_colour_literal` stays green.
- **Shared files.** A parallel slice may be built at the same time. Keep edits to `lib.rs`, `shell.rs` and the docs small and additive. New e2e tests go at the end of `e2e_gpui.rs`.
- **Review pace (the owner's rule):** reviewers fix only crashes, data loss and wrong overwrites. Every other edge case goes to a `docs/feature-backlog.md` row, not a new task.

## Review Focus

1. **A handle drag whose gesture was taken over or cancelled (wrong overwrite).** It must never end or abort another view's drag. Tests: `a_handle_drag_ends_only_its_own_gesture` (Task 4), `focus_loss_cancels_a_handle_drag` (Tasks 5 and 6).
2. **A fade-shape menu left open while the region changes (wrong overwrite).** The pick must use the row as it is now, and do nothing when the region is gone or its fade became a crossfade. Test: `a_shape_pick_uses_the_row_as_it_is_now` (Task 7).
3. **`ui.drag` onto the Co-Producer approval sheet's Allow.** A channel event is never a person's press. Test: `a_channel_drag_never_allows` (Task 2).
4. **A file opened at launch that fails, or is only being read.** The app must still show a window, and must never close or replace the user's open project. Tests: `a_failed_launch_file_still_shows_a_window`, `opening_files_keeps_the_open_projects` (Task 9).
5. **A path with spaces, `%` or non-ASCII characters** from the file manager. Test: `file_urls_become_paths` (Task 9).

## File map

| File | Responsibility |
|---|---|
| `crates/vizdaw-app/src/audio_editor/handles.rs` | adds `SIZE`, `BAND`, `rects`, `hit`, `target`, `shape_items` |
| `crates/vizdaw-app/src/region_handles.rs` (new) | `RegionHandleHit`, `HandleDrag`, the gesture, clicks and shape picks |
| `crates/vizdaw-app/src/open_files.rs` (new) | file URLs and arguments to paths |
| `crates/vizdaw-gpui/src/fade_menu.rs` (new) | the fade-shape menu both editors open |
| `crates/vizdaw-gpui/src/open_files.rs` (new) | the URL queue and `open_files` |
| `packaging/linux/` (new) | the desktop entry and the MIME types |

---

### Task 1: Focus loss cancels a strip drag and an expression stroke

**Files:**
- Modify: `crates/vizdaw-gpui/src/piano_roll.rs` (`roll_deactivated`, about :1585, and its doc comment)
- Test: `crates/vizdaw-gpui/tests/piano_roll.rs` (append)

**Interfaces:**
- Consumes: `DocumentWindow::{cancel_strip, cancel_expression}`. Both already abort only their own gesture.

- [ ] **Step 1: Write the failing tests:**

```rust
/// 10p leftover (1): a release lost to another window must not leave the
/// next left drag to a held strip drag or stroke.
#[gpui::test]
fn focus_loss_cancels_a_strip_drag(cx: &mut TestAppContext) {
    let mut s = song_roll(cx);
    let r = s.element("button", TONE).bounds;
    let from = point(r.origin.x + px(20.), r.center().y);
    let to = point(from.x + px(120.), from.y);
    s.down(from, Modifiers::none());
    s.move_to(to, Modifiers::none());
    assert!(s.model(|d| d.gesture_open()));
    s.cx.deactivate_window();
    s.cx.run_until_parked();
    assert!(!s.model(|d| d.gesture_open()));
    assert!(s.fake.calls().iter().any(|c| c == "abort_edit"));
    let edits = s.fake.gesture_edits().len();
    s.move_to(from, Modifiers::none());
    s.up(to, Modifiers::none());
    assert_eq!(s.fake.gesture_edits().len(), edits);
    assert!(!s.fake.calls().iter().any(|c| c == "end_edit"));
}

#[gpui::test]
fn focus_loss_cancels_a_pane_stroke(cx: &mut TestAppContext) {
    let mut s = chords_roll(cx);
    s.fake.clear_calls();
    let (a, b) = (s.in_pane(74., 3.), s.in_pane(94., 48.));
    s.down(a, Modifiers::none());
    s.move_to(b, Modifiers::none());
    s.cx.deactivate_window();
    s.cx.run_until_parked();
    assert!(!s.model(|d| d.gesture_open()));
    s.up(b, Modifiers::none());
    assert!(!s.fake.calls().iter().any(|c| c == "end_edit"));
}
```

- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test piano_roll focus_loss`. Expected: FAIL on `!gesture_open()`.
- [ ] **Step 3: Implement:** `roll_deactivated` ends with `self.cancel_strip(cx); self.cancel_expression(cx);`, outside the `pressing()` branch. A released strip move that waits on Busy is kept (its `moving` is already `None`).
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui --test piano_roll`. Expected: PASS.
- [ ] **Step 5: Commit** `fix(gpui): focus loss cancels a strip drag and an expression stroke`.

### Task 2: The `ui.drag` verb

**Files:**
- Modify: `crates/vizdaw-gpui/src/control.rs`:
  - `click`'s element lookup (the registry's `resolve`, `visible_part` and "… is scrolled out of view.") moves to `fn element_point(registry: &SharedRegistry, id: &str) -> Result<gpui::Point<Pixels>, ControlError>`, used by both verbs;
  - `fn drag(handle, registry, from: &Pointer, to: &Pointer, steps: u32, modifiers, cx) -> Result<Value, ControlError>` and the `Command::UiDrag` arm, with `ui_window` as `ui.click` has;
  - `not_yet`'s list names `ui.drag` beside `ui.click`, and the doc comment on `is_channel_click` says "a `ui.click` or `ui.drag`".
- Test:
  - `crates/vizdaw-gpui/tests/control.rs`: `commands_outside_the_slice_are_unavailable` becomes `a_drag_moves_in_steps`.
  - `crates/vizdaw-gpui/tests/control_files.rs:1174`: the `ui.drag` probe is gone. If no command is left that answers `not_yet`, delete `the_file_commands_are_no_longer_unavailable`.
  - `crates/vizdaw-gpui/tests/arrangement.rs`, `crates/vizdaw-gpui/tests/co_producer_sheet.rs` (append).

**Interfaces:**
- Consumes: `core_control::request::{Command::UiDrag, Pointer}`. Parsing and limits exist: 1–200 steps, default 16 (`core-control/src/request.rs:150-153, 578-591`).
- Produces: `ui.drag {from, to, window?, steps?, modifiers?}` → `{"window", "events": steps + 2, "x", "y"}`, where x and y are `to`'s point (`S/ControlChannel.swift:466`, `:602`).

- [ ] **Step 1: Write the failing tests:**

```rust
// tests/arrangement.rs: a block dragged through the channel lands as a
// mouse drag does; the reply counts a press, the moves and a release.
#[gpui::test]
fn a_channel_drag_moves_a_block(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    s.fake.clear_calls();
    let (from, to) = (s.pt(ON_CHORDS), s.pt((ON_CHORDS.0 + 160., ON_CHORDS.1)));
    let xy = |p: Point<Pixels>| json!({"x": f32::from(p.x), "y": f32::from(p.y)});
    let r = s.channel_ok("ui.drag", json!({"from": xy(from), "to": xy(to), "steps": 4}));
    assert_eq!(r["events"], 6);
    assert_eq!(r["x"].as_f64(), Some(f64::from(f32::from(to.x))));
    assert_eq!(s.drag_calls().first().map(String::as_str), Some("begin_edit(Move Block)"));
    assert_eq!(s.drag_calls().last().map(String::as_str), Some("end_edit"));
    assert_eq!(s.fake.gesture_edits().last(), Some(&mv(&[1, 2], BAR, None)));
    assert!(!s.model(|d| d.gesture_open()), "released");
}

// tests/co_producer_sheet.rs, after a_channel_click_never_allows
#[gpui::test]
fn a_channel_drag_never_allows(cx: &mut TestAppContext) { /* as a_channel_click_never_allows, with
    "ui.drag" and {"from": id, "to": id, "window": r.number('a')}; the same five assertions */ }
```

  In `control.rs`, `a_drag_moves_in_steps` asserts:
  - with no `steps`, `events` is 18;
  - `{"from": play_id, "to": {"x": 1, "y": 1}}` replies and does not play (the release is off the button: `s.fake.count("play(3)") == 0`);
  - an element ID that names nothing answers `ErrorCode::NoElement`, and nothing was pressed;
  - `"steps": 0` and `"steps": 201` are `InvalidParams`.

  Write the Co-Producer test's body out in full, from the click's. `json!` may need importing in `arrangement.rs`.
- [ ] **Step 2: Run** the three targets. Expected: FAIL with `Unavailable`.
- [ ] **Step 3: Implement `drag`:**
  - `fresh_frame`, then resolve **both** ends before any event (Swift `S/ControlChannel.swift:463-465`).
  - Hold one `ChannelClick` for the whole drag.
  - Events: `MouseDown` (left, click count 1) at `from`; for k in 1..=steps a `MouseMove` with `pressed_button: Some(MouseButton::Left)` at `from + (to − from) · k/steps`; `MouseUp` at `to`. Modifiers are on every event.
  - Call `fresh_frame` before each event, because some listeners are painted only once a press began (GPUI's own row drags, the sliders).
  - A window closed on the way answers `gone()`.
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui` (3000 s). Expected: PASS.
- [ ] **Step 5: Commit** `feat(gpui): ui.drag on the control channel`.

### Task 3: The arrangement's ruler snap and the Follow toggle

Found while verifying the audit. Its "line 502: built" is wrong for README 22 and 23: `RulerSelection::range` says "Slice 3 has no Snap setting", the arrangement's `follow` ignores `layout().follow`, and the bar has no "Follow".

**Files:**
- Modify:
  - `crates/vizdaw-app/src/arrangement.rs`: `RulerSelection::range(anchor: i64, x: f32, axis: &TimeAxis, snap: &Snap, meter: &[MeterEntryRow]) -> Option<TickRange>`, both ends snapped (`E/Scrolling.swift:39-46`); its doc comment.
  - `crates/vizdaw-gpui/src/arrangement.rs`:
    - the two callers (`:2386`, `:2424`), and `ruler_release`'s click, which locates to `snap.apply(anchor, meter)` (`E/EditorCanvas.swift:440-441`);
    - `ArrangementState` gains `follow: bool` from `doc.layout().follow`, and `Arrangement::follow` needs it;
    - `pub const FOLLOW: &str = "Follow"` (`S/ArrangementPane.swift:107`) and a `bar_button("follow", FOLLOW, FOLLOW, 62., on, Some("on"/"off"), scope)` after "Light"; `ToolbarState` gains `follow`.
  - `crates/vizdaw-gpui/src/piano_roll.rs`: `roll_ruler_range` calls the shared function, so there is one range rule.
- Test: `crates/vizdaw-app/tests/arrangement.rs` (`ruler_ranges_ignore_direction` becomes snapped), `crates/vizdaw-gpui/tests/arrangement.rs` (append)

- [ ] **Step 1: Write the failing tests:**

```rust
// app: with Snap off the ticks are raw, as today's test; with quarter snap:
let snap = Snap { division: Division::Quarter, enabled: true, ..Default::default() };
assert_eq!(
    RulerSelection::range(a.tick_at(250.), 10., &a, &snap, &[]),
    Some(TickRange { start: 0, end: 30_720 })
);
assert_eq!(RulerSelection::range(640, 6., &a, &snap, &[]), None, "both snap to 0");

// gpui
#[gpui::test]
fn the_ruler_snaps_its_range_and_its_click(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_blocks());
    let (from, to) = (s.at(45., 10.), s.at(195., 10.));
    s.drag(from, to);
    s.release(to);
    assert_eq!(s.time_range(), Some(TickRange { start: BAR / 4, end: 5 * BAR / 4 }));
    let at = s.at(165., 10.);
    s.click_at(at);
    assert_eq!(s.locates().last(), Some(&format!("locate({BAR})")));
    s.model_mut(|d| d.update_layout(|l| l.snap.enabled = false));
    s.click_at(at);
    assert_eq!(s.locates().last(), Some(&format!("locate({})", 165 * 384)));
}

#[gpui::test]
fn follow_off_leaves_the_view(cx: &mut TestAppContext) {
    // As page_follow_moves_the_view_while_playing, with the transport
    // playing from bar 400; "Follow" is clicked off before the clock moves.
    // Origin stays 0; clicked on again and a tick later it is
    // 400 * BAR - 16 * 384; value("button", "Follow") reads "off", then "on".
}
```

  Write `follow_off_leaves_the_view` out from `page_follow_moves_the_view_while_playing` (`:430`). Start with the transport stopped, click "Follow", then set it playing.
- [ ] **Step 2: Run** both targets. Expected: FAIL (compile: `range` takes 3 arguments; no "Follow").
- [ ] **Step 3: Implement.** Existing ruler tests that used unsnapped x values keep their meaning: fix the expected tick, not the rule.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app` and `cargo test -p vizdaw-gpui` (3000 s each). Expected: PASS.
- [ ] **Step 5: Commit** `fix(gpui): the arrangement's ruler snaps and Follow can be turned off`.

### Task 4: The shared handle model

**Files:**
- Modify:
  - `crates/vizdaw-app/src/audio_editor/handles.rs`; `crates/vizdaw-app/src/audio_editor/press.rs` (`audio_shape_menu` uses `shape_items`); `crates/vizdaw-app/src/lib.rs` (`pub mod region_handles;`).
  - `crates/vizdaw-app/src/arrangement/tool_machine.rs`: `MachineEvent::Move { hit, from, to, modifiers }`. `crates/vizdaw-app/tests/tool_machine.rs`: the expected events.
- Create: `crates/vizdaw-app/src/region_handles.rs`
- Test: `crates/vizdaw-app/tests/region_handles.rs` (new)

**Interfaces:**
- Consumes: `handles::{fade_command, gain, gain_command, crossfade_readout, reset_gain, shape_command, handle_label, FADE_SHAPES, MIN_WIDTH}`, `arrangement::region_gain_label`, `region_commands::sample_rate`, `begin_gesture_from(…, GestureOrigin::Other)`, `gesture_serial`, `update_gesture`, `end_gesture`, `cancel_gesture`, `lane_events_read`.
- Produces, in `handles.rs`:
  - `pub const SIZE: f32 = 7.; pub const BAND: f32 = 4.;`
  - `pub fn rects(r: &EventRow, rect: Rect) -> Vec<(RegionHandle, Rect)>`: the crossfade or fade in, the fade out, then the gain band; empty when narrower than 24 or lower than 7.
  - `pub fn hit(p: Point, r: &EventRow, rect: Rect) -> Option<RegionHandle>`: the first whose rect, grown by 2 points a side, contains `p`.
  - `pub fn target(r: &EventRow, h: RegionHandle, rect: Rect, dx: f32, dy: f32, fine: bool) -> Option<EditCommand>`
  - `pub fn shape_items(r: &EventRow, h: RegionHandle) -> Vec<ShapeItem>`: today's code from `audio_shape_menu` (`press.rs:319-342`), unchanged.
- Produces, in `region_handles.rs`:

```rust
#[derive(Debug, Clone, PartialEq)]
pub struct RegionHandleHit { pub lane: LaneRef, pub row: EventRow, pub handle: RegionHandle, pub rect: Rect }

/// A handle drag in progress. Its serial is the gesture it opened.
#[derive(Debug, Clone, PartialEq)]
pub struct HandleDrag { /* hit, from, serial: Option<u64>, rate: u32, to: Point, fine: bool */ }
impl HandleDrag {
    pub fn handle(&self) -> RegionHandle;
    /// "+5.0 dB" for the gain, "500 ms" for a crossfade, None for a fade.
    pub fn readout(&self) -> Option<String>;
    /// The pointer at the last move (view points).
    pub fn at(&self) -> Point;
}

impl DocumentModel {
    /// The handle part of `events`; `as_handle` picks a handle out of the
    /// view's own hit. Block and region-move events are left alone.
    pub fn handle_drag_events<H>(
        &mut self, drag: &mut Option<HandleDrag>, events: &[MachineEvent<H>],
        as_handle: impl Fn(&H) -> Option<&RegionHandleHit>,
    );
    /// Drops `drag`, aborting its gesture only while it is the open one.
    pub fn cancel_handle_drag(&mut self, drag: &mut Option<HandleDrag>) -> bool;
    /// ⌥-click on the gain band: 0 dB, one edit. True when the click was that.
    pub fn reset_gain_click(&mut self, hit: &RegionHandleHit, m: Modifiers) -> bool;
    /// A click on a handle in the arrangement: the region alone, or added with ⇧.
    pub fn select_region(&mut self, lane: LaneRef, event: u64, adding: bool);
}
```

- [ ] **Step 1: Write the failing tests** (`tests/region_handles.rs`). Port `TE/RegionEditingTests.swift:27-44, 80-102`, with its `region(fadeIn:fadeOut:gain:)` fixture (event 4, 96 000 frames, fade in linear, fade out equal power) and its box `{0, 10, 160, 40}`:

```rust
#[test]
fn handles_sit_at_the_fade_ends_and_the_top_edge() {
    let r = region(12_000, 24_000, 0.);
    let at = |x, y| handles::hit(Point { x, y }, &r, BOX);
    assert_eq!(at(20., 12.), Some(RegionHandle::FadeIn));
    assert_eq!(at(121., 13.), Some(RegionHandle::FadeOut));
    assert_eq!(at(70., 11.), Some(RegionHandle::Gain));
    assert_eq!(at(70., 30.), None, "the body is not a handle");
    let narrow = Rect { width: 20., ..BOX };
    assert!(handles::rects(&r, narrow).is_empty());
    assert_eq!(handles::hit(Point { x: 1., y: 11. }, &r, narrow), None);
    let x = EventRow { crossfade: true, ..r };
    assert_eq!(handles::hit(Point { x: 20., y: 12. }, &x, BOX), Some(RegionHandle::Crossfade));
}

#[test]
fn a_handle_drags_target_depends_on_its_handle() { /* the six assertions of :84-101 */ }

/// On region_out_fake, region 8 of track 33: press, two moves, release.
#[test]
fn a_gain_drag_is_one_region_gain_step() {
    let f = Arc::new(region_out_fake());
    let mut m = DocumentModel::new(f.clone()).unwrap();
    let mut t = Tool::on(hit_of(&m, RegionHandle::Gain));
    t.press(&mut m, 80., 11., Modifiers::NONE);
    t.drag(&mut m, 80., -9., Modifiers::NONE);
    assert_eq!(t.drag.as_ref().unwrap().readout().as_deref(), Some("+5.0 dB"));
    t.drag(&mut m, 80., -9., Modifiers::SHIFT);
    assert_eq!(t.drag.as_ref().unwrap().readout().as_deref(), Some("+1.0 dB"), "⇧ read while dragging");
    t.release(&mut m, 80., -9., Modifiers::NONE);
    assert!(t.drag.is_none() && !m.gesture_open());
    assert_eq!(edit_calls(&f).first().unwrap(), "begin_edit(Region Gain)");
    assert_eq!(edit_calls(&f).last().unwrap(), "end_edit");
    assert_eq!(
        f.gesture_edits().last(),
        Some(&EditCommand::Audio { edit: AudioEdit::SetGain { event: 8, gain_db: 5. } })
    );
}

/// Review Focus 1.
#[test]
fn a_handle_drag_ends_only_its_own_gesture() {
    // Begin a Gain drag, then `m.cancel_gesture()` and `m.begin_gesture("Other", vec![(3, 33)])`.
    // A move, a release and `cancel_handle_drag` each leave "Other" open:
    // `m.gesture().unwrap().label == "Other"`, and no "end_edit" in `edit_calls`.
}
```

  Also:
  - `a_crossfade_drag_reads_in_ms`: a region with a 12 000-frame crossfade over 30 000 frames, dragged 20 points of 160, reads "500 ms" and ends with `Crossfade { event: 8, length: Frames { frames: 24_000 }, shape: Linear }` (`T/RegionHandleViewTests.swift:237-249`);
  - `an_option_click_resets_the_gain`: one `edits()` entry `SetGain 0.0`; a fade handle's ⌥-click returns false.

  `Tool` is a small test harness over `ToolMachine<RegionHandleHit>` that calls `handle_drag_events(&mut self.drag, &events, |h| Some(h))`, as `tests/block_drag.rs:190-236` does for blocks. Write every body out.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test region_handles`. Expected: FAIL to compile.
- [ ] **Step 3: Implement.**
  - `Begin` opens the gesture with `handle_label(h)` and the region's track, origin `Other`: Exact Mode does not apply to handles (`E/ArrangementView.swift:419`).
  - `Move` stores `to` and `fine = modifiers.shift`, then updates. `End` takes the drag, then ends it with the target at `to`. Both do nothing when the serial is not the open one.
  - The fine step is measured from the press, as Swift's `target` (`E/RegionEditing.swift:135-138`).
- [ ] **Step 4: Run** `cargo test -p vizdaw-app` (3000 s). Expected: PASS, with the audio editor's tests unchanged.
- [ ] **Step 5: Commit** `feat(app): one handle drag for the arrangement and the region strip`.

### Task 5: Region handles in the arrangement

**Files:**
- Modify:
  - `crates/vizdaw-app/src/arrangement/block_drag.rs`: `ArrangementHit::Handle(Box<RegionHandleHit>)`. The enum loses `Copy` and `Eq`. `hit_test` never returns it.
  - `crates/vizdaw-gpui/src/region_drawing.rs`: `RegionDraw` gains `handles: bool`; `paint_region_with` draws the gain line and the corner squares. `pub fn gain_line_rect(rect: Rect) -> Rect`: x + 1, y + 2 (0.5 + 1 + 0.5), width − 2, height 1.5 (`E/RegionDrawing.swift:44-47`). `HANDLE` and `BAND` become re-exports of `handles::{SIZE, BAND}`.
  - `crates/vizdaw-gpui/src/arrangement.rs`:
    - `colors::handle()` (`graph.handle`) and `colors::gain_line()` (`control.gain`);
    - `Arrangement` gains `handle_drag: Option<HandleDrag>`, and `pub fn readout(&self) -> Option<(String, model::Point)>` (body points, the pointer +12, −20);
    - `fn handle_hit(&self, at: model::Point, cx: &App) -> Option<RegionHandleHit>`, used by `arrangement_mouse_down` for a single press only (`clicks < 2`);
    - `machine_events` also runs `handle_drag_events`; `cancel_block_drag` first calls `cancel_handle_drag`;
    - `arrangement_click` handles `ArrangementHit::Handle`: `reset_gain_click`, else `select_region`;
    - `fn paint_readout(text: &str, at, o, window, cx)` as `pub(crate)`, in the colours and the box (8 wider and 4 taller than the text) the Audio Editor uses (`audio_editor/canvas.rs:597-612, 827-834`). The strip uses it too.
  - `crates/vizdaw-gpui/src/region_strip.rs`: `handles: false` until Task 6.
- Test: `crates/vizdaw-gpui/tests/arrangement.rs` (append)

**Interfaces:**
- Consumes: Task 4.
- Produces: `ArrangementHit::Handle`, `RegionDraw::handles`, `paint_readout`.

- [ ] **Step 1: Write the failing tests** (Swift `T/RegionHandleViewTests.swift`). `with_region(None)` puts region 7 on Vox (row 2): x 0–160, y 121–163 in canvas points, 600 frames a point. `TOP` is `121.`.

```rust
const TOP: f32 = 121.;

fn crossfaded() -> FakeSession {
    let f = with_region(None);
    let mut r = audio_region(KICK, 0, BAR, 5);
    r.fade_in.length = 12_000;
    r.crossfade = true;
    r.overlap_with = Some(9);
    r.overlap_frames = 30_000;
    f.set_events(3, VOX, vec![r]);
    f
}

#[gpui::test]
fn a_corner_drag_is_one_fade_in_step(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_region(None));
    s.fake.clear_calls();
    s.press_and_move((1., TOP + 2.), (41., TOP + 2.), Modifiers::none());
    s.release_with((41., TOP + 2.), Modifiers::none());
    assert_eq!(s.drag_calls().first().unwrap(), "begin_edit(Fade In)");
    assert_eq!(s.drag_calls().last().unwrap(), "end_edit");
    let Some(EditCommand::Audio { edit: AudioEdit::SetFades { event, fade_in, fade_out } }) =
        s.fake.gesture_edits().last().cloned() else { panic!("{:?}", s.fake.gesture_edits()) };
    assert_eq!((event, fade_in.length, fade_out.length), (KICK, 24_000, 0));
}

#[gpui::test]
fn a_top_edge_drag_changes_the_gain(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_region(None));
    s.press_and_move((80., TOP + 1.), (80., TOP - 19.), Modifiers::none());
    let readout = |s: &mut Setup| s.window.read_with(&s.cx, |v, _| v.arrangement().readout()).unwrap();
    assert_eq!(readout(&mut s).unwrap().0, "+5.0 dB");
    s.release_with((80., TOP - 19.), Modifiers::none());
    assert_eq!(readout(&mut s), None);
    assert_eq!(
        s.fake.gesture_edits().last(),
        Some(&EditCommand::Audio { edit: AudioEdit::SetGain { event: KICK, gain_db: 5. } })
    );
}

#[gpui::test]
fn light_mode_ignores_the_handles(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_region(None));
    s.model_mut(|d| d.update_layout(|l| l.light_mode = LightMode::On));
    s.fake.clear_calls();
    s.press_and_move((80., TOP + 1.), (240., TOP + 1.), Modifiers::none());
    s.release_with((240., TOP + 1.), Modifiers::none());
    assert_eq!(s.drag_calls().first().unwrap(), "begin_edit(Move Block)");
}
```

  Also, each written out with the Swift test's assertions:

  | Test | Swift lines | Asserts |
  |---|---|---|
  | `the_body_still_moves_the_block` | `:69-75` | "begin_edit(Move Block)" |
  | `an_option_click_on_the_top_edge_resets_the_gain` | `:62-67` | `edits().last()` is `SetGain 0.0`, from a +3 dB row |
  | `a_double_click_on_a_handle_opens_the_block` | `:186-195` | the detail's target is the block; no "begin_edit" |
  | `a_handle_click_selects_the_region_and_shift_adds` | `:198-208` | events `[99, 7]`, then `[7]` |
  | `the_x_drag_is_one_crossfade_step` | `:237-249` | readout "500 ms"; `Crossfade` with 24 000 frames |
  | `escape_during_the_x_drag_edits_nothing` | `:251-262` | last call "abort_edit", and no "end_edit" after the release |
  | `a_refused_x_drag_end_says_why` | `:264-274` | scripted refusal; the status is its message |
  | `focus_loss_cancels_a_handle_drag` | `:212-233` | `deactivate_window()` mid-drag aborts |
  | `the_pencil_has_no_handles` | `:130-148` | with the Pencil, a press at (80, `TOP + 1`) begins nothing |

  For the double-click, `with_region`'s `set_keep_selection` may be needed for event 99: use the fake's way of keeping unknown events, or select a real second event.
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test arrangement`. Expected: FAIL: the presses begin "Move Block".
- [ ] **Step 3: Implement.**
  - `handle_hit` needs `tool() == Tool::Arrow` and `!self.arrangement.drew_light.get()` (Swift's `light` is the last draw's, `E/ArrangementView.swift:155-156, 319`). It walks the row's audio regions (`shown_lane_events`) from last to first, on the rectangle the canvas draws. Move `Scene::region_rect`'s arithmetic to one function that both use (body points; the canvas adds `RULER_HEIGHT`).
  - Squares and their hits need the Arrow. `handles` in `RegionDraw` is `tool == Arrow`, so `ArrangementState` gains `tool`.
  - Auto-scroll near an edge stays on for a handle drag, as Swift's canvas scrolls any drag (`E/EditorCanvas.swift:479-484`).
- [ ] **Step 4: Run** `cargo test -p vizdaw-app` and `cargo test -p vizdaw-gpui` (3000 s each). Expected: PASS. An older test that pressed a region's top 6 points and expected the block is corrected by moving its press to the body, and the commit message says which.
- [ ] **Step 5: Commit** `feat(gpui): fade, gain and crossfade handles in the arrangement`.

### Task 6: Region handles on the Piano Roll's region strip

**Files:**
- Modify:
  - `crates/vizdaw-app/src/piano_roll/region_strip.rs`:
    - `RegionHit::Handle(Box<RegionHandleHit>)`;
    - `pub fn handle_hit(p: Point, lines: &[RegionLine], axis: &TimeAxis) -> Option<RegionHandleHit>` (`E/RegionStrip.swift:108-117`: x ≥ `SIDE`, y ≥ −2, last item first);
    - `strip_mouse_down_in` takes the handle first when the tool is the Arrow;
    - `StripPointer` gains `handle: Option<HandleDrag>` and `pub fn readout(&self) -> Option<(String, Point)>`: only for the gain, at the pointer +12, `max(y − 18, 0)` (`E/RegionStripView.swift:296-298`);
    - `region_strip_events` runs `handle_drag_events`; `strip_cancel_in` and the `Cancel` event also drop the handle drag; a click is `reset_gain_click`, else `roll_select_in`.
  - `crates/vizdaw-gpui/src/region_strip.rs`: `handles` by the tool, and the readout over the strip with `paint_readout`.
- Test: `crates/vizdaw-app/tests/region_strip.rs`, `crates/vizdaw-gpui/tests/piano_roll.rs` (append)

**Interfaces:**
- Consumes: Tasks 4 and 5.

- [ ] **Step 1: Write the failing tests.** The strip's "tone" region (8) starts at `SIDE`; its rectangle is y 2–20 in the strip.

```rust
// tests/piano_roll.rs
#[gpui::test]
fn the_strips_top_edge_drags_the_gain(cx: &mut TestAppContext) {
    let mut s = song_roll(cx);
    s.fake.clear_calls();
    let r = s.element("button", TONE).bounds;
    let from = point(r.center().x, r.origin.y + px(1.));
    let to = point(from.x, from.y - px(20.));
    s.drag(from, to, Modifiers::none());
    assert_eq!(s.begins(), ["begin_edit(Region Gain)"]);
    assert_eq!(
        s.fake.gesture_edits().last(),
        Some(&EditCommand::Audio { edit: AudioEdit::SetGain { event: 8, gain_db: 5. } })
    );
    // The body still moves the region.
    s.fake.clear_calls();
    let body = point(r.origin.x + px(50.), r.origin.y + px(11.));
    s.drag(body, point(body.x + px(100.), body.y), Modifiers::none());
    assert_eq!(s.begins(), ["begin_edit(Move Region)"]);
}
```

  Also:
  - `the_strips_handles_need_the_arrow` (app; `T/RegionHandleViewTests.swift:130-148`): `handle_hit` finds the gain band, and with the Pencil a press there makes `pressing()` true but a drag begins "Move Region";
  - `escape_cancels_a_strip_handle_drag` and `focus_loss_cancels_a_handle_drag` (GPUI): last edit call "abort_edit", and no "end_edit" after the release;
  - `a_strip_crossfade_drag_has_no_readout` (app): `readout()` is `None` for the X (Swift's strip shows only the gain, Ruling 5).
- [ ] **Step 2: Run** both targets. Expected: FAIL: "Move Region" begins.
- [ ] **Step 3: Implement** the Interfaces above. `hit`'s tests stay as they are: `hit` never returns `Handle`.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app` and `cargo test -p vizdaw-gpui` (3000 s each). Expected: PASS.
- [ ] **Step 5: Commit** `feat(gpui): fade, gain and crossfade handles on the region strip`.

### Task 7: The fade-shape menu in both editors

**Files:**
- Create: `crates/vizdaw-gpui/src/fade_menu.rs` (and `mod fade_menu;` in `lib.rs`)
- Modify:
  - `crates/vizdaw-app/src/region_handles.rs`: the pick (below).
  - `crates/vizdaw-gpui/src/arrangement.rs`: `fade_menu: Option<FadeMenu>`. `block_menu_press` looks for a fade area first, and only then the block (`E/ArrangementView.swift:553-561`). `close_menus` closes it.
  - `crates/vizdaw-gpui/src/region_strip.rs` and `piano_roll.rs`: `strip_menu: Option<FadeMenu>` on `PianoRoll`, a right press on the strip, and `close_menu` and `unmount` closing it.
- Test: `crates/vizdaw-app/tests/region_handles.rs`, `crates/vizdaw-gpui/tests/{arrangement,piano_roll}.rs` (append)

**Interfaces:**
- Consumes: `handles::{fade_area, shape_items, shape_command}`, `cascade_menu::{cascade, CascadeEntry::Item}`.
- Produces:

```rust
// region_handles.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FadePick { Shape(FadeShapeRow), RemoveCrossfade }
impl DocumentModel {
    /// Acts on region `event` as `lane` holds it now. False, with no edit, when it is gone, its
    /// fade in became or stopped being a crossfade, or nothing would change.
    pub fn pick_fade(&mut self, lane: LaneRef, event: u64, h: RegionHandle, pick: FadePick) -> bool;
}
// fade_menu.rs
pub(crate) struct FadeMenu { pub lane: LaneRef, pub event: u64, pub handle: RegionHandle,
    pub items: Vec<(String, bool, FadePick)>, pub at: gpui::Point<Pixels> }
impl FadeMenu { pub(crate) fn of(lane: LaneRef, row: &EventRow, h: RegionHandle, at: gpui::Point<Pixels>) -> Self; }
```

- [ ] **Step 1: Write the failing tests:**

```rust
/// Review Focus 2: the menu was opened on a 480-frame fade in; it is 960
/// when the shape is picked.
#[test]
fn a_shape_pick_uses_the_row_as_it_is_now() {
    let (f, mut m, lane) = with_fade(480);
    f.set_events(3, 33, vec![faded(960)]);
    next_snapshot_on_idle(&f, &mut m);
    assert!(m.pick_fade(lane, 8, RegionHandle::FadeIn, FadePick::Shape(FadeShapeRow::SCurve)));
    let Some(EditCommand::Audio { edit: AudioEdit::SetFades { fade_in, .. } }) = f.edits().last().cloned()
        else { panic!() };
    assert_eq!((fade_in.length, fade_in.shape), (960, FadeShapeRow::SCurve));
    let n = f.edits().len();
    f.set_events(3, 33, vec![]);
    next_snapshot_on_idle(&f, &mut m);
    assert!(!m.pick_fade(lane, 8, RegionHandle::FadeIn, FadePick::Shape(FadeShapeRow::Linear)));
    assert_eq!(f.edits().len(), n, "a region gone: nothing");
}
```

  Copy `next_snapshot_on_idle` from `tests/audio_editor_press.rs`. `with_fade` and `faded` are this test's fixtures: `region_out_fake` with region 8 carrying that linear fade in.
  - `tests/arrangement.rs`, `a_right_click_in_a_fade_opens_its_shapes`: on a region with a 12 000-frame fade in (x 0–20), a right click at (10, `TOP + 20`) lists exactly `["Fade In: Linear", "Fade In: Equal Power", "Fade In: Exponential", "Fade In: S-Curve"]` with the first checked; picking "Fade In: S-Curve" sends one `SetFades`. A right click at (80, `TOP + 20`) opens the block menu. With Light on, a right click at (10, …) opens the block menu.
  - `tests/arrangement.rs`, `the_xs_menu_adds_remove_crossfade`: on `crossfaded()`, the four "Crossfade: …" items, then "Remove Crossfade", which sends `RemoveCrossfade { event: 7 }`.
  - `tests/piano_roll.rs`, `the_strips_fade_menu_opens_at_its_fade`: the same items on the strip, every item inside the 1152×720 window, and a right click in the side column opens nothing.
- [ ] **Step 2: Run** the targets. Expected: FAIL.
- [ ] **Step 3: Implement.** The menu is `cascade(…)` at the pointer, with checked items. The tool does not matter for the menu (Swift checks only `light`).
- [ ] **Step 4: Run** `cargo test -p vizdaw-app` and `cargo test -p vizdaw-gpui` (3000 s each). Expected: PASS.
- [ ] **Step 5: Commit** `feat(gpui): the fade-shape menu in the arrangement and on the region strip`.

### Task 8: Files dropped on the region strip

**Files:**
- Modify:
  - `crates/vizdaw-app/src/piano_roll/region_strip.rs`: `pub fn drop_lane(p: Point, lines: &[RegionLine], axis: &TimeAxis) -> Option<LaneRef>` (`E/RegionStrip.swift:102-105`), and `DocumentModel::drop_on_strip_in(&mut self, slot: DetailSlot, paths: Vec<String>, at: Point, f: &StripFrame) -> bool`.
  - `crates/vizdaw-gpui/src/region_strip.rs`: `.on_drop::<ExternalPaths>` on the strip's element, as the arrangement's (`arrangement.rs:618-622`).
- Test: `crates/vizdaw-app/tests/drop_import.rs`, `crates/vizdaw-gpui/tests/file_drop.rs` (append)

**Interfaces:**
- Consumes: `drop_import::{dropped_files, drop_tick}`, `import_dropped`, `roll_edit_lane_in(slot)`, `roll_meter(slot)`.

- [ ] **Step 1: Write the failing test** (`T/AudioDropViewTests.swift:47-64`), on `region_out_fake` with Song's roll open and `StripFrame { axis: TimeAxis::new(96., 0), lines }`:

```rust
#[test]
fn a_drop_on_the_strip_goes_to_the_regions_track_or_the_edit_track() {
    let (f, mut m, frame) = strip_on_song();
    let at = |x: f32| Point { x: SIDE + x, y: 11. };
    assert!(m.drop_on_strip_in(DetailSlot::Pane, vec!["/a.wav".into()], at(160.), &frame));
    assert_eq!(last_target(&f), ImportTargetRow { seq: 3, lane: Some(33), tick: 15_360 });
    // Past the region (it ends at 640): the roll's edit track.
    assert!(m.drop_on_strip_in(DetailSlot::Pane, vec!["/a.wav".into()], at(700.), &frame));
    let edit = m.roll_edit_lane_in(DetailSlot::Pane).expect("an edit track");
    assert_eq!(last_target(&f).lane, Some(edit.lane));
    assert!(!m.drop_on_strip_in(DetailSlot::Pane, vec![], at(160.), &frame));
}
```

  Also `a_midi_file_dropped_on_the_strip_imports_as_midi` (`/c.midi2` → a MIDI import into track 33, no audio job), and in `file_drop.rs` `a_file_dropped_on_the_strip_lands_on_its_track`, with a real temporary `.wav` let go over the "tone" region. `last_target` reads `jobs_started()` as the other tests there do.
- [ ] **Step 2: Run** both targets. Expected: FAIL to compile.
- [ ] **Step 3: Implement.** The edit track counts only when its sequence is the slot's (`E/RegionStripView.swift:63`); with none, `lane: None` makes new tracks. The slot's detail gives the sequence. A torn-off roll's drop uses its own slot.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app` and `cargo test -p vizdaw-gpui` (3000 s each). Expected: PASS.
- [ ] **Step 5: Commit** `feat(gpui): files dropped on the region strip`.

### Task 9: Opening files from the file manager, the Dock and the command line

**Files:**
- Create:
  - `crates/vizdaw-app/src/open_files.rs`, `crates/vizdaw-gpui/src/open_files.rs`
  - `packaging/linux/org.vizdaw.VizDAW.desktop`, `packaging/linux/org.vizdaw.VizDAW.xml`
- Modify:
  - `crates/vizdaw-gpui/src/control.rs`: `LaunchOptions` gains `files: Vec<PathBuf>`.
  - `crates/vizdaw-gpui/src/lib.rs`: `run` and `launch`; `crates/vizdaw-gpui/tests/surfaces_control.rs:245` (the new argument).
  - `scripts/make-gpui-app.sh`: the Info.plist gains Swift's `CFBundleDocumentTypes`, `UTExportedTypeDeclarations` and `UTImportedTypeDeclarations`, copied from the tag's `scripts/make-app.sh:83-162`.
- Test: `crates/vizdaw-app/tests/open_files.rs` (new), `crates/vizdaw-gpui/tests/open_files.rs` (new)

**Interfaces:**
- Consumes: `open_path`, `new_document`, `new_demo`, `store::{is_midi, is_dawproject, is_aaf, project_path}`.
- Produces:

```rust
// vizdaw-app::open_files
/// "file:///a%20b.mid" → /a b.mid; None for another scheme, another host or a broken escape.
pub fn file_url_path(url: &str) -> Option<PathBuf>;
/// The files among the arguments: a path or file URL whose extension VizDAW opens (.vizdaw, the four
/// MIDI ones, .dawproject, .aaf) or a `project.json` in a .vizdaw folder; made absolute against `cwd`.
pub fn argument_file(arg: &OsStr, cwd: &Path) -> Option<PathBuf>;
// vizdaw-gpui::open_files
/// Registers for the platform's open requests; call before `Application::run`.
pub fn listen(app: &gpui::Application) -> OpenRequests;
impl OpenRequests { pub fn waiting(&mut self) -> Vec<PathBuf>; pub fn follow(self, cx: &mut App); }
/// Opens each path as File › Open does. The document windows that opened at once.
pub fn open_files(paths: &[PathBuf], cx: &mut App) -> Vec<WindowHandle<DocumentWindow>>;
// lib.rs
pub fn launch(state, prefs, demo: bool, files: &[PathBuf], cx, before_documents) -> Option<WindowHandle<DocumentWindow>>;
```

- [ ] **Step 1: Write the failing tests:**

```rust
// vizdaw-app/tests/open_files.rs  (Review Focus 5)
#[test]
fn file_urls_become_paths() {
    let p = |u: &str| file_url_path(u).map(|p| p.to_str().unwrap().to_owned());
    assert_eq!(p("file:///Users/a/My%20Song.vizdaw/").as_deref(), Some("/Users/a/My Song.vizdaw/"));
    assert_eq!(p("file:///tmp/50%25%20%C3%A9.mid").as_deref(), Some("/tmp/50% é.mid"));
    assert_eq!(p("file://localhost/a.aaf").as_deref(), Some("/a.aaf"));
    assert_eq!(p("file:///a%2").as_deref(), None);
    assert_eq!(p("file://other/a.mid"), None);
    assert_eq!(p("https://example.org/a.mid"), None);
}

#[test]
fn arguments_that_name_files_are_kept() {
    let f = |a: &str| argument_file(OsStr::new(a), Path::new("/home/me"));
    assert_eq!(f("Song.vizdaw"), Some("/home/me/Song.vizdaw".into()));
    assert_eq!(f("/x/a.MID"), Some("/x/a.MID".into()));
    assert_eq!(f("/x/S.vizdaw/project.json"), Some("/x/S.vizdaw/project.json".into()));
    assert_eq!(f("file:///x/a%20b.dawproject"), Some("/x/a b.dawproject".into()));
    for other in ["-psn_0_123", "--demo", "YES", "notes.txt", "/x/project.json", ""] {
        assert_eq!(f(other), None, "{other}");
    }
}
```

  `vizdaw-gpui/tests/open_files.rs`, over a `DocumentStore::with_core(FakeCore)` as `surfaces_control.rs:240-258` does:

  | Test | Asserts |
  |---|---|
  | `a_launch_file_opens_instead_of_the_empty_window` | `launch` with `["/x/Song.vizdaw"]` opens one document window, and "new_empty" is not in `core.calls()` |
  | `a_failed_launch_file_still_shows_a_window` | the open is scripted to fail: "new_empty" was called, one window, the alert "Open Failed" is posted |
  | `a_launch_dawproject_shows_a_window_while_it_is_read` | `["/x/a.dawproject"]`: "new_empty" was called (Swift's `takePending() ?? newEmpty()`, `M/DocumentStore.swift:647`), and the read started |
  | `opening_files_keeps_the_open_projects` | with the demo open and edited, `open_files` with a second project leaves two documents; the same path twice leaves two |
  | `the_bundle_declares_the_documents` | `scripts/make-gpui-app.sh` contains `CFBundleDocumentTypes` and each of `org.vizdaw.project`, `public.midi-audio`, `org.vizdaw.midi-clip`, `org.vizdaw.dawproject`, `org.vizdaw.aaf`, and the five "CFBundleTypeName" titles of the tag's script |
  | `the_desktop_entry_names_what_arguments_open` | the `.desktop` file has `Exec=vizdaw-gpui %F`, and every type in its `MimeType=` is `audio/midi` or defined in the `.xml`, whose globs are `*.midi2`, `*.dawproject` and `*.aaf` |

  In `control.rs`'s own options test, `LaunchOptions::parse(["--demo", "/x/a.mid"], None)` gives `demo: true, files: ["/x/a.mid"]`, and `--control PATH` does not land in `files` even for a path ending in `.mid`.
- [ ] **Step 2: Run** both targets. Expected: FAIL to compile.
- [ ] **Step 3: Implement.**
  - **macOS:** `platform_application()` is kept in a variable, and `listen(&app)` runs before `.run(…)`. The callback has no `App`, so it only sends the URLs on a `futures` unbounded channel. AppKit delivers a launch's files before the launch handler, so `run` passes `options.files` plus `waiting()` to `launch`, and then `follow` opens what arrives later and calls `cx.activate(true)`. Read what is waiting with `rx.next().now_or_never()`.
  - Every URL goes to `open_path`, also one VizDAW cannot open: its alert says why (`S/VizDAWApp.swift:343-347`).
  - **Launch order:** the demo first when asked, then each file. When no document opened at once, `new_document` (Review Focus 4).
  - **Linux:** GPUI's `on_open_urls` is never called there. The arguments are the route: the desktop entry runs `vizdaw-gpui %F`. The desktop entry has `Type=Application`, `Name=VizDAW`, `Categories=AudioVideo;Audio;Music;`, `Terminal=false` and `MimeType=audio/midi;application/x-vizdaw-midi-clip;application/x-dawproject;application/x-aaf;`. A `.vizdaw` project is a folder there, so it has no MIME type (Ruling 4).
- [ ] **Step 4: Run** `cargo test -p vizdaw-app` and `cargo test -p vizdaw-gpui` (3000 s each), and `bash -n scripts/make-gpui-app.sh`. On the Mac, also extract the plist heredoc to the scratchpad and run `plutil -lint` on it. Expected: PASS and "OK". Do not build or register the bundle.
- [ ] **Step 5: Commit** `feat(gpui): open files from the file manager, the Dock and the command line`.

### Task 10: The MPE recording e2e

**Files:**
- Modify: `crates/vizctl/tests/e2e_gpui.rs` (append)

- [ ] **Step 1: Port** `records_mpe_as_per_note_expression` (the tag's `crates/vizctl/tests/e2e.rs:3659-3786`) as `gpui_records_mpe_as_per_note_expression`, with every assertion kept:
  - the fixture: sequence "MPE", track "Keys" on "Synth", MIDI input port "MPE Keys", locked at 8 quarters;
  - `lane.set_mpe` and `destination.set_mpe` "lower": the track reads `{"zone": "lower", "members": 15, "bend_range": 48}`, and the destination keeps `midi_volume`;
  - arm, `record.set`, record, then the three injects at 24 000, 48 000 and 72 000 frames: `e1 00 50 b1 4a 30 d1 20 91 3c 64`, then `e1 10 60 d1 40 b1 4a 7f`, then `81 3c 00`;
  - one "Record" step; `per_note_dropped` and `mpe_stolen` are 0;
  - the saved file: note 60 has `PitchBend` and `Registered(74)`, a bend at offset 0 and a later one; a `PolyPressure` for pitch 60; `members` 15.

  Only these differ: `let home = temp_home(); let mut app = App::start(home.path(), false);`, and the project is saved under `home.path()`. Use the helpers already in the file.
- [ ] **Step 2: Run** it on the Mac (Global Constraints). Expected: PASS, because the core and the commands exist. A failure is an app bug: fix the app, with a test that fails first.
- [ ] **Step 3: Commit** `e2e: MPE records as per-note expression`.

### Task 11: The drag e2e

**Files:**
- Modify: `crates/vizctl/tests/e2e_gpui.rs`

- [ ] **Step 1: Swift's step 7 in `gpui_edits_a_region_in_the_audio_editor`.** Insert the tag's `e2e.rs:2882-2899` between the typed start and Normalize: drag "Gain Handle" 20 points up with `steps: 8`; the gain is within 0.3 of 0.8 (−4.2 + 5); undo "Region Gain"; and after Normalize's undo the gain is the dragged one. The test's doc comment drops its "has no `ui.drag`" sentence.
- [ ] **Step 2: Append `gpui_drags_over_the_channel`** (the demo, then an imported tone):
  - **README 85:** drag in the arrangement's ruler, from the "Arrangement" group's frame: (x + 40, y + 10) to (x + 200, y + 10). `state.get selection` shows `time_range` `{start: 15360, end: 76800}` at the default zoom. Read the keys from what `selection()` returns.
  - **A block:** drag the Chords block's body 160 points right: undo "Move Block"; then undo.
  - **README 45:** ⌘1 on Chords, click a note, then drag 40 points across it in the Expression pane: undo "Draw Expression"; then undo.
  - **README 119–120:** `media.import` a `.caf` made with `audio_file` at tick 0. On its region's frame in the arrangement, drag the top edge's middle (y + 1) 20 points up: the region's label reads "gain +5.0 dB", and undo is "Region Gain". Drag its top-left corner (x + 1, y + 2) 40 points right: undo "Fade In". Then `file.save_as` and `core_model::file::load`: the region's gain is 5 dB and its fade in is longer than 0.
  - **The strip:** `editors.piano_roll` on the sequence. The strip's region's top edge, dragged 12 points up, is one "Region Gain" step.

  Read each frame fresh before its drag, and use `wait_for_undo` and `wait_in_tree`, never sleeps.
- [ ] **Step 3: `gpui_crossfades_over_the_channel`:** README 277 holds now, so `select` asserts one event right after the top-edge click. Remove the List fallback and the "no region handles yet" comment.
- [ ] **Step 4: Fix the stale comments** that say the channel has no `ui.drag` (grep `ui.drag` in the file: about :5916, :6136, :9735, :9836), and the "Not ported" paragraph of `gpui_groups_and_vcas_over_the_channel` (about :1705): `gpui_transport_bar_click_and_command_buttons` ported those steps.
- [ ] **Step 5: Run** the three tests on the Mac. Expected: PASS. When a step fails for an app reason, fix the app with a test that fails first, not the e2e.
- [ ] **Step 6: Commit** `e2e: drags over the channel`.

### Task 12: The checklist, manual checks and backlog

**Shared files:** edit only the rows named. The Linux cells are the controller's post-CI tick: leave blank ones blank.

**Files:**
- Modify: `docs/superpowers/specs/2026-11-22-parity-checklist.md`, `docs/testing/manual-checks.md`, `docs/feature-backlog.md`, and this plan's Outcome.

- [ ] **Step 1: Confirm before ticking.** For each row below, open the README steps and the named tests' bodies, and tick only when each step is asserted or is by ear, eye or hardware. The planner checked that every test the audit names exists, and read the bodies marked ✓. A row that fails stays open with the missing step named, and gets a backlog row.

  | Line | Row | Evidence for the Mac cell |
  |---|---|---|
  | 418 | Sheet: Bounce | S7a: `crates/vizdaw-gpui/tests/bounce.rs` and `vizdaw-app/tests/bounce.rs`, as the audit lists |
  | 444 | Alert: Document alert | S7b: `tests/alerts.rs` (six tests); by eye: `controller-checks.md` 7b |
  | 494 | Small fixes (README 457–464) | `dawproject_round_trip.rs` ✓ (457: B-001's test), `mixer_vca.rs` ✓ (458: the title rules, and the track name in the core), `plugin_window.rs` (459), `destination_sheets.rs` (460), `typed_trims_snap_to_zero_crossings` (461), `close_prompts.rs` and `window.rs` (462, 464), `has_unsaved_changes_reads_the_session` ✓ with `shell.rs`'s `set_window_edited` (463) |
  | 511 | Recording (plan 5c) | S8a, S8c: `gpui_records_audio_loop_takes_and_midi`, `gpui_record_recover_trash_over_the_channel`; hardware: M8–M16, M42 |
  | 514 | Automation recording, the engine | S6a: `gpui_touch_writes_a_fader_over_the_channel`, `core-ffi/tests/autowrite.rs`; 163–165 by hand: M42 |
  | 515 | Automation recording, the UI | S6a, S9a, S10c: the audit's tests. 168's red preview and "opens on its fader row": `the_preview_shows_only_while_its_target_is_written` and `an_automation_lane_opens_on_its_target` (`strip_chart_model.rs`) |
  | 517 | Bounce and export | S7a: as 418, plus `core-ffi/tests/bounce.rs`, `core-media/tests/export.rs`, `gpui_bounces_the_demo_and_checks_the_file`; by ear: M42 |
  | 533 | Fader groups, VCAs and the transport bar | S6b, S9c: `gpui_groups_and_vcas_over_the_channel`, `gpui_transport_bar_click_and_command_buttons` ✓, `core-ffi/tests/vcas.rs`, `click.rs`; by hand: M1–M6, M42 |
  | 557 | e2e: `bounces_the_demo_and_checks_the_file` | S7a: `gpui_bounces_the_demo_and_checks_the_file` |

- [ ] **Step 2: The rows this slice completes:**
  - 506 Control channel: S10q (85: `gpui_drags_over_the_channel`; 85's VoiceOver half: 27.2).
  - 510 Regions in the editors: "the arrangement's region handles: later", "the region strip: later", "the region handles 119–120: later" and "the strip's handles and drop: later" become S10q with the test names; on screen: M42.
  - 528, 531, 532: the file-manager and Dock opens become S10q (`tests/open_files.rs`; by hand: M42).
  - 530 Crossfades: "the Region menu's …: later Region slice" is removed (S10g did it), and "the arrangement's X handle: later" becomes S10q.
  - 527 and 567: S10q (`gpui_records_mpe_as_per_note_expression`).
  - 503 and README 45's cell: the stroke's e2e is `gpui_drags_over_the_channel`.
  - The e2e row for the audio editor, if its cell says the drag step is skipped.
- [ ] **Step 3: Stale wording:**
  - 502 "the rest: open" → "21–27, 32 and 34: S3–S10k; 22's Follow and 23's snap: S10q; 33 by hand; 35: 27.2".
  - 508 → "99–105, 107–108: S4–S9c (`gpui_keys_drive_step_entry_and_locators`); keypad twins: known gap".
  - 513 → "144–154, 158's label, 167, 172: S8a–S9a; 149 and 159 by hand".
  - 520 → "199–206: S6a–S10n"; 534 → as 494; 559's "mixer-window step later" → S6a; 146's "look check open" → "on screen: controller check".
  - 492 and 493: the cells point at M1–M7 and M42, because the headings left `manual-checks.md` on 2026-11-25. 495: the cell points at `controller-checks.md` 8c, where the by-eye boxes are still open, and is not ticked.
  - 521 stays open: user themes (owner, 2026-12-01). 525 stays: MIDI FX settings (next slice). The six Co-Producer e2e rows stay blank, with "owner ruling, slice 10l".

  Confirm each against the README steps, as in Step 1. Update `docs/testing/manual-checks.md`'s "Not in the app yet" paragraph, which is stale: only user themes are left of that list.
- [ ] **Step 4: Manual checks.** Check that both are free: `grep -nE "\| (M42|L48) \|" docs/testing/manual-checks.md` prints nothing (it did not on 2026-12-02).
  - **M42 (Mac)**, in the GPUI app built with `scripts/make-gpui-app.sh`:
    - **Regions (README 119–120, 122, 275–279):** import a WAV on a track. Drag both corner squares, and the top edge (⇧ too, and ⌥-click). Right-click in a fade › S-Curve, and listen. Overlap two regions and crossfade them: drag the X, press Escape mid-drag, right-click the X. Repeat the corner, the top edge and the menu on the Piano Roll's region strip, and drop a WAV on its region. Light › On, then try the handles. Start a strip drag, ⌘-Tab away, and come back. Each of the six themes.
    - **The bar (22–23):** Follow off while playing. A ruler drag with Snap on and off.
    - **Opening (8, 261, 287, 297, 308):** double-click a `.vizdaw`, a `.mid` (choosing VizDAW), a `.dawproject` and a `.aaf` in the Finder, with the app closed and then open; drop each on the Dock icon.
    - **By hand for rows ticked now:** 131 (loopback), 163–165 (an AU and a CLAP window ridden in Touch; latency by ear), 180 and 182 (listen to a bounce), 445 (a VCA in Touch, then Read), 448–451, 455–456 (the Customize sheet, » and the bar after a relaunch), and a VCA strip with a group tag in the six themes.

    Expected: each README step's own words. One undo step per drag ("Fade In", "Fade Out", "Region Gain", "Crossfade"); Escape and a lost focus leave none; Light moves the block; an opened file never replaces an open project; a file opened at launch shows without an extra empty window, except a `.dawproject` or `.aaf`, which opens beside it.
  - **L48 (Linux, XWayland):** the handles, the fade menu near the right and bottom edges, and Escape mid-drag, in the arrangement and on the strip. Whether "Follow" and the zoom buttons fit at the default width. A WAV dropped on the strip. `vizdaw-gpui /path/Song.vizdaw` and `… a.mid`. Then install the desktop entry: copy `packaging/linux/org.vizdaw.VizDAW.desktop` to `~/.local/share/applications/` with `Exec=` edited to the build's full path, copy the `.xml` to `~/.local/share/mime/packages/`, run `update-mime-database ~/.local/share/mime` and `update-desktop-database ~/.local/share/applications`, and double-click a `.mid`, a `.dawproject` and a `.aaf`.

    Expected: as M42. Each double-click starts VizDAW with the file. With VizDAW already running, a second VizDAW starts (Ruling 3).
- [ ] **Step 5: Backlog.**
  - Mark done: the rows in **Spec** above, and item (1) of the 10p leftovers.
  - Add the rows of "Not in this slice" that have none.
  - "Arrangement bar at narrow widths": the bar needs about 66 pt more with "Follow".
  - Add "GPUI slice 10q: review leftovers" for the reviews' minors.
- [ ] **Step 6: Fill the Outcome**, as 10p's.
- [ ] **Step 7: Commit** `docs: slice 10q checklist, manual checks and backlog`.

## Not in this slice

- **User themes** (README 216): the owner deferred them on 2026-12-01.
- **The six Co-Producer MCP e2e tests:** owner ruling, slice 10l Ruling 1.
- **MIDI FX per-effect settings and slot reorder** (README 239–244): the next slice.
- **Screen-reader steps:** 27.2.
- **Recordings an untitled project lost in a crash.** Swift ran `recoverUntitled()` once at launch, moved them to the Trash and said so ("Recordings Moved to the Trash", `M/DocumentStore.swift:622-628`). The core call exists (`core-ffi/src/record.rs:1216`), but no app crate calls it. The audit missed it. Nothing is lost: the files stay on disk, unseen. Add a backlog row. It needs a look at a second running VizDAW first.
- **Handing a file to the running VizDAW on Linux** (Ruling 3), and **opening a `.vizdaw` folder by double-click on Linux** (Ruling 4). Add backlog rows.
- **The other 10p leftovers** (the wheel over the strip and pane, Delete after a pane press, ticks in strokes). They keep their row.
- **Follow in the Piano Roll's bar.** Swift's toggle is only in the arrangement's bar, and one setting serves every editor.
- **Installing the Linux desktop entry** (packaging).

## Rulings made while planning

1. **README 22 and 23 were not built, so Task 3 is added.** The audit's "line 502: steps 21–27 are built" is wrong for the Follow toggle, the snapped ruler range and the snapped ruler click. They are small, and 502 and README 85 cannot be true without them.
2. **`ui.drag` is synchronous and draws before each event.** Swift posted to the event queue. Here nothing of the user's comes between the events, and no editor's code changes. Auto-scroll timers do not run during one, so a channel drag does not scroll the view. At most 202 draws.
3. **On Linux each opened file starts its own VizDAW.** GPUI's `on_open_urls` is macOS-only here, and the desktop entry runs the program. Handing the file to a running one needs a private socket and its own review.
4. **On Linux a `.vizdaw` project has no MIME type.** It is a folder, and claiming folders would change how the file manager opens them. File › Open's `project.json`, or the command line, opens it.
5. **The strip's crossfade X has no ms readout,** as in Swift (`E/RegionStripView.swift:296`). README 275's readout is the arrangement's.
6. **Handle drags do not go through Exact Mode** (origin `Other`, `E/ArrangementView.swift:419`).
7. **A shape pick is rebuilt from the current row.** Swift used the row captured when the menu opened, which could write old fade lengths back.
8. **The development bundle claims `.vizdaw` as Owner,** as Swift's did. It is the only macOS bundle the GPUI app has.
9. **M42 also holds the by-hand steps** of the rows ticked now that had no manual check, because this slice has one Mac and one Linux number.

## Controller decisions

- Ruling 1: confirm Task 3 belongs here.
- Rulings 3 and 4: confirm the Linux behaviour for 27.1 (a second VizDAW per opened file; no double-click on a `.vizdaw` folder).
- The untitled-recordings recovery: 27.1 or later?

## Outcome

Eleven implementation tasks plus this docs task (f14d891d plan commit; implementation f99d234a..1f1192b2, with `next` merged in at 8cbc93c9, then this docs commit). Tasks 2–7 and 9 had a review by a subagent, with one fix round (Task 6, a1c10b30); the controller read the diffs of Tasks 1, 8, 10 and 11. Controller rulings, with their cost if wrong:

1. Planning rulings 1–9 stand as written. Ruling 1: Task 3 (the ruler's snap and Follow) belongs here. Cost if wrong: one task more.
2. Rulings 3 and 4 are accepted for 27.1 on Linux: each opened file starts a VizDAW of its own, and a `.vizdaw` folder doesn't open with a double-click. The owner was told on 2026-12-02 and has not objected. Both are Linux gaps in the checklist, with backlog rows. Cost if wrong: the hand-over over a private socket.
3. The recovery of recordings an untitled project lost in a crash goes to slice 10r, for 27.1. Cost if wrong: one slice's delay.
4. Task 5: a handle End waiting on Busy is resolved as the block drag's is, and focus loss or the Mix view may abort this canvas's own earlier End still waiting on Busy, as for a block. Cost if wrong: one guard in `arrangement.rs`.
5. Task 4: a drag's End reads the release's modifiers, as Swift does; Task 6: the strip's readout is gain only, and a second press on a handle still drags it, as in Swift. Cost if wrong: a line each.
6. Task 12 also corrected the README's "Not yet in the new app" list.

**The checklist.** Of the nine rows planned for a tick, eight are ticked. "Recording (plan 5c)" stays open: the owner's first hands-on test (2026-12-02) found that a recording into a new song stops after a bar, and the fix is on branch slice-fixes. The rows this slice completes are ticked. "Themes and the channel strip" stays open, and for more than user themes: the test also found the themes' drawing styles lost (plan 10t) and the icons missing (plan 10s). The audit had called README 207–215 done. The Linux cells are the controller's, after CI.

**Left out, with backlog rows:** user themes, the MIDI FX settings, the six Co-Producer e2e, the screen reader, the untitled recordings, the two Linux limits, installing the desktop entry, Follow in the Piano Roll's bar, the arrangement bar at narrow widths, and the strip's nodes at height 0. The reviews' minors are in the "GPUI slice 10q: review leftovers" row. Nobody has seen the handles or the fade menu on screen yet: M42 and L48.
