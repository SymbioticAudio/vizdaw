# Automation curves, the tempo lane, and automation lanes in the arrange window

Status: draft for the owner's approval (2026-12-12). Branch `automation-finish` from `next` (27.2 line).

## Why

The owner wants automation to feel finished, closing the gap the 2026-12-12 review found against the leading DAWs:

- Breakpoints keep real curve shapes instead of being saved as dozens of points.
- Tempo can be shaped like any other automation.
- Automation is drawn and edited in the arrange window, not only in the Strip Chart.

Next on the roadmap are MIDI effects and a Euclidean sequencer.

## What the owner decided

- **Lanes in the arrange window, as in the leading DAWs.** Each track can expand an automation lane. The lane has a picker for the value it shows, and you add, edit, erase and adjust breakpoints there with the arrange window's tools.
- **Approach A for curves:** each point stores the shape of the segment that starts at it. The alternatives were B (keep baking curves into many points tagged as a curve), which is fragile and makes projects large, and C (curves with control handles), which is fiddly and hard to export.
- The owner approved the lane playback below ("looks good").

## Controller's calls (the owner can correct these)

1. **Both ways of bending a segment.** An Option-drag (Alt on Linux and Windows) on a segment bends it. Right-clicking a segment opens a shape menu: Straight, Ease In, Ease Out, S-Curve, Hold. A plain drag on a segment moves it (call 3).
2. **Lanes are rows of their own under the track,** tall enough to grab points. A track can show several lanes, one per value. The lane header has the value picker, the strip's automation mode (Off/Read/Touch/Latch/Write/Trim) and ✕ to close the lane.
3. **The tools do what they do in the Strip Chart.**
   - Arrow: click or rubber-band to select points, drag to move them.
   - Pencil: click adds a point; drag draws freehand.
   - Eraser: click or drag removes points.
   - A plain vertical drag on a segment moves both its ends. An Option/Alt drag bends it (call 1).
   - Snap follows the arrange window's grid. Modifiers follow the Strip Chart's.
4. **Lanes with automation show their line in the track's colour,** and an empty lane shows the value's current level as a flat line.
5. **One tempo lane for the whole song,** under the ruler, shown or hidden from the ruler's menu and edited with the same tools and shapes.
6. **Tempo gets the same segment shapes,** so speed-ups and slow-downs can be curved.

## Goals

- **G1. A segment shape on every automation point and tempo point.** The point that starts a segment carries `shape` and, for curved shapes, `bend`. Playback computes the curve exactly; nothing is pre-baked.
- **G2. Strip Chart Straight and Curved lines write two points with a shape,** instead of a sampled run. Free, Random and Oscillator still sample.
- **G3. Automation lanes in the arrange window,** per the owner's description and calls 2–4.
- **G4. A tempo lane under the ruler** (call 5), with the shapes from G1.
- **G5.** Undo, redo, copy, paste and the List editor all handle shapes. Old projects open with every segment Straight, and ramped tempo points as Straight ramps.

## Non-goals

- Bezier handles (approach C).
- Automation lanes in the Mixer.
- A per-lane height drag. A fixed height is fine; a backlog row covers resizing.
- New automation targets.
- Changes to the live write modes (Touch and Latch still write straight segments).
- Curves in the AAF or DAWproject files themselves. Those formats carry only straight and hold, so curves are converted into points on export (G6 below).

## Anti-goals (a failure even if it works)

- Playback changes on Mac, Linux or Windows for projects that contain no curves.
- The audio thread allocates, locks, or does more than a few float operations per point when it evaluates a curve.
- A curve that overshoots its two end values, or that misses an endpoint value exactly.
- Moving a breakpoint while playing glitches or stops playback. Rebuilding the schedule as today is fine.

## Model

- **`SegmentShape`** is a new type in core-model, `Copy + Eq`, serialised snake_case:
  - `straight` (the default)
  - `hold`
  - `ease_in { bend }`, `ease_out { bend }`, `s_curve { bend }`
  - `bend` is an integer, 1..=1000 thousandths. It is an integer so `TempoPoint` stays `Eq` and saving is exact.
  - Dragging a segment's middle selects Ease In or Ease Out by the drag's direction, and sets the bend by its distance.
- **`EventBody::Automation`** gains `shape: SegmentShape`, with `#[serde(default)]`.
- **`TempoPoint`** loses `ramp: bool` and gains `shape: SegmentShape`. The migration maps `ramp: true` to `straight` and `ramp: false` to `hold`.
  - Today a non-ramped tempo point holds until the next point, so `hold` is the old meaning. New tempo points default to `hold`, matching today's "Insert Tempo Change".
  - Rule for the builder: tempo `straight` means today's ramp.
- **Format version 14.** A step migration on raw JSON adds nothing to automation events (the default covers them) and converts tempo `ramp`. Version 13 files open. A version 14 file in an older build is refused with the existing "newer format" message.
- **Stepped targets (Mute, Solo) ignore the shape** and always hold. The shape menu is disabled for them.

## Curve function

The builder picks one function `f(shape, x) -> y` in core-model, for x and y in 0..=1, with these properties:

- f(0) = 0 and f(1) = 1 exactly.
- f is monotonic.
- bend 1000 is a strong curve; bend 0 would be straight.
- Ease In and Ease Out mirror each other.
- S-Curve is symmetric about (0.5, 0.5).

A power law, for example `x^(1 + 3·bend)` and its mirror, is fine. The engine, the Strip Chart, the lanes and the export conversion all call this same function.

## Engine

- `schedule/automation.rs` `AutoPoint` carries the shape. `Automation::value` applies `f` between `prev` and `next` instead of plain linear. Hold returns `prev`.
- The renderer's run splitting (`MIN_RUN`, the plug-in ramp step) stays as it is. Curves are sampled at the existing ramp points, so a plug-in parameter on a curve moves in the same small steps a straight ramp does today.
- **Tempo:** `TempoTable`'s knot subdivision (at most 960 ticks apart, 0.25 frame/tick error) handles curved shapes by evaluating BPM through `f`. `TempoMap`/`TempoClock` tick↔seconds conversion must integrate the curved BPM. The builder chooses a numeric method with the same error bound.
  - Everything that reads the tempo map then follows automatically: the metronome, count-in, record, and the MIDI and frame conversions.
  - The existing tempo validation (range, increasing ticks) still applies, and the curve stays within the two end BPMs by monotonicity.

## Strip Chart

- A Straight line, or a Curved line with Ease In, Ease Out or S-Curve, writes its two end points with the matching shape (bend 1000 for the shape menu's defaults). It no longer samples.
- Free, Random, Oscillator and Flat stay sampled.
- Points the Strip Chart shows get the same right-click shape menu and drag-to-bend as the lanes, so both editors share one segment editor in `vizdaw-app`.
- A tempo row drawn with a curve writes curved tempo points. The join rules (Rulings P7/P7c in the Strip Chart plan) still hold.

## Arrange window

**Track header:**

- An automation control expands the track's lanes.
- The first expand opens one lane showing the first target the track has automation on. With no automation, it opens the strip fader.
- A "+" in the lane header adds another lane.

**Lane header:**

- **The value picker** lists the strip's targets: fader, pan, mute, solo, each send, and each plug-in parameter grouped by plug-in. Targets that already have automation are listed first, marked with a dot.
- **The automation mode** (shared with the Mixer strip).
- **✕** closes the lane. This hides it; the automation is kept.

**The lane canvas:**

- It uses the arrange window's horizontal zoom and scroll.
- It draws the line with its curves, the points, and the selection.
- The line and points sit in front of a faint copy of the track's blocks, for orientation.

**Tools.** As in call 3. The arrange window's existing tool machine gains a lane hit-test, so tools act on points when over a lane and on blocks when over a track row.

**Edits** go through the same core commands the Strip Chart uses (`LineOp`, set/move/erase of automation events, the new set-shape command), so undo, redo and Co-Producer approval work unchanged. Copy and paste of selected points keeps the shapes.

**Saved in the project:** which lanes are open and their targets, per track, as view state with the window layout. This is not in the format version.

**Tempo lane:**

- One lane under the ruler, shown from the ruler's right-click menu ("Show Tempo Lane"), showing the open sequence's tempo map.
- The same tools and shapes. Its vertical scale fits the map's range with margin.
- The existing ruler "Insert Tempo Change" stays.

## Interchange

- **G6. Export.** DAWproject and AAF carry only straight and hold, so each curved segment is written as straight points close enough that the export plays the same within 0.5% of the target's range. Tempo is written within 0.1 BPM. Straight and hold export as today.
- **Import** is unchanged: points arrive straight or hold.
- SMF tempo export converts curved tempo the same way.
- The Co-Producer's MCP automation commands accept an optional `shape` and default to straight.

## Constraints

- Rust stable. Builds and tests on macOS arm64, Linux x86_64 and Windows x64 CI.
- No vendor, DAW or brand names in repo or UI text.
- Real-time code doesn't allocate or lock.
- `cargo fmt --check` and clippy `-D warnings` pass.
- Existing tests keep their assertions. A test whose expected point count changes because a Straight or Curved Strip Chart line now writes two points gets its new expectation explained in the commit.

## What's left to the builder

- The exact curve function, within the properties above.
- The tempo integration method, within the error bound.
- Lane height, colours and spacing, within the current theme system and all six themes.
- How the tool machine's hit-test is split.
- How lane view state is stored in the window layout.
- The test plan. It must include: curve evaluation at the ends and the midpoint, version 13 → 14 migration, playback of a curve versus a sampled reference, curved tempo timing (the bar position after a curved ramp), export conversion within tolerance, and undo of a shape change.

## Builder-check rulings (controller's calls, 2026-12-12)

- **R1. Bend versus move.** A plain drag on a segment moves it, as in the Strip Chart today. An Option/Alt drag bends it: up or down picks Ease Out or Ease In, and the distance sets the bend.
- **R2. Data path.** A track's lane for target X shows and edits the automation events for X in that track's own sequence lane, in the active take. This is the same data the Strip Chart edits for that lane.
  - If X is also automated on another track, the picker marks it "also on <track>". Compile still merges by target, as today.
  - A track with no strip (an external MIDI destination) offers only Velocity Scale.
  - VCA faders and the master have no arrange lane in this slice; they stay in the Strip Chart. That limit is logged on the backlog.
  - **Velocity Scale gets no shapes.** It stays tick-linear in compile, and its shape menu is disabled.
- **R3. Splitting and joining segments.**
  - A point added inside a curved segment copies that segment's shape and bend, and both halves keep the shape.
  - Erasing a point makes the earlier point's shape cover the joined span.
  - Touch, Latch and Write replace the written range with straight points, as today.
  - Thin keeps the surviving points' shapes.
  - Thicken and Draw over part of a curve sample the curve into straight points, the same as any sampled line.
- **R4. One curve function, matching today's curves.** core-model `modify.rs` `Curve::apply` and `SegmentShape` share one function. At the menu default, bend 500, Ease In is exactly x², Ease Out is its mirror and S-Curve is exactly smoothstep, so today's Curved-line values and their tests stay. Bend 1000 is stronger and bend 1 is nearly straight.
  - The builder picks a family that meets this; for example, an Ease exponent of `1 + bend/500` and a matching generalised smoothstep.
  - The shape menu writes bend 500.
- **R5. The curve's x is in frames,** as straight segments are today, so projects with no curves play the same. The lanes and the Strip Chart draw what plays: they evaluate the curve in frames and map it to the tick axis through the tempo map. The tests and the export tolerance are measured in frames.
  - Tempo curves are the exception: they are in ticks, because tempo defines the frames.
- **R6. DAWproject round trip.** The export snapshot (`record.rs`) holds the points exactly as written, baked. When a file returns and a curve's points match that snapshot, the project's shaped points are kept unchanged. When they differ, the returning straight points replace the curve, the usual merge rule.
- **R7. Which Strip Chart operations write shapes.** Only `LineOp::Draw` with a Straight or Curved line on an automation series or on tempo writes two shaped points.
  - CC, pitch bend, pressure and other non-automation series keep sampling.
  - Set, Scale, Add and the Limits change the values of the points already there and keep their shapes.
