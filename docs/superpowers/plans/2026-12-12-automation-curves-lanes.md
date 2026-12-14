# Automation curves, the tempo lane, and arrange-window lanes — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every automation and tempo point carries the shape of the segment it starts (played exactly, never pre-baked); Strip Chart Straight/Curved lines write two shaped points; tracks in the arrange window expand automation lanes edited with the arrange tools; one tempo lane sits under the ruler.

**Architecture:** One curve function in core-model (`shape.rs`) is shared by `Curve::apply`, the engine's automation lanes, the tempo map, the editors and the export bake. The engine applies the shape between two lane points (in frames); the tempo map expands a curved tempo segment into short linear ramps so every existing tick↔seconds path follows it unchanged. The UI side adds one shared segment editor in `vizdaw-app` (hit-test, shape menu, bend drag, pencil insert) that both the Strip Chart and the new arrange lanes call, and the arrange window gets lane rows and a tempo lane drawn by GPUI.

**Tech Stack:** Rust stable workspace; core-model / core-engine / core-io / core-ffi / vizdaw-app (UI model, no GPUI) / vizdaw-gpui (GPUI views).

**Spec:** `docs/superpowers/specs/2026-12-12-automation-curves-lanes-design.md` (approved by the owner 2026-12-12). Its Rulings R1–R7 bind every task.

## Global Constraints

- Rust stable; must build and test on macOS arm64, Linux x86_64 and Windows x64 CI.
- `cargo fmt --check` and `cargo clippy --workspace --all-targets -- -D warnings` pass before every commit that is pushed.
- No vendor, DAW or brand names in repo or UI text (licence notices exempt).
- Real-time code (anything marked `// RT`, the engine's `Automation::value`, the renderer) does not allocate, lock, or do more than a few float operations per point.
- Projects with no curves play exactly as before on every platform (bit-identical lane values and tempo conversions for `straight` and `hold`).
- A curve never overshoots its two end values and hits both end values exactly.
- `SegmentShape` serialises snake_case: `straight` (default), `hold`, `ease_in { bend }`, `ease_out { bend }`, `s_curve { bend }`; `bend` is an integer 1..=1000. The shape menu writes bend 500.
- At bend 500: Ease In is exactly `x*x`, Ease Out is exactly `1-(1-x)*(1-x)`, S-Curve is exactly `x*x*(3-2x)` (today's `Curve::apply` values, bit for bit).
- Curve x for automation is in frames (R5); tempo curves are in ticks.
- Project format version becomes 14; version-13 files open (tempo `ramp: true` → `straight`, `ramp: false` → `hold`); a newer version is refused with the existing "newer format" message.
- Stepped targets (Mute, Solo, stepped plug-in parameters) and Velocity Scale ignore shapes; their shape menu is disabled.
- Existing tests keep their assertions. A test whose expected point count changes because a Straight/Curved Strip Chart line now writes two points gets its new expectation explained in the commit message.
- Subagents: never launch the GUI app, never run auval, never use `git stash`, never edit `docs/testing/bugs.md`, never overwrite or delete `.proptest-regressions` files.
- Commit trailers on every commit:
  ```
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01QPzFTS3DgR5v1Njo5p5jh7
  ```
- Cargo needs `export PATH="$HOME/.cargo/bin:$PATH"`.

## Review Focus

1. **A point added, moved or erased while playing** — playback keeps going and follows the edit at the next schedule rebuild, no glitch (anti-goal). Covered by the existing rebuild path; Task 10's edit tests check each edit is one command, and Task 13's manual rows check it by ear.
2. **Two points on one tick, or a curved last point** — no NaN, no division by zero; the lane holds. Tests: Task 4 `hold_shape_steps` plus add `zero_length_curved_segment_holds` (two points on one frame with EaseIn: value is finite and equals the later point after the frame); Task 8 `curve_path_zero_length_segment_has_no_nan`.
3. **Moving a point past its neighbour** — order stays sane and each segment's shape stays with the point that starts it. Tests: Task 10 `moving_a_point_past_its_neighbour_keeps_order`; Task 12 `drag_onto_neighbour_stops_short`.
4. **The tempo lane's first point** — it never leaves tick 0 and can't be erased. Test: Task 12 `first_point_stays_at_zero`.
5. **A lane whose target disappears** (plug-in removed, track deleted, an old `ui.json`) — the lane is dropped quietly, no panic. Test: Task 10 `stale_lane_target_is_dropped`.

---

### Task 1: `SegmentShape` and the one curve function

**Files:**
- Create: `crates/core-model/src/shape.rs`
- Modify: `crates/core-model/src/lib.rs` (add `pub mod shape;`)
- Modify: `crates/core-model/src/modify.rs:249-259` (`Curve::apply` delegates)
- Test: `crates/core-model/tests/shape.rs`

**Interfaces:**
- Produces (every later task uses these exact names):
  - `pub enum SegmentShape { Straight, Hold, EaseIn { bend: u16 }, EaseOut { bend: u16 }, SCurve { bend: u16 } }` — `#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]`, `#[serde(rename_all = "snake_case", deny_unknown_fields)]`, `#[default] Straight`.
  - `pub const DEFAULT_BEND: u16 = 500; pub const MAX_BEND: u16 = 1000;`
  - `impl SegmentShape { pub fn apply(self, x: f64) -> f64; pub fn is_straight(&self) -> bool; pub fn ramps(self) -> bool /* !Hold */; pub fn bend(self) -> Option<u16>; pub fn with_bend(self, bend: u16) -> SegmentShape /* clamps 1..=1000; Straight/Hold unchanged */; pub fn check(self) -> Result<()> /* bend out of 1..=1000 → ModelError::range("shape.bend", b) */; pub fn bake_xs(self, tol: f64) -> Vec<f64>; pub fn of_curve(c: Curve) -> SegmentShape /* Straight→Straight, EaseIn→EaseIn{500} … */ }`
  - `pub fn interpolate(shape: SegmentShape, x: f64, v0: f64, v1: f64) -> f64` — `v0 + (v1 - v0) * shape.apply(x)`, returns `v0` for Hold, `v1` at x ≥ 1. `// RT`

- [ ] **Step 1: Write the failing tests** in `crates/core-model/tests/shape.rs`:

```rust
use core_model::modify::Curve;
use core_model::shape::{SegmentShape as S, interpolate};

const SHAPES: [S; 5] = [S::Straight, S::Hold, S::EaseIn { bend: 1 }, S::EaseOut { bend: 1000 }, S::SCurve { bend: 750 }];

#[test]
fn ends_are_exact() {
    for s in SHAPES { if s != S::Hold { assert_eq!(s.apply(0.0), 0.0); } assert_eq!(s.apply(1.0), 1.0); }
}
#[test]
fn bend_500_matches_todays_curves_bit_for_bit() {
    for i in 0..=1000 { let x = i as f64 / 1000.0;
        assert_eq!(S::EaseIn { bend: 500 }.apply(x), x * x);
        assert_eq!(S::EaseOut { bend: 500 }.apply(x), 1.0 - (1.0 - x) * (1.0 - x));
        assert_eq!(S::SCurve { bend: 500 }.apply(x), x * x * (3.0 - 2.0 * x));
        assert_eq!(Curve::EaseIn.apply(x), x * x);
    }
}
#[test]
fn monotonic_and_within_ends_for_every_bend() { /* for bend in [1,2,250,499,500,501,999,1000], each curved shape:
    apply(x_{i+1}) >= apply(x_i) over 10_001 steps, and 0 <= y <= 1 */ }
#[test]
fn ease_in_and_out_mirror() { /* EaseOut{b}.apply(x) == 1 - EaseIn{b}.apply(1-x) within 1e-12 for b in [1,500,1000] */ }
#[test]
fn s_curve_is_symmetric() { /* SCurve{b}.apply(1-x) == 1 - SCurve{b}.apply(x) within 1e-12; apply(0.5)==0.5 within 1e-12 */ }
#[test]
fn bend_strength_orders() { /* at x=0.25: EaseIn{1000} < EaseIn{500} < EaseIn{1} < 0.25 + 1e-9, and EaseIn{1} > 0.249 */ }
#[test]
fn hold_holds() { assert_eq!(interpolate(S::Hold, 0.999, 2.0, 5.0), 2.0); assert_eq!(interpolate(S::Straight, 0.5, 2.0, 4.0), 3.0); }
#[test]
fn serde_names() {
    assert_eq!(serde_json::to_string(&S::EaseIn { bend: 500 }).unwrap(), r#"{"ease_in":{"bend":500}}"#);
    assert_eq!(serde_json::to_string(&S::Straight).unwrap(), r#""straight""#);
    assert!(S::EaseIn { bend: 0 }.check().is_err()); assert!(S::SCurve { bend: 1001 }.check().is_err());
}
#[test]
fn bake_is_within_tolerance() {
    // For every curved shape and tol in [0.005, 0.0005]: the piecewise-linear line through
    // (0,0), each (x, apply(x)) for x in bake_xs(tol), and (1,1) is within tol of apply at 10_001 points;
    // bake_xs is strictly increasing inside (0,1); Straight and Hold bake to an empty Vec.
}
```

- [ ] **Step 2: Run** `cargo test -p core-model --test shape` — Expected: FAIL (module `shape` not found).

- [ ] **Step 3: Implement `crates/core-model/src/shape.rs`.** The curve family (fixed by R4 and the bit-exact constraint):
  - Ease In: `x^p` with `p = 1 + bend/500`; at bend 500 compute `x * x` (not `powf`) so it is bit-exact. Ease Out: `1 - (1-x)^p`, at 500 `1.0 - (1.0 - x) * (1.0 - x)`.
  - S-Curve: `smooth(x) = x*x*(3-2x)`, `smoother(x) = x*x*x*(x*(6x-15)+10)`. bend < 500: `lerp(x, smooth(x), bend/500)`; bend == 500: `smooth(x)` exactly; bend > 500: `lerp(smooth(x), smoother(x), (bend-500)/500)`.
  - Clamp x to 0..=1 first; `apply(1.0)` returns exactly 1.0 for every shape (Hold included, so a lane reaching the next point takes its value).
  - `bake_xs(tol)`: uniform interior points, `n = ceil(sqrt(6 / (8 * tol)))` pieces clamped to 1..=1024 (6 bounds |f''| for every shape in the family), returning `n-1` x values.
  - Then make `Curve::apply` call `SegmentShape::of_curve(self).apply(x)`.

- [ ] **Step 4: Run** `cargo test -p core-model --test shape` and `cargo test -p core-model` — Expected: all PASS (existing `Curve` tests unchanged).

- [ ] **Step 5: Commit** `feat(model): segment shapes with one shared curve function`.

---

### Task 2: Shapes in the model, format version 14

**Files:**
- Modify: `crates/core-model/src/event.rs:189-194` (`EventBody::Automation` gains `shape`), add constructor
- Modify: `crates/core-model/src/tempo.rs` (`TempoPoint.ramp` → `shape`, constructors, `segments()` keyed on `shape.ramps()` — curves come in Task 3)
- Modify: `crates/core-model/src/file.rs` (`VERSION = 14`, `migrate_v13_to_v14`, register it in `MIGRATIONS`; validation calls `SegmentShape::check` on automation events and tempo points)
- Modify: `crates/core-model/src/diff.rs:1258` and every other non-`..` pattern or literal of `EventBody::Automation { … }` and `TempoPoint { … }` across the workspace (≈147 automation sites, ≈70 tempo sites; `grep -rn "EventBody::Automation {" crates | grep -v '\.\. *}'` and `grep -rn "TempoPoint {" crates` list them), plus every `.ramp` read (`grep -rn "\.ramp\b" crates`)
- Test: `crates/core-model/tests/file_v14.rs`, existing `crates/core-model/tests/tempo.rs`

**Interfaces:**
- Consumes: Task 1 `SegmentShape`.
- Produces:
  - `EventBody::Automation { target: AutomationTarget, value: f64, #[serde(default, skip_serializing_if = "SegmentShape::is_straight")] shape: SegmentShape }`
  - `EventBody::automation(target: AutomationTarget, value: f64) -> EventBody` (shape Straight) and `EventBody::automation_shaped(target, value, shape) -> EventBody`
  - `TempoPoint { tick: Tick, bpm: Bpm, shape: SegmentShape }` (still `Copy + Eq`, `deny_unknown_fields`; `shape` is always serialised)
  - `TempoPoint::hold(tick: Tick, bpm: Bpm) -> TempoPoint`, `TempoPoint::straight(tick, bpm) -> TempoPoint`, `TempoPoint::ramps(&self) -> bool` (= `self.shape.ramps()`)
  - `pub fn migrate_v13_to_v14(v: Value) -> Result<Value>` in `file.rs`

Mechanical rewrite rule (state it in the commit): a literal `ramp: true` becomes `shape: SegmentShape::Straight` (or `TempoPoint::straight(..)`), `ramp: false` becomes `SegmentShape::Hold` (or `TempoPoint::hold(..)`), a read `p.ramp` becomes `p.ramps()`, a computed `ramp: x` becomes `shape: if x { Straight } else { Hold }` unless the code copies another point's flag, in which case copy that point's `shape`. Automation literals become `EventBody::automation(target, value)`; destructuring patterns that name `target, value` add `..`. The list editor's tempo cell keeps "ramp"/"jump" text for straight/hold in this task (Task 8 adds curves). core-ffi records that expose a `ramp: bool` keep it, mapped with `p.ramps()` / `TempoPoint::{straight,hold}`.

- [ ] **Step 1: Write the failing tests** in `crates/core-model/tests/file_v14.rs`:

```rust
#[test]
fn v13_tempo_ramp_becomes_shape() {
    // A minimal version-13 song JSON (build it by saving a default doc, then rewrite "version":14→13 and
    // each tempo point's "shape":"straight"/"hold" → "ramp":true/false) with points
    // [{tick:0,bpm:120000,ramp:true},{tick:15360,bpm:140000,ramp:false}] opens with shapes [Straight, Hold].
}
#[test]
fn v13_automation_events_open_straight() { /* an automation event without "shape" opens with SegmentShape::Straight */ }
#[test]
fn straight_automation_is_saved_without_a_shape_field() { /* saved JSON of a straight automation event has no "shape" key;
    an EaseIn{500} event saves {"ease_in":{"bend":500}} and reopens equal */ }
#[test]
fn version_15_is_refused_as_newer() { /* rewrite version to 15 → the existing NewerFormat error */ }
#[test]
fn bend_zero_in_file_is_refused() { /* an automation event with "shape":{"ease_in":{"bend":0}} fails validation with "shape.bend" */ }
```

- [ ] **Step 2: Run** `cargo test -p core-model --test file_v14` — Expected: FAIL to compile (`shape` field missing).

- [ ] **Step 3: Implement** the fields, constructors and the migration: `migrate_v13_to_v14` walks every sequence's `tempo.points[]` in the raw JSON and replaces `"ramp": bool` with `"shape": "straight" | "hold"`; automation events need nothing (serde default). Follow the docs style of `migrate_v12_to_v13`.

- [ ] **Step 4: Rewrite every call site** by the rule above until `cargo build --workspace --all-targets` succeeds on this Mac. Do not change any assertion.

- [ ] **Step 5: Run** `cargo test -p core-model` then `cargo test --workspace` — Expected: all PASS, no assertion changed. Run `cargo fmt --check` and `cargo clippy --workspace --all-targets -- -D warnings`.

- [ ] **Step 6: Commit** `feat(model): automation and tempo points carry a segment shape; format version 14`.

---

### Task 3: Curved tempo

**Files:**
- Modify: `crates/core-model/src/tempo.rs` (`segments()`, `bpm_at`, `TempoMap::clock`)
- Modify: `crates/core-engine/src/schedule/tempo.rs:40-60` (`TempoTable::build` subdivides any ramping segment: `p.ramps() && (q.bpm != p.bpm)`)
- Test: `crates/core-model/tests/tempo_curves.rs`, `crates/core-engine/tests/tempo_table.rs` (add a test)

**Interfaces:**
- Consumes: Task 1 `SegmentShape::{apply, bake_xs}`, Task 2 `TempoPoint.shape`.
- Produces: no new public API. `TempoMap::{bpm_at, tick_to_seconds, seconds_to_tick, clock}` and `TempoTable` follow curved segments.

Approach (fixed here): `segments()` yields, for a curved segment from `(t0, b0)` to `(t1, b1)`, the linear sub-ramps between the knots `t0 + x·(t1−t0)` for `x` in `{0} ∪ bake_xs(tol) ∪ {1}`, with BPM `b0 + (b1−b0)·shape.apply(x)` at each knot, where `tol = 0.01 / |b1−b0|` (0.01 BPM, so the map is within 0.01 BPM of the exact curve) and knot ticks are rounded to whole ticks with duplicates dropped. Straight and Hold yield exactly what they yield today (no float operation changes). `bpm_at` keeps interpolating linearly inside each yielded sub-ramp, so every reader agrees with the conversions. `TempoClock` is built from the same `segments()` so `TempoClock` and `TempoMap` stay identical.

- [ ] **Step 1: Write the failing tests** in `crates/core-model/tests/tempo_curves.rs`:

```rust
#[test]
fn curved_ramp_bar_position() {
    // 60 → 120 BPM over 4 bars of 4/4 (tick 0 → 4*4*PPQ), EaseIn{500}, then hold 120.
    // Exact seconds to the end of the ramp = ∫ 60/(PPQ·bpm(t)) dt with bpm(t) = 60 + 60·(t/T)²;
    // compute the reference with 1_000_000-step Simpson in the test.
    // assert |map.tick_to_seconds(T) - reference| < 0.25 / 48_000.0 (a quarter frame at 48 kHz)
    // and map.seconds_to_tick(reference) is within 1 tick of T.
}
#[test]
fn curved_bpm_stays_between_ends() { /* bpm_at over the ramp at every 97th tick is within [60, 120] and within 0.01 of the exact curve */ }
#[test]
fn straight_and_hold_are_unchanged() {
    // The existing values: a straight ramp 120→60 over 2 bars gives the same tick_to_seconds bits as
    // the closed form seg_seconds (copy the formula into the test) at 50 ticks.
}
#[test]
fn clock_matches_map_on_curves() { /* TempoClock::tick_to_seconds == TempoMap::tick_to_seconds (==, not approx) at 1_000 ticks over an S-curve map */ }
```

and in `crates/core-engine/tests/tempo_table.rs` a test `curved_ramp_knots_within_error`: `TempoTable::build` on the 60→120 EaseIn map at 48 kHz; for 500 ticks, `tick_to_frame(t)` is within 0.25 frame of `(map.tick_to_seconds(t) * 48_000.0)`.

- [ ] **Step 2: Run** `cargo test -p core-model --test tempo_curves` — Expected: FAIL (curved points ramp linearly).
- [ ] **Step 3: Implement** the approach above.
- [ ] **Step 4: Run** `cargo test -p core-model && cargo test -p core-engine && cargo test -p core-io` — Expected: PASS (the metronome, count-in, record and SMF tests are unchanged).
- [ ] **Step 5: Commit** `feat(tempo): curved tempo segments`.

---

### Task 4: The engine plays curves

**Files:**
- Modify: `crates/core-engine/src/schedule/automation.rs` (`AutoPoint.shape`, `Automation::build`, `Automation::value`)
- Modify: `crates/core-engine/src/schedule/compile.rs:165-196` (pass each event's shape; Velocity Scale ignores it)
- Test: `crates/core-engine/tests/automation_curves.rs`

**Interfaces:**
- Consumes: Task 1 `interpolate`, Task 2 `EventBody::Automation.shape`.
- Produces: `AutoPoint { frame: u64, value: f64, shape: SegmentShape }`; `Automation::build(raw: Vec<(AutoDest, u64, f64, SegmentShape)>) -> (Automation, usize)`.

- [ ] **Step 1: Write the failing tests** in `crates/core-engine/tests/automation_curves.rs`:

```rust
#[test]
fn curve_plays_against_a_sampled_reference() {
    // Compile a doc with a fader lane: point A at bar 1 value 0.2 EaseOut{750}, point B at bar 3 value 0.9.
    // For 1_000 frames f between A and B: automation.value(lane, f, false) ==
    //   0.2 + 0.7 * SegmentShape::EaseOut{bend:750}.apply((f - fa) as f64 / (fb - fa) as f64)  (assert_eq!)
}
#[test]
fn hold_shape_steps() { /* point with Hold: value is the point's value until the next point's frame */ }
#[test]
fn stepped_lane_ignores_shape() { /* a mute lane with EaseIn behaves as stepped */ }
#[test]
fn straight_lane_is_bit_identical_to_linear() { /* value == prev + (next-prev)*x computed as today */ }
#[test]
fn zero_length_curved_segment_holds() { /* two points on one frame, the first EaseIn: value(lane, f, false) is finite and equals the later point's value from that frame on */ }
#[test]
fn velocity_scale_ignores_shape() { /* VelocityScale points with EaseIn give the same note velocities as Straight */ }
```

Also run the existing `rt_alloc` tests unchanged — curves must not allocate on the audio thread.

- [ ] **Step 2: Run** `cargo test -p core-engine --test automation_curves` — Expected: FAIL to compile.
- [ ] **Step 3: Implement.** In `value`, keep `lane.stepped` first; then `Some(next) if next.frame > prev.frame` → `interpolate(prev.shape, x, prev.value, next.value)`. For Straight, `interpolate` must compute exactly `prev.value + (next.value - prev.value) * x` (same operation order) so curve-free projects are bit-identical.
- [ ] **Step 4: Run** `cargo test -p core-engine` and `cargo test -p core-host` — Expected: PASS.
- [ ] **Step 5: Commit** `feat(engine): automation lanes follow segment shapes`.

---

### Task 5: Shape commands, Strip Chart Draw writes shaped points, live and Co-Producer writes

**Files:**
- Modify: `crates/core-model/src/command/event.rs` (new `EventCmd::SetShape`)
- Modify: `crates/core-model/src/strip.rs` (`draw_series`, `draw_tempo`, series `Thicken`)
- Modify: `crates/core-model/src/command/record.rs:85-99` (`AutomationWrite.shape`)
- Modify: `crates/core-ffi/src/creative.rs:375-415`, `crates/core-control/src/co_producer.rs` (optional `shape` argument of `automation.write`), `crates/vizdaw-mcp/src/tools.rs` (document it), `crates/core-ffi/src/autowrite.rs:870` (live writes: Straight)
- Test: `crates/core-model/tests/shape_commands.rs`, `crates/core-model/tests/line_change.rs` (adjust counts, with reasons), `crates/core-control/tests/co_producer.rs`

**Interfaces:**
- Consumes: Tasks 1–2.
- Produces:
  - `EventCmd::SetShape { events: Vec<EventId>, shape: SegmentShape }` — undo label "Set Curve Shape"; refuses a non-automation event, a stepped target or Velocity Scale with `ModelError::invalid("this value can't be curved")`; checks `shape.check()`.
  - Tempo shapes are changed with the existing `SequenceCmd::SetTempo { seq, tempo }` (a whole new map), labelled as today.
  - `AutomationWrite { …, pub shape: SegmentShape }` — every written point gets this shape except the last, which is Straight; live writes pass `SegmentShape::Straight`.
  - `automation.write` accepts optional text arg `shape` = `straight | hold | ease_in | ease_out | s_curve` (bend 500); missing means straight; anything else is refused with "`shape` must be straight, hold, ease_in, ease_out or s_curve".

Rules (R3, R7):
- `LineOp::Draw` with `LineShape::Straight` or `LineShape::Curved { curve }` on `LineTarget::Series(Series::Automation(t))` where `!t.is_stepped()` and t is not Velocity Scale: removes the series in range as today, then writes exactly two events: at `line.from` value `start` with shape `SegmentShape::of_curve(curve)` (Straight for a straight line), and at `line.to` value `end`, Straight. On a stepped target or Velocity Scale it samples as today.
- The same on `LineTarget::Tempo`: the drawn run is two tempo points (`from` with the line's shape, `to` holding), and the P7/P7c join rules of `draw_tempo` still apply around them.
- Free, Random, Oscillator and Flat, and every non-automation series, keep sampling.
- Series `Thicken` between two automation points samples the earlier point's curve (via `interpolate`), and the new points and the earlier point become Straight; tempo `Thicken` already uses `bpm_at` (now curved) — make the new and earlier points Straight too.
- Set/Scale/Add/Limits/Thin keep each point's shape (verify, no code expected).

- [ ] **Step 1: Write the failing tests** in `crates/core-model/tests/shape_commands.rs`:

```rust
#[test] fn set_shape_and_undo() { /* SetShape EaseIn{500} on a fader point; undo restores Straight; redo restores EaseIn */ }
#[test] fn set_shape_refuses_mute() { /* on a StripMute point → Err with "this value can't be curved" */ }
#[test] fn draw_curved_line_writes_two_shaped_points() {
    // LineChange{Series(Automation(StripFader)), Draw, Line{from:0,to:4*PPQ,start:0,end:u32::MAX,step:PPQ/4, Curved{EaseOut}}}
    // → exactly 2 automation events in range: (0, 0.0, EaseOut{500}) and (4*PPQ, 1.0, Straight)
}
#[test] fn draw_straight_line_writes_two_points() { /* same with Straight → (0, Straight), (4*PPQ, Straight) */ }
#[test] fn draw_on_mute_still_samples() { /* stepped target: point count as before this slice */ }
#[test] fn draw_curved_tempo_writes_shaped_point() { /* tempo line 120→140 Curved{SCurve} from bar 2 to bar 3 on a constant map:
    points [(0,120,Hold),(bar2,120,SCurve{500}),(bar3,140,Hold)] */ }
#[test] fn thicken_samples_curve() { /* two points EaseIn{500} 0→1 over 4 beats, Thicken step 1 beat → 5 points, all Straight,
    values 0, 1/16, 1/4, 9/16, 1 (within 1e-9) */ }
#[test] fn scale_keeps_shape() { /* Scale 50% on an EaseIn point keeps EaseIn */ }
#[test] fn automation_write_shape() { /* AutomationWrite{shape: SCurve{500}, points: 3} → shapes [SCurve, SCurve, Straight] */ }
```

and in `crates/core-control/tests/co_producer.rs`: `automation_write_shape_arg` (`shape: "ease_in"` → EaseIn{500}; `shape: "wobbly"` refused with the message above; no `shape` → Straight).

- [ ] **Step 2: Run** `cargo test -p core-model --test shape_commands` — Expected: FAIL.
- [ ] **Step 3: Implement** the command, the Draw/Thicken rules, `AutomationWrite.shape`, and the `automation.write` argument (registry entry, parser, MCP tool description line: "Optional `shape`: straight (default), hold, ease_in, ease_out or s_curve, for every segment written").
- [ ] **Step 4: Run** `cargo test --workspace`. Existing tests whose point counts change because a Straight/Curved automation or tempo Draw now writes two points: update the expected count only, and list each test and the reason in the commit message.
- [ ] **Step 5: Commit** `feat(model): set-shape command; Strip Chart lines write shaped points (R7)`.

---

### Task 6: Interchange — bake curves on export, keep them on return

**Files:**
- Create: `crates/core-io/src/bake.rs` (shared bake helper; `mod bake;` in `lib.rs`)
- Modify: `crates/core-io/src/dawproject/export_timeline.rs:1225-1260` (automation points), `crates/core-io/src/dawproject/export.rs:1371-1400` (tempo automation), `crates/core-io/src/aaf/export.rs:610-640` (fader/pan points), `crates/core-io/src/dawproject/record.rs:1133-1150` (the snapshot holds the baked points)
- Modify: `crates/core-io/src/midi_out.rs:616-650` (`tempo_steps` uses `p.ramps()`; curved ramps step like straight ones)
- Test: `crates/core-io/tests/bake_export.rs`

**Interfaces:**
- Consumes: Tasks 1–3.
- Produces:
  - `pub(crate) fn bake_automation(points: &[(Tick, f64, SegmentShape)], tempo: &TempoMap, sample_rate: f64, tol: f64) -> Vec<(Tick, f64)>` — the straight points that play within `tol` (in the 0–1 normalised range) of the shaped curve evaluated in frames (R5): for each curved segment, interior x values from `bake_xs(tol)` are placed at frames `fa + x·(fb−fa)` and converted to the nearest tick through `tempo`; Hold segments add a point one tick before the next point carrying the held value; Straight segments pass through. Export tolerance `0.005` (0.5%).
  - `pub(crate) fn bake_tempo(map: &TempoMap, tol_bpm: f64) -> Vec<(Tick, f64 /* bpm */, bool /* ramps */)>` — tempo points with curved segments replaced by straight ramps within `tol_bpm` (`0.1`).

Rulings fixed here: SMF export keeps its existing 1/16-note tempo steps (each step's length in time is exact, so timing matches for curves as for ramps). AAF writes fader and pan with the same `bake_automation`. Import is unchanged.

- [ ] **Step 1: Write the failing tests** in `crates/core-io/tests/bake_export.rs`:

```rust
#[test] fn dawproject_export_bakes_curve_within_half_percent() {
    // Fader EaseIn{1000} 0.0→1.0 over 2 bars at 120 BPM. Export to DAWproject, read the Points of that fader back
    // (via the existing import into a fresh doc), compile both docs, and for 2_000 frames across the curve
    // |value_curved - value_imported| <= 0.005.
}
#[test] fn dawproject_tempo_curve_within_0_1_bpm() { /* tempo 100→160 SCurve{500} over 4 bars: imported map's bpm_at within 0.1 of the original's at 400 ticks */ }
#[test] fn aaf_export_bakes_fader_curve() { /* the AAF round trip fader curve within 0.005 at 2_000 frames */ }
#[test] fn round_trip_keeps_shapes_when_unchanged() {
    // R6: export a song with an EaseOut fader curve, merge the unmodified file back: the project's points are
    // unchanged (still 2 points, EaseOut).
}
#[test] fn round_trip_replaces_curve_when_changed() { /* edit one returning point's value in the file; after merge the curve's
    range holds the returning straight points */ }
#[test] fn smf_curved_tempo_steps() { /* a curved tempo ramp writes the same step count as a straight one of the same span */ }
```

- [ ] **Step 2: Run** `cargo test -p core-io --test bake_export` — Expected: FAIL.
- [ ] **Step 3: Implement** the helpers and wire them into each exporter and the snapshot, so the snapshot records the baked points the file holds.
- [ ] **Step 4: Run** `cargo test -p core-io` — Expected: PASS, including the existing merge fuzz tests unchanged.
- [ ] **Step 5: Commit** `feat(io): curves bake to straight points on export and survive an unchanged return`.

---
### Task 7: Shapes across the FFI rows

**Files:**
- Modify: `crates/core-ffi/src/events.rs` (`SegmentShapeRow`; `AutomationRow.shape` at :111; `TempoPointRow.shape` replacing `ramp` at :395; conversions at :696 and :775)
- Modify: `crates/core-ffi/src/edit.rs` (`EventEdit::SetShape`, mapped in `event_cmd` at :967; tempo rows at :1306), `crates/core-ffi/src/session.rs:4949`
- Modify: every `TempoPointRow { … ramp … }` and `AutomationRow { … }` site (29 and 12; `grep -rn "TempoPointRow {\|AutomationRow {" crates`), and the readers in `vizdaw-app` (`transport.rs:259`, `strip_chart/lane.rs:369`, `list/rows.rs:805`, `list/edit.rs:515`) and `vizdaw-gpui/src/strip_chart.rs:887-905`, keeping today's behaviour (`shape != Hold` reads as "ramp")
- Test: `crates/core-ffi/tests/shapes.rs`

**Interfaces:**
- Consumes: Tasks 1–5.
- Produces:
  - `#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)] pub enum SegmentShapeRow { Straight, Hold, EaseIn { bend: u16 }, EaseOut { bend: u16 }, SCurve { bend: u16 } }` with `pub fn shape_row(s: SegmentShape) -> SegmentShapeRow` and `pub fn shape_of(r: SegmentShapeRow) -> SegmentShape`.
  - `AutomationRow { target, value, #[uniffi(default = …Straight)] shape: SegmentShapeRow }` — an insert with a shape writes it.
  - `TempoPointRow { tick: i64, bpm: f64, shape: SegmentShapeRow }` (`ramp` removed).
  - `EventEdit::SetShape { events: Vec<u64>, shape: SegmentShapeRow }` → `EventCmd::SetShape`.

- [ ] **Step 1: Write the failing tests** in `crates/core-ffi/tests/shapes.rs`: `lane_events_report_shape` (an EaseOut{750} point reads back `AutomationRow.shape == EaseOut{bend:750}`), `insert_with_shape` (an inserted row with SCurve{500} is stored with that shape), `set_shape_edit_and_undo` (SetShape then undo), `tempo_rows_carry_shape` (reading a map with a Straight and a Hold point; writing a map back with `SetTempo` from rows keeps EaseIn{300}).
- [ ] **Step 2: Run** `cargo test -p core-ffi --test shapes` — Expected: FAIL to compile.
- [ ] **Step 3: Implement**, then fix every row site by the rule above until `cargo build --workspace --all-targets` succeeds.
- [ ] **Step 4: Run** `cargo test --workspace` — Expected: PASS with no assertion changed.
- [ ] **Step 5: Commit** `feat(ffi): rows carry segment shapes; SetShape edit`.

---

### Task 8: The shared segment editor (vizdaw-app), the List editor's Shape column, the Strip Chart shape menu model

The Strip Chart today is a stroke tool with no per-point model, and Alt there already means "only the selected events". **Ruling S1:** the Strip Chart gets the right-click shape menu on a segment and draws curves, but not the Option-drag bend (that would take Alt from "selected only"); the lanes get both. A backlog row records it. **Ruling S2:** the app has no event copy/paste today, so "copy and paste keep shapes" is met by `EventCmd::Duplicate` and the DAWproject round trip carrying the whole body; copy/paste of lane points is a backlog row.

**Files:**
- Create: `crates/vizdaw-app/src/automation_lane/mod.rs`, `points.rs`, `view.rs`, `edit.rs`, `menu.rs` (and `pub mod automation_lane;` in `lib.rs`)
- Modify: `crates/vizdaw-app/src/list/rows.rs:283-360, 721-860` (new `ListColumn::Shape`), `crates/vizdaw-app/src/list/edit.rs` (commit arms in `event()` and `tempo()`)
- Modify: `crates/vizdaw-app/src/strip_chart/model.rs` (`strip_shape_menu(slot, row, at) -> Option<ShapeMenu>`, `strip_set_shape(slot, row, at, shape)`)
- Test: `crates/vizdaw-app/tests/automation_lane.rs`, `crates/vizdaw-app/tests/list_rows.rs`, `crates/vizdaw-app/tests/strip_chart_model.rs`

**Interfaces:**
- Consumes: Task 7 rows and edits; `arrangement::TimeAxis` (`x`, `tick_at`); `strip_chart::scale::StripScale`; `strip_chart::line::{line_command, erase_command}`; `begin_gesture_from` (model.rs:718 pattern).
- Produces:
  - `points.rs`: `pub struct LanePoint { pub id: Option<u64> /* None for tempo */, pub tick: i64, pub value: f64 /* 0–1, or BPM for tempo */, pub shape: SegmentShapeRow }`; `pub fn automation_points(events: &[EventRow], target: AutomationTargetRow) -> Vec<LanePoint>` (sorted by tick, stable); `pub fn tempo_points(rows: &[TempoPointRow]) -> Vec<LanePoint>`; `pub fn tempo_map_of(rows: &[TempoPointRow]) -> TempoMap`.
  - `view.rs`: `pub struct LaneView { pub axis: TimeAxis, pub top: f32, pub height: f32, pub min: f64, pub max: f64 }` with `y(value) -> f32`, `value_at(y) -> f64`; `pub fn curve_path(points: &[LanePoint], view: &LaneView, tempo: &TempoMap, width: f32, tempo_lane: bool) -> Vec<(f32, f32)>` — a polyline every 2 pt across `0..width`: automation evaluates each segment in seconds (frames ∝ seconds, R5) via `tempo.tick_to_seconds`, tempo evaluates in ticks; before the first point and after the last it is flat; a segment of zero length draws a vertical step; Hold draws a step.
  - `view.rs`: `pub enum LaneHit { Point(usize), Segment(usize /* start point index */), Empty { tick: i64, value: f64 } }` and `pub fn hit(points: &[LanePoint], view: &LaneView, tempo: &TempoMap, at: (f32, f32)) -> LaneHit` — a point within 5 pt wins; else a segment whose curve is within 4 pt vertically; else Empty.
  - `edit.rs` (each returns the `EditCommand`s for one undo step; tempo variants return one `SequenceEdit::SetTempo` with the whole new map):
    - `pub fn add_point(points: &[LanePoint], tick: i64, value: f64) -> LanePoint` — the new point's shape copies the containing segment's start shape (R3); outside every segment it is Straight.
    - `pub fn bend_from_drag(start: SegmentShapeRow, dy: f32, lane_height: f32) -> SegmentShapeRow` — R1: `|dy| < 2` → Straight; drag up (dy < 0) → EaseOut, down → EaseIn; an SCurve stays SCurve and only its bend changes; `bend = clamp(round(|dy| / (lane_height / 2) * 1000), 1, 1000)`.
    - `pub fn shift_segment(points: &[LanePoint], seg: usize, dv: f64, min: f64, max: f64) -> [(usize, f64); 2]` — both ends' new values, clamped.
    - `pub fn can_curve(target: Option<AutomationTargetRow>, stepped_param: bool) -> bool` — false for StripMute, StripSolo, VelocityScale and stepped plug-in parameters; true for tempo (`None`).
  - `menu.rs`: `pub struct ShapeMenu { pub items: Vec<ShapeItem>, pub current: SegmentShapeRow, pub enabled: bool }`, `pub struct ShapeItem { pub label: &'static str, pub shape: SegmentShapeRow }`, `pub fn shape_menu(current: SegmentShapeRow, enabled: bool) -> ShapeMenu` — items in this order and copy: "Straight", "Ease In", "Ease Out", "S-Curve", "Hold"; the curved items carry bend 500.
  - `ListColumn::Shape`, title "Shape": automation and tempo rows show `straight`, `hold`, `ease in 500`, `ease out 750`, `s-curve 500`; editable on non-stepped automation rows and tempo rows; typing one of those words (bend optional, default 500) commits `EventEdit::SetShape` or `SetTempo`. The tempo Data2 cell keeps "ramp"/"jump" for straight/hold and shows the shape word for curves.

- [ ] **Step 1: Write the failing tests** in `crates/vizdaw-app/tests/automation_lane.rs`:

```rust
#[test] fn add_point_inside_curve_copies_shape() { /* points (0,0.0,EaseIn{500}),(960,1.0,Straight): add at 480 → shape EaseIn{500} */ }
#[test] fn add_point_after_last_is_straight() {}
#[test] fn bend_drag_directions() {
    // lane_height 48: dy -24 → EaseOut{1000}; dy 12 → EaseIn{500}; dy 1 → Straight; SCurve{500} with dy -6 → SCurve{250}
}
#[test] fn bend_refused_on_mute_and_velocity_scale() { /* can_curve(Some(StripMute{..}), false) == false; VelocityScale false; Some(StripFader) true; None true */ }
#[test] fn curve_path_hits_both_ends() { /* the polyline y at the two point x's equals view.y(v0) and view.y(v1) within 0.5 pt */ }
#[test] fn curve_path_zero_length_segment_has_no_nan() { /* two points on one tick: every y is finite */ }
#[test] fn curve_path_follows_seconds_not_ticks() {
    // tempo 60 BPM for bar 1, 120 for bar 2; a Straight fader segment from tick 0 to the end of bar 2:
    // the drawn y at the bar-1/bar-2 boundary is at 2/3 of the rise (seconds), not 1/2 (ticks)
}
#[test] fn hit_prefers_points_then_segments() {}
#[test] fn shape_menu_copy_and_order() { /* labels == ["Straight","Ease In","Ease Out","S-Curve","Hold"], curved bends 500 */ }
#[test] fn shift_segment_clamps() {}
```

In `list_rows.rs`: `shape_column_shows_and_edits` (cell texts above; typing "ease out 750" on a fader row sends SetShape EaseOut{750}; the cell is not editable on a mute row). In `strip_chart_model.rs`: `strip_shape_menu_on_fader_segment` (a right-click between two fader points returns a menu with `current` the segment's shape and `enabled`; on a mute row `enabled == false`) and `strip_set_shape_is_one_undo_step`.

- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test automation_lane` — Expected: FAIL to compile.
- [ ] **Step 3: Implement** the module, the List column and the Strip Chart model methods (the Strip Chart's segment is found with `hit` over the row's `strip_values` turned into `LanePoint`s).
- [ ] **Step 4: Run** `cargo test -p vizdaw-app` — Expected: PASS.
- [ ] **Step 5: Commit** `feat(app): shared segment editor, List Shape column, Strip Chart shape menu model`.

---

### Task 9: Strip Chart draws curves and opens the shape menu (GPUI)

**Files:**
- Modify: `crates/vizdaw-gpui/src/strip_chart.rs` (drawing at :887-905 uses `automation_lane::view::curve_path` for automation and tempo rows; a right-click handler on the canvas content opens the shape menu through the existing `cascade(...)` menu helper)
- Test: `crates/vizdaw-gpui/tests/strip_chart.rs` (or the crate's existing Strip Chart test file)

**Interfaces:**
- Consumes: Task 8 `curve_path`, `strip_shape_menu`, `strip_set_shape`, `shape_menu`.

- [ ] **Step 1: Write the failing tests** (headless GPUI test context, as the crate's existing view tests do): `strip_chart_right_click_opens_shape_menu` (a right-click between two fader points shows the five items; picking "Ease Out" leaves the point EaseOut{500}); `strip_chart_shape_menu_disabled_on_mute`; `strip_chart_draws_curve_points` (the painted path for an EaseIn segment has more than two vertices).
- [ ] **Step 2: Run** the test — Expected: FAIL.
- [ ] **Step 3: Implement.** Right-click on the ruler and the row titles keeps its current behaviour.
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui` — Expected: PASS.
- [ ] **Step 5: Commit** `feat(gpui): Strip Chart draws curves and has a shape menu`.

---

### Task 10: Arrange lanes — the model (vizdaw-app)

**Ruling L1:** a lane row is as tall as a track row (`Geometry.lane_height`), so the arrange window keeps uniform rows and its row-index geometry; the rows become a list of display rows. **Ruling L2:** the empty lane's flat line uses the target's current value from the mixer model (the strip's fader/pan/send level or the plug-in parameter's value, normalised as automation stores it).

**Files:**
- Create: `crates/vizdaw-app/src/arrangement/lanes.rs`
- Modify: `crates/vizdaw-app/src/arrangement/block_drag.rs:17-56` (`ArrangementHit::Lane`; `hit_test` maps a row index through the display rows; block drags never start on a lane row and never drop a block onto one)
- Modify: `crates/vizdaw-app/src/editor/layout.rs:519-720` (field `automation_lanes`, key `"automationLanes"`, tolerant decode modelled on `decode_controllers` :560, listed in `entries()`)
- Modify: the `DocumentModel` (new methods below; follow `strip_rows`/`add_strip_row` in `strip_chart/model.rs`)
- Test: `crates/vizdaw-app/tests/arrange_lanes.rs`

**Interfaces:**
- Consumes: Task 8 module; `AutomationTargets` (strip_chart/targets.rs:23) and `automation_targets()` (model.rs:176); `controllers_key(seq, lane)` (layout.rs:554); `MixerModel::set_mode` (mixer/model.rs:1048).
- Produces:
  - `pub enum DisplayRow { Track { lane: u64 }, Automation { lane: u64, slot: usize, target: AutomationTargetRow } }`
  - `pub fn display_rows(tracks: &[u64], open: &BTreeMap<String, Vec<AutomationTargetRow>>, seq: u64) -> Vec<DisplayRow>` — each track followed by its open lanes in order.
  - `ArrangementHit::Lane { row: usize, lane: u64, slot: usize, hit: LaneHit }`
  - `EditorLayout.automation_lanes: BTreeMap<String /* controllers_key */, Vec<AutomationTargetRow>>`
  - `impl DocumentModel`: `pub fn arrange_lanes(&self, seq: u64, lane: u64) -> Vec<AutomationTargetRow>`; `pub fn toggle_arrange_lanes(&mut self, seq: u64, lane: u64)` (first expand: the first target the track already automates, else the fader of the strip the track plays through, else Velocity Scale for a track with no strip; collapsing remembers nothing new — the list is cleared and rebuilt on the next expand); `pub fn add_arrange_lane(&mut self, seq, lane)` (adds the next target not yet shown); `pub fn close_arrange_lane(&mut self, seq, lane, slot: usize)` (hides only; events untouched); `pub fn set_arrange_lane_target(&mut self, seq, lane, slot, target)`; `pub fn lane_picker(&self, seq: u64, lane: u64) -> Vec<PickerGroup>`.
  - `pub struct PickerGroup { pub title: String, pub entries: Vec<PickerEntry> }`, `pub struct PickerEntry { pub target: AutomationTargetRow, pub label: String, pub automated: bool /* the dot */, pub also_on: Option<String> /* "also on <track>" */ }` — groups: the strip's own controls (fader, pan, mute, solo, each send), then one group per plug-in; automated entries first within each group; VCA faders and the master never listed (R2); a track with no strip lists only Velocity Scale.
  - `impl DocumentModel` lane edits (each one undo step, through Task 8 `edit.rs`, acting on the track's own lane in the active take — R2): `lane_click(seq, lane, slot, hit, tool, modifiers)`, `lane_drag(…)`, `lane_release(…)`, `lane_cancel()`, `lane_shape_menu(seq, lane, slot, at) -> Option<ShapeMenu>`, `lane_set_shape(…)`. Tools (call 3): Arrow click selects a point (Shift adds), rubber band on Empty selects, drag moves the selected points (tick by the arrange snap, value by the lane scale); a plain drag on a Segment moves both its ends (`shift_segment`); Option drag on a Segment bends (`bend_from_drag`, preview while dragging, one `SetShape` at release); Pencil click on Empty adds a point (`add_point`), Pencil drag draws freehand through `line_command` with a `Free` line over the dragged range; Eraser click deletes a point, Eraser drag erases the swept range through `erase_command`.
  - Lane selection is view state in the model (`lane_selection: BTreeSet<u64>` of event IDs), cleared when the lane closes.

- [ ] **Step 1: Write the failing tests** in `crates/vizdaw-app/tests/arrange_lanes.rs` (use the app's existing test harness in `vizdaw-app/src/testing.rs`):

```rust
#[test] fn display_rows_interleave() { /* tracks [1,2], open {"s:1":[fader,pan]} → [Track1, Auto(1,0,fader), Auto(1,1,pan), Track2] */ }
#[test] fn first_expand_picks_automated_target_else_fader() {}
#[test] fn track_without_strip_offers_only_velocity_scale() {}
#[test] fn picker_lists_automated_first_with_dot_and_also_on() {}
#[test] fn picker_never_lists_vca_or_master() {}
#[test] fn close_lane_keeps_events() {}
#[test] fn lanes_survive_save_and_reopen() { /* layout round trip through ui.json keeps "automationLanes" */ }
#[test] fn stale_lane_target_is_dropped() { /* a saved lane whose plug-in slot no longer exists (or whose track was deleted) is skipped on load and when the slot is removed; no panic */ }
#[test] fn pencil_click_adds_point_with_copied_shape() {}
#[test] fn arrow_drag_moves_points_one_undo_step() {}
#[test] fn moving_a_point_past_its_neighbour_keeps_order() { /* drag point 1 right past point 2: events re-sort by tick; each segment's shape stays with the point that starts it */ }
#[test] fn option_drag_bends_one_undo_step() {}
#[test] fn option_drag_on_mute_lane_writes_nothing() {}
#[test] fn eraser_drag_erases_range() {}
#[test] fn block_drag_ignores_lane_rows() {}
```

- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test arrange_lanes` — Expected: FAIL to compile.
- [ ] **Step 3: Implement.** Audit every place the arrange code turns a row index into a track (`hit_test`, block drags, track headers' row placement, scroll clamps via `content_height(rows)`) to go through `display_rows`.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app` — Expected: PASS (existing arrangement tests unchanged).
- [ ] **Step 5: Commit** `feat(app): arrange-window automation lanes model`.

---

### Task 11: Arrange lanes — the views (GPUI)

**Files:**
- Modify: `crates/vizdaw-gpui/src/track_headers.rs` (an "Automation" disclosure button in each track header calling `toggle_arrange_lanes`; lane header rows: target picker button opening `lane_picker` as a cascade, the strip's automation mode button using `MixerModel::set_mode`, ✕ calling `close_arrange_lane`, "+" calling `add_arrange_lane`)
- Modify: `crates/vizdaw-gpui/src/arrangement.rs` (`Scene::prepare` :1927 builds display rows; lane rows paint a faint copy of the track's blocks, the curve from `curve_path` in the track's colour bar (`lane_bars` :110, `colors::swatch`), points as 6 pt squares, selected points filled; `arrangement_mouse_down` :2508 / `handle_hit` :2574 / `arrangement_click` :2676 route `ArrangementHit::Lane` to the `lane_*` model methods; `block_menu_press` :2828 opens `lane_shape_menu` on a lane segment; `machine_modifiers` :3178 supplies Option)
- Test: `crates/vizdaw-gpui/tests/arrange_lanes.rs`

**Interfaces:**
- Consumes: Task 10 model API; Task 8 `curve_path`, `shape_menu`.

Look: lane rows use the theme's existing row and grid colours in all six themes (`appearance::current()`); a lane with no automation draws its flat line dashed (Ruling L2's value) in the track colour at reduced opacity; nothing new is added to the token file.

- [ ] **Step 1: Write the failing tests** (headless, like the crate's existing arrangement tests): `automation_button_opens_lane`, `lane_header_picker_changes_target`, `lane_close_hides_lane`, `pencil_in_lane_adds_point`, `right_click_lane_segment_opens_shape_menu`, `track_headers_stay_aligned_with_lane_rows` (header row tops == canvas row tops for a track with two open lanes), `lanes_paint_in_every_theme` (prepare the scene under each of the six themes without panic).
- [ ] **Step 2: Run** — Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui` — Expected: PASS.
- [ ] **Step 5: Commit** `feat(gpui): automation lanes in the arrange window`.

---

### Task 12: The tempo lane

**Files:**
- Modify: `crates/vizdaw-app/src/arrangement.rs` (`TEMPO_LANE_HEIGHT: f32 = 64.`; `Geometry` gains `pub top_band: f32` added to `row_top`/`row_at` — 0 when hidden)
- Modify: `crates/vizdaw-app/src/editor/layout.rs` (`tempo_lane: bool`, key `"tempoLane"`)
- Modify: `crates/vizdaw-app/src/arrangement/lanes.rs` (tempo lane edits) and the `DocumentModel`
- Modify: `crates/vizdaw-gpui/src/arrangement.rs` (`ruler_menu()` :987 gains "Show Tempo Lane" / "Hide Tempo Lane" after the insert items; `ruler_menu_choose` :2882; the band under the ruler paints and routes to the tempo lane)
- Test: `crates/vizdaw-app/tests/tempo_lane.rs`, `crates/vizdaw-gpui/tests/arrange_lanes.rs`

**Interfaces:**
- Consumes: Task 8 (`tempo_points`, `tempo_map_of`, `curve_path(.., tempo_lane: true)`, `add_point`, `bend_from_drag`, `shape_menu`), Task 10's tool routing.
- Produces: `impl DocumentModel { pub fn tempo_lane_shown(&self) -> bool; pub fn set_tempo_lane_shown(&mut self, on: bool); pub fn tempo_lane_range(&self, seq: u64) -> (f64, f64); pub fn tempo_click/tempo_drag/tempo_release/tempo_cancel(…); pub fn tempo_shape_menu(seq, at) -> Option<ShapeMenu>; pub fn tempo_set_shape(…) }`.

Rules: the vertical range is the map's lowest and highest BPM with 10% margin each side and at least 10 BPM span, clamped to 5–999; every edit is one `SequenceEdit::SetTempo` with the whole new map (one undo step); new points from the Pencil copy the containing segment's shape (a point after the last holds); the first point (tick 0) can change BPM but never moves off tick 0 and is never erased; a drag that would put two points on one tick stops one tick short; "Insert Tempo Change" stays.

- [ ] **Step 1: Write the failing tests** in `crates/vizdaw-app/tests/tempo_lane.rs`: `show_and_hide_from_layout` (persists through `ui.json`), `range_has_margin` (map 100–140 → (96, 144); a constant 120 map → (115, 125)), `pencil_adds_tempo_point_one_undo_step`, `first_point_stays_at_zero` (drag it right → still tick 0, BPM changed; Eraser on it → map unchanged), `drag_onto_neighbour_stops_short`, `option_drag_bends_tempo_segment`, `rows_shift_down_when_shown` (`row_top(0)` grows by 64). In the GPUI test file: `ruler_menu_toggles_tempo_lane`.
- [ ] **Step 2: Run** — Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p vizdaw-app && cargo test -p vizdaw-gpui` — Expected: PASS.
- [ ] **Step 5: Commit** `feat: tempo lane under the ruler`.

---

### Task 12b: Co-Producer reaches every new control (owner 2026-12-12)

Added after the owner asked that each new feature be reachable by the Co-Producer. Task 5 gave `automation.write` a `shape`; this task covers the rest.

**Files:**
- Modify: `crates/core-control/src/registry.rs` (params, `CREATIVE_IDS`, command specs), `crates/core-control/src/co_producer.rs`, `crates/core-ffi/src/creative.rs` (and wherever `transport.insert_tempo` and `ui.*` commands are dispatched), `crates/vizdaw-mcp/src/tools.rs` only if its pinned descriptions must change (update the pinned test text in the same commit, with the reason)
- Test: `crates/core-control/tests/co_producer.rs`, `crates/core-ffi/tests/creative.rs`, the app/GPUI tests that already cover `ui.*` commands

**Produces:**
- `automation.set_shape` (creative, approval-gated like `automation.write`): params `seq`, `target`, `start`, `end` exactly as `automation.write`, plus required `shape` (same five names, same refusal text `SHAPE_REFUSED`). Sets the shape of every point of that target in `start..end` (one undo step, `EventCmd::SetShape`). Refuses a non-curvable target with "this value can't be curved"; no points in range → refused with "no points of that target in the range".
- `transport.insert_tempo` gains optional `shape` (same names; default today's behaviour). It is the shape of the segment from the inserted point to the next.
- `ui.tempo_lane` with optional `on` (bool; missing toggles) → `DocumentModel::set_tempo_lane_shown`.
- `ui.automation_lane` with `track`, `target` (same target syntax as `automation.write`) and optional `on` → opens or closes that lane in the arrange view (Task 10's lane list).
- Every command reachable from the menu or a keyboard shortcut added in Tasks 8–12 (the shape menu items, "Show/Hide Tempo Lane", lane open/close and target pick) has a Co-Producer route; list any that is deliberately left out, with why, in the commit message.
- Whatever Co-Producer read already reports automation points or tempo points also reports their `shape` (same names, plus `:bend` when not 500).
- Reachable, not just registered: the Co-Producer runs only read/add/outward commands, change/remove commands listed in `PREVIEWABLE` (`core-control/src/co_producer.rs:44`), and `CREATIVE_IDS` through approval; everything else (including all `ui.*` today) is refused. Give each new command the class and list entry that lets the Co-Producer run it (view toggles are harmless: allow them without preview; `automation.set_shape` goes through approval like `automation.write`). Each Step 1 test drives the command through the Co-Producer entry point, not only the registry, so a refusal fails the test.

- [ ] **Step 1: Write failing tests**: `set_shape_sets_range_one_undo`, `set_shape_refuses_mute`, `set_shape_refuses_empty_range`, `insert_tempo_with_shape`, `ui_tempo_lane_toggles`, `ui_automation_lane_opens_and_closes`, and a read test showing `shape`.
- [ ] **Step 2: Run** — Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p core-control -p core-ffi -p vizdaw-app -p vizdaw-gpui -p vizdaw-mcp` — Expected: PASS.
- [ ] **Step 5: Commit** `feat(co-producer): set curve shapes, curved tempo inserts, tempo and automation lanes`.

---

### Task 13: Docs, manual checks, backlog

**Files:**
- Modify: `README.md` (features: curved automation and tempo, arrange-window lanes, tempo lane)
- Modify: `docs/testing/manual-checks.md` (new rows, each for macOS, Linux and Windows: open lanes from a track header; pick a target; pencil/arrow/eraser in a lane; Option/Alt-drag bend and the right-click shape menu; a curved fader move audible as a curve; tempo lane show/hide, curved tempo ramp and the metronome following it; a version-13 song with tempo ramps opens and plays the same; DAWproject export of a curved song plays the same elsewhere)
- Modify: `docs/feature-backlog.md` (rows: lane height drag; VCA and master lanes in the arrange window; copy/paste of lane points (Ruling S2); Option-drag bend in the Strip Chart (Ruling S1); breakpoint automation marked done)
- Test: none (docs); run the repo's naming check if one exists (`grep -rniE` for the banned-name list used by earlier slices) over the changed docs.

- [ ] **Step 1: Write the rows** in the existing style of each file.
- [ ] **Step 2: Run** `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace` — Expected: PASS.
- [ ] **Step 3: Commit** `docs: automation curves and lanes — README, manual checks, backlog`.
