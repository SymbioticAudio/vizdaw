# 27.1.0 Slice 10f: The Audio Editor (the bottom pane's editor of one audio region) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The GPUI app has the Swift app's Audio Editor (plan 7c, with plan 6c's Crossfade box and the release-fixes zero-crossing snap).
- Editors › Audio Editor (⌘5, Ctrl+5 off macOS) shows the current main view's bottom pane on the Audio Editor. So does the pane's picker, in Arrange and in Mix.
- With exactly one audio region selected, the pane shows:
  - a bar: Gain, Fade In (or Crossfade) with its shape, Fade Out with its shape, Start, Length, Peak and Normalize, Zoom Out, Zoom In, Fit Region, Shorter Waveform and Taller Waveform;
  - a canvas: a ruler in the file's time, a level scale, the file's waveform (dimmed outside the region), the region shaped by its gain and fades, the envelope line, clip marks, a crossfade's X and the handles.
- Otherwise it shows "Select one audio region to edit it.".
- Handles drag the gain, the fades, the crossfade and the trim edges, each as one undo step. Escape cancels a drag. A right-click in a fade picks its shape.
- Typed values commit as one undo step each. The trims snap to zero crossings when Settings › Editing says so.
- Normalize brings the region's peak to the Peak box's level, with no dialog.
- `state.get audio_editor` answers as Swift's did.

**Architecture:**
- **Swift's model is ported as it was**, split by responsibility:
  - `M/AudioEditorEntry.swift` (the grammar)
  - `M/FrameAxis.swift` (the time axis)
  - `E/AudioEditorGeometry.swift` and the parts of `E/RegionEditing.swift` it calls (layout, hits, targets)
  - `M/AudioEditorModel.swift` and `M/PaneContent.swift:58-75` (the edited region, zoom, boxes and Normalize)
  - `E/AudioEditorCanvas.swift` (press, drag, release, Escape and drawing)
  - `S/AudioEditorPane.swift` (the pane and its bar)
- **App (`vizdaw-app`).** A new module, `audio_editor/`:
  - `entry.rs`: the grammar
  - `axis.rs`: `FrameAxis`
  - `handles.rs`: the region handle math shared with a later arrangement slice
  - `geometry.rs`: the editor's layout and targets
  - `model.rs`: per-document state and the `DocumentModel` methods
  - `press.rs`: the drags, with a gesture-serial guard
  - `waves.rs`: the off-thread waveform and envelope reads
- **Session seams.** `DocSession` gains `overview`, `region_envelope`, `normalize_regions` and `zero_crossing`. They forward to core-ffi methods that exist already (`session.rs:10860`, `:11021`, `:7469`, `session/fixes.rs:131`). `FakeSession` scripts them.
- **GPUI.** `audio_editor/` (new) holds:
  - `AudioEditorView`, a plain struct owned by `DocumentWindow`, as `DrumGridView` is (Ruling 1);
  - the bar, built from the existing `NumberBox` and the Strip Chart's `picker`;
  - `canvas.rs`, which paints, hits and registers the tree items.
- **The core is not changed.** `AudioEditorStateRow`, its JSON (`core-ffi/src/control.rs:222-283,1643-1683`), `StateTarget::AudioEditor` and `editors.audio_editor` (`core-control/src/registry.rs:2845`) exist already.

**Tech Stack:** Rust 2024; GPUI at the slice 1 pin; `core-ffi` (`overview`, `region_envelope`, `normalize_regions`, `zero_crossing`, `AudioEditorStateRow`), `core-control`, `core-media` (the e2e's CAF writer), `vizctl`.

**Spec:** `docs/superpowers/specs/2026-11-20-cross-platform-27-1-design.md`.
- The Audio Editor:
  - plan 7c (`docs/superpowers/plans/2026-11-04-audio-editor.md`), Rulings 1–13;
  - the recording/audio design `docs/superpowers/specs/2026-10-18-recording-audio-design.md` §10.1–10.2 (overviews, region handles and their shapes, Normalize);
  - the editors design `docs/superpowers/specs/2026-10-16-editors-design.md` §1 (audio regions edited with existing commands).
- Parity rows in `docs/superpowers/specs/2026-11-22-parity-checklist.md`:
  - `editors.audio_editor` (:76)
  - README heading "Audio editor (plan 7c)" (:522)
  - the Audio Editor half of "Crossfades (plan 6c)" (:530)
  - e2e `edits_a_region_in_the_audio_editor` (:561)
- Swift sources, all at tag `swift-parity-baseline`. Read them with `git show "swift-parity-baseline:<path>"`, quoted (zsh reads `:a` as a history modifier).
  - `S/` = `app/Sources/VizDAW/`, `M/` = `app/Sources/VizDAWAppModel/`, `E/` = `app/Sources/VizDAWEditors/`, `T/` = `app/Tests/VizDAWAppModelTests/`, `ET/` = `app/Tests/VizDAWEditorsTests/`.
  - The files:
    - `S/AudioEditorPane.swift`
    - `E/AudioEditorCanvas.swift`
    - `E/AudioEditorGeometry.swift`
    - `E/RegionEditing.swift:31-193` (`RegionHandles`)
    - `E/RegionDrawing.swift:113,290-309` (the X, the shape menu)
    - `E/EditorTheme.swift:160-173` (the theme roles)
    - `M/AudioEditorModel.swift`
    - `M/AudioEditorEntry.swift`
    - `M/FrameAxis.swift`
    - `M/ZeroCrossing.swift`
    - `M/PaneContent.swift:58-75`
    - `M/RegionCommands.swift:34-58,94-114` (shapes, crossfade room, Normalize)
    - `M/ViewCommands.swift:16-65` (⌘5)
    - `S/AppCommands.swift:203-205`
  - The tests:
    - `T/AudioEditorEntryTests.swift`
    - `T/AudioEditorModelTests.swift`
    - `T/AudioEditorViewTests.swift`
    - `ET/AudioEditorGeometryTests.swift`
    - `ET/ThemeScanTests.swift:299-310`
  - The Swift e2e is `crates/vizctl/tests/e2e.rs:2702-2985` (`edits_a_region_in_the_audio_editor`, with its `in_editor` helper).
  - The README's manual steps are `app/README.md`:
    - 217–224 (:2108-2189)
    - the audio-editor halves of 228 and 232 (:2245-2276)
    - 277 (:2554-2558)
  - Every string below is copied from those files; cite the file:line next to each constant.

## Global Constraints

- **Rules from slices 7a–10e that still apply:**
  - The Swift app is retired: match its behaviour, but don't keep compatibility with it.
  - Use Swift's exact strings, citing file:line. This includes:
    - U+2212 in "−4.2 dB" and "−∞";
    - U+2013 "–" in an empty box;
    - U+203A "›" in "Use Region › Crossfade.".
  - The UI says "track", never "lane". Swift's Audio Editor strings never say "lane".
  - No vendor or DAW brand names in repo text (Opcode, Logic, Apple beyond platform facts, Midas, Soundcraft, NI/Native Instruments, Microsoft, Ableton, Steinberg/Cubase, ROLI). Licence notices are exempt.
  - GPUI tests press `secondary-` keys.
  - Linux CI runs the GPUI tests and the e2e on the offline backend, and every 10f test must pass there.
- **Keys off macOS** follow the codebase's existing mapping (10b Outcome 3): ⌘5 is Ctrl+5. GPUI tests press `secondary-5`.
- **Every cargo command runs under a process-group alarm.** macOS has no `timeout`. A notify loop hung a 10e test for about 25 hours (10e Outcome 6). Wrap every `cargo` call, including `fmt` and `clippy`, like this:
  ```
  perl -e 'my $t = shift; setpgrp(0, 0); my $pid = fork // die "fork: $!"; if ($pid == 0) { exec @ARGV or die "exec: $!" } $SIG{ALRM} = sub { local $SIG{TERM} = "IGNORE"; kill "TERM", -$$; exit 124 }; alarm $t; waitpid($pid, 0); exit($? >> 8)' 1500 cargo test -p vizdaw-app
  ```
  - The first number is seconds. Use 1500 for a crate's tests or clippy, and 2400 for the e2e build plus run.
  - Exit 124 means it timed out. Treat that as a hang to diagnose, never as a pass, and never rerun it longer to get past it.
  - Leave nothing running. Never kill a process you did not start.
- **Before every commit:** `export PATH="$HOME/.cargo/bin:$PATH"`, then, each under the alarm:
  - `cargo fmt --all -- --check`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - the tests the task names

  CI stops at Format.
- **Disk:** `target/debug` fills the disk. When `df -h .` shows less than 20 GB free, run `cargo clean -p vizdaw-gpui -p vizdaw-app` before building.
- **Running the e2e on the Mac:** `cargo build -p vizdaw-gpui -p vizdaw-scan`, then `VIZDAW_E2E_APP=target/debug/vizdaw-gpui VIZDAW_AUDIO=offline cargo test -p vizctl --test e2e_gpui -- --ignored --exact <name>`. Both run under the alarm.
- **Safety:**
  - Never launch the app against the real home directory: tests use `temp_home()`.
  - No GUI or computer-use tools.
  - Never commit `.DS_Store`, `.superpowers/`, generated FFI files, `target/` or brand assets. This slice adds no FFI.
- **Commit trailers:**
  ```
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01F7df6grqTdqHgc2d2X359P
  ```
- **Seams:** no app or GPUI unit test opens a real session. They use `FakeSession`:
  - `audio_fake()` (Task 3) ports Swift's `audioEditorDocument()` (`T/AudioEditorModelTests.swift:9-35`). It is `editor_fake()` with three regions on `(3, 30)`, all on media 5 ("tone", 48 kHz, 96 000 frames, stereo):
    - 71: tick 48 000, duration 61 440, offset 24 000, 48 000 frames
    - 72: tick 0, duration 30 720, offset 0, 24 000 frames
    - 73: tick 0, duration 30 720, offset 24 000, 24 000 frames

    The fake's 30 720 ticks per second put tick 48 000 at 1.5625 s, so region 71 has 75 000 frames of room before tick 0.
  - `audio_fake_with(AudioFakeOptions { gain_db, fade_in, fade_out, media, overlap })` sets the same options as Swift's arguments.
  - Edits are read through `f.edits()`, gesture edits through `f.gesture_edits()` and calls through `f.calls()` (`"begin_edit(<label>)"`, `"end_edit"`, `"abort_edit"`).
- **No pane leaks (10e Outcome 5).**
  - Every per-view or per-document method reads its own view's or document's state, never another's, never `store.front()` and never a document-wide fallback.
  - The Audio Editor's state is per document. Its press is per view.
  - Every such method has a test against a second instance on a different region: a second document, or a 10e editor window of the same document.
- **No per-frame writes (10e Outcome 6).**
  - Render and prepaint read only. A deferred sync writes, and notifies, only when a value really changed.
  - `DocumentModel::audio_editor_writes()` (Task 3) counts the changes. Tests assert it does not move across steady frames.
  - A per-frame `cx.notify()` or `cx.defer` that always fires is a bug, even when the test does not hang.
- **Clean stroke ends.** Each drag keeps the serial of the gesture it opened, and touches only that gesture (10c Outcome 5, 10d). It ends with no undo step on:
  - Escape
  - the window losing focus
  - the window closing
  - a view switch (the bottom pane shows another view, the main view changes, or the pane hides)
  - prune (the region is no longer the edited one: deselected, deleted, or undone away)
  - the document closing
- **Linux menu-bar labels.** The Linux in-window menu bar shares labels with editor controls ("View", "Edit", and in a later slice "Region"). The arrangement also has "Zoom In" and "Zoom Out". e2e lookups search inside the "Audio Editor Pane" group (`in_audio_editor`, Task 8), or match role, label and value (`find_role_value` 6119).
- **No wall-clock timing in tests.** Recent CI flakes came from it (`automation::a_landed_cycle_is_heard_soon_after_the_wrap`, backlog row "Flaky dls test…").
  - No test asserts on elapsed time, uses a fixed sleep, or relies on a frame or a window event arriving within a deadline.
  - GPUI tests advance with `run_until_parked`, and app tests with explicit calls.
  - Background reads in app tests run with `WaveRequest::run`-style explicit calls on the test thread, or through the store with a `ReadHold` released by the test.
  - The e2e waits on state with a deadline (`wait_in_tree`/`wait_for_*`, up to `WAIT_MS`). It never sleeps a fixed time in place of a condition, and never asserts a duration.
- **The look:** theme tokens only (`crate::appearance::current()` and `crate::arrangement::colors`). `no_source_file_keeps_a_colour_literal` stays green. The roles are those of `E/EditorTheme.swift:162-173`:

  | Role | Token |
  |---|---|
  | wave | `graph.line` |
  | wave outside the region | `text.disabled` |
  | envelope | `graph.handle` |
  | handle | `graph.handle` |
  | pressed handle | `graph.handle_selected` |
  | clip mark | `meter.clip` |
  | scale and ruler text | `text.secondary` |
  | scale and ruler lines | `graph.grid` |
  | beyond the file | `surface.panel` |
- **Nothing per frame touches the session.**
  - The overview and the envelope are read off the UI thread (Task 4, Ruling 2). Render reads only what is held.
  - The media rows come from `media_rows()`, which is cached per media version.
  - Typed commits, Normalize and the trim snap call the session from user actions only, never from render (Ruling 3).
- **Owner rules from plan 7c Ruling 11:** no pan control in the editor, and no command that writes a media file. The e2e asserts no `Pan` label in the pane.
- **Out of scope:**
  - **The Region menu rows** `region.normalize`, `fade_in_to_cursor`, `fade_out_from_cursor`, `remove_fades`, `crossfade`, `set_fade_shape`, `remove_crossfade`, `open_external` and `reload_external`. Swift's Audio Editor drove none of these commands. It sent its own `setFades`, `crossfade` and `setGain` edits and called `normalize_regions` directly (`M/AudioEditorModel.swift:236,263,314,321,332`). They need the Region menu, the Normalize… panel (`RegionCommands` Ruling 18), the external-editor watch and the selection rules of `crossfadeTarget`. They belong to a Region slice. This slice's `audio_editor::handles` module and `DocumentModel::normalize_events` are written so that slice reuses them (Ruling 8).
  - **Region handles in the arrangement and the Piano Roll's region strip** (README heading "Regions in the editors (plan 5b)"). They are the arrangement's, not the Audio Editor's.
  - **README heading "Audio playback (plan 5a)".** It is the engine's.
  - **The Inspector pane.** Swift shared `editedRegion` with it (`M/PaneContent.swift:77-89`). Only `edited_region` lands here.
  - **README 223's old-build step.** It opens the project in a Swift build from before 7c.
  - **The Audio Editor in a torn-off window.** Swift had none (plan 7c Ruling 1, backlog row "Audio editor in a window of its own").
  - **Playhead, audition and scrub, a saved zoom, and moving handles from the keyboard.** These are plan 7c Rulings 11 and 13 and their backlog rows.
  - **`ui.drag` on the GPUI control channel** (Ruling 5).
- **Review pace:** fix crashes, data loss and wrong overwrites. Log other edge cases to the backlog.

## Review Focus

1. **A drag that outlives its region, view or window.** Each of these leaves no open session edit and no undo step, and cancels only the Audio Editor's own gesture:
   - Escape
   - focus loss
   - window close
   - ⌘1 or the picker switching the pane away
   - ⌃2 to Mix
   - the bottom pane hidden
   - a selection change
   - the region deleted, or undone away
   - document close

   A late release after any of them ends nothing. A gesture another editor opened in the meantime stays open.

   Tests:
   - `a_press_whose_region_goes_ends_its_drag`, `a_late_release_never_ends_another_gesture` and `escape_cancels_the_drag` (Task 5)
   - `a_drag_ends_when_the_window_loses_focus`, `switching_the_pane_away_mid_drag_leaves_no_undo_step` and `closing_the_window_mid_drag_leaves_no_undo_step` (Task 7)
2. **Edits landing on the wrong region (wrong overwrite).**
   - A typed box, a picked shape, a drag or Normalize acts on the region the editor shows now, never on one it showed before.
   - A drag acts on the region and the row at its press. A gain edit made elsewhere between the press and the first move does not turn into a revert.
   - Two documents never share an axis, a Peak or a press.

   Tests:
   - `two_documents_keep_their_own_editor` (Task 3)
   - `a_drag_targets_the_row_at_its_press` (Task 5)
   - `the_second_window_shows_its_own_region` and `an_editor_window_losing_focus_keeps_the_pane_drag` (Task 7)
3. **Hostile typed values.** These are refused with the box's hint and send nothing:
   - 33 or 300 digits, `nan`, `inf`, `1e3` or `0x10`
   - full-width or Arabic-Indic digits
   - control characters, or `1:60`
   - `4611686018427387904 frames`

   `-inf` gain is −∞, and a `-inf` peak is refused. A huge drag `dx` (`1e300`, ±∞, NaN) never panics or overflows.

   Tests: Task 1's ports of `hostileGainsAreRefused`, `hostileTimesAreRefused`, `theEdgesHold` and `fadeFramesReadsMsSecondsAndFrames`; Task 2's `fade_drags_stop_at_the_other_fade` and `span_stays_inside_the_file`.
4. **Reads off the UI thread, and no per-frame churn.**
   - A steady pane asks nothing new and writes nothing.
   - A Pending overview is asked again once after overview news, never in a loop.
   - A reply for an old span or an old region shape is dropped.
   - An offline region asks only its envelope.

   Tests:
   - `reads_never_run_on_the_calling_thread`, `pending_rows_are_asked_again_once_after_news` and `a_reply_for_an_old_span_is_dropped` (Task 4)
   - `a_steady_pane_writes_and_asks_nothing` (Task 7)
5. **Normalize and the snap call the session from a click, and their refusals stay in the status line.**
   - Busy ("still being built") and offline go to the status line with no alert.
   - With no region shown, nothing is measured.
   - The snap's radius is 3 ms at the media's rate. With the preference off, it does not ask.

   Tests: `normalize_uses_the_typed_peak_and_never_a_dialog`, `a_vanished_region_shows_the_message` and `typed_trims_snap_to_zero_crossings` (Task 3).

---

### Task 1: The typed grammar

**Files:**
- Create:
  - `crates/vizdaw-app/src/audio_editor/mod.rs`
  - `crates/vizdaw-app/src/audio_editor/entry.rs`
- Modify:
  - `crates/vizdaw-app/src/lib.rs`: `pub mod audio_editor`.
  - `crates/vizdaw-app/src/mixer/math.rs`: `StripEntry::clean` 105 and `StripEntry::number` 118 become `pub(crate)`.
- Test: `crates/vizdaw-app/tests/audio_editor_entry.rs` (new)

**Interfaces:**
- Produces (ports `M/AudioEditorEntry.swift`, `M/AudioEditorModel.swift:8-41`):
  - **The units:** `pub enum Unit { Ms, S }`.
  - **`pub struct AudioEditorEntry`**, with these associated functions:
    - `gain(&str) -> Option<f64>` (`:24`): `StripEntry::level_max(text, 24.)`.
    - `peak(&str) -> Option<f64>` (`:29-34`): `inf` and `∞` are refused. The result is clamped to `PEAK_FLOOR_DB = -96.`.
    - `duration(&str, bare: Unit) -> Option<f64>` (`:48-74`). It reads `N`, `N ms`, `N s`, `M:SS` and `M:SS.fff`. `M` is 1–4 ASCII digits and `SS` exactly 2 digits below 60. The fraction is 1–3 digits. At most one space may come before a unit.
    - `frames(seconds: f64, rate: u32) -> i64` (`:83-89`): rounded, clamped to `0..=i64::MAX / 2`. A zero rate or a non-finite product gives 0.
    - `fade_frames(&str, rate: u32) -> Option<i64>` (`:94-106`). `N frames` and `N frame` take at most 19 ASCII digits, `≤ i64::MAX / 2`. Anything else is a duration with bare numbers in ms.
    - `gain_text(f64) -> String` (`StripEntry::level_text_max(db, 24.)`) and `peak_text(f64) -> String` (`level_text_max(db, 0.)`).
    - `fade_text(frames: i64, rate: u32) -> String` (`:119-123`): whole ms, rounded half away from zero, as "250 ms". Without a rate it is "\u{2013}".
  - **The hints**, as constants (`:9-18`):
    - `GAIN_HINT = "Type a gain in dB, like \u{2212}4.2 or +6."`
    - `FADE_HINT = "Type a fade like 250 ms, 1.5 s or 480 frames."`
    - `CROSSFADE_IN_HINT = "This region's fade in is a crossfade: type its length in the Crossfade box."`
    - `NO_CROSSFADE_HINT = "This region has no crossfade. Use Region \u{203A} Crossfade."`
    - `TIME_HINT = "Type a time like 0:01.250, 1.25 s or 1250 ms."`
    - `PEAK_HINT = "Type a peak from \u{2212}96 to 0 dB, like \u{2212}0.3."`
    - `NO_MEDIA_HINT = "This region's audio file is unknown."`
  - **The boxes:** `pub enum AudioBox { Gain, FadeIn, Crossfade, FadeOut, Start, Length, Peak }`. It derives `Copy, Eq, Hash` and has `ALL: [AudioBox; 7]` in that order. Its methods:
    - `name()`: the channel names `gain`, `fade_in`, `crossfade`, `fade_out`, `start`, `length` and `peak`.
    - `label()`: "Region Gain", "Fade In Length", "Crossfade Length", "Fade Out Length", "Region Start", "Region Length" and "Normalize Peak".
    - `hint()`.
    - `is_time()`: true for every box but Gain and Peak.
- [ ] **Step 1: Write the failing tests.** Port each Swift test by name, with every assertion of `T/AudioEditorEntryTests.swift`:
  - `gains_accept_decibels_and_clamp` (`:6-18`): `gain("-0.04") == Some(0.0)` with a positive sign (`is_sign_positive()`). `gain_text(-144.) == "\u{2212}\u{221E} dB"`.
  - `hostile_gains_are_refused` (`:20-24`)
  - `times_accept_their_forms` (`:26-41`)
  - `hostile_times_are_refused` (`:43-52`): every string of `:44-47`, including `"\u{FF12}\u{FF15}\u{FF10}"`, `"\u{663}"`, `"5\nms"` and `"\u{7}5"`.
  - `peaks_clamp_and_refuse_minus_infinity` (`:54-62`)
  - `the_texts_read_back` (`:64-73`): `format_time(1.25)` (`transport.rs:363`) reads back through `duration`.
  - `the_edges_hold` (`:76-110`): `fade_text(i64::MAX, 1) == "9000000000000000000 ms"`, and each box's hint.
  - `fade_frames_reads_ms_seconds_and_frames` (`:113-130`)
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test audio_editor_entry`. Expected: FAIL (no `audio_editor` module).
- [ ] **Step 3: Implement** in `entry.rs`. Reuse `StripEntry::clean` and `number`; add no second grammar.
- [ ] **Step 4: Run** the test and `cargo test -p vizdaw-app --test strip_entry`. Expected: PASS.
- [ ] **Step 5: Commit** `audio editor: the typed grammar`.

### Task 2: The time axis, the region handles and the editor's geometry

**Files:**
- Create:
  - `crates/vizdaw-app/src/audio_editor/axis.rs`
  - `crates/vizdaw-app/src/audio_editor/handles.rs`
  - `crates/vizdaw-app/src/audio_editor/geometry.rs`
- Test: `crates/vizdaw-app/tests/audio_editor_geometry.rs` (new)

**Interfaces:**
- Consumes: `vizdaw_app::arrangement::{Point, Rect}` (`f32`), `EventRow`, `EditCommand::Audio { edit: AudioEdit }`, `CrossfadeLengthRow::Frames`, `OverviewRows`, `transport::format_time`.
- Produces:
  - **`FrameAxis { frames_per_point: f64, origin_frame: f64 }`** (`axis.rs`, ports `M/FrameAxis.swift`). It is `Copy, PartialEq`.
    - `Default` is 512 frames per point at origin 0.
    - `MIN_FRAMES_PER_POINT = 1.`.
    - `x(frame) -> f32` and `frame_at(x) -> f64`.
    - `max_frames_per_point(media_frames, width) -> f64`.
    - `fit(offset, length, width, media_frames) -> FrameAxis`: the region plus 5% of its length each side (`:29-37`).
    - `zoomed(factor, around_x, width, media_frames)`.
    - `scrolled(dx, width, media_frames)`.
    - A private `clamped`: a non-finite axis is repaired to 512 / 0. The origin stays within `−w·fpp/2 … media − w·fpp/2`.
  - **The region handles** (`handles.rs`, ports `E/RegionEditing.swift:31-193`):
    - `pub enum RegionHandle { FadeIn, FadeOut, Gain, Crossfade }`.
    - The constants `MIN_WIDTH = 24.`, `DB_PER_POINT = 0.25` and `FINE_DB_PER_POINT = 0.05`.
    - `FADE_SHAPES: [(FadeShapeRow, &str); 4]`: "Linear", "Equal Power", "Exponential" and "S-Curve" (`M/RegionCommands.swift:35-37`).
    - `handle_label(RegionHandle)`: "Fade In", "Fade Out", "Region Gain" and "Crossfade".
    - `crossfade_room(&EventRow) -> i64` (`M/RegionCommands.swift:41-45`).
    - `fades(r, handle, dx, rect) -> (i64, i64)`. A NaN `dx` is no move. The product is held within ±1e15 before the cast.
    - `fade_command`, `crossfade_readout(r, dx, rect, rate) -> String`, `gain(r, dy, fine) -> f32`, `gain_command`, `reset_gain`, `shape_command(r, handle, shape)` and `fade_area(p, r, rect) -> Option<RegionHandle>`.
  - **The editor's geometry** (`geometry.rs`, ports `E/AudioEditorGeometry.swift`):
    - `pub enum AudioHandle { Gain, FadeIn, FadeOut, Start, End, Crossfade }`, with `region_handle() -> Option<RegionHandle>`, `label()` ("Region Gain", "Fade In", "Fade Out", "Trim Start", "Trim End", "Crossfade") and `a11y_label()` ("Fade In Handle", "Fade Out Handle", "Start Handle", "End Handle", "Gain Handle", "Crossfade Handle"; `E/AudioEditorCanvas.swift:522-531`).
    - The constants (`:39-49`): `SCALE_WIDTH = 44.`, `RULER_HEIGHT = 18.`, `GAIN_BAND = 6.`, `GAIN_SLACK = 4.`, `CORNER_SIZE = 10.`, `EDGE_WIDTH = 8.`, `SLACK = 4.`, `MIN_MARK_GAP = 12.`, `AMPLITUDES = [1, 2, 4, 8, 16]` and `MAX_COLUMNS = 8192`.
    - `wave_rect(bounds) -> Rect` and `region_rect(r, axis, wave) -> Rect`.
    - `drawn(r, axis, wave) -> Vec<(AudioHandle, Rect)>` and `handles(...)`, the hit areas in hit order, clipped to `wave`.
    - `hit(p, r, axis, wave) -> Option<AudioHandle>`.
    - `trim_command(r, h, dx, frames_per_point, media_frames, start_room, snap: &dyn Fn(u64) -> u64) -> Option<EditCommand>`.
    - `target(r, h, dx, dy, fine, axis, media_frames, start_room, wave, snap) -> Option<EditCommand>`.
    - `LevelMark { y: f32, label: String }` and `scale_marks(amplitude, channels, wave)`.
    - `RulerMark { x: f32, label: String }` and `ruler_marks(axis, width, sample_rate)`. Labels use `format_time`, with at most 1000 marks.
    - `columns(width) -> u32`.
    - `FrameSpan { from: u64, to: u64, x: f32, width: f32, columns: u32 }` and `span(axis, width, media_frames) -> Option<FrameSpan>`.
    - `shaped(rows, envelope: Option<&[f32]>, amplitude) -> OverviewRows`.
    - `clip_columns(rows, envelope, channel: Option<usize>) -> Vec<usize>`.
    - `envelope_line(envelope, amplitude, channel, channels, wave) -> Vec<Point>`.
  - **A note on precision:** the geometry works in `f32` points, as `arrangement::Rect` does, and in `f64` frames. Where Swift's `CGFloat` test values need tolerance, assert within `1e-3` points and name the tolerance in the test.
- [ ] **Step 1: Write the failing tests.** Port each test by name, with every assertion, from `ET/AudioEditorGeometryTests.swift`. They use its `region()` fixture (`:11-24`: id 4, media 7, fade out Equal Power), `wave = (44, 18, 600, 100)` and `axis = (100, 0)` (`:84-85`).
  - `trim_drags_clamp_to_the_file_and_the_region` (`:30-51`)
  - `trim_snaps_both_edges` (`:55-81`)
  - `fade_drags_stop_at_the_other_fade` (`:92-109`)
  - `gain_drag_follows_the_arrangements_rate` (`:111-119`)
  - `at_sixteen_points_the_gain_band_is_reachable` (`:121-132`)
  - `handles_of_a_tiny_region_stay_reachable` (`:134-200`), including the clipped-rect equalities at `:194-199`, such as gain `(240, 0, 60, 8)` and fade in `(231, 0, 18, 8)`.
  - `scale_marks_never_overlap` (`:202-229`)
  - `ruler_marks_are_even_and_labelled` (`:231-247`): 7 marks 96 points apart, "0:00.000", "0:00.200" … "0:01.200".
  - `waveform_scales_by_envelope_and_amplitude` (`:249-281`)
  - `columns_never_exceed_the_core_limit` (`:283-289`)
  - `span_stays_inside_the_file` (`:291-316`)
  - `crossfade_corner_in_the_audio_editor` (`:319-348`)

  Port the axis's own tests from Swift's `FrameAxisTests` by name. Find them with `git ls-tree -r --name-only swift-parity-baseline app/Tests | grep FrameAxis`. Also add:
  - `the_fit_shows_the_region_and_a_margin`: `FrameAxis::fit(24_000, 48_000, 600., 96_000) == FrameAxis { frames_per_point: 88., origin_frame: 21_600. }` (plan 7c Ruling 10's example).
  - `shape_commands_keep_the_length`: `shape_command` on a crossfade gives `Crossfade { length: Frames { frames: max(len, 1) }, … }`. The same shape gives `None` (`E/RegionEditing.swift:164-177`).
  - `the_fade_area_finds_its_fade` (`:182-187`).
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test audio_editor_geometry`. Expected: FAIL.
- [ ] **Step 3: Implement.** Keep the three files pure: no `DocumentModel`, no session. Port Swift's clamps exactly: `clampLimit = 1 << 60` (`:141`) and the ±1e15 holds.
- [ ] **Step 4: Run** the test. Expected: PASS.
- [ ] **Step 5: Commit** `audio editor: the time axis, the region handles and the geometry`.

### Task 3: The session seams, the edited region and the editor's model

**Files:**
- Create: `crates/vizdaw-app/src/audio_editor/model.rs`
- Modify:
  - `crates/vizdaw-app/src/session.rs`:
    - `DocSession` (near `region_waveform` 382) gains `overview(media, from_frame, to_frame, columns) -> Result<OverviewRows>`, `region_envelope(event, from_frame, to_frame, columns) -> Result<Vec<f32>>`, `normalize_regions(events: Vec<u64>, peak_db: f32) -> Result<DocSnapshot>` and `zero_crossing(media, frame, radius) -> Result<u64>`.
    - The `Session` impl (near 938) forwards each.
  - `crates/vizdaw-app/src/testing.rs`:
    - `FakeSession` scripts the four, beside `region_waveform` 3645:
      - `set_overview(media, ScriptedWave)` and `overview_asks() -> Vec<(u64, u64, u64, u32)>`
      - `set_envelope(event, f32)` (every column that value; default 1.0) and `envelope_asks()`
      - `normalizations() -> Vec<(Vec<u64>, f32)>` and `set_normalize_error(Option<VizError>)`
      - `set_crossing(Option<fn(u64, u64, u64) -> u64>)` (default: identity) and `crossing_calls() -> Vec<(u64, u64, u64)>`
      - `set_seconds_at_error(Option<VizError>)`
    - It also gains `audio_fake()`, `audio_fake_with(AudioFakeOptions)` and `audio_media_row()`.
  - `crates/vizdaw-app/src/document.rs`:
    - the fields `audio: AudioEditorModel` and `zero_crossings: bool` (default true);
    - `idle` calls `audio_editor_pruned()` after the editor's prune (342).
- Test: `crates/vizdaw-app/tests/audio_editor_model.rs` (new)

**Interfaces:**
- Consumes: Tasks 1–2. Also `focus_lanes` (`view.rs:339`), `selection()`, `selected_seq()`, `lane_events(seq, lane)`, `media_rows()`, `edit(cmd) -> bool`, `set_status`, `report`, `layout().views.current().bottom` and `apply`/snapshot handling as `edit` does.
- Produces (ports `M/AudioEditorModel.swift`, `M/PaneContent.swift:58-75,110-121`, `M/ZeroCrossing.swift`, `M/RegionCommands.swift:94-114`):
  - **Constants:**
    - `EMPTY_MESSAGE = "Select one audio region to edit it."` (`:50`)
    - `DEFAULT_PEAK_DB = -0.3` (`M/RegionCommands.swift:58`)
    - `RADIUS_SECONDS = 0.003` (`M/ZeroCrossing.swift:9`)
    - `NO_SELECTION = "Select audio regions first."` (`M/RegionCommands.swift:60`)
    - `PEAK_RANGE = "The peak must be a level from \u{2212}96 to 0 dB."` (`:101`)
  - **The edited region:**
    - `pub struct EditedRegion { pub row: EventRow, pub lane: (u64, u64), pub media: Option<MediaRow> }`.
    - `DocumentModel::edited_region() -> Option<EditedRegion>`: exactly one selected event of the shown sequence that is an audio region. The followed track is looked in first, then the other tracks in order (`M/PaneContent.swift:62-75`).
  - **`pub(crate) struct AudioEditorModel`**: `axis: FrameAxis`, `amplitude: u32` (1), `shown_region: Option<u64>`, `width: f32` (0), `peak_db: f64` (`DEFAULT_PEAK_DB`), `writes: u64`.
  - **Reads on `DocumentModel`:**
    - `audio_axis()`, `audio_amplitude()`, `audio_shown_region()`, `audio_peak_db()` and `audio_editor_writes()`.
    - `audio_start_room() -> u64` (`:74-81`).
    - `audio_box_text(AudioBox) -> String` (`:182-197`).
  - **Writes on `DocumentModel`.** Each changes a field only when the value differs, and adds one to `writes` per real change:
    - `audio_editor_sync(width: f32)` (`:87-100`).
    - `audio_zoom_in()` and `audio_zoom_out()` (by 2 and 0.5 around `width / 2`).
    - `audio_fit()` (`:114-120`).
    - `audio_zoom(factor: f64, around_x: f32)` and `audio_scroll(dx: f32)`.
    - `audio_taller()` and `audio_shorter()`, within 1…16.
    - `audio_editor_pruned()`. A shown region that is no longer `edited_region()` leaves `shown_region` alone until the next sync, as Swift's does. This hook exists for Task 5's drag end.
  - **The commits:**
    - `audio_editor_type(b: AudioBox, text: &str) -> bool` (`:206-293`). It uses Swift's `command(_:_:_:)` rules, including the zero-crossing snap of Start and Length through `audio_snapper(media) -> impl Fn(u64) -> u64` (`M/ZeroCrossing.swift:17-24`):
      - identity when `zero_crossings` is off or the media has no rate;
      - else `zero_crossing(media, frame, round(0.003 × rate))`, keeping the frame on an error.
    - `audio_set_shape(b: AudioBox, shape: FadeShapeRow)` (`:305-322`).
    - `audio_normalize() -> Result<(), String>` (`:327-333`). With no region it is `Err(EMPTY_MESSAGE)`, and nothing is measured. Otherwise it is `normalize_events(selection events, peak_db)`.
    - `pub fn normalize_events(&mut self, events: &[u64], peak_db: f64) -> Result<(), String>` (`M/RegionCommands.swift:96-114`):
      - `NO_SELECTION` for none;
      - `GESTURE_OPEN` while a drag is open;
      - `PEAK_RANGE` outside −96…0;
      - Busy sets the status to the core's message, with no alert;
      - another error is `report`ed.
  - **The setting:** `set_zero_crossings(on: bool)`, stamped by the GPUI view from Settings › Editing before each commit and press (Ruling 4).
  - **The state:** `audio_editor_state() -> AudioEditorStateRow` (`:153-172`). It is read-only (Ruling 7):
    - for a region not yet shown, with a last width above 0, it reports the fit that sync would give, without writing it;
    - `shown` is the current main view's bottom pane being shown on `PaneView::AudioEditor`.
- [ ] **Step 1: Write the failing tests.** Port each test by name, with every assertion of `T/AudioEditorModelTests.swift`:
  - `the_editor_follows_the_selected_region` (`:43-79`)
  - `a_vanished_region_shows_the_message` (`:81-100`): the region goes through `set_events(3, 30, vec![])`, a snapshot with that lane's rev bumped, and `idle`.
  - `an_untouched_return_sends_nothing` (`:106-126`): each box's shown text and its `StripEntry::clean` form commit nothing. `"-0.7"` sends `SetGain { event: 71, gain_db: -0.7 }`.
  - `typed_gain_is_one_undo_step_and_a_refusal_sends_nothing` (`:128-139`)
  - `typed_fades_clamp_to_what_the_other_leaves` (`:141-165`): `"10 s"` gives fade in 36 000 and fade out 12 000. `fade_in: 100` shows "2 ms".
  - `typed_trims_snap_to_zero_crossings` (`:170-196`):
    - With the crossing `frame / 1000 * 1000`, `"0.26"` sends `Trim { front_frames: -12_000, back_frames: 0 }`, and the last crossing call is media 5, radius 144.
    - `"1.26"` in Length sends `back_frames: -12_000`, then `-24_000` with the crossing at 500 000.
    - Off, `"0.26"` sends `-11_520` and no crossing call.
  - `typed_start_and_length_clamp` (`:198-233`): `audio_start_room() == 75_000`. It is 0 with `set_seconds_at_error(Some(Busy))`, and 0 for region 73.
  - `shapes_keep_their_length` (`:235-249`)
  - `normalize_uses_the_typed_peak_and_never_a_dialog` (`:251-267`): `normalizations() == [(vec![71], -1.0)]`. A Busy error "The waveform of tone is still being built; try again in a moment." is the status. The GPUI test in Task 6 checks that no alert is up.
  - `the_zoom_buttons_stay_in_range` (`:269-282`)
  - `crossfade_box_types_ms_and_frames` (`:286-307`), `fade_in_box_refuses_on_a_crossfade` (`:309-315`), `crossfade_box_without_a_crossfade` (`:317-333`) and `crossfade_shape_picker_keeps_the_length` (`:335-348`)
  - `state_row_carries_the_crossfade` (`:350-365`)

  New:
  - `the_state_is_read_only`. After selecting 72 with a last width of 600, `audio_editor_state()` reports `FrameAxis::fit(0, 24_000, 600., 96_000)`. `audio_editor_writes()` and `audio_shown_region()` are unchanged by the call.
  - `sync_writes_only_on_a_change`: three `audio_editor_sync(600.)` calls on the same region add exactly one write (the first).
  - `two_documents_keep_their_own_editor` (Review Focus 2, the second instance). Two `DocumentModel`s are made on two `audio_fake()`s, A selecting 71 and B selecting 72, both synced at 600:
    - `audio_zoom_in()` on A leaves B's axis at its fit.
    - `audio_editor_type(Peak, "-1")` on A leaves B's Peak at −0.3.
    - `audio_editor_type(Gain, "-3")` on A adds no edit to B's fake.
  - `a_media_row_without_a_rate_refuses_the_time_boxes`: with `media: false`, Start, Length and both fades refuse with `NO_MEDIA_HINT`, and Gain still commits.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test audio_editor_model`. Expected: FAIL.
- [ ] **Step 3: Implement.** Every `audio_*` method reads this document's own `audio` and `edited_region()`; none takes a document id. Every write goes through one private `set_axis`, `set_amplitude` or `set_shown` that compares first.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `audio editor: the session seams, the edited region and the model`.

### Task 4: The waveform and envelope reads, off the UI thread

**Files:**
- Create: `crates/vizdaw-app/src/audio_editor/waves.rs`
- Modify:
  - `crates/vizdaw-app/src/document.rs`: a field `audio_waves: AudioWaves`. `overviews_changed`, `media_changed` and a new snapshot feed it, as they feed `waves` (`region_waves.rs:260-280`).
  - `crates/vizdaw-app/src/store/opening.rs`:
    - `want_audio_wave(doc, want: AudioWant) -> bool` beside `want_region_waves` 1011;
    - `ReadFor::AudioWave(DocId)` and `ReadAnswer::AudioWave(AudioWaveReply)`, landed in `land_answer` 1135.
- Test: `crates/vizdaw-app/tests/audio_editor_waves.rs` (new)

**Interfaces:**
- Consumes: Tasks 2–3, and the `region_waves.rs` pattern of generations, `stale_before` and `news_before`.
- Produces (Ruling 2):
  - **The want:** `pub struct AudioWant { pub event: u64, pub media: Option<u64>, pub span: FrameSpan, pub shape: RegionShape }`. `RegionShape` holds `source_offset`, `frames`, `gain_db`, `fade_in`, `fade_out` and `crossfade`.
  - **The look:** `pub struct AudioWaveLook { pub overview: Option<Arc<OverviewRows>>, pub envelope: Option<Arc<Vec<f32>>>, pub needs: bool }`.
    - Only `Ready` or `Coarse` rows are held (`E/AudioEditorCanvas.swift:394-397`).
    - `needs` is false while the held rows match the want or a read for it is in flight.
  - **The request and its reply:** `pub struct AudioWaveRequest` has `fn run(self) -> AudioWaveReply`.
    - It reads `overview(media, from, to, columns)` unless the media is offline or unknown, then `region_envelope(event, from, to, columns)`.
    - Both reads use the span's frames and columns (`T/AudioEditorViewTests.swift:49-54`).
  - **On `DocumentModel`:**
    - `audio_wave(&self, want: &AudioWant) -> AudioWaveLook` reads only.
    - `want_audio_wave(&mut self, want: AudioWant) -> bool` queues a read only when `needs`.
    - `take_audio_wave_read()` and `land_audio_wave(reply) -> bool`. A reply older than the held one, or for another want, is dropped.
  - **The asking rules:**
    - A Pending or Coarse overview, or a failed read, is asked again once after the next `overviews_changed`, never before.
    - A media change drops what is held.
    - A new region shape or span asks again and keeps the old rows drawn meanwhile.
- [ ] **Step 1: Write the failing tests** (`audio_fake()`, region 71, a width of 600):
  - `the_waveform_and_the_envelope_ask_the_same_span`:
    - `want_audio_wave` and the read run give `overview_asks() == [(5, 21_600, 74_400, 600)]` and `envelope_asks() == [(71, 21_600, 74_400, 600)]`.
    - The span is `span(fit(24_000, 48_000, 600, 96_000), 600, 96_000)`, the values of plan 7c Ruling 10's example.
  - `a_held_want_asks_nothing`: a second `want_audio_wave` with the same want queues nothing, and `audio_wave(..).needs` is false.
  - `reads_never_run_on_the_calling_thread`: through `DocumentStore::want_audio_wave`, the fake's recorded thread differs from the test's. Follow `tests/region_waves.rs`'s thread test and use its hold, not a sleep.
  - `an_offline_region_asks_only_its_envelope`: with media 5 offline, `overview_asks()` is empty and `envelope_asks()` has one entry.
  - `pending_rows_are_asked_again_once_after_news`:
    - A `Pending` overview is not held and is not asked again on a second want.
    - After `overviews_changed`, one more ask, then none.
  - `a_reply_for_an_old_span_is_dropped`: two wants (zoomed in between) and the replies landed in reverse order hold the second want's rows.
  - `a_gain_edit_asks_the_envelope_again`: after a snapshot whose region 71 has gain −6, the want with the new shape asks again, and the old rows stay drawn until it lands.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test audio_editor_waves`. Expected: FAIL.
- [ ] **Step 3: Implement** as `region_waves.rs` does. One read at a time per document; the newest want replaces a waiting one.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app --test audio_editor_waves --test region_waves`. Expected: PASS.
- [ ] **Step 5: Commit** `audio editor: the waveform and envelope reads off the UI thread`.

### Task 5: Drags as one undo step, with the serial guard

**Files:**
- Create: `crates/vizdaw-app/src/audio_editor/press.rs`
- Test: `crates/vizdaw-app/tests/audio_editor_press.rs` (new)

**Interfaces:**
- Consumes: Tasks 2–3. Also `begin_gesture(label, lanes) -> bool`, `update_gesture`, `end_gesture`, `cancel_gesture`, `gesture_serial()`, `GESTURE_OPEN` and `audio_snapper`.
- Produces (ports `E/AudioEditorCanvas.swift:33-52,153-241`):
  - **`pub struct AudioPress`**, opaque, held by the view. It keeps, from the press (`:35-47`):
    - the handle
    - the `EditedRegion`
    - `from`
    - the axis
    - the wave rect
    - the media frames
    - the start room (read once, a Start press only)
    - the option key
    - `serial: Option<u64>`, the gesture it opened
  - The dead zone is `arrangement::DEAD_ZONE` (3 points, `arrangement.rs:31`; Swift `ToolMachine.deadZone`). Reuse it.
  - **On `DocumentModel`:**
    - `audio_press(at: Point, wave: Rect, option: bool) -> Option<AudioPress>`: `None` when nothing is hit or no region is edited.
    - `audio_drag(press: &mut AudioPress, to: Point, fine: bool) -> Option<String>` (`:171-195`). Past the dead zone it opens the gesture `begin_gesture(handle.label(), vec![lane])`. A refusal drops the press. It then sends the full target from the row at the press. It answers the readout: `gain_text` for the gain, and `crossfade_readout` for the X.
    - `audio_release(press: AudioPress, to: Point, fine: bool)` (`:198-208`):
      - An opened gesture ends with the target only when `gesture_serial() == press.serial`.
      - An unmoved ⌥-press on the gain band sends `reset_gain`.
    - `audio_cancel(press: AudioPress)` (`:220-226`): cancels the gesture only when it is the press's own.
    - `audio_press_stale(&self, press: &AudioPress) -> bool`: true when `edited_region()` is no longer the press's region (by event id), when the pane no longer shows the Audio Editor, or when the press opened a gesture that is no longer open with its serial.
    - `audio_shape_menu(at: Point, wave: Rect) -> Option<(RegionHandle, Vec<(String, bool, EditCommand)>)>` (`E/RegionDrawing.swift:290-309`):
      - one item per shape, "‹Fade In|Fade Out|Crossfade›: ‹shape›", checked for the current shape;
      - a crossfade adds "Remove Crossfade";
      - a shape command that is `None` (the same shape) still lists, and sends nothing.
- [ ] **Step 1: Write the failing tests.** The wave is `wave_rect((0, 0, 644, 218)) = (44, 18, 600, 200)`, after `audio_editor_sync(600.)` on region 71 (`T/AudioEditorViewTests.swift:13-25`). `centre(h)` is the midpoint of `drawn(...)`'s rect for `h`. Port by name:
  - `a_handle_drag_is_one_gesture` (`:63-74`): press the gain centre, drag 5, 10, 15 and 20 points up, then release. Then:
    - the calls hold exactly one `"begin_edit(Region Gain)"`;
    - the last gesture edit is `SetGain { 71, 5.0 }`;
    - there is one `"end_edit"`;
    - no gesture is open.
  - `a_press_whose_region_goes_ends_its_drag` (`:79-96`): a press with no move, then a selection change, cancels nothing. A press and a 10-point move, then the selection change:
    - `audio_press_stale` is true;
    - `audio_cancel` gives one `"abort_edit"` and no `"end_edit"`;
    - a later `audio_release` sends nothing more.
  - `a_trim_drag_past_the_file_start_clamps` (`:98-108`): the first call is `"begin_edit(Trim Start)"`, and the last gesture edit is `Trim { 71, -24_000, 0 }`.
  - `a_trim_drag_snaps_to_a_zero_crossing` (`:112-125`): with the crossing at 30 000, a 10-point move gives `Trim { 71, 6_000, 0 }`, with the last crossing call on media 5.
  - `escape_cancels_the_drag` (`:127-147`): a fade-in drag of 40 points, then `audio_cancel`. One `"abort_edit"`, no `"end_edit"`, and the fade in is as it was.

  New:
  - `a_late_release_never_ends_another_gesture` (Review Focus 1, the serial guard):
    - An audio drag is open. A `cancel_gesture()` from elsewhere is followed by `begin_gesture("Draw Controllers", …)`.
    - `audio_release` then sends no `"end_edit"`, and the other gesture stays open.
    - `audio_cancel` on the same stale press sends no `"abort_edit"`.
  - `a_drag_targets_the_row_at_its_press` (Review Focus 2): after the press, a snapshot gives region 71 gain −6. A 20-point move still sends `SetGain { 71, 5.0 }` (from 0 dB at the press).
  - `option_click_resets_the_gain`: on a −3 dB region, an unmoved ⌥-press and release on the band sends `SetGain { 71, 0.0 }`. Without ⌥ it sends nothing.
  - `the_drag_readouts_name_the_value`: a gain drag answers "+5.0 dB". A crossfade drag on `overlap: Some(30_000)` answers whole ms ("625 ms"-style; assert the `crossfade_readout` value).
  - `the_shape_menu_lists_four_shapes_and_remove_crossfade`: in region 71's fade-in area with `fade_in: 12_000`, the menu has the four "Fade In: …" items with "Fade In: Linear" checked. On a crossfade it has the four "Crossfade: …" items and "Remove Crossfade".
  - `a_press_while_a_gesture_is_open_opens_nothing`: with another gesture open, a drag past the dead zone drops the press and leaves the status "Finish the drag first." untouched by any edit.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test audio_editor_press`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `audio editor: drags as one undo step, with the serial guard`.

### Task 6: ⌘5, the Editors menu, the pane and its bar, and `state.get audio_editor`

**Files:**
- Create: `crates/vizdaw-gpui/src/audio_editor/mod.rs` (the view, the pane, the bar and the empty state).
- Modify:
  - `crates/vizdaw-app/src/commands.rs`: `VIEW_COMMANDS` 64 gains `"editors.audio_editor"`.
  - `crates/vizdaw-app/src/view.rs`: `run` 57 handles it as `choose(Bottom, PaneView::AudioEditor, None, Some(true), None, None, doc)`, and `is_on` is false for it (`M/ViewCommands.swift:52-65`).
  - `crates/vizdaw-gpui/src/menus.rs`: the Editors menu at 712 gains `cmd("editors.audio_editor")` after `editors.drum_grid` (`S/AppCommands.swift:203-205`). The comment at 707-709 no longer says it comes later.
  - `crates/vizdaw-gpui/src/shell.rs`:
    - `DocumentWindow` gains `pub(crate) audio_editor: AudioEditorView` beside `drum_grid` 144;
    - the bottom pane's `other` branch at 2062 renders it for `PaneView::AudioEditor`, in both main views.
  - `crates/vizdaw-gpui/src/panes.rs`: `note` 781 no longer covers `AudioEditor`.
  - `crates/vizdaw-gpui/src/controls/number_box.rs`:
    - `Entry` gains `Audio { which: AudioBox }`;
    - `NumberBinding::audio(mixer, d: &DocumentModel, which)` labels the box `which.label()` and shows `audio_box_text(which)`;
    - `end` 270 commits through `d.audio_editor_type(which, &text)`, after `d.set_zero_crossings(..)` from the app's Settings › Editing (Ruling 6).
  - `crates/vizdaw-gpui/src/control.rs`: a `StateTarget::AudioEditor` arm before the `not_yet` arm 567. It answers `result_json(&ControlResult::AudioEditor { doc, editor: d.audio_editor_state() })`.
  - `crates/vizdaw-gpui/src/lib.rs`.
- Test:
  - `crates/vizdaw-gpui/tests/audio_editor.rs` (new), set up as `tests/drum_grid.rs:37-60` with `audio_fake()` and a 360-point bottom pane.
  - Update `tests/panes.rs:520-573`, `tests/menus.rs` (the Editors menu), `tests/control.rs:323` and `tests/control_files.rs:1177`, which asserted `not_yet`. Change no other assertion.
  - Add the view test to `crates/vizdaw-app/tests/view_commands.rs`.

**Interfaces:**
- Consumes: Tasks 1, 3 and 4.
- Produces (ports `S/AudioEditorPane.swift`):
  - **`pub struct AudioEditorView`** (plain, owned by `DocumentWindow`): `focus: FocusHandle`, `layout: Rc<Cell<Bounds<Pixels>>>`, `press: Option<AudioPress>`, `readout: Option<(String, Point)>`, `menu: Option<FadeMenu>`, `mounted: bool`, `detach_pending: bool`, `boxes: HashMap<AudioBox, Entity<NumberBox>>`, and `shapes_open: Option<AudioBox>`.
  - **The pane** is a `group` "Audio Editor Pane" (`:28-30`). With no region it holds the `text` "Audio Editor" and the `text` `EMPTY_MESSAGE` (`:19-21`). With a region it holds the bar, a divider and the canvas (Task 7).
  - **The bar**, in order (`:107-155`). The visible titles ("Gain", "Fade In" …) are drawn but not tree items, as `.accessibilityHidden` made them (`:60`).
    - the Gain box;
    - the Fade In box with the `button` picker "Fade In Shape", or for a crossfaded region the Crossfade box with "Crossfade Shape";
    - the Fade Out box with "Fade Out Shape";
    - the Start and Length boxes;
    - the Peak box and the `button` "Normalize", with help "Normalize the region's gain to the peak";
    - the `button`s "Zoom Out" and "Zoom In", the `button` "Fit Region" (help "Fit the region to the pane"), and the `button`s "Shorter Waveform" and "Taller Waveform".
  - **The bar's layout.** The row wraps with `flex_wrap` (Ruling 9). A shape picker's menu lists `FADE_SHAPES` and calls `audio_set_shape`.
  - **Refusals.** A refused Normalize puts its message in the status line, with no alert.
- [ ] **Step 1: Write the failing tests:**
  - App, `editors_audio_editor_shows_the_bottom_pane_on_it` (`M/ViewCommands.swift:52-65`):
    - With the bottom pane hidden on the Piano Roll, `run("editors.audio_editor")` makes `views.arrange.bottom` `{ view: AudioEditor, shown: true }`.
    - In Mix it sets Mix's bottom pane.
    - It is `enabled` with a document, and never `is_on`.
  - GPUI:
    - `command_5_shows_the_audio_editor` (README 217): `secondary-5` shows the `group` "Audio Editor Pane" in the bottom pane, and the picker reads "Audio Editor".
    - `the_empty_state_says_what_to_select`: with nothing selected, then with 71 and 72, then a note, the pane's `text` is "Select one audio region to edit it." and no box exists.
    - `the_bar_lists_its_controls`: with 71 selected, the pane holds, in tree order:
      - the `NumberBox` labels "Region Gain", "Fade In Length", "Fade Out Length", "Region Start", "Region Length" and "Normalize Peak";
      - the `button`s "Fade In Shape", "Fade Out Shape", "Normalize", "Zoom Out", "Zoom In", "Fit Region", "Shorter Waveform" and "Taller Waveform";
      - no label containing the word "Pan" (plan 7c Ruling 11).

      With `overlap: Some(30_000)`, "Crossfade Length" and "Crossfade Shape" replace the fade-in pair.
    - `typing_the_gain_commits_one_edit` (README 219): click "Region Gain", type `-4.2` and Return. The fake's edits end with `SetGain { 71, -4.2 }`. Type `abc` and Return: no new edit, and the status is `GAIN_HINT`.
    - `a_shape_picked_keeps_the_length` (README 220): "Fade Out Shape" › "S-Curve" sends `SetFades` with fade out 12 000 S-Curve.
    - `normalize_from_the_bar_never_opens_a_dialog` (README 222): type `-1` in "Normalize Peak", then click "Normalize". `normalizations() == [(vec![71], -1.0)]` and no alert is up. With a Busy error, the status line says the message.
    - `the_zoom_buttons_move_the_axis` (README 218): "Zoom In" halves `audio_axis().frames_per_point`, "Fit Region" restores the fit, and "Taller Waveform" makes the amplitude 2.
    - `the_mix_view_lists_the_audio_editor_too` (README 224): in Mix the picker lists "Audio Editor", and choosing it shows the same region.
  - Control, `state_get_audio_editor_answers` (plan 7c Ruling 10). On the demo with `audio_fake()` and 71 selected, after `secondary-5` and a draw, `state.get audio_editor` has:
    - `shown: true` and `region.event == 71`;
    - `boxes.gain == "0.0 dB"`, `boxes.start == "0:00.500"` and `boxes.length == "0:01.000"`;
    - `frames_per_point == 88.0` and `origin_frame == 21_600.0`.

    With nothing selected, `region` is null, `message` is `EMPTY_MESSAGE` and `boxes` is `{}`. `state.get audio-editor` is `invalid_params`.
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test audio_editor --test panes --test menus --test control --test control_files` and `cargo test -p vizdaw-app --test view_commands`. Expected: FAIL.
- [ ] **Step 3: Implement.** The view reads its window's own document (`self.doc`) only. Until Task 7 the canvas area is an empty `group` "Audio Editor".
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui` and `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `audio editor: ⌘5, the pane and its bar, and state.get audio_editor`.

### Task 7: The canvas: drawing, handles, drags, the shape menu and the tree

**Files:**
- Create: `crates/vizdaw-gpui/src/audio_editor/canvas.rs`
- Modify:
  - `crates/vizdaw-gpui/src/audio_editor/mod.rs`
  - `crates/vizdaw-gpui/src/shell.rs`:
    - the activation observer 349-382: `this.audio_deactivated(cx)` beside `drum_deactivated`;
    - `on_release` 412-470: `audio_closing` for `WindowKind::Document` only;
    - the bottom-pane render: a view switch sets `detach_pending`, as the drum grid does.
  - `crates/vizdaw-gpui/src/app_state.rs`: `close_document` 446 drops the document window's audio press first.
- Test: `crates/vizdaw-gpui/tests/audio_editor.rs`; `crates/vizdaw-gpui/tests/theme_editors.rs`.

**Interfaces:**
- Consumes: Tasks 2–6, `region_drawing::{waveform_bars, hatch_lines, offline_pill_rect, OFFLINE}`, `arrangement::colors::region_fill` and the track's strip colour (as the arrangement tints a region), `WheelScroll::{points, zoom_factor}` (`arrangement.rs:539-560`), GPUI `on_pinch`, and the Drum Grid's row-menu pattern (`drum_grid/headers.rs`).
- Produces (ports `E/AudioEditorCanvas.swift`):
  - **The canvas** is a `group` "Audio Editor". Its children are one item per `handles(...)` rect, labelled by `a11y_label()`, in hit order, with their frames (`:535-549`). With no region it has none.
  - **Painting**, in order (`:274-301`):
    1. the canvas, the ruler and the gutter, with their separators;
    2. beyond the file;
    3. the ruler (labels at least 80 points apart, `:323`);
    4. the scale;
    5. the file's waveform outside the region, dimmed;
    6. offline hatching;
    7. the region's fill;
    8. the shaped waveform;
    9. the envelope line (1.5 wide);
    10. the clip marks;
    11. the crossfade's X;
    12. the outline;
    13. the "Offline" pill;
    14. the handles (the pressed one in `graph.handle_selected`, with alphas 0.18/0.45, 0.6/1 and 0.25/0.6 as `:490-513`);
    15. the readout.

    Painting reads `audio_wave(&want)` and nothing else of the session.
  - **The frame's work:**
    - Prepaint compares the canvas's wave width with `audio_editor_sync`'s last width, and the shown region with `edited_region()`. Only on a difference does it `cx.defer` one `audio_editor_sync(width)`.
    - Only when `audio_wave(..).needs` does it `cx.defer` one `store.want_audio_wave`.
    - Neither defers when nothing changed.
  - **Pointer:**
    - A left press calls `audio_press`, after `set_zero_crossings`, and takes the canvas's focus.
    - A move with the button down calls `audio_drag`; ⇧ is fine.
    - The release calls `audio_release`; ⌥ resets the gain.
    - A press while a press is held cancels the old one first (10d Outcome 4).
  - **Keys and the wheel:**
    - Escape with a press or an open gesture calls `audio_cancel`. Without one it propagates (`:141-151`).
    - The wheel: with ⌘, `audio_zoom(zoom_factor(dy), x − wave.x)`; else `audio_scroll(−(the larger of dx and dy))` (`:245-256`).
    - A pinch zooms by `1 + delta` around the pointer (`:258-260`).
  - **The shape menu.** A secondary click in a fade's area opens `audio_shape_menu` at the pointer. An item sends its command through `edit`.
  - **Ending a press without an undo step:**
    - `audio_deactivated(cx)`: the press, if this view holds one, is cancelled. A view without a press does nothing. An editor window or the Mixer window holds none (Ruling 1).
    - `audio_closing(view, d)`.
    - Each frame, while it holds a press, the view checks `audio_press_stale`. When the press is stale, a deferred `audio_cancel` runs. That covers prune and the view switches.
- [ ] **Step 1: Write the failing GPUI tests**, with region 71 selected and the pane on the Audio Editor:
  - `the_canvas_exposes_its_handles` (`T/AudioEditorViewTests.swift:38-61`):
    - The `group` "Audio Editor" holds "Fade In Handle", "Fade Out Handle", "Start Handle", "End Handle" and "Gain Handle", in that order, each inside the canvas's bounds.
    - Selecting 72 refits (`audio_shown_region() == Some(72)`) with no other call.
    - Selecting nothing empties it.
  - `a_gain_drag_is_one_undo_step` (README 219): `simulate_mouse_down` on the "Gain Handle" centre, two moves to 20 points up, then up. Exactly one `"begin_edit(Region Gain)"` and one `"end_edit"`, and the last gesture edit is `SetGain { 71, 5.0 }`.
  - `escape_cancels_the_drag` (README 219): a fade-in drag, then `escape`, gives one `"abort_edit"`. The release after it sends nothing.
  - `a_drag_ends_when_the_window_loses_focus` (Review Focus 1): mid-drag, `deactivate_window` and `run_until_parked` make the last call `"abort_edit"`, and the release sends nothing.
  - `switching_the_pane_away_mid_drag_leaves_no_undo_step`: mid-drag, `secondary-1` (the Piano Roll), then the release. The last session call of the drag is `"abort_edit"`, and there is no `"end_edit"`. Do the same with `ui.view_mix` run as a command, and with `ui.toggle_bottom`.
  - `a_selection_change_mid_drag_ends_it`: mid-drag, `set_selection` to region 72, then `run_until_parked`: `"abort_edit"`.
  - `closing_the_window_mid_drag_leaves_no_undo_step`: mid-drag, `CloseWindow`: `"abort_edit"` and no gesture open.
  - `an_editor_window_losing_focus_keeps_the_pane_drag` (Review Focus 2, the second instance; 10e): a Piano Roll editor window is open (`secondary-alt-1`). A pane drag begun in the document window is still open after `deactivate_window` on the editor window. The pane's release ends it with `"end_edit"`.
  - `the_second_window_shows_its_own_region` (the second instance): a second demo window with nothing selected shows the empty message while the first shows region 71. "Zoom In" in the first leaves the second's `audio_axis()` at its default.
  - `a_steady_pane_writes_and_asks_nothing` (Review Focus 4; no per-frame writes):
    - After `run_until_parked`, record `audio_editor_writes()`, `overview_asks().len()` and `calls().len()`.
    - Three `cx.refresh()` plus `run_until_parked` rounds change none of them.
  - `the_shape_menu_sets_a_shape` (README 220): a secondary click inside a 12 000-frame fade in opens a menu with "Fade In: Linear" checked. "Fade In: S-Curve" sends `SetFades` with fade in 12 000 S-Curve.
  - `command_scroll_zooms_and_a_plain_wheel_scrolls` (README 218): ⌘-wheel up zooms in around the pointer (the frame under it stays within one frame per point), and a plain wheel moves `origin_frame` only.
  - `an_offline_region_is_hatched_and_keeps_its_handles` (README 222): with media 5 offline, the canvas still lists the five handles, and the region's `Offline` pill element exists.
  - In `theme_editors.rs`, `the_audio_editor_takes_the_theme` (`ET/ThemeScanTests.swift:299-310`, README 224): for each of the six themes, the canvas's painted wave, scale-line and handle colours are that theme's `graph.line`, `graph.grid` and `graph.handle` (read through the test seam the other editors' theme tests use).
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test audio_editor --test theme_editors`. Expected: FAIL.
- [ ] **Step 3: Implement.** Paint as `drum_grid/canvas.rs` does: geometry from Task 2, with no session read in paint.
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui`. Expected: PASS, with `no_source_file_keeps_a_colour_literal` green.
- [ ] **Step 5: Commit** `audio editor: the canvas, its handles, drags and shape menu`.

### Task 8: The e2e

**Files:**
- Modify: `crates/vizctl/tests/e2e_gpui.rs`. Reuse these helpers:
  - `temp_home` 134, `wait_in_tree` 169, `wait_for_state` 190, `wait_for_node` 494 and `wait_for_undo` 919
  - `layout_pane` 1219, `audio_file` 2321, `focus_number_box` 5255 and `find_role_value` 6119
  - the import as `gpui_audio_import_plays_and_reports_media` 2407 runs it
- Test: the same file.

**Interfaces:**
- Consumes: Tasks 6–7.
- Produces:
  - `fn in_audio_editor(app: &mut App, window: &Value, label: &str) -> Value`. It polls `ui.tree` until a node labelled `label` exists inside the "Audio Editor Pane" group, up to `WAIT_MS`, as Swift's `in_editor` does (`e2e.rs:2702-2719`). It never searches the menu bar or the arrangement.
  - `fn one_undo_step(...)`, ported from the Swift e2e (`e2e.rs:2685`); `e2e_gpui.rs` has none.
- [ ] **Step 1: Write the e2e test** `gpui_edits_a_region_in_the_audio_editor`. It is `edits_a_region_in_the_audio_editor` (`e2e.rs:2727-2985`) step for step, except step 7 (Ruling 5). It is `#[ignore = "needs a window server and VIZDAW_E2E_APP"]`, with a temp home.
  1. **Import.** Create the demo. Import `tone.caf` (`audio_file`, 96 000 frames at 48 kHz, 0.25 stereo) at the selected sequence, tick 0. Click its region element ("Region tone on …"). The selection has one event.
  2. **Hostile calls.** These change nothing and open no dialog:
     - `state.get audio-editor`: `invalid_params`;
     - `ui.pane left audio_editor`: `invalid_params` "audio_editor is not on the left pane's list in the arrange view.";
     - `ui.pane bottom audio`: `invalid_params`.

     The layout is unchanged, and there is no alert.
  3. **⌘5.** `command.run editors.audio_editor`. The arrange bottom pane is `audio_editor` and shown. `state.get audio_editor` has `shown` and the event, with boxes gain "0.0 dB", start "0:00.000" and length "0:02.000". There is no `Pan` word under "Audio Editor Pane".
  4. **The gain.** Type `-4.2\n` into "Region Gain" (`focus_number_box`, then `ui.key` text): `gain_db ≈ −4.2`, then `wait_for_undo("Set Region Gain")`. `abc\n` sets the status to `GAIN_HINT` and leaves the gain.
  5. **The fade in.** `250\n` in "Fade In Length" gives `fade_in.frames == 12_000` as one undo step "Set Region Fades".
  6. **The length, then the start.** `1.5\n` in "Region Length" gives `length == 72_000`, "Trim Region". `0.5\n` in "Region Start" gives `source_offset == 24_000` and `length == 48_000` as one undo step.
  7. **Skipped.** Swift's gain drag needs `ui.drag` (Ruling 5). `a_gain_drag_is_one_undo_step` (Task 7) and M31 cover it. The later steps compare against the typed −4.2 dB where Swift compared against the dragged gain.
  8. **Normalize.**
     - `-1\n` in "Normalize Peak", then click "Normalize": gain ≈ +11.04 within 0.05, `wait_for_undo("Normalize")`. `edit.undo` brings back −4.2.
     - `-13\n` and Normalize give ≈ −0.96. A bare `\n` in "Region Gain" sends nothing. Undo.
     - Normalize may answer Busy while the overview builds. Wait on the state with the deadline, re-clicking Normalize only when the status says it is still being built, as Swift's step 8 implies (README 222).
  9. **Zoom In.** It halves `frames_per_point` within 1.
  10. **Save and reopen.** Save As `edited.vizdaw`, close and reopen. Click the region:
      - gain −4.2;
      - fade in 12 000, offset 24 000 and length 48 000;
      - the arrange bottom pane's view `audio_editor`.
- [ ] **Step 2: Run** the e2e on the Mac (the Global Constraints command, under the 2400-second alarm). Expected: PASS. When a step fails for an app reason, fix the app with a test that fails first, not the e2e.
- [ ] **Step 3: Commit** `e2e: the Audio Editor edits a region and keeps it`.

### Task 9: The checklist, manual checks and backlog

**Files:**
- Modify:
  - `docs/superpowers/specs/2026-11-22-parity-checklist.md`
  - `docs/testing/manual-checks.md`
  - `docs/feature-backlog.md`

- [ ] **Step 1: Checklist** (Mac cells only; the Linux cells are the controller's post-CI tick):
  - Row 76, `editors.audio_editor`: "S10f (`gpui_edits_a_region_in_the_audio_editor`)".
  - README heading "Audio editor (plan 7c)" (:522): "S10f (bar, canvas, handles, typed boxes, Normalize, zoom, ⌘5, `state.get audio_editor`; on screen: M31)".
  - README heading "Crossfades (plan 6c)" (:530): "S10f (the Audio Editor's Crossfade box, shape and X handle; the Region menu's Crossfade and Remove Crossfade: later Region slice)".
  - e2e row `edits_a_region_in_the_audio_editor` (:561): "S10f (`gpui_edits_a_region_in_the_audio_editor`; the gain drag step needs `ui.drag`: GPUI test and M31)".
  - Leave the nine Region rows (:116-124), "Audio playback (plan 5a)" and "Regions in the editors (plan 5b)" blank.
- [ ] **Step 2: Manual checks.** The next free numbers are M31 and L37.
  - **M31 (Mac)**, README 217–222, 224, the audio-editor halves of 228 and 232, and 277, in the GPUI app:
    - Import a stereo file, click its region and press ⌘5. Check the waveform per channel, the dimmed outside, the ruler, and the scale at two pane heights.
    - Zoom In and Zoom Out, Fit Region, ⌘-scroll, pinch and a sideways scroll, then Taller and Shorter Waveform.
    - Drag the gain band (readout, ⇧ fine, Esc, ⌥-click), the fade corners (each shape, and the right-click menu), and the trim edges past the file and the sequence start. Do this with "Snap audio edits to zero crossings" on and off.
    - Type each box: values, refusals, and Esc or a click away.
    - Normalize at −1 and at `+3`. Normalize with the file moved away (offline).
    - The Crossfade box and its picker on a crossfaded region.
    - Undo and Redo, and play while dragging.
    - Save, close and reopen.
    - The Mix view's bottom pane.
    - Each of the six themes.
    - A 44.1 kHz file in a 48 kHz project: the fade in ms is the file rate's.
  - **L37 (Linux, XWayland)**:
    - Ctrl+5 shows the editor.
    - The bar wraps at a narrow window.
    - The wheel scrolls, and Ctrl+wheel zooms. Note whether ⌘-wheel's Linux key is the one the codebase maps.
    - The right-click shape menu opens at the pointer.
    - A drag ends with no undo step when the window loses focus to another app.
    - Typing in a box with the in-window menu bar's "Edit" and "View" menus closed does not open them.
- [ ] **Step 3: Backlog:**
  - Update the four plan 7c rows (103-106): each is still open, and "Audio editor in a window of its own" now names the GPUI `DocumentWindow` slot pattern of 10e as the route.
  - New row "GPUI `ui.drag`": the channel parses it (`core-control/src/request.rs:281`), but the GPUI app answers `not_yet`. Swift's audio editor e2e step 7, and 10d's drags, wait on it.
  - New row "Normalize and the trim snap off the UI thread" (Ruling 3).
  - New row "The Region menu" (the nine checklist rows). It names `audio_editor::handles` and `normalize_events` as the shared parts, and the Normalize… panel (`RegionCommands` Ruling 18).
  - Add a "GPUI slice 10f: review leftovers" row for the minors found in review.
- [ ] **Step 4: Commit** `docs: slice 10f checklist, manual checks and backlog`.

## Rulings made while planning

1. **The Audio Editor's state is per document (`DocumentModel.audio`), and its press is per view (`AudioEditorView.press`).**
   - Swift kept the model per document (`M/DocumentModel.swift:376-382`) and the press in the canvas (`E/AudioEditorCanvas.swift:49`).
   - `state.get audio_editor` reads the axis without a view, so the axis must live in the app.
   - A press in the view means that only the window that drew it can end it. A 10e editor window, or the Mixer window, losing focus holds no audio press and ends nothing. That closes the pane leak 10e hit three times.
   - Cost if wrong: an Audio Editor in an editor window (backlog) would need the axis per slot, as 10e did for the other editors.
2. **The overview and the envelope are read off the UI thread, through the store, and render draws only what it holds.**
   - Swift read both in `draw` (`:394-399`). The GPUI app's rule since 8c is that nothing reads on the UI thread or in render (`region_waves.rs:1-20`).
   - One request reads both over one span, as Swift's test requires (`T/AudioEditorViewTests.swift:49-54`).
   - Cost if wrong: a first frame without a waveform, which shows Pending as the arrangement does.
3. **Normalize and the zero-crossing snap call the session on the UI thread, as Swift did.**
   - They run on a click, a Return or a drag move, never in render.
   - The snap reads at most ±3 ms through the core's cached reader (backlog row 276).
   - Normalize measures the region's span (`normalize_regions`, "No file is read under the session lock"), and answers Busy while the overview builds.
   - Moving them off the thread would need an edit that lands later, and a way to refuse other edits meanwhile.
   - Cost if wrong: a pause on a very long region's Normalize, or a stutter on a slow disk during a trim drag (backlog row).
4. **The zero-crossing preference is stamped onto the document (`set_zero_crossings`) before each press and commit.**
   - Swift read a static (`M/ZeroCrossing.swift:13`). The GPUI app keeps preferences on `AppState`, and stamps the nudge settings the same way (`shell.rs:820`, `control.rs:694`).
   - Cost if wrong: a stale value between a Settings change and the next press; there is none, because each press stamps it.
5. **`ui.drag` is not added to the GPUI channel in this slice.**
   - The e2e drops Swift's step 7, the 20-point gain drag. Task 7's GPUI test drives the same drag through `simulate_mouse_*`, and M31 covers it by hand.
   - Adding `ui.drag` touches every editor's pointer path and deserves its own review. 10d deferred it for the same reason.
   - Cost if wrong: one e2e step, which `gpui_edits_a_region_in_the_audio_editor` can gain when `ui.drag` lands.
6. **The bar's boxes are the existing `NumberBox`, with a new `Entry::Audio { which }` that commits through `audio_editor_type`.**
   - The mixer's box already has Swift's commit, Escape, focus loss and refused-edge rules, and the text-editing owner that holds the bare keys (README 228).
   - Its `MixerRef` reaches the document. The mixer it makes on demand exists anyway for the region's track colour.
   - Cost if wrong: a later refactor of `NumberBinding` to a document reference.
7. **`state.get audio_editor` is read-only.**
   - Swift's `stateRow()` called `sync(width:)` first (`:153-154`), so a read could fit a newly selected region.
   - Here it reports the fit that sync would give, from the last width, without writing. That keeps render-time and channel reads free of writes (the 10e Outcome 6 rule), and gives the same answer.
   - Cost if wrong: none found. The next frame's sync writes the same axis.
8. **No Region menu row is taken. Each is left for a Region slice.**
   - Swift's Audio Editor sent its own edits and never ran a `region.*` command (Out of scope).
   - The editor needs two shared parts, and this slice writes them for reuse: the handle math (`audio_editor::handles`, the arrangement's `RegionHandles`) and `DocumentModel::normalize_events` (`RegionCommands.normalize(peakDb:_:)`).
   - `region.normalize` would also need its Normalize… panel, and `region.set_fade_shape` needs `selectedRegion`'s rules. Both are Region menu work.
   - Cost if wrong: a later slice ticks rows this slice could have ticked. Nothing is built twice.
9. **The bar wraps (`flex_wrap`) instead of Swift's two-layout `ViewThatFits`** (`S/AudioEditorPane.swift:157-186`).
   - GPUI has no fitting container. A wrap keeps every control reachable at any width.
   - Cost if wrong: at a narrow width the controls break onto the second row at a different point than Swift's. The controls and their tree order are the same.
10. **The editor is in the Mix view's bottom list as well, and ⌘5 acts on the current main view** (plan 7c Rulings 1 and 13.3, `M/ViewCommands.swift:57-65`). This is already the case in `layout.rs:186-187`. Cost if wrong: none; it is Swift's.

## Controller decisions

- Ruling 3: Normalize and the trim snap stay on the UI thread, as in Swift. The alternative is background edits with a "busy" lock. Confirm, or ask for the background path now.
- Ruling 5: the e2e skips the gain drag until `ui.drag` exists. Confirm, or schedule `ui.drag` before this slice.
- Ruling 8: no Region menu row is ticked. Confirm that the Region menu is its own slice.

## Outcome (2026-11-29)

Nine tasks, 13 commits (d3e4ce21..571acf77), each task reviewed; final whole-branch review: ready to merge, no Critical or Important findings. Controller rulings:

1. Ruling 3 confirmed: Normalize and the zero-crossing snap run on the UI thread, as Swift; moving them off it is backlogged. Ruling 5 confirmed: the e2e skips the gain drag (no `ui.drag`). Ruling 8 confirmed: the nine Region menu rows are a later Region slice.
2. A typed edit made while the region is still being read refuses with "The region is still being read; try again in a moment." and keeps the typed text.
3. A lost waveform read waits for news before asking again (a task review graded the re-ask minor; promoted, as a possible notify loop).
4. The canvas shape menu builds its edit at the pick from the region's current lengths (a task review found it resent the lengths from when the menu opened, overwriting an undo or typed change); Remove Crossfade is sent only while the row still has one.
5. A box being typed in ends without a commit when the shown region changes, so text typed for one region never lands on another (deferred minor, promoted before merge as a wrong overwrite).
6. Escape and every other drag exit cancel only the editor's own drag; a new press ends a drag whose release was lost (Swift left it open).
7. The controller's stall watchdogs had never measured test run time (macOS `ps` has no `etimes`); fixed mid-slice. Agents' own process-group timeouts covered the gap.

