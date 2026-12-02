# 27.1.0 Slice 10p: The Piano Roll's Expression Pane Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The GPUI Piano Roll gets Swift's Expression pane (README 45, and the pane halves of README 48 and 49).
- **The pane** sits under the audio region strip, 96 points high, on the roll's own time axis (`E/Expression.swift:7`, `E/PianoRollContainer.swift:44-48`):
  - its 64-point side column shows the kind's short title and " ▾" ("Bend ▾", `E/ExpressionPaneView.swift:80-82`);
  - the time area shows the edit track's notes: each note's span lightly shaded in its track's colour, and its values of the chosen kind as a stepped line (`:83-115`);
  - Per-Note Pitch Bend also gets a centre line (`:86-89`).
- **The kinds** are Swift's eleven MIDI 2.0 per-note controllers: Per-Note Pitch Bend, Registered 1, 2, 3, 7, 10, 74, and Assignable 1–4 (`M/PianoRollSettings.swift:5-45`). A press in the side column opens the kind menu, with the current kind checked (`E/ExpressionPaneView.swift:186-189, 200-209`).
- **Drawing and erasing.**
  - Any tool but the Eraser draws: a stroke writes one `SetPerNote` over its time range to the selected notes it crosses, or else to every edit-track note it crosses. It is one "Draw Expression" step.
  - The Eraser removes the values in that range, as one "Erase Expression" step.
  - A tap is one step named like a stroke. Escape, or the roll leaving the pane, cancels the stroke (`E/ExpressionPaneView.swift:117-198`, `E/Expression.swift:11-73`).
- **Saved.**
  - The bar's "Expression" toggle hides and shows the pane, saved as `pianoRoll.showExpression` (`S/PianoRollPane.swift:71`).
  - The chosen kind is saved as `pianoRoll.expression` in Swift's JSON (`M/PianoRollSettings.swift:54-56`).
  - The values themselves are the notes' per-note data, which the project already saves.

**Architecture:**
- **Swift's split is kept,** as in 10o.
  - `ExpressionKind` (`M/PianoRollSettings.swift:5-45`) and the pure `ExpressionGeometry` and `ValueAxis` (`E/Expression.swift`, `E/PitchAxis.swift:78-101`) go to `vizdaw-app/src/piano_roll/expression.rs` (new).
  - The stroke half of `ExpressionPaneView` (`:117-179`) also goes there, as `ExpressionStroke` with `DocumentModel::expression_*_in` methods. This mirrors 10o's `StripPointer`: the GPUI canvas only feeds it points, so Swift's view tests port as model tests.
- **The Strip Chart's model does not fit (Ruling 1).**
  - The Strip Chart edits channel events (velocity, CC, bend, aftertouch, tempo) with `Line` commands over `StripLane` rows and `StripScale` (`strip_chart/lane.rs`, `line.rs`, `scale.rs`).
  - The Expression pane edits the per-note values stored on each note (`EventRow::per_note`), through `EventEdit::SetPerNote`. It has its own names: Registered 3 is "Pitch 7.25", where CC 3 has no name in the Strip Chart.
  - What is reused: `arrangement::{TimeAxis, Point, DEAD_ZONE}`, `GestureOrigin::Expression` (`select_modify/exact.rs:25`, which already opens no panel), the roll's colours (`roll_color_index`, `colors::swatch`), and 10o's canvas and pointer wiring.
- **App (`vizdaw-app`).**
  - `piano_roll/expression.rs` (new) and `piano_roll/mod.rs` (its `pub use`).
  - `piano_roll/settings.rs`: `expression_kind()`, and the doc comment. `expression` stays the raw JSON it is today, so every layout test stays as it is (Ruling 2).
- **GPUI (`vizdaw-gpui`).**
  - `expression_pane.rs` (new): the pane's state, its painting, its tree records, its pointer wiring and its kind menu.
  - `piano_roll.rs`:
    - `RollState` gains the pane, and `render` stacks it under the strip.
    - The bar gains the "Expression" toggle after "Audio".
    - `RollMenu` gains `Expression`.
    - Escape, detach, hide and close also drop a stroke.
  - `region_strip.rs`: the strip yields its height before the pane does (Ruling 3). This is a one-line style change.
  - `lib.rs` (shared): `pub mod expression_pane;`.
- **The core is not changed.** Every call exists:
  - `EditCommand::Event { edit: EventEdit::SetPerNote { events, kind, from, to, points } }` (`core-ffi/src/edit.rs:251-262`, applied at `:1022`);
  - `PerNoteKindRow`, `PerNotePoint` and `PerNoteValueRow` (`core-ffi/src/events.rs:214-251`);
  - `EventRow::per_note` (`:283`).
- **No new control ids (Ruling 7).** Swift had none for the pane (`M/ControlCommands.swift` names only `editors.piano_roll` and `editors.piano_roll_window` for the roll). The e2e reaches the pane by `ui.click` at a point, as 10o's e2e reaches the strip.

**Tech Stack:** Rust 2024; GPUI at the slice 1 pin. Also `core-ffi`, `core-control` and `vizctl`. No new dependency.

**Spec:** the parity audit `/Users/lattawb/workspace/vizdaw-next/.superpowers/parity-audit-2026-12-01.md`. It is git-ignored, so read it by that absolute path. This slice implements its NEW row "Piano roll Expression pane (kinds, draw, erase, toggle, saved)", rated large (the row "Piano roll (plan 4b)", step 45: "the Expression pane and toggle (Bend, Registered 74, draw, erase)"). The owner confirmed it is in 27.1.
- Parity rows in `docs/superpowers/specs/2026-11-22-parity-checklist.md`: the README heading "Piano roll (plan 4b)" (:503), whose cell says "45, the Expression pane: later".
- Earlier rulings that hold:
  - slice 5 plan D4, which declared the pane out of scope;
  - slice 10o's Rulings 5 (layout under the notes; the notes keep 80 points) and 7 (the press model lives in the app crate; a cancel aborts only its own gesture);
  - slice 10e Outcome 5 (no pane leaks) and Outcome 6 (no per-frame writes, no per-frame session reads).
- Swift sources, all at tag `swift-parity-baseline`. Read them with `git show "swift-parity-baseline:<path>"`, quoted (zsh reads `:a` as a history modifier).
  - `S/` = `app/Sources/VizDAW/`, `M/` = `app/Sources/VizDAWAppModel/`, `E/` = `app/Sources/VizDAWEditors/`, `T/` = `app/Tests/VizDAWAppModelTests/`, `TE/` = `app/Tests/VizDAWEditorsTests/`.
  - **Kinds:** `M/PianoRollSettings.swift`:
    - `ExpressionKind` `:5-45`, with `choices` `:10-13` and `registeredNames` `:15-17` (1 "Modulation", 2 "Breath", 3 "Pitch 7.25", 7 "Volume", 10 "Pan", 74 "Timbre");
    - `title` `:35-41`: "Per-Note Pitch Bend", "Registered \(i)" plus " (\(name))" when named, "Assignable \(i)";
    - `neutral` `:44` (0x8000_0000 for pitch bend, else 0);
    - `expression` and `showExpression` `:54-56`.
  - **Geometry:** `E/Expression.swift` (all):
    - `paneHeight` 96 `:7`, `pointSpacing` 4 `:9`;
    - `steps` `:13-28`, `targets` `:32-36`, `points` `:42-59`, `command` `:62-73`;
    - `shortTitle` `:76-82`: "Bend", "Reg \(i)", "Asg \(i)".
  - **Value axis:** `E/PitchAxis.swift:78-101` (`ValueAxis`, inset 3, maximum at the top).
  - **View:** `E/ExpressionPaneView.swift` (all):
    - `wantedHeight` `:65-67`;
    - `editNotes` `:69` (the edit track's notes);
    - `draw` `:73-115`:
      - the canvas colour, then the ruler colour over the side column;
      - a 1-point separator line on top;
      - the title "\(shortTitle) ▾" at (6, 6) in the label colour;
      - a clip to `x ≥ side`;
      - the 0.5-point centre line for pitch bend in the separator colour;
      - per note in view, a 0.08-alpha shade of its colour over its span and the full height, at least 1 point wide;
      - then its steps as a path: 2 points in the selected-region colour when selected, else 1.5 points in its colour;
    - strokes `:119-173` (dead zone `ToolMachine.deadZone`; the tap and its "Finish the drag first." when a gesture is pending `:150-153`);
    - labels "Draw Expression" and "Erase Expression" `:159`;
    - a press in the side column opens the kind menu `:183-191`, which checks the current kind `:200-209`;
    - Escape `:196-198`, leaving the window `:162-166`;
    - the accessibility group "Expression: \(kind.title)" `:213-215`.
  - **Container:** `E/PianoRollContainer.swift:44-48` (the strip, then the pane), `:77-90` (lower panes laid out bottom-up: each gets `min(max(h, 0), max(bottom − 80, 0))`, so the pane keeps its 96 before the strip, and the notes keep 80).
  - **Bar:** `S/PianoRollPane.swift:70-71` ("Audio", then `Toggle("Expression", …)`; no help text).
  - **Gesture origin:** `M/ExactMode.swift:7` (`.expression`), `:52` (it applies as usual in Exact Mode).
  - **Tests:**
    - `TE/ExpressionTests.swift` (all);
    - `T/ExpressionPaneTests.swift` (all);
    - `T/PianoRollModelTests.swift:162-164` (kinds);
    - `T/ExactGestureTests.swift:209-219` (`anExpressionStrokeAppliesInExactMode`).
  - **The README**, `app/README.md` at the tag: step 45 (:422-429), 48's last clause (:450, "the pane "Expression: Per-Note Pitch Bend""), 49 (:451-453).
  - Every string below is copied from those files. Cite the file:line next to each constant.

## Global Constraints

- **Rules from slices 7a–10o that still apply:**
  - The Swift app is retired: match its behaviour, but don't keep compatibility with it. The saved JSON for the kind is Swift's because that is the format `ui.json` already uses, not for compatibility.
  - Use Swift's exact strings, citing file:line. This includes:
    - U+25BE in "Bend ▾" (`E/ExpressionPaneView.swift:80`);
    - "Pitch 7.25" as written (`M/PianoRollSettings.swift:16`);
    - "Per-Note Pitch Bend" with its hyphen-minus (`:37`).
  - The UI says "track", never "lane".
  - GPUI tests press `secondary-` keys.
  - Linux CI runs the GPUI tests and the e2e on the offline backend, and every 10p test must pass there.
- **No brand names.** No vendor, DAW or brand names in repo or UI text: Opcode, Logic, Apple beyond platform facts, Midas, Soundcraft, NI/Native Instruments, Microsoft, Ableton, Steinberg/Cubase, ROLI. Licence notices are exempt. "MIDI 2.0" and "MPE" are standards, not brands. Test fixtures use `roll_fake` (Chords, Bass) and `region_out_fake` (Loop, "Audio 1-2"). Docs name no desktop environment.
- **Linux.** The app runs on macOS and Linux. Nothing in the pane is macOS-specific; each part's Linux behaviour:
  - The pane is one GPUI canvas with its own hit test, so strokes behave the same under X11, XWayland and Wayland.
  - The kind menu is an in-window GPUI menu (`list_editor::bar_menu`), not an OS menu. Near the window's bottom edge it must stay on screen; Task 6 tests this at the Linux CI size.
  - Escape cancels a stroke on both platforms.
  - The torn-off roll window has its own pane and its own stroke. On Linux the editor windows are free windows (memory: plug-in and editor windows rule, 2026-11-24).
  - The "Expression" toggle is a bar button in the roll's bar, not an OS control.
- **Every cargo command runs under a process-group alarm**, with `~/.cargo/bin` on PATH (`export PATH="$HOME/.cargo/bin:$PATH"`). macOS has no `timeout`. Wrap every `cargo` call, including `fmt` and `clippy`, like this:
  ```
  CARGO_BUILD_JOBS=4 perl -e '$t=shift;$p=fork;if(!$p){setpgrp(0,0);exec @ARGV}$SIG{ALRM}=sub{kill 9,-$p;exit 142};alarm $t;waitpid($p,0);exit($?>>8)' 3000 cargo test -p vizdaw-app
  ```
  - The first number is seconds. The machine is loaded (two slices build at once), so:
    - use 1500 for one test target (`--test <name>`) or `cargo fmt`;
    - use 3000 for a crate's full tests, the workspace clippy, and the e2e build plus run.
  - Keep `CARGO_BUILD_JOBS=4` on every call.
  - Exit 142 means it timed out. Treat that as a hang to diagnose, never as a pass, and never rerun it longer to get past it.
  - Leave nothing running. Never kill a process you did not start.
- **Run every test suite in the foreground.** Never use `run_in_background` or `&` for a build or test, and never poll one. Wait for the result before the next step.
- **Write the failing test before the code.** Each task's Step 1 writes its tests, and Step 2 runs them and sees them fail for the stated reason before any production code is written. A test that passes before the code exists is wrong: fix the test.
- **Before every commit**, run each of these under the alarm, in order:
  - `cargo fmt --all -- --check`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - the tests the task names

  CI stops at Format. Each task passes clippy on its own: no `#[allow(dead_code)]` or unused `pub(crate)` item left waiting for a later task (make an item `pub`, or add it in the task that uses it). Each task leaves the whole tree green. No task leaves a red test for a later one.
- **Running the e2e on the Mac:** `cargo build -p vizdaw-gpui -p vizdaw-scan`, then `VIZDAW_E2E_APP=target/debug/vizdaw-gpui VIZDAW_AUDIO=offline cargo test -p vizctl --test e2e_gpui -- --ignored --exact <name>`. Both run under the 3000-second alarm.
  - Every new e2e must pass on Linux CI's offline backend.
  - The Linux CI window is 1152×720. The roll's bar is about 830 pt wide with "Audio"; "Expression" adds about 90 pt, and the bottom pane may be narrower than the window. So no e2e clicks a roll bar button. The "Expression" toggle is tested in the GPUI tests and by hand (M41, L47).
  - The control channel has no `ui.drag` in GPUI (`e2e_gpui.rs:5916`). So the e2e draws with a tap (one point, one "Draw Expression" step). Strokes are tested in the app and GPUI tests and by hand.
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
  - Strokes are read through `FakeSession::gesture_edits()`, `edits()` (always empty here: a tap is a gesture too) and `calls()` ("begin_edit(Draw Expression)", "begin_edit(Erase Expression)", "end_edit", "abort_edit").
  - Refusals are scripted with `refuse_next`.
- **No pane leaks (10e Outcome 5).** A stroke and a kind choice act on the document and the roll slot of the window they are in. A torn-off roll's pane uses its own `ExpressionStroke` and reads its own slot's edit track. Task 3 tests this against a second document.
- **No per-frame writes and no per-frame session reads (10e Outcome 6).**
  - Render and prepaint only read. The notes come from `roll_notes_in(slot, lane)`, which is cached per snapshot version. The kind comes from `layout()`, and the selection from `selection()`.
  - Strokes write only from pointer events.
  - A per-frame `cx.notify()` or `cx.defer` that always fires is a bug, even when the test does not hang.
- **The look:** theme tokens only.
  - The background is `colors::canvas()`, the side column `colors::ruler()`, the top line and the centre line `colors::separator()`, and the title `colors::label()`.
  - A note's shade is `with_alpha(colors::swatch(colour), 0.08)`. Its line is `colors::swatch(colour)` at 1.5 points, or `colors::region_selected()` at 2 points when selected (`E/ExpressionPaneView.swift:101-112`).
  - `no_source_file_keeps_a_colour_literal` stays green.
- **Shared files.** A parallel slice may be built at the same time. Keep edits to these files small and additive, and touch nothing else in them:
  - `crates/vizdaw-gpui/src/lib.rs`: one `pub mod expression_pane;` line (Task 4).
  - `crates/vizdaw-gpui/src/shell.rs`: none expected. If Escape or detach needs a hook there, use one call added beside the roll's.
  - `crates/vizctl/tests/e2e_gpui.rs`: the new test, appended at the end with its helper.
  - the parity checklist, `docs/testing/manual-checks.md` (M41 and L47 only), `docs/feature-backlog.md` (append, and the rows Task 8 names).
- **Review pace (the owner's rule):** keep scope tight. Reviewers fix only crashes, data loss and wrong overwrites. Every other edge case goes to a `docs/feature-backlog.md` row, not a new task.

## Review Focus

1. **A stroke writes only where it should (wrong overwrite).**
   - Only the edit track's notes are written. With notes selected among those under the stroke, only those are written.
   - A stroke over no note writes nothing. A press in the side column never writes.

   Tests: `targets_prefer_the_selected_notes` (Task 2); `only_the_edit_tracks_notes_are_written` and `the_side_column_is_not_a_time_area` (Task 3).
2. **A cancelled stroke leaves nothing, and never aborts another view's drag (data loss).**
   - Escape, or the roll leaving the pane mid-stroke, aborts with no undo step. The release after it edits nothing.
   - A pane cancel with no stroke of its own leaves another view's open gesture alone. A stroke whose gesture was taken over never ends that other gesture.

   Tests: `leaving_the_window_cancels_the_stroke`, `escape_cancels_the_stroke`, `a_cancel_leaves_another_views_drag` and `an_end_never_closes_another_gesture` (Task 3); `escape_cancels_a_pane_stroke` and `leaving_the_roll_cancels_a_stroke` (Task 5).
3. **A tap while another drag is open says so and writes nothing.** The status is "Finish the drag first.".

   Test: `a_tap_waits_for_an_open_drag` (Task 3).
4. **The pane, the strip and the notes share the height as Swift's container does.** The pane keeps 96, the strip yields first, and the notes keep 80. With "Expression" off the notes get the room back.

   Tests: `the_pane_sits_under_the_strip` and `the_strip_yields_before_the_pane` (Task 4), and `the_expression_toggle_hides_the_pane_and_is_saved` (Task 6).
5. **The kind is saved and read back in Swift's JSON.** A malformed saved kind reads as Per-Note Pitch Bend.

   Tests: `the_chosen_kind_is_saved_under_swifts_key` (Task 1) and `the_kind_menu_checks_and_saves_the_choice` (Task 6).

---

### Task 1: The kinds and the saved choice

**Files:**
- Create: `crates/vizdaw-app/src/piano_roll/expression.rs`
- Modify:
  - `crates/vizdaw-app/src/piano_roll/mod.rs`: `mod expression; pub use expression::{…}`.
  - `crates/vizdaw-app/src/piano_roll/settings.rs`:
    - `pub fn expression_kind(&self) -> ExpressionKind`;
    - `is_expression` becomes `ExpressionKind::from_json(v).is_some()`;
    - the struct's doc comment: the pane is drawn now, and `expression` stays raw JSON.
- Test: `crates/vizdaw-app/tests/expression.rs` (new)

**Interfaces:**
- Consumes: `PerNoteKindRow` (`vizdaw_ffi::events`), `DocumentModel::update_layout`.
- Produces (`expression.rs`, every constant citing its Swift line):
  - `pub const EXPRESSION: &str = "Expression";` (`S/PianoRollPane.swift:71`)
  - `#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub enum ExpressionKind { PitchBend, Registered(u8), Assignable(u8) }`, with:
    - `pub const CHOICES: [ExpressionKind; 11]` in Swift's order (`M/PianoRollSettings.swift:10-13`);
    - `pub fn title(self) -> String` (`:35-41`, the names `:15-17`);
    - `pub fn short_title(self) -> String` (`E/Expression.swift:76-82`);
    - `pub fn neutral(self) -> u32` (`:44`);
    - `pub fn row(self) -> PerNoteKindRow` and `pub fn of_row(r: PerNoteKindRow) -> Self` (`:19-33`);
    - `pub fn from_json(v: &Value) -> Option<Self>` and `pub fn json(self) -> Value`, in Swift's enum JSON: `{"pitchBend":{}}`, `{"registered":{"_0":n}}`, `{"assignable":{"_0":n}}`.
  - `pub fn group_label(kind: ExpressionKind) -> String`: `format!("Expression: {}", kind.title())` (`E/ExpressionPaneView.swift:215`).
  - `impl PianoRollSettings { pub fn expression_kind(&self) -> ExpressionKind }`: `from_json(&self.expression)`, else `PitchBend`.
  - `impl DocumentModel { pub fn set_roll_expression_kind(&mut self, kind: ExpressionKind) }`: `update_layout(|l| l.piano_roll.expression = kind.json())`.

- [ ] **Step 1: Write the failing tests** (`tests/expression.rs`; Swift `T/PianoRollModelTests.swift:162-164`, `TE/ExpressionTests.swift:85-89`):

```rust
//! Swift `ExpressionTests` and `ExpressionPaneTests`: the Piano Roll's
//! expression pane (kinds, geometry, strokes).

mod support;

use std::sync::Arc;

use serde_json::json;
use support::roll_fake;
use vizdaw_app::DocumentModel;
use vizdaw_app::editor::EditorLayout;
use vizdaw_app::piano_roll::{EXPRESSION, ExpressionKind, group_label};
use vizdaw_ffi::events::PerNoteKindRow;

#[test]
fn kinds_round_trip_and_read_as_swift() {
    assert_eq!(ExpressionKind::CHOICES.len(), 11);
    assert_eq!(ExpressionKind::CHOICES[0], ExpressionKind::PitchBend);
    assert_eq!(ExpressionKind::CHOICES[6], ExpressionKind::Registered(74));
    assert_eq!(ExpressionKind::CHOICES[10], ExpressionKind::Assignable(4));
    for k in ExpressionKind::CHOICES {
        assert_eq!(ExpressionKind::of_row(k.row()), k);
        assert_eq!(ExpressionKind::from_json(&k.json()), Some(k));
    }
    assert_eq!(ExpressionKind::PitchBend.row(), PerNoteKindRow::PitchBend);
    assert_eq!(ExpressionKind::PitchBend.neutral(), 0x8000_0000);
    assert_eq!(ExpressionKind::Registered(1).neutral(), 0);
    assert_eq!(ExpressionKind::PitchBend.title(), "Per-Note Pitch Bend");
    assert_eq!(ExpressionKind::Registered(74).title(), "Registered 74 (Timbre)");
    assert_eq!(ExpressionKind::Registered(3).title(), "Registered 3 (Pitch 7.25)");
    assert_eq!(ExpressionKind::Registered(9).title(), "Registered 9");
    assert_eq!(ExpressionKind::Assignable(2).title(), "Assignable 2");
    assert_eq!(ExpressionKind::PitchBend.json(), json!({"pitchBend": {}}));
    assert_eq!(ExpressionKind::Registered(74).json(), json!({"registered": {"_0": 74}}));
    assert_eq!(ExpressionKind::from_json(&json!({"registered": {"_0": 300}})), None);
    assert_eq!(ExpressionKind::from_json(&json!(5)), None);
}

/// Swift `shortTitles`.
#[test]
fn short_titles() {
    assert_eq!(ExpressionKind::PitchBend.short_title(), "Bend");
    assert_eq!(ExpressionKind::Registered(74).short_title(), "Reg 74");
    assert_eq!(ExpressionKind::Assignable(2).short_title(), "Asg 2");
    assert_eq!(group_label(ExpressionKind::PitchBend), "Expression: Per-Note Pitch Bend");
    assert_eq!(EXPRESSION, "Expression");
}

#[test]
fn the_chosen_kind_is_saved_under_swifts_key() {
    let f = Arc::new(roll_fake());
    let mut m = DocumentModel::new(f).unwrap();
    assert_eq!(m.layout().piano_roll.expression_kind(), ExpressionKind::PitchBend);
    m.set_roll_expression_kind(ExpressionKind::Registered(74));
    assert_eq!(m.layout().piano_roll.expression, json!({"registered": {"_0": 74}}));
    assert_eq!(m.layout().piano_roll.expression_kind(), ExpressionKind::Registered(74));
    let text = json!({"pianoRoll": {"expression": {"assignable": {"_0": 3}}}}).to_string();
    let back = EditorLayout::decode(Some(&text));
    assert_eq!(back.piano_roll.expression_kind(), ExpressionKind::Assignable(3));
    let bad = json!({"pianoRoll": {"expression": {"loud": {}}}}).to_string();
    assert_eq!(
        EditorLayout::decode(Some(&bad)).piano_roll.expression_kind(),
        ExpressionKind::PitchBend
    );
}
```

  Check `EditorLayout::decode`'s argument type against `tests/piano_roll_layout.rs:9` and use what is there.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test expression` (under the 1500-second alarm). Expected: FAIL to compile: no `ExpressionKind`, no `group_label`.
- [ ] **Step 3: Implement** the Interfaces above.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app` (under the 3000-second alarm). Expected: PASS, with `tests/piano_roll_layout.rs` unchanged.
- [ ] **Step 5: Commit** `feat(app): the expression pane's kinds and saved choice`.

### Task 2: The pane's geometry

**Files:**
- Modify: `crates/vizdaw-app/src/piano_roll/expression.rs`, `crates/vizdaw-app/src/piano_roll/mod.rs`
- Test: `crates/vizdaw-app/tests/expression.rs` (append)

**Interfaces:**
- Consumes: `arrangement::{Point, TimeAxis}` (`TimeAxis::tick_at`, `x`, `ticks_per_point`, `clamp_tick`), `PerNoteValueRow`, `EventEdit::SetPerNote`.
- Produces (`expression.rs`):
  - `pub const PANE_HEIGHT: f32 = 96.;` (`E/Expression.swift:7`)
  - `pub const POINT_SPACING: f32 = 4.;` (`:9`)
  - `pub const DRAW_EXPRESSION: &str = "Draw Expression";` and `pub const ERASE_EXPRESSION: &str = "Erase Expression";` (`E/ExpressionPaneView.swift:159`)
  - `#[derive(Debug, Clone, Copy, PartialEq)] pub struct ValueAxis` (`E/PitchAxis.swift:78-101`), with:
    - `pub const INSET: f32 = 3.;`;
    - `pub fn new(height: f32, inset: f32) -> Self` (non-finite reads 0);
    - `pub fn y(&self, v: u32) -> f32`;
    - `pub fn value_at(&self, y: f32) -> u32` (non-finite is 0; arithmetic in `f64`; `round` then clamp to `u32`).
  - `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub struct Step { pub from: i64, pub to: i64, pub value: u32 }`
  - `pub fn steps(n: &EventRow, kind: PerNoteKindRow, neutral: u32) -> Vec<Step>` (`E/Expression.swift:13-28`): the note's points of `kind`, in stored order.
  - `pub fn targets(notes: &[EventRow], from: i64, to: i64, selected: &HashSet<u64>) -> Vec<u64>` (`:32-36`).
  - `pub fn points(stroke: &[Point], time: &TimeAxis, values: &ValueAxis) -> Vec<PerNoteValueRow>` (`:42-59`). Stroke points are time-area points (x without the side column). The spacing is `max(TimeAxis::clamp_tick(POINT_SPACING × ticks_per_point), 1)`. On one tick the later point wins. The final point replaces a close kept point, but never the first.
  - `pub fn command(stroke: &[Point], erase: bool, kind: PerNoteKindRow, notes: &[EventRow], selected: &HashSet<u64>, time: &TimeAxis, values: &ValueAxis) -> Option<EditCommand>` (`:62-73`).

- [ ] **Step 1: Write the failing tests** (append to `tests/expression.rs`; Swift `TE/ExpressionTests.swift:7-83`):

```rust
use std::collections::HashSet;

use support::note_row;
use vizdaw_app::arrangement::{Point, TimeAxis};
use vizdaw_app::piano_roll::{Step, ValueAxis, command, points, steps, targets};
use vizdaw_ffi::edit::{EditCommand, EventEdit};
use vizdaw_ffi::events::{EventRow, PerNotePoint, PerNoteValueRow};

const PB: PerNoteKindRow = PerNoteKindRow::PitchBend;

fn time() -> TimeAxis {
    TimeAxis::new(96., 0)
}

fn values() -> ValueAxis {
    ValueAxis::new(96., 3.)
}

fn note(id: u64, tick: i64, length: i64, per_note: Vec<PerNotePoint>) -> EventRow {
    EventRow { duration: length, per_note, ..note_row(id, tick, 60) }
}

fn pt(x: f32, y: f32) -> Point {
    Point { x, y }
}

fn set(ids: &[u64]) -> HashSet<u64> {
    ids.iter().copied().collect()
}

#[test]
fn steps_hold_each_value_until_the_next() {
    let n = note(1, 1_000, 100, vec![
        PerNotePoint { kind: PB, offset: 0, value: 5 },
        PerNotePoint { kind: PerNoteKindRow::Registered { index: 1 }, offset: 10, value: 99 },
        PerNotePoint { kind: PB, offset: 50, value: 7 },
    ]);
    assert_eq!(
        steps(&n, PB, 0x8000_0000),
        vec![
            Step { from: 1_000, to: 1_050, value: 5 },
            Step { from: 1_050, to: 1_100, value: 7 },
        ]
    );
    let empty = steps(&note(2, 0, 100, vec![]), PB, 0x8000_0000);
    assert_eq!(empty, vec![Step { from: 0, to: 100, value: 0x8000_0000 }]);
    let late = steps(&note(3, 0, 100, vec![PerNotePoint { kind: PB, offset: 40, value: 1 }]), PB, 9);
    let vals: Vec<u32> = late.iter().map(|s| s.value).collect();
    assert_eq!(vals, [9, 1], "neutral before the first point");
}

#[test]
fn targets_prefer_the_selected_notes() {
    let notes = [note(1, 0, 1_000, vec![]), note(2, 0, 1_000, vec![]), note(3, 5_000, 1_000, vec![])];
    assert_eq!(targets(&notes, 100, 200, &set(&[])), [1, 2]);
    assert_eq!(targets(&notes, 100, 200, &set(&[2, 3])), [2]);
    assert_eq!(targets(&notes, 100, 6_000, &set(&[3])), [3]);
    assert!(targets(&notes, 2_000, 3_000, &set(&[])).is_empty());
}

#[test]
fn strokes_are_thinned_to_one_point_per_spacing() {
    // One point per 4 pt = 384 ticks; later stroke points win on one tick.
    let stroke = [pt(0., 93.), pt(1., 3.), pt(4., 48.), pt(4., 3.), pt(10., 3.)];
    let p = points(&stroke, &time(), &values());
    let ticks: Vec<i64> = p.iter().map(|r| r.tick).collect();
    assert_eq!(ticks, [0, 384, 960]);
    assert_eq!(p[0].value, 0);
    assert_eq!(p[1].value, u32::MAX);
}

#[test]
fn the_strokes_final_point_is_always_kept() {
    let p = points(&[pt(0., 3.), pt(4., 48.), pt(5., 93.)], &time(), &values());
    let ticks: Vec<i64> = p.iter().map(|r| r.tick).collect();
    assert_eq!(ticks, [0, 480]);
    assert_eq!(p.last().unwrap().value, 0);
    let short = points(&[pt(0., 3.), pt(1., 93.)], &time(), &values());
    assert_eq!(
        short,
        vec![
            PerNoteValueRow { tick: 0, value: u32::MAX },
            PerNoteValueRow { tick: 96, value: 0 },
        ]
    );
}

#[test]
fn a_stroke_is_one_set_per_note_over_its_range() {
    let notes = [note(1, 0, 3_000, vec![])];
    let stroke = [pt(0., 3.), pt(10., 93.)];
    let none = set(&[]);
    assert_eq!(
        command(&stroke, false, PB, &notes, &none, &time(), &values()),
        Some(EditCommand::Event {
            edit: EventEdit::SetPerNote {
                events: vec![1],
                kind: PB,
                from: 0,
                to: 960,
                points: vec![
                    PerNoteValueRow { tick: 0, value: u32::MAX },
                    PerNoteValueRow { tick: 960, value: 0 },
                ],
            }
        })
    );
    assert_eq!(
        command(&stroke, true, PB, &notes, &none, &time(), &values()),
        Some(EditCommand::Event {
            edit: EventEdit::SetPerNote { events: vec![1], kind: PB, from: 0, to: 960, points: vec![] }
        })
    );
    assert_eq!(
        command(&[pt(500., 3.)], false, PB, &notes, &none, &time(), &values()),
        None,
        "no note under the stroke"
    );
    assert_eq!(command(&[], false, PB, &notes, &none, &time(), &values()), None);
}

#[test]
fn the_value_axis_has_its_maximum_on_top() {
    let v = values();
    assert_eq!(v.y(u32::MAX), 3.);
    assert_eq!(v.y(0), 93.);
    assert_eq!(v.value_at(0.), u32::MAX, "above the inset clamps");
    assert_eq!(v.value_at(200.), 0);
    assert_eq!(v.value_at(f32::NAN), 0);
}
```

  Check the `EventRow` struct-update form against `note_row` (it builds with `..EventRow::blank`); keep every assertion.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test expression`. Expected: FAIL to compile (no `steps`, `points`, `ValueAxis`, …).
- [ ] **Step 3: Implement** the Interfaces above.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app` (3000-second alarm). Expected: PASS.
- [ ] **Step 5: Commit** `feat(app): the expression pane's geometry and strokes as commands`.

### Task 3: The stroke in the app

**Files:**
- Modify: `crates/vizdaw-app/src/piano_roll/expression.rs`, `crates/vizdaw-app/src/piano_roll/mod.rs`
- Test: `crates/vizdaw-app/tests/expression.rs` (append)

**Interfaces:**
- Consumes:
  - Tasks 1–2;
  - `DocumentModel::{roll_edit_lane_in, roll_notes_in, selection, tool, layout, begin_gesture_from, update_gesture, end_gesture, cancel_gesture, gesture, gesture_serial, set_status}`;
  - `GestureOrigin::Expression`, `editor::{GESTURE_OPEN, Tool}`, `arrangement::DEAD_ZONE`, and `SIDE` (10o's `piano_roll::SIDE`).
- Produces:
  - `#[derive(Debug, Clone, Copy, PartialEq)] pub struct ExpressionFrame { pub axis: TimeAxis, pub height: f32 }`. Pane points: x includes the 64-point side column, y runs from the pane's top. The value axis is `ValueAxis::new(height, ValueAxis::INSET)`.
  - `#[derive(Debug, Clone, Default)] pub struct ExpressionStroke { points: Vec<Point>, erasing: bool, start: Option<Point>, serial: Option<u64> }`, with:
    - `pub fn pressing(&self) -> bool` (a start is held);
    - `pub fn open(&self) -> bool` (it opened a gesture).
  - `impl DocumentModel` (`E/ExpressionPaneView.swift:119-179`; `lane` is `roll_edit_lane_in(slot)`; the notes are `roll_notes_in(slot, lane)`; the kind is `layout().piano_roll.expression_kind()`):
    - `pub fn expression_began_in(&mut self, slot: DetailSlot, s: &mut ExpressionStroke, at: Point)` (`:119-127`):
      - it resets `s`;
      - `at.x < SIDE` keeps no start;
      - otherwise `erasing = tool() == Tool::Eraser`, `start = at`, and `points = [(at.x − SIDE, at.y)]`.
    - `pub fn expression_moved_in(&mut self, slot: DetailSlot, s: &mut ExpressionStroke, f: &ExpressionFrame, to: Point)` (`:129-137`):
      - it pushes `(max(to.x, SIDE) − SIDE, to.y)`;
      - while not open, past `DEAD_ZONE` from the start, with an edit track, it tries `begin_gesture_from(label, vec![(lane.seq, lane.lane)], GestureOrigin::Expression)` and keeps its serial on success;
      - while open, it calls `update_gesture(command)`.
    - `pub fn expression_ended_in(&mut self, slot: DetailSlot, s: &mut ExpressionStroke, f: &ExpressionFrame)` (`:139-157`):
      - when open and the gesture serial is still its own, it calls `end_gesture(command)`;
      - when not open, a `command` with an edit track is a tap: it begins and ends one gesture under the same label; when a gesture was already open it sets `GESTURE_OPEN` and writes nothing;
      - it always resets `s`.
    - `pub fn expression_cancel_in(&mut self, slot: DetailSlot, s: &mut ExpressionStroke) -> bool` (`:168-173`): Escape and detach. It aborts the gesture only when the serial is its own, resets `s`, and answers whether anything was held.
    - The label is `ERASE_EXPRESSION` when erasing, else `DRAW_EXPRESSION`. The command is Task 2's `command(&s.points, s.erasing, kind.row(), &notes, &selected, &f.axis, &values)`.

- [ ] **Step 1: Write the failing tests** (append to `tests/expression.rs`; Swift `T/ExpressionPaneTests.swift` all, `T/ExactGestureTests.swift:209-219`):

```rust
use vizdaw_app::editor::{DetailEditorKind, DetailSlot, EditorTarget, GESTURE_OPEN, Tool};
use vizdaw_app::piano_roll::{
    DRAW_EXPRESSION, ERASE_EXPRESSION, ExpressionFrame, ExpressionStroke, SIDE,
};
use vizdaw_ffi::edit::LaneRef;
use support::FakeSession;

const PANE: DetailSlot = DetailSlot::Pane;
const CHORDS: LaneRef = LaneRef { seq: 3, lane: 31 };

/// Swift `ExpressionPaneTests.pane()`: Chords' roll, the pane 96 high.
fn pane() -> (Arc<FakeSession>, DocumentModel) {
    let f = Arc::new(roll_fake());
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.open_detail(EditorTarget::Lane { seq: 3, lane: 31 }, Some(DetailEditorKind::PianoRoll));
    (f, m)
}

fn frame() -> ExpressionFrame {
    ExpressionFrame { axis: TimeAxis::new(96., 0), height: 96. }
}

fn begins(f: &FakeSession) -> Vec<String> {
    f.calls().into_iter().filter(|c| c.starts_with("begin_edit(")).collect()
}

#[test]
fn a_stroke_writes_per_note_values_as_one_step() {
    let (f, mut m) = pane();
    let mut s = ExpressionStroke::default();
    // Over note 1 (C4, 0 to 15 360 = x 0 to 160 in the time area).
    m.expression_began_in(PANE, &mut s, pt(SIDE + 10., 3.));
    m.expression_moved_in(PANE, &mut s, &frame(), pt(SIDE + 20., 48.));
    assert_eq!(m.gesture().map(|g| g.label.as_str()), Some(DRAW_EXPRESSION));
    m.expression_ended_in(PANE, &mut s, &frame());
    assert!(m.gesture().is_none());
    let Some(EditCommand::Event { edit: EventEdit::SetPerNote { events, kind, from, to, points } }) =
        f.gesture_edits().last().cloned()
    else {
        panic!("no per-note edit: {:?}", f.gesture_edits());
    };
    assert_eq!((events, kind, from, to), (vec![1], PB, 960, 1_920));
    let ticks: Vec<i64> = points.iter().map(|p| p.tick).collect();
    assert_eq!(ticks, [960, 1_920]);
    assert_eq!(points[0].value, u32::MAX);
}

#[test]
fn the_eraser_erases_and_a_click_writes_one_point() {
    let (f, mut m) = pane();
    let mut s = ExpressionStroke::default();
    m.set_tool(Tool::Eraser);
    m.expression_began_in(PANE, &mut s, pt(SIDE + 10., 3.));
    m.expression_moved_in(PANE, &mut s, &frame(), pt(SIDE + 20., 3.));
    m.expression_ended_in(PANE, &mut s, &frame());
    assert_eq!(
        f.gesture_edits().last(),
        Some(&EditCommand::Event {
            edit: EventEdit::SetPerNote { events: vec![1], kind: PB, from: 960, to: 1_920, points: vec![] }
        })
    );
    m.set_tool(Tool::Pencil);
    m.expression_began_in(PANE, &mut s, pt(SIDE + 10., 93.));
    m.expression_ended_in(PANE, &mut s, &frame());
    // A tap is one step named like a stroke.
    assert_eq!(begins(&f).last().map(String::as_str), Some("begin_edit(Draw Expression)"));
    assert_eq!(
        f.gesture_edits().last(),
        Some(&EditCommand::Event {
            edit: EventEdit::SetPerNote {
                events: vec![1],
                kind: PB,
                from: 960,
                to: 960,
                points: vec![PerNoteValueRow { tick: 960, value: 0 }],
            }
        })
    );
    assert!(f.edits().is_empty());
    assert!(m.gesture().is_none());
}

#[test]
fn an_eraser_tap_is_named_like_an_eraser_stroke() {
    let (f, mut m) = pane();
    let mut s = ExpressionStroke::default();
    m.set_tool(Tool::Eraser);
    m.expression_began_in(PANE, &mut s, pt(SIDE + 10., 3.));
    m.expression_ended_in(PANE, &mut s, &frame());
    assert_eq!(
        begins(&f).last().map(String::as_str),
        Some(format!("begin_edit({ERASE_EXPRESSION})").as_str())
    );
    assert!(m.gesture().is_none());
}

#[test]
fn leaving_the_window_cancels_the_stroke() {
    let (f, mut m) = pane();
    let mut s = ExpressionStroke::default();
    m.expression_began_in(PANE, &mut s, pt(SIDE + 10., 3.));
    m.expression_moved_in(PANE, &mut s, &frame(), pt(SIDE + 20., 48.));
    assert_eq!(m.gesture().map(|g| g.label.as_str()), Some(DRAW_EXPRESSION));
    assert!(m.expression_cancel_in(PANE, &mut s));
    assert!(m.gesture().is_none());
    assert_eq!(f.calls().last().map(String::as_str), Some("abort_edit"));
    let edits = f.gesture_edits().len();
    m.expression_ended_in(PANE, &mut s, &frame());
    assert_eq!(f.gesture_edits().len(), edits, "the release after it edits nothing");
    assert!(!f.calls().iter().any(|c| c == "end_edit"));
}

#[test]
fn the_side_column_is_not_a_time_area() {
    let (f, mut m) = pane();
    let mut s = ExpressionStroke::default();
    m.expression_began_in(PANE, &mut s, pt(10., 3.));
    m.expression_moved_in(PANE, &mut s, &frame(), pt(30., 3.));
    m.expression_ended_in(PANE, &mut s, &frame());
    assert!(f.gesture_edits().is_empty() && f.edits().is_empty());
    assert!(m.gesture().is_none());
    assert!(begins(&f).is_empty());
}

#[test]
fn escape_cancels_the_stroke() {
    let (f, mut m) = pane();
    let mut s = ExpressionStroke::default();
    m.expression_began_in(PANE, &mut s, pt(SIDE + 10., 3.));
    m.expression_moved_in(PANE, &mut s, &frame(), pt(SIDE + 20., 48.));
    m.expression_cancel_in(PANE, &mut s);
    assert!(m.gesture().is_none());
    assert_eq!(f.calls().last().map(String::as_str), Some("abort_edit"));
}

/// A pane cancel with no stroke of its own leaves another view's drag.
#[test]
fn a_cancel_leaves_another_views_drag() {
    let (f, mut m) = pane();
    assert!(m.begin_gesture("Move Notes", vec![(3, 31)]));
    let mut s = ExpressionStroke::default();
    assert!(!m.expression_cancel_in(PANE, &mut s));
    assert!(m.gesture().is_some());
    assert!(!f.calls().iter().any(|c| c == "abort_edit"));
}

/// The stroke's gesture was cancelled elsewhere and another drag opened:
/// the release leaves that drag open.
#[test]
fn an_end_never_closes_another_gesture() {
    let (f, mut m) = pane();
    let mut s = ExpressionStroke::default();
    m.expression_began_in(PANE, &mut s, pt(SIDE + 10., 3.));
    m.expression_moved_in(PANE, &mut s, &frame(), pt(SIDE + 20., 48.));
    assert!(m.cancel_gesture());
    assert!(m.begin_gesture("Move Notes", vec![(3, 31)]));
    m.expression_ended_in(PANE, &mut s, &frame());
    assert_eq!(m.gesture().map(|g| g.label.as_str()), Some("Move Notes"));
    assert!(!f.calls().iter().any(|c| c == "end_edit"));
}

#[test]
fn a_tap_waits_for_an_open_drag() {
    let (f, mut m) = pane();
    assert!(m.begin_gesture("Move Notes", vec![(3, 31)]));
    let mut s = ExpressionStroke::default();
    m.expression_began_in(PANE, &mut s, pt(SIDE + 10., 3.));
    m.expression_ended_in(PANE, &mut s, &frame());
    assert_eq!(m.status(), Some(GESTURE_OPEN));
    assert!(f.gesture_edits().is_empty());
    assert_eq!(m.gesture().map(|g| g.label.as_str()), Some("Move Notes"));
}

/// Song's roll shows Chords and Bass; Bass's note 3 also starts at 0, but
/// only the edit track (Chords) is written.
#[test]
fn only_the_edit_tracks_notes_are_written() {
    let f = Arc::new(roll_fake());
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.open_detail(EditorTarget::Sequence { seq: 3 }, Some(DetailEditorKind::PianoRoll));
    m.roll_set_edit_lane_in(PANE, CHORDS);
    m.set_roll_expression_kind(ExpressionKind::Registered(74));
    let mut s = ExpressionStroke::default();
    m.expression_began_in(PANE, &mut s, pt(SIDE + 10., 3.));
    m.expression_moved_in(PANE, &mut s, &frame(), pt(SIDE + 20., 3.));
    m.expression_ended_in(PANE, &mut s, &frame());
    let Some(EditCommand::Event { edit: EventEdit::SetPerNote { events, kind, .. } }) =
        f.gesture_edits().last().cloned()
    else {
        panic!("no per-note edit");
    };
    assert_eq!(events, [1]);
    assert_eq!(kind, PerNoteKindRow::Registered { index: 74 });
    // The gesture touches the edit track only.
    assert!(f.calls().contains(&format!("begin_edit({DRAW_EXPRESSION})")));
}

/// Swift `anExpressionStrokeAppliesInExactMode`: no panel for the pane.
#[test]
fn an_expression_stroke_applies_in_exact_mode() {
    let (f, mut m) = pane();
    m.set_exact_mode(true);
    let mut s = ExpressionStroke::default();
    m.expression_began_in(PANE, &mut s, pt(SIDE + 10., 3.));
    m.expression_moved_in(PANE, &mut s, &frame(), pt(SIDE + 20., 48.));
    m.expression_ended_in(PANE, &mut s, &frame());
    assert_eq!(f.calls().last().map(String::as_str), Some("end_edit"));
    assert!(!m.take_modify_present());
}

/// No pane leak: a stroke in one document writes nothing to another.
#[test]
fn a_stroke_stays_in_its_document() {
    let (f, mut m) = pane();
    let (other, _second) = pane();
    let mut s = ExpressionStroke::default();
    m.expression_began_in(PANE, &mut s, pt(SIDE + 10., 3.));
    m.expression_ended_in(PANE, &mut s, &frame());
    assert_eq!(f.gesture_edits().len(), 1);
    assert!(other.gesture_edits().is_empty());
}
```

  Adjust accessors to the crate's names where they differ (`status()`, `gesture().label`, `set_tool`, `roll_set_edit_lane_in`, `take_modify_present`). Keep every assertion.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test expression`. Expected: FAIL to compile (no `ExpressionStroke`, `expression_began_in`, …).
- [ ] **Step 3: Implement** the Interfaces above.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app` (3000-second alarm). Expected: PASS, with `tests/exact_mode.rs` `an_expression_stroke_applies_in_exact_mode` unchanged.
- [ ] **Step 5: Commit** `feat(app): expression strokes draw and erase per-note values as one step`.

### Task 4: The pane drawn under the strip

**Files:**
- Create: `crates/vizdaw-gpui/src/expression_pane.rs`
- Modify:
  - `crates/vizdaw-gpui/src/lib.rs` (shared): `pub mod expression_pane;`.
  - `crates/vizdaw-gpui/src/piano_roll.rs`:
    - `RollState` gains `pub(crate) expression: Option<expression_pane::ExpressionState>`, built in `RollState::of`.
    - `PianoRoll` gains `pub(crate) expression_layout: Rc<Cell<Bounds<Pixels>>>`, plus a `pub fn expression_bounds(&self) -> Bounds<Pixels>` seam beside `strip_bounds`. `unmount` resets it.
    - `render` adds the pane after the strip (`.children(expression)`). With no pane it sets `expression_layout` to `Bounds::default()`, as the strip does.
    - The module doc: the expression pane sits under the strip (replace "the expression pane is not here yet, and no space is kept for it").
  - `crates/vizdaw-gpui/src/region_strip.rs`: the strip's outer `div` loses `.flex_none()` for `.flex_shrink().min_h_0()`. Its height stays `h(px(height))`, so it yields before the pane and never grows (Ruling 3).
- Test: `crates/vizdaw-gpui/tests/piano_roll.rs` (append)

**Interfaces:**
- Consumes: Tasks 1–3; `colors::{canvas, ruler, separator, label, region_selected, swatch}`, `with_alpha`, `paint_text` (`crate::arrangement`); `RegistryScope`; `DocumentModel::{roll_edit_lane_in, roll_notes_in, roll_color_index, selection, layout}`.
- Produces (`expression_pane.rs`):
  - `pub use vizdaw_app::piano_roll::EXPRESSION;`
  - `pub(crate) struct ExpressionState { kind: ExpressionKind, lane: Option<LaneRef>, colour: usize, notes: Arc<[EventRow]>, selected: HashSet<u64> }`.
  - `pub(crate) fn ExpressionState::of(d: &DocumentModel, slot: DetailSlot) -> Option<ExpressionState>`: `None` when `layout().piano_roll.show_expression` is false. It shows even with no edit track (empty notes), as Swift draws its title and centre line then (`E/ExpressionPaneView.swift:90-93`).
  - `pub(crate) fn render(roll: &PianoRoll, state: ExpressionState, axis: TimeAxis, scope: &mut RegistryScope, window: &Window, cx: &mut Context<DocumentWindow>) -> AnyElement`:
    - a `div` with id `"piano-roll-expression"`, `.flex_none().w_full().h(px(PANE_HEIGHT)).overflow_hidden()`, holding one canvas the pane's full width;
    - prepaint stores the bounds in `expression_layout`;
    - paint draws as `E/ExpressionPaneView.swift:73-115` with the colours in Global Constraints:
      - the title `format!("{} \u{25be}", kind.short_title())` at (6, 6);
      - only notes overlapping `axis.tick_at(0)..=axis.tick_at(width − SIDE)`;
      - each step's points at `SIDE + axis.x(tick)` and `values.y(value)`, with `values = ValueAxis::new(height, ValueAxis::INSET)`.
  - Tree records, in this order: a `group` labelled `group_label(kind)` with the pane's bounds; inside it, a `button` labelled `kind.short_title()` with the side column's bounds (64 × the pane's height; it opens the kind menu in Task 6).

- [ ] **Step 1: Write the failing tests** (append to `tests/piano_roll.rs`):

```rust
const BEND_PANE: &str = "Expression: Per-Note Pitch Bend";

impl Setup {
    fn pane_bounds(&mut self) -> Bounds<Pixels> {
        self.element("group", BEND_PANE).bounds
    }
}

#[gpui::test]
fn the_pane_shows_under_the_notes_with_its_kind(cx: &mut TestAppContext) {
    let mut s = chords_roll(cx);
    let pane = s.pane_bounds();
    let canvas = s.canvas();
    assert_eq!(pane.size.height, px(96.));
    assert_eq!(pane.origin.y, canvas.origin.y + canvas.size.height, "no strip: right under the notes");
    let side = s.element("button", "Bend");
    assert_eq!(side.bounds.size.width, px(64.));
    assert_eq!(side.bounds.origin, pane.origin);
    let group = s.element("group", BEND_PANE);
    assert!(s.inside(&group).iter().any(|e| e.label == "Bend"));
}

#[gpui::test]
fn the_pane_sits_under_the_strip(cx: &mut TestAppContext) {
    let mut s = song_roll(cx);
    let strip = s.element("group", STRIP).bounds;
    let pane = s.pane_bounds();
    assert_eq!(strip.size.height, px(23.));
    assert_eq!(pane.origin.y, strip.origin.y + strip.size.height);
    assert_eq!(pane.size.height, px(96.));
}

/// Swift's container: the pane keeps 96 and the notes keep 80; the strip
/// gives way first.
#[gpui::test]
fn the_strip_yields_before_the_pane(cx: &mut TestAppContext) {
    let mut s = song_roll(cx);
    s.update_model(|d| d.update_layout(|l| l.views.current_mut().bottom.size = 230.));
    s.cx.run_until_parked();
    let canvas = s.canvas().size.height;
    let pane = s.pane_bounds().size.height;
    let strip = s.find("group", STRIP).map_or(px(0.), |e| e.bounds.size.height);
    assert!(canvas + strip + pane < px(80. + 23. + 96.), "precondition: a short roll");
    assert!(canvas >= px(80.), "the notes keep 80");
    assert_eq!(pane, px(96.), "the pane keeps its height");
    assert!(strip < px(23.), "the strip gives way");
}

#[gpui::test]
fn the_pane_hides_with_show_expression_off(cx: &mut TestAppContext) {
    let mut s = chords_roll(cx);
    let before = s.canvas().size.height;
    s.update_model(|d| d.update_layout(|l| l.piano_roll.show_expression = false));
    assert!(s.find("group", BEND_PANE).is_none());
    assert!(s.find("button", "Bend").is_none());
    assert_eq!(s.canvas().size.height, before + px(96.), "the notes get the room");
}
```

  If 230 does not leave the body under 199 pt, lower it until the precondition holds; keep the other three assertions.
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test piano_roll` (1500-second alarm). Expected: FAIL: no "Expression: Per-Note Pitch Bend" group.
- [ ] **Step 3: Implement** the Interfaces above.
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui` (3000-second alarm). Expected: PASS, with `no_source_file_keeps_a_colour_literal` green and 10o's strip tests unchanged. An existing roll test that hard-codes a notes height the pane now takes gets `show_expression = false` in its own setup, with a comment. Never change its assertion.
- [ ] **Step 5: Commit** `feat(gpui): the piano roll draws its expression pane under the strip`.

### Task 5: Strokes in the pane

**Files:**
- Modify:
  - `crates/vizdaw-gpui/src/expression_pane.rs`: the pane `div`'s `on_mouse_down`, and the window-level move and up listeners registered in paint (as `region_strip.rs:466-487` does). A press first focuses the roll's canvas (`roll.focus`), so Escape reaches it.
  - `crates/vizdaw-gpui/src/piano_roll.rs`:
    - `PianoRoll` gains `pub(crate) expression_stroke: ExpressionStroke`; `unmount` resets it;
    - `cancel_roll` (Escape) tries `cancel_expression` after `cancel_strip`;
    - `drop_roll_presses` also calls `cancel_expression`;
    - `roll_hidden` also checks `expression_stroke.pressing()`;
    - `roll_closing` also calls `d.expression_cancel_in(slot, &mut roll.expression_stroke)`.
- Test: `crates/vizdaw-gpui/tests/piano_roll.rs` (append)

**Interfaces:**
- Consumes: Task 3's `ExpressionStroke`, `ExpressionFrame` and `expression_*_in`; Task 4's `expression_layout`.
- Produces (`impl DocumentWindow`, in `expression_pane.rs`):
  - `fn expression_press(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>)`;
  - `fn expression_drag_to(&mut self, at: Point<Pixels>, cx: &mut Context<Self>)`;
  - `fn expression_release(&mut self, cx: &mut Context<Self>)`;
  - `pub(crate) fn cancel_expression(&mut self, cx: &mut Context<Self>) -> bool`.

  Each converts the window point to pane points (`at − expression_layout.origin`). Each builds `ExpressionFrame { axis: *roll.axis(), height: expression_layout.height }`, and calls the Task 3 method in `with_model`, taking and restoring `expression_stroke` as `with_strip_pointer` does. A drag or release with no held stroke does nothing.

- [ ] **Step 1: Write the failing tests** (append to `tests/piano_roll.rs`):

```rust
use vizdaw_ffi::events::PerNoteKindRow;

impl Setup {
    /// Window point `(x, y)` in pane points (x includes the side column).
    fn in_pane(&mut self, x: f32, y: f32) -> gpui::Point<Pixels> {
        let p = self.pane_bounds();
        point(p.origin.x + px(x), p.origin.y + px(y))
    }
}

#[gpui::test]
fn a_pane_stroke_draws_one_step(cx: &mut TestAppContext) {
    let mut s = chords_roll(cx);
    s.fake.clear_calls();
    let (a, b) = (s.in_pane(74., 3.), s.in_pane(84., 48.));
    s.down(a, Modifiers::none());
    s.move_to(b, Modifiers::none());
    s.up(b, Modifiers::none());
    let axis = s.axis();
    let (from, to) = (axis.tick_at(10.), axis.tick_at(20.));
    assert!(to < 15_360, "over note 1");
    let Some(EditCommand::Event { edit: EventEdit::SetPerNote { events, kind, from: f, to: t, points } }) =
        s.fake.gesture_edits().last().cloned()
    else {
        panic!("no per-note edit: {:?}", s.fake.gesture_edits());
    };
    assert_eq!((events, kind, f, t), (vec![1], PerNoteKindRow::PitchBend, from, to));
    assert_eq!(points.first().map(|p| p.value), Some(u32::MAX));
    assert_eq!(s.begins(), ["begin_edit(Draw Expression)"]);
    assert_eq!(s.fake.calls().last().map(String::as_str), Some("end_edit"));
}

#[gpui::test]
fn an_eraser_tap_in_the_pane_erases(cx: &mut TestAppContext) {
    let mut s = chords_roll(cx);
    s.update_model(|d| d.set_tool(Tool::Eraser));
    s.fake.clear_calls();
    let at = s.in_pane(74., 40.);
    s.click_with(at, Modifiers::none());
    assert_eq!(s.begins(), ["begin_edit(Erase Expression)"]);
    let tick = s.axis().tick_at(10.);
    assert_eq!(
        s.fake.gesture_edits().last(),
        Some(&EditCommand::Event {
            edit: EventEdit::SetPerNote {
                events: vec![1],
                kind: PerNoteKindRow::PitchBend,
                from: tick,
                to: tick,
                points: vec![],
            }
        })
    );
}

#[gpui::test]
fn escape_cancels_a_pane_stroke(cx: &mut TestAppContext) {
    let mut s = chords_roll(cx);
    s.fake.clear_calls();
    let (a, b) = (s.in_pane(74., 3.), s.in_pane(94., 48.));
    s.down(a, Modifiers::none());
    s.move_to(b, Modifiers::none());
    assert!(s.model(|d| d.gesture_open()));
    s.keys("escape");
    assert!(!s.model(|d| d.gesture_open()));
    assert_eq!(s.fake.calls().last().map(String::as_str), Some("abort_edit"));
    s.up(b, Modifiers::none());
    assert!(!s.fake.calls().iter().any(|c| c == "end_edit"));
}

#[gpui::test]
fn leaving_the_roll_cancels_a_stroke(cx: &mut TestAppContext) {
    let mut s = chords_roll(cx);
    s.fake.clear_calls();
    let (a, b) = (s.in_pane(74., 3.), s.in_pane(94., 48.));
    s.down(a, Modifiers::none());
    s.move_to(b, Modifiers::none());
    s.update_model(|d| {
        let target = d.layout().detail.as_ref().unwrap().target;
        d.open_detail(target, Some(DetailEditorKind::List));
    });
    assert!(!s.model(|d| d.gesture_open()));
    assert_eq!(s.fake.calls().last().map(String::as_str), Some("abort_edit"));
    s.up(b, Modifiers::none());
    assert!(!s.fake.calls().iter().any(|c| c == "end_edit"));
}

#[gpui::test]
fn a_side_column_press_writes_nothing(cx: &mut TestAppContext) {
    let mut s = chords_roll(cx);
    s.fake.clear_calls();
    let (a, b) = (s.in_pane(10., 30.), s.in_pane(40., 30.));
    s.drag(a, b, Modifiers::none());
    assert!(s.begins().is_empty());
    assert!(s.fake.gesture_edits().is_empty());
}
```

- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test piano_roll`. Expected: FAIL: presses in the pane do nothing.
- [ ] **Step 3: Implement** the Interfaces above.
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui` (3000-second alarm). Expected: PASS.
- [ ] **Step 5: Commit** `feat(gpui): expression strokes draw, erase and cancel in the pane`.

### Task 6: The kind menu and the Expression toggle

**Files:**
- Modify:
  - `crates/vizdaw-gpui/src/piano_roll.rs`:
    - `RollMenu` gains `Expression`.
    - The bar's "Expression" `bar_button("roll-expression", EXPRESSION, EXPRESSION, 80., on, Some("on"/"off"), scope)` goes after "Audio" (`S/PianoRollPane.swift:70-71`), with no help text (Swift has none; Ruling 6). A click closes the bar menu and runs `d.update_layout(|l| l.piano_roll.show_expression = !l.piano_roll.show_expression)`.
  - `crates/vizdaw-gpui/src/expression_pane.rs`:
    - In `expression_press`, a press with `x < SIDE` toggles `RollMenu::Expression` (`toggle_roll_menu`) and starts no stroke (`E/ExpressionPaneView.swift:186-189`).
    - While that menu is open, the side column's element carries `bar_menu("roll-expression-menu", entries, close_roll_menu, …)`. Its entries are `Entry::toggle(k.title(), k == kind, …)` for each of `ExpressionKind::CHOICES`, and each calls `set_roll_expression_kind(k)` (`:200-209`). The toggle's on/off is Swift's checkmark.
    - The menu must stay inside the window when the pane is at its bottom edge. If `bar_menu` opens downward past the edge, anchor it upward from the side column.
- Test: `crates/vizdaw-gpui/tests/piano_roll.rs` (append)

**Interfaces:**
- Consumes: Task 1's `ExpressionKind::{CHOICES, title}`, `set_roll_expression_kind`; `list_editor::{bar_menu, Entry}`; `close_roll_menu`.
- Produces: `piano_roll::RollMenu::Expression`, and the bar's "Expression" toggle.

- [ ] **Step 1: Write the failing tests** (append to `tests/piano_roll.rs`):

```rust
#[gpui::test]
fn the_kind_menu_checks_and_saves_the_choice(cx: &mut TestAppContext) {
    let mut s = chords_roll(cx);
    let side = s.element("button", "Bend").bounds.center();
    s.click_at(side);
    let items: Vec<(String, Option<String>)> =
        s.menu_items().into_iter().map(|e| (e.label, e.value)).collect();
    let titles: Vec<&str> = items.iter().map(|(l, _)| l.as_str()).collect();
    assert_eq!(
        titles,
        [
            "Per-Note Pitch Bend",
            "Registered 1 (Modulation)",
            "Registered 2 (Breath)",
            "Registered 3 (Pitch 7.25)",
            "Registered 7 (Volume)",
            "Registered 10 (Pan)",
            "Registered 74 (Timbre)",
            "Assignable 1",
            "Assignable 2",
            "Assignable 3",
            "Assignable 4",
        ]
    );
    assert_eq!(items[0].1.as_deref(), Some("on"));
    assert_eq!(items[6].1.as_deref(), Some("off"));
    let bottom = s.viewport_height();
    for e in s.menu_items() {
        assert!(e.bounds.origin.y + e.bounds.size.height <= bottom, "{} on screen", e.label);
    }
    let timbre = s.element("menuitem", "Registered 74 (Timbre)").bounds.center();
    s.click_at(timbre);
    assert!(s.menu_items().is_empty(), "the menu closes");
    assert!(s.find("group", "Expression: Registered 74 (Timbre)").is_some());
    assert!(s.find("button", "Reg 74").is_some());
    let saved = s.saved_layout("vizdaw-10p-kind.vizdaw");
    assert_eq!(saved["pianoRoll"]["expression"], serde_json::json!({"registered": {"_0": 74}}));
    // A stroke now writes Registered 74.
    s.fake.clear_calls();
    let (a, b) = (s.in_pane(74., 3.), s.in_pane(84., 48.));
    s.drag(a, b, Modifiers::none());
    let Some(EditCommand::Event { edit: EventEdit::SetPerNote { kind, .. } }) =
        s.fake.gesture_edits().last().cloned()
    else {
        panic!("no per-note edit");
    };
    assert_eq!(kind, PerNoteKindRow::Registered { index: 74 });
}

#[gpui::test]
fn the_expression_toggle_hides_the_pane_and_is_saved(cx: &mut TestAppContext) {
    let mut s = chords_roll(cx);
    let before = s.canvas().size.height;
    assert_eq!(s.roll_control("button", "Expression").value.as_deref(), Some("on"));
    s.click("button", "Expression");
    assert_eq!(s.roll_control("button", "Expression").value.as_deref(), Some("off"));
    assert!(s.find("group", BEND_PANE).is_none());
    assert_eq!(s.canvas().size.height, before + px(96.), "the notes get the room");
    assert!(!s.model(|d| d.layout().piano_roll.show_expression));
    let saved = s.saved_layout("vizdaw-10p-expression-toggle.vizdaw");
    assert_eq!(saved["pianoRoll"]["showExpression"], false);
    s.click("button", "Expression");
    assert!(s.find("group", BEND_PANE).is_some());
}
```

  Add `fn viewport_height(&mut self) -> Pixels` to `Setup`, reading the window's viewport size the way existing GPUI tests do (search `viewport_size` in `crates/vizdaw-gpui/tests/`). Keep the on-screen assertion. If "Expression" is clipped off the bar at the test window's width, widen that test's window as other bar tests do; never drop the assertion.
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test piano_roll`. Expected: FAIL: no "Expression" button; the side column opens no menu.
- [ ] **Step 3: Implement** the Interfaces above.
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui` (3000-second alarm). Expected: PASS.
- [ ] **Step 5: Commit** `feat(gpui): the expression pane's kind menu and the Expression toggle`.

### Task 7: The e2e

**Files:**
- Modify: `crates/vizctl/tests/e2e_gpui.rs` (append at the end, with its helper)

- [ ] **Step 1: Write the e2e** `gpui_the_expression_pane_draws_and_changes_kind` (README 45 and 48's pane clause, on the real core and the demo):

```rust
// ---- Slice 10p: the Piano Roll's expression pane. The channel has no
// `ui.drag` and the roll's bar may be clipped at the Linux CI width, so
// strokes, the eraser and the Expression toggle are left to the GPUI
// tests and M41/L47; here a tap draws one point.

/// The first node labelled `label` exactly, anywhere in the tree.
fn node_labelled(nodes: &Value, label: &str) -> Option<Value> {
    nodes
        .as_array()?
        .iter()
        .find(|n| n["label"].as_str() == Some(label))
        .cloned()
}

/// README 45: ⌘1 on the demo shows the pane "Expression: Per-Note Pitch
/// Bend" under the notes; a note clicked, a tap over it in the pane is one
/// "Draw Expression" step (Undo reverts it); "Bend ▾" › Registered 74
/// (Timbre) shows that kind.
#[test]
#[ignore = "needs a window server and VIZDAW_E2E_APP"]
fn gpui_the_expression_pane_draws_and_changes_kind() {
    let home = temp_home();
    let (mut app, w) = start_demo(home.path());
    app.call("command.run", json!({"id": "editors.piano_roll", "window": w}));
    app.wait(&w, json!({"condition": "detail_kind", "kind": "piano_roll"}));
    let pane = wait_in_tree(&mut app, &w, "the expression pane", |n| {
        node_labelled(n, "Expression: Per-Note Pitch Bend")
    });
    let note = wait_in_tree(&mut app, &w, "a roll note", |n| {
        children_of(n, "Piano Roll")?
            .as_array()?
            .iter()
            .find(|e| e["label"].as_str().is_some_and(|l| l.starts_with("Note ")))
            .cloned()
    });
    // The note is the selection and its track the edit track.
    click_middle(&mut app, &w, &note);
    let s = selection(&mut app, &w);
    assert_eq!(s["events"].as_array().unwrap().len(), 1, "{s}");

    let num = |v: &Value, k: &str| v["frame"][k].as_f64().unwrap();
    let x = num(&note, "x") + (num(&note, "width") / 2.0).min(4.0);
    let y = num(&pane, "y") + 10.0;
    app.call("ui.click", json!({"window": w, "point": {"x": x, "y": y}}));
    wait_for_undo(&mut app, &w, "Draw Expression");
    app.call("command.run", json!({"id": "edit.undo", "window": w}));
    wait_for_state(&mut app, &w, "document", |d| {
        d["undo"].as_str() != Some("Draw Expression")
    });

    let side = wait_in_tree(&mut app, &w, "Bend", |n| node_labelled(n, "Bend"));
    click_middle(&mut app, &w, &side);
    let timbre = wait_in_tree(&mut app, &w, "Registered 74 (Timbre)", |n| {
        node_labelled(n, "Registered 74 (Timbre)")
    });
    click_middle(&mut app, &w, &timbre);
    wait_in_tree(&mut app, &w, "the Timbre pane", |n| {
        node_labelled(n, "Expression: Registered 74 (Timbre)")
    });
    app.quit();
}
```

  Read the node fields (`label`, `frame`) and the helpers (`children_of`, `click_middle`, `selection`, `wait_for_undo`, `wait_for_state`, `start_demo`) from the file as they are. Use them unchanged. If the demo's first roll note is not on the edit track after the click, take the note the click selected (`selection`'s event) and tap over it; do not loosen the undo assertion.
- [ ] **Step 2: Run** the e2e on the Mac (the Global Constraints commands, under the 3000-second alarm). Expected: PASS. When a step fails for an app reason, fix the app with a test that fails first, not the e2e.
- [ ] **Step 3: Commit** `e2e: the piano roll's expression pane draws and changes kind`.

### Task 8: The checklist, manual checks and backlog

**Shared files:** all three docs. Edit only the rows and lines named.

**Files:**
- Modify:
  - `docs/superpowers/specs/2026-11-22-parity-checklist.md`
  - `docs/testing/manual-checks.md`
  - `docs/feature-backlog.md`

- [ ] **Step 1: Checklist** (Mac cells only; the Linux cells are the controller's post-CI tick):
  - **README heading** "Piano roll (plan 4b)" (:503): the cell's "45, the Expression pane: later" becomes "45, the Expression pane: S10p", and the cell gains "; S10p (45 and 48's pane: `gpui_the_expression_pane_draws_and_changes_kind`; strokes, the eraser, Escape and the Expression toggle: `piano_roll` tests; on screen: M41)".
- [ ] **Step 2: Manual checks.** M40 and L46 belong to slice 10o, so this slice uses M41 and L47. Check first that both are free (`grep -n "| M41 \|| L47 " docs/testing/manual-checks.md` prints nothing).
  - **M41 (Mac)**, README 45, in the GPUI app:
    - File › Create Demo Project, then ⌘1.
    - Select a chord note and draw across it in the pane, then ⌘Z.
    - "Bend ▾" › Registered 74 (Timbre), and draw again. The Eraser across the drawn values. Escape during a stroke.
    - Save As, close, reopen.
    - The Expression toggle, then Save, close and reopen.
    - File › Create Demo Project with Audio, ⌘1: the pane under the strip. Make the window short (about 720 pt high).
    - A torn-off roll window (⌥⌘1) beside the pane's.
    - Each of the six themes.

    Expected:
    - The pane shows "Bend ▾" and a centre line.
    - A stepped line follows the pointer inside the selected note only (Undo Draw Expression), and ⌘Z removes it.
    - The kind's own line shows. The Eraser removes values (Undo Erase Expression). Escape leaves no step.
    - After reopening, the values and the chosen kind are still there.
    - The toggle hides the pane and stays off after reopening.
    - The strip sits above the pane, the notes keep their rows in the short window, and the strip gives way first.
    - Both rolls draw their panes.
    - Every theme is legible.
  - **L47 (Linux, XWayland):**
    - a stroke, the Eraser and Escape mid-stroke;
    - the "Bend ▾" menu with the window's bottom edge near the pane;
    - the "Expression" toggle in the roll's bar at the window's default width;
    - a torn-off roll window.

    Expected: as M41; the kind menu stays on screen. Note if the roll's bar cuts "Expression" off at the default width.
- [ ] **Step 3: Backlog:**
  - Add "Expression pane in a roll shorter than 176 pt": Swift shrinks the pane to the height left over the notes' 80 points (`E/PianoRollContainer.swift:81`). GPUI keeps it at 96 and clips its bottom.
  - Add "Expression pane accessibility": the pane's notes and values are not in the tree (Swift had only the group label, `E/ExpressionPaneView.swift:213-215`). A press action for the kind button.
  - Add "Roll bar at narrow widths": with "Audio" and "Expression" the roll's bar needs about 920 pt. Extend the existing "Arrangement bar at narrow widths" row instead if it covers bars in general.
  - Add a "GPUI slice 10p: review leftovers" row for the minors found in review.
- [ ] **Step 4: Fill the Outcome** section of this plan (tasks, commit range, controller rulings), as 10o's.
- [ ] **Step 5: Commit** `docs: slice 10p checklist, manual checks and backlog`.

## Not in this slice

Each gets or keeps a backlog row (Task 8) where it is a gap.
- **Velocity and channel controllers in the roll.** They are the Strip Chart's (slice 10c). Swift's pane never showed them (Ruling 1).
- **Typed value entry, value readouts and point-by-point editing** in the pane. Swift had none.
- **The pane's accessibility beyond its group and kind button** (per-note values in the tree, a press action).
- **A pane shrunk below 96 in a roll under 176 pt** (Ruling 3).
- **A `ui.drag` for the control channel**, which would let the e2e draw a stroke.
- **Hearing per-note data on the built-in instruments.** They are MIDI 1.0 and ignore it, as README 45 says; the compile report already says so.

## Rulings made while planning

1. **The pane edits per-note (MIDI 2.0) expression, not velocity or channel controllers.**
   - Swift's kinds are Per-Note Pitch Bend and the registered and assignable per-note controllers (`M/PianoRollSettings.swift:10-13`). Its strokes write `SetPerNote` on the edit track's notes.
   - Velocity, channel bend and CCs are the Strip Chart's, whose model (`StripLane`, `StripScale`, `Line` commands) edits channel events. It does not fit.
   - The slice reuses the roll's time axis, `DEAD_ZONE`, `GestureOrigin::Expression`, the roll's colours and 10o's canvas and pointer wiring.
2. **The kind stays raw JSON in `PianoRollSettings`.** 10o carried it as read. A typed accessor (`expression_kind`) and writer (`set_roll_expression_kind`) sit beside it, so the saved form and every layout test stay as they are, and a malformed kind reads as Per-Note Pitch Bend.
3. **Vertical space, as Swift's container.**
   - Top to bottom: the notes (with the keyboard column), the region strip, then the pane.
   - The pane keeps 96, the strip yields first (`flex_shrink`), and the notes keep 80 (`min_h`).
   - Swift also shrank the pane when the roll was under 176 pt. GPUI clips its bottom instead (backlog).
4. **The stroke model lives in the app crate** (`ExpressionStroke`), as 10o's `StripPointer` does, so Swift's view tests port as model tests. A cancel or an end acts only on the gesture its own stroke opened (its serial).
5. **The kind menu** is the roll bar's in-window menu (`bar_menu`), opened by a press in the side column.
   - Its items are toggles: on/off stands for Swift's checkmark.
   - The side column is recorded as a `button` labelled with the short title ("Bend"), so the channel and screen-reader users can reach the menu. Swift drew the title only.
6. **No help text on the "Expression" toggle.** Swift's `Toggle` had none (`S/PianoRollPane.swift:71`). 10o's "Audio" help is left as it is.
7. **No new control-channel command.** Swift had none for the pane. The e2e taps by point and clicks the menu by point. Strokes and the toggle are covered by the GPUI tests and by hand.
8. **The pane shows without an edit track**, with its title and centre line and no notes (`E/ExpressionPaneView.swift:90-93`). A stroke then writes nothing.

## Controller decisions

- Ruling 1: confirm the pane is per-note expression only (the brief said "velocity, pitch bend, a controller"; Swift's pane has no velocity).
- Ruling 3: confirm clipping, not shrinking, the pane in a roll under 176 pt.

## Outcome

Seven implementation tasks plus this docs task (d258ef53 plan commit; implementation 6a414569..ff4ce97e, then this docs commit), each task reviewed and approved, with no fix round. Controller rulings, with their cost if wrong:

1. Planning rulings 1-8 stand as written (per-note expression only; the kind stays raw JSON with a typed accessor; the stroke model is `ExpressionStroke` in the app crate). Cost if wrong: a rework of the pane's model.
2. Ruling 3: a roll under 176 pt clips the pane's bottom instead of shrinking it as Swift does. Cost if wrong: a cut-off pane in a very short roll.
3. Ruling 7: the e2e taps the pane and menu by point and draws no stroke (no `ui.drag`); strokes and the toggle are covered by GPUI tests and by hand (M41/L47). Cost if wrong: no channel coverage of a stroke.
4. Task 7 added no exact-mode test; `tests/expression.rs` and the older gesture-origin test in `exact_mode.rs` cover it, and Task 8 reworded that test's stale comment.
5. Left out, with backlog rows: the short-roll shrink, typed values, the pane's accessibility, the e2e stroke and the roll bar at narrow widths. The review's minors are in the "GPUI slice 10p: review leftovers" row. A built-in cross-platform audio editor (owner, 2026-12-02) is logged for after 27.1.
